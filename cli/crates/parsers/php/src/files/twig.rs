//! Pure UAST Symfony Twig template parser (`.twig`).

use ce_parser_common::html_template::{TemplateDialect, parse_html_template};
use ce_parser_sdk::{FileParser, ParseContext, ParseResult, ParserId};
use ce_uast::{NodeId, UastArena};

pub const ID: ParserId = ParserId("twig");

#[derive(Debug, Default, Clone, Copy)]
pub struct TwigParser;

impl FileParser for TwigParser {
    #[inline]
    fn id(&self) -> ParserId {
        ID
    }

    #[inline]
    fn extensions(&self) -> &'static [&'static str] {
        &["twig"]
    }

    #[inline]
    fn runtime_family(&self) -> u8 {
        7
    }

    #[inline]
    fn supports_live_uast_hooks(&self) -> bool {
        true
    }

    fn parse_to_uast(&self, ctx: &ParseContext<'_>) -> ParseResult<(UastArena, NodeId)> {
        Ok(parse_html_template(ctx, TemplateDialect::Twig))
    }
}
