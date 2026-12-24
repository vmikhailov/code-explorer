//! Pure UAST Python platform parser crate (`docs/architecture/parser-architecture.md`).
//!
//! Enforces the **Single-Output Law** at compile time:
//! - Depends ONLY on `ce-uast`, `ce-parser-sdk`, `ce-parser-common`, and private raw grammar crates.
//! - Zero dependency on `ce-ontology`, `ce-semantics`, `ce-indexing`, or any other platform crate.
//! - Zero disk I/O (`std::fs`) anywhere inside `src/`.

pub mod files;
pub mod projects;

use ce_parser_sdk::{ParserId, ParserRegistry, PlatformPlugin};

/// Canonical list of all file parser IDs owned by the Python platform crate.
pub const FILE_PARSER_IDS: &[ParserId] = &[files::python::ID, files::jinja::ID, files::cython::ID];

/// Python platform plugin registering the `python` file parser (`.py`, `.pyi`) and manifest
/// parser (`pyproject.toml`, `requirements*.txt`, `setup.py`, `setup.cfg`, `Pipfile`).
#[derive(Debug, Default, Clone, Copy)]
pub struct PythonPlatform;

impl PlatformPlugin for PythonPlatform {
    fn name(&self) -> &'static str {
        "python"
    }

    fn register(&self, registry: &mut ParserRegistry) {
        registry.register_file_parser(files::python::PythonParser);
        registry.register_file_parser(files::jinja::JinjaParser);
        registry.register_file_parser(files::cython::CythonParser);
        registry.register_project_parser(projects::pyproject::PyprojectParser);
        registry.register_project_parser(projects::conda::CondaProjectParser);
    }
}
