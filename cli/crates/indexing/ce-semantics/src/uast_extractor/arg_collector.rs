//! Universal UAST-based Layer 3 `AstValueResolver` and `Layer3SemanticArgumentCollector`
//! (ported from C# `AstValueResolver.cs` + `Layer3SemanticArgumentCollector.cs`).
//!
//! Operates purely on [`ce_uast::UastArena`] — zero language-specific CST code.

use ce_uast::{
    CollectionSyntaxKind, LiteralSyntaxKind, NodeId, NodePayload, UastArena,
};
use rustc_hash::FxHashMap;

use crate::ir::{CallSliceSignal, FnParamSignal, ParameterNature, ParsedFile};

const MAX_EVAL_DEPTH: u8 = 8;

/// File-scoped constant/initializer index built from `MemberDeclaration` and top-level
/// `VariableDeclaration` UAST nodes (mirrors `IndexFieldInitializers` + `IndexModuleVariables`),
/// plus optional intra-function local variable bindings for `BackwardParameterSlicer`.
#[derive(Default, Clone)]
pub struct UastValueEnv {
    /// `name -> resolved string value` for module-level variables, class fields/consts, and local constants.
    consts: FxHashMap<String, String>,
    /// `local_var_name -> raw RHS expression text` inside a function body so `const sql = "SELECT " + tbl; db.query(sql)`
    /// traces `sql` back to parameter `tbl`.
    local_exprs: FxHashMap<String, String>,
}

impl UastValueEnv {
    pub fn build(arena: &UastArena, root: NodeId, source: &str) -> Self {
        let mut env = Self::default();
        collect_env_nodes(arena, root, source, &mut env, 0);
        env
    }

    /// Creates a child environment scoped to a single function/lambda body, indexing local
    /// `VariableDeclaration` and `AssignmentExpression` bindings for constant folding and
    /// backward parameter slicing.
    pub fn with_function_body(&self, arena: &UastArena, body_id: NodeId, source: &str) -> Self {
        let mut scoped = self.clone();
        collect_local_body_bindings(arena, body_id, source, &mut scoped, 0);
        scoped
    }

    /// Evaluates a UAST expression into a compile-time string if resolvable through literals,
    /// constant identifiers, binary `+` concatenation, or interpolated strings.
    pub fn resolve_string(&self, arena: &UastArena, node_id: NodeId, source: &str) -> Option<String> {
        self.resolve_rec(arena, node_id, source, 0)
    }

    fn resolve_rec(
        &self,
        arena: &UastArena,
        node_id: NodeId,
        source: &str,
        depth: u8,
    ) -> Option<String> {
        if depth > MAX_EVAL_DEPTH {
            return None;
        }
        let node = arena.get(node_id)?;
        match &node.payload {
            NodePayload::ParenthesizedExpression { expression } => {
                expression.and_then(|e| self.resolve_rec(arena, e, source, depth + 1))
            }
            NodePayload::SyntaxList { items, .. } => {
                let slice = arena.children_of(*items);
                let raw_span = node.span.slice().as_trimmed(source);
                if slice.is_empty() {
                    return self.consts.get(raw_span).cloned();
                }
                if raw_span.contains("${") {
                    return None;
                }
                if slice.len() >= 2 && raw_span.contains('+') {
                    let mut parts = Vec::with_capacity(slice.len());
                    let mut all_ok = true;
                    for &cid in slice {
                        if let Some(s) = self.resolve_rec(arena, cid, source, depth + 1) {
                            parts.push(s);
                        } else {
                            all_ok = false;
                            break;
                        }
                    }
                    if all_ok && !parts.is_empty() {
                        return Some(parts.concat());
                    }
                }
                for &cid in slice {
                    if let Some(cn) = arena.get(cid)
                        && matches!(
                            cn.payload,
                            NodePayload::LiteralExpression { .. }
                                | NodePayload::BinaryExpression { .. }
                        )
                        && let Some(val) = self.resolve_rec(arena, cid, source, depth + 1)
                    {
                        return Some(val);
                    }
                }
                for &cid in slice.iter().rev() {
                    if let Some(val) = self.resolve_rec(arena, cid, source, depth + 1) {
                        return Some(val);
                    }
                }
                None
            }
            NodePayload::LiteralExpression {
                kind:
                    LiteralSyntaxKind::String
                    | LiteralSyntaxKind::RawString
                    | LiteralSyntaxKind::Char,
                value,
            } => Some(unquote_uast_literal(arena.slice_trimmed(*value, source)).to_owned()),
            NodePayload::IdentifierExpression { name, .. } => {
                let ident = arena.slice_trimmed(*name, source);
                self.consts.get(ident).cloned()
            }
            NodePayload::MemberAccessExpression { member, .. } => {
                let m = arena.slice_trimmed(*member, source);
                self.consts.get(m).cloned()
            }
            NodePayload::BinaryExpression {
                operator,
                left,
                right,
            } if arena.slice_trimmed(*operator, source) == "+" => {
                let l = left.and_then(|n| self.resolve_rec(arena, n, source, depth + 1))?;
                let r = right.and_then(|n| self.resolve_rec(arena, n, source, depth + 1))?;
                let mut combined = String::with_capacity(l.len() + r.len());
                combined.push_str(&l);
                combined.push_str(&r);
                Some(combined)
            }
            NodePayload::InterpolatedStringExpression { parts } => {
                let mut out = String::new();
                for &part_id in arena.children_of(*parts) {
                    if let Some(pn) = arena.get(part_id)
                        && let NodePayload::LiteralExpression {
                            kind:
                                LiteralSyntaxKind::String
                                | LiteralSyntaxKind::RawString
                                | LiteralSyntaxKind::Char,
                            value,
                        } = &pn.payload
                    {
                        let raw = arena.slice_str(*value, source);
                        let unq = unquote_uast_literal_slice(raw);
                        if unq == "{{" {
                            out.push('{');
                        } else if unq == "}}" {
                            out.push('}');
                        } else if unq.contains("{{") || unq.contains("}}") {
                            out.push_str(&unq.replace("{{", "{").replace("}}", "}"));
                        } else {
                            out.push_str(unq);
                        }
                    } else if let Some(s) = self.resolve_rec(arena, part_id, source, depth + 1) {
                        out.push_str(&s);
                    } else if let Some(pn) = arena.get(part_id) {
                        out.push_str(pn.span.slice().as_str(source));
                    }
                }
                if out.is_empty() { None } else { Some(out) }
            }
            _ => None,
        }
    }
}

fn collect_env_nodes(
    arena: &UastArena,
    node_id: NodeId,
    source: &str,
    env: &mut UastValueEnv,
    depth: u8,
) {
    if depth > 6 {
        return;
    }
    let Some(node) = arena.get(node_id) else {
        return;
    };
    match &node.payload {
        NodePayload::MemberDeclaration {
            name, initializer, ..
        }
        | NodePayload::VariableDeclaration {
            name, initializer, ..
        } => {
            let var_name = arena.slice_trimmed(*name, source);
            if !var_name.is_empty()
                && let Some(init_id) = initializer
                && let Some(val) = env.resolve_string(arena, *init_id, source)
                && !val.is_empty()
                && val.len() <= 512
            {
                env.consts.entry(var_name.to_owned()).or_insert(val);
                return;
            }
        }
        NodePayload::FunctionDeclaration { .. } | NodePayload::LambdaExpression { .. } => {
            // Only index file/type-level fields and module constants.
            return;
        }
        _ => {}
    }
    let mut kids = Vec::new();
    arena.visit_direct_children(node_id, |c| kids.push(c));
    for c in kids {
        collect_env_nodes(arena, c, source, env, depth + 1);
    }
}

fn collect_local_body_bindings(
    arena: &UastArena,
    node_id: NodeId,
    source: &str,
    env: &mut UastValueEnv,
    depth: u8,
) {
    if depth > 12 {
        return;
    }
    let Some(node) = arena.get(node_id) else {
        return;
    };
    match &node.payload {
        NodePayload::VariableDeclaration {
            name,
            initializer: Some(init_id),
            ..
        } => {
            let vname = arena.slice_trimmed(*name, source);
            if !vname.is_empty() {
                if let Some(init_n) = arena.get(*init_id) {
                    let rhs_raw = init_n.span.slice().as_trimmed(source);
                    if !rhs_raw.is_empty() && rhs_raw.len() <= 320 {
                        env.local_exprs
                            .entry(vname.to_owned())
                            .or_insert_with(|| rhs_raw.to_owned());
                    }
                }
                if let Some(val) = env.resolve_string(arena, *init_id, source)
                    && !val.is_empty()
                    && val.len() <= 512
                {
                    env.consts.insert(vname.to_owned(), val);
                }
            }
        }
        NodePayload::AssignmentExpression {
            left: Some(lhs_id),
            right: Some(rhs_id),
            ..
        } => {
            if let (Some(ln), Some(rn)) = (arena.get(*lhs_id), arena.get(*rhs_id)) {
                let lhs = ln.span.slice().as_trimmed(source);
                let rhs_raw = rn.span.slice().as_trimmed(source);
                let is_ident = !lhs.is_empty()
                    && lhs
                        .chars()
                        .all(|c| c.is_ascii_alphanumeric() || c == '_');
                if is_ident && !rhs_raw.is_empty() && rhs_raw.len() <= 320 {
                    let prev = env.local_exprs.remove(lhs);
                    let combined = match prev {
                        Some(mut p) => {
                            p.push(' ');
                            p.push_str(rhs_raw);
                            p
                        }
                        None => rhs_raw.to_owned(),
                    };
                    env.local_exprs.insert(lhs.to_owned(), combined);
                    if let Some(val) = env.resolve_string(arena, *rhs_id, source)
                        && !val.is_empty()
                        && val.len() <= 512
                    {
                        env.consts.insert(lhs.to_owned(), val);
                    }
                }
            }
        }
        _ => {}
    }
    let mut kids = Vec::new();
    arena.visit_direct_children(node_id, |c| kids.push(c));
    for c in kids {
        collect_local_body_bindings(arena, c, source, env, depth + 1);
    }
}

/// Flattens `SyntaxList` list wrappers (`(...)`) inside a `NodeRange` (e.g. `formal_parameters`
/// or `arguments` list nodes produced by file-level CST -> UAST converters), while preserving
/// expression `SyntaxList` nodes such as `a + b` or `string` literals intact.
pub fn collect_flat_children(
    arena: &UastArena,
    range: ce_uast::NodeRange,
    source: &str,
    out: &mut Vec<NodeId>,
) {
    for &id in arena.children_of(range) {
        if let Some(node) = arena.get(id)
            && let NodePayload::SyntaxList { items, .. } = &node.payload
        {
            let raw = node.span.slice().as_trimmed(source);
            if raw.starts_with('(') {
                collect_flat_children(arena, *items, source, out);
            } else {
                out.push(id);
            }
        } else {
            out.push(id);
        }
    }
}

/// Collects `CallSliceSignal`s from a UAST `CallExpression` (positional args + object-literal
/// option keys) and links them to the enclosing function's `FnParamSignal`s.
#[allow(clippy::too_many_arguments)]
pub fn collect_call_slices_uast(
    arena: &UastArena,
    arguments: ce_uast::NodeRange,
    callee: &str,
    method_name: &str,
    caller_id: &str,
    source: &str,
    is_test: bool,
    env: &UastValueEnv,
    pf: &mut ParsedFile,
) {
    if is_test {
        return;
    }
    let mut flat_args = Vec::new();
    collect_flat_children(arena, arguments, source, &mut flat_args);
    // In file-level UAST, `CallExpression.arguments` may include the callee expression as child 0;
    // skip leading callee identifier/member-access when followed by `Argument` or expression args.
    let start_offset = if flat_args.len() > 1
        && arena
            .get(flat_args[0])
            .is_some_and(|n| n.span.slice().as_trimmed(source) == callee)
    {
        1
    } else {
        0
    };
    for (idx, &arg_id) in flat_args[start_offset..].iter().enumerate() {
        if idx >= 6 {
            break;
        }
        let Some(arg_node) = arena.get(arg_id) else {
            continue;
        };
        let expr_id = match &arg_node.payload {
            NodePayload::Argument {
                expression: Some(e),
                ..
            } => *e,
            _ => arg_id,
        };
        let Some(expr_node) = arena.get(expr_id) else {
            continue;
        };

        // Handle options-object literal arguments (`{ url: ..., sql: ..., text: ..., topic: ... }`).
        if let NodePayload::CollectionExpression {
            kind: CollectionSyntaxKind::Object | CollectionSyntaxKind::Map,
            elements,
        } = &expr_node.payload
        {
            for &elem_id in arena.children_of(*elements) {
                let Some(elem) = arena.get(elem_id) else {
                    continue;
                };
                if let NodePayload::KeyValueExpression {
                    key,
                    value: Some(val_id),
                } = &elem.payload
                {
                    let key_str = unquote_uast_literal(arena.slice_trimmed(*key, source));
                    if let Some(prop_nature) = pf
                        .semantic_profile
                        .resolve_object_property_nature(callee, key_str)
                    {
                        record_uast_slice(
                            arena,
                            *val_id,
                            caller_id,
                            callee,
                            key_str,
                            idx,
                            Some(prop_nature),
                            source,
                            env,
                            pf,
                        );
                    }
                }
            }
            continue;
        }

        let direct_nature = pf
            .semantic_profile
            .resolve_parameter_nature(callee, idx as u32)
            .or_else(|| {
                pf.semantic_profile
                    .resolve_parameter_nature(method_name, idx as u32)
            });
        record_uast_slice(
            arena,
            expr_id,
            caller_id,
            callee,
            method_name,
            idx,
            direct_nature,
            source,
            env,
            pf,
        );
    }
}

/// Collects a `CallSliceSignal` from a UAST `AssignmentExpression` (`cmd.CommandText = sql;`).
#[allow(clippy::too_many_arguments)]
pub fn collect_assignment_slice_uast(
    arena: &UastArena,
    left: NodeId,
    right: NodeId,
    caller_id: &str,
    source: &str,
    is_test: bool,
    env: &UastValueEnv,
    pf: &mut ParsedFile,
) {
    if is_test {
        return;
    }
    let Some(lhs_node) = arena.get(left) else {
        return;
    };
    let lhs_text = lhs_node.span.slice().as_trimmed(source);
    let Some((_, prop_name)) = lhs_text.rsplit_once('.') else {
        return;
    };
    if let Some(nature) = pf
        .semantic_profile
        .resolve_object_property_nature("", prop_name)
    {
        record_uast_slice(
            arena,
            right,
            caller_id,
            lhs_text,
            prop_name,
            0,
            Some(nature),
            source,
            env,
            pf,
        );
    }
}

#[allow(clippy::too_many_arguments)]
fn record_uast_slice(
    arena: &UastArena,
    expr_id: NodeId,
    caller_id: &str,
    callee: &str,
    method_name: &str,
    arg_index: usize,
    direct_nature: Option<ParameterNature>,
    source: &str,
    env: &UastValueEnv,
    pf: &mut ParsedFile,
) {
    let Some(expr_node) = arena.get(expr_id) else {
        return;
    };
    let raw_expr = expr_node.span.slice().as_trimmed(source);
    let max_len = if direct_nature.is_some() { 16_384 } else { 256 };
    if raw_expr.is_empty() || raw_expr.len() > max_len {
        return;
    }
    let (line, col) = expr_node.span.start_pos_1based();
    let referenced_param_index = link_referenced_param(
        &mut pf.fn_params,
        caller_id,
        raw_expr,
        &env.local_exprs,
        direct_nature,
        callee,
    );

    let resolved = env.resolve_string(arena, expr_id, source);
    if direct_nature.is_none() && referenced_param_index.is_none() && resolved.is_none() {
        let is_simple_ident = raw_expr
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_');
        if !is_simple_ident {
            return;
        }
    }

    let final_expr = resolved.unwrap_or_else(|| raw_expr.to_owned());
    // Deduplicate or upgrade existing slice at the same `(caller_id, line, arg_index, method_name)` in O(1).
    if let Some(bucket) = pf.call_slice_by_line.get(&(line, arg_index)) {
        for &idx in bucket {
            if let Some(existing) = pf.call_slices.get_mut(idx)
                && existing.caller_id == caller_id
                && existing.method_name == method_name
            {
                if existing.nature.is_none() && direct_nature.is_some() {
                    existing.nature = direct_nature;
                }
                if existing.referenced_param_index.is_none() && referenced_param_index.is_some() {
                    existing.referenced_param_index = referenced_param_index;
                }
                if existing.raw_expr == raw_expr && final_expr != raw_expr {
                    existing.raw_expr = final_expr;
                }
                return;
            }
        }
    }

    let slice_idx = pf.call_slices.len();
    pf.call_slices.push(CallSliceSignal {
        caller_id: caller_id.to_owned(),
        file_path: pf.file_path.clone(),
        callee: callee.to_owned(),
        method_name: method_name.to_owned(),
        arg_index,
        raw_expr: final_expr,
        referenced_param_index,
        line,
        col,
        is_test: false,
        nature: direct_nature,
    });
    pf.call_slice_by_line
        .entry((line, arg_index))
        .or_default()
        .push(slice_idx);
}

fn expr_mentions_ident(
    expr: &str,
    target_param: &str,
    local_exprs: &FxHashMap<String, String>,
    depth: u8,
) -> bool {
    if depth > 3 {
        return false;
    }
    let bytes = expr.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        if !(bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
            i += 1;
            continue;
        }
        let start = i;
        while i < bytes.len() && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
            i += 1;
        }
        // Skip member property access (`obj.prop` or `param.field`) and opaque calls (`fn(...)`),
        // including everything inside the balanced `(...)` argument list so parameters passed to
        // helper calls (`path.join(dir, ...)`, `getHubUrl(env)`) don't false-color the caller.
        if start > 0 && bytes[start - 1] == b'.' {
            continue;
        }
        let next_idx = if i < bytes.len() && bytes[i] == b'?' { i + 1 } else { i };
        if next_idx < bytes.len() && bytes[next_idx] == b'(' {
            i = skip_balanced_parens(bytes, next_idx);
            continue;
        }
        if next_idx < bytes.len() && bytes[next_idx] == b'.' {
            i = skip_member_chain_and_calls(bytes, next_idx);
            continue;
        }
        let tok = &expr[start..i];
        if tok == target_param {
            return true;
        }
        if let Some(rhs) = local_exprs.get(tok)
            && rhs != expr
            && expr_mentions_ident(rhs, target_param, local_exprs, depth + 1)
        {
            return true;
        }
    }
    false
}

fn skip_balanced_parens(bytes: &[u8], open_idx: usize) -> usize {
    let mut depth = 0usize;
    let mut j = open_idx;
    while j < bytes.len() {
        match bytes[j] {
            b'(' => depth += 1,
            b')' => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    return j + 1;
                }
            }
            b'\'' | b'"' | b'`' => {
                let q = bytes[j];
                j += 1;
                while j < bytes.len() {
                    if bytes[j] == b'\\' {
                        j += 2;
                        continue;
                    }
                    if bytes[j] == q {
                        break;
                    }
                    j += 1;
                }
            }
            _ => {}
        }
        j += 1;
    }
    bytes.len()
}

fn skip_member_chain_and_calls(bytes: &[u8], mut j: usize) -> usize {
    while j < bytes.len() {
        if bytes[j] == b'?' && j + 1 < bytes.len() && bytes[j + 1] == b'.' {
            j += 2;
        } else if bytes[j] == b'.' {
            j += 1;
        } else if bytes[j] == b'(' {
            j = skip_balanced_parens(bytes, j);
            continue;
        } else {
            break;
        }
        while j < bytes.len() && (bytes[j].is_ascii_alphanumeric() || bytes[j] == b'_') {
            j += 1;
        }
    }
    j
}

fn link_referenced_param(
    fn_params: &mut [FnParamSignal],
    caller_id: &str,
    expr: &str,
    local_exprs: &FxHashMap<String, String>,
    direct_nature: Option<ParameterNature>,
    callee: &str,
) -> Option<usize> {
    let mut matched_idx = None;
    for p in fn_params.iter_mut() {
        if p.fn_id != caller_id {
            continue;
        }
        if !p.name.is_empty() && expr_mentions_ident(expr, &p.name, local_exprs, 0) {
            if matched_idx.is_none() {
                matched_idx = Some(p.index);
            }
            if let Some(nat) = direct_nature
                && p.nature.is_none()
            {
                p.nature = Some(nat);
                p.sink_callee = Some(callee.to_owned());
            }
        }
    }
    matched_idx
}

/// Strips surrounding quotes (`"..."`, `'...'`, `` `...` ``) and optional raw/byte prefixes.
pub fn unquote_uast_literal(raw: &str) -> &str {
    unquote_uast_literal_slice(raw.trim())
}

fn unquote_uast_literal_slice(s: &str) -> &str {
    if s.len() >= 6 && ((s.starts_with("\"\"\"") && s.ends_with("\"\"\"")) || (s.starts_with("'''") && s.ends_with("'''"))) {
        return &s[3..s.len() - 3];
    }
    let s = s.trim_start_matches(['$', '@']);
    if s.len() >= 2
        && ((s.starts_with('"') && s.ends_with('"'))
            || (s.starts_with('\'') && s.ends_with('\''))
            || (s.starts_with('`') && s.ends_with('`')))
    {
        return &s[1..s.len() - 1];
    }
    s
}
