//! Pure UAST XML / `.config` / `.resx` parser (`ce-parser-common`).

use ce_parser_sdk::{
    ExtractionContext, ExtractionPolicy, FileParser, ParseContext, ParseResult, ParserId,
    line_span, subslice_offset,
};
use ce_uast::{LiteralSyntaxKind, NodeId, NodePayload, NodeRange, SourceSlice, TextSpan, UastArena};

pub const ID: ParserId = ParserId("xml");

#[derive(Debug, Default, Clone, Copy)]
pub struct XmlParser;

impl FileParser for XmlParser {
    #[inline]
    fn id(&self) -> ParserId {
        ID
    }

    #[inline]
    fn extensions(&self) -> &'static [&'static str] {
        &["xml", "config", "resx"]
    }

    #[inline]
    fn extraction_policy(&self, ctx: &ExtractionContext<'_>) -> ExtractionPolicy {
        if ctx.is_test() {
            ExtractionPolicy::NONE
        } else {
            ExtractionPolicy::SYMBOLS.union(ExtractionPolicy::CONFIG_KV)
        }
    }

    #[inline]
    fn supports_live_uast_hooks(&self) -> bool {
        true
    }

    fn parse_to_uast(&self, ctx: &ParseContext<'_>) -> ParseResult<(UastArena, NodeId)> {
        Ok(parse_xml_to_uast(ctx.source))
    }
}

/// Reusable pure-Rust XML -> `UastArena` lowering (`UiElement` + `KeyValueExpression` attributes).
pub fn parse_xml_to_uast(source: &str) -> (UastArena, NodeId) {
    let mut arena = UastArena::with_capacity((source.len() / 32).max(16));
    let mut top_kids = Vec::new();
    let (body, mut line_start) = ce_parser_sdk::strip_utf8_bom(source);
    let mut line_idx = 0u32;

    for raw_line in body.split_inclusive('\n') {
        lower_xml_line(source, raw_line, line_start, line_idx, &mut arena, &mut top_kids);
        line_start += raw_line.len();
        line_idx += 1;
    }
    if line_start < source.len() {
        lower_xml_line(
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
        end_line: source.lines().count().saturating_sub(1) as u32,
        end_col: 0,
    };
    let root = arena.alloc(doc_span, NodePayload::Document { children });
    arena.set_parents(children, root);
    arena.root = Some(root);
    (arena, root)
}

fn lower_xml_line(
    source: &str,
    raw_line: &str,
    line_start: usize,
    line_0based: u32,
    arena: &mut UastArena,
    out: &mut Vec<NodeId>,
) {
    let bytes = raw_line.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'<'
            && i + 1 < bytes.len()
            && !matches!(bytes[i + 1], b'/' | b'!' | b'?')
        {
            let tag_start = i + 1;
            let mut tag_end = tag_start;
            while tag_end < bytes.len()
                && !matches!(bytes[tag_end], b' ' | b'\t' | b'\r' | b'\n' | b'>' | b'/')
            {
                tag_end += 1;
            }
            if tag_end > tag_start {
                let abs_tag_start = line_start + tag_start;
                let abs_tag_end = line_start + tag_end;
                let tag_close = raw_line[tag_end..]
                    .find('>')
                    .map(|p| tag_end + p)
                    .unwrap_or(bytes.len());
                let attr_region = &raw_line[tag_end..tag_close];
                let attrs = lower_xml_attrs(source, attr_region, line_0based, arena);
                let mut children_vec = Vec::new();
                // Extract simple inline text body `<Tag>Value</Tag>` on the same line.
                if tag_close + 1 < bytes.len() && bytes[tag_close] == b'>' {
                    let after = &raw_line[tag_close + 1..];
                    if let Some(close_idx) = after.find("</") {
                        let inner = after[..close_idx].trim();
                        if !inner.is_empty() && !inner.contains('<') {
                            let off = subslice_offset(source, inner);
                            children_vec.push(arena.alloc(
                                line_span(off, off + inner.len(), line_0based),
                                NodePayload::LiteralExpression {
                                    kind: LiteralSyntaxKind::String,
                                    value: SourceSlice::new(off, off + inner.len()),
                                },
                            ));
                        }
                    }
                }
                let children = arena.push_children(&children_vec);
                out.push(arena.alloc(
                    line_span(line_start + i, line_start + tag_close.min(bytes.len()), line_0based),
                    NodePayload::UiElement {
                        tag_name: SourceSlice::new(abs_tag_start, abs_tag_end),
                        attributes: attrs,
                        children,
                    },
                ));
                i = (tag_close + 1).min(bytes.len());
                continue;
            }
        }
        i += 1;
    }
}

fn lower_xml_attrs(
    source: &str,
    attr_region: &str,
    line_0based: u32,
    arena: &mut UastArena,
) -> NodeRange {
    let mut kv_ids = Vec::new();
    let bytes = attr_region.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        while i < bytes.len() && (bytes[i].is_ascii_whitespace() || bytes[i] == b'/') {
            i += 1;
        }
        let k_start = i;
        while i < bytes.len() && !matches!(bytes[i], b'=' | b' ' | b'\t' | b'\r' | b'\n' | b'/') {
            i += 1;
        }
        let k_end = i;
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if k_end == k_start || i >= bytes.len() || bytes[i] != b'=' {
            i += 1;
            continue;
        }
        i += 1; // skip '='
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= bytes.len() || !matches!(bytes[i], b'"' | b'\'') {
            continue;
        }
        let quote = bytes[i];
        i += 1;
        let v_start = i;
        while i < bytes.len() && bytes[i] != quote {
            i += 1;
        }
        let v_end = i;
        if i < bytes.len() {
            i += 1;
        }
        let key_str = &attr_region[k_start..k_end];
        let val_str = &attr_region[v_start..v_end];
        let k_off = subslice_offset(source, key_str);
        let v_off = subslice_offset(source, val_str);
        let lit = arena.alloc(
            line_span(v_off, v_off + val_str.len(), line_0based),
            NodePayload::LiteralExpression {
                kind: LiteralSyntaxKind::String,
                value: SourceSlice::new(v_off, v_off + val_str.len()),
            },
        );
        kv_ids.push(arena.alloc(
            line_span(k_off, v_off + val_str.len(), line_0based),
            NodePayload::KeyValueExpression {
                key: SourceSlice::new(k_off, k_off + key_str.len()),
                value: Some(lit),
            },
        ));
    }
    arena.push_children(&kv_ids)
}
