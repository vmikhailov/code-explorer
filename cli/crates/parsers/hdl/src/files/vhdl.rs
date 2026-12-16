//! Pure UAST VHDL parser (`.vhd`, `.vhdl`) — zero `std::fs`.
//!
//! Extracts:
//! - `library ieee; use work.pkg.all;` -> `ImportDeclaration`
//! - `entity Name is` / `architecture Arch of Name is` / `package Name is` -> `TypeDeclaration`
//! - `procedure` / `function` -> `FunctionDeclaration`
//! - Component & direct entity instantiations (`u1: entity work.sub_block port map (...)`) -> `CallExpression(Constructor)`

use ce_parser_sdk::{FileParser, ParseContext, ParseResult, ParserId, is_test_file_path, line_span};
use ce_uast::{
    CallSyntaxKind, CallValueSemantics, FunctionSyntaxKind, NodeId, NodePayload, NodeRange,
    SourceSlice, SyntaxModifiers, TextSpan, TypeSyntaxKind, UastArena,
};

pub const ID: ParserId = ParserId("vhdl");

#[derive(Debug, Default, Clone, Copy)]
pub struct VhdlParser;

impl FileParser for VhdlParser {
    #[inline]
    fn id(&self) -> ParserId {
        ID
    }

    #[inline]
    fn extensions(&self) -> &'static [&'static str] {
        &["vhd", "vhdl"]
    }

    fn is_test_file(&self, rel_path: &str) -> bool {
        let lower = rel_path.replace('\\', "/").to_ascii_lowercase();
        let fname = lower.rsplit('/').next().unwrap_or(&lower);
        fname.starts_with("tb_")
            || fname.ends_with("_tb.vhd")
            || fname.ends_with("_tb.vhdl")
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
        Ok(parse_vhdl(ctx.source))
    }
}

fn parse_vhdl(source: &str) -> (UastArena, NodeId) {
    let mut arena = UastArena::with_capacity((source.len() / 48).max(32));
    let mut doc_children = Vec::new();
    let mut active_arch: Option<(String, TextSpan, Vec<NodeId>, Vec<NodeId>)> = None;
    let mut byte_off = 0usize;

    for (idx, raw_line) in source.split_inclusive('\n').enumerate() {
        let line0 = idx as u32;
        let span = line_span(byte_off, byte_off + raw_line.len(), line0);
        byte_off += raw_line.len();
        let code = raw_line.split("--").next().unwrap_or("").trim();
        if code.is_empty() {
            continue;
        }
        let low = code.to_ascii_lowercase();

        // `use work.alu_pkg.all;`
        if let Some(rest) = low.strip_prefix("use ") {
            let orig = code[4..4 + rest.len()]
                .split(';')
                .next()
                .unwrap_or("")
                .trim();
            let clean = orig.strip_suffix(".all").or_else(|| orig.strip_suffix(".ALL")).unwrap_or(orig);
            if !clean.is_empty() {
                let s = arena.intern_str(clean);
                doc_children.push(arena.alloc(
                    span,
                    NodePayload::ImportDeclaration {
                        source: s,
                        alias: SourceSlice::EMPTY,
                        modifiers: SyntaxModifiers::NONE,
                        is_reexport: false,
                        is_wildcard: orig.to_ascii_lowercase().ends_with(".all"),
                        specifiers: NodeRange::EMPTY,
                    },
                ));
            }
            continue;
        }

        // `entity AluTop is` / `package AluPkg is`
        if let Some(rest) = low.strip_prefix("entity ") {
            let name = code[7..7 + rest.len()]
                .split_whitespace()
                .next()
                .unwrap_or("")
                .trim();
            if !name.is_empty() {
                let ns = arena.intern_str(name);
                doc_children.push(arena.alloc(
                    span,
                    NodePayload::TypeDeclaration {
                        kind: TypeSyntaxKind::Interface,
                        name: ns,
                        modifiers: SyntaxModifiers::PUBLIC,
                        annotations: NodeRange::EMPTY,
                        base_types: NodeRange::EMPTY,
                        members: NodeRange::EMPTY,
                    },
                ));
            }
            continue;
        }
        if let Some(rest) = low.strip_prefix("package ")
            && !rest.starts_with("body ")
        {
            let name = code[8..8 + rest.len()]
                .split_whitespace()
                .next()
                .unwrap_or("")
                .trim();
            if !name.is_empty() {
                let ns = arena.intern_str(name);
                doc_children.push(arena.alloc(
                    span,
                    NodePayload::TypeDeclaration {
                        kind: TypeSyntaxKind::Class,
                        name: ns,
                        modifiers: SyntaxModifiers::PUBLIC,
                        annotations: NodeRange::EMPTY,
                        base_types: NodeRange::EMPTY,
                        members: NodeRange::EMPTY,
                    },
                ));
            }
            continue;
        }

        // `architecture rtl of AluTop is`
        if let Some(rest) = low.strip_prefix("architecture ") {
            if let Some((old_name, old_span, old_m, old_i)) = active_arch.take() {
                emit_vhdl_arch(&mut arena, &old_name, old_span, old_m, old_i, &mut doc_children);
            }
            let words: Vec<&str> = code[13..13 + rest.len()].split_whitespace().collect();
            let arch_name = if words.len() >= 3 && words[1].eq_ignore_ascii_case("of") {
                format!("{}_{}", words[2], words[0])
            } else {
                words.first().copied().unwrap_or("arch").to_owned()
            };
            active_arch = Some((arch_name, span, Vec::new(), Vec::new()));
            continue;
        }
        if low.starts_with("end architecture") {
            if let Some((name, s, m, i)) = active_arch.take() {
                emit_vhdl_arch(&mut arena, &name, s, m, i, &mut doc_children);
            }
            continue;
        }

        // `function` / `procedure`
        if low.starts_with("function ") || low.starts_with("procedure ") {
            let kw_len = if low.starts_with("function ") { 9 } else { 10 };
            let name = code[kw_len..]
                .split(['(', ' ', ';'])
                .next()
                .unwrap_or("")
                .trim();
            if !name.is_empty() {
                let ns = arena.intern_str(name);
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
                        body: None,
                    },
                );
                if let Some((_, ref mut aspan, ref mut members, _)) = active_arch {
                    aspan.end_byte = span.end_byte;
                    aspan.end_line = span.end_line;
                    members.push(fid);
                } else {
                    doc_children.push(fid);
                }
            }
            continue;
        }

        // Instantiation: `u_alu : entity work.alu_core port map (...)` or `u_alu : alu_core port map (...)`
        if let Some((_, ref mut aspan, _, ref mut insts)) = active_arch {
            aspan.end_byte = span.end_byte;
            aspan.end_line = span.end_line;
            if let Some(target) = parse_vhdl_instantiation(code, &low) {
                let ts = arena.intern_str(target);
                insts.push(arena.alloc(
                    span,
                    NodePayload::CallExpression {
                        kind: CallSyntaxKind::Constructor,
                        semantics: CallValueSemantics::None,
                        callee: None,
                        receiver: SourceSlice::EMPTY,
                        method: ts,
                        arguments: NodeRange::EMPTY,
                    },
                ));
            }
        }
    }

    if let Some((name, s, m, i)) = active_arch {
        emit_vhdl_arch(&mut arena, &name, s, m, i, &mut doc_children);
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

fn emit_vhdl_arch(
    arena: &mut UastArena,
    name: &str,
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
            kind: TypeSyntaxKind::Class,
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

fn parse_vhdl_instantiation<'a>(code: &'a str, low: &str) -> Option<&'a str> {
    let colon = code.find(':')?;
    if code.as_bytes().get(colon + 1) == Some(&b'=') {
        return None;
    }
    let after = code[colon + 1..].trim_start();
    let after_low = low[colon + 1..].trim_start();
    if let Some(rest) = after_low.strip_prefix("entity ") {
        let entity_raw = after[7..7 + rest.len()]
            .split(['(', ' ', ';'])
            .next()
            .unwrap_or("")
            .trim();
        let leaf = entity_raw.rsplit('.').next().unwrap_or(entity_raw);
        return (!leaf.is_empty()).then_some(leaf);
    }
    if after_low.contains("port map") || after_low.contains("generic map") {
        let comp = after
            .split_whitespace()
            .next()
            .unwrap_or("")
            .trim();
        if !comp.is_empty() && !comp.eq_ignore_ascii_case("component") {
            return Some(comp);
        }
    }
    None
}
