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
    FunctionSyntaxKind, LiteralSyntaxKind, NodeId, NodePayload, NodeRange, SourceSlice,
    SyntaxModifiers, TextSpan, TypeRefKind, UastArena,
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
            let mut wrapped = String::with_capacity(PREFIX.len() + block_src.len() + 3);
            wrapped.push_str(PREFIX);
            wrapped.push_str(block_src);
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
