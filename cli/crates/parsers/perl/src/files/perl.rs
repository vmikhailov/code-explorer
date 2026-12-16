//! Pure UAST Perl file parser (`.pl`, `.pm`, `.t`).
//!
//! Tree-sitter lives privately inside `perl/kinds.rs` and `perl/uast.rs`.

pub(crate) mod kinds;
pub(crate) mod uast;

use ce_parser_sdk::{FileParser, ParseContext, ParseResult, ParserId, is_test_file_path};
use ce_uast::{NodeId, UastArena};

/// Strongly-typed parser ID for Perl (`.pl`, `.pm`, `.t`).
pub const ID: ParserId = ParserId("perl");

/// Pure, stateless Perl `FileParser`: `source (&str) -> ParseResult<(UastArena, NodeId)>`.
#[derive(Debug, Default, Clone, Copy)]
pub struct PerlParser;

impl FileParser for PerlParser {
    #[inline]
    fn id(&self) -> ParserId {
        ID
    }

    #[inline]
    fn extensions(&self) -> &'static [&'static str] {
        &["pl", "pm", "t"]
    }

    #[inline]
    fn supports_live_uast_hooks(&self) -> bool {
        true
    }

    #[inline]
    fn is_callable_language(&self) -> bool {
        true
    }

    fn is_test_file(&self, rel_path: &str) -> bool {
        let lower = rel_path.replace('\\', "/").to_ascii_lowercase();
        lower.ends_with(".t") || is_test_file_path(rel_path)
    }

    fn parse_to_uast(&self, ctx: &ParseContext<'_>) -> ParseResult<(UastArena, NodeId)> {
        uast::parse_perl_to_uast(ctx.source)
    }
}
