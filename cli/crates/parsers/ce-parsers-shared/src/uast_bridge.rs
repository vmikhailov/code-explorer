//! Universal `ParsedFile -> UastArena` bridge so **every** `LanguageParser` (OOP, procedural,
//! functional, and infra) emits a populated, valid UAST [`NodePayload::Document`] even when a
//! dedicated expression-level CST-to-UAST converter has not yet been written for that grammar.

use ce_ontology::{NodeKind, RelationshipKind};
use ce_uast::{
    CallSyntaxKind, CallValueSemantics, FunctionSyntaxKind, MemberSyntaxKind, NodeId, NodePayload,
    NodeRange, SourceSlice, SqlOperationKind, SyntaxModifiers, TextSpan, TypeSyntaxKind, UastArena,
};

use crate::ir::ParsedFile;

/// Converts a parsed file IR into a canonical [`UastArena`] rooted at [`NodePayload::Document`].
pub fn build_uast_from_parsed_file(pf: &ParsedFile, source: &str) -> (UastArena, NodeId) {
    let mut arena = UastArena::with_capacity(pf.nodes.len() + pf.unresolved_refs.len() + 4);
    let line_starts = compute_line_starts(source);
    let mut doc_children = Vec::with_capacity(pf.nodes.len() + pf.unresolved_refs.len());

    // 1. Emit imports (`DependsOn` unresolved refs from file)
    for uref in &pf.unresolved_refs {
        let span = span_for_line(source, &line_starts, uref.line.unwrap_or(1));
        let slice = find_slice_in_line(source, span, &uref.target_name);
        match uref.kind {
            RelationshipKind::DependsOn => {
                let id = arena.alloc(
                    span,
                    NodePayload::ImportDeclaration {
                        source: slice,
                        alias: SourceSlice::EMPTY,
                        modifiers: ce_uast::SyntaxModifiers::NONE,
                        is_reexport: false,
                        is_wildcard: false,
                        specifiers: NodeRange::EMPTY,
                    },
                );
                doc_children.push(id);
            }
            RelationshipKind::Calls => {
                let id = arena.alloc(
                    span,
                    NodePayload::CallExpression {
                        kind: CallSyntaxKind::Function,
                        semantics: CallValueSemantics::None,
                        callee: None,
                        receiver: SourceSlice::EMPTY,
                        method: slice,
                        arguments: NodeRange::EMPTY,
                    },
                );
                doc_children.push(id);
            }
            _ => {}
        }
    }

    // 2. Emit declarations from extracted nodes
    for node in &pf.nodes {
        let start_line = node
            .prop("start_line")
            .and_then(|v| v.as_u64())
            .unwrap_or(1) as u32;
        let end_line = node
            .prop("end_line")
            .and_then(|v| v.as_u64())
            .unwrap_or(start_line as u64) as u32;
        let span = span_for_lines(source, &line_starts, start_line, end_line);
        let name_slice = find_slice_in_line(source, span, &node.name);

        match node.kind {
            NodeKind::Type | NodeKind::Message | NodeKind::CloudResource | NodeKind::Module => {
                let type_kind =
                    TypeSyntaxKind::from_type_kind_str(node.prop("type_kind").and_then(|v| v.as_str()));
                let id = arena.alloc(
                    span,
                    NodePayload::TypeDeclaration {
                        kind: type_kind,
                        name: name_slice,
                        modifiers: SyntaxModifiers::NONE,
                        annotations: NodeRange::EMPTY,
                        base_types: NodeRange::EMPTY,
                        members: NodeRange::EMPTY,
                    },
                );
                doc_children.push(id);
            }
            NodeKind::Function | NodeKind::Procedure | NodeKind::Policy | NodeKind::Test => {
                let id = arena.alloc(
                    span,
                    NodePayload::FunctionDeclaration {
                        kind: FunctionSyntaxKind::Function,
                        name: name_slice,
                        receiver_type: SourceSlice::EMPTY,
                        modifiers: SyntaxModifiers::NONE,
                        annotations: NodeRange::EMPTY,
                        parameters: NodeRange::EMPTY,
                        return_type: None,
                        body: None,
                    },
                );
                doc_children.push(id);
            }
            NodeKind::Member => {
                let id = arena.alloc(
                    span,
                    NodePayload::MemberDeclaration {
                        kind: MemberSyntaxKind::Field,
                        name: name_slice,
                        modifiers: SyntaxModifiers::NONE,
                        type_ref: None,
                        initializer: None,
                        annotations: NodeRange::EMPTY,
                    },
                );
                doc_children.push(id);
            }
            NodeKind::Query => {
                let id = arena.alloc(
                    span,
                    NodePayload::SqlStatement {
                        operation: SqlOperationKind::Unknown,
                        raw_sql: SourceSlice::new(span.start_byte as usize, span.end_byte as usize),
                    },
                );
                doc_children.push(id);
            }
            _ => {}
        }
    }

    let range = arena.push_children(&doc_children);
    let total_lines = line_starts.len().saturating_sub(1) as u32;
    let doc_span = TextSpan {
        start_byte: 0,
        end_byte: source.len() as u32,
        start_line: 0,
        start_col: 0,
        end_line: total_lines,
        end_col: 0,
    };
    let root = arena.alloc(doc_span, NodePayload::Document { children: range });
    (arena, root)
}

fn compute_line_starts(source: &str) -> Vec<usize> {
    let mut starts = vec![0usize];
    for (idx, b) in source.bytes().enumerate() {
        if b == b'\n' {
            starts.push(idx + 1);
        }
    }
    starts
}

fn span_for_line(source: &str, line_starts: &[usize], line_1based: u32) -> TextSpan {
    span_for_lines(source, line_starts, line_1based, line_1based)
}

fn span_for_lines(
    source: &str,
    line_starts: &[usize],
    start_1based: u32,
    end_1based: u32,
) -> TextSpan {
    let s_idx = start_1based.saturating_sub(1) as usize;
    let e_idx = end_1based.saturating_sub(1).max(s_idx as u32) as usize;
    let start_byte = line_starts.get(s_idx).copied().unwrap_or(0);
    let end_byte = line_starts
        .get(e_idx + 1)
        .copied()
        .unwrap_or(source.len());
    TextSpan {
        start_byte: start_byte as u32,
        end_byte: end_byte as u32,
        start_line: s_idx as u32,
        start_col: 0,
        end_line: e_idx as u32,
        end_col: 0,
    }
}

fn find_slice_in_line(source: &str, span: TextSpan, needle: &str) -> SourceSlice {
    if needle.is_empty() {
        return SourceSlice::EMPTY;
    }
    let start = (span.start_byte as usize).min(source.len());
    let end = (span.end_byte as usize).min(source.len());
    if start <= end
        && source.is_char_boundary(start)
        && source.is_char_boundary(end)
        && let Some(pos) = source[start..end].find(needle)
    {
        let s = start + pos;
        return SourceSlice::new(s, s + needle.len());
    }
    SourceSlice::EMPTY
}
