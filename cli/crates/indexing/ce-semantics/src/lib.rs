//! Pure UAST-only Layer 2/3/4 semantics engine (`docs/architecture/parser-architecture.md`).
//!
//! Enforces the **Zero-Tree-Sitter Wall** at compile time:
//! - Depends ONLY on `ce-uast`, `ce-ontology`, `ce-parser-sdk` (no `tree-sitter` feature),
//!   `rustc-hash`, `serde`, and `serde_json`.
//! - Zero dependency on `tree-sitter`, any grammar crate, or any `parsers/*` crate.
//! - Owns `LanguageSemantics`, `PlatformSemantics`, `SemanticsRegistry`, `parse_file_via_uast`,
//!   `UniversalUastExtractor`, `project_resolver`, `ExtensionRegistry`, `ParsedFile`, `ids`, `sql`,
//!   and per-platform semantic bundles (`dotnet`, ...).

pub mod abap;
pub mod apple;
pub mod ast_common;
pub mod beam;
pub mod canonical;
pub mod cobol;
pub mod coldfusion;
pub mod cpp;
pub mod dart;
pub mod dotnet;
pub mod go;
pub mod haskell;
pub mod ids;
pub mod infra;
pub mod ir;
pub mod js;
pub mod jvm;
pub mod known_extensions;
pub mod lexicon;
pub mod lua;
pub mod ocaml;
pub mod param_catalog;
pub mod perl;
pub mod php;
pub mod polyglot;
pub mod project_resolver;
pub mod python;
pub mod ruby;
pub mod rust;
pub mod semantics;
pub(crate) mod semantics_decorators;
pub mod semantics_structural;
pub mod sql;
pub mod typed_bridge;
pub mod uast_extractor;
pub mod uri;
pub mod zig;

use std::sync::Arc;

use ce_ontology::{CallLiteralRole, NodeKind};
use ce_parser_sdk::{FileParser, ParseContext, ParseResult, ParserId};
use ce_uast::enricher::ScopeAnalysisProfile;
use ce_uast::{NodeId, UastArena};
use rustc_hash::FxHashMap;

pub use ast_common::{
    apply_uast_scope_metrics, bounded_initializer_text, classify_call_literal_role,
    classify_call_literal_role_generic, classify_raw_variable, emit_call_argument_node,
    emit_call_literal_node, emit_external_service_call, emit_parameter_node, emit_scope_node,
    emit_uast_scopes, format_brace_template, format_sprintf_template, format_sprintf_template_full,
    is_docs_or_example_dir, is_generic_test_dir, is_sample_or_example_dir, is_test_file_path,
    normalize_http_route,
    promote_file_calls_to_module_init,
};
pub use ir::{
    CallSliceSignal, ExtractedEdge, ExtractedNode, FnParamSignal, ParameterNature, ParsedFile,
    UnresolvedRef,
};
pub use known_extensions::{KnownUnparsedExtensions, UnparsedExtensionCategory};
pub use param_catalog::LanguageSemanticProfile;
pub use project_resolver::{
    ManifestInput, ResolvedDependency, ResolvedProject, ResolvedWorkspace, find_deepest_owner,
    resolve_projects_from_uast,
};
pub use semantics::{
    ApiCapabilityRule, BaseTypeRule, BaseTypeSite, BaseTypeTarget, CallArg, CallSite,
    DataStoreRule, DeclarativeExtension, DecoratorAction, DecoratorRule, DecoratorSite,
    EntitySetRule, ExtensionRegistry, FileSemantics, HttpRouteRule, MemberTypeSite, MessagingRule,
    MethodConventionRule, MethodSite, OutboundHttpRule, SemanticContext, SqlSinkRule,
};
pub use sql::{
    SqlDdlRelations, SqlTableOp, classify_sql_query_name, extract_sql_called_procedures,
    extract_sql_ddl_relations, extract_sql_table_ops, extract_sql_table_ops_nested,
    format_sql_query_name, infer_sql_dialect, looks_like_sql, starts_with_sql_lead,
};
pub use uast_extractor::{UastExtractOutput, extract_from_uast};

/// Semantic file context passed into [`extract_from_uast`] and [`LanguageSemantics::apply_uast_semantics`].
#[derive(Debug, Clone, Copy)]
pub struct SemanticFileContext<'a> {
    pub file_path: &'a str,
    pub source: &'a str,
    pub project_id: Option<&'a str>,
    pub project_name: Option<&'a str>,
    pub is_test_project: bool,
    pub project_packages: &'a [String],
    pub is_test_file: bool,
}

impl<'a> SemanticFileContext<'a> {
    #[inline]
    pub const fn new(file_path: &'a str, source: &'a str) -> Self {
        Self {
            file_path,
            source,
            project_id: None,
            project_name: None,
            is_test_project: false,
            project_packages: &[],
            is_test_file: false,
        }
    }

    #[inline]
    pub fn file_id(&self) -> String {
        ids::file_id(self.file_path)
    }

    #[inline]
    pub fn file_name(&self) -> &'a str {
        self.file_path
            .rsplit(['/', '\\'])
            .next()
            .unwrap_or(self.file_path)
    }
}

/// Pure UAST-only semantics contract (`ce-semantics` — zero `tree-sitter`).
pub trait LanguageSemantics: Send + Sync {
    fn parser_id(&self) -> ParserId;

    fn scope_profile(&self) -> ScopeAnalysisProfile<'static> {
        ScopeAnalysisProfile::default()
    }

    fn semantic_profile(&self) -> &'static LanguageSemanticProfile {
        &LanguageSemanticProfile::EMPTY
    }

    fn extension_registry(&self) -> Option<&'static ExtensionRegistry> {
        None
    }

    fn emit_enum_as_type(&self) -> bool {
        true
    }

    /// Returns `true` when this language's Layer 4 semantics inspects [`UastArena`]
    /// (via `apply_uast_semantics`, `extract_file_directive`, or UAST payload enrichment)
    /// so Layer 3->4 incremental/cache paths preserve or re-parse `(UastArena, NodeId)`.
    fn requires_live_uast(&self) -> bool {
        false
    }

    fn classify_call_literal_role(
        &self,
        callee: &str,
        value: &str,
        is_numeric: bool,
    ) -> CallLiteralRole {
        classify_call_literal_role_generic(callee, value, is_numeric)
    }

    /// Strictly bounded UAST-only hook (default no-op).
    fn apply_uast_semantics<'a>(
        &self,
        _arena: &UastArena,
        _root: NodeId,
        _ctx: &SemanticFileContext<'a>,
        _out: &mut UastExtractOutput<'a>,
    ) {
    }
}

/// Default empty semantics fallback for formats without custom semantics (e.g. generic JSON/XML).
#[derive(Debug, Clone, Copy)]
pub struct DefaultLanguageSemantics(pub ParserId);

impl LanguageSemantics for DefaultLanguageSemantics {
    #[inline]
    fn parser_id(&self) -> ParserId {
        self.0
    }
}

/// Bundle implemented once per platform module (`ce-semantics/src/<platform>.rs`).
pub trait PlatformSemantics {
    fn name(&self) -> &'static str;
    fn register(&self, registry: &mut SemanticsRegistry);
}

/// Registry mapping [`ParserId`] -> [`LanguageSemantics`] (plus platform config hooks).
#[derive(Default)]
pub struct SemanticsRegistry {
    by_id: FxHashMap<ParserId, Arc<dyn LanguageSemantics>>,
}

impl SemanticsRegistry {
    #[inline]
    pub fn new() -> Self {
        Self::default()
    }

    pub fn register_platform<P: PlatformSemantics>(&mut self, bundle: &P) -> &mut Self {
        bundle.register(self);
        self
    }

    pub fn register<S: LanguageSemantics + 'static>(&mut self, sem: S) -> &mut Self {
        self.by_id.insert(sem.parser_id(), Arc::new(sem));
        self
    }

    #[inline]
    pub fn get(&self, id: ParserId) -> Option<&Arc<dyn LanguageSemantics>> {
        self.by_id.get(&id)
    }

    #[inline]
    pub fn get_or_default(&self, id: ParserId) -> Arc<dyn LanguageSemantics> {
        self.by_id
            .get(&id)
            .cloned()
            .unwrap_or_else(|| Arc::new(DefaultLanguageSemantics(id)))
    }

    #[inline]
    pub fn entries(&self) -> impl Iterator<Item = (ParserId, &Arc<dyn LanguageSemantics>)> {
        self.by_id.iter().map(|(&id, sem)| (id, sem))
    }
}

/// Builds the canonical Layer 1 `File` node for `ctx` (zero `tree-sitter`).
pub fn extract_file_node_from_ctx(ctx: &SemanticFileContext<'_>, lang: &str) -> ExtractedNode {
    let lines = ctx.source.lines().count().max(1) as u32;
    ExtractedNode::new(ctx.file_id(), NodeKind::File, ctx.file_name())
        .with_path(ctx.file_path)
        .with_file_path(ctx.file_path)
        .with_language(lang)
        .with_line_range(1, lines)
        .with_prop("loc", lines)
        .with_prop("size_bytes", ctx.source.len() as u64)
}

/// Single canonical orchestrated pipeline (§3.4C of `docs/architecture/parser-architecture.md`).
///
/// 1. Frontend: `source -> (UastArena, NodeId)` (raw parser dies here; zero ontology access).
/// 2. Universal Layer 3 extraction: `UastArena -> ParsedFile + FileSemantics`.
/// 3. Strictly bounded language-specific UAST-only semantic hook.
/// 4. Layer 4 declarative framework & library extensions.
pub fn parse_file_via_uast(
    parser: &dyn FileParser,
    semantics: &dyn LanguageSemantics,
    ctx: &ParseContext<'_>,
    sem_file_ctx: &SemanticFileContext<'_>,
) -> ParseResult<ParsedFile> {
    let (arena, root) = parser.parse_to_uast(ctx)?;

    let mut out = extract_from_uast(&arena, root, sem_file_ctx, semantics);
    semantics.apply_uast_semantics(&arena, root, sem_file_ctx, &mut out);

    if let Some(registry) = semantics.extension_registry() {
        let sem_ctx = SemanticContext {
            file_path: ctx.file_path,
            project_name: ctx.project_name.unwrap_or("default"),
            imports: &out.imports,
            project_packages: sem_file_ctx.project_packages,
            produced_packages: &[],
            is_test: out.is_test,
        };
        registry.apply(&out.semantics, &sem_ctx, &mut out.parsed);
    }

    typed_bridge::enrich_endpoint_payload_types(&arena, root, sem_file_ctx.source, &mut out.parsed);

    Ok(out.parsed)
}

#[cfg(test)]
mod uri_tests;
