//! Go platform semantics bundle (`ce-semantics/src/go/` — zero `tree-sitter`).

pub mod hooks;
pub mod libraries;
pub mod profiles;

use ce_parser_sdk::ParserId;
use ce_uast::{NodeId, UastArena};

use crate::{
    ExtensionRegistry, LanguageSemanticProfile, LanguageSemantics, PlatformSemantics,
    SemanticFileContext, SemanticsRegistry, UastExtractOutput,
};

pub use libraries::go_extension_registry;

/// Registers Go language semantics (`go`) into [`SemanticsRegistry`].
#[derive(Debug, Default, Clone, Copy)]
pub struct GoSemantics;

impl PlatformSemantics for GoSemantics {
    fn name(&self) -> &'static str {
        "go"
    }

    fn register(&self, registry: &mut SemanticsRegistry) {
        registry.register(GoLangSemantics);
    }
}

#[derive(Debug, Default, Clone, Copy)]
pub struct GoLangSemantics;

impl LanguageSemantics for GoLangSemantics {
    fn parser_id(&self) -> ParserId {
        ParserId("go")
    }

    fn semantic_profile(&self) -> &'static LanguageSemanticProfile {
        &profiles::GO_SEMANTIC_PROFILE
    }

    fn extension_registry(&self) -> Option<&'static ExtensionRegistry> {
        Some(libraries::go_extension_registry())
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
        hooks::apply_go_uast_semantics(arena, root, ctx, out);
    }
}
