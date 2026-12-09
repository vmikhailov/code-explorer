//! Pure UAST Apple (`swift`, `objc`) platform parser crate (`docs/architecture/parser-architecture.md`).
//!
//! Enforces the **Single-Output Law** at compile time:
//! - Depends ONLY on `ce-uast`, `ce-parser-sdk`, `ce-parser-common`, and private raw grammar crates.
//! - Zero dependency on `ce-ontology`, `ce-semantics`, `ce-indexing`, or any other platform crate.
//! - Zero disk I/O (`std::fs`) anywhere inside `src/`.

pub mod files;
pub mod projects;

use ce_parser_sdk::{ParserId, ParserRegistry, PlatformPlugin};

/// Canonical list of all file parser IDs owned by the Apple platform crate.
pub const FILE_PARSER_IDS: &[ParserId] = &[files::swift::ID, files::objc::ID];

/// Apple platform plugin registering file parsers (`swift`, `objc`) and the SwiftPM /
/// CocoaPods / Xcode manifest parser (`apple.swiftpm`).
#[derive(Debug, Default, Clone, Copy)]
pub struct ApplePlatform;

impl PlatformPlugin for ApplePlatform {
    fn name(&self) -> &'static str {
        "apple"
    }

    fn register(&self, registry: &mut ParserRegistry) {
        registry.register_file_parser(files::swift::SwiftParser);
        registry.register_file_parser(files::objc::ObjcParser);

        registry.register_project_parser(projects::swift_pm::SwiftPmParser);
    }
}
