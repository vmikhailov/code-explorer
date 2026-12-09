//! Pure UAST Rust platform parser crate (`docs/architecture/parser-architecture.md`).
//!
//! Enforces the **Single-Output Law** at compile time:
//! - Depends ONLY on `ce-uast`, `ce-parser-sdk`, `ce-parser-common`, `toml`, and `tree-sitter-rust`.
//! - Zero dependency on `ce-ontology`, `ce-semantics`, `ce-indexing`, or any other platform crate.
//! - Zero disk I/O (`std::fs`) anywhere inside `src/`.

pub mod files;
pub mod projects;

use ce_parser_sdk::{ParserId, ParserRegistry, PlatformPlugin};

/// Canonical list of all file parser IDs owned by the Rust platform crate.
pub const FILE_PARSER_IDS: &[ParserId] = &[files::rust::ID];

/// Rust platform plugin registering the Rust file parser (`rust`) and manifest parser (`rust.cargo`).
#[derive(Debug, Default, Clone, Copy)]
pub struct RustPlatform;

impl PlatformPlugin for RustPlatform {
    fn name(&self) -> &'static str {
        "rust"
    }

    fn register(&self, registry: &mut ParserRegistry) {
        registry.register_file_parser(files::rust::RustParser);
        registry.register_project_parser(projects::cargo::CargoTomlParser);
    }
}
