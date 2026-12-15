//! Pure UAST PHP platform parser crate (`docs/architecture/parser-architecture.md`).
//!
//! Enforces the **Single-Output Law** at compile time:
//! - Depends ONLY on `ce-uast`, `ce-parser-sdk`, `ce-parser-common`, and private raw parser crates.
//! - Zero dependency on `ce-ontology`, `ce-semantics`, `ce-indexing`, or any other platform crate.
//! - Zero disk I/O (`std::fs`) anywhere inside `src/`.

pub mod files;
pub mod projects;

use ce_parser_sdk::{ParserId, ParserRegistry, PlatformPlugin};

/// Canonical list of all file parser IDs owned by the PHP platform crate.
pub const FILE_PARSER_IDS: &[ParserId] = &[files::blade::ID, files::php::ID, files::twig::ID];

/// PHP platform plugin registering PHP file (`php`) and Composer manifest (`composer.json`) parsers.
#[derive(Debug, Default, Clone, Copy)]
pub struct PhpPlatform;

impl PlatformPlugin for PhpPlatform {
    fn name(&self) -> &'static str {
        "php"
    }

    fn register(&self, registry: &mut ParserRegistry) {
        registry.register_file_parser(files::blade::BladeParser);
        registry.register_file_parser(files::php::PhpParser);
        registry.register_file_parser(files::twig::TwigParser);
        registry.register_project_parser(projects::composer::ComposerParser);
    }
}
