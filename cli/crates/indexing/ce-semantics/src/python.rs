//! Python platform semantics bundle (`ce-semantics/src/python/` — zero `tree-sitter`).

pub mod hooks;
pub mod libraries;
pub mod profiles;

use ce_ontology::CallLiteralRole;
use ce_parser_sdk::ParserId;
use ce_uast::enricher::ScopeAnalysisProfile;
use ce_uast::{NodeId, UastArena};

use crate::{
    ExtensionRegistry, LanguageSemanticProfile, LanguageSemantics, PlatformSemantics,
    SemanticFileContext, SemanticsRegistry, UastExtractOutput,
    ast_common::classify_call_literal_role_with_profile,
};

pub use libraries::python_extension_registry;

/// Registers Python language semantics (`python`) into [`SemanticsRegistry`].
#[derive(Debug, Default, Clone, Copy)]
pub struct PythonSemantics;

impl PlatformSemantics for PythonSemantics {
    fn name(&self) -> &'static str {
        "python"
    }

    fn register(&self, registry: &mut SemanticsRegistry) {
        registry.register(PythonLanguageSemantics);
        registry.register(JupyterLanguageSemantics);
    }
}

#[derive(Debug, Default, Clone, Copy)]
pub struct PythonLanguageSemantics;

impl LanguageSemantics for PythonLanguageSemantics {
    fn parser_id(&self) -> ParserId {
        ParserId("python")
    }

    fn scope_profile(&self) -> ScopeAnalysisProfile<'static> {
        profiles::PYTHON_SCOPE_PROFILE
    }

    fn semantic_profile(&self) -> &'static LanguageSemanticProfile {
        &profiles::PYTHON_SEMANTIC_PROFILE
    }

    fn extension_registry(&self) -> Option<&'static ExtensionRegistry> {
        Some(libraries::python_extension_registry())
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
        classify_call_literal_role_with_profile(callee, value, is_numeric, self.semantic_profile())
    }

    fn apply_uast_semantics<'a>(
        &self,
        arena: &UastArena,
        root: NodeId,
        ctx: &SemanticFileContext<'a>,
        out: &mut UastExtractOutput<'a>,
    ) {
        hooks::apply_python_uast_semantics(arena, root, ctx, out);
    }
}

/// Reuses full Python L4 semantics for Jupyter Notebook (`.ipynb`) files whose embedded code
/// cells are spliced into the notebook's `UastArena`.
#[derive(Debug, Default, Clone, Copy)]
pub struct JupyterLanguageSemantics;

impl LanguageSemantics for JupyterLanguageSemantics {
    fn parser_id(&self) -> ParserId {
        ParserId("jupyter")
    }

    fn scope_profile(&self) -> ScopeAnalysisProfile<'static> {
        profiles::PYTHON_SCOPE_PROFILE
    }

    fn semantic_profile(&self) -> &'static LanguageSemanticProfile {
        &profiles::PYTHON_SEMANTIC_PROFILE
    }

    fn extension_registry(&self) -> Option<&'static ExtensionRegistry> {
        Some(libraries::python_extension_registry())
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
        classify_call_literal_role_with_profile(callee, value, is_numeric, self.semantic_profile())
    }

    fn apply_uast_semantics<'a>(
        &self,
        arena: &UastArena,
        root: NodeId,
        ctx: &SemanticFileContext<'a>,
        out: &mut UastExtractOutput<'a>,
    ) {
        hooks::apply_python_uast_semantics(arena, root, ctx, out);
    }
}
