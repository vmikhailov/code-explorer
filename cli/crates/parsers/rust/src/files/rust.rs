//! Pure UAST Rust file parser (`.rs`).
//!
//! Tree-sitter lives privately inside `rust/kinds.rs` and `rust/uast.rs`.

pub(crate) mod kinds;
pub(crate) mod uast;

use ce_parser_sdk::{FileParser, ParseContext, ParseResult, ParserId, is_generic_test_dir};
use ce_uast::{NodeId, UastArena};

/// Strongly-typed parser ID for Rust (`.rs`).
pub const ID: ParserId = ParserId("rust");

/// Pure, stateless Rust `FileParser`: `source (&str) -> ParseResult<(UastArena, NodeId)>`.
#[derive(Debug, Default, Clone, Copy)]
pub struct RustParser;

impl FileParser for RustParser {
    #[inline]
    fn id(&self) -> ParserId {
        ID
    }

    #[inline]
    fn extensions(&self) -> &'static [&'static str] {
        &["rs"]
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
        fname.ends_with("_test.rs") || fname.ends_with("_tests.rs") || fname == "tests.rs"
    }

    #[inline]
    fn runtime_family(&self) -> u8 {
        6
    }

    #[inline]
    fn supports_live_uast_hooks(&self) -> bool {
        true
    }

    fn parse_to_uast(&self, ctx: &ParseContext<'_>) -> ParseResult<(UastArena, NodeId)> {
        uast::parse_rust_to_uast(ctx.source)
    }
}
