//! Stage 5.10: Materializes first-class Layer 5 `:Cluster` nodes and strictly top-down
//! (`L5 -> L5`, `L5 -> L4`, `L5 -> L2`) membership and boundary edges directly in the graph.
//!
//! Zero upward edges are ever emitted: lower-layer nodes (`Project` L2, `Database`/`Topic`/
//! `ExternalService` L4) never point up to `Cluster` (L5). Both full scans (`ClusterPass`
//! over [`WorkGraph`]) and incremental scans (`refresh_l5_clusters_in_db` over [`GraphStore`])
//! execute the exact same pure clustering core (`compute_l5_clusters`) for 0-diff parity.

pub(crate) mod leiden;

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use ce_ontology::{
    ClusterProps, EdgeData, GraphNode, NodeData, NodeKind, RelationshipKind, RolledUpEvidenceProps,
    node_kinds_in_sql, rel_kinds_in_sql,
};
use ce_parser_sdk::ParserRegistry;
use ce_storage::{DeltaEdge, DeltaNode, GraphStore, IndexedGraphWriter};
use rustc_hash::{FxHashMap, FxHashSet};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::error::IndexResult;
use crate::graph::{NodeIdx, WorkGraph};
use crate::passes::{GraphPass, PassContext, PassProgress, PassStats};

const LOGICAL_STRUCTURE_ID: &str = "ws:sys:logical";
const SHARED_LIBS_CLUSTER_ID: &str = "shared-libraries";
const SHARED_LIBS_DISPLAY_NAME: &str = "Shared Libraries";
const STANDALONE_POOL_CLUSTER_ID: &str = "standalone-services";
const STANDALONE_POOL_DISPLAY_NAME: &str = "Standalone Services";

const CLUSTER_KIND_SERVICE: &str = "ServiceCluster";
const CLUSTER_KIND_MANUAL: &str = "ManualCluster";
const CLUSTER_KIND_FAN_OUT: &str = "FanOutPool";
const CLUSTER_KIND_SHARED_LIBS: &str = "SharedLibraries";
const CLUSTER_KIND_SUB: &str = "SubCluster";

const MAX_STANDALONE_BEFORE_POOL: usize = 8;
const SUB_CLUSTER_THRESHOLD: usize = 24;
const TARGET_SUB_CLUSTER_SIZE: usize = 18;
const STRUCTURAL_TWIN_JACCARD_MIN: f64 = 0.65;
const STRUCTURAL_TWIN_MIN_GROUP: usize = 3;
const STRUCTURAL_TWIN_MAX_DEGREE: usize = 6;
const MIN_FAN_OUT_TWIN_COUNT: usize = 3;
const HUB_THRESHOLD: f64 = 0.15;
const LEIDEN_RESOLUTION: f64 = 1.0;
const CLUSTER_EVIDENCE_CAP: usize = 64;
const MAX_PREVIEW_ITEMS: usize = 30;

pub struct ClusterPass;

impl GraphPass for ClusterPass {
    fn name(&self) -> &'static str {
        "5.10_clusters"
    }

    fn run(&self, ctx: &mut PassContext<'_>) -> PassStats {
        self.run_with_progress(ctx, &PassProgress::noop())
    }

    fn run_with_progress(
        &self,
        ctx: &mut PassContext<'_>,
        progress: &PassProgress<'_>,
    ) -> PassStats {
        let mut stats = PassStats::default();
        let input = extract_input_from_work_graph(ctx.graph, &ctx.options.workspace_root, ctx.parsers);
        if input.projects.is_empty() {
            return stats;
        }
        progress.report(0.25, || {
            format!("Clustering {} workspace projects...", input.projects.len())
        });

        let mat = compute_l5_clusters(&input);
        if mat.clusters.is_empty() {
            return stats;
        }

        progress.report(0.75, || {
            format!(
                "Materializing {} Layer 5 cluster nodes...",
                mat.clusters.len()
            )
        });

        let workspace_idx = ctx.graph.nodes_of_kind(NodeKind::Workspace).next();
        let (logical_idx, logical_created) = ctx.graph.add_node_or_get(GraphNode::new(
            LOGICAL_STRUCTURE_ID,
            "Logical Structure",
            NodeData::LogicalStructure,
        ));
        if logical_created {
            stats.nodes_added += 1;
        }
        if let Some(ws_idx) = workspace_idx
            && ctx
                .graph
                .add_edge(ws_idx, logical_idx, RelationshipKind::Contains, EdgeData::None)
                .is_some()
        {
            stats.edges_added += 1;
        }

        let mut id_to_idx: FxHashMap<String, NodeIdx> = FxHashMap::default();
        for c in &mat.clusters {
            let mut gnode = GraphNode::new(
                &c.node_id,
                &c.props.cluster_id,
                NodeData::Cluster(c.props.clone()),
            );
            if let Some(ref fp) = c.file_path {
                gnode = gnode.with_file_path(fp.as_str());
            }
            let (cidx, created) = ctx.graph.add_node_or_get(gnode);
            if created {
                stats.nodes_added += 1;
            }
            id_to_idx.insert(c.node_id.clone(), cidx);
        }

        for edge in &mat.edges {
            let from_idx = id_to_idx
                .get(&edge.from_id)
                .copied()
                .or_else(|| ctx.graph.get_by_id(&edge.from_id));
            let to_idx = id_to_idx
                .get(&edge.to_id)
                .copied()
                .or_else(|| ctx.graph.get_by_id(&edge.to_id));
            let (Some(fi), Some(ti)) = (from_idx, to_idx) else {
                continue;
            };
            if fi == ti {
                continue;
            }
            if ctx
                .graph
                .add_edge(fi, ti, edge.kind, edge.data.clone())
                .is_some()
            {
                stats.edges_added += 1;
            }
        }

        let top_count = mat
            .clusters
            .iter()
            .filter(|c| !c.props.is_sub_cluster)
            .count();
        stats.summary = Some(format!(
            "Materialized {top_count} clusters ({} nodes, {} edges)",
            stats.nodes_added, stats.edges_added
        ));
        stats
    }
}

/// Refreshes Layer 5 `:Cluster` nodes and edges in `db_path` after an incremental delta commit,
/// executing the exact same clustering algorithm as [`ClusterPass`] for 0-diff parity.
pub fn refresh_l5_clusters_in_db(
    db_path: &Path,
    workspace_root: &Path,
    parsers: &ParserRegistry,
) -> IndexResult<Option<(usize, usize)>> {
    let input = {
        let store = GraphStore::open_read_only(db_path)?;
        extract_input_from_store(&store, workspace_root, parsers)
    };
    let mat = compute_l5_clusters(&input);
    let mut delta_nodes: Vec<DeltaNode> = Vec::new();
    let mut delta_edges: Vec<DeltaEdge> = Vec::new();

    if !mat.clusters.is_empty() {
        delta_nodes.push(DeltaNode {
            id: LOGICAL_STRUCTURE_ID.to_owned(),
            kind: NodeKind::LogicalStructure,
            name: "Logical Structure".to_owned(),
            path: None,
            file_path: None,
            properties_json: "{}".to_owned(),
            owned_by_dirty_files: false,
            update_properties_only: false,
        });
        if let Some(ref ws_id) = input.workspace_id {
            delta_edges.push(DeltaEdge {
                from_id: ws_id.clone(),
                to_id: LOGICAL_STRUCTURE_ID.to_owned(),
                kind: RelationshipKind::Contains,
                properties_json: None,
            });
        }
        for c in &mat.clusters {
            let props_json = serde_json::to_string(&c.props).unwrap_or_else(|_| "{}".to_owned());
            delta_nodes.push(DeltaNode {
                id: c.node_id.clone(),
                kind: NodeKind::Cluster,
                name: c.props.cluster_id.clone(),
                path: None,
                file_path: c.file_path.clone(),
                properties_json: props_json,
                owned_by_dirty_files: false,
                update_properties_only: false,
            });
        }
        for e in &mat.edges {
            let props_json = if e.data.is_none() {
                None
            } else {
                serde_json::to_string(&e.data.as_flat_properties()).ok()
            };
            delta_edges.push(DeltaEdge {
                from_id: e.from_id.clone(),
                to_id: e.to_id.clone(),
                kind: e.kind,
                properties_json: props_json,
            });
        }
    }

    let totals = IndexedGraphWriter::replace_l5_clusters(db_path, &delta_nodes, &delta_edges)?;
    Ok(Some(totals))
}

#[derive(Debug, Clone)]
struct ClusterProjectInput {
    id: String,
    name: String,
    language: String,
    role: NodeKind,
    is_library: bool,
    is_test: bool,
    is_aggregator: bool,
    is_callable_lang: bool,
    has_entrypoint: bool,
    file_path: Option<String>,
    parent_project_id: Option<String>,
}

#[derive(Debug, Clone)]
struct ClusterProjectEdge {
    from_proj_id: String,
    to_proj_id: String,
    kind: RelationshipKind,
}

#[derive(Debug, Clone)]
struct ClusterInfraLink {
    proj_id: String,
    infra_id: String,
    infra_kind: NodeKind,
    rel: RelationshipKind,
}

#[derive(Debug, Default)]
struct ClusterGraphInput {
    workspace_root: PathBuf,
    workspace_id: Option<String>,
    projects: Vec<ClusterProjectInput>,
    project_edges: Vec<ClusterProjectEdge>,
    infra_links: Vec<ClusterInfraLink>,
    shared_tables: Vec<(String, String)>,
}

#[derive(Debug)]
struct MaterializedClusterNode {
    node_id: String,
    file_path: Option<String>,
    props: ClusterProps,
}

#[derive(Debug)]
struct MaterializedClusterEdge {
    from_id: String,
    to_id: String,
    kind: RelationshipKind,
    data: EdgeData,
}

#[derive(Debug, Default)]
struct ClusterMaterialization {
    clusters: Vec<MaterializedClusterNode>,
    edges: Vec<MaterializedClusterEdge>,
}

#[derive(Debug, Clone)]
struct ClusterUnit {
    id: String,
    name: String,
    languages: Vec<String>,
    member_project_ids: Vec<String>,
    member_project_names: Vec<String>,
    role: NodeKind,
    is_library_only: bool,
    is_entrypoint: bool,
    file_path: Option<String>,
}

#[derive(Debug, Clone)]
struct WeightedUnitEdge {
    from: usize,
    to: usize,
    weight: f64,
}

#[derive(Debug, Serialize)]
struct MemberPreviewItem {
    id: String,
    name: String,
    kind: String,
    #[serde(rename = "filePath")]
    file_path: String,
}

#[derive(Debug, Deserialize)]
#[serde(untagged)]
enum ManualClusterFile {
    List(Vec<ManualClusterEntry>),
    Object(ManualClusterDoc),
}

#[derive(Debug, Default, Deserialize)]
struct ManualClusterDoc {
    #[serde(default)]
    clusters: Vec<ManualClusterEntry>,
    #[serde(default)]
    overrides: BTreeMap<String, ManualOverrideValue>,
}

#[derive(Debug, Deserialize)]
struct ManualClusterEntry {
    #[serde(default)]
    name: String,
    #[serde(default, alias = "displayName")]
    display_name: Option<String>,
    #[serde(default)]
    members: Vec<String>,
}

#[derive(Debug, Deserialize)]
#[serde(untagged)]
enum ManualOverrideValue {
    Name(String),
    Obj { cluster: String },
}

fn is_entrypoint_role(role: NodeKind) -> bool {
    matches!(role, NodeKind::App | NodeKind::Ingress | NodeKind::CliTool)
}

fn is_code_language(lang: &str, parsers: &ParserRegistry) -> bool {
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

fn extract_input_from_work_graph(
    graph: &WorkGraph,
    workspace_root: &Path,
    parsers: &ParserRegistry,
) -> ClusterGraphInput {
    let mut input = ClusterGraphInput {
        workspace_root: workspace_root.to_path_buf(),
        workspace_id: graph
            .nodes_of_kind(NodeKind::Workspace)
            .next()
            .map(|idx| graph.node(idx).id.clone()),
        ..Default::default()
    };

    // Map `Project -> Role` (`Service`/`App`/`Worker`/`CliTool`/`Library`/`TestSuite`)
    let mut role_to_proj: FxHashMap<NodeIdx, NodeIdx> = FxHashMap::default();
    let mut proj_role: FxHashMap<NodeIdx, NodeKind> = FxHashMap::default();
    for nidx in graph.alive_nodes() {
        let k = graph.node(nidx).kind();
        if matches!(
            k,
            NodeKind::Service
                | NodeKind::App
                | NodeKind::Worker
                | NodeKind::CliTool
                | NodeKind::Library
                | NodeKind::SharedLibrary
                | NodeKind::TestSuite
        ) {
            for e in graph.out_edges(nidx) {
                if matches!(
                    e.kind,
                    RelationshipKind::BelongsTo | RelationshipKind::ImplementedBy
                ) && graph.is_alive(e.to)
                    && graph.node(e.to).kind() == NodeKind::Project
                {
                    role_to_proj.insert(nidx, e.to);
                    proj_role.entry(e.to).or_insert(k);
                }
            }
        }
    }

    // Track `Project -[:CONTAINS]-> Project` nesting and `EntryPoint` ownership.
    let mut parent_proj: FxHashMap<NodeIdx, String> = FxHashMap::default();
    let mut proj_has_ep: FxHashSet<NodeIdx> = FxHashSet::default();
    for pidx in graph.nodes_of_kind(NodeKind::Project) {
        if !graph.is_alive(pidx) {
            continue;
        }
        let pid = graph.node(pidx).id.clone();
        for e in graph.out_edges(pidx) {
            if !graph.is_alive(e.to) {
                continue;
            }
            let tk = graph.node(e.to).kind();
            if e.kind == RelationshipKind::Contains && tk == NodeKind::Project {
                parent_proj.insert(e.to, pid.clone());
            } else if e.kind == RelationshipKind::HasEntrypoint
                || (e.kind == RelationshipKind::Contains && tk == NodeKind::EntryPoint)
            {
                proj_has_ep.insert(pidx);
            }
        }
    }

    let mut proj_id_by_idx: FxHashMap<NodeIdx, String> = FxHashMap::default();
    for pidx in graph.nodes_of_kind(NodeKind::Project) {
        if !graph.is_alive(pidx) {
            continue;
        }
        let node = graph.node(pidx);
        let NodeData::Project(ref pp) = node.data else {
            continue;
        };
        let lang = pp.language.clone().unwrap_or_default();
        let role = proj_role
            .get(&pidx)
            .copied()
            .or_else(|| pp.primary_role.as_deref().and_then(NodeKind::from_label))
            .or_else(|| NodeKind::from_label(&pp.role))
            .unwrap_or(if pp.is_test {
                NodeKind::TestSuite
            } else {
                NodeKind::Service
            });
        let is_lib = matches!(role, NodeKind::Library | NodeKind::SharedLibrary);
        let is_test = pp.is_test || role == NodeKind::TestSuite;
        let has_ep = proj_has_ep.contains(&pidx) || is_entrypoint_role(role);
        proj_id_by_idx.insert(pidx, node.id.clone());
        input.projects.push(ClusterProjectInput {
            id: node.id.clone(),
            name: node.name.clone(),
            language: lang.clone(),
            role,
            is_library: is_lib,
            is_test,
            is_aggregator: pp.is_aggregator,
            is_callable_lang: is_code_language(&lang, parsers),
            has_entrypoint: has_ep,
            file_path: node.file_path.clone().or_else(|| node.path.clone()),
            parent_project_id: parent_proj.get(&pidx).cloned(),
        });
    }

    let resolve_proj_id = |nidx: NodeIdx| -> Option<&str> {
        proj_id_by_idx
            .get(&nidx)
            .or_else(|| role_to_proj.get(&nidx).and_then(|p| proj_id_by_idx.get(p)))
            .map(String::as_str)
    };

    let mut seen_proj_edges: FxHashSet<(String, String, RelationshipKind)> = FxHashSet::default();
    let mut seen_infra_links: FxHashSet<(String, String, NodeKind, RelationshipKind)> =
        FxHashSet::default();
    let mut seen_tables: FxHashSet<(String, String)> = FxHashSet::default();

    let mut edge_sources: Vec<(NodeIdx, String)> = Vec::with_capacity(proj_id_by_idx.len() + role_to_proj.len());
    for (&pidx, pid) in &proj_id_by_idx {
        edge_sources.push((pidx, pid.clone()));
    }
    for (&ridx, &pidx) in &role_to_proj {
        if let Some(pid) = proj_id_by_idx.get(&pidx) {
            edge_sources.push((ridx, pid.clone()));
        }
    }

    for (src_idx, src_pid) in &edge_sources {
        for e in graph.out_edges(*src_idx) {
            if !graph.is_alive(e.to) {
                continue;
            }
            let tk = graph.node(e.to).kind();
            if matches!(
                e.kind,
                RelationshipKind::ServiceCall | RelationshipKind::DependsOn
            ) && let Some(dst_pid) = resolve_proj_id(e.to)
                && dst_pid != src_pid.as_str()
            {
                seen_proj_edges.insert((src_pid.clone(), dst_pid.to_owned(), e.kind));
            } else if tk == NodeKind::Database && e.kind == RelationshipKind::UsesDb {
                let target_id = graph.node(e.to).id.clone();
                seen_infra_links.insert((src_pid.clone(), target_id, tk, RelationshipKind::UsesDb));
            } else if tk == NodeKind::Topic
                && matches!(
                    e.kind,
                    RelationshipKind::PublishesTo
                        | RelationshipKind::Publishes
                        | RelationshipKind::Produces
                        | RelationshipKind::SubscribesTo
                        | RelationshipKind::Subscribes
                        | RelationshipKind::Consumes
                )
            {
                let norm_rel = if matches!(
                    e.kind,
                    RelationshipKind::PublishesTo
                        | RelationshipKind::Publishes
                        | RelationshipKind::Produces
                ) {
                    RelationshipKind::PublishesTo
                } else {
                    RelationshipKind::SubscribesTo
                };
                let target_id = graph.node(e.to).id.clone();
                seen_infra_links.insert((src_pid.clone(), target_id, tk, norm_rel));
            } else if tk == NodeKind::ExternalService
                && matches!(
                    e.kind,
                    RelationshipKind::IntegratesWith
                        | RelationshipKind::UsesApi
                        | RelationshipKind::ServiceCall
                        | RelationshipKind::DependsOn
                )
            {
                let target_id = graph.node(e.to).id.clone();
                seen_infra_links.insert((
                    src_pid.clone(),
                    target_id,
                    tk,
                    RelationshipKind::IntegratesWith,
                ));
            } else if tk == NodeKind::Table
                && matches!(
                    e.kind,
                    RelationshipKind::ReadsFrom
                        | RelationshipKind::WritesTo
                        | RelationshipKind::AccessesTable
                        | RelationshipKind::Owns
                )
            {
                let tkey = graph.node(e.to).id.to_ascii_lowercase();
                if seen_tables.insert((src_pid.clone(), tkey.clone())) {
                    input.shared_tables.push((src_pid.clone(), tkey));
                }
            }
        }
    }

    input.project_edges = seen_proj_edges
        .into_iter()
        .map(|(from_proj_id, to_proj_id, kind)| ClusterProjectEdge {
            from_proj_id,
            to_proj_id,
            kind,
        })
        .collect();
    input.infra_links = seen_infra_links
        .into_iter()
        .map(|(proj_id, infra_id, infra_kind, rel)| ClusterInfraLink {
            proj_id,
            infra_id,
            infra_kind,
            rel,
        })
        .collect();
    input.projects.sort_by(|a, b| a.id.cmp(&b.id));
    input
}

fn extract_input_from_store(
    store: &GraphStore,
    workspace_root: &Path,
    parsers: &ParserRegistry,
) -> ClusterGraphInput {
    let mut input = ClusterGraphInput {
        workspace_root: workspace_root.to_path_buf(),
        ..Default::default()
    };
    let empty = BTreeMap::new();

    if let Ok(res) = store.execute_sql(
        &format!("SELECT id FROM nodes WHERE kind = {} LIMIT 1", NodeKind::Workspace.id()),
        &empty,
    ) {
        input.workspace_id = res
            .rows
            .first()
            .and_then(|r| r.first())
            .and_then(Value::as_str)
            .map(str::to_owned);
    }

    // Load project -> role mappings (`Role -[:BELONGS_TO|IMPLEMENTED_BY]-> Project`).
    let role_kinds = node_kinds_in_sql(&[
        NodeKind::Service,
        NodeKind::App,
        NodeKind::Worker,
        NodeKind::CliTool,
        NodeKind::Library,
        NodeKind::SharedLibrary,
        NodeKind::TestSuite,
    ]);
    let role_rels = rel_kinds_in_sql(&[RelationshipKind::BelongsTo, RelationshipKind::ImplementedBy]);
    let mut role_nid_to_proj_nid: FxHashMap<i64, i64> = FxHashMap::default();
    let mut proj_nid_to_role: FxHashMap<i64, NodeKind> = FxHashMap::default();
    if let Ok(res) = store.execute_sql(
        &format!(
            "SELECT r.nid, r.kind, e.to_id FROM edges e \
             JOIN nodes r ON r.nid = e.from_id \
             JOIN nodes p ON p.nid = e.to_id \
             WHERE r.kind IN ({role_kinds}) AND p.kind = {} AND e.kind IN ({role_rels})",
            NodeKind::Project.id()
        ),
        &empty,
    ) {
        for row in &res.rows {
            let (Some(rnid), Some(rkid), Some(pnid)) = (
                row.first().and_then(Value::as_i64),
                row.get(1).and_then(Value::as_i64),
                row.get(2).and_then(Value::as_i64),
            ) else {
                continue;
            };
            role_nid_to_proj_nid.insert(rnid, pnid);
            if let Some(rk) = NodeKind::from_id(rkid as i32) {
                proj_nid_to_role.entry(pnid).or_insert(rk);
            }
        }
    }

    // Load `Project -[:CONTAINS]-> Project` nesting and `EntryPoint` ownership.
    let mut parent_proj_nid: FxHashMap<i64, String> = FxHashMap::default();
    let mut proj_has_ep: FxHashSet<i64> = FxHashSet::default();
    if let Ok(res) = store.execute_sql(
        &format!(
            "SELECT p.id, e.to_id FROM edges e \
             JOIN nodes p ON p.nid = e.from_id \
             JOIN nodes c ON c.nid = e.to_id \
             WHERE p.kind = {pk} AND c.kind = {pk} AND e.kind = {ck}",
            pk = NodeKind::Project.id(),
            ck = RelationshipKind::Contains.id()
        ),
        &empty,
    ) {
        for row in &res.rows {
            if let (Some(pid), Some(cnid)) = (
                row.first().and_then(Value::as_str),
                row.get(1).and_then(Value::as_i64),
            ) {
                parent_proj_nid.insert(cnid, pid.to_owned());
            }
        }
    }
    if let Ok(res) = store.execute_sql(
        &format!(
            "SELECT DISTINCT e.from_id FROM edges e \
             JOIN nodes p ON p.nid = e.from_id \
             JOIN nodes t ON t.nid = e.to_id \
             WHERE p.kind = {} AND (e.kind = {} OR (e.kind = {} AND t.kind = {}))",
            NodeKind::Project.id(),
            RelationshipKind::HasEntrypoint.id(),
            RelationshipKind::Contains.id(),
            NodeKind::EntryPoint.id()
        ),
        &empty,
    ) {
        for row in &res.rows {
            if let Some(pnid) = row.first().and_then(Value::as_i64) {
                proj_has_ep.insert(pnid);
            }
        }
    }

    let mut proj_id_by_nid: FxHashMap<i64, String> = FxHashMap::default();
    if let Ok(res) = store.execute_sql(
        &format!(
            "SELECT nid, id, coalesce(name, ''), coalesce(path, ''), coalesce(file_path, ''), \
             coalesce(json_extract(properties, '$.language'), ''), \
             coalesce(json_extract(properties, '$.role'), ''), \
             coalesce(json_extract(properties, '$.primary_role'), ''), \
             coalesce(json_extract(properties, '$.is_test'), 0), \
             coalesce(json_extract(properties, '$.is_aggregator'), 0) \
             FROM nodes WHERE kind = {}",
            NodeKind::Project.id()
        ),
        &empty,
    ) {
        for row in &res.rows {
            let Some(nid) = row.first().and_then(Value::as_i64) else {
                continue;
            };
            let id = row.get(1).and_then(Value::as_str).unwrap_or("").to_owned();
            if id.is_empty() {
                continue;
            }
            let name = row.get(2).and_then(Value::as_str).unwrap_or("").to_owned();
            let raw_path = row.get(3).and_then(Value::as_str).unwrap_or("");
            let raw_fp = row.get(4).and_then(Value::as_str).unwrap_or("");
            let lang = row.get(5).and_then(Value::as_str).unwrap_or("").to_owned();
            let role_s = row.get(6).and_then(Value::as_str).unwrap_or("");
            let primary_role_s = row.get(7).and_then(Value::as_str).unwrap_or("");
            let is_test_flag = sql_truthy(row.get(8));
            let is_agg = sql_truthy(row.get(9));
            let role = proj_nid_to_role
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
            let file_path = if !raw_fp.is_empty() {
                Some(raw_fp.to_owned())
            } else if !raw_path.is_empty() {
                Some(raw_path.to_owned())
            } else {
                None
            };
            proj_id_by_nid.insert(nid, id.clone());
            input.projects.push(ClusterProjectInput {
                id,
                name,
                language: lang.clone(),
                role,
                is_library,
                is_test,
                is_aggregator: is_agg,
                is_callable_lang: is_code_language(&lang, parsers),
                has_entrypoint: proj_has_ep.contains(&nid) || is_entrypoint_role(role),
                file_path,
                parent_project_id: parent_proj_nid.get(&nid).cloned(),
            });
        }
    }

    let edge_rels = rel_kinds_in_sql(&[
        RelationshipKind::ServiceCall,
        RelationshipKind::DependsOn,
        RelationshipKind::UsesDb,
        RelationshipKind::PublishesTo,
        RelationshipKind::Publishes,
        RelationshipKind::Produces,
        RelationshipKind::SubscribesTo,
        RelationshipKind::Subscribes,
        RelationshipKind::Consumes,
        RelationshipKind::IntegratesWith,
        RelationshipKind::UsesApi,
        RelationshipKind::ReadsFrom,
        RelationshipKind::WritesTo,
        RelationshipKind::AccessesTable,
        RelationshipKind::Owns,
    ]);
    let mut seen_proj_edges: FxHashSet<(String, String, RelationshipKind)> = FxHashSet::default();
    let mut seen_infra_links: FxHashSet<(String, String, NodeKind, RelationshipKind)> =
        FxHashSet::default();
    let mut seen_tables: FxHashSet<(String, String)> = FxHashSet::default();

    let source_kinds = node_kinds_in_sql(&[
        NodeKind::Project,
        NodeKind::Service,
        NodeKind::App,
        NodeKind::Worker,
        NodeKind::CliTool,
        NodeKind::Library,
        NodeKind::SharedLibrary,
        NodeKind::TestSuite,
    ]);
    if let Ok(res) = store.execute_sql(
        &format!(
            "SELECT e.from_id, e.to_id, e.kind, t.id, t.kind \
             FROM edges e \
             JOIN nodes s ON s.nid = e.from_id \
             JOIN nodes t ON t.nid = e.to_id \
             WHERE s.kind IN ({source_kinds}) AND e.kind IN ({edge_rels})"
        ),
        &empty,
    ) {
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
            let Some(src_pid) = proj_id_by_nid.get(&fnid).or_else(|| {
                role_nid_to_proj_nid
                    .get(&fnid)
                    .and_then(|p| proj_id_by_nid.get(p))
            }) else {
                continue;
            };
            let (Some(rk), Some(tk)) = (
                RelationshipKind::from_id(rkid as i32),
                NodeKind::from_id(tkid as i32),
            ) else {
                continue;
            };

            if matches!(rk, RelationshipKind::ServiceCall | RelationshipKind::DependsOn) {
                let dst_pid = proj_id_by_nid.get(&tnid).or_else(|| {
                    role_nid_to_proj_nid
                        .get(&tnid)
                        .and_then(|p| proj_id_by_nid.get(p))
                });
                if let Some(dp) = dst_pid
                    && dp != src_pid
                {
                    seen_proj_edges.insert((src_pid.clone(), dp.clone(), rk));
                }
            } else if tk == NodeKind::Database && rk == RelationshipKind::UsesDb {
                seen_infra_links.insert((src_pid.clone(), tid.to_owned(), tk, RelationshipKind::UsesDb));
            } else if tk == NodeKind::Topic
                && matches!(
                    rk,
                    RelationshipKind::PublishesTo
                        | RelationshipKind::Publishes
                        | RelationshipKind::Produces
                        | RelationshipKind::SubscribesTo
                        | RelationshipKind::Subscribes
                        | RelationshipKind::Consumes
                )
            {
                let norm_rel = if matches!(
                    rk,
                    RelationshipKind::PublishesTo
                        | RelationshipKind::Publishes
                        | RelationshipKind::Produces
                ) {
                    RelationshipKind::PublishesTo
                } else {
                    RelationshipKind::SubscribesTo
                };
                seen_infra_links.insert((src_pid.clone(), tid.to_owned(), tk, norm_rel));
            } else if tk == NodeKind::ExternalService
                && matches!(
                    rk,
                    RelationshipKind::IntegratesWith
                        | RelationshipKind::UsesApi
                        | RelationshipKind::ServiceCall
                        | RelationshipKind::DependsOn
                )
            {
                seen_infra_links.insert((
                    src_pid.clone(),
                    tid.to_owned(),
                    tk,
                    RelationshipKind::IntegratesWith,
                ));
            } else if tk == NodeKind::Table
                && matches!(
                    rk,
                    RelationshipKind::ReadsFrom
                        | RelationshipKind::WritesTo
                        | RelationshipKind::AccessesTable
                        | RelationshipKind::Owns
                )
            {
                let tkey = tid.to_ascii_lowercase();
                if seen_tables.insert((src_pid.clone(), tkey.clone())) {
                    input.shared_tables.push((src_pid.clone(), tkey));
                }
            }
        }
    }

    input.project_edges = seen_proj_edges
        .into_iter()
        .map(|(from_proj_id, to_proj_id, kind)| ClusterProjectEdge {
            from_proj_id,
            to_proj_id,
            kind,
        })
        .collect();
    input.infra_links = seen_infra_links
        .into_iter()
        .map(|(proj_id, infra_id, infra_kind, rel)| ClusterInfraLink {
            proj_id,
            infra_id,
            infra_kind,
            rel,
        })
        .collect();
    input.projects.sort_by(|a, b| a.id.cmp(&b.id));
    input
}

fn sql_truthy(val: Option<&Value>) -> bool {
    match val {
        Some(Value::Bool(b)) => *b,
        Some(Value::Number(n)) => n.as_i64().unwrap_or(0) != 0,
        Some(Value::String(s)) => s.eq_ignore_ascii_case("true") || s == "1",
        _ => false,
    }
}

fn compute_l5_clusters(input: &ClusterGraphInput) -> ClusterMaterialization {
    let eligible: Vec<&ClusterProjectInput> = input
        .projects
        .iter()
        .filter(|p| !p.is_test && !p.is_aggregator && p.is_callable_lang)
        .collect();
    if eligible.is_empty() {
        return ClusterMaterialization::default();
    }

    let (units, proj_to_unit) = build_units(&eligible);
    if units.is_empty() {
        return ClusterMaterialization::default();
    }

    let unit_edges = build_weighted_unit_edges(input, &proj_to_unit, units.len());
    let (manual_assign, manual_display) =
        load_manual_cluster_overrides(&input.workspace_root, &units);

    if units.len() < 2 && manual_assign.is_empty() {
        return ClusterMaterialization::default();
    }

    let mut inbound_by_unit: Vec<FxHashSet<usize>> = vec![FxHashSet::default(); units.len()];
    let mut adj_undirected: Vec<FxHashSet<usize>> = vec![FxHashSet::default(); units.len()];
    for e in &unit_edges {
        inbound_by_unit[e.to].insert(e.from);
        adj_undirected[e.from].insert(e.to);
        adj_undirected[e.to].insert(e.from);
    }

    // 1. Separate high-fan-in library hubs and manual overrides.
    let mut assigned: FxHashSet<usize> = FxHashSet::default();
    let mut manual_groups: BTreeMap<String, Vec<usize>> = BTreeMap::new();
    for (&uidx, cname) in &manual_assign {
        assigned.insert(uidx);
        manual_groups.entry(cname.clone()).or_default().push(uidx);
    }

    let mut shared_lib_members: Vec<usize> = Vec::new();
    if units.len() >= 5 {
        let min_in = ((HUB_THRESHOLD * (units.len() as f64)).ceil() as usize).max(3);
        for (uidx, u) in units.iter().enumerate() {
            if assigned.contains(&uidx) {
                continue;
            }
            let in_deg = inbound_by_unit[uidx].len();
            if u.is_library_only && in_deg >= min_in {
                assigned.insert(uidx);
                shared_lib_members.push(uidx);
            }
        }
    }

    // 2. Collapse structural-twin leaf pools (identical neighbor signatures, Jaccard >= 0.65).
    let mut fan_out_pools: Vec<(String, Vec<usize>)> = Vec::new();
    let twin_candidates: Vec<usize> = (0..units.len())
        .filter(|&i| {
            !assigned.contains(&i)
                && !units[i].is_entrypoint
                && !units[i].is_library_only
                && !adj_undirected[i].is_empty()
                && adj_undirected[i].len() <= STRUCTURAL_TWIN_MAX_DEGREE
        })
        .collect();
    let idf = build_workspace_idf(&units);
    let mut twin_used: FxHashSet<usize> = FxHashSet::default();
    for &seed in &twin_candidates {
        if twin_used.contains(&seed) {
            continue;
        }
        let mut group = vec![seed];
        for &other in &twin_candidates {
            if other == seed || twin_used.contains(&other) {
                continue;
            }
            if jaccard_similarity(&adj_undirected[seed], &adj_undirected[other])
                >= STRUCTURAL_TWIN_JACCARD_MIN
            {
                group.push(other);
            }
        }
        if group.len() >= STRUCTURAL_TWIN_MIN_GROUP {
            for &m in &group {
                twin_used.insert(m);
                assigned.insert(m);
            }
            let label = synthesize_cluster_label(&group, &units, &idf);
            fan_out_pools.push((label, group));
        }
    }

    // 3. Leiden community detection on remaining connected components.
    let auto_indices: Vec<usize> = (0..units.len())
        .filter(|i| !assigned.contains(i))
        .collect();
    let mut glob_to_auto: FxHashMap<usize, usize> = FxHashMap::default();
    for (local_i, &gi) in auto_indices.iter().enumerate() {
        glob_to_auto.insert(gi, local_i);
    }
    let mut auto_edges: Vec<(usize, usize, f64)> = Vec::new();
    for e in &unit_edges {
        if let (Some(&lu), Some(&lv)) = (glob_to_auto.get(&e.from), glob_to_auto.get(&e.to)) {
            auto_edges.push((lu, lv, e.weight));
        }
    }

    let wccs = leiden::find_weakly_connected_components(auto_indices.len(), &auto_edges);
    let mut leiden_groups: Vec<Vec<usize>> = Vec::new();
    let mut standalones: Vec<usize> = Vec::new();

    for comp in wccs {
        if comp.len() == 1 {
            standalones.push(auto_indices[comp[0]]);
            continue;
        }
        let mut comp_local: FxHashMap<usize, usize> = FxHashMap::default();
        for (ci, &au) in comp.iter().enumerate() {
            comp_local.insert(au, ci);
        }
        let comp_edges: Vec<(usize, usize, f64)> = auto_edges
            .iter()
            .filter_map(|&(u, v, w)| Some((*comp_local.get(&u)?, *comp_local.get(&v)?, w)))
            .collect();
        let comms = leiden::detect_leiden_communities(comp.len(), &comp_edges, LEIDEN_RESOLUTION);
        let mut by_cid: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
        for (ci, &cid) in comms.iter().enumerate() {
            by_cid.entry(cid).or_default().push(auto_indices[comp[ci]]);
        }
        for grp in by_cid.into_values() {
            if grp.len() == 1 {
                standalones.push(grp[0]);
            } else {
                leiden_groups.push(grp);
            }
        }
    }

    // 4. Separate depended-on standalone libraries into SharedLibraries; group stem-based fan-out pools.
    let mut kept_standalones: Vec<usize> = Vec::new();
    for uidx in standalones {
        if units[uidx].is_library_only && !inbound_by_unit[uidx].is_empty() {
            shared_lib_members.push(uidx);
        } else {
            kept_standalones.push(uidx);
        }
    }

    let mut stem_buckets: BTreeMap<String, Vec<usize>> = BTreeMap::new();
    let mut ungrouped_standalones: Vec<usize> = Vec::new();
    for uidx in kept_standalones {
        if units[uidx].is_entrypoint {
            ungrouped_standalones.push(uidx);
            continue;
        }
        let stem = extract_unit_stem(&units[uidx].name);
        if !stem.is_empty() {
            stem_buckets.entry(stem).or_default().push(uidx);
        } else {
            ungrouped_standalones.push(uidx);
        }
    }
    for (stem, members) in stem_buckets {
        if members.len() >= MIN_FAN_OUT_TWIN_COUNT {
            fan_out_pools.push((stem, members));
        } else {
            ungrouped_standalones.extend(members);
        }
    }

    // 5. Pool excess non-entrypoint standalones when > 8 remain.
    let non_ep_standalones: Vec<usize> = ungrouped_standalones
        .iter()
        .copied()
        .filter(|&i| !units[i].is_entrypoint && !units[i].is_library_only)
        .collect();
    let mut standalone_pool: Vec<usize> = Vec::new();
    if non_ep_standalones.len() > MAX_STANDALONE_BEFORE_POOL {
        standalone_pool = non_ep_standalones;
    }

    // 6. Assemble deterministic cluster definitions.
    struct BuiltCluster {
        cluster_id: String,
        display_name: String,
        cluster_kind: &'static str,
        members: Vec<usize>,
    }

    let mut used_ids: FxHashSet<String> = FxHashSet::default();
    used_ids.insert(SHARED_LIBS_CLUSTER_ID.to_owned());
    used_ids.insert(STANDALONE_POOL_CLUSTER_ID.to_owned());

    let mut built: Vec<BuiltCluster> = Vec::new();

    for (cname, mut members) in manual_groups {
        members.sort_by(|&a, &b| units[a].name.cmp(&units[b].name));
        let cid = ensure_unique_slug(&cname, &mut used_ids);
        let disp = manual_display
            .get(&cname.to_ascii_lowercase())
            .cloned()
            .unwrap_or_else(|| format_cluster_display_name(&cid));
        built.push(BuiltCluster {
            cluster_id: cid,
            display_name: disp,
            cluster_kind: CLUSTER_KIND_MANUAL,
            members,
        });
    }

    leiden_groups.sort_by(|a, b| {
        b.len()
            .cmp(&a.len())
            .then_with(|| units[a[0]].name.cmp(&units[b[0]].name))
    });
    for mut members in leiden_groups {
        members.sort_by(|&a, &b| units[a].name.cmp(&units[b].name));
        let label = synthesize_cluster_label(&members, &units, &idf);
        let cid = ensure_unique_slug(&label, &mut used_ids);
        let disp = format_cluster_display_name(&cid);
        built.push(BuiltCluster {
            cluster_id: cid,
            display_name: disp,
            cluster_kind: CLUSTER_KIND_SERVICE,
            members,
        });
    }

    fan_out_pools.sort_by(|a, b| b.1.len().cmp(&a.1.len()).then_with(|| a.0.cmp(&b.0)));
    for (stem, mut members) in fan_out_pools {
        members.sort_by(|&a, &b| units[a].name.cmp(&units[b].name));
        let cid = ensure_unique_slug(&stem, &mut used_ids);
        let disp = format_cluster_display_name(&cid);
        built.push(BuiltCluster {
            cluster_id: cid,
            display_name: disp,
            cluster_kind: CLUSTER_KIND_FAN_OUT,
            members,
        });
    }

    if !standalone_pool.is_empty() {
        standalone_pool.sort_by(|&a, &b| units[a].name.cmp(&units[b].name));
        built.push(BuiltCluster {
            cluster_id: STANDALONE_POOL_CLUSTER_ID.to_owned(),
            display_name: STANDALONE_POOL_DISPLAY_NAME.to_owned(),
            cluster_kind: CLUSTER_KIND_FAN_OUT,
            members: standalone_pool,
        });
    }

    if !shared_lib_members.is_empty() {
        shared_lib_members.sort_by(|&a, &b| units[a].name.cmp(&units[b].name));
        built.push(BuiltCluster {
            cluster_id: SHARED_LIBS_CLUSTER_ID.to_owned(),
            display_name: SHARED_LIBS_DISPLAY_NAME.to_owned(),
            cluster_kind: CLUSTER_KIND_SHARED_LIBS,
            members: shared_lib_members,
        });
    }

    if built.is_empty() {
        return ClusterMaterialization::default();
    }

    // 7. Map every project ID -> owning top-level cluster node ID & leaf cluster node ID.
    let mut proj_to_top_cluster: FxHashMap<String, String> = FxHashMap::default();
    let mut proj_to_leaf_cluster: FxHashMap<String, String> = FxHashMap::default();

    for c in &built {
        let top_node_id = format!("cluster:{}", c.cluster_id);
        for &uidx in &c.members {
            for pid in &units[uidx].member_project_ids {
                proj_to_top_cluster.insert(pid.clone(), top_node_id.clone());
            }
        }
    }

    // Precompute infra owner sets so we know private vs shared infra per top-level cluster.
    let mut infra_top_owners: FxHashMap<String, FxHashSet<String>> = FxHashMap::default();
    let mut infra_kind_by_id: FxHashMap<String, NodeKind> = FxHashMap::default();
    for link in &input.infra_links {
        infra_kind_by_id.insert(link.infra_id.clone(), link.infra_kind);
        let owner_key = proj_to_top_cluster
            .get(&link.proj_id)
            .cloned()
            .unwrap_or_else(|| link.proj_id.clone());
        infra_top_owners
            .entry(link.infra_id.clone())
            .or_default()
            .insert(owner_key);
    }

    let mut private_counts: FxHashMap<String, (u32, u32, u32)> = FxHashMap::default();
    for (infra_id, owners) in &infra_top_owners {
        if owners.len() == 1
            && let Some(only_owner) = owners.iter().next()
            && only_owner.starts_with("cluster:")
            && let Some(&ik) = infra_kind_by_id.get(infra_id)
        {
            let entry = private_counts.entry(only_owner.clone()).or_insert((0, 0, 0));
            match ik {
                NodeKind::Database => entry.0 += 1,
                NodeKind::Topic => entry.1 += 1,
                NodeKind::ExternalService => entry.2 += 1,
                _ => {}
            }
        }
    }

    // 8. Materialize `:Cluster` nodes + `CONTAINS` tree (`LogicalStructure -> TopCluster -> [SubCluster ->] Project`).
    let mut mat = ClusterMaterialization::default();

    for c in &built {
        let top_node_id = format!("cluster:{}", c.cluster_id);
        let sub_groups = if c.members.len() > SUB_CLUSTER_THRESHOLD {
            build_sub_clusters(&c.cluster_id, &c.members, &units)
        } else {
            Vec::new()
        };

        let project_count: u32 = c
            .members
            .iter()
            .map(|&u| units[u].member_project_ids.len() as u32)
            .sum();
        let languages = collect_cluster_languages(&c.members, &units);
        let is_shared = c.cluster_kind == CLUSTER_KIND_SHARED_LIBS;
        let is_fan_out = c.cluster_kind == CLUSTER_KIND_FAN_OUT;
        let ep_count = c.members.iter().filter(|&&u| units[u].is_entrypoint).count();
        let all_ingress = !c.members.is_empty() && ep_count == c.members.len();
        let has_ingress = ep_count > 0;
        let (tier, tier_reason) = compute_cluster_tier(
            c.cluster_kind,
            is_shared,
            is_fan_out,
            all_ingress,
            has_ingress,
            ep_count,
            c.members.len(),
            project_count,
        );
        let (priv_db, priv_top, priv_ext) =
            private_counts.get(&top_node_id).copied().unwrap_or((0, 0, 0));
        let preview_json = serialize_members_preview(&c.members, &units);
        let file_path = c.members.first().and_then(|&u| units[u].file_path.clone());

        mat.clusters.push(MaterializedClusterNode {
            node_id: top_node_id.clone(),
            file_path,
            props: ClusterProps {
                cluster_id: c.cluster_id.clone(),
                display_name: Some(c.display_name.clone()),
                cluster_kind: c.cluster_kind.to_owned(),
                is_sub_cluster: false,
                parent_cluster_id: None,
                unit_count: c.members.len() as u32,
                project_count,
                sub_cluster_count: sub_groups.len() as u32,
                private_db_count: priv_db,
                private_topic_count: priv_top,
                private_ext_count: priv_ext,
                languages: languages.clone(),
                tier,
                tier_reason: Some(tier_reason),
                zone: Some(if all_ingress { "ingress" } else { "service" }.to_owned()),
                is_library: is_shared,
                members_preview_json: Some(preview_json),
            },
        });

        mat.edges.push(MaterializedClusterEdge {
            from_id: LOGICAL_STRUCTURE_ID.to_owned(),
            to_id: top_node_id.clone(),
            kind: RelationshipKind::Contains,
            data: EdgeData::None,
        });

        if sub_groups.is_empty() {
            for &uidx in &c.members {
                for pid in &units[uidx].member_project_ids {
                    proj_to_leaf_cluster.insert(pid.clone(), top_node_id.clone());
                    mat.edges.push(MaterializedClusterEdge {
                        from_id: top_node_id.clone(),
                        to_id: pid.clone(),
                        kind: RelationshipKind::Contains,
                        data: EdgeData::None,
                    });
                }
            }
        } else {
            for sub in sub_groups {
                let sub_node_id = format!("subcluster:{}", sub.sub_id);
                let sub_proj_count: u32 = sub
                    .members
                    .iter()
                    .map(|&u| units[u].member_project_ids.len() as u32)
                    .sum();
                let sub_langs = collect_cluster_languages(&sub.members, &units);
                let sub_preview = serialize_members_preview(&sub.members, &units);
                let sub_fp = sub.members.first().and_then(|&u| units[u].file_path.clone());

                mat.clusters.push(MaterializedClusterNode {
                    node_id: sub_node_id.clone(),
                    file_path: sub_fp,
                    props: ClusterProps {
                        cluster_id: sub.sub_id.clone(),
                        display_name: Some(sub.display_name.clone()),
                        cluster_kind: CLUSTER_KIND_SUB.to_owned(),
                        is_sub_cluster: true,
                        parent_cluster_id: Some(c.cluster_id.clone()),
                        unit_count: sub.members.len() as u32,
                        project_count: sub_proj_count,
                        sub_cluster_count: 0,
                        private_db_count: 0,
                        private_topic_count: 0,
                        private_ext_count: 0,
                        languages: sub_langs,
                        tier: None,
                        tier_reason: Some(format!(
                            "Sub-cluster of {} ({} units)",
                            c.display_name,
                            sub.members.len()
                        )),
                        zone: Some("service".to_owned()),
                        is_library: is_shared,
                        members_preview_json: Some(sub_preview),
                    },
                });

                mat.edges.push(MaterializedClusterEdge {
                    from_id: top_node_id.clone(),
                    to_id: sub_node_id.clone(),
                    kind: RelationshipKind::Contains,
                    data: EdgeData::None,
                });

                for &uidx in &sub.members {
                    for pid in &units[uidx].member_project_ids {
                        proj_to_leaf_cluster.insert(pid.clone(), sub_node_id.clone());
                        mat.edges.push(MaterializedClusterEdge {
                            from_id: sub_node_id.clone(),
                            to_id: pid.clone(),
                            kind: RelationshipKind::Contains,
                            data: EdgeData::None,
                        });
                    }
                }
            }
        }
    }

    // 9. Materialize strictly top-down / same-layer rolled-up boundary edges:
    //    - `Cluster (L5) -> Cluster (L5)`
    //    - `Cluster (L5) -> StandaloneProject (L2)`
    //    - `Cluster (L5) -> Database | Topic | ExternalService (L4)`
    //    NEVER emit any `Project (L2) -> Cluster (L5)` edge!
    let mut rolled_edges: BTreeMap<(String, String, RelationshipKind), RolledUpEvidenceProps> =
        BTreeMap::new();

    for e in &input.project_edges {
        let Some(src_top) = proj_to_top_cluster.get(&e.from_proj_id) else {
            continue;
        };
        let dst_top = proj_to_top_cluster
            .get(&e.to_proj_id)
            .unwrap_or(&e.to_proj_id);
        if src_top != dst_top {
            let ident =
                RolledUpEvidenceProps::format_edge_identity(&e.from_proj_id, e.kind, &e.to_proj_id);
            let acc = rolled_edges
                .entry((src_top.clone(), dst_top.clone(), e.kind))
                .or_default();
            acc.record(ident, CLUSTER_EVIDENCE_CAP);
        }

        // Also emit sub-cluster-level boundary edges when source lives in a sub-cluster.
        if let Some(src_leaf) = proj_to_leaf_cluster.get(&e.from_proj_id)
            && src_leaf != src_top
        {
            let dst_leaf = proj_to_leaf_cluster
                .get(&e.to_proj_id)
                .unwrap_or(&e.to_proj_id);
            if src_leaf != dst_leaf {
                let ident = RolledUpEvidenceProps::format_edge_identity(
                    &e.from_proj_id,
                    e.kind,
                    &e.to_proj_id,
                );
                let acc = rolled_edges
                    .entry((src_leaf.clone(), dst_leaf.clone(), e.kind))
                    .or_default();
                acc.record(ident, CLUSTER_EVIDENCE_CAP);
            }
        }
    }

    for link in &input.infra_links {
        if let Some(src_top) = proj_to_top_cluster.get(&link.proj_id) {
            let ident = RolledUpEvidenceProps::format_edge_identity(
                &link.proj_id,
                link.rel,
                &link.infra_id,
            );
            let acc = rolled_edges
                .entry((src_top.clone(), link.infra_id.clone(), link.rel))
                .or_default();
            acc.record(ident, CLUSTER_EVIDENCE_CAP);
        }
        if let Some(src_leaf) = proj_to_leaf_cluster.get(&link.proj_id)
            && proj_to_top_cluster.get(&link.proj_id) != Some(src_leaf)
        {
            let ident = RolledUpEvidenceProps::format_edge_identity(
                &link.proj_id,
                link.rel,
                &link.infra_id,
            );
            let acc = rolled_edges
                .entry((src_leaf.clone(), link.infra_id.clone(), link.rel))
                .or_default();
            acc.record(ident, CLUSTER_EVIDENCE_CAP);
        }
    }

    for ((from_id, to_id, kind), props) in rolled_edges {
        mat.edges.push(MaterializedClusterEdge {
            from_id,
            to_id,
            kind,
            data: EdgeData::RolledUp(props),
        });
    }

    mat
}

fn build_units(
    projects: &[&ClusterProjectInput],
) -> (Vec<ClusterUnit>, FxHashMap<String, usize>) {
    let mut by_id: FxHashMap<&str, &ClusterProjectInput> = FxHashMap::default();
    for &p in projects {
        by_id.insert(p.id.as_str(), p);
    }

    // Group clean-architecture sibling slices (e.g. `Orders.Api` + `Orders.Domain`) when >= 16 projects,
    // otherwise keep each project as its own unit (preserving exact 1-to-1 project membership).
    let mut groups: BTreeMap<String, Vec<&ClusterProjectInput>> = BTreeMap::new();
    let allow_slice_grouping = projects.len() >= 16;

    for &p in projects {
        let mut group_key = p.id.clone();
        if let Some(ref parent_id) = p.parent_project_id
            && by_id.contains_key(parent_id.as_str())
        {
            group_key = parent_id.clone();
        } else if allow_slice_grouping
            && let Some(stem) = try_extract_slice_stem(&p.name)
        {
            group_key = format!("slice:{stem}");
        }
        groups.entry(group_key).or_default().push(p);
    }

    let mut units: Vec<ClusterUnit> = Vec::with_capacity(groups.len());
    let mut proj_to_unit: FxHashMap<String, usize> = FxHashMap::default();

    for (gkey, mut members) in groups {
        members.sort_by(|a, b| a.name.cmp(&b.name));
        let unit_idx = units.len();
        let mut lang_counts: BTreeMap<String, usize> = BTreeMap::new();
        let mut member_ids = Vec::with_capacity(members.len());
        let mut member_names = Vec::with_capacity(members.len());
        let mut all_libs = true;
        let mut any_ep = false;
        let mut best_role = NodeKind::Library;

        for p in &members {
            proj_to_unit.insert(p.id.clone(), unit_idx);
            member_ids.push(p.id.clone());
            member_names.push(p.name.clone());
            if !p.language.is_empty() {
                *lang_counts.entry(p.language.clone()).or_insert(0) += 1;
            }
            if !p.is_library {
                all_libs = false;
            }
            if p.has_entrypoint {
                any_ep = true;
            }
            if role_priority(p.role) > role_priority(best_role) {
                best_role = p.role;
            }
        }

        let mut langs: Vec<(String, usize)> = lang_counts.into_iter().collect();
        langs.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        let languages: Vec<String> = langs.into_iter().map(|(l, _)| l).collect();

        let name = if members.len() == 1 {
            members[0].name.clone()
        } else if let Some(stem) = gkey.strip_prefix("slice:") {
            stem.to_owned()
        } else {
            members[0].name.clone()
        };
        let file_path = members.first().and_then(|p| p.file_path.clone());

        units.push(ClusterUnit {
            id: gkey,
            name,
            languages,
            member_project_ids: member_ids,
            member_project_names: member_names,
            role: best_role,
            is_library_only: all_libs,
            is_entrypoint: any_ep && !all_libs,
            file_path,
        });
    }

    (units, proj_to_unit)
}

fn role_priority(kind: NodeKind) -> u8 {
    match kind {
        NodeKind::App | NodeKind::Ingress => 5,
        NodeKind::Service => 4,
        NodeKind::Worker => 3,
        NodeKind::CliTool => 2,
        NodeKind::Library | NodeKind::SharedLibrary => 1,
        _ => 0,
    }
}

fn build_weighted_unit_edges(
    input: &ClusterGraphInput,
    proj_to_unit: &FxHashMap<String, usize>,
    _unit_count: usize,
) -> Vec<WeightedUnitEdge> {
    let mut edge_acc: BTreeMap<(usize, usize), f64> = BTreeMap::new();

    for e in &input.project_edges {
        let (Some(&su), Some(&du)) = (
            proj_to_unit.get(&e.from_proj_id),
            proj_to_unit.get(&e.to_proj_id),
        ) else {
            continue;
        };
        if su == du {
            continue;
        }
        let w = if e.kind == RelationshipKind::ServiceCall {
            4.0
        } else {
            2.5
        };
        *edge_acc.entry((su, du)).or_insert(0.0) += w;
    }

    // Add shared-Topic pub/sub coupling between distinct units (when topic has <= 8 participants).
    let mut topic_pubs: FxHashMap<&str, BTreeSet<usize>> = FxHashMap::default();
    let mut topic_subs: FxHashMap<&str, BTreeSet<usize>> = FxHashMap::default();
    let mut db_users: FxHashMap<&str, BTreeSet<usize>> = FxHashMap::default();

    for link in &input.infra_links {
        let Some(&u) = proj_to_unit.get(&link.proj_id) else {
            continue;
        };
        match (link.infra_kind, link.rel) {
            (NodeKind::Topic, RelationshipKind::PublishesTo) => {
                topic_pubs.entry(link.infra_id.as_str()).or_default().insert(u);
            }
            (NodeKind::Topic, RelationshipKind::SubscribesTo) => {
                topic_subs.entry(link.infra_id.as_str()).or_default().insert(u);
            }
            (NodeKind::Database, RelationshipKind::UsesDb) => {
                db_users.entry(link.infra_id.as_str()).or_default().insert(u);
            }
            _ => {}
        }
    }

    for (topic_id, pubs) in &topic_pubs {
        if let Some(subs) = topic_subs.get(topic_id)
            && pubs.len() + subs.len() <= 8
        {
            for &pu in pubs {
                for &su in subs {
                    if pu != su {
                        *edge_acc.entry((pu, su)).or_insert(0.0) += 2.0;
                    }
                }
            }
        }
    }

    for users in db_users.values() {
        if users.len() >= 2 && users.len() <= 6 {
            let list: Vec<usize> = users.iter().copied().collect();
            for i in 0..list.len() {
                for j in (i + 1)..list.len() {
                    *edge_acc.entry((list[i], list[j])).or_insert(0.0) += 1.5;
                }
            }
        }
    }

    let mut table_users: FxHashMap<&str, BTreeSet<usize>> = FxHashMap::default();
    for (pid, tkey) in &input.shared_tables {
        if let Some(&u) = proj_to_unit.get(pid) {
            table_users.entry(tkey.as_str()).or_default().insert(u);
        }
    }
    for users in table_users.values() {
        if users.len() >= 2 && users.len() <= 6 {
            let list: Vec<usize> = users.iter().copied().collect();
            for i in 0..list.len() {
                for j in (i + 1)..list.len() {
                    *edge_acc.entry((list[i], list[j])).or_insert(0.0) += 2.0;
                }
            }
        }
    }

    edge_acc
        .into_iter()
        .map(|((from, to), weight)| WeightedUnitEdge { from, to, weight })
        .collect()
}

fn load_manual_cluster_overrides(
    workspace_root: &Path,
    units: &[ClusterUnit],
) -> (FxHashMap<usize, String>, FxHashMap<String, String>) {
    let mut assignments: FxHashMap<usize, String> = FxHashMap::default();
    let mut display_names: FxHashMap<String, String> = FxHashMap::default();
    let cfg_path = ce_storage::resolve_ce_data_dir(workspace_root).join("clusters.json");
    let Ok(text) = std::fs::read_to_string(cfg_path) else {
        return (assignments, display_names);
    };
    let Ok(parsed) = serde_json::from_str::<ManualClusterFile>(&text) else {
        return (assignments, display_names);
    };

    let mut by_member: FxHashMap<String, String> = FxHashMap::default();
    let (entries, overrides) = match parsed {
        ManualClusterFile::List(entries) => (entries, BTreeMap::new()),
        ManualClusterFile::Object(doc) => (doc.clusters, doc.overrides),
    };

    for entry in entries {
        let cname = entry.name.trim();
        if cname.is_empty() {
            continue;
        }
        if let Some(disp) = entry.display_name.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            display_names.insert(cname.to_ascii_lowercase(), disp.to_owned());
        }
        for member in entry.members {
            let m = member.trim();
            if !m.is_empty() {
                by_member.insert(m.to_ascii_lowercase(), cname.to_owned());
            }
        }
    }

    for (member, val) in overrides {
        let m = member.trim();
        let target = match val {
            ManualOverrideValue::Name(s) => s,
            ManualOverrideValue::Obj { cluster } => cluster,
        };
        let cname = target.trim();
        if !m.is_empty() && !cname.is_empty() {
            by_member.insert(m.to_ascii_lowercase(), cname.to_owned());
        }
    }

    if by_member.is_empty() {
        return (assignments, display_names);
    }

    for (uidx, u) in units.iter().enumerate() {
        if let Some(c) = by_member
            .get(&u.name.to_ascii_lowercase())
            .or_else(|| by_member.get(&u.id.to_ascii_lowercase()))
        {
            assignments.insert(uidx, c.clone());
            continue;
        }
        for mp in &u.member_project_names {
            if let Some(c) = by_member.get(&mp.to_ascii_lowercase()) {
                assignments.insert(uidx, c.clone());
                break;
            }
        }
    }

    (assignments, display_names)
}

struct BuiltSubCluster {
    sub_id: String,
    display_name: String,
    members: Vec<usize>,
}

fn build_sub_clusters(
    parent_id: &str,
    ordered_members: &[usize],
    units: &[ClusterUnit],
) -> Vec<BuiltSubCluster> {
    let mut out = Vec::new();
    let chunk_size = TARGET_SUB_CLUSTER_SIZE.max(1);
    for (idx, chunk) in ordered_members.chunks(chunk_size).enumerate() {
        let first = chunk
            .first()
            .map(|&u| units[u].name.as_str())
            .unwrap_or("");
        let last = chunk
            .last()
            .map(|&u| units[u].name.as_str())
            .unwrap_or("");
        let range_label = format_alpha_range(first, last, idx + 1);
        out.push(BuiltSubCluster {
            sub_id: format!("{parent_id}:sub-{}", idx + 1),
            display_name: range_label,
            members: chunk.to_vec(),
        });
    }
    out
}

fn format_alpha_range(first: &str, last: &str, ordinal: usize) -> String {
    let f = first
        .chars()
        .find(|c| c.is_ascii_alphanumeric())
        .map(|c| c.to_ascii_uppercase());
    let l = last
        .chars()
        .find(|c| c.is_ascii_alphanumeric())
        .map(|c| c.to_ascii_uppercase());
    match (f, l) {
        (Some(a), Some(b)) if a != b => format!("Part {ordinal} ({a}–{b})"),
        (Some(a), _) => format!("Part {ordinal} ({a})"),
        _ => format!("Part {ordinal}"),
    }
}

fn jaccard_similarity(a: &FxHashSet<usize>, b: &FxHashSet<usize>) -> f64 {
    if a.is_empty() && b.is_empty() {
        return 0.0;
    }
    let inter = a.iter().filter(|x| b.contains(x)).count();
    let union = a.len() + b.len() - inter;
    if union == 0 {
        0.0
    } else {
        (inter as f64) / (union as f64)
    }
}

fn tokenize_domain_name(name: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    let mut cur = String::new();
    let mut prev_lower = false;
    for ch in name.chars() {
        if !ch.is_ascii_alphanumeric() {
            if !cur.is_empty() {
                tokens.push(cur.to_ascii_lowercase());
                cur.clear();
            }
            prev_lower = false;
            continue;
        }
        if prev_lower && ch.is_ascii_uppercase() && !cur.is_empty() {
            tokens.push(cur.to_ascii_lowercase());
            cur.clear();
        }
        cur.push(ch);
        prev_lower = ch.is_ascii_lowercase();
    }
    if !cur.is_empty() {
        tokens.push(cur.to_ascii_lowercase());
    }
    tokens
}

fn is_stop_domain_token(tok: &str) -> bool {
    if tok.len() <= 1 || tok.chars().all(|c| c.is_ascii_digit()) {
        return true;
    }
    if tok.starts_with('v') && tok[1..].chars().all(|c| c.is_ascii_digit()) {
        return true;
    }
    ce_semantics::typed_bridge::is_generic_service_stem(tok)
        || ce_semantics::typed_bridge::is_generic_project_folder(tok)
        || ce_semantics::KnownUnparsedExtensions::is_known(&format!(".{tok}"))
}

fn build_workspace_idf(units: &[ClusterUnit]) -> FxHashMap<String, f64> {
    let n = units.len().max(1) as f64;
    let mut df: FxHashMap<String, usize> = FxHashMap::default();
    for u in units {
        let unique: FxHashSet<String> = tokenize_domain_name(&u.name).into_iter().collect();
        for tok in unique {
            *df.entry(tok).or_insert(0) += 1;
        }
    }
    df.into_iter()
        .map(|(tok, count)| {
            let idf = if count == units.len() && units.len() >= 3 {
                0.0
            } else {
                (1.0 + n / (count as f64)).ln()
            };
            (tok, idf)
        })
        .collect()
}

fn synthesize_cluster_label(
    members: &[usize],
    units: &[ClusterUnit],
    idf: &FxHashMap<String, f64>,
) -> String {
    let mut scores: BTreeMap<String, f64> = BTreeMap::new();
    for &u in members {
        let unique: FxHashSet<String> = tokenize_domain_name(&units[u].name).into_iter().collect();
        for tok in unique {
            if is_stop_domain_token(&tok) {
                continue;
            }
            let w = idf.get(&tok).copied().unwrap_or(1.0);
            if w > 0.0 {
                *scores.entry(tok).or_insert(0.0) += w;
            }
        }
    }
    let mut ranked: Vec<(String, f64)> = scores.into_iter().collect();
    ranked.sort_by(|a, b| {
        b.1.partial_cmp(&a.1)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| a.0.cmp(&b.0))
    });
    if let Some((top, _)) = ranked.first() {
        return top.clone();
    }
    members
        .first()
        .map(|&u| units[u].name.clone())
        .unwrap_or_else(|| "cluster".to_owned())
}

fn extract_unit_stem(unit_name: &str) -> String {
    let parts: Vec<&str> = unit_name
        .split(['-', '_', '.'])
        .filter(|s| !s.is_empty())
        .collect();
    if parts.len() < 3 {
        return String::new();
    }
    parts[..2].join("-").to_ascii_lowercase()
}

fn try_extract_slice_stem(project_name: &str) -> Option<String> {
    let sep = if project_name.contains('.') {
        '.'
    } else {
        return None;
    };
    let parts: Vec<&str> = project_name.split(sep).filter(|s| !s.is_empty()).collect();
    if parts.len() < 3 {
        return None;
    }
    let suffix = parts[parts.len() - 1].to_ascii_lowercase();
    let is_slice = ce_semantics::typed_bridge::is_generic_service_stem(&suffix)
        || ce_semantics::typed_bridge::is_generic_project_folder(&suffix)
        || NodeKind::from_label(&suffix).is_some();
    if !is_slice {
        return None;
    }
    Some(parts[..parts.len() - 1].join(".").to_ascii_lowercase())
}

fn slugify(raw: &str) -> String {
    let mut out = String::new();
    let mut prev_dash = false;
    for ch in raw.chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
            prev_dash = false;
        } else if !prev_dash && !out.is_empty() {
            out.push('-');
            prev_dash = true;
        }
    }
    while out.ends_with('-') {
        out.pop();
    }
    if out.is_empty() {
        "cluster".to_owned()
    } else {
        out
    }
}

fn ensure_unique_slug(raw: &str, used: &mut FxHashSet<String>) -> String {
    let base = slugify(raw);
    if used.insert(base.clone()) {
        return base;
    }
    for n in 2..=9999 {
        let cand = format!("{base}-{n}");
        if used.insert(cand.clone()) {
            return cand;
        }
    }
    format!("{base}-x")
}

fn format_cluster_display_name(slug: &str) -> String {
    slug.split(['-', '_', '.', ' '])
        .filter(|s| !s.is_empty())
        .map(|part| {
            let mut chars = part.chars();
            match chars.next() {
                Some(first) => format!("{}{}", first.to_ascii_uppercase(), chars.as_str()),
                None => String::new(),
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn collect_cluster_languages(members: &[usize], units: &[ClusterUnit]) -> Vec<String> {
    let mut counts: BTreeMap<String, usize> = BTreeMap::new();
    for &u in members {
        for lang in &units[u].languages {
            if !lang.is_empty() {
                *counts.entry(lang.clone()).or_insert(0) += 1;
            }
        }
    }
    let mut ordered: Vec<(String, usize)> = counts.into_iter().collect();
    ordered.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    ordered.into_iter().map(|(l, _)| l).collect()
}

fn serialize_members_preview(members: &[usize], units: &[ClusterUnit]) -> String {
    let items: Vec<MemberPreviewItem> = members
        .iter()
        .take(MAX_PREVIEW_ITEMS)
        .map(|&u| {
            let unit = &units[u];
            MemberPreviewItem {
                id: unit
                    .member_project_ids
                    .first()
                    .cloned()
                    .unwrap_or_else(|| unit.id.clone()),
                name: unit.name.clone(),
                kind: unit.role.label().to_owned(),
                file_path: unit.file_path.clone().unwrap_or_default(),
            }
        })
        .collect();
    serde_json::to_string(&items).unwrap_or_else(|_| "[]".to_owned())
}

#[allow(clippy::too_many_arguments)]
fn compute_cluster_tier(
    cluster_kind: &str,
    is_shared: bool,
    is_fan_out: bool,
    all_ingress: bool,
    has_ingress: bool,
    ingress_count: usize,
    member_count: usize,
    project_count: u32,
) -> (Option<u8>, String) {
    if is_shared {
        return (
            Some(5),
            "Separated Shared Libraries / Platform Hubs cluster".to_owned(),
        );
    }
    if all_ingress {
        return (
            Some(0),
            format!("Entrypoint cluster ({ingress_count} App/Ingress/CLI units, {project_count} projects)"),
        );
    }
    if has_ingress {
        return (
            Some(1),
            format!("Gateway-facing cluster containing {ingress_count} entry point(s) ({member_count} units, {project_count} projects)"),
        );
    }
    if is_fan_out {
        return (
            Some(3),
            format!("Fan-out / standalone service pool ({member_count} units, {project_count} projects)"),
        );
    }
    (
        None,
        format!("Automatic {cluster_kind} ({member_count} units, {project_count} projects)"),
    )
}
