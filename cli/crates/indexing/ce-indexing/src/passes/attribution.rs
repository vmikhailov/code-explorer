//! Stage 5.8: Pure graph-topological architectural layer classification for `Project` nodes.
//!
//! Zero repository-specific strings — uses strictly `is_test`, exposed endpoints, UI component
//! `Renders` edges, database links, and inbound/outbound project dependency topology.

use ce_ontology::{EdgeData, GraphNode, NodeData, NodeKind, ProjectLayer, RelationshipKind};

use crate::ids;
use crate::passes::{GraphPass, PassContext, PassStats};

pub struct AttributionPass;

impl GraphPass for AttributionPass {
    fn name(&self) -> &'static str {
        "5.8_attribution"
    }

    fn run(&self, ctx: &mut PassContext<'_>) -> PassStats {
        let mut stats = PassStats::default();
        let projects = ctx.graph.collect_kind(NodeKind::Project);
        let root_git_idx = ctx.graph.get_by_id(ids::GIT_SETTINGS_ID);
        let git_nodes: Vec<(String, crate::graph::NodeIdx)> = ctx
            .graph
            .collect_kind(NodeKind::GitSettings)
            .into_iter()
            .map(|gidx| {
                let p = ctx
                    .graph
                    .node(gidx)
                    .path
                    .clone()
                    .unwrap_or_default()
                    .trim_matches('/')
                    .to_owned();
                (p, gidx)
            })
            .collect();
        let sem_struct = ctx.graph.get_by_id(ids::SEMANTIC_STRUCT_ID);

        let mut name_counts: rustc_hash::FxHashMap<String, usize> = rustc_hash::FxHashMap::default();
        for &pidx in &projects {
            if matches!(ctx.graph.data(pidx), NodeData::Project(p) if p.is_aggregator) {
                continue;
            }
            let lower = ctx.graph.node(pidx).name.to_ascii_lowercase();
            *name_counts.entry(lower).or_insert(0) += 1;
        }

        for pidx in projects {
            let proj_path = ctx
                .graph
                .node(pidx)
                .path
                .as_deref()
                .unwrap_or("")
                .trim_matches('/');
            let matched_git = git_nodes
                .iter()
                .filter(|(gp, _)| {
                    gp.is_empty()
                        || proj_path == gp.as_str()
                        || proj_path.starts_with(&format!("{gp}/"))
                })
                .max_by_key(|(gp, _)| gp.len())
                .map(|(_, gidx)| *gidx)
                .or(root_git_idx);
            if let Some(gidx) = matched_git
                && ctx
                    .graph
                    .add_edge(pidx, gidx, RelationshipKind::UsesGit, EdgeData::None)
                    .is_some()
            {
                stats.edges_added += 1;
            }
            let is_test = matches!(ctx.graph.data(pidx), NodeData::Project(p) if p.is_test);
            if is_test {
                if let NodeData::Project(p) = ctx.graph.data_mut(pidx) {
                    p.layer = Some(ProjectLayer::Tests);
                }
                if let Some(ss) = sem_struct
                    && let NodeData::Project(props) = ctx.graph.data(pidx).clone()
                    && !props.is_aggregator
                {
                    let lower = ctx.graph.node(pidx).name.to_ascii_lowercase();
                    let role_id = project_role_id(
                        "ws:test",
                        &lower,
                        ctx.graph.node(pidx).path.as_deref(),
                        name_counts.get(&lower).copied().unwrap_or(0) > 1,
                    );
                    let (ridx, inserted) = ctx.graph.add_node_or_get(GraphNode::new(
                        role_id,
                        lower,
                        NodeData::ProjectRole {
                            role_kind: NodeKind::TestSuite,
                            props,
                        },
                    ));
                    if inserted {
                        stats.nodes_added += 1;
                    }
                    if ctx.graph.add_edge(ss, ridx, RelationshipKind::Contains, EdgeData::None).is_some() {
                        stats.edges_added += 1;
                    }
                    if ctx.graph.add_edge(ridx, pidx, RelationshipKind::BelongsTo, EdgeData::None).is_some() {
                        stats.edges_added += 1;
                    }
                }
                continue;
            }

            let mut has_http_endpoints = false;
            let mut has_entrypoint = false;
            let mut has_cli_entrypoint = false;
            let mut has_service_bootstrap = false;
            let mut has_worker_activity = false;
            let mut has_frontend_pkg = false;
            let mut uses_db = false;
            let mut out_proj_deps = 0usize;
            if let NodeData::Project(p) = ctx.graph.data(pidx)
                && ce_semantics::typed_bridge::is_worker_project_type(&p.project_type)
            {
                has_worker_activity = true;
            }
            for e in ctx.graph.out_edges(pidx) {
                match e.kind {
                    RelationshipKind::Contains => {
                        let target_node = ctx.graph.node(e.to);
                        let k = target_node.kind();
                        if k == NodeKind::Endpoint {
                            has_http_endpoints = true;
                        } else if k == NodeKind::EntryPoint {
                            has_entrypoint = true;
                            if let NodeData::EntryPoint(ep) = &target_node.data {
                                let klow = ep.kind.to_ascii_lowercase();
                                if klow.contains("bootstrap")
                                    || klow.contains("server")
                                    || klow.contains("http")
                                {
                                    has_service_bootstrap = true;
                                } else if klow.contains("worker")
                                    || klow.contains("queue")
                                    || klow.contains("cron")
                                    || klow.contains("scheduled")
                                {
                                    has_worker_activity = true;
                                } else if klow.contains("cli")
                                    || klow == "bin"
                                    || klow == "main"
                                    || klow == "executable"
                                {
                                    has_cli_entrypoint = true;
                                }
                            }
                        } else if k == NodeKind::Job {
                            has_worker_activity = true;
                        }
                    }
                    RelationshipKind::UsesDb => uses_db = true,
                    RelationshipKind::Consumes | RelationshipKind::Subscribes => {
                        has_worker_activity = true;
                    }
                    RelationshipKind::DependsOn => {
                        let tk = ctx.graph.node(e.to).kind();
                        if tk == NodeKind::Project {
                            out_proj_deps += 1;
                        } else if tk == NodeKind::Package
                            && ce_semantics::typed_bridge::is_frontend_app_package(
                                &ctx.graph.node(e.to).name,
                            )
                        {
                            has_frontend_pkg = true;
                        }
                    }
                    _ => {}
                }
            }
            if !has_worker_activity {
                has_worker_activity = ctx.graph.nodes_of_kind(NodeKind::Job).any(|jidx| {
                    ctx.graph.owner_project(jidx) == Some(pidx)
                }) || ctx.graph.nodes_of_kind(NodeKind::Topic).any(|tidx| {
                    ctx.graph.in_edges(tidx).any(|e| {
                        matches!(
                            e.kind,
                            RelationshipKind::Consumes | RelationshipKind::Subscribes
                        ) && ctx.graph.owner_project(e.from) == Some(pidx)
                    })
                });
            }
            let exposes_endpoints =
                has_http_endpoints || has_service_bootstrap || has_worker_activity || has_cli_entrypoint;
            let in_proj_deps = ctx
                .graph
                .in_edges(pidx)
                .filter(|e| {
                    e.kind == RelationshipKind::DependsOn
                        && ctx.graph.node(e.from).kind() == NodeKind::Project
                })
                .count();

            let has_ui_renders = has_frontend_pkg
                || ctx.graph.nodes_of_kind(NodeKind::Type).any(|tidx| {
                    ctx.graph.owner_project(tidx) == Some(pidx)
                        && ctx
                            .graph
                            .out_edges(tidx)
                            .any(|e| e.kind == RelationshipKind::Renders)
                });

            let layer = if has_http_endpoints || has_service_bootstrap || has_worker_activity {
                ProjectLayer::ServicesBackend
            } else if has_ui_renders {
                ProjectLayer::UiPresentation
            } else if has_cli_entrypoint {
                ProjectLayer::ServicesBackend
            } else if uses_db {
                ProjectLayer::InfrastructureData
            } else if in_proj_deps > 0 && out_proj_deps == 0 {
                ProjectLayer::CoreDomain
            } else {
                ProjectLayer::Other
            };

            if let NodeData::Project(p) = ctx.graph.data_mut(pidx) {
                p.layer = Some(layer);
            }

            // Sourceless meta-manifests (0 owned source files and 0 endpoints/entrypoints/types)
            // act as structural/packaging aggregators and do not emit synthetic `Library` roles.
            let has_owned_code = ctx.graph.nodes_of_kind(NodeKind::File).any(|fidx| {
                ctx.graph.owner_project(fidx) == Some(pidx)
                    && matches!(
                        ctx.graph.data(fidx),
                        NodeData::File(fp) if fp.language.is_some()
                    )
            });
            let is_sourceless_meta = !has_owned_code && !exposes_endpoints && !has_entrypoint && !uses_db;
            if is_sourceless_meta
                && let NodeData::Project(p) = ctx.graph.data_mut(pidx)
                && out_proj_deps > 0
            {
                p.is_aggregator = true;
            }

            if let Some(ss) = sem_struct
                && let NodeData::Project(props) = ctx.graph.data(pidx).clone()
                && !props.is_aggregator
                && !is_sourceless_meta
            {
                let lower = ctx.graph.node(pidx).name.to_ascii_lowercase();
                let (role_kind, prefix) = if has_ui_renders && !has_http_endpoints && !has_service_bootstrap {
                    (NodeKind::App, "ws:app")
                } else if has_http_endpoints || has_service_bootstrap {
                    (NodeKind::Service, "ws:s")
                } else if has_worker_activity {
                    (NodeKind::Worker, "ws:w")
                } else if has_cli_entrypoint {
                    (NodeKind::CliTool, "ws:cli")
                } else {
                    (NodeKind::Library, "ws:lib")
                };
                let role_id = project_role_id(
                    prefix,
                    &lower,
                    ctx.graph.node(pidx).path.as_deref(),
                    name_counts.get(&lower).copied().unwrap_or(0) > 1,
                );
                let (ridx, inserted) = ctx.graph.add_node_or_get(GraphNode::new(
                    role_id,
                    lower,
                    NodeData::ProjectRole { role_kind, props },
                ));
                if inserted {
                    stats.nodes_added += 1;
                }
                if ctx.graph.add_edge(ss, ridx, RelationshipKind::Contains, EdgeData::None).is_some() {
                    stats.edges_added += 1;
                }
                if ctx.graph.add_edge(ridx, pidx, RelationshipKind::BelongsTo, EdgeData::None).is_some() {
                    stats.edges_added += 1;
                }
            }
        }

        stats
    }
}

fn project_role_id(prefix: &str, lower_name: &str, rel_path: Option<&str>, is_duplicate: bool) -> String {
    if is_duplicate
        && let Some(p) = rel_path.filter(|s| !s.is_empty())
    {
        return format!("{prefix}:{lower_name}@{}", p.to_ascii_lowercase());
    }
    format!("{prefix}:{lower_name}")
}
