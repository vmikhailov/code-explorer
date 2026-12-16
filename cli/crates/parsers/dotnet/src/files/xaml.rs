//! Pure UAST XAML / Avalonia AXAML parser (`.xaml`, `.axaml`).

use ce_parser_sdk::{
    FileParser, ParseContext, ParseResult, ParserId, is_test_file_path, line_span, subslice_offset,
};
use ce_uast::{
    LiteralSyntaxKind, NodeId, NodePayload, NodeRange, SourceSlice, SyntaxModifiers, TextSpan,
    UastArena,
};

pub const ID: ParserId = ParserId("xaml");

#[derive(Debug, Default, Clone, Copy)]
pub struct XamlParser;

impl FileParser for XamlParser {
    #[inline]
    fn id(&self) -> ParserId {
        ID
    }

    #[inline]
    fn extensions(&self) -> &'static [&'static str] {
        &["xaml", "axaml"]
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

    #[inline]
    fn is_callable_language(&self) -> bool {
        false
    }

    fn parse_to_uast(&self, ctx: &ParseContext<'_>) -> ParseResult<(UastArena, NodeId)> {
        let source = ctx.source;
        let mut arena = UastArena::with_capacity((source.len() / 24).max(32));
        let mut top_kids = Vec::new();
        let total_lines = source.lines().count().max(1) as u32;

        let mut line_start = 0usize;
        let mut line_idx = 0u32;
        for raw_line in source.split_inclusive('\n') {
            lower_xaml_line(source, raw_line, line_start, line_idx, &mut arena, &mut top_kids);
            line_start += raw_line.len();
            line_idx += 1;
        }
        if line_start < source.len() {
            lower_xaml_line(
                source,
                &source[line_start..],
                line_start,
                line_idx,
                &mut arena,
                &mut top_kids,
            );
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

fn lower_xaml_line(
    source: &str,
    raw_line: &str,
    line_start: usize,
    line_0based: u32,
    arena: &mut UastArena,
    out: &mut Vec<NodeId>,
) {
    let raw_no_bom = raw_line.strip_prefix('\u{feff}').unwrap_or(raw_line);
    let trimmed = raw_no_bom.trim();
    if trimmed.is_empty() || trimmed.starts_with("<!--") {
        return;
    }
    let bom_len = raw_line.len() - raw_no_bom.len();
    let abs_trim = line_start + bom_len + (raw_no_bom.len() - raw_no_bom.trim_start().len());
    let sp = line_span(abs_trim, abs_trim + trimmed.len(), line_0based);

    if let Some(pos) = trimmed.find("clr-namespace:") {
        let rest = &trimmed[pos + "clr-namespace:".len()..];
        let ns = rest
            .split([';', '"', '\'', ' '])
            .next()
            .unwrap_or("")
            .trim();
        if !ns.is_empty() {
            let offset = subslice_offset(source, ns);
            out.push(arena.alloc(
                sp,
                NodePayload::ImportDeclaration {
                    source: SourceSlice::new(offset, offset + ns.len()),
                    alias: SourceSlice::EMPTY,
                    modifiers: SyntaxModifiers::NONE,
                    is_reexport: false,
                    is_wildcard: false,
                    specifiers: NodeRange::EMPTY,
                },
            ));
        }
    }

    if let Some(src_attr) = extract_attr(trimmed, "Source")
        && (src_attr.ends_with(".xaml") || src_attr.ends_with(".axaml"))
    {
        let offset = subslice_offset(source, src_attr);
        out.push(arena.alloc(
            sp,
            NodePayload::ImportDeclaration {
                source: SourceSlice::new(offset, offset + src_attr.len()),
                alias: SourceSlice::EMPTY,
                modifiers: SyntaxModifiers::NONE,
                is_reexport: false,
                is_wildcard: false,
                specifiers: NodeRange::EMPTY,
            },
        ));
    }

    let mut kv_ids = Vec::new();
    for attr_name in [
        "x:Class",
        "x:DataType",
        "Click",
        "Loaded",
        "Tapped",
        "SelectionChanged",
        "TextChanged",
        "Command",
    ] {
        if let Some((key_slice, val_slice)) = extract_attr_slices(source, trimmed, attr_name) {
            let val_end = val_slice.start as usize + val_slice.len as usize;
            let lit = arena.alloc(
                line_span(val_slice.start as usize, val_end, line_0based),
                NodePayload::LiteralExpression {
                    kind: LiteralSyntaxKind::String,
                    value: val_slice,
                },
            );
            kv_ids.push(arena.alloc(
                line_span(key_slice.start as usize, val_end, line_0based),
                NodePayload::KeyValueExpression {
                    key: key_slice,
                    value: Some(lit),
                },
            ));
        }
    }

    let bytes = trimmed.as_bytes();
    let mut i = 0;
    let mut emitted_tag = false;
    while i + 2 < bytes.len() {
        if bytes[i] == b'<' && bytes[i + 1].is_ascii_alphabetic() {
            let start = i + 1;
            let mut end = start + 1;
            while end < bytes.len()
                && (bytes[end].is_ascii_alphanumeric()
                    || bytes[end] == b'_'
                    || bytes[end] == b':'
                    || bytes[end] == b'.')
            {
                end += 1;
            }
            let abs_tag_start = abs_trim + start;
            let abs_tag_end = abs_trim + end;
            let attrs = if !emitted_tag && !kv_ids.is_empty() {
                emitted_tag = true;
                arena.push_children(&kv_ids)
            } else {
                NodeRange::EMPTY
            };
            out.push(arena.alloc(
                line_span(abs_tag_start, abs_tag_end, line_0based),
                NodePayload::UiElement {
                    tag_name: SourceSlice::new(abs_tag_start, abs_tag_end),
                    attributes: attrs,
                    children: NodeRange::EMPTY,
                },
            ));
            i = end;
            continue;
        }
        i += 1;
    }

    if !emitted_tag {
        out.extend(kv_ids);
    }
}

fn extract_attr<'a>(line: &'a str, attr: &str) -> Option<&'a str> {
    let idx = line.find(attr)?;
    let rest = &line[idx + attr.len()..];
    let after_eq = rest.trim_start().strip_prefix('=')?.trim_start();
    let quote = after_eq.chars().next().filter(|&c| c == '"' || c == '\'')?;
    let inner = &after_eq[1..];
    let end = inner.find(quote)?;
    let val = inner[..end].trim();
    (!val.is_empty()).then_some(val)
}

fn extract_attr_slices(source: &str, line: &str, attr: &str) -> Option<(SourceSlice, SourceSlice)> {
    let idx = line.find(attr)?;
    let key_str = &line[idx..idx + attr.len()];
    let rest = &line[idx + attr.len()..];
    let after_eq = rest.trim_start().strip_prefix('=')?.trim_start();
    let quote = after_eq.chars().next().filter(|&c| c == '"' || c == '\'')?;
    let inner = &after_eq[1..];
    let end = inner.find(quote)?;
    let val_str = inner[..end].trim();
    if val_str.is_empty() {
        return None;
    }
    let k_off = subslice_offset(source, key_str);
    let v_off = subslice_offset(source, val_str);
    Some((
        SourceSlice::new(k_off, k_off + key_str.len()),
        SourceSlice::new(v_off, v_off + val_str.len()),
    ))
}
