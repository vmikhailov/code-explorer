//! Canonical UAST JSONL serializer matching C# `DumpUastCommandHandler.cs` 1-to-1
//! for differential UAST verification across thousands of multi-language source files.

use std::fmt::Write;

use crate::arena::UastArena;
use crate::kinds::{LiteralSyntaxKind, ParameterPassingMode, SyntaxModifiers};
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
    collect_semantic_children(arena, root, &mut top_kids);
    top_kids.sort_by_key(|c| {
        arena
            .get(*c)
            .map(|n| (n.span.start_byte, n.span.end_byte))
            .unwrap_or((u32::MAX, u32::MAX))
    });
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

fn is_semantic_payload(payload: &NodePayload) -> bool {
    matches!(
        payload,
        NodePayload::NamespaceDeclaration { .. }
            | NodePayload::ImportDeclaration { .. }
            | NodePayload::TypeDeclaration { .. }
            | NodePayload::FunctionDeclaration { .. }
            | NodePayload::MemberDeclaration { .. }
            | NodePayload::VariableDeclaration { .. }
            | NodePayload::ParameterDeclaration { .. }
            | NodePayload::Annotation { .. }
            | NodePayload::ControlFlowStatement { .. }
            | NodePayload::CatchClause { .. }
            | NodePayload::CallExpression { .. }
            | NodePayload::LiteralExpression { .. }
            | NodePayload::LambdaExpression { .. }
            | NodePayload::ReturnStatement { .. }
            | NodePayload::EffectBlock { .. }
            | NodePayload::WorkspaceDeclaration { .. }
            | NodePayload::ProjectDeclaration { .. }
            | NodePayload::PropertySheetDeclaration { .. }
            | NodePayload::PackageDependency { .. }
            | NodePayload::ProjectReference { .. }
            | NodePayload::BuildProperty { .. }
            | NodePayload::FileEntry { .. }
    )
}

fn collect_semantic_children(arena: &UastArena, parent: NodeId, out: &mut Vec<NodeId>) {
    let mut direct = Vec::new();
    arena.visit_direct_children(parent, |c| direct.push(c));
    for c in direct {
        if let Some(node) = arena.get(c) {
            if is_semantic_payload(&node.payload) {
                out.push(c);
            } else {
                collect_semantic_children(arena, c, out);
            }
        }
    }
}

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
    collect_semantic_children(arena, id, &mut direct_kids);
    direct_kids.sort_by_key(|c| {
        arena
            .get(*c)
            .map(|n| (n.span.start_byte, n.span.end_byte))
            .unwrap_or((u32::MAX, u32::MAX))
    });

    match &node.payload {
        NodePayload::NamespaceDeclaration {
            name,
            modifiers,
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
                *modifiers,
                None,
                node.span,
                &direct_kids,
            );
        }
        NodePayload::ImportDeclaration {
            source: mod_path,
            alias,
            modifiers,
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
                *modifiers,
                non_empty(
                    mod_path
                        .as_trimmed(source)
                        .trim_matches(|c| c == '"' || c == '\'' || c == '`'),
                ),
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
                Some(&debug_subkind(kind)),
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
                Some(&debug_subkind(kind)),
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
                Some(&debug_subkind(kind)),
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
            let sub = if modifiers.contains(SyntaxModifiers::CONST)
                || modifiers.contains(SyntaxModifiers::READONLY)
            {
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
            modifiers,
            passing_mode,
            ..
        } => {
            let trimmed_name = name.as_trimmed(source);
            let param_val = param_dump_role(*passing_mode, trimmed_name);
            write_node(
                out,
                arena,
                source,
                first,
                KIND_PARAMETER,
                None,
                non_empty(trimmed_name),
                *modifiers,
                Some(param_val),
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
                Some(&debug_subkind(kind)),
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
                Some(&debug_subkind(kind)),
                non_empty(method.as_trimmed(source)),
                SyntaxModifiers::NONE,
                non_empty(receiver.as_trimmed(source)),
                node.span,
                &direct_kids,
            );
        }
        NodePayload::LiteralExpression { kind, value, .. } => {
            let raw_val = value.as_str(source);
            let decoded: Option<String> = match kind {
                LiteralSyntaxKind::String
                | LiteralSyntaxKind::RawString
                | LiteralSyntaxKind::Char => unquote_uast_literal(raw_val),
                _ => non_empty(raw_val).map(str::to_owned),
            };
            write_node(
                out,
                arena,
                source,
                first,
                UAST_KIND_LITERAL,
                Some(&debug_subkind(kind)),
                None,
                SyntaxModifiers::NONE,
                decoded.as_deref(),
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
        NodePayload::WorkspaceDeclaration { .. }
        | NodePayload::ProjectDeclaration { .. }
        | NodePayload::PropertySheetDeclaration { .. }
        | NodePayload::PackageDependency { .. }
        | NodePayload::ProjectReference { .. }
        | NodePayload::BuildProperty { .. }
        | NodePayload::FileEntry { .. } => {
            write_project_payload(out, arena, &node.payload, node.span, source, first, &direct_kids);
        }
        _ => {
            // Transparent structural wrappers (Block, SyntaxList, Argument, expression wrappers, etc.)
            for c in direct_kids {
                write_semantic_node(out, arena, c, source, first);
            }
        }
    }
}

fn param_dump_role(passing_mode: ParameterPassingMode, trimmed_name: &str) -> &'static str {
    let is_self_name = trimmed_name == "self" || trimmed_name == "this";
    match passing_mode {
        ParameterPassingMode::Receiver => "self_parameter",
        ParameterPassingMode::VariadicArgs => "rest_pattern",
        ParameterPassingMode::VariadicKwargs => "dictionary_splat_pattern",
        _ if is_self_name => "self_parameter",
        _ => "parameter",
    }
}

fn write_project_payload(
    out: &mut String,
    arena: &UastArena,
    payload: &NodePayload,
    span: TextSpan,
    source: &str,
    first: &mut bool,
    direct_kids: &[NodeId],
) {
    match payload {
        NodePayload::WorkspaceDeclaration {
            name, ecosystem, ..
        } => {
            write_node(
                out,
                arena,
                source,
                first,
                "Workspace",
                non_empty(arena.slice_trimmed(*ecosystem, source)),
                non_empty(arena.slice_trimmed(*name, source)),
                SyntaxModifiers::NONE,
                None,
                span,
                direct_kids,
            );
        }
        NodePayload::ProjectDeclaration {
            name,
            ecosystem,
            project_type,
            ..
        } => {
            write_node(
                out,
                arena,
                source,
                first,
                "Project",
                non_empty(arena.slice_trimmed(*ecosystem, source)),
                non_empty(arena.slice_trimmed(*name, source)),
                SyntaxModifiers::NONE,
                non_empty(arena.slice_trimmed(*project_type, source)),
                span,
                direct_kids,
            );
        }
        NodePayload::PropertySheetDeclaration {
            ecosystem,
            kind,
            extends,
            ..
        } => {
            write_node(
                out,
                arena,
                source,
                first,
                "PropertySheet",
                Some(&debug_subkind(kind)),
                non_empty(arena.slice_trimmed(*ecosystem, source)),
                SyntaxModifiers::NONE,
                non_empty(arena.slice_trimmed(*extends, source)),
                span,
                direct_kids,
            );
        }
        NodePayload::PackageDependency {
            name,
            version,
            scope,
            ..
        } => {
            write_node(
                out,
                arena,
                source,
                first,
                "PackageDependency",
                Some(&debug_subkind(scope)),
                non_empty(arena.slice_trimmed(*name, source)),
                SyntaxModifiers::NONE,
                non_empty(arena.slice_trimmed(*version, source)),
                span,
                direct_kids,
            );
        }
        NodePayload::ProjectReference {
            target_path,
            alias,
            kind,
        } => {
            write_node(
                out,
                arena,
                source,
                first,
                "ProjectReference",
                Some(&debug_subkind(kind)),
                non_empty(arena.slice_trimmed(*alias, source)),
                SyntaxModifiers::NONE,
                non_empty(arena.slice_trimmed(*target_path, source)),
                span,
                direct_kids,
            );
        }
        NodePayload::BuildProperty { key, value } => {
            write_node(
                out,
                arena,
                source,
                first,
                "BuildProperty",
                None,
                non_empty(arena.slice_trimmed(*key, source)),
                SyntaxModifiers::NONE,
                non_empty(arena.slice_trimmed(*value, source)),
                span,
                direct_kids,
            );
        }
        NodePayload::FileEntry { path, kind } => {
            write_node(
                out,
                arena,
                source,
                first,
                "FileEntry",
                Some(&debug_subkind(kind)),
                None,
                SyntaxModifiers::NONE,
                non_empty(arena.slice_trimmed(*path, source)),
                span,
                direct_kids,
            );
        }
        _ => {}
    }
}

#[inline]
fn debug_subkind<T: std::fmt::Debug>(value: &T) -> String {
    format!("{value:?}")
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

/// Exact port of C# `AstValueResolver.Unquote` + `UnescapeQuotedString` for `dump-uast` parity.
fn unquote_uast_literal(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let out = if trimmed.len() >= 3 && trimmed.starts_with("@\"") && trimmed.ends_with('"') {
        let inner = &trimmed[2..trimmed.len() - 1];
        if inner.contains("\"\"") {
            inner.replace("\"\"", "\"")
        } else {
            inner.to_owned()
        }
    } else if trimmed.len() >= 6 && trimmed.starts_with("\"\"\"") && trimmed.ends_with("\"\"\"") {
        trimmed[3..trimmed.len() - 3]
            .trim_matches(|c| c == '\r' || c == '\n')
            .to_owned()
    } else if trimmed.len() >= 5 && trimmed.starts_with("r#\"") && trimmed.ends_with("\"#") {
        trimmed[3..trimmed.len() - 2].to_owned()
    } else if trimmed.len() >= 3 && trimmed.starts_with("r\"") && trimmed.ends_with('"') {
        trimmed[2..trimmed.len() - 1].to_owned()
    } else if trimmed.len() >= 2 && trimmed.starts_with('`') && trimmed.ends_with('`') {
        let inner = &trimmed[1..trimmed.len() - 1];
        if inner.contains('\r') {
            inner.replace('\r', "")
        } else {
            inner.to_owned()
        }
    } else if trimmed.len() >= 2
        && ((trimmed.starts_with('"') && trimmed.ends_with('"'))
            || (trimmed.starts_with('\'') && trimmed.ends_with('\'')))
    {
        let inner = &trimmed[1..trimmed.len() - 1];
        unescape_uast_quoted_string(inner)
    } else {
        trimmed.to_owned()
    };
    if out.is_empty() { None } else { Some(out) }
}

fn unescape_uast_quoted_string(inner: &str) -> String {
    if !inner.contains('\\') {
        return inner.to_owned();
    }
    let chars: Vec<char> = inner.chars().collect();
    let mut sb = String::with_capacity(inner.len());
    let mut i = 0usize;
    while i < chars.len() {
        let c = chars[i];
        if c == '\\' && i + 1 < chars.len() {
            let next = chars[i + 1];
            match next {
                'n' => {
                    sb.push('\n');
                    i += 2;
                }
                'r' => {
                    sb.push('\r');
                    i += 2;
                }
                't' => {
                    sb.push('\t');
                    i += 2;
                }
                '"' => {
                    sb.push('"');
                    i += 2;
                }
                '\'' => {
                    sb.push('\'');
                    i += 2;
                }
                '\\' => {
                    sb.push('\\');
                    i += 2;
                }
                '0' => {
                    sb.push('\0');
                    i += 2;
                }
                'a' => {
                    sb.push('\x07');
                    i += 2;
                }
                'b' => {
                    sb.push('\x08');
                    i += 2;
                }
                'f' => {
                    sb.push('\x0c');
                    i += 2;
                }
                'v' => {
                    sb.push('\x0b');
                    i += 2;
                }
                'u' if i + 5 < chars.len() => {
                    let hex: String = chars[i + 2..i + 6].iter().collect();
                    if let Ok(code) = u32::from_str_radix(&hex, 16)
                        && let Some(ch) = char::from_u32(code)
                    {
                        sb.push(ch);
                        i += 6;
                    } else {
                        sb.push('\\');
                        sb.push(next);
                        i += 2;
                    }
                }
                'x' if i + 3 < chars.len() => {
                    let hex: String = chars[i + 2..i + 4].iter().collect();
                    if let Ok(code) = u8::from_str_radix(&hex, 16) {
                        sb.push(code as char);
                        i += 4;
                    } else {
                        sb.push('\\');
                        sb.push(next);
                        i += 2;
                    }
                }
                _ => {
                    sb.push('\\');
                    sb.push(next);
                    i += 2;
                }
            }
        } else {
            sb.push(c);
            i += 1;
        }
    }
    sb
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
