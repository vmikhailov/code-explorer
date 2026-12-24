//! Pure UAST Assembly parser (`.s`, `.S`, `.asm`) — zero `std::fs`.
//!
//! Supports GNU AS / GAS (`.s`/`.S`), ARM/RISC-V/x86, and NASM/MASM (`.asm`):
//! - `.include "..."`, `#include "..."`, `%include "..."`, `INCLUDE ...` -> `ImportDeclaration`
//! - `.macro` / `%macro` / `MACRO` -> `FunctionDeclaration` (`Macro`)
//! - Global/exported/function labels (`.globl`, `.global`, `GLOBAL`, `PUBLIC`, `.type @function`, `PROC`, top-level `label:`) -> `FunctionDeclaration`
//! - `.type @object` / `EQU` / data labels -> `VariableDeclaration`
//! - `call` / `bl` / `jal` / `jsr` / `b` branch-link instructions -> `CallExpression`

use std::collections::HashSet;

use ce_parser_sdk::{
    FileParser, ParseContext, ParseResult, ParserId, is_test_file_path, line_span,
    strip_utf8_bom,
};
use ce_uast::{
    CallSyntaxKind, CallValueSemantics, FunctionSyntaxKind, NodeId, NodePayload, NodeRange,
    SourceSlice, SyntaxModifiers, TextSpan, UastArena,
};

pub const ID: ParserId = ParserId("asm");

#[derive(Debug, Default, Clone, Copy)]
pub struct AsmParser;

impl FileParser for AsmParser {
    #[inline]
    fn id(&self) -> ParserId {
        ID
    }

    #[inline]
    fn extensions(&self) -> &'static [&'static str] {
        &["s", "asm"]
    }

    #[inline]
    fn is_callable_language(&self) -> bool {
        true
    }

    fn is_test_file(&self, rel_path: &str) -> bool {
        is_test_file_path(rel_path)
    }

    fn parse_to_uast(&self, ctx: &ParseContext<'_>) -> ParseResult<(UastArena, NodeId)> {
        Ok(parse_asm_to_uast(ctx.source))
    }
}

pub(crate) fn parse_asm_to_uast(source: &str) -> (UastArena, NodeId) {
    let mut arena = UastArena::with_capacity((source.len() / 32).max(24));
    let (body, base_off) = strip_utf8_bom(source);

    // Pre-pass: collect `.globl`/`.global`/`GLOBAL`/`PUBLIC` and `.type sym, @object` symbols
    let mut globals: HashSet<String> = HashSet::new();
    let mut object_syms: HashSet<String> = HashSet::new();
    for raw_line in body.lines() {
        let code = strip_asm_comment(raw_line).trim();
        if code.is_empty() {
            continue;
        }
        let low = code.to_ascii_lowercase();
        for dir in [".globl ", ".global ", "global ", "public "] {
            if low.starts_with(dir) {
                for sym in code[dir.len()..].split(',') {
                    let s = sym.trim();
                    if is_asm_ident(s) {
                        globals.insert(s.to_owned());
                    }
                }
            }
        }
        if low.starts_with(".type ")
            && let Some((sym_part, kind_part)) = code[6..].split_once(',')
        {
            let sym = sym_part.trim();
            let klow = kind_part.trim().to_ascii_lowercase();
            if is_asm_ident(sym) && (klow.contains("object") || klow.contains("tls_object")) {
                object_syms.insert(sym.to_owned());
            }
        }
    }

    let mut top_kids: Vec<NodeId> = Vec::new();
    let mut current_fn: Option<(String, SyntaxModifiers, TextSpan, Vec<NodeId>, bool)> = None;
    let mut in_block_comment = false;
    let mut cur_off = base_off;
    let mut line_num = 0u32;

    for raw_line in body.split_inclusive('\n') {
        process_asm_line(
            raw_line,
            cur_off,
            line_num,
            &mut in_block_comment,
            &globals,
            &object_syms,
            &mut current_fn,
            &mut arena,
            &mut top_kids,
        );
        cur_off += raw_line.len();
        line_num += 1;
    }
    if cur_off < source.len() {
        process_asm_line(
            &source[cur_off..],
            cur_off,
            line_num,
            &mut in_block_comment,
            &globals,
            &object_syms,
            &mut current_fn,
            &mut arena,
            &mut top_kids,
        );
    }

    if let Some((name, mods, sp, calls, is_macro)) = current_fn.take() {
        flush_asm_fn(&mut arena, &name, mods, sp, &calls, is_macro, &mut top_kids);
    }

    let children = arena.push_children(&top_kids);
    let doc_span = TextSpan {
        start_byte: 0,
        end_byte: source.len() as u32,
        start_line: 0,
        start_col: 0,
        end_line: line_num.saturating_sub(1),
        end_col: 0,
    };
    let root = arena.alloc(doc_span, NodePayload::Document { children });
    arena.set_parents(children, root);
    arena.root = Some(root);
    (arena, root)
}

#[allow(clippy::too_many_arguments)]
fn process_asm_line(
    raw_line: &str,
    line_start: usize,
    line_0based: u32,
    in_block_comment: &mut bool,
    globals: &HashSet<String>,
    object_syms: &HashSet<String>,
    current_fn: &mut Option<(String, SyntaxModifiers, TextSpan, Vec<NodeId>, bool)>,
    arena: &mut UastArena,
    top_kids: &mut Vec<NodeId>,
) {
    let sp = line_span(line_start, line_start + raw_line.len(), line_0based);
    let trimmed_raw = raw_line.trim();
    if *in_block_comment {
        if trimmed_raw.contains("*/") {
            *in_block_comment = false;
        }
        return;
    }
    if trimmed_raw.starts_with("/*") {
        if !trimmed_raw.contains("*/") {
            *in_block_comment = true;
        }
        return;
    }

    // `#include "file.h"` or `#include <file.h>` (preprocessed `.S` assembly)
    if let Some(after) = trimmed_raw.strip_prefix("#include") {
        let inc = after
            .trim()
            .trim_matches(|c| matches!(c, '"' | '<' | '>'))
            .trim();
        if !inc.is_empty() {
            let s = arena.intern_str(inc);
            top_kids.push(arena.alloc(
                sp,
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
        return;
    }

    let code = strip_asm_comment(trimmed_raw).trim();
    if code.is_empty() {
        return;
    }
    let low = code.to_ascii_lowercase();

    // `.include "foo.inc"`, `%include "foo.inc"`, `INCLUDE foo.inc`
    for dir in [".include ", "%include ", "include "] {
        if low.starts_with(dir) {
            let inc = code[dir.len()..].trim().trim_matches(['"', '\'']);
            if !inc.is_empty() {
                let s = arena.intern_str(inc);
                top_kids.push(arena.alloc(
                    sp,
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
            return;
        }
    }

    // `.macro name` or `%macro name`
    for mdir in [".macro ", "%macro "] {
        if low.starts_with(mdir) {
            let mname = code[mdir.len()..]
                .split(|c: char| c.is_ascii_whitespace() || c == ',' || c == '(')
                .next()
                .unwrap_or("")
                .trim();
            if is_asm_ident(mname) {
                if let Some((n, m, s, c, is_m)) = current_fn.take() {
                    flush_asm_fn(arena, &n, m, s, &c, is_m, top_kids);
                }
                *current_fn = Some((
                    mname.to_owned(),
                    SyntaxModifiers::PUBLIC,
                    sp,
                    Vec::new(),
                    true,
                ));
            }
            return;
        }
    }
    if low == ".endm" || low == "%endmacro" {
        if let Some((n, m, s, c, is_m)) = current_fn.take() {
            flush_asm_fn(arena, &n, m, s, &c, is_m, top_kids);
        }
        return;
    }

    // MASM `MyFunc PROC` / `MyFunc ENDP` / `MyMacro MACRO` / `ENDM`
    let mut parts = code.split_whitespace();
    if let (Some(first), Some(second)) = (parts.next(), parts.next()) {
        let sec_low = second.to_ascii_lowercase();
        if sec_low == "proc" && is_asm_ident(first) {
            if let Some((n, m, s, c, is_m)) = current_fn.take() {
                flush_asm_fn(arena, &n, m, s, &c, is_m, top_kids);
            }
            let mods = if globals.contains(first) {
                SyntaxModifiers::PUBLIC
            } else {
                SyntaxModifiers::PRIVATE
            };
            *current_fn = Some((first.to_owned(), mods, sp, Vec::new(), false));
            return;
        }
        if sec_low == "endp" {
            if let Some((n, m, s, c, is_m)) = current_fn.take() {
                flush_asm_fn(arena, &n, m, s, &c, is_m, top_kids);
            }
            return;
        }
        if sec_low == "macro" && is_asm_ident(first) {
            if let Some((n, m, s, c, is_m)) = current_fn.take() {
                flush_asm_fn(arena, &n, m, s, &c, is_m, top_kids);
            }
            *current_fn = Some((
                first.to_owned(),
                SyntaxModifiers::PUBLIC,
                sp,
                Vec::new(),
                true,
            ));
            return;
        }
        if sec_low == "equ" && is_asm_ident(first) {
            let ns = arena.intern_str(first);
            top_kids.push(arena.alloc(
                sp,
                NodePayload::VariableDeclaration {
                    name: ns,
                    modifiers: SyntaxModifiers::PUBLIC.union(SyntaxModifiers::CONST),
                    is_global: true,
                    type_ref: None,
                    initializer: None,
                },
            ));
            return;
        }
    }

    // Label `symbol:` (skip local/compiler labels like `.L1:`, `1:`, `LBB0_1:`, `%%loop:`)
    let mut rest = code;
    if let Some((lbl_raw, after_colon)) = code.split_once(':') {
        let lbl = lbl_raw.trim();
        if is_asm_ident(lbl) && !is_local_asm_label(lbl) {
            if object_syms.contains(lbl) {
                let ns = arena.intern_str(lbl);
                top_kids.push(arena.alloc(
                    sp,
                    NodePayload::VariableDeclaration {
                        name: ns,
                        modifiers: if globals.contains(lbl) {
                            SyntaxModifiers::PUBLIC
                        } else {
                            SyntaxModifiers::PRIVATE
                        },
                        is_global: true,
                        type_ref: None,
                        initializer: None,
                    },
                ));
            } else {
                if let Some((n, m, s, c, is_m)) = current_fn.take() {
                    flush_asm_fn(arena, &n, m, s, &c, is_m, top_kids);
                }
                let mods = if globals.contains(lbl) {
                    SyntaxModifiers::PUBLIC
                } else {
                    SyntaxModifiers::PRIVATE
                };
                *current_fn = Some((lbl.to_owned(), mods, sp, Vec::new(), false));
            }
            rest = after_colon.trim();
            if rest.is_empty() {
                return;
            }
        }
    }

    // Call / branch-with-link instructions: `call target`, `bl target`, `jal target`, `jsr target`
    let mut instr_parts = rest.split_whitespace();
    if let (Some(op), Some(target_raw)) = (instr_parts.next(), instr_parts.next()) {
        let op_low = op.to_ascii_lowercase();
        if matches!(
            op_low.as_str(),
            "call" | "callq" | "bl" | "blx" | "jal" | "jsr" | "bsr"
        ) {
            let target = target_raw
                .trim_end_matches([',', '@'])
                .split('@')
                .next()
                .unwrap_or("")
                .trim();
            if is_asm_ident(target)
                && !is_local_asm_label(target)
                && !target.starts_with('*')
                && !target.starts_with('%')
            {
                let ms = arena.intern_str(target);
                let call = arena.alloc(
                    sp,
                    NodePayload::CallExpression {
                        kind: CallSyntaxKind::Function,
                        semantics: CallValueSemantics::None,
                        callee: None,
                        receiver: SourceSlice::EMPTY,
                        method: ms,
                        arguments: NodeRange::EMPTY,
                    },
                );
                if let Some((_, _, _, calls, _)) = current_fn.as_mut() {
                    calls.push(call);
                } else {
                    top_kids.push(call);
                }
            }
        }
    }
}

fn flush_asm_fn(
    arena: &mut UastArena,
    name: &str,
    mods: SyntaxModifiers,
    sp: TextSpan,
    calls: &[NodeId],
    is_macro: bool,
    out: &mut Vec<NodeId>,
) {
    let ns = arena.intern_str(name);
    let body = if calls.is_empty() {
        None
    } else {
        let stmts = arena.push_children(calls);
        let blk = arena.alloc(
            sp,
            NodePayload::BlockStatement {
                statements: stmts,
                has_comment: false,
            },
        );
        arena.set_parents(stmts, blk);
        Some(blk)
    };
    let fn_id = arena.alloc(
        sp,
        NodePayload::FunctionDeclaration {
            kind: if is_macro {
                FunctionSyntaxKind::Macro
            } else {
                FunctionSyntaxKind::Function
            },
            name: ns,
            receiver_type: SourceSlice::EMPTY,
            modifiers: mods,
            annotations: NodeRange::EMPTY,
            parameters: NodeRange::EMPTY,
            return_type: None,
            body,
        },
    );
    if let Some(b) = body {
        arena.set_parent(b, fn_id);
    }
    out.push(fn_id);
}

fn strip_asm_comment(line: &str) -> &str {
    let bytes = line.as_bytes();
    let mut i = 0usize;
    let mut in_sq = false;
    let mut in_dq = false;
    while i < bytes.len() {
        let b = bytes[i];
        if (in_sq || in_dq) && b == b'\\' {
            i += 1 + line[i + 1..].chars().next().map_or(0, char::len_utf8);
            continue;
        }
        if !in_sq && b == b'"' {
            in_dq = !in_dq;
        } else if !in_dq && b == b'\'' {
            in_sq = !in_sq;
        } else if !in_sq && !in_dq {
            if b == b';' {
                return &line[..i];
            }
            if b == b'/' && bytes.get(i + 1) == Some(&b'/') {
                return &line[..i];
            }
            // `#` comment when preceded by start-of-line or whitespace (avoid ARM `#imm` if possible,
            // though ARM `#` immediates are preceded by `, ` — actually `#` at line start is always comment)
            if b == b'#' && i == 0 {
                return "";
            }
        }
        i += 1;
    }
    line
}

fn is_asm_ident(s: &str) -> bool {
    !s.is_empty()
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b'$'))
        && s.bytes()
            .next()
            .is_some_and(|b| b.is_ascii_alphabetic() || matches!(b, b'_' | b'.'))
}

fn is_local_asm_label(s: &str) -> bool {
    s.starts_with(".L")
        || s.starts_with(".l")
        || s.starts_with("LBB")
        || s.starts_with("l_")
        || s.starts_with("..")
        || s.bytes().all(|b| b.is_ascii_digit())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_gas_and_nasm_assembly_labels_includes_macros_and_calls() {
        let src = r#"
#include "asm_defs.h"
.include "macros.inc"
.globl fast_crc32
.type fast_crc32, @function
.type crc_table, @object

.macro SAVE_REGS
    push rbx
.endm

crc_table:
    .long 0x1234

fast_crc32:
.Lloop:
    call crc_step
    bl helper_finish
    ret
"#;
        let (arena, _) = AsmParser
            .parse_to_uast(&ParseContext::new("arch/x86/crc.S", src))
            .expect("parse asm");

        let imports: Vec<_> = arena
            .nodes
            .iter()
            .filter_map(|n| match &n.payload {
                NodePayload::ImportDeclaration { source, .. } => Some(arena.slice_str(*source, src)),
                _ => None,
            })
            .collect();
        assert_eq!(imports, vec!["asm_defs.h", "macros.inc"]);

        let fns: Vec<_> = arena
            .nodes
            .iter()
            .filter_map(|n| match &n.payload {
                NodePayload::FunctionDeclaration { name, .. } => Some(arena.slice_str(*name, src)),
                _ => None,
            })
            .collect();
        assert!(fns.contains(&"SAVE_REGS"));
        assert!(fns.contains(&"fast_crc32"));
        assert!(!fns.contains(&".Lloop"));

        let vars: Vec<_> = arena
            .nodes
            .iter()
            .filter_map(|n| match &n.payload {
                NodePayload::VariableDeclaration { name, .. } => Some(arena.slice_str(*name, src)),
                _ => None,
            })
            .collect();
        assert_eq!(vars, vec!["crc_table"]);

        let calls: Vec<_> = arena
            .nodes
            .iter()
            .filter_map(|n| match &n.payload {
                NodePayload::CallExpression { method, .. } => Some(arena.slice_str(*method, src)),
                _ => None,
            })
            .collect();
        assert_eq!(calls, vec!["crc_step", "helper_finish"]);
    }
}
