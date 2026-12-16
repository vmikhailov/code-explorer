//! Pure UAST Julia language parser (`.jl`) — zero `std::fs`.
//!
//! Extracts `module` (`NamespaceDeclaration`), `using`/`import`/`include` (`ImportDeclaration`),
//! `struct`/`mutable struct`/`abstract type` (`TypeDeclaration` + `BaseTypeClause`),
//! `function ...` and short-form `f(x) = ...` (`FunctionDeclaration`), and function calls.

use ce_parser_sdk::{FileParser, ParseContext, ParseResult, ParserId, is_test_file_path, line_span};
use ce_uast::{
    CallSyntaxKind, CallValueSemantics, FunctionSyntaxKind, LiteralSyntaxKind, NodeId, NodePayload,
    NodeRange, SourceSlice, SyntaxModifiers, TextSpan, TypeRefKind, TypeSyntaxKind, UastArena,
};

pub const ID: ParserId = ParserId("julia");

#[derive(Debug, Default, Clone, Copy)]
pub struct JuliaParser;

impl FileParser for JuliaParser {
    #[inline]
    fn id(&self) -> ParserId {
        ID
    }

    #[inline]
    fn extensions(&self) -> &'static [&'static str] {
        &["jl"]
    }

    fn is_test_file(&self, rel_path: &str) -> bool {
        let lower = rel_path.replace('\\', "/").to_ascii_lowercase();
        let fname = lower.rsplit('/').next().unwrap_or(&lower);
        fname == "runtests.jl"
            || fname.starts_with("test_")
            || fname.ends_with("_test.jl")
            || is_test_file_path(rel_path)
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
        Ok(parse_julia(ctx.source))
    }
}

fn parse_julia(source: &str) -> (UastArena, NodeId) {
    let mut arena = UastArena::with_capacity((source.len() / 48).max(32));
    let mut doc_children = Vec::new();
    let mut block_depth = 0usize;
    let mut active_fn: Option<(String, TextSpan, Vec<NodeId>, usize)> = None;
    let mut byte_off = 0usize;

    for (idx, raw_line) in source.split_inclusive('\n').enumerate() {
        let line0 = idx as u32;
        let span = line_span(byte_off, byte_off + raw_line.len(), line0);
        byte_off += raw_line.len();
        let code = strip_jl_comment(raw_line.trim());
        if code.is_empty() {
            continue;
        }

        // `using HTTP, JSON3` / `import Pkg: foo`
        if let Some(rest) = code
            .strip_prefix("using ")
            .or_else(|| code.strip_prefix("import "))
        {
            let head = rest.split(':').next().unwrap_or(rest);
            for item in head.split(',') {
                let pkg = item.trim().trim_start_matches('.');
                if !pkg.is_empty() {
                    let s = arena.intern_str(pkg);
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
            continue;
        }

        // `include("models.jl")`
        if let Some(rest) = code.strip_prefix("include(")
            && let Some(path) = first_quoted(rest)
        {
            let s = arena.intern_str(path);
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
            continue;
        }

        // `module MyMod`
        if let Some(rest) = code.strip_prefix("module ") {
            let mname = rest.split_whitespace().next().unwrap_or("");
            if !mname.is_empty() {
                let ns = arena.intern_str(mname);
                doc_children.push(arena.alloc(
                    span,
                    NodePayload::NamespaceDeclaration {
                        name: ns,
                        modifiers: SyntaxModifiers::PUBLIC,
                        is_file_scoped: true,
                        children: NodeRange::EMPTY,
                    },
                ));
                block_depth += 1;
            }
            continue;
        }

        // `struct Foo <: Bar` / `mutable struct Foo` / `abstract type Foo <: Bar end`
        if let Some((tname, base, is_abstract)) = parse_julia_type(code) {
            let ns = arena.intern_str(tname);
            let mut bases = Vec::new();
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
                bases.push(btc);
            }
            let base_range = arena.push_children(&bases);
            let tid = arena.alloc(
                span,
                NodePayload::TypeDeclaration {
                    kind: if is_abstract {
                        TypeSyntaxKind::Interface
                    } else {
                        TypeSyntaxKind::Struct
                    },
                    name: ns,
                    modifiers: SyntaxModifiers::PUBLIC,
                    annotations: NodeRange::EMPTY,
                    base_types: base_range,
                    members: NodeRange::EMPTY,
                },
            );
            arena.set_parents(base_range, tid);
            doc_children.push(tid);
            if !code.ends_with(" end") && !is_abstract {
                block_depth += 1;
            }
            continue;
        }

        // `function name(args...)`
        if let Some(rest) = code.strip_prefix("function ") {
            let fname = rest
                .split(['(', '{', ' '])
                .next()
                .unwrap_or("")
                .trim();
            if !fname.is_empty() {
                let fn_depth = block_depth + 1;
                block_depth = fn_depth;
                if code.ends_with(" end") {
                    block_depth -= 1;
                    emit_jl_fn(&mut arena, fname, span, Vec::new(), &mut doc_children);
                } else {
                    active_fn = Some((fname.to_owned(), span, Vec::new(), fn_depth));
                }
                continue;
            }
        }

        // Short-form function `foo(x, y) = expr`
        if active_fn.is_none()
            && let Some((fname, rhs)) = parse_short_julia_fn(code)
        {
            let mut calls = Vec::new();
            collect_jl_calls(rhs, span, &mut arena, &mut calls);
            emit_jl_fn(&mut arena, fname, span, calls, &mut doc_children);
            continue;
        }

        let mut line_calls = Vec::new();
        collect_jl_calls(code, span, &mut arena, &mut line_calls);

        let opens = opens_julia_block(code);
        let closes = closes_julia_block(code);

        if let Some((ref fname, ref mut fspan, ref mut body, fn_depth)) = active_fn {
            fspan.end_byte = span.end_byte;
            fspan.end_line = span.end_line;
            body.extend(line_calls);
            block_depth = block_depth.saturating_add(opens);
            if closes {
                if block_depth == fn_depth {
                    let name_owned = fname.clone();
                    let final_span = *fspan;
                    let final_body = std::mem::take(body);
                    active_fn = None;
                    emit_jl_fn(&mut arena, &name_owned, final_span, final_body, &mut doc_children);
                }
                block_depth = block_depth.saturating_sub(1);
            }
        } else {
            doc_children.extend(line_calls);
            block_depth = block_depth.saturating_add(opens);
            if closes {
                block_depth = block_depth.saturating_sub(1);
            }
        }
    }

    if let Some((fname, fspan, body, _)) = active_fn {
        emit_jl_fn(&mut arena, &fname, fspan, body, &mut doc_children);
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

fn emit_jl_fn(
    arena: &mut UastArena,
    name: &str,
    span: TextSpan,
    stmts: Vec<NodeId>,
    out: &mut Vec<NodeId>,
) {
    let ns = arena.intern_str(name);
    let body_id = if stmts.is_empty() {
        None
    } else {
        let range = arena.push_children(&stmts);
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
            name: ns,
            receiver_type: SourceSlice::EMPTY,
            modifiers: SyntaxModifiers::PUBLIC,
            annotations: NodeRange::EMPTY,
            parameters: NodeRange::EMPTY,
            return_type: None,
            body: body_id,
        },
    );
    if let Some(b) = body_id {
        arena.set_parent(b, fid);
    }
    out.push(fid);
}

fn strip_jl_comment(line: &str) -> &str {
    let mut in_str = false;
    let bytes = line.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'\\' && in_str {
            i += 2;
            continue;
        }
        if bytes[i] == b'"' {
            in_str = !in_str;
        } else if !in_str && bytes[i] == b'#' {
            return line[..i].trim();
        }
        i += 1;
    }
    line.trim()
}

fn parse_julia_type(code: &str) -> Option<(&str, Option<&str>, bool)> {
    let (rest, is_abstract) = if let Some(r) = code.strip_prefix("mutable struct ") {
        (r, false)
    } else if let Some(r) = code.strip_prefix("struct ") {
        (r, false)
    } else {
        let r = code.strip_prefix("abstract type ")?;
        (r, true)
    };
    let clean = rest.strip_suffix(" end").unwrap_or(rest).trim();
    let (head, base) = match clean.split_once("<:") {
        Some((h, b)) => (h.trim(), Some(b.trim().split(['{', ' ']).next().unwrap_or(""))),
        None => (clean, None),
    };
    let name = head.split(['{', ' ']).next().unwrap_or("").trim();
    if name.is_empty() {
        None
    } else {
        Some((name, base.filter(|b| !b.is_empty()), is_abstract))
    }
}

fn parse_short_julia_fn(code: &str) -> Option<(&str, &str)> {
    let eq_pos = code.find('=')?;
    if code.as_bytes().get(eq_pos + 1) == Some(&b'=')
        || (eq_pos > 0 && matches!(code.as_bytes()[eq_pos - 1], b'!' | b'<' | b'>' | b'='))
    {
        return None;
    }
    let lhs = code[..eq_pos].trim();
    let open_p = lhs.find('(')?;
    if !lhs.ends_with(')') {
        return None;
    }
    let name = lhs[..open_p].trim();
    if !name.is_empty()
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'!' | b'.'))
    {
        Some((name, code[eq_pos + 1..].trim()))
    } else {
        None
    }
}

fn opens_julia_block(code: &str) -> usize {
    let head = code.split_whitespace().next().unwrap_or("");
    if matches!(
        head,
        "if" | "for" | "while" | "try" | "let" | "begin" | "macro" | "quote"
    ) && !code.ends_with(" end")
    {
        1
    } else {
        0
    }
}

fn closes_julia_block(code: &str) -> bool {
    code == "end" || code.starts_with("end ") || code.starts_with("end;")
}

fn first_quoted(s: &str) -> Option<&str> {
    let start = s.find('"')?;
    let rest = &s[start + 1..];
    let end = rest.find('"')?;
    let v = rest[..end].trim();
    (!v.is_empty()).then_some(v)
}

fn collect_jl_calls(code: &str, span: TextSpan, arena: &mut UastArena, out: &mut Vec<NodeId>) {
    let bytes = code.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'"' {
            i += 1;
            while i < bytes.len() && bytes[i] != b'"' {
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
                && (bytes[i].is_ascii_alphanumeric() || matches!(bytes[i], b'_' | b'.' | b'!'))
            {
                i += 1;
            }
            let ident = &code[start..i];
            if i < bytes.len()
                && bytes[i] == b'('
                && !matches!(ident, "if" | "for" | "while" | "return" | "function" | "include")
            {
                let (recv, meth) = match ident.rsplit_once('.') {
                    Some((r, m)) => (r, m),
                    None => ("", ident),
                };
                let mut arg_nodes = Vec::new();
                if let Some(q) = first_quoted(&code[i + 1..]) {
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
                    arg_nodes.push(arg);
                }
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
