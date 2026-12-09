//! Pure UAST-only language semantics contracts and declarative rules (zero `tree-sitter`, zero `std::fs`).
//!
//! Designed to be lifted directly into a standalone `ce-semantics` crate once platform
//! parser crates finish migrating.

use std::sync::Arc;

use ce_ontology::{
    BrokerKind, CacheEngineKind, CallLiteralRole, DatabaseEngineKind, EdgeData, EndpointProtocol,
    EndpointProps, EndpointVerb, EntryPointProps, ExternalServiceProps, FunctionKind, GraphNode,
    NodeData, ParameterNature, QueryProps, RelationshipKind, TableProps, TargetRefKind, TopicProps,
};
use ce_parser_sdk::ParserId;
use ce_uast::enricher::ScopeAnalysisProfile;
use ce_uast::{NodeId, UastArena};
use rustc_hash::FxHashMap;

use crate::graph::scratch::FileDbHints;
use crate::ids::{self, normalize_route, sha256_hex};
use crate::snapshot::{
    CachedFileSemantics, Layer3FilePayload, Layer4Edge, Layer4FilePayload, LocalNodeIdx,
    LocalRouteMount, SnapshotNodeRef,
};

/// Bump whenever declarative Layer 4 semantics behavior changes to invalidate cached L4 payloads.
pub const SEMANTICS_VERSION: &str = "v2.1";

/// Declarative per-language semantic vocabulary consumed by `extract.rs` and Layer 5 passes.
#[derive(Debug, Clone, Copy, Default)]
pub struct LanguageSemanticProfile {
    pub test_annotations: &'static [&'static str],
    pub transaction_methods: &'static [&'static str],
    pub transaction_annotations: &'static [&'static str],
    pub cache_read_methods: &'static [&'static str],
    pub cache_write_methods: &'static [&'static str],
    pub cache_invalidate_methods: &'static [&'static str],
    pub auth_annotations: &'static [&'static str],
    pub job_annotations: &'static [&'static str],
    pub cqrs_publish_methods: &'static [&'static str],
    pub cqrs_handler_bases: &'static [&'static str],
    pub db_context_bases: &'static [&'static str],
    pub entity_set_wrappers: &'static [&'static str],
    pub sql_sink_methods: &'static [&'static str],
    pub http_client_methods: &'static [&'static str],
    pub route_mount_methods: &'static [&'static str],
    pub global_prefix_methods: &'static [&'static str],
}

impl LanguageSemanticProfile {
    pub const EMPTY: Self = Self {
        test_annotations: ce_semantics::typed_bridge::default_vocab::TEST_ANNOTATIONS,
        transaction_methods: ce_semantics::typed_bridge::default_vocab::TRANSACTION_METHODS,
        transaction_annotations: ce_semantics::typed_bridge::default_vocab::TRANSACTION_ANNOTATIONS,
        cache_read_methods: ce_semantics::typed_bridge::default_vocab::CACHE_READ_METHODS,
        cache_write_methods: ce_semantics::typed_bridge::default_vocab::CACHE_WRITE_METHODS,
        cache_invalidate_methods: ce_semantics::typed_bridge::default_vocab::CACHE_INVALIDATE_METHODS,
        auth_annotations: ce_semantics::typed_bridge::default_vocab::AUTH_ANNOTATIONS,
        job_annotations: ce_semantics::typed_bridge::default_vocab::JOB_ANNOTATIONS,
        cqrs_publish_methods: ce_semantics::typed_bridge::default_vocab::CQRS_PUBLISH_METHODS,
        cqrs_handler_bases: ce_semantics::typed_bridge::default_vocab::CQRS_HANDLER_BASES,
        db_context_bases: ce_semantics::typed_bridge::default_vocab::DB_CONTEXT_BASES,
        entity_set_wrappers: ce_semantics::typed_bridge::default_vocab::ENTITY_SET_WRAPPERS,
        sql_sink_methods: ce_semantics::typed_bridge::default_vocab::SQL_SINK_METHODS,
        http_client_methods: ce_semantics::typed_bridge::default_vocab::HTTP_CLIENT_METHODS,
        route_mount_methods: ce_semantics::typed_bridge::default_vocab::ROUTE_MOUNT_METHODS,
        global_prefix_methods: ce_semantics::typed_bridge::default_vocab::GLOBAL_PREFIX_METHODS,
    };
}

/// Read-only context supplied to Layer 4 enrichment and optional UAST-only hooks.
pub struct SemanticFileContext<'a> {
    pub rel_path: &'a str,
    pub file_name: &'a str,
    pub source: Option<&'a str>,
    pub project_key: &'a str,
    pub project_packages: &'a [String],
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
        self.by_lang_lower.insert(normalize_lang_key(id.0), profile);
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

    let mut db_hints = FileDbHints {
        imports: sem.imports.clone(),
        ..Default::default()
    };

    apply_top_level_entrypoint(ctx, l3, sem, &mut l4);
    apply_decorator_endpoints(ctx, sem, semantics.extension_rules(), &mut l4);
    apply_entity_set_tables(ctx, sem, profile, &mut l4, &mut db_hints);
    apply_sql_sites(ctx, sem, &mut l4, &mut db_hints);
    apply_call_semantics(ctx, sem, profile, semantics.extension_rules(), &mut l4, &mut db_hints);
    apply_config_kv_semantics(ctx, l3, &mut l4);

    if db_hints.has_entity
        || db_hints.has_sql_literal
        || db_hints.has_sql_call
        || !db_hints.declared_schemas.is_empty()
        || !db_hints.sql_schemas.is_empty()
    {
        l4.db_hints = Some(db_hints);
    }

    semantics.apply_uast_hook(arena, root, ctx, l3, &mut l4);
    l4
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
    if ctx.is_test {
        return;
    }
    for node in &l3.nodes {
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
            if matches!(
                short,
                "Route" | "RequestMapping" | "Controller" | "RestController" | "Path" | "RoutePrefix"
            ) && let Some(raw) = dec.args.first().and_then(|a| a.string_value.as_deref())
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
        let norm = normalize_route(prefix, method_route);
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

fn apply_entity_set_tables(
    ctx: &SemanticFileContext<'_>,
    sem: &CachedFileSemantics,
    profile: &LanguageSemanticProfile,
    l4: &mut Layer4FilePayload,
    db_hints: &mut FileDbHints,
) {
    for mt in &sem.member_types {
        if let Some(inner) = unwrap_generic_wrapper(&mt.type_raw, profile.entity_set_wrappers) {
            let table_name = if mt.member_name.is_empty() {
                inner
            } else {
                mt.member_name.as_str()
            };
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
                data: EdgeData::None,
            });
            db_hints.has_entity = true;
        }
    }
}

fn apply_sql_sites(
    ctx: &SemanticFileContext<'_>,
    sem: &CachedFileSemantics,
    l4: &mut Layer4FilePayload,
    db_hints: &mut FileDbHints,
) {
    for sql in &sem.sql_sites {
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
        l4.edges.push(Layer4Edge {
            from: SnapshotNodeRef::Layer3(sql.enclosing),
            to: SnapshotNodeRef::Layer4(q_idx),
            kind: RelationshipKind::QueriesDb,
            data: EdgeData::None,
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
            l4.edges.push(Layer4Edge {
                from: SnapshotNodeRef::Layer3(sql.enclosing),
                to: SnapshotNodeRef::Layer4(t_idx),
                kind: op.rel_kind,
                data: EdgeData::None,
            });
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
            && let Some(prefix) = call.args[0].string_value.as_deref()
            && prefix.starts_with('/')
        {
            l4.route_mounts.push(LocalRouteMount {
                target_hint: call.args[1].raw.trim().to_owned(),
                prefix: prefix.to_owned(),
            });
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
            && (target.starts_with("http://") || target.starts_with("https://"))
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
                        target_kind: if target.contains('{') {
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
                data: EdgeData::None,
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
            if let Some(raw) = call.args.get(route_arg).and_then(|a| a.string_value.as_deref()) {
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
                        }),
                    )
                    .with_path(ctx.rel_path)
                    .with_file_path(ctx.rel_path),
                );
                l4.edges.push(Layer4Edge {
                    from: SnapshotNodeRef::Layer4(idx),
                    to: SnapshotNodeRef::Layer3(call.enclosing),
                    kind: RelationshipKind::ExposedBy,
                    data: EdgeData::None,
                });
            }
        }
        CallSemanticAction::ExternalCall {
            verb,
            protocol,
            target_arg,
        } => {
            if let Some(target) = call.args.get(target_arg).and_then(|a| a.string_value.as_deref()) {
                let ext_id = ids::external_service_id(ctx.project_key, target, call.line);
                let idx = push_l4_node(
                    l4,
                    GraphNode::new(
                        ext_id,
                        target,
                        NodeData::ExternalService(ExternalServiceProps {
                            protocol,
                            http_method: verb,
                            target: target.to_owned(),
                            target_kind: if target.contains('{') {
                                TargetRefKind::TemplateExpr
                            } else if target.starts_with('/') {
                                TargetRefKind::RelativeRoute
                            } else {
                                TargetRefKind::Concrete
                            },
                            service_name: extract_host(target),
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
                    data: EdgeData::None,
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
                            target_kind: if ch.contains('{') {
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
                    data: EdgeData::None,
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
                            target_kind: if ch.contains('{') {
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
                    data: EdgeData::None,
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
                data: EdgeData::None,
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
                data: EdgeData::None,
            });
        }
    }
}

/// Pure UAST-based config enrichment (operates on `l3.config_kv` extracted from JSON/YAML/TOML/XML UAST — zero `std::fs`).
fn apply_config_kv_semantics(
    ctx: &SemanticFileContext<'_>,
    l3: &Layer3FilePayload,
    l4: &mut Layer4FilePayload,
) {
    for entry in &l3.config_kv {
        if let Some(node) = ce_semantics::typed_bridge::classify_config_kv_entry(
            ctx.project_key,
            ctx.rel_path,
            &entry.key,
            &entry.value,
            entry.line,
        ) {
            let idx = push_l4_node(l4, node);
            l4.edges.push(Layer4Edge {
                from: SnapshotNodeRef::File,
                to: SnapshotNodeRef::Layer4(idx),
                kind: RelationshipKind::Configures,
                data: EdgeData::None,
            });
        }
    }
}

fn short_attr_name(raw: &str) -> &str {
    let tail = raw.rsplit(['.', ':', '/']).next().unwrap_or(raw).trim();
    tail.strip_suffix("Attribute").unwrap_or(tail)
}

fn unwrap_generic_wrapper<'a>(type_raw: &'a str, wrappers: &[&str]) -> Option<&'a str> {
    let trimmed = type_raw.trim();
    let (head, rest) = trimmed.split_once('<')?;
    let inner = rest.strip_suffix('>')?.trim();
    let short_head = head.rsplit(['.', ':']).next().unwrap_or(head).trim();
    if wrappers.iter().any(|w| w.eq_ignore_ascii_case(short_head)) && !inner.is_empty() {
        Some(inner.split(',').next().unwrap_or(inner).trim())
    } else {
        None
    }
}

fn infer_http_verb_from_method(method: &str) -> Option<EndpointVerb> {
    let low = method.to_ascii_lowercase();
    if low.starts_with("get") {
        Some(EndpointVerb::Get)
    } else if low.starts_with("post") {
        Some(EndpointVerb::Post)
    } else if low.starts_with("put") {
        Some(EndpointVerb::Put)
    } else if low.starts_with("delete") {
        Some(EndpointVerb::Delete)
    } else if low.starts_with("patch") {
        Some(EndpointVerb::Patch)
    } else {
        None
    }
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
        apply_sql_sites(&ctx, &sem, &mut l4, &mut hints);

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
        apply_sql_sites(&ctx, &sem, &mut l4, &mut hints);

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
}
