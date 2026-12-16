//! Pure UAST Clojure / ClojureScript file parser (`.clj`, `.cljs`, `.cljc`).
//!
//! Tree-sitter lives privately inside `clojure/kinds.rs` and `clojure/uast.rs`.

pub(crate) mod kinds;
pub(crate) mod uast;

use ce_parser_sdk::{FileParser, ParseContext, ParseResult, ParserId, is_test_file_path};
use ce_uast::{NodeId, UastArena};

/// Strongly-typed parser ID for Clojure (`.clj`, `.cljs`, `.cljc`).
pub const ID: ParserId = ParserId("clojure");

/// Pure, stateless Clojure `FileParser`: `source (&str) -> ParseResult<(UastArena, NodeId)>`.
#[derive(Debug, Default, Clone, Copy)]
pub struct ClojureParser;

impl FileParser for ClojureParser {
    #[inline]
    fn id(&self) -> ParserId {
        ID
    }

    #[inline]
    fn extensions(&self) -> &'static [&'static str] {
        &["clj", "cljs", "cljc"]
    }

    fn is_test_file(&self, rel_path: &str) -> bool {
        let lower = rel_path.to_ascii_lowercase();
        lower.ends_with("_test.clj")
            || lower.ends_with("_test.cljs")
            || lower.ends_with("_test.cljc")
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
        uast::parse_clojure_to_uast(ctx.source)
    }
}
