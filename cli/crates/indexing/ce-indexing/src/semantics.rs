//! Pure UAST-only language semantics contracts and declarative rules (zero `tree-sitter`, zero `std::fs`).
//!
//! Designed to be lifted directly into a standalone `ce-semantics` crate once platform
//! parser crates finish migrating.

use std::sync::Arc;

use ce_ontology::{
    BrokerKind, CacheEngineKind, CallLiteralRole, DataAccessEdgeProps, DatabaseEngineKind,
    EdgeData, EndpointProtocol, EndpointProps, EndpointVerb, EntryPointProps, EvidenceKind,
    ExternalServiceProps, FunctionKind, GraphNode, NodeData, ParameterNature, QueryProps,
    RelationshipKind, ServiceCallEdgeProps, SymbolEvidenceProps, TableProps, TargetRefKind,
    TopicProps,
};
use ce_parser_sdk::ParserId;
use ce_uast::enricher::ScopeAnalysisProfile;
use ce_uast::{NodeId, UastArena};
use rustc_hash::FxHashMap;

use crate::discovery::CustomDetectorSpec;
use crate::graph::scratch::FileDbHints;
use crate::ids::{self, normalize_route, sha256_hex};
use crate::snapshot::{
    CachedFileSemantics, Layer3FilePayload, Layer4Edge, Layer4FilePayload, LocalNodeIdx,
    LocalRouteMount, SnapshotNodeRef,
};

/// Bump whenever declarative Layer 4 semantics behavior changes to invalidate cached L4 payloads.
pub const SEMANTICS_VERSION: &str = "v2.3";

/// Declarative per-language semantic vocabulary consumed by `extract.rs` and Layer 5 passes.
#[derive(Debug, Clone, Copy, Default)]
pub struct LanguageSemanticProfile {
    pub test_annotations: &'static [&'static str],
    pub transaction_methods: &'static [&'static str],
    pub transaction_annotations: &'static [&'static str],
    pub cache_read_methods: &'static [&'static str],
    pub cache_write_methods: &'static [&'static str],
    pub cache_invalidate_methods: &'static [&'static str],
    pub cache_receiver_engines: &'static [(&'static str, CacheEngineKind)],
    pub auth_annotations: &'static [&'static str],
    pub job_annotations: &'static [&'static str],
    pub cqrs_publish_methods: &'static [&'static str],
    pub cqrs_handler_bases: &'static [&'static str],
    pub cqrs_marker_types: &'static [&'static str],
    pub db_context_bases: &'static [&'static str],
    pub entity_set_wrappers: &'static [&'static str],
    pub sql_sink_methods: &'static [&'static str],
    pub http_client_methods: &'static [&'static str],
    pub route_mount_methods: &'static [&'static str],
    pub global_prefix_methods: &'static [&'static str],
    pub builtin_callables: &'static [&'static str],
}

impl LanguageSemanticProfile {
    pub const EMPTY: Self = Self {
        test_annotations: ce_semantics::typed_bridge::default_vocab::TEST_ANNOTATIONS,
        transaction_methods: ce_semantics::typed_bridge::default_vocab::TRANSACTION_METHODS,
        transaction_annotations: ce_semantics::typed_bridge::default_vocab::TRANSACTION_ANNOTATIONS,
        cache_read_methods: ce_semantics::typed_bridge::default_vocab::CACHE_READ_METHODS,
        cache_write_methods: ce_semantics::typed_bridge::default_vocab::CACHE_WRITE_METHODS,
        cache_invalidate_methods: ce_semantics::typed_bridge::default_vocab::CACHE_INVALIDATE_METHODS,
        cache_receiver_engines: ce_semantics::typed_bridge::default_vocab::CACHE_RECEIVER_ENGINES,
        auth_annotations: ce_semantics::typed_bridge::default_vocab::AUTH_ANNOTATIONS,
        job_annotations: ce_semantics::typed_bridge::default_vocab::JOB_ANNOTATIONS,
        cqrs_publish_methods: ce_semantics::typed_bridge::default_vocab::CQRS_PUBLISH_METHODS,
        cqrs_handler_bases: ce_semantics::typed_bridge::default_vocab::CQRS_HANDLER_BASES,
        cqrs_marker_types: ce_semantics::typed_bridge::default_vocab::CQRS_MARKER_TYPES,
        db_context_bases: ce_semantics::typed_bridge::default_vocab::DB_CONTEXT_BASES,
        entity_set_wrappers: ce_semantics::typed_bridge::default_vocab::ENTITY_SET_WRAPPERS,
        sql_sink_methods: ce_semantics::typed_bridge::default_vocab::SQL_SINK_METHODS,
        http_client_methods: ce_semantics::typed_bridge::default_vocab::HTTP_CLIENT_METHODS,
        route_mount_methods: ce_semantics::typed_bridge::default_vocab::ROUTE_MOUNT_METHODS,
        global_prefix_methods: ce_semantics::typed_bridge::default_vocab::GLOBAL_PREFIX_METHODS,
        builtin_callables: &[],
    };

    pub fn is_test_annotation(&self, raw_attr: &str) -> bool {
        if self.test_annotations.is_empty() {
            return false;
        }
        let clean = raw_attr
            .trim()
            .trim_start_matches(['@', '#', '['])
            .trim_end_matches(']');
        let head = clean.split('(').next().unwrap_or(clean).trim();
        let short = head.rsplit(['.', ':']).next().unwrap_or(head);
        let short = short.strip_suffix("Attribute").unwrap_or(short);
        self.test_annotations.iter().any(|&t| {
            t.eq_ignore_ascii_case(short)
                || t.eq_ignore_ascii_case(head)
                || (head.len() > t.len()
                    && head[..t.len()].eq_ignore_ascii_case(t)
                    && head.as_bytes()[t.len()] == b'.')
        })
    }

    pub fn classify_cache_method(&self, method_name: &str) -> Option<RelationshipKind> {
        if self
            .cache_read_methods
            .iter()
            .any(|m| m.eq_ignore_ascii_case(method_name))
        {
            Some(RelationshipKind::ReadsCache)
        } else if self
            .cache_write_methods
            .iter()
            .any(|m| m.eq_ignore_ascii_case(method_name))
        {
            Some(RelationshipKind::WritesCache)
        } else if self
            .cache_invalidate_methods
            .iter()
            .any(|m| m.eq_ignore_ascii_case(method_name))
        {
            Some(RelationshipKind::InvalidatesCache)
        } else {
            None
        }
    }

    pub fn classify_cache_engine_from_receiver(&self, receiver: &str) -> Option<CacheEngineKind> {
        ce_semantics::param_catalog::classify_cache_engine_from_receiver_table(
            self.cache_receiver_engines,
            receiver,
        )
    }
}

/// Read-only context supplied to Layer 4 enrichment and optional UAST-only hooks.
pub struct SemanticFileContext<'a> {
    pub rel_path: &'a str,
    pub file_name: &'a str,
    pub source: Option<&'a str>,
    pub project_key: &'a str,
    pub project_packages: &'a [String],
    pub produced_packages: &'a [String],
    pub is_test: bool,
}

/// Declarative Layer 4 call rule mapping `(receiver/method)` to an emitted semantic resource.
#[derive(Debug, Clone, Copy)]
pub struct CallSemanticRule {
    pub required_packages: &'static [&'static str],
    pub receiver_hints: &'static [&'static str],
    pub method: &'static str,
    pub action: CallSemanticAction,
}

/// Action performed when a [`CallSemanticRule`] matches a [`crate::snapshot::CachedCallSite`].
#[derive(Debug, Clone, Copy)]
pub enum CallSemanticAction {
    ExposeEndpoint { verb: EndpointVerb, protocol: EndpointProtocol, route_arg: usize, framework: &'static str },
    ExternalCall { verb: Option<EndpointVerb>, protocol: EndpointProtocol, target_arg: usize },
    PublishTopic { broker: Option<BrokerKind>, channel_arg: usize },
    SubscribeTopic { broker: Option<BrokerKind>, channel_arg: usize },
    DatabaseEngine { engine: DatabaseEngineKind },
    CacheEngine { engine: CacheEngineKind },
}

/// Declarative decorator/attribute rule mapping an annotation name to an HTTP endpoint.
#[derive(Debug, Clone, Copy)]
pub struct DecoratorEndpointRule {
    pub annotation: &'static str,
    pub verb: EndpointVerb,
    pub protocol: EndpointProtocol,
    pub framework: &'static str,
}

/// Declarative collection of Layer 4 rules for a language/platform.
#[derive(Debug, Default)]
pub struct ExtensionRuleSet {
    pub call_rules: Vec<CallSemanticRule>,
    pub decorator_endpoints: Vec<DecoratorEndpointRule>,
}

/// Pure UAST-only language semantics contract (lives outside `parsers/*`, zero `tree-sitter`).
pub trait LanguageSemantics: Send + Sync {
    fn parser_id(&self) -> ParserId;

    fn scope_profile(&self) -> ScopeAnalysisProfile<'static> {
        ScopeAnalysisProfile::default()
    }

    fn semantic_profile(&self) -> &'static LanguageSemanticProfile {
        &LanguageSemanticProfile::EMPTY
    }

    fn ce_semantic_profile(&self) -> &'static ce_semantics::LanguageSemanticProfile {
        &ce_semantics::LanguageSemanticProfile::EMPTY
    }

    fn extension_rules(&self) -> Option<&ExtensionRuleSet> {
        None
    }

    /// Returns `true` only if `apply_uast_hook` requires a live `&UastArena` on L4-only cache invalidation.
    fn requires_live_uast_for_l4(&self) -> bool {
        false
    }

    fn classify_call_literal_role(
        &self,
        callee: &str,
        value: &str,
        is_numeric: bool,
    ) -> CallLiteralRole {
        ce_semantics::classify_call_literal_role_generic(callee, value, is_numeric)
    }

    fn classify_parameter_nature(&self, name: &str, data_type: Option<&str>) -> Option<ParameterNature> {
        ce_semantics::typed_bridge::classify_param_nature_generic(name, data_type)
    }

    /// Strictly bounded optional UAST-only hook for language-unique constructs
    /// (e.g. top-level statement `EntryPoint`, Razor `@page`, XAML `x:Class`).
    fn apply_uast_hook(
        &self,
        _arena: Option<&UastArena>,
        _root: Option<NodeId>,
        _ctx: &SemanticFileContext<'_>,
        _l3: &Layer3FilePayload,
        _l4: &mut Layer4FilePayload,
    ) {
    }
}

/// Default fallback semantics implementation used for any registered `FileParser` without a
/// dedicated `LanguageSemantics` plugin.
#[derive(Debug)]
pub struct DefaultLanguageSemantics {
    id: ParserId,
}

impl DefaultLanguageSemantics {
    pub const fn new(id: ParserId) -> Self {
        Self { id }
    }
}

impl LanguageSemantics for DefaultLanguageSemantics {
    fn parser_id(&self) -> ParserId {
        self.id
    }
}

fn normalize_lang_key(s: &str) -> String {
    s.chars()
        .filter(|&c| c != '-' && c != '_')
        .map(|c| c.to_ascii_lowercase())
        .collect()
}

/// Registry mapping [`ParserId`] to its pure UAST-only [`LanguageSemantics`].
pub struct SemanticsRegistry {
    by_id: FxHashMap<ParserId, Arc<dyn LanguageSemantics>>,
    by_lang_lower: FxHashMap<String, &'static LanguageSemanticProfile>,
    by_ce_lang_lower: FxHashMap<String, &'static ce_semantics::LanguageSemanticProfile>,
    default_sem: DefaultLanguageSemantics,
}

impl Default for SemanticsRegistry {
    fn default() -> Self {
        Self::new()
    }
}

impl SemanticsRegistry {
    pub fn new() -> Self {
        Self {
            by_id: FxHashMap::default(),
            by_lang_lower: FxHashMap::default(),
            by_ce_lang_lower: FxHashMap::default(),
            default_sem: DefaultLanguageSemantics::new(ParserId("default")),
        }
    }

    /// Builds a [`SemanticsRegistry`] pre-populated with all 21 `ce-semantics` platform bundles.
    pub fn with_all_platforms() -> Self {
        let mut reg = Self::new();
        crate::ce_bridge::register_all_platforms(&mut reg);
        reg
    }

    pub fn register_shared(&mut self, sem: Arc<dyn LanguageSemantics>) -> &mut Self {
        let id = sem.parser_id();
        let profile = sem.semantic_profile();
        let ce_profile = sem.ce_semantic_profile();
        let norm = normalize_lang_key(id.0);
        self.by_lang_lower.insert(norm.clone(), profile);
        self.by_ce_lang_lower.insert(norm, ce_profile);
        self.by_id.insert(id, sem);
        self
    }

    pub fn register<S: LanguageSemantics + 'static>(&mut self, sem: S) -> &mut Self {
        self.register_shared(Arc::new(sem))
    }

    #[inline]
    pub fn get(&self, id: ParserId) -> &dyn LanguageSemantics {
        self.by_id
            .get(&id)
            .map(Arc::as_ref)
            .unwrap_or(&self.default_sem)
    }

    /// Returns the union profile for a `ParserId`, defaulting to [`LanguageSemanticProfile::EMPTY`].
    #[inline]
    pub fn profile_for(&self, id: ParserId) -> &'static LanguageSemanticProfile {
        self.by_id
            .get(&id)
            .map(|s| s.semantic_profile())
            .unwrap_or(&LanguageSemanticProfile::EMPTY)
    }

    /// Looks up a language's [`LanguageSemanticProfile`] by parser/language name (case- and separator-insensitive).
    #[inline]
    pub fn profile_for_language(&self, lang: &str) -> &'static LanguageSemanticProfile {
        if lang.is_empty() {
            return &LanguageSemanticProfile::EMPTY;
        }
        if let Some(&profile) = self.by_lang_lower.get(lang) {
            return profile;
        }
        let normalized = normalize_lang_key(lang);
        self.by_lang_lower
            .get(normalized.as_str())
            .copied()
            .unwrap_or(&LanguageSemanticProfile::EMPTY)
    }

    /// Looks up the shared `ce-semantics` [`ce_semantics::LanguageSemanticProfile`] for a language.
    #[inline]
    pub fn ce_profile_for_language(
        &self,
        lang: &str,
    ) -> &'static ce_semantics::LanguageSemanticProfile {
        if lang.is_empty() {
            return &ce_semantics::LanguageSemanticProfile::EMPTY;
        }
        if let Some(&profile) = self.by_ce_lang_lower.get(lang) {
            return profile;
        }
        let normalized = normalize_lang_key(lang);
        self.by_ce_lang_lower
            .get(normalized.as_str())
            .copied()
            .unwrap_or(&ce_semantics::LanguageSemanticProfile::EMPTY)
    }
}

/// Runs declarative Layer 4 enrichment for a single file strictly over cached `Layer3FilePayload`
/// (and optional live `UastArena` for bounded hooks). Zero `std::fs`.
pub fn enrich_file_layer4(
    semantics: &dyn LanguageSemantics,
    arena: Option<&UastArena>,
    root: Option<NodeId>,
    ctx: &SemanticFileContext<'_>,
    l3: &Layer3FilePayload,
) -> Layer4FilePayload {
    let mut l4 = Layer4FilePayload::default();
    let profile = semantics.semantic_profile();
    let sem = &l3.semantics;
    let non_runtime = is_non_runtime_semantic_file(ctx);

    let mut db_hints = FileDbHints {
        imports: sem.imports.clone(),
        ..Default::default()
    };

    apply_top_level_entrypoint(ctx, l3, sem, &mut l4);
    if !non_runtime {
        apply_decorator_endpoints(ctx, l3, sem, semantics.extension_rules(), &mut l4);
        apply_entity_set_tables(ctx, sem, profile, &mut l4, &mut db_hints);
    }
    semantics.apply_uast_hook(arena, root, ctx, l3, &mut l4);
    if !non_runtime {
        apply_sql_sites(ctx, l3, sem, &mut l4, &mut db_hints);
        apply_call_semantics(ctx, sem, profile, semantics.extension_rules(), &mut l4, &mut db_hints);
        apply_config_kv_semantics(ctx, l3, &mut l4);
    } else {
        strip_non_runtime_l4_nodes(&mut l4);
    }

    if !non_runtime
        && (db_hints.has_entity
            || db_hints.has_sql_literal
            || db_hints.has_sql_call
            || !db_hints.declared_schemas.is_empty()
            || !db_hints.sql_schemas.is_empty())
    {
        l4.db_hints = Some(db_hints);
    }

    l4
}

fn is_non_runtime_semantic_file(ctx: &SemanticFileContext<'_>) -> bool {
    let proj_low = ctx.project_key.to_ascii_lowercase();
    ctx.is_test
        || ce_semantics::lexicon::is_generic_test_dir(ctx.rel_path)
        || ce_semantics::lexicon::is_docs_or_example_dir(ctx.rel_path)
        || ce_semantics::lexicon::is_docs_script_or_config_project(ctx.rel_path, &proj_low)
        || ce_semantics::lexicon::is_build_script_file(ctx.rel_path)
}

fn strip_non_runtime_l4_nodes(l4: &mut Layer4FilePayload) {
    filter_l4_nodes_by(l4, |n| {
        matches!(
            &n.data,
            NodeData::Database(_)
                | NodeData::Table(_)
                | NodeData::ExternalService(_)
                | NodeData::ApiInUse(_)
                | NodeData::Topic(_)
                | NodeData::Cache(_)
                | NodeData::Job(_)
                | NodeData::CloudResource(_)
                | NodeData::Query(_)
                | NodeData::DataSet(_)
                | NodeData::Endpoint(_)
                | NodeData::Ingress(_)
        )
    });
}

fn push_l4_node(l4: &mut Layer4FilePayload, node: GraphNode) -> u32 {
    let idx = l4.nodes.len() as u32;
    l4.nodes.push(node);
    idx
}

fn apply_top_level_entrypoint(
    ctx: &SemanticFileContext<'_>,
    l3: &Layer3FilePayload,
    sem: &CachedFileSemantics,
    l4: &mut Layer4FilePayload,
) {
    if ctx.is_test
        || ce_semantics::lexicon::is_build_script_file(ctx.rel_path)
        || ce_semantics::lexicon::is_generic_test_dir(ctx.rel_path)
        || ce_semantics::lexicon::is_docs_or_example_dir(ctx.rel_path)
    {
        return;
    }
    for (i, node) in l3.nodes.iter().enumerate() {
        if let NodeData::Function(fp) = &node.data
            && !fp.is_test
            && (fp.kind == FunctionKind::Function || fp.is_static)
            && (node.name == "Main" || node.name == "main")
        {
            let ep_id = ids::entrypoint_id(ctx.project_key, "main-method", &node.name);
            let idx = push_l4_node(
                l4,
                GraphNode::new(
                    ep_id,
                    node.name.clone(),
                    NodeData::EntryPoint(EntryPointProps {
                        kind: "main-method".to_owned(),
                        project_name: Some(ctx.project_key.to_owned()),
                        line: fp.start_line,
                        ..Default::default()
                    }),
                )
                .with_path(ctx.rel_path)
                .with_file_path(ctx.rel_path),
            );
            let fn_local = LocalNodeIdx((i + 1) as u32);
            l4.edges.push(Layer4Edge {
                from: SnapshotNodeRef::File,
                to: SnapshotNodeRef::Layer4(idx),
                kind: RelationshipKind::HasEntrypoint,
                data: EdgeData::None,
            });
            l4.edges.push(Layer4Edge {
                from: SnapshotNodeRef::Layer4(idx),
                to: SnapshotNodeRef::Layer3(fn_local),
                kind: RelationshipKind::Triggers,
                data: EdgeData::None,
            });
            l4.edges.push(Layer4Edge {
                from: SnapshotNodeRef::Layer4(idx),
                to: SnapshotNodeRef::Layer3(fn_local),
                kind: RelationshipKind::ImplementedBy,
                data: EdgeData::None,
            });
            return;
        }
    }
    let Some(line) = sem.first_top_level_line else {
        return;
    };
    if !sem.has_top_level_statements {
        return;
    }
    let ep_id = ids::entrypoint_id(ctx.project_key, "top-level", ctx.file_name);
    let idx = push_l4_node(
        l4,
        GraphNode::new(
            ep_id,
            ctx.file_name,
            NodeData::EntryPoint(EntryPointProps {
                kind: "top-level".to_owned(),
                project_name: Some(ctx.project_key.to_owned()),
                line,
                ..Default::default()
            }),
        )
        .with_path(ctx.rel_path)
        .with_file_path(ctx.rel_path),
    );
    l4.edges.push(Layer4Edge {
        from: SnapshotNodeRef::File,
        to: SnapshotNodeRef::Layer4(idx),
        kind: RelationshipKind::HasEntrypoint,
        data: EdgeData::None,
    });
}

fn apply_decorator_endpoints(
    ctx: &SemanticFileContext<'_>,
    l3: &Layer3FilePayload,
    sem: &CachedFileSemantics,
    rules: Option<&ExtensionRuleSet>,
    l4: &mut Layer4FilePayload,
) {
    // Collect class/controller-level route prefixes and method-level `[Route("...")]` overrides.
    let mut type_prefix: FxHashMap<LocalNodeIdx, String> = FxHashMap::default();
    let mut method_route_override: FxHashMap<LocalNodeIdx, String> = FxHashMap::default();
    let mut method_has_http_verb: rustc_hash::FxHashSet<LocalNodeIdx> = rustc_hash::FxHashSet::default();

    let custom_rules = rules.map(|r| r.decorator_endpoints.as_slice()).unwrap_or(&[]);
    for dec in &sem.decorators {
        let short = short_attr_name(&dec.name);
        if dec.is_type_level {
            if ce_semantics::lexicon::is_type_route_prefix_attr(short)
                && let Some(raw) = dec.args.first().and_then(|a| a.string_value.as_deref())
            {
                let resolved = raw.replace(
                    "[controller]",
                    dec.target_name
                        .strip_suffix("Controller")
                        .unwrap_or(&dec.target_name),
                );
                type_prefix.insert(dec.target, resolved);
            }
        } else if short.eq_ignore_ascii_case("Route") {
            if let Some(raw) = dec.args.first().and_then(|a| a.string_value.as_deref()) {
                method_route_override.insert(dec.target, raw.to_owned());
            }
        } else if custom_rules
            .iter()
            .any(|r| r.annotation.eq_ignore_ascii_case(short))
        {
            method_has_http_verb.insert(dec.target);
        }
    }

    for dec in &sem.decorators {
        if dec.is_type_level {
            continue;
        }
        let short = short_attr_name(&dec.name);
        if short.eq_ignore_ascii_case("Route") && method_has_http_verb.contains(&dec.target) {
            continue;
        }
        let matched = custom_rules
            .iter()
            .find(|r| r.annotation.eq_ignore_ascii_case(short));
        let Some(rule) = matched else {
            continue;
        };
        let prefix = type_prefix.get(&dec.owner).map(String::as_str).unwrap_or("");
        let method_route = dec
            .args
            .first()
            .and_then(|a| a.string_value.as_deref())
            .or_else(|| method_route_override.get(&dec.target).map(String::as_str))
            .unwrap_or("");
        if method_route.trim().starts_with('-')
            || ce_semantics::lexicon::is_mime_type_route(method_route)
        {
            continue;
        }
        let norm = normalize_route(prefix, method_route);
        let (request_type, response_type) = extract_handler_payload_types(l3, dec.target);
        let ep_id = ids::endpoint_id(ctx.project_key, rule.verb.as_str(), &norm);
        let idx = push_l4_node(
            l4,
            GraphNode::new(
                ep_id,
                format!("{}:{norm}", rule.verb.as_str()),
                NodeData::Endpoint(EndpointProps {
                    protocol: rule.protocol,
                    http_method: rule.verb,
                    route: norm,
                    framework: Some(rule.framework.to_owned()),
                    project_name: Some(ctx.project_key.to_owned()),
                    is_spec_contract: false,
                    line: dec.line,
                    request_type,
                    response_type,
                    ..Default::default()
                }),
            )
            .with_path(ctx.rel_path)
            .with_file_path(ctx.rel_path),
        );
        let ep_ev = EdgeData::Semantic(
            SymbolEvidenceProps::new(EvidenceKind::Endpoint)
                .with_file(ctx.rel_path)
                .with_line(dec.line)
                .with_operation(rule.verb.as_str()),
        );
        l4.edges.push(Layer4Edge {
            from: SnapshotNodeRef::Layer4(idx),
            to: SnapshotNodeRef::Layer3(dec.target),
            kind: RelationshipKind::Triggers,
            data: ep_ev.clone(),
        });
        l4.edges.push(Layer4Edge {
            from: SnapshotNodeRef::Layer4(idx),
            to: SnapshotNodeRef::Layer3(dec.target),
            kind: RelationshipKind::ExposedBy,
            data: ep_ev,
        });
    }
}

pub(crate) fn is_generic_type_param_name(name: &str) -> bool {
    const T_PREFIX_CONCRETE_TYPES: &[&str] =
        &["Task", "Table", "Topic", "Transaction", "Token", "Tenant"];
    let trimmed = name.trim();
    if trimmed == "T" {
        return true;
    }
    let bytes = trimmed.as_bytes();
    bytes.len() >= 2
        && bytes[0] == b'T'
        && bytes[1].is_ascii_uppercase()
        && bytes.iter().any(|b| b.is_ascii_lowercase())
        && !trimmed.contains('_')
        && trimmed.chars().all(|c| c.is_ascii_alphanumeric())
        && !T_PREFIX_CONCRETE_TYPES.contains(&trimmed)
}

fn simple_type_name(raw: &str) -> Option<String> {
    let base = raw
        .trim()
        .trim_start_matches("->")
        .trim()
        .trim_end_matches('?')
        .trim_end_matches("[]")
        .split(['<', '['])
        .next()
        .unwrap_or("")
        .rsplit(['.', ':'])
        .next()
        .unwrap_or("")
        .trim();
    if base.is_empty() || base.chars().next().is_some_and(|c| c.is_ascii_lowercase()) {
        None
    } else {
        Some(base.to_owned())
    }
}

fn extract_handler_payload_types(
    l3: &Layer3FilePayload,
    fn_local: LocalNodeIdx,
) -> (Option<String>, Option<String>) {
    let response_type = l3
        .nodes
        .get(fn_local.index().saturating_sub(1))
        .and_then(|n| match &n.data {
            NodeData::Function(fp) => fp.return_type.as_deref(),
            _ => None,
        })
        .and_then(simple_type_name);

    let mut preferred_req: Option<String> = None;
    let mut fallback_req: Option<String> = None;
    for edge in &l3.edges {
        if edge.from == fn_local
            && edge.kind == RelationshipKind::HasParameter
            && let Some(pnode) = l3.nodes.get(edge.to.index().saturating_sub(1))
            && let NodeData::Parameter(pp) = &pnode.data
            && let Some(raw_ty) = pp.data_type.as_deref()
            && let Some(clean_ty) = simple_type_name(raw_ty)
        {
            if pp
                .attributes
                .iter()
                .any(|a| a.to_ascii_lowercase().contains("body"))
                && preferred_req.is_none()
            {
                preferred_req = Some(clean_ty);
            } else if fallback_req.is_none() {
                fallback_req = Some(clean_ty);
            }
        }
    }
    (preferred_req.or(fallback_req), response_type)
}

fn apply_entity_set_tables(
    ctx: &SemanticFileContext<'_>,
    sem: &CachedFileSemantics,
    profile: &LanguageSemanticProfile,
    l4: &mut Layer4FilePayload,
    db_hints: &mut FileDbHints,
) {
    for mt in &sem.member_types {
        if let Some((wrapper, inner)) = unwrap_generic_wrapper(&mt.type_raw, profile.entity_set_wrappers) {
            if is_generic_type_param_name(inner) {
                continue;
            }
            let table_name = if mt.member_name.is_empty() {
                inner
            } else {
                mt.member_name.as_str()
            };
            if profile
                .entity_set_wrappers
                .iter()
                .any(|w| w.eq_ignore_ascii_case(table_name))
                || is_generic_type_param_name(table_name)
            {
                continue;
            }
            let tid = ids::table_id(None, table_name);
            let idx = push_l4_node(
                l4,
                GraphNode::new(tid, table_name, NodeData::Table(TableProps::default()))
                    .with_file_path(ctx.rel_path),
            );
            l4.edges.push(Layer4Edge {
                from: SnapshotNodeRef::Layer3(mt.owner),
                to: SnapshotNodeRef::Layer4(idx),
                kind: RelationshipKind::UsesDb,
                data: EdgeData::UsesDb(ce_ontology::UsesDbEdgeProps {
                    via: Some(wrapper.to_owned()),
                    provider: None,
                    ..Default::default()
                }),
            });
            db_hints.has_entity = true;
        }
    }
}

fn apply_sql_sites(
    ctx: &SemanticFileContext<'_>,
    l3: &Layer3FilePayload,
    sem: &CachedFileSemantics,
    l4: &mut Layer4FilePayload,
    db_hints: &mut FileDbHints,
) {
    if ctx.is_test
        || ce_semantics::lexicon::is_build_script_file(ctx.rel_path)
        || ce_semantics::lexicon::is_generic_test_dir(ctx.rel_path)
        || ce_semantics::lexicon::is_docs_or_example_dir(ctx.rel_path)
    {
        return;
    }
    for sql in &sem.sql_sites {
        if sql.enclosing.0 > 0
            && l3
                .nodes
                .get((sql.enclosing.0 - 1) as usize)
                .is_some_and(|n| matches!(&n.data, NodeData::Function(fp) if fp.is_test))
        {
            continue;
        }
        let normalized: String = sql.raw_sql.split_whitespace().collect::<Vec<_>>().join(" ");
        if normalized.is_empty() {
            continue;
        }
        let hash = sha256_hex(normalized.as_bytes());
        let short_hash = &hash[..16];
        let qid = ids::query_id(short_hash);
        let preview = if normalized.len() > 240 {
            format!("{}...", &normalized[..normalized.floor_char_boundary(240)])
        } else {
            normalized.clone()
        };
        let query_name = if sql.operation == "UNKNOWN" {
            "SQL Query".to_owned()
        } else {
            format!("{} Query", sql.operation)
        };
        let q_idx = push_l4_node(
            l4,
            GraphNode::new(
                qid,
                query_name,
                NodeData::Query(QueryProps {
                    operation: sql.operation.clone(),
                    sql_hash: short_hash.to_owned(),
                    raw_sql_preview: Some(preview),
                    line: sql.line,
                }),
            )
            .with_file_path(ctx.rel_path),
        );
        let sql_op = (!sql.operation.is_empty() && sql.operation != "UNKNOWN")
            .then(|| sql.operation.clone());
        let sql_ev_kind = if matches!(sql.operation.as_str(), "CREATE" | "ALTER" | "DROP") {
            EvidenceKind::Migration
        } else {
            EvidenceKind::Query
        };
        let query_access = EdgeData::DataAccess(DataAccessEdgeProps {
            file_path: Some(ctx.rel_path.to_owned()),
            operation: sql_op.clone(),
            line: (sql.line > 0).then_some(sql.line),
            evidence_kind: Some(sql_ev_kind),
            ..Default::default()
        });
        l4.edges.push(Layer4Edge {
            from: SnapshotNodeRef::Layer3(sql.enclosing),
            to: SnapshotNodeRef::Layer4(q_idx),
            kind: RelationshipKind::QueriesDb,
            data: query_access,
        });
        db_hints.has_sql_literal = true;

        for op in ce_semantics::extract_sql_table_ops_nested(&sql.raw_sql) {
            if let Some(ref sc) = op.schema
                && !db_hints.sql_schemas.contains(sc)
            {
                db_hints.sql_schemas.push(sc.clone());
            }
            let tid = ids::table_id(op.schema.as_deref(), &op.table_name);
            let t_idx = push_l4_node(
                l4,
                GraphNode::new(
                    tid,
                    op.table_name,
                    NodeData::Table(TableProps {
                        schema: op.schema,
                        ..Default::default()
                    }),
                )
                .with_file_path(ctx.rel_path),
            );
            let tbl_access = EdgeData::DataAccess(DataAccessEdgeProps {
                file_path: Some(ctx.rel_path.to_owned()),
                operation: sql_op.clone().or_else(|| {
                    match op.rel_kind {
                        RelationshipKind::ReadsFrom => Some("SELECT".to_owned()),
                        RelationshipKind::WritesTo => Some("WRITE".to_owned()),
                        _ => None,
                    }
                }),
                line: (sql.line > 0).then_some(sql.line),
                evidence_kind: Some(sql_ev_kind),
                ..Default::default()
            });
            l4.edges.push(Layer4Edge {
                from: SnapshotNodeRef::Layer3(sql.enclosing),
                to: SnapshotNodeRef::Layer4(t_idx),
                kind: op.rel_kind,
                data: tbl_access.clone(),
            });
            l4.edges.push(Layer4Edge {
                from: SnapshotNodeRef::Layer4(q_idx),
                to: SnapshotNodeRef::Layer4(t_idx),
                kind: op.rel_kind,
                data: tbl_access,
            });
            if matches!(op.rel_kind, RelationshipKind::ReadsFrom | RelationshipKind::WritesTo) {
                l4.edges.push(Layer4Edge {
                    from: SnapshotNodeRef::Layer4(q_idx),
                    to: SnapshotNodeRef::Layer4(t_idx),
                    kind: RelationshipKind::DependsOn,
                    data: EdgeData::None,
                });
            }
        }
        // DDL relations: Foreign-key `Table -[:REFERENCES]-> Table`, View/CTAS `Table -[:READS_FROM]-> Table`,
        // `Table -[:TRIGGERS]-> Procedure`, and stored-procedure table/procedure calls.
        if sql.operation == "CREATE" || sql.operation == "ALTER" {
            let ddl_rels = ce_semantics::extract_sql_ddl_relations(&sql.raw_sql);
            let push_tbl = |l4: &mut Layer4FilePayload, sch: Option<String>, name: String| -> u32 {
                let tid = ids::table_id(sch.as_deref(), &name);
                push_l4_node(
                    l4,
                    GraphNode::new(
                        tid,
                        name,
                        NodeData::Table(TableProps {
                            schema: sch,
                            ..Default::default()
                        }),
                    )
                    .with_file_path(ctx.rel_path),
                )
            };
            let push_proc = |l4: &mut Layer4FilePayload, proc_name: String, is_trig: bool| -> u32 {
                let pid = ids::procedure_id(&proc_name);
                if let Some((pos, existing)) = l4
                    .nodes
                    .iter_mut()
                    .enumerate()
                    .find(|(_, n)| n.id == pid)
                {
                    if is_trig
                        && let NodeData::Procedure(ref mut fp) = existing.data
                        && fp.sub_kind.is_none()
                    {
                        fp.sub_kind = Some("trigger".to_owned());
                    }
                    return pos as u32;
                }
                push_l4_node(
                    l4,
                    GraphNode::new(
                        pid,
                        proc_name.clone(),
                        NodeData::Procedure(ce_ontology::FunctionProps {
                            kind: ce_ontology::FunctionKind::Function,
                            symbol: proc_name,
                            language: Some("sql".to_owned()),
                            start_line: sql.line,
                            end_line: sql.line,
                            loc: 1,
                            sub_kind: is_trig.then(|| "trigger".to_owned()),
                            ..Default::default()
                        }),
                    )
                    .with_file_path(ctx.rel_path),
                )
            };
            let trig_names = &ddl_rels.trigger_names;
            let is_trigger_name =
                |name: &str| trig_names.iter().any(|t| t.eq_ignore_ascii_case(name));
            for ((s_sch, s_tbl), (t_sch, t_tbl)) in ddl_rels.fk_references {
                let s_idx = push_tbl(l4, s_sch, s_tbl);
                let t_idx = push_tbl(l4, t_sch, t_tbl);
                l4.edges.push(Layer4Edge {
                    from: SnapshotNodeRef::Layer4(s_idx),
                    to: SnapshotNodeRef::Layer4(t_idx),
                    kind: RelationshipKind::References,
                    data: EdgeData::None,
                });
            }
            for ((v_sch, v_tbl), (b_sch, b_tbl)) in ddl_rels.view_reads {
                let v_idx = push_tbl(l4, v_sch, v_tbl);
                let b_idx = push_tbl(l4, b_sch, b_tbl);
                l4.edges.push(Layer4Edge {
                    from: SnapshotNodeRef::Layer4(v_idx),
                    to: SnapshotNodeRef::Layer4(b_idx),
                    kind: RelationshipKind::ReadsFrom,
                    data: EdgeData::None,
                });
            }
            for ((t_sch, t_tbl), proc_name) in ddl_rels.table_triggers {
                let t_idx = push_tbl(l4, t_sch, t_tbl);
                let is_trig = is_trigger_name(&proc_name) || true;
                let p_idx = push_proc(l4, proc_name, is_trig);
                l4.edges.push(Layer4Edge {
                    from: SnapshotNodeRef::Layer4(t_idx),
                    to: SnapshotNodeRef::Layer4(p_idx),
                    kind: RelationshipKind::Triggers,
                    data: EdgeData::None,
                });
            }
            for trig_name in trig_names {
                let _ = push_proc(l4, trig_name.clone(), true);
            }
            for (proc_name, t_sch, t_tbl, rel_kind) in ddl_rels.proc_table_ops {
                let is_trig = is_trigger_name(&proc_name);
                let p_idx = push_proc(l4, proc_name, is_trig);
                let t_idx = push_tbl(l4, t_sch, t_tbl);
                l4.edges.push(Layer4Edge {
                    from: SnapshotNodeRef::Layer4(p_idx),
                    to: SnapshotNodeRef::Layer4(t_idx),
                    kind: rel_kind,
                    data: EdgeData::None,
                });
            }
            for (caller_proc, callee_proc) in ddl_rels.proc_calls {
                let t1 = is_trigger_name(&caller_proc);
                let t2 = is_trigger_name(&callee_proc);
                let p1 = push_proc(l4, caller_proc, t1);
                let p2 = push_proc(l4, callee_proc, t2);
                l4.edges.push(Layer4Edge {
                    from: SnapshotNodeRef::Layer4(p1),
                    to: SnapshotNodeRef::Layer4(p2),
                    kind: RelationshipKind::Calls,
                    data: EdgeData::None,
                });
                l4.edges.push(Layer4Edge {
                    from: SnapshotNodeRef::Layer4(p2),
                    to: SnapshotNodeRef::Layer4(p1),
                    kind: RelationshipKind::CalledBy,
                    data: EdgeData::None,
                });
            }
        }
        if sql.operation != "CREATE" {
            for proc_name in ce_semantics::extract_sql_called_procedures(&sql.raw_sql) {
                let pid = ids::procedure_id(&proc_name);
                let p_idx = push_l4_node(
                    l4,
                    GraphNode::new(
                        pid,
                        proc_name.clone(),
                        NodeData::Procedure(ce_ontology::FunctionProps {
                            kind: ce_ontology::FunctionKind::Function,
                            symbol: proc_name,
                            language: Some("sql".to_owned()),
                            start_line: sql.line,
                            end_line: sql.line,
                            loc: 1,
                            ..Default::default()
                        }),
                    )
                    .with_file_path(ctx.rel_path),
                );
                l4.edges.push(Layer4Edge {
                    from: SnapshotNodeRef::Layer3(sql.enclosing),
                    to: SnapshotNodeRef::Layer4(p_idx),
                    kind: RelationshipKind::Calls,
                    data: EdgeData::None,
                });
                l4.edges.push(Layer4Edge {
                    from: SnapshotNodeRef::Layer4(q_idx),
                    to: SnapshotNodeRef::Layer4(p_idx),
                    kind: RelationshipKind::Calls,
                    data: EdgeData::None,
                });
                l4.edges.push(Layer4Edge {
                    from: SnapshotNodeRef::Layer4(p_idx),
                    to: SnapshotNodeRef::Layer4(q_idx),
                    kind: RelationshipKind::CalledBy,
                    data: EdgeData::None,
                });
            }
        }
    }
}

fn apply_call_semantics(
    ctx: &SemanticFileContext<'_>,
    sem: &CachedFileSemantics,
    profile: &LanguageSemanticProfile,
    rules: Option<&ExtensionRuleSet>,
    l4: &mut Layer4FilePayload,
    db_hints: &mut FileDbHints,
) {
    let custom_calls = rules.map(|r| r.call_rules.as_slice()).unwrap_or(&[]);
    for call in &sem.calls {
        if profile
            .sql_sink_methods
            .iter()
            .any(|m| m.eq_ignore_ascii_case(&call.method))
        {
            db_hints.has_sql_call = true;
        }
        if profile
            .route_mount_methods
            .iter()
            .any(|m| m.eq_ignore_ascii_case(&call.method))
            && call.args.len() >= 2
        {
            let resolve_mount_target = |raw: &str| -> String {
                let t = raw
                    .trim()
                    .strip_suffix(".router")
                    .or_else(|| raw.trim().strip_suffix(".routes"))
                    .unwrap_or(raw.trim());
                sem.import_alias_modules
                    .iter()
                    .find(|(alias, _)| alias == t)
                    .map(|(_, mod_stem)| mod_stem.clone())
                    .unwrap_or_else(|| t.to_owned())
            };
            if let Some(prefix) = call.args[0].string_value.as_deref()
                && prefix.starts_with('/')
            {
                l4.route_mounts.push(LocalRouteMount {
                    target_hint: resolve_mount_target(&call.args[1].raw),
                    prefix: prefix.to_owned(),
                });
            } else if let Some(prefix) = extract_mount_prefix_arg(&call.args[1]) {
                l4.route_mounts.push(LocalRouteMount {
                    target_hint: resolve_mount_target(&call.args[0].raw),
                    prefix,
                });
            }
        }
        if profile
            .global_prefix_methods
            .iter()
            .any(|m| m.eq_ignore_ascii_case(&call.method))
            && let Some(prefix) = call.args.first().and_then(|a| a.string_value.as_deref())
        {
            l4.global_route_prefix = Some(prefix.to_owned());
        }
        if !ctx.is_test
            && profile
                .http_client_methods
                .iter()
                .any(|m| m.eq_ignore_ascii_case(&call.method))
            && let Some(target) = call.args.first().and_then(|a| a.string_value.as_deref())
            && ce_semantics::uri::parse_uri(target).is_some_and(|u| {
                u.scheme.eq_ignore_ascii_case("http") || u.scheme.eq_ignore_ascii_case("https")
            })
            && is_valid_external_service_target(target, None, EndpointProtocol::Rest)
        {
            let verb = infer_http_verb_from_method(&call.method);
            let host = extract_host(target);
            let display_name = host.clone().unwrap_or_else(|| target.to_owned());
            let ext_id = ids::external_service_id(ctx.project_key, &display_name, call.line);
            let idx = push_l4_node(
                l4,
                GraphNode::new(
                    ext_id,
                    display_name,
                    NodeData::ExternalService(ExternalServiceProps {
                        protocol: EndpointProtocol::Rest,
                        http_method: verb,
                        target: target.to_owned(),
                        target_kind: if ce_semantics::canonical::is_unresolved_template_topic(target) {
                            TargetRefKind::TemplateExpr
                        } else {
                            TargetRefKind::Concrete
                        },
                        service_name: host,
                        project_name: Some(ctx.project_key.to_owned()),
                        line: call.line,
                    }),
                )
                .with_file_path(ctx.rel_path),
            );
            l4.edges.push(Layer4Edge {
                from: SnapshotNodeRef::Layer3(call.enclosing),
                to: SnapshotNodeRef::Layer4(idx),
                kind: RelationshipKind::ServiceCall,
                data: EdgeData::ServiceCall(ServiceCallEdgeProps {
                    http_method: verb.map(|v| v.as_str().to_owned()),
                    url: Some(target.to_owned()),
                    file_path: Some(ctx.rel_path.to_owned()),
                    line: (call.line > 0).then_some(call.line),
                    evidence_kind: Some(EvidenceKind::HttpCall),
                    ..Default::default()
                }),
            });
        }

        for rule in custom_calls {
            if !rule.method.eq_ignore_ascii_case(&call.method) {
                continue;
            }
            if !rule.required_packages.is_empty()
                && !rule.required_packages.iter().any(|pkg| {
                    ctx.project_packages
                        .iter()
                        .any(|p| p.eq_ignore_ascii_case(pkg))
                })
            {
                continue;
            }
            if !rule.receiver_hints.is_empty() {
                let recv_low = call.receiver.to_ascii_lowercase();
                if !rule
                    .receiver_hints
                    .iter()
                    .any(|hint| recv_low.contains(&hint.to_ascii_lowercase()))
                {
                    continue;
                }
            }
            emit_call_rule_action(ctx, call, rule.action, l4);
        }
    }
}

fn emit_call_rule_action(
    ctx: &SemanticFileContext<'_>,
    call: &crate::snapshot::CachedCallSite,
    action: CallSemanticAction,
    l4: &mut Layer4FilePayload,
) {
    match action {
        CallSemanticAction::ExposeEndpoint {
            verb,
            protocol,
            route_arg,
            framework,
        } => {
            if let Some(raw) = call.args.get(route_arg).and_then(|a| a.string_value.as_deref())
                && !raw.trim().starts_with('-')
                && !ce_semantics::lexicon::is_mime_type_route(raw)
            {
                let norm = normalize_route("", raw);
                let ep_id = ids::endpoint_id(ctx.project_key, verb.as_str(), &norm);
                let idx = push_l4_node(
                    l4,
                    GraphNode::new(
                        ep_id,
                        format!("{}:{norm}", verb.as_str()),
                        NodeData::Endpoint(EndpointProps {
                            protocol,
                            http_method: verb,
                            route: norm,
                            framework: Some(framework.to_owned()),
                            project_name: Some(ctx.project_key.to_owned()),
                            is_spec_contract: false,
                            line: call.line,
                            ..Default::default()
                        }),
                    )
                    .with_path(ctx.rel_path)
                    .with_file_path(ctx.rel_path),
                );
                l4.edges.push(Layer4Edge {
                    from: SnapshotNodeRef::Layer4(idx),
                    to: SnapshotNodeRef::Layer3(call.enclosing),
                    kind: RelationshipKind::ExposedBy,
                    data: EdgeData::Semantic(
                        SymbolEvidenceProps::new(EvidenceKind::Endpoint)
                            .with_file(ctx.rel_path)
                            .with_line(call.line)
                            .with_operation(verb.as_str()),
                    ),
                });
            }
        }
        CallSemanticAction::ExternalCall {
            verb,
            protocol,
            target_arg,
        } => {
            if let Some(target) = call.args.get(target_arg).and_then(|a| a.string_value.as_deref())
                && (target.starts_with('/')
                    || is_valid_external_service_target(target, None, protocol))
            {
                let ext_id = ids::external_service_id(ctx.project_key, target, call.line);
                let target_kind = if ce_semantics::canonical::is_unresolved_template_topic(target) {
                    TargetRefKind::TemplateExpr
                } else if target.starts_with('/') {
                    TargetRefKind::RelativeRoute
                } else {
                    TargetRefKind::Concrete
                };
                let idx = push_l4_node(
                    l4,
                    GraphNode::new(
                        ext_id,
                        target,
                        NodeData::ExternalService(ExternalServiceProps {
                            protocol,
                            http_method: verb,
                            target: target.to_owned(),
                            target_kind,
                            service_name: extract_host(target),
                            project_name: Some(ctx.project_key.to_owned()),
                            line: call.line,
                        }),
                    )
                    .with_file_path(ctx.rel_path),
                );
                let sc_kind = match protocol {
                    EndpointProtocol::Grpc => EvidenceKind::GrpcCall,
                    _ => EvidenceKind::HttpCall,
                };
                l4.edges.push(Layer4Edge {
                    from: SnapshotNodeRef::Layer3(call.enclosing),
                    to: SnapshotNodeRef::Layer4(idx),
                    kind: RelationshipKind::ServiceCall,
                    data: EdgeData::ServiceCall(ServiceCallEdgeProps {
                        http_method: verb.map(|v| v.as_str().to_owned()),
                        url: Some(target.to_owned()),
                        file_path: Some(ctx.rel_path.to_owned()),
                        line: (call.line > 0).then_some(call.line),
                        evidence_kind: Some(sc_kind),
                        ..Default::default()
                    }),
                });
            }
        }
        CallSemanticAction::PublishTopic { broker, channel_arg } => {
            if let Some(ch) = call.args.get(channel_arg).and_then(|a| a.string_value.as_deref()) {
                let tid = ids::topic_id(ch);
                let idx = push_l4_node(
                    l4,
                    GraphNode::new(
                        tid,
                        ch,
                        NodeData::Topic(TopicProps {
                            broker,
                            channel: Some(ch.to_owned()),
                            target_kind: if ce_semantics::canonical::is_unresolved_template_topic(ch) {
                                TargetRefKind::TemplateExpr
                            } else {
                                TargetRefKind::Concrete
                            },
                        }),
                    )
                    .with_file_path(ctx.rel_path),
                );
                l4.edges.push(Layer4Edge {
                    from: SnapshotNodeRef::Layer3(call.enclosing),
                    to: SnapshotNodeRef::Layer4(idx),
                    kind: RelationshipKind::PublishesTo,
                    data: EdgeData::Semantic(
                        SymbolEvidenceProps::new(EvidenceKind::Publish)
                            .with_file(ctx.rel_path)
                            .with_line(call.line)
                            .with_operation("PUBLISH"),
                    ),
                });
            }
        }
        CallSemanticAction::SubscribeTopic { broker, channel_arg } => {
            if let Some(ch) = call.args.get(channel_arg).and_then(|a| a.string_value.as_deref()) {
                let tid = ids::topic_id(ch);
                let idx = push_l4_node(
                    l4,
                    GraphNode::new(
                        tid,
                        ch,
                        NodeData::Topic(TopicProps {
                            broker,
                            channel: Some(ch.to_owned()),
                            target_kind: if ce_semantics::canonical::is_unresolved_template_topic(ch) {
                                TargetRefKind::TemplateExpr
                            } else {
                                TargetRefKind::Concrete
                            },
                        }),
                    )
                    .with_file_path(ctx.rel_path),
                );
                l4.edges.push(Layer4Edge {
                    from: SnapshotNodeRef::Layer3(call.enclosing),
                    to: SnapshotNodeRef::Layer4(idx),
                    kind: RelationshipKind::SubscribesTo,
                    data: EdgeData::Semantic(
                        SymbolEvidenceProps::new(EvidenceKind::Subscribe)
                            .with_file(ctx.rel_path)
                            .with_line(call.line)
                            .with_operation("SUBSCRIBE"),
                    ),
                });
            }
        }
        CallSemanticAction::DatabaseEngine { engine } => {
            let db_id = ids::database_id(engine.as_str());
            let idx = push_l4_node(
                l4,
                GraphNode::new(
                    db_id,
                    engine.as_str(),
                    NodeData::Database(ce_ontology::DatabaseProps {
                        engine: Some(engine),
                        category: None,
                        connection_name: None,
                    }),
                )
                .with_file_path(ctx.rel_path),
            );
            l4.edges.push(Layer4Edge {
                from: SnapshotNodeRef::Layer3(call.enclosing),
                to: SnapshotNodeRef::Layer4(idx),
                kind: RelationshipKind::UsesDb,
                data: EdgeData::UsesDb(ce_ontology::UsesDbEdgeProps {
                    via: (!call.method.is_empty()).then(|| call.method.clone()),
                    provider: Some(engine.as_str().to_owned()),
                    ..Default::default()
                }),
            });
        }
        CallSemanticAction::CacheEngine { engine } => {
            let cid = ids::cache_id(engine.as_str());
            let idx = push_l4_node(
                l4,
                GraphNode::new(
                    cid,
                    engine.as_str(),
                    NodeData::Cache(ce_ontology::CacheProps {
                        engine: Some(engine),
                        key_pattern: None,
                    }),
                )
                .with_file_path(ctx.rel_path),
            );
            l4.edges.push(Layer4Edge {
                from: SnapshotNodeRef::Layer3(call.enclosing),
                to: SnapshotNodeRef::Layer4(idx),
                kind: RelationshipKind::Configures,
                data: EdgeData::Semantic(
                    SymbolEvidenceProps::new(EvidenceKind::Cache)
                        .with_file(ctx.rel_path)
                        .with_line(call.line)
                        .with_operation("CONFIG"),
                ),
            });
        }
    }
}

fn extract_uri_db_name(raw_val: &str) -> Option<String> {
    let trimmed = raw_val.trim();
    let (_, after_scheme) = trimmed.split_once("://")?;
    let (_, path) = after_scheme.split_once('/')?;
    let db = path.split(['?', '#', ';']).next().unwrap_or("").trim();
    if db.is_empty() || db.contains('/') || db.contains('{') || db.contains('$') {
        None
    } else {
        Some(db.to_owned())
    }
}

fn config_kv_has_template_placeholder(val: &str) -> bool {
    val.contains("${") || val.contains("{{")
}

fn is_dotenv_redis_cache(node: &GraphNode, rel_path: &str) -> bool {
    matches!(&node.data, NodeData::Cache(_))
        && rel_path.ends_with(".env")
        && node.name.eq_ignore_ascii_case("redis")
}

fn emit_dotenv_redis_db(ctx: &SemanticFileContext<'_>, l4: &mut Layer4FilePayload) {
    let r_idx = push_l4_node(
        l4,
        GraphNode::new(
            ids::database_id("redis"),
            "redis",
            NodeData::Database(ce_ontology::DatabaseProps {
                engine: Some(DatabaseEngineKind::Redis),
                category: None,
                connection_name: None,
            }),
        )
        .with_file_path(ctx.rel_path),
    );
    l4.edges.push(Layer4Edge {
        from: SnapshotNodeRef::File,
        to: SnapshotNodeRef::Layer4(r_idx),
        kind: RelationshipKind::Configures,
        data: EdgeData::Semantic(
            SymbolEvidenceProps::new(EvidenceKind::Config)
                .with_file(ctx.rel_path)
                .with_operation("CONFIG"),
        ),
    });
}

/// Pure UAST-based config enrichment (operates on `l3.config_kv` extracted from JSON/YAML/TOML/XML/dotenv/properties UAST — zero `std::fs`).
pub(crate) fn apply_config_kv_semantics(
    ctx: &SemanticFileContext<'_>,
    l3: &Layer3FilePayload,
    l4: &mut Layer4FilePayload,
) {
    if ce_semantics::lexicon::is_podman_compose_manifest(ctx.file_name)
        || is_non_runtime_semantic_file(ctx)
    {
        return;
    }
    for entry in &l3.config_kv {
        let val = entry.value.trim();
        if val.is_empty() || config_kv_has_template_placeholder(val) {
            continue;
        }
        match ce_semantics::lexicon::classify_broker_config_kv(&entry.key) {
            Some(ce_semantics::lexicon::BrokerConfigKvKind::RabbitMqHost) => {
                let ext_id = ids::external_service_id(ctx.project_key, val, entry.line);
                let idx = push_l4_node(
                    l4,
                    GraphNode::new(
                        ext_id,
                        "rabbitmq",
                        NodeData::ExternalService(ExternalServiceProps {
                            protocol: EndpointProtocol::Message,
                            http_method: None,
                            target: val.to_owned(),
                            target_kind: TargetRefKind::Concrete,
                            service_name: Some("rabbitmq".to_owned()),
                            project_name: Some(ctx.project_key.to_owned()),
                            line: entry.line,
                        }),
                    )
                    .with_file_path(ctx.rel_path),
                );
                l4.edges.push(Layer4Edge {
                    from: SnapshotNodeRef::File,
                    to: SnapshotNodeRef::Layer4(idx),
                    kind: RelationshipKind::Configures,
                    data: EdgeData::Semantic(
                        SymbolEvidenceProps::new(EvidenceKind::Config)
                            .with_file(ctx.rel_path)
                            .with_line(entry.line)
                            .with_operation("CONFIG"),
                    ),
                });
                continue;
            }
            Some(ce_semantics::lexicon::BrokerConfigKvKind::DefaultTopic { broker }) => {
                let tid = ids::topic_id(val);
                let idx = push_l4_node(
                    l4,
                    GraphNode::new(
                        tid,
                        val,
                        NodeData::Topic(TopicProps {
                            broker,
                            channel: Some(val.to_owned()),
                            target_kind: if ce_semantics::canonical::is_unresolved_template_topic(val)
                            {
                                TargetRefKind::TemplateExpr
                            } else {
                                TargetRefKind::Concrete
                            },
                        }),
                    )
                    .with_file_path(ctx.rel_path),
                );
                l4.edges.push(Layer4Edge {
                    from: SnapshotNodeRef::File,
                    to: SnapshotNodeRef::Layer4(idx),
                    kind: RelationshipKind::Configures,
                    data: EdgeData::Semantic(
                        SymbolEvidenceProps::new(EvidenceKind::Config)
                            .with_file(ctx.rel_path)
                            .with_line(entry.line)
                            .with_operation("CONFIG"),
                    ),
                });
                continue;
            }
            None => {}
        }
        if let Some(mut node) = ce_semantics::typed_bridge::classify_config_kv_entry(
            ctx.project_key,
            ctx.rel_path,
            &entry.key,
            val,
            entry.line,
        ) {
            if let NodeData::Database(_) = &node.data
                && let Some(db_name) = extract_uri_db_name(val)
            {
                node.id = ids::database_id(&db_name);
                node.name = db_name;
            }
            let is_redis_dotenv = is_dotenv_redis_cache(&node, ctx.rel_path);
            let idx = push_l4_node(l4, node);
            l4.edges.push(Layer4Edge {
                from: SnapshotNodeRef::File,
                to: SnapshotNodeRef::Layer4(idx),
                kind: RelationshipKind::Configures,
                data: EdgeData::Semantic(
                    SymbolEvidenceProps::new(EvidenceKind::Config)
                        .with_file(ctx.rel_path)
                        .with_line(entry.line)
                        .with_operation("CONFIG"),
                ),
            });
            if is_redis_dotenv {
                emit_dotenv_redis_db(ctx, l4);
            }
        }
    }
}

fn short_attr_name(raw: &str) -> &str {
    let tail = raw.rsplit(['.', ':', '/']).next().unwrap_or(raw).trim();
    tail.strip_suffix("Attribute").unwrap_or(tail)
}

fn unwrap_generic_wrapper<'a>(
    type_raw: &'a str,
    wrappers: &[&str],
) -> Option<(&'a str, &'a str)> {
    let trimmed = type_raw.trim();
    let (head, rest) = trimmed.split_once('<')?;
    let inner = rest.strip_suffix('>')?.trim();
    let short_head = head.rsplit(['.', ':']).next().unwrap_or(head).trim();
    if wrappers.iter().any(|w| w.eq_ignore_ascii_case(short_head)) && !inner.is_empty() {
        Some((short_head, inner.split(',').next().unwrap_or(inner).trim()))
    } else {
        None
    }
}

fn infer_http_verb_from_method(method: &str) -> Option<EndpointVerb> {
    EndpointVerb::from_method_prefix(method)
}

fn is_loopback_host_allowed_for_non_probe(
    host: &str,
    path: &str,
    port: Option<u16>,
    protocol: EndpointProtocol,
) -> bool {
    let is_local_name = ce_semantics::lexicon::is_loopback_host(host);
    if !is_local_name {
        return false;
    }
    if protocol == EndpointProtocol::Message || protocol == EndpointProtocol::Grpc || port == Some(50051) {
        return true;
    }
    let clean_path = path.trim_matches('/');
    !clean_path.is_empty() && !ce_semantics::lexicon::is_probe_endpoint_path(clean_path)
}

fn is_version_or_code_ident_chain(s: &str, protocol: EndpointProtocol) -> bool {
    let trimmed = s.trim();
    if ce_semantics::lexicon::is_external_service_noise(trimmed) {
        return true;
    }
    if let Some((_, rest)) = trimmed.split_once('.') {
        if rest.contains('_') {
            return true;
        }
        // Dotted code property/member access chains like `message.Configuration.Uri` or
        // `opts.BaseUrl` contain mixed-case PascalCase/camelCase segments after `.`, unlike
        // real DNS hosts (gRPC/SOAP service contracts like `Orders.OrderService` are allowed).
        if !trimmed.contains("://")
            && !matches!(protocol, EndpointProtocol::Grpc)
            && rest.split('.').any(|seg| {
                seg.bytes().any(|b| b.is_ascii_uppercase())
                    && seg.bytes().any(|b| b.is_ascii_lowercase())
            })
        {
            return true;
        }
    }
    false
}

/// Validates whether a candidate `ExternalService` target represents a genuine external service
/// rather than HTTP headers, primitive types, local FS paths, version strings, dotted code
/// identifiers, unresolved template hosts, or bare/probe loopback hosts.
pub(crate) fn is_valid_external_service_target(
    target: &str,
    service_name: Option<&str>,
    protocol: EndpointProtocol,
) -> bool {
    let trimmed = target.trim();
    if trimmed.is_empty() {
        return false;
    }
    if let Some(uri) = ce_semantics::uri::parse_uri(trimmed) {
        if ce_semantics::lexicon::is_non_service_domain(uri.host)
            || ce_semantics::lexicon::is_meta_url_host(uri.host)
        {
            return is_loopback_host_allowed_for_non_probe(uri.host, uri.path, uri.port, protocol);
        }
        if ce_semantics::ast_common::is_valid_external_service_host(uri.host) {
            return true;
        }
        return is_loopback_host_allowed_for_non_probe(uri.host, uri.path, uri.port, protocol);
    }
    if ce_semantics::canonical::is_unresolved_template_topic(trimmed)
        || is_version_or_code_ident_chain(trimmed, protocol)
    {
        return false;
    }
    let host_part = trimmed
        .rsplit_once(':')
        .filter(|(_, port)| !port.is_empty() && port.bytes().all(|b| b.is_ascii_digit()))
        .map(|(h, _)| h)
        .unwrap_or(trimmed);
    let port_num = trimmed
        .rsplit_once(':')
        .and_then(|(_, p)| p.parse::<u16>().ok());
    let candidate = service_name
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(host_part);
    if ce_semantics::lexicon::is_non_service_domain(candidate)
        || ce_semantics::lexicon::is_meta_url_host(candidate)
        || ce_semantics::lexicon::is_non_service_domain(host_part)
        || ce_semantics::lexicon::is_meta_url_host(host_part)
    {
        return protocol == EndpointProtocol::Message
            && is_loopback_host_allowed_for_non_probe(host_part, "", port_num, protocol);
    }
    if ce_semantics::ast_common::is_valid_external_service_host(candidate)
        && ce_semantics::ast_common::is_valid_external_service_host(host_part)
    {
        return true;
    }
    protocol == EndpointProtocol::Message
        && is_loopback_host_allowed_for_non_probe(host_part, "", port_num, protocol)
}

fn extract_host(url: &str) -> Option<String> {
    let after_scheme = url
        .strip_prefix("https://")
        .or_else(|| url.strip_prefix("http://"))?;
    let host = after_scheme.split(['/', '?', '#']).next()?;
    if host.is_empty() {
        None
    } else {
        Some(host.to_owned())
    }
}

fn extract_mount_prefix_arg(arg: &crate::snapshot::CachedArg) -> Option<String> {
    if let Some(ref s) = arg.string_value
        && s.starts_with('/')
    {
        return Some(s.clone());
    }
    let raw = arg.raw.trim();
    if let Some((_, rhs)) = raw.split_once('=') {
        let val = rhs.trim().trim_matches(['"', '\'', '`']);
        if val.starts_with('/') {
            return Some(val.to_owned());
        }
    }
    None
}

/// Evaluates workspace custom YAML detectors (`.ce/detectors/*.yaml`) over a single file's L3 payload.
pub fn apply_custom_detectors_layer4(
    detectors: &[CustomDetectorSpec],
    language: &str,
    ctx: &SemanticFileContext<'_>,
    l3: &Layer3FilePayload,
    l4: &mut Layer4FilePayload,
) {
    if detectors.is_empty() || is_non_runtime_semantic_file(ctx) {
        return;
    }
    for spec in detectors {
        if !detector_matches_file(spec, language, ctx, &l3.semantics.imports) {
            continue;
        }
        apply_single_custom_detector(spec, ctx, l3, l4);
    }
}

fn is_default_topic_placeholder(chan: &str) -> bool {
    matches!(
        chan.trim().to_ascii_lowercase().as_str(),
        "topic_name" | "queue_name" | "network_topic" | "default-topic" | "default-sub-id"
    )
}

/// Removes `Topic` nodes whose channel name matches built-in placeholders or
/// workspace-configured `messaging.placeholderTopics`, remapping remaining
/// `SnapshotNodeRef::Layer4(idx)` references so no edge or unresolved ref shifts
/// onto an unrelated node.
pub fn filter_placeholder_topics(placeholders: &[String], l4: &mut Layer4FilePayload) {
    filter_l4_nodes_by(l4, |n| {
        if let NodeData::Topic(tp) = &n.data {
            let chan = tp.channel.as_deref().unwrap_or(&n.name);
            is_default_topic_placeholder(chan)
                || placeholders.iter().any(|p| p.eq_ignore_ascii_case(chan))
        } else {
            false
        }
    });
}

fn filter_l4_nodes_by(l4: &mut Layer4FilePayload, should_remove: impl Fn(&GraphNode) -> bool) {
    let mut removed_ids: rustc_hash::FxHashSet<String> = rustc_hash::FxHashSet::default();
    let mut remap: Vec<Option<u32>> = Vec::with_capacity(l4.nodes.len());
    let mut next_idx: u32 = 0;

    for n in &l4.nodes {
        if should_remove(n) {
            removed_ids.insert(n.id.clone());
            remap.push(None);
        } else {
            remap.push(Some(next_idx));
            next_idx += 1;
        }
    }
    if removed_ids.is_empty() {
        return;
    }

    let mut old_idx = 0usize;
    l4.nodes.retain(|_| {
        let keep = remap[old_idx].is_some();
        old_idx += 1;
        keep
    });

    let remap_ref = |r: &mut SnapshotNodeRef| -> bool {
        match r {
            SnapshotNodeRef::Layer4(idx) => {
                if let Some(Some(new_idx)) = remap.get(*idx as usize) {
                    *idx = *new_idx;
                    true
                } else {
                    false
                }
            }
            SnapshotNodeRef::ById(id) => !removed_ids.contains(id),
            SnapshotNodeRef::File | SnapshotNodeRef::Layer3(_) => true,
        }
    };

    l4.edges
        .retain_mut(|e| remap_ref(&mut e.from) && remap_ref(&mut e.to));
    l4.unresolved_refs
        .retain_mut(|u| remap_ref(&mut u.source));
}

fn detector_matches_file(
    spec: &CustomDetectorSpec,
    language: &str,
    ctx: &SemanticFileContext<'_>,
    imports: &[String],
) -> bool {
    let lang_ok = spec.languages.is_empty()
        || spec
            .languages
            .iter()
            .any(|l| l == "*" || l.eq_ignore_ascii_case(language));
    if !lang_ok {
        return false;
    }
    if spec.supported_patterns.is_empty() {
        return true;
    }
    spec.supported_patterns.iter().any(|pat| {
        let p = pat.trim_matches('*').to_ascii_lowercase();
        if p.is_empty() {
            return true;
        }
        imports
            .iter()
            .any(|imp| imp.to_ascii_lowercase().contains(&p))
            || ctx
                .project_packages
                .iter()
                .any(|pkg| pkg.to_ascii_lowercase().contains(&p))
    })
}

fn apply_single_custom_detector(
    spec: &CustomDetectorSpec,
    ctx: &SemanticFileContext<'_>,
    l3: &Layer3FilePayload,
    l4: &mut Layer4FilePayload,
) {
    let sem = &l3.semantics;
    for ep_rule in &spec.annotation_endpoints {
        let mut class_prefixes: FxHashMap<LocalNodeIdx, String> = FxHashMap::default();
        for dec in &sem.decorators {
            if dec.is_type_level
                && ep_rule
                    .route_prefix_annotation_names
                    .iter()
                    .any(|p| decorator_name_matches(&dec.name, p))
                && let Some(route) = dec.args.first().and_then(|a| a.string_value.as_deref())
            {
                class_prefixes.insert(dec.target, route.to_owned());
            }
        }
        for dec in &sem.decorators {
            if dec.is_type_level {
                continue;
            }
            for (ann, verb_s) in &ep_rule.annotation_to_http_method {
                if !decorator_name_matches(&dec.name, ann) {
                    continue;
                }
                let verb = EndpointVerb::from_token_ci(verb_s).unwrap_or(EndpointVerb::Get);
                let prefix = class_prefixes.get(&dec.owner).map(String::as_str).unwrap_or("");
                let method_route = dec
                    .args
                    .first()
                    .and_then(|a| a.string_value.as_deref())
                    .unwrap_or("");
                let norm = normalize_route(prefix, method_route);
                let ep_id = ids::endpoint_id(ctx.project_key, verb.as_str(), &norm);
                let idx = push_l4_node(
                    l4,
                    GraphNode::new(
                        ep_id,
                        format!("{}:{norm}", verb.as_str()),
                        NodeData::Endpoint(EndpointProps {
                            protocol: EndpointProtocol::Rest,
                            http_method: verb,
                            route: norm,
                            framework: ep_rule.framework.clone().or_else(|| Some(spec.name.clone())),
                            project_name: Some(ctx.project_key.to_owned()),
                            is_spec_contract: false,
                            line: dec.line,
                            ..Default::default()
                        }),
                    )
                    .with_path(ctx.rel_path)
                    .with_file_path(ctx.rel_path),
                );
                l4.edges.push(Layer4Edge {
                    from: SnapshotNodeRef::Layer4(idx),
                    to: SnapshotNodeRef::Layer3(dec.target),
                    kind: RelationshipKind::Triggers,
                    data: EdgeData::None,
                });
                l4.edges.push(Layer4Edge {
                    from: SnapshotNodeRef::Layer4(idx),
                    to: SnapshotNodeRef::Layer3(dec.target),
                    kind: RelationshipKind::ExposedBy,
                    data: EdgeData::None,
                });
            }
        }
    }

    for orm in &spec.orm_tables {
        for dec in &sem.decorators {
            if !orm
                .table_annotation_names
                .iter()
                .any(|t| decorator_name_matches(&dec.name, t))
            {
                continue;
            }
            let tbl_name = dec
                .args
                .first()
                .and_then(|a| {
                    a.string_value.as_deref().or_else(|| {
                        a.raw
                            .split_once('=')
                            .map(|(_, v)| v.trim().trim_matches(['"', '\'']))
                    })
                })
                .filter(|s| !s.is_empty())
                .unwrap_or(dec.target_name.as_str());
            let tid = ids::table_id(None, tbl_name);
            let idx = push_l4_node(
                l4,
                GraphNode::new(tid, tbl_name, NodeData::Table(TableProps::default()))
                    .with_file_path(ctx.rel_path),
            );
            l4.edges.push(Layer4Edge {
                from: SnapshotNodeRef::Layer3(dec.target),
                to: SnapshotNodeRef::Layer4(idx),
                kind: RelationshipKind::UsesDb,
                data: EdgeData::UsesDb(ce_ontology::UsesDbEdgeProps {
                    via: Some(dec.name.clone()),
                    provider: None,
                    ..Default::default()
                }),
            });
        }
    }

    for broker in &spec.messaging_brokers {
        for dec in &sem.decorators {
            if broker
                .listener_annotation_names
                .iter()
                .any(|l| decorator_name_matches(&dec.name, l))
                && let Some(chan) = dec.args.first().and_then(|a| a.string_value.as_deref())
            {
                let tid = ids::topic_id(chan);
                let idx = push_l4_node(
                    l4,
                    GraphNode::new(
                        tid,
                        chan,
                        NodeData::Topic(TopicProps {
                            channel: Some(chan.to_owned()),
                            broker: None,
                            target_kind: if ce_semantics::canonical::is_unresolved_template_topic(chan) {
                                TargetRefKind::TemplateExpr
                            } else {
                                TargetRefKind::Concrete
                            },
                        }),
                    )
                    .with_file_path(ctx.rel_path),
                );
                l4.edges.push(Layer4Edge {
                    from: SnapshotNodeRef::Layer3(dec.target),
                    to: SnapshotNodeRef::Layer4(idx),
                    kind: RelationshipKind::SubscribesTo,
                    data: EdgeData::Semantic(
                        SymbolEvidenceProps::new(EvidenceKind::Subscribe)
                            .with_file(ctx.rel_path)
                            .with_line(dec.line)
                            .with_operation("SUBSCRIBE"),
                    ),
                });
            }
        }
        for call in &sem.calls {
            let arg_idx = broker.topic_arg_index.unwrap_or(0);
            let is_pub = broker
                .publish_method_names
                .iter()
                .any(|m| m.eq_ignore_ascii_case(&call.method))
                && (broker.publish_receiver_substrings.is_empty()
                    || broker.publish_receiver_substrings.iter().any(|sub| {
                        call.receiver
                            .to_ascii_lowercase()
                            .contains(&sub.to_ascii_lowercase())
                    }));
            let is_sub = broker
                .subscribe_method_names
                .iter()
                .any(|m| m.eq_ignore_ascii_case(&call.method));
            if (is_pub || is_sub)
                && let Some(chan) = call.args.get(arg_idx).and_then(|a| a.string_value.as_deref())
            {
                let tid = ids::topic_id(chan);
                let idx = push_l4_node(
                    l4,
                    GraphNode::new(
                        tid,
                        chan,
                        NodeData::Topic(TopicProps {
                            channel: Some(chan.to_owned()),
                            broker: None,
                            target_kind: if ce_semantics::canonical::is_unresolved_template_topic(chan) {
                                TargetRefKind::TemplateExpr
                            } else {
                                TargetRefKind::Concrete
                            },
                        }),
                    )
                    .with_file_path(ctx.rel_path),
                );
                l4.edges.push(Layer4Edge {
                    from: SnapshotNodeRef::Layer3(call.enclosing),
                    to: SnapshotNodeRef::Layer4(idx),
                    kind: if is_pub {
                        RelationshipKind::PublishesTo
                    } else {
                        RelationshipKind::SubscribesTo
                    },
                    data: EdgeData::Semantic(
                        SymbolEvidenceProps::new(if is_pub {
                            EvidenceKind::Publish
                        } else {
                            EvidenceKind::Subscribe
                        })
                        .with_file(ctx.rel_path)
                        .with_line(call.line)
                        .with_operation(if is_pub { "PUBLISH" } else { "SUBSCRIBE" }),
                    ),
                });
            }
        }
    }

    for sink in &spec.annotation_sinks {
        let rel = RelationshipKind::from_label(&sink.target_relation)
            .unwrap_or(RelationshipKind::Calls);
        for dec in &sem.decorators {
            if sink
                .annotation_names
                .iter()
                .any(|a| decorator_name_matches(&dec.name, a))
            {
                let tgt_name = sink.target_name.as_deref().unwrap_or(&dec.name);
                let ext_id = ids::external_service_id(ctx.project_key, tgt_name, dec.line);
                let idx = push_l4_node(
                    l4,
                    GraphNode::new(
                        ext_id,
                        tgt_name,
                        NodeData::ExternalService(ExternalServiceProps {
                            protocol: EndpointProtocol::Rest,
                            target: tgt_name.to_owned(),
                            http_method: None,
                            line: dec.line,
                            ..Default::default()
                        }),
                    )
                    .with_file_path(ctx.rel_path),
                );
                l4.edges.push(Layer4Edge {
                    from: SnapshotNodeRef::Layer3(dec.target),
                    to: SnapshotNodeRef::Layer4(idx),
                    kind: rel,
                    data: EdgeData::None,
                });
            }
        }
    }
}

fn decorator_name_matches(actual: &str, rule: &str) -> bool {
    let a = actual.rsplit('.').next().unwrap_or(actual);
    let r = rule.rsplit('.').next().unwrap_or(rule);
    a.eq_ignore_ascii_case(r)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::graph::scratch::ConfigEntry;
    use crate::snapshot::CachedSqlSite;

    #[test]
    fn detect_db_engine_handles_jdbc_urls() {
        assert_eq!(
            ce_semantics::typed_bridge::detect_db_engine_from_conn_str("jdbc:postgresql://db:5432/app"),
            Some(DatabaseEngineKind::PostgreSql)
        );
        assert_eq!(
            ce_semantics::typed_bridge::detect_db_engine_from_conn_str("jdbc:mysql://db:3306/app"),
            Some(DatabaseEngineKind::MySql)
        );
        assert_eq!(
            ce_semantics::typed_bridge::detect_db_engine_from_conn_str(
                "jdbc:sqlserver://db:1433;databaseName=app"
            ),
            Some(DatabaseEngineKind::SqlServer)
        );
        assert_eq!(
            ce_semantics::typed_bridge::detect_db_engine_from_conn_str("jdbc:sqlite:data.db"),
            Some(DatabaseEngineKind::Sqlite)
        );
    }

    #[test]
    fn config_kv_maps_kafka_to_external_service_and_kv_to_distributed_cache() {
        let ctx = SemanticFileContext {
            rel_path: "application.yml",
            file_name: "application.yml",
            source: None,
            project_key: "app",
            project_packages: &[],
            produced_packages: &[],
            is_test: false,
        };
        let mut l3 = Layer3FilePayload::default();
        l3.config_kv.push(ConfigEntry {
            key: "spring.kafka.bootstrap-servers".to_owned(),
            value: "localhost:9092".to_owned(),
            line: 5,
        });
        l3.config_kv.push(ConfigEntry {
            key: "kv_namespaces.0.binding".to_owned(),
            value: "SESSIONS_KV".to_owned(),
            line: 12,
        });
        let mut l4 = Layer4FilePayload::default();
        apply_config_kv_semantics(&ctx, &l3, &mut l4);

        assert!(l4.nodes.iter().any(|n| matches!(
            &n.data,
            NodeData::ExternalService(es) if es.protocol == EndpointProtocol::Message && es.target == "localhost:9092"
        )));
        assert!(!l4.nodes.iter().any(|n| matches!(n.data, NodeData::Topic(_))));
        assert!(l4.nodes.iter().any(|n| matches!(
            &n.data,
            NodeData::Cache(c) if c.engine == Some(CacheEngineKind::Distributed) && n.name == "SESSIONS_KV"
        )));
    }

    #[test]
    fn sql_sites_emit_clean_query_name_and_skip_create_proc_calls() {
        let ctx = SemanticFileContext {
            rel_path: "repo.cs",
            file_name: "repo.cs",
            source: None,
            project_key: "app",
            project_packages: &[],
            produced_packages: &[],
            is_test: false,
        };
        let mut sem = CachedFileSemantics::default();
        sem.sql_sites.push(CachedSqlSite {
            enclosing: LocalNodeIdx(0),
            operation: "SELECT".to_owned(),
            raw_sql: "SELECT id FROM users".to_owned(),
            line: 10,
        });
        sem.sql_sites.push(CachedSqlSite {
            enclosing: LocalNodeIdx(0),
            operation: "EXEC".to_owned(),
            raw_sql: "EXEC dbo.sp_RefreshCache".to_owned(),
            line: 20,
        });
        sem.sql_sites.push(CachedSqlSite {
            enclosing: LocalNodeIdx(0),
            operation: "CREATE".to_owned(),
            raw_sql: "CREATE PROCEDURE dbo.sp_Install AS BEGIN SELECT 1 END".to_owned(),
            line: 30,
        });
        let mut l4 = Layer4FilePayload::default();
        let mut hints = FileDbHints::default();
        apply_sql_sites(&ctx, &Layer3FilePayload::default(), &sem, &mut l4, &mut hints);

        assert!(l4.nodes.iter().any(|n| matches!(
            &n.data,
            NodeData::Query(q) if n.name == "SELECT Query" && q.operation == "SELECT"
        )));
        assert!(l4.nodes.iter().any(|n| matches!(
            &n.data,
            NodeData::Procedure(p) if n.id == "ws:proc:sp_refreshcache" && p.symbol == "sp_RefreshCache"
        )));
        assert!(!l4.nodes.iter().any(|n| n.id == "ws:proc:sp_install"));
    }

    #[test]
    fn sql_sites_preserve_newlines_for_line_comments_and_create_table_defines() {
        let ctx = SemanticFileContext {
            rel_path: "migrations/2_user.sql",
            file_name: "2_user.sql",
            source: None,
            project_key: "app",
            project_packages: &[],
            produced_packages: &[],
            is_test: false,
        };
        let mut sem = CachedFileSemantics::default();
        sem.sql_sites.push(CachedSqlSite {
            enclosing: LocalNodeIdx(0),
            operation: "CREATE".to_owned(),
            raw_sql: "-- Leading comment\ncreate table \"user\" (\n  user_id uuid primary key\n);".to_owned(),
            line: 1,
        });
        sem.sql_sites.push(CachedSqlSite {
            enclosing: LocalNodeIdx(0),
            operation: "SELECT".to_owned(),
            raw_sql: "select username -- inline hint\nfrom \"user\" join article on article.user_id = \"user\".user_id".to_owned(),
            line: 10,
        });
        let mut l4 = Layer4FilePayload::default();
        let mut hints = FileDbHints::default();
        apply_sql_sites(&ctx, &Layer3FilePayload::default(), &sem, &mut l4, &mut hints);

        assert!(l4.nodes.iter().any(|n| n.id == "tbl:user" && n.name == "user"));
        assert!(l4.nodes.iter().any(|n| n.id == "tbl:article" && n.name == "article"));
        assert!(l4.edges.iter().any(|e| e.kind == RelationshipKind::Defines));
        assert!(l4.edges.iter().any(|e| e.kind == RelationshipKind::ReadsFrom));
    }

    #[test]
    fn profile_for_language_normalizes_separators_and_case() {
        let reg = SemanticsRegistry::with_all_platforms();
        let p1 = reg.profile_for_language("csharp") as *const LanguageSemanticProfile;
        let p2 = reg.profile_for_language("C-Sharp") as *const LanguageSemanticProfile;
        assert_eq!(p1, p2);
    }

    #[test]
    fn filter_placeholder_topics_remaps_edges_and_unresolved_refs() {
        use crate::snapshot::Layer4UnresolvedRef;

        let mut l4 = Layer4FilePayload::default();
        // Index 0: placeholder Topic that will be pruned.
        l4.nodes.push(GraphNode::new(
            ids::topic_id("topic"),
            "topic",
            NodeData::Topic(TopicProps {
                channel: Some("topic".to_owned()),
                ..Default::default()
            }),
        ));
        // Index 1: real Topic that survives -> new index 0.
        l4.nodes.push(GraphNode::new(
            ids::topic_id("orders.created"),
            "orders.created",
            NodeData::Topic(TopicProps {
                channel: Some("orders.created".to_owned()),
                ..Default::default()
            }),
        ));
        // Index 2: ExternalService that survives -> new index 1.
        l4.nodes.push(GraphNode::new(
            ids::external_service_id("app", "https://api.stripe.com", 1),
            "api.stripe.com",
            NodeData::ExternalService(ExternalServiceProps {
                target: "https://api.stripe.com".to_owned(),
                ..Default::default()
            }),
        ));

        // Edge referencing pruned node 0 must be dropped.
        l4.edges.push(Layer4Edge {
            from: SnapshotNodeRef::Layer3(LocalNodeIdx(0)),
            to: SnapshotNodeRef::Layer4(0),
            kind: RelationshipKind::Publishes,
            data: EdgeData::None,
        });
        // Edges referencing surviving nodes 1 and 2 must be remapped to 0 and 1.
        l4.edges.push(Layer4Edge {
            from: SnapshotNodeRef::Layer3(LocalNodeIdx(0)),
            to: SnapshotNodeRef::Layer4(1),
            kind: RelationshipKind::Publishes,
            data: EdgeData::None,
        });
        l4.edges.push(Layer4Edge {
            from: SnapshotNodeRef::Layer4(1),
            to: SnapshotNodeRef::Layer4(2),
            kind: RelationshipKind::DependsOn,
            data: EdgeData::None,
        });
        // UnresolvedRef from pruned node 0 dropped; from surviving node 2 remapped to 1.
        l4.unresolved_refs.push(Layer4UnresolvedRef {
            source: SnapshotNodeRef::Layer4(0),
            kind: RelationshipKind::Calls,
            target_name: "dropped".to_owned(),
            receiver: None,
            line: Some(1),
        });
        l4.unresolved_refs.push(Layer4UnresolvedRef {
            source: SnapshotNodeRef::Layer4(2),
            kind: RelationshipKind::Calls,
            target_name: "charge".to_owned(),
            receiver: None,
            line: Some(2),
        });

        filter_placeholder_topics(&["topic".to_owned()], &mut l4);

        assert_eq!(l4.nodes.len(), 2);
        assert_eq!(l4.nodes[0].name, "orders.created");
        assert_eq!(l4.nodes[1].name, "api.stripe.com");
        assert_eq!(l4.edges.len(), 2);
        assert_eq!(l4.edges[0].to, SnapshotNodeRef::Layer4(0));
        assert_eq!(l4.edges[1].from, SnapshotNodeRef::Layer4(0));
        assert_eq!(l4.edges[1].to, SnapshotNodeRef::Layer4(1));
        assert_eq!(l4.unresolved_refs.len(), 1);
        assert_eq!(l4.unresolved_refs[0].source, SnapshotNodeRef::Layer4(1));
        assert_eq!(l4.unresolved_refs[0].target_name, "charge");
    }
}
