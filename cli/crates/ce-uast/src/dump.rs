//! Canonical UAST JSONL serializer matching C# `DumpUastCommandHandler.cs` 1-to-1
//! for differential UAST verification across thousands of multi-language source files.

use std::fmt::Write;

use crate::arena::UastArena;
use crate::kinds::SyntaxModifiers;
use crate::node::NodePayload;
use crate::span::{NodeId, TextSpan};

/// Serializes a parsed [`UastArena`] rooted at `root` into a single canonical JSONL line
/// identical in schema to C# `ce dump-uast`.
pub fn serialize_document_line(
    arena: &UastArena,
    root: NodeId,
    rel_path: &str,
    lang: &str,
    source: &str,
) -> String {
    let mut out = String::with_capacity(2048);
    out.push_str("{\"file\":");
    write_json_str(&mut out, rel_path);
    out.push_str(",\"lang\":");
    write_json_str(&mut out, lang);
    out.push_str(",\"nodes\":[");

    let mut first = true;
    let mut top_kids = Vec::new();
    arena.visit_direct_children(root, |c| top_kids.push(c));
    for c in top_kids {
        write_semantic_node(&mut out, arena, c, source, &mut first);
    }

    out.push_str("]}");
    out
}

const KIND_NAMESPACE: &str = "Namespace";
const KIND_IMPORT: &str = "Import";
const KIND_PARAMETER: &str = "Parameter";
const KIND_CATCH: &str = "Catch";
const KIND_CALL: &str = "Call";
const KIND_LAMBDA: &str = "Lambda";
const KIND_RETURN: &str = "Return";
const UAST_KIND_ANNOTATION: &str = "Annotation";
const UAST_KIND_ASYNC: &str = "Async";
const UAST_KIND_CONST: &str = "Const";
const UAST_KIND_CONTROLFLOW: &str = "ControlFlow";
const UAST_KIND_FUNCTIONDECL: &str = "FunctionDecl";
const UAST_KIND_LITERAL: &str = "Literal";
const UAST_KIND_MEMBERDECL: &str = "MemberDecl";
const UAST_KIND_TYPEDECL: &str = "TypeDecl";
const UAST_KIND_VARIABLEDECL: &str = "VariableDecl";
const UAST_KIND_EFFECTBLOCK: &str = "EffectBlock";

fn write_semantic_node(
    out: &mut String,
    arena: &UastArena,
    id: NodeId,
    source: &str,
    first: &mut bool,
) {
    let Some(node) = arena.get(id) else {
        return;
    };

    let mut direct_kids = Vec::new();
    arena.visit_direct_children(id, |c| direct_kids.push(c));

    match &node.payload {
        NodePayload::NamespaceDeclaration {
            name,
            ..
        } => {
            write_node(
                out,
                arena,
                source,
                first,
                KIND_NAMESPACE,
                None,
                non_empty(name.as_trimmed(source)),
                SyntaxModifiers::NONE,
                None,
                node.span,
                &direct_kids,
            );
        }
        NodePayload::ImportDeclaration {
            source: mod_path,
            alias,
            ..
        } => {
            write_node(
                out,
                arena,
                source,
                first,
                KIND_IMPORT,
                None,
                non_empty(alias.as_trimmed(source)),
                SyntaxModifiers::NONE,
                non_empty(mod_path.as_trimmed(source)),
                node.span,
                &direct_kids,
            );
        }
        NodePayload::TypeDeclaration {
            kind,
            name,
            modifiers,
            ..
        } => {
            write_node(
                out,
                arena,
                source,
                first,
                UAST_KIND_TYPEDECL,
                Some(&format!("{kind:?}")),
                non_empty(name.as_trimmed(source)),
                *modifiers,
                None,
                node.span,
                &direct_kids,
            );
        }
        NodePayload::FunctionDeclaration {
            kind,
            name,
            modifiers,
            ..
        } => {
            write_node(
                out,
                arena,
                source,
                first,
                UAST_KIND_FUNCTIONDECL,
                Some(&format!("{kind:?}")),
                non_empty(name.as_trimmed(source)),
                *modifiers,
                None,
                node.span,
                &direct_kids,
            );
        }
        NodePayload::MemberDeclaration {
            kind,
            name,
            modifiers,
            ..
        } => {
            write_node(
                out,
                arena,
                source,
                first,
                UAST_KIND_MEMBERDECL,
                Some(&format!("{kind:?}")),
                non_empty(name.as_trimmed(source)),
                *modifiers,
                None,
                node.span,
                &direct_kids,
            );
        }
        NodePayload::VariableDeclaration {
            name,
            modifiers,
            ..
        } => {
            let sub = if modifiers.contains(SyntaxModifiers::CONST) {
                Some(UAST_KIND_CONST)
            } else {
                None
            };
            write_node(
                out,
                arena,
                source,
                first,
                UAST_KIND_VARIABLEDECL,
                sub,
                non_empty(name.as_trimmed(source)),
                *modifiers,
                None,
                node.span,
                &direct_kids,
            );
        }
        NodePayload::ParameterDeclaration {
            name,
            type_ref,
            ..
        } => {
            let ty_val = type_ref.and_then(|tid| {
                arena.get(tid).and_then(|tn| match &tn.payload {
                    NodePayload::TypeReference { name, .. } => non_empty(name.as_trimmed(source)),
                    _ => None,
                })
            });
            write_node(
                out,
                arena,
                source,
                first,
                KIND_PARAMETER,
                None,
                non_empty(name.as_trimmed(source)),
                SyntaxModifiers::NONE,
                ty_val,
                node.span,
                &direct_kids,
            );
        }
        NodePayload::Annotation { name, .. } => {
            write_node(
                out,
                arena,
                source,
                first,
                UAST_KIND_ANNOTATION,
                None,
                non_empty(name.as_trimmed(source)),
                SyntaxModifiers::NONE,
                None,
                node.span,
                &direct_kids,
            );
        }
        NodePayload::ControlFlowStatement { kind, .. } => {
            write_node(
                out,
                arena,
                source,
                first,
                UAST_KIND_CONTROLFLOW,
                Some(&format!("{kind:?}")),
                None,
                SyntaxModifiers::NONE,
                None,
                node.span,
                &direct_kids,
            );
        }
        NodePayload::CatchClause {
            exception_type,
            ..
        } => {
            write_node(
                out,
                arena,
                source,
                first,
                KIND_CATCH,
                None,
                None,
                SyntaxModifiers::NONE,
                non_empty(exception_type.as_trimmed(source)),
                node.span,
                &direct_kids,
            );
        }
        NodePayload::CallExpression {
            kind,
            method,
            receiver,
            ..
        } => {
            write_node(
                out,
                arena,
                source,
                first,
                KIND_CALL,
                Some(&format!("{kind:?}")),
                non_empty(method.as_trimmed(source)),
                SyntaxModifiers::NONE,
                non_empty(receiver.as_trimmed(source)),
                node.span,
                &direct_kids,
            );
        }
        NodePayload::LiteralExpression { kind, value, .. } => {
            write_node(
                out,
                arena,
                source,
                first,
                UAST_KIND_LITERAL,
                Some(&format!("{kind:?}")),
                None,
                SyntaxModifiers::NONE,
                non_empty(value.as_str(source)),
                node.span,
                &direct_kids,
            );
        }
        NodePayload::LambdaExpression { is_async, .. } => {
            write_node(
                out,
                arena,
                source,
                first,
                KIND_LAMBDA,
                if *is_async { Some(UAST_KIND_ASYNC) } else { None },
                None,
                SyntaxModifiers::NONE,
                None,
                node.span,
                &direct_kids,
            );
        }
        NodePayload::ReturnStatement { .. } => {
            write_node(
                out,
                arena,
                source,
                first,
                KIND_RETURN,
                None,
                None,
                SyntaxModifiers::NONE,
                None,
                node.span,
                &direct_kids,
            );
        }
        NodePayload::EffectBlock {
            builder, is_async, ..
        } => {
            write_node(
                out,
                arena,
                source,
                first,
                UAST_KIND_EFFECTBLOCK,
                if *is_async {
                    Some(UAST_KIND_ASYNC)
                } else {
                    None
                },
                non_empty(builder.as_trimmed(source)),
                if *is_async {
                    SyntaxModifiers::ASYNC
                } else {
                    SyntaxModifiers::NONE
                },
                None,
                node.span,
                &direct_kids,
            );
        }
        _ => {
            // Transparent structural wrappers (Block, SyntaxList, Argument, expression wrappers, etc.)
            for c in direct_kids {
                write_semantic_node(out, arena, c, source, first);
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn write_node(
    out: &mut String,
    arena: &UastArena,
    source: &str,
    first: &mut bool,
    kind: &str,
    sub_kind: Option<&str>,
    name: Option<&str>,
    modifiers: SyntaxModifiers,
    value: Option<&str>,
    span: TextSpan,
    children: &[NodeId],
) {
    if !*first {
        out.push(',');
    }
    *first = false;

    out.push_str("{\"k\":");
    write_json_str(out, kind);
    let (sc, ec) = utf16_line_columns(source, span);
    let _ = write!(
        out,
        ",\"s\":[{},{},{},{}]",
        span.start_line, sc, span.end_line, ec
    );
    if let Some(sk) = sub_kind {
        out.push_str(",\"sub\":");
        write_json_str(out, sk);
    }
    if let Some(n) = name {
        out.push_str(",\"n\":");
        write_json_str(out, n);
    }
    if modifiers != SyntaxModifiers::NONE {
        out.push_str(",\"m\":");
        write_json_str(out, &format_modifiers(modifiers));
    }
    if let Some(v) = value {
        out.push_str(",\"val\":");
        write_json_str(out, v);
    }

    if !children.is_empty() {
        let mark = out.len();
        out.push_str(",\"c\":[");
        let mut child_first = true;
        for &c in children {
            write_semantic_node(out, arena, c, source, &mut child_first);
        }
        if child_first {
            // No semantic children were emitted — drop empty `"c":[`
            out.truncate(mark);
        } else {
            out.push(']');
        }
    }
    out.push('}');
}

#[inline]
fn non_empty(s: &str) -> Option<&str> {
    if s.is_empty() { None } else { Some(s) }
}

/// Converts Tree-sitter UTF-8 byte columns into UTF-16 code unit columns (matching C# `TextSpan`).
/// Fast-paths pure ASCII lines in O(1).
#[inline]
fn utf16_line_columns(source: &str, span: TextSpan) -> (u32, u32) {
    let sc = byte_offset_to_utf16_col(source, span.start_byte as usize, span.start_col);
    let ec = byte_offset_to_utf16_col(source, span.end_byte as usize, span.end_col);
    (sc, ec)
}

#[inline]
fn byte_offset_to_utf16_col(source: &str, byte_offset: usize, byte_col: u32) -> u32 {
    let col = byte_col as usize;
    if byte_offset < col || byte_offset > source.len() {
        return byte_col;
    }
    let line_start = byte_offset - col;
    if !source.is_char_boundary(line_start) || !source.is_char_boundary(byte_offset) {
        return byte_col;
    }
    let prefix = &source[line_start..byte_offset];
    if prefix.is_ascii() {
        byte_col
    } else {
        prefix.encode_utf16().count() as u32
    }
}

const VISIBILITY_MODIFIER_FLAGS: &[(SyntaxModifiers, &str)] = &[
    (SyntaxModifiers::PUBLIC, "Public"),
    (SyntaxModifiers::PRIVATE, "Private"),
    (SyntaxModifiers::PROTECTED, "Protected"),
    (SyntaxModifiers::INTERNAL, "Internal"),
];

const OOP_MODIFIER_FLAGS: &[(SyntaxModifiers, &str)] = &[
    (SyntaxModifiers::STATIC, "Static"),
    (SyntaxModifiers::ABSTRACT, "Abstract"),
    (SyntaxModifiers::VIRTUAL, "Virtual"),
    (SyntaxModifiers::OVERRIDE, "Override"),
    (SyntaxModifiers::SEALED, "Sealed"),
    (SyntaxModifiers::READONLY, "ReadOnly"),
    (SyntaxModifiers::CONST, "Const"),
    (SyntaxModifiers::ASYNC, "Async"),
];

const LANG_MODIFIER_FLAGS: &[(SyntaxModifiers, &str)] = &[
    (SyntaxModifiers::UNSAFE, "Unsafe"),
    (SyntaxModifiers::EXTERN, "Extern"),
    (SyntaxModifiers::PARTIAL, "Partial"),
    (SyntaxModifiers::MUTABLE, "Mutable"),
    (SyntaxModifiers::EXPORT, "Export"),
    (SyntaxModifiers::DEFAULT, "Default"),
    (SyntaxModifiers::DATA, "Data"),
    (SyntaxModifiers::RECURSIVE, "Recursive"),
];

fn format_modifiers(m: SyntaxModifiers) -> String {
    let mut out = String::new();
    for group in [
        VISIBILITY_MODIFIER_FLAGS,
        OOP_MODIFIER_FLAGS,
        LANG_MODIFIER_FLAGS,
    ] {
        for &(bit, label) in group {
            if m.contains(bit) {
                if !out.is_empty() {
                    out.push_str(", ");
                }
                out.push_str(label);
            }
        }
    }
    out
}

fn write_json_str(out: &mut String, s: &str) {
    out.push('"');
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => {
                let _ = write!(out, "\\u{:04x}", c as u32);
            }
            c => out.push(c),
        }
    }
    out.push('"');
}
