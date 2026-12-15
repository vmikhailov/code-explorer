//! Pure UAST Fortran parser (`.f90`, `.f95`, `.f03`, `.f08`, `.f`, `.for`, `.fpp`) — zero `std::fs`.
//!
//! Extracts `module` (`NamespaceDeclaration`), `program` / `subroutine` / `function`
//! (`FunctionDeclaration`), `type [, extends(base)] :: name` (`TypeDeclaration`),
//! `use mod_name` (`ImportDeclaration`), and `call sub_name(...)` (`CallExpression`).

use ce_parser_sdk::{FileParser, ParseContext, ParseResult, ParserId, is_test_file_path, line_span};
use ce_uast::{
    CallSyntaxKind, CallValueSemantics, FunctionSyntaxKind, NodeId, NodePayload, NodeRange,
    SourceSlice, SyntaxModifiers, TextSpan, TypeRefKind, TypeSyntaxKind, UastArena,
};

pub const ID: ParserId = ParserId("fortran");

#[derive(Debug, Default, Clone, Copy)]
pub struct FortranParser;

impl FileParser for FortranParser {
    #[inline]
    fn id(&self) -> ParserId {
        ID
    }

    #[inline]
    fn extensions(&self) -> &'static [&'static str] {
        &["f90", "f95", "f03", "f08", "f", "for", "fpp"]
    }

    fn is_test_file(&self, rel_path: &str) -> bool {
        is_test_file_path(rel_path)
    }

    #[inline]
    fn runtime_family(&self) -> u8 {
        4
    }

    fn parse_to_uast(&self, ctx: &ParseContext<'_>) -> ParseResult<(UastArena, NodeId)> {
        Ok(parse_fortran(ctx.source))
    }
}

fn parse_fortran(source: &str) -> (UastArena, NodeId) {
    let mut arena = UastArena::with_capacity((source.len() / 48).max(32));
    let mut doc_children = Vec::new();
    let mut active_proc: Option<(String, TextSpan, Vec<NodeId>)> = None;
    let mut byte_off = 0usize;

    for (idx, raw_line) in source.split_inclusive('\n').enumerate() {
        let line0 = idx as u32;
        let span = line_span(byte_off, byte_off + raw_line.len(), line0);
        byte_off += raw_line.len();

        // Fixed-form Fortran comment in column 1 (`C`, `c`, `*`) or free-form `!`
        if raw_line.starts_with(['C', 'c', '*']) {
            continue;
        }
        let code = raw_line.split('!').next().unwrap_or("").trim();
        if code.is_empty() {
            continue;
        }
        let low = code.to_ascii_lowercase();

        // `use module_name`
        if let Some(rest) = low.strip_prefix("use ")
            && !rest.trim_start().starts_with("intrinsic")
        {
            let orig_rest = code[4..].trim();
            let mod_name = orig_rest
                .split([',', ' ', '\t'])
                .next()
                .unwrap_or("")
                .trim();
            if !mod_name.is_empty() {
                let s = arena.intern_str(mod_name);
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
            continue;
        }

        // `module name` (skip `module procedure`)
        if let Some(rest) = low.strip_prefix("module ")
            && !rest.trim_start().starts_with("procedure")
        {
            let mname = code[7..].split_whitespace().next().unwrap_or("");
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
            }
            continue;
        }

        // Derived type: `type [, extends(base)] :: name`
        if low.starts_with("type") && code.contains("::") && !low.starts_with("type(") {
            if let Some((hdr, rhs)) = code.split_once("::") {
                let tname = rhs.split_whitespace().next().unwrap_or("");
                if !tname.is_empty() {
                    let mut bases = Vec::new();
                    let hdr_low = hdr.to_ascii_lowercase();
                    if let Some(ep) = hdr_low.find("extends(") {
                        let after = &hdr[ep + 8..];
                        if let Some(close) = after.find(')') {
                            let bname = after[..close].trim();
                            if !bname.is_empty() {
                                let bs = arena.intern_str(bname);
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
                        }
                    }
                    let ns = arena.intern_str(tname);
                    let base_range = arena.push_children(&bases);
                    let tid = arena.alloc(
                        span,
                        NodePayload::TypeDeclaration {
                            kind: TypeSyntaxKind::Struct,
                            name: ns,
                            modifiers: SyntaxModifiers::PUBLIC,
                            annotations: NodeRange::EMPTY,
                            base_types: base_range,
                            members: NodeRange::EMPTY,
                        },
                    );
                    arena.set_parents(base_range, tid);
                    doc_children.push(tid);
                }
            }
            continue;
        }

        // End of procedure
        if low.starts_with("end subroutine")
            || low.starts_with("end function")
            || low.starts_with("end program")
            || low == "end"
        {
            if let Some((pname, pspan, pcalls)) = active_proc.take() {
                emit_fortran_proc(&mut arena, &pname, pspan, pcalls, &mut doc_children);
            }
            continue;
        }

        // `program name` / `[pure|recursive|elemental] subroutine name(...)` / `[type] function name(...)`
        if let Some(pname) = parse_fortran_proc_name(code, &low) {
            if let Some((old_name, old_span, old_calls)) = active_proc.take() {
                emit_fortran_proc(&mut arena, &old_name, old_span, old_calls, &mut doc_children);
            }
            active_proc = Some((pname.to_owned(), span, Vec::new()));
            continue;
        }

        // `call sub_name(...)`
        if let Some(pos) = find_call_keyword(&low) {
            let after = code[pos + 4..].trim_start();
            let target = after
                .split(['(', ' ', '\t'])
                .next()
                .unwrap_or("")
                .trim();
            if !target.is_empty() {
                let (recv, meth) = match target.rsplit_once('%') {
                    Some((r, m)) => (r, m),
                    None => ("", target),
                };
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
                        arguments: NodeRange::EMPTY,
                    },
                );
                if let Some((_, ref mut pspan, ref mut calls)) = active_proc {
                    pspan.end_byte = span.end_byte;
                    pspan.end_line = span.end_line;
                    calls.push(call);
                } else {
                    doc_children.push(call);
                }
            }
        } else if let Some((_, ref mut pspan, _)) = active_proc {
            pspan.end_byte = span.end_byte;
            pspan.end_line = span.end_line;
        }
    }

    if let Some((pname, pspan, pcalls)) = active_proc {
        emit_fortran_proc(&mut arena, &pname, pspan, pcalls, &mut doc_children);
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

fn emit_fortran_proc(
    arena: &mut UastArena,
    name: &str,
    span: TextSpan,
    calls: Vec<NodeId>,
    out: &mut Vec<NodeId>,
) {
    let ns = arena.intern_str(name);
    let body_id = if calls.is_empty() {
        None
    } else {
        let range = arena.push_children(&calls);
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

fn parse_fortran_proc_name<'a>(code: &'a str, low: &str) -> Option<&'a str> {
    if low.starts_with("end") {
        return None;
    }
    for kw in ["program ", "subroutine ", "function "] {
        if let Some(pos) = low.find(kw) {
            if pos > 0 {
                let prev = low.as_bytes()[pos - 1];
                if prev.is_ascii_alphanumeric() || prev == b'_' {
                    continue;
                }
            }
            let after = code[pos + kw.len()..].trim_start();
            let name = after.split(['(', ' ', '\t']).next().unwrap_or("").trim();
            if !name.is_empty() {
                return Some(name);
            }
        }
    }
    None
}

fn find_call_keyword(low: &str) -> Option<usize> {
    if low.starts_with("call ") {
        return Some(0);
    }
    let pos = low.find(" call ")?;
    Some(pos + 1)
}
