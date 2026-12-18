//! Project-scoped projections (`ProjectMap`, `ProjectDependencies`, `ServiceFlow`)
//! and plain-text Mermaid/C4 diagram exporter (`/api/diagram`).

use crate::evidence::parse_props_obj;
use crate::routes::ServerContext;
use ce_ontology::{
    NodeKind, RelationshipKind, decode_rel_kind, node_kinds_in_sql, rel_kinds_in_sql,
};
use ce_storage::GraphStore;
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
    build_project_dependencies_dto_with_limits(ctx, scope, include_packages, None)
}

/// Builds `ProjectDependencies` with optional server-side size guard.
/// When unscoped and the project count exceeds `limits.max_nodes`, short-circuits
/// before running full-graph symbol call aggregation (`load_project_cross_call_counts`).
pub fn build_project_dependencies_dto_with_limits(
    ctx: &ServerContext,
    scope: Option<&str>,
    include_packages: bool,
    limits: Option<crate::views::GraphSizeLimits>,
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
    let mut name_low_to_id: HashMap<String, String> = HashMap::new();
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
        let prop_bool = |key: &str| {
            props
                .get(key)
                .and_then(|v| v.as_bool().or_else(|| v.as_str().map(|s| s == "true" || s == "True")))
                .unwrap_or(false)
        };
        let prop_is_lib = prop_bool("is_library");
        let prop_is_test = prop_bool("is_test");

        let parsed_entity_kind = NodeKind::from_label(raw_entity_kind);
        let node_kind = if prop_is_test
            || matches!(parsed_entity_kind, Some(NodeKind::TestSuite | NodeKind::Test))
        {
            "TestSuite"
        } else if prop_is_lib
            || matches!(
                parsed_entity_kind,
                Some(NodeKind::Library | NodeKind::SharedLibrary)
            )
        {
            "Library"
        } else if raw_entity_kind.eq_ignore_ascii_case("ScriptProject") {
            "CliTool"
        } else {
            match parsed_entity_kind {
                Some(NodeKind::Service) => "Service",
                Some(NodeKind::App) => "App",
                Some(NodeKind::Worker) => "Worker",
                Some(NodeKind::CliTool) => "CliTool",
                _ => "Project",
            }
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
        name_low_to_id.entry(name.to_ascii_lowercase()).or_insert_with(|| id.clone());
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

    let mut available_projects: Vec<Value> = nodes_by_id
        .values()
        .map(|n| json!({ "id": n.id, "name": n.name, "kind": n.kind }))
        .collect();
    available_projects.sort_by(|a, b| {
        let an = a.get("name").and_then(Value::as_str).unwrap_or("");
        let bn = b.get("name").and_then(Value::as_str).unwrap_or("");
        an.to_ascii_lowercase().cmp(&bn.to_ascii_lowercase())
    });
    let available_projects_json =
        serde_json::to_string(&available_projects).unwrap_or_else(|_| "[]".into());

    let trimmed_scope = scope.map(str::trim).filter(|s| !s.is_empty());
    if trimmed_scope.is_none()
        && let Some(lim) = limits
        && lim.exceeds_nodes(nodes_by_id.len())
    {
        let proj_edge_count = store
            .execute_sql(
                &format!(
                    "SELECT count(*) \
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
            .ok()
            .and_then(|r| r.rows.first().and_then(|row| row.first()).and_then(Value::as_u64))
            .map(|c| c as usize);
        let mut extra = serde_json::Map::new();
        extra.insert("scope".into(), json!(""));
        extra.insert("project_count".into(), json!(project_count.to_string()));
        extra.insert("availableProjects".into(), json!(available_projects_json));
        return Ok(crate::views::build_graph_too_large_dto(
            "project-dependencies",
            Some("project-dependencies"),
            nodes_by_id.len(),
            proj_edge_count,
            lim,
            extra,
        ));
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

    let cross_call_counts = load_project_cross_call_counts(&store, &name_low_to_id);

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
        let mut eprops = serde_json::Map::new();
        let (dc, tr) = cross_call_counts
            .get(&(src.clone(), tgt.clone()))
            .copied()
            .unwrap_or((0, 0));
        eprops.insert("direct_call_count".to_owned(), json!(dc.to_string()));
        eprops.insert("type_ref_count".to_owned(), json!(tr.to_string()));
        edges.push(ProjDepEdge {
            id: format!("{src}->{tgt}:{rel_pascal}"),
            source: src.clone(),
            target: tgt.clone(),
            kind: rel_cypher,
            category,
            props: eprops,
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
                .and_then(NodeKind::from_label)
                .is_some_and(|k| matches!(k, NodeKind::Test | NodeKind::TestSuite))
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
    let has_tests = nodes_by_id.values().any(is_test_node);
    let reserved_tail = usize::from(has_tests) + usize::from(include_packages);
    let max_code_orbits = MAX_DYNAMIC_ORBITS.saturating_sub(reserved_tail).max(1);

    let prod_edges: Vec<(String, String)> = prod_adj
        .iter()
        .flat_map(|(src, targets)| targets.iter().map(move |tgt| (src.clone(), tgt.clone())))
        .collect();

    let (code_orbits, raw_depths, max_code_orbit) =
        compute_topological_orbit_layers(&non_test_ids, &prod_edges, max_code_orbits);

    let test_tier = if non_test_ids.is_empty() {
        0
    } else {
        (max_code_orbit + 1).min(MAX_DYNAMIC_ORBITS - 1)
    };
    let pkg_tier = if non_test_ids.is_empty() && !has_tests {
        0
    } else if has_tests {
        (test_tier + 1).min(MAX_DYNAMIC_ORBITS - 1)
    } else {
        (max_code_orbit + 1).min(MAX_DYNAMIC_ORBITS - 1)
    };

    for (id, node) in &mut nodes_by_id {
        let in_c = fan_in.get(id).copied().unwrap_or(0);
        let out_c = fan_out.get(id).copied().unwrap_or(0);
        node.props.insert("fan_in".to_owned(), json!(in_c.to_string()));
        node.props.insert("fan_out".to_owned(), json!(out_c.to_string()));

        let (tier, tier_label, tier_reason) = if is_test_node(node) {
            (
                test_tier,
                "Test & Verification Suites".to_owned(),
                "Test or benchmark project".to_owned(),
            )
        } else {
            let orbit = code_orbits.get(id).copied().unwrap_or(0);
            let raw_depth = raw_depths.get(id).copied().unwrap_or(0);
            let label = if orbit == 0 {
                "Entry Points & Roots".to_owned()
            } else if max_code_orbit >= 2 && orbit == max_code_orbit {
                "Core & Foundation".to_owned()
            } else {
                format!("Layer {orbit}")
            };
            let reason = if raw_depth == 0 {
                format!(
                    "Topological root ({}, in-degree 0, depends on {out_c} project(s))",
                    node.kind
                )
            } else {
                format!("Topological depth {raw_depth} (longest dependency chain from roots)")
            };
            (orbit, label, reason)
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
            for (src, tgt) in cross_call_counts.keys() {
                if matched.contains(src) {
                    keep.insert(tgt.clone());
                }
                if matched.contains(tgt) {
                    keep.insert(src.clone());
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
                pmap.insert("tier".to_owned(), json!(pkg_tier.to_string()));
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

    let call_edges_list: Vec<Value> = cross_call_counts
        .iter()
        .filter(|((src, tgt), (cc, tr))| {
            (*cc > 0 || *tr > 0) && nodes_by_id.contains_key(src) && nodes_by_id.contains_key(tgt)
        })
        .map(|((src, tgt), &(cc, tr))| {
            json!({
                "source": src,
                "target": tgt,
                "callCount": cc,
                "typeRefCount": tr
            })
        })
        .collect();
    let total_call_edges = cross_call_counts
        .iter()
        .filter(|((src, tgt), (cc, _))| {
            *cc > 0 && nodes_by_id.contains_key(src) && nodes_by_id.contains_key(tgt)
        })
        .count();
    let max_call_count = cross_call_counts
        .iter()
        .filter(|((src, tgt), _)| nodes_by_id.contains_key(src) && nodes_by_id.contains_key(tgt))
        .map(|(_, &(cc, _))| cc)
        .max()
        .unwrap_or(0);
    let call_edges_json = serde_json::to_string(&call_edges_list).unwrap_or_else(|_| "[]".into());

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

    let dto = json!({
        "nodes": nodes_json,
        "edges": edges_json,
        "metadata": {
            "view": "project-dependencies",
            "scope": scope.unwrap_or(""),
            "cycle_count": cycles.len().to_string(),
            "project_count": project_count.to_string(),
            "availableProjects": available_projects_json,
            "total_call_edges": total_call_edges.to_string(),
            "max_call_count": max_call_count.to_string(),
            "call_edges_json": call_edges_json
        }
    });
    Ok(crate::views::apply_graph_size_guard(dto, limits))
}

fn load_project_cross_call_counts(
    store: &GraphStore,
    name_low_to_id: &HashMap<String, String>,
) -> BTreeMap<(String, String), (usize, usize)> {
    let mut out: BTreeMap<(String, String), (usize, usize)> = BTreeMap::new();
    let calls_id = RelationshipKind::Calls.id();
    let type_rel_ids = rel_kinds_in_sql(&[
        RelationshipKind::UsesType,
        RelationshipKind::Implements,
        RelationshipKind::InheritsFrom,
        RelationshipKind::Inherits,
    ]);
    let test_kind = NodeKind::Test.id();
    let empty = BTreeMap::new();
    let sql = format!(
        "SELECT lower(coalesce(json_extract(a.properties, '$.project_name'), '')), \
                lower(coalesce(json_extract(b.properties, '$.project_name'), '')), \
                e.kind, count(*) \
         FROM edges e \
         JOIN nodes a ON a.nid = e.from_id \
         JOIN nodes b ON b.nid = e.to_id \
         WHERE (e.kind = {calls_id} OR e.kind IN ({type_rel_ids})) \
           AND coalesce(json_extract(a.properties, '$.project_name'), '') <> '' \
           AND coalesce(json_extract(b.properties, '$.project_name'), '') <> '' \
           AND lower(json_extract(a.properties, '$.project_name')) <> lower(json_extract(b.properties, '$.project_name')) \
           AND a.kind <> {test_kind} AND b.kind <> {test_kind} \
           AND coalesce(CAST(json_extract(a.properties, '$.is_test') AS TEXT), '') NOT IN ('1', 'true') \
           AND coalesce(CAST(json_extract(b.properties, '$.is_test') AS TEXT), '') NOT IN ('1', 'true') \
         GROUP BY 1, 2, 3;"
    );
    let rows = store
        .execute_sql(&sql, &empty)
        .map(|r| r.rows)
        .unwrap_or_default();
    let calls_i64 = i64::from(calls_id);
    for r in rows {
        let src_name = r.first().and_then(Value::as_str).unwrap_or("");
        let tgt_name = r.get(1).and_then(Value::as_str).unwrap_or("");
        let rkind = r.get(2).and_then(Value::as_i64).unwrap_or(0);
        let cnt = r.get(3).and_then(Value::as_i64).unwrap_or(0).max(0) as usize;
        if cnt == 0 {
            continue;
        }
        let (Some(src_id), Some(tgt_id)) = (name_low_to_id.get(src_name), name_low_to_id.get(tgt_name)) else {
            continue;
        };
        if src_id == tgt_id {
            continue;
        }
        let entry = out.entry((src_id.clone(), tgt_id.clone())).or_insert((0, 0));
        if rkind == calls_i64 {
            entry.0 += cnt;
        } else {
            entry.1 += cnt;
        }
    }
    out
}

pub(crate) const MAX_DYNAMIC_ORBITS: usize = 10;

/// Computes deterministic topological orbit layers via Tarjan SCC condensation +
/// Kahn longest-path layering on the condensed DAG.
///
/// Guarantees:
/// - For every acyclic edge `u -> v`, `raw_depth[u] < raw_depth[v]`.
/// - Cycles (SCCs with >1 node) share the same topological level.
/// - Number of orbits is dynamic (`1..=max_orbits`), compressing monotonically only when
///   `max_depth + 1 > max_orbits`.
pub(crate) fn compute_topological_orbit_layers(
    node_ids: &[String],
    edges: &[(String, String)],
    max_orbits: usize,
) -> (HashMap<String, usize>, HashMap<String, usize>, usize) {
    if node_ids.is_empty() {
        return (HashMap::new(), HashMap::new(), 0);
    }

    let mut adj: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for id in node_ids {
        adj.entry(id.clone()).or_default();
    }
    for (src, tgt) in edges {
        if src != tgt
            && adj.contains_key(tgt)
            && let Some(neighbors) = adj.get_mut(src)
        {
            neighbors.insert(tgt.clone());
        }
    }

    // 1. Full Tarjan SCC condensation (including singleton components)
    struct SccState<'a> {
        adj: &'a BTreeMap<String, BTreeSet<String>>,
        index: usize,
        indices: HashMap<String, usize>,
        low_link: HashMap<String, usize>,
        on_stack: HashSet<String>,
        stack: Vec<String>,
        sccs: Vec<Vec<String>>,
    }

    fn strong_connect(v: &str, st: &mut SccState<'_>) {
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
            st.sccs.push(comp);
        }
    }

    let mut st = SccState {
        adj: &adj,
        index: 0,
        indices: HashMap::new(),
        low_link: HashMap::new(),
        on_stack: HashSet::new(),
        stack: Vec::new(),
        sccs: Vec::new(),
    };
    for id in adj.keys() {
        if !st.indices.contains_key(id) {
            strong_connect(id, &mut st);
        }
    }

    let num_sccs = st.sccs.len();
    let mut node_to_scc: HashMap<String, usize> = HashMap::with_capacity(adj.len());
    for (cid, comp) in st.sccs.iter().enumerate() {
        for nid in comp {
            node_to_scc.insert(nid.clone(), cid);
        }
    }

    // 2. Build condensed DAG and run Kahn's longest-path layering
    let mut dag_adj: Vec<BTreeSet<usize>> = vec![BTreeSet::new(); num_sccs];
    let mut in_deg: Vec<usize> = vec![0; num_sccs];
    for (src, targets) in &adj {
        let sc = node_to_scc[src];
        for tgt in targets {
            let tc = node_to_scc[tgt];
            if sc != tc && dag_adj[sc].insert(tc) {
                in_deg[tc] += 1;
            }
        }
    }

    let orig_in_deg = in_deg.clone();
    let mut comp_depth: Vec<usize> = vec![0; num_sccs];
    let mut queue: std::collections::VecDeque<usize> = (0..num_sccs)
        .filter(|&c| in_deg[c] == 0)
        .collect();
    while let Some(c) = queue.pop_front() {
        let next_d = comp_depth[c] + 1;
        for &nxt in &dag_adj[c] {
            if next_d > comp_depth[nxt] {
                comp_depth[nxt] = next_d;
            }
            in_deg[nxt] -= 1;
            if in_deg[nxt] == 0 {
                queue.push_back(nxt);
            }
        }
    }

    // Place completely isolated nodes (in_deg == 0 && out_deg == 0) on the outermost code orbit
    // instead of bloating Orbit 0 at the center.
    let max_connected_depth = (0..num_sccs)
        .filter(|&c| !(orig_in_deg[c] == 0 && dag_adj[c].is_empty() && st.sccs[c].len() == 1))
        .map(|c| comp_depth[c])
        .max()
        .unwrap_or(0);
    if max_connected_depth > 0 {
        for c in 0..num_sccs {
            if orig_in_deg[c] == 0 && dag_adj[c].is_empty() && st.sccs[c].len() == 1 {
                comp_depth[c] = max_connected_depth;
            }
        }
    }

    // 3. Map raw topological depths onto dynamic orbits (capped at `max_orbits`)
    let max_depth = comp_depth.iter().copied().max().unwrap_or(0);
    let cap = max_orbits.max(1);
    let compress = |d: usize| -> usize {
        if max_depth < cap {
            d
        } else if cap <= 1 || d == 0 {
            0
        } else if d >= max_depth {
            cap - 1
        } else {
            1 + ((d - 1) * (cap - 2)) / (max_depth - 1)
        }
    };

    let mut orbit_by_id: HashMap<String, usize> = HashMap::with_capacity(adj.len());
    let mut raw_depth_by_id: HashMap<String, usize> = HashMap::with_capacity(adj.len());
    let mut max_orbit = 0usize;
    for (cid, comp) in st.sccs.iter().enumerate() {
        let raw_d = comp_depth[cid];
        let orb = compress(raw_d);
        if orb > max_orbit {
            max_orbit = orb;
        }
        for nid in comp {
            orbit_by_id.insert(nid.clone(), orb);
            raw_depth_by_id.insert(nid.clone(), raw_d);
        }
    }

    (orbit_by_id, raw_depth_by_id, max_orbit)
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

/// Builds C3 `Component` view (`GET /api/view?view=c3-components&scope=...`).
pub fn build_component_view_dto(ctx: &ServerContext, scope: Option<&str>) -> Result<Value, String> {
    let store = ctx.open_store()?;
    let empty = BTreeMap::new();
    let scope_trim = scope.map(str::trim).filter(|s| !s.is_empty()).unwrap_or("");

    let proj_sql = format!(
        "SELECT nid, id, kind, coalesce(name, id), coalesce(path, file_path, ''), \
                json_extract(properties, '$.is_test') \
         FROM nodes WHERE kind IN ({}) ORDER BY CASE WHEN kind = {} THEN 1 ELSE 0 END, lower(coalesce(name, id));",
        node_kinds_in_sql(&[
            NodeKind::Service,
            NodeKind::App,
            NodeKind::Worker,
            NodeKind::CliTool,
            NodeKind::Project,
            NodeKind::Library,
            NodeKind::TestSuite,
        ]),
        NodeKind::Project.id()
    );
    let proj_rows = store
        .execute_sql(&proj_sql, &empty)
        .map_err(|e| e.to_string())?
        .rows;

    let is_test_proj_row = |r: &&Vec<Value>| {
        let kid = r.get(2).and_then(Value::as_i64).unwrap_or(0) as i32;
        let kind_is_test = matches!(
            NodeKind::from_id(kid),
            Some(NodeKind::TestSuite | NodeKind::Test)
        );
        let prop_is_test = r.get(5).is_some_and(|v| {
            v.as_bool() == Some(true)
                || v.as_i64() == Some(1)
                || v.as_str().is_some_and(|s| s.eq_ignore_ascii_case("true"))
        });
        kind_is_test || prop_is_test
    };

    let selected_proj = if !scope_trim.is_empty() {
        let sl = scope_trim.to_ascii_lowercase();
        let row_matches_exact = |r: &&Vec<Value>| {
            let id = r.get(1).and_then(Value::as_str).unwrap_or("").to_ascii_lowercase();
            let nm = r.get(3).and_then(Value::as_str).unwrap_or("").to_ascii_lowercase();
            let fp = r.get(4).and_then(Value::as_str).unwrap_or("").replace('\\', "/").to_ascii_lowercase();
            id == sl || nm == sl || fp == sl
        };
        let has_non_empty_path = |r: &&Vec<Value>| {
            !r.get(4).and_then(Value::as_str).unwrap_or("").trim().is_empty()
        };
        proj_rows
            .iter()
            .find(|r| row_matches_exact(r) && has_non_empty_path(r))
            .or_else(|| proj_rows.iter().find(|r| row_matches_exact(r)))
            .or_else(|| {
                proj_rows.iter().find(|r| {
                    let fp = r.get(4).and_then(Value::as_str).unwrap_or("").replace('\\', "/").to_ascii_lowercase();
                    !is_test_proj_row(r) && fp.split('/').any(|seg| seg == sl)
                })
            })
            .or_else(|| {
                proj_rows.iter().find(|r| {
                    let fp = r.get(4).and_then(Value::as_str).unwrap_or("").replace('\\', "/").to_ascii_lowercase();
                    fp.contains(&sl)
                })
            })
    } else {
        proj_rows.first()
    };

    let mut scope_label = scope_trim.to_owned();
    let mut dir_prefix = String::new();
    let mut root_nid: Option<i64> = None;
    let mut selected_is_test = false;
    if let Some(pr) = selected_proj {
        root_nid = pr.first().and_then(Value::as_i64);
        let sel_name = pr.get(3).and_then(Value::as_str).unwrap_or("");
        if scope_label.is_empty() {
            scope_label = sel_name.to_owned();
        }
        let mut raw_p = pr.get(4).and_then(Value::as_str).unwrap_or("").replace('\\', "/");
        if raw_p.trim().is_empty()
            && !sel_name.is_empty()
            && let Some(alt) = proj_rows.iter().find(|r| {
                let nm = r.get(3).and_then(Value::as_str).unwrap_or("");
                let fp = r.get(4).and_then(Value::as_str).unwrap_or("");
                nm.eq_ignore_ascii_case(sel_name) && !fp.trim().is_empty()
            })
        {
            raw_p = alt.get(4).and_then(Value::as_str).unwrap_or("").replace('\\', "/");
        }
        let trimmed = raw_p.trim_matches('/');
        dir_prefix = if let Some((par, last)) = trimmed.rsplit_once('/')
            && last.contains('.')
            && !par.is_empty()
        {
            par.to_owned()
        } else {
            trimmed.to_owned()
        };
        selected_is_test = is_test_proj_row(&pr);
    }

    const MAX_COMPONENT_NODES: usize = 2000;
    const MAX_COMPONENT_EDGES: usize = 5000;
    let comp_kinds = node_kinds_in_sql(&[
        NodeKind::Type,
        NodeKind::Function,
        NodeKind::Endpoint,
        NodeKind::Database,
        NodeKind::Table,
        NodeKind::Topic,
        NodeKind::ExternalService,
    ]);
    let declared_in_kind = RelationshipKind::DeclaredIn.id();
    let file_is_test_sql = format!(
        "EXISTS(SELECT 1 FROM edges de JOIN nodes df ON df.nid = de.to_id \
         WHERE de.from_id = n.nid AND de.kind = {declared_in_kind} \
         AND (df.kind IN ({}) OR lower(coalesce(json_extract(df.properties, '$.is_test'), '')) IN ('1', 'true') \
              OR lower(coalesce(ce_enum_decode('ArtifactRole', json_extract(df.properties, '$.artifact_role')), '')) = 'test'))",
        node_kinds_in_sql(&[NodeKind::TestSuite, NodeKind::Test]),
    );
    let pref_low = dir_prefix.to_ascii_lowercase();
    let all_comp_rows = if !pref_low.is_empty() {
        let pref_bs = pref_low.replace('/', "\\");
        let mut qparams = BTreeMap::new();
        qparams.insert("pref".into(), json!(format!("{pref_low}/%")));
        qparams.insert("pref_bs".into(), json!(format!("{pref_bs}\\%")));
        qparams.insert("eq_pref".into(), json!(&pref_low));
        qparams.insert("eq_pref_bs".into(), json!(&pref_bs));
        let n_fp = ce_ontology::node_file_path_sql("n");
        let n_fp_nn = format!("coalesce({n_fp}, n.path, '')");
        store
            .execute_sql(
                &format!(
                    "SELECT n.nid, n.id, n.kind, coalesce(n.name, n.id), {n_fp_nn}, json(n.properties), {file_is_test_sql} \
                     FROM nodes n WHERE n.kind IN ({comp_kinds}) \
                       AND (lower({n_fp_nn}) LIKE @pref \
                            OR lower({n_fp_nn}) LIKE @pref_bs \
                            OR lower({n_fp_nn}) = @eq_pref \
                            OR lower({n_fp_nn}) = @eq_pref_bs) \
                     ORDER BY lower(coalesce(n.name, n.id)) LIMIT {MAX_COMPONENT_NODES};"
                ),
                &qparams,
            )
            .map_err(|e| e.to_string())?
            .rows
    } else if !scope_trim.is_empty() {
        let sl = scope_trim.to_ascii_lowercase();
        let mut qparams = BTreeMap::new();
        qparams.insert("sl".into(), json!(&sl));
        qparams.insert("sl_like".into(), json!(format!("%{sl}%")));
        let n_fp = ce_ontology::node_file_path_sql("n");
        let n_fp_nn = format!("coalesce({n_fp}, n.path, '')");
        store
            .execute_sql(
                &format!(
                    "SELECT n.nid, n.id, n.kind, coalesce(n.name, n.id), {n_fp_nn}, json(n.properties), {file_is_test_sql} \
                     FROM nodes n WHERE n.kind IN ({comp_kinds}) \
                       AND (lower(n.id) = @sl OR lower(coalesce(n.name, '')) = @sl \
                            OR lower({n_fp_nn}) LIKE @sl_like) \
                     ORDER BY lower(coalesce(n.name, n.id)) LIMIT {MAX_COMPONENT_NODES};"
                ),
                &qparams,
            )
            .map_err(|e| e.to_string())?
            .rows
    } else {
        let n_fp = ce_ontology::node_file_path_sql("n");
        store
            .execute_sql(
                &format!(
                    "SELECT n.nid, n.id, n.kind, coalesce(n.name, n.id), coalesce({n_fp}, n.path, ''), json(n.properties), {file_is_test_sql} \
                     FROM nodes n WHERE n.kind IN ({comp_kinds}) \
                     ORDER BY lower(coalesce(n.name, n.id)) LIMIT 1000;"
                ),
                &empty,
            )
            .map_err(|e| e.to_string())?
            .rows
    };

    let mut nodes_by_nid: HashMap<i64, Value> = HashMap::new();
    let mut nid_to_id: HashMap<i64, String> = HashMap::new();
    let mut included_nids: HashSet<i64> = HashSet::new();

    for r in &all_comp_rows {
        let nid = r.first().and_then(Value::as_i64).unwrap_or(0);
        let id = r.get(1).and_then(Value::as_str).unwrap_or("").to_owned();
        let kid = r.get(2).and_then(Value::as_i64).unwrap_or(0) as i32;
        let kstr = ce_ontology::decode_node_kind(kid).unwrap_or("Type");
        let name = r.get(3).and_then(Value::as_str).unwrap_or(&id).to_owned();
        let fp = r.get(4).and_then(Value::as_str).unwrap_or("").replace('\\', "/");
        let props = parse_props_obj(r.get(5));
        let fp_low = fp.trim_matches('/').to_ascii_lowercase();
        let prop_is_test = props
            .get("is_test")
            .and_then(|v| v.as_bool().or_else(|| v.as_str().map(|s| s.eq_ignore_ascii_case("true"))))
            .unwrap_or(false)
            || props
                .get("artifact_role")
                .and_then(Value::as_str)
                .is_some_and(|role| {
                    serde_json::from_value::<ce_ontology::ArtifactRole>(Value::String(
                        role.to_ascii_lowercase(),
                    ))
                    .ok()
                        == Some(ce_ontology::ArtifactRole::Test)
                })
            || r.get(6).and_then(Value::as_i64).unwrap_or(0) != 0;
        let is_test_comp = !selected_is_test && prop_is_test;
        let in_scope = if is_test_comp {
            false
        } else if !pref_low.is_empty() {
            fp_low == pref_low || fp_low.starts_with(&format!("{pref_low}/"))
        } else if scope_trim.is_empty() {
            true
        } else {
            let sl = scope_trim.to_ascii_lowercase();
            id.eq_ignore_ascii_case(&sl)
                || name.eq_ignore_ascii_case(&sl)
                || fp_low.split('/').any(|seg| seg == sl)
        };
        if in_scope {
            included_nids.insert(nid);
            nid_to_id.insert(nid, id.clone());
            nodes_by_nid.insert(
                nid,
                json!({
                    "id": id,
                    "kind": kstr,
                    "name": name,
                    "displayName": name,
                    "filePath": fp,
                    "properties": props
                }),
            );
        }
    }

    if let Some(rnid) = root_nid {
        // Also pull direct CONTAINS / DEFINES / HAS_TYPE / OWNS children into scope.
        let contain_sql = rel_kinds_in_sql(&[
            RelationshipKind::Contains,
            RelationshipKind::Defines,
            RelationshipKind::DeclaresType,
            RelationshipKind::ExposesEndpoint,
        ]);
        let mut params = BTreeMap::new();
        params.insert("rnid".into(), json!(rnid));
        if let Ok(res) = store.execute_sql(
            &format!(
                "SELECT n.nid, n.id, n.kind, coalesce(n.name, n.id), coalesce(n.file_path, n.path, ''), json(n.properties) \
                 FROM edges e JOIN nodes n ON n.nid = e.to_id \
                 WHERE e.from_id = @rnid AND e.kind IN ({contain_sql}) AND n.kind IN ({comp_kinds}) \
                 LIMIT 500;"
            ),
            &params,
        ) {
            for r in res.rows {
                let tid = r.first().and_then(Value::as_i64).unwrap_or(0);
                if tid > 0 && included_nids.len() < MAX_COMPONENT_NODES {
                    let id = r.get(1).and_then(Value::as_str).unwrap_or("").to_owned();
                    let kid = r.get(2).and_then(Value::as_i64).unwrap_or(0) as i32;
                    let kstr = ce_ontology::decode_node_kind(kid).unwrap_or("Type");
                    let name = r.get(3).and_then(Value::as_str).unwrap_or(&id).to_owned();
                    let fp = r.get(4).and_then(Value::as_str).unwrap_or("").replace('\\', "/");
                    let props = parse_props_obj(r.get(5));
                    included_nids.insert(tid);
                    nid_to_id.insert(tid, id.clone());
                    nodes_by_nid.entry(tid).or_insert_with(|| {
                        json!({
                            "id": id,
                            "kind": kstr,
                            "name": name,
                            "displayName": name,
                            "filePath": fp,
                            "properties": props
                        })
                    });
                }
            }
        }
    }

    let edge_kinds = rel_kinds_in_sql(&[
        RelationshipKind::Calls,
        RelationshipKind::DependsOn,
        RelationshipKind::Inherits,
        RelationshipKind::Implements,
        RelationshipKind::UsesDb,
        RelationshipKind::ReadsFrom,
        RelationshipKind::WritesTo,
        RelationshipKind::PersistedIn,
        RelationshipKind::PublishesTo,
        RelationshipKind::SubscribesTo,
        RelationshipKind::CallsEndpoint,
        RelationshipKind::ExposedBy,
        RelationshipKind::Handles,
        RelationshipKind::Contains,
    ]);
    let mut edges_json = Vec::new();
    let mut seen_edges = HashSet::new();
    let mut extra_nids = HashSet::new();
    let mut pending_edges: Vec<(i64, i64, i32)> = Vec::new();
    if !included_nids.is_empty() {
        let mut inc_vec: Vec<i64> = included_nids.iter().copied().collect();
        inc_vec.sort_unstable();
        for chunk in inc_vec.chunks(400) {
            if pending_edges.len() >= MAX_COMPONENT_EDGES {
                break;
            }
            let in_sql = chunk
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>()
                .join(",");
            let rem = MAX_COMPONENT_EDGES - pending_edges.len();
            if let Ok(res) = store.execute_sql(
                &format!(
                    "SELECT from_id, to_id, kind FROM edges \
                     WHERE kind IN ({edge_kinds}) AND from_id IN ({in_sql}) LIMIT {rem};"
                ),
                &empty,
            ) {
                for r in res.rows {
                    let fid = r.first().and_then(Value::as_i64).unwrap_or(0);
                    let tid = r.get(1).and_then(Value::as_i64).unwrap_or(0);
                    let ek = r.get(2).and_then(Value::as_i64).unwrap_or(0) as i32;
                    if fid != tid {
                        if !nodes_by_nid.contains_key(&tid) {
                            extra_nids.insert(tid);
                        }
                        pending_edges.push((fid, tid, ek));
                    }
                }
            }
        }
    }
    if !extra_nids.is_empty() {
        let mut ext_vec: Vec<i64> = extra_nids.iter().copied().collect();
        ext_vec.sort_unstable();
        ext_vec.truncate(500);
        for chunk in ext_vec.chunks(400) {
            let in_sql = chunk
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>()
                .join(",");
            if let Ok(res) = store.execute_sql(
                &format!(
                    "SELECT nid, id, kind, coalesce(name, id), coalesce(file_path, path, ''), json(properties) \
                     FROM nodes WHERE nid IN ({in_sql}) AND kind IN ({comp_kinds});"
                ),
                &empty,
            ) {
                for r in res.rows {
                    let nid = r.first().and_then(Value::as_i64).unwrap_or(0);
                    let id = r.get(1).and_then(Value::as_str).unwrap_or("").to_owned();
                    let kid = r.get(2).and_then(Value::as_i64).unwrap_or(0) as i32;
                    let kstr = ce_ontology::decode_node_kind(kid).unwrap_or("Type");
                    let name = r.get(3).and_then(Value::as_str).unwrap_or(&id).to_owned();
                    let fp = r.get(4).and_then(Value::as_str).unwrap_or("").replace('\\', "/");
                    let props = parse_props_obj(r.get(5));
                    nid_to_id.insert(nid, id.clone());
                    nodes_by_nid.insert(
                        nid,
                        json!({
                            "id": id,
                            "kind": kstr,
                            "name": name,
                            "displayName": name,
                            "filePath": fp,
                            "properties": props
                        }),
                    );
                }
            }
        }
    }
    for (fid, tid, ek) in pending_edges {
        if included_nids.contains(&fid)
            && let (Some(src), Some(dst)) = (nid_to_id.get(&fid), nid_to_id.get(&tid))
            && seen_edges.insert((src.clone(), dst.clone(), ek))
        {
            included_nids.insert(tid);
            let kstr = decode_rel_kind(ek).unwrap_or("DEPENDS_ON");
            edges_json.push(json!({
                "id": format!("{src}->{dst}:{kstr}"),
                "source": src,
                "target": dst,
                "kind": kstr,
                "properties": {}
            }));
        }
    }

    let mut nodes_json: Vec<Value> = included_nids
        .into_iter()
        .filter_map(|nid| nodes_by_nid.remove(&nid))
        .collect();
    nodes_json.sort_by(|a, b| {
        let ka = a.get("name").and_then(Value::as_str).unwrap_or("");
        let kb = b.get("name").and_then(Value::as_str).unwrap_or("");
        ka.cmp(kb)
    });

    Ok(json!({
        "nodes": nodes_json,
        "edges": edges_json,
        "metadata": {
            "view": "Component",
            "scope": scope_label
        }
    }))
}

/// Builds `CallFlow` (`GET /api/view?view=call-flow&scope=...`, WS `view=callflow`).
pub fn build_call_flow_dto(ctx: &ServerContext, scope: Option<&str>) -> Result<Value, String> {
    let store = ctx.open_store()?;
    let empty = BTreeMap::new();
    let scope_trim = scope.map(str::trim).filter(|s| !s.is_empty()).unwrap_or("");
    let sl = scope_trim.to_ascii_lowercase();

    let node_kinds = node_kinds_in_sql(&[
        NodeKind::Endpoint,
        NodeKind::EntryPoint,
        NodeKind::Function,
        NodeKind::Type,
        NodeKind::Service,
        NodeKind::App,
        NodeKind::Worker,
        NodeKind::Database,
        NodeKind::Table,
        NodeKind::Topic,
        NodeKind::ExternalService,
    ]);

    let seed_rows = if !sl.is_empty() {
        let mut params = BTreeMap::new();
        params.insert("sl".into(), json!(&sl));
        params.insert("sl_like".into(), json!(format!("%{sl}%")));
        store
            .execute_sql(
                &format!(
                    "SELECT nid, id, kind, coalesce(name, id), coalesce(file_path, path, ''), json(properties) \
                     FROM nodes WHERE kind IN ({node_kinds}) \
                       AND (lower(id) = @sl OR lower(coalesce(name, '')) = @sl \
                            OR lower(id) LIKE @sl_like OR lower(coalesce(name, '')) LIKE @sl_like) \
                     ORDER BY CASE WHEN lower(id) = @sl OR lower(coalesce(name, '')) = @sl THEN 0 ELSE 1 END, \
                              lower(coalesce(name, id)) \
                     LIMIT 50;"
                ),
                &params,
            )
            .map_err(|e| e.to_string())?
            .rows
    } else {
        let entry_kinds = node_kinds_in_sql(&[NodeKind::Endpoint, NodeKind::EntryPoint]);
        let primary = store
            .execute_sql(
                &format!(
                    "SELECT nid, id, kind, coalesce(name, id), coalesce(file_path, path, ''), json(properties) \
                     FROM nodes WHERE kind IN ({entry_kinds}) \
                     ORDER BY lower(coalesce(name, id)) LIMIT 50;"
                ),
                &empty,
            )
            .map_err(|e| e.to_string())?
            .rows;
        if primary.is_empty() {
            store
                .execute_sql(
                    &format!(
                        "SELECT nid, id, kind, coalesce(name, id), coalesce(file_path, path, ''), json(properties) \
                         FROM nodes WHERE kind = {} ORDER BY lower(coalesce(name, id)) LIMIT 20;",
                        NodeKind::Function.id()
                    ),
                    &empty,
                )
                .map_err(|e| e.to_string())?
                .rows
        } else {
            primary
        }
    };

    let mut nodes_by_nid: HashMap<i64, Value> = HashMap::new();
    let mut nid_to_id: HashMap<i64, String> = HashMap::new();
    let mut visited: HashSet<i64> = HashSet::new();
    let mut frontier: Vec<i64> = Vec::new();

    for r in seed_rows {
        let nid = r.first().and_then(Value::as_i64).unwrap_or(0);
        if nid <= 0 || !visited.insert(nid) {
            continue;
        }
        let id = r.get(1).and_then(Value::as_str).unwrap_or("").to_owned();
        let kid = r.get(2).and_then(Value::as_i64).unwrap_or(0) as i32;
        let kstr = ce_ontology::decode_node_kind(kid).unwrap_or("Function");
        let name = r.get(3).and_then(Value::as_str).unwrap_or(&id).to_owned();
        let fp = r.get(4).and_then(Value::as_str).unwrap_or("").to_owned();
        let props = parse_props_obj(r.get(5));
        nid_to_id.insert(nid, id.clone());
        nodes_by_nid.insert(
            nid,
            json!({
                "id": id,
                "kind": kstr,
                "name": name,
                "displayName": name,
                "filePath": fp,
                "properties": props
            }),
        );
        frontier.push(nid);
    }

    let flow_rels = rel_kinds_in_sql(&[
        RelationshipKind::Triggers,
        RelationshipKind::Calls,
        RelationshipKind::ExposedBy,
        RelationshipKind::Handles,
        RelationshipKind::CallsEndpoint,
        RelationshipKind::ServiceCall,
        RelationshipKind::UsesDb,
        RelationshipKind::ReadsFrom,
        RelationshipKind::WritesTo,
        RelationshipKind::PublishesTo,
        RelationshipKind::SubscribesTo,
        RelationshipKind::DependsOn,
    ]);

    let mut edges_json = Vec::new();
    let mut seen_edges = HashSet::new();
    const MAX_CALL_FLOW_NODES: usize = 250;
    const MAX_CALL_FLOW_DEPTH: usize = 6;

    for _depth in 0..MAX_CALL_FLOW_DEPTH {
        if frontier.is_empty() || visited.len() >= MAX_CALL_FLOW_NODES {
            break;
        }
        frontier.sort_unstable();
        let in_sql = frontier
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>()
            .join(",");
        let hop_rows = store
            .execute_sql(
                &format!(
                    "SELECT e.from_id, e.to_id, e.kind, n.id, n.kind, coalesce(n.name, n.id), \
                            coalesce(n.file_path, n.path, ''), json(n.properties) \
                     FROM edges e \
                     JOIN nodes n ON n.nid = e.to_id \
                     WHERE e.from_id IN ({in_sql}) AND e.kind IN ({flow_rels}) \
                       AND n.kind IN ({node_kinds}) \
                     LIMIT 1000;"
                ),
                &empty,
            )
            .map(|r| r.rows)
            .unwrap_or_default();

        let mut next_frontier = Vec::new();
        for r in hop_rows {
            let cur = r.first().and_then(Value::as_i64).unwrap_or(0);
            let nxt = r.get(1).and_then(Value::as_i64).unwrap_or(0);
            let ek = r.get(2).and_then(Value::as_i64).unwrap_or(0) as i32;
            let nxt_id = r.get(3).and_then(Value::as_str).unwrap_or("").to_owned();
            if cur <= 0 || nxt <= 0 || nxt_id.is_empty() {
                continue;
            }
            if let std::collections::hash_map::Entry::Vacant(entry) = nodes_by_nid.entry(nxt) {
                if visited.len() >= MAX_CALL_FLOW_NODES {
                    continue;
                }
                let kid = r.get(4).and_then(Value::as_i64).unwrap_or(0) as i32;
                let kstr = ce_ontology::decode_node_kind(kid).unwrap_or("Function");
                let name = r.get(5).and_then(Value::as_str).unwrap_or(&nxt_id).to_owned();
                let fp = r.get(6).and_then(Value::as_str).unwrap_or("").to_owned();
                let props = parse_props_obj(r.get(7));
                nid_to_id.insert(nxt, nxt_id.clone());
                entry.insert(json!({
                    "id": nxt_id,
                    "kind": kstr,
                    "name": name,
                    "displayName": name,
                    "filePath": fp,
                    "properties": props
                }));
            }
            if let (Some(src), Some(dst)) = (nid_to_id.get(&cur), nid_to_id.get(&nxt))
                && seen_edges.insert((src.clone(), dst.clone(), ek))
            {
                let kstr = decode_rel_kind(ek).unwrap_or("CALLS");
                edges_json.push(json!({
                    "id": format!("{src}->{dst}:{kstr}"),
                    "source": src,
                    "target": dst,
                    "kind": kstr,
                    "properties": {}
                }));
            }
            if visited.len() < MAX_CALL_FLOW_NODES && visited.insert(nxt) {
                next_frontier.push(nxt);
            }
        }
        frontier = next_frontier;
    }

    let mut nodes_json: Vec<Value> = visited
        .into_iter()
        .filter_map(|nid| nodes_by_nid.remove(&nid))
        .collect();
    nodes_json.sort_by(|a, b| {
        let na = a.get("name").and_then(Value::as_str).unwrap_or("");
        let nb = b.get("name").and_then(Value::as_str).unwrap_or("");
        na.cmp(nb)
    });

    Ok(json!({
        "nodes": nodes_json,
        "edges": edges_json,
        "metadata": {
            "view": "CallFlow",
            "scope": scope_trim
        }
    }))
}

/// Builds `DatabaseMap` (`GET /api/view?view=database-map&scope=...&sharedOnly=...`).
pub fn build_database_map_dto(
    ctx: &ServerContext,
    scope: Option<&str>,
    shared_only: bool,
) -> Result<Value, String> {
    let store = ctx.open_store()?;
    let empty = BTreeMap::new();
    let scope_trim = scope.map(str::trim).filter(|s| !s.is_empty()).unwrap_or("");
    let sl = scope_trim.to_ascii_lowercase();

    let db_kinds_sql = node_kinds_in_sql(&[
        NodeKind::Database,
        NodeKind::Table,
        NodeKind::Procedure,
        NodeKind::DbSchema,
    ]);
    let owner_kinds_sql = node_kinds_in_sql(&[
        NodeKind::Service,
        NodeKind::App,
        NodeKind::Worker,
        NodeKind::Project,
    ]);
    let accessor_kinds_sql = node_kinds_in_sql(&[
        NodeKind::Service,
        NodeKind::App,
        NodeKind::Worker,
        NodeKind::Project,
        NodeKind::Type,
        NodeKind::Function,
    ]);

    let db_node_rows = store
        .execute_sql(
            &format!(
                "SELECT nid, id, kind, coalesce(name, id), coalesce(file_path, path, ''), json(properties) \
                 FROM nodes WHERE kind IN ({db_kinds_sql}) LIMIT 2000;"
            ),
            &empty,
        )
        .map_err(|e| e.to_string())?
        .rows;

    // Load project/service prefixes once so `shared_only` counts distinct owning services, not functions.
    let owner_rows = store
        .execute_sql(
            &format!(
                "SELECT nid, id, coalesce(name, id), coalesce(path, file_path, '') \
                 FROM nodes WHERE kind IN ({owner_kinds_sql}) \
                 ORDER BY CASE WHEN kind = {} THEN 1 ELSE 0 END, length(coalesce(path, file_path, '')) DESC \
                 LIMIT 500;",
                NodeKind::Project.id()
            ),
            &empty,
        )
        .map(|r| r.rows)
        .unwrap_or_default();
    let mut owner_prefixes: Vec<(String, String)> = Vec::new();
    for r in &owner_rows {
        let oname = r.get(2).and_then(Value::as_str).unwrap_or("").trim();
        let raw_p = r.get(3).and_then(Value::as_str).unwrap_or("").replace('\\', "/");
        let trimmed = raw_p.trim_matches('/');
        let dir_p = if let Some((par, last)) = trimmed.rsplit_once('/')
            && last.contains('.')
            && !par.is_empty()
        {
            par
        } else {
            trimmed
        };
        if !dir_p.is_empty() && !oname.is_empty() {
            owner_prefixes.push((dir_p.to_ascii_lowercase(), oname.to_ascii_lowercase()));
        }
    }
    owner_prefixes.sort_by(|a, b| b.0.len().cmp(&a.0.len()).then_with(|| a.0.cmp(&b.0)));

    let mut nodes_by_nid: HashMap<i64, (i32, Value)> = HashMap::new();
    let mut nid_to_id: HashMap<i64, String> = HashMap::new();
    let mut db_nids: Vec<i64> = Vec::new();
    let is_db_node = |k: i32| {
        k == NodeKind::Database.id()
            || k == NodeKind::Table.id()
            || k == NodeKind::Procedure.id()
            || k == NodeKind::DbSchema.id()
    };
    let is_service_kind = |k: i32| {
        k == NodeKind::Service.id()
            || k == NodeKind::App.id()
            || k == NodeKind::Worker.id()
            || k == NodeKind::Project.id()
    };

    for r in db_node_rows {
        let nid = r.first().and_then(Value::as_i64).unwrap_or(0);
        let id = r.get(1).and_then(Value::as_str).unwrap_or("").to_owned();
        let kid = r.get(2).and_then(Value::as_i64).unwrap_or(0) as i32;
        let kstr = ce_ontology::decode_node_kind(kid).unwrap_or("Database");
        let name = r.get(3).and_then(Value::as_str).unwrap_or(&id).to_owned();
        let fp = r.get(4).and_then(Value::as_str).unwrap_or("").to_owned();
        let props = parse_props_obj(r.get(5));
        db_nids.push(nid);
        nid_to_id.insert(nid, id.clone());
        nodes_by_nid.insert(
            nid,
            (
                kid,
                json!({
                    "id": id,
                    "kind": kstr,
                    "name": name,
                    "displayName": name,
                    "filePath": fp,
                    "properties": props
                }),
            ),
        );
    }

    let db_rels = rel_kinds_in_sql(&[
        RelationshipKind::UsesDb,
        RelationshipKind::ReadsFrom,
        RelationshipKind::WritesTo,
        RelationshipKind::PersistedIn,
        RelationshipKind::DependsOn,
        RelationshipKind::Calls,
        RelationshipKind::Contains,
        RelationshipKind::Defines,
    ]);
    let mut raw_edges: Vec<(i64, i64, i32)> = Vec::new();
    let mut needed_accessor_nids: HashSet<i64> = HashSet::new();
    const MAX_DB_MAP_EDGES: usize = 5000;
    db_nids.sort_unstable();
    for chunk in db_nids.chunks(400) {
        if raw_edges.len() >= MAX_DB_MAP_EDGES {
            break;
        }
        let in_sql = chunk
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>()
            .join(",");
        let rem = MAX_DB_MAP_EDGES - raw_edges.len();
        if let Ok(res) = store.execute_sql(
            &format!(
                "SELECT from_id, to_id, kind FROM edges \
                 WHERE kind IN ({db_rels}) AND (to_id IN ({in_sql}) OR from_id IN ({in_sql})) \
                 LIMIT {rem};"
            ),
            &empty,
        ) {
            for r in res.rows {
                let f = r.first().and_then(Value::as_i64).unwrap_or(0);
                let t = r.get(1).and_then(Value::as_i64).unwrap_or(0);
                let ek = r.get(2).and_then(Value::as_i64).unwrap_or(0) as i32;
                if f > 0 && t > 0 {
                    if !nodes_by_nid.contains_key(&f) {
                        needed_accessor_nids.insert(f);
                    }
                    if !nodes_by_nid.contains_key(&t) {
                        needed_accessor_nids.insert(t);
                    }
                    raw_edges.push((f, t, ek));
                }
            }
        }
    }

    if !needed_accessor_nids.is_empty() {
        let mut acc_vec: Vec<i64> = needed_accessor_nids.into_iter().collect();
        acc_vec.sort_unstable();
        acc_vec.truncate(2000);
        for chunk in acc_vec.chunks(400) {
            let in_sql = chunk
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>()
                .join(",");
            if let Ok(res) = store.execute_sql(
                &format!(
                    "SELECT nid, id, kind, coalesce(name, id), coalesce(file_path, path, ''), json(properties) \
                     FROM nodes WHERE nid IN ({in_sql}) AND kind IN ({accessor_kinds_sql});"
                ),
                &empty,
            ) {
                for r in res.rows {
                    let nid = r.first().and_then(Value::as_i64).unwrap_or(0);
                    let id = r.get(1).and_then(Value::as_str).unwrap_or("").to_owned();
                    let kid = r.get(2).and_then(Value::as_i64).unwrap_or(0) as i32;
                    let kstr = ce_ontology::decode_node_kind(kid).unwrap_or("Node");
                    let name = r.get(3).and_then(Value::as_str).unwrap_or(&id).to_owned();
                    let fp = r.get(4).and_then(Value::as_str).unwrap_or("").to_owned();
                    let props = parse_props_obj(r.get(5));
                    nid_to_id.insert(nid, id.clone());
                    nodes_by_nid.insert(
                        nid,
                        (
                            kid,
                            json!({
                                "id": id,
                                "kind": kstr,
                                "name": name,
                                "displayName": name,
                                "filePath": fp,
                                "properties": props
                            }),
                        ),
                    );
                }
            }
        }
    }

    let resolve_service_owner_key = |nid: i64| -> String {
        let Some((kid, val)) = nodes_by_nid.get(&nid) else {
            return format!("nid:{nid}");
        };
        if is_service_kind(*kid) {
            return val
                .get("name")
                .or_else(|| val.get("id"))
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_ascii_lowercase();
        }
        let fp_low = val
            .get("filePath")
            .and_then(Value::as_str)
            .unwrap_or("")
            .replace('\\', "/")
            .trim_matches('/')
            .to_ascii_lowercase();
        if !fp_low.is_empty() {
            if let Some((_, owner_name)) = owner_prefixes.iter().find(|(pref, _)| {
                fp_low == *pref
                    || (fp_low.starts_with(pref.as_str())
                        && fp_low.as_bytes().get(pref.len()) == Some(&b'/'))
            }) {
                return owner_name.clone();
            }
            if let Some(first_seg) = fp_low.split('/').next()
                && !first_seg.is_empty()
            {
                return format!("dir:{first_seg}");
            }
        }
        val.get("id")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_ascii_lowercase()
    };

    let mut db_service_accessors: HashMap<i64, HashSet<String>> = HashMap::new();
    let mut valid_edges: Vec<(i64, i64, i32)> = Vec::new();
    let mut active_nids: HashSet<i64> = HashSet::new();

    for (&nid, &(kid, _)) in &nodes_by_nid {
        if kid == NodeKind::Database.id() || kid == NodeKind::Table.id() {
            active_nids.insert(nid);
        }
    }

    for (f, t, ek) in raw_edges {
        let Some(&(fk, _)) = nodes_by_nid.get(&f) else {
            continue;
        };
        let Some(&(tk, _)) = nodes_by_nid.get(&t) else {
            continue;
        };
        if is_db_node(tk) && !is_db_node(fk) {
            db_service_accessors
                .entry(t)
                .or_default()
                .insert(resolve_service_owner_key(f));
            valid_edges.push((f, t, ek));
            active_nids.insert(f);
            active_nids.insert(t);
        } else if is_db_node(fk) && is_db_node(tk) {
            valid_edges.push((f, t, ek));
            active_nids.insert(f);
            active_nids.insert(t);
        }
    }

    if shared_only {
        let shared_dbs: HashSet<i64> = db_service_accessors
            .iter()
            .filter(|(_, services)| services.len() >= 2)
            .map(|(&db_nid, _)| db_nid)
            .collect();
        valid_edges.retain(|(f, t, _)| shared_dbs.contains(t) || shared_dbs.contains(f));
        active_nids.clear();
        for &(f, t, _) in &valid_edges {
            active_nids.insert(f);
            active_nids.insert(t);
        }
    }

    if !sl.is_empty() {
        let scope_matches: HashSet<i64> = active_nids
            .iter()
            .copied()
            .filter(|nid| {
                nodes_by_nid.get(nid).is_some_and(|(_, v)| {
                    let id = v.get("id").and_then(Value::as_str).unwrap_or("").to_ascii_lowercase();
                    let nm = v.get("name").and_then(Value::as_str).unwrap_or("").to_ascii_lowercase();
                    id == sl || nm == sl || id.contains(&sl) || nm.contains(&sl)
                })
            })
            .collect();
        if scope_matches.is_empty() {
            valid_edges.clear();
            active_nids.clear();
        } else {
            let mut keep = scope_matches.clone();
            for &(f, t, _) in &valid_edges {
                if scope_matches.contains(&f) || scope_matches.contains(&t) {
                    keep.insert(f);
                    keep.insert(t);
                }
            }
            valid_edges.retain(|(f, t, _)| keep.contains(f) && keep.contains(t));
            active_nids = keep;
        }
    }

    // Suppress redundant direct `(Accessor)-[:USES_DB]->(Database)` edges when the same accessor
    // already connects to at least one `Table` / `Procedure` contained in that `Database`.
    {
        let mut schema_to_dbs: HashMap<i64, Vec<i64>> = HashMap::new();
        let mut table_to_dbs: HashMap<i64, HashSet<i64>> = HashMap::new();
        for &(f, t, ek) in &valid_edges {
            if ek != RelationshipKind::Contains.id() && ek != RelationshipKind::Defines.id() {
                continue;
            }
            let fk = nodes_by_nid.get(&f).map_or(0, |(k, _)| *k);
            let tk = nodes_by_nid.get(&t).map_or(0, |(k, _)| *k);
            if fk == NodeKind::Database.id() && tk == NodeKind::DbSchema.id() {
                schema_to_dbs.entry(t).or_default().push(f);
            } else if fk == NodeKind::Database.id()
                && (tk == NodeKind::Table.id() || tk == NodeKind::Procedure.id())
            {
                table_to_dbs.entry(t).or_default().insert(f);
            }
        }
        for &(f, t, ek) in &valid_edges {
            if ek != RelationshipKind::Contains.id() && ek != RelationshipKind::Defines.id() {
                continue;
            }
            let fk = nodes_by_nid.get(&f).map_or(0, |(k, _)| *k);
            let tk = nodes_by_nid.get(&t).map_or(0, |(k, _)| *k);
            if fk == NodeKind::DbSchema.id()
                && (tk == NodeKind::Table.id() || tk == NodeKind::Procedure.id())
                && let Some(dbs) = schema_to_dbs.get(&f)
            {
                for &db in dbs {
                    table_to_dbs.entry(t).or_default().insert(db);
                }
            }
        }
        let mut accessor_covered_dbs: HashSet<(i64, i64)> = HashSet::new();
        for &(f, t, _) in &valid_edges {
            if let Some(dbs) = table_to_dbs.get(&t) {
                let fk = nodes_by_nid.get(&f).map_or(0, |(k, _)| *k);
                if fk != NodeKind::Database.id() && fk != NodeKind::DbSchema.id() {
                    for &db in dbs {
                        accessor_covered_dbs.insert((f, db));
                    }
                }
            }
            if let Some(dbs) = table_to_dbs.get(&f) {
                let tk = nodes_by_nid.get(&t).map_or(0, |(k, _)| *k);
                if tk != NodeKind::Database.id() && tk != NodeKind::DbSchema.id() {
                    for &db in dbs {
                        accessor_covered_dbs.insert((t, db));
                    }
                }
            }
        }
        if !accessor_covered_dbs.is_empty() {
            valid_edges.retain(|&(f, t, ek)| {
                !(ek == RelationshipKind::UsesDb.id()
                    && (accessor_covered_dbs.contains(&(f, t))
                        || accessor_covered_dbs.contains(&(t, f))))
            });
        }
    }

    let mut edges_json = Vec::new();
    let mut seen_edges = HashSet::new();
    for (f, t, ek) in valid_edges {
        if let (Some(src), Some(dst)) = (nid_to_id.get(&f), nid_to_id.get(&t))
            && seen_edges.insert((src.clone(), dst.clone(), ek))
        {
            let kstr = decode_rel_kind(ek).unwrap_or("USES_DB");
            edges_json.push(json!({
                "id": format!("{src}->{dst}:{kstr}"),
                "source": src,
                "target": dst,
                "kind": kstr,
                "properties": {}
            }));
        }
    }

    let mut nodes_json: Vec<Value> = active_nids
        .into_iter()
        .filter_map(|nid| nodes_by_nid.remove(&nid).map(|(_, v)| v))
        .collect();
    nodes_json.sort_by(|a, b| {
        let na = a.get("name").and_then(Value::as_str).unwrap_or("");
        let nb = b.get("name").and_then(Value::as_str).unwrap_or("");
        na.cmp(nb)
    });

    Ok(json!({
        "nodes": nodes_json,
        "edges": edges_json,
        "metadata": {
            "view": "DatabaseMap",
            "scope": scope_trim,
            "sharedOnly": shared_only
        }
    }))
}

/// Builds `DataFlow` (`GET /api/view?view=data-flow&scope=...`).
pub fn build_data_flow_dto(ctx: &ServerContext, scope: Option<&str>) -> Result<Value, String> {
    let store = ctx.open_store()?;
    let empty = BTreeMap::new();
    let scope_trim = scope.map(str::trim).filter(|s| !s.is_empty()).unwrap_or("");
    let sl = scope_trim.to_ascii_lowercase();

    let arch_kinds = node_kinds_in_sql(&[
        NodeKind::Endpoint,
        NodeKind::EntryPoint,
        NodeKind::Service,
        NodeKind::App,
        NodeKind::Worker,
        NodeKind::Topic,
        NodeKind::Message,
        NodeKind::Database,
        NodeKind::Table,
        NodeKind::ExternalService,
    ]);
    let all_flow_kinds = node_kinds_in_sql(&[
        NodeKind::Endpoint,
        NodeKind::EntryPoint,
        NodeKind::Service,
        NodeKind::App,
        NodeKind::Worker,
        NodeKind::Topic,
        NodeKind::Message,
        NodeKind::Database,
        NodeKind::Table,
        NodeKind::ExternalService,
        NodeKind::Function,
        NodeKind::Type,
    ]);
    let node_rows = store
        .execute_sql(
            &format!(
                "SELECT nid, id, kind, coalesce(name, id), coalesce(file_path, path, ''), json(properties) \
                 FROM nodes WHERE kind IN ({arch_kinds}) LIMIT 1000;"
            ),
            &empty,
        )
        .map_err(|e| e.to_string())?
        .rows;

    let mut nodes_by_nid: HashMap<i64, Value> = HashMap::new();
    let mut nid_to_id: HashMap<i64, String> = HashMap::new();
    let mut structural_seeds: HashSet<i64> = HashSet::new();
    let mut arch_nids: Vec<i64> = Vec::new();

    for r in node_rows {
        let nid = r.first().and_then(Value::as_i64).unwrap_or(0);
        let id = r.get(1).and_then(Value::as_str).unwrap_or("").to_owned();
        let kid = r.get(2).and_then(Value::as_i64).unwrap_or(0) as i32;
        let kstr = ce_ontology::decode_node_kind(kid).unwrap_or("Node");
        let name = r.get(3).and_then(Value::as_str).unwrap_or(&id).to_owned();
        let fp = r.get(4).and_then(Value::as_str).unwrap_or("").to_owned();
        let props = parse_props_obj(r.get(5));

        let is_arch_point = matches!(
            kid,
            k if k == NodeKind::Endpoint.id()
                || k == NodeKind::Topic.id()
                || k == NodeKind::Message.id()
                || k == NodeKind::Database.id()
                || k == NodeKind::Table.id()
                || k == NodeKind::ExternalService.id()
        );
        if is_arch_point {
            structural_seeds.insert(nid);
        }
        arch_nids.push(nid);
        nid_to_id.insert(nid, id.clone());
        nodes_by_nid.insert(
            nid,
            json!({
                "id": id,
                "kind": kstr,
                "name": name,
                "displayName": name,
                "filePath": fp,
                "properties": props
            }),
        );
    }

    let data_rels = rel_kinds_in_sql(&[
        RelationshipKind::ReadsFrom,
        RelationshipKind::WritesTo,
        RelationshipKind::UsesDb,
        RelationshipKind::PersistedIn,
        RelationshipKind::PublishesTo,
        RelationshipKind::PublishedBy,
        RelationshipKind::SubscribesTo,
        RelationshipKind::SubscribedBy,
        RelationshipKind::CallsEndpoint,
        RelationshipKind::ServiceCall,
        RelationshipKind::ExposedBy,
        RelationshipKind::Handles,
        RelationshipKind::Triggers,
    ]);
    const MAX_DATA_FLOW_EDGES: usize = 2000;
    let mut raw_edges: Vec<(i64, i64, i32)> = Vec::new();
    let mut extra_nids: HashSet<i64> = HashSet::new();
    arch_nids.sort_unstable();
    for chunk in arch_nids.chunks(400) {
        if raw_edges.len() >= MAX_DATA_FLOW_EDGES {
            break;
        }
        let in_sql = chunk
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>()
            .join(",");
        let rem = MAX_DATA_FLOW_EDGES - raw_edges.len();
        if let Ok(res) = store.execute_sql(
            &format!(
                "SELECT from_id, to_id, kind FROM edges \
                 WHERE kind IN ({data_rels}) AND (from_id IN ({in_sql}) OR to_id IN ({in_sql})) \
                 LIMIT {rem};"
            ),
            &empty,
        ) {
            for r in res.rows {
                let f = r.first().and_then(Value::as_i64).unwrap_or(0);
                let t = r.get(1).and_then(Value::as_i64).unwrap_or(0);
                let ek = r.get(2).and_then(Value::as_i64).unwrap_or(0) as i32;
                if f > 0 && t > 0 {
                    if !nodes_by_nid.contains_key(&f) {
                        extra_nids.insert(f);
                    }
                    if !nodes_by_nid.contains_key(&t) {
                        extra_nids.insert(t);
                    }
                    raw_edges.push((f, t, ek));
                }
            }
        }
    }

    if !extra_nids.is_empty() {
        let mut ext_vec: Vec<i64> = extra_nids.into_iter().collect();
        ext_vec.sort_unstable();
        ext_vec.truncate(500);
        for chunk in ext_vec.chunks(400) {
            let in_sql = chunk
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>()
                .join(",");
            if let Ok(res) = store.execute_sql(
                &format!(
                    "SELECT nid, id, kind, coalesce(name, id), coalesce(file_path, path, ''), json(properties) \
                     FROM nodes WHERE nid IN ({in_sql}) AND kind IN ({all_flow_kinds});"
                ),
                &empty,
            ) {
                for r in res.rows {
                    let nid = r.first().and_then(Value::as_i64).unwrap_or(0);
                    let id = r.get(1).and_then(Value::as_str).unwrap_or("").to_owned();
                    let kid = r.get(2).and_then(Value::as_i64).unwrap_or(0) as i32;
                    let kstr = ce_ontology::decode_node_kind(kid).unwrap_or("Node");
                    let name = r.get(3).and_then(Value::as_str).unwrap_or(&id).to_owned();
                    let fp = r.get(4).and_then(Value::as_str).unwrap_or("").to_owned();
                    let props = parse_props_obj(r.get(5));
                    nid_to_id.insert(nid, id.clone());
                    nodes_by_nid.insert(
                        nid,
                        json!({
                            "id": id,
                            "kind": kstr,
                            "name": name,
                            "displayName": name,
                            "filePath": fp,
                            "properties": props
                        }),
                    );
                }
            }
        }
    }

    let mut active_nids: HashSet<i64> = structural_seeds;
    let mut kept_edges: Vec<(i64, i64, i32)> = Vec::new();
    for (f, t, ek) in raw_edges {
        if nodes_by_nid.contains_key(&f) && nodes_by_nid.contains_key(&t) {
            kept_edges.push((f, t, ek));
            active_nids.insert(f);
            active_nids.insert(t);
        }
    }

    if !sl.is_empty() {
        let matched: HashSet<i64> = active_nids
            .iter()
            .copied()
            .filter(|nid| {
                nodes_by_nid.get(nid).is_some_and(|v| {
                    let id = v.get("id").and_then(Value::as_str).unwrap_or("").to_ascii_lowercase();
                    let nm = v.get("name").and_then(Value::as_str).unwrap_or("").to_ascii_lowercase();
                    id == sl || nm == sl || id.contains(&sl) || nm.contains(&sl)
                })
            })
            .collect();
        if matched.is_empty() {
            kept_edges.clear();
            active_nids.clear();
        } else {
            let mut keep = matched.clone();
            for &(f, t, _) in &kept_edges {
                if matched.contains(&f) || matched.contains(&t) {
                    keep.insert(f);
                    keep.insert(t);
                }
            }
            kept_edges.retain(|(f, t, _)| keep.contains(f) && keep.contains(t));
            active_nids = keep;
        }
    }

    let mut edges_json = Vec::new();
    let mut seen_edges = HashSet::new();
    for (f, t, ek) in kept_edges {
        if let (Some(src), Some(dst)) = (nid_to_id.get(&f), nid_to_id.get(&t))
            && seen_edges.insert((src.clone(), dst.clone(), ek))
        {
            let kstr = decode_rel_kind(ek).unwrap_or("DATA_FLOW");
            edges_json.push(json!({
                "id": format!("{src}->{dst}:{kstr}"),
                "source": src,
                "target": dst,
                "kind": kstr,
                "properties": {}
            }));
        }
    }

    let mut nodes_json: Vec<Value> = active_nids
        .into_iter()
        .filter_map(|nid| nodes_by_nid.remove(&nid))
        .collect();
    nodes_json.sort_by(|a, b| {
        let na = a.get("name").and_then(Value::as_str).unwrap_or("");
        let nb = b.get("name").and_then(Value::as_str).unwrap_or("");
        na.cmp(nb)
    });

    Ok(json!({
        "nodes": nodes_json,
        "edges": edges_json,
        "metadata": {
            "view": "DataFlow",
            "scope": scope_trim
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

    if matches!(
        dt.as_str(),
        "boundedcontexts" | "bounded-contexts" | "contexts" | "contextmap" | "context-map"
    ) {
        let dto = crate::ontology_api::build_bounded_contexts_dto(ctx)?;
        return Ok(crate::ontology_api::serialize_bounded_context_map_mermaid(&dto));
    }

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
