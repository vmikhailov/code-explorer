//! Exact port of C# `ArchitectureViewEngine.cs`, `ArchitectureViewEngine.Topology.cs`,
//! `ArchitectureViewEngine.Subgraphs.cs`, and `ArchitectureViewEngine.DomainMap.cs`
//! for 1-to-1 WebSocket & REST `GraphDataDto` parity (`c1`, `layers`, `ServiceFlow`, `DomainArchitecture`).

use crate::mutations::load_domains_config;
use crate::routes::ServerContext;
use ce_ontology::{
    BrokerKind, DatabaseCategoryKind, DatabaseEngineKind, NodeKind, RelationshipKind, Urn,
    decode_node_kind, decode_rel_kind, node_kinds_in_sql, rel_kinds_in_sql,
};
use ce_storage::GraphStore;
use serde_json::{Map, Value, json};
use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::path::Path;

#[derive(Debug, Clone)]
pub struct TopoNode {
    pub id: String,
    pub kind: String,
    pub name: String,
    pub display_name: Option<String>,
    pub file_path: Option<String>,
    pub line_start: Option<i64>,
    pub line_end: Option<i64>,
    pub parent_id: Option<String>,
    pub props: BTreeMap<String, String>,
}

impl TopoNode {
    pub fn to_json(&self) -> Value {
        let mut obj = Map::new();
        obj.insert("id".into(), json!(self.id));
        obj.insert("kind".into(), json!(self.kind));
        obj.insert("name".into(), json!(self.name));
        if let Some(ref d) = self.display_name {
            obj.insert("displayName".into(), json!(d));
        }
        if let Some(ref fp) = self.file_path {
            obj.insert("filePath".into(), json!(fp));
        }
        if let Some(ls) = self.line_start {
            obj.insert("lineStart".into(), json!(ls));
        }
        if let Some(le) = self.line_end {
            obj.insert("lineEnd".into(), json!(le));
        }
        if let Some(ref pid) = self.parent_id {
            obj.insert("parentId".into(), json!(pid));
        }
        let mut pmap = Map::with_capacity(self.props.len());
        for (k, v) in &self.props {
            pmap.insert(k.clone(), json!(v));
        }
        obj.insert("properties".into(), Value::Object(pmap));
        Value::Object(obj)
    }
}

#[derive(Debug, Clone)]
pub struct TopoEdge {
    pub id: String,
    pub source: String,
    pub target: String,
    pub kind: String,
    pub category: String,
    pub is_transitive: bool,
    pub is_inferred: bool,
    pub props: BTreeMap<String, String>,
}

impl TopoEdge {
    pub fn to_json(&self) -> Value {
        let mut obj = Map::new();
        obj.insert("id".into(), json!(self.id));
        obj.insert("source".into(), json!(self.source));
        obj.insert("target".into(), json!(self.target));
        obj.insert("kind".into(), json!(self.kind));
        obj.insert("category".into(), json!(self.category));
        if self.is_transitive {
            obj.insert("isTransitive".into(), json!(true));
        }
        if self.is_inferred {
            obj.insert("isInferred".into(), json!(true));
        }
        let mut pmap = Map::with_capacity(self.props.len());
        for (k, v) in &self.props {
            pmap.insert(k.clone(), json!(v));
        }
        obj.insert("properties".into(), Value::Object(pmap));
        Value::Object(obj)
    }
}

#[derive(Debug, Clone)]
pub struct TopoGraph {
    pub nodes: Vec<TopoNode>,
    pub edges: Vec<TopoEdge>,
    pub metadata: BTreeMap<String, String>,
}

impl TopoGraph {
    pub fn to_json(&self) -> Value {
        let nodes: Vec<Value> = self.nodes.iter().map(TopoNode::to_json).collect();
        let edges: Vec<Value> = self.edges.iter().map(TopoEdge::to_json).collect();
        let mut meta = Map::with_capacity(self.metadata.len());
        for (k, v) in &self.metadata {
            meta.insert(k.clone(), json!(v));
        }
        json!({
            "nodes": nodes,
            "edges": edges,
            "metadata": Value::Object(meta)
        })
    }
}

#[derive(Debug, Clone)]
pub struct DomainProjectInfo {
    pub id: String,
    pub name: String,
    pub kind: String,
    pub role: Option<String>,
    pub primary_role: Option<String>,
    pub secondary_roles: Vec<String>,
    pub file_path: Option<String>,
    pub is_library: bool,
}

#[derive(Debug, Clone)]
pub struct DomainEntity {
    pub id: String,
    pub name: String,
    pub display_name: String,
    pub domain: Option<String>,
    pub domain_display_name: Option<String>,
    pub kind: String,
    pub primary_role: Option<String>,
    pub secondary_roles: Option<Vec<String>>,
    pub display_tag: String,
    pub zone: String,
    pub bg_color: String,
    pub border_color: String,
    pub size: i32,
    pub framework: Option<String>,
    pub language: Option<String>,
    pub primary_file_path: Option<String>,
    pub props: BTreeMap<String, String>,
    pub projects: Vec<DomainProjectInfo>,
    pub inbound_calls_count: usize,
    pub outbound_calls_count: usize,
    pub db_count: usize,
    pub messaging_count: usize,
}

#[derive(Debug, Clone)]
pub struct DomainMacroEdge {
    pub id: String,
    pub source: String,
    pub target: String,
    pub category: String,
    pub label: String,
    pub count: usize,
    pub is_transitive: bool,
    pub is_inferred: bool,
}

#[derive(Debug, Clone, Default)]
pub struct DomainStats {
    pub services: usize,
    pub libraries: usize,
    pub cli_tools: usize,
    pub workers: usize,
    pub databases: usize,
    pub topics: usize,
    pub external: usize,
    pub ingress: usize,
    pub service_calls: usize,
    pub messages: usize,
    pub total_domains: usize,
}

#[derive(Debug, Clone)]
pub struct DomainArchitecture {
    pub nodes: Vec<DomainEntity>,
    pub edges: Vec<DomainMacroEdge>,
    pub stats: DomainStats,
}

struct LayerSpec {
    id: &'static str,
    name: &'static str,
    order: &'static str,
    color: &'static str,
    icon: &'static str,
}

const LAYER_INGRESS: LayerSpec = LayerSpec {
    id: "layer_ingress",
    name: "Ingress",
    order: "0",
    color: "#fbbf24",
    icon: "⚡",
};
const LAYER_COMPONENTS: LayerSpec = LayerSpec {
    id: "layer_components",
    name: "Components",
    order: "1",
    color: "#c084fc",
    icon: "🧩",
};
const LAYER_EGRESS: LayerSpec = LayerSpec {
    id: "layer_egress",
    name: "Egress",
    order: "2",
    color: "#38bdf8",
    icon: "📤",
};
const LAYER_FOUNDATION: LayerSpec = LayerSpec {
    id: "layer_foundation",
    name: "Storage & Foundation",
    order: "3",
    color: "#34d399",
    icon: "🗄️",
};

const LAYER_NODE_PROP_KEYS: &[&str] = &["layerName", "layerOrder", "layerColor", "layerIcon"];

const SERVICE_PREFIXES: &[&str] = &[
    "service-",
    "srv-",
];

fn is_generic_db_or_default(s: &str) -> bool {
    let t = s.trim();
    t.eq_ignore_ascii_case("Database") || t.eq_ignore_ascii_case("default")
}

fn is_dotnet_lang_or_pt(s: &str) -> bool {
    matches!(
        s.to_ascii_lowercase().as_str(),
        "csharp" | "dotnet" | "aspnet" | "c#"
    )
}

fn is_topic_node_or_urn(kind: &str, id: &str) -> bool {
    NodeKind::from_label(kind) == Some(NodeKind::Topic)
        || Urn::try_parse(id).is_some_and(|u| {
            matches!(u.domain.to_ascii_lowercase().as_str(), "topic" | "top")
                || u.sub_domain.is_some_and(|s| s.eq_ignore_ascii_case("topic"))
        })
}

fn is_invalid_topic_display(nm: &str) -> bool {
    let nm_trim = nm.trim();
    nm_trim.is_empty()
        || nm_trim.starts_with(':')
        || nm_trim.contains("://")
        || matches!(
            nm.to_ascii_lowercase().as_str(),
            "topic" | "string" | "undefined"
        )
}

fn topic_urn_is_in_process(id_low: &str) -> bool {
    id_low
        .split(':')
        .any(BrokerKind::is_in_process_label)
}

fn is_internal_topic_props(id_low: &str, broker: &str, props: &BTreeMap<String, String>) -> bool {
    BrokerKind::is_in_process_label(broker)
        || props
            .get("is_internal")
            .is_some_and(|v| v.eq_ignore_ascii_case("true") || v == "1")
        || props
            .get("scope")
            .is_some_and(|v| v.eq_ignore_ascii_case("internal"))
        || topic_urn_is_in_process(id_low)
}

fn is_internal_cluster_dns_host(host_low: &str) -> bool {
    matches!(host_low.rsplit('.').next(), Some("local" | "svc" | "internal"))
}

fn is_template_target(props: &BTreeMap<String, String>) -> bool {
    props.get("target_kind").is_some_and(|tk| {
        matches!(
            ce_ontology::TargetRefKind::from_label(tk),
            Some(ce_ontology::TargetRefKind::TemplateExpr | ce_ontology::TargetRefKind::Dynamic)
        )
    })
}

fn is_excluded_external_node(node: &TopoNode, low_id: &str, nm: &str) -> bool {
    is_template_target(&node.props)
        || low_id.contains("unknown-service")
        || matches!(nm.trim(), "*" | "unknown-service" | "httprequest")
        || !ce_semantics::ast_common::is_valid_external_service_host(nm)
        || nm.contains('=')
}

struct RawNodeRow {
    id: String,
    kind: String,
    name: String,
    path: String,
    props: BTreeMap<String, String>,
}

impl RawNodeRow {
    fn prop(&self, k: &str) -> &str {
        self.props.get(k).map(String::as_str).unwrap_or("")
    }
}

/// Builds `SystemContext` (`is_c1 = true`) or `Tiers` (`is_c1 = false`) `GraphDataDto` JSON.
pub fn build_system_context_or_tiers_json(
    ctx: &ServerContext,
    include_libs: bool,
    is_c1: bool,
) -> Result<Value, String> {
    build_system_context_or_tiers_json_with_opts(ctx, include_libs, false, is_c1)
}

/// Builds `SystemContext` (`is_c1 = true`) or `Tiers` (`is_c1 = false`) `GraphDataDto` JSON with `shared_databases_only`.
pub fn build_system_context_or_tiers_json_with_opts(
    ctx: &ServerContext,
    include_libs: bool,
    shared_databases_only: bool,
    is_c1: bool,
) -> Result<Value, String> {
    let store = ctx.open_store()?;
    let mut graph = build_base_architecture_topology(
        &store,
        &ctx.workspace_root,
        include_libs,
        true,
        shared_databases_only,
    )?;
    if is_c1 {
        graph.metadata.insert("view".into(), "SystemContext".into());
        graph.metadata.insert("level".into(), "C1".into());
        graph.metadata.insert("graphType".into(), "architecture".into());
    } else {
        graph.metadata.insert("view".into(), "Tiers".into());
        graph.metadata.insert("level".into(), "Tiers".into());
        graph.metadata.insert("graphType".into(), "tiers".into());
    }
    Ok(graph.to_json())
}

/// Builds `ServiceFlow` (`C2`, `GET_DEPENDENCIES_REQUEST`, `/api/dependencies`) matching C# `GetServiceFlowViewAsync`.
pub fn build_service_flow_json(ctx: &ServerContext, scope: Option<&str>) -> Result<Value, String> {
    let store = ctx.open_store()?;
    let arch = build_base_architecture_topology(&store, &ctx.workspace_root, true, true, false)?;
    let all_projects_json = arch
        .metadata
        .get("allProjects")
        .cloned()
        .unwrap_or_else(|| "[]".into());
    let project_paths_json = arch
        .metadata
        .get("projectPaths")
        .cloned()
        .unwrap_or_else(|| "{}".into());
    let all_projects: Vec<String> = serde_json::from_str(&all_projects_json).unwrap_or_default();

    let mut metadata = BTreeMap::new();
    metadata.insert("view".into(), "ServiceFlow".into());
    metadata.insert("level".into(), "C2".into());
    metadata.insert("scope".into(), scope.unwrap_or("").into());
    metadata.insert("graphType".into(), "flow".into());
    metadata.insert("allProjects".into(), all_projects_json);
    metadata.insert("projectPaths".into(), project_paths_json);

    if all_projects.is_empty() {
        return Ok(TopoGraph {
            nodes: Vec::new(),
            edges: Vec::new(),
            metadata,
        }
        .to_json());
    }

    let mut target_name = match scope {
        Some(s) if !s.trim().is_empty() => s.to_owned(),
        _ => all_projects[0].clone(),
    };

    let find_center = |tname: &str| -> Option<&TopoNode> {
        arch.nodes
            .iter()
            .find(|n| {
                is_project_node_kind(&n.kind)
                    && (n.name.eq_ignore_ascii_case(tname)
                        || n.display_name
                            .as_deref()
                            .is_some_and(|d| d.eq_ignore_ascii_case(tname))
                        || n.id.eq_ignore_ascii_case(tname)
                        || n.file_path
                            .as_deref()
                            .is_some_and(|fp| fp.eq_ignore_ascii_case(tname))
                        || Urn::try_parse(&n.id)
                            .filter(Urn::is_project)
                            .and_then(|u| u.path.or(u.name))
                            .is_some_and(|rest| {
                                rest.trim_end_matches(':').eq_ignore_ascii_case(tname)
                            }))
            })
            .or_else(|| {
                arch.nodes.iter().find(|n| {
                    n.name.eq_ignore_ascii_case(tname)
                        || n.display_name
                            .as_deref()
                            .is_some_and(|d| d.eq_ignore_ascii_case(tname))
                        || n.id.eq_ignore_ascii_case(tname)
                })
            })
    };

    let mut center_opt = find_center(&target_name);
    if center_opt.is_none() && target_name != all_projects[0] {
        target_name = all_projects[0].clone();
        center_opt = arch.nodes.iter().find(|n| {
            is_project_node_kind(&n.kind)
                && (n.name.eq_ignore_ascii_case(&target_name)
                    || n.id.eq_ignore_ascii_case(&target_name))
        });
    }

    let Some(center_node) = center_opt else {
        return Ok(TopoGraph {
            nodes: Vec::new(),
            edges: Vec::new(),
            metadata,
        }
        .to_json());
    };

    let center_id = center_node.id.clone();
    metadata.insert("selectedProject".into(), center_node.name.clone());

    let mut out_nodes: Vec<TopoNode> = Vec::new();
    let mut out_edges: Vec<TopoEdge> = Vec::new();

    let mut center_clone = center_node.clone();
    center_clone.props.insert("column".into(), "center".into());
    if !center_clone.props.contains_key("role") {
        center_clone.props.insert("role".into(), "target".into());
    }
    out_nodes.push(center_clone);

    let mut node_lookup: HashMap<String, &TopoNode> = HashMap::new();
    for n in &arch.nodes {
        node_lookup
            .entry(n.id.to_ascii_lowercase())
            .or_insert(n);
    }
    let mut added_ids: HashSet<String> = HashSet::new();
    added_ids.insert(center_id.to_ascii_lowercase());

    let mut add_neighbor_node = |src: &TopoNode, column: &str, role: &str| {
        if added_ids.insert(src.id.to_ascii_lowercase()) {
            let mut n_clone = src.clone();
            n_clone.props.insert("column".into(), column.into());
            let existing_role = n_clone.props.get("role").map(String::as_str).unwrap_or("");
            if !n_clone.props.contains_key("role")
                || existing_role.eq_ignore_ascii_case("inbound")
                || existing_role.eq_ignore_ascii_case("outbound")
                || existing_role.eq_ignore_ascii_case("target")
            {
                n_clone.props.insert("role".into(), role.into());
            } else {
                n_clone.props.insert("flow_direction".into(), role.into());
            }
            out_nodes.push(n_clone);
        }
    };

    let mut add_neighbor_edge =
        |from: &str, to: &str, kind_str: &str, cat_str: &str, props: &BTreeMap<String, String>| {
            let mut e_props = props.clone();
            if !e_props.contains_key("dependency_type") {
                e_props.insert("dependency_type".into(), cat_str.into());
            }
            if !e_props.contains_key("category") {
                e_props.insert("category".into(), cat_str.into());
            }
            let exists = out_edges
                .iter()
                .any(|e| e.source == from && e.target == to && e.kind == kind_str);
            if !exists {
                out_edges.push(TopoEdge {
                    id: format!("{from}->{to}:{kind_str}"),
                    source: from.to_owned(),
                    target: to.to_owned(),
                    kind: kind_str.to_owned(),
                    category: cat_str.to_owned(),
                    is_transitive: false,
                    is_inferred: false,
                    props: e_props,
                });
            }
        };

    for edge in &arch.edges {
        if edge.source.eq_ignore_ascii_case(&center_id)
            && !edge.target.eq_ignore_ascii_case(&center_id)
        {
            if let Some(&tgt_node) = node_lookup.get(&edge.target.to_ascii_lowercase()) {
                if tgt_node.kind == "Topic" && edge.kind == "SUBSCRIBES_TO" {
                    add_neighbor_node(tgt_node, "left", "topic");
                    add_neighbor_edge(
                        &tgt_node.id,
                        &center_id,
                        "SUBSCRIBES",
                        "messaging",
                        &edge.props,
                    );
                } else {
                    let role = match NodeKind::from_label(&tgt_node.kind) {
                        Some(NodeKind::Database) => "database",
                        Some(NodeKind::ExternalService) => "service",
                        Some(NodeKind::Topic) => "topic",
                        _ => "outbound",
                    };
                    let cat = if !edge.category.is_empty() {
                        edge.category.as_str()
                    } else {
                        match NodeKind::from_label(&tgt_node.kind) {
                            Some(NodeKind::Database) => "database",
                            Some(NodeKind::ExternalService) => "service_call",
                            Some(NodeKind::Topic) => "messaging",
                            Some(NodeKind::Package) => "library",
                            _ if RelationshipKind::from_label(&edge.kind)
                                == Some(RelationshipKind::Library) =>
                            {
                                "library"
                            }
                            _ => "service_call",
                        }
                    };
                    add_neighbor_node(tgt_node, "right", role);
                    add_neighbor_edge(&center_id, &tgt_node.id, &edge.kind, cat, &edge.props);
                }
            }
        } else if edge.target.eq_ignore_ascii_case(&center_id)
            && !edge.source.eq_ignore_ascii_case(&center_id)
            && let Some(&src_node) = node_lookup.get(&edge.source.to_ascii_lowercase())
        {
            let role = if src_node.kind == "Topic" {
                "topic"
            } else {
                "inbound"
            };
            let cat = if !edge.category.is_empty() {
                edge.category.as_str()
            } else if src_node.kind == "Topic" {
                "messaging"
            } else if edge.kind == "LIBRARY" {
                "library"
            } else {
                "service_call"
            };
            add_neighbor_node(src_node, "left", role);
            add_neighbor_edge(&src_node.id, &center_id, &edge.kind, cat, &edge.props);
        }
    }

    Ok(TopoGraph {
        nodes: out_nodes,
        edges: out_edges,
        metadata,
    }
    .to_json())
}

/// Builds `DomainArchitecture` matching C# `GetDomainArchitectureAsync(includeLibraries)`.
pub fn build_domain_architecture(
    store: &GraphStore,
    workspace_root: &Path,
    include_libraries: bool,
) -> Result<DomainArchitecture, String> {
    let explicit_domains = load_explicit_domain_overrides(workspace_root);
    let arch = build_base_architecture_topology(store, workspace_root, true, true, false)?;

    let mut proj_to_domain: HashMap<String, String> = HashMap::new();
    let mut domain_projects: HashMap<String, Vec<DomainProjectInfo>> = HashMap::new();
    let mut domain_primary: HashMap<String, TopoNode> = HashMap::new();
    let mut domain_zone: HashMap<String, String> = HashMap::new();
    let mut domain_order: Vec<String> = Vec::new();
    let mut domain_name_map: HashMap<
        String,
        (String, String, Option<String>, Option<String>),
    > = HashMap::new();
    let mut entity_domain_map: HashMap<String, (String, String)> = HashMap::new();

    for node in &arch.nodes {
        if !is_project_node_kind(&node.kind) {
            continue;
        }
        let role_prop = node.props.get("role").map(String::as_str).unwrap_or("");
        let ek_prop = node
            .props
            .get("entity_kind")
            .map(String::as_str)
            .unwrap_or("");
        if matches!(
            NodeKind::from_label(&node.kind),
            Some(NodeKind::TestSuite | NodeKind::Test)
        ) || matches!(
            NodeKind::from_label(role_prop),
            Some(NodeKind::TestSuite | NodeKind::Test)
        ) || matches!(
            NodeKind::from_label(ek_prop),
            Some(NodeKind::TestSuite | NodeKind::Test)
        ) {
            continue;
        }
        if is_aspire_orchestrator(node) || is_workspace_aggregator_props(&node.props) {
            continue;
        }

        let (group_key, group_disp, is_ingress_hint) =
            extract_domain_key(node, &explicit_domains);
        if is_test_or_docs_project_or_domain(node, &group_key, &group_disp) {
            continue;
        }

        let is_lib = is_library_project(node);
        let raw_norm = normalize_service_name(&node.name).to_ascii_lowercase();
        let norm = if raw_norm.trim().is_empty() {
            node.name.trim().to_ascii_lowercase()
        } else {
            raw_norm.clone()
        };
        let domain_key = if is_lib {
            format!("library:{norm}")
        } else {
            format!("service:{norm}")
        };
        let domain_disp = if raw_norm.trim().is_empty() || !node.name.trim().is_empty() {
            node.name.clone()
        } else {
            norm.clone()
        };

        // `WorkspaceConventions.DomainDetectionEnabled` defaults to false in C#:
        // only populate `entityDomainMap` when an explicit override exists in `domains.json`.
        if try_get_explicit_domain(&node.name, node.file_path.as_deref(), &explicit_domains)
            .is_some()
        {
            entity_domain_map.insert(domain_key.clone(), (group_key, group_disp));
        }

        proj_to_domain.insert(node.id.to_ascii_lowercase(), domain_key.clone());
        proj_to_domain.insert(node.name.to_ascii_lowercase(), domain_key.clone());

        let compute_is_ingress = |n: &TopoNode| -> bool {
            let r = n.props.get("role").map(String::as_str).unwrap_or("");
            let l = n.props.get("layer").map(String::as_str).unwrap_or("");
            let lid = n.props.get("layerId").map(String::as_str).unwrap_or("");
            let nk = NodeKind::from_label(&n.kind);
            let rk = NodeKind::from_label(r);
            (matches!(nk, Some(NodeKind::App | NodeKind::Ingress))
                || rk == Some(NodeKind::App)
                || l.eq_ignore_ascii_case(LAYER_INGRESS.id)
                || lid.eq_ignore_ascii_case(LAYER_INGRESS.id)
                || is_ingress_hint)
                && !matches!(nk, Some(NodeKind::Worker | NodeKind::CliTool))
                && !matches!(rk, Some(NodeKind::Worker | NodeKind::CliTool))
        };

        if !domain_projects.contains_key(&domain_key) {
            domain_order.push(domain_key.clone());
            domain_projects.insert(domain_key.clone(), Vec::new());
            let is_ing = !is_lib && compute_is_ingress(node);
            domain_zone.insert(
                domain_key.clone(),
                if is_ing { "ingress" } else { "service" }.into(),
            );
            let fw = node.props.get("framework").cloned();
            let lang = node
                .props
                .get("language")
                .cloned()
                .or_else(|| node.props.get("project_type").cloned());
            domain_name_map.insert(
                domain_key.clone(),
                (node.name.clone(), domain_disp.clone(), fw, lang),
            );
        }

        let mut resolved_kind = node.kind.clone();
        if resolved_kind == "Project" {
            match NodeKind::from_label(role_prop) {
                Some(NodeKind::CliTool) => resolved_kind = "CliTool".into(),
                Some(NodeKind::App) => resolved_kind = "App".into(),
                Some(NodeKind::Worker) => resolved_kind = "Worker".into(),
                Some(NodeKind::Library | NodeKind::SharedLibrary) => {
                    resolved_kind = if is_architectural_subsystem(node) {
                        "Service".into()
                    } else {
                        "Library".into()
                    };
                }
                _ if role_prop == "ScriptProject" => resolved_kind = "CliTool".into(),
                _ => {}
            }
        }

        if let Some(p_list) = domain_projects.get_mut(&domain_key) {
            p_list.push(DomainProjectInfo {
                id: node.id.clone(),
                name: node.name.clone(),
                kind: resolved_kind,
                role: node.props.get("role").cloned(),
                primary_role: node
                    .props
                    .get("primary_role")
                    .cloned()
                    .or_else(|| node.props.get("role").cloned()),
                secondary_roles: parse_secondary_roles(
                    node.props.get("secondary_roles").map(String::as_str),
                ),
                file_path: node.file_path.clone(),
                is_library: is_lib,
            });
        }

        let replace_primary = match domain_primary.get(&domain_key) {
            None => true,
            Some(curr) => is_library_project(curr) && !is_lib,
        };
        if replace_primary {
            domain_primary.insert(domain_key.clone(), node.clone());
            if !is_lib {
                let fw = node.props.get("framework").cloned();
                let lang = node
                    .props
                    .get("language")
                    .cloned()
                    .or_else(|| node.props.get("project_type").cloned());
                domain_name_map.insert(
                    domain_key.clone(),
                    (node.name.clone(), domain_disp, fw, lang),
                );
                let is_ing = compute_is_ingress(node);
                domain_zone.insert(
                    domain_key,
                    if is_ing { "ingress" } else { "service" }.into(),
                );
            }
        }
    }

    let mut db_order: Vec<String> = Vec::new();
    let mut db_nodes: HashMap<String, TopoNode> = HashMap::new();
    let mut topic_order: Vec<String> = Vec::new();
    let mut topic_nodes: HashMap<String, TopoNode> = HashMap::new();
    let mut ext_order: Vec<String> = Vec::new();
    let mut ext_nodes: HashMap<String, TopoNode> = HashMap::new();

    for node in &arch.nodes {
        let low_id = node.id.to_ascii_lowercase();
        if node.kind == "Database" {
            if !db_nodes.contains_key(&low_id) {
                db_order.push(low_id.clone());
            }
            db_nodes.insert(low_id.clone(), node.clone());
            proj_to_domain.insert(low_id, node.id.clone());
        } else if node.kind == "Topic" {
            if is_internal_topic_node(node) {
                continue;
            }
            let nm = node
                .display_name
                .as_deref()
                .unwrap_or(&node.name);
            if is_invalid_topic_display(nm) {
                continue;
            }
            if !topic_nodes.contains_key(&low_id) {
                topic_order.push(low_id.clone());
            }
            topic_nodes.insert(low_id.clone(), node.clone());
            proj_to_domain.insert(low_id, node.id.clone());
        } else if node.kind == "ExternalService" {
            let nm = node
                .display_name
                .as_deref()
                .unwrap_or(&node.name);
            if is_excluded_external_node(node, &low_id, nm) {
                continue;
            }
            if !ext_nodes.contains_key(&low_id) {
                ext_order.push(low_id.clone());
            }
            ext_nodes.insert(low_id.clone(), node.clone());
            proj_to_domain.insert(low_id, node.id.clone());
        }
    }

    let mut macro_edge_order: Vec<String> = Vec::new();
    let mut macro_edges: HashMap<String, DomainMacroEdge> = HashMap::new();
    let mut in_calls: HashMap<String, usize> = HashMap::new();
    let mut out_calls: HashMap<String, usize> = HashMap::new();
    let mut db_usage: HashMap<String, HashSet<String>> = HashMap::new();
    let mut msg_usage: HashMap<String, HashSet<String>> = HashMap::new();

    for edge in &arch.edges {
        let s_low = edge.source.to_ascii_lowercase();
        let t_low = edge.target.to_ascii_lowercase();
        let src_dom = proj_to_domain
            .get(&s_low)
            .cloned()
            .or_else(|| db_nodes.get(&s_low).map(|n| n.id.clone()))
            .or_else(|| topic_nodes.get(&s_low).map(|n| n.id.clone()));
        let tgt_dom = proj_to_domain
            .get(&t_low)
            .cloned()
            .or_else(|| db_nodes.get(&t_low).map(|n| n.id.clone()))
            .or_else(|| topic_nodes.get(&t_low).map(|n| n.id.clone()))
            .or_else(|| ext_nodes.get(&t_low).map(|n| n.id.clone()));

        let (Some(mut src_domain), Some(mut tgt_domain)) = (src_dom, tgt_dom) else {
            continue;
        };
        if src_domain.eq_ignore_ascii_case(&tgt_domain) {
            continue;
        }
        let sd_low = src_domain.to_ascii_lowercase();
        let td_low = tgt_domain.to_ascii_lowercase();

        let is_topic_src = topic_nodes.contains_key(&sd_low);
        let is_topic_tgt = topic_nodes.contains_key(&td_low);
        let is_topic_edge = is_topic_src || is_topic_tgt;

        let edge_rk = RelationshipKind::from_label(&edge.kind);
        let (cat, label): (&str, &str) =
            if db_nodes.contains_key(&td_low) || edge.category == "database" || edge_rk == Some(RelationshipKind::UsesDb)
            {
                db_usage
                    .entry(sd_low.clone())
                    .or_default()
                    .insert(td_low.clone());
                ("database", "USES_DB")
            } else if is_topic_edge {
                let is_pub =
                    matches!(edge_rk, Some(RelationshipKind::PublishesTo | RelationshipKind::PublishedBy))
                        || edge.kind == "PUBLISHES";
                let is_sub = !is_pub
                    && (matches!(
                        edge_rk,
                        Some(RelationshipKind::SubscribesTo | RelationshipKind::SubscribedBy)
                    ) || edge.kind == "SUBSCRIBES"
                        || (is_topic_src && !is_topic_tgt));
                if is_topic_tgt {
                    msg_usage
                        .entry(sd_low.clone())
                        .or_default()
                        .insert(td_low.clone());
                } else if is_topic_src {
                    msg_usage
                        .entry(td_low.clone())
                        .or_default()
                        .insert(sd_low.clone());
                }
                if is_sub && is_topic_tgt && !is_topic_src {
                    // Canonical event-flow direction for subscriptions: Topic -> Service
                    std::mem::swap(&mut src_domain, &mut tgt_domain);
                } else if is_pub && is_topic_src && !is_topic_tgt {
                    // Canonical event-flow direction for publications: Service -> Topic
                    std::mem::swap(&mut src_domain, &mut tgt_domain);
                }
                ("messaging", if is_sub { "SUBSCRIBES" } else { "PUBLISHES" })
            } else if ext_nodes.contains_key(&td_low) {
                ("external", "CALLS")
            } else if matches!(
                edge_rk,
                Some(
                    RelationshipKind::SubscribesTo
                        | RelationshipKind::SubscribedBy
                        | RelationshipKind::PublishesTo
                        | RelationshipKind::PublishedBy
                )
            ) {
                continue;
            } else if edge_rk == Some(RelationshipKind::Deploys) || edge.category == "deployment" {
                ("deployment", "DEPLOYS")
            } else if edge_rk == Some(RelationshipKind::Tests)
                || edge.category == "test"
                || edge.category == "testing"
            {
                ("test", "TESTS")
            } else if edge_rk == Some(RelationshipKind::Library)
                || edge.category == "library"
                || (edge_rk == Some(RelationshipKind::DependsOn) && edge.category != "service_call")
            {
                let is_tgt_lib = td_low.starts_with("library:")
                    || domain_primary
                        .get(&tgt_domain)
                        .is_some_and(is_library_project);
                if !is_tgt_lib {
                    continue;
                }
                ("library", "DEPENDS_ON")
            } else {
                ("service_call", "CALLS")
            };

        if cat == "service_call" {
            *out_calls.entry(sd_low.clone()).or_insert(0) += 1;
            *in_calls.entry(td_low.clone()).or_insert(0) += 1;
        }

        let edge_id = format!("{src_domain}->{tgt_domain}:{cat}");
        let edge_key_low = edge_id.to_ascii_lowercase();
        if let Some(existing) = macro_edges.get_mut(&edge_key_low) {
            existing.count += 1;
            existing.is_transitive |= edge.is_transitive;
            existing.is_inferred |= edge.is_inferred;
        } else {
            macro_edge_order.push(edge_key_low.clone());
            macro_edges.insert(
                edge_key_low,
                DomainMacroEdge {
                    id: edge_id,
                    source: src_domain,
                    target: tgt_domain,
                    category: cat.into(),
                    label: label.into(),
                    count: 1,
                    is_transitive: edge.is_transitive,
                    is_inferred: edge.is_inferred,
                },
            );
        }
    }

    let mut stats = DomainStats::default();
    let mut nodes: Vec<DomainEntity> = Vec::new();

    for domain_id in &domain_order {
        let Some((meta_name, meta_disp, meta_fw, meta_lang)) = domain_name_map.get(domain_id)
        else {
            continue;
        };
        let projects = domain_projects
            .get(domain_id)
            .cloned()
            .unwrap_or_default();
        let primary = domain_primary.get(domain_id);

        let is_lib_domain = if !projects.is_empty() {
            projects.iter().all(|p| {
                p.is_library
                    || matches!(
                        NodeKind::from_label(&p.kind),
                        Some(NodeKind::Library | NodeKind::SharedLibrary)
                    )
            })
        } else {
            primary.is_some_and(is_library_project)
        };

        if is_lib_domain && !include_libraries {
            continue;
        }

        let mut zone = domain_zone
            .get(domain_id)
            .cloned()
            .unwrap_or_else(|| "service".into());
        let primary_kind = primary
            .map(|p| p.kind.as_str())
            .or_else(|| {
                projects
                    .iter()
                    .find(|p| !p.is_library)
                    .map(|p| p.kind.as_str())
            })
            .unwrap_or("Service");
        let primary_role = primary
            .and_then(|p| p.props.get("role").map(String::as_str))
            .or_else(|| {
                projects
                    .iter()
                    .find(|p| !p.is_library)
                    .and_then(|p| p.role.as_deref())
            });
        let primary_ek = primary.and_then(|p| p.props.get("entity_kind").map(String::as_str));

        let primary_nk = NodeKind::from_label(primary_kind);
        let primary_rk = primary_role.and_then(NodeKind::from_label);
        let primary_ekk = primary_ek.and_then(NodeKind::from_label);

        let is_cli = primary_nk == Some(NodeKind::CliTool)
            || primary_rk == Some(NodeKind::CliTool)
            || primary_ekk == Some(NodeKind::CliTool)
            || primary_role == Some("ScriptProject")
            || primary_ek == Some("ScriptProject");
        let is_app = !is_cli
            && (primary_nk == Some(NodeKind::App) || primary_rk == Some(NodeKind::App));
        let is_worker = !is_cli
            && !is_app
            && (primary_nk == Some(NodeKind::Worker) || primary_rk == Some(NodeKind::Worker));

        let (tag, node_kind, bg_color, border_color, size) = if is_lib_domain {
            stats.libraries += 1;
            zone = "service".into();
            (":Library", "Library", "#4b5563", "#1f2937", 46)
        } else if is_cli {
            stats.cli_tools += 1;
            (":CLI", "CliTool", "#d97706", "#92400e", 50)
        } else if is_app {
            stats.ingress += 1;
            (":App", "App", "#0288d1", "#01579b", 54)
        } else if is_worker {
            stats.workers += 1;
            (":Worker", "Worker", "#c026d3", "#86198f", 48)
        } else {
            stats.services += 1;
            (":Service", "Service", "#e53935", "#7f1d1d", 50)
        };

        let eff_primary_role = primary
            .and_then(|p| p.props.get("primary_role").cloned())
            .or_else(|| primary_role.map(str::to_owned));
        let mut eff_sec_roles = parse_secondary_roles(
            primary.and_then(|p| p.props.get("secondary_roles").map(String::as_str)),
        );
        if eff_sec_roles.is_empty() {
            for p in &projects {
                if !p.secondary_roles.is_empty() {
                    eff_sec_roles.clone_from(&p.secondary_roles);
                    break;
                }
            }
        }

        let mut entity_props = primary.map_or_else(BTreeMap::new, |p| p.props.clone());
        if let Some(ref pr) = eff_primary_role
            && !pr.is_empty()
        {
            entity_props.insert("primary_role".into(), pr.clone());
        }
        if !eff_sec_roles.is_empty()
            && let Ok(s) = serde_json::to_string(&eff_sec_roles)
        {
            entity_props.insert("secondary_roles".into(), s);
        }

        let member_of = entity_domain_map.get(domain_id);
        let d_low = domain_id.to_ascii_lowercase();

        nodes.push(DomainEntity {
            id: domain_id.clone(),
            name: meta_name.clone(),
            display_name: meta_disp.clone(),
            domain: member_of.map(|m| m.0.clone()),
            domain_display_name: member_of.map(|m| m.1.clone()),
            kind: node_kind.into(),
            primary_role: eff_primary_role,
            secondary_roles: if eff_sec_roles.is_empty() {
                None
            } else {
                Some(eff_sec_roles)
            },
            display_tag: tag.into(),
            zone,
            bg_color: bg_color.into(),
            border_color: border_color.into(),
            size,
            framework: meta_fw.clone(),
            language: meta_lang.clone(),
            primary_file_path: primary
                .and_then(|p| p.file_path.clone())
                .or_else(|| projects.first().and_then(|p| p.file_path.clone())),
            props: entity_props,
            projects,
            inbound_calls_count: in_calls.get(&d_low).copied().unwrap_or(0),
            outbound_calls_count: out_calls.get(&d_low).copied().unwrap_or(0),
            db_count: db_usage.get(&d_low).map_or(0, HashSet::len),
            messaging_count: msg_usage.get(&d_low).map_or(0, HashSet::len),
        });
    }

    let mut used_endpoints: HashSet<String> = HashSet::new();
    for k in &macro_edge_order {
        if let Some(e) = macro_edges.get(k) {
            used_endpoints.insert(e.source.to_ascii_lowercase());
            used_endpoints.insert(e.target.to_ascii_lowercase());
        }
    }

    for db_low in &db_order {
        if !used_endpoints.contains(db_low) {
            continue;
        }
        if let Some(db_node) = db_nodes.get(db_low) {
            stats.databases += 1;
            nodes.push(DomainEntity {
                id: db_node.id.clone(),
                name: db_node.name.clone(),
                display_name: db_node
                    .display_name
                    .clone()
                    .unwrap_or_else(|| db_node.name.clone()),
                domain: None,
                domain_display_name: None,
                kind: "Database".into(),
                primary_role: None,
                secondary_roles: None,
                display_tag: ":DB".into(),
                zone: "database".into(),
                bg_color: "#7b1fa2".into(),
                border_color: "#4a148c".into(),
                size: 46,
                framework: Some(
                    db_node
                        .props
                        .get("db_type")
                        .cloned()
                        .unwrap_or_else(|| "relational".into()),
                ),
                language: None,
                primary_file_path: None,
                props: BTreeMap::new(),
                projects: Vec::new(),
                inbound_calls_count: 0,
                outbound_calls_count: 0,
                db_count: 0,
                messaging_count: 0,
            });
        }
    }

    let total_topic_nodes = topic_nodes.len();
    for top_low in &topic_order {
        let is_used = used_endpoints.contains(top_low);
        if !is_used && total_topic_nodes > 25 {
            continue;
        }
        if let Some(t_node) = topic_nodes.get(top_low) {
            stats.topics += 1;
            nodes.push(DomainEntity {
                id: t_node.id.clone(),
                name: t_node.name.clone(),
                display_name: t_node
                    .display_name
                    .clone()
                    .unwrap_or_else(|| t_node.name.clone()),
                domain: None,
                domain_display_name: None,
                kind: "Topic".into(),
                primary_role: None,
                secondary_roles: None,
                display_tag: ":Topic".into(),
                zone: "topic".into(),
                bg_color: "#f59e0b".into(),
                border_color: "#b45309".into(),
                size: 44,
                framework: Some(
                    t_node
                        .props
                        .get("broker_type")
                        .cloned()
                        .unwrap_or_else(|| "Topic".into()),
                ),
                language: None,
                primary_file_path: None,
                props: BTreeMap::new(),
                projects: Vec::new(),
                inbound_calls_count: 0,
                outbound_calls_count: 0,
                db_count: 0,
                messaging_count: 0,
            });
        }
    }

    for ext_low in &ext_order {
        if !used_endpoints.contains(ext_low) {
            continue;
        }
        if let Some(ext_node) = ext_nodes.get(ext_low) {
            stats.external += 1;
            nodes.push(DomainEntity {
                id: ext_node.id.clone(),
                name: ext_node.name.clone(),
                display_name: ext_node
                    .display_name
                    .clone()
                    .unwrap_or_else(|| ext_node.name.clone()),
                domain: None,
                domain_display_name: None,
                kind: "ExternalService".into(),
                primary_role: None,
                secondary_roles: None,
                display_tag: ":External".into(),
                zone: "external".into(),
                bg_color: "#0d9488".into(),
                border_color: "#115e59".into(),
                size: 44,
                framework: Some(
                    ext_node
                        .props
                        .get("service_type")
                        .cloned()
                        .unwrap_or_else(|| "External".into()),
                ),
                language: None,
                primary_file_path: None,
                props: BTreeMap::new(),
                projects: Vec::new(),
                inbound_calls_count: 0,
                outbound_calls_count: 0,
                db_count: 0,
                messaging_count: 0,
            });
        }
    }

    let valid_ids: HashSet<String> = nodes.iter().map(|n| n.id.to_ascii_lowercase()).collect();
    let mut filtered_edges: Vec<DomainMacroEdge> = Vec::new();
    for k in macro_edge_order {
        if let Some(e) = macro_edges.remove(&k)
            && valid_ids.contains(&e.source.to_ascii_lowercase())
            && valid_ids.contains(&e.target.to_ascii_lowercase())
        {
            filtered_edges.push(e);
        }
    }

    stats.total_domains = nodes
        .iter()
        .filter(|n| {
            matches!(
                NodeKind::from_label(&n.kind),
                Some(
                    NodeKind::Service
                        | NodeKind::Ingress
                        | NodeKind::App
                        | NodeKind::CliTool
                        | NodeKind::Worker
                        | NodeKind::Library
                )
            )
        })
        .count();
    stats.service_calls = filtered_edges
        .iter()
        .filter(|e| e.category == "service_call")
        .map(|e| e.count)
        .sum();
    stats.messages = filtered_edges
        .iter()
        .filter(|e| e.category == "messaging")
        .map(|e| e.count)
        .sum();

    Ok(DomainArchitecture {
        nodes,
        edges: filtered_edges,
        stats,
    })
}

/// Converts a `DomainEntity` to a `TopoNode` matching C# `ClusterGraphProjector.ConvertDomainEntityToGraphNode`.
pub fn convert_domain_entity_to_topo_node(d: &DomainEntity) -> TopoNode {
    let mut props = BTreeMap::new();
    props.insert("displayTag".into(), d.display_tag.clone());
    props.insert("zone".into(), d.zone.clone());
    props.insert("bgColor".into(), d.bg_color.clone());
    props.insert("borderColor".into(), d.border_color.clone());
    props.insert("size".into(), d.size.to_string());
    props.insert("inboundCalls".into(), d.inbound_calls_count.to_string());
    props.insert("outboundCalls".into(), d.outbound_calls_count.to_string());
    props.insert("dbCount".into(), d.db_count.to_string());
    props.insert("messagingCount".into(), d.messaging_count.to_string());
    props.insert(
        "framework".into(),
        d.framework.clone().unwrap_or_default(),
    );
    props.insert(
        "language".into(),
        d.language.clone().unwrap_or_default(),
    );
    let entity_type_buf;
    let entity_type = match NodeKind::from_label(&d.kind) {
        Some(NodeKind::App) => "app",
        Some(NodeKind::Service) => "service",
        Some(NodeKind::Worker) => "worker",
        Some(NodeKind::CliTool) => "clitool",
        Some(NodeKind::Database) => "database",
        Some(NodeKind::Topic) => "topic",
        Some(NodeKind::ExternalService) => "external",
        Some(NodeKind::TestSuite) => "testsuite",
        Some(NodeKind::Library | NodeKind::SharedLibrary) => "library",
        _ => {
            entity_type_buf = d.kind.to_ascii_lowercase();
            entity_type_buf.as_str()
        }
    };
    props.insert("entity_type".into(), entity_type.to_owned());
    let role = if NodeKind::from_label(&d.kind) == Some(NodeKind::TestSuite) {
        "Test"
    } else {
        d.kind.as_str()
    };
    props.insert("role".into(), role.to_owned());
    props.insert(
        "is_library".into(),
        if d.kind == "Library" { "true" } else { "false" }.into(),
    );
    props.insert("domain".into(), d.domain.clone().unwrap_or_default());
    props.insert(
        "domainDisplayName".into(),
        d.domain_display_name.clone().unwrap_or_default(),
    );

    TopoNode {
        id: d.id.clone(),
        kind: d.kind.clone(),
        name: d.name.clone(),
        display_name: Some(d.display_name.clone()),
        file_path: d.primary_file_path.clone(),
        line_start: None,
        line_end: None,
        parent_id: None,
        props,
    }
}

/// Builds unclustered `DomainMap` `TopoGraph` from `DomainArchitecture` matching C# `ClusterGraphProjector.BuildDomainGraphFromDto`.
pub fn build_flat_domain_graph_from_arch(
    domain_arch: &DomainArchitecture,
    include_libraries: bool,
    shared_databases_only: bool,
) -> TopoGraph {
    let mut metadata = BTreeMap::new();
    metadata.insert("view".into(), "DomainMap".into());
    metadata.insert("level".into(), "DomainMap".into());
    metadata.insert("graphType".into(), "architecture".into());

    let mut nodes: Vec<TopoNode> = Vec::new();
    for d in &domain_arch.nodes {
        if !include_libraries && d.kind == "Library" {
            continue;
        }
        nodes.push(convert_domain_entity_to_topo_node(d));
    }

    let allowed: HashSet<String> = nodes.iter().map(|n| n.id.to_ascii_lowercase()).collect();
    let mut edges: Vec<TopoEdge> = Vec::new();
    for e in &domain_arch.edges {
        if !allowed.contains(&e.source.to_ascii_lowercase())
            || !allowed.contains(&e.target.to_ascii_lowercase())
        {
            continue;
        }
        let mut e_props = BTreeMap::new();
        e_props.insert("count".into(), e.count.to_string());
        e_props.insert("call_count".into(), e.count.to_string());
        e_props.insert("label".into(), e.label.clone());
        e_props.insert("category".into(), e.category.clone());
        edges.push(TopoEdge {
            id: e.id.clone(),
            source: e.source.clone(),
            target: e.target.clone(),
            kind: e.label.clone(),
            category: e.category.clone(),
            is_transitive: false,
            is_inferred: false,
            props: e_props,
        });
    }

    let mut graph = TopoGraph {
        nodes,
        edges,
        metadata,
    };
    if shared_databases_only {
        filter_shared_databases(&mut graph);
    }
    graph
}

/// Core C# `BuildBaseArchitectureTopologyAsync` port.
pub fn build_base_architecture_topology(
    store: &GraphStore,
    workspace_root: &Path,
    include_libraries: bool,
    include_topics: bool,
    shared_databases_only: bool,
) -> Result<TopoGraph, String> {
    let explicit_domains = load_explicit_domain_overrides(workspace_root);
    let raw_rows = load_topology_node_rows(store, include_topics)?;

    let (all_projects_json, project_paths_json) = extract_project_catalog(&raw_rows);

    let (internal_lookup, primary_rel_engine) = discover_system_context_candidates(&raw_rows);

    // Sort with `kind == "Project"` last, preserving natural SQLite `nid` order within each group.
    let mut sorted_indices: Vec<usize> = (0..raw_rows.len()).collect();
    sorted_indices.sort_by_key(|&idx| usize::from(raw_rows[idx].kind == "Project"));

    let mut nodes: Vec<TopoNode> = Vec::new();
    let mut node_idx_by_id: HashMap<String, usize> = HashMap::new();
    let mut db_id_to_canonical: HashMap<String, String> = HashMap::new();
    let mut project_to_workload: HashMap<String, String> = HashMap::new();

    for idx in sorted_indices {
        let row = &raw_rows[idx];
        if row.id.is_empty() {
            continue;
        }
        let mut props = extract_base_node_properties(row);

        match NodeKind::from_label(&row.kind) {
            Some(NodeKind::Database) => process_database_node(
                row,
                props,
                primary_rel_engine.as_deref(),
                &mut db_id_to_canonical,
                &mut node_idx_by_id,
                &mut nodes,
            ),
            Some(NodeKind::Package) => process_package_node(row, props, &mut node_idx_by_id, &mut nodes),
            Some(NodeKind::Topic) => process_topic_node(row, props, &mut node_idx_by_id, &mut nodes),
            Some(NodeKind::CloudService) => {
                process_cloud_service_node(row, props, &mut node_idx_by_id, &mut nodes)
            }
            Some(NodeKind::Cloud) => {
                if let std::collections::hash_map::Entry::Vacant(e) =
                    node_idx_by_id.entry(row.id.to_ascii_lowercase())
                {
                    props.insert("is_semantic_entity".into(), "true".into());
                    props.insert("is_library".into(), "false".into());
                    props.insert("entity_type".into(), "cloud".into());
                    apply_default_layer(&mut props, &LAYER_EGRESS, true);
                    let path_opt = non_empty_opt(props.get("path").map(String::as_str));
                    let disp = non_empty_opt(Some(row.prop("display_name")))
                        .unwrap_or_else(|| row.name.clone());
                    let n_idx = nodes.len();
                    e.insert(n_idx);
                    nodes.push(TopoNode {
                        id: row.id.clone(),
                        kind: "Cloud".into(),
                        name: row.name.clone(),
                        display_name: Some(disp),
                        file_path: path_opt,
                        line_start: None,
                        line_end: None,
                        parent_id: None,
                        props,
                    });
                }
            }
            Some(NodeKind::DbSchema) => {}
            Some(NodeKind::ExternalService) => process_external_service_node(
                row,
                props,
                &internal_lookup,
                &mut project_to_workload,
                &mut node_idx_by_id,
                &mut nodes,
            ),
            _ => process_project_or_workload_node(
                row,
                props,
                &explicit_domains,
                &mut project_to_workload,
                &mut node_idx_by_id,
                &mut nodes,
            ),
        }
    }

    populate_package_counts(store, &mut nodes, &node_idx_by_id);

    let edges = populate_system_context_edges(
        store,
        &nodes,
        &node_idx_by_id,
        &db_id_to_canonical,
        &project_to_workload,
    );

    let mut metadata = BTreeMap::new();
    metadata.insert("allProjects".into(), all_projects_json);
    metadata.insert("projectPaths".into(), project_paths_json);

    let mut graph = TopoGraph {
        nodes,
        edges,
        metadata,
    };

    lift_transitive_semantic_relations(&mut graph);
    consolidate_databases(&mut graph);
    refine_tiers_layers(&mut graph);

    // Remove `is_build_orchestrator == "true"`
    let orch_ids: HashSet<String> = graph
        .nodes
        .iter()
        .filter(|n| {
            n.props
                .get("is_build_orchestrator")
                .is_some_and(|v| v.eq_ignore_ascii_case("true"))
        })
        .map(|n| n.id.to_ascii_lowercase())
        .collect();
    if !orch_ids.is_empty() {
        graph
            .nodes
            .retain(|n| !orch_ids.contains(&n.id.to_ascii_lowercase()));
        graph.edges.retain(|e| {
            !orch_ids.contains(&e.source.to_ascii_lowercase())
                && !orch_ids.contains(&e.target.to_ascii_lowercase())
        });
    }

    if !include_libraries {
        let lib_or_pkg_ids: HashSet<String> = graph
            .nodes
            .iter()
            .filter(|n| {
                (is_library_project(n) && !is_architectural_subsystem(n))
                    || (matches!(n.kind.as_str(), "Package" | "Library" | "SharedLibrary")
                        && !is_architectural_subsystem(n))
            })
            .map(|n| n.id.to_ascii_lowercase())
            .collect();
        if !lib_or_pkg_ids.is_empty() {
            graph
                .nodes
                .retain(|n| !lib_or_pkg_ids.contains(&n.id.to_ascii_lowercase()));
            graph.edges.retain(|e| {
                !lib_or_pkg_ids.contains(&e.source.to_ascii_lowercase())
                    && !lib_or_pkg_ids.contains(&e.target.to_ascii_lowercase())
            });
        }
    }

    if shared_databases_only {
        filter_shared_databases(&mut graph);
    }

    prune_orphan_or_test_only_databases(&mut graph);
    Ok(graph)
}

fn load_topology_node_rows(
    store: &GraphStore,
    include_topics: bool,
) -> Result<Vec<RawNodeRow>, String> {
    let base_kinds = node_kinds_in_sql(&[
        NodeKind::Project,
        NodeKind::Service,
        NodeKind::App,
        NodeKind::Library,
        NodeKind::SharedLibrary,
        NodeKind::Worker,
        NodeKind::CliTool,
        NodeKind::TestSuite,
        NodeKind::Database,
        NodeKind::CloudService,
    ]);
    let ext_rels = rel_kinds_in_sql(&[
        RelationshipKind::ServiceCall,
        RelationshipKind::IntegratesWith,
        RelationshipKind::CallsEndpoint,
        RelationshipKind::UsesCloud,
        RelationshipKind::PublishesTo,
        RelationshipKind::SubscribesTo,
        RelationshipKind::Triggers,
        RelationshipKind::DependsOn,
        RelationshipKind::Deploys,
    ]);
    let topic_clause = if include_topics {
        format!(
            " OR (n.kind = {} \
              AND (json_extract(n.properties, '$.broker_type') IS NULL \
                   OR (json_extract(n.properties, '$.broker_type') <> 'mediatr' \
                       AND json_extract(n.properties, '$.broker_type') <> 'in-memory')) \
              AND (json_extract(n.properties, '$.is_internal') IS NULL \
                   OR CAST(json_extract(n.properties, '$.is_internal') AS TEXT) NOT IN ('true', '1')))",
            NodeKind::Topic.id()
        )
    } else {
        String::new()
    };

    let n_fp = ce_ontology::node_file_path_sql("n");
    let n_path = ce_ontology::node_path_sql("n");
    let sql = format!(
        "SELECT n.id, n.kind, coalesce(n.name, ''), coalesce({n_path}, ''), \
                json_patch(ce_decode_node_props(n.kind, json(n.properties)), json_object('name', n.name, 'path', {n_path}, 'file_path', {n_fp})), \
                CAST(json_extract(n.properties, '$.is_build_orchestrator') AS TEXT) \
         FROM nodes n \
         WHERE n.kind IN ({base_kinds}) \
            OR (n.kind = {es_kind} AND ( \
                EXISTS (SELECT 1 FROM edges e WHERE e.to_id = n.nid AND e.kind IN ({ext_rels})) \
                OR EXISTS (SELECT 1 FROM edges e WHERE e.from_id = n.nid AND e.kind IN ({ext_rels})) \
            )) \
            {topic_clause} \
            OR (n.kind = {pkg_kind} AND ( \
                CAST(json_extract(n.properties, '$.is_external') AS TEXT) IN ('true', '1') \
                OR (json_extract(n.properties, '$.is_external') IS NULL \
                    AND NOT EXISTS ( \
                        SELECT 1 FROM edges ep JOIN nodes p ON p.nid = ep.to_id \
                        WHERE ep.from_id = n.nid AND ep.kind = {impl_by} AND p.kind = {proj_kind} \
                    )) \
            ));",
        es_kind = NodeKind::ExternalService.id(),
        pkg_kind = NodeKind::Package.id(),
        impl_by = RelationshipKind::ImplementedBy.id(),
        proj_kind = NodeKind::Project.id(),
    );

    let res = store
        .execute_sql(&sql, &BTreeMap::new())
        .map_err(|e| e.to_string())?;
    let mut out = Vec::with_capacity(res.rows.len());
    for r in res.rows {
        let id = r.first().and_then(Value::as_str).unwrap_or("").to_owned();
        let kind_i = r.get(1).and_then(Value::as_i64).unwrap_or(0) as i32;
        let kind = decode_node_kind(kind_i).unwrap_or("Project").to_owned();
        let name = r.get(2).and_then(Value::as_str).unwrap_or("").to_owned();
        let path = r.get(3).and_then(Value::as_str).unwrap_or("").to_owned();
        let mut props = parse_string_props_map(r.get(4));
        if let Some(orch_raw) = r.get(5).and_then(Value::as_str).filter(|s| !s.is_empty()) {
            props.insert("is_build_orchestrator".into(), orch_raw.to_owned());
        }
        out.push(RawNodeRow {
            id,
            kind,
            name,
            path,
            props,
        });
    }
    Ok(out)
}

fn parse_string_props_map(v: Option<&Value>) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    let Some(raw) = v else {
        return out;
    };
    let parsed_val;
    let obj_opt = match raw {
        Value::Object(m) => Some(m),
        Value::String(s) => {
            if let Ok(val) = serde_json::from_str::<Value>(s) {
                parsed_val = val;
                parsed_val.as_object()
            } else {
                None
            }
        }
        _ => None,
    };
    if let Some(m) = obj_opt {
        for (k, val) in m {
            match val {
                Value::Null => {}
                Value::String(s) => {
                    out.insert(k.clone(), s.clone());
                }
                Value::Bool(b) => {
                    out.insert(k.clone(), if *b { "true" } else { "false" }.into());
                }
                Value::Number(n) => {
                    out.insert(k.clone(), n.to_string());
                }
                other => {
                    out.insert(k.clone(), other.to_string());
                }
            }
        }
    }
    out
}

fn extract_project_catalog(rows: &[RawNodeRow]) -> (String, String) {
    let mut seen_names: HashSet<String> = HashSet::new();
    let mut all_projects: Vec<String> = Vec::new();
    let mut seen_path_keys: HashSet<String> = HashSet::new();
    let mut project_paths: Vec<(String, String)> = Vec::new();

    for r in rows {
        if !matches!(
            NodeKind::from_label(&r.kind),
            Some(
                NodeKind::Project
                    | NodeKind::Service
                    | NodeKind::App
                    | NodeKind::Worker
                    | NodeKind::Library
                    | NodeKind::CliTool
                    | NodeKind::SharedLibrary
            )
        ) {
            continue;
        }
        if r.name.is_empty() || is_workspace_aggregator_props(&r.props) {
            continue;
        }
        let low = r.name.to_ascii_lowercase();
        if seen_names.insert(low.clone()) {
            all_projects.push(r.name.clone());
        }
        if !seen_path_keys.contains(&low) {
            let mut p = r.path.clone();
            if p.is_empty()
                && let Some(extracted) = Urn::try_parse(&r.id)
                    .filter(Urn::is_project)
                    .and_then(|u| u.path.or(u.name))
            {
                p = extracted.to_owned();
            }
            if !p.is_empty() {
                seen_path_keys.insert(low);
                project_paths.push((r.name.clone(), p));
            }
        }
    }

    // C# `allProjects.Sort(StringComparer.Ordinal)`
    all_projects.sort();
    let all_proj_json = serde_json::to_string(&all_projects).unwrap_or_else(|_| "[]".into());

    // Preserve exact insertion order of `Dictionary<string, string>` matching C# `JsonSerializer.Serialize(projectPaths)`.
    let mut paths_json = String::from("{");
    for (i, (k, v)) in project_paths.iter().enumerate() {
        if i > 0 {
            paths_json.push(',');
        }
        paths_json.push_str(&serde_json::to_string(k).unwrap_or_else(|_| "\"\"".into()));
        paths_json.push(':');
        paths_json.push_str(&serde_json::to_string(v).unwrap_or_else(|_| "\"\"".into()));
    }
    paths_json.push('}');

    (all_proj_json, paths_json)
}

fn discover_system_context_candidates(
    rows: &[RawNodeRow],
) -> (HashMap<String, String>, Option<String>) {
    let mut lookup: HashMap<String, String> = HashMap::new();
    let mut try_add = |key: &str, val: &str| {
        if !key.is_empty() {
            lookup
                .entry(key.to_ascii_lowercase())
                .or_insert_with(|| val.to_owned());
        }
    };

    for r in rows {
        if r.id.is_empty() || r.name.is_empty() {
            continue;
        }
        if matches!(
            NodeKind::from_label(&r.kind),
            Some(
                NodeKind::Project
                    | NodeKind::Service
                    | NodeKind::App
                    | NodeKind::Worker
                    | NodeKind::Library
                    | NodeKind::CliTool
            )
        ) {
            try_add(&r.name, &r.id);
            let norm_name = normalize_alphanumeric(&r.name);
            try_add(&norm_name, &r.id);

            if !r.path.is_empty() {
                let trimmed = r.path.trim_end_matches(['/', '\\']);
                let folder = trimmed
                    .rsplit(['/', '\\'])
                    .next()
                    .unwrap_or("");
                if !folder.is_empty() {
                    try_add(folder, &r.id);
                    let norm_folder = normalize_alphanumeric(folder);
                    try_add(&norm_folder, &r.id);
                }
            }

            let dom = clean_project_name_to_domain(&r.name);
            if !dom.is_empty() {
                try_add(&dom, &r.id);
                let norm_dom = normalize_alphanumeric(&dom);
                try_add(&norm_dom, &r.id);
            }
        }
    }

    let mut primary_rel_engine: Option<String> = None;
    for r in rows {
        if r.kind == "Database" {
            let dt = non_empty_opt(Some(r.prop("db_type"))).unwrap_or_else(|| "relational".into());
            if !dt.eq_ignore_ascii_case("relational") {
                continue;
            }
            let eng = r.prop("engine");
            let cand = if !is_generic_db_or_default(eng) && !eng.trim().is_empty() {
                eng
            } else {
                r.name.split('.').next().unwrap_or(&r.name)
            };
            if !cand.trim().is_empty() && !is_generic_db_or_default(cand) && is_relational_engine(cand) {
                primary_rel_engine = Some(cand.to_owned());
                break;
            }
        }
    }

    (lookup, primary_rel_engine)
}

fn extract_base_node_properties(row: &RawNodeRow) -> BTreeMap<String, String> {
    let mut props = row.props.clone();
    let path = if !row.path.is_empty() {
        row.path.clone()
    } else {
        props
            .get("path")
            .cloned()
            .or_else(|| props.get("file_path").cloned())
            .unwrap_or_default()
    };
    if !path.is_empty() {
        props.insert("path".into(), path);
    }

    let raw_layer = props.get("layer").cloned().unwrap_or_default();
    if !raw_layer.is_empty() {
        if let Some(spec) = match_tiers_layer_spec(&raw_layer) {
            props.insert("layer".into(), spec.id.into());
            props.insert("layer_explicit".into(), "true".into());
            if props.get("layerId").is_none_or(String::is_empty) {
                props.insert("layerId".into(), spec.id.into());
            }
            if props.get("layerName").is_none_or(String::is_empty) {
                props.insert("layerName".into(), spec.name.into());
            }
            if props.get("layerOrder").is_none_or(String::is_empty) {
                props.insert("layerOrder".into(), spec.order.into());
            }
            if props.get("layerColor").is_none_or(String::is_empty) {
                props.insert("layerColor".into(), spec.color.into());
            }
            if props.get("layerIcon").is_none_or(String::is_empty) {
                props.insert("layerIcon".into(), spec.icon.into());
            }
        } else {
            props.insert("semantic_layer".into(), raw_layer);
            props.remove("layer");
            props.remove("layerId");
            for &lkey in LAYER_NODE_PROP_KEYS {
                if props.get(lkey).is_some_and(String::is_empty) {
                    props.remove(lkey);
                }
            }
        }
    }
    props
}

fn match_tiers_layer_spec(raw: &str) -> Option<&'static LayerSpec> {
    let trimmed = raw.trim().to_ascii_lowercase();
    let norm = trimmed.strip_prefix("layer_").unwrap_or(&trimmed);
    match norm {
        "ingress" => Some(&LAYER_INGRESS),
        "components" => Some(&LAYER_COMPONENTS),
        "egress" => Some(&LAYER_EGRESS),
        "foundation" | "storage & foundation" => Some(&LAYER_FOUNDATION),
        _ => None,
    }
}

fn apply_default_layer(props: &mut BTreeMap<String, String>, spec: &LayerSpec, include_order_and_icon: bool) {
    if !props.contains_key("layer") {
        props.insert("layer".into(), spec.id.into());
        props.insert("layerId".into(), spec.id.into());
        props.insert("layerName".into(), spec.name.into());
        if include_order_and_icon {
            props.insert("layerOrder".into(), spec.order.into());
        }
        props.insert("layerColor".into(), spec.color.into());
        if include_order_and_icon {
            props.insert("layerIcon".into(), spec.icon.into());
        }
    }
}

fn process_database_node(
    row: &RawNodeRow,
    mut props: BTreeMap<String, String>,
    primary_rel_engine: Option<&str>,
    db_id_to_canonical: &mut HashMap<String, String>,
    node_idx_by_id: &mut HashMap<String, usize>,
    nodes: &mut Vec<TopoNode>,
) {
    let db_type = props.get("db_type").cloned().unwrap_or_default();
    let engine_prop = props.get("engine").cloned().unwrap_or_default();
    let schema_prop = props.get("schema").cloned().unwrap_or_default();
    let name = if row.name.is_empty() { &row.id } else { &row.name };
    if !is_likely_database_name(name) {
        return;
    }

    let (c_name, c_type, c_key) = canonicalize_database(
        name,
        &db_type,
        &engine_prop,
        &schema_prop,
        primary_rel_engine,
    );

    let id_low = row.id.to_ascii_lowercase();
    let is_explicit_res = id_low.contains(":res:db:") || id_low.starts_with("urn:");
    let is_standalone_db = id_low.starts_with("db:")
        && engine_prop.is_empty()
        && schema_prop.is_empty()
        && !c_name.contains('.');
    let canonical_id = if is_explicit_res || is_standalone_db {
        row.id.clone()
    } else {
        format!("ws:db:{}:{}", c_type.to_ascii_lowercase(), c_key.to_ascii_lowercase())
    };
    let canon_low = canonical_id.to_ascii_lowercase();
    db_id_to_canonical.insert(id_low, canonical_id.clone());

    if let Some(&existing_idx) = node_idx_by_id.get(&canon_low) {
        if !engine_prop.is_empty() {
            let existing = &mut nodes[existing_idx];
            if !existing.props.contains_key("engine") {
                existing.props.insert("engine".into(), engine_prop.clone());
                if let Some(ref disp) = existing.display_name
                    && !disp
                        .to_ascii_lowercase()
                        .contains(&engine_prop.to_ascii_lowercase())
                {
                    let dt = existing
                        .props
                        .get("db_type")
                        .map(String::as_str)
                        .unwrap_or("");
                    existing.display_name =
                        Some(format!("{} ({engine_prop}) [{dt}]", existing.name));
                }
            }
        }
        return;
    }

    props.insert("entity_type".into(), "database".into());
    props.insert("db_type".into(), c_type.clone());
    props.insert("role".into(), "database".into());
    props.insert("is_canonical".into(), "true".into());
    props.insert("is_semantic_entity".into(), "true".into());
    props.insert("is_library".into(), "false".into());
    apply_default_layer(&mut props, &LAYER_FOUNDATION, true);

    let engine = if !engine_prop.is_empty() {
        engine_prop
    } else {
        c_name
            .split_once('.')
            .map_or_else(|| c_name.clone(), |(e, _)| e.to_owned())
    };
    props.insert("engine".into(), engine.clone());
    props.insert("technology".into(), engine.clone());
    let schema_val = c_name
        .split_once('.')
        .map_or_else(|| schema_prop, |(_, s)| s.to_owned());
    props.insert("schema".into(), schema_val);

    let disp_name = non_empty_opt(Some(row.prop("display_name"))).unwrap_or_else(|| {
        if c_name.contains('.') {
            c_name.clone()
        } else if !engine.is_empty() && !engine.eq_ignore_ascii_case(&c_name) {
            format!("{c_name} ({engine}) [{c_type}]")
        } else {
            format!("{c_name} [{c_type}]")
        }
    });

    let file_path = non_empty_opt(props.get("path").map(String::as_str));
    let line_start = parse_opt_i64(props.get("start_line"));
    let line_end = parse_opt_i64(props.get("end_line"));

    let idx = nodes.len();
    node_idx_by_id.insert(canon_low, idx);
    nodes.push(TopoNode {
        id: canonical_id,
        kind: "Database".into(),
        name: c_name,
        display_name: Some(disp_name),
        file_path,
        line_start,
        line_end,
        parent_id: None,
        props,
    });
}

fn process_package_node(
    row: &RawNodeRow,
    mut props: BTreeMap<String, String>,
    node_idx_by_id: &mut HashMap<String, usize>,
    nodes: &mut Vec<TopoNode>,
) {
    let id_low = row.id.to_ascii_lowercase();
    if node_idx_by_id.contains_key(&id_low) {
        return;
    }
    let name = if row.name.is_empty() {
        row.id.clone()
    } else {
        row.name.clone()
    };
    let ver = props.get("version").cloned().unwrap_or_default();
    let p_type = non_empty_opt(props.get("package_type").map(String::as_str))
        .or_else(|| non_empty_opt(props.get("type").map(String::as_str)))
        .unwrap_or_else(|| "package".into());

    props.insert("is_library".into(), "true".into());
    props.insert("is_external".into(), "true".into());
    props.insert("entity_type".into(), "library".into());
    props.insert("is_semantic_entity".into(), "false".into());
    props.insert("package_type".into(), p_type);
    if !ver.is_empty() {
        props.insert("version".into(), ver.clone());
    }
    apply_default_layer(&mut props, &LAYER_FOUNDATION, false);

    let disp_name = non_empty_opt(Some(row.prop("display_name"))).unwrap_or_else(|| {
        if ver.is_empty() {
            name.clone()
        } else {
            format!("{name}@{ver}")
        }
    });

    let idx = nodes.len();
    node_idx_by_id.insert(id_low, idx);
    nodes.push(TopoNode {
        id: row.id.clone(),
        kind: "Package".into(),
        name,
        display_name: Some(disp_name),
        file_path: None,
        line_start: None,
        line_end: None,
        parent_id: None,
        props,
    });
}

fn process_topic_node(
    row: &RawNodeRow,
    mut props: BTreeMap<String, String>,
    node_idx_by_id: &mut HashMap<String, usize>,
    nodes: &mut Vec<TopoNode>,
) {
    let id_low = row.id.to_ascii_lowercase();
    if node_idx_by_id.contains_key(&id_low) {
        return;
    }
    let name = if row.name.is_empty() {
        row.id.clone()
    } else {
        row.name.clone()
    };
    let broker = non_empty_opt(props.get("broker_type").map(String::as_str))
        .unwrap_or_else(|| "Topic".into());

    let is_internal = is_internal_topic_props(&id_low, &broker, &props)
        || is_template_target(&props)
        || ce_semantics::canonical::is_unresolved_template_topic(&name);
    if is_internal {
        return;
    }

    props.insert("broker_type".into(), broker.clone());
    props.insert("role".into(), "topic".into());
    props.insert("entity_type".into(), "topic".into());
    props.insert("is_semantic_entity".into(), "true".into());
    props.insert("is_library".into(), "false".into());
    apply_default_layer(&mut props, &LAYER_FOUNDATION, true);

    let disp_name = non_empty_opt(Some(row.prop("display_name")))
        .unwrap_or_else(|| format!("{name} [{broker}]"));
    let file_path = non_empty_opt(props.get("path").map(String::as_str));
    let line_start = parse_opt_i64(props.get("start_line"));
    let line_end = parse_opt_i64(props.get("end_line"));

    let idx = nodes.len();
    node_idx_by_id.insert(id_low, idx);
    nodes.push(TopoNode {
        id: row.id.clone(),
        kind: "Topic".into(),
        name,
        display_name: Some(disp_name),
        file_path,
        line_start,
        line_end,
        parent_id: None,
        props,
    });
}

fn process_cloud_service_node(
    row: &RawNodeRow,
    mut props: BTreeMap<String, String>,
    node_idx_by_id: &mut HashMap<String, usize>,
    nodes: &mut Vec<TopoNode>,
) {
    let id_low = row.id.to_ascii_lowercase();
    if node_idx_by_id.contains_key(&id_low) {
        return;
    }
    let name = if row.name.is_empty() {
        row.id.clone()
    } else {
        row.name.clone()
    };
    props.insert("is_semantic_entity".into(), "true".into());
    props.insert("is_library".into(), "false".into());
    props.insert("entity_type".into(), "resource".into());
    props.insert("service_type".into(), "CloudService".into());
    apply_default_layer(&mut props, &LAYER_EGRESS, true);

    let file_path = non_empty_opt(props.get("path").map(String::as_str));
    let disp_name = non_empty_opt(Some(row.prop("display_name"))).unwrap_or_else(|| name.clone());

    let idx = nodes.len();
    node_idx_by_id.insert(id_low, idx);
    nodes.push(TopoNode {
        id: row.id.clone(),
        kind: "CloudService".into(),
        name,
        display_name: Some(disp_name),
        file_path,
        line_start: None,
        line_end: None,
        parent_id: None,
        props,
    });
}

fn process_external_service_node(
    row: &RawNodeRow,
    mut props: BTreeMap<String, String>,
    internal_lookup: &HashMap<String, String>,
    project_to_workload: &mut HashMap<String, String>,
    node_idx_by_id: &mut HashMap<String, usize>,
    nodes: &mut Vec<TopoNode>,
) {
    let id_low = row.id.to_ascii_lowercase();
    if node_idx_by_id.contains_key(&id_low) {
        return;
    }
    let name = if row.name.is_empty() {
        row.id.clone()
    } else {
        row.name.clone()
    };
    let raw_disp = row.prop("display_name").trim();
    if is_template_target(&props)
        || matches!(name.as_str(), "*" | "unknown-service" | "httprequest")
        || !ce_semantics::ast_common::is_valid_external_service_host(&name)
        || (!raw_disp.is_empty() && raw_disp.starts_with('/') && !name.contains('.'))
    {
        return;
    }

    let is_explicit_ext = props
        .get("is_external")
        .is_some_and(|v| v == "true");
    let name_low = name.to_ascii_lowercase();
    let is_internal_cluster_dns = is_internal_cluster_dns_host(&name_low);
    if !is_explicit_ext || is_internal_cluster_dns || (!name.contains('.') && !internal_lookup.is_empty()) {
        let dom = clean_project_name_to_domain(&name);
        let ext_id_dom = extract_domain_from_ext_id(&row.id);
        let norm_name = normalize_alphanumeric(&name);
        let norm_dom = normalize_alphanumeric(&dom);
        let norm_ext_dom = normalize_alphanumeric(&ext_id_dom);

        let matched = internal_lookup
            .get(&name_low)
            .or_else(|| internal_lookup.get(&dom.to_ascii_lowercase()))
            .or_else(|| internal_lookup.get(&ext_id_dom.to_ascii_lowercase()))
            .or_else(|| {
                (!norm_name.is_empty())
                    .then(|| internal_lookup.get(&norm_name))
                    .flatten()
            })
            .or_else(|| {
                (!norm_dom.is_empty())
                    .then(|| internal_lookup.get(&norm_dom))
                    .flatten()
            })
            .or_else(|| {
                (!norm_ext_dom.is_empty())
                    .then(|| internal_lookup.get(&norm_ext_dom))
                    .flatten()
            })
            .or_else(|| {
                if let Some((sub, rest)) = name.split_once('.') {
                    let sub_low = sub.to_ascii_lowercase();
                    let norm_sub = normalize_alphanumeric(sub);
                    let mut hit = internal_lookup
                        .get(&sub_low)
                        .or_else(|| {
                            (!norm_sub.is_empty())
                                .then(|| internal_lookup.get(&norm_sub))
                                .flatten()
                        });
                    if hit.is_none() && is_internal_cluster_dns {
                        for suffix in ["-sc", "-svc", "-srv", "-service"] {
                            if let Some(stripped) = sub_low.strip_suffix(suffix) {
                                let norm_s = normalize_alphanumeric(stripped);
                                hit = internal_lookup
                                    .get(stripped)
                                    .or_else(|| {
                                        (!norm_s.is_empty())
                                            .then(|| internal_lookup.get(&norm_s))
                                            .flatten()
                                    });
                                if hit.is_some() {
                                    break;
                                }
                            }
                        }
                        if hit.is_none()
                            && let Some((ns, _)) = rest.split_once('.')
                        {
                            let ns_low = ns.to_ascii_lowercase();
                            if ns_low != "svc" && ns_low != "cluster" && ns_low != "local" {
                                let norm_ns = normalize_alphanumeric(&ns_low);
                                hit = internal_lookup
                                    .get(&ns_low)
                                    .or_else(|| {
                                        (!norm_ns.is_empty())
                                            .then(|| internal_lookup.get(&norm_ns))
                                            .flatten()
                                    });
                            }
                        }
                    }
                    hit
                } else {
                    None
                }
            });

        if let Some(mp_id) = matched {
            project_to_workload.insert(id_low, mp_id.clone());
            return;
        }
    }

    if props
        .get("inferred_from_identifier")
        .is_some_and(|v| v == "true")
    {
        return;
    }

    let st = non_empty_opt(props.get("service_type").map(String::as_str))
        .unwrap_or_else(|| "Service".into());
    let is_msg = st.eq_ignore_ascii_case("MessageBroker") || BrokerKind::from_label(&st).is_some();
    props.insert("service_type".into(), st.clone());
    props.insert(
        "entity_type".into(),
        if is_msg { "topic" } else { "external" }.into(),
    );
    props.insert("is_semantic_entity".into(), "true".into());
    props.insert("is_library".into(), "false".into());
    apply_default_layer(
        &mut props,
        if is_msg {
            &LAYER_FOUNDATION
        } else {
            &LAYER_EGRESS
        },
        true,
    );

    let disp_name = non_empty_opt(Some(row.prop("display_name")))
        .unwrap_or_else(|| {
            if st == "Service" {
                name.clone()
            } else {
                format!("{name} [{st}]")
            }
        });
    let file_path = non_empty_opt(props.get("path").map(String::as_str));
    let line_start = parse_opt_i64(props.get("start_line"));
    let line_end = parse_opt_i64(props.get("end_line"));

    let idx = nodes.len();
    node_idx_by_id.insert(id_low, idx);
    nodes.push(TopoNode {
        id: row.id.clone(),
        kind: "ExternalService".into(),
        name,
        display_name: Some(disp_name),
        file_path,
        line_start,
        line_end,
        parent_id: None,
        props,
    });
}

fn process_project_or_workload_node(
    row: &RawNodeRow,
    props: BTreeMap<String, String>,
    explicit_domains: &HashMap<String, String>,
    project_to_workload: &mut HashMap<String, String>,
    node_idx_by_id: &mut HashMap<String, usize>,
    nodes: &mut Vec<TopoNode>,
) {
    let id = &row.id;
    let id_low = id.to_ascii_lowercase();
    let kind = row.kind.as_str();
    let name = if row.name.is_empty() {
        row.id.clone()
    } else {
        row.name.clone()
    };

    let is_workload = matches!(
        NodeKind::from_label(kind),
        Some(
            NodeKind::Service
                | NodeKind::App
                | NodeKind::Worker
                | NodeKind::Library
                | NodeKind::CliTool
                | NodeKind::SharedLibrary
                | NodeKind::TestSuite
                | NodeKind::Test
        )
    );
    let assoc_proj_id = props
        .get("project_id")
        .or_else(|| props.get("associated_project_id"))
        .filter(|s| !s.is_empty())
        .cloned()
        .unwrap_or_else(|| {
            if Urn::try_parse(id).is_some_and(|u| u.is_project()) {
                id.clone()
            } else {
                let prefix = id.split(':').next().unwrap_or("ws");
                format!("{prefix}:p:{name}")
            }
        });

    if is_workload {
        let trimmed = assoc_proj_id.trim_end_matches(':').to_ascii_lowercase();
        project_to_workload.insert(assoc_proj_id.to_ascii_lowercase(), id.clone());
        project_to_workload.insert(trimmed.clone(), id.clone());
        project_to_workload.insert(format!("{trimmed}:"), id.clone());
    } else if kind == "Project" {
        let trimmed = id_low.trim_end_matches(':');
        let mut workload_id = project_to_workload
            .get(&id_low)
            .or_else(|| project_to_workload.get(trimmed))
            .or_else(|| project_to_workload.get(&format!("{trimmed}:")))
            .cloned();

        if workload_id.is_none() {
            let p_path = props.get("path").map(String::as_str).unwrap_or("");
            if let Some(w) = nodes.iter().find(|w| {
                matches!(
                    NodeKind::from_label(&w.kind),
                    Some(
                        NodeKind::App
                            | NodeKind::Service
                            | NodeKind::Worker
                            | NodeKind::CliTool
                            | NodeKind::Library
                            | NodeKind::TestSuite
                    )
                ) && ((!p_path.is_empty()
                    && w.file_path
                        .as_deref()
                        .is_some_and(|wfp| wfp.eq_ignore_ascii_case(p_path)))
                    || w.name.eq_ignore_ascii_case(&name))
            }) {
                let wid = w.id.clone();
                project_to_workload.insert(id_low.clone(), wid.clone());
                project_to_workload.insert(trimmed.to_owned(), wid.clone());
                project_to_workload.insert(format!("{trimmed}:"), wid.clone());
                workload_id = Some(wid);
            }
        }

        if let Some(wid) = workload_id {
            if let Some(&w_idx) = node_idx_by_id.get(&wid.to_ascii_lowercase()) {
                let existing_w = &mut nodes[w_idx];
                if existing_w.name.eq_ignore_ascii_case(&name)
                    && existing_w.name != name
                    && name.chars().any(|c| c.is_ascii_uppercase())
                {
                    let old_name = existing_w.name.clone();
                    existing_w.name = name.clone();
                    if let Some(ref disp) = existing_w.display_name {
                        if disp == &old_name {
                            existing_w.display_name = Some(name.clone());
                        } else if let Some(rest) = disp.strip_prefix(&old_name) {
                            existing_w.display_name = Some(format!("{name}{rest}"));
                        }
                    }
                }
                for (k, val) in &props {
                    if existing_w.props.get(k).is_none_or(String::is_empty) && !val.is_empty() {
                        existing_w.props.insert(k.clone(), val.clone());
                    }
                }
                if existing_w.file_path.is_none()
                    && let Some(pval) = non_empty_opt(props.get("path").map(String::as_str))
                {
                    existing_w.file_path = Some(pval);
                }
                if !existing_w
                    .props
                    .get("layer_explicit")
                    .is_some_and(|v| v == "true")
                {
                    let spec = classify_project_tiers_layer(existing_w, false);
                    set_tiers_layer_props(&mut existing_w.props, spec, true);
                }
            }
            return;
        }
        // L2 workspace/solution aggregators (`cli/Cargo.toml`, `*.sln`/`*.slnx`, parent `pom.xml`,
        // `pnpm-workspace.yaml`) have no L4 Workload/Module role and must not materialize as Services.
        if is_workspace_aggregator_props(&props) {
            return;
        }
    }

    if node_idx_by_id.contains_key(&id_low) {
        return;
    }

    let framework = props.get("framework").cloned().unwrap_or_default();
    let disp_name = non_empty_opt(Some(row.prop("display_name"))).unwrap_or_else(|| {
        if framework.is_empty() {
            name.clone()
        } else {
            format!("{name} ({framework})")
        }
    });
    let file_path = non_empty_opt(props.get("path").map(String::as_str));
    let line_start = parse_opt_i64(props.get("start_line"));
    let line_end = parse_opt_i64(props.get("end_line"));

    let nk = NodeKind::from_label(kind);
    let mut parsed_kind = match nk {
        Some(NodeKind::SharedLibrary | NodeKind::Library) => "Library",
        Some(NodeKind::App) => "App",
        Some(NodeKind::Test | NodeKind::TestSuite) => "TestSuite",
        Some(other) => other.label(),
        None if kind.is_empty() => "Project",
        None => kind,
    }
    .to_owned();

    let role = props.get("role").cloned().unwrap_or_default();
    let rk = NodeKind::from_label(&role);
    let is_cli = nk == Some(NodeKind::CliTool) || rk == Some(NodeKind::CliTool);
    let is_app = nk == Some(NodeKind::App) || rk == Some(NodeKind::App);
    let is_worker = nk == Some(NodeKind::Worker) || rk == Some(NodeKind::Worker);
    let is_test = matches!(nk, Some(NodeKind::TestSuite | NodeKind::Test))
        || matches!(rk, Some(NodeKind::TestSuite | NodeKind::Test));

    if is_app {
        parsed_kind = "App".into();
    } else if is_cli {
        parsed_kind = "CliTool".into();
    } else if is_worker {
        parsed_kind = "Worker".into();
    } else if is_test {
        parsed_kind = "TestSuite".into();
    }

    let mut proj_node = TopoNode {
        id: id.clone(),
        kind: parsed_kind,
        name: name.clone(),
        display_name: Some(disp_name),
        file_path,
        line_start,
        line_end,
        parent_id: None,
        props,
    };

    let is_lib_proj = is_library_project(&proj_node);
    let is_arch_sub = is_architectural_subsystem(&proj_node);
    proj_node
        .props
        .insert("is_library".into(), if is_lib_proj { "true" } else { "false" }.into());
    let entity_type = if is_lib_proj && !is_arch_sub {
        "library"
    } else if is_app {
        "app"
    } else if is_cli {
        "clitool"
    } else if is_worker {
        "worker"
    } else if is_test {
        "testsuite"
    } else {
        "service"
    };
    proj_node
        .props
        .insert("entity_type".into(), entity_type.into());
    proj_node.props.insert(
        "is_semantic_entity".into(),
        if is_lib_proj && !is_arch_sub {
            "false"
        } else {
            "true"
        }
        .into(),
    );

    if !proj_node.props.contains_key("layer") {
        let def_layer = classify_project_tiers_layer(&proj_node, false);
        apply_default_layer(&mut proj_node.props, def_layer, true);
    }

    let (dom_key, dom_disp, _) = extract_domain_key(&proj_node, explicit_domains);
    if !proj_node.props.contains_key("domainId") {
        proj_node.props.insert("domainId".into(), dom_key.clone());
    }
    if !proj_node.props.contains_key("domain") {
        let clean_dom = dom_key
            .strip_prefix("domain:")
            .unwrap_or(&dom_key);
        proj_node
            .props
            .insert("domain".into(), to_pascal_case(clean_dom));
    }
    if !proj_node.props.contains_key("domainDisplayName") {
        proj_node.props.insert("domainDisplayName".into(), dom_disp);
    }

    let idx = nodes.len();
    node_idx_by_id.insert(id_low, idx);
    nodes.push(proj_node);
}

fn populate_package_counts(
    store: &GraphStore,
    nodes: &mut [TopoNode],
    node_idx_by_id: &HashMap<String, usize>,
) {
    let needs = nodes
        .iter()
        .any(|n| is_project_node_kind(&n.kind) && !n.props.contains_key("package_count"));
    if !needs {
        return;
    }
    let p_kinds = node_kinds_in_sql(&[
        NodeKind::Project,
        NodeKind::Service,
        NodeKind::App,
        NodeKind::Worker,
        NodeKind::Library,
        NodeKind::CliTool,
        NodeKind::SharedLibrary,
    ]);
    let sql = format!(
        "SELECT p.id, count(pkg.nid) \
         FROM edges e \
         JOIN nodes p ON p.nid = e.from_id \
         JOIN nodes pkg ON pkg.nid = e.to_id \
         WHERE e.kind = {} AND p.kind IN ({p_kinds}) AND pkg.kind = {} \
         GROUP BY p.id;",
        RelationshipKind::DependsOn.id(),
        NodeKind::Package.id()
    );
    if let Ok(res) = store.execute_sql(&sql, &BTreeMap::new()) {
        for r in res.rows {
            let pid = r.first().and_then(Value::as_str).unwrap_or("");
            let cnt = r.get(1).and_then(Value::as_i64).unwrap_or(0);
            if !pid.is_empty()
                && let Some(&idx) = node_idx_by_id.get(&pid.to_ascii_lowercase())
            {
                nodes[idx]
                    .props
                    .insert("package_count".into(), cnt.to_string());
            }
        }
    }
}

struct OwnerIndexEntry {
    id: String,
    trim_id_low: String,
    norm_path: String,
    name_low: String,
    order: usize,
}

struct ProjectOwnerIndex {
    by_exact_id: HashMap<String, String>,
    by_colon_prefix: HashMap<String, String>,
    by_norm_path: HashMap<String, String>,
    by_proj_name: HashMap<String, (String, usize)>,
    root_project_id: Option<String>,
    is_empty: bool,
}

impl ProjectOwnerIndex {
    fn build(projects: &[&TopoNode]) -> Self {
        let mut by_exact_id = HashMap::new();
        let mut by_colon_prefix = HashMap::new();
        let mut by_norm_path = HashMap::new();
        let mut by_proj_name = HashMap::new();
        let mut root_project_id = None;

        for (i, p) in projects.iter().enumerate() {
            if p.id.is_empty() {
                continue;
            }
            let entry = OwnerIndexEntry {
                id: p.id.clone(),
                trim_id_low: p.id.trim_end_matches(':').to_ascii_lowercase(),
                norm_path: normalize_rel_path(
                    p.file_path
                        .as_deref()
                        .or_else(|| p.props.get("path").map(String::as_str))
                        .unwrap_or(""),
                ),
                name_low: p.name.to_ascii_lowercase(),
                order: i,
            };
            by_exact_id
                .entry(p.id.to_ascii_lowercase())
                .or_insert_with(|| entry.id.clone());
            if !entry.trim_id_low.is_empty() {
                by_exact_id
                    .entry(entry.trim_id_low.clone())
                    .or_insert_with(|| entry.id.clone());
                by_colon_prefix
                    .entry(entry.trim_id_low.clone())
                    .or_insert_with(|| entry.id.clone());
            }
            if entry.norm_path.is_empty() || entry.norm_path == "." {
                if root_project_id.is_none() {
                    root_project_id = Some(entry.id.clone());
                }
            } else {
                by_norm_path
                    .entry(entry.norm_path.to_ascii_lowercase())
                    .or_insert_with(|| entry.id.clone());
            }
            if p.name.len() > 2 {
                by_proj_name
                    .entry(entry.name_low)
                    .or_insert((entry.id, entry.order));
            }
        }

        Self {
            by_exact_id,
            by_colon_prefix,
            by_norm_path,
            by_proj_name,
            root_project_id,
            is_empty: projects.is_empty(),
        }
    }

    fn find_owner<'a>(&'a self, source_id: &str) -> Option<&'a str> {
        if self.is_empty || source_id.is_empty() || is_external_or_package_urn(source_id) {
            return None;
        }
        let low = source_id.to_ascii_lowercase();
        if let Some(exact) = self.by_exact_id.get(&low) {
            return Some(exact.as_str());
        }

        let mut search_from = 0;
        let mut best_colon: Option<&str> = None;
        while let Some(rel) = low[search_from..].find(':') {
            let colon_idx = search_from + rel;
            if colon_idx > 0
                && let Some(cand) = self.by_colon_prefix.get(&low[..colon_idx])
            {
                best_colon = Some(cand.as_str());
            }
            search_from = colon_idx + 1;
        }
        if best_colon.is_some() {
            return best_colon;
        }

        let (norm_fp, is_known_urn) = extract_comparable_path(source_id)?;
        let norm_fp_low = norm_fp.to_ascii_lowercase();

        if !norm_fp_low.is_empty() {
            if let Some(exact) = self.by_norm_path.get(&norm_fp_low) {
                return Some(exact.as_str());
            }
            let mut cur = norm_fp_low.as_str();
            while let Some(slash) = cur.rfind('/') {
                if slash == 0 {
                    break;
                }
                cur = &cur[..slash];
                if let Some(m) = self.by_norm_path.get(cur) {
                    return Some(m.as_str());
                }
            }
        }

        if !self.by_proj_name.is_empty() && !norm_fp_low.is_empty() {
            let mut best_node: Option<&str> = None;
            let mut best_order = usize::MAX;
            let mut start = 0;
            while let Some(rel) = norm_fp_low[start..].find('/') {
                let slash = start + rel;
                if slash > start {
                    let seg = &norm_fp_low[start..slash];
                    if let Some((nid, ord)) = self.by_proj_name.get(seg)
                        && *ord < best_order
                    {
                        best_order = *ord;
                        best_node = Some(nid.as_str());
                    }
                }
                start = slash + 1;
            }
            if best_node.is_some() {
                return best_node;
            }
        }

        if let Some(ref root_id) = self.root_project_id
            && is_known_urn
            && !norm_fp.contains(':')
        {
            return Some(root_id.as_str());
        }
        None
    }
}

fn populate_system_context_edges(
    store: &GraphStore,
    nodes: &[TopoNode],
    node_idx_by_id: &HashMap<String, usize>,
    db_id_to_canonical: &HashMap<String, String>,
    project_to_workload: &HashMap<String, String>,
) -> Vec<TopoEdge> {
    let rels = rel_kinds_in_sql(&[
        RelationshipKind::ServiceCall,
        RelationshipKind::DependsOn,
        RelationshipKind::UsesDb,
        RelationshipKind::UsesCloud,
        RelationshipKind::ReadsFrom,
        RelationshipKind::WritesTo,
        RelationshipKind::PublishesTo,
        RelationshipKind::Triggers,
        RelationshipKind::SubscribesTo,
        RelationshipKind::IntegratesWith,
        RelationshipKind::CallsEndpoint,
        RelationshipKind::Library,
        RelationshipKind::SubscribedBy,
        RelationshipKind::PublishedBy,
        RelationshipKind::Tests,
        RelationshipKind::Deploys,
    ]);
    let sql = format!(
        "SELECT src.id, tgt.id, e.kind, json(e.properties) \
         FROM edges e \
         JOIN nodes src ON src.nid = e.from_id \
         JOIN nodes tgt ON tgt.nid = e.to_id \
         WHERE e.kind IN ({rels}) AND tgt.kind <> {};",
        NodeKind::Table.id()
    );
    let rows = store
        .execute_sql(&sql, &BTreeMap::new())
        .map(|r| r.rows)
        .unwrap_or_default();

    let project_nodes: Vec<&TopoNode> = nodes
        .iter()
        .filter(|n| is_project_node_kind(&n.kind))
        .collect();
    let owner_index = ProjectOwnerIndex::build(&project_nodes);

    let mut edge_set: HashSet<(String, String, String)> = HashSet::new();
    let mut existing_pairs: HashSet<(String, String)> = HashSet::new();
    let mut out_edges: Vec<TopoEdge> = Vec::new();

    let remap_id = |raw: &str| -> String {
        let low = raw.to_ascii_lowercase();
        let step1 = db_id_to_canonical
            .get(&low)
            .cloned()
            .unwrap_or_else(|| raw.to_owned());
        let step2 = project_to_workload
            .get(&step1.to_ascii_lowercase())
            .cloned()
            .unwrap_or(step1);
        if node_idx_by_id.contains_key(&step2.to_ascii_lowercase()) {
            return step2;
        }
        if let Some(owner_id) = owner_index.find_owner(&step2) {
            return project_to_workload
                .get(&owner_id.to_ascii_lowercase())
                .cloned()
                .unwrap_or_else(|| owner_id.to_owned());
        }
        step2
    };

    for r in rows {
        let raw_from = r.first().and_then(Value::as_str).unwrap_or("");
        let raw_to = r.get(1).and_then(Value::as_str).unwrap_or("");
        let r_kind_i = r.get(2).and_then(Value::as_i64).unwrap_or(0) as i32;
        let r_kind = decode_rel_kind(r_kind_i).unwrap_or("DEPENDS_ON");

        let mut from_id = remap_id(raw_from);
        let mut to_id = remap_id(raw_to);

        let (Some(&s_idx), Some(&t_idx)) = (
            node_idx_by_id.get(&from_id.to_ascii_lowercase()),
            node_idx_by_id.get(&to_id.to_ascii_lowercase()),
        ) else {
            continue;
        };
        if s_idx == t_idx {
            continue;
        }
        let mut src_node = &nodes[s_idx];
        let mut tgt_node = &nodes[t_idx];

        let mut edge_props = parse_string_props_map(r.get(3));
        let rel_enum = RelationshipKind::from_label(r_kind);
        let is_csharp_proj_ref = rel_enum == Some(RelationshipKind::DependsOn)
            && !edge_props.contains_key("dependency_type")
            && !edge_props.contains_key("category")
            && src_node
                .props
                .get("project_type")
                .is_some_and(|p| is_dotnet_lang_or_pt(p))
            && tgt_node
                .props
                .get("project_type")
                .is_some_and(|p| is_dotnet_lang_or_pt(p))
            && tgt_node.kind == "Project"
            && tgt_node.props.get("role").is_none_or(String::is_empty);
        let is_app_static_dep = rel_enum == Some(RelationshipKind::DependsOn)
            && src_node.kind == "App"
            && tgt_node.kind == "App";
        let is_target_lib = tgt_node.kind == "Package"
            || is_library_project(tgt_node)
            || is_csharp_proj_ref
            || is_app_static_dep;

        let (mut cat_str, mut dep_type, norm_kind) = normalize_edge_category(
            r_kind,
            &src_node.kind,
            &tgt_node.kind,
            edge_props.get("category").map(String::as_str),
            edge_props.get("dependency_type").map(String::as_str),
            is_target_lib,
        );

        let mut effective_norm_kind = norm_kind;
        if rel_enum == Some(RelationshipKind::Deploys) {
            cat_str = "deployment";
            dep_type = "deploys";
            effective_norm_kind = "DEPLOYS";
        } else if rel_enum == Some(RelationshipKind::Tests) {
            cat_str = "test";
            dep_type = "tests";
            effective_norm_kind = "TESTS";
        } else if is_target_lib {
            cat_str = "library";
            dep_type = "library";
            effective_norm_kind = if rel_enum == Some(RelationshipKind::DependsOn) {
                "DEPENDS_ON"
            } else {
                "LIBRARY"
            };
        } else if rel_enum == Some(RelationshipKind::UsesCloud) && tgt_node.kind == "CloudService" {
            cat_str = "service_call";
            dep_type = "external_resource";
            effective_norm_kind = "USES_CLOUD";
        } else if tgt_node.kind == "CloudService"
            && matches!(
                rel_enum,
                Some(RelationshipKind::ReadsFrom | RelationshipKind::WritesTo)
            )
        {
            cat_str = "service_call";
            dep_type = "external_resource";
            effective_norm_kind = r_kind;
        }

        edge_props.insert("category".into(), cat_str.into());
        edge_props.insert("dependency_type".into(), dep_type.into());

        let is_both_projects = matches!(
            NodeKind::from_label(&src_node.kind),
            Some(NodeKind::Project | NodeKind::Service | NodeKind::Worker | NodeKind::App)
        ) && matches!(
            NodeKind::from_label(&tgt_node.kind),
            Some(NodeKind::Project | NodeKind::Service | NodeKind::Worker | NodeKind::App)
        );
        if is_both_projects {
            if matches!(
                rel_enum,
                Some(
                    RelationshipKind::SubscribesTo
                        | RelationshipKind::SubscribedBy
                        | RelationshipKind::PublishesTo
                        | RelationshipKind::PublishedBy
                )
            ) {
                continue;
            }
            if cat_str == "messaging" {
                cat_str = "service_call";
                dep_type = "service_call";
                edge_props.insert("category".into(), cat_str.into());
                edge_props.insert("dependency_type".into(), dep_type.into());
            }
        }

        let eff_enum = RelationshipKind::from_label(effective_norm_kind);
        let out_kind = if rel_enum == Some(RelationshipKind::Tests) {
            "TESTS"
        } else if rel_enum == Some(RelationshipKind::UsesCloud) && tgt_node.kind == "CloudService" {
            "USES_CLOUD"
        } else if tgt_node.kind == "CloudService"
            && matches!(
                rel_enum,
                Some(RelationshipKind::ReadsFrom | RelationshipKind::WritesTo)
            )
        {
            r_kind
        } else if cat_str == "library" {
            "LIBRARY"
        } else if cat_str == "service_call" {
            if rel_enum == Some(RelationshipKind::CallsEndpoint) {
                "CALLS_ENDPOINT"
            } else {
                "SERVICE_CALL"
            }
        } else if cat_str == "database" {
            "USES_DB"
        } else if cat_str == "messaging" {
            if matches!(
                eff_enum,
                Some(
                    RelationshipKind::PublishesTo
                        | RelationshipKind::PublishedBy
                        | RelationshipKind::SubscribedBy
                        | RelationshipKind::SubscribesTo
                )
            ) {
                effective_norm_kind
            } else if matches!(
                rel_enum,
                Some(RelationshipKind::PublishesTo | RelationshipKind::PublishedBy)
            ) || r_kind == "PUBLISHES"
            {
                "PUBLISHES_TO"
            } else {
                "SUBSCRIBES_TO"
            }
        } else {
            effective_norm_kind
        };

        if cat_str == "messaging" {
            let is_topic_src = is_topic_node_or_urn(&src_node.kind, &from_id);
            let is_topic_tgt = is_topic_node_or_urn(&tgt_node.kind, &to_id);

            if (out_kind == "PUBLISHES_TO" && is_topic_src && !is_topic_tgt)
                || (out_kind == "SUBSCRIBES_TO" && is_topic_tgt && !is_topic_src)
            {
                std::mem::swap(&mut from_id, &mut to_id);
                std::mem::swap(&mut src_node, &mut tgt_node);
            }
        }

        let src_sem = src_node
            .props
            .get("is_semantic_entity")
            .is_some_and(|v| v == "true");
        let tgt_sem = tgt_node
            .props
            .get("is_semantic_entity")
            .is_some_and(|v| v == "true");
        if src_sem && tgt_sem && out_kind != "LIBRARY" {
            edge_props.insert("is_semantic".into(), "true".into());
        }
        if !edge_props.contains_key("is_semantic") {
            edge_props.insert("is_semantic".into(), "false".into());
        }

        let is_trans = edge_props
            .get("is_transitive")
            .is_some_and(|v| v == "true")
            || edge_props
                .get("semantic_lifted")
                .is_some_and(|v| v == "true");
        let is_inferred = is_trans
            || edge_props
                .get("is_late_bound")
                .is_some_and(|v| v == "true")
            || edge_props.get("inferred").is_some_and(|v| v == "true")
            || edge_props.get("is_semantic").is_some_and(|v| v == "true");

        // C# `edgeSet` uses default Ordinal tuple comparison (`(fromId, toId, outKind)`).
        if edge_set.insert((from_id.clone(), to_id.clone(), out_kind.to_owned())) {
            existing_pairs.insert((from_id.clone(), to_id.clone()));
            out_edges.push(TopoEdge {
                id: format!("{from_id}->{to_id}:{out_kind}"),
                source: from_id,
                target: to_id,
                kind: out_kind.to_owned(),
                category: cat_str.to_owned(),
                is_transitive: is_trans,
                is_inferred,
                props: edge_props,
            });
        }
    }

    for (raw_db_id, canonical_id) in db_id_to_canonical {
        if let Some(owning_id) = owner_index.find_owner(raw_db_id) {
            let src_raw = project_to_workload
                .get(&owning_id.to_ascii_lowercase())
                .cloned()
                .unwrap_or_else(|| owning_id.to_owned());
            if let Some(&s_idx) = node_idx_by_id.get(&src_raw.to_ascii_lowercase())
                && let Some(&t_idx) = node_idx_by_id.get(&canonical_id.to_ascii_lowercase())
            {
                let src_id = nodes[s_idx].id.clone();
                let tgt_id = nodes[t_idx].id.clone();
                if existing_pairs.insert((src_id.clone(), tgt_id.clone())) {
                    let mut p = BTreeMap::new();
                    p.insert("dependency_type".into(), "database".into());
                    p.insert("is_semantic".into(), "true".into());
                    out_edges.push(TopoEdge {
                        id: format!("{src_id}->{tgt_id}:USES_DB"),
                        source: src_id,
                        target: tgt_id,
                        kind: "USES_DB".into(),
                        category: "database".into(),
                        is_transitive: false,
                        is_inferred: false,
                        props: p,
                    });
                }
            }
        }
    }

    out_edges
}

fn lift_transitive_semantic_relations(graph: &mut TopoGraph) {
    let mut nodes_by_id: HashMap<String, TopoNode> = HashMap::new();
    let mut services: Vec<(String, String)> = Vec::new();
    let mut libraries: HashMap<String, TopoNode> = HashMap::new();

    for n in &graph.nodes {
        let low = n.id.to_ascii_lowercase();
        nodes_by_id.entry(low.clone()).or_insert_with(|| n.clone());
        if is_project_node_kind(&n.kind) {
            if is_library_project(n) {
                libraries.entry(low).or_insert_with(|| n.clone());
            } else {
                services.push((n.id.clone(), n.name.clone()));
            }
        }
    }

    let mut out_edges: HashMap<String, Vec<TopoEdge>> = HashMap::new();
    let mut in_edges: HashMap<String, Vec<TopoEdge>> = HashMap::new();
    let mut existing_pairs: HashSet<(String, String)> = HashSet::new();
    let mut existing_sub_pairs: HashSet<(String, String)> = HashSet::new();
    let mut existing_pub_pairs: HashSet<(String, String)> = HashSet::new();
    let mut existing_svc_pairs: HashSet<(String, String)> = HashSet::new();
    let mut existing_ext_pairs: HashSet<(String, String)> = HashSet::new();

    for edge in &graph.edges {
        out_edges
            .entry(edge.source.to_ascii_lowercase())
            .or_default()
            .push(edge.clone());
        in_edges
            .entry(edge.target.to_ascii_lowercase())
            .or_default()
            .push(edge.clone());

        let pair = (edge.source.clone(), edge.target.clone());
        existing_pairs.insert(pair.clone());
        let ek = RelationshipKind::from_label(&edge.kind);
        if matches!(
            ek,
            Some(RelationshipKind::SubscribesTo | RelationshipKind::SubscribedBy)
        ) {
            existing_sub_pairs.insert(pair.clone());
        }
        if matches!(
            ek,
            Some(RelationshipKind::Triggers | RelationshipKind::PublishesTo)
        ) {
            existing_pub_pairs.insert(pair.clone());
        }
        if matches!(
            ek,
            Some(RelationshipKind::ServiceCall | RelationshipKind::CallsEndpoint)
        ) {
            existing_svc_pairs.insert(pair.clone());
        }
        if ek == Some(RelationshipKind::ServiceCall) {
            existing_ext_pairs.insert(pair);
        }
    }

    let mut lifted: Vec<TopoEdge> = Vec::new();
    for (svc_id, _) in services {
        let svc_low = svc_id.to_ascii_lowercase();
        let mut visited: HashSet<String> = HashSet::new();
        visited.insert(svc_low.clone());
        let mut queue: VecDeque<(String, usize, String)> = VecDeque::new();

        if let Some(init) = out_edges.get(&svc_low) {
            for edge in init {
                let t_low = edge.target.to_ascii_lowercase();
                if let Some(lib_node) = libraries.get(&t_low)
                    && visited.insert(t_low.clone())
                {
                    queue.push_back((t_low, 1, lib_node.name.clone()));
                }
            }
        }

        while let Some((curr_low, depth, via_lib)) = queue.pop_front() {
            if let Some(incoming) = in_edges.get(&curr_low) {
                for in_edge in incoming {
                    let Some(src_node) = nodes_by_id.get(&in_edge.source.to_ascii_lowercase())
                    else {
                        continue;
                    };
                    if src_node.kind == "Topic"
                        || matches!(
                            RelationshipKind::from_label(&in_edge.kind),
                            Some(
                                RelationshipKind::Triggers
                                    | RelationshipKind::SubscribesTo
                                    | RelationshipKind::SubscribedBy
                            )
                        )
                    {
                        if is_internal_topic_node(src_node)
                            || in_edge
                                .props
                                .get("is_internal")
                                .is_some_and(|v| v == "true")
                        {
                            continue;
                        }
                        if existing_sub_pairs.insert((svc_id.clone(), src_node.id.clone())) {
                            existing_sub_pairs.insert((src_node.id.clone(), svc_id.clone()));
                            existing_pairs.insert((svc_id.clone(), src_node.id.clone()));
                            lifted.push(make_lifted_edge(
                                &svc_id,
                                &src_node.id,
                                "SUBSCRIBES_TO",
                                "messaging",
                                true,
                                &via_lib,
                            ));
                        }
                    }
                }
            }

            if let Some(outs) = out_edges.get(&curr_low) {
                for edge in outs {
                    let t_low = edge.target.to_ascii_lowercase();
                    let Some(tgt_node) = nodes_by_id.get(&t_low) else {
                        continue;
                    };

                    if tgt_node.kind == "Database" || edge.kind == "USES_DB" {
                        if existing_pairs.insert((svc_id.clone(), tgt_node.id.clone())) {
                            lifted.push(make_lifted_edge(
                                &svc_id,
                                &tgt_node.id,
                                "USES_DB",
                                "database",
                                false,
                                &via_lib,
                            ));
                        }
                    } else if is_project_node_kind(&tgt_node.kind)
                        && !is_library_project(tgt_node)
                        && tgt_node.id != svc_id
                        && (matches!(
                            RelationshipKind::from_label(&edge.kind),
                            Some(RelationshipKind::ServiceCall | RelationshipKind::CallsEndpoint)
                        )
                            || edge.category == "service_call"
                            || edge
                                .props
                                .get("dependency_type")
                                .is_some_and(|v| v == "service_call"))
                    {
                        if existing_svc_pairs.insert((svc_id.clone(), tgt_node.id.clone())) {
                            existing_ext_pairs.insert((svc_id.clone(), tgt_node.id.clone()));
                            existing_pairs.insert((svc_id.clone(), tgt_node.id.clone()));
                            lifted.push(make_lifted_edge(
                                &svc_id,
                                &tgt_node.id,
                                "SERVICE_CALL",
                                "service_call",
                                false,
                                &via_lib,
                            ));
                        }
                    } else if tgt_node.kind == "ExternalService" {
                        if existing_ext_pairs.insert((svc_id.clone(), tgt_node.id.clone())) {
                            existing_svc_pairs.insert((svc_id.clone(), tgt_node.id.clone()));
                            existing_pairs.insert((svc_id.clone(), tgt_node.id.clone()));
                            lifted.push(make_lifted_edge(
                                &svc_id,
                                &tgt_node.id,
                                "SERVICE_CALL",
                                "service_call",
                                false,
                                &via_lib,
                            ));
                        }
                    } else if tgt_node.kind == "Topic" {
                        if is_internal_topic_node(tgt_node)
                            || edge
                                .props
                                .get("is_internal")
                                .is_some_and(|v| v == "true")
                        {
                            continue;
                        }
                        if matches!(
                            RelationshipKind::from_label(&edge.kind),
                            Some(RelationshipKind::SubscribesTo | RelationshipKind::SubscribedBy)
                        ) || edge.kind == "SUBSCRIBES"
                        {
                            if existing_sub_pairs.insert((svc_id.clone(), tgt_node.id.clone())) {
                                existing_sub_pairs.insert((tgt_node.id.clone(), svc_id.clone()));
                                existing_pairs.insert((svc_id.clone(), tgt_node.id.clone()));
                                lifted.push(make_lifted_edge(
                                    &svc_id,
                                    &tgt_node.id,
                                    "SUBSCRIBES_TO",
                                    "messaging",
                                    true,
                                    &via_lib,
                                ));
                            }
                        } else if existing_pub_pairs.insert((svc_id.clone(), tgt_node.id.clone())) {
                            existing_pairs.insert((svc_id.clone(), tgt_node.id.clone()));
                            lifted.push(make_lifted_edge(
                                &svc_id,
                                &tgt_node.id,
                                "PUBLISHES_TO",
                                "messaging",
                                true,
                                &via_lib,
                            ));
                        }
                    } else if let Some(next_lib) = libraries.get(&t_low)
                        && depth < 8
                        && visited.insert(t_low.clone())
                    {
                        queue.push_back((
                            t_low,
                            depth + 1,
                            format!("{via_lib} -> {}", next_lib.name),
                        ));
                    }
                }
            }
        }
    }

    graph.edges.extend(lifted);
}

fn make_lifted_edge(
    src: &str,
    tgt: &str,
    kind: &str,
    cat: &str,
    is_transitive: bool,
    via_lib: &str,
) -> TopoEdge {
    let mut props = BTreeMap::new();
    props.insert("dependency_type".into(), cat.into());
    props.insert("is_semantic".into(), "true".into());
    props.insert("semantic_lifted".into(), "true".into());
    props.insert("via_library".into(), via_lib.into());
    TopoEdge {
        id: format!("{src}->{tgt}:{kind}"),
        source: src.into(),
        target: tgt.into(),
        kind: kind.into(),
        category: cat.into(),
        is_transitive,
        is_inferred: true,
        props,
    }
}

fn filter_shared_databases(graph: &mut TopoGraph) {
    let mut db_in_deg: HashMap<String, usize> = HashMap::new();
    for e in &graph.edges {
        if e.category == "database" || e.kind == "USES_DB" {
            *db_in_deg
                .entry(e.target.to_ascii_lowercase())
                .or_insert(0) += 1;
        }
    }
    let single_conn: HashSet<String> = graph
        .nodes
        .iter()
        .filter(|n| {
            n.kind == "Database"
                && db_in_deg
                    .get(&n.id.to_ascii_lowercase())
                    .copied()
                    .unwrap_or(0)
                    <= 1
        })
        .map(|n| n.id.to_ascii_lowercase())
        .collect();
    if !single_conn.is_empty() {
        graph
            .nodes
            .retain(|n| !single_conn.contains(&n.id.to_ascii_lowercase()));
        graph.edges.retain(|e| {
            !single_conn.contains(&e.source.to_ascii_lowercase())
                && !single_conn.contains(&e.target.to_ascii_lowercase())
        });
    }
}

fn prune_orphan_or_test_only_databases(graph: &mut TopoGraph) {
    let non_test_ids: HashSet<String> = graph
        .nodes
        .iter()
        .filter(|n| {
            let nk = NodeKind::from_label(&n.kind);
            let rk = n.props.get("role").and_then(|r| NodeKind::from_label(r));
            let ek = n
                .props
                .get("entity_kind")
                .and_then(|v| NodeKind::from_label(v));
            !matches!(nk, Some(NodeKind::TestSuite | NodeKind::Test))
                && !matches!(rk, Some(NodeKind::TestSuite | NodeKind::Test))
                && !matches!(ek, Some(NodeKind::TestSuite | NodeKind::Test))
                && !n
                    .props
                    .get("is_test")
                    .is_some_and(|v| v.eq_ignore_ascii_case("true"))
        })
        .map(|n| n.id.to_ascii_lowercase())
        .collect();

    let mut used_db_ids: HashSet<String> = HashSet::new();
    let mut used_ext_ids: HashSet<String> = HashSet::new();
    for e in &graph.edges {
        let s_low = e.source.to_ascii_lowercase();
        let t_low = e.target.to_ascii_lowercase();
        if !non_test_ids.contains(&s_low) && !non_test_ids.contains(&t_low) {
            continue;
        }
        used_ext_ids.insert(s_low.clone());
        used_ext_ids.insert(t_low.clone());
        if matches!(
            RelationshipKind::from_label(&e.kind),
            Some(
                RelationshipKind::UsesDb
                    | RelationshipKind::ReadsFrom
                    | RelationshipKind::WritesTo
            )
        ) || e.kind == "ACCESSES_TABLE"
            || e.category == "database"
        {
            used_db_ids.insert(s_low);
            used_db_ids.insert(t_low);
        }
    }

    let orphan_ids: HashSet<String> = graph
        .nodes
        .iter()
        .filter(|n| {
            let low = n.id.to_ascii_lowercase();
            (n.kind == "Database" && !used_db_ids.contains(&low))
                || (n.kind == "ExternalService" && !used_ext_ids.contains(&low))
        })
        .map(|n| n.id.to_ascii_lowercase())
        .collect();
    if !orphan_ids.is_empty() {
        graph
            .nodes
            .retain(|n| !orphan_ids.contains(&n.id.to_ascii_lowercase()));
        graph.edges.retain(|e| {
            !orphan_ids.contains(&e.source.to_ascii_lowercase())
                && !orphan_ids.contains(&e.target.to_ascii_lowercase())
        });
    }
}

pub fn is_project_node_kind(kind: &str) -> bool {
    matches!(
        NodeKind::from_label(kind),
        Some(
            NodeKind::Project
                | NodeKind::Service
                | NodeKind::App
                | NodeKind::Ingress
                | NodeKind::Library
                | NodeKind::SharedLibrary
                | NodeKind::Worker
                | NodeKind::CliTool
                | NodeKind::TestSuite
        )
    )
}

pub fn is_architectural_subsystem(node: &TopoNode) -> bool {
    node.props
        .get("architectural_subsystem")
        .is_some_and(|v| v.eq_ignore_ascii_case("true"))
}

pub fn is_library_project(node: &TopoNode) -> bool {
    let nk = NodeKind::from_label(&node.kind);
    if nk == Some(NodeKind::TestSuite) || is_architectural_subsystem(node) {
        return false;
    }
    if matches!(nk, Some(NodeKind::Library | NodeKind::SharedLibrary)) {
        return true;
    }
    if !is_project_node_kind(&node.kind) {
        return false;
    }
    if let Some(is_lib) = node.props.get("is_library") {
        if is_lib == "true" {
            return true;
        }
        if is_lib == "false" {
            return false;
        }
    }
    if node
        .props
        .get("project_type")
        .is_some_and(|pt| pt.eq_ignore_ascii_case("library"))
    {
        return true;
    }
    if let Some(role) = node.props.get("role").map(String::as_str) {
        match NodeKind::from_label(role) {
            Some(NodeKind::Test | NodeKind::TestSuite) => return false,
            Some(NodeKind::Library | NodeKind::SharedLibrary) => return true,
            Some(NodeKind::Service | NodeKind::App | NodeKind::Worker | NodeKind::CliTool) => {
                return false;
            }
            _ => {}
        }
    }
    false
}

pub fn is_internal_topic_node(node: &TopoNode) -> bool {
    if node.kind != "Topic" {
        return false;
    }
    let broker = node
        .props
        .get("broker_type")
        .or_else(|| node.props.get("broker"))
        .map(String::as_str)
        .unwrap_or("");
    let id_low = node.id.to_ascii_lowercase();
    is_internal_topic_props(&id_low, broker, &node.props)
}

fn parse_edge_cat_label(s: &str) -> Option<&'static str> {
    if let Some(nk) = NodeKind::from_label(s) {
        return match nk {
            NodeKind::Library | NodeKind::SharedLibrary | NodeKind::Package => Some("library"),
            NodeKind::Database => Some("database"),
            NodeKind::Topic | NodeKind::Message => Some("messaging"),
            NodeKind::ExternalService => Some("external"),
            _ => None,
        };
    }
    if s.trim().eq_ignore_ascii_case("messaging") {
        return Some("messaging");
    }
    match s.trim().to_ascii_lowercase().as_str() {
        "service_call" | "servicecall" | "http" | "rpc" | "grpc" => Some("service_call"),
        _ => None,
    }
}

fn normalize_edge_category(
    raw_kind: &str,
    source_kind: &str,
    target_kind: &str,
    existing_cat: Option<&str>,
    existing_dep: Option<&str>,
    is_target_lib: bool,
) -> (&'static str, &'static str, &'static str) {
    let kind_up = raw_kind.to_ascii_uppercase();
    let rk = RelationshipKind::from_label(&kind_up);
    let src_nk = NodeKind::from_label(source_kind);
    let tgt_nk = NodeKind::from_label(target_kind);

    if tgt_nk == Some(NodeKind::CloudService)
        && matches!(
            rk,
            Some(
                RelationshipKind::UsesCloud
                    | RelationshipKind::ReadsFrom
                    | RelationshipKind::WritesTo
            )
        )
    {
        let nk = match rk {
            Some(RelationshipKind::ReadsFrom) => "READS_FROM",
            Some(RelationshipKind::WritesTo) => "WRITES_TO",
            _ => "USES_CLOUD",
        };
        return ("service_call", "external_resource", nk);
    }
    if rk == Some(RelationshipKind::Tests) {
        return ("unidentified_dependency", "tests", "TESTS");
    }

    let cat: &'static str = if is_target_lib
        || matches!(tgt_nk, Some(NodeKind::Package | NodeKind::Library | NodeKind::SharedLibrary))
        || existing_dep.and_then(parse_edge_cat_label) == Some("library")
        || existing_cat.and_then(parse_edge_cat_label) == Some("library")
    {
        "library"
    } else if let Some(c) = existing_cat.and_then(parse_edge_cat_label) {
        c
    } else if let Some(d) = existing_dep.and_then(parse_edge_cat_label) {
        d
    } else if rk == Some(RelationshipKind::UsesDb)
        || tgt_nk == Some(NodeKind::Database)
        || src_nk == Some(NodeKind::Database)
    {
        "database"
    } else if tgt_nk == Some(NodeKind::Topic) || src_nk == Some(NodeKind::Topic) {
        "messaging"
    } else if matches!(
        rk,
        Some(
            RelationshipKind::Triggers
                | RelationshipKind::PublishesTo
                | RelationshipKind::SubscribesTo
                | RelationshipKind::SubscribedBy
                | RelationshipKind::PublishedBy
        )
    ) || kind_up == "PUBLISHES"
    {
        if src_nk == Some(NodeKind::Project) && tgt_nk == Some(NodeKind::Project) {
            "unidentified_dependency"
        } else {
            "messaging"
        }
    } else if matches!(
        rk,
        Some(RelationshipKind::ServiceCall | RelationshipKind::CallsEndpoint)
    ) || tgt_nk == Some(NodeKind::ExternalService)
        || src_nk == Some(NodeKind::ExternalService)
    {
        "service_call"
    } else {
        "unidentified_dependency"
    };

    let norm_kind: &'static str = if cat == "database" {
        "USES_DB"
    } else if rk == Some(RelationshipKind::Triggers)
        && tgt_nk != Some(NodeKind::Topic)
        && src_nk != Some(NodeKind::Topic)
    {
        "TRIGGERS"
    } else if cat == "messaging" {
        if src_nk == Some(NodeKind::Topic) {
            if rk == Some(RelationshipKind::PublishedBy) {
                "PUBLISHED_BY"
            } else {
                "SUBSCRIBED_BY"
            }
        } else if matches!(
            rk,
            Some(RelationshipKind::PublishesTo | RelationshipKind::PublishedBy)
        ) || kind_up == "PUBLISHES"
        {
            "PUBLISHES_TO"
        } else {
            "SUBSCRIBES_TO"
        }
    } else if rk == Some(RelationshipKind::DependsOn) {
        "DEPENDS_ON"
    } else if rk == Some(RelationshipKind::Configures) {
        "CONFIGURES"
    } else if cat == "service_call" {
        if rk == Some(RelationshipKind::CallsEndpoint) {
            "CALLS_ENDPOINT"
        } else {
            "SERVICE_CALL"
        }
    } else if cat == "library" && rk == Some(RelationshipKind::Library) {
        "LIBRARY"
    } else {
        "DEPENDS_ON"
    };

    (cat, cat, norm_kind)
}

fn canonicalize_database(
    raw_name: &str,
    raw_db_type: &str,
    raw_engine: &str,
    raw_schema: &str,
    fallback_engine: Option<&str>,
) -> (String, String, String) {
    let trimmed = raw_name.trim();
    let db_type = if raw_db_type.trim().is_empty() {
        "relational".to_owned()
    } else {
        raw_db_type.trim().to_ascii_lowercase()
    };

    let eff_raw_engine = if !raw_engine.trim().is_empty()
        && !is_generic_db_or_default(raw_engine)
        && !raw_engine.eq_ignore_ascii_case("relational")
    {
        Some(raw_engine.trim())
    } else {
        fallback_engine.or({
            if raw_engine.trim().is_empty() {
                None
            } else {
                Some(raw_engine.trim())
            }
        })
    };

    if let Some((left, right)) = trimmed.split_once('.') {
        let mut tech_prefix = left.trim();
        if is_generic_db_or_default(tech_prefix)
            && let Some(eng) = eff_raw_engine
        {
            tech_prefix = eng;
        }
        let (tech_name, tech_type, tech_key) = canonicalize_tech_only(tech_prefix, &db_type);
        let (schema_part, schema_clean) = clean_db_schema_part(right, &tech_name, &tech_type);
        return (
            format!("{tech_name}.{schema_part}"),
            tech_type,
            format!("{tech_key}:{schema_clean}"),
        );
    }

    if !raw_schema.trim().is_empty()
        && !raw_schema.trim().eq_ignore_ascii_case("database")
        && is_valid_schema_id(raw_schema.trim())
    {
        let mut eff_tech = eff_raw_engine.unwrap_or(trimmed);
        if is_generic_db_or_default(eff_tech)
            && let Some(fb) = fallback_engine
        {
            eff_tech = fb;
        }
        let (tech_name, tech_type, tech_key) = canonicalize_tech_only(eff_tech, &db_type);
        let (schema_part, schema_clean) = clean_db_schema_part(raw_schema, &tech_name, &tech_type);
        return (
            format!("{tech_name}.{schema_part}"),
            tech_type,
            format!("{tech_key}:{schema_clean}"),
        );
    }

    if is_generic_db_or_default(trimmed)
        && let Some(eng) = eff_raw_engine
    {
        let (tech_name, tech_type, tech_key) = canonicalize_tech_only(eng, &db_type);
        let def_schema = default_schema_for_engine(&tech_name, &tech_type);
        let schema_clean = sanitize_schema_key(def_schema);
        return (
            format!("{tech_name}.{def_schema}"),
            tech_type,
            format!("{tech_key}:{schema_clean}"),
        );
    }

    if let Some(exp_eng) = eff_raw_engine
        && !is_generic_db_or_default(exp_eng)
        && !exp_eng.eq_ignore_ascii_case("relational")
        && !is_generic_db_or_default(trimmed)
        && is_valid_schema_id(trimmed)
    {
        let (tech_name, tech_type, tech_key) = canonicalize_tech_only(exp_eng, &db_type);
        if !trimmed.eq_ignore_ascii_case(&tech_name)
            && !trimmed.eq_ignore_ascii_case(&tech_key)
            && !is_known_db_engine_word(&trimmed.to_ascii_lowercase())
        {
            let (schema_part, schema_clean) = clean_db_schema_part(trimmed, &tech_name, &tech_type);
            return (
                format!("{tech_name}.{schema_part}"),
                tech_type,
                format!("{tech_key}:{schema_clean}"),
            );
        }
    }

    canonicalize_tech_only(trimmed, &db_type)
}

fn clean_db_schema_part(raw: &str, tech_name: &str, tech_type: &str) -> (String, String) {
    let mut s = strip_database_suffix(&normalize_service_name(raw.trim()));
    while s.contains("--") {
        s = s.replace("--", "-");
    }
    s = s.trim_matches(['_', '-']).to_owned();
    if let Some(eng) = DatabaseEngineKind::from_label(tech_name) {
        let norm = ce_ontology::schema::normalize_default_schema_alias(&s, eng);
        if norm != s {
            s = norm.to_owned();
        }
    }
    let mut clean = sanitize_schema_key(&s);
    if clean.is_empty() {
        let def = default_schema_for_engine(tech_name, tech_type);
        clean = def.to_owned();
        s = def.to_owned();
    }
    (s, clean)
}

fn strip_database_suffix(s: &str) -> String {
    for suf in ["-database", "_database", "-db", "_db"] {
        if s.len() > suf.len() && s[s.len() - suf.len()..].eq_ignore_ascii_case(suf) {
            return s[..s.len() - suf.len()].to_owned();
        }
    }
    let low = s.to_ascii_lowercase();
    let is_engine_with_db_suffix = DatabaseEngineKind::from_label(&low).is_some()
        || matches!(
            low.as_str(),
            "oracledb" | "influxdb" | "cockroachdb" | "timescaledb" | "fdb"
        );
    if !is_engine_with_db_suffix {
        if s.len() > 8 && low.ends_with("database") {
            return s[..s.len() - 8].to_owned();
        }
        if s.len() > 2 && low.ends_with("db") {
            return s[..s.len() - 2].to_owned();
        }
    }
    s.to_owned()
}

fn is_generic_db_or_orm(low: &str) -> bool {
    let stripped = low
        .strip_prefix("microsoft.")
        .unwrap_or(low)
        .strip_suffix(" orm")
        .unwrap_or(low);
    ce_semantics::typed_bridge::is_generic_orm_database_name(stripped)
        || matches!(
            low,
            "database" | "db" | "defaultconnection" | "entity framework core" | "ef core"
        )
}

fn non_catalog_engine_meta(low: &str) -> Option<(&'static str, &'static str, &'static str)> {
    match low {
        "h2" => Some(("H2", "relational", "h2")),
        "oracle" | "oracledb" => Some(("Oracle", "relational", "oracle")),
        "cassandra" => Some(("Cassandra", "nosql", "cassandra")),
        "neo4j" => Some(("Neo4j", "graph", "neo4j")),
        _ => None,
    }
}

fn canonicalize_tech_only(raw_name: &str, raw_db_type: &str) -> (String, String, String) {
    let trimmed = raw_name.trim();
    let low = trimmed.to_ascii_lowercase();
    let db_type = if raw_db_type.trim().is_empty() {
        "relational"
    } else {
        raw_db_type.trim()
    };
    if low.starts_with("redis_") {
        return ("Redis".into(), "cache".into(), "redis".into());
    }
    if is_generic_db_or_orm(&low) {
        return ("Database".into(), "relational".into(), "database".into());
    }
    if let Some(eng) = DatabaseEngineKind::from_label(&low) {
        let name = eng.as_str().to_owned();
        let key: String = name
            .chars()
            .filter(char::is_ascii_alphanumeric)
            .map(|c| c.to_ascii_lowercase())
            .collect();
        return (name, eng.category().as_str().to_owned(), key);
    }
    if let Some((name, dt, key)) = non_catalog_engine_meta(&low) {
        return (name.into(), dt.into(), key.into());
    }
    let mut ck = sanitize_schema_key(&low);
    if ck.is_empty() {
        ck = "db".into();
    }
    (trimmed.to_owned(), db_type.to_ascii_lowercase(), ck)
}

fn default_schema_for_engine(engine: &str, db_type: &str) -> &'static str {
    let low = engine.to_ascii_lowercase();
    if low.starts_with("redis_") {
        return "cache";
    }
    if let Some(eng) = DatabaseEngineKind::from_label(&low) {
        return ce_ontology::schema::default_schema_for_engine(eng);
    }
    if let Some(cat) = DatabaseCategoryKind::from_label(db_type) {
        return ce_ontology::schema::default_schema_for_category(cat);
    }
    "public"
}

fn is_relational_engine(engine: &str) -> bool {
    DatabaseEngineKind::from_label(engine)
        .is_some_and(ce_ontology::schema::is_relational_engine)
        || engine.eq_ignore_ascii_case("h2")
        || engine.eq_ignore_ascii_case("oracle")
}

fn is_known_db_engine_word(low: &str) -> bool {
    low.starts_with("redis_")
        || DatabaseEngineKind::from_label(low).is_some()
        || is_generic_db_or_orm(low)
        || non_catalog_engine_meta(low).is_some()
}

fn is_valid_schema_id(s: &str) -> bool {
    let trimmed = s.trim();
    if trimmed.is_empty() || trimmed.len() > 64 {
        return false;
    }
    let mut chars = trimmed.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    if !(first.is_ascii_alphabetic() || first == '_') {
        return false;
    }
    if !chars.all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-') {
        return false;
    }
    let low = trimmed.to_ascii_lowercase();
    let is_camel_schema_ident =
        !trimmed.contains('_') && !trimmed.contains('-') && trimmed.ends_with("Schema");
    if is_camel_schema_ident
        || matches!(
            low.as_str(),
            "schema" | "schemaname" | "defaultschemaname" | "schema_name"
        )
    {
        return false;
    }
    if ce_semantics::sql::starts_with_sql_lead(&low)
        || !ce_semantics::typed_bridge::is_non_primitive_type(&low)
        || NodeKind::from_label(&low).is_some()
        || ce_semantics::typed_bridge::is_placeholder_project_name(&low)
        || ce_semantics::sql::is_db_config_noise_suffix(&low)
        || is_schema_noise_word(&low)
    {
        return false;
    }
    true
}

fn is_schema_noise_word(low: &str) -> bool {
    matches!(
        low,
        "connection" | "connectionstring" | "connection_string" | "connection-string" | "dsn"
    ) || matches!(
        ce_semantics::typed_bridge::classify_field_sensitivity(low),
        ce_ontology::DataSensitivity::Secret
    )
}

fn is_likely_database_name(raw_name: &str) -> bool {
    let trimmed = raw_name.trim();
    if trimmed.is_empty() {
        return false;
    }
    if trimmed.contains('.') {
        let parts: Vec<&str> = trimmed.split('.').map(str::trim).collect();
        if parts.len() >= 2 && !parts[0].is_empty() {
            let engine_prefixed = is_known_db_engine_word(&parts[0].to_ascii_lowercase());
            return parts[1..].iter().all(|seg| {
                !seg.is_empty()
                    && (is_valid_schema_id(seg)
                        || (engine_prefixed && seg.eq_ignore_ascii_case("default")))
            });
        }
        return false;
    }
    let low = trimmed.to_ascii_lowercase();
    if is_known_db_engine_word(&low) {
        return true;
    }
    is_valid_schema_id(trimmed)
}

fn sanitize_schema_key(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.to_ascii_lowercase().chars() {
        if c.is_ascii_alphanumeric() || c == '_' || c == '-' {
            out.push(c);
        } else {
            out.push('_');
        }
    }
    out.trim_matches('_').to_owned()
}

pub fn load_explicit_domain_overrides(workspace_root: &Path) -> HashMap<String, String> {
    let mut out = HashMap::new();
    let cfg = load_domains_config(workspace_root);
    if let Some(domains) = cfg.get("domains").and_then(Value::as_array) {
        for d in domains {
            if let Some(dname) = d.get("name").and_then(Value::as_str)
                && !dname.trim().is_empty()
            {
                for key in ["projects", "services"] {
                    if let Some(items) = d.get(key).and_then(Value::as_array) {
                        for p in items.iter().filter_map(Value::as_str) {
                            if !p.trim().is_empty() {
                                out.insert(p.trim().to_ascii_lowercase(), dname.trim().to_owned());
                            }
                        }
                    }
                }
            }
        }
    }
    if let Some(ovrs) = cfg.get("overrides").and_then(Value::as_object) {
        for (k, v) in ovrs {
            if let Some(dom) = v.as_str().filter(|s| !s.trim().is_empty()) {
                out.insert(k.trim().to_ascii_lowercase(), dom.trim().to_owned());
            }
        }
    }
    out
}

pub fn try_get_explicit_domain(
    project_name: &str,
    file_path: Option<&str>,
    explicit_domains: &HashMap<String, String>,
) -> Option<String> {
    if explicit_domains.is_empty() {
        return None;
    }
    let p = project_name.trim();
    if !p.is_empty() {
        if let Some(d) = explicit_domains.get(&p.to_ascii_lowercase()) {
            return Some(d.clone());
        }
        let clean = normalize_service_name(p);
        if let Some(d) = explicit_domains.get(&clean) {
            return Some(d.clone());
        }
    }
    if let Some(fp) = file_path {
        let first_seg = fp
            .replace('\\', "/")
            .trim_start_matches('/')
            .split('/')
            .find(|s| !s.is_empty())
            .unwrap_or("")
            .to_ascii_lowercase();
        if !first_seg.is_empty()
            && first_seg != "."
            && first_seg != ".."
            && let Some(d) = explicit_domains.get(&first_seg)
        {
            return Some(d.clone());
        }
    }
    None
}

pub fn extract_domain_key(
    node: &TopoNode,
    explicit_domains: &HashMap<String, String>,
) -> (String, String, bool) {
    let name = node.name.as_str();
    let lower_name = name.to_ascii_lowercase();
    let is_aspire = is_aspire_orchestrator(node);
    let role = node.props.get("role").map(String::as_str).unwrap_or("");
    let nk = NodeKind::from_label(&node.kind);
    let rk = NodeKind::from_label(role);
    let is_app_node = nk == Some(NodeKind::App) || rk == Some(NodeKind::App);

    let configured = try_get_explicit_domain(name, node.file_path.as_deref(), explicit_domains);
    if is_app_node && !name.trim().is_empty() && configured.is_none() {
        return (format!("domain:{lower_name}"), name.to_owned(), true);
    }

    if let Some(cfg_dom) = configured {
        let clean = to_pascal_case(&cfg_dom);
        let is_ing = !is_aspire
            && (is_app_node
                || nk == Some(NodeKind::Ingress)
                || node
                    .props
                    .get("layer")
                    .is_some_and(|l| l.eq_ignore_ascii_case(LAYER_INGRESS.id))
                || node
                    .props
                    .get("layerId")
                    .is_some_and(|l| l.eq_ignore_ascii_case(LAYER_INGRESS.id)));
        return (
            format!("domain:{}", clean.to_ascii_lowercase()),
            format_domain_display_name(&clean),
            is_ing,
        );
    }

    let is_ingress = !is_aspire
        && (is_app_node
            || nk == Some(NodeKind::Ingress)
            || node
                .props
                .get("layer")
                .is_some_and(|l| l.eq_ignore_ascii_case(LAYER_INGRESS.id))
            || node
                .props
                .get("layerId")
                .is_some_and(|l| l.eq_ignore_ascii_case(LAYER_INGRESS.id)));

    let clean_svc = normalize_service_name(name);
    let svc_pascal = to_pascal_case(&clean_svc);
    if svc_pascal.len() > 2 {
        return (
            format!("domain:{}", clean_svc.to_ascii_lowercase()),
            format_domain_display_name(&svc_pascal),
            is_ingress,
        );
    }

    ("domain:coredomain".into(), "Core Domain".into(), is_ingress)
}

pub fn normalize_service_name(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let mut clean = trimmed.to_ascii_lowercase();
    loop {
        let mut changed = false;
        for p in SERVICE_PREFIXES {
            if clean.starts_with(p) {
                clean = clean[p.len()..].to_owned();
                changed = true;
                break;
            }
        }
        if !changed {
            break;
        }
    }
    let stripped = clean.trim_matches(['-', '_']);
    if stripped.is_empty() {
        trimmed.to_ascii_lowercase()
    } else {
        stripped.to_owned()
    }
}

fn is_technical_layer_suffix(s: &str) -> bool {
    let low = s.to_ascii_lowercase();
    let sing = low.trim_end_matches('s');
    NodeKind::from_label(sing).is_some()
        || ce_semantics::typed_bridge::is_generic_service_stem(&low)
        || ce_semantics::typed_bridge::is_generic_project_folder(&low)
        || matches!(
            low.as_str(),
            "logic" | "infrastructure" | "repository" | "repositories" | "models"
        )
        || low == "dto"
}

pub fn clean_project_name_to_domain(project_name: &str) -> String {
    let p_name = project_name.trim();
    if p_name.is_empty() {
        return String::new();
    }
    let mut parts: Vec<&str> = p_name.split('.').filter(|s| !s.is_empty()).collect();
    while parts.len() > 1 && parts.last().is_some_and(|last| is_technical_layer_suffix(last)) {
        parts.pop();
    }
    let services_idx = parts
        .iter()
        .rposition(|p| matches!(p.to_ascii_lowercase().as_str(), "services" | "service"));
    let segment = if parts.len() >= 2
        && parts
            .last()
            .is_some_and(|l| matches!(l.to_ascii_lowercase().as_str(), "bff" | "bffs"))
    {
        format!("{}-{}", parts[parts.len() - 2], parts[parts.len() - 1])
    } else if let Some(si) = services_idx
        && si + 1 < parts.len()
    {
        parts[si + 1].to_owned()
    } else {
        parts.last().copied().unwrap_or(p_name).to_owned()
    };

    let mut cleaned = normalize_service_name(&segment);
    if !cleaned.ends_with("-bff") && !cleaned.ends_with("bff") {
        for suf in ["service", "api", "srv", "app", "worker"] {
            if let Some(idx) = cleaned.rfind(suf)
                && idx + suf.len() == cleaned.len()
                && idx > 0
                && matches!(cleaned.as_bytes()[idx - 1], b'-' | b'_')
            {
                let mut cut = idx;
                while cut > 0 && matches!(cleaned.as_bytes()[cut - 1], b'-' | b'_') {
                    cut -= 1;
                }
                if cut > 0 {
                    cleaned.truncate(cut);
                }
                break;
            }
        }
    }
    let mut collapsed = String::with_capacity(cleaned.len());
    let mut prev_sep = false;
    for ch in cleaned.chars() {
        if ch == '-' || ch == '_' {
            if !prev_sep {
                collapsed.push('-');
            }
            prev_sep = true;
        } else {
            collapsed.push(ch);
            prev_sep = false;
        }
    }
    collapsed.trim_matches(['_', '-']).to_owned()
}

pub fn to_pascal_case(text: &str) -> String {
    if text.trim().is_empty() {
        return "Default".into();
    }
    let mut out = String::with_capacity(text.len());
    for part in text.split(['_', '-', '.', ' ']).filter(|p| !p.is_empty()) {
        let mut chars = part.chars();
        if let Some(first) = chars.next() {
            for uc in first.to_uppercase() {
                out.push(uc);
            }
            out.push_str(chars.as_str());
        }
    }
    if out.is_empty() {
        text.to_owned()
    } else {
        out
    }
}

pub fn format_domain_display_name(canonical: &str) -> String {
    if canonical.trim().is_empty() {
        return "Core Domain".into();
    }
    let mut spaced = String::with_capacity(canonical.len() + 8);
    let chars: Vec<char> = canonical.chars().collect();
    for (i, &ch) in chars.iter().enumerate() {
        if i > 0 && chars[i - 1].is_ascii_lowercase() && ch.is_ascii_uppercase() {
            spaced.push(' ');
        }
        spaced.push(ch);
    }
    spaced.replace(" And ", " & ")
}

fn is_workspace_aggregator_props(props: &BTreeMap<String, String>) -> bool {
    props
        .get("is_aggregator")
        .is_some_and(|v| v.eq_ignore_ascii_case("true") || v == "1")
        || props
            .get("project_type")
            .is_some_and(|v| v.eq_ignore_ascii_case("workspace"))
}

fn is_aspire_orchestrator(node: &TopoNode) -> bool {
    node.props
        .get("framework")
        .is_some_and(|s| s.eq_ignore_ascii_case("aspire"))
        || node
            .props
            .get("project_type")
            .is_some_and(|s| s.eq_ignore_ascii_case("aspire"))
        || node
            .props
            .get("role")
            .is_some_and(|s| s.eq_ignore_ascii_case("buildorchestrator"))
}

fn is_test_or_docs_project_or_domain(
    node: &TopoNode,
    _domain_key: &str,
    _domain_disp: &str,
) -> bool {
    if matches!(
        NodeKind::from_label(&node.kind),
        Some(NodeKind::TestSuite | NodeKind::Test | NodeKind::Document)
    ) {
        return true;
    }
    if node
        .props
        .get("is_test")
        .is_some_and(|v| v.eq_ignore_ascii_case("true") || v == "1")
    {
        return true;
    }
    if node.props.get("artifact_role").is_some_and(|r| {
        matches!(
            serde_json::from_value::<ce_ontology::ArtifactRole>(Value::String(
                r.to_ascii_lowercase()
            )),
            Ok(ce_ontology::ArtifactRole::Test | ce_ontology::ArtifactRole::Documentation)
        )
    }) {
        return true;
    }
    node.props.get("role").is_some_and(|r| {
        matches!(
            NodeKind::from_label(r),
            Some(NodeKind::Test | NodeKind::TestSuite | NodeKind::Document)
        ) || matches!(r.to_ascii_lowercase().as_str(), "scriptproject" | "docs")
    })
}

fn parse_secondary_roles(raw: Option<&str>) -> Vec<String> {
    let Some(s) = raw.map(str::trim).filter(|s| !s.is_empty()) else {
        return Vec::new();
    };
    let mut out: Vec<String> = Vec::new();
    if s.starts_with('[')
        && let Ok(Value::Array(arr)) = serde_json::from_str::<Value>(s)
    {
        for item in arr.iter().filter_map(Value::as_str) {
            let clean = item.trim();
            if !clean.is_empty() && !out.iter().any(|x| x.eq_ignore_ascii_case(clean)) {
                out.push(clean.to_owned());
            }
        }
        return out;
    }
    for part in s.split(',') {
        let clean = part.trim();
        if !clean.is_empty() && !out.iter().any(|x| x.eq_ignore_ascii_case(clean)) {
            out.push(clean.to_owned());
        }
    }
    out
}

fn extract_domain_from_ext_id(ext_id: &str) -> String {
    let low = ext_id.to_ascii_lowercase();
    if low.contains(":es:graphql:") || low.contains(":externalservice:graphql:") {
        return "graphql".into();
    }
    if let Some((_, tail)) = ext_id.rsplit_once(':')
        && !tail.is_empty()
    {
        return tail
            .split_once('#')
            .map_or_else(|| tail.to_owned(), |(h, _)| h.to_owned());
    }
    ext_id.to_owned()
}

fn normalize_alphanumeric(s: &str) -> String {
    s.chars()
        .filter(char::is_ascii_alphanumeric)
        .map(|c| c.to_ascii_lowercase())
        .collect()
}

fn non_empty_opt(s: Option<&str>) -> Option<String> {
    s.filter(|v| !v.is_empty()).map(str::to_owned)
}

fn parse_opt_i64(s: Option<&String>) -> Option<i64> {
    s.and_then(|v| v.parse::<i64>().ok())
}

fn normalize_rel_path(raw: &str) -> String {
    raw.replace('\\', "/").trim_matches('/').to_owned()
}

fn is_external_or_package_urn(id: &str) -> bool {
    Urn::is_external_or_package_id(id)
}

fn extract_comparable_path(source_id: &str) -> Option<(String, bool)> {
    let mut file_path = source_id;
    let mut is_known = false;

    if let Some(urn) = Urn::try_parse(source_id) {
        if let Some(decl_path) = urn.declaring_file_path() {
            return Some((decl_path.trim_start_matches('/').to_owned(), true));
        }
        if let Some(upath) = urn.path
            && !upath.is_empty()
        {
            let dom_low = urn.domain.to_ascii_lowercase();
            is_known = urn.is_project()
                || matches!(
                    NodeKind::from_label(&dom_low),
                    Some(NodeKind::Folder | NodeKind::Endpoint | NodeKind::EntryPoint)
                )
                || matches!(dom_low.as_str(), "dir" | "ep" | "entry");
            if !is_known {
                return None;
            }
            file_path = upath;
        }
    }

    Some((
        file_path
            .replace('\\', "/")
            .trim_start_matches('/')
            .to_owned(),
        is_known,
    ))
}

fn set_tiers_layer_props(
    props: &mut BTreeMap<String, String>,
    spec: &LayerSpec,
    include_order_and_icon: bool,
) {
    props.insert("layer".into(), spec.id.into());
    props.insert("layerId".into(), spec.id.into());
    props.insert("layerName".into(), spec.name.into());
    if include_order_and_icon {
        props.insert("layerOrder".into(), spec.order.into());
    }
    props.insert("layerColor".into(), spec.color.into());
    if include_order_and_icon {
        props.insert("layerIcon".into(), spec.icon.into());
    }
}

fn is_csharp_shared_lib_kw(seg: &str) -> bool {
    let sing = seg.trim_end_matches('s');
    matches!(
        NodeKind::from_label(sing),
        Some(
            NodeKind::Library
                | NodeKind::SharedLibrary
                | NodeKind::ContractDeclaration
                | NodeKind::Domain
                | NodeKind::Package
        )
    ) || matches!(sing, "lib" | "shared" | "common" | "model" | "dto")
}

fn is_csharp_abstraction_kw(seg: &str) -> bool {
    let sing = seg.trim_end_matches('s');
    matches!(sing, "abstraction" | "sdk" | "foundation" | "interface")
}

fn is_csharp_internal_module_lib(node: &TopoNode) -> bool {
    let pt = node
        .props
        .get("project_type")
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();
    let lang = node
        .props
        .get("language")
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();
    let eco = node
        .props
        .get("ecosystem")
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();
    let is_dotnet = is_dotnet_lang_or_pt(&pt)
        || lang.contains("sharp")
        || lang == "c#"
        || lang == "vbnet"
        || eco == "dotnet";
    if !is_dotnet {
        return false;
    }
    if node
        .props
        .get("role")
        .and_then(|r| NodeKind::from_label(r))
        == Some(NodeKind::SharedLibrary)
        || node
            .props
            .get("is_packable")
            .is_some_and(|v| v.eq_ignore_ascii_case("true"))
    {
        return false;
    }
    let name_low = node.name.to_ascii_lowercase();
    let fp_low = node
        .file_path
        .as_deref()
        .unwrap_or("")
        .replace('\\', "/")
        .to_ascii_lowercase();
    let has_lib_marker = name_low
        .split(['.', '-', '_'])
        .chain(fp_low.split('/'))
        .any(|seg| is_csharp_shared_lib_kw(seg) || is_csharp_abstraction_kw(seg));
    !has_lib_marker
}

fn classify_project_tiers_layer(node: &TopoNode, calls_external_only: bool) -> &'static LayerSpec {
    let role = node.props.get("role").map(String::as_str).unwrap_or("");
    let ek = node
        .props
        .get("entity_kind")
        .map(String::as_str)
        .unwrap_or("");
    let nk = NodeKind::from_label(&node.kind);
    let rk = NodeKind::from_label(role);
    let ekk = NodeKind::from_label(ek);
    if matches!(nk, Some(NodeKind::TestSuite | NodeKind::Test))
        || matches!(rk, Some(NodeKind::TestSuite | NodeKind::Test))
        || matches!(ekk, Some(NodeKind::TestSuite | NodeKind::Test))
    {
        return &LAYER_COMPONENTS;
    }

    let is_lib_proj = is_library_project(node);
    let is_arch_sub = is_architectural_subsystem(node);
    if is_lib_proj && !is_arch_sub {
        if is_csharp_internal_module_lib(node) {
            return &LAYER_COMPONENTS;
        }
        return &LAYER_FOUNDATION;
    }

    if nk == Some(NodeKind::Worker) || rk == Some(NodeKind::Worker) || ekk == Some(NodeKind::Worker)
    {
        return &LAYER_COMPONENTS;
    }

    let is_cli = nk == Some(NodeKind::CliTool)
        || rk == Some(NodeKind::CliTool)
        || ekk == Some(NodeKind::CliTool)
        || role == "ScriptProject"
        || ek == "ScriptProject";
    let is_app = matches!(nk, Some(NodeKind::App | NodeKind::Ingress))
        || rk == Some(NodeKind::App)
        || ekk == Some(NodeKind::App);

    if is_app || is_cli {
        return &LAYER_INGRESS;
    }

    if calls_external_only {
        return &LAYER_EGRESS;
    }

    &LAYER_COMPONENTS
}

fn refine_tiers_layers(graph: &mut TopoGraph) {
    let mut node_kinds: HashMap<String, String> = HashMap::new();
    for n in &graph.nodes {
        node_kinds.insert(n.id.to_ascii_lowercase(), n.kind.clone());
    }
    let mut calls_ext: HashSet<String> = HashSet::new();
    let mut uses_db: HashSet<String> = HashSet::new();
    let mut calls_internal_service: HashSet<String> = HashSet::new();
    let mut called_by_workload: HashSet<String> = HashSet::new();
    for e in &graph.edges {
        let s_low = e.source.to_ascii_lowercase();
        let t_low = e.target.to_ascii_lowercase();
        let src_nk = node_kinds.get(&s_low).and_then(|k| NodeKind::from_label(k));
        let tgt_nk = node_kinds.get(&t_low).and_then(|k| NodeKind::from_label(k));
        let rk = RelationshipKind::from_label(&e.kind);
        if matches!(
            tgt_nk,
            Some(NodeKind::ExternalService | NodeKind::CloudService | NodeKind::Cloud)
        ) || rk == Some(RelationshipKind::UsesCloud)
        {
            calls_ext.insert(s_low.clone());
        }
        if tgt_nk == Some(NodeKind::Database)
            || rk == Some(RelationshipKind::UsesDb)
            || e.category == "database"
        {
            uses_db.insert(s_low.clone());
        }
        if s_low != t_low
            && matches!(
                src_nk,
                Some(
                    NodeKind::Service
                        | NodeKind::App
                        | NodeKind::Ingress
                        | NodeKind::Worker
                        | NodeKind::CliTool
                )
            )
            && tgt_nk == Some(NodeKind::Service)
        {
            calls_internal_service.insert(s_low);
            called_by_workload.insert(t_low);
        }
    }

    for n in &mut graph.nodes {
        if !is_project_node_kind(&n.kind) {
            continue;
        }
        if n.props
            .remove("layer_explicit")
            .is_some_and(|v| v == "true")
        {
            continue;
        }
        let low = n.id.to_ascii_lowercase();
        let calls_external_only = calls_ext.contains(&low) && !uses_db.contains(&low);
        let mut spec = classify_project_tiers_layer(n, calls_external_only);
        // Pure graph-topological ingress promotion: an edge Service (0 inbound workload edges)
        // that fronts downstream internal Services without owning a direct database acts as an
        // entry gateway / BFF in the tiers layout.
        if spec.id == LAYER_COMPONENTS.id
            && n.kind == "Service"
            && !calls_external_only
            && !uses_db.contains(&low)
            && !called_by_workload.contains(&low)
            && calls_internal_service.contains(&low)
        {
            spec = &LAYER_INGRESS;
        }
        set_tiers_layer_props(&mut n.props, spec, true);
    }
}

fn consolidate_databases(graph: &mut TopoGraph) {
    // 1. Merge singular `<Engine>.<stem>` into plural `<Engine>.<stem>s` (or `es`) when both exist.
    let mut concrete_by_eng_schema: HashMap<(String, String), String> = HashMap::new();
    for n in &graph.nodes {
        if n.kind == "Database"
            && let Some((eng, sch)) = n.name.split_once('.')
        {
            concrete_by_eng_schema
                .entry((eng.to_ascii_lowercase(), sch.to_ascii_lowercase()))
                .or_insert_with(|| n.id.clone());
        }
    }

    let mut singular_redirect: HashMap<String, String> = HashMap::new();
    for n in &graph.nodes {
        if n.kind == "Database"
            && let Some((eng, sch)) = n.name.split_once('.')
        {
            let eng_low = eng.to_ascii_lowercase();
            let sch_low = sch.to_ascii_lowercase();
            if sch_low.len() >= 3
                && !sch_low.ends_with('s')
                && let Some(plural_id) = concrete_by_eng_schema
                    .get(&(eng_low.clone(), format!("{sch_low}s")))
                    .or_else(|| concrete_by_eng_schema.get(&(eng_low, format!("{sch_low}es"))))
                && !plural_id.eq_ignore_ascii_case(&n.id)
            {
                singular_redirect.insert(n.id.to_ascii_lowercase(), plural_id.clone());
            }
        }
    }

    if !singular_redirect.is_empty() {
        for e in &mut graph.edges {
            if let Some(new_tgt) = singular_redirect.get(&e.target.to_ascii_lowercase()) {
                e.target = new_tgt.clone();
                e.id = format!("{}->{}:{}", e.source, e.target, e.kind);
            }
            if let Some(new_src) = singular_redirect.get(&e.source.to_ascii_lowercase()) {
                e.source = new_src.clone();
                e.id = format!("{}->{}:{}", e.source, e.target, e.kind);
            }
        }
        graph
            .nodes
            .retain(|n| !singular_redirect.contains_key(&n.id.to_ascii_lowercase()));
    }

    // 2. Merge generic tech-only Database nodes (e.g. `MongoDB`, `PostgreSQL`) into concrete `<Engine>.<schema>` nodes.
    let mut concrete_by_engine: HashMap<String, Vec<String>> = HashMap::new();
    let mut concrete_ids_by_engine: HashMap<String, HashSet<String>> = HashMap::new();
    for n in &graph.nodes {
        if n.kind == "Database"
            && let Some((eng, _)) = n.name.split_once('.')
        {
            let eng_low = eng.to_ascii_lowercase();
            concrete_by_engine
                .entry(eng_low.clone())
                .or_default()
                .push(n.id.clone());
            concrete_ids_by_engine
                .entry(eng_low)
                .or_default()
                .insert(n.id.to_ascii_lowercase());
        }
    }

    let mut generic_to_engine: HashMap<String, String> = HashMap::new();
    for n in &graph.nodes {
        if n.kind == "Database" && !n.name.contains('.') {
            let eng_low = n.name.to_ascii_lowercase();
            if concrete_by_engine.contains_key(&eng_low) {
                generic_to_engine.insert(n.id.to_ascii_lowercase(), eng_low);
            }
        }
    }

    if !generic_to_engine.is_empty() {
        let mut src_has_concrete: HashMap<String, HashSet<String>> = HashMap::new();
        for e in &graph.edges {
            let t_low = e.target.to_ascii_lowercase();
            for (eng_low, cid_set) in &concrete_ids_by_engine {
                if cid_set.contains(&t_low) {
                    src_has_concrete
                        .entry(e.source.to_ascii_lowercase())
                        .or_default()
                        .insert(eng_low.clone());
                }
            }
        }

        let mut new_edges: Vec<TopoEdge> = Vec::with_capacity(graph.edges.len());
        let mut still_referenced_generics: HashSet<String> = HashSet::new();
        for mut e in std::mem::take(&mut graph.edges) {
            let s_low = e.source.to_ascii_lowercase();
            let t_low = e.target.to_ascii_lowercase();
            if let Some(eng_low) = generic_to_engine.get(&t_low) {
                if src_has_concrete
                    .get(&s_low)
                    .is_some_and(|set| set.contains(eng_low))
                {
                    continue;
                }
                if let Some(concretes) = concrete_by_engine.get(eng_low)
                    && concretes.len() == 1
                {
                    e.target = concretes[0].clone();
                    e.id = format!("{}->{}:{}", e.source, e.target, e.kind);
                } else {
                    still_referenced_generics.insert(t_low);
                }
            }
            let s_low_after = e.source.to_ascii_lowercase();
            if let Some(eng_low) = generic_to_engine.get(&s_low_after) {
                if let Some(concretes) = concrete_by_engine.get(eng_low)
                    && concretes.len() == 1
                {
                    e.source = concretes[0].clone();
                    e.id = format!("{}->{}:{}", e.source, e.target, e.kind);
                } else {
                    still_referenced_generics.insert(s_low_after);
                }
            }
            new_edges.push(e);
        }
        graph.edges = new_edges;
        graph.nodes.retain(|n| {
            let low = n.id.to_ascii_lowercase();
            !generic_to_engine.contains_key(&low) || still_referenced_generics.contains(&low)
        });
    }

    // Deduplicate edges after redirects.
    let mut seen_edges: HashSet<(String, String, String)> = HashSet::new();
    graph.edges.retain(|e| {
        seen_edges.insert((
            e.source.to_ascii_lowercase(),
            e.target.to_ascii_lowercase(),
            e.kind.clone(),
        ))
    });
}
