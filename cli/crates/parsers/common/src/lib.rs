//! Cross-platform shared UAST file parsers (`docs/architecture/parser-architecture.md`).
//!
//! Exports strongly-typed [`ce_parser_sdk::ParserId`] constants (`json::ID`, `xml::ID`,
//! `yaml::ID`, `toml::ID`, `sql::ID`, `markdown::ID`, `proto::ID`, `graphql::ID`,
//! `thrift::ID`, `prisma::ID`, `shell::ID`, `make::ID`) reused across all platform crates
//! without duplication. Zero dependency on `ce-ontology` or `ce-semantics`.

pub mod dotenv;
pub mod graphql;
pub mod json;
pub mod make;
pub mod markdown;
pub mod prisma;
pub mod proto;
pub mod shell;
pub mod sql;
pub mod thrift;
pub mod toml;
pub mod xml;
pub mod yaml;

use ce_parser_sdk::{ParserId, ParserRegistry, PlatformPlugin};

/// Canonical list of all shared file parser IDs owned by `ce-parser-common`.
pub const FILE_PARSER_IDS: &[ParserId] = &[
    dotenv::ID,
    json::ID,
    xml::ID,
    yaml::ID,
    toml::ID,
    sql::ID,
    markdown::ID,
    proto::ID,
    graphql::ID,
    thrift::ID,
    prisma::ID,
    shell::ID,
    make::ID,
];

/// Shared common-formats plugin registering Tier-2 cross-platform parsers.
#[derive(Debug, Default, Clone, Copy)]
pub struct CommonPlatform;

impl PlatformPlugin for CommonPlatform {
    fn name(&self) -> &'static str {
        "common"
    }

    fn register(&self, registry: &mut ParserRegistry) {
        registry.register_shared_file_parser(dotenv::DotEnvParser);
        registry.register_shared_file_parser(json::JsonParser);
        registry.register_shared_file_parser(xml::XmlParser);
        registry.register_shared_file_parser(yaml::YamlParser);
        registry.register_shared_file_parser(toml::TomlParser);
        registry.register_shared_file_parser(sql::SqlParser);
        registry.register_shared_file_parser(markdown::MarkdownParser);
        registry.register_shared_file_parser(proto::ProtoParser);
        registry.register_shared_file_parser(graphql::GraphqlParser);
        registry.register_shared_file_parser(thrift::ThriftParser);
        registry.register_shared_file_parser(prisma::PrismaParser);
        registry.register_shared_file_parser(shell::ShellParser);
        registry.register_shared_file_parser(make::MakeParser);
    }
}
