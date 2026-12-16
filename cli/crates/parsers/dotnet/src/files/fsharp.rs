//! Pure UAST F# file parser (`.fs`, `.fsi`, `.fsx`).

pub(crate) mod kinds;
pub(crate) mod uast;

use ce_parser_sdk::{FileParser, ParseContext, ParseResult, ParserId, is_test_file_path};
use ce_uast::{NodeId, UastArena};

pub const ID: ParserId = ParserId("fsharp");

#[derive(Debug, Default, Clone, Copy)]
pub struct FSharpParser;

impl FileParser for FSharpParser {
    #[inline]
    fn id(&self) -> ParserId {
        ID
    }

    #[inline]
    fn extensions(&self) -> &'static [&'static str] {
        &["fs", "fsi", "fsx"]
    }

    fn is_test_file(&self, rel_path: &str) -> bool {
        let lower = rel_path.to_ascii_lowercase();
        lower.ends_with("tests.fs") || lower.ends_with("test.fs") || is_test_file_path(rel_path)
    }

    #[inline]
    fn runtime_family(&self) -> u8 {
        4
    }

    #[inline]
    fn supports_live_uast_hooks(&self) -> bool {
        true
    }

    fn parse_to_uast(&self, ctx: &ParseContext<'_>) -> ParseResult<(UastArena, NodeId)> {
        uast::parse_fsharp_to_uast(ctx.source)
    }
}
