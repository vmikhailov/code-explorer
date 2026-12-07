//! UI-ready `GraphDataDto` (`nodes[]`, `edges[]`, `metadata`) builders for `DomainMap`,
//! `BoundedContexts`, `Tiers`, `SystemContext`, and `/api/domain/architecture`.

use crate::evidence::{parse_props_obj, strip_ui_prefix};
use crate::ontology_api::humanize_title;
use crate::routes::ServerContext;
use ce_analysis::AnalysisService;
use ce_ontology::{
    NodeKind, PROJECT_AND_WORKLOAD_KINDS, RelationshipKind, decode_node_kind, decode_rel_kind,
    node_kinds_in_sql, rel_kinds_in_sql,
};
use ce_storage::GraphStore;
use serde_json::{Map, Value, json};
use std::collections::{BTreeMap, HashMap, HashSet};

/// Options for `/api/view` and WS `GET_VIEW_REQUEST`.
#[derive(Debug, Clone, Default)]
pub struct ViewQueryOptions<'a> {
    pub view: &'a str,
    pub scope: Option<&'a str>,
    pub include_libs: bool,
    pub clustered: Option<bool>,
    pub expanded_clusters: Vec<String>,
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
    let v = opts.view.trim().to_ascii_lowercase();
    match v.as_str() {
        "serviceflow" | "service-flow" | "flow" | "c2" => {
            crate::views_project::build_service_flow_dto(ctx, opts.scope)
        }
        "projectmap" | "project-map" | "module-map" | "modulemap" | "project" | "modules"
        | "component" | "class-map" | "classmap" | "c3" => {
            crate::views_project::build_project_map_dto(ctx, opts.scope)
        }
        "projectdependencies" | "project-dependencies" => {
            crate::views_project::build_project_dependencies_dto(ctx, opts.scope, opts.include_libs)
        }
        "contexts" | "boundedcontexts" | "contextmap" | "context-map" | "boundedcontext"
        | "bounded-context" => build_contexts_view_dto(ctx),
        "clusters" | "cluster" | "clustered" => {
            build_domain_map_dto(ctx, true, true, &opts.expanded_clusters)
        }
        "domain" | "domainmap" | "domain-map" | "semantic" => build_domain_map_dto(
            ctx,
            opts.include_libs,
            opts.clustered.unwrap_or(false),
            &opts.expanded_clusters,
        ),
        "tiers" | "tiered" | "layers" | "layered" | "layer-dependencies"
        | "layerdependencies" => build_tiers_or_c1_dto(ctx, true, false),
        "databasemap" | "database-map" | "dataflow" | "data-flow" => {
            build_tiers_or_c1_dto(ctx, true, true)
        }
        _ => build_tiers_or_c1_dto(ctx, opts.include_libs, true),
    }
}

/// Builds `DomainMap` (both flat and `clustered=true` with optional `expanded_clusters`).
pub fn build_domain_map_dto(
    ctx: &ServerContext,
    include_libs: bool,
    clustered: bool,
    expanded_clusters: &[String],
) -> Result<Value, String> {
    let store = ctx.open_store()?;
    let svc = AnalysisService::new(&store);
    let cluster_report = svc
        .partition_workspace_clusters(None, 1.0, 0.15, None)
        .ok();
    let domains_cfg = crate::mutations::load_domains_config(&ctx.workspace_root);
    let overrides = domains_cfg.get("overrides").and_then(Value::as_object);

    let mut unit_domain: HashMap<String, String> = HashMap::new();
    if let Some(ref rep) = cluster_report {
        for cl in &rep.clusters {
            for m in &cl.members {
                unit_domain.insert(m.to_ascii_lowercase(), cl.name.clone());
            }
        }
    }
    if let Some(ov) = overrides {
        for (k, v) in ov {
            if let Some(dom) = v.as_str().filter(|s| !s.is_empty()) {
                unit_domain.insert(strip_ui_prefix(k).to_ascii_lowercase(), dom.to_owned());
            }
        }
    }

    let units = load_semantic_units(&store, include_libs);
    let raw_entity_count = units
        .iter()
        .filter(|u| matches!(u.kind.as_str(), "Service" | "Library" | "App" | "Worker" | "CliTool"))
        .count();
    let cluster_count = cluster_report
        .as_ref()
        .map_or(1, |r| r.clusters.len().max(1));

    if clustered {
        let expanded_set: HashSet<String> = expanded_clusters
            .iter()
            .map(|s| s.trim().to_ascii_lowercase())
            .filter(|s| !s.is_empty())
            .collect();
        return Ok(build_clustered_domain_graph(
            &units,
            &store,
            &unit_domain,
            &expanded_set,
            raw_entity_count,
            cluster_count,
        ));
    }

    let mut nid_to_ui_id: HashMap<i64, (String, String)> = HashMap::new();
    let mut abstract_db_ids: HashSet<String> = HashSet::new();
    let mut orm_db_ids: HashSet<String> = HashSet::new();
    let mut nodes: Vec<Value> = Vec::new();
    for u in &units {
        let ui_id = domain_ui_id(&u.id, &u.kind, &u.name);
        if u.is_abstract_db {
            abstract_db_ids.insert(ui_id.clone());
        }
        if u.is_orm_db {
            orm_db_ids.insert(ui_id.clone());
        }
        let dom = unit_domain
            .get(&u.name.to_ascii_lowercase())
            .cloned()
            .unwrap_or_default();
        let dom_disp = if dom.is_empty() {
            String::new()
        } else {
            humanize_title(&dom)
        };
        let (tag, zone, bg, border, sz, ent_type, is_lib) = domain_visual_style(&u.kind);
        insert_unit_nids(&mut nid_to_ui_id, u, &ui_id, &u.kind);

        let mut node_obj = json!({
            "id": ui_id,
            "kind": u.kind,
            "name": u.display_name,
            "displayName": u.display_name,
            "properties": {
                "displayTag": tag,
                "zone": zone,
                "bgColor": bg,
                "borderColor": border,
                "size": sz,
                "inboundCalls": "0",
                "outboundCalls": "0",
                "dbCount": "0",
                "messagingCount": "0",
                "framework": u.framework,
                "language": u.language,
                "entity_type": ent_type,
                "role": u.kind,
                "is_library": is_lib,
                "domain": dom,
                "domainDisplayName": dom_disp
            }
        });
        if !u.file_path.is_empty() {
            node_obj["filePath"] = json!(u.file_path);
        }
        nodes.push(node_obj);
    }

    let edges = load_lifted_edges(&store, &nid_to_ui_id, &abstract_db_ids, &orm_db_ids, true);
    prune_orphans_and_populate_counts(&mut nodes, &edges);
    Ok(json!({
        "nodes": nodes,
        "edges": edges,
        "metadata": {
            "view": "DomainMap",
            "level": "DomainMap",
            "graphType": "architecture",
            "isClustered": "false",
            "autoClusterEligible": (raw_entity_count >= 12).to_string(),
            "totalRawEntities": raw_entity_count.to_string(),
            "clusterCount": cluster_count.to_string()
        }
    }))
}

fn build_clustered_domain_graph(
    units: &[SemanticUnit],
    store: &GraphStore,
    unit_domain: &HashMap<String, String>,
    expanded_set: &HashSet<String>,
    raw_entity_count: usize,
    cluster_count: usize,
) -> Value {
    let mut grouped: BTreeMap<String, Vec<&SemanticUnit>> = BTreeMap::new();
    let mut standalone: Vec<&SemanticUnit> = Vec::new();
    for u in units {
        if matches!(u.kind.as_str(), "Service" | "Library" | "App" | "Worker" | "CliTool") {
            let dom = unit_domain
                .get(&u.name.to_ascii_lowercase())
                .cloned()
                .unwrap_or_else(|| u.name.to_ascii_lowercase());
            if expanded_set.contains(&dom.to_ascii_lowercase()) {
                standalone.push(u);
            } else {
                grouped.entry(dom).or_default().push(u);
            }
        }
    }

    let mut nodes: Vec<Value> = Vec::new();
    let mut nid_to_cluster_ui: HashMap<i64, (String, String)> = HashMap::new();

    for (dom, members) in &grouped {
        let slug = dom.to_ascii_lowercase().replace(' ', "-");
        let cid = format!("cluster:{slug}");
        let disp = humanize_title(dom);
        let preview: Vec<Value> = members
            .iter()
            .map(|m| {
                json!({
                    "id": domain_ui_id(&m.id, &m.kind, &m.name),
                    "name": m.raw_name,
                    "kind": m.kind,
                    "filePath": m.file_path
                })
            })
            .collect();
        for m in members {
            insert_unit_nids(&mut nid_to_cluster_ui, m, &cid, "Service");
        }
        let first_fp = members.first().map_or("", |m| m.file_path.as_str());
        let first_lang = members.first().map_or("", |m| m.language.as_str());
        let mut cnode = json!({
            "id": cid,
            "kind": "Service",
            "name": slug,
            "displayName": format!("{disp} ({})", members.len()),
            "properties": {
                "is_cluster": "true",
                "cluster_id": slug,
                "cluster_kind": "ServiceCluster",
                "unit_count": members.len().to_string(),
                "project_count": members.len().to_string(),
                "member_count": members.len().to_string(),
                "sub_cluster_count": "0",
                "private_db_count": "0",
                "private_topic_count": "0",
                "private_ext_count": "0",
                "members_preview_json": serde_json::to_string(&preview).unwrap_or_else(|_| "[]".to_owned()),
                "domain": slug,
                "domainDisplayName": disp,
                "displayTag": "CLU",
                "zone": "service",
                "bgColor": "#4f46e5",
                "borderColor": "#312e81",
                "size": "66",
                "language": first_lang,
                "role": "Cluster",
                "is_library": "false",
                "tier": "1",
                "tier_reason": format!("Automatic ServiceCluster ({} units)", members.len()),
                "inboundCalls": "0",
                "outboundCalls": "0"
            }
        });
        if !first_fp.is_empty() {
            cnode["filePath"] = json!(first_fp);
        }
        nodes.push(cnode);
    }

    for u in standalone {
        let ui_id = domain_ui_id(&u.id, &u.kind, &u.name);
        let (tag, zone, bg, border, sz, ent_type, is_lib) = domain_visual_style(&u.kind);
        insert_unit_nids(&mut nid_to_cluster_ui, u, &ui_id, &u.kind);
        let mut nobj = json!({
            "id": ui_id,
            "kind": u.kind,
            "name": u.display_name,
            "displayName": u.display_name,
            "properties": {
                "displayTag": tag,
                "zone": zone,
                "bgColor": bg,
                "borderColor": border,
                "size": sz,
                "entity_type": ent_type,
                "role": u.kind,
                "is_library": is_lib
            }
        });
        if !u.file_path.is_empty() {
            nobj["filePath"] = json!(u.file_path);
        }
        nodes.push(nobj);
    }

    let empty_set = HashSet::new();
    let edges = load_lifted_edges(store, &nid_to_cluster_ui, &empty_set, &empty_set, true);
    let exp_joined = {
        let mut v: Vec<&str> = expanded_set.iter().map(String::as_str).collect();
        v.sort_unstable();
        v.join(",")
    };
    json!({
        "nodes": nodes,
        "edges": edges,
        "metadata": {
            "view": "DomainMap",
            "level": "Clusters",
            "graphType": "architecture",
            "isClustered": "true",
            "autoClusterEligible": (raw_entity_count >= 12).to_string(),
            "totalRawEntities": raw_entity_count.to_string(),
            "clusterCount": cluster_count.to_string(),
            "expandedClusters": exp_joined
        }
    })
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
                    "entities": serde_json::to_string(c.get("targetEntities").unwrap_or(&json!([]))).unwrap_or_else(|_| "[]".to_owned()),
                    "capabilities": serde_json::to_string(c.get("capabilities").unwrap_or(&json!([]))).unwrap_or_else(|_| "[]".to_owned()),
                    "events": "[]",
                    "handledEvents": "[]",
                    "layers": "{}",
                    "patterns": "{}",
                    "operations": "{}",
                    "projects": serde_json::to_string(c.get("projects").unwrap_or(&json!([]))).unwrap_or_else(|_| "[]".to_owned()),
                    "files": "[]",
                    "bgColor": "#4f46e5",
                    "borderColor": "#4338ca",
                    "size": "81"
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
            "domains": serde_json::to_string(domains).unwrap_or_else(|_| "[]".to_owned()),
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
    let store = ctx.open_store()?;
    let domains_cfg = crate::mutations::load_domains_config(&ctx.workspace_root);
    let overrides = domains_cfg.get("overrides").and_then(Value::as_object);
    let mut units = load_semantic_units(&store, include_libs || !is_c1);

    if !is_c1 {
        let pkg_rows = store
            .execute_sql(
                &format!(
                    "SELECT nid, id, coalesce(name, id), json(properties) FROM nodes WHERE kind = {} LIMIT 80;",
                    NodeKind::Package.id()
                ),
                &BTreeMap::new(),
            )
            .map(|r| r.rows)
            .unwrap_or_default();
        for r in pkg_rows {
            let nid = r.first().and_then(Value::as_i64).unwrap_or(0);
            let id = r.get(1).and_then(Value::as_str).unwrap_or("").to_owned();
            let name = r.get(2).and_then(Value::as_str).unwrap_or(&id).to_owned();
            let props = parse_props_obj(r.get(3));
            let ver = props.get("version").and_then(Value::as_str).unwrap_or("");
            let disp = if ver.is_empty() {
                name.clone()
            } else {
                format!("{name}@{ver}")
            };
                units.push(SemanticUnit {
                    nid,
                    extra_nids: Vec::new(),
                    id,
                    kind: "Package".to_owned(),
                    name,
                    raw_name: disp.clone(),
                    display_name: disp,
                    file_path: String::new(),
                    language: String::new(),
                    framework: String::new(),
                    is_abstract_db: false,
                    is_orm_db: false,
                });
        }
    }

    let mut all_projects: Vec<String> = Vec::new();
    let mut project_paths = Map::new();
    for u in &units {
        if matches!(u.kind.as_str(), "Service" | "Library" | "App" | "Worker" | "CliTool") {
            let low = u.name.to_ascii_lowercase();
            if !all_projects.contains(&low) {
                all_projects.push(low.clone());
            }
            if !u.file_path.is_empty() {
                project_paths.insert(low, json!(u.file_path));
            }
        }
    }
    all_projects.sort();

    let mut nid_to_ui: HashMap<i64, (String, String)> = HashMap::new();
    let mut abstract_db_ids: HashSet<String> = HashSet::new();
    let mut orm_db_ids: HashSet<String> = HashSet::new();
    let mut nodes: Vec<Value> = Vec::new();
    for u in &units {
        let ui_id = if u.kind == "Database" {
            u.id.replacen("workspace:db:", "ws:db:", 1)
        } else {
            u.id.clone()
        };
        if u.is_abstract_db {
            abstract_db_ids.insert(ui_id.clone());
        }
        if u.is_orm_db {
            orm_db_ids.insert(ui_id.clone());
        }
        let (layer_id, layer_name, layer_color, layer_order) = tier_meta_for_kind(&u.kind);
        let (tag, zone, bg, border, sz, _, _) = domain_visual_style(&u.kind);
        let is_lib = matches!(u.kind.as_str(), "Library" | "Package");
        let ov_dom = overrides.and_then(|ov| {
            ov.get(&u.raw_name)
                .or_else(|| ov.get(&u.name))
                .and_then(Value::as_str)
        });
        let dom = ov_dom
            .map(str::to_owned)
            .unwrap_or_else(|| humanize_title(&u.name).replace(' ', ""));
        let dom_disp = ov_dom
            .map(humanize_title)
            .unwrap_or_else(|| humanize_title(&u.name));

        insert_unit_nids(&mut nid_to_ui, u, &ui_id, &u.kind);
        let mut node_obj = json!({
            "id": ui_id,
            "kind": u.kind,
            "name": u.display_name,
            "displayName": u.display_name,
            "properties": {
                "displayTag": tag,
                "zone": zone,
                "bgColor": bg,
                "borderColor": border,
                "size": sz,
                "framework": u.framework,
                "project_type": u.language,
                "language": u.language,
                "role": u.kind,
                "primary_role": u.kind,
                "is_library": is_lib.to_string(),
                "layer": layer_id,
                "layerId": layer_id,
                "layerName": layer_name,
                "layerOrder": layer_order,
                "layerColor": layer_color,
                "raw_name": u.raw_name,
                "clean_name": u.name.to_ascii_lowercase(),
                "name": u.display_name,
                "path": u.file_path,
                "entity_type": u.kind.to_ascii_lowercase(),
                "domain": dom,
                "domainDisplayName": dom_disp
            }
        });
        if !u.file_path.is_empty() {
            node_obj["filePath"] = json!(u.file_path);
        }
        nodes.push(node_obj);
    }

    let edges = load_lifted_edges(&store, &nid_to_ui, &abstract_db_ids, &orm_db_ids, false);
    prune_orphans_and_populate_counts(&mut nodes, &edges);
    let (view_label, level_label, graph_type) = if is_c1 {
        ("SystemContext", "C1", "architecture")
    } else {
        ("Tiers", "Tiers", "tiers")
    };

    Ok(json!({
        "nodes": nodes,
        "edges": edges,
        "metadata": {
            "allProjects": serde_json::to_string(&all_projects).unwrap_or_else(|_| "[]".to_owned()),
            "projectPaths": serde_json::to_string(&project_paths).unwrap_or_else(|_| "{}".to_owned()),
            "view": view_label,
            "level": level_label,
            "graphType": graph_type
        }
    }))
}

/// Builds `GET /api/domain/architecture`: `{ nodes, edges, stats }`.
pub fn build_domain_architecture_dto(
    ctx: &ServerContext,
    include_libs: bool,
) -> Result<Value, String> {
    let store = ctx.open_store()?;
    let units = load_semantic_units(&store, include_libs);
    let mut services = 0usize;
    let mut libraries = 0usize;
    let mut cli_tools = 0usize;
    let mut workers = 0usize;
    let mut databases = 0usize;
    let mut topics = 0usize;
    let mut external = 0usize;

    let mut nid_to_ui = HashMap::new();
    let mut abstract_db_ids = HashSet::new();
    let mut orm_db_ids = HashSet::new();
    let mut nodes = Vec::with_capacity(units.len());
    for u in &units {
        let ui_id = domain_ui_id(&u.id, &u.kind, &u.name);
        if u.is_abstract_db {
            abstract_db_ids.insert(ui_id.clone());
        }
        if u.is_orm_db {
            orm_db_ids.insert(ui_id.clone());
        }
        let (tag, zone, bg, border, sz_str, _, is_lib) = domain_visual_style(&u.kind);
        let sz = sz_str.parse::<i64>().unwrap_or(48);
        insert_unit_nids(&mut nid_to_ui, u, &ui_id, &u.kind);
        let projects = if matches!(
            u.kind.as_str(),
            "Service" | "Library" | "App" | "Worker" | "CliTool"
        ) {
            vec![json!({
                "id": u.id,
                "name": u.display_name,
                "kind": u.kind,
                "filePath": u.file_path,
                "role": u.kind,
                "primaryRole": u.kind,
                "secondaryRoles": [],
                "isLibrary": is_lib == "true"
            })]
        } else {
            Vec::new()
        };
        let mut dom_node = json!({
            "id": ui_id,
            "name": u.display_name,
            "displayName": u.display_name,
            "kind": u.kind,
            "primaryRole": u.kind,
            "displayTag": tag,
            "zone": zone,
            "bgColor": bg,
            "borderColor": border,
            "size": sz,
            "language": u.language,
            "primaryFilePath": u.file_path,
            "properties": {
                "role": u.kind,
                "language": u.language,
                "path": u.file_path
            },
            "projects": projects,
            "inboundCallsCount": 0,
            "outboundCallsCount": 0,
            "dbCount": 0,
            "messagingCount": 0
        });
        if !u.framework.is_empty() {
            dom_node["framework"] = json!(u.framework);
        }
        nodes.push(dom_node);
    }

    let raw_edges = load_lifted_edges(&store, &nid_to_ui, &abstract_db_ids, &orm_db_ids, true);
    prune_orphans_and_populate_counts(&mut nodes, &raw_edges);
    for n in &nodes {
        match n.get("kind").and_then(Value::as_str).unwrap_or("") {
            "Library" => libraries += 1,
            "CliTool" => cli_tools += 1,
            "Worker" => workers += 1,
            "Database" => databases += 1,
            "Topic" => topics += 1,
            "ExternalService" | "CloudService" => external += 1,
            _ => services += 1,
        }
    }
    let edges: Vec<Value> = raw_edges
        .into_iter()
        .map(|e| {
            json!({
                "id": e.get("id").and_then(Value::as_str).unwrap_or(""),
                "source": e.get("source").and_then(Value::as_str).unwrap_or(""),
                "target": e.get("target").and_then(Value::as_str).unwrap_or(""),
                "category": e.get("category").and_then(Value::as_str).unwrap_or("library"),
                "label": e.get("kind").and_then(Value::as_str).unwrap_or("DEPENDS_ON"),
                "count": 1,
                "isInferred": true
            })
        })
        .collect();
    let ep_cnt = store
        .execute_sql(
            &format!(
                "SELECT count(*) FROM nodes WHERE kind = {};",
                NodeKind::Endpoint.id()
            ),
            &BTreeMap::new(),
        )
        .ok()
        .and_then(|r| r.rows.first().and_then(|row| row.first()).and_then(Value::as_i64))
        .unwrap_or(0)
        .max(0) as usize;

    Ok(json!({
        "nodes": nodes,
        "edges": edges,
        "stats": {
            "services": services,
            "libraries": libraries,
            "cliTools": cli_tools,
            "workers": workers,
            "databases": databases,
            "topics": topics,
            "external": external,
            "ingress": ep_cnt,
            "serviceCalls": edges.len(),
            "messages": topics,
            "totalDomains": services.max(1)
        }
    }))
}

#[derive(Debug, Clone)]
struct SemanticUnit {
    nid: i64,
    extra_nids: Vec<i64>,
    id: String,
    kind: String,
    name: String,
    raw_name: String,
    display_name: String,
    file_path: String,
    language: String,
    framework: String,
    is_abstract_db: bool,
    is_orm_db: bool,
}

fn insert_unit_nids(
    map: &mut HashMap<i64, (String, String)>,
    u: &SemanticUnit,
    ui_id: &str,
    kind: &str,
) {
    let val = (ui_id.to_owned(), kind.to_owned());
    map.insert(u.nid, val.clone());
    for &extra in &u.extra_nids {
        map.insert(extra, val.clone());
    }
}

fn is_orm_engine_name(engine: &str) -> bool {
    matches!(
        engine.to_ascii_lowercase().as_str(),
        "typeorm"
            | "sequelize"
            | "prisma"
            | "hibernate"
            | "efcore"
            | "entityframework"
            | "dapper"
            | "drizzle"
            | "knex"
            | "mikroorm"
            | "sqlalchemy"
            | "gorm"
            | "activerecord"
    )
}

fn is_internal_or_invalid_topic(id: &str, raw_name: &str, props: &Map<String, Value>) -> bool {
    let broker = props
        .get("broker_type")
        .or_else(|| props.get("broker"))
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_ascii_lowercase();
    if matches!(
        broker.as_str(),
        "mediatr" | "in-memory" | "inmemory" | "eventemitter" | "socketio" | "socket.io"
    ) {
        return true;
    }
    let id_low = id.to_ascii_lowercase();
    if id_low.contains(":mediatr:")
        || id_low.contains(":in-memory:")
        || id_low.contains(":eventemitter:")
        || id_low.contains(":socketio:")
    {
        return true;
    }
    let is_internal = props
        .get("is_internal")
        .is_some_and(|v| v.as_bool() == Some(true) || v.as_str() == Some("true"))
        || props
            .get("scope")
            .and_then(Value::as_str)
            .is_some_and(|s| s.eq_ignore_ascii_case("internal"));
    if is_internal {
        return true;
    }
    let cfg_key = props
        .get("config_key")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_ascii_lowercase();
    cfg_key.ends_with("_project_id")
        || cfg_key.ends_with(":project_id")
        || cfg_key.ends_with("_project")
        || cfg_key.ends_with(":project")
        || cfg_key.ends_with("_region")
        || cfg_key.ends_with("_credentials")
        || raw_name.eq_ignore_ascii_case("google-project-id")
}

fn canonicalize_db_identity(
    raw_id: &str,
    raw_name: &str,
    props: &Map<String, Value>,
) -> Option<(String, String, bool, bool)> {
    let cfg_key = props
        .get("config_key")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_ascii_lowercase();
    if cfg_key == "image" || cfg_key.ends_with(":image") {
        return None;
    }

    let db_type = props
        .get("db_type")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .unwrap_or("relational");
    let engine = props
        .get("engine")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .or_else(|| raw_name.split_once('.').map(|(e, _)| e))
        .unwrap_or(raw_name);

    let raw_schema = props
        .get("schema")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| {
            raw_name
                .split_once('.')
                .map_or(raw_name, |(_, after)| after)
        });

    let eng_prefix = format!("{}.", engine.to_ascii_lowercase());
    let mut clean_schema = raw_schema.trim();
    while clean_schema.len() > eng_prefix.len()
        && clean_schema[..eng_prefix.len()].eq_ignore_ascii_case(&eng_prefix)
    {
        clean_schema = &clean_schema[eng_prefix.len()..];
    }

    let is_orm = is_orm_engine_name(engine);
    let is_abstract = clean_schema.is_empty()
        || clean_schema.eq_ignore_ascii_case(engine)
        || is_orm
        || raw_id.ends_with(&format!(
            ":{}:{}",
            engine.to_ascii_lowercase(),
            engine.to_ascii_lowercase()
        ));

    let canon_schema = if clean_schema.is_empty() || clean_schema.eq_ignore_ascii_case(engine) {
        engine.to_ascii_lowercase()
    } else {
        clean_schema.to_ascii_lowercase()
    };
    let canon_id = format!(
        "ws:db:{}:{}:{}",
        db_type.to_ascii_lowercase(),
        engine.to_ascii_lowercase(),
        canon_schema
    );
    let disp_name = if clean_schema.is_empty() || clean_schema.eq_ignore_ascii_case(engine) {
        engine.to_owned()
    } else {
        format!("{engine}.{clean_schema}")
    };
    Some((canon_id, disp_name, is_abstract, is_orm))
}

fn load_semantic_units(store: &GraphStore, include_libs: bool) -> Vec<SemanticUnit> {
    let empty = BTreeMap::new();
    let mut kinds = vec![
        NodeKind::Service,
        NodeKind::App,
        NodeKind::Worker,
        NodeKind::CliTool,
        NodeKind::Database,
        NodeKind::Topic,
        NodeKind::ExternalService,
        NodeKind::CloudService,
    ];
    if include_libs {
        kinds.push(NodeKind::Library);
        kinds.push(NodeKind::SharedLibrary);
    }
    let rows = store
        .execute_sql(
            &format!(
                "SELECT nid, id, kind, coalesce(name, id), coalesce(path, file_path, ''), json(properties) \
                 FROM nodes WHERE kind IN ({}) ORDER BY kind ASC, lower(coalesce(name, id)) ASC;",
                node_kinds_in_sql(&kinds)
            ),
            &empty,
        )
        .map(|r| r.rows)
        .unwrap_or_default();

    let mut units: Vec<SemanticUnit> = Vec::new();
    let mut db_index_by_canon_id: HashMap<String, usize> = HashMap::new();
    let mut topic_index_by_name: HashMap<String, usize> = HashMap::new();
    let mut has_workload = false;

    for r in rows {
        let nid = r.first().and_then(Value::as_i64).unwrap_or(0);
        let raw_id = r.get(1).and_then(Value::as_str).unwrap_or("").to_owned();
        let mut kstr = decode_node_kind(r.get(2).and_then(Value::as_i64).unwrap_or(0) as i32)
            .unwrap_or("Service")
            .to_owned();
        if kstr == "SharedLibrary" {
            kstr = "Library".to_owned();
        }
        if matches!(
            kstr.as_str(),
            "Service" | "Library" | "App" | "Worker" | "CliTool"
        ) {
            has_workload = true;
        }
        let raw_name = r.get(3).and_then(Value::as_str).unwrap_or(&raw_id).to_owned();
        let fp = r.get(4).and_then(Value::as_str).unwrap_or("").to_owned();
        let props = parse_props_obj(r.get(5));

        if kstr == "Topic" {
            if is_internal_or_invalid_topic(&raw_id, &raw_name, &props) {
                continue;
            }
            let broker = props
                .get("broker")
                .or_else(|| props.get("broker_type"))
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_owned();
            let topic_key = raw_name.trim().to_ascii_lowercase();
            if let Some(&existing_idx) = topic_index_by_name.get(&topic_key) {
                let existing = &mut units[existing_idx];
                let existing_is_generic = existing.framework.is_empty()
                    || existing.framework.eq_ignore_ascii_case("queue")
                    || existing.id.contains(":queue:");
                let new_is_specific =
                    !broker.is_empty() && !broker.eq_ignore_ascii_case("queue");
                existing.extra_nids.push(nid);
                if existing_is_generic && new_is_specific {
                    existing.id = raw_id;
                    existing.framework = broker;
                }
                continue;
            }
            let idx = units.len();
            topic_index_by_name.insert(topic_key, idx);
            units.push(SemanticUnit {
                nid,
                extra_nids: Vec::new(),
                id: raw_id,
                kind: kstr,
                name: raw_name.clone(),
                raw_name: raw_name.clone(),
                display_name: raw_name,
                file_path: fp,
                language: String::new(),
                framework: broker,
                is_abstract_db: false,
                is_orm_db: false,
            });
            continue;
        }

        if kstr == "Database" {
            let Some((canon_id, disp_name, is_abstract_db, is_orm_db)) =
                canonicalize_db_identity(&raw_id, &raw_name, &props)
            else {
                continue;
            };
            if let Some(&existing_idx) = db_index_by_canon_id.get(&canon_id) {
                let existing = &mut units[existing_idx];
                existing.extra_nids.push(nid);
                if existing.file_path.is_empty() && !fp.is_empty() {
                    existing.file_path = fp;
                }
                continue;
            }
            let idx = units.len();
            db_index_by_canon_id.insert(canon_id.clone(), idx);
            units.push(SemanticUnit {
                nid,
                extra_nids: Vec::new(),
                id: canon_id,
                kind: kstr,
                name: disp_name.clone(),
                raw_name,
                display_name: disp_name,
                file_path: fp,
                language: String::new(),
                framework: props
                    .get("engine")
                    .or_else(|| props.get("db_type"))
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_owned(),
                is_abstract_db,
                is_orm_db,
            });
            continue;
        }

        if kstr == "ExternalService"
            && (raw_id.starts_with("ws:es:http-route:")
                || raw_id.starts_with("ws:es:fetch-route:")
                || raw_id.starts_with("ws:es:http-symbol:")
                || raw_name.starts_with("http-route:")
                || raw_name.starts_with("fetch-route:")
                || raw_name.starts_with("http-symbol:"))
        {
            continue;
        }

        let disp = if matches!(kstr.as_str(), "ExternalService" | "CloudService") {
            raw_name.clone()
        } else {
            raw_name.to_ascii_lowercase()
        };
        units.push(SemanticUnit {
            nid,
            extra_nids: Vec::new(),
            id: raw_id,
            kind: kstr,
            name: disp.clone(),
            raw_name,
            display_name: disp,
            file_path: fp,
            language: props
                .get("language")
                .or_else(|| props.get("project_type"))
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_owned(),
            framework: props
                .get("framework")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_owned(),
            is_abstract_db: false,
            is_orm_db: false,
        });
    }

    if !has_workload {
        let proj_rows = store
            .execute_sql(
                &format!(
                    "SELECT nid, id, coalesce(name, id), coalesce(path, file_path, ''), json(properties) \
                     FROM nodes WHERE kind = {} ORDER BY lower(coalesce(name, id)) ASC;",
                    NodeKind::Project.id()
                ),
                &empty,
            )
            .map(|r| r.rows)
            .unwrap_or_default();
        for r in proj_rows {
            let nid = r.first().and_then(Value::as_i64).unwrap_or(0);
            let id = r.get(1).and_then(Value::as_str).unwrap_or("").to_owned();
            let raw_name = r.get(2).and_then(Value::as_str).unwrap_or(&id).to_owned();
            let fp = r.get(3).and_then(Value::as_str).unwrap_or("").to_owned();
            let props = parse_props_obj(r.get(4));
            let is_lib = raw_name.to_ascii_lowercase().contains("core")
                || raw_name.to_ascii_lowercase().contains("shared")
                || raw_name.to_ascii_lowercase().contains("lib");
            if is_lib && !include_libs {
                continue;
            }
            let role = if is_lib { "Library" } else { "Service" };
            let disp = raw_name.to_ascii_lowercase();
            units.push(SemanticUnit {
                nid,
                extra_nids: Vec::new(),
                id,
                kind: role.to_owned(),
                name: disp.clone(),
                raw_name,
                display_name: disp,
                file_path: fp,
                language: props
                    .get("language")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_owned(),
                framework: String::new(),
                is_abstract_db: false,
                is_orm_db: false,
            });
        }
    }

    units
}

fn find_owner_by_path<'a>(
    norm_fp: &str,
    path_owners: &'a [(String, (String, String))],
) -> Option<&'a (String, String)> {
    if norm_fp.is_empty() {
        return None;
    }
    let clean = norm_fp.trim_matches('/');
    for (p_path, target) in path_owners {
        if clean == p_path
            || (clean.len() > p_path.len()
                && clean.starts_with(p_path.as_str())
                && clean.as_bytes()[p_path.len()] == b'/')
        {
            return Some(target);
        }
    }
    None
}

fn load_lifted_edges(
    store: &GraphStore,
    nid_to_ui: &HashMap<i64, (String, String)>,
    abstract_db_ids: &HashSet<String>,
    orm_db_ids: &HashSet<String>,
    domain_style: bool,
) -> Vec<Value> {
    let mut expanded_lookup = nid_to_ui.clone();
    let wk_sql = node_kinds_in_sql(PROJECT_AND_WORKLOAD_KINDS);
    let proj_rows = store
        .execute_sql(
            &format!(
                "SELECT nid, kind, lower(coalesce(name, '')), lower(coalesce(path, file_path, '')) \
                 FROM nodes WHERE kind IN ({wk_sql});"
            ),
            &BTreeMap::new(),
        )
        .map(|r| r.rows)
        .unwrap_or_default();

    let mut name_to_ui: HashMap<String, (String, String)> = HashMap::new();
    let mut path_owners: Vec<(String, (String, String))> = Vec::new();
    let mut hidden_libs: HashMap<i64, String> = HashMap::new();
    let mut hidden_lib_by_name_or_path: HashMap<String, String> = HashMap::new();

    for r in &proj_rows {
        let pnid = r.first().and_then(Value::as_i64).unwrap_or(0);
        let pkind = decode_node_kind(r.get(1).and_then(Value::as_i64).unwrap_or(0) as i32)
            .unwrap_or("Project");
        let nm = r.get(2).and_then(Value::as_str).unwrap_or("");
        let pt = r
            .get(3)
            .and_then(Value::as_str)
            .unwrap_or("")
            .replace('\\', "/");
        let pt_clean = pt.trim_matches('/').to_owned();

        if let Some(ui) = nid_to_ui.get(&pnid) {
            if !nm.is_empty() {
                name_to_ui.insert(nm.to_owned(), ui.clone());
            }
            if !pt_clean.is_empty() {
                name_to_ui.insert(pt_clean.clone(), ui.clone());
                path_owners.push((pt_clean, ui.clone()));
            }
        } else if matches!(pkind, "Library" | "SharedLibrary") && !nm.is_empty() {
            let hid = format!("__hidden_lib:{nm}");
            hidden_libs.insert(pnid, hid.clone());
            hidden_lib_by_name_or_path.insert(nm.to_owned(), hid.clone());
            if !pt_clean.is_empty() {
                hidden_lib_by_name_or_path.insert(pt_clean.clone(), hid.clone());
                path_owners.push((pt_clean, (hid, "Library".to_owned())));
            }
        }
    }

    for r in &proj_rows {
        let pnid = r.first().and_then(Value::as_i64).unwrap_or(0);
        if expanded_lookup.contains_key(&pnid) || hidden_libs.contains_key(&pnid) {
            continue;
        }
        let nm = r.get(2).and_then(Value::as_str).unwrap_or("");
        let pt = r
            .get(3)
            .and_then(Value::as_str)
            .unwrap_or("")
            .replace('\\', "/");
        let pt_clean = pt.trim_matches('/');
        if let Some(found) = name_to_ui
            .get(nm)
            .or_else(|| name_to_ui.get(pt_clean))
        {
            expanded_lookup.insert(pnid, found.clone());
            if !pt_clean.is_empty() {
                path_owners.push((pt_clean.to_owned(), found.clone()));
            }
        } else if let Some(hid) = hidden_lib_by_name_or_path
            .get(nm)
            .or_else(|| hidden_lib_by_name_or_path.get(pt_clean))
        {
            hidden_libs.insert(pnid, hid.clone());
            if !pt_clean.is_empty() {
                path_owners.push((pt_clean.to_owned(), (hid.clone(), "Library".to_owned())));
            }
        }
    }

    for (hid_nid, hid_id) in &hidden_libs {
        expanded_lookup
            .entry(*hid_nid)
            .or_insert_with(|| (hid_id.clone(), "Library".to_owned()));
    }

    path_owners.sort_by_key(|a| std::cmp::Reverse(a.0.len()));
    path_owners.dedup_by(|a, b| a.0 == b.0);

    let rels = rel_kinds_in_sql(&[
        RelationshipKind::DependsOn,
        RelationshipKind::Library,
        RelationshipKind::ServiceCall,
        RelationshipKind::CallsEndpoint,
        RelationshipKind::UsesCloud,
        RelationshipKind::UsesApi,
        RelationshipKind::IntegratesWith,
        RelationshipKind::UsesDb,
        RelationshipKind::ReadsFrom,
        RelationshipKind::WritesTo,
        RelationshipKind::QueriesDb,
        RelationshipKind::AccessedBy,
        RelationshipKind::AccessesTable,
        RelationshipKind::ReadsCache,
        RelationshipKind::WritesCache,
        RelationshipKind::PublishesTo,
        RelationshipKind::SubscribedBy,
        RelationshipKind::SubscribesTo,
        RelationshipKind::PublishedBy,
        RelationshipKind::Produces,
        RelationshipKind::Consumes,
        RelationshipKind::Publishes,
        RelationshipKind::Subscribes,
        RelationshipKind::Triggers,
    ]);
    let macro_kinds = node_kinds_in_sql(&[
        NodeKind::Service,
        NodeKind::App,
        NodeKind::Worker,
        NodeKind::CliTool,
        NodeKind::Library,
        NodeKind::SharedLibrary,
        NodeKind::Project,
        NodeKind::Database,
        NodeKind::Topic,
        NodeKind::ExternalService,
        NodeKind::CloudService,
    ]);
    let non_macro_excluded = node_kinds_in_sql(&[
        NodeKind::Table,
        NodeKind::Query,
        NodeKind::Package,
        NodeKind::DataSet,
        NodeKind::DbSchema,
    ]);
    let sql = format!(
        "SELECT e.from_id, e.to_id, e.kind, \
                lower(coalesce(src.file_path, src.path, '')), \
                lower(coalesce(tgt.file_path, tgt.path, '')) \
         FROM edges e \
         JOIN nodes src ON src.nid = e.from_id \
         JOIN nodes tgt ON tgt.nid = e.to_id \
         WHERE e.kind IN ({rels}) \
           AND (src.kind IN ({macro_kinds}) OR tgt.kind IN ({macro_kinds}) OR e.kind = {}) \
           AND tgt.kind NOT IN ({non_macro_excluded}, {}) \
           AND src.kind NOT IN ({non_macro_excluded});",
        RelationshipKind::CallsEndpoint.id(),
        NodeKind::File.id()
    );
    let rows = store
        .execute_sql(&sql, &BTreeMap::new())
        .map(|r| r.rows)
        .unwrap_or_default();

    // Raw resolved triples `(src_id, src_kind, tgt_id, tgt_kind, norm_rel, category)` including hidden libraries.
    let mut resolved_triples: Vec<(String, String, String, String, &'static str, &'static str)> =
        Vec::new();

    for r in rows {
        let f = r.first().and_then(Value::as_i64).unwrap_or(0);
        let t = r.get(1).and_then(Value::as_i64).unwrap_or(0);
        let rkid = r.get(2).and_then(Value::as_i64).unwrap_or(0) as i32;
        let src_fp = r
            .get(3)
            .and_then(Value::as_str)
            .unwrap_or("")
            .replace('\\', "/");
        let tgt_fp = r
            .get(4)
            .and_then(Value::as_str)
            .unwrap_or("")
            .replace('\\', "/");

        let src_entry = expanded_lookup
            .get(&f)
            .or_else(|| find_owner_by_path(&src_fp, &path_owners));
        let tgt_entry = expanded_lookup
            .get(&t)
            .or_else(|| find_owner_by_path(&tgt_fp, &path_owners));

        let (Some((raw_src_id, raw_src_kind)), Some((raw_tgt_id, raw_tgt_kind))) =
            (src_entry, tgt_entry)
        else {
            continue;
        };
        if raw_src_id == raw_tgt_id {
            continue;
        }

        let raw_rel = decode_rel_kind(rkid).unwrap_or("DEPENDS_ON");

        // Handle reverse edges and data-flow messaging orientation matching C# `PopulateSystemContextEdgesAsync`:
        // - PUBLISHES_TO: Workload -> Topic
        // - SUBSCRIBES_TO: Topic -> Workload
        let (src_id, src_kind, tgt_id, tgt_kind, eff_rel) = match raw_rel {
            "PUBLISHED_BY" if raw_src_kind == "Topic" => (
                raw_tgt_id.clone(),
                raw_tgt_kind.clone(),
                raw_src_id.clone(),
                raw_src_kind.clone(),
                "PUBLISHES_TO",
            ),
            "PUBLISHES_TO" | "PRODUCES" | "PUBLISHES" | "TRIGGERS"
                if raw_src_kind == "Topic" && raw_tgt_kind != "Topic" =>
            {
                // Topic -[:TRIGGERS]-> Handler/Service means the Service subscribes to Topic!
                if raw_rel == "TRIGGERS" {
                    (
                        raw_src_id.clone(),
                        raw_src_kind.clone(),
                        raw_tgt_id.clone(),
                        raw_tgt_kind.clone(),
                        "SUBSCRIBES_TO",
                    )
                } else {
                    (
                        raw_tgt_id.clone(),
                        raw_tgt_kind.clone(),
                        raw_src_id.clone(),
                        raw_src_kind.clone(),
                        "PUBLISHES_TO",
                    )
                }
            }
            "SUBSCRIBED_BY" if raw_src_kind == "Topic" => (
                raw_src_id.clone(),
                raw_src_kind.clone(),
                raw_tgt_id.clone(),
                raw_tgt_kind.clone(),
                "SUBSCRIBES_TO",
            ),
            "SUBSCRIBES_TO" | "CONSUMES" | "SUBSCRIBES"
                if raw_tgt_kind == "Topic" && raw_src_kind != "Topic" =>
            {
                (
                    raw_tgt_id.clone(),
                    raw_tgt_kind.clone(),
                    raw_src_id.clone(),
                    raw_src_kind.clone(),
                    "SUBSCRIBES_TO",
                )
            }
            "ACCESSED_BY" if raw_src_kind == "Database" => (
                raw_tgt_id.clone(),
                raw_tgt_kind.clone(),
                raw_src_id.clone(),
                raw_src_kind.clone(),
                "USES_DB",
            ),
            _ => (
                raw_src_id.clone(),
                raw_src_kind.clone(),
                raw_tgt_id.clone(),
                raw_tgt_kind.clone(),
                raw_rel,
            ),
        };

        // Ignore bogus project-to-project messaging edges (must flow via Topic)
        let both_workloads = !matches!(
            src_kind.as_str(),
            "Topic" | "Database" | "ExternalService" | "CloudService" | "Package"
        ) && !matches!(
            tgt_kind.as_str(),
            "Topic" | "Database" | "ExternalService" | "CloudService" | "Package"
        );
        if both_workloads && matches!(eff_rel, "PUBLISHES_TO" | "SUBSCRIBES_TO") {
            continue;
        }

        let (kind_str, cat) = classify_edge_category(eff_rel, &src_kind, &tgt_kind, domain_style);
        resolved_triples.push((src_id, src_kind, tgt_id, tgt_kind, kind_str, cat));
    }

    // Transitive semantic lifting across hidden libraries (BFS depth <= 6, matching C# `LiftTransitiveSemanticRelations`)
    if !hidden_libs.is_empty() {
        let mut lib_out: HashMap<String, Vec<(String, String, &'static str, &'static str)>> =
            HashMap::new();
        let mut lib_in_topics: HashMap<String, Vec<String>> = HashMap::new();
        let mut svc_to_libs: HashMap<(String, String), Vec<String>> = HashMap::new();

        for (s_id, s_kind, t_id, t_kind, k_str, cat) in &resolved_triples {
            let s_hidden = s_id.starts_with("__hidden_lib:");
            let t_hidden = t_id.starts_with("__hidden_lib:");
            if !s_hidden && t_hidden && *cat == "library" {
                svc_to_libs
                    .entry((s_id.clone(), s_kind.clone()))
                    .or_default()
                    .push(t_id.clone());
            } else if s_hidden {
                lib_out
                    .entry(s_id.clone())
                    .or_default()
                    .push((t_id.clone(), t_kind.clone(), *k_str, *cat));
            }
            if s_kind == "Topic" && t_hidden && *k_str == "SUBSCRIBES_TO" {
                lib_in_topics
                    .entry(t_id.clone())
                    .or_default()
                    .push(s_id.clone());
            }
        }

        let mut lifted: Vec<(String, String, String, String, &'static str, &'static str)> =
            Vec::new();
        for ((svc_id, svc_kind), start_libs) in svc_to_libs {
            let mut visited: HashSet<String> = HashSet::new();
            let mut queue: std::collections::VecDeque<(String, u8)> =
                std::collections::VecDeque::new();
            for lib in start_libs {
                if visited.insert(lib.clone()) {
                    queue.push_back((lib, 1));
                }
            }
            while let Some((curr_lib, depth)) = queue.pop_front() {
                if let Some(topics) = lib_in_topics.get(&curr_lib) {
                    for top_id in topics {
                        lifted.push((
                            top_id.clone(),
                            "Topic".to_owned(),
                            svc_id.clone(),
                            svc_kind.clone(),
                            "SUBSCRIBES_TO",
                            "messaging",
                        ));
                    }
                }
                if let Some(outs) = lib_out.get(&curr_lib) {
                    for (t_id, t_kind, k_str, cat) in outs {
                        if t_id.starts_with("__hidden_lib:") {
                            if depth < 6 && visited.insert(t_id.clone()) {
                                queue.push_back((t_id.clone(), depth + 1));
                            }
                        } else if t_id != &svc_id && *cat != "library" {
                            lifted.push((
                                svc_id.clone(),
                                svc_kind.clone(),
                                t_id.clone(),
                                t_kind.clone(),
                                *k_str,
                                *cat,
                            ));
                        }
                    }
                }
            }
        }
        resolved_triples.extend(lifted);
    }

    // Identify services that already have at least one concrete (non-abstract) Database edge,
    // and check if the workspace has any concrete Database edges at all.
    let mut sources_with_concrete_db: HashSet<String> = HashSet::new();
    let mut workspace_has_concrete_db = false;
    for (s_id, _, t_id, t_kind, _, cat) in &resolved_triples {
        if !s_id.starts_with("__hidden_lib:")
            && (*cat == "database" || t_kind == "Database")
            && !abstract_db_ids.contains(t_id)
        {
            sources_with_concrete_db.insert(s_id.clone());
            workspace_has_concrete_db = true;
        }
    }

    let mut edge_counts: HashMap<(String, String, &'static str, &'static str), usize> =
        HashMap::new();
    let mut edge_order: Vec<(String, String, &'static str, &'static str)> = Vec::new();
    for (src_id, _, tgt_id, tgt_kind, kind_str, cat) in resolved_triples {
        if src_id.starts_with("__hidden_lib:") || tgt_id.starts_with("__hidden_lib:") {
            continue;
        }
        if (cat == "database" || tgt_kind == "Database")
            && abstract_db_ids.contains(&tgt_id)
            && (sources_with_concrete_db.contains(&src_id)
                || (workspace_has_concrete_db && orm_db_ids.contains(&tgt_id)))
        {
            continue;
        }
        let key = (src_id, tgt_id, kind_str, cat);
        let entry = edge_counts.entry(key.clone()).or_insert(0);
        if *entry == 0 {
            edge_order.push(key);
        }
        *entry += 1;
    }

    let mut edges = Vec::with_capacity(edge_order.len());
    for (src_id, tgt_id, kind_str, cat) in edge_order {
        let cnt = edge_counts
            .get(&(src_id.clone(), tgt_id.clone(), kind_str, cat))
            .copied()
            .unwrap_or(1);
        let cnt_str = cnt.to_string();
        let suffix = if domain_style {
            format!("{cat}:{kind_str}")
        } else {
            kind_str.to_owned()
        };
        edges.push(json!({
            "id": format!("{src_id}->{tgt_id}:{suffix}"),
            "source": src_id,
            "target": tgt_id,
            "kind": kind_str,
            "category": cat,
            "properties": {
                "count": cnt_str,
                "call_count": cnt.to_string(),
                "label": kind_str,
                "category": cat,
                "dependency_type": cat
            }
        }));
    }
    edges
}

fn prune_orphans_and_populate_counts(nodes: &mut Vec<Value>, edges: &[Value]) {
    let has_workloads = nodes.iter().any(|n| {
        matches!(
            n.get("kind").and_then(Value::as_str),
            Some("Service" | "App" | "Worker" | "CliTool" | "Library")
        )
    });

    let mut connected_ids: HashSet<String> = HashSet::new();
    let mut in_calls: HashMap<String, usize> = HashMap::new();
    let mut out_calls: HashMap<String, usize> = HashMap::new();
    let mut db_counts: HashMap<String, usize> = HashMap::new();
    let mut msg_counts: HashMap<String, usize> = HashMap::new();

    for e in edges {
        let s = e.get("source").and_then(Value::as_str).unwrap_or("");
        let t = e.get("target").and_then(Value::as_str).unwrap_or("");
        let cat = e.get("category").and_then(Value::as_str).unwrap_or("");
        if s.is_empty() || t.is_empty() {
            continue;
        }
        connected_ids.insert(s.to_owned());
        connected_ids.insert(t.to_owned());
        match cat {
            "database" => {
                *db_counts.entry(s.to_owned()).or_insert(0) += 1;
            }
            "messaging" => {
                *msg_counts.entry(s.to_owned()).or_insert(0) += 1;
                *msg_counts.entry(t.to_owned()).or_insert(0) += 1;
            }
            "service_call" => {
                *out_calls.entry(s.to_owned()).or_insert(0) += 1;
                *in_calls.entry(t.to_owned()).or_insert(0) += 1;
            }
            _ => {
                *out_calls.entry(s.to_owned()).or_insert(0) += 1;
                *in_calls.entry(t.to_owned()).or_insert(0) += 1;
            }
        }
    }

    if has_workloads {
        nodes.retain(|n| {
            let k = n.get("kind").and_then(Value::as_str).unwrap_or("");
            let id = n.get("id").and_then(Value::as_str).unwrap_or("");
            if matches!(k, "Database" | "ExternalService" | "CloudService") {
                connected_ids.contains(id)
            } else {
                true
            }
        });
    }

    for n in nodes.iter_mut() {
        let id = n
            .get("id")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned();
        let ic = in_calls.get(&id).copied().unwrap_or(0);
        let oc = out_calls.get(&id).copied().unwrap_or(0);
        let dc = db_counts.get(&id).copied().unwrap_or(0);
        let mc = msg_counts.get(&id).copied().unwrap_or(0);

        if n.get("inboundCallsCount").is_some() {
            n["inboundCallsCount"] = json!(ic);
            n["outboundCallsCount"] = json!(oc);
            n["dbCount"] = json!(dc);
            n["messagingCount"] = json!(mc);
        }
        if let Some(props) = n.get_mut("properties").and_then(Value::as_object_mut)
            && props.contains_key("inboundCalls")
        {
            props.insert("inboundCalls".into(), json!(ic.to_string()));
            props.insert("outboundCalls".into(), json!(oc.to_string()));
            props.insert("dbCount".into(), json!(dc.to_string()));
            props.insert("messagingCount".into(), json!(mc.to_string()));
        }
    }
}

fn domain_ui_id(raw_id: &str, kind: &str, clean_name: &str) -> String {
    match kind {
        "Service" | "App" | "Worker" | "CliTool" => {
            format!("service:{}", clean_name.to_ascii_lowercase())
        }
        "Library" => format!("library:{}", clean_name.to_ascii_lowercase()),
        "Database" => raw_id.replacen("workspace:db:", "ws:db:", 1),
        _ => raw_id.to_owned(),
    }
}

fn domain_visual_style(
    kind: &str,
) -> (
    &'static str,
    &'static str,
    &'static str,
    &'static str,
    &'static str,
    &'static str,
    &'static str,
) {
    match kind {
        "App" | "FrontendApp" => (
            ":App", "ingress", "#0288d1", "#01579b", "54", "app", "false",
        ),
        "Worker" => (
            ":Worker", "service", "#c026d3", "#86198f", "48", "worker", "false",
        ),
        "CliTool" => (
            ":CLI", "service", "#0284c7", "#0369a1", "50", "clitool", "false",
        ),
        "Library" | "SharedLibrary" => (
            ":Library", "service", "#4b5563", "#374151", "46", "library", "true",
        ),
        "TestSuite" | "Test" => (
            ":Test", "service", "#6b7280", "#374151", "44", "testsuite", "false",
        ),
        "Database" => (
            ":DB", "database", "#7b1fa2", "#4a148c", "46", "database", "false",
        ),
        "Topic" => (
            ":Topic", "topic", "#f59e0b", "#b45309", "44", "topic", "false",
        ),
        "ExternalService" | "CloudService" => (
            ":External", "external", "#26a69a", "#004d40", "44", "external", "false",
        ),
        _ => (
            ":Service", "service", "#e53935", "#7f1d1d", "50", "service", "false",
        ),
    }
}

fn tier_meta_for_kind(kind: &str) -> (&'static str, &'static str, &'static str, &'static str) {
    match kind {
        "App" | "FrontendApp" => ("layer_ingress", "Applications & Ingress", "#38bdf8", "0"),
        "Worker" | "CliTool" => ("layer_workers", "Workers & CLI", "#e879f9", "1"),
        "Library" | "SharedLibrary" => ("layer_libraries", "Shared Libraries", "#94a3b8", "2"),
        "Database" | "Package" | "Table" => (
            "layer_foundation",
            "Storage & Foundation",
            "#34d399",
            "3",
        ),
        "Topic" | "ExternalService" | "CloudService" => {
            ("layer_integrations", "Integrations & Messaging", "#fbbf24", "2")
        }
        _ => ("layer_components", "Components", "#c084fc", "1"),
    }
}

fn classify_edge_category(
    raw_rel: &str,
    source_kind: &str,
    target_kind: &str,
    domain_style: bool,
) -> (&'static str, &'static str) {
    match (raw_rel, source_kind, target_kind) {
        (
            "USES_DB"
            | "READS_FROM"
            | "WRITES_TO"
            | "QUERIES_DB"
            | "ACCESSES_TABLE"
            | "READS_CACHE"
            | "WRITES_CACHE",
            _,
            _,
        )
        | (_, _, "Database" | "Table") => ("USES_DB", "database"),
        ("SUBSCRIBES_TO" | "SUBSCRIBED_BY" | "CONSUMES" | "SUBSCRIBES", _, _)
        | (_, "Topic", _) => ("SUBSCRIBES_TO", "messaging"),
        ("PUBLISHES_TO" | "PUBLISHED_BY" | "PRODUCES" | "PUBLISHES" | "TRIGGERS", _, _)
        | (_, _, "Topic") => ("PUBLISHES_TO", "messaging"),
        (
            "SERVICE_CALL" | "CALLS_ENDPOINT" | "USES_CLOUD" | "USES_API" | "INTEGRATES_WITH",
            _,
            _,
        )
        | (_, _, "ExternalService" | "CloudService") => ("SERVICE_CALL", "service_call"),
        _ => (
            if domain_style { "DEPENDS_ON" } else { "LIBRARY" },
            "library",
        ),
    }
}
