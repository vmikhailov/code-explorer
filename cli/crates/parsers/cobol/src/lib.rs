//! Pure UAST COBOL platform parser crate (`docs/architecture/parser-architecture.md`).
//!
//! Enforces the **Single-Output Law** at compile time:
//! - Depends ONLY on `ce-uast`, `ce-parser-sdk`, `ce-parser-common`, and private raw grammar crates.
//! - Zero dependency on `ce-ontology`, `ce-semantics`, `ce-indexing`, or any other platform crate.
//! - Zero disk I/O (`std::fs`) anywhere inside `src/`.

pub mod files;
pub mod projects;

use ce_parser_sdk::{ParserId, ParserRegistry, PlatformPlugin};

/// Canonical list of all file parser IDs owned by the COBOL platform crate.
pub const FILE_PARSER_IDS: &[ParserId] = &[files::cobol::ID, files::jcl::ID];

/// COBOL platform plugin registering the COBOL file parser (`cobol`) and
/// COBOL project/copybook manifest parser (`cobol.project`).
#[derive(Debug, Default, Clone, Copy)]
pub struct CobolPlatform;

impl PlatformPlugin for CobolPlatform {
    fn name(&self) -> &'static str {
        "cobol"
    }

    fn register(&self, registry: &mut ParserRegistry) {
        registry.register_file_parser(files::cobol::CobolParser);
        registry.register_file_parser(files::jcl::JclParser);
        registry.register_project_parser(projects::cobol_proj::CobolProjectParser);
    }
}
