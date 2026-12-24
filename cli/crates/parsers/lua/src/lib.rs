//! Pure UAST Lua platform parser crate (`docs/architecture/parser-architecture.md`).
//!
//! Enforces the **Single-Output Law** at compile time:
//! - Depends ONLY on `ce-uast`, `ce-parser-sdk`, `ce-parser-common`, and private raw grammar crates.
//! - Zero dependency on `ce-ontology`, `ce-semantics`, `ce-indexing`, or any other platform crate.
//! - Zero disk I/O (`std::fs`) anywhere inside `src/`.

pub mod files;
pub mod projects;

use ce_parser_sdk::{ParserId, ParserRegistry, PlatformPlugin};

/// Canonical list of all file parser IDs owned by the Lua platform crate.
pub const FILE_PARSER_IDS: &[ParserId] = &[files::lua::ID, files::moonscript::ID];

/// Lua platform plugin registering Lua file (`lua`) and LuaRocks manifest (`*.rockspec`) parsers.
#[derive(Debug, Default, Clone, Copy)]
pub struct LuaPlatform;

impl PlatformPlugin for LuaPlatform {
    fn name(&self) -> &'static str {
        "lua"
    }

    fn register(&self, registry: &mut ParserRegistry) {
        registry.register_file_parser(files::lua::LuaParser);
        registry.register_file_parser(files::moonscript::MoonScriptParser);
        registry.register_project_parser(projects::rockspec::RockspecParser);
    }
}
