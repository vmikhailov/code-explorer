//! Pure UAST Ruby file parser (`.rb`, `.rake`, `Rakefile`).
//!
//! Tree-sitter lives privately inside `ruby/kinds.rs` and `ruby/uast.rs`.

pub(crate) mod kinds;
pub(crate) mod uast;

use ce_parser_sdk::{FileParser, ParseContext, ParseResult, ParserId, is_test_file_path};
use ce_uast::{NodeId, UastArena};

/// Strongly-typed parser ID for Ruby (`.rb`, `.rake`, `Rakefile`).
pub const ID: ParserId = ParserId("ruby");

/// Pure, stateless Ruby `FileParser`: `source (&str) -> ParseResult<(UastArena, NodeId)>`.
#[derive(Debug, Default, Clone, Copy)]
pub struct RubyParser;

impl FileParser for RubyParser {
    #[inline]
    fn id(&self) -> ParserId {
        ID
    }

    #[inline]
    fn extensions(&self) -> &'static [&'static str] {
        &["rb", "rake", "podspec"]
    }

    #[inline]
    fn filenames(&self) -> &'static [&'static str] {
        &["Rakefile"]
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
        lower.ends_with("_spec.rb")
            || lower.ends_with("_test.rb")
            || lower.starts_with("spec/")
            || lower.contains("/spec/")
            || is_test_file_path(rel_path)
    }

    fn parse_to_uast(&self, ctx: &ParseContext<'_>) -> ParseResult<(UastArena, NodeId)> {
        uast::parse_ruby_to_uast(ctx.source)
    }
}
