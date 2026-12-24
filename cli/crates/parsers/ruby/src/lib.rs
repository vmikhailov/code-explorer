//! Pure UAST Ruby platform parser crate (`docs/architecture/parser-architecture.md`).
//!
//! Enforces the **Single-Output Law** at compile time:
//! - Depends ONLY on `ce-uast`, `ce-parser-sdk`, `ce-parser-common`, and private raw grammar crates.
//! - Zero dependency on `ce-ontology`, `ce-semantics`, `ce-indexing`, or any other platform crate.
//! - Zero disk I/O (`std::fs`) anywhere inside `src/`.

pub mod files;
pub mod projects;

use ce_parser_sdk::{ParserId, ParserRegistry, PlatformPlugin};

/// Canonical list of all file parser IDs owned by the Ruby platform crate.
pub const FILE_PARSER_IDS: &[ParserId] = &[files::ruby::ID, files::erb::ID, files::haml::ID];

/// Ruby platform plugin registering Ruby file (`ruby`) and Bundler/Gemspec manifest parsers.
#[derive(Debug, Default, Clone, Copy)]
pub struct RubyPlatform;

impl PlatformPlugin for RubyPlatform {
    fn name(&self) -> &'static str {
        "ruby"
    }

    fn register(&self, registry: &mut ParserRegistry) {
        registry.register_file_parser(files::ruby::RubyParser);
        registry.register_file_parser(files::erb::ErbParser);
        registry.register_file_parser(files::haml::HamlParser);
        registry.register_project_parser(projects::gemfile::GemfileParser);
    }
}
