//! Pure UAST `.NET` platform parser crate (`docs/architecture/parser-architecture.md`).
//!
//! Enforces the **Single-Output Law** at compile time:
//! - Depends ONLY on `ce-uast`, `ce-parser-sdk`, `ce-parser-common`, and private raw grammar crates.
//! - Zero dependency on `ce-ontology`, `ce-semantics`, `ce-indexing`, or any other platform crate.
//! - Zero disk I/O (`std::fs`) anywhere inside `src/`.

pub mod files;
pub mod projects;

use ce_parser_sdk::{ParserId, ParserRegistry, PlatformPlugin};

/// Canonical list of all file parser IDs owned by the `.NET` platform crate.
pub const FILE_PARSER_IDS: &[ParserId] = &[
    files::csharp::ID,
    files::fsharp::ID,
    files::vb::ID,
    files::razor::ID,
    files::xaml::ID,
    files::bicep::ID,
    files::t4::ID,
];

/// `.NET` platform plugin registering all `.NET` file parsers (`csharp`, `fsharp`, `vb`,
/// `razor`, `xaml`, `bicep`) and manifest parsers (`csproj`, `sln`).
#[derive(Debug, Default, Clone, Copy)]
pub struct DotnetPlatform;

impl PlatformPlugin for DotnetPlatform {
    fn name(&self) -> &'static str {
        "dotnet"
    }

    fn register(&self, registry: &mut ParserRegistry) {
        registry.register_file_parser(files::csharp::CSharpParser);
        registry.register_file_parser(files::fsharp::FSharpParser);
        registry.register_file_parser(files::vb::VbNetParser);
        registry.register_file_parser(files::razor::RazorParser);
        registry.register_file_parser(files::xaml::XamlParser);
        registry.register_file_parser(files::bicep::BicepParser);
        registry.register_file_parser(files::t4::T4Parser);

        registry.register_project_parser(projects::csproj::CsprojParser);
        registry.register_project_parser(projects::sln::SlnParser);
    }
}
