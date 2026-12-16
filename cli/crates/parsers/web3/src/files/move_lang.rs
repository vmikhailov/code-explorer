//! Pure UAST Move smart contract parser (`.move` — Aptos / Sui) — zero `std::fs`.
//!
//! Extracts `module addr::name`, `use addr::mod::sym`, `struct Name has key, store`,
//! `public entry fun` / `public fun` / `fun` (with `move:entry` annotation), and calls.

use ce_parser_sdk::{FileParser, ParseContext, ParseResult, ParserId, is_test_file_path, line_span};
use ce_uast::{
    CallSyntaxKind, CallValueSemantics, FunctionSyntaxKind, LiteralSyntaxKind, NodeId, NodePayload,
    NodeRange, SourceSlice, SyntaxModifiers, TextSpan, TypeSyntaxKind, UastArena,
};

pub const ID: ParserId = ParserId("move");

#[derive(Debug, Default, Clone, Copy)]
pub struct MoveParser;

impl FileParser for MoveParser {
    #[inline]
    fn id(&self) -> ParserId {
        ID
    }

    #[inline]
    fn extensions(&self) -> &'static [&'static str] {
        &["move"]
    }

    fn is_test_file(&self, rel_path: &str) -> bool {
        let lower = rel_path.replace('\\', "/").to_ascii_lowercase();
        let fname = lower.rsplit('/').next().unwrap_or(&lower);
        fname.ends_with("_tests.move") || fname.ends_with("_test.move") || is_test_file_path(rel_path)
    }

    #[inline]
    fn runtime_family(&self) -> u8 {
        11
    }

    #[inline]
    fn supports_live_uast_hooks(&self) -> bool {
        true
    }

    fn parse_to_uast(&self, ctx: &ParseContext<'_>) -> ParseResult<(UastArena, NodeId)> {
        Ok(parse_move(ctx.source))
    }
}

fn parse_move(source: &str) -> (UastArena, NodeId) {
    let mut arena = UastArena::with_capacity((source.len() / 48).max(32));
    let mut doc_children = Vec::new();
    let mut current_module = String::new();
    type ActiveMoveFn = (String, TextSpan, Vec<NodeId>, Vec<NodeId>, i32);
    let mut active_fn: Option<ActiveMoveFn> = None;
    let mut pending_fn_sig: Option<(String, TextSpan)> = None;
    let mut brace_depth = 0i32;
    let mut byte_off = 0usize;

    for (idx, raw_line) in source.split_inclusive('\n').enumerate() {
        let line0 = idx as u32;
        let span = line_span(byte_off, byte_off + raw_line.len(), line0);
        byte_off += raw_line.len();
        let code = raw_line.split("//").next().unwrap_or("").trim();
        if code.is_empty() {
            continue;
        }

        let delta = brace_delta(code);

        if let Some(rest) = code.strip_prefix("module ") {
            let mname = rest.split(['{', ';', ' ']).next().unwrap_or("").trim();
            if !mname.is_empty() {
                current_module = mname.to_owned();
                let ms = arena.intern_str(mname);
                doc_children.push(arena.alloc(
                    span,
                    NodePayload::NamespaceDeclaration {
                        name: ms,
                        modifiers: SyntaxModifiers::PUBLIC,
                        is_file_scoped: true,
                        children: NodeRange::EMPTY,
                    },
                ));
            }
            brace_depth += delta;
            continue;
        }

        if let Some(rest) = code.strip_prefix("use ") {
            let target = rest.split([';', '{']).next().unwrap_or("").trim().trim_end_matches("::");
            if !target.is_empty() {
                let ts = arena.intern_str(target);
                doc_children.push(arena.alloc(
                    span,
                    NodePayload::ImportDeclaration {
                        source: ts,
                        alias: SourceSlice::EMPTY,
                        modifiers: SyntaxModifiers::NONE,
                        is_reexport: false,
                        is_wildcard: false,
                        specifiers: NodeRange::EMPTY,
                    },
                ));
            }
            brace_depth += delta;
            continue;
        }

        if let Some(sname) = parse_move_struct(code) {
            let ss = arena.intern_str(sname);
            doc_children.push(arena.alloc(
                span,
                NodePayload::TypeDeclaration {
                    kind: TypeSyntaxKind::Struct,
                    name: ss,
                    modifiers: SyntaxModifiers::PUBLIC,
                    annotations: NodeRange::EMPTY,
                    base_types: NodeRange::EMPTY,
                    members: NodeRange::EMPTY,
                },
            ));
            brace_depth += delta;
            continue;
        }

        let full_fn_line: Option<(String, TextSpan)> = if active_fn.is_none() {
            if let Some((mut buf, mut sig_span)) = pending_fn_sig.take() {
                buf.push(' ');
                buf.push_str(code);
                sig_span.end_byte = span.end_byte;
                sig_span.end_line = span.end_line;
                if buf.contains('{') || buf.contains(';') {
                    Some((buf, sig_span))
                } else {
                    pending_fn_sig = Some((buf, sig_span));
                    brace_depth += delta;
                    continue;
                }
            } else if parse_move_fn(code).is_some() && !code.contains('{') && !code.contains(';') {
                pending_fn_sig = Some((code.to_owned(), span));
                brace_depth += delta;
                continue;
            } else {
                None
            }
        } else {
            None
        };
        let (fn_sig_text, fn_sig_span) = match full_fn_line {
            Some((ref s, sp)) => (s.as_str(), sp),
            None => (code, span),
        };

        if active_fn.is_none()
            && let Some((fname, is_entry)) = parse_move_fn(fn_sig_text)
        {
            let mut anns = Vec::new();
            if is_entry {
                let ms = arena.intern_str(&current_module);
                let lit = arena.alloc(
                    fn_sig_span,
                    NodePayload::LiteralExpression {
                        kind: LiteralSyntaxKind::String,
                        value: ms,
                    },
                );
                let args = arena.push_children(&[lit]);
                let tag = arena.intern_str("move:entry");
                let ann = arena.alloc(
                    fn_sig_span,
                    NodePayload::Annotation {
                        name: tag,
                        arguments: args,
                    },
                );
                arena.set_parents(args, ann);
                anns.push(ann);
            }
            let enter_depth = brace_depth;
            brace_depth += delta;
            if !fn_sig_text.contains('{') || brace_depth <= enter_depth {
                emit_move_fn(
                    &mut arena,
                    fname,
                    fn_sig_span,
                    anns,
                    Vec::new(),
                    &mut doc_children,
                );
            } else {
                active_fn = Some((fname.to_owned(), fn_sig_span, anns, Vec::new(), enter_depth));
            }
            continue;
        }

        let mut calls = Vec::new();
        collect_move_calls(code, span, &mut arena, &mut calls);
        brace_depth += delta;

        if let Some((ref fname, ref mut fspan, ref mut anns, ref mut stmts, enter_depth)) =
            active_fn
        {
            fspan.end_byte = span.end_byte;
            fspan.end_line = span.end_line;
            stmts.extend(calls);
            if brace_depth <= enter_depth {
                let n = fname.clone();
                let s = *fspan;
                let a = std::mem::take(anns);
                let st = std::mem::take(stmts);
                active_fn = None;
                emit_move_fn(&mut arena, &n, s, a, st, &mut doc_children);
            }
        }
    }

    if let Some((n, s, a, st, _)) = active_fn {
        emit_move_fn(&mut arena, &n, s, a, st, &mut doc_children);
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

fn emit_move_fn(
    arena: &mut UastArena,
    name: &str,
    span: TextSpan,
    anns: Vec<NodeId>,
    stmts: Vec<NodeId>,
    out: &mut Vec<NodeId>,
) {
    let ns = arena.intern_str(name);
    let ann_range = arena.push_children(&anns);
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

fn parse_move_struct(code: &str) -> Option<&str> {
    let rest = code
        .strip_prefix("public struct ")
        .or_else(|| code.strip_prefix("struct "))?;
    let name = rest.split(['<', '{', ' ', '(']).next()?.trim();
    (!name.is_empty()).then_some(name)
}

fn parse_move_fn(code: &str) -> Option<(&str, bool)> {
    let pos = code.find("fun ")?;
    if pos > 0 && !code.as_bytes()[pos - 1].is_ascii_whitespace() {
        return None;
    }
    let before = &code[..pos];
    let is_entry = before.contains("entry");
    let after = &code[pos + 4..];
    let name = after.split(['<', '(', ' ']).next()?.trim();
    (!name.is_empty()).then_some((name, is_entry))
}

fn collect_move_calls(code: &str, span: TextSpan, arena: &mut UastArena, out: &mut Vec<NodeId>) {
    let bytes = code.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i].is_ascii_alphabetic() || bytes[i] == b'_' {
            let start = i;
            while i < bytes.len()
                && (bytes[i].is_ascii_alphanumeric() || matches!(bytes[i], b'_' | b':'))
            {
                i += 1;
            }
            let ident = &code[start..i];
            if i < bytes.len()
                && bytes[i] == b'('
                && !matches!(ident, "if" | "while" | "loop" | "assert" | "fun")
            {
                let (recv, meth) = match ident.rsplit_once("::") {
                    Some((r, m)) => (r, m),
                    None => ("", ident),
                };
                let r_s = if recv.is_empty() {
                    SourceSlice::EMPTY
                } else {
                    arena.intern_str(recv)
                };
                let m_s = arena.intern_str(meth);
                out.push(arena.alloc(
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
                        arguments: NodeRange::EMPTY,
                    },
                ));
            }
            continue;
        }
        i += 1;
    }
}

fn brace_delta(code: &str) -> i32 {
    let mut d = 0i32;
    for &b in code.as_bytes() {
        if b == b'{' {
            d += 1;
        } else if b == b'}' {
            d -= 1;
        }
    }
    d
}
