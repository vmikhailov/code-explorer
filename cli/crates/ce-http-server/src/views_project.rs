//! Project-scoped projections (`ProjectMap`, `ProjectDependencies`, `ServiceFlow`)
//! and plain-text Mermaid/C4 diagram exporter (`/api/diagram`).

use crate::evidence::{extract_i64, parse_props_obj, strip_ui_prefix};
use crate::routes::ServerContext;
use ce_ontology::{
    NodeKind, PROJECT_AND_WORKLOAD_KINDS, RelationshipKind, decode_node_kind, decode_rel_kind,
    node_kinds_in_sql, rel_kinds_in_sql,
};
use ce_storage::GraphStore;
use serde_json::{Map, Value, json};
use std::collections::{BTreeMap, HashMap, HashSet};

const PROJECT_MAP_TIERS_JSON: &str = r#"[{"tier":0,"label":"EntryPoints & Endpoints","description":"CLI commands, HTTP/gRPC/MCP endpoints, and external triggers (Orbit 0)"},{"tier":1,"label":"Classes — Orbit 1","description":"Entry handlers and direct orchestrators (BFS Depth 1)"},{"tier":2,"label":"Classes — Orbit 2","description":"Application and domain services (BFS Depth 2)"},{"tier":3,"label":"Classes — Orbit 3","description":"Engine, repositories, and lower-level services (BFS Depth 3)"},{"tier":4,"label":"Classes — Orbit 4+","description":"Foundation classes, helpers, and deep dependencies (BFS Depth 4+)"},{"tier":5,"label":"Transports, Buses & Libraries","description":"Message buses, topics, external services, and workspace libraries (Orbit 5)"},{"tier":6,"label":"Databases & Storage","description":"Databases, tables, procedures, and datasets (Orbit 6)"}]"#;

/// Builds `ProjectMap` (`GET /api/view?view=project-map&scope=...`).
pub fn build_project_map_dto(ctx: &ServerContext, scope: Option<&str>) -> Result<Value, String> {
    let store = ctx.open_store()?;
    let projects = load_workspace_projects(&store);
    let selected = select_target_project(&projects, scope);
    let (proj_id, proj_name, proj_path) = selected
        .cloned()
        .unwrap_or_else(|| ("workspace:p:root:".to_owned(), "Workspace".to_owned(), String::new()));

    let projects_json_vec: Vec<Value> = projects
        .iter()
        .map(|(pid, pname, ppath)| {
            json!({ "id": pid, "name": pname, "path": ppath, "files": count_project_files(&store, ppath) })
        })
        .collect();

    let pref = if proj_path.is_empty() {
        "%".to_owned()
    } else {
        format!("{}%", proj_path.to_ascii_lowercase())
    };
    let mut params = BTreeMap::new();
    params.insert("pref".into(), json!(pref));

    let ep_kinds = node_kinds_in_sql(&[NodeKind::Endpoint, NodeKind::EntryPoint]);
    let eps = store
        .execute_sql(
            &format!(
                "SELECT nid, id, kind, coalesce(name, id), coalesce(file_path, path, ''), json(properties) \
                 FROM nodes WHERE kind IN ({ep_kinds}) AND lower(coalesce(file_path, path, '')) LIKE @pref LIMIT 120;"
            ),
            &params,
        )
        .map(|r| r.rows)
        .unwrap_or_default();

    let types = store
        .execute_sql(
            &format!(
                "SELECT nid, id, kind, coalesce(name, id), coalesce(file_path, path, ''), json(properties) \
                 FROM nodes WHERE kind = {} AND lower(coalesce(file_path, path, '')) LIKE @pref LIMIT 200;",
                NodeKind::Type.id()
            ),
            &params,
        )
        .map(|r| r.rows)
        .unwrap_or_default();

    let mut nodes: Vec<Value> = Vec::new();
    let mut file_to_class_pm_id: HashMap<String, (String, String)> = HashMap::new();
    let mut ep_entries: Vec<(String, String, String, i64)> = Vec::new();

    for r in &eps {
        let orig_id = r.get(1).and_then(Value::as_str).unwrap_or("");
        let kstr = decode_node_kind(r.get(2).and_then(Value::as_i64).unwrap_or(0) as i32)
            .unwrap_or("Endpoint");
        let name = r.get(3).and_then(Value::as_str).unwrap_or(orig_id);
        let fp = r.get(4).and_then(Value::as_str).unwrap_or("");
        let props = parse_props_obj(r.get(5));
        let sl = extract_i64(&props, "start_line").unwrap_or(1);
        let pm_id = format!("pm:ep:{orig_id}");
        ep_entries.push((pm_id.clone(), name.to_owned(), fp.to_owned(), sl));
        nodes.push(json!({
            "id": pm_id,
            "kind": kstr,
            "name": name,
            "filePath": fp,
            "properties": {
                "pm_type": "entrypoint",
                "path": fp,
                "tier": "0",
                "tier_label": "EntryPoints & Endpoints",
                "tier_reason": "Endpoint (Orbit 0)",
                "file_count": "1",
                "line_count": "1",
                "fan_in": "0",
                "fan_out": "1",
                "instability": "0.00",
                "entry_points": "1",
                "touches_data": "false",
                "data_file_count": "0",
                "files": serde_json::to_string(&vec![fp]).unwrap_or_else(|_| "[]".to_owned()),
                "sub_kind": "main",
                "start_line": sl.to_string(),
                "bfs_depth": "0"
            }
        }));
    }

    for r in &types {
        let name = r.get(3).and_then(Value::as_str).unwrap_or("Module");
        let fp = r.get(4).and_then(Value::as_str).unwrap_or("");
        let props = parse_props_obj(r.get(5));
        if props.get("is_test").and_then(Value::as_bool) == Some(true) {
            continue;
        }
        let sl = extract_i64(&props, "start_line").unwrap_or(1);
        let el = extract_i64(&props, "end_line").unwrap_or(sl + 10);
        let pm_id = format!("pm:cls:{name}");
        file_to_class_pm_id
            .entry(fp.to_owned())
            .or_insert_with(|| (pm_id.clone(), name.to_owned()));
        nodes.push(json!({
            "id": pm_id,
            "kind": "Type",
            "name": name,
            "filePath": fp,
            "properties": {
                "pm_type": "class",
                "path": fp,
                "tier": "1",
                "tier_label": "Classes — Orbit 1",
                "tier_reason": "Direct handler / domain class (BFS Depth 1)",
                "file_count": "1",
                "line_count": (el - sl + 1).max(1).to_string(),
                "fan_in": "1",
                "fan_out": "1",
                "instability": "0.50",
                "entry_points": "1",
                "touches_data": "false",
                "data_file_count": "0",
                "files": serde_json::to_string(&vec![fp]).unwrap_or_else(|_| "[]".to_owned()),
                "sub_kind": "class",
                "start_line": sl.to_string(),
                "bfs_depth": "1"
            }
        }));
    }

    let module_count = nodes.len();
    let mut edges: Vec<Value> = Vec::new();
    let mut seen_edges: HashSet<(String, String)> = HashSet::new();

    for (ep_id, ep_name, ep_fp, ep_line) in &ep_entries {
        if let Some((cls_id, cls_name)) = file_to_class_pm_id.get(ep_fp)
            && seen_edges.insert((ep_id.clone(), cls_id.clone()))
        {
            let sample = json!([{ "from": ep_name, "to": cls_name, "file": ep_fp, "line": ep_line, "kind": "EXPOSED_BY" }]);
            edges.push(json!({
                "id": format!("pm:e:{ep_id}->{cls_id}"),
                "source": ep_id,
                "target": cls_id,
                "kind": "EXPOSED_BY",
                "category": "dependency",
                "properties": {
                    "call_count": "1",
                    "distinct_files": "1",
                    "kinds": "{\"EXPOSED_BY\":1}",
                    "samples": sample.to_string(),
                    "is_circular": "false",
                    "is_resource_link": "false"
                }
            }));
        }
    }

    let res_kinds = node_kinds_in_sql(&[
        NodeKind::Database,
        NodeKind::Table,
        NodeKind::Topic,
        NodeKind::ExternalService,
        NodeKind::Library,
    ]);
    let res_rows = store
        .execute_sql(
            &format!(
                "SELECT DISTINCT coalesce(src.file_path, src.path, ''), tgt.id, tgt.kind, \
                        coalesce(tgt.name, tgt.id), coalesce(tgt.file_path, tgt.path, ''), e.kind \
                 FROM edges e \
                 JOIN nodes src ON src.nid = e.from_id \
                 JOIN nodes tgt ON tgt.nid = e.to_id \
                 WHERE lower(coalesce(src.file_path, src.path, '')) LIKE @pref \
                   AND tgt.kind IN ({res_kinds}) \
                 LIMIT 150;"
            ),
            &params,
        )
        .map(|r| r.rows)
        .unwrap_or_default();

    let mut added_res: HashSet<String> = HashSet::new();
    let mut resource_count = 0usize;
    for r in res_rows {
        let src_fp = r.first().and_then(Value::as_str).unwrap_or("");
        let tid = r.get(1).and_then(Value::as_str).unwrap_or("");
        let tkstr = decode_node_kind(r.get(2).and_then(Value::as_i64).unwrap_or(0) as i32)
            .unwrap_or("Database");
        let tname = r.get(3).and_then(Value::as_str).unwrap_or(tid);
        let tfp = r.get(4).and_then(Value::as_str).unwrap_or("");
        let rel_str = decode_rel_kind(r.get(5).and_then(Value::as_i64).unwrap_or(0) as i32)
            .unwrap_or("ACCESSED_BY");

        let (tier, tier_label) = if matches!(tkstr, "Database" | "Table") {
            ("6", "Databases & Storage")
        } else {
            ("5", "Transports, Buses & Libraries")
        };

        if added_res.insert(tid.to_owned()) {
            resource_count += 1;
            nodes.push(json!({
                "id": tid,
                "kind": tkstr,
                "name": tname,
                "filePath": tfp,
                "properties": {
                    "pm_type": "resource",
                    "resource_kind": tkstr,
                    "tier": tier,
                    "tier_label": tier_label
                }
            }));
        }

        if let Some((cls_id, cls_name)) = file_to_class_pm_id
            .get(src_fp)
            .or_else(|| file_to_class_pm_id.values().next())
            && seen_edges.insert((cls_id.clone(), tid.to_owned()))
        {
            let sample = json!([{ "from": cls_name, "to": tname, "file": src_fp, "line": 1, "kind": rel_str }]);
            edges.push(json!({
                "id": format!("pm:e:{cls_id}->{tid}"),
                "source": cls_id,
                "target": tid,
                "kind": rel_str,
                "category": "resource",
                "properties": {
                    "call_count": "1",
                    "distinct_files": "1",
                    "kinds": format!("{{\"{rel_str}\":1}}"),
                    "samples": sample.to_string(),
                    "is_circular": "false",
                    "is_resource_link": "true"
                }
            }));
        }
    }

    Ok(json!({
        "nodes": nodes,
        "edges": edges,
        "metadata": {
            "view": "ProjectMap",
            "level": "C3",
            "graphType": "projectmap",
            "scope": scope.unwrap_or(&proj_name),
            "projects": serde_json::to_string(&projects_json_vec).unwrap_or_else(|_| "[]".to_owned()),
            "project_id": proj_id,
            "project_name": proj_name,
            "project_path": proj_path,
            "source_root": proj_path,
            "granularity": "class",
            "module_count": module_count.to_string(),
            "resource_count": resource_count.to_string(),
            "edge_count": edges.len().to_string(),
            "cycle_count": "0",
            "cycles": "[]",
            "test_files_excluded": "0",
            "tiers": PROJECT_MAP_TIERS_JSON
        }
    }))
}

/// Builds `ProjectDependencies` (`GET /api/view?view=project-dependencies&scope=...`).
pub fn build_project_dependencies_dto(
    ctx: &ServerContext,
    scope: Option<&str>,
    include_packages: bool,
) -> Result<Value, String> {
    let store = ctx.open_store()?;
    let empty = BTreeMap::new();
    let proj_rows = store
        .execute_sql(
            &format!(
                "SELECT nid, id, kind, coalesce(name, id), coalesce(path, file_path, ''), json(properties) \
                 FROM nodes WHERE kind = {} ORDER BY lower(coalesce(name, id));",
                NodeKind::Project.id()
            ),
            &empty,
        )
        .map_err(|e| e.to_string())?
        .rows;

    let mut nodes: Vec<Value> = Vec::new();
    let mut nid_to_id: HashMap<i64, String> = HashMap::new();
    let project_count = proj_rows.len();

    for r in proj_rows {
        let nid = r.first().and_then(Value::as_i64).unwrap_or(0);
        let id = r.get(1).and_then(Value::as_str).unwrap_or("").to_owned();
        let name = r.get(3).and_then(Value::as_str).unwrap_or(&id).to_owned();
        let fp = r.get(4).and_then(Value::as_str).unwrap_or("").to_owned();
        let props = parse_props_obj(r.get(5));
        let lang = props
            .get("language")
            .or_else(|| props.get("project_type"))
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned();
        let fw = props
            .get("framework")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned();
        let raw_role = props
            .get("role")
            .and_then(Value::as_str)
            .unwrap_or("");
        let role_kind = match raw_role {
            "App" | "FrontendApp" => "App",
            "Service" => "Service",
            "Worker" => "Worker",
            "CliTool" | "ScriptProject" => "CliTool",
            "TestSuite" | "Test" => "TestSuite",
            "Library" | "SharedLibrary" => "Library",
            _ => {
                if name.to_ascii_lowercase().contains("api")
                    || name.to_ascii_lowercase().contains("cli")
                {
                    "Service"
                } else {
                    "Library"
                }
            }
        };
        let is_lib = role_kind == "Library";
        let is_test = role_kind == "TestSuite";
        let is_focused = scope
            .filter(|s| !s.is_empty())
            .is_some_and(|s| s.eq_ignore_ascii_case(&name));
        let (tier, tier_label) = if is_focused || !is_lib {
            ("0", "Entry Points & Applications")
        } else {
            ("1", "First-Layer Dependencies")
        };
        nid_to_id.insert(nid, id.clone());
        nodes.push(json!({
            "id": id,
            "kind": role_kind,
            "name": name,
            "displayName": name,
            "filePath": fp,
            "properties": {
                "language": lang,
                "project_type": lang,
                "framework": fw,
                "role": role_kind,
                "entity_kind": role_kind,
                "is_library": is_lib.to_string(),
                "is_test": is_test.to_string(),
                "fan_in": "0",
                "fan_out": "0",
                "tier": tier,
                "tier_label": tier_label,
                "tier_reason": tier_label
            }
        }));
    }

    if include_packages {
        let pkg_rows = store
            .execute_sql(
                &format!(
                    "SELECT nid, id, coalesce(name, id), json(properties) FROM nodes WHERE kind = {} LIMIT 150;",
                    NodeKind::Package.id()
                ),
                &empty,
            )
            .map(|r| r.rows)
            .unwrap_or_default();
        for r in pkg_rows {
            let nid = r.first().and_then(Value::as_i64).unwrap_or(0);
            let id = r.get(1).and_then(Value::as_str).unwrap_or("").to_owned();
            let name = r.get(2).and_then(Value::as_str).unwrap_or(&id).to_owned();
            let props = parse_props_obj(r.get(3));
            nid_to_id.insert(nid, id.clone());
            nodes.push(json!({
                "id": id,
                "kind": "Library",
                "name": name,
                "displayName": name,
                "filePath": "",
                "properties": {
                    "version": props.get("version").and_then(Value::as_str).unwrap_or(""),
                    "ecosystem": props.get("ecosystem").and_then(Value::as_str).unwrap_or(""),
                    "entity_kind": "Package",
                    "tier": "5",
                    "tier_label": "External Packages",
                    "tier_reason": "External third-party package dependency"
                }
            }));
        }
    }

    let proj_and_pkg_kinds = node_kinds_in_sql(&[NodeKind::Project, NodeKind::Package]);
    let edge_rows = store
        .execute_sql(
            &format!(
                "SELECT e.from_id, e.to_id \
                 FROM edges e \
                 JOIN nodes s ON s.nid = e.from_id \
                 JOIN nodes t ON t.nid = e.to_id \
                 WHERE e.kind = {} \
                   AND s.kind = {} \
                   AND t.kind IN ({proj_and_pkg_kinds});",
                RelationshipKind::DependsOn.id(),
                NodeKind::Project.id()
            ),
            &empty,
        )
        .map(|r| r.rows)
        .unwrap_or_default();

    let mut edges: Vec<Value> = Vec::new();
    let mut seen: HashSet<(String, String)> = HashSet::new();
    for r in edge_rows {
        let f = r.first().and_then(Value::as_i64).unwrap_or(0);
        let t = r.get(1).and_then(Value::as_i64).unwrap_or(0);
        if let (Some(src), Some(tgt)) = (nid_to_id.get(&f), nid_to_id.get(&t))
            && src != tgt
            && seen.insert((src.clone(), tgt.clone()))
        {
            edges.push(json!({
                "id": format!("{src}->{tgt}:DependsOn"),
                "source": src,
                "target": tgt,
                "kind": "DEPENDS_ON",
                "category": "library",
                "properties": {}
            }));
        }
    }

    Ok(json!({
        "nodes": nodes,
        "edges": edges,
        "metadata": {
            "view": "project-dependencies",
            "scope": scope.unwrap_or(""),
            "cycle_count": "0",
            "project_count": project_count.to_string()
        }
    }))
}

/// Builds `ServiceFlow` (`GET /api/dependencies`, WS `GET_DEPENDENCIES_REQUEST`, `view=c2|flow|serviceflow`).
pub fn build_service_flow_dto(ctx: &ServerContext, scope: Option<&str>) -> Result<Value, String> {
    let base = crate::views::build_tiers_or_c1_dto(ctx, true, false)?;
    let empty_vec = Vec::new();
    let raw_nodes = base
        .get("nodes")
        .and_then(Value::as_array)
        .unwrap_or(&empty_vec);
    let raw_edges = base
        .get("edges")
        .and_then(Value::as_array)
        .unwrap_or(&empty_vec);

    let all_projects_str = base
        .pointer("/metadata/allProjects")
        .and_then(Value::as_str)
        .unwrap_or("[]")
        .to_owned();
    let project_paths_str = base
        .pointer("/metadata/projectPaths")
        .and_then(Value::as_str)
        .unwrap_or("{}")
        .to_owned();

    let clean_req = scope.map(strip_ui_prefix).unwrap_or_default().to_ascii_lowercase();
    let center_node = raw_nodes
        .iter()
        .find(|n| {
            !clean_req.is_empty()
                && (n.get("name")
                    .and_then(Value::as_str)
                    .is_some_and(|nm| nm.eq_ignore_ascii_case(&clean_req))
                    || n.get("id")
                        .and_then(Value::as_str)
                        .is_some_and(|id| strip_ui_prefix(id).eq_ignore_ascii_case(&clean_req)))
        })
        .or_else(|| {
            raw_nodes.iter().find(|n| {
                matches!(
                    n.get("kind").and_then(Value::as_str),
                    Some("Service" | "App" | "Worker" | "CliTool" | "Library")
                )
            })
        })
        .or_else(|| raw_nodes.first());

    let center_id = center_node
        .and_then(|n| n.get("id"))
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_owned();
    let selected_proj = center_node
        .and_then(|n| n.get("name"))
        .and_then(Value::as_str)
        .unwrap_or(&clean_req)
        .to_ascii_lowercase();

    let mut incoming_ids = HashSet::new();
    let mut outgoing_ids = HashSet::new();
    let mut kept_edges = Vec::new();
    for e in raw_edges {
        let s = e.get("source").and_then(Value::as_str).unwrap_or("");
        let t = e.get("target").and_then(Value::as_str).unwrap_or("");
        if s == center_id {
            outgoing_ids.insert(t.to_owned());
            kept_edges.push(e.clone());
        } else if t == center_id {
            incoming_ids.insert(s.to_owned());
            kept_edges.push(e.clone());
        }
    }

    let mut nodes = Vec::new();
    for n in raw_nodes {
        let id = n.get("id").and_then(Value::as_str).unwrap_or("");
        let col = if id == center_id {
            "center"
        } else if outgoing_ids.contains(id) {
            "right"
        } else if incoming_ids.contains(id) {
            "left"
        } else {
            continue;
        };
        let mut cloned = n.clone();
        if let Some(obj) = cloned.as_object_mut() {
            let props = obj
                .entry("properties")
                .or_insert_with(|| Value::Object(Map::new()));
            if let Some(pmap) = props.as_object_mut() {
                pmap.insert("column".into(), json!(col));
            }
        }
        nodes.push(cloned);
    }

    Ok(json!({
        "nodes": nodes,
        "edges": kept_edges,
        "metadata": {
            "view": "ServiceFlow",
            "level": "C2",
            "scope": scope.unwrap_or(""),
            "graphType": "flow",
            "allProjects": all_projects_str,
            "projectPaths": project_paths_str,
            "selectedProject": selected_proj
        }
    }))
}

/// Renders plain-text Mermaid (`flowchart TD` / `flowchart LR`) for `GET /api/diagram`.
pub fn export_mermaid_diagram(
    ctx: &ServerContext,
    diagram_type: &str,
    project: Option<&str>,
    include_libs: bool,
) -> Result<String, String> {
    let store = ctx.open_store()?;
    let empty = BTreeMap::new();
    let dt = diagram_type.to_ascii_lowercase();

    if dt == "cqrs" {
        let topics = store
            .execute_sql(
                &format!(
                    "SELECT id, coalesce(name, id) FROM nodes WHERE kind IN ({}) LIMIT 60;",
                    node_kinds_in_sql(&[NodeKind::Topic, NodeKind::Message])
                ),
                &empty,
            )
            .map(|r| r.rows)
            .unwrap_or_default();
        let mut out = String::from(
            "flowchart LR\n  subgraph Producers [Command / Event Emitters]\n  end\n  subgraph Messages [Commands & Events]\n",
        );
        for r in topics {
            let id = sanitize_mermaid_id(r.first().and_then(Value::as_str).unwrap_or("msg"));
            let nm = escape_mermaid_label(r.get(1).and_then(Value::as_str).unwrap_or("Message"));
            out.push_str(&format!("    {id}[\"{nm}\"]\n"));
        }
        out.push_str("  end\n  subgraph Consumers [Handlers & Consumers]\n  end\n");
        return Ok(out);
    }

    if dt == "lineage" || dt == "er" {
        let tbls = store
            .execute_sql(
                &format!(
                    "SELECT nid, id, coalesce(name, id) FROM nodes WHERE kind IN ({}) LIMIT 80;",
                    node_kinds_in_sql(&[NodeKind::Table, NodeKind::Database])
                ),
                &empty,
            )
            .map(|r| r.rows)
            .unwrap_or_default();
        let mut out = String::from("flowchart LR\n  subgraph Storage [Databases & Tables]\n");
        let mut tbl_nids = HashMap::new();
        for r in &tbls {
            let nid = r.first().and_then(Value::as_i64).unwrap_or(0);
            let sid = sanitize_mermaid_id(r.get(1).and_then(Value::as_str).unwrap_or("tbl"));
            let nm = escape_mermaid_label(r.get(2).and_then(Value::as_str).unwrap_or("table"));
            tbl_nids.insert(nid, sid.clone());
            out.push_str(&format!("    {sid}[(\"{nm}\")]\n"));
        }
        out.push_str("  end\n");
        let rel_sql = rel_kinds_in_sql(&[
            RelationshipKind::ReadsFrom,
            RelationshipKind::WritesTo,
            RelationshipKind::UsesDb,
        ]);
        let accesses = store
            .execute_sql(
                &format!(
                    "SELECT a.id, coalesce(a.name, a.id), e.kind, e.to_id \
                     FROM edges e JOIN nodes a ON a.nid = e.from_id \
                     WHERE e.kind IN ({rel_sql}) AND a.kind IN ({}) LIMIT 100;",
                    node_kinds_in_sql(&[NodeKind::Function, NodeKind::Service, NodeKind::Project])
                ),
                &empty,
            )
            .map(|r| r.rows)
            .unwrap_or_default();
        let mut seen_acc = HashSet::new();
        for r in accesses {
            let to_nid = r.get(3).and_then(Value::as_i64).unwrap_or(0);
            let Some(tid) = tbl_nids.get(&to_nid) else {
                continue;
            };
            let aid = sanitize_mermaid_id(r.first().and_then(Value::as_str).unwrap_or("fn"));
            let anm = escape_mermaid_label(r.get(1).and_then(Value::as_str).unwrap_or("fn"));
            let rstr = decode_rel_kind(r.get(2).and_then(Value::as_i64).unwrap_or(0) as i32)
                .unwrap_or("ACCESSES");
            if seen_acc.insert((aid.clone(), tid.clone())) {
                out.push_str(&format!("  {aid}[\"{anm}\"] -->|{rstr}| {tid}\n"));
            }
        }
        return Ok(out);
    }

    let graph = crate::views::build_tiers_or_c1_dto(ctx, include_libs, true)?;
    let _ = project;
    let empty_arr = Vec::new();
    let g_nodes = graph.get("nodes").and_then(Value::as_array).unwrap_or(&empty_arr);
    let g_edges = graph.get("edges").and_then(Value::as_array).unwrap_or(&empty_arr);

    let mut out = String::from("flowchart TD\n  subgraph Projects [Applications & Services]\n");
    let mut valid_ids = HashSet::new();
    for n in g_nodes {
        let raw_id = n.get("id").and_then(Value::as_str).unwrap_or("");
        let sid = sanitize_mermaid_id(raw_id);
        let nm = escape_mermaid_label(n.get("name").and_then(Value::as_str).unwrap_or(raw_id));
        valid_ids.insert(raw_id.to_owned());
        out.push_str(&format!("    {sid}[\"{nm}\"]\n"));
    }
    out.push_str("  end\n");
    for e in g_edges {
        let s = e.get("source").and_then(Value::as_str).unwrap_or("");
        let t = e.get("target").and_then(Value::as_str).unwrap_or("");
        let k = e.get("kind").and_then(Value::as_str).unwrap_or("DEPENDS_ON");
        if valid_ids.contains(s) && valid_ids.contains(t) {
            out.push_str(&format!(
                "  {} -->|{k}| {}\n",
                sanitize_mermaid_id(s),
                sanitize_mermaid_id(t)
            ));
        }
    }
    Ok(out)
}

fn load_workspace_projects(store: &GraphStore) -> Vec<(String, String, String)> {
    let wk = node_kinds_in_sql(PROJECT_AND_WORKLOAD_KINDS);
    let rows = store
        .execute_sql(
            &format!(
                "SELECT id, coalesce(name, id), coalesce(path, file_path, '') \
                 FROM nodes WHERE kind = {} ORDER BY lower(coalesce(name, id));",
                NodeKind::Project.id()
            ),
            &BTreeMap::new(),
        )
        .or_else(|_| {
            store.execute_sql(
                &format!(
                    "SELECT id, coalesce(name, id), coalesce(path, file_path, '') \
                     FROM nodes WHERE kind IN ({wk}) ORDER BY lower(coalesce(name, id));"
                ),
                &BTreeMap::new(),
            )
        })
        .map(|r| r.rows)
        .unwrap_or_default();

    rows.into_iter()
        .map(|r| {
            (
                r.first().and_then(Value::as_str).unwrap_or("").to_owned(),
                r.get(1).and_then(Value::as_str).unwrap_or("").to_owned(),
                r.get(2).and_then(Value::as_str).unwrap_or("").to_owned(),
            )
        })
        .collect()
}

fn select_target_project<'a>(
    projects: &'a [(String, String, String)],
    scope: Option<&str>,
) -> Option<&'a (String, String, String)> {
    if let Some(sc) = scope.map(strip_ui_prefix).filter(|s| !s.is_empty()) {
        if let Some(exact) = projects.iter().find(|(_, nm, p)| {
            nm.eq_ignore_ascii_case(&sc) || p.eq_ignore_ascii_case(&sc)
        }) {
            return Some(exact);
        }
        let low = sc.to_ascii_lowercase();
        if let Some(sub) = projects
            .iter()
            .find(|(_, nm, _)| nm.to_ascii_lowercase().contains(&low))
        {
            return Some(sub);
        }
    }
    projects.first()
}

fn count_project_files(store: &GraphStore, proj_path: &str) -> i64 {
    if proj_path.is_empty() {
        return 1;
    }
    let mut params = BTreeMap::new();
    params.insert("p".into(), json!(format!("{}%", proj_path.to_ascii_lowercase())));
    store
        .execute_sql(
            &format!(
                "SELECT count(*) FROM nodes WHERE kind = {} AND lower(coalesce(file_path, path, '')) LIKE @p;",
                NodeKind::File.id()
            ),
            &params,
        )
        .ok()
        .and_then(|r| r.rows.first().and_then(|row| row.first()).and_then(Value::as_i64))
        .unwrap_or(1)
        .max(1)
}

fn sanitize_mermaid_id(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len() + 4);
    out.push('n');
    for ch in raw.chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch);
        } else {
            out.push('_');
        }
    }
    out
}

fn escape_mermaid_label(raw: &str) -> String {
    raw.replace('"', "'").replace(['\r', '\n'], " ")
}
