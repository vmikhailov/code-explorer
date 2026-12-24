//! Cross-platform shared UAST file parsers (`docs/architecture/parser-architecture.md`).
//!
//! Exports strongly-typed [`ce_parser_sdk::ParserId`] constants (`json::ID`, `xml::ID`,
//! `yaml::ID`, `toml::ID`, `sql::ID`, `markdown::ID`, `proto::ID`, `graphql::ID`,
//! `thrift::ID`, `prisma::ID`, `shell::ID`, `make::ID`) reused across all platform crates
//! without duplication. Zero dependency on `ce-ontology` or `ce-semantics`.

pub mod avro;
pub mod bpmn;
pub mod cypher;
pub mod dotenv;
pub mod gherkin;
pub mod graphql;
pub mod html_template;
pub mod http_file;
pub mod hx;
pub mod json;
pub mod jupyter;
pub mod kql;
pub mod make;
pub mod markdown;
pub mod prisma;
pub mod properties;
pub mod proto;
pub mod shell;
pub mod sql;
pub mod tcl;
pub mod thrift;
pub mod toml;
pub mod vala;
pub mod vm;
pub mod wsdl;
pub mod xml;
pub mod yaml;

use ce_parser_sdk::{ExtractionContext, ParserId, ParserRegistry, PlatformPlugin};

/// Universal application/service configuration filename conventions shared across ecosystems
/// (Spring/Quarkus/Micronaut `application*.yml`, .NET `appsettings*.json`, `config.*`,
/// `settings.*`, `.env*`, gateway/ORM configs, etc.).
pub fn is_universal_app_config_filename(file_name: &str) -> bool {
    let low = file_name.to_ascii_lowercase();
    if low == ".env"
        || low.starts_with(".env.")
        || low.ends_with(".env")
        || low.ends_with(".env.example")
        || low.ends_with(".env.sample")
    {
        return true;
    }
    let stem = low.rsplit_once('.').map(|(s, _)| s).unwrap_or(low.as_str());
    matches!(
        stem,
        "application"
            | "bootstrap"
            | "appsettings"
            | "config"
            | "configuration"
            | "settings"
            | "database"
            | "databases"
            | "datasources"
            | "connections"
            | "ormconfig"
            | "wrangler"
            | "serverless"
            | "ocelot"
            | "yarp"
            | "web"
            | "app"
    ) || stem.starts_with("application-")
        || stem.starts_with("application.")
        || stem.starts_with("bootstrap-")
        || stem.starts_with("bootstrap.")
        || stem.starts_with("appsettings.")
        || stem.starts_with("appsettings_")
        || stem.starts_with("config.")
        || stem.starts_with("config-")
        || stem.starts_with("settings.")
        || stem.starts_with("settings-")
        || stem.starts_with("ocelot.")
        || stem.starts_with("yarp.")
        || stem.starts_with("serverless.")
        || stem.starts_with("wrangler.")
        || stem.starts_with("dapr.")
        || stem.ends_with(".config")
        || stem.ends_with(".settings")
}

#[inline]
pub(crate) fn is_app_config_file(ctx: &ExtractionContext<'_>) -> bool {
    ctx.is_project_config || is_universal_app_config_filename(ctx.file_name)
}

/// Canonical list of all shared file parser IDs owned by `ce-parser-common`.
pub const FILE_PARSER_IDS: &[ParserId] = &[
    dotenv::ID,
    properties::ID,
    json::ID,
    xml::ID,
    yaml::ID,
    toml::ID,
    sql::ID,
    cypher::ID,
    kql::ID,
    markdown::ID,
    proto::ID,
    graphql::ID,
    thrift::ID,
    avro::ID,
    wsdl::ID,
    prisma::ID,
    gherkin::ID,
    http_file::ID,
    jupyter::ID,
    shell::ID,
    make::ID,
    tcl::ID,
    vm::ID,
    bpmn::ID,
    hx::ID,
    vala::ID,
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
        registry.register_shared_file_parser(properties::PropertiesParser);
        registry.register_shared_file_parser(json::JsonParser);
        registry.register_shared_file_parser(xml::XmlParser);
        registry.register_shared_file_parser(yaml::YamlParser);
        registry.register_shared_file_parser(toml::TomlParser);
        registry.register_shared_file_parser(sql::SqlParser);
        registry.register_shared_file_parser(cypher::CypherParser);
        registry.register_shared_file_parser(kql::KqlParser);
        registry.register_shared_file_parser(markdown::MarkdownParser);
        registry.register_shared_file_parser(proto::ProtoParser);
        registry.register_shared_file_parser(graphql::GraphqlParser);
        registry.register_shared_file_parser(thrift::ThriftParser);
        registry.register_shared_file_parser(avro::AvroParser);
        registry.register_shared_file_parser(wsdl::WsdlParser);
        registry.register_shared_file_parser(prisma::PrismaParser);
        registry.register_shared_file_parser(gherkin::GherkinParser);
        registry.register_shared_file_parser(http_file::HttpFileParser);
        registry.register_shared_file_parser(jupyter::JupyterParser);
        registry.register_shared_file_parser(shell::ShellParser);
        registry.register_shared_file_parser(make::MakeParser);
        registry.register_shared_file_parser(tcl::TclParser);
        registry.register_shared_file_parser(vm::VelocityParser);
        registry.register_shared_file_parser(bpmn::BpmnParser);
        registry.register_shared_file_parser(hx::HaxeParser);
        registry.register_shared_file_parser(vala::ValaParser);
    }
}
