//! Pure UAST Python file parser (`.py`, `.pyi`).
//!
//! Tree-sitter lives privately inside `python/kinds.rs` and `python/uast.rs`.

pub(crate) mod kinds;
pub(crate) mod uast;

use ce_parser_sdk::{FileParser, ParseContext, ParseResult, ParserId, is_generic_test_dir};
use ce_uast::{NodeId, UastArena};

/// Strongly-typed parser ID for Python (`.py`, `.pyi`).
pub const ID: ParserId = ParserId("python");

/// Pure, stateless Python `FileParser`: `source (&str) -> ParseResult<(UastArena, NodeId)>`.
#[derive(Debug, Default, Clone, Copy)]
pub struct PythonParser;

impl FileParser for PythonParser {
    #[inline]
    fn id(&self) -> ParserId {
        ID
    }

    #[inline]
    fn extensions(&self) -> &'static [&'static str] {
        &["py", "pyi"]
    }

    fn is_test_file(&self, rel_path: &str) -> bool {
        if is_generic_test_dir(rel_path) {
            return true;
        }
        let lower = rel_path.replace('\\', "/").to_ascii_lowercase();
        if lower
            .split('/')
            .any(|seg| seg == "test_data" || seg == "testdata")
        {
            return true;
        }
        let fname = lower.rsplit('/').next().unwrap_or(&lower);
        fname.ends_with("_test.py") || fname.starts_with("test_")
    }

    #[inline]
    fn runtime_family(&self) -> u8 {
        2
    }

    #[inline]
    fn supports_live_uast_hooks(&self) -> bool {
        true
    }

    fn parse_to_uast(&self, ctx: &ParseContext<'_>) -> ParseResult<(UastArena, NodeId)> {
        uast::parse_python_to_uast(ctx.source)
    }
}
