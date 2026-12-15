//! Pure UAST Scientific & Data platform parser crate: **R**, **Julia**, and **Fortran**
//! (`docs/architecture/parser-architecture.md`).
//!
//! Enforces the **Single-Output Law**:
//! - Zero dependency on `ce-ontology`, `ce-semantics`, `ce-indexing`, or any sibling platform crate.
//! - Zero disk I/O (`std::fs`) anywhere inside `src/`.

pub mod files;
pub mod projects;

use ce_parser_sdk::{ParserId, ParserRegistry, PlatformPlugin};

/// Canonical list of all file parser IDs owned by `ce-parser-scientific`.
pub const FILE_PARSER_IDS: &[ParserId] = &[
    files::r::ID,
    files::julia::ID,
    files::fortran::ID,
];

/// Scientific & Data platform plugin registering `r`, `julia`, `fortran` file parsers
/// and `DESCRIPTION`, `Project.toml`, `fpm.toml` project manifest parsers.
#[derive(Debug, Default, Clone, Copy)]
pub struct ScientificPlatform;

impl PlatformPlugin for ScientificPlatform {
    fn name(&self) -> &'static str {
        "scientific"
    }

    fn register(&self, registry: &mut ParserRegistry) {
        registry.register_file_parser(files::r::RParser);
        registry.register_file_parser(files::julia::JuliaParser);
        registry.register_file_parser(files::fortran::FortranParser);

        registry.register_project_parser(projects::r_description::RDescriptionParser);
        registry.register_project_parser(projects::julia_project::JuliaProjectParser);
        registry.register_project_parser(projects::fpm::FpmProjectParser);
    }
}
