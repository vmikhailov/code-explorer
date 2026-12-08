//! Cross-platform shared UAST file parsers (`docs/architecture/parser-architecture.md`).
//!
//! Exports strongly-typed [`ce_parser_sdk::ParserId`] constants (`json::ID`, `xml::ID`,
//! `yaml::ID`, `toml::ID`, `sql::ID`, `markdown::ID`) reused across all platform crates
//! without duplication. Zero dependency on `ce-ontology` or `ce-semantics`.

pub mod json;
pub mod markdown;
pub mod sql;
pub mod toml;
pub mod xml;
pub mod yaml;

use ce_parser_sdk::{ParserRegistry, PlatformPlugin};

/// Shared common-formats plugin registering Tier-2 cross-platform parsers.
#[derive(Debug, Default, Clone, Copy)]
pub struct CommonPlatform;

impl PlatformPlugin for CommonPlatform {
    fn name(&self) -> &'static str {
        "common"
    }

    fn register(&self, registry: &mut ParserRegistry) {
        registry.register_shared_file_parser(json::JsonParser);
        registry.register_shared_file_parser(xml::XmlParser);
        registry.register_shared_file_parser(yaml::YamlParser);
        registry.register_shared_file_parser(toml::TomlParser);
        registry.register_shared_file_parser(sql::SqlParser);
        registry.register_shared_file_parser(markdown::MarkdownParser);
    }
}
