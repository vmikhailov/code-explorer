//! Infrastructure, Delivery & Lineage `GraphDataDto` views:
//! - `cicd` (CI/CD Pipeline Map: Workflow → Pipeline/Job DAG → Target Containers/Projects/Cloud)
//! - (upcoming) `infrastructure` and `data_lineage`

use crate::evidence::parse_props_obj;
use crate::routes::ServerContext;
use ce_ontology::{NodeKind, RelationshipKind};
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
    let ci_rows = store
        .execute_sql(
            &format!(
                "SELECT nid, id, kind, coalesce(name, ''), coalesce(file_path, path, ''), properties \
                 FROM nodes WHERE kind IN ({ci_kinds_sql}) \
                 ORDER BY coalesce(file_path, path, ''), name;"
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
}
