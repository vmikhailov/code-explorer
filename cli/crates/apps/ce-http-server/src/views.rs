//! UI-ready `GraphDataDto` (`nodes[]`, `edges[]`, `metadata`) builders for `DomainMap`,
//! `BoundedContexts`, `Tiers`, `SystemContext`, and `/api/domain/architecture`.

use crate::routes::ServerContext;
use serde_json::{Map, Value, json};
use std::collections::{HashMap, HashSet};

/// Default visual node limit for graph-canvas projections (`0` = unlimited).
pub const DEFAULT_MAX_RENDER_NODES: usize = 300;
/// Default visual edge limit for graph-canvas projections (`0` = unlimited).
pub const DEFAULT_MAX_RENDER_EDGES: usize = 3000;

/// Optional server-side size limits for graph projections.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GraphSizeLimits {
    pub max_nodes: usize,
    pub max_edges: usize,
}

impl GraphSizeLimits {
    /// Resolves effective limits from optional query/WS parameters and `force` flag.
    /// Returns `None` when `force == true` or both limits are explicitly `0` (unlimited).
    pub fn resolve(
        max_nodes: Option<usize>,
        max_edges: Option<usize>,
        force: bool,
    ) -> Option<Self> {
        if force {
            return None;
        }
        let mn = max_nodes.unwrap_or(DEFAULT_MAX_RENDER_NODES);
        let me = max_edges.unwrap_or(DEFAULT_MAX_RENDER_EDGES);
        if mn == 0 && me == 0 {
            return None;
        }
        Some(Self {
            max_nodes: mn,
            max_edges: me,
        })
    }

    pub fn exceeds(&self, node_count: usize, edge_count: usize) -> bool {
        (self.max_nodes > 0 && node_count > self.max_nodes)
            || (self.max_edges > 0 && edge_count > self.max_edges)
    }

    pub fn exceeds_nodes(&self, node_count: usize) -> bool {
        self.max_nodes > 0 && node_count > self.max_nodes
    }

    pub fn format_reason(&self, node_count: usize, edge_count: Option<usize>) -> String {
        let nodes_over = self.max_nodes > 0 && node_count > self.max_nodes;
        let edges_over = edge_count.is_some_and(|e| self.max_edges > 0 && e > self.max_edges);
        match (nodes_over, edges_over, edge_count) {
            (true, true, Some(e)) => format!(
                "Graph has {node_count} nodes and {e} edges, exceeding visual limits ({} nodes / {} edges).",
                self.max_nodes, self.max_edges
            ),
            (true, _, Some(e)) => format!(
                "Graph has {node_count} nodes ({e} edges), exceeding the visual limit of {} nodes.",
                self.max_nodes
            ),
            (true, _, None) => format!(
                "Graph has {node_count} nodes, exceeding the visual limit of {} nodes.",
                self.max_nodes
            ),
            (false, true, Some(e)) => format!(
                "Graph has {e} edges ({node_count} nodes), exceeding the visual limit of {} edges.",
                self.max_edges
            ),
            _ => format!("Graph exceeds visual render limits ({node_count} nodes)."),
        }
    }
}

/// Builds a lightweight guarded `GraphDataDto` response without shipping giant node/edge arrays.
pub fn build_graph_too_large_dto(
    view: &str,
    graph_type: Option<&str>,
    total_nodes: usize,
    total_edges: Option<usize>,
    limits: GraphSizeLimits,
    mut extra_meta: Map<String, Value>,
) -> Value {
    extra_meta.insert("view".into(), json!(view));
    if let Some(gt) = graph_type {
        extra_meta.insert("graphType".into(), json!(gt));
    }
    extra_meta.insert("graphTooLarge".into(), json!("true"));
    extra_meta.insert("totalNodes".into(), json!(total_nodes.to_string()));
    if let Some(e) = total_edges {
        extra_meta.insert("totalEdges".into(), json!(e.to_string()));
    }
    extra_meta.insert("maxNodes".into(), json!(limits.max_nodes.to_string()));
    extra_meta.insert("maxEdges".into(), json!(limits.max_edges.to_string()));
    extra_meta.insert(
        "tooLargeReason".into(),
        json!(limits.format_reason(total_nodes, total_edges)),
    );
    json!({
        "nodes": [],
        "edges": [],
        "metadata": Value::Object(extra_meta)
    })
}

/// Checks a built `GraphDataDto` JSON against `limits` and, if exceeded, strips the
/// heavy `nodes`/`edges` arrays (plus heavy inline edge blobs) while preserving lightweight
/// metadata needed by the UI guard (scope lists, cluster hints, view identifiers).
pub fn apply_graph_size_guard(graph: Value, limits: Option<GraphSizeLimits>) -> Value {
    let Some(lim) = limits else {
        return graph;
    };
    let already_guarded = graph
        .get("metadata")
        .and_then(|m| m.get("graphTooLarge"))
        .and_then(Value::as_str)
        == Some("true");
    if already_guarded {
        return graph;
    }
    let node_count = graph
        .get("nodes")
        .and_then(Value::as_array)
        .map_or(0, Vec::len);
    let edge_count = graph
        .get("edges")
        .and_then(Value::as_array)
        .map_or(0, Vec::len);
    if !lim.exceeds(node_count, edge_count) {
        return graph;
    }

    let mut meta = graph
        .get("metadata")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    // Strip heavy serialized edge payloads so the guarded response stays tiny.
    meta.remove("call_edges_json");
    meta.insert("graphTooLarge".into(), json!("true"));
    meta.insert("totalNodes".into(), json!(node_count.to_string()));
    meta.insert("totalEdges".into(), json!(edge_count.to_string()));
    meta.insert("maxNodes".into(), json!(lim.max_nodes.to_string()));
    meta.insert("maxEdges".into(), json!(lim.max_edges.to_string()));
    meta.insert(
        "tooLargeReason".into(),
        json!(lim.format_reason(node_count, Some(edge_count))),
    );

    json!({
        "nodes": [],
        "edges": [],
        "metadata": Value::Object(meta)
    })
}

fn pluralize_category_kind(kind: &str) -> String {
    match ce_ontology::NodeKind::from_label(kind) {
        Some(ce_ontology::NodeKind::TestSuite) => "Tests".into(),
        Some(ce_ontology::NodeKind::ExternalService) => "External".into(),
        Some(ce_ontology::NodeKind::CliTool) => "CLI Tools".into(),
        Some(ce_ontology::NodeKind::Library) => "Libraries".into(),
        Some(ce_ontology::NodeKind::Type) => "Classes".into(),
        _ if kind.eq_ignore_ascii_case("CloudService") => "Cloud Services".into(),
        _ if kind.ends_with('s') => kind.to_string(),
        _ => format!("{kind}s"),
    }
}

/// Applies requested type hiding (`hidden_types`) and category grouping (`grouped_types`)
/// directly to a `GraphDataDto` JSON BEFORE `apply_graph_size_guard`, so grouping and type
/// filters actively reduce the graph size during server-side selection.
pub fn apply_type_visibility_and_grouping(
    mut graph: Value,
    hidden_types: &[String],
    grouped_types: &[String],
) -> Value {
    if hidden_types.is_empty() && grouped_types.is_empty() {
        return graph;
    }
    let already_guarded = graph
        .get("metadata")
        .and_then(|m| m.get("graphTooLarge"))
        .and_then(Value::as_str)
        == Some("true");
    if already_guarded {
        return graph;
    }

    let Some(nodes_arr) = graph.get("nodes").and_then(Value::as_array).cloned() else {
        return graph;
    };
    let edges_arr = graph
        .get("edges")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();

    let raw_node_count = nodes_arr.len();
    let raw_edge_count = edges_arr.len();

    let hidden_set: HashSet<String> = hidden_types
        .iter()
        .map(|s| s.trim().to_ascii_lowercase())
        .filter(|s| !s.is_empty())
        .collect();
    let grouped_set: HashSet<String> = grouped_types
        .iter()
        .map(|s| s.trim().to_ascii_lowercase())
        .filter(|s| !s.is_empty() && !hidden_set.contains(s))
        .collect();

    // Step 1: Filter hidden types (preserving explicit server cluster nodes),
    // and track hidden Topic nodes so Publisher -> HiddenTopic -> Subscriber can be contracted
    // into transitive messaging edges between visible services/domains/clusters.
    let mut surviving_nodes: Vec<Value> = Vec::with_capacity(nodes_arr.len());
    let mut surviving_ids: HashSet<String> = HashSet::with_capacity(nodes_arr.len());
    let mut hidden_topic_names: HashMap<String, String> = HashMap::new();
    for node in nodes_arr {
        let id = node
            .get("id")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let kind = node.get("kind").and_then(Value::as_str).unwrap_or("");
        let is_cluster = node
            .get("properties")
            .and_then(|p| p.get("is_cluster"))
            .and_then(Value::as_str)
            == Some("true");
        if !is_cluster && hidden_set.contains(&kind.to_ascii_lowercase()) {
            if kind.eq_ignore_ascii_case("topic") && !id.is_empty() {
                let tname = node
                    .get("displayName")
                    .or_else(|| node.get("name"))
                    .and_then(Value::as_str)
                    .unwrap_or(&id)
                    .to_string();
                hidden_topic_names.insert(id, tname);
            }
            continue;
        }
        if !id.is_empty() {
            surviving_ids.insert(id);
        }
        surviving_nodes.push(node);
    }

    // Step 2: Collapse >= 2 visible nodes of any kind in `grouped_set` into 1 category group node.
    let mut by_kind: HashMap<String, Vec<usize>> = HashMap::new();
    for (idx, node) in surviving_nodes.iter().enumerate() {
        let kind = node.get("kind").and_then(Value::as_str).unwrap_or("");
        let low = kind.to_ascii_lowercase();
        if !grouped_set.contains(&low) {
            continue;
        }
        let is_already_group = node
            .get("properties")
            .and_then(|p| p.get("is_cluster").or_else(|| p.get("is_group")))
            .and_then(Value::as_str)
            == Some("true");
        if is_already_group {
            continue;
        }
        by_kind.entry(low).or_default().push(idx);
    }

    let mut node_to_group: HashMap<String, String> = HashMap::new();
    let mut collapsed_indices: HashSet<usize> = HashSet::new();
    let mut synthesized_groups: Vec<Value> = Vec::new();

    for indices in by_kind.values() {
        if indices.len() < 2 {
            continue;
        }
        let first = &surviving_nodes[indices[0]];
        let canonical_kind = first
            .get("kind")
            .and_then(Value::as_str)
            .unwrap_or("Group")
            .to_string();
        let group_id = format!("group:kind:{canonical_kind}");
        let plural = pluralize_category_kind(&canonical_kind);
        let count = indices.len();
        let display_name = format!("{plural} ({count})");

        let mut min_tier: Option<i64> = None;
        for &idx in indices {
            collapsed_indices.insert(idx);
            let n = &surviving_nodes[idx];
            if let Some(id) = n.get("id").and_then(Value::as_str) {
                node_to_group.insert(id.to_string(), group_id.clone());
            }
            if let Some(t) = n
                .get("properties")
                .and_then(|p| p.get("tier").or_else(|| p.get("echelon_tier")))
                .and_then(|v| {
                    v.as_i64()
                        .or_else(|| v.as_str().and_then(|s| s.parse::<i64>().ok()))
                })
            {
                min_tier = Some(min_tier.map_or(t, |cur| cur.min(t)));
            }
        }

        let mut props = Map::new();
        props.insert("is_group".into(), json!("true"));
        props.insert("group_type".into(), json!("category"));
        props.insert("group_kind".into(), json!(canonical_kind));
        props.insert("member_count".into(), json!(count.to_string()));
        props.insert("server_grouped".into(), json!("true"));
        if let Some(t) = min_tier {
            props.insert("tier".into(), json!(t.to_string()));
        }

        synthesized_groups.push(json!({
            "id": group_id,
            "name": plural,
            "displayName": display_name,
            "kind": canonical_kind,
            "properties": Value::Object(props),
        }));
    }

    let mut final_nodes: Vec<Value> = surviving_nodes
        .into_iter()
        .enumerate()
        .filter(|(idx, _)| !collapsed_indices.contains(idx))
        .map(|(_, n)| n)
        .collect();
    final_nodes.extend(synthesized_groups);

    let final_node_ids: HashSet<String> = final_nodes
        .iter()
        .filter_map(|n| n.get("id").and_then(Value::as_str).map(str::to_owned))
        .collect();

    // Step 3: Rewrite edges through `node_to_group`, contract hidden Topic nodes into
    // transitive messaging edges, drop self-loops & other hidden endpoints, merge duplicates.
    let mut merged_edges: Vec<Value> = Vec::new();
    let mut edge_index: HashMap<(String, String, String), usize> = HashMap::new();
    let mut hidden_topic_pubs: HashMap<String, HashSet<String>> = HashMap::new();
    let mut hidden_topic_subs: HashMap<String, HashSet<String>> = HashMap::new();

    for mut edge in edges_arr {
        let Some(src_raw) = edge.get("source").and_then(Value::as_str).map(str::to_owned) else {
            continue;
        };
        let Some(tgt_raw) = edge.get("target").and_then(Value::as_str).map(str::to_owned) else {
            continue;
        };
        if !surviving_ids.contains(&src_raw) || !surviving_ids.contains(&tgt_raw) {
            if !hidden_topic_names.is_empty() {
                let kind_raw = edge.get("kind").and_then(Value::as_str).unwrap_or("");
                let rel_kind = ce_ontology::RelationshipKind::from_label(kind_raw);
                let is_pub_kind = matches!(
                    rel_kind,
                    Some(
                        ce_ontology::RelationshipKind::PublishesTo
                            | ce_ontology::RelationshipKind::Produces
                    )
                ) || kind_raw.to_ascii_uppercase().starts_with("PUBLISH");
                let is_sub_kind = matches!(
                    rel_kind,
                    Some(
                        ce_ontology::RelationshipKind::SubscribesTo
                            | ce_ontology::RelationshipKind::SubscribedBy
                            | ce_ontology::RelationshipKind::Consumes
                    )
                ) || kind_raw.to_ascii_uppercase().starts_with("SUBSCRIB");
                if hidden_topic_names.contains_key(&tgt_raw) && surviving_ids.contains(&src_raw) {
                    let eff_s = node_to_group.get(&src_raw).cloned().unwrap_or(src_raw);
                    if final_node_ids.contains(&eff_s) {
                        if is_sub_kind && !is_pub_kind {
                            hidden_topic_subs.entry(tgt_raw).or_default().insert(eff_s);
                        } else {
                            hidden_topic_pubs.entry(tgt_raw).or_default().insert(eff_s);
                        }
                    }
                } else if hidden_topic_names.contains_key(&src_raw) && surviving_ids.contains(&tgt_raw) {
                    let eff_t = node_to_group.get(&tgt_raw).cloned().unwrap_or(tgt_raw);
                    if final_node_ids.contains(&eff_t) {
                        if is_pub_kind && !is_sub_kind {
                            hidden_topic_pubs.entry(src_raw).or_default().insert(eff_t);
                        } else {
                            hidden_topic_subs.entry(src_raw).or_default().insert(eff_t);
                        }
                    }
                }
            }
            continue;
        }
        let eff_src = node_to_group
            .get(&src_raw)
            .cloned()
            .unwrap_or(src_raw);
        let eff_tgt = node_to_group
            .get(&tgt_raw)
            .cloned()
            .unwrap_or(tgt_raw);
        if eff_src == eff_tgt
            || !final_node_ids.contains(&eff_src)
            || !final_node_ids.contains(&eff_tgt)
        {
            continue;
        }
        let kind = edge
            .get("kind")
            .and_then(Value::as_str)
            .unwrap_or("CALLS")
            .to_string();
        let weight = edge
            .get("weight")
            .and_then(Value::as_u64)
            .or_else(|| edge.get("count").and_then(Value::as_u64))
            .unwrap_or(1);

        let key = (eff_src.clone(), eff_tgt.clone(), kind);
        if let Some(&pos) = edge_index.get(&key) {
            if let Some(obj) = merged_edges[pos].as_object_mut() {
                let prev = obj
                    .get("weight")
                    .and_then(Value::as_u64)
                    .or_else(|| obj.get("count").and_then(Value::as_u64))
                    .unwrap_or(1);
                let next = prev.saturating_add(weight);
                obj.insert("weight".into(), json!(next));
                if obj.contains_key("count") {
                    obj.insert("count".into(), json!(next));
                }
            }
        } else {
            if let Some(obj) = edge.as_object_mut() {
                obj.insert("source".into(), json!(eff_src));
                obj.insert("target".into(), json!(eff_tgt));
                obj.insert("weight".into(), json!(weight));
            }
            edge_index.insert(key, merged_edges.len());
            merged_edges.push(edge);
        }
    }

    // Step 3b: Contract hidden Topic nodes into transitive messaging edges (`Publisher -> Subscriber`)
    // so hiding Topics in Domain / Role / Flat views still surfaces cross-domain messaging links.
    if !hidden_topic_names.is_empty() {
        let mut transitive_msg: std::collections::BTreeMap<(String, String), Vec<String>> =
            std::collections::BTreeMap::new();
        for (topic_id, topic_name) in &hidden_topic_names {
            let (Some(pubs), Some(subs)) = (
                hidden_topic_pubs.get(topic_id),
                hidden_topic_subs.get(topic_id),
            ) else {
                continue;
            };
            for p in pubs {
                for s in subs {
                    if p == s || !final_node_ids.contains(p) || !final_node_ids.contains(s) {
                        continue;
                    }
                    let via_list = transitive_msg
                        .entry((p.clone(), s.clone()))
                        .or_default();
                    if !via_list.contains(topic_name) {
                        via_list.push(topic_name.clone());
                    }
                }
            }
        }
        for ((pub_id, sub_id), mut via_names) in transitive_msg {
            via_names.sort();
            let count = via_names.len() as u64;
            let label = if via_names.len() == 1 {
                format!("Topic: {}", via_names[0])
            } else {
                format!("Topics ({}): {}", via_names.len(), via_names.join(", "))
            };
            merged_edges.push(json!({
                "id": format!("transitive:msg:{pub_id}->{sub_id}"),
                "source": pub_id,
                "target": sub_id,
                "kind": "PUBLISHES_TO",
                "category": "messaging",
                "isTransitive": true,
                "isInferred": true,
                "weight": count,
                "properties": {
                    "label": label,
                    "callCount": count.to_string(),
                    "via": via_names.join(", "),
                }
            }));
        }
    }

    if let Some(obj) = graph.as_object_mut() {
        obj.insert("nodes".into(), Value::Array(final_nodes));
        obj.insert("edges".into(), Value::Array(merged_edges));
        let meta = obj
            .entry("metadata")
            .or_insert_with(|| Value::Object(Map::new()));
        if let Some(meta_obj) = meta.as_object_mut() {
            meta_obj.insert("rawTotalNodes".into(), json!(raw_node_count.to_string()));
            meta_obj.insert("rawTotalEdges".into(), json!(raw_edge_count.to_string()));
            if !hidden_types.is_empty() {
                meta_obj.insert("serverHiddenTypes".into(), json!(hidden_types.join(",")));
            }
            if !grouped_types.is_empty() {
                meta_obj.insert("serverGroupedTypes".into(), json!(grouped_types.join(",")));
            }
        }
    }

    graph
}

/// Options for `/api/view` and WS `GET_VIEW_REQUEST`.
#[derive(Debug, Clone, Default)]
pub struct ViewQueryOptions<'a> {
    pub view: &'a str,
    pub scope: Option<&'a str>,
    pub include_libs: bool,
    pub shared_databases_only: bool,
    pub clustered: Option<bool>,
    pub cluster_mode: Option<crate::cluster_projector::ClusterMode>,
    pub expanded_clusters: Vec<String>,
    pub max_nodes: Option<usize>,
    pub max_edges: Option<usize>,
    pub force: bool,
    pub hidden_types: Vec<String>,
    pub grouped_types: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Deserialize)]
#[serde(rename_all = "kebab-case")]
enum ViewKind {
    #[serde(alias = "serviceflow", alias = "flow", alias = "c2")]
    ServiceFlow,
    #[serde(alias = "callflow")]
    CallFlow,
    #[serde(alias = "c3-components")]
    Components,
    #[serde(
        alias = "projectmap",
        alias = "module-map",
        alias = "modulemap",
        alias = "project",
        alias = "modules",
        alias = "component",
        alias = "class-map",
        alias = "classmap",
        alias = "c3"
    )]
    ProjectMap,
    #[serde(alias = "projectdependencies")]
    ProjectDependencies,
    #[serde(
        alias = "boundedcontexts",
        alias = "contextmap",
        alias = "context-map",
        alias = "boundedcontext",
        alias = "bounded-context"
    )]
    Contexts,
    #[serde(alias = "cluster", alias = "clustered")]
    Clusters,
    #[serde(alias = "domainmap", alias = "domain-map", alias = "semantic")]
    Domain,
    #[serde(
        alias = "tiered",
        alias = "layers",
        alias = "layered",
        alias = "layer-dependencies",
        alias = "layerdependencies"
    )]
    Tiers,
    #[serde(alias = "databasemap")]
    DatabaseMap,
    #[serde(alias = "dataflow")]
    DataFlow,
    #[serde(alias = "ci-cd", alias = "pipelines", alias = "pipeline-map")]
    Cicd,
    #[serde(alias = "infra", alias = "deployment", alias = "deployment-map")]
    Infrastructure,
    SystemContext,
}

fn parse_view_kind(raw: &str) -> ViewKind {
    let norm = raw.trim().to_ascii_lowercase();
    serde_json::from_value(Value::String(norm)).unwrap_or(ViewKind::SystemContext)
}

/// Default `includeLibraries` behavior matching C# `ServerRouteBuilderExtensions` / `WebSocketServerHandler`.
pub fn default_include_libraries(view: &str, is_websocket: bool) -> bool {
    match parse_view_kind(view) {
        ViewKind::Tiers | ViewKind::Clusters => true,
        ViewKind::Domain => is_websocket,
        _ => false,
    }
}

/// Backward-compatible helper for callers passing `(view, scope, include_libs)`.
pub fn build_view_graph_dto(
    ctx: &ServerContext,
    view: &str,
    scope: Option<&str>,
    include_libs: bool,
) -> Result<Value, String> {
    build_view_graph_with_opts(
        ctx,
        &ViewQueryOptions {
            view,
            scope,
            include_libs,
            shared_databases_only: false,
            clustered: None,
            cluster_mode: None,
            expanded_clusters: Vec::new(),
            max_nodes: None,
            max_edges: None,
            force: false,
            hidden_types: Vec::new(),
            grouped_types: Vec::new(),
        },
    )
}

/// Dispatches all architecture projections matching C# `ServerRouteBuilderExtensions` & `WebSocketServerHandler`.
pub fn build_view_graph_with_opts(
    ctx: &ServerContext,
    opts: &ViewQueryOptions<'_>,
) -> Result<Value, String> {
    let view_kind = parse_view_kind(opts.view);
    let limits = GraphSizeLimits::resolve(opts.max_nodes, opts.max_edges, opts.force);
    // LayeredArchitectureView (Tiers) is a collapsible DOM card stack rather than a force/orbital
    // graph canvas, so it is exempt from the default canvas limit unless the caller explicitly passes limits.
    let effective_limits = if matches!(view_kind, ViewKind::Tiers)
        && opts.max_nodes.is_none()
        && opts.max_edges.is_none()
    {
        None
    } else {
        limits
    };

    let has_server_type_transforms =
        !opts.hidden_types.is_empty() || !opts.grouped_types.is_empty();
    let inner_limits = if has_server_type_transforms {
        None
    } else {
        effective_limits
    };

    let raw = match view_kind {
        ViewKind::ServiceFlow => crate::views_project::build_service_flow_dto(ctx, opts.scope)?,
        ViewKind::CallFlow => crate::views_project::build_call_flow_dto(ctx, opts.scope)?,
        ViewKind::Components => crate::views_project::build_component_view_dto(ctx, opts.scope)?,
        ViewKind::ProjectMap => crate::views_project::build_project_map_dto(ctx, opts.scope)?,
        ViewKind::ProjectDependencies => {
            let g = crate::views_project::build_project_dependencies_dto_with_limits(
                ctx,
                opts.scope,
                opts.include_libs,
                inner_limits,
            )?;
            let g = apply_type_visibility_and_grouping(g, &opts.hidden_types, &opts.grouped_types);
            return Ok(apply_graph_size_guard(g, effective_limits));
        }
        ViewKind::Contexts => build_contexts_view_dto(ctx)?,
        ViewKind::Clusters => {
            let mode = opts
                .cluster_mode
                .or(Some(crate::cluster_projector::ClusterMode::Role));
            let g = build_domain_map_dto_with_mode(
                ctx,
                opts.include_libs,
                opts.shared_databases_only,
                mode,
                &opts.expanded_clusters,
                inner_limits,
            )?;
            let g = apply_type_visibility_and_grouping(g, &opts.hidden_types, &opts.grouped_types);
            return Ok(apply_graph_size_guard(g, effective_limits));
        }
        ViewKind::Domain => {
            let mode = opts.cluster_mode.or_else(|| {
                opts.clustered.map(|c| {
                    if c {
                        crate::cluster_projector::ClusterMode::Role
                    } else {
                        crate::cluster_projector::ClusterMode::Off
                    }
                })
            });
            let g = build_domain_map_dto_with_mode(
                ctx,
                opts.include_libs,
                opts.shared_databases_only,
                mode,
                &opts.expanded_clusters,
                inner_limits,
            )?;
            let g = apply_type_visibility_and_grouping(g, &opts.hidden_types, &opts.grouped_types);
            return Ok(apply_graph_size_guard(g, effective_limits));
        }
        ViewKind::Tiers => crate::topology::build_system_context_or_tiers_json_with_opts(
            ctx,
            opts.include_libs,
            opts.shared_databases_only,
            false,
        )?,
        ViewKind::DatabaseMap => crate::views_project::build_database_map_dto(
            ctx,
            opts.scope,
            opts.shared_databases_only,
        )?,
        ViewKind::DataFlow => crate::views_project::build_data_flow_dto(ctx, opts.scope)?,
        ViewKind::Cicd => crate::views_infra::build_cicd_pipeline_map_dto(ctx, opts.scope)?,
        ViewKind::Infrastructure => {
            crate::views_infra::build_infrastructure_map_dto(ctx, opts.scope)?
        }
        ViewKind::SystemContext => crate::topology::build_system_context_or_tiers_json_with_opts(
            ctx,
            opts.include_libs,
            opts.shared_databases_only,
            true,
        )?,
    };

    let transformed =
        apply_type_visibility_and_grouping(raw, &opts.hidden_types, &opts.grouped_types);
    Ok(apply_graph_size_guard(transformed, effective_limits))
}

/// Builds `DomainMap` (both flat and `clustered=true` with optional `expanded_clusters`,
/// auto-clustering when `clustered` is `None` and `raw_entity_count >= 22 && cluster_count >= 2`).
pub fn build_domain_map_dto(
    ctx: &ServerContext,
    include_libs: bool,
    clustered: Option<bool>,
    expanded_clusters: &[String],
) -> Result<Value, String> {
    build_domain_map_dto_with_opts(ctx, include_libs, false, clustered, expanded_clusters)
}

/// Builds `DomainMap` with `shared_databases_only`.
pub fn build_domain_map_dto_with_opts(
    ctx: &ServerContext,
    include_libs: bool,
    shared_databases_only: bool,
    clustered: Option<bool>,
    expanded_clusters: &[String],
) -> Result<Value, String> {
    build_domain_map_dto_with_limits(
        ctx,
        include_libs,
        shared_databases_only,
        clustered,
        expanded_clusters,
        None,
    )
}

/// Builds `DomainMap` / `Clusters` using explicit 3-way `ClusterMode` (`off | role | domain`).
pub fn build_domain_map_dto_with_mode(
    ctx: &ServerContext,
    include_libs: bool,
    shared_databases_only: bool,
    cluster_mode: Option<crate::cluster_projector::ClusterMode>,
    expanded_clusters: &[String],
    limits: Option<GraphSizeLimits>,
) -> Result<Value, String> {
    let store = ctx.open_store()?;
    crate::cluster_projector::build_domain_or_clustered_json_with_mode(
        &store,
        &ctx.workspace_root,
        include_libs,
        shared_databases_only,
        cluster_mode,
        expanded_clusters,
        &ctx.parsers,
        limits,
    )
}

/// Builds `DomainMap` / `Clusters` using split query paths and optional size limits.
pub fn build_domain_map_dto_with_limits(
    ctx: &ServerContext,
    include_libs: bool,
    shared_databases_only: bool,
    clustered: Option<bool>,
    expanded_clusters: &[String],
    limits: Option<GraphSizeLimits>,
) -> Result<Value, String> {
    let store = ctx.open_store()?;
    crate::cluster_projector::build_domain_or_clustered_json_with_limits(
        &store,
        &ctx.workspace_root,
        include_libs,
        shared_databases_only,
        clustered,
        expanded_clusters,
        &ctx.parsers,
        limits,
    )
}

/// Builds `BoundedContexts` graph (`view=contexts`).
pub fn build_contexts_view_dto(ctx: &ServerContext) -> Result<Value, String> {
    let bc_map = crate::ontology_api::build_bounded_contexts_dto(ctx)?;
    let empty_arr = Vec::new();
    let contexts = bc_map
        .get("contexts")
        .and_then(Value::as_array)
        .unwrap_or(&empty_arr);
    let domains = bc_map
        .get("domains")
        .and_then(Value::as_array)
        .unwrap_or(&empty_arr);
    let interactions = bc_map
        .get("interactions")
        .and_then(Value::as_array)
        .unwrap_or(&empty_arr);

    let nodes: Vec<Value> = contexts
        .iter()
        .map(|c| {
            let id = c.get("id").and_then(Value::as_str).unwrap_or("context:core");
            let name = c.get("name").and_then(Value::as_str).unwrap_or("Core");
            let disp = c.get("displayName").and_then(Value::as_str).unwrap_or(name);
            json!({
                "id": id,
                "kind": "BoundedContext",
                "name": name,
                "displayName": disp,
                "properties": {
                    "displayTag": ":BoundedContext",
                    "domain": name,
                    "displayName": disp,
                    "domainId": c.get("domainId").and_then(Value::as_str).unwrap_or(""),
                    "domainName": c.get("domainName").and_then(Value::as_str).unwrap_or(""),
                    "domainType": c.get("domainType").and_then(Value::as_str).unwrap_or("Core"),
                    "summary": c.get("summary").and_then(Value::as_str).unwrap_or(""),
                    "fileCount": c.get("fileCount").and_then(Value::as_u64).unwrap_or(1).to_string(),
                    "pureCount": "0",
                    "purity": "0.0",
                    "entities": crate::ontology_api::dotnet_json_str_array(c.get("targetEntities")),
                    "capabilities": crate::ontology_api::dotnet_json_str_array(c.get("capabilities")),
                    "events": crate::ontology_api::dotnet_json_str_array(c.get("emittedEvents")),
                    "handledEvents": crate::ontology_api::dotnet_json_str_array(c.get("handledEvents")),
                    "layers": "{}",
                    "patterns": "{}",
                    "operations": "{}",
                    "projects": crate::ontology_api::dotnet_json_str_array(c.get("projects")),
                    "files": "[]",
                    "bgColor": c.get("bgColor").and_then(Value::as_str).unwrap_or("#4f46e5"),
                    "borderColor": c.get("borderColor").and_then(Value::as_str).unwrap_or("#4338ca"),
                    "size": c.get("size").and_then(Value::as_u64).unwrap_or(81).to_string()
                }
            })
        })
        .collect();

    let edges: Vec<Value> = interactions
        .iter()
        .enumerate()
        .map(|(i, e)| {
            let s = e
                .get("sourceContextId")
                .and_then(Value::as_str)
                .unwrap_or("");
            let t = e
                .get("targetContextId")
                .and_then(Value::as_str)
                .unwrap_or("");
            json!({
                "id": format!("ctx:e:{i}"),
                "source": s,
                "target": t,
                "kind": "DEPENDS_ON",
                "category": "library",
                "properties": { "category": "library", "count": "1" }
            })
        })
        .collect();

    let domains_dotnet_json = {
        use crate::ontology_api::{dotnet_json_str, dotnet_json_str_array};
        let items: Vec<String> = domains
            .iter()
            .map(|d| {
                format!(
                    "{{\"id\":{},\"name\":{},\"displayName\":{},\"domainType\":{},\"description\":{},\"icon\":{},\"boundedContextIds\":{},\"totalFiles\":{},\"totalEntities\":{}}}",
                    dotnet_json_str(d.get("id").and_then(Value::as_str).unwrap_or("")),
                    dotnet_json_str(d.get("name").and_then(Value::as_str).unwrap_or("")),
                    dotnet_json_str(d.get("displayName").and_then(Value::as_str).unwrap_or("")),
                    dotnet_json_str(d.get("domainType").and_then(Value::as_str).unwrap_or("Core")),
                    dotnet_json_str(d.get("description").and_then(Value::as_str).unwrap_or("")),
                    dotnet_json_str(d.get("icon").and_then(Value::as_str).unwrap_or("")),
                    dotnet_json_str_array(d.get("boundedContextIds")),
                    d.get("totalFiles").and_then(Value::as_u64).unwrap_or(0),
                    d.get("totalEntities").and_then(Value::as_u64).unwrap_or(0),
                )
            })
            .collect();
        format!("[{}]", items.join(","))
    };

    Ok(json!({
        "nodes": nodes,
        "edges": edges,
        "metadata": {
            "view": "BoundedContexts",
            "level": "BoundedContexts",
            "graphType": "contexts",
            "hasIntents": "false",
            "totalContexts": nodes.len().to_string(),
            "totalDomains": domains.len().to_string(),
            "domains": domains_dotnet_json,
            "totalIntents": "0",
            "totalPureDomains": "0"
        }
    }))
}

/// Builds `Tiers` (`is_c1 = false`) or `SystemContext` (`is_c1 = true`, `/api/architecture`, `c1`).
pub fn build_tiers_or_c1_dto(
    ctx: &ServerContext,
    include_libs: bool,
    is_c1: bool,
) -> Result<Value, String> {
    build_tiers_or_c1_dto_with_limits(ctx, include_libs, is_c1, None)
}

/// Builds `Tiers` or `SystemContext` with optional graph size guard limits.
pub fn build_tiers_or_c1_dto_with_limits(
    ctx: &ServerContext,
    include_libs: bool,
    is_c1: bool,
    limits: Option<GraphSizeLimits>,
) -> Result<Value, String> {
    let graph = crate::topology::build_system_context_or_tiers_json(ctx, include_libs, is_c1)?;
    Ok(apply_graph_size_guard(graph, limits))
}

/// Builds `GET /api/domain/architecture`: `{ nodes, edges, stats }`.
pub fn build_domain_architecture_dto(
    ctx: &ServerContext,
    include_libs: bool,
) -> Result<Value, String> {
    let store = ctx.open_store()?;
    let arch = crate::topology::build_domain_architecture(&store, &ctx.workspace_root, include_libs)?;
    let nodes: Vec<Value> = arch
        .nodes
        .into_iter()
        .map(|n| {
            let projects: Vec<Value> = n
                .projects
                .into_iter()
                .map(|p| {
                    let mut pobj = serde_json::Map::new();
                    pobj.insert("id".into(), json!(p.id));
                    pobj.insert("name".into(), json!(p.name));
                    pobj.insert("kind".into(), json!(p.kind));
                    if let Some(r) = p.role {
                        pobj.insert("role".into(), json!(r));
                    }
                    if let Some(pr) = p.primary_role {
                        pobj.insert("primaryRole".into(), json!(pr));
                    }
                    pobj.insert("secondaryRoles".into(), json!(p.secondary_roles));
                    if let Some(fp) = p.file_path {
                        pobj.insert("filePath".into(), json!(fp));
                    }
                    pobj.insert("isLibrary".into(), json!(p.is_library));
                    Value::Object(pobj)
                })
                .collect();

            let mut obj = serde_json::Map::new();
            obj.insert("id".into(), json!(n.id));
            obj.insert("name".into(), json!(n.name));
            obj.insert("displayName".into(), json!(n.display_name));
            if let Some(d) = n.domain {
                obj.insert("domain".into(), json!(d));
            }
            if let Some(dd) = n.domain_display_name {
                obj.insert("domainDisplayName".into(), json!(dd));
            }
            obj.insert("kind".into(), json!(n.kind));
            if let Some(pr) = n.primary_role {
                obj.insert("primaryRole".into(), json!(pr));
            }
            if let Some(sr) = n.secondary_roles {
                obj.insert("secondaryRoles".into(), json!(sr));
            }
            obj.insert("displayTag".into(), json!(n.display_tag));
            obj.insert("zone".into(), json!(n.zone));
            obj.insert("bgColor".into(), json!(n.bg_color));
            obj.insert("borderColor".into(), json!(n.border_color));
            obj.insert("size".into(), json!(n.size));
            if let Some(fw) = n.framework {
                obj.insert("framework".into(), json!(fw));
            }
            if let Some(lang) = n.language {
                obj.insert("language".into(), json!(lang));
            }
            if let Some(fp) = n.primary_file_path {
                obj.insert("primaryFilePath".into(), json!(fp));
            }
            obj.insert("properties".into(), json!(n.props));
            obj.insert("projects".into(), Value::Array(projects));
            obj.insert("inboundCallsCount".into(), json!(n.inbound_calls_count));
            obj.insert("outboundCallsCount".into(), json!(n.outbound_calls_count));
            obj.insert("dbCount".into(), json!(n.db_count));
            obj.insert("messagingCount".into(), json!(n.messaging_count));
            Value::Object(obj)
        })
        .collect();

    let edges: Vec<Value> = arch
        .edges
        .into_iter()
        .map(|e| {
            let mut obj = serde_json::Map::new();
            obj.insert("id".into(), json!(e.id));
            obj.insert("source".into(), json!(e.source));
            obj.insert("target".into(), json!(e.target));
            obj.insert("category".into(), json!(e.category));
            obj.insert("label".into(), json!(e.label));
            obj.insert("count".into(), json!(e.count));
            if e.is_transitive {
                obj.insert("isTransitive".into(), json!(true));
            }
            if e.is_inferred {
                obj.insert("isInferred".into(), json!(true));
            }
            Value::Object(obj)
        })
        .collect();

    let st = arch.stats;
    Ok(json!({
        "nodes": nodes,
        "edges": edges,
        "stats": {
            "services": st.services,
            "libraries": st.libraries,
            "cliTools": st.cli_tools,
            "workers": st.workers,
            "databases": st.databases,
            "topics": st.topics,
            "external": st.external,
            "ingress": st.ingress,
            "serviceCalls": st.service_calls,
            "messages": st.messages,
            "totalDomains": st.total_domains
        }
    }))
}


