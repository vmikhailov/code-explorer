//! Pure UAST JavaScript / TypeScript / SFC platform parser crate
//! (`docs/architecture/parser-architecture.md`).
//!
//! Enforces the **Single-Output Law** at compile time:
//! - Depends ONLY on `ce-uast`, `ce-parser-sdk`, `ce-parser-common`, and private raw grammar crates.
//! - Zero dependency on `ce-ontology`, `ce-semantics`, `ce-indexing`, or any other platform crate.
//! - Zero disk I/O (`std::fs`) anywhere inside `src/`.

pub mod files;
pub mod projects;

use ce_parser_sdk::{ParserId, ParserRegistry, PlatformPlugin};

/// Canonical list of all file parser IDs owned by the JS/TS platform crate.
pub const FILE_PARSER_IDS: &[ParserId] = &[
    files::typescript::ID,
    files::sfc::ID,
    files::templates::ID,
];

/// JS/TS platform plugin registering `typescript` (`.ts`/`.tsx`/`.mts`/`.cts`/`.js`/`.jsx`/`.mjs`/`.cjs`),
/// `sfc` (`.vue`/`.svelte`/`.astro`), and manifest parsers (`package.json`, `pnpm-workspace.yaml`,
/// `tsconfig.json`, `wrangler.toml`/`wrangler.jsonc`).
#[derive(Debug, Default, Clone, Copy)]
pub struct JsPlatform;

impl PlatformPlugin for JsPlatform {
    fn name(&self) -> &'static str {
        "js"
    }

    fn register(&self, registry: &mut ParserRegistry) {
        registry.register_file_parser(files::typescript::TypeScriptParser);
        registry.register_file_parser(files::sfc::SfcParser);
        registry.register_file_parser(files::templates::JsTemplateParser);

        registry.register_project_parser(projects::package_json::PackageJsonParser);
        registry.register_project_parser(projects::nx_project::NxProjectParser);
        registry.register_project_parser(projects::tsconfig::TsconfigParser);
        registry.register_project_parser(projects::wrangler::WranglerParser);
        registry.register_project_parser(projects::deno::DenoProjectParser);
        registry.register_project_parser(projects::rush::RushProjectParser);
    }
}
