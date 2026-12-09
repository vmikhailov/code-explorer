//! Pure UAST BEAM (`elixir`, `erlang`) platform parser crate (`docs/architecture/parser-architecture.md`).
//!
//! Enforces the **Single-Output Law** at compile time:
//! - Depends ONLY on `ce-uast`, `ce-parser-sdk`, `ce-parser-common`, and private raw grammar crates.
//! - Zero dependency on `ce-ontology`, `ce-semantics`, `ce-indexing`, or any other platform crate.
//! - Zero disk I/O (`std::fs`) anywhere inside `src/`.

pub mod files;
pub mod projects;

use ce_parser_sdk::{ParserId, ParserRegistry, PlatformPlugin};

/// Canonical list of all file parser IDs owned by the BEAM platform crate.
pub const FILE_PARSER_IDS: &[ParserId] = &[files::elixir::ID, files::erlang::ID];

/// BEAM platform plugin registering file parsers (`elixir`, `erlang`) and the
/// Mix / Rebar3 manifest parser (`beam.mix`).
#[derive(Debug, Default, Clone, Copy)]
pub struct BeamPlatform;

impl PlatformPlugin for BeamPlatform {
    fn name(&self) -> &'static str {
        "beam"
    }

    fn register(&self, registry: &mut ParserRegistry) {
        registry.register_file_parser(files::elixir::ElixirParser);
        registry.register_file_parser(files::erlang::ErlangParser);

        registry.register_project_parser(projects::mix::MixProjectParser);
    }
}
