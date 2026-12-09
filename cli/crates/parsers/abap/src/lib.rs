//! Pure UAST SAP ABAP platform parser crate (`docs/architecture/parser-architecture.md`).
//!
//! Enforces the **Single-Output Law** at compile time:
//! - Depends ONLY on `ce-uast`, `ce-parser-sdk`, and `ce-parser-common`.
//! - Zero dependency on `ce-ontology`, `ce-semantics`, `ce-indexing`, or any other platform crate.
//! - Zero disk I/O (`std::fs`) anywhere inside `src/`.

pub mod files;
pub mod projects;

use ce_parser_sdk::{ParserId, ParserRegistry, PlatformPlugin};

/// Canonical list of all file parser IDs owned by the ABAP platform crate.
pub const FILE_PARSER_IDS: &[ParserId] = &[files::abap::ID];

/// SAP ABAP platform plugin registering the ABAP file parser (`abap`) and
/// abapGit project manifest parser (`abap.abapgit`).
#[derive(Debug, Default, Clone, Copy)]
pub struct AbapPlatform;

impl PlatformPlugin for AbapPlatform {
    fn name(&self) -> &'static str {
        "abap"
    }

    fn register(&self, registry: &mut ParserRegistry) {
        registry.register_file_parser(files::abap::AbapParser);
        registry.register_project_parser(projects::abapgit::AbapGitParser);
    }
}
