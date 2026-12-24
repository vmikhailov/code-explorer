//! Pure UAST C/C++/CMake platform parser crate (`docs/architecture/parser-architecture.md`).
//!
//! Enforces the **Single-Output Law** at compile time:
//! - Depends ONLY on `ce-uast`, `ce-parser-sdk`, `ce-parser-common`, and private raw grammar crates.
//! - Zero dependency on `ce-ontology`, `ce-semantics`, `ce-indexing`, or any other platform crate.
//! - Zero disk I/O (`std::fs`) anywhere inside `src/`.

pub mod files;
pub mod projects;

use ce_parser_sdk::{ParserId, ParserRegistry, PlatformPlugin};

/// Canonical list of all file parser IDs owned by the C/C++ platform crate.
pub const FILE_PARSER_IDS: &[ParserId] = &[
    files::c::ID,
    files::cpp::ID,
    files::cmake::ID,
    files::asm::ID,
    files::cuda::ID,
    files::dlang::ID,
];

/// C/C++ platform plugin registering file parsers (`c`, `cpp`, `cmake`) and the
/// CMake manifest parser (`cpp.cmake`).
#[derive(Debug, Default, Clone, Copy)]
pub struct CppPlatform;

impl PlatformPlugin for CppPlatform {
    fn name(&self) -> &'static str {
        "cpp"
    }

    fn register(&self, registry: &mut ParserRegistry) {
        registry.register_file_parser(files::c::CParser);
        registry.register_file_parser(files::cpp::CppParser);
        registry.register_file_parser(files::cmake::CmakeParser);
        registry.register_file_parser(files::asm::AsmParser);
        registry.register_file_parser(files::cuda::CudaParser);
        registry.register_file_parser(files::dlang::DlangParser);

        registry.register_project_parser(projects::cmake::CmakeProjectParser);
        registry.register_project_parser(projects::vcxproj::VcxprojProjectParser);
        registry.register_project_parser(projects::meson::MesonProjectParser);
        registry.register_project_parser(projects::vcpkg::VcpkgProjectParser);
        registry.register_project_parser(projects::conan::ConanProjectParser);
    }
}
