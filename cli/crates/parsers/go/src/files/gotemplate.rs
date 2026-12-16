//! Pure UAST Go `html/template` & `text/template` parser (`.tmpl`, `.gohtml`, `.gotmpl`).

use ce_parser_common::html_template::{TemplateDialect, parse_html_template};
use ce_parser_sdk::{FileParser, ParseContext, ParseResult, ParserId};
use ce_uast::{NodeId, UastArena};

pub const ID: ParserId = ParserId("gotemplate");

#[derive(Debug, Default, Clone, Copy)]
pub struct GoTemplateParser;

impl FileParser for GoTemplateParser {
    #[inline]
    fn id(&self) -> ParserId {
        ID
    }

    #[inline]
    fn extensions(&self) -> &'static [&'static str] {
        &["tmpl", "gohtml", "gotmpl"]
    }

    #[inline]
    fn runtime_family(&self) -> u8 {
        3
    }

    #[inline]
    fn supports_live_uast_hooks(&self) -> bool {
        true
    }

    fn parse_to_uast(&self, ctx: &ParseContext<'_>) -> ParseResult<(UastArena, NodeId)> {
        Ok(parse_html_template(ctx, TemplateDialect::GoTemplate))
    }
}
