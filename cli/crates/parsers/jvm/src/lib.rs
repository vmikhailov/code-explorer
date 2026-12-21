//! Pure UAST JVM platform parser crate (`docs/architecture/parser-architecture.md`).
//!
//! Enforces the **Single-Output Law** at compile time:
//! - Depends ONLY on `ce-uast`, `ce-parser-sdk`, `ce-parser-common`, and private raw grammar crates.
//! - Zero dependency on `ce-ontology`, `ce-semantics`, `ce-indexing`, or any other platform crate.
//! - Zero disk I/O (`std::fs`) anywhere inside `src/`.

pub mod files;
pub mod projects;

use ce_parser_sdk::{ParserId, ParserRegistry, PlatformPlugin};

/// Canonical list of all file parser IDs owned by the JVM platform crate.
pub const FILE_PARSER_IDS: &[ParserId] = &[
    files::java::ID,
    files::kotlin::ID,
    files::groovy::ID,
    files::scala::ID,
    files::clojure::ID,
    files::jvm_views::ID,
    files::android::ID,
    files::aidl::ID,
    files::spring_spi::ID,
];

/// JVM platform plugin registering all JVM file parsers (`java`, `kotlin`, `groovy`, `scala`,
/// `clojure`, `jvm_views`, `android`) and manifest parsers (`maven`, `gradle`, `sbt`, `clojure`).
#[derive(Debug, Default, Clone, Copy)]
pub struct JvmPlatform;

impl PlatformPlugin for JvmPlatform {
    fn name(&self) -> &'static str {
        "jvm"
    }

    fn register(&self, registry: &mut ParserRegistry) {
        registry.register_file_parser(files::java::JavaParser);
        registry.register_file_parser(files::kotlin::KotlinParser);
        registry.register_file_parser(files::groovy::GroovyParser);
        registry.register_file_parser(files::scala::ScalaParser);
        registry.register_file_parser(files::clojure::ClojureParser);
        registry.register_file_parser(files::jvm_views::JvmViewsParser);
        registry.register_file_parser(files::android::AndroidParser);
        registry.register_file_parser(files::aidl::AidlParser);
        registry.register_file_parser(files::spring_spi::SpringSpiParser);

        registry.register_project_parser(projects::maven::MavenProjectParser);
        registry.register_project_parser(projects::gradle::GradleProjectParser);
        registry.register_project_parser(projects::sbt::SbtProjectParser);
        registry.register_project_parser(projects::clojure_proj::ClojureProjectParser);
    }
}
