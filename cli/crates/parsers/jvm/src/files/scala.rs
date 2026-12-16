//! Pure UAST Scala file parser (`.scala`, `.sc`).
//!
//! Tree-sitter lives privately inside `scala/kinds.rs` and `scala/uast.rs`.

pub(crate) mod kinds;
pub(crate) mod uast;

use ce_parser_sdk::{FileParser, ParseContext, ParseResult, ParserId, is_test_file_path};
use ce_uast::{NodeId, UastArena};

/// Strongly-typed parser ID for Scala (`.scala`, `.sc`).
pub const ID: ParserId = ParserId("scala");

/// Pure, stateless Scala `FileParser`: `source (&str) -> ParseResult<(UastArena, NodeId)>`.
#[derive(Debug, Default, Clone, Copy)]
pub struct ScalaParser;

impl FileParser for ScalaParser {
    #[inline]
    fn id(&self) -> ParserId {
        ID
    }

    #[inline]
    fn extensions(&self) -> &'static [&'static str] {
        &["scala", "sc"]
    }

    fn is_test_file(&self, rel_path: &str) -> bool {
        let lower = rel_path.to_ascii_lowercase();
        lower.ends_with("spec.scala")
            || lower.ends_with("test.scala")
            || lower.ends_with("suite.scala")
            || is_test_file_path(rel_path)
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
        uast::parse_scala_to_uast(ctx.source)
    }
}
