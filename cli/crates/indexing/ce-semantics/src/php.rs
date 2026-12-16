//! PHP platform semantics bundle (`ce-semantics/src/php/` — zero `tree-sitter`).

pub mod hooks;
pub mod libraries;
pub mod profiles;

use ce_ontology::CallLiteralRole;
use ce_parser_sdk::ParserId;
use ce_uast::{NodeId, UastArena};

use crate::{
    ExtensionRegistry, LanguageSemanticProfile, LanguageSemantics, PlatformSemantics,
    SemanticFileContext, SemanticsRegistry, UastExtractOutput, classify_call_literal_role_generic,
};

pub use libraries::php_extension_registry;

/// Registers PHP language semantics (`php`) into [`SemanticsRegistry`].
#[derive(Debug, Default, Clone, Copy)]
pub struct PhpSemantics;

impl PlatformSemantics for PhpSemantics {
    fn name(&self) -> &'static str {
        "php"
    }

    fn register(&self, registry: &mut SemanticsRegistry) {
        registry.register(PhpLangSemantics);
    }
}

#[derive(Debug, Default, Clone, Copy)]
pub struct PhpLangSemantics;

impl LanguageSemantics for PhpLangSemantics {
    fn parser_id(&self) -> ParserId {
        ParserId("php")
    }

    fn semantic_profile(&self) -> &'static LanguageSemanticProfile {
        &profiles::PHP_SEMANTIC_PROFILE
    }

    fn extension_registry(&self) -> Option<&'static ExtensionRegistry> {
        Some(libraries::php_extension_registry())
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
        hooks::apply_php_uast_semantics(arena, root, ctx, out);
    }
}
