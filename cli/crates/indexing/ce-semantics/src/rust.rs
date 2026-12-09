//! Rust platform semantics bundle (`ce-semantics/src/rust/` — zero `tree-sitter`).

pub mod hooks;
pub mod libraries;
pub mod profiles;

use ce_parser_sdk::ParserId;
use ce_uast::{NodeId, UastArena};

use crate::{
    ExtensionRegistry, LanguageSemanticProfile, LanguageSemantics, PlatformSemantics,
    SemanticFileContext, SemanticsRegistry, UastExtractOutput,
};

pub use libraries::rust_extension_registry;

/// Registers Rust language semantics (`rust`) into [`SemanticsRegistry`].
#[derive(Debug, Default, Clone, Copy)]
pub struct RustSemantics;

impl PlatformSemantics for RustSemantics {
    fn name(&self) -> &'static str {
        "rust"
    }

    fn register(&self, registry: &mut SemanticsRegistry) {
        registry.register(RustLangSemantics);
    }
}

#[derive(Debug, Default, Clone, Copy)]
pub struct RustLangSemantics;

impl LanguageSemantics for RustLangSemantics {
    fn parser_id(&self) -> ParserId {
        ParserId("rust")
    }

    fn semantic_profile(&self) -> &'static LanguageSemanticProfile {
        &profiles::RUST_SEMANTIC_PROFILE
    }

    fn extension_registry(&self) -> Option<&'static ExtensionRegistry> {
        Some(libraries::rust_extension_registry())
    }

    fn apply_uast_semantics<'a>(
        &self,
        arena: &UastArena,
        root: NodeId,
        ctx: &SemanticFileContext<'a>,
        out: &mut UastExtractOutput<'a>,
    ) {
        hooks::apply_rust_uast_semantics(arena, root, ctx, out);
    }
}
