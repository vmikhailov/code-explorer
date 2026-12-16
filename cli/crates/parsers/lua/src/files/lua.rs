//! Pure UAST Lua file parser (`.lua`).
//!
//! Tree-sitter lives privately inside `lua/kinds.rs` and `lua/uast.rs`.

pub(crate) mod kinds;
pub(crate) mod uast;

use ce_parser_sdk::{FileParser, ParseContext, ParseResult, ParserId, is_test_file_path};
use ce_uast::{NodeId, UastArena};

/// Strongly-typed parser ID for Lua (`.lua`).
pub const ID: ParserId = ParserId("lua");

/// Pure, stateless Lua `FileParser`: `source (&str) -> ParseResult<(UastArena, NodeId)>`.
#[derive(Debug, Default, Clone, Copy)]
pub struct LuaParser;

impl FileParser for LuaParser {
    #[inline]
    fn id(&self) -> ParserId {
        ID
    }

    #[inline]
    fn extensions(&self) -> &'static [&'static str] {
        &["lua"]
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
        lower.ends_with("_spec.lua")
            || lower.ends_with("_test.lua")
            || is_test_file_path(rel_path)
    }

    fn parse_to_uast(&self, ctx: &ParseContext<'_>) -> ParseResult<(UastArena, NodeId)> {
        uast::parse_lua_to_uast(ctx.source)
    }
}
