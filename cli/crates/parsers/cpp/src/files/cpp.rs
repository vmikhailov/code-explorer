//! Pure UAST C++ file parser (`.cpp`, `.cc`, `.cxx`, `.hpp`, `.hh`, `.hxx`, `.inl`).

pub(crate) mod kinds;
pub(crate) mod uast;

use ce_parser_sdk::{FileParser, ParseContext, ParseResult, ParserId, is_test_file_path};
use ce_uast::{NodeId, UastArena};

pub const ID: ParserId = ParserId("cpp");

#[derive(Debug, Default, Clone, Copy)]
pub struct CppParser;

impl FileParser for CppParser {
    #[inline]
    fn id(&self) -> ParserId {
        ID
    }

    #[inline]
    fn extensions(&self) -> &'static [&'static str] {
        &["cpp", "cc", "cxx", "hpp", "hh", "hxx", "inl"]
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
        let lower = rel_path.to_ascii_lowercase();
        lower.ends_with("_test.cpp")
            || lower.ends_with("_tests.cpp")
            || lower.ends_with("_test.cc")
            || lower.ends_with("test.cpp")
            || is_test_file_path(rel_path)
    }

    fn parse_to_uast(&self, ctx: &ParseContext<'_>) -> ParseResult<(UastArena, NodeId)> {
        uast::parse_cpp_to_uast(ctx.source)
    }
}
