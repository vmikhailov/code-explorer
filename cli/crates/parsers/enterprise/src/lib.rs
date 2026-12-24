//! Pure UAST Enterprise platform parser crate: **Salesforce Apex** and **Delphi / Object Pascal**
//! (`docs/architecture/parser-architecture.md`).
//!
//! Enforces the **Single-Output Law**: zero `ce-ontology`, zero `ce-semantics`, zero `std::fs`.

pub mod files;
pub mod projects;

use ce_parser_sdk::{ParserId, ParserRegistry, PlatformPlugin};

/// Canonical list of all file parser IDs owned by `ce-parser-enterprise`.
pub const FILE_PARSER_IDS: &[ParserId] = &[files::apex::ID, files::delphi::ID, files::dfm::ID];

/// Enterprise platform plugin registering `apex` (`.cls`, `.trigger`), `delphi`
/// (`.pas`, `.dpr`, `.dpk`, `.pp`, `.lpr`), and manifest parsers (`sfdx-project.json`, `*.dproj`).
#[derive(Debug, Default, Clone, Copy)]
pub struct EnterprisePlatform;

impl PlatformPlugin for EnterprisePlatform {
    fn name(&self) -> &'static str {
        "enterprise"
    }

    fn register(&self, registry: &mut ParserRegistry) {
        registry.register_file_parser(files::apex::ApexParser);
        registry.register_file_parser(files::delphi::DelphiParser);
        registry.register_file_parser(files::dfm::DfmParser);

        registry.register_project_parser(projects::sfdx::SfdxProjectParser);
        registry.register_project_parser(projects::dproj::DelphiProjectParser);
    }
}
