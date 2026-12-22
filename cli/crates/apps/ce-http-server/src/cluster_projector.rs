//! Exact port of C# `WorkspaceCoarsener.cs`, `WorkspaceSubgraphService.Clustering.cs`,
//! `ClusterSnapshotBuilder.cs`, and `ClusterGraphProjector.cs` for 1-to-1 `DomainMap`
//! (`clustered=true` and `clustered=false`) WebSocket/REST parity.

use crate::topology::{
    DomainArchitecture, DomainEntity, TopoEdge, TopoGraph, TopoNode,
    build_domain_architecture, build_flat_domain_graph_from_arch, convert_domain_entity_to_topo_node,
};
use ce_analysis::leiden::{detect_leiden_communities, find_weakly_connected_components};
use ce_ontology::{DatabaseCategoryKind, DatabaseEngineKind, NodeKind};
use ce_storage::GraphStore;
use serde_json::Value;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::Path;

const AUTO_CLUSTER_ENTITY_THRESHOLD: usize = 22;
const MAX_STANDALONE_BEFORE_POOL: usize = 8;
const MAX_SAMPLE_BUNDLED_ITEMS: usize = 8;
const MAX_CLUSTER_PREVIEW_ITEMS: usize = 500;
const SUB_CLUSTER_THRESHOLD: usize = 24;
const TARGET_SUB_CLUSTER_SIZE: usize = 18;
const MIN_FAN_OUT_TWIN_COUNT: usize = 3;
const MIN_CONNECTOR_TWIN_COUNT: usize = 2;
const MIN_PROJECTS_FOR_SLICE_COARSENING: usize = 16;
const STRUCTURAL_TWIN_JACCARD_MIN: f64 = 0.65;
const STRUCTURAL_TWIN_MIN_GROUP: usize = 3;
const STRUCTURAL_TWIN_MAX_DEGREE: usize = 6;
const LEIDEN_CORE_THRESHOLD: usize = 30;

const SHARED_LIBS_CLUSTER_ID: &str = "shared-libraries";
const SHARED_LIBS_DISPLAY_NAME: &str = "Shared Libraries";
const STANDALONE_POOL_CLUSTER_ID: &str = "standalone-services";
const STANDALONE_POOL_DISPLAY_NAME: &str = "Standalone Services";

const IGNORED_GENERIC_TOPICS: &[&str] = &[
    "default",
    "dlq",
    "dead-letter",
    "health",
    "metrics",
    "telemetry",
    "logs",
    "audit",
];

fn is_non_callable_language(
    lang: &str,
    role: &str,
    parsers: &ce_parser_sdk::ParserRegistry,
) -> bool {
    let role_trimmed = role.trim();
    if !role_trimmed.is_empty()
        && !ce_semantics::typed_bridge::is_callable_project_role(role_trimmed)
    {
        return true;
    }
    let low = lang.trim().to_ascii_lowercase();
    if low.is_empty() {
        return false;
    }
    if let Some(parser) = parsers.all_file_parsers().iter().find(|p| {
        p.id().as_str().eq_ignore_ascii_case(&low)
            || p.extensions()
                .iter()
                .any(|ext| ext.trim_start_matches('.').eq_ignore_ascii_case(&low))
    }) {
        return !parsers.is_callable_language(parser.id());
    }
    ce_semantics::KnownUnparsedExtensions::is_infra_ext(&format!(".{low}"))
}

fn is_monorepo_bucket_folder(seg: &str) -> bool {
    let low = seg.trim().to_ascii_lowercase();
    if low.is_empty() {
        return false;
    }
    ce_indexing::options::is_default_ignored_dir(&low)
        || ce_semantics::typed_bridge::is_generic_project_folder(&low)
        || ce_semantics::typed_bridge::is_generic_project_folder(low.trim_end_matches('s'))
        || matches!(low.as_str(), "clients" | "workers" | "tools" | "projects")
}

fn is_stop_domain_token(tok: &str) -> bool {
    let low = tok.trim().to_ascii_lowercase();
    if low.is_empty() {
        return true;
    }
    ce_semantics::typed_bridge::is_generic_service_stem(&low)
        || ce_semantics::typed_bridge::is_generic_project_folder(&low)
        || ce_semantics::KnownUnparsedExtensions::is_known(&format!(".{low}"))
        || (low.starts_with('v') && low[1..].chars().all(|c| c.is_ascii_digit()))
        || matches!(low.as_str(), "new" | "old" | "legacy" | "worker" | "workers")
}

fn is_connector_stem_keyword(tok: &str) -> bool {
    let low = tok.trim().to_ascii_lowercase();
    let stem = low.trim_end_matches('s');
    matches!(
        stem,
        "integration" | "connector" | "adapter" | "webhook" | "provider"
    )
}

fn is_layer_slice_suffix(suffix: &str) -> bool {
    let low = suffix.trim().to_ascii_lowercase();
    ce_semantics::typed_bridge::is_generic_service_stem(&low)
        || ce_semantics::typed_bridge::is_generic_project_folder(&low)
        || NodeKind::from_label(&low).is_some()
        || matches!(
            low.as_str(),
            "webapi" | "application" | "infrastructure" | "persistence" | "contracts"
        )
}

fn is_shared_stem_stop_word(tok: &str) -> bool {
    let low = tok.trim().to_ascii_lowercase();
    ce_semantics::typed_bridge::is_generic_service_stem(&low)
        || ce_semantics::typed_bridge::is_generic_project_folder(&low)
        || matches!(
            low.as_str(),
            "buildingblocks" | "framework" | "foundation" | "platform" | "sdk"
        )
}

fn is_system_catalog_table(clean_tbl: &str) -> bool {
    let low = clean_tbl.to_ascii_lowercase();
    low.starts_with("pg_")
        || low.starts_with("sqlite_")
        || low.contains("migration")
        || matches!(
            low.as_str(),
            "databasechangelog" | "databasechangeloglock" | "alembic_version" | "schemata" | "dual"
        )
}

fn is_generic_unqualified_table(clean_tbl: &str) -> bool {
    let low = clean_tbl.trim().to_ascii_lowercase();
    let singular = low.trim_end_matches('s');
    ce_semantics::typed_bridge::is_generic_service_stem(&low)
        || ce_semantics::typed_bridge::is_generic_service_stem(singular)
        || ce_semantics::typed_bridge::is_generic_project_folder(&low)
        || ce_semantics::typed_bridge::is_generic_project_folder(singular)
        || NodeKind::from_label(singular).is_some()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClusterKind {
    ServiceCluster,
    ManualCluster,
    FanOutPool,
    SharedLibraries,
}

impl ClusterKind {
    fn as_str(self) -> &'static str {
        match self {
            Self::ServiceCluster => "ServiceCluster",
            Self::ManualCluster => "ManualCluster",
            Self::FanOutPool => "FanOutPool",
            Self::SharedLibraries => "SharedLibraries",
        }
    }
}

#[derive(Debug, Clone)]
struct RawProj {
    id: String,
    name: String,
    norm_path: String,
    language: String,
    role: String,
    is_library: bool,
    is_test: bool,
}

#[derive(Debug, Clone)]
pub struct SubgraphUnit {
    pub id: String,
    pub name: String,
    pub root_path: String,
    pub primary_language: String,
    pub languages: Vec<String>,
    pub member_project_count: usize,
    pub member_projects: Vec<String>,
    pub is_library_only: bool,
    pub is_test_only: bool,
}

#[derive(Debug, Clone)]
pub struct SubgraphWeightedEdge {
    pub from_unit_id: String,
    pub to_unit_id: String,
    pub weight: f64,
    pub reasons: Vec<String>,
}

#[derive(Debug, Clone)]
pub struct CoarsenedWorkspaceGraph {
    pub raw_project_count: usize,
    pub units: Vec<SubgraphUnit>,
    pub edges: Vec<SubgraphWeightedEdge>,
}

#[derive(Debug, Clone)]
pub struct SubClusterDto {
    pub sub_cluster_id: String,
    pub name: String,
    pub display_name: String,
    pub unit_count: usize,
    pub project_count: usize,
    pub members: Vec<SubgraphUnit>,
}

#[derive(Debug, Clone)]
pub struct ClusterDto {
    pub cluster_id: String,
    pub name: String,
    pub display_name: String,
    pub kind: ClusterKind,
    pub unit_count: usize,
    pub project_count: usize,
    pub languages: Vec<String>,
    pub members: Vec<SubgraphUnit>,
    pub sub_clusters: Vec<SubClusterDto>,
}

#[derive(Debug, Clone)]
pub struct PartitionResult {
    pub shared_libraries: Option<ClusterDto>,
    pub clusters: Vec<ClusterDto>,
    pub standalone_units: Vec<SubgraphUnit>,
}

struct ClusteredSnapshot {
    raw_domain: DomainArchitecture,
    coarsened: CoarsenedWorkspaceGraph,
    non_test_units: Vec<SubgraphUnit>,
    unit_by_id: HashMap<String, SubgraphUnit>,
    unit_to_cluster: HashMap<String, String>,
    unit_to_sub_cluster: HashMap<String, String>,
    primary_entity_by_unit: HashMap<String, DomainEntity>,
    entity_to_unit: HashMap<String, String>,
    entity_to_cluster: HashMap<String, String>,
    entity_to_sub_cluster: HashMap<String, String>,
    cluster_by_id: HashMap<String, ClusterDto>,
    sub_cluster_by_id: HashMap<String, (String, SubClusterDto)>,
    entities_by_cluster: HashMap<String, Vec<DomainEntity>>,
    infra_touching_clusters: HashMap<String, HashSet<String>>,
    private_infra_counts: HashMap<String, (usize, usize, usize)>,
}

fn count_raw_service_and_lib_entities(raw_domain: &DomainArchitecture) -> usize {
    raw_domain
        .nodes
        .iter()
        .filter(|n| {
            matches!(
                NodeKind::from_label(&n.kind),
                Some(
                    NodeKind::Service
                        | NodeKind::App
                        | NodeKind::Ingress
                        | NodeKind::Worker
                        | NodeKind::CliTool
                        | NodeKind::Library
                        | NodeKind::SharedLibrary
                )
            )
        })
        .count()
}

fn compute_live_cluster_snapshot(
    store: &GraphStore,
    workspace_root: &Path,
    parsers: &ce_parser_sdk::ParserRegistry,
) -> Result<(ClusteredSnapshot, usize, usize, bool), String> {
    let raw_domain = build_domain_architecture(store, workspace_root, true)?;
    let coarsened = build_coarsened_workspace_graph(store, parsers);
    let partition = partition_clusters(&coarsened, &raw_domain, workspace_root, 1.0, 0.15);
    let snap = build_cluster_snapshot(raw_domain, &partition, coarsened);
    let raw_count = count_raw_service_and_lib_entities(&snap.raw_domain);
    let cluster_count = snap.cluster_by_id.len();
    let auto_eligible = raw_count >= AUTO_CLUSTER_ENTITY_THRESHOLD && cluster_count >= 2;
    Ok((snap, raw_count, cluster_count, auto_eligible))
}

/// Entry point for `DomainMap` (`clustered = None | Some(false) | Some(true)`), matching C# `GetDomainOrClusteredGraphAsync`.
pub fn build_domain_or_clustered_json(
    store: &GraphStore,
    workspace_root: &Path,
    include_libraries: bool,
    shared_databases_only: bool,
    clustered: Option<bool>,
    expanded_clusters: &[String],
) -> Result<Value, String> {
    let empty_parsers = ce_parser_sdk::ParserRegistry::new();
    build_domain_or_clustered_json_with_limits(
        store,
        workspace_root,
        include_libraries,
        shared_databases_only,
        clustered,
        expanded_clusters,
        &empty_parsers,
        None,
    )
}

/// Entry point for `DomainMap` using the active [`ce_parser_sdk::ParserRegistry`].
pub fn build_domain_or_clustered_json_with_parsers(
    store: &GraphStore,
    workspace_root: &Path,
    include_libraries: bool,
    shared_databases_only: bool,
    clustered: Option<bool>,
    expanded_clusters: &[String],
    parsers: &ce_parser_sdk::ParserRegistry,
) -> Result<Value, String> {
    build_domain_or_clustered_json_with_limits(
        store,
        workspace_root,
        include_libraries,
        shared_databases_only,
        clustered,
        expanded_clusters,
        parsers,
        None,
    )
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClusterMode {
    Off,
    Role,
    Domain,
}

impl ClusterMode {
    pub fn parse(raw: &str) -> Option<Self> {
        let low = raw.trim().to_ascii_lowercase();
        let norm = low.trim_end_matches('s');
        match norm {
            "off" | "flat" => Some(Self::Off),
            "role" | "type" => Some(Self::Role),
            "domain" => Some(Self::Domain),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::Role => "role",
            Self::Domain => "domain",
        }
    }
}

#[derive(Debug, Clone, serde::Deserialize)]
struct DomainsJsonFile {
    #[serde(default)]
    domains: Vec<DomainsJsonEntry>,
}

#[derive(Debug, Clone, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct DomainsJsonEntry {
    name: String,
    #[serde(default)]
    display_name: Option<String>,
    #[serde(default)]
    description: Option<String>,
    #[serde(default)]
    codicon: Option<String>,
    #[serde(default)]
    projects: Vec<String>,
    #[serde(default)]
    paths: Vec<String>,
    #[serde(default)]
    databases: Vec<String>,
    #[serde(default)]
    topics: Vec<String>,
    #[serde(default)]
    caches: Vec<String>,
    #[serde(default)]
    externals: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) enum SharedInfraKind {
    Databases,
    Topics,
    Caches,
    Externals,
    Libraries,
}

impl SharedInfraKind {
    pub(crate) fn from_node(node: &TopoNode) -> Option<Self> {
        match NodeKind::from_label(&node.kind) {
            Some(NodeKind::Database | NodeKind::DbSchema) => {
                let is_cache = node
                    .props
                    .get("db_type")
                    .and_then(|v| DatabaseCategoryKind::from_label(v))
                    == Some(DatabaseCategoryKind::Cache);
                Some(if is_cache { Self::Caches } else { Self::Databases })
            }
            Some(NodeKind::Topic) => Some(Self::Topics),
            Some(NodeKind::Cache) => Some(Self::Caches),
            Some(
                NodeKind::ExternalService
                | NodeKind::Cloud
                | NodeKind::CloudResource
                | NodeKind::CloudService,
            ) => Some(Self::Externals),
            Some(NodeKind::Library | NodeKind::SharedLibrary) => Some(Self::Libraries),
            _ => None,
        }
    }

    pub(crate) fn cluster_id(self) -> &'static str {
        match self {
            Self::Databases => "shared:databases",
            Self::Topics => "shared:topics",
            Self::Caches => "shared:caches",
            Self::Externals => "shared:externals",
            Self::Libraries => "shared:libraries",
        }
    }

    pub(crate) fn node_id(self) -> &'static str {
        match self {
            Self::Databases => "cluster:shared:databases",
            Self::Topics => "cluster:shared:topics",
            Self::Caches => "cluster:shared:caches",
            Self::Externals => "cluster:shared:externals",
            Self::Libraries => "cluster:shared:libraries",
        }
    }

    pub(crate) fn display_name(self) -> &'static str {
        match self {
            Self::Databases => "Shared Databases",
            Self::Topics => "Shared Topics",
            Self::Caches => "Shared Caches",
            Self::Externals => "External Services",
            Self::Libraries => "Shared Libraries",
        }
    }

    pub(crate) fn visual_kind(self) -> &'static str {
        match self {
            Self::Databases => "Database",
            Self::Topics => "Topic",
            Self::Caches => "Cache",
            Self::Externals => "ExternalService",
            Self::Libraries => "Library",
        }
    }

    pub(crate) fn is_expanded(self, expanded_set: &HashSet<String>) -> bool {
        expanded_set.contains(self.node_id())
            || expanded_set.contains(self.cluster_id())
            || expanded_set.contains(&self.display_name().to_ascii_lowercase())
    }
}

fn build_members_preview_json(items: &[&TopoNode]) -> String {
    let preview: Vec<Value> = items
        .iter()
        .take(MAX_CLUSTER_PREVIEW_ITEMS)
        .map(|m| serde_json::json!({ "id": m.id, "name": m.name, "kind": m.kind }))
        .collect();
    serde_json::to_string(&preview).unwrap_or_else(|_| "[]".into())
}

pub(crate) fn build_shared_infra_cluster_node(kind: SharedInfraKind, items: &[&TopoNode]) -> TopoNode {
    let cid = kind.cluster_id();
    let disp = kind.display_name();
    let mut props = BTreeMap::new();
    props.insert("is_cluster".into(), "true".into());
    props.insert("cluster_id".into(), cid.into());
    props.insert("clusterKind".into(), "SharedInfra".into());
    props.insert("member_count".into(), items.len().to_string());
    props.insert("domain".into(), disp.into());
    props.insert("members_preview_json".into(), build_members_preview_json(items));
    TopoNode {
        id: kind.node_id().into(),
        kind: kind.visual_kind().into(),
        name: disp.into(),
        display_name: Some(disp.into()),
        file_path: items.first().and_then(|m| m.file_path.clone()),
        line_start: None,
        line_end: None,
        parent_id: None,
        props,
    }
}

fn load_domains_json_file(workspace_root: &Path) -> Option<DomainsJsonFile> {
    let path = ce_storage::resolve_ce_data_dir(workspace_root).join("domains.json");
    let raw = std::fs::read_to_string(&path).ok()?;
    let parsed: DomainsJsonFile = serde_json::from_str(&raw).ok()?;
    let has_assignments = parsed
        .domains
        .iter()
        .any(|d| !d.projects.is_empty() || !d.paths.is_empty());
    if parsed.domains.is_empty() || !has_assignments {
        return None;
    }
    Some(parsed)
}

fn stamp_cluster_mode_meta(mut val: Value, mode: ClusterMode, has_domains: bool) -> Value {
    if let Some(meta) = val.get_mut("metadata").and_then(Value::as_object_mut) {
        meta.insert("clusterMode".into(), Value::String(mode.as_str().into()));
        meta.insert(
            "hasDomainsFile".into(),
            Value::String(if has_domains { "true" } else { "false" }.into()),
        );
    }
    val
}

/// Entry point for `DomainMap` / `Clusters` with explicit 3-way `ClusterMode` (`off | role | domain`):
/// - Auto-default (`cluster_mode == None`): `Domain` if `.ce/domains.json` exists, else `Role`
///   when `raw_count > 30 && l5_cluster_count >= 2`, else `Off`.
#[allow(clippy::too_many_arguments)]
pub fn build_domain_or_clustered_json_with_mode(
    store: &GraphStore,
    workspace_root: &Path,
    include_libraries: bool,
    shared_databases_only: bool,
    cluster_mode: Option<ClusterMode>,
    expanded_clusters: &[String],
    parsers: &ce_parser_sdk::ParserRegistry,
    limits: Option<crate::views::GraphSizeLimits>,
) -> Result<Value, String> {
    let l5_cluster_count = crate::cluster_l5_query::count_l5_top_clusters(store);
    let domains_doc = load_domains_json_file(workspace_root);
    let has_domains = domains_doc.is_some();

    let effective_mode = match cluster_mode {
        Some(m) => m,
        None => {
            if has_domains {
                ClusterMode::Domain
            } else if l5_cluster_count >= 1 {
                let (_, raw_count) =
                    crate::cluster_l5_query::count_flat_domain_entities(store, true, parsers);
                if raw_count > 30 {
                    ClusterMode::Role
                } else {
                    ClusterMode::Off
                }
            } else {
                ClusterMode::Off
            }
        }
    };

    let result = match effective_mode {
        ClusterMode::Domain => query_domain_clustered_graph(
            store,
            workspace_root,
            domains_doc.as_ref(),
            include_libraries,
            shared_databases_only,
            expanded_clusters,
            limits,
        )?,
        ClusterMode::Role => query_clustered_domain_graph(
            store,
            workspace_root,
            include_libraries,
            shared_databases_only,
            expanded_clusters,
            parsers,
            l5_cluster_count,
            limits,
        )?,
        ClusterMode::Off => query_flat_domain_graph(
            store,
            workspace_root,
            include_libraries,
            shared_databases_only,
            parsers,
            l5_cluster_count,
            limits,
        )?,
    };

    Ok(stamp_cluster_mode_meta(result, effective_mode, has_domains))
}

#[allow(clippy::too_many_arguments)]
pub fn build_domain_or_clustered_json_with_limits(
    store: &GraphStore,
    workspace_root: &Path,
    include_libraries: bool,
    shared_databases_only: bool,
    clustered: Option<bool>,
    expanded_clusters: &[String],
    parsers: &ce_parser_sdk::ParserRegistry,
    limits: Option<crate::views::GraphSizeLimits>,
) -> Result<Value, String> {
    let mode = clustered.map(|c| {
        if c {
            ClusterMode::Role
        } else {
            ClusterMode::Off
        }
    });
    build_domain_or_clustered_json_with_mode(
        store,
        workspace_root,
        include_libraries,
        shared_databases_only,
        mode,
        expanded_clusters,
        parsers,
        limits,
    )
}

fn query_domain_clustered_graph(
    store: &GraphStore,
    workspace_root: &Path,
    domains_doc: Option<&DomainsJsonFile>,
    include_libraries: bool,
    shared_databases_only: bool,
    expanded_clusters: &[String],
    limits: Option<crate::views::GraphSizeLimits>,
) -> Result<Value, String> {
    let Some(doc) = domains_doc else {
        let mut empty = TopoGraph {
            nodes: Vec::new(),
            edges: Vec::new(),
            metadata: BTreeMap::new(),
        };
        empty.metadata.insert("viewType".into(), "DomainMap".into());
        empty.metadata.insert("clustered".into(), "true".into());
        empty.metadata.insert("clusterMode".into(), "domain".into());
        empty.metadata.insert("domainsMissing".into(), "true".into());
        empty.metadata.insert("hasDomainsFile".into(), "false".into());
        empty.metadata.insert("clusterCount".into(), "0".into());
        return Ok(empty.to_json());
    };

    let raw_domain = build_domain_architecture(store, workspace_root, include_libraries)?;
    let flat = build_flat_domain_graph_from_arch(&raw_domain, include_libraries, shared_databases_only);
    let out = project_domain_clustered_graph(&flat, doc, shared_databases_only, expanded_clusters);
    Ok(crate::views::apply_graph_size_guard(out.to_json(), limits))
}

fn project_domain_clustered_graph(
    flat: &TopoGraph,
    doc: &DomainsJsonFile,
    shared_databases_only: bool,
    expanded_clusters: &[String],
) -> TopoGraph {
    let expanded_set: HashSet<String> = expanded_clusters
        .iter()
        .map(|s| s.trim().to_ascii_lowercase())
        .collect();

    struct DomainBucket<'a> {
        id: String,
        disp: String,
        cid_val: String,
        entry: &'a DomainsJsonEntry,
        proj_set: HashSet<String>,
        path_prefixes: Vec<String>,
        infra_set: HashSet<String>,
        members: Vec<&'a TopoNode>,
        is_expanded: bool,
    }

    let mut buckets: Vec<DomainBucket<'_>> = Vec::with_capacity(doc.domains.len());
    for entry in &doc.domains {
        let slug: String = entry
            .name
            .chars()
            .map(|c| if c.is_ascii_alphanumeric() { c.to_ascii_lowercase() } else { '-' })
            .collect();
        let slug = slug.trim_matches('-').to_owned();
        let slug = if slug.is_empty() { "domain".to_owned() } else { slug };
        let disp = entry
            .display_name
            .clone()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| entry.name.clone());
        let id = format!("cluster:domain:{slug}");
        let cid_val = format!("domain:{slug}");
        let is_expanded = expanded_set.contains(&id.to_ascii_lowercase())
            || expanded_set.contains(&cid_val)
            || expanded_set.contains(&slug)
            || expanded_set.contains(&entry.name.to_ascii_lowercase())
            || expanded_set.contains(&disp.to_ascii_lowercase());
        let proj_set: HashSet<String> = entry
            .projects
            .iter()
            .map(|p| p.trim().to_ascii_lowercase())
            .filter(|p| !p.is_empty())
            .collect();
        let path_prefixes: Vec<String> = entry
            .paths
            .iter()
            .map(|p| p.replace('\\', "/").trim_matches('/').to_ascii_lowercase())
            .filter(|p| !p.is_empty())
            .collect();
        let infra_set: HashSet<String> = entry
            .databases
            .iter()
            .chain(entry.topics.iter())
            .chain(entry.caches.iter())
            .chain(entry.externals.iter())
            .map(|p| p.trim().to_ascii_lowercase())
            .filter(|p| !p.is_empty())
            .collect();
        buckets.push(DomainBucket {
            id,
            disp,
            cid_val,
            entry,
            proj_set,
            path_prefixes,
            infra_set,
            members: Vec::new(),
            is_expanded,
        });
    }

    let mut outer_resources: Vec<&TopoNode> = Vec::new();
    let mut unassigned: Vec<&TopoNode> = Vec::new();

    for node in &flat.nodes {
        let name_low = node.name.trim().to_ascii_lowercase();
        let id_clean = node
            .id
            .split(':')
            .next_back()
            .unwrap_or(&node.id)
            .trim()
            .to_ascii_lowercase();
        let fp_low = node
            .file_path
            .as_deref()
            .unwrap_or("")
            .replace('\\', "/")
            .trim_matches('/')
            .to_ascii_lowercase();

        let shared_kind = SharedInfraKind::from_node(node);
        // Non-library infra always flows into ownership/shared classification; Libraries
        // flow there unless explicitly assigned to a domain via `projects` / `paths`.
        if shared_kind.is_some() && shared_kind != Some(SharedInfraKind::Libraries) {
            outer_resources.push(node);
            continue;
        }

        let mut matched_idx: Option<usize> = None;
        for (idx, b) in buckets.iter().enumerate() {
            if b.proj_set.contains(&name_low) || b.proj_set.contains(&id_clean) {
                matched_idx = Some(idx);
                break;
            }
            if !fp_low.is_empty()
                && b.path_prefixes
                    .iter()
                    .any(|pref| fp_low == *pref || fp_low.starts_with(&format!("{pref}/")))
            {
                matched_idx = Some(idx);
                break;
            }
        }

        if let Some(idx) = matched_idx {
            buckets[idx].members.push(node);
        } else if shared_kind == Some(SharedInfraKind::Libraries) {
            outer_resources.push(node);
        } else {
            unassigned.push(node);
        }
    }

    let mut out = TopoGraph {
        nodes: Vec::new(),
        edges: Vec::new(),
        metadata: BTreeMap::new(),
    };
    let mut old_to_new: HashMap<String, String> = HashMap::new();
    let mut expanded_visible_ids: HashSet<String> = HashSet::new();
    // Maps every non-infra member node ID to its owning domain bucket index (`Some(idx)`) or
    // `None` for unassigned/standalone nodes, independent of expansion state.
    let mut member_to_bucket: HashMap<&str, Option<usize>> = HashMap::new();
    let mut domain_cluster_count = 0usize;

    for (b_idx, b) in buckets.iter().enumerate() {
        if b.members.is_empty() {
            continue;
        }
        domain_cluster_count += 1;
        for m in &b.members {
            member_to_bucket.insert(m.id.as_str(), Some(b_idx));
        }
        if b.is_expanded {
            for m in &b.members {
                old_to_new.insert(m.id.clone(), m.id.clone());
                expanded_visible_ids.insert(m.id.clone());
                let mut cloned = (*m).clone();
                cloned.props.insert("parent_cluster_id".into(), b.cid_val.clone());
                cloned.props.insert("clusterId".into(), b.cid_val.clone());
                cloned.props.insert("domain".into(), b.disp.clone());
                out.nodes.push(cloned);
            }
        } else {
            let mut props = BTreeMap::new();
            props.insert("is_cluster".into(), "true".into());
            props.insert("cluster_id".into(), b.cid_val.clone());
            props.insert("clusterId".into(), b.cid_val.clone());
            props.insert("clusterKind".into(), "DomainCluster".into());
            props.insert("displayName".into(), b.disp.clone());
            props.insert("member_count".into(), b.members.len().to_string());
            props.insert("memberCount".into(), b.members.len().to_string());
            props.insert("projectCount".into(), b.members.len().to_string());
            props.insert("domain".into(), b.disp.clone());
            if let Some(ref desc) = b.entry.description {
                props.insert("description".into(), desc.clone());
            }
            if let Some(ref icon) = b.entry.codicon {
                props.insert("codicon".into(), icon.clone());
            }
            let preview: Vec<Value> = b
                .members
                .iter()
                .take(MAX_CLUSTER_PREVIEW_ITEMS)
                .map(|m| serde_json::json!({ "id": m.id, "name": m.name, "kind": m.kind }))
                .collect();
            let preview_json = serde_json::to_string(&preview).unwrap_or_else(|_| "[]".into());
            props.insert("members_preview_json".into(), preview_json.clone());
            props.insert("membersPreview".into(), preview_json);
            let fp = b.members.first().and_then(|m| m.file_path.clone());
            for m in &b.members {
                old_to_new.insert(m.id.clone(), b.id.clone());
            }
            out.nodes.push(TopoNode {
                id: b.id.clone(),
                kind: "Cluster".into(),
                name: b.disp.clone(),
                display_name: Some(b.disp.clone()),
                file_path: fp,
                line_start: None,
                line_end: None,
                parent_id: None,
                props,
            });
        }
    }

    let unassigned_is_exp = expanded_set.contains("cluster:domain:unassigned")
        || expanded_set.contains("domain:unassigned")
        || expanded_set.contains("unassigned");
    for m in &unassigned {
        member_to_bucket.insert(m.id.as_str(), None);
    }
    if unassigned.len() == 1 {
        let u = unassigned[0];
        old_to_new.insert(u.id.clone(), u.id.clone());
        out.nodes.push(u.clone());
    } else if unassigned.len() >= 2 {
        let uid = "cluster:domain:unassigned".to_owned();
        domain_cluster_count += 1;
        if unassigned_is_exp {
            for m in &unassigned {
                old_to_new.insert(m.id.clone(), m.id.clone());
                expanded_visible_ids.insert(m.id.clone());
                let mut cloned = (*m).clone();
                cloned
                    .props
                    .insert("parent_cluster_id".into(), "domain:unassigned".into());
                cloned
                    .props
                    .insert("clusterId".into(), "domain:unassigned".into());
                cloned.props.insert("domain".into(), "Unassigned".into());
                out.nodes.push(cloned);
            }
        } else {
            let mut props = BTreeMap::new();
            props.insert("is_cluster".into(), "true".into());
            props.insert("cluster_id".into(), "domain:unassigned".into());
            props.insert("clusterId".into(), "domain:unassigned".into());
            props.insert("clusterKind".into(), "DomainCluster".into());
            props.insert("displayName".into(), "Unassigned".into());
            props.insert("member_count".into(), unassigned.len().to_string());
            props.insert("memberCount".into(), unassigned.len().to_string());
            props.insert("projectCount".into(), unassigned.len().to_string());
            let preview: Vec<Value> = unassigned
                .iter()
                .take(MAX_CLUSTER_PREVIEW_ITEMS)
                .map(|m| serde_json::json!({ "id": m.id, "name": m.name, "kind": m.kind }))
                .collect();
            let preview_json = serde_json::to_string(&preview).unwrap_or_else(|_| "[]".into());
            props.insert("members_preview_json".into(), preview_json.clone());
            props.insert("membersPreview".into(), preview_json);
            for m in &unassigned {
                old_to_new.insert(m.id.clone(), uid.clone());
            }
            out.nodes.push(TopoNode {
                id: uid,
                kind: "Cluster".into(),
                name: "Unassigned".into(),
                display_name: Some("Unassigned".into()),
                file_path: unassigned.first().and_then(|m| m.file_path.clone()),
                line_start: None,
                line_end: None,
                parent_id: None,
                props,
            });
        }
    }

    // Classify outer infrastructure & shared libraries by domain ownership:
    // - Explicitly pinned in `.ce/domains.json` OR touched by exactly 1 domain -> private to that
    //   domain (encapsulated in `private_*_count` while collapsed; materialized inside the domain
    //   with `parent_cluster_id = domain:<slug>` when that domain is expanded).
    // - Touched by >= 2 domains (or unassigned) -> grouped into homogeneous `Shared *` clusters
    //   when >= 2 items of the same kind exist (singleton stays direct). When a domain is expanded
    //   and touches a shared resource, emit that shared resource concretely so `Show Externals`
    //   displays the exact DB/topic/cache/API rather than an opaque shared wrapper.
    let outer_resource_ids: HashSet<&str> = outer_resources.iter().map(|r| r.id.as_str()).collect();
    let mut resource_bucket_owners: HashMap<&str, HashSet<Option<usize>>> = HashMap::new();
    let mut resource_touches_expanded: HashSet<&str> = HashSet::new();
    for e in &flat.edges {
        if outer_resource_ids.contains(e.target.as_str()) {
            if let Some(&b_opt) = member_to_bucket.get(e.source.as_str()) {
                resource_bucket_owners
                    .entry(e.target.as_str())
                    .or_default()
                    .insert(b_opt);
            }
            if expanded_visible_ids.contains(&e.source) {
                resource_touches_expanded.insert(e.target.as_str());
            }
        }
        if outer_resource_ids.contains(e.source.as_str()) {
            if let Some(&b_opt) = member_to_bucket.get(e.target.as_str()) {
                resource_bucket_owners
                    .entry(e.source.as_str())
                    .or_default()
                    .insert(b_opt);
            }
            if expanded_visible_ids.contains(&e.target) {
                resource_touches_expanded.insert(e.source.as_str());
            }
        }
    }

    let mut private_infra_counts: HashMap<String, (usize, usize, usize)> = HashMap::new();
    let mut shared_buckets: BTreeMap<SharedInfraKind, Vec<&TopoNode>> = BTreeMap::new();
    for r in outer_resources {
        let name_low = r.name.trim().to_ascii_lowercase();
        let id_clean = r
            .id
            .split(':')
            .next_back()
            .unwrap_or(&r.id)
            .trim()
            .to_ascii_lowercase();
        let pinned_domain = buckets
            .iter()
            .position(|b| b.infra_set.contains(&name_low) || b.infra_set.contains(&id_clean));

        let owners = resource_bucket_owners.get(r.id.as_str());
        let sole_domain = pinned_domain.or_else(|| {
            let set = owners?;
            if set.len() == 1 {
                *set.iter().next()?
            } else {
                None
            }
        });

        let shared_kind =
            SharedInfraKind::from_node(r).unwrap_or(SharedInfraKind::Externals);
        if shared_databases_only && shared_kind != SharedInfraKind::Databases {
            continue;
        }

        if let Some(b_idx) = sole_domain {
            let b = &buckets[b_idx];
            if b.is_expanded {
                old_to_new.insert(r.id.clone(), r.id.clone());
                let mut cloned = r.clone();
                cloned
                    .props
                    .insert("parent_cluster_id".into(), b.cid_val.clone());
                cloned.props.insert("clusterId".into(), b.cid_val.clone());
                cloned.props.insert("domain".into(), b.disp.clone());
                cloned.props.insert("is_private_infra".into(), "true".into());
                out.nodes.push(cloned);
            } else if !shared_databases_only {
                let entry = private_infra_counts
                    .entry(b.id.clone())
                    .or_insert((0, 0, 0));
                match shared_kind {
                    SharedInfraKind::Databases | SharedInfraKind::Caches => entry.0 += 1,
                    SharedInfraKind::Topics => entry.1 += 1,
                    SharedInfraKind::Externals | SharedInfraKind::Libraries => entry.2 += 1,
                }
            }
            continue;
        }

        let owner_count = owners.map_or(0, HashSet::len);
        let touches_exp = resource_touches_expanded.contains(r.id.as_str());
        if shared_databases_only && owner_count < 2 {
            continue;
        }
        if owner_count == 0 && !touches_exp && !shared_kind.is_expanded(&expanded_set) {
            continue;
        }

        if shared_kind.is_expanded(&expanded_set) {
            old_to_new.insert(r.id.clone(), r.id.clone());
            let mut cloned = r.clone();
            cloned
                .props
                .insert("parent_cluster_id".into(), shared_kind.cluster_id().into());
            cloned
                .props
                .insert("clusterId".into(), shared_kind.cluster_id().into());
            cloned
                .props
                .insert("domain".into(), shared_kind.display_name().into());
            out.nodes.push(cloned);
        } else if touches_exp {
            old_to_new.insert(r.id.clone(), r.id.clone());
            let mut cloned = r.clone();
            cloned
                .props
                .insert("shared_infra_cluster".into(), shared_kind.cluster_id().into());
            out.nodes.push(cloned);
        } else {
            shared_buckets.entry(shared_kind).or_default().push(r);
        }
    }

    for (shared_kind, items) in shared_buckets {
        if items.len() == 1 {
            let r = items[0];
            old_to_new.insert(r.id.clone(), r.id.clone());
            out.nodes.push(r.clone());
        } else if items.len() >= 2 {
            let group_id = shared_kind.node_id().to_owned();
            for r in &items {
                old_to_new.insert(r.id.clone(), group_id.clone());
            }
            out.nodes.push(build_shared_infra_cluster_node(shared_kind, &items));
        }
    }

    for node in &mut out.nodes {
        if let Some(&(dbs, topics, exts)) = private_infra_counts.get(&node.id) {
            if dbs > 0 {
                node.props.insert("private_db_count".into(), dbs.to_string());
                node.props.insert("privateDbCount".into(), dbs.to_string());
            }
            if topics > 0 {
                node.props
                    .insert("private_topic_count".into(), topics.to_string());
                node.props
                    .insert("privateTopicCount".into(), topics.to_string());
            }
            if exts > 0 {
                node.props
                    .insert("private_external_count".into(), exts.to_string());
                node.props
                    .insert("privateExternalCount".into(), exts.to_string());
            }
        }
    }

    let flat_node_name: HashMap<&str, &str> = flat
        .nodes
        .iter()
        .map(|n| {
            let disp = n
                .display_name
                .as_deref()
                .filter(|s| !s.trim().is_empty())
                .unwrap_or(n.name.as_str());
            (n.id.as_str(), disp)
        })
        .collect();

    type RolledEdgeVal = (String, usize, bool, bool, Vec<String>);
    type RolledEdgeMap = BTreeMap<(String, String, String), RolledEdgeVal>;
    let mut rolled_edges: RolledEdgeMap = BTreeMap::new();
    for e in &flat.edges {
        let Some(src) = old_to_new.get(&e.source) else {
            continue;
        };
        let Some(tgt) = old_to_new.get(&e.target) else {
            continue;
        };
        if src == tgt {
            continue;
        }
        let weight = e
            .props
            .get("call_count")
            .or_else(|| e.props.get("count"))
            .or_else(|| e.props.get("callCount"))
            .and_then(|v| v.parse::<usize>().ok())
            .unwrap_or(1)
            .max(1);
        let entry = rolled_edges
            .entry((src.clone(), tgt.clone(), e.kind.clone()))
            .or_insert_with(|| {
                (
                    e.category.clone(),
                    0,
                    e.is_transitive,
                    e.is_inferred,
                    Vec::new(),
                )
            });
        entry.1 += weight;
        // Only stay transitive if all contributing edges for this key are transitive
        entry.2 = entry.2 && e.is_transitive;
        entry.3 = entry.3 && e.is_inferred;
        if entry.4.len() < MAX_SAMPLE_BUNDLED_ITEMS {
            let s_name = flat_node_name
                .get(e.source.as_str())
                .copied()
                .unwrap_or(e.source.as_str());
            let t_name = flat_node_name
                .get(e.target.as_str())
                .copied()
                .unwrap_or(e.target.as_str());
            let lbl = e
                .props
                .get("label")
                .filter(|s| !s.trim().is_empty())
                .map(String::as_str)
                .unwrap_or(e.kind.as_str());
            entry.4.push(format_bundled_item_json(
                &e.source,
                s_name,
                &e.target,
                t_name,
                lbl,
                &e.category,
                weight,
            ));
        }
    }

    for ((src, tgt, kind), (cat, count, is_transitive, is_inferred, sample_items)) in rolled_edges {
        let mut props = BTreeMap::new();
        props.insert("count".into(), count.to_string());
        props.insert("call_count".into(), count.to_string());
        props.insert("callCount".into(), count.to_string());
        props.insert("label".into(), kind.clone());
        props.insert("category".into(), cat.clone());
        if !sample_items.is_empty() {
            props.insert(
                "bundled_items_json".into(),
                format!("[{}]", sample_items.join(",")),
            );
        }
        out.edges.push(TopoEdge {
            id: format!("dom:{src}->{tgt}:{kind}"),
            source: src,
            target: tgt,
            kind,
            category: cat,
            is_transitive,
            is_inferred,
            props,
        });
    }

    out.metadata.insert("viewType".into(), "DomainMap".into());
    out.metadata.insert("clustered".into(), "true".into());
    out.metadata.insert("clusterMode".into(), "domain".into());
    out.metadata.insert("domainsMissing".into(), "false".into());
    out.metadata.insert("hasDomainsFile".into(), "true".into());
    out.metadata
        .insert("clusterCount".into(), domain_cluster_count.to_string());
    if !expanded_clusters.is_empty() {
        out.metadata
            .insert("expandedClusters".into(), expanded_clusters.join(","));
    }
    out.metadata
        .insert("rawEntityCount".into(), flat.nodes.len().to_string());
    out
}

#[allow(clippy::too_many_arguments)]
#[allow(dead_code)]
fn query_legacy_auto_domain_graph(
    store: &GraphStore,
    workspace_root: &Path,
    include_libraries: bool,
    shared_databases_only: bool,
    expanded_clusters: &[String],
    parsers: &ce_parser_sdk::ParserRegistry,
    limits: Option<crate::views::GraphSizeLimits>,
) -> Result<Value, String> {
    let (snap, raw_count, cluster_count, auto_eligible) =
        compute_live_cluster_snapshot(store, workspace_root, parsers)?;
    if auto_eligible {
        let mut g = project_clustered_graph(
            &snap,
            include_libraries,
            shared_databases_only,
            expanded_clusters,
            auto_eligible,
        );
        g.metadata.insert("clusterSource".into(), "live".into());
        return Ok(crate::views::apply_graph_size_guard(g.to_json(), limits));
    }
    let mut unclustered =
        build_flat_domain_graph_from_arch(&snap.raw_domain, include_libraries, shared_databases_only);
    populate_flat_metadata(&mut unclustered, raw_count, cluster_count, false, "live");
    Ok(crate::views::apply_graph_size_guard(
        unclustered.to_json(),
        limits,
    ))
}

/// **Query Path A (Clusters ON)**: reads materialized Layer 5 `:Cluster` nodes and top-down
/// edges directly from SQLite (`l5-graph`), falling back to live clustering only on legacy DBs
/// that contain zero L5 `:Cluster` nodes.
#[allow(clippy::too_many_arguments)]
fn query_clustered_domain_graph(
    store: &GraphStore,
    workspace_root: &Path,
    include_libraries: bool,
    shared_databases_only: bool,
    expanded_clusters: &[String],
    parsers: &ce_parser_sdk::ParserRegistry,
    l5_cluster_count: usize,
    limits: Option<crate::views::GraphSizeLimits>,
) -> Result<Value, String> {
    if l5_cluster_count > 0 {
        let graph = crate::cluster_l5_query::query_l5_clustered_graph(
            store,
            include_libraries,
            shared_databases_only,
            expanded_clusters,
            parsers,
        )?;
        return Ok(crate::views::apply_graph_size_guard(graph.to_json(), limits));
    }

    let (snap, _raw_count, _cluster_count, auto_eligible) =
        compute_live_cluster_snapshot(store, workspace_root, parsers)?;
    let mut graph = project_clustered_graph(
        &snap,
        include_libraries,
        shared_databases_only,
        expanded_clusters,
        auto_eligible,
    );
    graph.metadata.insert("clusterSource".into(), "live".into());
    Ok(crate::views::apply_graph_size_guard(graph.to_json(), limits))
}

/// **Query Path B (Clusters OFF / Flat)**: NEVER queries `:Cluster` nodes for projection and
/// NEVER runs coarsening or Leiden. Short-circuits via fast SQL count pre-flight when flat
/// entity count exceeds `limits`.
fn query_flat_domain_graph(
    store: &GraphStore,
    workspace_root: &Path,
    include_libraries: bool,
    shared_databases_only: bool,
    parsers: &ce_parser_sdk::ParserRegistry,
    l5_cluster_count: usize,
    limits: Option<crate::views::GraphSizeLimits>,
) -> Result<Value, String> {
    if !shared_databases_only
        && let Some(lim) = limits
        && lim.max_nodes > 0
    {
        let (expected_nodes, raw_count) =
            crate::cluster_l5_query::count_flat_domain_entities(store, include_libraries, parsers);
        if expected_nodes > lim.max_nodes {
            let auto_eligible =
                raw_count >= AUTO_CLUSTER_ENTITY_THRESHOLD && l5_cluster_count >= 1;
            let extra = build_flat_guard_extra_meta(raw_count, l5_cluster_count, auto_eligible);
            return Ok(crate::views::build_graph_too_large_dto(
                "DomainMap",
                Some("architecture"),
                expected_nodes,
                None,
                lim,
                extra,
            ));
        }
    }

    let raw_domain = build_domain_architecture(store, workspace_root, include_libraries)?;
    let mut unclustered =
        build_flat_domain_graph_from_arch(&raw_domain, include_libraries, shared_databases_only);
    let raw_count = count_raw_service_and_lib_entities(&raw_domain);
    let auto_eligible = raw_count >= AUTO_CLUSTER_ENTITY_THRESHOLD && l5_cluster_count >= 1;
    populate_flat_metadata(
        &mut unclustered,
        raw_count,
        l5_cluster_count,
        auto_eligible,
        "flat-direct",
    );
    Ok(crate::views::apply_graph_size_guard(
        unclustered.to_json(),
        limits,
    ))
}

fn build_flat_guard_extra_meta(
    raw_count: usize,
    cluster_count: usize,
    auto_eligible: bool,
) -> serde_json::Map<String, Value> {
    let mut extra = serde_json::Map::new();
    extra.insert("level".into(), serde_json::json!("Domain"));
    extra.insert("isClustered".into(), serde_json::json!("false"));
    extra.insert(
        "autoClusterEligible".into(),
        serde_json::json!(if auto_eligible { "true" } else { "false" }),
    );
    extra.insert("totalRawEntities".into(), serde_json::json!(raw_count.to_string()));
    extra.insert("clusterCount".into(), serde_json::json!(cluster_count.to_string()));
    extra.insert("clusterSource".into(), serde_json::json!("flat-preflight-guard"));
    extra
}

fn populate_flat_metadata(
    graph: &mut TopoGraph,
    raw_count: usize,
    cluster_count: usize,
    auto_eligible: bool,
    source: &str,
) {
    graph.metadata.insert("isClustered".into(), "false".into());
    graph.metadata.insert(
        "autoClusterEligible".into(),
        if auto_eligible { "true" } else { "false" }.into(),
    );
    graph
        .metadata
        .insert("totalRawEntities".into(), raw_count.to_string());
    graph
        .metadata
        .insert("clusterCount".into(), cluster_count.to_string());
    graph.metadata.insert("clusterSource".into(), source.into());
}

fn build_coarsened_workspace_graph(
    store: &GraphStore,
    parsers: &ce_parser_sdk::ParserRegistry,
) -> CoarsenedWorkspaceGraph {
    let empty = BTreeMap::new();
    let q_projects = "MATCH (p:Project) RETURN p.id AS id, coalesce(p.name, '') AS name, coalesce(p.path, '') AS path, coalesce(p.language, '') AS lang, coalesce(p.role, '') AS role, coalesce(p.is_library, false) AS is_lib, coalesce(p.is_test, false) AS is_test";
    let proj_rows = store
        .execute_cypher(q_projects, &empty)
        .map(|r| r.rows)
        .unwrap_or_default();

    let mut raw_projects: Vec<RawProj> = Vec::with_capacity(proj_rows.len());
    for r in proj_rows {
        let id = val_as_str(r.first());
        if id.is_empty() {
            continue;
        }
        let name = val_as_str(r.get(1));
        let norm_path = val_as_str(r.get(2))
            .replace('\\', "/")
            .trim_matches('/')
            .to_owned();
        let language = val_as_str(r.get(3));
        let role = val_as_str(r.get(4));
        let is_library = val_as_bool(r.get(5));
        let is_test = val_as_bool(r.get(6));
        raw_projects.push(RawProj {
            id,
            name,
            norm_path,
            language,
            role,
            is_library,
            is_test,
        });
    }

    if raw_projects.is_empty() {
        return CoarsenedWorkspaceGraph {
            raw_project_count: 0,
            units: Vec::new(),
            edges: Vec::new(),
        };
    }

    let mut proj_by_id: HashMap<String, RawProj> = HashMap::new();
    for p in &raw_projects {
        proj_by_id.insert(p.id.to_ascii_lowercase(), p.clone());
    }

    let q_contains =
        "MATCH (parent:Project)-[:CONTAINS]->(child:Project) RETURN parent.id AS src, child.id AS dst";
    let mut parent_by_child: HashMap<String, String> = HashMap::new();
    if let Ok(res) = store.execute_cypher(q_contains, &empty) {
        for r in res.rows {
            let pid = val_as_str(r.first());
            let cid = val_as_str(r.get(1));
            if let Some(pp) = proj_by_id.get(&pid.to_ascii_lowercase())
                && !pp.norm_path.is_empty()
                && proj_by_id.contains_key(&cid.to_ascii_lowercase())
            {
                parent_by_child.insert(cid.to_ascii_lowercase(), pp.id.clone());
            }
        }
    }

    let q_git = "MATCH (g:GitSettings) RETURN count(g) AS cnt";
    let git_repo_count: i64 = store
        .execute_cypher(q_git, &empty)
        .ok()
        .and_then(|r| r.rows.first().and_then(|row| row.first()).and_then(Value::as_i64))
        .unwrap_or(0);

    let (units, units_by_key, proj_to_unit_key, group_by_repo) =
        group_projects_into_units(&raw_projects, &parent_by_child, &proj_by_id, git_repo_count);

    let mut unit_by_norm_path: HashMap<String, String> = HashMap::new();
    let mut unit_by_proj_name: HashMap<String, String> = HashMap::new();
    for p in &raw_projects {
        if let Some(u_key) = proj_to_unit_key.get(&p.id.to_ascii_lowercase()) {
            if !p.norm_path.is_empty() {
                unit_by_norm_path
                    .entry(p.norm_path.to_ascii_lowercase())
                    .or_insert_with(|| u_key.clone());
            }
            if !p.name.is_empty() {
                unit_by_proj_name
                    .entry(p.name.to_ascii_lowercase())
                    .or_insert_with(|| u_key.clone());
            }
        }
    }

    let resolve_unit = |path_or_name: &str| -> Option<String> {
        let trimmed = path_or_name.trim();
        if trimmed.is_empty() {
            return None;
        }
        let norm = trimmed.replace('\\', "/");
        let norm = norm.trim_matches('/');
        let norm_low = norm.to_ascii_lowercase();
        if let Some(u) = unit_by_norm_path.get(&norm_low) {
            return Some(u.clone());
        }
        let mut cur = norm_low.as_str();
        while let Some(slash) = cur.rfind('/') {
            if slash == 0 {
                break;
            }
            cur = &cur[..slash];
            if let Some(u) = unit_by_norm_path.get(cur) {
                return Some(u.clone());
            }
        }
        if group_by_repo {
            let repo_key = format!("repo:{}", extract_first_segment(&norm_low));
            if let Some(u) = units_by_key.get(&repo_key) {
                return Some(u.id.clone());
            }
        }
        unit_by_proj_name.get(&norm_low).cloned()
    };

    let mut edge_weights: HashMap<(String, String), f64> = HashMap::new();
    let mut edge_reasons: HashMap<(String, String), Vec<String>> = HashMap::new();

    let mut accumulate = |from_u: Option<&str>, to_u: Option<&str>, weight: f64, reason: String| {
        let (Some(fu), Some(tu)) = (from_u, to_u) else {
            return;
        };
        if fu.is_empty() || tu.is_empty() || fu.eq_ignore_ascii_case(tu) || weight <= 0.0 {
            return;
        }
        if units_by_key
            .get(&fu.to_ascii_lowercase())
            .is_some_and(|u| u.is_test_only)
        {
            return;
        }
        let canon_from = units_by_key
            .get(&fu.to_ascii_lowercase())
            .map_or_else(|| fu.to_owned(), |u| u.id.clone());
        let canon_to = units_by_key
            .get(&tu.to_ascii_lowercase())
            .map_or_else(|| tu.to_owned(), |u| u.id.clone());
        let key = (canon_from, canon_to);
        *edge_weights.entry(key.clone()).or_insert(0.0) += weight;
        let r_list = edge_reasons.entry(key).or_default();
        if r_list.len() < 6
            && !reason.trim().is_empty()
            && !r_list.iter().any(|x| x.eq_ignore_ascii_case(&reason))
        {
            r_list.push(reason);
        }
    };

    // 1. Internal package deps
    let q_pkg = "MATCH (consumer:Project)-[:DEPENDS_ON]->(pkg:Package)<-[:PRODUCES]-(producer:Project) WHERE consumer.id <> producer.id RETURN consumer.id AS src, producer.id AS dst, coalesce(pkg.name, '') AS pkg";
    let pkg_rows = store
        .execute_cypher(q_pkg, &empty)
        .map(|r| r.rows)
        .unwrap_or_default();
    let mut pkg_consumers: HashMap<String, HashSet<String>> = HashMap::new();
    let mut unique_pkg_triples: HashSet<(String, String, String)> = HashSet::new();
    let mut seen_pkg_by_pair_name: HashSet<String> = HashSet::new();
    let mut seen_pkg_pairs: HashSet<(String, String)> = HashSet::new();

    for r in &pkg_rows {
        let sid = val_as_str(r.first()).to_ascii_lowercase();
        let did = val_as_str(r.get(1)).to_ascii_lowercase();
        if proj_by_id.get(&sid).is_some_and(|p| p.is_test) {
            continue;
        }
        let (Some(cu), Some(pu)) = (proj_to_unit_key.get(&sid), proj_to_unit_key.get(&did)) else {
            continue;
        };
        let pkg_name = val_as_str(r.get(2)).trim().to_owned();
        if pkg_name.is_empty() || cu.eq_ignore_ascii_case(pu) {
            continue;
        }
        pkg_consumers
            .entry(pkg_name.to_ascii_lowercase())
            .or_default()
            .insert(cu.to_ascii_lowercase());
        let triple = (
            cu.to_ascii_lowercase(),
            pu.to_ascii_lowercase(),
            pkg_name.to_ascii_lowercase(),
        );
        if unique_pkg_triples.insert(triple) {
            seen_pkg_by_pair_name.insert(format!(
                "{}|{}|{}",
                cu.to_ascii_lowercase(),
                pu.to_ascii_lowercase(),
                pkg_name.to_ascii_lowercase()
            ));
            seen_pkg_pairs.insert((cu.to_ascii_lowercase(), pu.to_ascii_lowercase()));
        }
    }
    for r in &pkg_rows {
        let sid = val_as_str(r.first()).to_ascii_lowercase();
        let did = val_as_str(r.get(1)).to_ascii_lowercase();
        if proj_by_id.get(&sid).is_some_and(|p| p.is_test) {
            continue;
        }
        let (Some(cu), Some(pu)) = (proj_to_unit_key.get(&sid), proj_to_unit_key.get(&did)) else {
            continue;
        };
        let pkg_name = val_as_str(r.get(2)).trim().to_owned();
        if pkg_name.is_empty() || cu.eq_ignore_ascii_case(pu) {
            continue;
        }
        let triple = (
            cu.to_ascii_lowercase(),
            pu.to_ascii_lowercase(),
            pkg_name.to_ascii_lowercase(),
        );
        if !unique_pkg_triples.remove(&triple) {
            continue;
        }
        let deg = pkg_consumers
            .get(&pkg_name.to_ascii_lowercase())
            .map_or(1, HashSet::len);
        let w = 3.0 / (2.0 + deg as f64).log2();
        accumulate(Some(cu), Some(pu), w, format!("internal_pkg:{pkg_name}"));
    }

    // 2. Direct Project -> Project DEPENDS_ON
    let q_deps = "MATCH (a:Project)-[r:DEPENDS_ON]->(b:Project) RETURN a.id AS src, b.id AS dst, coalesce(r.source_dep, '') AS dep, coalesce(r.reason, 'package_dep') AS reason";
    if let Ok(res) = store.execute_cypher(q_deps, &empty) {
        let mut seen_direct: HashSet<String> = HashSet::new();
        for r in res.rows {
            let sid = val_as_str(r.first()).to_ascii_lowercase();
            let did = val_as_str(r.get(1)).to_ascii_lowercase();
            let (Some(sp), Some(dp)) = (proj_by_id.get(&sid), proj_by_id.get(&did)) else {
                continue;
            };
            if sp.is_test {
                continue;
            }
            let (Some(uf), Some(ut)) = (proj_to_unit_key.get(&sid), proj_to_unit_key.get(&did))
            else {
                continue;
            };
            if uf.eq_ignore_ascii_case(ut) {
                continue;
            }
            let dep_label = val_as_str(r.get(2)).trim().to_owned();
            let rsn = val_as_str(r.get(3)).trim().to_owned();
            if rsn.eq_ignore_ascii_case("package_dep") {
                let by_name_key = format!(
                    "{}|{}|{}",
                    uf.to_ascii_lowercase(),
                    ut.to_ascii_lowercase(),
                    dep_label.to_ascii_lowercase()
                );
                if (!dep_label.is_empty() && seen_pkg_by_pair_name.contains(&by_name_key))
                    || seen_pkg_pairs.contains(&(uf.to_ascii_lowercase(), ut.to_ascii_lowercase()))
                {
                    continue;
                }
            }
            let reason_text = if !dep_label.is_empty() {
                format!("{rsn}:{dep_label}")
            } else {
                format!("{rsn}:{}", dp.name)
            };
            let dedup = format!("{uf}|{ut}|{reason_text}").to_ascii_lowercase();
            if seen_direct.insert(dedup) {
                accumulate(Some(uf), Some(ut), 3.0, reason_text);
            }
        }
    }

    // 3. Verified runtime SERVICE_CALL edges
    let q_svc = "MATCH (a)-[r:SERVICE_CALL]->(b) WHERE (a:Project OR a:Workload) AND (b:Project OR b:Workload) RETURN a.id AS src, b.id AS dst, coalesce(r.matched_endpoint, r.url, '') AS route, coalesce(a.path, '') AS path, coalesce(b.path, '') AS dep";
    if let Ok(res) = store.execute_cypher(q_svc, &empty) {
        let mut seen_svc: HashSet<String> = HashSet::new();
        for r in res.rows {
            let sid = val_as_str(r.first()).to_ascii_lowercase();
            let did = val_as_str(r.get(1)).to_ascii_lowercase();
            if proj_by_id.get(&sid).is_some_and(|p| p.is_test) {
                continue;
            }
            if let Some(dp) = proj_by_id.get(&did)
                && (dp.is_library
                    || dp.is_test
                    || is_non_callable_language(&dp.language, &dp.role, parsers))
            {
                continue;
            }
            let uf = proj_to_unit_key
                .get(&sid)
                .cloned()
                .or_else(|| resolve_unit(&val_as_str(r.get(3))));
            let ut = proj_to_unit_key
                .get(&did)
                .cloned()
                .or_else(|| resolve_unit(&val_as_str(r.get(4))));
            let (Some(uf), Some(ut)) = (uf, ut) else {
                continue;
            };
            if uf.eq_ignore_ascii_case(&ut) {
                continue;
            }
            if let Some(tu) = units_by_key.get(&ut.to_ascii_lowercase())
                && (tu.is_library_only
                    || tu.is_test_only
                    || is_non_callable_language(&tu.primary_language, "", parsers))
            {
                continue;
            }
            let route = val_as_str(r.get(2)).trim().to_owned();
            let label = if !route.is_empty() {
                format!("service_call:{route}")
            } else {
                "service_call".to_owned()
            };
            let dedup = format!("{uf}|{ut}|{label}").to_ascii_lowercase();
            if seen_svc.insert(dedup) {
                accumulate(Some(&uf), Some(&ut), 2.5, label);
            }
        }
    }

    // 4. Shared Topics
    let q_pubs = "MATCH (w)-[:PUBLISHES_TO]->(t:Topic) WHERE w:Project OR w:Workload OR w:Module RETURN coalesce(w.path, w.name, '') AS path, coalesce(t.name, '') AS topic";
    let q_subs = "MATCH (w)-[:SUBSCRIBES_TO|TRIGGERS]-(t:Topic) WHERE (w:Project OR w:Workload OR w:Module) RETURN coalesce(w.path, w.name, '') AS path, coalesce(t.name, '') AS topic";
    let group_topic_units = |query: &str| -> Vec<(String, Vec<String>)> {
        let mut order: Vec<String> = Vec::new();
        let mut map: HashMap<String, (String, Vec<String>)> = HashMap::new();
        if let Ok(res) = store.execute_cypher(query, &empty) {
            for r in res.rows {
                let p = val_as_str(r.first());
                let top = val_as_str(r.get(1)).trim().to_owned();
                if top.is_empty()
                    || IGNORED_GENERIC_TOPICS
                        .iter()
                        .any(|ig| ig.eq_ignore_ascii_case(&top))
                {
                    continue;
                }
                let Some(u) = resolve_unit(&p) else {
                    continue;
                };
                let t_low = top.to_ascii_lowercase();
                let entry = map.entry(t_low.clone()).or_insert_with(|| {
                    order.push(t_low);
                    (top, Vec::new())
                });
                if !entry.1.iter().any(|x| x.eq_ignore_ascii_case(&u)) {
                    entry.1.push(u);
                }
            }
        }
        order
            .into_iter()
            .filter_map(|k| map.remove(&k))
            .collect()
    };

    let pubs = group_topic_units(q_pubs);
    let subs_vec = group_topic_units(q_subs);
    let mut subs_map: HashMap<String, Vec<String>> = HashMap::new();
    for (t, list) in subs_vec {
        subs_map.insert(t.to_ascii_lowercase(), list);
    }
    for (topic, pub_list) in pubs {
        let Some(sub_list) = subs_map.get(&topic.to_ascii_lowercase()) else {
            continue;
        };
        let mut union_set: HashSet<String> = pub_list
            .iter()
            .map(|s| s.to_ascii_lowercase())
            .collect();
        for s in sub_list {
            union_set.insert(s.to_ascii_lowercase());
        }
        let total = union_set.len();
        if total < 2 {
            continue;
        }
        let w = 2.5 / (2.0 + total as f64).log2();
        for pu in &pub_list {
            for su in sub_list {
                if !pu.eq_ignore_ascii_case(su) {
                    accumulate(Some(su), Some(pu), w, format!("shared_topic:{topic}"));
                }
            }
        }
    }

    // 5. Shared Tables
    let q_tbl = "MATCH (n)-[r:READS_FROM|WRITES_TO|USES_DB]->(t:Table) RETURN coalesce(n.file_path, n.path, '') AS path, coalesce(t.name, '') AS tbl, coalesce(t.schema, '') AS sch, coalesce(t.id, '') AS tid, type(r) AS rel";
    if let Ok(res) = store.execute_cypher(q_tbl, &empty) {
        let mut tbl_order: Vec<String> = Vec::new();
        let mut by_tbl: HashMap<String, (String, Vec<String>, Vec<String>)> = HashMap::new();
        for r in res.rows {
            let p = val_as_str(r.first());
            let raw_tbl = val_as_str(r.get(1));
            if raw_tbl.trim().is_empty() || raw_tbl.contains(['\n', '\r', '\t']) {
                continue;
            }
            let raw_sch = val_as_str(r.get(2)).trim().to_owned();
            let raw_tid = val_as_str(r.get(3)).trim().to_owned();
            let Some((group_key, disp_label)) =
                try_normalize_shared_table_key(&raw_tbl, &raw_sch, &raw_tid)
            else {
                continue;
            };
            let Some(u) = resolve_unit(&p) else {
                continue;
            };
            let rel = val_as_str(r.get(4));
            let gk_low = group_key.to_ascii_lowercase();
            let entry = by_tbl.entry(gk_low.clone()).or_insert_with(|| {
                tbl_order.push(gk_low);
                (disp_label, Vec::new(), Vec::new())
            });
            if rel.eq_ignore_ascii_case("WRITES_TO") {
                if !entry.1.iter().any(|x| x.eq_ignore_ascii_case(&u)) {
                    entry.1.push(u);
                }
            } else if !entry.2.iter().any(|x| x.eq_ignore_ascii_case(&u)) {
                entry.2.push(u);
            }
        }

        for gk in tbl_order {
            let Some((disp_label, writers, readers)) = by_tbl.remove(&gk) else {
                continue;
            };
            if writers.is_empty() {
                continue;
            }
            let mut all_units = writers.clone();
            for rd in readers {
                if !all_units.iter().any(|x| x.eq_ignore_ascii_case(&rd)) {
                    all_units.push(rd);
                }
            }
            if !(2..=5).contains(&all_units.len()) {
                continue;
            }
            let w = 1.0 / (2.0 + all_units.len() as f64).log2();
            let mut seen_pairs: HashSet<String> = HashSet::new();
            for writer in &writers {
                for other in &all_units {
                    if writer.eq_ignore_ascii_case(other) {
                        continue;
                    }
                    let w_low = writer.to_ascii_lowercase();
                    let o_low = other.to_ascii_lowercase();
                    let pair_key = if w_low < o_low {
                        format!("{w_low}|{o_low}")
                    } else {
                        format!("{o_low}|{w_low}")
                    };
                    if seen_pairs.insert(pair_key) {
                        accumulate(
                            Some(writer),
                            Some(other),
                            w,
                            format!("shared_table:{disp_label}"),
                        );
                    }
                }
            }
        }
    }

    let mut edges: Vec<SubgraphWeightedEdge> = edge_weights
        .into_iter()
        .map(|((from_id, to_id), w)| {
            let mut rs = edge_reasons
                .remove(&(from_id.clone(), to_id.clone()))
                .unwrap_or_default();
            rs.sort();
            SubgraphWeightedEdge {
                from_unit_id: from_id,
                to_unit_id: to_id,
                weight: (w * 10_000.0).round() / 10_000.0,
                reasons: rs,
            }
        })
        .collect();
    edges.sort_by(|a, b| {
        b.weight
            .total_cmp(&a.weight)
            .then_with(|| a.from_unit_id.cmp(&b.from_unit_id))
            .then_with(|| a.to_unit_id.cmp(&b.to_unit_id))
    });

    CoarsenedWorkspaceGraph {
        raw_project_count: raw_projects.len(),
        units,
        edges,
    }
}

fn group_projects_into_units(
    raw_projects: &[RawProj],
    parent_by_child: &HashMap<String, String>,
    proj_by_id: &HashMap<String, RawProj>,
    git_repo_count: i64,
) -> (
    Vec<SubgraphUnit>,
    HashMap<String, SubgraphUnit>,
    HashMap<String, String>,
    bool,
) {
    let mut distinct_top_folders: HashSet<String> = HashSet::new();
    for p in raw_projects {
        let seg = extract_first_segment(&p.norm_path);
        if !seg.is_empty() && !is_monorepo_bucket_folder(seg) {
            distinct_top_folders.insert(seg.to_ascii_lowercase());
        }
    }
    let group_by_repo = match git_repo_count {
        1 => false,
        n if n >= 2 => true,
        _ => distinct_top_folders.len() >= 2,
    };

    let resolve_root = |start: &RawProj| -> RawProj {
        let mut curr = start.clone();
        let mut visited: HashSet<String> = HashSet::new();
        visited.insert(curr.id.to_ascii_lowercase());
        while let Some(pid) = parent_by_child.get(&curr.id.to_ascii_lowercase()) {
            let p_low = pid.to_ascii_lowercase();
            if !visited.insert(p_low.clone()) {
                break;
            }
            if let Some(pp) = proj_by_id.get(&p_low)
                && !pp.norm_path.is_empty()
            {
                curr = pp.clone();
            } else {
                break;
            }
        }
        curr
    };

    let slice_stem_counts: Option<HashMap<String, usize>> =
        if !group_by_repo && raw_projects.len() >= MIN_PROJECTS_FOR_SLICE_COARSENING {
            let mut seen_roots: HashSet<String> = HashSet::new();
            let mut counts: HashMap<String, usize> = HashMap::new();
            for p in raw_projects {
                let root = resolve_root(p);
                if root.is_test || !seen_roots.insert(root.id.to_ascii_lowercase()) {
                    continue;
                }
                if let Some((stem_low, _)) = try_extract_slice_stem(&root.name) {
                    *counts.entry(stem_low).or_insert(0) += 1;
                }
            }
            Some(counts)
        } else {
            None
        };

    let mut proj_to_unit_key: HashMap<String, String> = HashMap::new();
    let mut unit_members: HashMap<String, (String, Vec<RawProj>)> = HashMap::new();

    for p in raw_projects {
        let root = resolve_root(p);
        let top_seg = extract_first_segment(&root.norm_path);
        let unit_key = if group_by_repo && !top_seg.is_empty() && !is_monorepo_bucket_folder(top_seg) {
            format!("repo:{}", top_seg.to_ascii_lowercase())
        } else if let Some(ref counts) = slice_stem_counts
            && !root.is_test
            && let Some((stem_low, stem_orig)) = try_extract_slice_stem(&root.name)
            && counts.get(&stem_low).copied().unwrap_or(0) >= 2
        {
            format!("slice:{stem_orig}")
        } else {
            format!("proj:{}", root.id)
        };

        let key_low = unit_key.to_ascii_lowercase();
        let entry = unit_members
            .entry(key_low)
            .or_insert_with(|| (unit_key.clone(), Vec::new()));
        let canonical_key = entry.0.clone();
        entry.1.push(p.clone());
        proj_to_unit_key.insert(p.id.to_ascii_lowercase(), canonical_key);
    }

    let mut sorted_entries: Vec<(String, Vec<RawProj>)> = unit_members.into_values().collect();
    sorted_entries.sort_by_key(|(k, _)| k.to_ascii_lowercase());

    let mut units = Vec::with_capacity(sorted_entries.len());
    let mut units_by_key = HashMap::with_capacity(sorted_entries.len());
    for (u_key, members) in sorted_entries {
        let unit = build_unit_from_members(&u_key, &members);
        units_by_key.insert(u_key.to_ascii_lowercase(), unit.clone());
        units.push(unit);
    }

    (units, units_by_key, proj_to_unit_key, group_by_repo)
}

fn build_unit_from_members(unit_key: &str, members: &[RawProj]) -> SubgraphUnit {
    let non_test: Vec<&RawProj> = members.iter().filter(|m| !m.is_test).collect();
    let effective: Vec<&RawProj> = if !non_test.is_empty() {
        non_test.clone()
    } else {
        members.iter().collect()
    };

    let mut lang_counts: HashMap<String, usize> = HashMap::new();
    let mut lang_order: Vec<String> = Vec::new();
    for m in &effective {
        let l = m.language.trim().to_ascii_lowercase();
        if !l.is_empty() {
            let e = lang_counts.entry(l.clone()).or_insert(0);
            if *e == 0 {
                lang_order.push(l);
            }
            *e += 1;
        }
    }
    let primary_language = lang_order
        .iter()
        .max_by_key(|l| lang_counts.get(*l).copied().unwrap_or(0))
        .cloned()
        .unwrap_or_else(|| "unknown".into());

    let mut languages = lang_order;
    languages.sort_by_key(|s| s.to_ascii_lowercase());

    let (name, root_path) = if unit_key.starts_with("repo:") {
        let rf = extract_first_segment(&members[0].norm_path).to_owned();
        (rf.clone(), rf)
    } else if let Some(stem) = unit_key.strip_prefix("slice:") {
        let shortest = members
            .iter()
            .min_by_key(|m| m.norm_path.len())
            .unwrap_or(&members[0]);
        let rp = match shortest.norm_path.rfind('/') {
            Some(pos) if pos > 0 => shortest.norm_path[..pos].to_owned(),
            _ => shortest.norm_path.clone(),
        };
        (stem.to_owned(), rp)
    } else {
        let shortest = members
            .iter()
            .min_by_key(|m| m.norm_path.len())
            .unwrap_or(&members[0]);
        (shortest.name.clone(), shortest.norm_path.clone())
    };

    let mut member_projects: Vec<String> = Vec::new();
    for m in members {
        if !member_projects
            .iter()
            .any(|x| x.eq_ignore_ascii_case(&m.name))
        {
            member_projects.push(m.name.clone());
        }
    }
    member_projects.sort_by_key(|s| s.to_ascii_lowercase());

    let is_library_only = !non_test.is_empty()
        && non_test
            .iter()
            .all(|m| m.is_library || m.role.eq_ignore_ascii_case("Library"));
    let is_test_only = non_test.is_empty();

    SubgraphUnit {
        id: unit_key.to_owned(),
        name,
        root_path,
        primary_language,
        languages,
        member_project_count: members.len(),
        member_projects,
        is_library_only,
        is_test_only,
    }
}

fn collect_entrypoint_unit_ids(
    raw_domain: &DomainArchitecture,
    units: &[SubgraphUnit],
) -> HashSet<String> {
    let mut proj_name_to_unit: HashMap<String, String> = HashMap::new();
    let mut root_path_to_unit: Vec<(String, String)> = Vec::new();
    for u in units {
        proj_name_to_unit
            .entry(u.name.to_ascii_lowercase())
            .or_insert_with(|| u.id.to_ascii_lowercase());
        if !u.root_path.is_empty() {
            root_path_to_unit.push((
                u.root_path.replace('\\', "/").trim_matches('/').to_owned(),
                u.id.to_ascii_lowercase(),
            ));
        }
        for mp in &u.member_projects {
            proj_name_to_unit
                .entry(mp.to_ascii_lowercase())
                .or_insert_with(|| u.id.to_ascii_lowercase());
        }
    }
    root_path_to_unit.sort_by_key(|a| std::cmp::Reverse(a.0.len()));

    let mut entrypoints = HashSet::new();
    for entity in &raw_domain.nodes {
        if !matches!(entity.kind.as_str(), "App" | "Ingress" | "CliTool") {
            continue;
        }
        if let Some(uid) = match_entity_owner(entity, &proj_name_to_unit, &root_path_to_unit) {
            entrypoints.insert(uid.to_ascii_lowercase());
        }
    }
    entrypoints
}

fn detect_structural_twin_pools(
    candidates: &[SubgraphUnit],
    edges: &[SubgraphWeightedEdge],
    idf: &HashMap<String, f64>,
    unit_by_id: &HashMap<String, &SubgraphUnit>,
) -> (Vec<(String, Vec<SubgraphUnit>)>, Vec<SubgraphUnit>) {
    let mut signatures: HashMap<String, HashSet<String>> = HashMap::new();
    for e in edges {
        let f_low = e.from_unit_id.to_ascii_lowercase();
        let t_low = e.to_unit_id.to_ascii_lowercase();
        if f_low == t_low {
            continue;
        }
        signatures
            .entry(f_low.clone())
            .or_default()
            .insert(format!("out:{t_low}"));
        signatures
            .entry(t_low)
            .or_default()
            .insert(format!("in:{f_low}"));
    }

    let mut eligible: Vec<&SubgraphUnit> = candidates
        .iter()
        .filter(|u| {
            if u.is_library_only {
                return false;
            }
            let deg = signatures
                .get(&u.id.to_ascii_lowercase())
                .map_or(0, HashSet::len);
            (1..=STRUCTURAL_TWIN_MAX_DEGREE).contains(&deg)
        })
        .collect();
    eligible.sort_by(|a, b| {
        let da = signatures
            .get(&a.id.to_ascii_lowercase())
            .map_or(0, HashSet::len);
        let db = signatures
            .get(&b.id.to_ascii_lowercase())
            .map_or(0, HashSet::len);
        db.cmp(&da)
            .then_with(|| a.name.to_ascii_lowercase().cmp(&b.name.to_ascii_lowercase()))
    });

    let mut assigned: HashSet<String> = HashSet::new();
    let mut raw_pools: Vec<Vec<SubgraphUnit>> = Vec::new();

    for &seed in &eligible {
        let seed_low = seed.id.to_ascii_lowercase();
        if assigned.contains(&seed_low) {
            continue;
        }
        let Some(seed_sig) = signatures.get(&seed_low) else {
            continue;
        };
        let mut group: Vec<SubgraphUnit> = vec![seed.clone()];
        for &other in &eligible {
            let other_low = other.id.to_ascii_lowercase();
            if other_low == seed_low || assigned.contains(&other_low) {
                continue;
            }
            let Some(other_sig) = signatures.get(&other_low) else {
                continue;
            };
            let inter = seed_sig.intersection(other_sig).count();
            if inter == 0 {
                continue;
            }
            let union = seed_sig.len() + other_sig.len() - inter;
            let jaccard = (inter as f64) / (union as f64);
            if jaccard >= STRUCTURAL_TWIN_JACCARD_MIN {
                group.push(other.clone());
            }
        }
        if group.len() >= STRUCTURAL_TWIN_MIN_GROUP {
            for m in &group {
                assigned.insert(m.id.to_ascii_lowercase());
            }
            raw_pools.push(group);
        }
    }

    let pools: Vec<(String, Vec<SubgraphUnit>)> = raw_pools
        .into_iter()
        .map(|members| {
            let label = synthesize_twin_pool_label(&members, idf, edges, unit_by_id);
            (label, members)
        })
        .collect();

    let remaining: Vec<SubgraphUnit> = candidates
        .iter()
        .filter(|u| !assigned.contains(&u.id.to_ascii_lowercase()))
        .cloned()
        .collect();

    (pools, remaining)
}

fn partition_clusters(
    graph: &CoarsenedWorkspaceGraph,
    raw_domain: &DomainArchitecture,
    workspace_root: &Path,
    resolution: f64,
    hub_threshold: f64,
) -> PartitionResult {
    let units: Vec<SubgraphUnit> = graph
        .units
        .iter()
        .filter(|u| !u.is_test_only)
        .cloned()
        .collect();
    if units.is_empty() {
        return PartitionResult {
            shared_libraries: None,
            clusters: Vec::new(),
            standalone_units: Vec::new(),
        };
    }

    let workspace_idf = build_workspace_idf(&units);
    let unit_by_id: HashMap<String, &SubgraphUnit> = units
        .iter()
        .map(|u| (u.id.to_ascii_lowercase(), u))
        .collect();
    let entrypoint_unit_ids = collect_entrypoint_unit_ids(raw_domain, &units);

    let (manual_assignments, custom_display) = load_manual_cluster_config(workspace_root, &units);
    let auto_units: Vec<SubgraphUnit> = if manual_assignments.is_empty() {
        units.clone()
    } else {
        units
            .iter()
            .filter(|u| !manual_assignments.contains_key(&u.id.to_ascii_lowercase()))
            .cloned()
            .collect()
    };

    // 1. Identify platform hubs (libraries vs non-library hubs)
    let mut inbound_callers: HashMap<String, HashSet<String>> = HashMap::new();
    for e in &graph.edges {
        if !e.from_unit_id.eq_ignore_ascii_case(&e.to_unit_id) {
            inbound_callers
                .entry(e.to_unit_id.to_ascii_lowercase())
                .or_default()
                .insert(e.from_unit_id.to_ascii_lowercase());
        }
    }
    let mut platform_hub_ids: HashSet<String> = HashSet::new();
    if auto_units.len() >= 5 && hub_threshold > 0.0 {
        let min_in = ((hub_threshold * auto_units.len() as f64).ceil() as usize).max(3);
        for u in &auto_units {
            let in_deg = inbound_callers
                .get(&u.id.to_ascii_lowercase())
                .map_or(0, HashSet::len);
            if in_deg >= min_in
                && ((in_deg as f64) > hub_threshold * (auto_units.len() as f64)
                    || (u.is_library_only && in_deg >= min_in))
            {
                platform_hub_ids.insert(u.id.to_ascii_lowercase());
            }
        }
    }

    // Separate entrypoints so they are never wrapped in auto-clusters.
    let mut preserved_entrypoints: Vec<SubgraphUnit> = Vec::new();
    let non_hub_non_entry_units: Vec<SubgraphUnit> = auto_units
        .iter()
        .filter_map(|u| {
            let low = u.id.to_ascii_lowercase();
            if platform_hub_ids.contains(&low) {
                return None;
            }
            if entrypoint_unit_ids.contains(&low) {
                preserved_entrypoints.push(u.clone());
                return None;
            }
            Some(u.clone())
        })
        .collect();

    // 2. Purely topological Structural Twins collapse (Jaccard >= 0.65 on neighbor signatures)
    let (mut structural_twin_pools, core_after_twins) = detect_structural_twin_pools(
        &non_hub_non_entry_units,
        &graph.edges,
        &workspace_idf,
        &unit_by_id,
    );
    let had_twin_reduction = !structural_twin_pools.is_empty();

    // 3. Detect non-hub Leiden communities only if remaining core still needs clustering
    let mut raw_standalones: Vec<SubgraphUnit> = Vec::new();
    let mut raw_clusters: Vec<Vec<SubgraphUnit>> = Vec::new();

    let run_leiden = !had_twin_reduction || core_after_twins.len() > LEIDEN_CORE_THRESHOLD;
    if run_leiden {
        let mut idx_by_id: HashMap<String, usize> = HashMap::new();
        for (i, u) in core_after_twins.iter().enumerate() {
            idx_by_id.insert(u.id.to_ascii_lowercase(), i);
        }
        let mut pruned_edges: Vec<(usize, usize, f64)> = Vec::new();
        for e in &graph.edges {
            if let (Some(&ui), Some(&vi)) = (
                idx_by_id.get(&e.from_unit_id.to_ascii_lowercase()),
                idx_by_id.get(&e.to_unit_id.to_ascii_lowercase()),
            ) {
                pruned_edges.push((ui, vi, e.weight));
            }
        }

        let wccs = find_weakly_connected_components(core_after_twins.len(), &pruned_edges);
        for comp in wccs {
            if comp.len() == 1 {
                raw_standalones.push(core_after_twins[comp[0]].clone());
                continue;
            }
            let mut local_idx: HashMap<usize, usize> = HashMap::with_capacity(comp.len());
            for (i, &g_idx) in comp.iter().enumerate() {
                local_idx.insert(g_idx, i);
            }
            let comp_edges: Vec<(usize, usize, f64)> = pruned_edges
                .iter()
                .filter_map(|&(u, v, w)| Some((*local_idx.get(&u)?, *local_idx.get(&v)?, w)))
                .collect();
            let comm = detect_leiden_communities(comp.len(), &comp_edges, resolution);
            let mut grouped_order: Vec<usize> = Vec::new();
            let mut grouped: HashMap<usize, Vec<SubgraphUnit>> = HashMap::new();
            for (i, &cid) in comm.iter().enumerate() {
                let list = grouped.entry(cid).or_insert_with(|| {
                    grouped_order.push(cid);
                    Vec::new()
                });
                list.push(core_after_twins[comp[i]].clone());
            }
            for cid in grouped_order {
                if let Some(grp) = grouped.remove(&cid) {
                    if grp.len() <= 1 {
                        raw_standalones.extend(grp);
                    } else {
                        raw_clusters.push(grp);
                    }
                }
            }
        }
    } else {
        raw_standalones.extend(core_after_twins);
    }

    let merged_raw = merge_split_sibling_clusters(raw_clusters, &graph.edges, &workspace_idf);
    let (service_clusters_raw, mut fan_out_pools, shared_lib_members, mut remaining_standalones) =
        classify_standalones_and_libraries(
            &units,
            merged_raw,
            &raw_standalones,
            &platform_hub_ids,
            &graph.edges,
            &workspace_idf,
        );
    fan_out_pools.append(&mut structural_twin_pools);
    remaining_standalones.extend(preserved_entrypoints);

    // Never wrap auto-detected singletons (count == 1) into cluster hexagons.
    let mut service_clusters: Vec<Vec<SubgraphUnit>> = Vec::new();
    for cl in service_clusters_raw {
        if cl.len() <= 1 {
            remaining_standalones.extend(cl);
        } else {
            service_clusters.push(cl);
        }
    }

    let mut used_ids: HashSet<String> = HashSet::new();
    used_ids.insert(SHARED_LIBS_CLUSTER_ID.to_owned());
    let mut final_clusters: Vec<ClusterDto> = Vec::new();

    if !manual_assignments.is_empty() {
        let mut manual_buckets: HashMap<String, (String, Vec<SubgraphUnit>)> = HashMap::new();
        for u in &units {
            if let Some(cname) = manual_assignments.get(&u.id.to_ascii_lowercase()) {
                let entry = manual_buckets
                    .entry(cname.to_ascii_lowercase())
                    .or_insert_with(|| (cname.clone(), Vec::new()));
                entry.1.push(u.clone());
            }
        }
        let mut buckets: Vec<(String, Vec<SubgraphUnit>)> = manual_buckets.into_values().collect();
        buckets.sort_by(|a, b| {
            b.1.len()
                .cmp(&a.1.len())
                .then_with(|| a.0.to_ascii_lowercase().cmp(&b.0.to_ascii_lowercase()))
        });
        for (cname, mut members) in buckets {
            members.sort_by_key(|m| m.name.to_ascii_lowercase());
            let uid = ensure_unique_name(&cname.to_ascii_lowercase(), &mut used_ids);
            let disp = custom_display
                .get(&cname.to_ascii_lowercase())
                .cloned()
                .unwrap_or_else(|| format_cluster_display_name(&cname));
            final_clusters.push(create_cluster_dto(
                &uid,
                &cname,
                &disp,
                ClusterKind::ManualCluster,
                members,
            ));
        }
    }

    service_clusters.sort_by(|a, b| {
        b.len()
            .cmp(&a.len())
            .then_with(|| a[0].name.to_ascii_lowercase().cmp(&b[0].name.to_ascii_lowercase()))
    });
    for mut members in service_clusters {
        members.sort_by_key(|m| m.name.to_ascii_lowercase());
        let raw_label = synthesize_cluster_label(&members, &workspace_idf, &graph.edges);
        let uid = ensure_unique_name(&raw_label, &mut used_ids);
        let disp = custom_display
            .get(&uid.to_ascii_lowercase())
            .cloned()
            .unwrap_or_else(|| format_cluster_display_name(&uid));
        final_clusters.push(create_cluster_dto(
            &uid,
            &uid,
            &disp,
            ClusterKind::ServiceCluster,
            members,
        ));
    }

    fan_out_pools.sort_by(|a, b| {
        b.1.len()
            .cmp(&a.1.len())
            .then_with(|| a.0.to_ascii_lowercase().cmp(&b.0.to_ascii_lowercase()))
    });
    for (stem, mut members) in fan_out_pools {
        members.sort_by_key(|m| m.name.to_ascii_lowercase());
        let uid = ensure_unique_name(&stem, &mut used_ids);
        let disp = custom_display
            .get(&uid.to_ascii_lowercase())
            .cloned()
            .unwrap_or_else(|| format_cluster_display_name(&uid));
        final_clusters.push(create_cluster_dto(
            &uid,
            &uid,
            &disp,
            ClusterKind::FanOutPool,
            members,
        ));
    }

    let shared_libraries = if !shared_lib_members.is_empty() {
        let mut ordered = shared_lib_members;
        ordered.sort_by_key(|u| u.name.to_ascii_lowercase());
        let disp = custom_display
            .get(SHARED_LIBS_CLUSTER_ID)
            .cloned()
            .unwrap_or_else(|| SHARED_LIBS_DISPLAY_NAME.into());
        Some(create_cluster_dto(
            SHARED_LIBS_CLUSTER_ID,
            SHARED_LIBS_CLUSTER_ID,
            &disp,
            ClusterKind::SharedLibraries,
            ordered,
        ))
    } else {
        None
    };

    let mut standalone_units = remaining_standalones;
    standalone_units.sort_by_key(|u| u.name.to_ascii_lowercase());

    PartitionResult {
        shared_libraries,
        clusters: final_clusters,
        standalone_units,
    }
}

fn merge_split_sibling_clusters(
    raw_clusters: Vec<Vec<SubgraphUnit>>,
    edges: &[SubgraphWeightedEdge],
    idf: &HashMap<String, f64>,
) -> Vec<Vec<SubgraphUnit>> {
    if raw_clusters.len() <= 1 {
        return raw_clusters;
    }
    let base_labels: Vec<String> = raw_clusters
        .iter()
        .map(|c| synthesize_cluster_label(c, idf, edges))
        .collect();
    let mut unit_cluster_idx: HashMap<String, usize> = HashMap::new();
    for (i, cl) in raw_clusters.iter().enumerate() {
        for u in cl {
            unit_cluster_idx.insert(u.id.to_ascii_lowercase(), i);
        }
    }
    let mut parent: Vec<usize> = (0..raw_clusters.len()).collect();
    let find = |p: &mut [usize], mut x: usize| -> usize {
        while p[x] != x {
            p[x] = p[p[x]];
            x = p[x];
        }
        x
    };
    for e in edges {
        if let (Some(&ca), Some(&cb)) = (
            unit_cluster_idx.get(&e.from_unit_id.to_ascii_lowercase()),
            unit_cluster_idx.get(&e.to_unit_id.to_ascii_lowercase()),
        ) && ca != cb
            && base_labels[ca].eq_ignore_ascii_case(&base_labels[cb])
        {
            let ra = find(&mut parent, ca);
            let rb = find(&mut parent, cb);
            if ra != rb {
                if ra < rb {
                    parent[rb] = ra;
                } else {
                    parent[ra] = rb;
                }
            }
        }
    }
    let mut slot_by_root: Vec<Option<usize>> = vec![None; raw_clusters.len()];
    let mut merged: Vec<Vec<SubgraphUnit>> = Vec::new();
    for (i, cl) in raw_clusters.into_iter().enumerate() {
        let mut root = i;
        while parent[root] != root {
            root = parent[root];
        }
        let slot = match slot_by_root[root] {
            Some(s) => s,
            None => {
                let s = merged.len();
                slot_by_root[root] = Some(s);
                merged.push(Vec::new());
                s
            }
        };
        merged[slot].extend(cl);
    }
    merged
}

#[allow(clippy::type_complexity)]
fn classify_standalones_and_libraries(
    all_units: &[SubgraphUnit],
    mut service_clusters: Vec<Vec<SubgraphUnit>>,
    raw_standalones: &[SubgraphUnit],
    platform_hub_ids: &HashSet<String>,
    edges: &[SubgraphWeightedEdge],
    idf: &HashMap<String, f64>,
) -> (
    Vec<Vec<SubgraphUnit>>,
    Vec<(String, Vec<SubgraphUnit>)>,
    Vec<SubgraphUnit>,
    Vec<SubgraphUnit>,
) {
    let mut shared_libs: Vec<SubgraphUnit> = Vec::new();
    let mut non_lib_hubs: Vec<SubgraphUnit> = Vec::new();
    for u in all_units {
        if !platform_hub_ids.contains(&u.id.to_ascii_lowercase()) {
            continue;
        }
        if u.is_library_only {
            shared_libs.push(u.clone());
        } else {
            non_lib_hubs.push(u.clone());
        }
    }

    let mut cluster_idx_by_stem: HashMap<String, usize> = HashMap::new();
    for (idx, cl) in service_clusters.iter().enumerate() {
        let lbl = synthesize_cluster_label(cl, idf, edges);
        if lbl.contains('-') {
            cluster_idx_by_stem
                .entry(lbl.to_ascii_lowercase())
                .or_insert(idx);
        }
    }

    let mut unit_hub_neighbors: HashSet<String> = HashSet::new();
    let mut inbound_count: HashMap<String, usize> = HashMap::new();
    for e in edges {
        let f_low = e.from_unit_id.to_ascii_lowercase();
        let t_low = e.to_unit_id.to_ascii_lowercase();
        if f_low != t_low {
            *inbound_count.entry(t_low.clone()).or_insert(0) += 1;
        }
        if platform_hub_ids.contains(&t_low) {
            unit_hub_neighbors.insert(f_low);
        }
    }

    let mut ungrouped: Vec<SubgraphUnit> = Vec::new();
    for hub_unit in non_lib_hubs {
        let (stem, _) = extract_unit_stem(&hub_unit.name);
        if !stem.is_empty()
            && let Some(&c_idx) = cluster_idx_by_stem.get(&stem.to_ascii_lowercase())
        {
            service_clusters[c_idx].push(hub_unit);
        } else {
            // Keep standalone non-library platform hubs as first-class visible nodes instead of (1) clusters.
            ungrouped.push(hub_unit);
        }
    }

    let mut twin_order: Vec<String> = Vec::new();
    let mut twins_by_stem: HashMap<String, (String, bool, Vec<SubgraphUnit>)> = HashMap::new();

    for su in raw_standalones {
        let su_low = su.id.to_ascii_lowercase();
        if su.is_library_only && inbound_count.get(&su_low).copied().unwrap_or(0) > 0 {
            shared_libs.push(su.clone());
            continue;
        }
        let (stem, is_conn) = extract_unit_stem(&su.name);
        if !stem.is_empty()
            && !is_conn
            && let Some(&c_idx) = cluster_idx_by_stem.get(&stem.to_ascii_lowercase())
            && unit_hub_neighbors.contains(&su_low)
        {
            service_clusters[c_idx].push(su.clone());
            continue;
        }
        if !stem.is_empty() {
            let s_low = stem.to_ascii_lowercase();
            let bucket = twins_by_stem.entry(s_low.clone()).or_insert_with(|| {
                twin_order.push(s_low);
                (stem, is_conn, Vec::new())
            });
            if is_conn {
                bucket.1 = true;
            }
            bucket.2.push(su.clone());
        } else {
            ungrouped.push(su.clone());
        }
    }

    let mut fan_out_pools: Vec<(String, Vec<SubgraphUnit>)> = Vec::new();
    for s_low in twin_order {
        if let Some((stem, is_conn, items)) = twins_by_stem.remove(&s_low) {
            let min_req = if is_conn {
                MIN_CONNECTOR_TWIN_COUNT
            } else {
                MIN_FAN_OUT_TWIN_COUNT
            };
            if items.len() >= min_req {
                fan_out_pools.push((stem, items));
            } else {
                ungrouped.extend(items);
            }
        }
    }

    (service_clusters, fan_out_pools, shared_libs, ungrouped)
}

fn build_cluster_snapshot(
    raw_domain: DomainArchitecture,
    partition: &PartitionResult,
    coarsened: CoarsenedWorkspaceGraph,
) -> ClusteredSnapshot {
    let non_test_units: Vec<SubgraphUnit> = coarsened
        .units
        .iter()
        .filter(|u| !u.is_test_only)
        .cloned()
        .collect();
    let mut unit_by_id: HashMap<String, SubgraphUnit> = HashMap::new();
    let mut proj_name_to_unit: HashMap<String, String> = HashMap::new();
    let mut root_path_to_unit: Vec<(String, String)> = Vec::new();

    for u in &non_test_units {
        unit_by_id.insert(u.id.to_ascii_lowercase(), u.clone());
        proj_name_to_unit
            .entry(u.name.to_ascii_lowercase())
            .or_insert_with(|| u.id.clone());
        if !u.root_path.is_empty() {
            root_path_to_unit.push((
                u.root_path.replace('\\', "/").trim_matches('/').to_owned(),
                u.id.clone(),
            ));
        }
        for mp in &u.member_projects {
            proj_name_to_unit
                .entry(mp.to_ascii_lowercase())
                .or_insert_with(|| u.id.clone());
        }
    }
    root_path_to_unit.sort_by_key(|a| std::cmp::Reverse(a.0.len()));

    let mut unit_to_cluster: HashMap<String, String> = HashMap::new();
    let mut unit_to_sub_cluster: HashMap<String, String> = HashMap::new();
    let mut proj_name_to_cluster: HashMap<String, String> = HashMap::new();
    let mut root_path_to_cluster: Vec<(String, String)> = Vec::new();
    let mut proj_name_to_sub: HashMap<String, String> = HashMap::new();
    let mut root_path_to_sub: Vec<(String, String)> = Vec::new();
    let mut cluster_by_id: HashMap<String, ClusterDto> = HashMap::new();
    let mut sub_cluster_by_id: HashMap<String, (String, SubClusterDto)> = HashMap::new();

    let mut register_cluster = |cl: &ClusterDto| {
        cluster_by_id.insert(cl.cluster_id.to_ascii_lowercase(), cl.clone());
        for u in &cl.members {
            unit_to_cluster.insert(u.id.to_ascii_lowercase(), cl.cluster_id.clone());
            proj_name_to_cluster
                .entry(u.name.to_ascii_lowercase())
                .or_insert_with(|| cl.cluster_id.clone());
            if !u.root_path.is_empty() {
                root_path_to_cluster.push((
                    u.root_path.replace('\\', "/").trim_matches('/').to_owned(),
                    cl.cluster_id.clone(),
                ));
            }
            for mp in &u.member_projects {
                proj_name_to_cluster
                    .entry(mp.to_ascii_lowercase())
                    .or_insert_with(|| cl.cluster_id.clone());
            }
        }
        for sc in &cl.sub_clusters {
            sub_cluster_by_id.insert(
                sc.sub_cluster_id.to_ascii_lowercase(),
                (cl.cluster_id.clone(), sc.clone()),
            );
            for u in &sc.members {
                unit_to_sub_cluster.insert(u.id.to_ascii_lowercase(), sc.sub_cluster_id.clone());
                proj_name_to_sub
                    .entry(u.name.to_ascii_lowercase())
                    .or_insert_with(|| sc.sub_cluster_id.clone());
                if !u.root_path.is_empty() {
                    root_path_to_sub.push((
                        u.root_path.replace('\\', "/").trim_matches('/').to_owned(),
                        sc.sub_cluster_id.clone(),
                    ));
                }
                for mp in &u.member_projects {
                    proj_name_to_sub
                        .entry(mp.to_ascii_lowercase())
                        .or_insert_with(|| sc.sub_cluster_id.clone());
                }
            }
        }
    };

    if let Some(ref sl) = partition.shared_libraries {
        register_cluster(sl);
    }
    for c in &partition.clusters {
        register_cluster(c);
    }
    let connected_unit_ids: HashSet<String> = coarsened
        .edges
        .iter()
        .filter(|e| !e.from_unit_id.eq_ignore_ascii_case(&e.to_unit_id))
        .flat_map(|e| [e.from_unit_id.to_ascii_lowercase(), e.to_unit_id.to_ascii_lowercase()])
        .collect();
    let entrypoint_unit_ids = collect_entrypoint_unit_ids(&raw_domain, &non_test_units);
    let disconnected_standalones: Vec<SubgraphUnit> = partition
        .standalone_units
        .iter()
        .filter(|u| {
            let low = u.id.to_ascii_lowercase();
            !entrypoint_unit_ids.contains(&low) && !connected_unit_ids.contains(&low)
        })
        .cloned()
        .collect();
    if disconnected_standalones.len() > MAX_STANDALONE_BEFORE_POOL {
        let mut langs: Vec<String> = Vec::new();
        for u in &disconnected_standalones {
            for l in &u.languages {
                if !l.is_empty() && !langs.iter().any(|x| x.eq_ignore_ascii_case(l)) {
                    langs.push(l.clone());
                }
            }
        }
        langs.sort_by_key(|s| s.to_ascii_lowercase());
        let pool = ClusterDto {
            cluster_id: STANDALONE_POOL_CLUSTER_ID.into(),
            name: STANDALONE_POOL_CLUSTER_ID.into(),
            display_name: STANDALONE_POOL_DISPLAY_NAME.into(),
            kind: ClusterKind::FanOutPool,
            unit_count: disconnected_standalones.len(),
            project_count: disconnected_standalones
                .iter()
                .map(|u| u.member_project_count.max(1))
                .sum(),
            languages: langs,
            members: disconnected_standalones,
            sub_clusters: Vec::new(),
        };
        register_cluster(&pool);
    }

    root_path_to_cluster.sort_by_key(|a| std::cmp::Reverse(a.0.len()));
    root_path_to_sub.sort_by_key(|a| std::cmp::Reverse(a.0.len()));

    let mut entity_to_unit: HashMap<String, String> = HashMap::new();
    let mut primary_entity_by_unit: HashMap<String, DomainEntity> = HashMap::new();
    let mut entity_to_cluster: HashMap<String, String> = HashMap::new();
    let mut entity_to_sub_cluster: HashMap<String, String> = HashMap::new();
    let mut entities_by_cluster: HashMap<String, Vec<DomainEntity>> = HashMap::new();
    let mut unclustered_standalones: Vec<DomainEntity> = Vec::new();
    let mut extra_libs: Vec<DomainEntity> = Vec::new();

    for entity in &raw_domain.nodes {
        if matches!(
            NodeKind::from_label(&entity.kind),
            Some(NodeKind::Database | NodeKind::Topic | NodeKind::ExternalService)
        ) {
            continue;
        }
        let ent_low = entity.id.to_ascii_lowercase();
        let matched_unit_id = match_entity_owner(entity, &proj_name_to_unit, &root_path_to_unit);
        if let Some(ref muid) = matched_unit_id
            && let Some(mu) = unit_by_id.get(&muid.to_ascii_lowercase())
        {
            entity_to_unit.insert(ent_low.clone(), mu.id.clone());
            let mu_low = mu.id.to_ascii_lowercase();
            let replace = match primary_entity_by_unit.get(&mu_low) {
                None => true,
                Some(cur) => score_primary_entity(entity, mu) > score_primary_entity(cur, mu),
            };
            if replace {
                primary_entity_by_unit.insert(mu_low, entity.clone());
            }
        }

        let mut matched_cluster = matched_unit_id
            .as_ref()
            .and_then(|uid| unit_to_cluster.get(&uid.to_ascii_lowercase()).cloned())
            .or_else(|| match_entity_owner(entity, &proj_name_to_cluster, &root_path_to_cluster));
        if matched_cluster.is_none()
            && matched_unit_id.is_none()
            && entity.kind == "Library"
        {
            matched_cluster = Some(SHARED_LIBS_CLUSTER_ID.into());
            extra_libs.push(entity.clone());
        }

        if let Some(mc) = matched_cluster {
            entity_to_cluster.insert(ent_low.clone(), mc.clone());
            entities_by_cluster
                .entry(mc.to_ascii_lowercase())
                .or_default()
                .push(entity.clone());
            let matched_sub = matched_unit_id
                .as_ref()
                .and_then(|uid| unit_to_sub_cluster.get(&uid.to_ascii_lowercase()).cloned())
                .or_else(|| match_entity_owner(entity, &proj_name_to_sub, &root_path_to_sub));
            if let Some(ms) = matched_sub {
                entity_to_sub_cluster.insert(ent_low, ms);
            }
        } else if matched_unit_id.is_none() {
            unclustered_standalones.push(entity.clone());
        }
    }

    if !extra_libs.is_empty() && !cluster_by_id.contains_key(SHARED_LIBS_CLUSTER_ID) {
        let mut langs: Vec<String> = Vec::new();
        for e in &extra_libs {
            if let Some(ref l) = e.language
                && !l.is_empty()
                && !langs.iter().any(|x| x.eq_ignore_ascii_case(l))
            {
                langs.push(l.clone());
            }
        }
        cluster_by_id.insert(
            SHARED_LIBS_CLUSTER_ID.into(),
            ClusterDto {
                cluster_id: SHARED_LIBS_CLUSTER_ID.into(),
                name: SHARED_LIBS_CLUSTER_ID.into(),
                display_name: SHARED_LIBS_DISPLAY_NAME.into(),
                kind: ClusterKind::SharedLibraries,
                unit_count: extra_libs.len(),
                project_count: extra_libs.iter().map(|e| e.projects.len().max(1)).sum(),
                languages: langs,
                members: Vec::new(),
                sub_clusters: Vec::new(),
            },
        );
    }

    if unclustered_standalones.len() > MAX_STANDALONE_BEFORE_POOL
        && !cluster_by_id.contains_key(STANDALONE_POOL_CLUSTER_ID)
    {
        let mut langs: Vec<String> = Vec::new();
        for e in &unclustered_standalones {
            if let Some(ref l) = e.language
                && !l.is_empty()
                && !langs.iter().any(|x| x.eq_ignore_ascii_case(l))
            {
                langs.push(l.clone());
            }
        }
        cluster_by_id.insert(
            STANDALONE_POOL_CLUSTER_ID.into(),
            ClusterDto {
                cluster_id: STANDALONE_POOL_CLUSTER_ID.into(),
                name: STANDALONE_POOL_CLUSTER_ID.into(),
                display_name: STANDALONE_POOL_DISPLAY_NAME.into(),
                kind: ClusterKind::FanOutPool,
                unit_count: unclustered_standalones.len(),
                project_count: unclustered_standalones
                    .iter()
                    .map(|e| e.projects.len().max(1))
                    .sum(),
                languages: langs,
                members: Vec::new(),
                sub_clusters: Vec::new(),
            },
        );
        for st in &unclustered_standalones {
            entity_to_cluster.insert(
                st.id.to_ascii_lowercase(),
                STANDALONE_POOL_CLUSTER_ID.into(),
            );
        }
        entities_by_cluster.insert(STANDALONE_POOL_CLUSTER_ID.into(), unclustered_standalones);
    }

    let infra_ids: HashSet<String> = raw_domain
        .nodes
        .iter()
        .filter(|n| {
            matches!(
                NodeKind::from_label(&n.kind),
                Some(NodeKind::Database | NodeKind::Topic | NodeKind::ExternalService)
            )
        })
        .map(|n| n.id.to_ascii_lowercase())
        .collect();
    let mut infra_touching_clusters: HashMap<String, HashSet<String>> = HashMap::new();
    for edge in &raw_domain.edges {
        let s_low = edge.source.to_ascii_lowercase();
        let t_low = edge.target.to_ascii_lowercase();
        let src_owner = entity_to_cluster
            .get(&s_low)
            .or_else(|| entity_to_unit.get(&s_low))
            .cloned()
            .unwrap_or_else(|| edge.source.clone())
            .to_ascii_lowercase();
        let tgt_owner = entity_to_cluster
            .get(&t_low)
            .or_else(|| entity_to_unit.get(&t_low))
            .cloned()
            .unwrap_or_else(|| edge.target.clone())
            .to_ascii_lowercase();
        if infra_ids.contains(&t_low) && !infra_ids.contains(&s_low) {
            infra_touching_clusters
                .entry(t_low.clone())
                .or_default()
                .insert(src_owner);
        }
        if infra_ids.contains(&s_low) && !infra_ids.contains(&t_low) {
            infra_touching_clusters
                .entry(s_low)
                .or_default()
                .insert(tgt_owner);
        }
    }

    let mut private_infra_counts: HashMap<String, (usize, usize, usize)> = HashMap::new();
    for entity in &raw_domain.nodes {
        let ent_nk = NodeKind::from_label(&entity.kind);
        if !matches!(
            ent_nk,
            Some(NodeKind::Database | NodeKind::Topic | NodeKind::ExternalService)
        ) {
            continue;
        }
        if let Some(touching) = infra_touching_clusters.get(&entity.id.to_ascii_lowercase())
            && touching.len() == 1
            && let Some(owner_cl) = touching.iter().next()
        {
            let cur = private_infra_counts
                .entry(owner_cl.to_ascii_lowercase())
                .or_insert((0, 0, 0));
            match ent_nk {
                Some(NodeKind::Database) => cur.0 += 1,
                Some(NodeKind::Topic) => cur.1 += 1,
                _ => cur.2 += 1,
            }
        }
    }

    ClusteredSnapshot {
        raw_domain,
        coarsened,
        non_test_units,
        unit_by_id,
        unit_to_cluster,
        unit_to_sub_cluster,
        primary_entity_by_unit,
        entity_to_unit,
        entity_to_cluster,
        entity_to_sub_cluster,
        cluster_by_id,
        sub_cluster_by_id,
        entities_by_cluster,
        infra_touching_clusters,
        private_infra_counts,
    }
}

fn project_clustered_graph(
    snap: &ClusteredSnapshot,
    include_libraries: bool,
    shared_databases_only: bool,
    expanded_clusters: &[String],
    auto_eligible: bool,
) -> TopoGraph {
    let mut expanded_set: HashSet<String> = HashSet::new();
    for raw in expanded_clusters {
        let mut clean = raw.trim();
        if clean.is_empty() {
            continue;
        }
        let bytes = clean.as_bytes();
        if bytes.len() > 8 && bytes[..8].eq_ignore_ascii_case(b"cluster:") {
            clean = &clean[8..];
        } else if bytes.len() > 11 && bytes[..11].eq_ignore_ascii_case(b"subcluster:") {
            clean = &clean[11..];
        }
        expanded_set.insert(clean.to_ascii_lowercase());
    }

    let mut entity_by_id: HashMap<String, &DomainEntity> = HashMap::new();
    for n in &snap.raw_domain.nodes {
        entity_by_id.insert(n.id.to_ascii_lowercase(), n);
    }

    let mut unit_owner_node_id: HashMap<String, String> = HashMap::new();
    let mut entity_owner_node_id: HashMap<String, String> = HashMap::new();
    let mut emitted_idx: HashMap<String, usize> = HashMap::new();
    let mut emitted_nodes: Vec<TopoNode> = Vec::new();

    let add_emitted =
        |node: TopoNode, idx_map: &mut HashMap<String, usize>, list: &mut Vec<TopoNode>| {
            let low = node.id.to_ascii_lowercase();
            if let Some(&i) = idx_map.get(&low) {
                list[i] = node;
            } else {
                idx_map.insert(low, list.len());
                list.push(node);
            }
        };

    // 1. ProjectCoarsenedUnits
    for unit in &snap.non_test_units {
        if !include_libraries && unit.is_library_only {
            continue;
        }
        let u_low = unit.id.to_ascii_lowercase();
        let Some(u_cid) = snap.unit_to_cluster.get(&u_low) else {
            let n = build_unit_graph_node(
                unit,
                snap.primary_entity_by_unit.get(&u_low),
                None,
                None,
                &emitted_idx,
            );
            unit_owner_node_id.insert(u_low, n.id.clone());
            add_emitted(n, &mut emitted_idx, &mut emitted_nodes);
            continue;
        };
        let Some(cl_dto) = snap.cluster_by_id.get(&u_cid.to_ascii_lowercase()) else {
            let n = build_unit_graph_node(
                unit,
                snap.primary_entity_by_unit.get(&u_low),
                None,
                None,
                &emitted_idx,
            );
            unit_owner_node_id.insert(u_low, n.id.clone());
            add_emitted(n, &mut emitted_idx, &mut emitted_nodes);
            continue;
        };
        if !include_libraries && cl_dto.kind == ClusterKind::SharedLibraries {
            continue;
        }
        if !expanded_set.contains(&u_cid.to_ascii_lowercase()) {
            let c_node_id = format!("cluster:{u_cid}");
            unit_owner_node_id.insert(u_low, c_node_id.clone());
            if !emitted_idx.contains_key(&c_node_id.to_ascii_lowercase()) {
                let cnode = build_cluster_graph_node(&c_node_id, cl_dto, snap);
                add_emitted(cnode, &mut emitted_idx, &mut emitted_nodes);
            }
            continue;
        }
        if !cl_dto.sub_clusters.is_empty()
            && let Some(u_sub_id) = snap.unit_to_sub_cluster.get(&u_low)
            && let Some((_, sub_dto)) = snap.sub_cluster_by_id.get(&u_sub_id.to_ascii_lowercase())
            && !expanded_set.contains(&u_sub_id.to_ascii_lowercase())
        {
            let sub_node_id = format!("subcluster:{u_sub_id}");
            unit_owner_node_id.insert(u_low, sub_node_id.clone());
            if !emitted_idx.contains_key(&sub_node_id.to_ascii_lowercase()) {
                let snode = build_sub_cluster_graph_node(&sub_node_id, cl_dto, sub_dto, snap);
                add_emitted(snode, &mut emitted_idx, &mut emitted_nodes);
            }
            continue;
        }
        let member_node = build_unit_graph_node(
            unit,
            snap.primary_entity_by_unit.get(&u_low),
            Some(u_cid),
            Some(&cl_dto.display_name),
            &emitted_idx,
        );
        unit_owner_node_id.insert(u_low, member_node.id.clone());
        add_emitted(member_node, &mut emitted_idx, &mut emitted_nodes);
    }

    // 2. ProjectFallbackAndMapDomainEntities
    for entity in &snap.raw_domain.nodes {
        if matches!(
            NodeKind::from_label(&entity.kind),
            Some(NodeKind::Database | NodeKind::Topic | NodeKind::ExternalService)
        ) {
            continue;
        }
        let ent_low = entity.id.to_ascii_lowercase();
        if let Some(mapped_uid) = snap.entity_to_unit.get(&ent_low) {
            if let Some(mapped_owner) = unit_owner_node_id.get(&mapped_uid.to_ascii_lowercase()) {
                entity_owner_node_id.insert(ent_low, mapped_owner.clone());
            }
            continue;
        }
        if !include_libraries && entity.kind == "Library" {
            continue;
        }
        let Some(cid) = snap.entity_to_cluster.get(&ent_low) else {
            let n = convert_domain_entity_to_topo_node(entity);
            entity_owner_node_id.insert(ent_low, n.id.clone());
            add_emitted(n, &mut emitted_idx, &mut emitted_nodes);
            continue;
        };
        let Some(cl_dto) = snap.cluster_by_id.get(&cid.to_ascii_lowercase()) else {
            let n = convert_domain_entity_to_topo_node(entity);
            entity_owner_node_id.insert(ent_low, n.id.clone());
            add_emitted(n, &mut emitted_idx, &mut emitted_nodes);
            continue;
        };
        if !include_libraries && cl_dto.kind == ClusterKind::SharedLibraries {
            continue;
        }
        if !expanded_set.contains(&cid.to_ascii_lowercase()) {
            let c_node_id = format!("cluster:{cid}");
            entity_owner_node_id.insert(ent_low, c_node_id.clone());
            if !emitted_idx.contains_key(&c_node_id.to_ascii_lowercase()) {
                let cnode = build_cluster_graph_node(&c_node_id, cl_dto, snap);
                add_emitted(cnode, &mut emitted_idx, &mut emitted_nodes);
            }
            continue;
        }
        if !cl_dto.sub_clusters.is_empty()
            && let Some(sub_id) = snap.entity_to_sub_cluster.get(&ent_low)
            && let Some((_, sub_dto)) = snap.sub_cluster_by_id.get(&sub_id.to_ascii_lowercase())
            && !expanded_set.contains(&sub_id.to_ascii_lowercase())
        {
            let sub_node_id = format!("subcluster:{sub_id}");
            entity_owner_node_id.insert(ent_low, sub_node_id.clone());
            if !emitted_idx.contains_key(&sub_node_id.to_ascii_lowercase()) {
                let snode = build_sub_cluster_graph_node(&sub_node_id, cl_dto, sub_dto, snap);
                add_emitted(snode, &mut emitted_idx, &mut emitted_nodes);
            }
            continue;
        }
        let mut mnode = convert_domain_entity_to_topo_node(entity);
        mnode.props.insert("parent_cluster_id".into(), cid.clone());
        mnode.props.insert("domain".into(), cid.clone());
        mnode
            .props
            .insert("domainDisplayName".into(), cl_dto.display_name.clone());
        entity_owner_node_id.insert(ent_low, mnode.id.clone());
        add_emitted(mnode, &mut emitted_idx, &mut emitted_nodes);
    }

    // 3. ProjectInfrastructureNodes
    let is_exp_or_standalone = |ent_low: &str| -> bool {
        let Some(cid) = snap.entity_to_cluster.get(ent_low) else {
            return true;
        };
        if !expanded_set.contains(&cid.to_ascii_lowercase()) {
            return false;
        }
        snap.entity_to_sub_cluster
            .get(ent_low)
            .is_none_or(|sid| expanded_set.contains(&sid.to_ascii_lowercase()))
    };
    let mut exp_touched_infra: HashSet<String> = HashSet::new();
    for edge in &snap.raw_domain.edges {
        let s_low = edge.source.to_ascii_lowercase();
        let t_low = edge.target.to_ascii_lowercase();
        if snap.infra_touching_clusters.contains_key(&t_low) && is_exp_or_standalone(&s_low) {
            exp_touched_infra.insert(t_low.clone());
        }
        if snap.infra_touching_clusters.contains_key(&s_low) && is_exp_or_standalone(&t_low) {
            exp_touched_infra.insert(s_low);
        }
    }

    for entity in &snap.raw_domain.nodes {
        let ent_nk = NodeKind::from_label(&entity.kind);
        if !matches!(
            ent_nk,
            Some(NodeKind::Database | NodeKind::Topic | NodeKind::ExternalService)
        ) {
            continue;
        }
        let ent_low = entity.id.to_ascii_lowercase();
        let Some(touching) = snap.infra_touching_clusters.get(&ent_low) else {
            continue;
        };
        if touching.is_empty() {
            continue;
        }
        let is_shared = matches!(ent_nk, Some(NodeKind::Database | NodeKind::Topic)) && touching.len() >= 2;
        let touched_by_exp = exp_touched_infra.contains(&ent_low);
        if shared_databases_only && entity.kind == "Database" && touching.len() < 2 {
            continue;
        }
        if is_shared || touched_by_exp {
            let inode = convert_domain_entity_to_topo_node(entity);
            entity_owner_node_id.insert(ent_low, inode.id.clone());
            add_emitted(inode, &mut emitted_idx, &mut emitted_nodes);
        }
    }

    // 4. AggregateClusteredEdges
    let mut bundled_list: Vec<(String, String, String, usize, String, Vec<String>)> = Vec::new();
    let mut bundled_idx: HashMap<(String, String, String), usize> = HashMap::new();
    let mut coarsened_pairs: HashSet<(String, String, String)> = HashSet::new();
    let mut in_calls: HashMap<String, usize> = HashMap::new();
    let mut out_calls: HashMap<String, usize> = HashMap::new();

    for u_edge in &snap.coarsened.edges {
        let (Some(eff_src), Some(eff_tgt)) = (
            unit_owner_node_id.get(&u_edge.from_unit_id.to_ascii_lowercase()),
            unit_owner_node_id.get(&u_edge.to_unit_id.to_ascii_lowercase()),
        ) else {
            continue;
        };
        if eff_src.eq_ignore_ascii_case(eff_tgt)
            || !emitted_idx.contains_key(&eff_src.to_ascii_lowercase())
            || !emitted_idx.contains_key(&eff_tgt.to_ascii_lowercase())
        {
            continue;
        }
        let s_name = snap
            .unit_by_id
            .get(&u_edge.from_unit_id.to_ascii_lowercase())
            .map_or(u_edge.from_unit_id.as_str(), |u| u.name.as_str());
        let t_name = snap
            .unit_by_id
            .get(&u_edge.to_unit_id.to_ascii_lowercase())
            .map_or(u_edge.to_unit_id.as_str(), |u| u.name.as_str());

        let fallback_reasons = [String::from("DEPENDS_ON")];
        let reasons: &[String] = if u_edge.reasons.is_empty() {
            &fallback_reasons
        } else {
            &u_edge.reasons
        };
        for reason in reasons {
            let (cat, base_label) = classify_coarsened_reason(reason);
            // Note: C# tuple `(effSrc, effTgt, cat)` uses Ordinal string equality on canonical `effSrc`/`effTgt`
            let key = (eff_src.clone(), eff_tgt.clone(), cat.to_owned());
            coarsened_pairs.insert(key.clone());
            let idx = *bundled_idx.entry(key).or_insert_with(|| {
                let i = bundled_list.len();
                bundled_list.push((
                    eff_src.clone(),
                    eff_tgt.clone(),
                    cat.to_owned(),
                    0,
                    base_label.to_owned(),
                    Vec::new(),
                ));
                i
            });
            let entry = &mut bundled_list[idx];
            if entry.5.len() < MAX_SAMPLE_BUNDLED_ITEMS {
                entry.5.push(format_bundled_item_json(
                    &u_edge.from_unit_id,
                    s_name,
                    &u_edge.to_unit_id,
                    t_name,
                    reason,
                    cat,
                    1,
                ));
            }
            entry.3 += 1;
            *out_calls.entry(eff_src.to_ascii_lowercase()).or_insert(0) += 1;
            *in_calls.entry(eff_tgt.to_ascii_lowercase()).or_insert(0) += 1;
        }
    }

    for edge in &snap.raw_domain.edges {
        let (Some(eff_src), Some(eff_tgt)) = (
            entity_owner_node_id.get(&edge.source.to_ascii_lowercase()),
            entity_owner_node_id.get(&edge.target.to_ascii_lowercase()),
        ) else {
            continue;
        };
        if eff_src.eq_ignore_ascii_case(eff_tgt)
            || !emitted_idx.contains_key(&eff_src.to_ascii_lowercase())
            || !emitted_idx.contains_key(&eff_tgt.to_ascii_lowercase())
        {
            continue;
        }
        let key = (eff_src.clone(), eff_tgt.clone(), edge.category.clone());
        if coarsened_pairs.contains(&key) {
            continue;
        }
        let idx = *bundled_idx.entry(key).or_insert_with(|| {
            let i = bundled_list.len();
            bundled_list.push((
                eff_src.clone(),
                eff_tgt.clone(),
                edge.category.clone(),
                0,
                edge.label.clone(),
                Vec::new(),
            ));
            i
        });
        let entry = &mut bundled_list[idx];
        if entry.5.len() < MAX_SAMPLE_BUNDLED_ITEMS {
            let s_name = entity_by_id
                .get(&edge.source.to_ascii_lowercase())
                .map_or(edge.source.as_str(), |e| e.display_name.as_str());
            let t_name = entity_by_id
                .get(&edge.target.to_ascii_lowercase())
                .map_or(edge.target.as_str(), |e| e.display_name.as_str());
            entry.5.push(format_bundled_item_json(
                &edge.source,
                s_name,
                &edge.target,
                t_name,
                &edge.label,
                &edge.category,
                edge.count,
            ));
        }
        entry.3 += edge.count;
        *out_calls.entry(eff_src.to_ascii_lowercase()).or_insert(0) += edge.count;
        *in_calls.entry(eff_tgt.to_ascii_lowercase()).or_insert(0) += edge.count;
    }

    for node in &mut emitted_nodes {
        let low = node.id.to_ascii_lowercase();
        node.props.insert(
            "inboundCalls".into(),
            in_calls.get(&low).copied().unwrap_or(0).to_string(),
        );
        node.props.insert(
            "outboundCalls".into(),
            out_calls.get(&low).copied().unwrap_or(0).to_string(),
        );
    }

    let mut edges: Vec<TopoEdge> = Vec::with_capacity(bundled_list.len());
    for (src, tgt, cat, count, label, sample_items) in bundled_list {
        let mut p = BTreeMap::new();
        p.insert("count".into(), count.to_string());
        p.insert("call_count".into(), count.to_string());
        p.insert("label".into(), label.clone());
        p.insert("category".into(), cat.clone());
        p.insert(
            "bundled_items_json".into(),
            format!("[{}]", sample_items.join(",")),
        );
        edges.push(TopoEdge {
            id: format!("cedge:{src}->{tgt}:{cat}"),
            source: src,
            target: tgt,
            kind: label,
            category: cat,
            is_transitive: false,
            is_inferred: false,
            props: p,
        });
    }

    let raw_count = snap
        .raw_domain
        .nodes
        .iter()
        .filter(|n| {
            matches!(
                NodeKind::from_label(&n.kind),
                Some(
                    NodeKind::Service
                        | NodeKind::App
                        | NodeKind::Ingress
                        | NodeKind::Worker
                        | NodeKind::CliTool
                        | NodeKind::Library
                        | NodeKind::SharedLibrary
                )
            )
        })
        .count();

    let mut exp_vec: Vec<&str> = expanded_set.iter().map(String::as_str).collect();
    exp_vec.sort_unstable();

    let mut metadata = BTreeMap::new();
    metadata.insert("view".into(), "DomainMap".into());
    metadata.insert("level".into(), "Clusters".into());
    metadata.insert("graphType".into(), "architecture".into());
    metadata.insert("isClustered".into(), "true".into());
    metadata.insert(
        "autoClusterEligible".into(),
        if auto_eligible { "true" } else { "false" }.into(),
    );
    metadata.insert("totalRawEntities".into(), raw_count.to_string());
    metadata.insert(
        "clusterCount".into(),
        snap.cluster_by_id.len().to_string(),
    );
    metadata.insert("expandedClusters".into(), exp_vec.join(","));

    TopoGraph {
        nodes: emitted_nodes,
        edges,
        metadata,
    }
}

fn build_cluster_graph_node(
    cluster_node_id: &str,
    cluster: &ClusterDto,
    snap: &ClusteredSnapshot,
) -> TopoNode {
    let cid_low = cluster.cluster_id.to_ascii_lowercase();
    let members = snap
        .entities_by_cluster
        .get(&cid_low)
        .map(Vec::as_slice)
        .unwrap_or(&[]);
    let is_shared_libs = cluster.kind == ClusterKind::SharedLibraries;
    let is_fan_out = cluster.kind == ClusterKind::FanOutPool;
    let ingress_count = if is_shared_libs {
        0
    } else {
        members
            .iter()
            .filter(|m| matches!(m.kind.as_str(), "App" | "Ingress" | "CliTool"))
            .count()
    };
    let all_ingress = !is_shared_libs && !members.is_empty() && ingress_count == members.len();
    let has_ingress = !is_shared_libs && !all_ingress && ingress_count > 0;

    let node_kind = if is_shared_libs {
        "Library"
    } else if all_ingress {
        "App"
    } else {
        "Service"
    };
    let bg = if is_shared_libs {
        "#475569"
    } else if is_fan_out {
        "#0284c7"
    } else if all_ingress {
        "#0288d1"
    } else {
        "#4f46e5"
    };
    let border = if is_shared_libs {
        "#334155"
    } else if is_fan_out {
        "#0369a1"
    } else if all_ingress {
        "#01579b"
    } else {
        "#312e81"
    };
    let tag = if is_shared_libs {
        "LIB"
    } else if is_fan_out {
        "POOL"
    } else {
        "CLU"
    };

    let (priv_db, priv_top, priv_ext) = snap
        .private_infra_counts
        .get(&cid_low)
        .copied()
        .unwrap_or((0, 0, 0));
    let member_count = if !cluster.members.is_empty() {
        cluster.members.len()
    } else {
        cluster.unit_count.max(members.len())
    };
    let preview_json =
        build_preview_items_json(&cluster.members, members, snap, MAX_CLUSTER_PREVIEW_ITEMS);
    let proj_count = cluster.project_count.max(
        members
            .iter()
            .map(|m| m.projects.len().max(1))
            .sum::<usize>(),
    );

    let mut props = BTreeMap::new();
    props.insert("is_cluster".into(), "true".into());
    props.insert("cluster_id".into(), cluster.cluster_id.clone());
    props.insert("cluster_kind".into(), cluster.kind.as_str().into());
    props.insert("unit_count".into(), cluster.unit_count.to_string());
    props.insert("project_count".into(), proj_count.to_string());
    props.insert("member_count".into(), member_count.to_string());
    props.insert(
        "sub_cluster_count".into(),
        cluster.sub_clusters.len().to_string(),
    );
    props.insert("private_db_count".into(), priv_db.to_string());
    props.insert("private_topic_count".into(), priv_top.to_string());
    props.insert("private_ext_count".into(), priv_ext.to_string());
    props.insert("members_preview_json".into(), preview_json);
    props.insert("domain".into(), cluster.cluster_id.clone());
    props.insert("domainDisplayName".into(), cluster.display_name.clone());
    props.insert("displayTag".into(), tag.into());
    props.insert(
        "zone".into(),
        if all_ingress { "ingress" } else { "service" }.into(),
    );
    props.insert("bgColor".into(), bg.into());
    props.insert("borderColor".into(), border.into());
    props.insert("size".into(), "66".into());
    props.insert("language".into(), cluster.languages.join(", "));
    props.insert(
        "role".into(),
        if is_shared_libs { "Library" } else { "Cluster" }.into(),
    );
    props.insert(
        "is_library".into(),
        if is_shared_libs { "true" } else { "false" }.into(),
    );
    if is_shared_libs {
        props.insert("tier".into(), "5".into());
    } else if all_ingress {
        props.insert("tier".into(), "0".into());
    } else if has_ingress {
        props.insert("tier".into(), "1".into());
    } else if is_fan_out {
        props.insert("tier".into(), "3".into());
    }
    let tier_reason = if is_shared_libs {
        "Separated Shared Libraries / Platform Hubs cluster".to_owned()
    } else if all_ingress {
        format!(
            "Entrypoint cluster ({ingress_count} App/Ingress/CLI units, {} projects)",
            cluster.project_count
        )
    } else if has_ingress {
        format!(
            "Gateway-facing cluster containing {ingress_count} entry point(s) ({member_count} units, {} projects)",
            cluster.project_count
        )
    } else if is_fan_out {
        format!(
            "Fan-out / standalone service pool ({member_count} units, {} projects)",
            cluster.project_count
        )
    } else {
        format!(
            "Automatic {} ({member_count} units, {} projects)",
            cluster.kind.as_str(),
            cluster.project_count
        )
    };
    props.insert("tier_reason".into(), tier_reason);

    TopoNode {
        id: cluster_node_id.to_owned(),
        kind: node_kind.into(),
        name: cluster.cluster_id.clone(),
        display_name: Some(format!("{} ({member_count})", cluster.display_name)),
        file_path: members.first().and_then(|m| m.primary_file_path.clone()),
        line_start: None,
        line_end: None,
        parent_id: None,
        props,
    }
}

fn build_sub_cluster_graph_node(
    sub_node_id: &str,
    parent: &ClusterDto,
    sub: &SubClusterDto,
    snap: &ClusteredSnapshot,
) -> TopoNode {
    let sub_entities: Vec<DomainEntity> = snap
        .entities_by_cluster
        .get(&parent.cluster_id.to_ascii_lowercase())
        .map(|v| {
            v.iter()
                .filter(|e| {
                    snap.entity_to_sub_cluster
                        .get(&e.id.to_ascii_lowercase())
                        .is_some_and(|sid| sid.eq_ignore_ascii_case(&sub.sub_cluster_id))
                })
                .cloned()
                .collect()
        })
        .unwrap_or_default();

    let count = if !sub.members.is_empty() {
        sub.members.len()
    } else {
        sub.unit_count.max(sub_entities.len())
    };
    let preview_json =
        build_preview_items_json(&sub.members, &sub_entities, snap, MAX_CLUSTER_PREVIEW_ITEMS);

    let mut props = BTreeMap::new();
    props.insert("is_cluster".into(), "true".into());
    props.insert("is_sub_cluster".into(), "true".into());
    props.insert("cluster_id".into(), sub.sub_cluster_id.clone());
    props.insert("parent_cluster_id".into(), parent.cluster_id.clone());
    props.insert("cluster_kind".into(), parent.kind.as_str().into());
    props.insert("unit_count".into(), sub.unit_count.to_string());
    props.insert("project_count".into(), sub.project_count.to_string());
    props.insert("member_count".into(), count.to_string());
    props.insert("members_preview_json".into(), preview_json);
    props.insert("domain".into(), parent.cluster_id.clone());
    props.insert("domainDisplayName".into(), parent.display_name.clone());
    props.insert("displayTag".into(), "SUB".into());
    props.insert("zone".into(), "service".into());
    props.insert("bgColor".into(), "#0369a1".into());
    props.insert("borderColor".into(), "#075985".into());
    props.insert("size".into(), "60".into());
    props.insert("language".into(), parent.languages.join(", "));
    props.insert("role".into(), "SubCluster".into());
    props.insert("is_library".into(), "false".into());
    props.insert(
        "tier_reason".into(),
        format!("Sub-cluster of {} ({count} units)", parent.display_name),
    );

    TopoNode {
        id: sub_node_id.to_owned(),
        kind: "Service".into(),
        name: sub.sub_cluster_id.clone(),
        display_name: Some(format!("{} ({count})", sub.display_name)),
        file_path: sub_entities
            .first()
            .and_then(|m| m.primary_file_path.clone()),
        line_start: None,
        line_end: None,
        parent_id: None,
        props,
    }
}

fn build_preview_items_json(
    units: &[SubgraphUnit],
    fallback_entities: &[DomainEntity],
    snap: &ClusteredSnapshot,
    limit: usize,
) -> String {
    // Serialize in exact C# anonymous type field order: `{ id, name, kind, filePath }`
    let mut items: Vec<String> = Vec::new();
    if !units.is_empty() {
        for u in units.iter().take(limit) {
            let prim = snap.primary_entity_by_unit.get(&u.id.to_ascii_lowercase());
            let resolved_kind = if let Some(p) = prim
                && (!u.is_library_only || p.kind == "Library")
            {
                p.kind.as_str()
            } else if u.is_library_only {
                "Library"
            } else {
                "Service"
            };
            let id = prim.map_or_else(
                || {
                    format!(
                        "{}{}",
                        if u.is_library_only {
                            "library:"
                        } else {
                            "service:"
                        },
                        u.name
                    )
                },
                |p| p.id.clone(),
            );
            let fp_opt = prim
                .and_then(|p| p.primary_file_path.as_deref())
                .unwrap_or(u.root_path.as_str());
            items.push(format!(
                "{{\"id\":{},\"name\":{},\"kind\":{},\"filePath\":{}}}",
                json_str(&id),
                json_str(&u.name),
                json_str(resolved_kind),
                json_str(fp_opt),
            ));
        }
    } else {
        for m in fallback_entities.iter().take(limit) {
            let fp_json = match m.primary_file_path.as_deref() {
                Some(fp) => json_str(fp),
                None => "null".to_owned(),
            };
            items.push(format!(
                "{{\"id\":{},\"name\":{},\"kind\":{},\"filePath\":{}}}",
                json_str(&m.id),
                json_str(&m.display_name),
                json_str(&m.kind),
                fp_json,
            ));
        }
    }
    format!("[{}]", items.join(","))
}

fn format_bundled_item_json(
    source_id: &str,
    source_name: &str,
    target_id: &str,
    target_name: &str,
    label: &str,
    category: &str,
    count: usize,
) -> String {
    // Exact C# anonymous type field order: `{ sourceId, sourceName, targetId, targetName, label, category, count }`
    format!(
        "{{\"sourceId\":{},\"sourceName\":{},\"targetId\":{},\"targetName\":{},\"label\":{},\"category\":{},\"count\":{count}}}",
        json_str(source_id),
        json_str(source_name),
        json_str(target_id),
        json_str(target_name),
        json_str(label),
        json_str(category),
    )
}

fn json_str(s: &str) -> String {
    serde_json::to_string(s).unwrap_or_else(|_| "\"\"".into())
}

fn build_unit_graph_node(
    unit: &SubgraphUnit,
    primary_entity: Option<&DomainEntity>,
    parent_cluster_id: Option<&str>,
    cluster_display_name: Option<&str>,
    emitted_idx: &HashMap<String, usize>,
) -> TopoNode {
    let mut preferred_id = if let Some(pe) = primary_entity
        && !emitted_idx.contains_key(&pe.id.to_ascii_lowercase())
    {
        pe.id.clone()
    } else if unit.is_library_only {
        format!("library:{}", unit.name)
    } else {
        format!("service:{}", unit.name)
    };
    if emitted_idx.contains_key(&preferred_id.to_ascii_lowercase()) {
        preferred_id.clone_from(&unit.id);
    }

    let mut node = if let Some(pe) = primary_entity {
        let mut n = convert_domain_entity_to_topo_node(pe);
        n.id = preferred_id;
        n.name.clone_from(&unit.name);
        if !unit.is_library_only && n.kind == "Library" {
            n.kind = "Service".into();
            n.props.insert("is_library".into(), "false".into());
            n.props.insert("role".into(), "Service".into());
            n.props.insert("entity_type".into(), "service".into());
        }
        n
    } else {
        let is_lib = unit.is_library_only;
        let mut p = BTreeMap::new();
        p.insert(
            "displayTag".into(),
            if is_lib { ":Library" } else { ":Service" }.into(),
        );
        p.insert(
            "zone".into(),
            if is_lib { "library" } else { "service" }.into(),
        );
        p.insert(
            "bgColor".into(),
            if is_lib { "#475569" } else { "#2563eb" }.into(),
        );
        p.insert(
            "borderColor".into(),
            if is_lib { "#334155" } else { "#1d4ed8" }.into(),
        );
        p.insert("size".into(), if is_lib { "46" } else { "52" }.into());
        p.insert("inboundCalls".into(), "0".into());
        p.insert("outboundCalls".into(), "0".into());
        p.insert("dbCount".into(), "0".into());
        p.insert("messagingCount".into(), "0".into());
        p.insert("framework".into(), String::new());
        p.insert("language".into(), unit.primary_language.clone());
        p.insert(
            "entity_type".into(),
            if is_lib { "library" } else { "service" }.into(),
        );
        p.insert(
            "role".into(),
            if is_lib { "Library" } else { "Service" }.into(),
        );
        p.insert(
            "is_library".into(),
            if is_lib { "true" } else { "false" }.into(),
        );
        TopoNode {
            id: preferred_id,
            kind: if is_lib { "Library" } else { "Service" }.into(),
            name: unit.name.clone(),
            display_name: Some(unit.name.clone()),
            file_path: Some(unit.root_path.clone()),
            line_start: None,
            line_end: None,
            parent_id: None,
            props: p,
        }
    };

    node.props
        .insert("project_count".into(), unit.member_project_count.to_string());
    if let Some(pcid) = parent_cluster_id
        && !pcid.is_empty()
    {
        node.props.insert("parent_cluster_id".into(), pcid.into());
        node.props.insert("domain".into(), pcid.into());
        node.props.insert(
            "domainDisplayName".into(),
            cluster_display_name.unwrap_or(pcid).into(),
        );
    }
    node
}

fn classify_coarsened_reason(reason: &str) -> (&'static str, &'static str) {
    let low = reason.trim().to_ascii_lowercase();
    if low.starts_with("service_call") {
        ("service_call", "CALLS")
    } else if low.starts_with("shared_topic") {
        ("messaging", "PUBLISHES_TO")
    } else if low.starts_with("shared_table") {
        ("database", "USES_DB")
    } else {
        ("library", "DEPENDS_ON")
    }
}

fn score_primary_entity(entity: &DomainEntity, unit: &SubgraphUnit) -> i32 {
    let mut score = 0;
    if entity.name.eq_ignore_ascii_case(&unit.name) {
        score += 100;
    }
    score += match NodeKind::from_label(&entity.kind) {
        Some(NodeKind::App | NodeKind::Ingress) => 45,
        Some(NodeKind::Service) => 40,
        Some(NodeKind::Worker) => 35,
        Some(NodeKind::CliTool) => 30,
        Some(NodeKind::Library | NodeKind::SharedLibrary) => 10,
        _ => 20,
    };
    score += ((entity.inbound_calls_count + entity.outbound_calls_count).min(20)) as i32;
    score
}

fn match_entity_owner(
    entity: &DomainEntity,
    by_name: &HashMap<String, String>,
    by_root_path: &[(String, String)],
) -> Option<String> {
    if let Some(d) = by_name.get(&entity.name.to_ascii_lowercase()) {
        return Some(d.clone());
    }
    for p in &entity.projects {
        if let Some(d) = by_name.get(&p.name.to_ascii_lowercase()) {
            return Some(d.clone());
        }
    }
    for p in &entity.projects {
        let Some(ref fp) = p.file_path else {
            continue;
        };
        if fp.trim().is_empty() {
            continue;
        }
        let mut norm = fp.replace('\\', "/");
        if norm.len() >= 3
            && norm.as_bytes()[0].is_ascii_alphabetic()
            && norm.as_bytes()[1] == b':'
            && norm.as_bytes()[2] == b'/'
        {
            norm = norm[3..].to_owned();
        }
        let norm_low = norm.trim_matches('/').to_ascii_lowercase();
        for (root_path, oid) in by_root_path {
            let rp_low = root_path.to_ascii_lowercase();
            if norm_low == rp_low
                || norm_low.starts_with(&format!("{rp_low}/"))
                || norm_low.contains(&format!("/{rp_low}/"))
            {
                return Some(oid.clone());
            }
        }
    }
    None
}

fn create_cluster_dto(
    cluster_id: &str,
    name: &str,
    display_name: &str,
    kind: ClusterKind,
    ordered_members: Vec<SubgraphUnit>,
) -> ClusterDto {
    let mut langs: Vec<String> = Vec::new();
    for m in &ordered_members {
        for l in &m.languages {
            if !langs.iter().any(|x| x.eq_ignore_ascii_case(l)) {
                langs.push(l.clone());
            }
        }
    }
    langs.sort_by_key(|s| s.to_ascii_lowercase());

    let sub_clusters = if ordered_members.len() > SUB_CLUSTER_THRESHOLD {
        build_sub_clusters(cluster_id, &ordered_members)
    } else {
        Vec::new()
    };

    ClusterDto {
        cluster_id: cluster_id.to_owned(),
        name: name.to_owned(),
        display_name: display_name.to_owned(),
        kind,
        unit_count: ordered_members.len(),
        project_count: ordered_members.iter().map(|m| m.member_project_count).sum(),
        languages: langs,
        members: ordered_members,
        sub_clusters,
    }
}

fn build_sub_clusters(parent_id: &str, ordered_members: &[SubgraphUnit]) -> Vec<SubClusterDto> {
    let parent_tokens: Vec<&str> = parent_id
        .split(['-', '_', '.'])
        .filter(|s| !s.is_empty())
        .collect();
    let mut by_sub_tok: HashMap<String, Vec<SubgraphUnit>> = HashMap::new();
    for m in ordered_members {
        let parts: Vec<&str> = m.name.split(['-', '_', '.']).filter(|s| !s.is_empty()).collect();
        let sub_idx = parent_tokens.len().min(parts.len().saturating_sub(1));
        let sub_tok = if sub_idx < parts.len() {
            parts[sub_idx].to_ascii_lowercase()
        } else {
            m.name.chars().next().unwrap_or('a').to_ascii_lowercase().to_string()
        };
        by_sub_tok.entry(sub_tok).or_default().push(m.clone());
    }

    let meaningful_sum: usize = by_sub_tok
        .values()
        .filter(|v| v.len() >= 3 && v.len() <= SUB_CLUSTER_THRESHOLD * 2)
        .map(Vec::len)
        .sum();
    let meaningful_cnt = by_sub_tok
        .values()
        .filter(|v| v.len() >= 3 && v.len() <= SUB_CLUSTER_THRESHOLD * 2)
        .count();

    let mut sub_clusters = Vec::new();
    if meaningful_cnt >= 2 && meaningful_sum >= ordered_members.len() / 2 {
        let mut remainder = Vec::new();
        let mut entries: Vec<(String, Vec<SubgraphUnit>)> = by_sub_tok.into_iter().collect();
        entries.sort_by_key(|(k, _)| k.to_ascii_lowercase());
        for (tok, list) in entries {
            if list.len() >= 3 {
                let sub_id = format!("{parent_id}-{tok}");
                sub_clusters.push(SubClusterDto {
                    sub_cluster_id: sub_id.clone(),
                    name: sub_id,
                    display_name: format!(
                        "{}: {}",
                        format_cluster_display_name(parent_id),
                        format_cluster_display_name(&tok)
                    ),
                    unit_count: list.len(),
                    project_count: list.iter().map(|x| x.member_project_count).sum(),
                    members: list,
                });
            } else {
                remainder.extend(list);
            }
        }
        if !remainder.is_empty() {
            append_alpha_chunks(parent_id, &remainder, &mut sub_clusters);
        }
        return sub_clusters;
    }

    append_alpha_chunks(parent_id, ordered_members, &mut sub_clusters);
    sub_clusters
}

fn append_alpha_chunks(
    parent_id: &str,
    sorted_members: &[SubgraphUnit],
    target: &mut Vec<SubClusterDto>,
) {
    let chunk_count =
        ((sorted_members.len() as f64 / TARGET_SUB_CLUSTER_SIZE as f64).ceil() as usize).max(2);
    let chunk_size = (sorted_members.len() as f64 / chunk_count as f64).ceil() as usize;
    let parent_disp = format_cluster_display_name(parent_id);

    for (chunk_idx, slice) in sorted_members.chunks(chunk_size.max(1)).enumerate() {
        let first_lbl = trim_common_prefix(&slice[0].name, parent_id);
        let last_lbl = trim_common_prefix(&slice[slice.len() - 1].name, parent_id);
        let range_tag = match (first_lbl.chars().next(), last_lbl.chars().next()) {
            (Some(a), Some(b)) => format!("{}-{}", a.to_ascii_uppercase(), b.to_ascii_uppercase()),
            _ => (chunk_idx + 1).to_string(),
        };
        let sub_id = format!("{parent_id}-part-{}", chunk_idx + 1);
        target.push(SubClusterDto {
            sub_cluster_id: sub_id.clone(),
            name: sub_id,
            display_name: format!("{parent_disp} [{range_tag}]"),
            unit_count: slice.len(),
            project_count: slice.iter().map(|x| x.member_project_count).sum(),
            members: slice.to_vec(),
        });
    }
}

fn trim_common_prefix<'a>(name: &'a str, prefix: &str) -> &'a str {
    if name.len() > prefix.len() && name[..prefix.len()].eq_ignore_ascii_case(prefix) {
        name[prefix.len()..].trim_start_matches(['-', '_', '.'])
    } else {
        name
    }
}

fn tokenize_domain_name(name: &str) -> Vec<String> {
    name.split(['-', '_', '.', '/'])
        .filter(|s| !s.is_empty())
        .map(str::to_ascii_lowercase)
        .filter(|tok| {
            tok.len() >= 2
                && !tok.chars().all(|c| c.is_ascii_digit())
                && !is_stop_domain_token(tok)
        })
        .collect()
}

fn build_workspace_idf(units: &[SubgraphUnit]) -> HashMap<String, f64> {
    let n = units.len() as f64;
    if n <= 0.0 {
        return HashMap::new();
    }
    let mut df: HashMap<String, usize> = HashMap::new();
    let mut prefix_df: HashMap<String, usize> = HashMap::new();
    for u in units {
        let tokens = tokenize_domain_name(&u.name);
        if let Some(first) = tokens.first() {
            *prefix_df.entry(first.clone()).or_insert(0) += 1;
        }
        let unique: HashSet<String> = tokens.into_iter().collect();
        for tok in unique {
            *df.entry(tok).or_insert(0) += 1;
        }
    }
    df.into_iter()
        .map(|(tok, count)| {
            let ratio = (count as f64) / n;
            let pref_ratio = (prefix_df.get(&tok).copied().unwrap_or(0) as f64) / n;
            // Suppress ubiquitous workspace prefixes (e.g. org/monorepo prefix at pos 0 in >45% of units,
            // or any token appearing in >55% of a larger workspace).
            let is_ubiquitous_prefix = units.len() >= 8 && pref_ratio > 0.45;
            let is_ubiquitous_token = units.len() >= 12 && ratio > 0.55;
            let idf = if is_ubiquitous_prefix || is_ubiquitous_token {
                0.0
            } else {
                ((n + 1.0) / (count as f64 + 1.0)).ln() + 0.1
            };
            (tok, idf)
        })
        .collect()
}

fn clean_unit_short_name(name: &str, idf: &HashMap<String, f64>) -> String {
    let tokens = tokenize_domain_name(name);
    let distinctive: Vec<String> = tokens
        .iter()
        .filter(|t| idf.get(t.as_str()).copied().unwrap_or(1.0) > 0.0)
        .cloned()
        .collect();
    if !distinctive.is_empty() {
        return distinctive.into_iter().take(2).collect::<Vec<_>>().join("-");
    }
    if !tokens.is_empty() {
        return tokens.into_iter().take(2).collect::<Vec<_>>().join("-");
    }
    name.to_ascii_lowercase()
}

fn rank_distinctive_tokens(
    members: &[SubgraphUnit],
    idf: &HashMap<String, f64>,
) -> Vec<(String, usize, f64)> {
    let mut member_df: HashMap<String, usize> = HashMap::new();
    for m in members {
        let unique: HashSet<String> = tokenize_domain_name(&m.name).into_iter().collect();
        for tok in unique {
            *member_df.entry(tok).or_insert(0) += 1;
        }
    }
    let min_df = if members.len() >= 3 { 2 } else { 1 };
    let mut scored: Vec<(String, usize, f64)> = member_df
        .into_iter()
        .filter_map(|(tok, count)| {
            if count < min_df {
                return None;
            }
            let w = idf.get(&tok).copied().unwrap_or(1.0);
            if w <= 0.0 {
                return None;
            }
            Some((tok, count, (count as f64) * w))
        })
        .collect();
    scored.sort_by(|a, b| {
        b.2.partial_cmp(&a.2)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| b.1.cmp(&a.1))
            .then_with(|| a.0.cmp(&b.0))
    });
    scored
}

fn synthesize_twin_pool_label(
    members: &[SubgraphUnit],
    idf: &HashMap<String, f64>,
    edges: &[SubgraphWeightedEdge],
    unit_by_id: &HashMap<String, &SubgraphUnit>,
) -> String {
    let member_ids: HashSet<String> = members
        .iter()
        .map(|m| m.id.to_ascii_lowercase())
        .collect();
    let ranked_tokens = rank_distinctive_tokens(members, idf);
    let top_token = ranked_tokens
        .first()
        .filter(|(_, df, _)| (*df as f64) >= (members.len() as f64) * 0.35)
        .map(|(t, _, _)| t.clone());

    // Find dominant shared external neighbor (prefer non-library service targets).
    let mut out_counts: HashMap<String, usize> = HashMap::new();
    let mut in_counts: HashMap<String, usize> = HashMap::new();
    for e in edges {
        let f_low = e.from_unit_id.to_ascii_lowercase();
        let t_low = e.to_unit_id.to_ascii_lowercase();
        if member_ids.contains(&f_low) && !member_ids.contains(&t_low) {
            *out_counts.entry(t_low).or_insert(0) += 1;
        } else if member_ids.contains(&t_low) && !member_ids.contains(&f_low) {
            *in_counts.entry(f_low).or_insert(0) += 1;
        }
    }
    let min_shared = ((members.len() as f64) * 0.6).ceil() as usize;
    let pick_best_neighbor = |counts: &HashMap<String, usize>| -> Option<String> {
        let mut items: Vec<(&String, usize, bool)> = counts
            .iter()
            .filter(|(_, c)| **c >= min_shared.max(2))
            .map(|(id, c)| {
                let is_lib = unit_by_id
                    .get(id)
                    .is_some_and(|u| u.is_library_only);
                (id, *c, is_lib)
            })
            .collect();
        items.sort_by(|a, b| {
            a.2.cmp(&b.2) // non-library first
                .then_with(|| b.1.cmp(&a.1))
                .then_with(|| a.0.cmp(b.0))
        });
        items.first().map(|(id, _, _)| {
            let raw_name = unit_by_id
                .get(*id)
                .map_or(id.as_str(), |u| u.name.as_str());
            clean_unit_short_name(raw_name, idf)
        })
    };

    let shared_target = pick_best_neighbor(&out_counts);
    let shared_caller = if shared_target.is_none() {
        pick_best_neighbor(&in_counts)
    } else {
        None
    };

    match (top_token, shared_target, shared_caller) {
        (Some(tok), Some(tgt), _) if !tok.eq_ignore_ascii_case(&tgt) => {
            format!("{tok} -> {tgt}")
        }
        (Some(tok), None, Some(src)) if !tok.eq_ignore_ascii_case(&src) => {
            format!("{src} -> {tok}")
        }
        (Some(tok), _, _) => tok,
        (None, Some(tgt), _) => format!("to-{tgt}-pool"),
        (None, None, Some(src)) => format!("{src}-pool"),
        (None, None, None) => clean_unit_short_name(&members[0].name, idf),
    }
}

fn synthesize_cluster_label(
    members: &[SubgraphUnit],
    idf: &HashMap<String, f64>,
    edges: &[SubgraphWeightedEdge],
) -> String {
    if members.len() == 1 {
        return members[0].name.clone();
    }

    let ranked = rank_distinctive_tokens(members, idf);
    if let Some((t1, df1, _)) = ranked.first()
        && (*df1 as f64) >= (members.len() as f64) * 0.45
    {
        if let Some((t2, df2, _)) = ranked.get(1)
            && (*df2 as f64) >= (members.len() as f64) * 0.28
            && !t2.eq_ignore_ascii_case(t1)
        {
            return format!("{t1} & {t2}");
        }
        return t1.clone();
    }

    // Heterogeneous topological cluster: name by primary hub (+ secondary hub or top TF-IDF token).
    let member_ids: HashSet<String> = members
        .iter()
        .map(|m| m.id.to_ascii_lowercase())
        .collect();
    let mut degree: HashMap<String, usize> = HashMap::new();
    for e in edges {
        let f_low = e.from_unit_id.to_ascii_lowercase();
        let t_low = e.to_unit_id.to_ascii_lowercase();
        if f_low == t_low {
            continue;
        }
        let bonus = if member_ids.contains(&f_low) && member_ids.contains(&t_low) {
            2
        } else {
            1
        };
        if member_ids.contains(&f_low) {
            *degree.entry(f_low).or_insert(0) += bonus;
        }
        if member_ids.contains(&t_low) {
            *degree.entry(t_low).or_insert(0) += bonus;
        }
    }

    let mut by_hub: Vec<&SubgraphUnit> = members.iter().collect();
    by_hub.sort_by(|a, b| {
        let da = degree.get(&a.id.to_ascii_lowercase()).copied().unwrap_or(0);
        let db = degree.get(&b.id.to_ascii_lowercase()).copied().unwrap_or(0);
        db.cmp(&da)
            .then_with(|| a.name.to_ascii_lowercase().cmp(&b.name.to_ascii_lowercase()))
    });

    let hub1 = clean_unit_short_name(&by_hub[0].name, idf);
    if let Some((top_tok, _, _)) = ranked.first()
        && !hub1.to_ascii_lowercase().contains(&top_tok.to_ascii_lowercase())
    {
        return format!("{hub1} & {top_tok}");
    }
    if let Some(second) = by_hub.get(1) {
        let hub2 = clean_unit_short_name(&second.name, idf);
        if !hub2.is_empty() && !hub2.eq_ignore_ascii_case(&hub1) {
            return format!("{hub1} & {hub2}");
        }
    }
    hub1
}

fn extract_unit_stem(unit_name: &str) -> (String, bool) {
    if unit_name.trim().is_empty() {
        return (String::new(), false);
    }
    let parts: Vec<&str> = unit_name
        .split(['-', '_', '.'])
        .filter(|s| !s.is_empty())
        .collect();
    let is_conn = parts.iter().any(|p| is_connector_stem_keyword(p));
    if parts.len() >= 3 {
        let p0 = parts[0].to_ascii_lowercase();
        let p1 = parts[1].to_ascii_lowercase();
        let p0_conn = is_connector_stem_keyword(&p0);
        let p1_conn = is_connector_stem_keyword(&p1);
        let p1_stop = is_stop_domain_token(&p1);
        if p0_conn || p1_conn || !p1_stop {
            return (format!("{p0}-{p1}"), is_conn);
        }
    }
    if parts.len() >= 2 {
        let p0 = parts[0].to_ascii_lowercase();
        if is_connector_stem_keyword(&p0) {
            return (p0, is_conn);
        }
        if !is_stop_domain_token(&p0) && p0.len() >= 3 && parts.len() >= 3 {
            return (p0, is_conn);
        }
    }
    (String::new(), is_conn)
}

fn ensure_unique_name(base: &str, used: &mut HashSet<String>) -> String {
    let low = base.to_ascii_lowercase();
    if used.insert(low) {
        return base.to_owned();
    }
    let mut idx = 2usize;
    loop {
        let cand = format!("{base}-{idx}");
        if used.insert(cand.to_ascii_lowercase()) {
            return cand;
        }
        idx += 1;
    }
}

fn format_cluster_display_name(slug: &str) -> String {
    if slug.contains(" -> ") {
        return slug
            .split(" -> ")
            .map(format_cluster_display_name)
            .collect::<Vec<_>>()
            .join(" → ");
    }
    if slug.contains(" & ") {
        return slug
            .split(" & ")
            .map(format_cluster_display_name)
            .collect::<Vec<_>>()
            .join(" & ");
    }
    let parts: Vec<&str> = slug
        .split(['-', '_', '.', ' '])
        .filter(|s| !s.is_empty())
        .collect();
    if parts.is_empty() {
        return slug.to_owned();
    }
    parts
        .into_iter()
        .map(|p| {
            if p.len() <= 3 && p.chars().all(char::is_alphabetic) && p == p.to_ascii_uppercase() {
                p.to_owned()
            } else {
                let mut chs = p.chars();
                match chs.next() {
                    Some(first) => format!("{}{}", first.to_ascii_uppercase(), chs.as_str()),
                    None => String::new(),
                }
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn try_extract_slice_stem(project_name: &str) -> Option<(String, String)> {
    if project_name.trim().is_empty() {
        return None;
    }
    let sep = if project_name.contains('.') {
        '.'
    } else if project_name.contains('-') {
        '-'
    } else {
        return None;
    };
    let parts: Vec<&str> = project_name.split(sep).filter(|s| !s.is_empty()).collect();
    if parts.len() < 3 {
        return None;
    }
    let suffix = parts[parts.len() - 1];
    if !is_layer_slice_suffix(suffix) {
        return None;
    }
    if parts[..parts.len() - 1]
        .iter()
        .any(|p| is_shared_stem_stop_word(p))
    {
        return None;
    }
    let sep_s = sep.to_string();
    let stem_orig = parts[..parts.len() - 1].join(&sep_s);
    let stem_low = stem_orig.to_ascii_lowercase();
    Some((stem_low, stem_orig))
}

fn try_normalize_shared_table_key(
    raw_tbl: &str,
    raw_schema: &str,
    raw_tid: &str,
) -> Option<(String, String)> {
    let trimmed = raw_tbl.trim();
    if !is_valid_table_identifier(trimmed) {
        return None;
    }
    let mut explicit_schema = if raw_schema.trim().is_empty() {
        None
    } else {
        Some(raw_schema.trim().to_owned())
    };
    let mut clean_tbl = trimmed;
    if let Some(dot) = clean_tbl.rfind('.')
        && dot > 0
        && dot + 1 < clean_tbl.len()
    {
        if explicit_schema.is_none() {
            explicit_schema = Some(clean_tbl[..dot].trim().to_owned());
        }
        clean_tbl = clean_tbl[dot + 1..].trim();
    }

    if clean_tbl.len() <= 2
        || is_system_catalog_table(clean_tbl)
        || is_system_catalog_schema(explicit_schema.as_deref())
    {
        return None;
    }

    let concrete_db = extract_concrete_db_from_table_id(raw_tid, &mut explicit_schema);
    if is_system_catalog_schema(explicit_schema.as_deref()) {
        return None;
    }

    let non_def_schema = explicit_schema.filter(|s| {
        !s.is_empty()
            && !matches!(
                s.to_ascii_lowercase().as_str(),
                "public" | "dbo" | "main" | "default"
            )
    });

    let qualifier = match (concrete_db.as_deref(), non_def_schema.as_deref()) {
        (Some(db), Some(sch)) => Some(format!("{db}:{}", sch.to_ascii_lowercase())),
        (Some(db), None) => Some(db.to_owned()),
        (None, Some(sch)) => Some(sch.to_ascii_lowercase()),
        (None, None) => None,
    };

    if qualifier.is_none() && is_generic_unqualified_table(clean_tbl) {
        return None;
    }

    let group_key = match qualifier {
        Some(ref q) => format!("{q}.{}", clean_tbl.to_ascii_lowercase()),
        None => clean_tbl.to_ascii_lowercase(),
    };
    let disp_label = match non_def_schema {
        Some(ref sch) => format!("{}.{clean_tbl}", sch.to_ascii_lowercase()),
        None => clean_tbl.to_owned(),
    };
    Some((group_key, disp_label))
}

fn extract_concrete_db_from_table_id(
    raw_tid: &str,
    explicit_schema: &mut Option<String>,
) -> Option<String> {
    if raw_tid.is_empty() {
        return None;
    }
    let low = raw_tid.to_ascii_lowercase();
    if let Some(ds_idx) = low.find(":dataset:") {
        let after = &raw_tid[ds_idx + ":dataset:".len()..];
        if let Some(colon) = after.find(':')
            && colon > 0
            && explicit_schema.as_ref().is_none_or(String::is_empty)
        {
            *explicit_schema = Some(after[..colon].to_owned());
        }
    }
    let db_idx = low.find(":res:db:")?;
    let after_db = &raw_tid[db_idx + ":res:db:".len()..];
    let mut parts = after_db.split(':');
    let _first = parts.next()?;
    let db_cand = parts.next()?.trim().to_ascii_lowercase();
    if db_cand.is_empty()
        || NodeKind::from_label(&db_cand) == Some(NodeKind::Database)
        || DatabaseEngineKind::from_label(&db_cand).is_some()
        || DatabaseCategoryKind::from_label(&db_cand).is_some()
        || ce_semantics::typed_bridge::is_generic_orm_database_name(&db_cand)
        || db_cand.ends_with("_url")
        || matches!(
            db_cand.as_str(),
            "default" | "connection" | "connectionstring" | "datasource"
        )
    {
        return None;
    }
    Some(db_cand)
}

fn is_valid_table_identifier(s: &str) -> bool {
    if s.is_empty() || s.len() > 128 {
        return false;
    }
    s.split('.').all(|seg| {
        let mut chs = seg.chars();
        let Some(first) = chs.next() else {
            return false;
        };
        (first.is_ascii_alphabetic() || first == '_')
            && chs.all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
    })
}

fn is_system_catalog_schema(schema: Option<&str>) -> bool {
    schema.is_some_and(|s| {
        let low = s.trim().to_ascii_lowercase();
        low.starts_with("pg_")
            || low.starts_with("sqlite_")
            || matches!(
                low.as_str(),
                "information_schema" | "sys" | "mysql" | "performance_schema"
            )
    })
}

fn load_manual_cluster_config(
    workspace_root: &Path,
    units: &[SubgraphUnit],
) -> (HashMap<String, String>, HashMap<String, String>) {
    let mut assignments = HashMap::new();
    let mut custom_display = HashMap::new();
    let cfg_path = ce_storage::resolve_ce_data_dir(workspace_root).join("clusters.json");
    let Ok(text) = std::fs::read_to_string(cfg_path) else {
        return (assignments, custom_display);
    };
    let Ok(cfg) = serde_json::from_str::<Value>(&text) else {
        return (assignments, custom_display);
    };

    let mut by_member: HashMap<String, String> = HashMap::new();
    if let Some(clusters) = cfg.get("clusters").and_then(Value::as_array) {
        for c in clusters {
            let cname = c
                .get("name")
                .and_then(Value::as_str)
                .map(str::trim)
                .unwrap_or("");
            if cname.is_empty() {
                continue;
            }
            if let Some(disp) = c
                .get("displayName")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                custom_display.insert(cname.to_ascii_lowercase(), disp.to_owned());
            }
            if let Some(members) = c.get("members").and_then(Value::as_array) {
                for m in members.iter().filter_map(Value::as_str) {
                    if !m.trim().is_empty() {
                        by_member.insert(m.trim().to_ascii_lowercase(), cname.to_owned());
                    }
                }
            }
        }
    }
    if let Some(ovrs) = cfg.get("overrides").and_then(Value::as_object) {
        for (k, v) in ovrs {
            let cl = v
                .get("cluster")
                .and_then(Value::as_str)
                .or_else(|| v.as_str())
                .map(str::trim)
                .unwrap_or("");
            if !k.trim().is_empty() && !cl.is_empty() {
                by_member.insert(k.trim().to_ascii_lowercase(), cl.to_owned());
            }
        }
    }
    if by_member.is_empty() {
        return (assignments, custom_display);
    }

    for u in units {
        if let Some(c) = by_member
            .get(&u.name.to_ascii_lowercase())
            .or_else(|| by_member.get(&u.id.to_ascii_lowercase()))
        {
            assignments.insert(u.id.to_ascii_lowercase(), c.clone());
            continue;
        }
        for mp in &u.member_projects {
            if let Some(c) = by_member.get(&mp.to_ascii_lowercase()) {
                assignments.insert(u.id.to_ascii_lowercase(), c.clone());
                break;
            }
        }
    }
    (assignments, custom_display)
}

fn extract_first_segment(norm_path: &str) -> &str {
    match norm_path.find('/') {
        Some(pos) if pos > 0 => &norm_path[..pos],
        _ => norm_path,
    }
}

fn val_as_str(v: Option<&Value>) -> String {
    match v {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Null) | None => String::new(),
        Some(other) => other.to_string(),
    }
}

fn val_as_bool(v: Option<&Value>) -> bool {
    match v {
        Some(Value::Bool(b)) => *b,
        Some(Value::Number(n)) => n.as_i64().unwrap_or(0) != 0,
        Some(Value::String(s)) => s.eq_ignore_ascii_case("true") || s == "1",
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::topology::DomainEntity;

    fn make_unit(name: &str, is_lib: bool) -> SubgraphUnit {
        SubgraphUnit {
            id: format!("unit:{name}"),
            name: name.to_owned(),
            root_path: format!("services/{name}"),
            primary_language: "TypeScript".to_owned(),
            languages: vec!["TypeScript".to_owned()],
            member_project_count: 1,
            member_projects: vec![name.to_owned()],
            is_library_only: is_lib,
            is_test_only: false,
        }
    }

    fn make_edge(from: &str, to: &str) -> SubgraphWeightedEdge {
        SubgraphWeightedEdge {
            from_unit_id: format!("unit:{from}"),
            to_unit_id: format!("unit:{to}"),
            weight: 1.0,
            reasons: vec!["service_call".to_owned()],
        }
    }

    #[test]
    fn tfidf_naming_suppresses_ubiquitous_prefix_and_stop_tokens() {
        let units = vec![
            make_unit("acme-internal-service-billing-new", false),
            make_unit("acme-internal-service-billing-worker", false),
            make_unit("acme-internal-service-billing-nest", false),
            make_unit("acme-integration-service-alpha-new", false),
            make_unit("acme-integration-service-beta-new", false),
            make_unit("acme-integration-service-gamma-new", false),
            make_unit("acme-internal-service-routing-v2", false),
            make_unit("acme-internal-service-auth-old", false),
            make_unit("acme-internal-service-catalog-legacy", false),
        ];
        let idf = build_workspace_idf(&units);
        assert_eq!(idf.get("acme").copied().unwrap_or(1.0), 0.0);
        let label = synthesize_cluster_label(&units[0..3], &idf, &[]);
        assert_eq!(label, "billing");
        assert_eq!(format_cluster_display_name(&label), "Billing");
    }

    #[test]
    fn structural_twins_collapse_by_neighbor_jaccard_and_preserve_entrypoints() {
        let units = vec![
            make_unit("web-portal", false),
            make_unit("stage-core", false),
            make_unit("acme-rtb-alpha-new", false),
            make_unit("acme-rtb-beta-new", false),
            make_unit("acme-rtb-gamma-new", false),
            make_unit("acme-rtb-delta-new", false),
            make_unit("billing-core", false),
            make_unit("auth-core", false),
        ];
        let edges = vec![
            make_edge("web-portal", "billing-core"),
            make_edge("web-portal", "auth-core"),
            make_edge("acme-rtb-alpha-new", "stage-core"),
            make_edge("acme-rtb-beta-new", "stage-core"),
            make_edge("acme-rtb-gamma-new", "stage-core"),
            make_edge("acme-rtb-delta-new", "stage-core"),
        ];
        let graph = CoarsenedWorkspaceGraph {
            raw_project_count: units.len(),
            units,
            edges,
        };
        let raw_domain = DomainArchitecture {
            nodes: vec![DomainEntity {
                id: "app:web-portal".to_owned(),
                kind: "App".to_owned(),
                name: "web-portal".to_owned(),
                display_name: "web-portal".to_owned(),
                domain: Some("web-portal".to_owned()),
                domain_display_name: Some("Web Portal".to_owned()),
                primary_role: Some("App".to_owned()),
                secondary_roles: None,
                display_tag: ":App".to_owned(),
                zone: "ingress".to_owned(),
                bg_color: "#0288d1".to_owned(),
                border_color: "#01579b".to_owned(),
                size: 52,
                language: Some("TypeScript".to_owned()),
                framework: None,
                primary_file_path: None,
                props: BTreeMap::new(),
                projects: Vec::new(),
                inbound_calls_count: 0,
                outbound_calls_count: 2,
                db_count: 0,
                messaging_count: 0,
            }],
            edges: Vec::new(),
            stats: Default::default(),
        };

        let part = partition_clusters(&graph, &raw_domain, Path::new("."), 1.0, 0.15);
        assert!(
            part.clusters
                .iter()
                .all(|c| c.unit_count > 1),
            "no auto-cluster should be a singleton (1)"
        );
        let twin_pool = part
            .clusters
            .iter()
            .find(|c| c.kind == ClusterKind::FanOutPool)
            .expect("expected structural twin pool for 4 identical-neighbor RTB workers");
        assert_eq!(twin_pool.unit_count, 4);
        assert!(
            twin_pool.display_name.contains("Rtb") && twin_pool.display_name.contains("→"),
            "unexpected twin pool name: {}",
            twin_pool.display_name
        );
        assert!(
            part.standalone_units.iter().any(|u| u.name == "web-portal"),
            "App entrypoint must remain unwrapped in standalone_units"
        );
    }

    fn make_topo_node(id: &str, kind: &str, name: &str, db_type: Option<&str>) -> TopoNode {
        let mut props = BTreeMap::new();
        if let Some(dt) = db_type {
            props.insert("db_type".into(), dt.into());
        }
        TopoNode {
            id: id.into(),
            kind: kind.into(),
            name: name.into(),
            display_name: Some(name.into()),
            file_path: None,
            line_start: None,
            line_end: None,
            parent_id: None,
            props,
        }
    }

    fn make_topo_edge(src: &str, tgt: &str, kind: &str) -> TopoEdge {
        TopoEdge {
            id: format!("{src}->{tgt}"),
            source: src.into(),
            target: tgt.into(),
            kind: kind.into(),
            category: "dependency".into(),
            is_transitive: false,
            is_inferred: false,
            props: BTreeMap::new(),
        }
    }

    #[test]
    fn domain_mode_encapsulates_private_infra_and_groups_shared_infra() {
        let flat = TopoGraph {
            nodes: vec![
                make_topo_node("svc:bill-api", "Service", "bill-api", None),
                make_topo_node("svc:bill-worker", "Service", "bill-worker", None),
                make_topo_node("svc:ad-edge", "Service", "ad-edge", None),
                make_topo_node("db:pg-private", "Database", "billing-db", Some("relational")),
                make_topo_node("db:pg-shared", "Database", "PostgreSQL", Some("relational")),
                make_topo_node("db:bq-shared", "Database", "BigQuery", Some("analytics")),
                make_topo_node("db:redis", "Database", "Redis", Some("cache")),
                make_topo_node("topic:events-a", "Topic", "events-a", None),
                make_topo_node("topic:events-b", "Topic", "events-b", None),
                make_topo_node("topic:billing-pinned", "Topic", "billing-pinned", None),
            ],
            edges: vec![
                make_topo_edge("svc:bill-api", "db:pg-private", "USES_DB"),
                make_topo_edge("svc:bill-api", "db:pg-shared", "USES_DB"),
                make_topo_edge("svc:ad-edge", "db:pg-shared", "USES_DB"),
                make_topo_edge("svc:bill-worker", "db:bq-shared", "USES_DB"),
                make_topo_edge("svc:ad-edge", "db:bq-shared", "USES_DB"),
                make_topo_edge("svc:bill-api", "db:redis", "USES_DB"),
                make_topo_edge("svc:ad-edge", "db:redis", "USES_DB"),
                make_topo_edge("svc:bill-api", "topic:events-a", "PUBLISHES_TO"),
                make_topo_edge("svc:ad-edge", "topic:events-a", "SUBSCRIBES_TO"),
                make_topo_edge("svc:bill-worker", "topic:events-b", "PUBLISHES_TO"),
                make_topo_edge("svc:ad-edge", "topic:events-b", "SUBSCRIBES_TO"),
                make_topo_edge("svc:bill-api", "topic:billing-pinned", "PUBLISHES_TO"),
                make_topo_edge("svc:ad-edge", "topic:billing-pinned", "SUBSCRIBES_TO"),
            ],
            metadata: BTreeMap::new(),
        };

        let doc = DomainsJsonFile {
            domains: vec![
                DomainsJsonEntry {
                    name: "billing".into(),
                    display_name: Some("Billing".into()),
                    description: None,
                    codicon: None,
                    projects: vec!["bill-api".into(), "bill-worker".into()],
                    paths: vec![],
                    databases: vec![],
                    topics: vec!["billing-pinned".into()],
                    caches: vec![],
                    externals: vec![],
                },
                DomainsJsonEntry {
                    name: "ad-hub".into(),
                    display_name: Some("Ad Hub".into()),
                    description: None,
                    codicon: None,
                    projects: vec!["ad-edge".into()],
                    paths: vec![],
                    databases: vec![],
                    topics: vec![],
                    caches: vec![],
                    externals: vec![],
                },
            ],
        };

        // 1. Collapsed overview: private infra hidden in Billing, >=2 shared grouped, singleton cache unwrapped.
        let root = project_domain_clustered_graph(&flat, &doc, false, &[]);
        let root_ids: HashSet<&str> = root.nodes.iter().map(|n| n.id.as_str()).collect();
        assert!(root_ids.contains("cluster:domain:billing"));
        assert!(root_ids.contains("cluster:domain:ad-hub"));
        assert!(root_ids.contains("cluster:shared:databases"));
        assert!(root_ids.contains("cluster:shared:topics"));
        assert!(root_ids.contains("db:redis"), "singleton shared cache must stay unwrapped");
        assert!(!root_ids.contains("cluster:shared:caches"));
        assert!(!root_ids.contains("db:pg-private"), "private DB must be hidden when collapsed");
        assert!(!root_ids.contains("topic:billing-pinned"), "pinned topic must be hidden when collapsed");
        let billing = root.nodes.iter().find(|n| n.id == "cluster:domain:billing").unwrap();
        assert_eq!(billing.props.get("private_db_count").map(String::as_str), Some("1"));
        assert_eq!(billing.props.get("private_topic_count").map(String::as_str), Some("1"));

        // 2. Expanded Billing domain: reveals private infra inside domain & concrete touched shared infra.
        let exp_bill = project_domain_clustered_graph(&flat, &doc, false, &["domain:billing".into()]);
        let priv_db = exp_bill.nodes.iter().find(|n| n.id == "db:pg-private").expect("private DB revealed");
        assert_eq!(priv_db.props.get("parent_cluster_id").map(String::as_str), Some("domain:billing"));
        assert_eq!(priv_db.props.get("is_private_infra").map(String::as_str), Some("true"));
        let pinned_t = exp_bill.nodes.iter().find(|n| n.id == "topic:billing-pinned").expect("pinned topic revealed");
        assert_eq!(pinned_t.props.get("parent_cluster_id").map(String::as_str), Some("domain:billing"));
        let pg_shared = exp_bill.nodes.iter().find(|n| n.id == "db:pg-shared").expect("touched shared DB concrete");
        assert_eq!(pg_shared.props.get("shared_infra_cluster").map(String::as_str), Some("shared:databases"));

        // 3. Expanded Shared Databases: reveals shared DBs with parent_cluster_id = shared:databases, keeps private hidden.
        let exp_dbs = project_domain_clustered_graph(&flat, &doc, false, &["shared:databases".into()]);
        let pg = exp_dbs.nodes.iter().find(|n| n.id == "db:pg-shared").unwrap();
        assert_eq!(pg.props.get("parent_cluster_id").map(String::as_str), Some("shared:databases"));
        let bq = exp_dbs.nodes.iter().find(|n| n.id == "db:bq-shared").unwrap();
        assert_eq!(bq.props.get("parent_cluster_id").map(String::as_str), Some("shared:databases"));
        assert!(exp_dbs.nodes.iter().all(|n| n.id != "db:pg-private"));
    }
}
