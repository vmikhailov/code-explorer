//! Compact, polyglot value-expression IR (`ValueExpr`) and UAST lowering used by Layer 5
//! demand-driven backward provenance slicing ([`crate::passes::backward_provenance`]).
//!
//! Extracted once per non-test, non-generated file during Layer 3 UAST traversal so the full
//! `UastArena` can be dropped immediately after each file without holding ASTs in memory.
//! Never persisted into SQLite `graph.db`.

use ce_uast::{
    CallSyntaxKind, CollectionSyntaxKind, LiteralSyntaxKind, NodeId, NodePayload, SourceSlice,
    UastArena,
};
use serde::{Deserialize, Serialize};

use crate::graph::NodeIdx;
use crate::snapshot::LocalNodeIdx;

const MAX_LOWER_DEPTH: usize = 10;
const MAX_OBJECT_ENTRIES: usize = 64;
const MAX_CALL_ARGS: usize = 6;
const MAX_LITERAL_BYTES: usize = 400;

/// Compact polyglot value-expression IR for backward provenance slicing.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum ValueExpr {
    /// Concrete string literal (unquoted).
    Literal(String),
    /// Variable or symbol identifier (e.g. `url`, `cdnBaseUrl`, `cached`, `this`).
    Ident(String),
    /// Member / property access (`base.member`, e.g. `versionCheck.url`, `this.httpService`).
    Member(Box<ValueExpr>, String),
    /// Interpolated / template string parts (`${a}/${b}`).
    Template(Vec<ValueExpr>),
    /// Binary string concatenation (`a + b`).
    Concat(Box<ValueExpr>, Box<ValueExpr>),
    /// Conditional / branching expression (`cond ? then_expr : else_expr`) — multi-value set.
    Branch(Box<ValueExpr>, Box<ValueExpr>),
    /// Nullish / logical fallback (`lhs ?? rhs`, `lhs || rhs`) — prefer concrete `lhs`, else `rhs`.
    Fallback(Box<ValueExpr>, Box<ValueExpr>),
    /// Object / struct / map literal (`{ key: val, ... }`).
    Object(Vec<(String, ValueExpr)>),
    /// Function, method, or constructor call (`recv.callee(args...)`, `new Type(args...)`).
    Call {
        receiver: Option<Box<ValueExpr>>,
        callee: String,
        args: Vec<ValueExpr>,
        is_ctor: bool,
    },
    /// Standard WHATWG `new URL(path, base?)` constructor.
    NewUrl {
        path: Box<ValueExpr>,
        base: Option<Box<ValueExpr>>,
    },
    /// Opaque / non-static expression.
    Unknown,
}

impl ValueExpr {
    #[inline]
    pub fn is_unknown(&self) -> bool {
        matches!(self, Self::Unknown)
    }

    /// Parses a dotted receiver or member chain (`"this.httpService"`, `"a.b.c"`) into a [`ValueExpr`].
    pub fn parse_dotted(raw: &str) -> Self {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return Self::Unknown;
        }
        let mut parts = trimmed
            .split('.')
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let Some(first) = parts.next() else {
            return Self::Unknown;
        };
        let mut expr = Self::Ident(first.to_owned());
        for seg in parts {
            expr = Self::Member(Box::new(expr), seg.to_owned());
        }
        expr
    }
}

/// Recorded call or constructor site in file-local coordinates (`Layer3FilePayload`).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LocalProvenanceCall {
    pub caller: LocalNodeIdx,
    pub line: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub receiver: Option<ValueExpr>,
    pub callee: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub args: Vec<ValueExpr>,
    #[serde(default)]
    pub is_ctor: bool,
}

/// Per-file compact provenance summary collected in L3 (skipped for tests & generated files).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct LocalFileProvenance {
    /// Variable definitions and reassignments: `(enclosing_fn_or_file, var_name, rhs)`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub var_defs: Vec<(LocalNodeIdx, String, ValueExpr)>,
    /// Return expressions per function (including expression-bodied lambdas): `(fn_local, expr)`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub return_exprs: Vec<(LocalNodeIdx, ValueExpr)>,
    /// Class/struct field writes (`this.field = rhs`, `self.field = rhs`, or field initializers):
    /// `(writer_fn_or_type, field_name, rhs)`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub field_writes: Vec<(LocalNodeIdx, String, ValueExpr)>,
    /// Relevant call and constructor sites for demand-driven slicing.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub call_sites: Vec<LocalProvenanceCall>,
}

impl LocalFileProvenance {
    #[inline]
    pub fn is_empty(&self) -> bool {
        self.var_defs.is_empty()
            && self.return_exprs.is_empty()
            && self.field_writes.is_empty()
            && self.call_sites.is_empty()
    }
}

/// Workspace-level call or constructor site remapped to global [`NodeIdx`].
#[derive(Debug, Clone)]
pub struct ProvenanceCall {
    pub caller: NodeIdx,
    pub line: u32,
    pub receiver: Option<ValueExpr>,
    pub callee: String,
    pub args: Vec<ValueExpr>,
    pub is_ctor: bool,
}

/// Workspace-level provenance facts accumulated in [`crate::graph::scratch::AnalysisScratch`].
#[derive(Debug, Clone, Default)]
pub struct ProvenanceScratch {
    pub var_defs: Vec<(NodeIdx, String, ValueExpr)>,
    pub return_exprs: Vec<(NodeIdx, ValueExpr)>,
    pub field_writes: Vec<(NodeIdx, String, ValueExpr)>,
    pub call_sites: Vec<ProvenanceCall>,
}

/// Lowers a UAST expression node into a compact [`ValueExpr`] with bounded depth.
pub fn lower_uast_value_expr(
    arena: &UastArena,
    source: &str,
    nid: NodeId,
    depth: usize,
) -> ValueExpr {
    if depth > MAX_LOWER_DEPTH {
        return ValueExpr::Unknown;
    }
    let Some(node) = arena.get(nid) else {
        return ValueExpr::Unknown;
    };
    match &node.payload {
        NodePayload::ParenthesizedExpression {
            expression: Some(inner),
        }
        | NodePayload::TypeCastExpression {
            expression: Some(inner),
            ..
        }
        | NodePayload::Argument {
            expression: Some(inner),
            ..
        } => lower_uast_value_expr(arena, source, *inner, depth + 1),

        NodePayload::UnaryExpression {
            operator,
            operand: Some(op),
        } => {
            let op_s = arena.slice_trimmed(*operator, source);
            if op_s.eq_ignore_ascii_case("await") {
                lower_uast_value_expr(arena, source, *op, depth + 1)
            } else {
                ValueExpr::Unknown
            }
        }

        NodePayload::SyntaxList { items, .. } => {
            let kids = arena.children_of(*items);
            if kids.len() == 1 {
                lower_uast_value_expr(arena, source, kids[0], depth + 1)
            } else {
                ValueExpr::Unknown
            }
        }

        NodePayload::LiteralExpression { kind, value } => {
            if matches!(
                kind,
                LiteralSyntaxKind::String | LiteralSyntaxKind::RawString | LiteralSyntaxKind::Char
            ) {
                let raw = arena.slice_str(*value, source);
                let unq = unquote_uast_literal(raw);
                if unq.len() <= MAX_LITERAL_BYTES {
                    return ValueExpr::Literal(unq.to_owned());
                }
            }
            ValueExpr::Unknown
        }

        NodePayload::IdentifierExpression { name, .. } => {
            let s = arena.slice_trimmed(*name, source);
            if s.is_empty() || ce_semantics::lexicon::is_non_value_ident_keyword(s) {
                ValueExpr::Unknown
            } else {
                ValueExpr::Ident(s.to_owned())
            }
        }

        NodePayload::MemberAccessExpression {
            object: Some(obj),
            member,
        } => {
            let mem = arena.slice_trimmed(*member, source);
            if mem.is_empty() {
                return ValueExpr::Unknown;
            }
            let base = lower_uast_value_expr(arena, source, *obj, depth + 1);
            if base.is_unknown() {
                ValueExpr::Unknown
            } else {
                ValueExpr::Member(Box::new(base), mem.to_owned())
            }
        }

        NodePayload::InterpolatedStringExpression { parts } => {
            let kids = arena.children_of(*parts);
            if kids.is_empty() {
                let raw = arena.slice_trimmed(
                    SourceSlice::new(node.span.start_byte as usize, node.span.end_byte as usize),
                    source,
                );
                let unq = unquote_uast_literal(raw);
                if unq.len() <= MAX_LITERAL_BYTES {
                    return ValueExpr::Literal(unq.to_owned());
                }
                return ValueExpr::Unknown;
            }
            let mut lowered: Vec<ValueExpr> = Vec::with_capacity(kids.len());
            for &pid in kids {
                let Some(pn) = arena.get(pid) else {
                    continue;
                };
                match &pn.payload {
                    NodePayload::LiteralExpression {
                        kind:
                            LiteralSyntaxKind::String
                            | LiteralSyntaxKind::RawString
                            | LiteralSyntaxKind::Char,
                        value,
                    } => {
                        let seg = unquote_uast_literal(arena.slice_str(*value, source));
                        if !seg.is_empty() {
                            lowered.push(ValueExpr::Literal(seg.to_owned()));
                        }
                    }
                    NodePayload::SyntaxList { items, .. } => {
                        for &cid in arena.children_of(*items) {
                            let sub = lower_uast_value_expr(arena, source, cid, depth + 1);
                            if !sub.is_unknown() {
                                lowered.push(sub);
                            }
                        }
                    }
                    _ => {
                        let sub = lower_uast_value_expr(arena, source, pid, depth + 1);
                        if !sub.is_unknown() {
                            lowered.push(sub);
                        }
                    }
                }
            }
            if lowered.is_empty() {
                ValueExpr::Unknown
            } else if lowered.len() == 1 {
                lowered.pop().unwrap_or(ValueExpr::Unknown)
            } else if lowered.iter().all(|p| matches!(p, ValueExpr::Literal(_))) {
                let mut joined = String::new();
                for p in lowered {
                    if let ValueExpr::Literal(s) = p {
                        joined.push_str(&s);
                    }
                }
                ValueExpr::Literal(joined)
            } else {
                ValueExpr::Template(lowered)
            }
        }

        NodePayload::BinaryExpression {
            operator,
            left: Some(l),
            right: Some(r),
        } => {
            let op = arena.slice_trimmed(*operator, source);
            match op {
                "+" => {
                    let lv = lower_uast_value_expr(arena, source, *l, depth + 1);
                    let rv = lower_uast_value_expr(arena, source, *r, depth + 1);
                    match (lv, rv) {
                        (ValueExpr::Unknown, ValueExpr::Unknown) => ValueExpr::Unknown,
                        (ValueExpr::Literal(mut a), ValueExpr::Literal(b)) => {
                            a.push_str(&b);
                            ValueExpr::Literal(a)
                        }
                        (a, b) => ValueExpr::Concat(Box::new(a), Box::new(b)),
                    }
                }
                "??" | "||" => {
                    let lv = lower_uast_value_expr(arena, source, *l, depth + 1);
                    let rv = lower_uast_value_expr(arena, source, *r, depth + 1);
                    match (lv, rv) {
                        (ValueExpr::Unknown, other) | (other, ValueExpr::Unknown) => other,
                        (a, b) => ValueExpr::Fallback(Box::new(a), Box::new(b)),
                    }
                }
                _ => ValueExpr::Unknown,
            }
        }

        NodePayload::ConditionalExpression {
            consequence: Some(c),
            alternative: Some(a),
            ..
        } => {
            let cv = lower_uast_value_expr(arena, source, *c, depth + 1);
            let av = lower_uast_value_expr(arena, source, *a, depth + 1);
            match (cv, av) {
                (ValueExpr::Unknown, other) | (other, ValueExpr::Unknown) => other,
                (x, y) if x == y => x,
                (x, y) => ValueExpr::Branch(Box::new(x), Box::new(y)),
            }
        }

        NodePayload::CollectionExpression { kind, elements } => {
            if !matches!(kind, CollectionSyntaxKind::Object | CollectionSyntaxKind::Map) {
                return ValueExpr::Unknown;
            }
            let mut entries: Vec<(String, ValueExpr)> = Vec::new();
            for &el in arena.children_of(*elements) {
                if entries.len() >= MAX_OBJECT_ENTRIES {
                    break;
                }
                let Some(en) = arena.get(el) else {
                    continue;
                };
                match &en.payload {
                    NodePayload::KeyValueExpression {
                        key,
                        value: Some(val_id),
                    } => {
                        let k = arena
                            .slice_trimmed(*key, source)
                            .trim_matches(|c| matches!(c, '"' | '\'' | '`'));
                        if !k.is_empty() {
                            let v = lower_uast_value_expr(arena, source, *val_id, depth + 1);
                            if !v.is_unknown() {
                                entries.push((k.to_owned(), v));
                            }
                        }
                    }
                    NodePayload::IdentifierExpression { name, .. } => {
                        // Shorthand object property `{ cdnBaseUrl }`
                        let k = arena.slice_trimmed(*name, source);
                        if !k.is_empty() {
                            entries.push((k.to_owned(), ValueExpr::Ident(k.to_owned())));
                        }
                    }
                    _ => {}
                }
            }
            if entries.is_empty() {
                ValueExpr::Unknown
            } else {
                ValueExpr::Object(entries)
            }
        }

        NodePayload::CallExpression {
            kind,
            callee,
            receiver,
            method,
            arguments,
            ..
        } => {
            let mut meth = arena.slice_trimmed(*method, source);
            if meth.is_empty()
                && let Some(cid) = callee
                && let Some(cn) = arena.get(*cid)
            {
                match &cn.payload {
                    NodePayload::IdentifierExpression { name, .. } => {
                        meth = arena.slice_trimmed(*name, source);
                    }
                    NodePayload::MemberAccessExpression { member, .. } => {
                        meth = arena.slice_trimmed(*member, source);
                    }
                    _ => {}
                }
            }
            let is_ctor = *kind == CallSyntaxKind::Constructor;
            let raw_args = arena.children_of(*arguments);
            let mut args: Vec<ValueExpr> = Vec::with_capacity(raw_args.len().min(MAX_CALL_ARGS));
            for &aid in raw_args.iter().take(MAX_CALL_ARGS) {
                args.push(lower_uast_value_expr(arena, source, aid, depth + 1));
            }
            if is_ctor && meth == "URL" && !args.is_empty() {
                let path = args.remove(0);
                let base = args.into_iter().next().filter(|b| !b.is_unknown());
                if !path.is_unknown() || base.is_some() {
                    return ValueExpr::NewUrl {
                        path: Box::new(path),
                        base: base.map(Box::new),
                    };
                }
                return ValueExpr::Unknown;
            }
            if meth.is_empty() {
                return ValueExpr::Unknown;
            }
            let recv_expr = lower_call_receiver(arena, source, *callee, *receiver, depth + 1);
            ValueExpr::Call {
                receiver: recv_expr.map(Box::new),
                callee: meth.to_owned(),
                args,
                is_ctor,
            }
        }

        _ => ValueExpr::Unknown,
    }
}

/// Lowers the receiver expression of a UAST [`NodePayload::CallExpression`].
pub fn lower_call_receiver(
    arena: &UastArena,
    source: &str,
    callee: Option<NodeId>,
    receiver_slice: SourceSlice,
    depth: usize,
) -> Option<ValueExpr> {
    if let Some(cid) = callee
        && let Some(cn) = arena.get(cid)
        && let NodePayload::MemberAccessExpression {
            object: Some(obj), ..
        } = &cn.payload
    {
        let lowered = lower_uast_value_expr(arena, source, *obj, depth + 1);
        if !lowered.is_unknown() {
            return Some(lowered);
        }
    }
    let raw_recv = arena.slice_trimmed(receiver_slice, source);
    if raw_recv.is_empty() {
        None
    } else {
        let parsed = ValueExpr::parse_dotted(raw_recv);
        (!parsed.is_unknown()).then_some(parsed)
    }
}

/// Expands destructuring patterns (`const { versionCheck, a: alias } = rhs`) into
/// per-variable `Member(rhs, prop)` bindings.
pub fn push_var_def_or_destructure(
    out: &mut Vec<(LocalNodeIdx, String, ValueExpr)>,
    enclosing: LocalNodeIdx,
    raw_name: &str,
    rhs: ValueExpr,
) {
    if rhs.is_unknown() {
        return;
    }
    let name = raw_name.trim();
    if name.is_empty() {
        return;
    }
    if let Some(inner) = name.strip_prefix('{').and_then(|s| s.strip_suffix('}')) {
        for part in inner.split(',') {
            let item = part.trim();
            if item.is_empty() || item.starts_with("...") {
                continue;
            }
            let (prop_part, local_part) = match item.split_once(':') {
                Some((k, v)) => (k.trim(), v.trim()),
                None => (item, item),
            };
            let prop = prop_part.split('=').next().unwrap_or(prop_part).trim();
            let local = local_part.split('=').next().unwrap_or(local_part).trim();
            if is_simple_ident(prop) && is_simple_ident(local) {
                out.push((
                    enclosing,
                    local.to_owned(),
                    ValueExpr::Member(Box::new(rhs.clone()), prop.to_owned()),
                ));
            }
        }
    } else if is_simple_ident(name) {
        out.push((enclosing, name.to_owned(), rhs));
    }
}

/// Returns `true` when a call site should be kept in [`LocalFileProvenance::call_sites`] for
/// demand-driven backward slicing (constructors, HTTP calls, or calls carrying URL/object/config args).
pub fn should_record_provenance_call(
    callee: &str,
    receiver: Option<&ValueExpr>,
    args: &[ValueExpr],
    is_ctor: bool,
) -> bool {
    if callee.is_empty() {
        return false;
    }
    if is_ctor {
        return args.iter().any(|a| !a.is_unknown());
    }
    if ce_semantics::lexicon::is_http_client_callee(callee) {
        return receiver.is_some() || args.iter().any(|a| !a.is_unknown());
    }
    args.iter().any(expr_is_provenance_interesting)
}

fn expr_is_provenance_interesting(expr: &ValueExpr) -> bool {
    match expr {
        ValueExpr::Object(_) | ValueExpr::NewUrl { .. } | ValueExpr::Template(_) => true,
        ValueExpr::Literal(s) => s.contains("://") || s.starts_with('/'),
        ValueExpr::Call { is_ctor, .. } => *is_ctor,
        ValueExpr::Branch(a, b) | ValueExpr::Fallback(a, b) | ValueExpr::Concat(a, b) => {
            expr_is_provenance_interesting(a) || expr_is_provenance_interesting(b)
        }
        _ => false,
    }
}

#[inline]
fn is_simple_ident(s: &str) -> bool {
    !s.is_empty()
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'$')
        && !s.as_bytes()[0].is_ascii_digit()
}

fn unquote_uast_literal(raw: &str) -> &str {
    let trimmed = raw.trim();
    let candidate = trimmed.trim_start_matches(['$', '@', 'f', 'F', 'r', 'R', 'b', 'B']);
    if candidate.len() >= 2 {
        let first = candidate.as_bytes()[0];
        let last = candidate.as_bytes()[candidate.len() - 1];
        if matches!(first, b'"' | b'\'' | b'`') && first == last {
            return &candidate[1..candidate.len() - 1];
        }
    }
    raw
}
