//! Pure UAST OCaml platform parser crate (`docs/architecture/parser-architecture.md`).
//!
//! Enforces the **Single-Output Law** at compile time:
//! - Depends ONLY on `ce-uast`, `ce-parser-sdk`, `ce-parser-common`, and private raw grammar crates.
//! - Zero dependency on `ce-ontology`, `ce-semantics`, `ce-indexing`, or any other platform crate.
//! - Zero disk I/O (`std::fs`) anywhere inside `src/`.

pub mod files;
pub mod projects;

use ce_parser_sdk::{ParserId, ParserRegistry, PlatformPlugin};

/// Canonical list of all file parser IDs owned by the OCaml platform crate.
pub const FILE_PARSER_IDS: &[ParserId] = &[files::ocaml::ID];

/// OCaml platform plugin registering the OCaml file parser (`ocaml`) and
/// Dune/Opam project manifest parser (`ocaml.dune`).
#[derive(Debug, Default, Clone, Copy)]
pub struct OcamlPlatform;

impl PlatformPlugin for OcamlPlatform {
    fn name(&self) -> &'static str {
        "ocaml"
    }

    fn register(&self, registry: &mut ParserRegistry) {
        registry.register_file_parser(files::ocaml::OcamlParser);
        registry.register_project_parser(projects::dune::DuneParser);
    }
}
