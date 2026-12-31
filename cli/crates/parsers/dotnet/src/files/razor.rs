//! Pure UAST Razor / Blazor / ASP.NET WebForms / Classic ASP parser
//! (`.razor`, `.cshtml`, `.aspx`, `.ascx`, `.asmx`, `.asax`, `.ashx`, `.svc`, `.asp`).
//!
//! Lowers directives (`@page`, `@using`, `@inject`, `@model`, `@inherits`,
//! `<%@ Page|WebService|Application|WebHandler|ServiceHost ... %>`),
//! Classic ASP includes (`<!-- #include file|virtual="..." -->`) and VBScript `Sub`/`Function`
//! routines, Blazor component tags (`<OrderCard />` -> `UiElement`), and embedded `@code { ... }` /
//! `@functions { ... }` blocks by invoking the C# `FileParser` (via `ctx.registry` when available
//! or `super::csharp::CSharpParser` within the same `.NET` platform crate) and splicing into the
//! parent `UastArena` via [`UastArena::splice_from_window`].

use ce_parser_sdk::{
    FileParser, ParseContext, ParseResult, ParserId, is_test_file_path, line_span, subslice_offset,
};
use ce_uast::{
    FunctionSyntaxKind, LiteralSyntaxKind, MemberSyntaxKind, NodeId, NodePayload, NodeRange,
    SourceSlice, SyntaxModifiers, TextSpan, TypeRefKind, UastArena,
};

use super::csharp;

pub const ID: ParserId = ParserId("razor");

#[derive(Debug, Default, Clone, Copy)]
pub struct RazorParser;

impl FileParser for RazorParser {
    #[inline]
    fn id(&self) -> ParserId {
        ID
    }

    #[inline]
    fn extensions(&self) -> &'static [&'static str] {
        &[
            "razor", "cshtml", "aspx", "ascx", "asmx", "asax", "ashx", "svc", "asp",
        ]
    }

    fn is_test_file(&self, rel_path: &str) -> bool {
        is_test_file_path(rel_path)
    }

    #[inline]
    fn runtime_family(&self) -> u8 {
        4
    }

    #[inline]
    fn supports_live_uast_hooks(&self) -> bool {
        true
    }

    fn parse_to_uast(&self, ctx: &ParseContext<'_>) -> ParseResult<(UastArena, NodeId)> {
        let source = ctx.source;
        let mut arena = UastArena::with_capacity((source.len() / 24).max(32));
        let mut top_kids = Vec::new();
        let total_lines = source.lines().count().max(1) as u32;

        let mut line_start = 0usize;
        let mut line_idx = 0u32;
        for raw_line in source.split_inclusive('\n') {
            lower_razor_line(source, raw_line, line_start, line_idx, &mut arena, &mut top_kids);
            line_start += raw_line.len();
            line_idx += 1;
        }
        if line_start < source.len() {
            lower_razor_line(
                source,
                &source[line_start..],
                line_start,
                line_idx,
                &mut arena,
                &mut top_kids,
            );
        }

        // Splice embedded `@code { ... }` / `@functions { ... }` blocks via UastArena::splice_from_window.
        const PREFIX: &str = "class __RazorHost__ {\n";
        for (block_start, block_end) in find_razor_code_block_ranges(source) {
            let Some(block_src) = source.get(block_start..block_end) else {
                continue;
            };
            if block_src.trim().is_empty() {
                continue;
            }
            let sanitized_block = sanitize_razor_inline_markup(block_src);
            let mut wrapped = String::with_capacity(PREFIX.len() + sanitized_block.len() + 3);
            wrapped.push_str(PREFIX);
            wrapped.push_str(&sanitized_block);
            wrapped.push_str("\n}\n");

            let Some(child_ctx) = ctx.child_embedded(&wrapped) else {
                continue;
            };
            let parsed = if let Some(reg) = ctx.registry
                && let Some(cs_parser) = reg.get_file_parser(csharp::ID)
            {
                cs_parser.parse_to_uast(&child_ctx)
            } else {
                csharp::CSharpParser.parse_to_uast(&child_ctx)
            };

            if let Ok((child_arena, child_root)) = parsed {
                let line_base = source.as_bytes()[..block_start]
                    .iter()
                    .filter(|&&b| b == b'\n')
                    .count() as u32;
                let max_wrapped = PREFIX.len() + block_src.len();
                if let Some(doc) = child_arena.get(child_root)
                    && let NodePayload::Document { children } = &doc.payload
                {
                    for &cid in child_arena.children_of(*children) {
                        if let Some(tn) = child_arena.get(cid)
                            && let NodePayload::TypeDeclaration { members, .. } = &tn.payload
                        {
                            for &m in child_arena.children_of(*members) {
                                let spliced = arena.splice_from_window(
                                    &child_arena,
                                    m,
                                    PREFIX.len(),
                                    max_wrapped,
                                    block_start,
                                    1,
                                    line_base,
                                );
                                top_kids.push(spliced);
                            }
                        }
                    }
                }
            }
        }

        let children = arena.push_children(&top_kids);
        let doc_span = TextSpan {
            start_byte: 0,
            end_byte: source.len() as u32,
            start_line: 0,
            start_col: 0,
            end_line: total_lines.saturating_sub(1),
            end_col: 0,
        };
        let root = arena.alloc(doc_span, NodePayload::Document { children });
        arena.set_parents(children, root);
        arena.root = Some(root);
        Ok((arena, root))
    }
}

fn lower_razor_line(
    source: &str,
    raw_line: &str,
    line_start: usize,
    line_0based: u32,
    arena: &mut UastArena,
    out: &mut Vec<NodeId>,
) {
    let raw_no_bom = raw_line.strip_prefix('\u{feff}').unwrap_or(raw_line);
    let trimmed = raw_no_bom.trim();
    if trimmed.is_empty() {
        return;
    }
    let bom_len = raw_line.len() - raw_no_bom.len();
    let abs_trim = line_start + bom_len + (raw_no_bom.len() - raw_no_bom.trim_start().len());
    let abs_end = abs_trim + trimmed.len();
    let sp = line_span(abs_trim, abs_end, line_0based);

    if let Some(rest) = trimmed.strip_prefix("@page") {
        if let Some((q_start, q_end)) = find_quoted_range(rest) {
            let abs_q_start = abs_trim + "@page".len() + q_start;
            let abs_q_end = abs_trim + "@page".len() + q_end;
            let lit = arena.alloc(
                line_span(abs_q_start, abs_q_end, line_0based),
                NodePayload::LiteralExpression {
                    kind: LiteralSyntaxKind::String,
                    value: SourceSlice::new(abs_q_start, abs_q_end),
                },
            );
            let args = arena.push_children(&[lit]);
            out.push(arena.alloc(
                sp,
                NodePayload::Annotation {
                    name: SourceSlice::new(abs_trim, abs_trim + "@page".len()),
                    arguments: args,
                },
            ));
        }
    } else if let Some(rest) = trimmed.strip_prefix("@using ") {
        let ns_trim = rest.trim().trim_end_matches(';').trim();
        if !ns_trim.is_empty() {
            let offset = subslice_offset(source, ns_trim);
            out.push(arena.alloc(
                sp,
                NodePayload::ImportDeclaration {
                    source: SourceSlice::new(offset, offset + ns_trim.len()),
                    alias: SourceSlice::EMPTY,
                    modifiers: SyntaxModifiers::NONE,
                    is_reexport: false,
                    is_wildcard: false,
                    specifiers: NodeRange::EMPTY,
                },
            ));
        }
    } else if let Some(rest) = trimmed.strip_prefix("@inject ") {
        if let Some((ty, name)) = split_inject_directive(rest) {
            // Razor compiles `@inject T Name` to an injected property on the component, so lower it to
            // the same member an explicit `[Inject] T Name { get; set; }` produces. The member is what
            // gives calls such as `Name.DoAsync()` in `@code` their receiver type.
            let ty_off = subslice_offset(source, ty);
            let name_off = subslice_offset(source, name);
            let ty_ref = arena.alloc(
                line_span(ty_off, ty_off + ty.len(), line_0based),
                NodePayload::TypeReference {
                    kind: TypeRefKind::Named,
                    name: SourceSlice::new(ty_off, ty_off + ty.len()),
                    type_args: NodeRange::EMPTY,
                },
            );
            out.push(arena.alloc(
                sp,
                NodePayload::MemberDeclaration {
                    kind: MemberSyntaxKind::Property,
                    name: SourceSlice::new(name_off, name_off + name.len()),
                    modifiers: SyntaxModifiers::PRIVATE,
                    type_ref: Some(ty_ref),
                    initializer: None,
                    annotations: NodeRange::EMPTY,
                },
            ));
        }
        if let Some(svc_tok) = rest.split_whitespace().next() {
            let clean = svc_tok.split('<').next().unwrap_or(svc_tok).trim();
            if !clean.is_empty() {
                let offset = subslice_offset(source, clean);
                let tr = arena.alloc(
                    line_span(offset, offset + clean.len(), line_0based),
                    NodePayload::TypeReference {
                        kind: TypeRefKind::Named,
                        name: SourceSlice::new(offset, offset + clean.len()),
                        type_args: NodeRange::EMPTY,
                    },
                );
                let args = arena.push_children(&[tr]);
                out.push(arena.alloc(
                    sp,
                    NodePayload::Annotation {
                        name: SourceSlice::new(abs_trim, abs_trim + "@inject".len()),
                        arguments: args,
                    },
                ));
            }
        }
    } else if let Some(rest) = trimmed.strip_prefix("@model ") {
        let clean = rest.split('<').next().unwrap_or(rest).trim();
        if !clean.is_empty() {
            let offset = subslice_offset(source, clean);
            let tr = arena.alloc(
                line_span(offset, offset + clean.len(), line_0based),
                NodePayload::TypeReference {
                    kind: TypeRefKind::Named,
                    name: SourceSlice::new(offset, offset + clean.len()),
                    type_args: NodeRange::EMPTY,
                },
            );
            let args = arena.push_children(&[tr]);
            out.push(arena.alloc(
                sp,
                NodePayload::Annotation {
                    name: SourceSlice::new(abs_trim, abs_trim + "@model".len()),
                    arguments: args,
                },
            ));
        }
    } else if let Some(rest) = trimmed.strip_prefix("@inherits ") {
        let clean = rest.split('<').next().unwrap_or(rest).trim();
        if !clean.is_empty() {
            let offset = subslice_offset(source, clean);
            let tr = arena.alloc(
                line_span(offset, offset + clean.len(), line_0based),
                NodePayload::TypeReference {
                    kind: TypeRefKind::Named,
                    name: SourceSlice::new(offset, offset + clean.len()),
                    type_args: NodeRange::EMPTY,
                },
            );
            out.push(arena.alloc(
                sp,
                NodePayload::BaseTypeClause {
                    type_ref: tr,
                    is_interface: false,
                },
            ));
        }
    } else if trimmed.starts_with("<%@") {
        lower_aspnet_directive(source, trimmed, sp, line_0based, arena, out);
    } else if let Some(inc) = extract_asp_include(trimmed) {
        let offset = subslice_offset(source, inc);
        out.push(arena.alloc(
            sp,
            NodePayload::ImportDeclaration {
                source: SourceSlice::new(offset, offset + inc.len()),
                alias: SourceSlice::EMPTY,
                modifiers: SyntaxModifiers::NONE,
                is_reexport: false,
                is_wildcard: false,
                specifiers: NodeRange::EMPTY,
            },
        ));
    } else if let Some(fn_name) = extract_classic_asp_routine(trimmed) {
        let offset = subslice_offset(source, fn_name);
        out.push(arena.alloc(
            sp,
            NodePayload::FunctionDeclaration {
                kind: FunctionSyntaxKind::Function,
                name: SourceSlice::new(offset, offset + fn_name.len()),
                receiver_type: SourceSlice::EMPTY,
                modifiers: SyntaxModifiers::PUBLIC,
                annotations: NodeRange::EMPTY,
                parameters: NodeRange::EMPTY,
                return_type: None,
                body: None,
            },
        ));
    }

    let bytes = trimmed.as_bytes();
    let mut i = 0;
    while i + 2 < bytes.len() {
        if bytes[i] == b'<' && bytes[i + 1].is_ascii_uppercase() {
            let start = i + 1;
            let mut end = start + 1;
            while end < bytes.len()
                && (bytes[end].is_ascii_alphanumeric() || bytes[end] == b'_' || bytes[end] == b'.')
            {
                end += 1;
            }
            if end < bytes.len()
                && matches!(bytes[end], b' ' | b'\t' | b'>' | b'/')
                && end - start >= 2
            {
                let abs_tag_start = abs_trim + start;
                let abs_tag_end = abs_trim + end;
                out.push(arena.alloc(
                    line_span(abs_tag_start, abs_tag_end, line_0based),
                    NodePayload::UiElement {
                        tag_name: SourceSlice::new(abs_tag_start, abs_tag_end),
                        attributes: NodeRange::EMPTY,
                        children: NodeRange::EMPTY,
                    },
                ));
            }
            i = end;
            continue;
        }
        i += 1;
    }
}

fn find_quoted_range(s: &str) -> Option<(usize, usize)> {
    let start = s.find('"')?;
    let end = s[start + 1..].find('"')?;
    (end > 0).then_some((start, start + 1 + end + 1))
}

fn lower_aspnet_directive(
    source: &str,
    trimmed: &str,
    sp: TextSpan,
    line_0based: u32,
    arena: &mut UastArena,
    out: &mut Vec<NodeId>,
) {
    let inner = trimmed
        .strip_prefix("<%@")
        .unwrap_or(trimmed)
        .trim_start();
    let directive_kw = inner
        .split(|c: char| c.is_ascii_whitespace() || c == '%')
        .next()
        .unwrap_or("");

    let target_type = extract_xml_attr_ci(trimmed, "Inherits")
        .or_else(|| extract_xml_attr_ci(trimmed, "Class"))
        .or_else(|| extract_xml_attr_ci(trimmed, "Service"));

    if let Some(base) = target_type {
        let offset = subslice_offset(source, base);
        let tr = arena.alloc(
            line_span(offset, offset + base.len(), line_0based),
            NodePayload::TypeReference {
                kind: TypeRefKind::Named,
                name: SourceSlice::new(offset, offset + base.len()),
                type_args: NodeRange::EMPTY,
            },
        );
        out.push(arena.alloc(
            sp,
            NodePayload::BaseTypeClause {
                type_ref: tr,
                is_interface: false,
            },
        ));
    }

    for attr in ["CodeBehind", "CodeFile", "MasterPageFile"] {
        if let Some(file_ref) = extract_xml_attr_ci(trimmed, attr) {
            let offset = subslice_offset(source, file_ref);
            out.push(arena.alloc(
                sp,
                NodePayload::ImportDeclaration {
                    source: SourceSlice::new(offset, offset + file_ref.len()),
                    alias: SourceSlice::EMPTY,
                    modifiers: SyntaxModifiers::NONE,
                    is_reexport: false,
                    is_wildcard: false,
                    specifiers: NodeRange::EMPTY,
                },
            ));
        }
    }

    let ann_tag = if directive_kw.eq_ignore_ascii_case("WebService") {
        Some("aspnet:webservice")
    } else if directive_kw.eq_ignore_ascii_case("Application") {
        Some("aspnet:application")
    } else if directive_kw.eq_ignore_ascii_case("WebHandler") {
        Some("aspnet:handler")
    } else if directive_kw.eq_ignore_ascii_case("ServiceHost") {
        Some("aspnet:servicehost")
    } else {
        None
    };

    if let Some(tag) = ann_tag {
        let tag_slice = arena.intern_str(tag);
        let mut arg_nodes = Vec::new();
        if let Some(t) = target_type {
            let off = subslice_offset(source, t);
            arg_nodes.push(arena.alloc(
                line_span(off, off + t.len(), line_0based),
                NodePayload::LiteralExpression {
                    kind: LiteralSyntaxKind::String,
                    value: SourceSlice::new(off, off + t.len()),
                },
            ));
        }
        let args = arena.push_children(&arg_nodes);
        out.push(arena.alloc(
            sp,
            NodePayload::Annotation {
                name: tag_slice,
                arguments: args,
            },
        ));
    }
}

fn extract_asp_include(trimmed: &str) -> Option<&str> {
    if !trimmed.starts_with("<!--") {
        return None;
    }
    let low = trimmed.to_ascii_lowercase();
    if !low.contains("#include") {
        return None;
    }
    extract_xml_attr_ci(trimmed, "file").or_else(|| extract_xml_attr_ci(trimmed, "virtual"))
}

fn extract_classic_asp_routine(trimmed: &str) -> Option<&str> {
    let mut rest = trimmed;
    for prefix in ["public ", "private ", "Public ", "Private ", "PUBLIC ", "PRIVATE "] {
        if let Some(r) = rest.strip_prefix(prefix) {
            rest = r.trim_start();
            break;
        }
    }
    let lower = rest.to_ascii_lowercase();
    let after_kw = if lower.starts_with("sub ") {
        rest[4..].trim_start()
    } else if lower.starts_with("function ") {
        rest[9..].trim_start()
    } else {
        return None;
    };
    let end = after_kw
        .find(|c: char| !c.is_ascii_alphanumeric() && c != '_')
        .unwrap_or(after_kw.len());
    let name = &after_kw[..end];
    if name.len() >= 2 && name.as_bytes()[0].is_ascii_alphabetic() {
        Some(name)
    } else {
        None
    }
}

fn extract_xml_attr_ci<'a>(line: &'a str, attr: &str) -> Option<&'a str> {
    let lower = line.to_ascii_lowercase();
    let needle = attr.to_ascii_lowercase();
    let mut start = 0usize;
    while let Some(rel) = lower[start..].find(&needle) {
        let idx = start + rel;
        let before_ok = idx == 0
            || (!line.as_bytes()[idx - 1].is_ascii_alphanumeric()
                && line.as_bytes()[idx - 1] != b'_');
        let after = idx + needle.len();
        if before_ok && let Some(rest) = line.get(after..) {
            let trimmed = rest.trim_start();
            if let Some(after_eq) = trimmed.strip_prefix('=') {
                let val_part = after_eq.trim_start();
                if let Some(quote) = val_part.chars().next().filter(|&c| c == '"' || c == '\'') {
                    let inner = &val_part[1..];
                    if let Some(end) = inner.find(quote) {
                        let val = inner[..end].trim();
                        if !val.is_empty() {
                            return Some(val);
                        }
                    }
                }
            }
        }
        start = after;
    }
    None
}

fn find_razor_code_block_ranges(source: &str) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    let bytes = source.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        let matched = if bytes[i..].starts_with(b"@code") {
            Some(5)
        } else if bytes[i..].starts_with(b"@functions") {
            Some(10)
        } else {
            None
        };
        if let Some(kw_len) = matched {
            let mut j = i + kw_len;
            while j < bytes.len() && bytes[j].is_ascii_whitespace() {
                j += 1;
            }
            if j < bytes.len() && bytes[j] == b'{' {
                let start = j + 1;
                let mut depth = 1i32;
                j += 1;
                while j < bytes.len() && depth > 0 {
                    if bytes[j] == b'{' {
                        depth += 1;
                    } else if bytes[j] == b'}' {
                        depth -= 1;
                    }
                    j += 1;
                }
                if depth == 0 && j > start {
                    out.push((start, j - 1));
                }
                i = j;
                continue;
            }
        }
        i += 1;
    }
    out
}

/// Byte-preserving sanitizer for Razor `@code` / `@functions` blocks:
/// replaces inline Razor templated delegates (`@<Tag ...>...</Tag>`, `@<Tag ... />`, `@<text>...</text>`)
/// and bare markup lines inside render helpers with valid C# (`null` + ASCII spaces, preserving
/// `\r`/`\n` and exact byte length) so `CSharpParser` + `splice_from_window` preserve exact spans.
fn sanitize_razor_inline_markup(block: &str) -> std::borrow::Cow<'_, str> {
    if !block.contains('@') && !block.contains('<') {
        return std::borrow::Cow::Borrowed(block);
    }
    let bytes = block.as_bytes();
    let mut out: Option<Vec<u8>> = None;
    let mut i = 0usize;
    let mut at_line_start = true;

    while i < bytes.len() {
        let b = bytes[i];
        // Skip line comments (`// ...`)
        if b == b'/' && i + 1 < bytes.len() && bytes[i + 1] == b'/' {
            while i < bytes.len() && bytes[i] != b'\n' {
                i += 1;
            }
            at_line_start = true;
            if i < bytes.len() {
                i += 1;
            }
            continue;
        }
        // Skip block comments (`/* ... */`)
        if b == b'/' && i + 1 < bytes.len() && bytes[i + 1] == b'*' {
            i += 2;
            while i + 1 < bytes.len() && !(bytes[i] == b'*' && bytes[i + 1] == b'/') {
                if bytes[i] == b'\n' {
                    at_line_start = true;
                }
                i += 1;
            }
            i = (i + 2).min(bytes.len());
            continue;
        }
        // Skip string literals (`"..."`, `@"..."`, `'...'`)
        if b == b'"' || b == b'\'' {
            let quote = b;
            let verbatim = quote == b'"' && i > 0 && bytes[i - 1] == b'@';
            i += 1;
            while i < bytes.len() {
                if bytes[i] == quote {
                    if verbatim && i + 1 < bytes.len() && bytes[i + 1] == quote {
                        i += 2;
                        continue;
                    }
                    i += 1;
                    break;
                }
                if !verbatim && bytes[i] == b'\\' && i + 1 < bytes.len() {
                    i += 2;
                    continue;
                }
                i += 1;
            }
            at_line_start = false;
            continue;
        }

        // Skip Razor comments (`@* ... *@`) by blanking them out while preserving newlines.
        if b == b'@' && i + 1 < bytes.len() && bytes[i + 1] == b'*' {
            let start = i;
            i += 2;
            while i + 1 < bytes.len() && !(bytes[i] == b'*' && bytes[i + 1] == b'@') {
                i += 1;
            }
            let end = (i + 2).min(bytes.len());
            let buf = out.get_or_insert_with(|| bytes.to_vec());
            blank_preserving_newlines(&mut buf[start..end], false);
            i = end;
            continue;
        }

        // Case 1: Inline Razor delegate `@<TagName ...>...</TagName>` or `@<TagName ... />`
        if b == b'@'
            && i + 2 < bytes.len()
            && bytes[i + 1] == b'<'
            && bytes[i + 2].is_ascii_alphabetic()
            && let Some(end) = find_razor_markup_end(bytes, i + 1)
        {
            let buf = out.get_or_insert_with(|| bytes.to_vec());
            blank_preserving_newlines(&mut buf[i..end], true);
            i = end;
            at_line_start = false;
            continue;
        }

        // Case 2: Bare markup tag at the start of a statement line inside a `@code` helper
        // (e.g. `<DataPanelTimestampValue Value="..." />`).
        if at_line_start
            && b == b'<'
            && i + 1 < bytes.len()
            && bytes[i + 1].is_ascii_alphabetic()
            && let Some(end) = find_razor_markup_end(bytes, i)
        {
            let buf = out.get_or_insert_with(|| bytes.to_vec());
            blank_preserving_newlines(&mut buf[i..end], false);
            i = end;
            at_line_start = false;
            continue;
        }

        // Case 3: Razor C# control-flow transition inside a `@code` render helper
        // (e.g. `@if (...) { <span>...</span> }`, `@foreach (...)`, `@switch (...)`).
        if at_line_start && b == b'@' && is_razor_control_flow_at(bytes, i) {
            let buf = out.get_or_insert_with(|| bytes.to_vec());
            buf[i] = b' ';
            i += 1;
            at_line_start = false;
            continue;
        }

        // Case 4: Bare Razor render expression statement on its own line inside a `@code`
        // render helper (e.g. `@AvatarContent` without a trailing semicolon).
        if at_line_start
            && b == b'@'
            && let Some(end) = find_bare_razor_expr_line_end(bytes, i)
        {
            let buf = out.get_or_insert_with(|| bytes.to_vec());
            blank_preserving_newlines(&mut buf[i..end], false);
            i = end;
            at_line_start = false;
            continue;
        }

        if b == b'\n' {
            at_line_start = true;
        } else if !matches!(b, b' ' | b'\t' | b'\r') {
            at_line_start = false;
        }
        i += 1;
    }

    match out {
        Some(buf) => std::borrow::Cow::Owned(
            String::from_utf8(buf).unwrap_or_else(|_| block.to_owned()),
        ),
        None => std::borrow::Cow::Borrowed(block),
    }
}

fn is_razor_control_flow_at(bytes: &[u8], at_pos: usize) -> bool {
    let rest = &bytes[at_pos + 1..];
    for kw in [
        b"if".as_slice(),
        b"else",
        b"foreach",
        b"for",
        b"while",
        b"switch",
        b"try",
        b"lock",
        b"using",
    ] {
        if rest.starts_with(kw) {
            let next = rest.get(kw.len()).copied();
            if next.is_none_or(|c| !c.is_ascii_alphanumeric() && c != b'_') {
                return true;
            }
        }
    }
    false
}

/// Matches a standalone `@Identifier` / `@Member.Prop` Razor render-expression line inside `@code`
/// (ending directly at newline with no `;`, `=`, `(`, or `{`).
fn find_bare_razor_expr_line_end(bytes: &[u8], at_pos: usize) -> Option<usize> {
    let mut j = at_pos + 1;
    if j >= bytes.len() || !(bytes[j].is_ascii_alphabetic() || bytes[j] == b'_') {
        return None;
    }
    while j < bytes.len()
        && (bytes[j].is_ascii_alphanumeric() || matches!(bytes[j], b'_' | b'.'))
    {
        j += 1;
    }
    let expr_end = j;
    while j < bytes.len() && matches!(bytes[j], b' ' | b'\t' | b'\r') {
        j += 1;
    }
    if j >= bytes.len() || bytes[j] == b'\n' {
        Some(expr_end)
    } else {
        None
    }
}

fn blank_preserving_newlines(slice: &mut [u8], emit_null: bool) {
    let mut start = 0usize;
    if emit_null && slice.len() >= 4 {
        slice[..4].copy_from_slice(b"null");
        start = 4;
    }
    for b in &mut slice[start..] {
        if *b != b'\n' && *b != b'\r' {
            *b = b' ';
        }
    }
}

/// Scans an HTML/Razor tag starting at `<` (`bytes[lt_pos] == b'<'`) and returns the byte offset
/// immediately after the matching closing tag (`</Tag>`) or self-closing `/>`.
fn find_razor_markup_end(bytes: &[u8], lt_pos: usize) -> Option<usize> {
    let name_start = lt_pos + 1;
    let mut name_end = name_start;
    while name_end < bytes.len()
        && (bytes[name_end].is_ascii_alphanumeric()
            || matches!(bytes[name_end], b'_' | b'-' | b'.'))
    {
        name_end += 1;
    }
    if name_end == name_start {
        return None;
    }
    let tag_name = &bytes[name_start..name_end];
    // Reject C# generic type arguments like `<T>` where the char after `>` is `(` or `,` or `;`
    // without attributes/body; opening HTML tags are followed by whitespace, `>`, or `/`.
    if name_end >= bytes.len()
        || !matches!(bytes[name_end], b' ' | b'\t' | b'\r' | b'\n' | b'>' | b'/')
    {
        return None;
    }

    let (open_end, self_closing) = scan_razor_tag_close(bytes, name_end)?;
    if self_closing {
        return Some(open_end);
    }

    let mut depth = 1usize;
    let mut i = open_end;
    while i < bytes.len() && depth > 0 {
        if bytes[i] == b'<' {
            if i + 2 < bytes.len() && bytes[i + 1] == b'/' {
                let cs = i + 2;
                let mut ce = cs;
                while ce < bytes.len()
                    && (bytes[ce].is_ascii_alphanumeric()
                        || matches!(bytes[ce], b'_' | b'-' | b'.'))
                {
                    ce += 1;
                }
                if bytes[cs..ce].eq_ignore_ascii_case(tag_name) {
                    while ce < bytes.len() && bytes[ce] != b'>' {
                        ce += 1;
                    }
                    if ce < bytes.len() {
                        depth -= 1;
                        i = ce + 1;
                        continue;
                    }
                }
            } else if i + 1 < bytes.len() && bytes[i + 1].is_ascii_alphabetic() {
                let ns = i + 1;
                let mut ne = ns;
                while ne < bytes.len()
                    && (bytes[ne].is_ascii_alphanumeric()
                        || matches!(bytes[ne], b'_' | b'-' | b'.'))
                {
                    ne += 1;
                }
                if bytes[ns..ne].eq_ignore_ascii_case(tag_name)
                    && ne < bytes.len()
                    && matches!(bytes[ne], b' ' | b'\t' | b'\r' | b'\n' | b'>' | b'/')
                    && let Some((close_end, sc)) = scan_razor_tag_close(bytes, ne)
                {
                    if !sc {
                        depth += 1;
                    }
                    i = close_end;
                    continue;
                }
            }
        }
        i += 1;
    }
    (depth == 0).then_some(i)
}

fn scan_razor_tag_close(bytes: &[u8], mut i: usize) -> Option<(usize, bool)> {
    while i < bytes.len() {
        match bytes[i] {
            b'"' | b'\'' => {
                let q = bytes[i];
                i += 1;
                while i < bytes.len() && bytes[i] != q {
                    if bytes[i] == b'\\' && i + 1 < bytes.len() {
                        i += 2;
                    } else {
                        i += 1;
                    }
                }
                i = (i + 1).min(bytes.len());
            }
            b'>' => {
                let self_closing = i > 0 && bytes[i - 1] == b'/';
                return Some((i + 1, self_closing));
            }
            _ => i += 1,
        }
    }
    None
}

/// Splits the operand of `@inject` into type and property name, keeping generic arguments that
/// contain spaces (`IRepo<int, Order> Orders`) together.
fn split_inject_directive(rest: &str) -> Option<(&str, &str)> {
    let rest = rest.trim().trim_end_matches(';').trim_end();
    let mut depth = 0i32;
    let mut split = None;
    for (i, c) in rest.char_indices() {
        match c {
            '<' | '(' => depth += 1,
            '>' | ')' => depth -= 1,
            c if c.is_whitespace() && depth == 0 => split = Some(i),
            _ => {}
        }
    }
    let (ty, name) = rest.split_at(split?);
    let (ty, name) = (ty.trim(), name.trim());
    let is_ident = name.starts_with(|c: char| c.is_alphabetic() || c == '_' || c == '@')
        && name.chars().skip(1).all(|c| c.is_alphanumeric() || c == '_');
    (!ty.is_empty() && is_ident).then_some((ty, name))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inject_directive_splits_into_type_and_property_name() {
        assert_eq!(split_inject_directive("PriceService Prices"), Some(("PriceService", "Prices")));
        assert_eq!(
            split_inject_directive("IRepo<int, Order>  Orders ;"),
            Some(("IRepo<int, Order>", "Orders"))
        );
        // Still being typed, or not a property name: no member, as before.
        assert_eq!(split_inject_directive("PriceService"), None);
        assert_eq!(split_inject_directive("IRepo<int, Order>"), None);
        assert_eq!(split_inject_directive("PriceService Prices!"), None);
    }

    #[test]
    fn razor_inline_markup_delegate_sanitizes_cleanly_without_syntax_errors() {
        let src = concat!(
            "@page \"/dashboard\"\n",
            "@code {\n",
            "    private RenderFragment CardContent => @<MudPaper Outlined=\"true\">\n",
            "        <MudText Typo=\"Typo.overline\">@Label</MudText>\n",
            "    </MudPaper>;\n",
            "    private RenderFragment Buttons => flag\n",
            "        ? @<text><MudButton OnClick=\"Cancel\">Close</MudButton></text>\n",
            "        : null;\n",
            "    void RenderBody()\n",
            "    {\n",
            "        <DataPanelTimestampValue Value=\"@Now\" />\n",
            "    }\n",
            "}\n",
        );
        let ctx = ParseContext::new("Components/DashboardMetricCard.razor", src);
        let (arena, _) = RazorParser.parse_to_uast(&ctx).expect("parse razor");
        assert!(
            arena.syntax_errors.is_empty(),
            "inline Razor @<...> delegates must not emit C# syntax errors, got {:?}",
            arena.syntax_errors
        );

        let helper_src = concat!(
            "@code {\n",
            "    private void RenderLabel(RenderTreeBuilder __builder)\n",
            "    {\n",
            "        @if (!string.IsNullOrEmpty(Icon))\n",
            "        {\n",
            "            <span><MudIcon Icon=\"@Icon\" /></span>\n",
            "        }\n",
            "        else if (AvatarContent is not null)\n",
            "        {\n",
            "            @AvatarContent\n",
            "        }\n",
            "    }\n",
            "}\n",
        );
        let hctx = ParseContext::new("Components/MudIconButton.razor", helper_src);
        let (harena, _) = RazorParser.parse_to_uast(&hctx).expect("parse razor helper");
        assert!(
            harena.syntax_errors.is_empty(),
            "Razor @if and bare @Expr inside @code must not emit C# syntax errors, got {:?}",
            harena.syntax_errors
        );
    }
}
