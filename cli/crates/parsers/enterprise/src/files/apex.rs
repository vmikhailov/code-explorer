//! Pure UAST Salesforce Apex parser (`.cls`, `.trigger`) — zero `std::fs`.
//!
//! Extracts:
//! - `@RestResource(urlMapping='/...')`, `@HttpGet`, `@HttpPost`, `@HttpPut`, `@HttpDelete`,
//!   `@HttpPatch`, `@AuraEnabled`, `@InvocableMethod`, `@IsTest`, `@Future`, `@Schedulable` -> `Annotation`
//! - `class` / `interface` / `enum` (`extends`, `implements`) -> `TypeDeclaration` + `BaseTypeClause`
//! - `trigger Name on SObject (before insert, ...)` -> `TypeDeclaration` with `apex:trigger(SObject)`
//! - Methods, fields, calls (`HttpRequest.setEndpoint`, `Database.*`, `EventBus.publish`, etc.)
//! - Inline SOQL `[SELECT ... FROM SObject ...]` -> `SqlStatement` (automatic `Table` + `Query` lineage!)
//! - DML statements (`insert`/`update`/`upsert`/`delete`/`merge`) -> `CallExpression(dml.<op>)`

use ce_parser_sdk::{FileParser, ParseContext, ParseResult, ParserId, is_test_file_path, line_span};
use ce_uast::{
    CallSyntaxKind, CallValueSemantics, FunctionSyntaxKind, LiteralSyntaxKind, NodeId, NodePayload,
    NodeRange, SourceSlice, SqlOperationKind, SyntaxModifiers, TextSpan, TypeRefKind,
    TypeSyntaxKind, UastArena,
};

pub const ID: ParserId = ParserId("apex");

#[derive(Debug, Default, Clone, Copy)]
pub struct ApexParser;

impl FileParser for ApexParser {
    #[inline]
    fn id(&self) -> ParserId {
        ID
    }

    #[inline]
    fn extensions(&self) -> &'static [&'static str] {
        &["cls", "trigger"]
    }

    fn is_test_file(&self, rel_path: &str) -> bool {
        let lower = rel_path.replace('\\', "/").to_ascii_lowercase();
        let fname = lower.rsplit('/').next().unwrap_or(&lower);
        fname.ends_with("test.cls") || fname.ends_with("tests.cls") || is_test_file_path(rel_path)
    }

    #[inline]
    fn runtime_family(&self) -> u8 {
        5
    }

    #[inline]
    fn supports_live_uast_hooks(&self) -> bool {
        true
    }

    fn parse_to_uast(&self, ctx: &ParseContext<'_>) -> ParseResult<(UastArena, NodeId)> {
        Ok(parse_apex(ctx.source))
    }
}

struct ActiveType {
    name: String,
    kind: TypeSyntaxKind,
    span: TextSpan,
    anns: Vec<NodeId>,
    bases: Vec<NodeId>,
    members: Vec<NodeId>,
    enter_depth: i32,
}

struct ActiveMethod {
    name: String,
    span: TextSpan,
    anns: Vec<NodeId>,
    stmts: Vec<NodeId>,
    enter_depth: i32,
}

fn parse_apex(source: &str) -> (UastArena, NodeId) {
    let mut arena = UastArena::with_capacity((source.len() / 48).max(32));
    let mut doc_children = Vec::new();
    let mut pending_anns: Vec<NodeId> = Vec::new();
    let mut active_type: Option<ActiveType> = None;
    let mut active_method: Option<ActiveMethod> = None;
    let mut brace_depth = 0i32;
    let mut in_block_comment = false;
    let mut byte_off = 0usize;

    for (idx, raw_line) in source.split_inclusive('\n').enumerate() {
        let line0 = idx as u32;
        let span = line_span(byte_off, byte_off + raw_line.len(), line0);
        byte_off += raw_line.len();
        let cleaned = strip_c_comments(raw_line, &mut in_block_comment);
        let code = cleaned.trim();
        if code.is_empty() {
            continue;
        }

        // Annotations: `@RestResource(urlMapping='/orders/*')`, `@HttpGet`, `@IsTest`, ...
        if code.starts_with('@') {
            parse_apex_annotations(code, span, &mut arena, &mut pending_anns);
            // If there's code on the same line after annotation (e.g. `@AuraEnabled public static ...`), continue below
            let remainder = strip_leading_annotations(code);
            if remainder.is_empty() {
                continue;
            }
            process_apex_line(
                remainder,
                span,
                &mut arena,
                &mut pending_anns,
                &mut active_type,
                &mut active_method,
                &mut brace_depth,
                &mut doc_children,
            );
            continue;
        }

        process_apex_line(
            code,
            span,
            &mut arena,
            &mut pending_anns,
            &mut active_type,
            &mut active_method,
            &mut brace_depth,
            &mut doc_children,
        );
    }

    if let Some(m) = active_method.take() {
        let fid = finish_method(&mut arena, m);
        if let Some(ref mut t) = active_type {
            t.members.push(fid);
        } else {
            doc_children.push(fid);
        }
    }
    if let Some(t) = active_type.take() {
        doc_children.push(finish_type(&mut arena, t));
    }

    let children = arena.push_children(&doc_children);
    let doc_span = TextSpan {
        start_byte: 0,
        end_byte: source.len() as u32,
        start_line: 0,
        start_col: 0,
        end_line: source.lines().count().saturating_sub(1) as u32,
        end_col: 0,
    };
    let root = arena.alloc(doc_span, NodePayload::Document { children });
    arena.set_parents(children, root);
    arena.root = Some(root);
    (arena, root)
}

#[allow(clippy::too_many_arguments)]
fn process_apex_line(
    code: &str,
    span: TextSpan,
    arena: &mut UastArena,
    pending_anns: &mut Vec<NodeId>,
    active_type: &mut Option<ActiveType>,
    active_method: &mut Option<ActiveMethod>,
    brace_depth: &mut i32,
    doc_children: &mut Vec<NodeId>,
) {
    let delta = brace_delta(code);

    // 1. Trigger declaration: `trigger OrderTrigger on Order (before insert, after update) {`
    if active_type.is_none()
        && let Some((tname, sobject)) = parse_apex_trigger(code)
    {
        let mut anns = std::mem::take(pending_anns);
        anns.push(make_tag_ann(arena, span, "apex:trigger", &[sobject]));
        let enter_depth = *brace_depth;
        *brace_depth += delta;
        *active_type = Some(ActiveType {
            name: tname.to_owned(),
            kind: TypeSyntaxKind::Class,
            span,
            anns,
            bases: Vec::new(),
            members: Vec::new(),
            enter_depth,
        });
        return;
    }

    // 2. Class / interface / enum declaration
    if active_type.is_none()
        && let Some((tname, kind, base_names)) = parse_apex_type_decl(code)
    {
        let anns = std::mem::take(pending_anns);
        let mut bases = Vec::new();
        for b in base_names {
            let bs = arena.intern_str(b);
            let tref = arena.alloc(
                span,
                NodePayload::TypeReference {
                    kind: TypeRefKind::Named,
                    name: bs,
                    type_args: NodeRange::EMPTY,
                },
            );
            let btc = arena.alloc(
                span,
                NodePayload::BaseTypeClause {
                    type_ref: tref,
                    is_interface: false,
                },
            );
            arena.set_parent(tref, btc);
            bases.push(btc);
        }
        let enter_depth = *brace_depth;
        *brace_depth += delta;
        *active_type = Some(ActiveType {
            name: tname.to_owned(),
            kind,
            span,
            anns,
            bases,
            members: Vec::new(),
            enter_depth,
        });
        return;
    }

    // 3. Method declaration directly inside a class/interface
    if let Some(t) = active_type
        && active_method.is_none()
        && *brace_depth == t.enter_depth + 1
        && let Some(mname) = parse_apex_method_decl(code)
    {
        let anns = std::mem::take(pending_anns);
        let enter_depth = *brace_depth;
        *brace_depth += delta;
        let mut stmts = Vec::new();
        collect_apex_body_signals(code, span, arena, &mut stmts);
        if !code.contains('{') || *brace_depth <= enter_depth {
            let m = ActiveMethod {
                name: mname.to_owned(),
                span,
                anns,
                stmts,
                enter_depth,
            };
            let fid = finish_method(arena, m);
            if let Some(tm) = active_type {
                tm.members.push(fid);
            }
        } else {
            *active_method = Some(ActiveMethod {
                name: mname.to_owned(),
                span,
                anns,
                stmts,
                enter_depth,
            });
        }
        return;
    }

    // 4. Body statements (SOQL `[SELECT ...]`, DML, HTTP / method calls)
    let mut signals = Vec::new();
    collect_apex_body_signals(code, span, arena, &mut signals);
    *brace_depth += delta;

    if let Some(m) = active_method {
        m.span.end_byte = span.end_byte;
        m.span.end_line = span.end_line;
        m.stmts.extend(signals);
        if *brace_depth <= m.enter_depth {
            let finished = active_method.take();
            if let Some(fm) = finished {
                let fid = finish_method(arena, fm);
                if let Some(t) = active_type {
                    t.members.push(fid);
                } else {
                    doc_children.push(fid);
                }
            }
        }
    } else if let Some(t) = active_type {
        t.span.end_byte = span.end_byte;
        t.span.end_line = span.end_line;
        t.members.extend(signals);
        if *brace_depth <= t.enter_depth {
            let finished = active_type.take();
            if let Some(ft) = finished {
                doc_children.push(finish_type(arena, ft));
            }
        }
    } else {
        doc_children.extend(signals);
    }
}

fn finish_method(arena: &mut UastArena, m: ActiveMethod) -> NodeId {
    let ns = arena.intern_str(&m.name);
    let ann_range = arena.push_children(&m.anns);
    let body_id = if m.stmts.is_empty() {
        None
    } else {
        let range = arena.push_children(&m.stmts);
        let blk = arena.alloc(
            m.span,
            NodePayload::BlockStatement {
                statements: range,
                has_comment: false,
            },
        );
        arena.set_parents(range, blk);
        Some(blk)
    };
    let fid = arena.alloc(
        m.span,
        NodePayload::FunctionDeclaration {
            kind: FunctionSyntaxKind::Method,
            name: ns,
            receiver_type: SourceSlice::EMPTY,
            modifiers: SyntaxModifiers::PUBLIC,
            annotations: ann_range,
            parameters: NodeRange::EMPTY,
            return_type: None,
            body: body_id,
        },
    );
    arena.set_parents(ann_range, fid);
    if let Some(b) = body_id {
        arena.set_parent(b, fid);
    }
    fid
}

fn finish_type(arena: &mut UastArena, t: ActiveType) -> NodeId {
    let ns = arena.intern_str(&t.name);
    let ann_range = arena.push_children(&t.anns);
    let base_range = arena.push_children(&t.bases);
    let mem_range = arena.push_children(&t.members);
    let tid = arena.alloc(
        t.span,
        NodePayload::TypeDeclaration {
            kind: t.kind,
            name: ns,
            modifiers: SyntaxModifiers::PUBLIC,
            annotations: ann_range,
            base_types: base_range,
            members: mem_range,
        },
    );
    arena.set_parents(ann_range, tid);
    arena.set_parents(base_range, tid);
    arena.set_parents(mem_range, tid);
    tid
}

fn collect_apex_body_signals(
    code: &str,
    span: TextSpan,
    arena: &mut UastArena,
    out: &mut Vec<NodeId>,
) {
    // 1. Inline SOQL: `[SELECT Id, Name FROM Account WHERE ...]`
    let mut cursor = 0usize;
    while let Some(rel) = code[cursor..].find('[') {
        let open = cursor + rel;
        let Some(close_rel) = code[open + 1..].find(']') else {
            break;
        };
        let inner = code[open + 1..open + 1 + close_rel].trim();
        let up = inner.to_ascii_uppercase();
        if up.starts_with("SELECT ") && up.contains(" FROM ") {
            let sql_s = arena.intern_str(inner);
            out.push(arena.alloc(
                span,
                NodePayload::SqlStatement {
                    operation: SqlOperationKind::Select,
                    raw_sql: sql_s,
                },
            ));
        }
        cursor = open + 1 + close_rel + 1;
    }

    // 2. Apex DML statements (`insert accts;`, `update order;`, `upsert records;`, `delete items;`)
    let low = code.to_ascii_lowercase();
    for dml in ["insert ", "update ", "upsert ", "delete ", "merge "] {
        if low.starts_with(dml) {
            let op = dml.trim();
            let target = code[dml.len()..]
                .split([';', ' ', '\t'])
                .next()
                .unwrap_or("")
                .trim();
            let recv = arena.intern_str("Database");
            let meth = arena.intern_str(op);
            let mut arg_ids = Vec::new();
            if !target.is_empty() {
                let ts = arena.intern_str(target);
                let lit = arena.alloc(
                    span,
                    NodePayload::LiteralExpression {
                        kind: LiteralSyntaxKind::String,
                        value: ts,
                    },
                );
                let arg = arena.alloc(
                    span,
                    NodePayload::Argument {
                        name: SourceSlice::EMPTY,
                        expression: Some(lit),
                    },
                );
                arena.set_parent(lit, arg);
                arg_ids.push(arg);
            }
            let args = arena.push_children(&arg_ids);
            let call = arena.alloc(
                span,
                NodePayload::CallExpression {
                    kind: CallSyntaxKind::Method,
                    semantics: CallValueSemantics::None,
                    callee: None,
                    receiver: recv,
                    method: meth,
                    arguments: args,
                },
            );
            arena.set_parents(args, call);
            out.push(call);
            break;
        }
    }

    // 3. Regular calls (`req.setEndpoint('https://...')`, `EventBus.publish(...)`, `Helper.run()`)
    let bytes = code.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'\'' {
            i += 1;
            while i < bytes.len() && bytes[i] != b'\'' {
                if bytes[i] == b'\\' {
                    i += 1;
                }
                i += 1;
            }
            i = (i + 1).min(bytes.len());
            continue;
        }
        if bytes[i].is_ascii_alphabetic() || bytes[i] == b'_' {
            let start = i;
            while i < bytes.len()
                && (bytes[i].is_ascii_alphanumeric() || matches!(bytes[i], b'_' | b'.'))
            {
                i += 1;
            }
            let ident = &code[start..i];
            if i < bytes.len()
                && bytes[i] == b'('
                && !matches!(
                    ident.to_ascii_lowercase().as_str(),
                    "if" | "for" | "while" | "switch" | "catch" | "return"
                )
            {
                let (recv, meth) = match ident.rsplit_once('.') {
                    Some((r, m)) => (r, m),
                    None => ("", ident),
                };
                let mut arg_ids = Vec::new();
                if let Some(q) = first_single_quoted(&code[i + 1..]) {
                    let vs = arena.intern_str(q);
                    let lit = arena.alloc(
                        span,
                        NodePayload::LiteralExpression {
                            kind: LiteralSyntaxKind::String,
                            value: vs,
                        },
                    );
                    let arg = arena.alloc(
                        span,
                        NodePayload::Argument {
                            name: SourceSlice::EMPTY,
                            expression: Some(lit),
                        },
                    );
                    arena.set_parent(lit, arg);
                    arg_ids.push(arg);
                }
                let args = arena.push_children(&arg_ids);
                let r_s = if recv.is_empty() {
                    SourceSlice::EMPTY
                } else {
                    arena.intern_str(recv)
                };
                let m_s = arena.intern_str(meth);
                let call = arena.alloc(
                    span,
                    NodePayload::CallExpression {
                        kind: if recv.is_empty() {
                            CallSyntaxKind::Function
                        } else {
                            CallSyntaxKind::Method
                        },
                        semantics: CallValueSemantics::None,
                        callee: None,
                        receiver: r_s,
                        method: m_s,
                        arguments: args,
                    },
                );
                arena.set_parents(args, call);
                out.push(call);
            }
            continue;
        }
        i += 1;
    }
}

fn make_tag_ann(arena: &mut UastArena, span: TextSpan, tag: &str, args: &[&str]) -> NodeId {
    let mut arg_ids = Vec::with_capacity(args.len());
    for &a in args {
        let s = arena.intern_str(a);
        arg_ids.push(arena.alloc(
            span,
            NodePayload::LiteralExpression {
                kind: LiteralSyntaxKind::String,
                value: s,
            },
        ));
    }
    let range = arena.push_children(&arg_ids);
    let ts = arena.intern_str(tag);
    let ann = arena.alloc(
        span,
        NodePayload::Annotation {
            name: ts,
            arguments: range,
        },
    );
    arena.set_parents(range, ann);
    ann
}

fn parse_apex_annotations(code: &str, span: TextSpan, arena: &mut UastArena, out: &mut Vec<NodeId>) {
    let mut rest = code.trim();
    while let Some(after_at) = rest.strip_prefix('@') {
        let name_end = after_at
            .find(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
            .unwrap_or(after_at.len());
        let name = &after_at[..name_end];
        if name.is_empty() {
            break;
        }
        let tail = &after_at[name_end..];
        let (arg_val, next_rest) = if let Some(after_open) = tail.strip_prefix('(') {
            if let Some(close) = after_open.find(')') {
                let inner = &after_open[..close];
                let q = first_single_quoted(inner).unwrap_or("");
                (q, after_open[close + 1..].trim())
            } else {
                ("", "")
            }
        } else {
            ("", tail.trim())
        };
        if arg_val.is_empty() {
            out.push(make_tag_ann(arena, span, name, &[]));
        } else {
            out.push(make_tag_ann(arena, span, name, &[arg_val]));
        }
        rest = next_rest;
    }
}

fn strip_leading_annotations(mut code: &str) -> &str {
    loop {
        code = code.trim();
        let Some(after_at) = code.strip_prefix('@') else {
            return code;
        };
        let name_end = after_at
            .find(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
            .unwrap_or(after_at.len());
        let tail = &after_at[name_end..];
        if let Some(after_open) = tail.strip_prefix('(') {
            if let Some(close) = after_open.find(')') {
                code = &after_open[close + 1..];
            } else {
                return "";
            }
        } else {
            code = tail;
        }
    }
}

fn parse_apex_trigger(code: &str) -> Option<(&str, &str)> {
    let low = code.to_ascii_lowercase();
    if !low.starts_with("trigger ") {
        return None;
    }
    let words: Vec<&str> = code.split_whitespace().collect();
    // `trigger OrderTrigger on Order (...)`
    if words.len() >= 4 && words[2].eq_ignore_ascii_case("on") {
        let sobject = words[3].split('(').next().unwrap_or(words[3]);
        return Some((words[1], sobject));
    }
    None
}

fn parse_apex_type_decl(code: &str) -> Option<(&str, TypeSyntaxKind, Vec<&str>)> {
    let words: Vec<&str> = code.split_whitespace().collect();
    for (idx, w) in words.iter().enumerate() {
        let kind = match w.to_ascii_lowercase().as_str() {
            "class" => TypeSyntaxKind::Class,
            "interface" => TypeSyntaxKind::Interface,
            "enum" => TypeSyntaxKind::Enum,
            _ => continue,
        };
        let name = words
            .get(idx + 1)?
            .split(['{', '<', ' '])
            .next()
            .unwrap_or("");
        if name.is_empty() {
            return None;
        }
        let mut bases = Vec::new();
        let mut i = idx + 2;
        while i < words.len() {
            let kw = words[i].to_ascii_lowercase();
            if kw == "extends" || kw == "implements" {
                i += 1;
                while i < words.len() {
                    let tok = words[i];
                    if tok.starts_with('{')
                        || tok.eq_ignore_ascii_case("extends")
                        || tok.eq_ignore_ascii_case("implements")
                    {
                        break;
                    }
                    let clean = tok.trim_end_matches([',', '{']);
                    if !clean.is_empty() {
                        bases.push(clean);
                    }
                    i += 1;
                }
            } else {
                i += 1;
            }
        }
        return Some((name, kind, bases));
    }
    None
}

fn parse_apex_method_decl(code: &str) -> Option<&str> {
    let open_p = code.find('(')?;
    let before = code[..open_p].trim();
    if before.contains('=') {
        return None;
    }
    let name = before.split_whitespace().last()?;
    let low = name.to_ascii_lowercase();
    if matches!(
        low.as_str(),
        "if" | "for" | "while" | "switch" | "catch" | "return" | "new"
    ) {
        return None;
    }
    if name
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || b == b'_')
    {
        Some(name)
    } else {
        None
    }
}

fn first_single_quoted(s: &str) -> Option<&str> {
    let start = s.find('\'')?;
    let rest = &s[start + 1..];
    let end = rest.find('\'')?;
    let v = rest[..end].trim();
    (!v.is_empty()).then_some(v)
}

fn strip_c_comments(line: &str, in_block: &mut bool) -> String {
    let mut out = String::with_capacity(line.len());
    let bytes = line.as_bytes();
    let mut i = 0;
    let mut in_str = false;
    while i < bytes.len() {
        if *in_block {
            if i + 1 < bytes.len() && bytes[i] == b'*' && bytes[i + 1] == b'/' {
                *in_block = false;
                i += 2;
            } else {
                i += 1;
            }
            continue;
        }
        if in_str {
            if bytes[i] == b'\\' && i + 1 < bytes.len() {
                out.push('\\');
                out.push(bytes[i + 1] as char);
                i += 2;
                continue;
            }
            if bytes[i] == b'\'' {
                in_str = false;
            }
            out.push(bytes[i] as char);
            i += 1;
            continue;
        }
        if bytes[i] == b'\'' {
            in_str = true;
            out.push('\'');
            i += 1;
            continue;
        }
        if bytes[i] == b'/' && i + 1 < bytes.len() {
            if bytes[i + 1] == b'/' {
                break;
            }
            if bytes[i + 1] == b'*' {
                *in_block = true;
                i += 2;
                continue;
            }
        }
        if let Some(ch) = line[i..].chars().next() {
            out.push(ch);
            i += ch.len_utf8();
        } else {
            break;
        }
    }
    out
}

fn brace_delta(code: &str) -> i32 {
    let mut d = 0i32;
    let mut in_str = false;
    for &b in code.as_bytes() {
        if b == b'\'' {
            in_str = !in_str;
            continue;
        }
        if !in_str {
            if b == b'{' {
                d += 1;
            } else if b == b'}' {
                d -= 1;
            }
        }
    }
    d
}
