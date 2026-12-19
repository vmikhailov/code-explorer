//! Shared real-parser -> `ce-semantics` test harness for `semantics_e2e_*` suites.
//!
//! Exercises ALL THREE production entry points of `ce-semantics` over real `UastArena`s:
//! 1. `parse_file_via_uast` (full L3 + UAST hook + declarative `ExtensionRegistry`).
//! 2. `apply_uast_hook_typed` + `apply_extension_registry_typed` (live `ce-indexing` typed bridge).
//! 3. `apply_config_uast_typed` (config/infra UAST extractors).

#![allow(dead_code)]

use std::sync::OnceLock;

use ce_ontology::{NodeKind, RelationshipKind};
use ce_parser_abap::AbapPlatform;
use ce_parser_apple::ApplePlatform;
use ce_parser_beam::BeamPlatform;
use ce_parser_cobol::CobolPlatform;
use ce_parser_coldfusion::ColdfusionPlatform;
use ce_parser_common::CommonPlatform;
use ce_parser_cpp::CppPlatform;
use ce_parser_dart::DartPlatform;
use ce_parser_dotnet::DotnetPlatform;
use ce_parser_enterprise::EnterprisePlatform;
use ce_parser_go::GoPlatform;
use ce_parser_haskell::HaskellPlatform;
use ce_parser_hdl::HdlPlatform;
use ce_parser_infra::InfraPlatform;
use ce_parser_js::JsPlatform;
use ce_parser_jvm::JvmPlatform;
use ce_parser_lua::LuaPlatform;
use ce_parser_ocaml::OcamlPlatform;
use ce_parser_perl::PerlPlatform;
use ce_parser_php::PhpPlatform;
use ce_parser_python::PythonPlatform;
use ce_parser_ruby::RubyPlatform;
use ce_parser_rust::RustPlatform;
use ce_parser_scientific::ScientificPlatform;
use ce_parser_sdk::{ParseContext as SdkParseContext, ParserRegistry as SdkParserRegistry};
use ce_parser_web3::Web3Platform;
use ce_parser_zig::ZigPlatform;
use ce_semantics::abap::AbapSemantics;
use ce_semantics::apple::AppleSemantics;
use ce_semantics::beam::BeamSemantics;
use ce_semantics::cobol::CobolSemantics;
use ce_semantics::coldfusion::ColdfusionSemantics;
use ce_semantics::cpp::CppSemantics;
use ce_semantics::dart::DartSemantics;
use ce_semantics::dotnet::DotnetSemantics;
use ce_semantics::go::GoSemantics;
use ce_semantics::haskell::HaskellSemantics;
use ce_semantics::infra::InfraSemantics;
use ce_semantics::js::JsSemantics;
use ce_semantics::jvm::JvmSemantics;
use ce_semantics::lua::LuaSemantics;
use ce_semantics::ocaml::OcamlSemantics;
use ce_semantics::perl::PerlSemantics;
use ce_semantics::php::PhpSemantics;
use ce_semantics::polyglot::{
    EnterpriseSemantics, HdlSemantics, ScientificSemantics, TemplateSemantics, Web3Semantics,
};
use ce_semantics::python::PythonSemantics;
use ce_semantics::ruby::RubySemantics;
use ce_semantics::rust::RustSemantics;
use ce_semantics::typed_bridge::{
    TypedLayer4Delta, apply_config_uast_typed, apply_extension_registry_typed,
    apply_uast_hook_typed, enrich_delta_endpoint_payload_types,
};
use ce_semantics::zig::ZigSemantics;
use ce_semantics::{
    ParsedFile, SemanticContext, SemanticFileContext, SemanticsRegistry, extract_from_uast,
    parse_file_via_uast,
};

struct Registries {
    sdk: SdkParserRegistry,
    sem: SemanticsRegistry,
}

fn registries() -> &'static Registries {
    static INSTANCE: OnceLock<Registries> = OnceLock::new();
    INSTANCE.get_or_init(|| {
        let mut sdk = SdkParserRegistry::new();
        sdk.register_platform(&CommonPlatform);
        sdk.register_platform(&InfraPlatform);
        sdk.register_platform(&DotnetPlatform);
        sdk.register_platform(&JvmPlatform);
        sdk.register_platform(&JsPlatform);
        sdk.register_platform(&PythonPlatform);
        sdk.register_platform(&GoPlatform);
        sdk.register_platform(&RustPlatform);
        sdk.register_platform(&ZigPlatform);
        sdk.register_platform(&CppPlatform);
        sdk.register_platform(&ApplePlatform);
        sdk.register_platform(&BeamPlatform);
        sdk.register_platform(&PhpPlatform);
        sdk.register_platform(&RubyPlatform);
        sdk.register_platform(&DartPlatform);
        sdk.register_platform(&LuaPlatform);
        sdk.register_platform(&PerlPlatform);
        sdk.register_platform(&HaskellPlatform);
        sdk.register_platform(&OcamlPlatform);
        sdk.register_platform(&AbapPlatform);
        sdk.register_platform(&CobolPlatform);
        sdk.register_platform(&ColdfusionPlatform);
        sdk.register_platform(&ScientificPlatform);
        sdk.register_platform(&EnterprisePlatform);
        sdk.register_platform(&Web3Platform);
        sdk.register_platform(&HdlPlatform);

        let mut sem = SemanticsRegistry::new();
        sem.register_platform(&InfraSemantics);
        sem.register_platform(&DotnetSemantics);
        sem.register_platform(&JvmSemantics);
        sem.register_platform(&JsSemantics);
        sem.register_platform(&PythonSemantics);
        sem.register_platform(&GoSemantics);
        sem.register_platform(&RustSemantics);
        sem.register_platform(&ZigSemantics);
        sem.register_platform(&CppSemantics);
        sem.register_platform(&AppleSemantics);
        sem.register_platform(&BeamSemantics);
        sem.register_platform(&PhpSemantics);
        sem.register_platform(&RubySemantics);
        sem.register_platform(&DartSemantics);
        sem.register_platform(&LuaSemantics);
        sem.register_platform(&PerlSemantics);
        sem.register_platform(&HaskellSemantics);
        sem.register_platform(&OcamlSemantics);
        sem.register_platform(&AbapSemantics);
        sem.register_platform(&CobolSemantics);
        sem.register_platform(&ColdfusionSemantics);
        sem.register_platform(&ScientificSemantics);
        sem.register_platform(&EnterpriseSemantics);
        sem.register_platform(&Web3Semantics);
        sem.register_platform(&HdlSemantics);
        sem.register_platform(&TemplateSemantics);

        Registries { sdk, sem }
    })
}

/// Exposes the full 26-platform SDK parser registry for manifest/inventory E2E assertions.
pub fn sdk_registry() -> &'static SdkParserRegistry {
    &registries().sdk
}

/// Parses `source` through the real `FileParser` + full `parse_file_via_uast`.
pub fn parse_full(path: &str, source: &str) -> ParsedFile {
    parse_full_with_opts(path, source, "demo", &[])
}

pub fn parse_full_with_opts(
    path: &str,
    source: &str,
    project: &str,
    packages: &[&str],
) -> ParsedFile {
    let regs = registries();
    let parser = regs
        .sdk
        .get_for_path(path)
        .unwrap_or_else(|| panic!("no parser registered for {path}"));
    let sem = regs.sem.get_or_default(parser.id());
    let pkg_owned: Vec<String> = packages.iter().map(|s| (*s).to_owned()).collect();
    let ctx = SdkParseContext::new(path, source)
        .with_project_name(project)
        .with_registry(&regs.sdk);
    let mut sem_ctx = SemanticFileContext::new(path, source);
    sem_ctx.project_name = Some(project);
    sem_ctx.project_packages = &pkg_owned;
    sem_ctx.is_test_file = parser.is_test_file(path);
    parse_file_via_uast(parser.as_ref(), sem.as_ref(), &ctx, &sem_ctx)
        .unwrap_or_else(|e| panic!("parse_file_via_uast failed for {path}: {e}"))
}

/// Parses `source` through the real `FileParser` and runs the EXACT typed-bridge Layer 4 path
/// (`apply_uast_hook_typed` + `apply_extension_registry_typed`) used by `ce-indexing`.
pub fn parse_typed_l4(path: &str, source: &str) -> TypedLayer4Delta {
    parse_typed_l4_with_opts(path, source, "demo", &[])
}

pub fn parse_typed_l4_with_opts(
    path: &str,
    source: &str,
    project: &str,
    packages: &[&str],
) -> TypedLayer4Delta {
    let regs = registries();
    let parser = regs
        .sdk
        .get_for_path(path)
        .unwrap_or_else(|| panic!("no parser registered for {path}"));
    let sem = regs.sem.get_or_default(parser.id());
    let pkg_owned: Vec<String> = packages.iter().map(|s| (*s).to_owned()).collect();
    let ctx = SdkParseContext::new(path, source)
        .with_project_name(project)
        .with_registry(&regs.sdk);
    let (arena, root) = parser
        .parse_to_uast(&ctx)
        .unwrap_or_else(|e| panic!("parse_to_uast failed for {path}: {e}"));
    let mut sem_ctx = SemanticFileContext::new(path, source);
    sem_ctx.project_name = Some(project);
    sem_ctx.project_packages = &pkg_owned;
    sem_ctx.is_test_file = parser.is_test_file(path);

    let extracted = extract_from_uast(&arena, root, &sem_ctx, sem.as_ref());
    let imports = extracted.imports;
    let is_test = extracted.is_test;
    let file_sem = extracted.semantics;

    let mut delta = TypedLayer4Delta::default();
    if let Some(ext_reg) = sem.extension_registry() {
        let ext_ctx = SemanticContext {
            file_path: path,
            project_name: project,
            imports: &imports,
            project_packages: &pkg_owned,
            produced_packages: &[],
            is_test,
        };
        delta.extend(apply_extension_registry_typed(
            ext_reg,
            &file_sem,
            &ext_ctx,
            parser.id().as_str(),
        ));
    }
    delta.extend(apply_uast_hook_typed(
        sem.as_ref(),
        &arena,
        root,
        &sem_ctx,
        file_sem,
        imports,
    ));
    enrich_delta_endpoint_payload_types(&arena, root, source, &mut delta);
    delta
}

/// Parses a config/infra file through the real parser and runs `apply_config_uast_typed`.
pub fn parse_config_typed(path: &str, source: &str) -> TypedLayer4Delta {
    let regs = registries();
    let parser = regs
        .sdk
        .get_for_path(path)
        .unwrap_or_else(|| panic!("no parser registered for config {path}"));
    let ctx = SdkParseContext::new(path, source).with_registry(&regs.sdk);
    let (arena, root) = parser
        .parse_to_uast(&ctx)
        .unwrap_or_else(|e| panic!("parse_to_uast failed for config {path}: {e}"));
    apply_config_uast_typed(&arena, root, source, path, parser.id().as_str())
}

pub fn has_node(pf: &ParsedFile, kind: NodeKind, needle: &str) -> bool {
    pf.nodes
        .iter()
        .any(|n| n.kind == kind && n.name.contains(needle))
}

pub fn has_typed_node(delta: &TypedLayer4Delta, kind: NodeKind, needle: &str) -> bool {
    delta
        .nodes
        .iter()
        .any(|n| n.kind() == kind && n.name.contains(needle))
}

pub fn has_typed_edge(delta: &TypedLayer4Delta, kind: RelationshipKind) -> bool {
    delta.edges.iter().any(|e| e.kind == kind)
}
