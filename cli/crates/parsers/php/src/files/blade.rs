//! Pure UAST Laravel Blade template parser (`*.blade.php`).

use ce_parser_common::html_template::{TemplateDialect, parse_html_template};
use ce_parser_sdk::{FileParser, ParseContext, ParseResult, ParserId};
use ce_uast::{NodeId, UastArena};

pub const ID: ParserId = ParserId("blade");

#[derive(Debug, Default, Clone, Copy)]
pub struct BladeParser;

impl FileParser for BladeParser {
    #[inline]
    fn id(&self) -> ParserId {
        ID
    }

    #[inline]
    fn extensions(&self) -> &'static [&'static str] {
        &[]
    }

    #[inline]
    fn has_path_matcher(&self) -> Option<bool> {
        Some(true)
    }

    #[inline]
    fn path_matcher_extensions(&self) -> &'static [&'static str] {
        &["php"]
    }

    fn matches_path(&self, rel_path: &str) -> bool {
        rel_path.to_ascii_lowercase().ends_with(".blade.php")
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
        Ok(parse_html_template(ctx, TemplateDialect::Blade))
    }
}
