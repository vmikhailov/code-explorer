//! Pure UAST Markdown parser (`ce-parser-common`).

use ce_parser_sdk::{FileParser, ParseContext, ParseResult, ParserId, line_span, subslice_offset};
use ce_uast::{NodeId, NodePayload, NodeRange, SourceSlice, SyntaxModifiers, TextSpan, UastArena};

pub const ID: ParserId = ParserId("markdown");

#[derive(Debug, Default, Clone, Copy)]
pub struct MarkdownParser;

impl FileParser for MarkdownParser {
    #[inline]
    fn id(&self) -> ParserId {
        ID
    }

    #[inline]
    fn extensions(&self) -> &'static [&'static str] {
        &["md", "mdx", "markdown"]
    }

    #[inline]
    fn extraction_policy(
        &self,
        _ctx: &ce_parser_sdk::ExtractionContext<'_>,
    ) -> ce_parser_sdk::ExtractionPolicy {
        ce_parser_sdk::ExtractionPolicy::DOCS_ONLY
    }

    fn parse_to_uast(&self, ctx: &ParseContext<'_>) -> ParseResult<(UastArena, NodeId)> {
        let mut arena = UastArena::with_capacity((ctx.source.len() / 64).max(16));
        let mut kids = Vec::new();
        let (body, _) = ce_parser_sdk::strip_utf8_bom(ctx.source);
        for (line_idx, raw_line) in body.split_inclusive('\n').enumerate() {
            let trimmed = raw_line.trim();
            if let Some(rest) = trimmed.strip_prefix('#') {
                let heading = rest.trim_start_matches('#').trim();
                if !heading.is_empty() {
                    let off = subslice_offset(ctx.source, heading);
                    kids.push(arena.alloc(
                        line_span(off, off + heading.len(), line_idx as u32),
                        NodePayload::NamespaceDeclaration {
                            name: SourceSlice::new(off, off + heading.len()),
                            modifiers: SyntaxModifiers::NONE,
                            is_file_scoped: false,
                            children: NodeRange::EMPTY,
                        },
                    ));
                }
            }
        }
        let children = arena.push_children(&kids);
        let doc_span = TextSpan {
            start_byte: 0,
            end_byte: ctx.source.len() as u32,
            start_line: 0,
            start_col: 0,
            end_line: ctx.source.lines().count().saturating_sub(1) as u32,
            end_col: 0,
        };
        let root = arena.alloc(doc_span, NodePayload::Document { children });
        arena.set_parents(children, root);
        arena.root = Some(root);
        Ok((arena, root))
    }
}
