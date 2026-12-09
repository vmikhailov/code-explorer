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
        let git_idx = ctx.graph.get_by_id(ids::GIT_SETTINGS_ID);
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
            if let Some(gidx) = git_idx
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
            let mut uses_db = false;
            let mut out_proj_deps = 0usize;
            for e in ctx.graph.out_edges(pidx) {
                match e.kind {
                    RelationshipKind::Contains => {
                        let k = ctx.graph.node(e.to).kind();
                        if k == NodeKind::Endpoint {
                            has_http_endpoints = true;
                        } else if k == NodeKind::EntryPoint {
                            has_entrypoint = true;
                        }
                    }
                    RelationshipKind::UsesDb => uses_db = true,
                    RelationshipKind::DependsOn
                        if ctx.graph.node(e.to).kind() == NodeKind::Project =>
                    {
                        out_proj_deps += 1;
                    }
                    _ => {}
                }
            }
            let exposes_endpoints = has_http_endpoints || has_entrypoint;
            let in_proj_deps = ctx
                .graph
                .in_edges(pidx)
                .filter(|e| {
                    e.kind == RelationshipKind::DependsOn
                        && ctx.graph.node(e.from).kind() == NodeKind::Project
                })
                .count();

            let has_ui_renders = ctx.graph.nodes_of_kind(NodeKind::Type).any(|tidx| {
                ctx.graph.owner_project(tidx) == Some(pidx)
                    && ctx
                        .graph
                        .out_edges(tidx)
                        .any(|e| e.kind == RelationshipKind::Renders)
            });

            let layer = if exposes_endpoints {
                ProjectLayer::ServicesBackend
            } else if has_ui_renders {
                ProjectLayer::UiPresentation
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
            let is_sourceless_meta = !has_owned_code && !exposes_endpoints && !uses_db;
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
                let (role_kind, prefix) = match layer {
                    ProjectLayer::ServicesBackend | ProjectLayer::UiPresentation => {
                        if has_entrypoint && !has_http_endpoints && !has_ui_renders {
                            (NodeKind::CliTool, "ws:cli")
                        } else {
                            (NodeKind::Service, "ws:s")
                        }
                    }
                    _ => (NodeKind::Library, "ws:lib"),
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
