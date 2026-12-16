//! UI-ready `GraphDataDto` (`nodes[]`, `edges[]`, `metadata`) builders for `DomainMap`,
//! `BoundedContexts`, `Tiers`, `SystemContext`, and `/api/domain/architecture`.

use crate::routes::ServerContext;
use serde_json::{Value, json};

/// Options for `/api/view` and WS `GET_VIEW_REQUEST`.
#[derive(Debug, Clone, Default)]
pub struct ViewQueryOptions<'a> {
    pub view: &'a str,
    pub scope: Option<&'a str>,
    pub include_libs: bool,
    pub shared_databases_only: bool,
    pub clustered: Option<bool>,
    pub expanded_clusters: Vec<String>,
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
        },
    )
}

/// Dispatches all architecture projections matching C# `ServerRouteBuilderExtensions` & `WebSocketServerHandler`.
pub fn build_view_graph_with_opts(
    ctx: &ServerContext,
    opts: &ViewQueryOptions<'_>,
) -> Result<Value, String> {
    match parse_view_kind(opts.view) {
        ViewKind::ServiceFlow => crate::views_project::build_service_flow_dto(ctx, opts.scope),
        ViewKind::CallFlow => crate::views_project::build_call_flow_dto(ctx, opts.scope),
        ViewKind::Components => crate::views_project::build_component_view_dto(ctx, opts.scope),
        ViewKind::ProjectMap => crate::views_project::build_project_map_dto(ctx, opts.scope),
        ViewKind::ProjectDependencies => {
            crate::views_project::build_project_dependencies_dto(ctx, opts.scope, opts.include_libs)
        }
        ViewKind::Contexts => build_contexts_view_dto(ctx),
        ViewKind::Clusters => build_domain_map_dto_with_opts(
            ctx,
            opts.include_libs,
            opts.shared_databases_only,
            Some(true),
            &opts.expanded_clusters,
        ),
        ViewKind::Domain => build_domain_map_dto_with_opts(
            ctx,
            opts.include_libs,
            opts.shared_databases_only,
            opts.clustered,
            &opts.expanded_clusters,
        ),
        ViewKind::Tiers => crate::topology::build_system_context_or_tiers_json_with_opts(
            ctx,
            opts.include_libs,
            opts.shared_databases_only,
            false,
        ),
        ViewKind::DatabaseMap => crate::views_project::build_database_map_dto(
            ctx,
            opts.scope,
            opts.shared_databases_only,
        ),
        ViewKind::DataFlow => crate::views_project::build_data_flow_dto(ctx, opts.scope),
        ViewKind::Cicd => crate::views_infra::build_cicd_pipeline_map_dto(ctx, opts.scope),
        ViewKind::Infrastructure => {
            crate::views_infra::build_infrastructure_map_dto(ctx, opts.scope)
        }
        ViewKind::SystemContext => crate::topology::build_system_context_or_tiers_json_with_opts(
            ctx,
            opts.include_libs,
            opts.shared_databases_only,
            true,
        ),
    }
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
    let store = ctx.open_store()?;
    crate::cluster_projector::build_domain_or_clustered_json_with_parsers(
        &store,
        &ctx.workspace_root,
        include_libs,
        shared_databases_only,
        clustered,
        expanded_clusters,
        &ctx.parsers,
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
    crate::topology::build_system_context_or_tiers_json(ctx, include_libs, is_c1)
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


