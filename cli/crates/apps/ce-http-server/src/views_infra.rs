//! Infrastructure, Delivery & Lineage `GraphDataDto` views:
//! - `cicd` (CI/CD Pipeline Map: Workflow → Pipeline/Job DAG → Target Containers/Projects/Cloud)
//! - `infrastructure` / `deployment` (Cloud Deployment Map: Zones → Edge/Workloads/Data/Storage)
//! - (upcoming) `data_lineage`

use crate::evidence::parse_props_obj;
use crate::routes::ServerContext;
use ce_ontology::{
    BrokerKind, DatabaseCategoryKind, DatabaseEngineKind, NodeKind, RelationshipKind,
};
use serde_json::{Map, Value, json};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque};

fn node_kinds_in_sql(kinds: &[NodeKind]) -> String {
    kinds
        .iter()
        .map(|k| k.id().to_string())
        .collect::<Vec<_>>()
        .join(", ")
}

fn rel_kinds_in_sql(kinds: &[RelationshipKind]) -> String {
    kinds
        .iter()
        .map(|k| k.id().to_string())
        .collect::<Vec<_>>()
        .join(", ")
}

fn workflow_display_name(file_path: &str) -> String {
    let norm = file_path.replace('\\', "/");
    norm.rsplit('/')
        .next()
        .filter(|s| !s.is_empty())
        .unwrap_or(&norm)
        .to_owned()
}

fn workflow_node_id(file_path: &str) -> String {
    format!("wf:{}", file_path.replace('\\', "/"))
}

struct CiNode {
    id: String,
    nid: i64,
    kind: NodeKind,
    name: String,
    file_path: String,
    props: Map<String, Value>,
}

/// `GET /api/view?view=cicd[&scope=<workflow>]`
///
/// Builds a left-to-right execution DAG of CI/CD workflows, jobs (`Pipeline` / `Job`),
/// and any downstream targets (`Container`, `Project`, `Service`, `CloudResource`, etc.).
///
/// In the graph store, `job_B -[:DEPENDS_ON]-> job_A` represents `needs: [job_A]`.
/// This view projects the execution flow direction (`job_A -> job_B`) so Swimlanes
/// and Mermaid render clean chronological pipelines.
pub fn build_cicd_pipeline_map_dto(
    ctx: &ServerContext,
    scope: Option<&str>,
) -> Result<Value, String> {
    let store = ctx.open_store()?;
    let empty = BTreeMap::new();

    let ci_kinds_sql = node_kinds_in_sql(&[NodeKind::Pipeline, NodeKind::Job]);
    let n_fp = ce_ontology::node_file_path_sql("n");
    let ci_rows = store
        .execute_sql(
            &format!(
                "SELECT n.nid, n.id, n.kind, coalesce(n.name, ''), coalesce({n_fp}, n.path, '') AS eff_fp, json(n.properties) \
                 FROM nodes n WHERE n.kind IN ({ci_kinds_sql}) \
                 ORDER BY eff_fp, n.name;"
            ),
            &empty,
        )
        .map(|r| r.rows)
        .unwrap_or_default();

    let mut all_ci: Vec<CiNode> = Vec::with_capacity(ci_rows.len());
    let mut workflows_set: BTreeSet<String> = BTreeSet::new();
    let mut workflow_files_by_name: HashMap<String, Vec<String>> = HashMap::new();

    for row in ci_rows {
        let nid = row.first().and_then(Value::as_i64).unwrap_or(0);
        let id = row.get(1).and_then(Value::as_str).unwrap_or("").to_owned();
        let kind_id = row.get(2).and_then(Value::as_i64).unwrap_or(0) as i32;
        let kind = NodeKind::from_id(kind_id).unwrap_or(NodeKind::Pipeline);
        let name = row.get(3).and_then(Value::as_str).unwrap_or("").to_owned();
        let file_path = row
            .get(4)
            .and_then(Value::as_str)
            .unwrap_or("")
            .replace('\\', "/");
        let props = parse_props_obj(row.get(5));
        if id.is_empty() || name.is_empty() {
            continue;
        }
        // Skip intermediate multi-stage Dockerfile build stages (`stage == "docker_stage"`);
        // Deployment Map shows deployed runtime services (`compose_service`, K8s, Cloud).
        if kind == NodeKind::Container && prop_str(&props, "stage") == "docker_stage" {
            continue;
        }
        let wf_label = if file_path.is_empty() {
            "CI/CD".to_owned()
        } else {
            workflow_display_name(&file_path)
        };
        workflows_set.insert(wf_label.clone());
        workflow_files_by_name
            .entry(wf_label)
            .or_default()
            .push(file_path.clone());
        all_ci.push(CiNode {
            id,
            nid,
            kind,
            name,
            file_path,
            props,
        });
    }

    let scope_clean = scope
        .map(str::trim)
        .filter(|s| !s.is_empty() && !s.eq_ignore_ascii_case("all"));

    let ci_nodes: Vec<CiNode> = if let Some(sc) = scope_clean {
        let sc_low = sc.to_ascii_lowercase();
        all_ci
            .into_iter()
            .filter(|n| {
                workflow_display_name(&n.file_path).to_ascii_lowercase() == sc_low
                    || n.file_path.to_ascii_lowercase() == sc_low
            })
            .collect()
    } else {
        all_ci
    };

    let workflow_options: Vec<String> = workflows_set.into_iter().collect();

    if ci_nodes.is_empty() {
        return Ok(json!({
            "nodes": [],
            "edges": [],
            "metadata": {
                "view": "cicd",
                "title": "CI/CD Pipeline Map",
                "workflows": workflow_options,
                "selectedWorkflow": scope_clean.unwrap_or(""),
                "stats": {
                    "workflows": 0,
                    "jobs": 0,
                    "edges": 0,
                    "targets": 0
                }
            }
        }));
    }

    let nid_to_idx: HashMap<i64, usize> = ci_nodes
        .iter()
        .enumerate()
        .map(|(i, n)| (n.nid, i))
        .collect();
    let ci_nids_sql = ci_nodes
        .iter()
        .map(|n| n.nid.to_string())
        .collect::<Vec<_>>()
        .join(", ");

    let rel_sql = rel_kinds_in_sql(&[
        RelationshipKind::DependsOn,
        RelationshipKind::Triggers,
        RelationshipKind::Deploys,
        RelationshipKind::Tests,
        RelationshipKind::UsesCloud,
        RelationshipKind::Configures,
        RelationshipKind::HostedIn,
        RelationshipKind::Calls,
    ]);

    let edge_rows = store
        .execute_sql(
            &format!(
                "SELECT e.from_id, e.to_id, e.kind, \
                        fn_n.id, fn_n.kind, coalesce(fn_n.name, ''), coalesce(fn_n.file_path, fn_n.path, ''), \
                        tn_n.id, tn_n.kind, coalesce(tn_n.name, ''), coalesce(tn_n.file_path, tn_n.path, '') \
                 FROM edges e \
                 JOIN nodes fn_n ON fn_n.nid = e.from_id \
                 JOIN nodes tn_n ON tn_n.nid = e.to_id \
                 WHERE e.kind IN ({rel_sql}) \
                   AND (e.from_id IN ({ci_nids_sql}) OR e.to_id IN ({ci_nids_sql}));"
            ),
            &empty,
        )
        .map(|r| r.rows)
        .unwrap_or_default();

    // Execution flow adjacency among CI nodes: prereq_idx -> downstream_idx.
    let mut flow_adj: Vec<Vec<usize>> = vec![Vec::new(); ci_nodes.len()];
    let mut in_degree: Vec<usize> = vec![0; ci_nodes.len()];
    let mut seen_flow_edges: HashSet<(String, String, String)> = HashSet::new();
    let mut out_edges: Vec<Value> = Vec::new();
    let mut external_targets: HashMap<String, Value> = HashMap::new();

    for row in edge_rows {
        let from_nid = row.first().and_then(Value::as_i64).unwrap_or(0);
        let to_nid = row.get(1).and_then(Value::as_i64).unwrap_or(0);
        let rel_id = row.get(2).and_then(Value::as_i64).unwrap_or(0) as i32;
        let Some(rel) = RelationshipKind::from_id(rel_id) else {
            continue;
        };

        let from_ci = nid_to_idx.get(&from_nid).copied();
        let to_ci = nid_to_idx.get(&to_nid).copied();

        match (from_ci, to_ci) {
            (Some(fi), Some(ti)) if fi != ti => {
                // `fi DEPENDS_ON ti` means `ti` runs before `fi` => visual flow `ti -> fi`.
                let rel_label = rel.to_string();
                let (src_idx, dst_idx, label, kind_str) = if rel == RelationshipKind::DependsOn {
                    (ti, fi, "needs".to_owned(), "TRIGGERS".to_owned())
                } else {
                    (fi, ti, rel_label.clone(), rel_label.clone())
                };
                let src_id = ci_nodes[src_idx].id.clone();
                let dst_id = ci_nodes[dst_idx].id.clone();
                if seen_flow_edges.insert((src_id.clone(), dst_id.clone(), kind_str.clone())) {
                    flow_adj[src_idx].push(dst_idx);
                    in_degree[dst_idx] += 1;
                    out_edges.push(json!({
                        "id": format!("edge:{src_id}->{dst_id}:{kind_str}"),
                        "source": src_id,
                        "target": dst_id,
                        "kind": kind_str,
                        "label": label,
                        "properties": {
                            "originalRelation": rel_label
                        }
                    }));
                }
            }
            (Some(fi), None) => {
                let to_id = row.get(7).and_then(Value::as_str).unwrap_or("");
                let to_kind_id = row.get(8).and_then(Value::as_i64).unwrap_or(0) as i32;
                let to_kind = NodeKind::from_id(to_kind_id).unwrap_or(NodeKind::Unspecified);
                let to_name = row.get(9).and_then(Value::as_str).unwrap_or("");
                let to_fp = row
                    .get(10)
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .replace('\\', "/");
                if to_id.is_empty() || to_name.is_empty() || !is_ci_target_kind(to_kind) {
                    continue;
                }
                let src_id = ci_nodes[fi].id.clone();
                let kind_str = rel.to_string();
                if seen_flow_edges.insert((src_id.clone(), to_id.to_owned(), kind_str.clone())) {
                    external_targets.entry(to_id.to_owned()).or_insert_with(|| {
                        json!({
                            "id": to_id,
                            "name": to_name,
                            "displayName": to_name,
                            "kind": to_kind.to_string(),
                            "filePath": to_fp,
                            "tier": 0, // updated after topological pass
                            "properties": {
                                "role": "Target"
                            }
                        })
                    });
                    out_edges.push(json!({
                        "id": format!("edge:{src_id}->{to_id}:{kind_str}"),
                        "source": src_id,
                        "target": to_id,
                        "kind": kind_str,
                        "label": kind_str.to_ascii_lowercase(),
                    }));
                }
            }
            _ => {}
        }
    }

    // Longest-path topological tier assignment (Kahn's algorithm, cycle-safe).
    // Tier 0 = Workflow root; Tier 1 = root jobs; Tier 2..8 = downstream jobs.
    let mut job_tier: Vec<usize> = vec![1; ci_nodes.len()];
    let mut rem_in = in_degree.clone();
    let mut queue: VecDeque<usize> = rem_in
        .iter()
        .enumerate()
        .filter_map(|(i, &deg)| (deg == 0).then_some(i))
        .collect();

    while let Some(u) = queue.pop_front() {
        let next_t = (job_tier[u] + 1).min(8);
        for &v in &flow_adj[u] {
            if next_t > job_tier[v] {
                job_tier[v] = next_t;
            }
            rem_in[v] = rem_in[v].saturating_sub(1);
            if rem_in[v] == 0 {
                queue.push_back(v);
            }
        }
    }

    let max_job_tier = job_tier.iter().copied().max().unwrap_or(1);
    let target_tier = (max_job_tier + 1).min(9);

    // Group jobs by workflow file and emit a Tier-0 Workflow root node for each file.
    let mut wf_nodes: BTreeMap<String, Value> = BTreeMap::new();
    let mut out_nodes: Vec<Value> = Vec::with_capacity(ci_nodes.len() + external_targets.len() + 8);

    for (idx, n) in ci_nodes.iter().enumerate() {
        let wf_file = if n.file_path.is_empty() {
            "ci-cd".to_owned()
        } else {
            n.file_path.clone()
        };
        let wf_id = workflow_node_id(&wf_file);
        let wf_name = workflow_display_name(&wf_file);
        let provider = n
            .props
            .get("provider")
            .and_then(Value::as_str)
            .unwrap_or("ci");

        wf_nodes.entry(wf_id.clone()).or_insert_with(|| {
            json!({
                "id": wf_id,
                "name": wf_name,
                "displayName": wf_name,
                "kind": "Ingress",
                "filePath": wf_file,
                "tier": 0,
                "domain": wf_name,
                "properties": {
                    "provider": provider,
                    "role": "Workflow",
                    "entity_kind": "Workflow"
                }
            })
        });

        // Connect Workflow root -> root jobs (jobs with no upstream CI prerequisites).
        if in_degree[idx] == 0
            && seen_flow_edges.insert((wf_id.clone(), n.id.clone(), "TRIGGERS".to_owned()))
        {
            out_edges.push(json!({
                "id": format!("edge:{wf_id}->{}:TRIGGERS", n.id),
                "source": wf_id,
                "target": n.id,
                "kind": "TRIGGERS",
                "label": "triggers",
            }));
        }

        let mut props = n.props.clone();
        props.insert("workflow".to_owned(), Value::String(wf_name.clone()));
        props.insert("stage".to_owned(), json!(job_tier[idx]));

        out_nodes.push(json!({
            "id": n.id,
            "name": n.name,
            "displayName": n.name,
            "kind": n.kind.to_string(),
            "filePath": n.file_path,
            "tier": job_tier[idx],
            "domain": wf_name,
            "properties": Value::Object(props),
        }));
    }

    let wf_count = wf_nodes.len();
    let target_count = external_targets.len();

    let mut final_nodes: Vec<Value> = wf_nodes.into_values().collect();
    final_nodes.extend(out_nodes);
    for (_, mut target_node) in external_targets {
        if let Some(obj) = target_node.as_object_mut() {
            obj.insert("tier".to_owned(), json!(target_tier));
        }
        final_nodes.push(target_node);
    }

    let edge_count = out_edges.len();
    let job_count = ci_nodes.len();

    Ok(json!({
        "nodes": final_nodes,
        "edges": out_edges,
        "metadata": {
            "view": "cicd",
            "title": "CI/CD Pipeline Map",
            "workflows": workflow_options,
            "selectedWorkflow": scope_clean.unwrap_or(""),
            "maxTier": if target_count > 0 { target_tier } else { max_job_tier },
            "stats": {
                "workflows": wf_count,
                "jobs": job_count,
                "edges": edge_count,
                "targets": target_count
            }
        }
    }))
}

fn is_ci_target_kind(kind: NodeKind) -> bool {
    matches!(
        kind,
        NodeKind::Container
            | NodeKind::CloudResource
            | NodeKind::CloudService
            | NodeKind::Project
            | NodeKind::Service
            | NodeKind::App
            | NodeKind::Worker
            | NodeKind::CliTool
            | NodeKind::ExternalService
    )
}

struct InfraNodeRow {
    nid: i64,
    id: String,
    kind: NodeKind,
    name: String,
    file_path: String,
    props: Map<String, Value>,
}

#[derive(Clone)]
struct ZoneMeta {
    id: String,
    title: String,
    subtitle: String,
    provider: String,
    icon: String,
}

fn prop_str<'a>(props: &'a Map<String, Value>, key: &str) -> &'a str {
    props.get(key).and_then(Value::as_str).unwrap_or("").trim()
}

fn dir_group_label(file_path: &str) -> String {
    let norm = file_path.replace('\\', "/");
    match norm.rsplit_once('/') {
        Some((dir, _)) if !dir.is_empty() => dir.to_owned(),
        _ => norm,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
enum InfraProviderKind {
    Cloudflare,
    Aws,
    #[serde(alias = "google")]
    Gcp,
    #[serde(alias = "azurerm")]
    Azure,
    Helm,
    Random,
    Kubernetes,
    Cloud,
    Runtime,
    Docker,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
enum IacRoleKind {
    Dns,
    Cdn,
    Network,
    Database,
    Analytics,
    Messaging,
    Storage,
    Secrets,
    Identity,
    Security,
}

fn classify_infra_zone(node: &InfraNodeRow) -> ZoneMeta {
    let provider = prop_str(&node.props, "provider").to_ascii_lowercase();
    let res_type = prop_str(&node.props, "resource_type").to_ascii_lowercase();
    let dir = dir_group_label(&node.file_path);
    let ns_prefix = node
        .name
        .split('.')
        .next()
        .and_then(|head| head.split('_').next())
        .unwrap_or("")
        .to_ascii_lowercase();

    let resolved_provider = if !provider.is_empty() {
        provider.as_str()
    } else if res_type == "r2_bucket" || res_type == "kv_namespace" {
        "cloudflare"
    } else if res_type == "helm_chart" {
        "helm"
    } else {
        ns_prefix.as_str()
    };

    let parsed_provider = serde_json::from_value::<InfraProviderKind>(Value::String(
        resolved_provider.to_owned(),
    ))
    .ok();

    match parsed_provider {
        Some(InfraProviderKind::Cloudflare) => ZoneMeta {
            id: "zone:cloudflare".to_owned(),
            title: "Cloudflare Edge".to_owned(),
            subtitle: if dir.is_empty() { "wrangler".to_owned() } else { dir },
            provider: "cloudflare".to_owned(),
            icon: "cloudflare".to_owned(),
        },
        Some(InfraProviderKind::Aws) => ZoneMeta {
            id: "zone:aws".to_owned(),
            title: "AWS Cloud".to_owned(),
            subtitle: if dir.is_empty() { "Terraform / AWS".to_owned() } else { dir },
            provider: "aws".to_owned(),
            icon: "cloud".to_owned(),
        },
        Some(InfraProviderKind::Gcp) => ZoneMeta {
            id: "zone:gcp".to_owned(),
            title: "Google Cloud".to_owned(),
            subtitle: if dir.is_empty() { "Terraform / GCP".to_owned() } else { dir },
            provider: "gcp".to_owned(),
            icon: "cloud".to_owned(),
        },
        Some(InfraProviderKind::Azure) => ZoneMeta {
            id: "zone:azure".to_owned(),
            title: "Azure Cloud".to_owned(),
            subtitle: if dir.is_empty() { "Bicep / Terraform".to_owned() } else { dir },
            provider: "azure".to_owned(),
            icon: "cloud".to_owned(),
        },
        Some(InfraProviderKind::Helm) => ZoneMeta {
            id: "zone:helm".to_owned(),
            title: "Kubernetes · Helm".to_owned(),
            subtitle: dir,
            provider: "helm".to_owned(),
            icon: "k8s".to_owned(),
        },
        Some(InfraProviderKind::Random) => ZoneMeta {
            id: "zone:k8s-terraform".to_owned(),
            title: "Kubernetes · Terraform".to_owned(),
            subtitle: dir,
            provider: "kubernetes".to_owned(),
            icon: "k8s".to_owned(),
        },
        _ if node.kind == NodeKind::Container => ZoneMeta {
            id: "zone:docker-compose".to_owned(),
            title: "Local Dev · Docker Compose".to_owned(),
            subtitle: "docker-compose services".to_owned(),
            provider: "docker".to_owned(),
            icon: "docker".to_owned(),
        },
        Some(InfraProviderKind::Kubernetes)
            if node.kind == NodeKind::CloudResource || node.kind == NodeKind::Ingress =>
        {
            ZoneMeta {
                id: "zone:k8s-terraform".to_owned(),
                title: "Kubernetes · Terraform".to_owned(),
                subtitle: dir,
                provider: "kubernetes".to_owned(),
                icon: "k8s".to_owned(),
            }
        }
        _ if node.kind == NodeKind::CloudResource || node.kind == NodeKind::Ingress => ZoneMeta {
            id: "zone:k8s".to_owned(),
            title: "Kubernetes / Cloud Resources".to_owned(),
            subtitle: dir,
            provider: "kubernetes".to_owned(),
            icon: "k8s".to_owned(),
        },
        _ if node.kind == NodeKind::CloudService => ZoneMeta {
            id: "zone:cloud-services".to_owned(),
            title: "Managed Cloud Services".to_owned(),
            subtitle: if provider.is_empty() { "Cloud".to_owned() } else { provider.clone() },
            provider: if provider.is_empty() { "cloud".to_owned() } else { provider },
            icon: "cloud".to_owned(),
        },
        _ => ZoneMeta {
            id: "zone:workloads".to_owned(),
            title: "Application Workloads & Backing Stores".to_owned(),
            subtitle: "Connected Services, Databases & Queues".to_owned(),
            provider: "runtime".to_owned(),
            icon: "server".to_owned(),
        },
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum InfraLayer {
    Edge,
    Workloads,
    Data,
    Storage,
}

impl InfraLayer {
    const fn index(self) -> usize {
        match self {
            Self::Edge => 0,
            Self::Workloads => 1,
            Self::Data => 2,
            Self::Storage => 3,
        }
    }

    const fn label(self) -> &'static str {
        match self {
            Self::Edge => "Edge & Ingress",
            Self::Workloads => "Workloads & Compute",
            Self::Data => "Data & Messaging",
            Self::Storage => "Storage & Secrets",
        }
    }
}

/// Returns `(layer_index, layer_label, icon_kind)` using typed `NodeKind` and
/// the canonical `ce_semantics::infra::terraform::catalog` classification.
fn classify_infra_role(node: &InfraNodeRow) -> (usize, &'static str, &'static str) {
    let (layer, icon) = match node.kind {
        NodeKind::Ingress => (InfraLayer::Edge, "ingress"),
        NodeKind::App => (InfraLayer::Edge, "server"),
        NodeKind::Service | NodeKind::Worker | NodeKind::CliTool => {
            (InfraLayer::Workloads, "server")
        }
        NodeKind::Database => (InfraLayer::Data, "postgres"),
        NodeKind::Cache => (InfraLayer::Data, "redis"),
        NodeKind::Topic => (InfraLayer::Data, "queue"),
        NodeKind::CloudService => (InfraLayer::Data, "cloud"),
        NodeKind::Container => return classify_container_role(node),
        _ => classify_iac_resource_role(node),
    };
    (layer.index(), layer.label(), icon)
}

fn classify_container_role(node: &InfraNodeRow) -> (usize, &'static str, &'static str) {
    let raw_img = prop_str(&node.props, "base_image");
    let img = if raw_img.is_empty() {
        prop_str(&node.props, "image").to_ascii_lowercase()
    } else {
        raw_img.to_ascii_lowercase()
    };
    let img_repo = img.split(':').next().unwrap_or("").rsplit('/').next().unwrap_or("");
    let db_eng = DatabaseEngineKind::from_label(img_repo.trim_end_matches("-server"));
    let (layer, icon) = if matches!(img_repo, "nginx" | "traefik" | "caddy" | "haproxy" | "envoy") {
        (InfraLayer::Edge, "ingress")
    } else if let Some(eng) = db_eng {
        if eng.category() == DatabaseCategoryKind::Cache {
            (InfraLayer::Data, "redis")
        } else {
            (InfraLayer::Data, "postgres")
        }
    } else if BrokerKind::from_label(img_repo).is_some() || img_repo == "redpanda" {
        (InfraLayer::Data, "queue")
    } else {
        (InfraLayer::Workloads, "docker")
    };
    (layer.index(), layer.label(), icon)
}

fn classify_iac_resource_role(node: &InfraNodeRow) -> (InfraLayer, &'static str) {
    let res_type = prop_str(&node.props, "resource_type").to_ascii_lowercase();
    let fallback_prefix = node
        .name
        .split('.')
        .next()
        .unwrap_or("")
        .to_ascii_lowercase();
    let key = if res_type.is_empty() {
        fallback_prefix.as_str()
    } else {
        res_type.as_str()
    };

    let catalog = ce_semantics::infra::terraform::catalog::classify_resource(key);
    let stored_role = prop_str(&node.props, "resource_role");
    let role = if stored_role.is_empty() {
        catalog.resource_role
    } else {
        stored_role
    };
    let stored_provider = prop_str(&node.props, "provider");
    let provider = if stored_provider.is_empty() {
        catalog.provider.as_str()
    } else {
        stored_provider
    };

    let role_kind = serde_json::from_value::<IacRoleKind>(Value::String(role.to_ascii_lowercase())).ok();
    match role_kind {
        Some(IacRoleKind::Dns | IacRoleKind::Cdn | IacRoleKind::Network) => {
            let icon = if provider.eq_ignore_ascii_case("cloudflare") {
                "cloudflare"
            } else {
                "ingress"
            };
            (InfraLayer::Edge, icon)
        }
        Some(IacRoleKind::Database | IacRoleKind::Analytics | IacRoleKind::Messaging) => {
            (InfraLayer::Data, pick_data_icon(role, catalog.db_system))
        }
        Some(
            IacRoleKind::Storage
            | IacRoleKind::Secrets
            | IacRoleKind::Identity
            | IacRoleKind::Security,
        ) => (InfraLayer::Storage, pick_storage_icon(role, provider)),
        None => (InfraLayer::Workloads, pick_workload_icon(key, provider)),
    }
}

fn pick_data_icon(role: &str, db_system: Option<&str>) -> &'static str {
    if role == "messaging" {
        return "queue";
    }
    match db_system {
        Some("cache") => "redis",
        Some("keyvalue") => "kv",
        _ => "postgres",
    }
}

fn pick_storage_icon(role: &str, provider: &str) -> &'static str {
    if role != "storage" {
        return "secret";
    }
    if provider.eq_ignore_ascii_case("kubernetes") {
        "storage"
    } else {
        "s3"
    }
}

fn pick_workload_icon(key: &str, provider: &str) -> &'static str {
    if key == "helm_release" || key == "helm_chart" {
        return "k8s";
    }
    if matches!(provider.to_ascii_lowercase().as_str(), "kubernetes" | "helm") {
        return "pod";
    }
    "cloud"
}

fn classify_infra_edge_layer(rel: RelationshipKind, target_layer: usize) -> &'static str {
    if matches!(
        rel,
        RelationshipKind::UsesDb
            | RelationshipKind::ReadsCache
            | RelationshipKind::WritesCache
            | RelationshipKind::InvalidatesCache
            | RelationshipKind::Publishes
            | RelationshipKind::PublishesTo
            | RelationshipKind::Subscribes
            | RelationshipKind::SubscribesTo
    ) || target_layer == 2
    {
        return "data";
    }
    if matches!(rel, RelationshipKind::Configures) || target_layer == 3 {
        return "config";
    }
    "traffic"
}

/// `GET /api/view?view=infrastructure[&scope=<zoneId>]` (also aliased as `deployment`, `infra`).
///
/// Builds a Cloud Deployment Map grouping real `Container`, `CloudResource`, `CloudService`,
/// `Ingress`, and directly linked workloads/databases/caches into nested Provider/Cluster Zones
/// with deployment layers (`Edge & Ingress`, `Workloads & Compute`, `Data & Messaging`, `Storage & Secrets`).
pub fn build_infrastructure_map_dto(
    ctx: &ServerContext,
    scope: Option<&str>,
) -> Result<Value, String> {
    let store = ctx.open_store()?;
    let empty = BTreeMap::new();

    let infra_kinds_sql = node_kinds_in_sql(&[
        NodeKind::Container,
        NodeKind::CloudResource,
        NodeKind::CloudService,
        NodeKind::Ingress,
    ]);

    let n_fp = ce_ontology::node_file_path_sql("n");
    let primary_rows = store
        .execute_sql(
            &format!(
                "SELECT n.nid, n.id, n.kind, coalesce(n.name, ''), coalesce({n_fp}, n.path, '') AS eff_fp, json(n.properties) \
                 FROM nodes n WHERE n.kind IN ({infra_kinds_sql}) \
                 ORDER BY n.kind, eff_fp, n.name;"
            ),
            &empty,
        )
        .map(|r| r.rows)
        .unwrap_or_default();

    let mut nodes_by_nid: BTreeMap<i64, InfraNodeRow> = BTreeMap::new();
    for row in primary_rows {
        let nid = row.first().and_then(Value::as_i64).unwrap_or(0);
        let id = row.get(1).and_then(Value::as_str).unwrap_or("").to_owned();
        let kind_id = row.get(2).and_then(Value::as_i64).unwrap_or(0) as i32;
        let kind = NodeKind::from_id(kind_id).unwrap_or(NodeKind::CloudResource);
        let name = row.get(3).and_then(Value::as_str).unwrap_or("").to_owned();
        let file_path = row
            .get(4)
            .and_then(Value::as_str)
            .unwrap_or("")
            .replace('\\', "/");
        let props = parse_props_obj(row.get(5));
        if id.is_empty() || name.is_empty() {
            continue;
        }
        // Skip intermediate multi-stage Dockerfile build stages (`stage == "docker_stage"`);
        // Deployment Map shows deployed runtime services (`compose_service`, K8s, Cloud).
        if kind == NodeKind::Container && prop_str(&props, "stage") == "docker_stage" {
            continue;
        }
        nodes_by_nid.insert(
            nid,
            InfraNodeRow {
                nid,
                id,
                kind,
                name,
                file_path,
                props,
            },
        );
    }

    if nodes_by_nid.is_empty() {
        return Ok(json!({
            "nodes": [],
            "edges": [],
            "metadata": {
                "view": "infrastructure",
                "title": "Deployment & Infrastructure Map",
                "zones": [],
                "selectedZone": scope.unwrap_or(""),
                "stats": {
                    "zones": 0,
                    "resources": 0,
                    "containers": 0,
                    "edges": 0
                }
            }
        }));
    }

    let seed_nids_sql = nodes_by_nid
        .keys()
        .map(i64::to_string)
        .collect::<Vec<_>>()
        .join(", ");

    let rel_sql = rel_kinds_in_sql(&[
        RelationshipKind::DependsOn,
        RelationshipKind::HostedIn,
        RelationshipKind::Deploys,
        RelationshipKind::UsesCloud,
        RelationshipKind::Configures,
        RelationshipKind::UsesDb,
        RelationshipKind::ReadsCache,
        RelationshipKind::WritesCache,
        RelationshipKind::Publishes,
        RelationshipKind::PublishesTo,
        RelationshipKind::Subscribes,
        RelationshipKind::SubscribesTo,
        RelationshipKind::ServiceCall,
        RelationshipKind::CallsEndpoint,
    ]);

    let edge_rows = store
        .execute_sql(
            &format!(
                "SELECT e.from_id, e.to_id, e.kind, \
                        fn_n.id, fn_n.kind, coalesce(fn_n.name, ''), coalesce(fn_n.file_path, fn_n.path, ''), json(fn_n.properties), \
                        tn_n.id, tn_n.kind, coalesce(tn_n.name, ''), coalesce(tn_n.file_path, tn_n.path, ''), json(tn_n.properties) \
                 FROM edges e \
                 JOIN nodes fn_n ON fn_n.nid = e.from_id \
                 JOIN nodes tn_n ON tn_n.nid = e.to_id \
                 WHERE e.kind IN ({rel_sql}) \
                   AND (e.from_id IN ({seed_nids_sql}) OR e.to_id IN ({seed_nids_sql}));"
            ),
            &empty,
        )
        .map(|r| r.rows)
        .unwrap_or_default();

    let mut raw_edges: Vec<(i64, i64, RelationshipKind)> = Vec::new();
    for row in edge_rows {
        let fnid = row.first().and_then(Value::as_i64).unwrap_or(0);
        let tnid = row.get(1).and_then(Value::as_i64).unwrap_or(0);
        let rel_id = row.get(2).and_then(Value::as_i64).unwrap_or(0) as i32;
        let Some(rel) = RelationshipKind::from_id(rel_id) else {
            continue;
        };
        if fnid == tnid {
            continue;
        }

        let maybe_insert_neighbor = |map: &mut BTreeMap<i64, InfraNodeRow>, nid: i64, base: usize| {
            if map.contains_key(&nid) {
                return true;
            }
            let kid = row.get(base + 1).and_then(Value::as_i64).unwrap_or(0) as i32;
            let kind = NodeKind::from_id(kid).unwrap_or(NodeKind::Unspecified);
            if !is_infra_neighbor_kind(kind) {
                return false;
            }
            let id = row.get(base).and_then(Value::as_str).unwrap_or("").to_owned();
            let name = row.get(base + 2).and_then(Value::as_str).unwrap_or("").to_owned();
            if id.is_empty() || name.is_empty() {
                return false;
            }
            let fp = row
                .get(base + 3)
                .and_then(Value::as_str)
                .unwrap_or("")
                .replace('\\', "/");
            let props = parse_props_obj(row.get(base + 4));
            map.insert(
                nid,
                InfraNodeRow {
                    nid,
                    id,
                    kind,
                    name,
                    file_path: fp,
                    props,
                },
            );
            true
        };

        let ok_from = maybe_insert_neighbor(&mut nodes_by_nid, fnid, 3);
        let ok_to = maybe_insert_neighbor(&mut nodes_by_nid, tnid, 8);
        if ok_from && ok_to {
            raw_edges.push((fnid, tnid, rel));
        }
    }

    // Build zones and classified nodes
    let mut zones_map: BTreeMap<String, ZoneMeta> = BTreeMap::new();
    let mut node_meta: HashMap<i64, (String, usize, &'static str, &'static str)> = HashMap::new();

    for node in nodes_by_nid.values() {
        let zone = classify_infra_zone(node);
        let (layer_idx, layer_label, icon_kind) = classify_infra_role(node);
        zones_map.entry(zone.id.clone()).or_insert_with(|| zone.clone());
        node_meta.insert(node.nid, (zone.id, layer_idx, layer_label, icon_kind));
    }

    let scope_clean = scope
        .map(str::trim)
        .filter(|s| !s.is_empty() && !s.eq_ignore_ascii_case("all"));

    let included_nids: HashSet<i64> = if let Some(sc) = scope_clean {
        let sc_low = sc.to_ascii_lowercase();
        let mut set: HashSet<i64> = nodes_by_nid
            .values()
            .filter(|n| {
                node_meta
                    .get(&n.nid)
                    .is_some_and(|(zid, ..)| zid.to_ascii_lowercase() == sc_low)
            })
            .map(|n| n.nid)
            .collect();
        // Pull direct cross-zone neighbors so cross-zone edges remain visible
        for &(u, v, _) in &raw_edges {
            if set.contains(&u) {
                set.insert(v);
            } else if set.contains(&v) {
                set.insert(u);
            }
        }
        set
    } else {
        nodes_by_nid.keys().copied().collect()
    };

    let mut container_name_counts: HashMap<String, usize> = HashMap::new();
    for node in nodes_by_nid.values() {
        if included_nids.contains(&node.nid) && node.kind == NodeKind::Container {
            *container_name_counts
                .entry(node.name.to_ascii_lowercase())
                .or_insert(0) += 1;
        }
    }

    let mut out_nodes: Vec<Value> = Vec::with_capacity(included_nids.len());
    let mut container_count = 0usize;
    let mut active_zone_ids: HashSet<String> = HashSet::new();

    for node in nodes_by_nid.values() {
        if !included_nids.contains(&node.nid) {
            continue;
        }
        let Some((zone_id, layer_idx, layer_label, icon_kind)) = node_meta.get(&node.nid) else {
            continue;
        };
        active_zone_ids.insert(zone_id.clone());
        if node.kind == NodeKind::Container {
            container_count += 1;
        }

        let mut props = node.props.clone();
        props.insert("zoneId".to_owned(), Value::String(zone_id.clone()));
        props.insert("layerLabel".to_owned(), Value::String((*layer_label).to_owned()));
        props.insert("iconKind".to_owned(), Value::String((*icon_kind).to_owned()));

        let is_dup_container = node.kind == NodeKind::Container
            && container_name_counts
                .get(&node.name.to_ascii_lowercase())
                .copied()
                .unwrap_or(0)
                > 1;
        let display_name = qualify_duplicate_container_name(node, is_dup_container);

        out_nodes.push(json!({
            "id": node.id,
            "name": node.name,
            "displayName": display_name,
            "kind": node.kind.to_string(),
            "filePath": node.file_path,
            "tier": *layer_idx,
            "domain": zone_id,
            "properties": Value::Object(props),
        }));
    }

    let mut seen_edges: HashSet<(String, String, String)> = HashSet::new();
    let mut out_edges: Vec<Value> = Vec::new();
    for (u, v, rel) in raw_edges {
        if !included_nids.contains(&u) || !included_nids.contains(&v) {
            continue;
        }
        let Some(src) = nodes_by_nid.get(&u) else { continue };
        let Some(dst) = nodes_by_nid.get(&v) else { continue };
        let dst_layer = node_meta.get(&v).map(|m| m.1).unwrap_or(1);
        let rel_str = rel.to_string();
        if !seen_edges.insert((src.id.clone(), dst.id.clone(), rel_str.clone())) {
            continue;
        }
        let edge_layer = classify_infra_edge_layer(rel, dst_layer);
        out_edges.push(json!({
            "id": format!("edge:{}->{}:{}", src.id, dst.id, rel_str),
            "source": src.id,
            "target": dst.id,
            "kind": rel_str,
            "label": rel_str.to_ascii_lowercase().replace('_', " "),
            "properties": {
                "edgeLayer": edge_layer
            }
        }));
    }

    let mut zones_sorted: Vec<&ZoneMeta> = zones_map
        .values()
        .filter(|z| scope_clean.is_none() || active_zone_ids.contains(&z.id))
        .collect();
    zones_sorted.sort_by_key(|z| (zone_display_order(&z.provider), z.title.as_str()));

    let zones_json: Vec<Value> = zones_sorted
        .into_iter()
        .map(|z| {
            let count = out_nodes
                .iter()
                .filter(|n| n["domain"].as_str() == Some(z.id.as_str()))
                .count();
            json!({
                "id": z.id,
                "title": z.title,
                "subtitle": z.subtitle,
                "provider": z.provider,
                "icon": z.icon,
                "count": count,
            })
        })
        .collect();

    Ok(json!({
        "nodes": out_nodes,
        "edges": out_edges,
        "metadata": {
            "view": "infrastructure",
            "title": "Deployment & Infrastructure Map",
            "zones": zones_json,
            "selectedZone": scope_clean.unwrap_or(""),
            "stats": {
                "zones": zones_json.len(),
                "resources": out_nodes.len(),
                "containers": container_count,
                "edges": out_edges.len()
            }
        }
    }))
}

fn zone_display_order(provider: &str) -> u8 {
    match serde_json::from_value::<InfraProviderKind>(Value::String(provider.to_ascii_lowercase()))
        .ok()
    {
        Some(InfraProviderKind::Cloudflare) => 0,
        Some(InfraProviderKind::Aws | InfraProviderKind::Gcp | InfraProviderKind::Azure) => 1,
        Some(InfraProviderKind::Kubernetes | InfraProviderKind::Helm) => 2,
        Some(InfraProviderKind::Cloud) => 3,
        Some(InfraProviderKind::Runtime) => 4,
        Some(InfraProviderKind::Docker) => 5,
        _ => 6,
    }
}

fn qualify_duplicate_container_name(node: &InfraNodeRow, is_duplicate: bool) -> String {
    if is_duplicate
        && let Some(parent) = node.file_path.rsplit('/').nth(1)
        && !parent.is_empty()
    {
        return format!("{parent}/{name}", name = node.name);
    }
    node.name.clone()
}

fn is_infra_neighbor_kind(kind: NodeKind) -> bool {
    matches!(
        kind,
        NodeKind::Service
            | NodeKind::App
            | NodeKind::Worker
            | NodeKind::CliTool
            | NodeKind::Database
            | NodeKind::Cache
            | NodeKind::Topic
            | NodeKind::Container
            | NodeKind::CloudResource
            | NodeKind::CloudService
            | NodeKind::Ingress
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use ce_parser_sdk::ParserRegistry;
    use ce_storage::{IndexedEdgeRecord, IndexedGraphWriter, IndexedNodeRecord};
    use std::sync::Arc;
    use std::time::{SystemTime, UNIX_EPOCH};

    #[test]
    fn cicd_pipeline_map_inverts_needs_to_execution_flow_and_computes_stages() {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let dir = std::env::temp_dir().join(format!("ce_cicd_test_{nanos}"));
        let db_path = ce_storage::resolve_ce_data_dir(&dir).join(ce_storage::GRAPH_DB_FILE);

        let p1_id = "ws:sym:.github/workflows/release.yml:Pipeline:tag";
        let p2_id = "ws:sym:.github/workflows/release.yml:Pipeline:build";
        let p3_id = "ws:sym:.github/workflows/ci.yml:Pipeline:test";
        let c1_id = "ws:sym:Dockerfile:Container:app";

        let nodes = vec![
            IndexedNodeRecord {
                nid: 1,
                id: p1_id,
                kind: NodeKind::Pipeline,
                name: "tag",
                path: None,
                file_path: Some(".github/workflows/release.yml"),
                properties_json: r#"{"provider":"github_actions"}"#.to_owned(),
            },
            IndexedNodeRecord {
                nid: 2,
                id: p2_id,
                kind: NodeKind::Pipeline,
                name: "build",
                path: None,
                file_path: Some(".github/workflows/release.yml"),
                properties_json: r#"{"provider":"github_actions"}"#.to_owned(),
            },
            IndexedNodeRecord {
                nid: 3,
                id: p3_id,
                kind: NodeKind::Pipeline,
                name: "test",
                path: None,
                file_path: Some(".github/workflows/ci.yml"),
                properties_json: r#"{"provider":"github_actions"}"#.to_owned(),
            },
            IndexedNodeRecord {
                nid: 4,
                id: c1_id,
                kind: NodeKind::Container,
                name: "app",
                path: None,
                file_path: Some("Dockerfile"),
                properties_json: "{}".to_owned(),
            },
        ];
        let edges = vec![
            IndexedEdgeRecord {
                from_nid: 2,
                to_nid: 1,
                kind: RelationshipKind::DependsOn,
                properties_json: Some("{}".to_owned()),
            },
            IndexedEdgeRecord {
                from_nid: 2,
                to_nid: 4,
                kind: RelationshipKind::Deploys,
                properties_json: Some("{}".to_owned()),
            },
        ];

        IndexedGraphWriter::write_atomic(&db_path, &dir, &nodes, &edges, &[], &[], false)
            .expect("write test graph");

        let ctx = ServerContext {
            workspace_root: dir.clone(),
            db_path: Some(db_path),
            version: "test".to_owned(),
            parsers: Arc::new(ParserRegistry::new()),
        };

        let dto = build_cicd_pipeline_map_dto(&ctx, None).expect("dto");
        let dto_nodes = dto["nodes"].as_array().expect("nodes");
        let dto_edges = dto["edges"].as_array().expect("edges");

        // 2 workflows + 3 jobs + 1 container target = 6 nodes
        assert_eq!(dto_nodes.len(), 6);
        let tier_of = |id: &str| -> u64 {
            dto_nodes
                .iter()
                .find(|n| n["id"].as_str() == Some(id))
                .and_then(|n| n["tier"].as_u64())
                .unwrap_or(99)
        };
        assert_eq!(tier_of("wf:.github/workflows/release.yml"), 0);
        assert_eq!(tier_of(p1_id), 1);
        assert_eq!(tier_of(p2_id), 2);
        assert_eq!(tier_of(c1_id), 3);

        // Execution flow edge must be tag -> build (inverted from build DEPENDS_ON tag)
        assert!(dto_edges.iter().any(|e| {
            e["source"].as_str() == Some(p1_id)
                && e["target"].as_str() == Some(p2_id)
                && e["kind"].as_str() == Some("TRIGGERS")
        }));

        // Scoped to release.yml excludes ci.yml's test job
        let scoped = build_cicd_pipeline_map_dto(&ctx, Some("release.yml")).expect("scoped");
        let scoped_nodes = scoped["nodes"].as_array().expect("scoped nodes");
        assert!(scoped_nodes.iter().all(|n| n["id"].as_str() != Some(p3_id)));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn infrastructure_map_groups_cloud_zones_layers_and_edges() {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let dir = std::env::temp_dir().join(format!("ce_infra_test_{nanos}"));
        let db_path = ce_storage::resolve_ce_data_dir(&dir).join(ce_storage::GRAPH_DB_FILE);

        let nodes = vec![
            IndexedNodeRecord {
                nid: 1,
                id: "ws:sym:wrangler:CloudResource:cache-prod",
                kind: NodeKind::CloudResource,
                name: "twenty-website-cache-prod",
                path: None,
                file_path: Some("packages/web/wrangler.jsonc"),
                properties_json: r#"{"provider":"cloudflare","resource_type":"r2_bucket"}"#.to_owned(),
            },
            IndexedNodeRecord {
                nid: 2,
                id: "ws:sym:tf:CloudResource:ingress",
                kind: NodeKind::CloudResource,
                name: "kubernetes_ingress.app",
                path: None,
                file_path: Some("infra/k8s/ingress.tf"),
                properties_json: "{}".to_owned(),
            },
            IndexedNodeRecord {
                nid: 3,
                id: "ws:sym:dc:Container:server",
                kind: NodeKind::Container,
                name: "server",
                path: None,
                file_path: Some("docker-compose.yml"),
                properties_json: "{}".to_owned(),
            },
            IndexedNodeRecord {
                nid: 4,
                id: "ws:sym:dc:Container:db",
                kind: NodeKind::Container,
                name: "db",
                path: None,
                file_path: Some("docker-compose.yml"),
                properties_json: r#"{"image":"postgres:16"}"#.to_owned(),
            },
            IndexedNodeRecord {
                nid: 5,
                id: "ws:sym:tf:CloudResource:google_sql_database.keycloak",
                kind: NodeKind::CloudResource,
                name: "google_sql_database.keycloak",
                path: None,
                file_path: Some("infra/gcp/keycloak.tf"),
                properties_json: r#"{"provider":"gcp","resource_type":"google_sql_database"}"#.to_owned(),
            },
            IndexedNodeRecord {
                nid: 6,
                id: "ws:sym:tf:CloudResource:google_sql_user.keycloak",
                kind: NodeKind::CloudResource,
                name: "google_sql_user.keycloak",
                path: None,
                file_path: Some("infra/gcp/keycloak.tf"),
                properties_json: r#"{"provider":"gcp","resource_type":"google_sql_user"}"#.to_owned(),
            },
            IndexedNodeRecord {
                nid: 7,
                id: "ws:sym:tf:CloudResource:google_project_iam_binding.keda",
                kind: NodeKind::CloudResource,
                name: "google_project_iam_binding.keda",
                path: None,
                file_path: Some("infra/gcp/keda.tf"),
                properties_json: r#"{"provider":"gcp","resource_type":"google_project_iam_binding"}"#.to_owned(),
            },
            IndexedNodeRecord {
                nid: 8,
                id: "ws:sym:tf:CloudResource:cloudflare_record.mci",
                kind: NodeKind::CloudResource,
                name: "cloudflare_record.mci",
                path: None,
                file_path: Some("infra/cf/dns.tf"),
                properties_json: r#"{"provider":"cloudflare","resource_type":"cloudflare_record"}"#.to_owned(),
            },
        ];
        let edges = vec![IndexedEdgeRecord {
            from_nid: 3,
            to_nid: 4,
            kind: RelationshipKind::DependsOn,
            properties_json: Some("{}".to_owned()),
        }];

        IndexedGraphWriter::write_atomic(&db_path, &dir, &nodes, &edges, &[], &[], false)
            .expect("write test graph");

        let ctx = ServerContext {
            workspace_root: dir.clone(),
            db_path: Some(db_path),
            version: "test".to_owned(),
            parsers: Arc::new(ParserRegistry::new()),
        };

        let dto = build_infrastructure_map_dto(&ctx, None).expect("infra dto");
        let dto_nodes = dto["nodes"].as_array().expect("nodes");
        let dto_edges = dto["edges"].as_array().expect("edges");
        let zones = dto["metadata"]["zones"].as_array().expect("zones");

        assert_eq!(dto_nodes.len(), 8);
        assert_eq!(dto_edges.len(), 1);
        assert_eq!(dto_edges[0]["properties"]["edgeLayer"].as_str(), Some("data"));
        assert!(zones.iter().any(|z| z["id"].as_str() == Some("zone:cloudflare")));
        assert!(zones.iter().any(|z| z["id"].as_str() == Some("zone:docker-compose")));
        assert!(zones.iter().any(|z| z["id"].as_str() == Some("zone:k8s-terraform")));
        assert!(zones.iter().any(|z| z["id"].as_str() == Some("zone:gcp")));

        let layer_of = |name: &str| -> (u64, &str) {
            let n = dto_nodes
                .iter()
                .find(|n| n["name"].as_str() == Some(name))
                .expect("node");
            (
                n["tier"].as_u64().unwrap_or(99),
                n["properties"]["iconKind"].as_str().unwrap_or(""),
            )
        };
        assert_eq!(layer_of("google_sql_database.keycloak"), (2, "postgres"));
        assert_eq!(layer_of("google_sql_user.keycloak"), (2, "postgres"));
        assert_eq!(layer_of("google_project_iam_binding.keda"), (3, "secret"));
        assert_eq!(layer_of("cloudflare_record.mci"), (0, "cloudflare"));

        let _ = std::fs::remove_dir_all(&dir);
    }
}
