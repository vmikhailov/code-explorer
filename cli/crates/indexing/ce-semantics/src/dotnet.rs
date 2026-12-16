//! `.NET` platform semantics bundle (`ce-semantics/src/dotnet/` — zero `tree-sitter`).

pub mod configs;
pub mod enhancements;
pub mod hooks;
pub mod libraries;
pub mod profiles;

use ce_ontology::CallLiteralRole;
use ce_parser_sdk::ParserId;
use ce_uast::enricher::ScopeAnalysisProfile;
use ce_uast::{NodeId, UastArena};

use crate::{
    ExtensionRegistry, LanguageSemanticProfile, LanguageSemantics, PlatformSemantics,
    SemanticFileContext, SemanticsRegistry, UastExtractOutput, classify_call_literal_role_generic,
};

pub use libraries::csharp_extension_registry;

/// Registers all `.NET` language semantics (`csharp`, `razor`, `xaml`, `fsharp`, `vbnet`, `bicep`)
/// into [`SemanticsRegistry`].
#[derive(Debug, Default, Clone, Copy)]
pub struct DotnetSemantics;

impl PlatformSemantics for DotnetSemantics {
    fn name(&self) -> &'static str {
        "dotnet"
    }

    fn register(&self, registry: &mut SemanticsRegistry) {
        registry.register(CSharpSemantics);
        registry.register(RazorSemantics);
        registry.register(XamlSemantics);
        registry.register(FSharpSemantics);
        registry.register(VbNetSemantics);
        registry.register(BicepSemantics);
        registry.register(T4Semantics);
    }
}

#[derive(Debug, Default, Clone, Copy)]
pub struct CSharpSemantics;

impl LanguageSemantics for CSharpSemantics {
    fn parser_id(&self) -> ParserId {
        ParserId("csharp")
    }

    fn scope_profile(&self) -> ScopeAnalysisProfile<'static> {
        profiles::CSHARP_SCOPE_PROFILE
    }

    fn semantic_profile(&self) -> &'static LanguageSemanticProfile {
        &profiles::CSHARP_SEMANTIC_PROFILE
    }

    fn extension_registry(&self) -> Option<&'static ExtensionRegistry> {
        Some(libraries::csharp_extension_registry())
    }

    fn emit_enum_as_type(&self) -> bool {
        false
    }

    fn requires_live_uast(&self) -> bool {
        true
    }

    fn classify_call_literal_role(
        &self,
        callee: &str,
        value: &str,
        is_numeric: bool,
    ) -> CallLiteralRole {
        classify_call_literal_role_generic(callee, value, is_numeric)
    }

    fn apply_uast_semantics<'a>(
        &self,
        arena: &UastArena,
        root: NodeId,
        ctx: &SemanticFileContext<'a>,
        out: &mut UastExtractOutput<'a>,
    ) {
        hooks::apply_csharp_uast_semantics(arena, root, ctx, out);
    }
}

#[derive(Debug, Default, Clone, Copy)]
pub struct RazorSemantics;

impl LanguageSemantics for RazorSemantics {
    fn parser_id(&self) -> ParserId {
        ParserId("razor")
    }

    fn semantic_profile(&self) -> &'static LanguageSemanticProfile {
        &profiles::DOTNET_TIER2_PROFILE
    }

    fn extension_registry(&self) -> Option<&'static ExtensionRegistry> {
        Some(libraries::csharp_extension_registry())
    }

    fn requires_live_uast(&self) -> bool {
        true
    }

    fn apply_uast_semantics<'a>(
        &self,
        arena: &UastArena,
        root: NodeId,
        ctx: &SemanticFileContext<'a>,
        out: &mut UastExtractOutput<'a>,
    ) {
        hooks::apply_razor_uast_semantics(arena, root, ctx, out);
    }
}

#[derive(Debug, Default, Clone, Copy)]
pub struct XamlSemantics;

impl LanguageSemantics for XamlSemantics {
    fn parser_id(&self) -> ParserId {
        ParserId("xaml")
    }

    fn semantic_profile(&self) -> &'static LanguageSemanticProfile {
        &profiles::DOTNET_TIER2_PROFILE
    }

    fn requires_live_uast(&self) -> bool {
        true
    }

    fn apply_uast_semantics<'a>(
        &self,
        arena: &UastArena,
        root: NodeId,
        ctx: &SemanticFileContext<'a>,
        out: &mut UastExtractOutput<'a>,
    ) {
        hooks::apply_xaml_uast_semantics(arena, root, ctx, out);
    }
}

#[derive(Debug, Default, Clone, Copy)]
pub struct FSharpSemantics;

impl LanguageSemantics for FSharpSemantics {
    fn parser_id(&self) -> ParserId {
        ParserId("fsharp")
    }

    fn semantic_profile(&self) -> &'static LanguageSemanticProfile {
        &profiles::DOTNET_TIER2_PROFILE
    }

    fn extension_registry(&self) -> Option<&'static ExtensionRegistry> {
        Some(libraries::csharp_extension_registry())
    }

    fn requires_live_uast(&self) -> bool {
        true
    }

    fn apply_uast_semantics<'a>(
        &self,
        arena: &UastArena,
        root: NodeId,
        ctx: &SemanticFileContext<'a>,
        out: &mut UastExtractOutput<'a>,
    ) {
        hooks::apply_fsharp_uast_semantics(arena, root, ctx, out);
    }
}

#[derive(Debug, Default, Clone, Copy)]
pub struct VbNetSemantics;

impl LanguageSemantics for VbNetSemantics {
    fn parser_id(&self) -> ParserId {
        ParserId("vbnet")
    }

    fn semantic_profile(&self) -> &'static LanguageSemanticProfile {
        &profiles::DOTNET_TIER2_PROFILE
    }

    fn extension_registry(&self) -> Option<&'static ExtensionRegistry> {
        Some(libraries::csharp_extension_registry())
    }

    fn requires_live_uast(&self) -> bool {
        true
    }

    fn apply_uast_semantics<'a>(
        &self,
        arena: &UastArena,
        root: NodeId,
        ctx: &SemanticFileContext<'a>,
        out: &mut UastExtractOutput<'a>,
    ) {
        hooks::apply_vbnet_uast_semantics(arena, root, ctx, out);
    }
}

#[derive(Debug, Default, Clone, Copy)]
pub struct BicepSemantics;

impl LanguageSemantics for BicepSemantics {
    fn parser_id(&self) -> ParserId {
        ParserId("bicep")
    }

    fn requires_live_uast(&self) -> bool {
        true
    }

    fn apply_uast_semantics<'a>(
        &self,
        arena: &UastArena,
        root: NodeId,
        ctx: &SemanticFileContext<'a>,
        out: &mut UastExtractOutput<'a>,
    ) {
        hooks::apply_bicep_uast_semantics(arena, root, ctx, out);
    }
}

#[derive(Debug, Default, Clone, Copy)]
pub struct T4Semantics;

impl LanguageSemantics for T4Semantics {
    fn parser_id(&self) -> ParserId {
        ParserId("t4")
    }

    fn semantic_profile(&self) -> &'static LanguageSemanticProfile {
        &profiles::DOTNET_TIER2_PROFILE
    }
}
