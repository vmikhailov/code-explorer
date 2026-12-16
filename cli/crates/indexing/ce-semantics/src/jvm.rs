//! JVM platform semantics bundle (`ce-semantics/src/jvm/` — zero `tree-sitter`).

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

pub use libraries::{java_extension_registry, kotlin_extension_registry};

/// Registers all JVM language semantics (`java`, `kotlin`, `groovy`, `scala`, `clojure`,
/// `jvm_views`, `android`) into [`SemanticsRegistry`].
#[derive(Debug, Default, Clone, Copy)]
pub struct JvmSemantics;

impl PlatformSemantics for JvmSemantics {
    fn name(&self) -> &'static str {
        "jvm"
    }

    fn register(&self, registry: &mut SemanticsRegistry) {
        registry.register(JavaSemantics);
        registry.register(KotlinSemantics);
        registry.register(GroovySemantics);
        registry.register(ScalaSemantics);
        registry.register(ClojureSemantics);
        registry.register(JvmViewsSemantics);
        registry.register(AndroidSemantics);
        registry.register(SpringSpiSemantics);
    }
}

#[derive(Debug, Default, Clone, Copy)]
pub struct JavaSemantics;

impl LanguageSemantics for JavaSemantics {
    fn parser_id(&self) -> ParserId {
        ParserId("java")
    }

    fn scope_profile(&self) -> ScopeAnalysisProfile<'static> {
        profiles::JAVA_SCOPE_PROFILE
    }

    fn semantic_profile(&self) -> &'static LanguageSemanticProfile {
        &profiles::JAVA_SEMANTIC_PROFILE
    }

    fn extension_registry(&self) -> Option<&'static ExtensionRegistry> {
        Some(libraries::java_extension_registry())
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
        hooks::apply_java_uast_semantics(arena, root, ctx, out);
    }
}

#[derive(Debug, Default, Clone, Copy)]
pub struct KotlinSemantics;

impl LanguageSemantics for KotlinSemantics {
    fn parser_id(&self) -> ParserId {
        ParserId("kotlin")
    }

    fn scope_profile(&self) -> ScopeAnalysisProfile<'static> {
        profiles::KOTLIN_SCOPE_PROFILE
    }

    fn semantic_profile(&self) -> &'static LanguageSemanticProfile {
        &profiles::KOTLIN_SEMANTIC_PROFILE
    }

    fn extension_registry(&self) -> Option<&'static ExtensionRegistry> {
        Some(libraries::kotlin_extension_registry())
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
        hooks::apply_kotlin_uast_semantics(arena, root, ctx, out);
    }
}

#[derive(Debug, Default, Clone, Copy)]
pub struct GroovySemantics;

impl LanguageSemantics for GroovySemantics {
    fn parser_id(&self) -> ParserId {
        ParserId("groovy")
    }

    fn semantic_profile(&self) -> &'static LanguageSemanticProfile {
        &profiles::JVM_TIER2_PROFILE
    }

    fn extension_registry(&self) -> Option<&'static ExtensionRegistry> {
        Some(libraries::java_extension_registry())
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
        hooks::apply_groovy_uast_semantics(arena, root, ctx, out);
    }
}

#[derive(Debug, Default, Clone, Copy)]
pub struct ScalaSemantics;

impl LanguageSemantics for ScalaSemantics {
    fn parser_id(&self) -> ParserId {
        ParserId("scala")
    }

    fn semantic_profile(&self) -> &'static LanguageSemanticProfile {
        &profiles::JVM_TIER2_PROFILE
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
        hooks::apply_scala_uast_semantics(arena, root, ctx, out);
    }
}

#[derive(Debug, Default, Clone, Copy)]
pub struct ClojureSemantics;

impl LanguageSemantics for ClojureSemantics {
    fn parser_id(&self) -> ParserId {
        ParserId("clojure")
    }

    fn semantic_profile(&self) -> &'static LanguageSemanticProfile {
        &profiles::JVM_TIER2_PROFILE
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
        hooks::apply_clojure_uast_semantics(arena, root, ctx, out);
    }
}

#[derive(Debug, Default, Clone, Copy)]
pub struct JvmViewsSemantics;

impl LanguageSemantics for JvmViewsSemantics {
    fn parser_id(&self) -> ParserId {
        ParserId("jvm_views")
    }

    fn semantic_profile(&self) -> &'static LanguageSemanticProfile {
        &profiles::JVM_TIER2_PROFILE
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
        hooks::apply_jvm_views_uast_semantics(arena, root, ctx, out);
    }
}

#[derive(Debug, Default, Clone, Copy)]
pub struct AndroidSemantics;

impl LanguageSemantics for AndroidSemantics {
    fn parser_id(&self) -> ParserId {
        ParserId("android")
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
        hooks::apply_android_uast_semantics(arena, root, ctx, out);
    }
}

#[derive(Debug, Default, Clone, Copy)]
pub struct SpringSpiSemantics;

impl LanguageSemantics for SpringSpiSemantics {
    fn parser_id(&self) -> ParserId {
        ParserId("spring_spi")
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
        hooks::apply_spring_spi_uast_semantics(arena, root, ctx, out);
    }
}
