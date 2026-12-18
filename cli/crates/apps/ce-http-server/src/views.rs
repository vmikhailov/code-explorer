//! UI-ready `GraphDataDto` (`nodes[]`, `edges[]`, `metadata`) builders for `DomainMap`,
//! `BoundedContexts`, `Tiers`, `SystemContext`, and `/api/domain/architecture`.

use crate::routes::ServerContext;
use serde_json::{Map, Value, json};

/// Default visual node limit for graph-canvas projections (`0` = unlimited).
pub const DEFAULT_MAX_RENDER_NODES: usize = 150;
/// Default visual edge limit for graph-canvas projections (`0` = unlimited).
pub const DEFAULT_MAX_RENDER_EDGES: usize = 1500;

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

/// Options for `/api/view` and WS `GET_VIEW_REQUEST`.
#[derive(Debug, Clone, Default)]
pub struct ViewQueryOptions<'a> {
    pub view: &'a str,
    pub scope: Option<&'a str>,
    pub include_libs: bool,
    pub shared_databases_only: bool,
    pub clustered: Option<bool>,
    pub expanded_clusters: Vec<String>,
    pub max_nodes: Option<usize>,
    pub max_edges: Option<usize>,
    pub force: bool,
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
            expanded_clusters: Vec::new(),
            max_nodes: None,
            max_edges: None,
            force: false,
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

    let raw = match view_kind {
        ViewKind::ServiceFlow => crate::views_project::build_service_flow_dto(ctx, opts.scope)?,
        ViewKind::CallFlow => crate::views_project::build_call_flow_dto(ctx, opts.scope)?,
        ViewKind::Components => crate::views_project::build_component_view_dto(ctx, opts.scope)?,
        ViewKind::ProjectMap => crate::views_project::build_project_map_dto(ctx, opts.scope)?,
        ViewKind::ProjectDependencies => {
            return crate::views_project::build_project_dependencies_dto_with_limits(
                ctx,
                opts.scope,
                opts.include_libs,
                effective_limits,
            );
        }
        ViewKind::Contexts => build_contexts_view_dto(ctx)?,
        ViewKind::Clusters => {
            return build_domain_map_dto_with_limits(
                ctx,
                opts.include_libs,
                opts.shared_databases_only,
                Some(true),
                &opts.expanded_clusters,
                effective_limits,
            );
        }
        ViewKind::Domain => {
            return build_domain_map_dto_with_limits(
                ctx,
                opts.include_libs,
                opts.shared_databases_only,
                opts.clustered,
                &opts.expanded_clusters,
                effective_limits,
            );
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

    Ok(apply_graph_size_guard(raw, effective_limits))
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


