//! Pure UAST Dart / Flutter platform parser crate (`docs/architecture/parser-architecture.md`).
//!
//! Enforces the **Single-Output Law** at compile time:
//! - Depends ONLY on `ce-uast`, `ce-parser-sdk`, `ce-parser-common`, and private raw grammar crates.
//! - Zero dependency on `ce-ontology`, `ce-semantics`, `ce-indexing`, or any other platform crate.
//! - Zero disk I/O (`std::fs`) anywhere inside `src/`.

pub mod files;
pub mod projects;

use ce_parser_sdk::{ParserId, ParserRegistry, PlatformPlugin};

/// Canonical list of all file parser IDs owned by the Dart platform crate.
pub const FILE_PARSER_IDS: &[ParserId] = &[files::dart::ID];

/// Dart / Flutter platform plugin registering Dart file (`dart`) and `pubspec.yaml` manifest parsers.
#[derive(Debug, Default, Clone, Copy)]
pub struct DartPlatform;

impl PlatformPlugin for DartPlatform {
    fn name(&self) -> &'static str {
        "dart"
    }

    fn register(&self, registry: &mut ParserRegistry) {
        registry.register_file_parser(files::dart::DartParser);
        registry.register_project_parser(projects::pubspec::PubspecParser);
    }
}
