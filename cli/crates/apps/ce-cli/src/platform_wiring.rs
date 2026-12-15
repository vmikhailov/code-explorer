//! Composition-root wiring for all 26 pure-UAST platform crates (`parsers/*`).

use std::sync::Arc;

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
use ce_parser_sdk::ParserRegistry as SdkParserRegistry;
use ce_parser_web3::Web3Platform;
use ce_parser_zig::ZigPlatform;

/// Builds the canonical pure-UAST [`SdkParserRegistry`] containing all 26 `PlatformPlugin`s.
pub fn build_sdk_registry() -> Arc<SdkParserRegistry> {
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
    Arc::new(sdk)
}
