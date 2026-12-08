//! Composition-root wiring for migrated UAST-only platform crates (`parsers/*` + `ce-semantics`).
//!
//! Connects pure UAST `FileParser`s (`ce-parser-common`, `ce-parser-dotnet`, ...) with their
//! `ce-semantics` bundles and registers them into the scanner's [`ParserRegistry`] via
//! [`ce_parsers_shared::UastFileParserAdapter`].

use std::sync::Arc;

use ce_parser_common::CommonPlatform;
use ce_parser_dotnet::DotnetPlatform;
use ce_parser_sdk::ParserRegistry as SdkParserRegistry;
use ce_parsers_shared::ParserRegistry;
use ce_semantics::SemanticsRegistry;
use ce_semantics::dotnet::DotnetSemantics;

/// Builds the canonical UAST-only syntax + semantics registries for all migrated platforms.
pub fn build_uast_registries() -> (Arc<SdkParserRegistry>, SemanticsRegistry) {
    let mut sdk = SdkParserRegistry::new();
    sdk.register_platform(&CommonPlatform);
    sdk.register_platform(&DotnetPlatform);

    let mut semantics = SemanticsRegistry::new();
    semantics.register_platform(&DotnetSemantics);

    (Arc::new(sdk), semantics)
}

/// Registers all migrated UAST-only platform parsers (currently `.NET`: C#, F#, VB.NET,
/// Razor, XAML, Bicep) into the legacy [`ParserRegistry`].
pub fn register_migrated_platforms(registry: &mut ParserRegistry) {
    let (sdk, semantics) = build_uast_registries();
    registry.register_uast_parsers(&sdk, &semantics, ce_parser_dotnet::FILE_PARSER_IDS);
}
