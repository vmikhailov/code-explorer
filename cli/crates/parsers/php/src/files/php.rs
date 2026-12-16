//! Pure UAST PHP file parser (`.php`, `.phtml`, `.inc`).
//!
//! Tree-sitter lives privately inside `php/kinds.rs` and `php/uast.rs`.

pub(crate) mod kinds;
pub(crate) mod uast;

use ce_parser_sdk::{FileParser, ParseContext, ParseResult, ParserId, is_test_file_path};
use ce_uast::{NodeId, UastArena};

/// Strongly-typed parser ID for PHP (`.php`, `.phtml`, `.inc`).
pub const ID: ParserId = ParserId("php");

/// Pure, stateless PHP `FileParser`: `source (&str) -> ParseResult<(UastArena, NodeId)>`.
#[derive(Debug, Default, Clone, Copy)]
pub struct PhpParser;

impl FileParser for PhpParser {
    #[inline]
    fn id(&self) -> ParserId {
        ID
    }

    #[inline]
    fn extensions(&self) -> &'static [&'static str] {
        &["php", "phtml", "inc"]
    }

    fn is_test_file(&self, rel_path: &str) -> bool {
        if is_test_file_path(rel_path) {
            return true;
        }
        let lower = rel_path.replace('\\', "/").to_ascii_lowercase();
        let file_name = lower.rsplit('/').next().unwrap_or(&lower);
        file_name.ends_with("test.php") || file_name.ends_with("tests.php")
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
        uast::parse_php_to_uast(ctx.source)
    }
}
