//! Stage 5.8: Pure graph-topological architectural layer classification for `Project` nodes.
//!
//! Zero repository-specific strings — uses strictly `is_test`, exposed endpoints, UI component
//! `Renders` edges, database links, and inbound/outbound project dependency topology.

use ce_ontology::{NodeData, NodeKind, ProjectLayer, RelationshipKind};

use crate::passes::{GraphPass, PassContext, PassStats};

pub struct AttributionPass;

impl GraphPass for AttributionPass {
    fn name(&self) -> &'static str {
        "5.8_attribution"
    }

    fn run(&self, ctx: &mut PassContext<'_>) -> PassStats {
        let projects = ctx.graph.collect_kind(NodeKind::Project);
        for pidx in projects {
            let is_test = matches!(ctx.graph.data(pidx), NodeData::Project(p) if p.is_test);
            if is_test {
                if let NodeData::Project(p) = ctx.graph.data_mut(pidx) {
                    p.layer = Some(ProjectLayer::Tests);
                }
                continue;
            }

            let mut exposes_endpoints = false;
            let mut uses_db = false;
            let mut out_proj_deps = 0usize;
            for e in ctx.graph.out_edges(pidx) {
                match e.kind {
                    RelationshipKind::Contains
                        if matches!(
                            ctx.graph.node(e.to).kind(),
                            NodeKind::Endpoint | NodeKind::EntryPoint
                        ) =>
                    {
                        exposes_endpoints = true;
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
        }

        PassStats::default()
    }
}
