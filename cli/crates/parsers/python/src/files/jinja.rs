//! Pure UAST Jinja2 / Django HTML template parser (`.j2`, `.jinja`, `.jinja2`, `templates/**/*.html`).

use ce_parser_common::html_template::{TemplateDialect, parse_html_template};
use ce_parser_sdk::{FileParser, ParseContext, ParseResult, ParserId};
use ce_uast::{NodeId, UastArena};

pub const ID: ParserId = ParserId("jinja");

#[derive(Debug, Default, Clone, Copy)]
pub struct JinjaParser;

impl FileParser for JinjaParser {
    #[inline]
    fn id(&self) -> ParserId {
        ID
    }

    #[inline]
    fn extensions(&self) -> &'static [&'static str] {
        &["j2", "jinja", "jinja2", "liquid", "tera", "mako"]
    }

    #[inline]
    fn has_path_matcher(&self) -> Option<bool> {
        Some(true)
    }

    #[inline]
    fn path_matcher_extensions(&self) -> &'static [&'static str] {
        &["html", "htm"]
    }

    fn matches_path(&self, rel_path: &str) -> bool {
        let lower = rel_path.replace('\\', "/").to_ascii_lowercase();
        let fname = lower.rsplit('/').next().unwrap_or(&lower);
        (lower.contains("/templates/") || lower.starts_with("templates/"))
            && (fname.ends_with(".html") || fname.ends_with(".htm"))
    }

    #[inline]
    fn runtime_family(&self) -> u8 {
        2
    }

    #[inline]
    fn supports_live_uast_hooks(&self) -> bool {
        true
    }

    fn parse_to_uast(&self, ctx: &ParseContext<'_>) -> ParseResult<(UastArena, NodeId)> {
        Ok(parse_html_template(ctx, TemplateDialect::Jinja))
    }
}
