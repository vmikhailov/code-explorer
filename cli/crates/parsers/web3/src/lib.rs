//! Pure UAST Web3 / Smart Contract platform parser crate: **Solidity** and **Move**
//! (`docs/architecture/parser-architecture.md`).
//!
//! Enforces the **Single-Output Law**: zero `ce-ontology`, zero `ce-semantics`, zero `std::fs`.

pub mod files;
pub mod projects;

use ce_parser_sdk::{ParserId, ParserRegistry, PlatformPlugin};

/// Canonical list of all file parser IDs owned by `ce-parser-web3`.
pub const FILE_PARSER_IDS: &[ParserId] = &[files::solidity::ID, files::move_lang::ID];

/// Web3 platform plugin registering `solidity` (`.sol`), `move` (`.move`), and manifest parsers
/// (`foundry.toml`, `Move.toml`).
#[derive(Debug, Default, Clone, Copy)]
pub struct Web3Platform;

impl PlatformPlugin for Web3Platform {
    fn name(&self) -> &'static str {
        "web3"
    }

    fn register(&self, registry: &mut ParserRegistry) {
        registry.register_file_parser(files::solidity::SolidityParser);
        registry.register_file_parser(files::move_lang::MoveParser);

        registry.register_project_parser(projects::foundry::FoundryProjectParser);
        registry.register_project_parser(projects::move_toml::MoveProjectParser);
    }
}
