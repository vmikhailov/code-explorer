//! Pure UAST Handlebars / Mustache / EJS / Nunjucks HTML template parser
//! (`.hbs`, `.handlebars`, `.ejs`, `.mustache`, `.njk`).

use ce_parser_common::html_template::{TemplateDialect, parse_html_template};
use ce_parser_sdk::{FileParser, ParseContext, ParseResult, ParserId};
use ce_uast::{NodeId, UastArena};

pub const ID: ParserId = ParserId("js_template");

#[derive(Debug, Default, Clone, Copy)]
pub struct JsTemplateParser;

impl FileParser for JsTemplateParser {
    #[inline]
    fn id(&self) -> ParserId {
        ID
    }

    #[inline]
    fn extensions(&self) -> &'static [&'static str] {
        &["hbs", "handlebars", "ejs", "mustache", "njk", "eta"]
    }

    #[inline]
    fn runtime_family(&self) -> u8 {
        1
    }

    #[inline]
    fn supports_live_uast_hooks(&self) -> bool {
        true
    }

    fn parse_to_uast(&self, ctx: &ParseContext<'_>) -> ParseResult<(UastArena, NodeId)> {
        Ok(parse_html_template(ctx, TemplateDialect::HandlebarsEjs))
    }
}
