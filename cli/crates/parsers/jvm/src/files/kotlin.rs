//! Pure UAST Kotlin file parser (`.kt`, `.kts`).
//!
//! Tree-sitter lives privately inside `kotlin/kinds.rs` and `kotlin/uast.rs`.

pub(crate) mod kinds;
pub(crate) mod uast;

use ce_parser_sdk::{FileParser, ParseContext, ParseResult, ParserId, is_generic_test_dir};
use ce_uast::{NodeId, UastArena};

/// Strongly-typed parser ID for Kotlin (`.kt`, `.kts`).
pub const ID: ParserId = ParserId("kotlin");

/// Pure, stateless Kotlin `FileParser`: `source (&str) -> ParseResult<(UastArena, NodeId)>`.
#[derive(Debug, Default, Clone, Copy)]
pub struct KotlinParser;

impl FileParser for KotlinParser {
    #[inline]
    fn id(&self) -> ParserId {
        ID
    }

    #[inline]
    fn extensions(&self) -> &'static [&'static str] {
        &["kt", "kts"]
    }

    fn is_test_file(&self, rel_path: &str) -> bool {
        if is_generic_test_dir(rel_path) {
            return true;
        }
        let fname = rel_path
            .rsplit(['/', '\\'])
            .next()
            .unwrap_or(rel_path)
            .to_ascii_lowercase();
        fname.ends_with("tests.kt") || fname.ends_with("test.kt")
    }

    fn should_skip_content(&self, source: &str) -> bool {
        ce_parser_sdk::is_unexpanded_template_source(source)
    }

    #[inline]
    fn runtime_family(&self) -> u8 {
        5
    }

    #[inline]
    fn supports_live_uast_hooks(&self) -> bool {
        true
    }

    fn parse_to_uast(&self, ctx: &ParseContext<'_>) -> ParseResult<(UastArena, NodeId)> {
        uast::parse_kotlin_to_uast(ctx.source)
    }
}
