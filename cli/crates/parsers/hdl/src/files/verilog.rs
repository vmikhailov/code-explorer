//! Pure UAST SystemVerilog / Verilog parser (`.sv`, `.v`, `.svh`, `.vh`) — zero `std::fs`.
//!
//! Extracts:
//! - `` `include "..." `` and `import pkg::*;` -> `ImportDeclaration`
//! - `module` / `interface` / `package` / `class` -> `TypeDeclaration`
//! - `function` / `task` -> `FunctionDeclaration`
//! - Hardware submodule instantiations (`sub_mod #(...) u_inst (...)`) -> `CallExpression(Constructor)`

use ce_parser_sdk::{FileParser, ParseContext, ParseResult, ParserId, is_test_file_path, line_span};
use ce_uast::{
    CallSyntaxKind, CallValueSemantics, FunctionSyntaxKind, NodeId, NodePayload, NodeRange,
    SourceSlice, SyntaxModifiers, TextSpan, TypeSyntaxKind, UastArena,
};

pub const ID: ParserId = ParserId("verilog");

#[derive(Debug, Default, Clone, Copy)]
pub struct VerilogParser;

impl FileParser for VerilogParser {
    #[inline]
    fn id(&self) -> ParserId {
        ID
    }

    #[inline]
    fn extensions(&self) -> &'static [&'static str] {
        &["sv", "v", "svh", "vh"]
    }

    fn is_test_file(&self, rel_path: &str) -> bool {
        let lower = rel_path.replace('\\', "/").to_ascii_lowercase();
        let fname = lower.rsplit('/').next().unwrap_or(&lower);
        fname.starts_with("tb_")
            || fname.ends_with("_tb.sv")
            || fname.ends_with("_tb.v")
            || is_test_file_path(rel_path)
    }

    #[inline]
    fn runtime_family(&self) -> u8 {
        12
    }

    #[inline]
    fn is_callable_language(&self) -> bool {
        false
    }

    fn parse_to_uast(&self, ctx: &ParseContext<'_>) -> ParseResult<(UastArena, NodeId)> {
        Ok(parse_verilog(ctx.source))
    }
}

const SV_NON_INSTANCE_KEYWORDS: &[&str] = &[
    "module", "endmodule", "interface", "endinterface", "package", "endpackage", "class",
    "endclass", "function", "endfunction", "task", "endtask", "begin", "end", "if", "else",
    "for", "while", "case", "casex", "casez", "endcase", "always", "always_ff", "always_comb",
    "always_latch", "initial", "assign", "wire", "reg", "logic", "bit", "byte", "int", "integer",
    "real", "localparam", "parameter", "input", "output", "inout", "typedef", "struct", "enum",
    "union", "import", "export", "return", "generate", "endgenerate", "genvar", "assert",
    "property", "sequence", "cover", "default", "clocking", "modport", "virtual", "static",
    "automatic", "signed", "unsigned", "const", "var", "string", "void",
];

fn parse_verilog(source: &str) -> (UastArena, NodeId) {
    let mut arena = UastArena::with_capacity((source.len() / 48).max(32));
    let mut doc_children = Vec::new();
    type ActiveSvModule = (String, TypeSyntaxKind, TextSpan, Vec<NodeId>, Vec<NodeId>);
    let mut active_mod: Option<ActiveSvModule> = None;
    let mut in_block_comment = false;
    let mut byte_off = 0usize;

    for (idx, raw_line) in source.split_inclusive('\n').enumerate() {
        let line0 = idx as u32;
        let span = line_span(byte_off, byte_off + raw_line.len(), line0);
        byte_off += raw_line.len();
        let cleaned = strip_sv_comments(raw_line, &mut in_block_comment);
        let code = cleaned.trim();
        if code.is_empty() {
            continue;
        }

        // `` `include "defs.svh" ``
        if let Some(rest) = code.strip_prefix("`include ") {
            if let Some(inc) = first_quoted(rest) {
                let s = arena.intern_str(inc);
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

        // `import axi_pkg::*;`
        if let Some(rest) = code.strip_prefix("import ") {
            let pkg = rest
                .split([':', ';', ' '])
                .next()
                .unwrap_or("")
                .trim();
            if !pkg.is_empty() {
                let s = arena.intern_str(pkg);
                doc_children.push(arena.alloc(
                    span,
                    NodePayload::ImportDeclaration {
                        source: s,
                        alias: SourceSlice::EMPTY,
                        modifiers: SyntaxModifiers::NONE,
                        is_reexport: false,
                        is_wildcard: rest.contains("::*"),
                        specifiers: NodeRange::EMPTY,
                    },
                ));
            }
            continue;
        }

        // End of module / interface / package / class
        if code.starts_with("endmodule")
            || code.starts_with("endinterface")
            || code.starts_with("endpackage")
            || code.starts_with("endclass")
        {
            if let Some((mname, mkind, mspan, members, insts)) = active_mod.take() {
                emit_sv_module(&mut arena, &mname, mkind, mspan, members, insts, &mut doc_children);
            }
            continue;
        }

        // Start of module / interface / package / class
        if active_mod.is_none()
            && let Some((mname, mkind)) = parse_sv_container(code)
        {
            active_mod = Some((mname.to_owned(), mkind, span, Vec::new(), Vec::new()));
            continue;
        }

        // `function` / `task`
        if let Some(fname) = parse_sv_routine(code) {
            let ns = arena.intern_str(fname);
            let fid = arena.alloc(
                span,
                NodePayload::FunctionDeclaration {
                    kind: FunctionSyntaxKind::Method,
                    name: ns,
                    receiver_type: SourceSlice::EMPTY,
                    modifiers: SyntaxModifiers::PUBLIC,
                    annotations: NodeRange::EMPTY,
                    parameters: NodeRange::EMPTY,
                    return_type: None,
                    body: None,
                },
            );
            if let Some((_, _, ref mut mspan, ref mut members, _)) = active_mod {
                mspan.end_byte = span.end_byte;
                mspan.end_line = span.end_line;
                members.push(fid);
            } else {
                doc_children.push(fid);
            }
            continue;
        }

        // Hardware module instantiation inside a module: `sub_mod #(...) u_sub (` or `sub_mod u_sub (`
        if let Some((_, _, ref mut mspan, _, ref mut insts)) = active_mod {
            mspan.end_byte = span.end_byte;
            mspan.end_line = span.end_line;
            if let Some(sub_mod) = parse_sv_instantiation(code) {
                let ms = arena.intern_str(sub_mod);
                insts.push(arena.alloc(
                    span,
                    NodePayload::CallExpression {
                        kind: CallSyntaxKind::Constructor,
                        semantics: CallValueSemantics::None,
                        callee: None,
                        receiver: SourceSlice::EMPTY,
                        method: ms,
                        arguments: NodeRange::EMPTY,
                    },
                ));
            }
        }
    }

    if let Some((mname, mkind, mspan, members, insts)) = active_mod {
        emit_sv_module(&mut arena, &mname, mkind, mspan, members, insts, &mut doc_children);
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

fn emit_sv_module(
    arena: &mut UastArena,
    name: &str,
    kind: TypeSyntaxKind,
    span: TextSpan,
    mut members: Vec<NodeId>,
    insts: Vec<NodeId>,
    out: &mut Vec<NodeId>,
) {
    if !insts.is_empty() {
        let range = arena.push_children(&insts);
        let blk = arena.alloc(
            span,
            NodePayload::BlockStatement {
                statements: range,
                has_comment: false,
            },
        );
        arena.set_parents(range, blk);
        let init_name = arena.intern_str("elaborate");
        let init_fn = arena.alloc(
            span,
            NodePayload::FunctionDeclaration {
                kind: FunctionSyntaxKind::Constructor,
                name: init_name,
                receiver_type: SourceSlice::EMPTY,
                modifiers: SyntaxModifiers::PUBLIC,
                annotations: NodeRange::EMPTY,
                parameters: NodeRange::EMPTY,
                return_type: None,
                body: Some(blk),
            },
        );
        arena.set_parent(blk, init_fn);
        members.push(init_fn);
    }
    let ns = arena.intern_str(name);
    let mem_range = arena.push_children(&members);
    let tid = arena.alloc(
        span,
        NodePayload::TypeDeclaration {
            kind,
            name: ns,
            modifiers: SyntaxModifiers::PUBLIC,
            annotations: NodeRange::EMPTY,
            base_types: NodeRange::EMPTY,
            members: mem_range,
        },
    );
    arena.set_parents(mem_range, tid);
    out.push(tid);
}

fn parse_sv_container(code: &str) -> Option<(&str, TypeSyntaxKind)> {
    let (rest, kind) = if let Some(r) = code.strip_prefix("module ") {
        (r, TypeSyntaxKind::Class)
    } else if let Some(r) = code.strip_prefix("interface ") {
        (r, TypeSyntaxKind::Interface)
    } else if let Some(r) = code.strip_prefix("package ") {
        (r, TypeSyntaxKind::Class)
    } else {
        let r = code
            .strip_prefix("virtual class ")
            .or_else(|| code.strip_prefix("class "))?;
        (r, TypeSyntaxKind::Class)
    };
    let rest = rest
        .strip_prefix("automatic ")
        .or_else(|| rest.strip_prefix("static "))
        .unwrap_or(rest);
    let name = rest.split(['#', '(', ';', ' ']).next()?.trim();
    (!name.is_empty()).then_some((name, kind))
}

fn parse_sv_routine(code: &str) -> Option<&str> {
    let rest = if let Some(r) = code.strip_prefix("function ") {
        r
    } else {
        code.strip_prefix("task ")?
    };
    let before_paren = rest.split(['(', ';']).next()?.trim();
    let name = before_paren.split_whitespace().last()?.trim();
    (!name.is_empty()).then_some(name)
}

fn parse_sv_instantiation(code: &str) -> Option<&str> {
    if code.contains('=') || code.starts_with('.') || code.starts_with('(') {
        return None;
    }
    let mut words = code.split_whitespace();
    let first = words.next()?;
    let second = words.next()?;
    if SV_NON_INSTANCE_KEYWORDS.contains(&first) {
        return None;
    }
    if !first
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || b == b'_')
        || first.as_bytes().first().is_none_or(|b| !b.is_ascii_alphabetic() && *b != b'_')
    {
        return None;
    }
    // `axi_router #(.W(32)) u_router (` or `axi_router u_router (`
    if second.starts_with('#') || code.contains('(') {
        let inst_ok = second.starts_with('#')
            || second
                .split('(')
                .next()
                .is_some_and(|w| !w.is_empty() && w.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_'));
        if inst_ok {
            return Some(first);
        }
    }
    None
}

fn first_quoted(s: &str) -> Option<&str> {
    let start = s.find('"')?;
    let rest = &s[start + 1..];
    let end = rest.find('"')?;
    let v = rest[..end].trim();
    (!v.is_empty()).then_some(v)
}

fn strip_sv_comments(line: &str, in_block: &mut bool) -> String {
    let mut out = String::with_capacity(line.len());
    let bytes = line.as_bytes();
    let mut i = 0;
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
