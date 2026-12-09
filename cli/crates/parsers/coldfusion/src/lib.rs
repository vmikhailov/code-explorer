//! Pure UAST ColdFusion / CFML platform parser crate (`docs/architecture/parser-architecture.md`).
//!
//! Enforces the **Single-Output Law** at compile time:
//! - Depends ONLY on `ce-uast`, `ce-parser-sdk`, `ce-parser-common`, and format parser helpers.
//! - Zero dependency on `ce-ontology`, `ce-semantics`, `ce-indexing`, or any other platform crate.
//! - Zero disk I/O (`std::fs`) anywhere inside `src/`.

pub mod files;
pub mod projects;

use ce_parser_sdk::{ParserId, ParserRegistry, PlatformPlugin};

/// Canonical list of all file parser IDs owned by the ColdFusion platform crate.
pub const FILE_PARSER_IDS: &[ParserId] = &[files::coldfusion::ID];

/// ColdFusion platform plugin registering the ColdFusion/CFML file parser (`coldfusion`) and
/// CommandBox/Application.cfc manifest parser (`coldfusion.box`).
#[derive(Debug, Default, Clone, Copy)]
pub struct ColdfusionPlatform;

impl PlatformPlugin for ColdfusionPlatform {
    fn name(&self) -> &'static str {
        "coldfusion"
    }

    fn register(&self, registry: &mut ParserRegistry) {
        registry.register_file_parser(files::coldfusion::ColdfusionParser);
        registry.register_project_parser(projects::box_json::BoxJsonParser);
    }
}
