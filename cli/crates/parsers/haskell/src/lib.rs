//! Pure UAST Haskell platform parser crate (`docs/architecture/parser-architecture.md`).
//!
//! Enforces the **Single-Output Law** at compile time:
//! - Depends ONLY on `ce-uast`, `ce-parser-sdk`, `ce-parser-common`, and private raw grammar crates.
//! - Zero dependency on `ce-ontology`, `ce-semantics`, `ce-indexing`, or any other platform crate.
//! - Zero disk I/O (`std::fs`) anywhere inside `src/`.

pub mod files;
pub mod projects;

use ce_parser_sdk::{ParserId, ParserRegistry, PlatformPlugin};

/// Canonical list of all file parser IDs owned by the Haskell platform crate.
pub const FILE_PARSER_IDS: &[ParserId] = &[files::haskell::ID];

/// Haskell platform plugin registering the Haskell file parser (`haskell`) and
/// Cabal/Stack project manifest parser (`haskell.cabal`).
#[derive(Debug, Default, Clone, Copy)]
pub struct HaskellPlatform;

impl PlatformPlugin for HaskellPlatform {
    fn name(&self) -> &'static str {
        "haskell"
    }

    fn register(&self, registry: &mut ParserRegistry) {
        registry.register_file_parser(files::haskell::HaskellParser);
        registry.register_project_parser(projects::cabal::CabalParser);
    }
}
