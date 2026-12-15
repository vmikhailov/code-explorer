//! Pure UAST Go platform parser crate (`docs/architecture/parser-architecture.md`).
//!
//! Enforces the **Single-Output Law** at compile time:
//! - Depends ONLY on `ce-uast`, `ce-parser-sdk`, `ce-parser-common`, and `tree-sitter-go`.
//! - Zero dependency on `ce-ontology`, `ce-semantics`, `ce-indexing`, or any other platform crate.
//! - Zero disk I/O (`std::fs`) anywhere inside `src/`.

pub mod files;
pub mod projects;

use ce_parser_sdk::{ParserId, ParserRegistry, PlatformPlugin};

/// Canonical list of all file parser IDs owned by the Go platform crate.
pub const FILE_PARSER_IDS: &[ParserId] = &[files::go::ID, files::gotemplate::ID];

/// Go platform plugin registering the Go file parser (`go`) and manifest parser (`go.gomod`).
#[derive(Debug, Default, Clone, Copy)]
pub struct GoPlatform;

impl PlatformPlugin for GoPlatform {
    fn name(&self) -> &'static str {
        "go"
    }

    fn register(&self, registry: &mut ParserRegistry) {
        registry.register_file_parser(files::go::GoParser);
        registry.register_file_parser(files::gotemplate::GoTemplateParser);
        registry.register_project_parser(projects::gomod::GoModParser);
    }
}
