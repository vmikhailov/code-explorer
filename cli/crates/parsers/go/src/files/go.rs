//! Pure UAST Go file parser (`.go`).
//!
//! Tree-sitter lives privately inside `go/kinds.rs` and `go/uast.rs`.

pub(crate) mod kinds;
pub(crate) mod uast;

use ce_parser_sdk::{FileParser, ParseContext, ParseResult, ParserId, is_generic_test_dir};
use ce_uast::{NodeId, UastArena};

/// Strongly-typed parser ID for Go (`.go`).
pub const ID: ParserId = ParserId("go");

/// Pure, stateless Go `FileParser`: `source (&str) -> ParseResult<(UastArena, NodeId)>`.
#[derive(Debug, Default, Clone, Copy)]
pub struct GoParser;

impl FileParser for GoParser {
    #[inline]
    fn id(&self) -> ParserId {
        ID
    }

    #[inline]
    fn extensions(&self) -> &'static [&'static str] {
        &["go"]
    }

    fn is_test_file(&self, rel_path: &str) -> bool {
        if is_generic_test_dir(rel_path) {
            return true;
        }
        let lower = rel_path.replace('\\', "/").to_ascii_lowercase();
        lower.ends_with("_test.go") || lower.split('/').any(|seg| seg == "testdata")
    }

    fn should_skip_file(&self, rel_path: &str) -> bool {
        let lower = rel_path.to_ascii_lowercase();
        lower.ends_with(".pb.go")
            || lower.ends_with("_generated.go")
            || lower.ends_with(".generated.go")
    }

    #[inline]
    fn runtime_family(&self) -> u8 {
        3
    }

    #[inline]
    fn supports_live_uast_hooks(&self) -> bool {
        true
    }

    #[inline]
    fn shares_directory_package_scope(&self) -> bool {
        true
    }

    fn parse_to_uast(&self, ctx: &ParseContext<'_>) -> ParseResult<(UastArena, NodeId)> {
        uast::parse_go_to_uast(ctx.source)
    }
}
