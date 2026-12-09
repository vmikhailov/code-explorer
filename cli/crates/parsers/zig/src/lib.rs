//! Pure UAST Zig platform parser crate (`docs/architecture/parser-architecture.md`).
//!
//! Enforces the **Single-Output Law** at compile time:
//! - Depends ONLY on `ce-uast`, `ce-parser-sdk`, `ce-parser-common`, and `arborium-zig`.
//! - Zero dependency on `ce-ontology`, `ce-semantics`, `ce-indexing`, or any other platform crate.
//! - Zero disk I/O (`std::fs`) anywhere inside `src/`.

pub mod files;
pub mod projects;

use ce_parser_sdk::{ParserId, ParserRegistry, PlatformPlugin};

/// Canonical list of all file parser IDs owned by the Zig platform crate.
pub const FILE_PARSER_IDS: &[ParserId] = &[files::zig::ID];

/// Zig platform plugin registering the Zig file parser (`zig`) and manifest parser (`zig.build`).
#[derive(Debug, Default, Clone, Copy)]
pub struct ZigPlatform;

impl PlatformPlugin for ZigPlatform {
    fn name(&self) -> &'static str {
        "zig"
    }

    fn register(&self, registry: &mut ParserRegistry) {
        registry.register_file_parser(files::zig::ZigParser);
        registry.register_project_parser(projects::zig_build::ZigBuildParser);
    }
}
