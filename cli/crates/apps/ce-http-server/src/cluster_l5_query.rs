//! Native Layer 5 `:Cluster` SQL query path for `DomainMap` / `Clusters` views and fast
//! flat-entity pre-flight counting for unclustered views (`clustered=false`).
//!
//! Reads materialized L5 `:Cluster` nodes and top-down edges directly from SQLite without
//! running workspace coarsening, Leiden community detection, or full-workspace architecture
//! queries.

use crate::cluster_projector::{SharedInfraKind, build_shared_infra_cluster_node};
use crate::topology::{TopoEdge, TopoGraph, TopoNode};
use ce_ontology::{
    BrokerKind, ClusterProps, NodeKind, RelationshipKind, node_kinds_in_sql, rel_kinds_in_sql,
};
use ce_storage::GraphStore;
use serde_json::Value;
use std::collections::{BTreeMap, HashMap, HashSet};

const AUTO_CLUSTER_ENTITY_THRESHOLD: usize = 22;
const MAX_CLUSTER_PREVIEW_ITEMS: usize = 500;

struct L5ClusterRow {
    nid: i64,
    id: String,
    file_path: Option<String>,
    props: ClusterProps,
}

struct ProjectRow {
    nid: i64,
    id: String,
    name: String,
    file_path: Option<String>,
    language: String,
    role: NodeKind,
    is_library: bool,
    is_test: bool,
    is_aggregator: bool,
    is_callable_lang: bool,
}

struct InfraInfo {
    id: String,
    kind: NodeKind,
    name: String,
}

/// Returns the number of materialized top-level Layer 5 `:Cluster` nodes in `graph.db`.
pub(crate) fn count_l5_top_clusters(store: &GraphStore) -> usize {
    let empty = BTreeMap::new();
    let sql = format!(
        "SELECT COUNT(*) FROM nodes WHERE kind = {} AND COALESCE(json_extract(properties, '$.is_sub_cluster'), 0) = 0",
        NodeKind::Cluster.id()
    );
    store
        .execute_sql(&sql, &empty)
        .ok()
        .and_then(|r| r.rows.first().and_then(|row| row.first()).and_then(Value::as_i64))
        .unwrap_or(0)
        .max(0) as usize
}

/// Fast SQL count of flat domain entities (ignoring `:Cluster` nodes completely).
/// Returns `(visible_flat_node_estimate, total_raw_service_and_lib_projects)`.
pub(crate) fn count_flat_domain_entities(
    store: &GraphStore,
    include_libraries: bool,
    parsers: &ce_parser_sdk::ParserRegistry,
) -> (usize, usize) {
    let projects = load_projects_with_roles(store, None, parsers);
    let mut all_entities = 0usize;
    let mut visible_entities = 0usize;
    for p in &projects {
        if p.is_test || p.is_aggregator || !p.is_callable_lang {
            continue;
        }
        all_entities += 1;
        if include_libraries || !p.is_library {
            visible_entities += 1;
        }
    }
    let infra_count = count_infra_nodes(store);
    (visible_entities + infra_count, all_entities)
}

fn is_internal_topic_fields(
    broker: Option<&str>,
    broker_type: Option<&str>,
    is_internal: Option<&Value>,
) -> bool {
    let internal_flag = match is_internal {
        Some(Value::Bool(b)) => *b,
        Some(Value::Number(n)) => n.as_i64().unwrap_or(0) != 0,
        Some(Value::String(s)) => s.eq_ignore_ascii_case("true") || s == "1",
        _ => false,
    };
    internal_flag
        || broker
            .and_then(BrokerKind::from_label)
            .is_some_and(BrokerKind::is_in_process)
        || broker_type
            .and_then(BrokerKind::from_label)
            .is_some_and(BrokerKind::is_in_process)
}

fn count_infra_nodes(store: &GraphStore) -> usize {
    let empty = BTreeMap::new();
    let kinds = node_kinds_in_sql(&[
        NodeKind::Database,
        NodeKind::Topic,
        NodeKind::ExternalService,
    ]);
    let sql = format!(
        "SELECT kind, json_extract(properties, '$.broker'), \
         json_extract(properties, '$.broker_type'), \
         json_extract(properties, '$.is_internal') \
         FROM nodes WHERE kind IN ({kinds})"
    );
    let Ok(res) = store.execute_sql(&sql, &empty) else {
        return 0;
    };
    let mut count = 0usize;
    for row in &res.rows {
        let Some(kind) = row
            .first()
            .and_then(Value::as_i64)
            .and_then(|k| NodeKind::from_id(k as i32))
        else {
            continue;
        };
        if kind == NodeKind::Topic
            && is_internal_topic_fields(
                row.get(1).and_then(Value::as_str),
                row.get(2).and_then(Value::as_str),
                row.get(3),
            )
        {
            continue;
        }
        count += 1;
    }
    count
}

/// Executes the native Layer 5 `:Cluster` SQL query path for `view=clusters` / `clustered=true`.
///
/// - Collapsed overview: reads ONLY top-level `:Cluster` nodes + unclustered standalone projects
///   + their direct outgoing L5/L2 edges.
/// - Expanded clusters: reads `CONTAINS` children of the requested `:Cluster` node(s) directly.
pub(crate) fn query_l5_clustered_graph(
    store: &GraphStore,
    include_libraries: bool,
    shared_databases_only: bool,
    expanded_clusters: &[String],
    parsers: &ce_parser_sdk::ParserRegistry,
) -> Result<TopoGraph, String> {
    let mut top_clusters = load_top_level_clusters(store)?;
    hydrate_truncated_cluster_previews(store, &mut top_clusters);
    let total_cluster_count = top_clusters.len();
    let expanded_set = normalize_expanded_set(expanded_clusters);

    let mut visible_nodes: Vec<TopoNode> = Vec::new();
    let mut visible_by_id: HashSet<String> = HashSet::new();
    let mut nid_to_visible_id: HashMap<i64, String> = HashMap::new();
    let mut expanded_cluster_nids: HashSet<i64> = HashSet::new();
    let mut expanded_proj_nids: HashSet<i64> = HashSet::new();
    let mut expanded_visible_ids: HashSet<String> = HashSet::new();

    let mut existing_lib_cluster: Option<(Option<usize>, String, String)> = None;

    for c in &top_clusters {
        if !include_libraries && c.props.is_library {
            continue;
        }
        if is_cluster_expanded(&c.id, &c.props.cluster_id, &expanded_set) {
            if c.props.is_library && existing_lib_cluster.is_none() {
                existing_lib_cluster = Some((None, c.id.clone(), c.props.cluster_id.clone()));
            }
            expanded_cluster_nids.insert(c.nid);
            expand_cluster_children(
                store,
                c,
                &expanded_set,
                parsers,
                &mut visible_nodes,
                &mut visible_by_id,
                &mut nid_to_visible_id,
                &mut expanded_proj_nids,
                &mut expanded_visible_ids,
            )?;
        } else {
            let node = cluster_row_to_topo_node(c);
            let idx = visible_nodes.len();
            if c.props.is_library && existing_lib_cluster.is_none() {
                existing_lib_cluster =
                    Some((Some(idx), node.id.clone(), c.props.cluster_id.clone()));
            }
            nid_to_visible_id.insert(c.nid, node.id.clone());
            visible_by_id.insert(node.id.clone());
            visible_nodes.push(node);
        }
    }

    // Load unclustered standalone projects (those with no incoming `CONTAINS` from any `:Cluster`).
    let standalone_projects = load_unclustered_projects(store, parsers);
    let mut standalone_libs: Vec<&ProjectRow> = Vec::new();
    for p in &standalone_projects {
        if p.is_test || p.is_aggregator || (!p.is_callable_lang && !is_infra_lang(&p.language)) {
            continue;
        }
        if !include_libraries && p.is_library {
            continue;
        }
        if p.is_library {
            standalone_libs.push(p);
            continue;
        }
        if visible_by_id.insert(p.id.clone()) {
            nid_to_visible_id.insert(p.nid, p.id.clone());
            visible_nodes.push(project_row_to_topo_node(p, None, None));
        }
    }

    fold_standalone_libraries(
        &standalone_libs,
        existing_lib_cluster.as_ref(),
        &expanded_set,
        &mut visible_nodes,
        &mut visible_by_id,
        &mut nid_to_visible_id,
        &mut expanded_proj_nids,
        &mut expanded_visible_ids,
    );

    // Build `proj_nid/role_nid/subcluster_nid -> visible_owner_id` so edges touching projects,
    // L4 role nodes, or collapsed sub-clusters resolve cleanly to their visible container.
    let mut proj_to_visible =
        build_project_to_visible_owner_map(store, &nid_to_visible_id, &expanded_cluster_nids);
    augment_role_nids_for_visible_projects(
        store,
        &mut nid_to_visible_id,
        &mut proj_to_visible,
        &mut expanded_proj_nids,
    );

    // Query direct edges originating from the visible nodes (tiny indexed `IN` list) plus
    // incoming edges targeting expanded member projects.
    let visible_nids: Vec<i64> = nid_to_visible_id.keys().copied().collect();
    let (edges, infra_nodes) = collect_visible_edges_and_infra(
        store,
        &visible_nids,
        &nid_to_visible_id,
        &proj_to_visible,
        &expanded_proj_nids,
        &expanded_visible_ids,
        &expanded_set,
        shared_databases_only,
    );

    for infra in infra_nodes {
        if visible_by_id.insert(infra.id.clone()) {
            visible_nodes.push(infra);
        }
    }

    let (_, raw_entity_count) = count_flat_domain_entities(store, true, parsers);
    let auto_eligible =
        raw_entity_count >= AUTO_CLUSTER_ENTITY_THRESHOLD && total_cluster_count >= 2;

    let mut graph = TopoGraph {
        nodes: visible_nodes,
        edges,
        metadata: BTreeMap::new(),
    };
    populate_l5_graph_metadata(
        &mut graph,
        total_cluster_count,
        raw_entity_count,
        auto_eligible,
        expanded_clusters,
    );
    Ok(graph)
}

fn build_standalone_library_cluster_node(libs: &[&ProjectRow]) -> TopoNode {
    const SYNTH_LIB_ID: &str = "cluster:shared-libraries";
    const SYNTH_LIB_CID: &str = "shared-libraries";
    const SYNTH_LIB_DISPLAY: &str = "Shared Libraries";

    let count = libs.len();
    let preview: Vec<Value> = libs
        .iter()
        .take(MAX_CLUSTER_PREVIEW_ITEMS)
        .map(|p| {
            serde_json::json!({
                "id": p.id,
                "name": p.name,
                "kind": p.role.label(),
                "filePath": p.file_path.as_deref().unwrap_or("")
            })
        })
        .collect();
    let preview_json = serde_json::to_string(&preview).unwrap_or_else(|_| "[]".into());

    let mut langs: Vec<String> = Vec::new();
    for p in libs {
        if !p.language.is_empty() && !langs.iter().any(|l| l.eq_ignore_ascii_case(&p.language)) {
            langs.push(p.language.clone());
        }
    }

    let mut props = BTreeMap::new();
    props.insert("is_cluster".into(), "true".into());
    props.insert("cluster_id".into(), SYNTH_LIB_CID.into());
    props.insert("cluster_kind".into(), "SharedLibraries".into());
    props.insert("unit_count".into(), count.to_string());
    props.insert("project_count".into(), count.to_string());
    props.insert("member_count".into(), count.to_string());
    props.insert("sub_cluster_count".into(), "0".into());
    props.insert("members_preview_json".into(), preview_json);
    props.insert("domain".into(), SYNTH_LIB_CID.into());
    props.insert("domainDisplayName".into(), SYNTH_LIB_DISPLAY.into());
    props.insert("displayTag".into(), "LIB".into());
    props.insert("zone".into(), "service".into());
    props.insert("bgColor".into(), "#4b5563".into());
    props.insert("borderColor".into(), "#1f2937".into());
    props.insert("language".into(), langs.join(", "));
    props.insert("is_library".into(), "true".into());
    props.insert("tier".into(), "5".into());
    props.insert(
        "tier_reason".into(),
        "Deterministic Shared Libraries / Libraries role cluster".into(),
    );

    TopoNode {
        id: SYNTH_LIB_ID.into(),
        kind: "Library".into(),
        name: SYNTH_LIB_CID.into(),
        display_name: Some(format!("{SYNTH_LIB_DISPLAY} ({count})")),
        file_path: libs.first().and_then(|p| p.file_path.clone()),
        line_start: None,
        line_end: None,
        parent_id: None,
        props,
    }
}

fn emit_expanded_standalone_libs(
    standalone_libs: &[&ProjectRow],
    cluster_cid: &str,
    visible_nodes: &mut Vec<TopoNode>,
    visible_by_id: &mut HashSet<String>,
    nid_to_visible_id: &mut HashMap<i64, String>,
    expanded_proj_nids: &mut HashSet<i64>,
    expanded_visible_ids: &mut HashSet<String>,
) {
    for p in standalone_libs {
        if visible_by_id.insert(p.id.clone()) {
            nid_to_visible_id.insert(p.nid, p.id.clone());
            expanded_proj_nids.insert(p.nid);
            expanded_visible_ids.insert(p.id.clone());
            let mut n = project_row_to_topo_node(p, Some(cluster_cid), Some("Shared Libraries"));
            n.props.insert("parent_cluster_id".into(), cluster_cid.to_owned());
            visible_nodes.push(n);
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn fold_standalone_libraries(
    standalone_libs: &[&ProjectRow],
    existing_lib_cluster: Option<&(Option<usize>, String, String)>,
    expanded_set: &HashSet<String>,
    visible_nodes: &mut Vec<TopoNode>,
    visible_by_id: &mut HashSet<String>,
    nid_to_visible_id: &mut HashMap<i64, String>,
    expanded_proj_nids: &mut HashSet<i64>,
    expanded_visible_ids: &mut HashSet<String>,
) {
    if standalone_libs.is_empty() {
        return;
    }

    if let Some((opt_idx, cluster_node_id, cluster_cid)) = existing_lib_cluster {
        if let Some(idx) = opt_idx {
            for p in standalone_libs {
                nid_to_visible_id.insert(p.nid, cluster_node_id.clone());
            }
            if let Some(node) = visible_nodes.get_mut(*idx) {
                let prev_cnt: usize = node
                    .props
                    .get("member_count")
                    .and_then(|s| s.parse().ok())
                    .unwrap_or(0);
                let next_cnt = prev_cnt + standalone_libs.len();
                node.props.insert("member_count".into(), next_cnt.to_string());
                node.props.insert("project_count".into(), next_cnt.to_string());
                node.props.insert("unit_count".into(), next_cnt.to_string());
                let disp_base = node
                    .props
                    .get("domainDisplayName")
                    .cloned()
                    .unwrap_or_else(|| "Shared Libraries".into());
                node.display_name = Some(format!("{disp_base} ({next_cnt})"));
            }
        } else {
            emit_expanded_standalone_libs(
                standalone_libs,
                cluster_cid,
                visible_nodes,
                visible_by_id,
                nid_to_visible_id,
                expanded_proj_nids,
                expanded_visible_ids,
            );
        }
        return;
    }

    if standalone_libs.len() >= 2 {
        let is_exp = is_cluster_expanded("cluster:shared-libraries", "shared-libraries", expanded_set)
            || is_cluster_expanded("cluster:libraries", "libraries", expanded_set);
        if is_exp {
            emit_expanded_standalone_libs(
                standalone_libs,
                "shared-libraries",
                visible_nodes,
                visible_by_id,
                nid_to_visible_id,
                expanded_proj_nids,
                expanded_visible_ids,
            );
        } else {
            let synth = build_standalone_library_cluster_node(standalone_libs);
            let synth_id = synth.id.clone();
            for p in standalone_libs {
                nid_to_visible_id.insert(p.nid, synth_id.clone());
            }
            if visible_by_id.insert(synth_id) {
                visible_nodes.push(synth);
            }
        }
        return;
    }

    let p = standalone_libs[0];
    if visible_by_id.insert(p.id.clone()) {
        nid_to_visible_id.insert(p.nid, p.id.clone());
        visible_nodes.push(project_row_to_topo_node(p, None, None));
    }
}

fn populate_l5_graph_metadata(
    graph: &mut TopoGraph,
    cluster_count: usize,
    raw_entity_count: usize,
    auto_eligible: bool,
    expanded_clusters: &[String],
) {
    graph.metadata.insert("view".into(), "DomainMap".into());
    graph.metadata.insert("level".into(), "Domain".into());
    graph.metadata.insert("isClustered".into(), "true".into());
    graph
        .metadata
        .insert("clusterSource".into(), "l5-graph".into());
    populate_l5_graph_counts(
        graph,
        cluster_count,
        raw_entity_count,
        auto_eligible,
        expanded_clusters,
    );
}

fn populate_l5_graph_counts(
    graph: &mut TopoGraph,
    cluster_count: usize,
    raw_entity_count: usize,
    auto_eligible: bool,
    expanded_clusters: &[String],
) {
    graph
        .metadata
        .insert("clusterCount".into(), cluster_count.to_string());
    graph
        .metadata
        .insert("totalRawEntities".into(), raw_entity_count.to_string());
    graph.metadata.insert(
        "autoClusterEligible".into(),
        bool_str(auto_eligible).into(),
    );
    if !expanded_clusters.is_empty() {
        graph
            .metadata
            .insert("expandedClusters".into(), expanded_clusters.join(","));
    }
}

fn bool_str(v: bool) -> &'static str {
    if v { "true" } else { "false" }
}

fn normalize_expanded_set(expanded_clusters: &[String]) -> HashSet<String> {
    let mut set = HashSet::new();
    for raw in expanded_clusters {
        let low = raw.trim().to_ascii_lowercase();
        if low.is_empty() {
            continue;
        }
        set.insert(low.clone());
        if let Some(stripped) = low.strip_prefix("cluster:") {
            set.insert(stripped.to_owned());
        } else if let Some(stripped) = low.strip_prefix("subcluster:") {
            set.insert(stripped.to_owned());
        }
    }
    set
}

fn is_cluster_expanded(node_id: &str, cluster_id: &str, expanded_set: &HashSet<String>) -> bool {
    expanded_set.contains(&node_id.to_ascii_lowercase())
        || expanded_set.contains(&cluster_id.to_ascii_lowercase())
}

fn load_top_level_clusters(store: &GraphStore) -> Result<Vec<L5ClusterRow>, String> {
    let empty = BTreeMap::new();
    let sql = format!(
        "SELECT nid, id, coalesce(file_path, ''), json(properties) FROM nodes \
         WHERE kind = {} AND COALESCE(json_extract(properties, '$.is_sub_cluster'), 0) = 0 \
         ORDER BY id ASC",
        NodeKind::Cluster.id()
    );
    let res = store
        .execute_sql(&sql, &empty)
        .map_err(|e| format!("Failed to query L5 clusters: {e}"))?;
    Ok(parse_cluster_rows(&res.rows))
}

/// Backfills `members_preview_json` from SQLite `CONTAINS` edges when a materialized cluster's
/// stored preview was truncated (e.g. legacy 30-item cap on clusters with 40+ members).
fn hydrate_truncated_cluster_previews(store: &GraphStore, clusters: &mut [L5ClusterRow]) {
    let truncated_nids: Vec<i64> = clusters
        .iter()
        .filter(|c| {
            let expected = (c.props.unit_count.max(c.props.project_count) as usize)
                .min(MAX_CLUSTER_PREVIEW_ITEMS);
            if expected == 0 {
                return false;
            }
            let stored_len = c
                .props
                .members_preview_json
                .as_deref()
                .and_then(|s| serde_json::from_str::<Vec<Value>>(s).ok())
                .map_or(0, |v| v.len());
            stored_len < expected
        })
        .map(|c| c.nid)
        .collect();
    if truncated_nids.is_empty() {
        return;
    }

    let empty = BTreeMap::new();
    let in_csv = join_i64_csv(&truncated_nids);
    let ck = NodeKind::Cluster.id();
    let pk = NodeKind::Project.id();
    let rel = RelationshipKind::Contains.id();
    let sql = format!(
        "SELECT e.from_id, p.id, coalesce(p.name, p.id), \
         coalesce(json_extract(p.properties, '$.primary_role'), json_extract(p.properties, '$.role'), 'Service'), \
         coalesce(p.file_path, '') \
         FROM edges e JOIN nodes p ON p.nid = e.to_id \
         WHERE e.from_id IN ({in_csv}) AND e.kind = {rel} AND p.kind = {pk} \
         UNION ALL \
         SELECT e1.from_id, p.id, coalesce(p.name, p.id), \
         coalesce(json_extract(p.properties, '$.primary_role'), json_extract(p.properties, '$.role'), 'Service'), \
         coalesce(p.file_path, '') \
         FROM edges e1 \
         JOIN nodes sub ON sub.nid = e1.to_id AND sub.kind = {ck} \
         JOIN edges e2 ON e2.from_id = sub.nid AND e2.kind = {rel} \
         JOIN nodes p ON p.nid = e2.to_id AND p.kind = {pk} \
         WHERE e1.from_id IN ({in_csv}) AND e1.kind = {rel}"
    );
    let Ok(res) = store.execute_sql(&sql, &empty) else {
        return;
    };

    let mut by_cluster: HashMap<i64, Vec<(String, String, String, String)>> = HashMap::new();
    let mut seen: HashSet<(i64, String)> = HashSet::new();
    for row in &res.rows {
        let (Some(cnid), Some(pid), Some(name), Some(kind), Some(fp)) = (
            row.first().and_then(Value::as_i64),
            row.get(1).and_then(Value::as_str),
            row.get(2).and_then(Value::as_str),
            row.get(3).and_then(Value::as_str),
            row.get(4).and_then(Value::as_str),
        ) else {
            continue;
        };
        if seen.insert((cnid, pid.to_owned())) {
            by_cluster.entry(cnid).or_default().push((
                pid.to_owned(),
                name.to_owned(),
                kind.to_owned(),
                fp.to_owned(),
            ));
        }
    }

    for c in clusters.iter_mut() {
        let Some(items) = by_cluster.get_mut(&c.nid) else {
            continue;
        };
        items.sort_by(|a, b| a.1.cmp(&b.1).then_with(|| a.0.cmp(&b.0)));
        let preview: Vec<Value> = items
            .iter()
            .take(MAX_CLUSTER_PREVIEW_ITEMS)
            .map(|(id, name, kind, fp)| {
                serde_json::json!({
                    "id": id,
                    "name": name,
                    "kind": kind,
                    "filePath": fp,
                })
            })
            .collect();
        if let Ok(json) = serde_json::to_string(&preview) {
            c.props.members_preview_json = Some(json);
        }
    }
}

fn parse_cluster_rows(rows: &[Vec<Value>]) -> Vec<L5ClusterRow> {
    let mut out = Vec::with_capacity(rows.len());
    for row in rows {
        let Some(nid) = row.first().and_then(Value::as_i64) else {
            continue;
        };
        let id = row.get(1).and_then(Value::as_str).unwrap_or("").to_owned();
        if id.is_empty() {
            continue;
        }
        let fp = row
            .get(2)
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .map(str::to_owned);
        let props: ClusterProps = row
            .get(3)
            .and_then(parse_json_prop_value)
            .unwrap_or_else(|| ClusterProps {
                cluster_id: id.clone(),
                ..Default::default()
            });
        out.push(L5ClusterRow {
            nid,
            id,
            file_path: fp,
            props,
        });
    }
    out
}

fn parse_json_prop_value<T: serde::de::DeserializeOwned>(val: &Value) -> Option<T> {
    match val {
        Value::String(s) => serde_json::from_str::<T>(s).ok(),
        other => serde_json::from_value::<T>(other.clone()).ok(),
    }
}

#[allow(clippy::too_many_arguments)]
fn expand_cluster_children(
    store: &GraphStore,
    parent: &L5ClusterRow,
    expanded_set: &HashSet<String>,
    parsers: &ce_parser_sdk::ParserRegistry,
    visible_nodes: &mut Vec<TopoNode>,
    visible_by_id: &mut HashSet<String>,
    nid_to_visible_id: &mut HashMap<i64, String>,
    expanded_proj_nids: &mut HashSet<i64>,
    expanded_visible_ids: &mut HashSet<String>,
) -> Result<(), String> {
    let empty = BTreeMap::new();
    let sql = format!(
        "SELECT c.nid, c.id, c.kind, coalesce(c.file_path, ''), json(c.properties) \
         FROM edges e JOIN nodes c ON c.nid = e.to_id \
         WHERE e.from_id = {} AND e.kind = {} \
         ORDER BY c.id ASC",
        parent.nid,
        RelationshipKind::Contains.id()
    );
    let res = store
        .execute_sql(&sql, &empty)
        .map_err(|e| format!("Failed to expand cluster {}: {e}", parent.id))?;

    let mut sub_rows: Vec<L5ClusterRow> = Vec::new();
    let mut direct_proj_nids: Vec<i64> = Vec::new();

    for row in &res.rows {
        let Some(cnid) = row.first().and_then(Value::as_i64) else {
            continue;
        };
        let cid = row.get(1).and_then(Value::as_str).unwrap_or("").to_owned();
        let ckind = row.get(2).and_then(Value::as_i64).unwrap_or(0) as i32;
        if ckind == NodeKind::Cluster.id() {
            let fp = row
                .get(3)
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .map(str::to_owned);
            let props: ClusterProps = row
                .get(4)
                .and_then(parse_json_prop_value)
                .unwrap_or_default();
            sub_rows.push(L5ClusterRow {
                nid: cnid,
                id: cid,
                file_path: fp,
                props,
            });
        } else if ckind == NodeKind::Project.id() {
            direct_proj_nids.push(cnid);
        }
    }

    let domain_id = parent.props.cluster_id.as_str();
    let domain_disp = parent
        .props
        .display_name
        .as_deref()
        .unwrap_or(domain_id);

    for sub in &sub_rows {
        if is_cluster_expanded(&sub.id, &sub.props.cluster_id, expanded_set) {
            let sub_cid = sub.props.cluster_id.as_str();
            let sub_disp = sub.props.display_name.as_deref().unwrap_or(sub_cid);
            let sub_projs = load_cluster_member_projects(store, sub.nid, parsers);
            for p in &sub_projs {
                if visible_by_id.insert(p.id.clone()) {
                    nid_to_visible_id.insert(p.nid, p.id.clone());
                    expanded_proj_nids.insert(p.nid);
                    expanded_visible_ids.insert(p.id.clone());
                    let mut node = project_row_to_topo_node(p, Some(sub_cid), Some(sub_disp));
                    node.props.insert("parent_cluster_id".into(), sub_cid.to_owned());
                    node.props.insert("clusterId".into(), sub_cid.to_owned());
                    visible_nodes.push(node);
                }
            }
        } else {
            let node = cluster_row_to_topo_node(sub);
            nid_to_visible_id.insert(sub.nid, node.id.clone());
            expanded_visible_ids.insert(node.id.clone());
            if visible_by_id.insert(node.id.clone()) {
                visible_nodes.push(node);
            }
        }
    }

    if !direct_proj_nids.is_empty() {
        let projs = load_projects_with_roles(store, Some(&direct_proj_nids), parsers);
        for p in &projs {
            if visible_by_id.insert(p.id.clone()) {
                nid_to_visible_id.insert(p.nid, p.id.clone());
                expanded_proj_nids.insert(p.nid);
                expanded_visible_ids.insert(p.id.clone());
                let mut node = project_row_to_topo_node(p, Some(domain_id), Some(domain_disp));
                node.props.insert("parent_cluster_id".into(), domain_id.to_owned());
                node.props.insert("clusterId".into(), domain_id.to_owned());
                visible_nodes.push(node);
            }
        }
    }

    Ok(())
}

fn load_cluster_member_projects(
    store: &GraphStore,
    cluster_nid: i64,
    parsers: &ce_parser_sdk::ParserRegistry,
) -> Vec<ProjectRow> {
    let empty = BTreeMap::new();
    let sql = format!(
        "SELECT e.to_id FROM edges e JOIN nodes p ON p.nid = e.to_id \
         WHERE e.from_id = {cluster_nid} AND e.kind = {} AND p.kind = {}",
        RelationshipKind::Contains.id(),
        NodeKind::Project.id()
    );
    let nids: Vec<i64> = store
        .execute_sql(&sql, &empty)
        .ok()
        .map(|r| {
            r.rows
                .iter()
                .filter_map(|row| row.first().and_then(Value::as_i64))
                .collect()
        })
        .unwrap_or_default();
    if nids.is_empty() {
        return Vec::new();
    }
    load_projects_with_roles(store, Some(&nids), parsers)
}

fn load_unclustered_projects(
    store: &GraphStore,
    parsers: &ce_parser_sdk::ParserRegistry,
) -> Vec<ProjectRow> {
    let empty = BTreeMap::new();
    let sql = format!(
        "SELECT p.nid FROM nodes p WHERE p.kind = {} \
         AND NOT EXISTS ( \
           SELECT 1 FROM edges e JOIN nodes c ON c.nid = e.from_id \
           WHERE e.to_id = p.nid AND e.kind = {} AND c.kind = {} \
         )",
        NodeKind::Project.id(),
        RelationshipKind::Contains.id(),
        NodeKind::Cluster.id()
    );
    let nids: Vec<i64> = store
        .execute_sql(&sql, &empty)
        .ok()
        .map(|r| {
            r.rows
                .iter()
                .filter_map(|row| row.first().and_then(Value::as_i64))
                .collect()
        })
        .unwrap_or_default();
    if nids.is_empty() {
        return Vec::new();
    }
    load_projects_with_roles(store, Some(&nids), parsers)
}

fn load_projects_with_roles(
    store: &GraphStore,
    nid_filter: Option<&[i64]>,
    parsers: &ce_parser_sdk::ParserRegistry,
) -> Vec<ProjectRow> {
    let empty = BTreeMap::new();
    let where_clause = match nid_filter {
        Some(nids) if !nids.is_empty() => format!(
            "kind = {} AND nid IN ({})",
            NodeKind::Project.id(),
            join_i64_csv(nids)
        ),
        Some(_) => return Vec::new(),
        None => format!("kind = {}", NodeKind::Project.id()),
    };

    let role_map = load_project_role_kinds(store, nid_filter);
    let sql = format!(
        "SELECT nid, id, coalesce(name, ''), coalesce(file_path, path, ''), \
         coalesce(json_extract(properties, '$.language'), ''), \
         coalesce(json_extract(properties, '$.role'), ''), \
         coalesce(json_extract(properties, '$.primary_role'), ''), \
         coalesce(json_extract(properties, '$.is_test'), 0), \
         coalesce(json_extract(properties, '$.is_aggregator'), 0) \
         FROM nodes WHERE {where_clause} ORDER BY id ASC"
    );
    let Ok(res) = store.execute_sql(&sql, &empty) else {
        return Vec::new();
    };

    let mut out = Vec::with_capacity(res.rows.len());
    for row in &res.rows {
        let Some(nid) = row.first().and_then(Value::as_i64) else {
            continue;
        };
        let id = row.get(1).and_then(Value::as_str).unwrap_or("").to_owned();
        if id.is_empty() {
            continue;
        }
        let name = row.get(2).and_then(Value::as_str).unwrap_or("").to_owned();
        let fp = row
            .get(3)
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .map(str::to_owned);
        let lang = row.get(4).and_then(Value::as_str).unwrap_or("").to_owned();
        let role_s = row.get(5).and_then(Value::as_str).unwrap_or("");
        let primary_role_s = row.get(6).and_then(Value::as_str).unwrap_or("");
        let is_test_flag = val_truthy(row.get(7));
        let is_agg = val_truthy(row.get(8));

        let role = role_map
            .get(&nid)
            .copied()
            .or_else(|| NodeKind::from_label(primary_role_s))
            .or_else(|| NodeKind::from_label(role_s))
            .unwrap_or(if is_test_flag {
                NodeKind::TestSuite
            } else {
                NodeKind::Service
            });
        let is_library = matches!(role, NodeKind::Library | NodeKind::SharedLibrary);
        let is_test = is_test_flag || role == NodeKind::TestSuite;
        out.push(ProjectRow {
            nid,
            id,
            name,
            file_path: fp,
            language: lang.clone(),
            role,
            is_library,
            is_test,
            is_aggregator: is_agg,
            is_callable_lang: is_code_lang(&lang, parsers),
        });
    }
    out
}

fn load_project_role_kinds(
    store: &GraphStore,
    nid_filter: Option<&[i64]>,
) -> HashMap<i64, NodeKind> {
    let empty = BTreeMap::new();
    let role_kinds = node_kinds_in_sql(&[
        NodeKind::Service,
        NodeKind::App,
        NodeKind::Worker,
        NodeKind::CliTool,
        NodeKind::Library,
        NodeKind::SharedLibrary,
        NodeKind::TestSuite,
    ]);
    let rels = rel_kinds_in_sql(&[RelationshipKind::BelongsTo, RelationshipKind::ImplementedBy]);
    let target_filter = match nid_filter {
        Some(nids) if !nids.is_empty() => format!(" AND e.to_id IN ({})", join_i64_csv(nids)),
        _ => String::new(),
    };
    let sql = format!(
        "SELECT e.to_id, r.kind FROM edges e JOIN nodes r ON r.nid = e.from_id \
         WHERE r.kind IN ({role_kinds}) AND e.kind IN ({rels}){target_filter}"
    );
    let mut map = HashMap::new();
    if let Ok(res) = store.execute_sql(&sql, &empty) {
        for row in &res.rows {
            if let (Some(pnid), Some(rkid)) = (
                row.first().and_then(Value::as_i64),
                row.get(1).and_then(Value::as_i64),
            ) && let Some(rk) = NodeKind::from_id(rkid as i32)
            {
                map.entry(pnid).or_insert(rk);
            }
        }
    }
    map
}

fn build_project_to_visible_owner_map(
    store: &GraphStore,
    nid_to_visible_id: &HashMap<i64, String>,
    expanded_cluster_nids: &HashSet<i64>,
) -> HashMap<i64, String> {
    let mut map: HashMap<i64, String> = HashMap::new();
    let empty = BTreeMap::new();

    // Map `sub_cluster_nid -> parent_cluster_nid` for 2-level clusters.
    let sub_sql = format!(
        "SELECT e.from_id, e.to_id FROM edges e \
         JOIN nodes p ON p.nid = e.from_id \
         JOIN nodes c ON c.nid = e.to_id \
         WHERE p.kind = {ck} AND c.kind = {ck} AND e.kind = {rel}",
        ck = NodeKind::Cluster.id(),
        rel = RelationshipKind::Contains.id()
    );
    let mut sub_to_parent: HashMap<i64, i64> = HashMap::new();
    if let Ok(res) = store.execute_sql(&sub_sql, &empty) {
        for row in &res.rows {
            if let (Some(pnid), Some(snid)) = (
                row.first().and_then(Value::as_i64),
                row.get(1).and_then(Value::as_i64),
            ) {
                sub_to_parent.insert(snid, pnid);
            }
        }
    }

    // Map every project contained by any leaf cluster to its currently visible node ID.
    let mem_sql = format!(
        "SELECT e.from_id, e.to_id FROM edges e \
         JOIN nodes c ON c.nid = e.from_id \
         JOIN nodes p ON p.nid = e.to_id \
         WHERE c.kind = {} AND p.kind = {} AND e.kind = {}",
        NodeKind::Cluster.id(),
        NodeKind::Project.id(),
        RelationshipKind::Contains.id()
    );
    if let Ok(res) = store.execute_sql(&mem_sql, &empty) {
        for row in &res.rows {
            let (Some(cnid), Some(pnid)) = (
                row.first().and_then(Value::as_i64),
                row.get(1).and_then(Value::as_i64),
            ) else {
                continue;
            };
            if let Some(vis) = nid_to_visible_id.get(&pnid) {
                map.insert(pnid, vis.clone());
            } else if let Some(vis) = nid_to_visible_id.get(&cnid) {
                map.insert(pnid, vis.clone());
            } else if let Some(&parent_nid) = sub_to_parent.get(&cnid)
                && !expanded_cluster_nids.contains(&parent_nid)
                && let Some(vis) = nid_to_visible_id.get(&parent_nid)
            {
                map.insert(pnid, vis.clone());
            }
        }
    }

    for (&snid, &pnid) in &sub_to_parent {
        if let Some(vis) = nid_to_visible_id.get(&snid) {
            map.insert(snid, vis.clone());
        } else if !expanded_cluster_nids.contains(&pnid)
            && let Some(vis) = nid_to_visible_id.get(&pnid)
        {
            map.insert(snid, vis.clone());
        }
    }

    for (&nid, vis) in nid_to_visible_id {
        map.entry(nid).or_insert_with(|| vis.clone());
    }
    map
}

fn augment_role_nids_for_visible_projects(
    store: &GraphStore,
    nid_to_visible_id: &mut HashMap<i64, String>,
    proj_to_visible: &mut HashMap<i64, String>,
    expanded_proj_nids: &mut HashSet<i64>,
) {
    let empty = BTreeMap::new();
    let role_kinds = node_kinds_in_sql(&[
        NodeKind::Service,
        NodeKind::App,
        NodeKind::Worker,
        NodeKind::CliTool,
        NodeKind::Library,
        NodeKind::SharedLibrary,
        NodeKind::TestSuite,
    ]);
    let rels = rel_kinds_in_sql(&[
        RelationshipKind::BelongsTo,
        RelationshipKind::ImplementedBy,
    ]);
    let sql = format!(
        "SELECT e.from_id, e.to_id FROM edges e \
         JOIN nodes r ON r.nid = e.from_id \
         JOIN nodes p ON p.nid = e.to_id \
         WHERE r.kind IN ({role_kinds}) AND p.kind = {} AND e.kind IN ({rels})",
        NodeKind::Project.id()
    );
    let Ok(res) = store.execute_sql(&sql, &empty) else {
        return;
    };
    let mut extra_vis: Vec<(i64, String)> = Vec::new();
    let mut extra_owner: Vec<(i64, String)> = Vec::new();
    let mut extra_exp: Vec<i64> = Vec::new();
    for row in &res.rows {
        let (Some(rnid), Some(pnid)) = (
            row.first().and_then(Value::as_i64),
            row.get(1).and_then(Value::as_i64),
        ) else {
            continue;
        };
        if let Some(vis) = nid_to_visible_id.get(&pnid) {
            extra_vis.push((rnid, vis.clone()));
        }
        if let Some(owner) = proj_to_visible.get(&pnid) {
            extra_owner.push((rnid, owner.clone()));
        }
        if expanded_proj_nids.contains(&pnid) {
            extra_exp.push(rnid);
        }
    }
    for (rnid, vis) in extra_vis {
        nid_to_visible_id.entry(rnid).or_insert(vis);
    }
    for (rnid, owner) in extra_owner {
        proj_to_visible.entry(rnid).or_insert(owner);
    }
    expanded_proj_nids.extend(extra_exp);
}

fn is_cluster_visible_id(id: &str) -> bool {
    id.starts_with("cluster:") || id.starts_with("subcluster:")
}

fn record_visible_edge(
    map: &mut BTreeMap<(String, String, RelationshipKind), u32>,
    src_id: &str,
    dst_id: &str,
    rk: RelationshipKind,
    cnt: u32,
) {
    let key = (src_id.to_owned(), dst_id.to_owned(), rk);
    if is_cluster_visible_id(src_id) {
        *map.entry(key).or_insert(0) += cnt;
    } else {
        map.entry(key)
            .and_modify(|v| *v = (*v).max(cnt))
            .or_insert(cnt);
    }
}

#[allow(clippy::too_many_arguments)]
fn collect_visible_edges_and_infra(
    store: &GraphStore,
    visible_nids: &[i64],
    nid_to_visible_id: &HashMap<i64, String>,
    proj_to_visible: &HashMap<i64, String>,
    expanded_proj_nids: &HashSet<i64>,
    expanded_visible_ids: &HashSet<String>,
    expanded_set: &HashSet<String>,
    shared_databases_only: bool,
) -> (Vec<TopoEdge>, Vec<TopoNode>) {
    if visible_nids.is_empty() {
        return (Vec::new(), Vec::new());
    }
    let empty = BTreeMap::new();
    let rels = rel_kinds_in_sql(&[
        RelationshipKind::ServiceCall,
        RelationshipKind::DependsOn,
        RelationshipKind::IntegratesWith,
        RelationshipKind::UsesDb,
        RelationshipKind::PublishesTo,
        RelationshipKind::SubscribesTo,
        RelationshipKind::UsesApi,
    ]);
    let in_csv = join_i64_csv(visible_nids);
    let sql = format!(
        "SELECT e.from_id, e.to_id, e.kind, t.id, t.kind, coalesce(t.name, t.id), \
         coalesce(json_extract(e.properties, '$.evidence_count'), 1), \
         json_extract(t.properties, '$.broker'), \
         json_extract(t.properties, '$.broker_type'), \
         json_extract(t.properties, '$.is_internal') \
         FROM edges e JOIN nodes t ON t.nid = e.to_id \
         WHERE e.from_id IN ({in_csv}) AND e.kind IN ({rels})"
    );

    let mut entity_edges: BTreeMap<(String, String, RelationshipKind), u32> = BTreeMap::new();
    let mut infra_info: HashMap<String, InfraInfo> = HashMap::new();
    let mut infra_edges: BTreeMap<(String, String, RelationshipKind), u32> = BTreeMap::new();
    let mut infra_owners: HashMap<String, HashSet<String>> = HashMap::new();

    if let Ok(res) = store.execute_sql(&sql, &empty) {
        for row in &res.rows {
            let (Some(fnid), Some(tnid), Some(rkid), Some(tid), Some(tkid)) = (
                row.first().and_then(Value::as_i64),
                row.get(1).and_then(Value::as_i64),
                row.get(2).and_then(Value::as_i64),
                row.get(3).and_then(Value::as_str),
                row.get(4).and_then(Value::as_i64),
            ) else {
                continue;
            };
            let Some(src_id) = nid_to_visible_id.get(&fnid) else {
                continue;
            };
            let (Some(rk), Some(tk)) = (
                RelationshipKind::from_id(rkid as i32),
                NodeKind::from_id(tkid as i32),
            ) else {
                continue;
            };
            let cnt = row.get(6).and_then(Value::as_i64).unwrap_or(1).max(1) as u32;

            if matches!(
                tk,
                NodeKind::Database | NodeKind::Topic | NodeKind::ExternalService
            ) {
                if tk == NodeKind::Topic
                    && is_internal_topic_fields(
                        row.get(7).and_then(Value::as_str),
                        row.get(8).and_then(Value::as_str),
                        row.get(9),
                    )
                {
                    continue;
                }
                let tname = row.get(5).and_then(Value::as_str).unwrap_or(tid);
                infra_info
                    .entry(tid.to_owned())
                    .or_insert_with(|| InfraInfo {
                        id: tid.to_owned(),
                        kind: tk,
                        name: tname.to_owned(),
                    });
                infra_owners
                    .entry(tid.to_owned())
                    .or_default()
                    .insert(src_id.clone());
                record_visible_edge(&mut infra_edges, src_id, tid, rk, cnt);
            } else if tk == NodeKind::Cluster {
                if let Some(dst_id) = nid_to_visible_id
                    .get(&tnid)
                    .or_else(|| proj_to_visible.get(&tnid))
                    && dst_id != src_id
                {
                    record_visible_edge(&mut entity_edges, src_id, dst_id, rk, cnt);
                }
            } else if matches!(
                tk,
                NodeKind::Project
                    | NodeKind::Service
                    | NodeKind::App
                    | NodeKind::Worker
                    | NodeKind::CliTool
                    | NodeKind::Library
                    | NodeKind::SharedLibrary
                    | NodeKind::TestSuite
            ) && let Some(dst_id) = proj_to_visible.get(&tnid)
                && dst_id != src_id
            {
                record_visible_edge(&mut entity_edges, src_id, dst_id, rk, cnt);
            }
        }
    }

    // Include incoming project- and role-level edges targeting expanded cluster members.
    if !expanded_proj_nids.is_empty() {
        let exp_vec: Vec<i64> = expanded_proj_nids.iter().copied().collect();
        let exp_csv = join_i64_csv(&exp_vec);
        let inc_rels = rel_kinds_in_sql(&[
            RelationshipKind::ServiceCall,
            RelationshipKind::DependsOn,
            RelationshipKind::IntegratesWith,
        ]);
        let src_kinds = node_kinds_in_sql(&[
            NodeKind::Project,
            NodeKind::Service,
            NodeKind::App,
            NodeKind::Worker,
            NodeKind::CliTool,
            NodeKind::Library,
            NodeKind::SharedLibrary,
            NodeKind::TestSuite,
        ]);
        let inc_sql = format!(
            "SELECT e.from_id, e.to_id, e.kind, \
             coalesce(json_extract(e.properties, '$.evidence_count'), 1) \
             FROM edges e JOIN nodes s ON s.nid = e.from_id \
             WHERE e.to_id IN ({exp_csv}) AND s.kind IN ({src_kinds}) AND e.kind IN ({inc_rels})"
        );
        if let Ok(res) = store.execute_sql(&inc_sql, &empty) {
            for row in &res.rows {
                let (Some(fnid), Some(tnid), Some(rkid)) = (
                    row.first().and_then(Value::as_i64),
                    row.get(1).and_then(Value::as_i64),
                    row.get(2).and_then(Value::as_i64),
                ) else {
                    continue;
                };
                if let (Some(src_id), Some(dst_id), Some(rk)) = (
                    proj_to_visible.get(&fnid),
                    nid_to_visible_id.get(&tnid),
                    RelationshipKind::from_id(rkid as i32),
                ) && src_id != dst_id
                {
                    let cnt = row.get(3).and_then(Value::as_i64).unwrap_or(1).max(1) as u32;
                    entity_edges
                        .entry((src_id.clone(), dst_id.clone(), rk))
                        .and_modify(|v| *v = (*v).max(cnt))
                        .or_insert(cnt);
                }
            }
        }
    }

    // Filter infra nodes: in By Role, a single role bucket (`Services`) can encompass every
    // microservice in the workspace, so infra touched by even 1 role cluster must stay visible
    // (grouped into collapsible Shared Databases / Shared Topics / External Services nodes).
    // Only `shared_databases_only` restricts to DBs touched by >= 2 distinct visible owners.
    let mut infra_id_remap: HashMap<String, String> = HashMap::new();
    let mut infra_nodes: Vec<TopoNode> = Vec::new();
    let mut shared_buckets: BTreeMap<SharedInfraKind, Vec<TopoNode>> = BTreeMap::new();
    for (iid, info) in &infra_info {
        if shared_databases_only && info.kind != NodeKind::Database {
            continue;
        }
        let owners = infra_owners.get(iid);
        let owner_count = owners.map_or(0, HashSet::len);
        let touches_expanded = owners.is_some_and(|set| {
            set.iter().any(|o| expanded_visible_ids.contains(o))
        });
        let keep = if shared_databases_only {
            owner_count >= 2
        } else {
            owner_count >= 1 || touches_expanded
        };
        if !keep {
            continue;
        }
        let mut node = infra_info_to_topo_node(info);
        let shared_kind =
            SharedInfraKind::from_node(&node).unwrap_or(SharedInfraKind::Externals);
        if shared_kind.is_expanded(expanded_set) {
            node.props
                .insert("parent_cluster_id".into(), shared_kind.cluster_id().into());
            node.props
                .insert("clusterId".into(), shared_kind.cluster_id().into());
            node.props
                .insert("domain".into(), shared_kind.display_name().into());
            infra_id_remap.insert(iid.clone(), iid.clone());
            infra_nodes.push(node);
        } else if touches_expanded {
            node.props
                .insert("shared_infra_cluster".into(), shared_kind.cluster_id().into());
            infra_id_remap.insert(iid.clone(), iid.clone());
            infra_nodes.push(node);
        } else {
            shared_buckets.entry(shared_kind).or_default().push(node);
        }
    }

    for (shared_kind, mut items) in shared_buckets {
        items.sort_by(|a, b| a.name.cmp(&b.name).then_with(|| a.id.cmp(&b.id)));
        if items.len() == 1 {
            if let Some(r) = items.into_iter().next() {
                infra_id_remap.insert(r.id.clone(), r.id.clone());
                infra_nodes.push(r);
            }
        } else if items.len() >= 2 {
            let group_id = shared_kind.node_id().to_owned();
            for r in &items {
                infra_id_remap.insert(r.id.clone(), group_id.clone());
            }
            let refs: Vec<&TopoNode> = items.iter().collect();
            let mut group_node = build_shared_infra_cluster_node(shared_kind, &refs);
            group_node.props.insert("zone".into(), "data".into());
            infra_nodes.push(group_node);
        }
    }

    let mut edges: Vec<TopoEdge> = Vec::new();
    for ((src, dst, rk), cnt) in entity_edges {
        edges.push(build_l5_topo_edge(&src, &dst, rk, cnt));
    }
    let mut rolled_infra_edges: BTreeMap<(String, String, RelationshipKind), u32> = BTreeMap::new();
    for ((src, dst, rk), cnt) in infra_edges {
        if let Some(mapped_dst) = infra_id_remap.get(&dst) {
            *rolled_infra_edges
                .entry((src, mapped_dst.clone(), rk))
                .or_insert(0) += cnt;
        }
    }
    for ((src, dst, rk), cnt) in rolled_infra_edges {
        edges.push(build_l5_topo_edge(&src, &dst, rk, cnt));
    }
    (edges, infra_nodes)
}

fn cluster_row_to_topo_node(row: &L5ClusterRow) -> TopoNode {
    let p = &row.props;
    let display_base = p
        .display_name
        .as_deref()
        .filter(|s| !s.is_empty())
        .unwrap_or(&p.cluster_id);
    let count = p.unit_count.max(p.project_count);
    let (node_kind, tag) = cluster_kind_and_tag(p);
    let (bg, border) = cluster_colors(p);

    let mut props = BTreeMap::new();
    populate_cluster_identity_props(&mut props, p);
    populate_cluster_count_props(&mut props, p, count);
    populate_cluster_domain_props(&mut props, p, display_base, tag);
    populate_cluster_style_props(&mut props, p, bg, border);

    TopoNode {
        id: row.id.clone(),
        kind: node_kind.to_owned(),
        name: p.cluster_id.clone(),
        display_name: Some(format!("{display_base} ({count})")),
        file_path: row.file_path.clone(),
        line_start: None,
        line_end: None,
        parent_id: None,
        props,
    }
}

fn cluster_kind_and_tag(p: &ClusterProps) -> (&'static str, &'static str) {
    if p.is_sub_cluster {
        return ("Cluster", "SUB");
    }
    if p.is_library {
        return ("Library", "LIB");
    }
    match p.cluster_id.as_str() {
        "services" => ("Service", "SVC"),
        "cli-tools" => ("CliTool", "CLI"),
        "workers" => ("Worker", "WRK"),
        "apps" => ("App", "APP"),
        _ => ("Cluster", "CLU"),
    }
}

fn cluster_colors(p: &ClusterProps) -> (&'static str, &'static str) {
    if p.is_sub_cluster {
        return ("#0369a1", "#075985");
    }
    if p.is_library {
        return ("#475569", "#334155");
    }
    match p.cluster_id.as_str() {
        "services" => ("#dc2626", "#991b1b"),
        "cli-tools" => ("#d97706", "#92400e"),
        "workers" => ("#7c3aed", "#4c1d95"),
        "apps" => ("#0288d1", "#01579b"),
        _ => ("#4f46e5", "#312e81"),
    }
}

fn populate_cluster_identity_props(props: &mut BTreeMap<String, String>, p: &ClusterProps) {
    props.insert("is_cluster".into(), "true".into());
    if p.is_sub_cluster {
        props.insert("is_sub_cluster".into(), "true".into());
    }
    if let Some(ref pid) = p.parent_cluster_id {
        props.insert("parent_cluster_id".into(), pid.clone());
    }
    props.insert("cluster_id".into(), p.cluster_id.clone());
    props.insert("cluster_kind".into(), p.cluster_kind.clone());
}

fn populate_cluster_count_props(
    props: &mut BTreeMap<String, String>,
    p: &ClusterProps,
    member_count: u32,
) {
    props.insert("unit_count".into(), p.unit_count.to_string());
    props.insert("project_count".into(), p.project_count.to_string());
    props.insert("member_count".into(), member_count.to_string());
    props.insert("sub_cluster_count".into(), p.sub_cluster_count.to_string());
    props.insert("private_db_count".into(), p.private_db_count.to_string());
    props.insert("private_topic_count".into(), p.private_topic_count.to_string());
    props.insert("private_ext_count".into(), p.private_ext_count.to_string());
}

fn populate_cluster_domain_props(
    props: &mut BTreeMap<String, String>,
    p: &ClusterProps,
    display_base: &str,
    tag: &str,
) {
    if let Some(ref preview) = p.members_preview_json {
        props.insert("members_preview_json".into(), preview.clone());
    }
    props.insert(
        "domain".into(),
        p.parent_cluster_id
            .clone()
            .unwrap_or_else(|| p.cluster_id.clone()),
    );
    props.insert("domainDisplayName".into(), display_base.to_owned());
    props.insert("displayTag".into(), tag.to_owned());
    props.insert(
        "zone".into(),
        p.zone.clone().unwrap_or_else(|| "service".to_owned()),
    );
}

fn populate_cluster_style_props(
    props: &mut BTreeMap<String, String>,
    p: &ClusterProps,
    bg: &str,
    border: &str,
) {
    props.insert("bgColor".into(), bg.to_owned());
    props.insert("borderColor".into(), border.to_owned());
    props.insert("language".into(), p.languages.join(", "));
    props.insert("is_library".into(), bool_str(p.is_library).to_owned());
    if let Some(t) = p.tier {
        props.insert("tier".into(), t.to_string());
    }
    if let Some(ref reason) = p.tier_reason {
        props.insert("tier_reason".into(), reason.clone());
    }
}

fn project_row_to_topo_node(
    p: &ProjectRow,
    domain: Option<&str>,
    domain_display: Option<&str>,
) -> TopoNode {
    let mut props = BTreeMap::new();
    props.insert("role".into(), p.role.label().to_owned());
    props.insert("is_library".into(), bool_str(p.is_library).to_owned());
    if !p.language.is_empty() {
        props.insert("language".into(), p.language.clone());
    }
    if let Some(d) = domain {
        props.insert("domain".into(), d.to_owned());
    }
    if let Some(dd) = domain_display {
        props.insert("domainDisplayName".into(), dd.to_owned());
    }
    TopoNode {
        id: p.id.clone(),
        kind: p.role.label().to_owned(),
        name: p.name.clone(),
        display_name: Some(p.name.clone()),
        file_path: p.file_path.clone(),
        line_start: None,
        line_end: None,
        parent_id: None,
        props,
    }
}

fn infra_info_to_topo_node(info: &InfraInfo) -> TopoNode {
    let mut props = BTreeMap::new();
    props.insert("zone".into(), "data".into());
    TopoNode {
        id: info.id.clone(),
        kind: info.kind.label().to_owned(),
        name: info.name.clone(),
        display_name: Some(info.name.clone()),
        file_path: None,
        line_start: None,
        line_end: None,
        parent_id: None,
        props,
    }
}

fn build_l5_topo_edge(src: &str, dst: &str, rk: RelationshipKind, count: u32) -> TopoEdge {
    let category = match rk {
        RelationshipKind::ServiceCall => "service_call",
        RelationshipKind::UsesDb => "data",
        RelationshipKind::PublishesTo | RelationshipKind::SubscribesTo => "messaging",
        RelationshipKind::IntegratesWith | RelationshipKind::UsesApi => "external",
        RelationshipKind::DependsOn => "library",
        _ => "library",
    };
    let mut props = BTreeMap::new();
    props.insert("count".into(), count.to_string());
    TopoEdge {
        id: format!("l5:{src}->{dst}:{}", rk.label()),
        source: src.to_owned(),
        target: dst.to_owned(),
        kind: rk.label().to_owned(),
        category: category.to_owned(),
        is_transitive: false,
        is_inferred: false,
        props,
    }
}

fn is_infra_lang(lang: &str) -> bool {
    let trimmed = lang.trim();
    ce_semantics::typed_bridge::is_infra_service_ecosystem(trimmed)
        || matches!(
            trimmed.to_ascii_lowercase().as_str(),
            "infra" | "hcl" | "helm" | "kubernetes" | "docker"
        )
}

fn is_code_lang(lang: &str, parsers: &ce_parser_sdk::ParserRegistry) -> bool {
    let low = lang.trim().to_ascii_lowercase();
    if low.is_empty() {
        return true;
    }
    if let Some(parser) = parsers.all_file_parsers().iter().find(|p| {
        p.id().as_str().eq_ignore_ascii_case(&low)
            || p.extensions()
                .iter()
                .any(|ext| ext.trim_start_matches('.').eq_ignore_ascii_case(&low))
    }) {
        return parsers.is_callable_language(parser.id());
    }
    !ce_semantics::KnownUnparsedExtensions::is_infra_ext(&format!(".{low}"))
}

fn val_truthy(val: Option<&Value>) -> bool {
    match val {
        Some(Value::Bool(b)) => *b,
        Some(Value::Number(n)) => n.as_i64().unwrap_or(0) != 0,
        Some(Value::String(s)) => s.eq_ignore_ascii_case("true") || s == "1",
        _ => false,
    }
}

fn join_i64_csv(ids: &[i64]) -> String {
    ids.iter()
        .map(i64::to_string)
        .collect::<Vec<_>>()
        .join(",")
}
