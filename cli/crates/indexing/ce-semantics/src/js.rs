//! JavaScript / TypeScript / SFC platform semantics bundle (`ce-semantics/src/js/` — zero `tree-sitter`).

pub mod configs;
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

pub use libraries::ts_extension_registry;

/// Registers all JS/TS/SFC language semantics (`typescript`, `sfc`) into [`SemanticsRegistry`].
#[derive(Debug, Default, Clone, Copy)]
pub struct JsSemantics;

impl PlatformSemantics for JsSemantics {
    fn name(&self) -> &'static str {
        "js"
    }

    fn register(&self, registry: &mut SemanticsRegistry) {
        registry.register(TypeScriptSemantics);
        registry.register(SfcSemantics);
    }
}

#[derive(Debug, Default, Clone, Copy)]
pub struct TypeScriptSemantics;

impl LanguageSemantics for TypeScriptSemantics {
    fn parser_id(&self) -> ParserId {
        ParserId("typescript")
    }

    fn scope_profile(&self) -> ScopeAnalysisProfile<'static> {
        profiles::TS_SCOPE_PROFILE
    }

    fn semantic_profile(&self) -> &'static LanguageSemanticProfile {
        &profiles::TYPESCRIPT_SEMANTIC_PROFILE
    }

    fn extension_registry(&self) -> Option<&'static ExtensionRegistry> {
        Some(libraries::ts_extension_registry())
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
        hooks::apply_ts_uast_semantics(arena, root, ctx, out);
    }
}

#[derive(Debug, Default, Clone, Copy)]
pub struct SfcSemantics;

impl LanguageSemantics for SfcSemantics {
    fn parser_id(&self) -> ParserId {
        ParserId("sfc")
    }

    fn scope_profile(&self) -> ScopeAnalysisProfile<'static> {
        profiles::TS_SCOPE_PROFILE
    }

    fn semantic_profile(&self) -> &'static LanguageSemanticProfile {
        &profiles::TYPESCRIPT_SEMANTIC_PROFILE
    }

    fn extension_registry(&self) -> Option<&'static ExtensionRegistry> {
        Some(libraries::ts_extension_registry())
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
        hooks::apply_sfc_uast_semantics(arena, root, ctx, out);
    }
}
