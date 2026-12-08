//! Project-scoped projections (`ProjectMap`, `ProjectDependencies`, `ServiceFlow`)
//! and plain-text Mermaid/C4 diagram exporter (`/api/diagram`).

use crate::evidence::parse_props_obj;
use crate::routes::ServerContext;
use ce_ontology::{
    NodeKind, RelationshipKind, decode_rel_kind, node_kinds_in_sql, rel_kinds_in_sql,
};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

/// Builds `ProjectMap` (`GET /api/view?view=project-map&scope=...`, WS `view=projectmap`).
pub fn build_project_map_dto(ctx: &ServerContext, scope: Option<&str>) -> Result<Value, String> {
    crate::project_map::build_project_map_json(ctx, scope)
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

    struct ProjDepNode {
        id: String,
        kind: &'static str,
        name: String,
        file_path: String,
        props: serde_json::Map<String, Value>,
    }

    struct ProjDepEdge {
        id: String,
        source: String,
        target: String,
        kind: &'static str,
        category: &'static str,
        props: serde_json::Map<String, Value>,
    }

    let mut nodes_by_id: BTreeMap<String, ProjDepNode> = BTreeMap::new();
    let mut nid_to_id: HashMap<i64, String> = HashMap::new();
    let mut adjacency: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    let project_count = proj_rows.len();

    for r in proj_rows {
        let nid = r.first().and_then(Value::as_i64).unwrap_or(0);
        let id = r.get(1).and_then(Value::as_str).unwrap_or("").to_owned();
        let name = r.get(3).and_then(Value::as_str).unwrap_or(&id).to_owned();
        if id.is_empty() || name.is_empty() {
            continue;
        }
        let fp = r.get(4).and_then(Value::as_str).unwrap_or("").to_owned();
        let props = parse_props_obj(r.get(5));
        let lang = props
            .get("project_type")
            .or_else(|| props.get("language"))
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned();
        let fw = props
            .get("framework")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned();
        let raw_entity_kind = props
            .get("entity_kind")
            .or_else(|| props.get("primary_role"))
            .or_else(|| props.get("role"))
            .and_then(Value::as_str)
            .unwrap_or("");
        let prop_is_lib = props
            .get("is_library")
            .and_then(|v| v.as_bool().or_else(|| v.as_str().map(|s| s.eq_ignore_ascii_case("true"))))
            .unwrap_or(false);
        let prop_is_test = props
            .get("is_test")
            .and_then(|v| v.as_bool().or_else(|| v.as_str().map(|s| s.eq_ignore_ascii_case("true"))))
            .unwrap_or(false);

        let node_kind = if prop_is_test || raw_entity_kind.eq_ignore_ascii_case("Test") || raw_entity_kind.eq_ignore_ascii_case("TestSuite") {
            "TestSuite"
        } else if raw_entity_kind.eq_ignore_ascii_case("Service") {
            "Service"
        } else if raw_entity_kind.eq_ignore_ascii_case("App") || raw_entity_kind.eq_ignore_ascii_case("FrontendApp") {
            "App"
        } else if raw_entity_kind.eq_ignore_ascii_case("Worker") {
            "Worker"
        } else if raw_entity_kind.eq_ignore_ascii_case("CliTool") || raw_entity_kind.eq_ignore_ascii_case("ScriptProject") {
            "CliTool"
        } else if prop_is_lib || raw_entity_kind.eq_ignore_ascii_case("Library") || raw_entity_kind.eq_ignore_ascii_case("SharedLibrary") {
            "Library"
        } else {
            "Project"
        };

        let is_lib = prop_is_lib || node_kind == "Library";
        let is_test = prop_is_test || node_kind == "TestSuite";
        let entity_kind_str = if !raw_entity_kind.is_empty() {
            match raw_entity_kind {
                "FrontendApp" => "App",
                "SharedLibrary" => "Library",
                "TestSuite" => "Test",
                other => other,
            }
        } else {
            node_kind
        };

        let mut out_props = serde_json::Map::new();
        out_props.insert("language".to_owned(), json!(lang));
        if !fw.is_empty() {
            out_props.insert("framework".to_owned(), json!(fw));
        }
        out_props.insert("entity_kind".to_owned(), json!(entity_kind_str));
        out_props.insert("is_library".to_owned(), json!(if is_lib { "true" } else { "false" }));
        out_props.insert("is_test".to_owned(), json!(if is_test { "true" } else { "false" }));

        nid_to_id.insert(nid, id.clone());
        adjacency.insert(id.clone(), BTreeSet::new());
        nodes_by_id.insert(
            id.clone(),
            ProjDepNode {
                id,
                kind: node_kind,
                name,
                file_path: fp,
                props: out_props,
            },
        );
    }

    let edge_rows = store
        .execute_sql(
            &format!(
                "SELECT e.from_id, e.to_id, e.kind \
                 FROM edges e \
                 JOIN nodes s ON s.nid = e.from_id \
                 JOIN nodes t ON t.nid = e.to_id \
                 WHERE e.kind IN ({}, {}) \
                   AND s.kind = {} \
                   AND t.kind = {} \
                   AND e.from_id <> e.to_id;",
                RelationshipKind::DependsOn.id(),
                RelationshipKind::ServiceCall.id(),
                NodeKind::Project.id(),
                NodeKind::Project.id()
            ),
            &empty,
        )
        .map(|r| r.rows)
        .unwrap_or_default();

    let mut edges: Vec<ProjDepEdge> = Vec::new();
    let mut seen_edges: HashSet<(String, String, i64)> = HashSet::new();
    let svc_call_id = i64::from(RelationshipKind::ServiceCall.id());

    for r in edge_rows {
        let f = r.first().and_then(Value::as_i64).unwrap_or(0);
        let t = r.get(1).and_then(Value::as_i64).unwrap_or(0);
        let k = r.get(2).and_then(Value::as_i64).unwrap_or(0);
        let (Some(src), Some(tgt)) = (nid_to_id.get(&f), nid_to_id.get(&t)) else {
            continue;
        };
        if src == tgt || !seen_edges.insert((src.clone(), tgt.clone(), k)) {
            continue;
        }
        if let Some(adj) = adjacency.get_mut(src) {
            adj.insert(tgt.clone());
        }
        let (rel_pascal, rel_cypher, category) = if k == svc_call_id {
            ("ServiceCall", "SERVICE_CALL", "service_call")
        } else {
            ("DependsOn", "DEPENDS_ON", "library")
        };
        edges.push(ProjDepEdge {
            id: format!("{src}->{tgt}:{rel_pascal}"),
            source: src.clone(),
            target: tgt.clone(),
            kind: rel_cypher,
            category,
            props: serde_json::Map::new(),
        });
    }

    // Tarjan strongly connected components (`component.len() > 1`)
    let cycles = find_tarjan_sccs(&adjacency);
    let mut cycle_node_to_group: HashMap<String, String> = HashMap::new();
    for (idx, comp) in cycles.iter().enumerate() {
        let group_label = format!("cycle-{}", idx + 1);
        for node_id in comp {
            cycle_node_to_group.insert(node_id.clone(), group_label.clone());
            if let Some(n) = nodes_by_id.get_mut(node_id) {
                n.props.insert("in_cycle".to_owned(), json!("true"));
                n.props.insert("cycle_group".to_owned(), json!(group_label));
            }
        }
    }
    for e in &mut edges {
        if let (Some(sg), Some(tg)) = (
            cycle_node_to_group.get(&e.source),
            cycle_node_to_group.get(&e.target),
        )
            && sg == tg
        {
            e.props.insert("in_cycle".to_owned(), json!("true"));
            e.props.insert("cycle_group".to_owned(), json!(sg));
        }
    }

    // Assign fan-in, fan-out, and topological BFS orbital tiers (`0..4`), matching C# `AssignProjectDependencyOrbitTiers`.
    let is_test_node = |n: &ProjDepNode| -> bool {
        n.kind == "TestSuite"
            || n.props.get("is_test").and_then(Value::as_str) == Some("true")
            || n.props
                .get("entity_kind")
                .and_then(Value::as_str)
                .is_some_and(|s| s.eq_ignore_ascii_case("Test"))
    };

    let mut fan_in: HashMap<String, usize> = HashMap::new();
    let mut fan_out: HashMap<String, usize> = HashMap::new();
    let mut prod_in: HashMap<String, usize> = HashMap::new();
    let mut prod_out: HashMap<String, usize> = HashMap::new();
    let mut prod_adj: HashMap<String, Vec<String>> = HashMap::new();

    for id in nodes_by_id.keys() {
        fan_in.insert(id.clone(), 0);
        fan_out.insert(id.clone(), 0);
        prod_in.insert(id.clone(), 0);
        prod_out.insert(id.clone(), 0);
        prod_adj.insert(id.clone(), Vec::new());
    }
    for e in &edges {
        if e.source == e.target {
            continue;
        }
        if let Some(v) = fan_out.get_mut(&e.source) {
            *v += 1;
        }
        if let Some(v) = fan_in.get_mut(&e.target) {
            *v += 1;
        }
        if let (Some(sn), Some(tn)) = (nodes_by_id.get(&e.source), nodes_by_id.get(&e.target))
            && !is_test_node(sn)
            && !is_test_node(tn)
        {
            if let Some(v) = prod_out.get_mut(&e.source) {
                *v += 1;
            }
            if let Some(v) = prod_in.get_mut(&e.target) {
                *v += 1;
            }
            if let Some(adj) = prod_adj.get_mut(&e.source) {
                adj.push(e.target.clone());
            }
        }
    }

    let non_test_ids: Vec<String> = nodes_by_id
        .values()
        .filter(|n| !is_test_node(n))
        .map(|n| n.id.clone())
        .collect();

    let mut entry_roots: Vec<String> = non_test_ids
        .iter()
        .filter(|id| {
            nodes_by_id.get(*id).is_some_and(|n| {
                n.kind == "App"
                    || n.props
                        .get("entity_kind")
                        .and_then(Value::as_str)
                        .is_some_and(|s| s.eq_ignore_ascii_case("App"))
            })
        })
        .cloned()
        .collect();

    if entry_roots.is_empty() {
        let wl_ids: Vec<String> = non_test_ids
            .iter()
            .filter(|id| {
                nodes_by_id
                    .get(*id)
                    .is_some_and(|n| matches!(n.kind, "Service" | "CliTool" | "Worker"))
            })
            .cloned()
            .collect();
        entry_roots = wl_ids
            .iter()
            .filter(|id| prod_in.get(*id).copied().unwrap_or(0) == 0 && prod_out.get(*id).copied().unwrap_or(0) > 0)
            .cloned()
            .collect();
        if entry_roots.is_empty() {
            entry_roots = wl_ids
                .iter()
                .filter(|id| prod_in.get(*id).copied().unwrap_or(0) == 0)
                .cloned()
                .collect();
        }
        if entry_roots.is_empty() && !wl_ids.is_empty() {
            entry_roots = wl_ids;
        }
    }
    if entry_roots.is_empty() && !non_test_ids.is_empty() {
        entry_roots = non_test_ids
            .iter()
            .filter(|id| prod_in.get(*id).copied().unwrap_or(0) == 0 && prod_out.get(*id).copied().unwrap_or(0) > 0)
            .cloned()
            .collect();
        if entry_roots.is_empty() {
            let min_in = non_test_ids
                .iter()
                .map(|id| prod_in.get(id).copied().unwrap_or(0))
                .min()
                .unwrap_or(0);
            entry_roots = non_test_ids
                .iter()
                .filter(|id| prod_in.get(*id).copied().unwrap_or(0) == min_in)
                .cloned()
                .collect();
        }
    }

    let mut bfs_depth: HashMap<String, usize> = HashMap::new();
    let mut via_parent: HashMap<String, String> = HashMap::new();
    let mut queue: std::collections::VecDeque<String> = std::collections::VecDeque::new();
    for root_id in entry_roots {
        bfs_depth.insert(root_id.clone(), 0);
        queue.push_back(root_id);
    }
    while let Some(curr) = queue.pop_front() {
        let next_depth = bfs_depth[&curr] + 1;
        let parent_name = nodes_by_id
            .get(&curr)
            .map(|n| n.name.clone())
            .unwrap_or_else(|| curr.clone());
        if let Some(neighbors) = prod_adj.get(&curr) {
            for next_id in neighbors {
                if !bfs_depth.contains_key(next_id) {
                    bfs_depth.insert(next_id.clone(), next_depth);
                    via_parent.insert(next_id.clone(), parent_name.clone());
                    queue.push_back(next_id.clone());
                }
            }
        }
    }

    for (id, node) in &mut nodes_by_id {
        let in_c = fan_in.get(id).copied().unwrap_or(0);
        let out_c = fan_out.get(id).copied().unwrap_or(0);
        node.props.insert("fan_in".to_owned(), json!(in_c.to_string()));
        node.props.insert("fan_out".to_owned(), json!(out_c.to_string()));

        let (tier, tier_label, tier_reason) = if is_test_node(node) {
            (
                4usize,
                "Test & Verification Suites",
                "Test or benchmark project".to_owned(),
            )
        } else if let Some(&depth) = bfs_depth.get(id) {
            let parent = via_parent
                .get(id)
                .map(String::as_str)
                .unwrap_or("parent layer");
            match depth {
                0 => (
                    0,
                    "Entry Points & Applications",
                    format!(
                        "Topological entry point ({}, depends on {out_c} project(s))",
                        node.kind
                    ),
                ),
                1 => (
                    1,
                    "First-Layer Dependencies",
                    format!(
                        "Direct 1-hop dependency of entry point {}",
                        via_parent.get(id).map(String::as_str).unwrap_or("root")
                    ),
                ),
                2 => (
                    2,
                    "Second-Layer Services & Modules",
                    format!("Topological depth 2 via {parent}"),
                ),
                _ => (
                    3,
                    "Core, Foundation & Internal Projects",
                    format!("Topological depth {depth} via {parent}"),
                ),
            }
        } else {
            (
                3,
                "Core, Foundation & Internal Projects",
                format!(
                    "Internal {} with no direct path from entry point (fan-in {in_c}, fan-out {out_c})",
                    node.kind
                ),
            )
        };

        node.props.insert("tier".to_owned(), json!(tier.to_string()));
        node.props.insert("tier_label".to_owned(), json!(tier_label));
        node.props.insert("tier_reason".to_owned(), json!(tier_reason));
    }

    // Optional scope filter: keep focused project + direct 1-hop upstream/downstream neighbors.
    if let Some(trimmed_scope) = scope.map(str::trim).filter(|s| !s.is_empty()) {
        let matched: HashSet<String> = nodes_by_id
            .values()
            .filter(|n| {
                n.id.eq_ignore_ascii_case(trimmed_scope)
                    || n.name.eq_ignore_ascii_case(trimmed_scope)
            })
            .map(|n| n.id.clone())
            .collect();
        if !matched.is_empty() {
            let mut keep = matched.clone();
            for e in &edges {
                if matched.contains(&e.source) {
                    keep.insert(e.target.clone());
                }
                if matched.contains(&e.target) {
                    keep.insert(e.source.clone());
                }
            }
            nodes_by_id.retain(|id, _| keep.contains(id));
            edges.retain(|e| keep.contains(&e.source) && keep.contains(&e.target));
        }
    }

    if include_packages {
        let pkg_rows = store
            .execute_sql(
                &format!(
                    "SELECT e.from_id, p.id, coalesce(p.name, p.id), json(p.properties) \
                     FROM edges e \
                     JOIN nodes p ON p.nid = e.to_id \
                     WHERE e.kind = {} AND p.kind = {} LIMIT 300;",
                    RelationshipKind::DependsOn.id(),
                    NodeKind::Package.id()
                ),
                &empty,
            )
            .map(|r| r.rows)
            .unwrap_or_default();
        let dep_on_id = i64::from(RelationshipKind::DependsOn.id());
        for r in pkg_rows {
            let from_nid = r.first().and_then(Value::as_i64).unwrap_or(0);
            let Some(src_id) = nid_to_id.get(&from_nid).cloned() else {
                continue;
            };
            if !nodes_by_id.contains_key(&src_id) {
                continue;
            }
            let pkg_id = r.get(1).and_then(Value::as_str).unwrap_or("").to_owned();
            let pkg_name = r.get(2).and_then(Value::as_str).unwrap_or(&pkg_id).to_owned();
            let props = parse_props_obj(r.get(3));
            if props.get("is_local").and_then(Value::as_bool) == Some(true) {
                continue;
            }
            nodes_by_id.entry(pkg_id.clone()).or_insert_with(|| {
                let mut pmap = serde_json::Map::new();
                pmap.insert(
                    "version".to_owned(),
                    json!(props.get("version").and_then(Value::as_str).unwrap_or("")),
                );
                pmap.insert(
                    "ecosystem".to_owned(),
                    json!(props.get("ecosystem").and_then(Value::as_str).unwrap_or("")),
                );
                pmap.insert("entity_kind".to_owned(), json!("Package"));
                pmap.insert("tier".to_owned(), json!("5"));
                pmap.insert("tier_label".to_owned(), json!("External Packages"));
                pmap.insert(
                    "tier_reason".to_owned(),
                    json!("External third-party package dependency"),
                );
                ProjDepNode {
                    id: pkg_id.clone(),
                    kind: "Library",
                    name: pkg_name,
                    file_path: String::new(),
                    props: pmap,
                }
            });
            if seen_edges.insert((src_id.clone(), pkg_id.clone(), dep_on_id)) {
                edges.push(ProjDepEdge {
                    id: format!("{src_id}->{pkg_id}:DependsOn"),
                    source: src_id,
                    target: pkg_id,
                    kind: "DEPENDS_ON",
                    category: "library",
                    props: serde_json::Map::new(),
                });
            }
        }
    }

    let mut sorted_nodes: Vec<ProjDepNode> = nodes_by_id.into_values().collect();
    sorted_nodes.sort_by(|a, b| {
        a.name
            .to_ascii_lowercase()
            .cmp(&b.name.to_ascii_lowercase())
            .then_with(|| a.id.cmp(&b.id))
    });

    let nodes_json: Vec<Value> = sorted_nodes
        .into_iter()
        .map(|n| {
            json!({
                "id": n.id,
                "kind": n.kind,
                "name": n.name,
                "displayName": n.name,
                "filePath": n.file_path,
                "properties": n.props
            })
        })
        .collect();

    let edges_json: Vec<Value> = edges
        .into_iter()
        .map(|e| {
            json!({
                "id": e.id,
                "source": e.source,
                "target": e.target,
                "kind": e.kind,
                "category": e.category,
                "properties": e.props
            })
        })
        .collect();

    Ok(json!({
        "nodes": nodes_json,
        "edges": edges_json,
        "metadata": {
            "view": "project-dependencies",
            "scope": scope.unwrap_or(""),
            "cycle_count": cycles.len().to_string(),
            "project_count": project_count.to_string()
        }
    }))
}

fn find_tarjan_sccs(adjacency: &BTreeMap<String, BTreeSet<String>>) -> Vec<Vec<String>> {
    struct TarjanState<'a> {
        adj: &'a BTreeMap<String, BTreeSet<String>>,
        index: usize,
        indices: HashMap<String, usize>,
        low_link: HashMap<String, usize>,
        on_stack: HashSet<String>,
        stack: Vec<String>,
        cycles: Vec<Vec<String>>,
    }

    fn strong_connect(v: &str, st: &mut TarjanState<'_>) {
        let cur_idx = st.index;
        st.indices.insert(v.to_owned(), cur_idx);
        st.low_link.insert(v.to_owned(), cur_idx);
        st.index += 1;
        st.stack.push(v.to_owned());
        st.on_stack.insert(v.to_owned());

        if let Some(neighbors) = st.adj.get(v) {
            for w in neighbors {
                if !st.indices.contains_key(w) {
                    strong_connect(w, st);
                    let low_w = st.low_link[w];
                    if let Some(low_v) = st.low_link.get_mut(v)
                        && low_w < *low_v
                    {
                        *low_v = low_w;
                    }
                } else if st.on_stack.contains(w) {
                    let idx_w = st.indices[w];
                    if let Some(low_v) = st.low_link.get_mut(v)
                        && idx_w < *low_v
                    {
                        *low_v = idx_w;
                    }
                }
            }
        }

        if st.low_link[v] == st.indices[v] {
            let mut comp = Vec::new();
            while let Some(w) = st.stack.pop() {
                st.on_stack.remove(&w);
                let done = w == v;
                comp.push(w);
                if done {
                    break;
                }
            }
            if comp.len() > 1 {
                st.cycles.push(comp);
            }
        }
    }

    let mut st = TarjanState {
        adj: adjacency,
        index: 0,
        indices: HashMap::new(),
        low_link: HashMap::new(),
        on_stack: HashSet::new(),
        stack: Vec::new(),
        cycles: Vec::new(),
    };

    for node in adjacency.keys() {
        if !st.indices.contains_key(node) {
            strong_connect(node, &mut st);
        }
    }
    st.cycles
}

/// Builds `ServiceFlow` (`GET /api/dependencies`, WS `GET_DEPENDENCIES_REQUEST`, `view=c2|flow|serviceflow`).
pub fn build_service_flow_dto(ctx: &ServerContext, scope: Option<&str>) -> Result<Value, String> {
    crate::topology::build_service_flow_json(ctx, scope)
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
