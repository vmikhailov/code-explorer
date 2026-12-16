//! Pure UAST R & R Markdown parser (`.r`, `.R`, `.Rmd`) — zero `std::fs`.
//!
//! Extracts:
//! - `library(pkg)` / `require(pkg)` / `source("file.R")` -> `ImportDeclaration`
//! - `fn_name <- function(...)` / `fn_name = function(...)` -> `FunctionDeclaration`
//! - `R6Class("Name", inherit = Base, ...)` / `setClass("Name", ...)` -> `TypeDeclaration`
//! - Plumber route comments (`#* @get /path`, `#* @post /path`) -> `Annotation` on next function
//! - Function calls (`DBI::dbGetQuery`, `httr::GET`, `dplyr::tbl`, etc.) -> `CallExpression`
//! - R Markdown (`.Rmd`) ```` ```{r} ```` and ```` ```{sql} ```` code chunks (splicing SQL via `ctx.registry`)

use ce_parser_sdk::{FileParser, ParseContext, ParseResult, ParserId, line_span, is_test_file_path};
use ce_uast::{
    CallSyntaxKind, CallValueSemantics, FunctionSyntaxKind, LiteralSyntaxKind, NodeId, NodePayload,
    NodeRange, SourceSlice, SyntaxModifiers, TextSpan, TypeRefKind, TypeSyntaxKind, UastArena,
};

pub const ID: ParserId = ParserId("r");

#[derive(Debug, Default, Clone, Copy)]
pub struct RParser;

impl FileParser for RParser {
    #[inline]
    fn id(&self) -> ParserId {
        ID
    }

    #[inline]
    fn extensions(&self) -> &'static [&'static str] {
        &["r", "rmd"]
    }

    fn is_test_file(&self, rel_path: &str) -> bool {
        let lower = rel_path.replace('\\', "/").to_ascii_lowercase();
        let fname = lower.rsplit('/').next().unwrap_or(&lower);
        fname.starts_with("test-") || fname.starts_with("test_") || is_test_file_path(rel_path)
    }

    #[inline]
    fn runtime_family(&self) -> u8 {
        2
    }

    #[inline]
    fn supports_live_uast_hooks(&self) -> bool {
        true
    }

    fn parse_to_uast(&self, ctx: &ParseContext<'_>) -> ParseResult<(UastArena, NodeId)> {
        let is_rmd = ctx.file_name().to_ascii_lowercase().ends_with(".rmd");
        if is_rmd {
            Ok(parse_rmd(ctx))
        } else {
            Ok(parse_r_script(ctx.source))
        }
    }
}

fn parse_rmd(ctx: &ParseContext<'_>) -> (UastArena, NodeId) {
    let source = ctx.source;
    let mut arena = UastArena::with_capacity((source.len() / 48).max(32));
    let mut doc_children = Vec::new();
    let mut in_chunk: Option<(&str, u32, usize, String)> = None;
    let mut offset = 0usize;

    for (idx, raw) in source.split_inclusive('\n').enumerate() {
        let line0 = idx as u32;
        let trimmed = raw.trim();
        if let Some((lang, start_line, start_off, mut buf)) = in_chunk.take() {
            if trimmed.starts_with("```") {
                if !buf.trim().is_empty() {
                    if lang == "sql" {
                        if let Some(reg) = ctx.registry
                            && let Some(sql_p) = reg.get_file_parser(ParserId("sql"))
                            && let Some(child_ctx) = ctx.child_embedded(&buf)
                            && let Ok((ca, cr)) = sql_p.parse_to_uast(&child_ctx)
                            && let Some(dn) = ca.get(cr)
                            && let NodePayload::Document { children } = &dn.payload
                        {
                            for &cid in ca.children_of(*children) {
                                doc_children.push(arena.splice_from_synthetic(
                                    &ca,
                                    cid,
                                    &buf,
                                    start_off,
                                    start_line,
                                ));
                            }
                        }
                    } else if lang == "r" {
                        let (ca, cr) = parse_r_script(&buf);
                        if let Some(dn) = ca.get(cr)
                            && let NodePayload::Document { children } = &dn.payload
                        {
                            for &cid in ca.children_of(*children) {
                                doc_children.push(arena.splice_from_synthetic(
                                    &ca,
                                    cid,
                                    &buf,
                                    start_off,
                                    start_line,
                                ));
                            }
                        }
                    }
                }
            } else {
                buf.push_str(raw);
                in_chunk = Some((lang, start_line, start_off, buf));
            }
        } else if let Some(rest) = trimmed.strip_prefix("```{") {
            let lang_raw = rest
                .split(['}', ',', ' '])
                .next()
                .unwrap_or("")
                .trim()
                .to_ascii_lowercase();
            let lang = match lang_raw.as_str() {
                "r" => Some("r"),
                "sql" => Some("sql"),
                _ => None,
            };
            if let Some(l) = lang {
                in_chunk = Some((l, line0 + 1, offset + raw.len(), String::new()));
            }
        }
        offset += raw.len();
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

fn parse_r_script(source: &str) -> (UastArena, NodeId) {
    let mut arena = UastArena::with_capacity((source.len() / 48).max(32));
    let mut doc_children = Vec::new();
    let mut pending_anns: Vec<NodeId> = Vec::new();
    type ActiveRFn = (String, TextSpan, Vec<NodeId>, Vec<NodeId>, i32);
    let mut active_fn: Option<ActiveRFn> = None;
    let mut byte_off = 0usize;

    for (idx, raw_line) in source.split_inclusive('\n').enumerate() {
        let line0 = idx as u32;
        let trimmed = raw_line.trim();
        let span = line_span(byte_off, byte_off + raw_line.len(), line0);
        byte_off += raw_line.len();

        if trimmed.is_empty() {
            continue;
        }

        // Plumber route annotations: `#* @get /api/orders`
        if let Some(rest) = trimmed.strip_prefix("#*").or_else(|| trimmed.strip_prefix("#'")) {
            let rest = rest.trim();
            if let Some(at_rest) = rest.strip_prefix('@') {
                let mut parts = at_rest.split_whitespace();
                if let Some(tag) = parts.next() {
                    let arg = parts.next().unwrap_or("");
                    let ann = make_ann(&mut arena, span, tag, arg);
                    pending_anns.push(ann);
                }
            }
            continue;
        }

        let code = strip_r_comment(trimmed);
        if code.is_empty() {
            continue;
        }

        // Imports: `library(dplyr)`, `require("httr")`, `source("helpers.R")`
        for imp_fn in ["library(", "require(", "source("] {
            if let Some(pos) = code.find(imp_fn)
                && let Some(arg) = first_arg_token(&code[pos + imp_fn.len()..])
            {
                let s = arena.intern_str(arg);
                doc_children.push(arena.alloc(
                    span,
                    NodePayload::ImportDeclaration {
                        source: s,
                        alias: SourceSlice::EMPTY,
                        modifiers: SyntaxModifiers::NONE,
                        is_reexport: false,
                        is_wildcard: false,
                        specifiers: NodeRange::EMPTY,
                    },
                ));
            }
        }

        // R6 / S4 class declarations: `OrderService <- R6Class("OrderService", inherit = Base, ...)`
        if let Some((cname, base)) = parse_r_class_decl(code) {
            let name_s = arena.intern_str(cname);
            let mut base_ids = Vec::new();
            if let Some(b) = base {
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
                base_ids.push(btc);
            }
            let base_range = arena.push_children(&base_ids);
            let tid = arena.alloc(
                span,
                NodePayload::TypeDeclaration {
                    kind: TypeSyntaxKind::Class,
                    name: name_s,
                    modifiers: SyntaxModifiers::PUBLIC,
                    annotations: NodeRange::EMPTY,
                    base_types: base_range,
                    members: NodeRange::EMPTY,
                },
            );
            arena.set_parents(base_range, tid);
            doc_children.push(tid);
            pending_anns.clear();
            continue;
        }

        // Function definition: `name <- function(...) {`, `name = function(...)`,
        // or anonymous Plumber route handler `#* @get /route \n function(...) {`
        let anon_plumber = active_fn.is_none()
            && !pending_anns.is_empty()
            && (code.starts_with("function(") || code.starts_with("function ("));
        let parsed_fn_name = if active_fn.is_none() {
            parse_r_fn_decl(code)
                .map(str::to_owned)
                .or_else(|| anon_plumber.then(|| format!("plumber_L{}", line0 + 1)))
        } else {
            None
        };
        if let Some(fn_name) = parsed_fn_name {
            let anns = std::mem::take(&mut pending_anns);
            let delta = brace_delta(code);
            let mut body_calls = Vec::new();
            collect_r_calls(code, span, &mut arena, &mut body_calls);
            if delta <= 0 && !code.contains('{') {
                // Single-line function
                emit_r_fn(&mut arena, &fn_name, span, anns, body_calls, &mut doc_children);
            } else {
                active_fn = Some((fn_name, span, anns, body_calls, delta));
            }
            continue;
        }

        let mut line_calls = Vec::new();
        collect_r_calls(code, span, &mut arena, &mut line_calls);

        if let Some((ref fname, ref mut fspan, ref mut anns, ref mut body_calls, ref mut depth)) =
            active_fn
        {
            fspan.end_byte = span.end_byte;
            fspan.end_line = span.end_line;
            body_calls.extend(line_calls);
            *depth += brace_delta(code);
            if *depth <= 0 {
                let name_owned = fname.clone();
                let final_span = *fspan;
                let final_anns = std::mem::take(anns);
                let final_calls = std::mem::take(body_calls);
                active_fn = None;
                emit_r_fn(
                    &mut arena,
                    &name_owned,
                    final_span,
                    final_anns,
                    final_calls,
                    &mut doc_children,
                );
            }
        } else {
            doc_children.extend(line_calls);
        }
    }

    if let Some((fname, fspan, anns, body_calls, _)) = active_fn {
        emit_r_fn(&mut arena, &fname, fspan, anns, body_calls, &mut doc_children);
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

fn emit_r_fn(
    arena: &mut UastArena,
    name: &str,
    span: TextSpan,
    anns: Vec<NodeId>,
    body_stmts: Vec<NodeId>,
    out: &mut Vec<NodeId>,
) {
    let name_s = arena.intern_str(name);
    let ann_range = arena.push_children(&anns);
    let body_id = if body_stmts.is_empty() {
        None
    } else {
        let range = arena.push_children(&body_stmts);
        let blk = arena.alloc(
            span,
            NodePayload::BlockStatement {
                statements: range,
                has_comment: false,
            },
        );
        arena.set_parents(range, blk);
        Some(blk)
    };
    let fid = arena.alloc(
        span,
        NodePayload::FunctionDeclaration {
            kind: FunctionSyntaxKind::Function,
            name: name_s,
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
    out.push(fid);
}

fn make_ann(arena: &mut UastArena, span: TextSpan, tag: &str, arg: &str) -> NodeId {
    let mut args = Vec::new();
    if !arg.is_empty() {
        let vs = arena.intern_str(arg);
        args.push(arena.alloc(
            span,
            NodePayload::LiteralExpression {
                kind: LiteralSyntaxKind::String,
                value: vs,
            },
        ));
    }
    let range = arena.push_children(&args);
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

fn strip_r_comment(line: &str) -> &str {
    let mut quote: Option<u8> = None;
    let bytes = line.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        let b = bytes[i];
        if let Some(q) = quote {
            if b == b'\\' && i + 1 < bytes.len() {
                i += 2;
                continue;
            }
            if b == q {
                quote = None;
            }
        } else if b == b'"' || b == b'\'' {
            quote = Some(b);
        } else if b == b'#' {
            return line[..i].trim();
        }
        i += 1;
    }
    line.trim()
}

fn brace_delta(code: &str) -> i32 {
    let mut delta = 0i32;
    let mut quote: Option<u8> = None;
    for &b in code.as_bytes() {
        if let Some(q) = quote {
            if b == q {
                quote = None;
            }
            continue;
        }
        match b {
            b'"' | b'\'' => quote = Some(b),
            b'{' => delta += 1,
            b'}' => delta -= 1,
            _ => {}
        }
    }
    delta
}

fn parse_r_fn_decl(code: &str) -> Option<&str> {
    let (lhs, rhs) = code
        .split_once("<-")
        .or_else(|| code.split_once('='))?;
    let rhs_t = rhs.trim_start();
    if !(rhs_t.starts_with("function(") || rhs_t.starts_with("function ") || rhs_t.starts_with("\\("))
    {
        return None;
    }
    let name = lhs.trim().trim_matches('`');
    if !name.is_empty()
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.'))
    {
        Some(name)
    } else {
        None
    }
}

fn parse_r_class_decl(code: &str) -> Option<(&str, Option<&str>)> {
    for ctor in ["R6Class(", "setClass("] {
        if let Some(pos) = code.find(ctor) {
            let after = &code[pos + ctor.len()..];
            let name = first_arg_token(after)?;
            let base = after
                .find("inherit")
                .and_then(|ip| after[ip + 7..].split_once('='))
                .and_then(|(_, r)| r.trim().split([',', ')', ' ']).next())
                .map(|b| b.trim().trim_matches(['"', '\'']))
                .filter(|b| !b.is_empty());
            return Some((name, base));
        }
    }
    None
}

fn first_arg_token(after_paren: &str) -> Option<&str> {
    let first = after_paren.split([',', ')']).next()?.trim();
    let cleaned = first.trim_matches(['"', '\'', '`']);
    (!cleaned.is_empty()).then_some(cleaned)
}

fn collect_r_calls(code: &str, span: TextSpan, arena: &mut UastArena, out: &mut Vec<NodeId>) {
    let bytes = code.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'"' || bytes[i] == b'\'' {
            let q = bytes[i];
            i += 1;
            while i < bytes.len() && bytes[i] != q {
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
                && (bytes[i].is_ascii_alphanumeric()
                    || matches!(bytes[i], b'_' | b'.' | b':' | b'$'))
            {
                i += 1;
            }
            let ident = &code[start..i];
            if i < bytes.len()
                && bytes[i] == b'('
                && !matches!(
                    ident,
                    "function" | "if" | "for" | "while" | "c" | "list" | "library" | "require"
                        | "source" | "R6Class" | "setClass"
                )
            {
                let (recv, meth) = if let Some((r, m)) = ident.rsplit_once("::") {
                    (r, m)
                } else if let Some((r, m)) = ident.rsplit_once('$') {
                    (r, m)
                } else {
                    ("", ident)
                };
                let args_slice = &code[i + 1..];
                let arg_nodes = extract_string_args(args_slice, span, arena);
                let arg_range = arena.push_children(&arg_nodes);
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
                        arguments: arg_range,
                    },
                );
                arena.set_parents(arg_range, call);
                out.push(call);
            }
            continue;
        }
        i += 1;
    }
}

fn extract_string_args(after_paren: &str, span: TextSpan, arena: &mut UastArena) -> Vec<NodeId> {
    let mut out = Vec::new();
    let bytes = after_paren.as_bytes();
    let mut i = 0;
    let mut depth = 1usize;
    while i < bytes.len() && depth > 0 && out.len() < 4 {
        match bytes[i] {
            b'(' => {
                depth += 1;
                i += 1;
            }
            b')' => {
                depth -= 1;
                i += 1;
            }
            b'"' | b'\'' if depth == 1 => {
                let q = bytes[i];
                let start = i + 1;
                i = start;
                while i < bytes.len() && bytes[i] != q {
                    if bytes[i] == b'\\' {
                        i += 1;
                    }
                    i += 1;
                }
                let val = &after_paren[start..i.min(bytes.len())];
                if !val.is_empty() {
                    let vs = arena.intern_str(val);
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
                    out.push(arg);
                }
                i = (i + 1).min(bytes.len());
            }
            _ => i += 1,
        }
    }
    out
}
