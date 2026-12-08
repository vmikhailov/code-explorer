//! Stage 5.9: Materializes canonical inverse & cross-project derived edges.

use ce_ontology::{EdgeData, NodeKind, RelationshipKind};

use crate::graph::NodeIdx;
use crate::passes::{GraphPass, PassContext, PassStats};

pub struct DerivedEdgesPass;

impl GraphPass for DerivedEdgesPass {
    fn name(&self) -> &'static str {
        "5.9_derived_edges"
    }

    fn run(&self, ctx: &mut PassContext<'_>) -> PassStats {
        let mut stats = PassStats::default();
        let mut to_add: Vec<(NodeIdx, NodeIdx, RelationshipKind)> = Vec::new();

        for nidx in ctx.graph.alive_nodes() {
            for e in ctx.graph.out_edges(nidx) {
                match e.kind {
                    RelationshipKind::Implements => {
                        to_add.push((e.to, e.from, RelationshipKind::ImplementedBy));
                    }
                    RelationshipKind::QueriesDb => {
                        to_add.push((e.to, e.from, RelationshipKind::QueriedBy));
                    }
                    RelationshipKind::PublishesTo => {
                        to_add.push((e.to, e.from, RelationshipKind::PublishedBy));
                    }
                    RelationshipKind::SubscribesTo => {
                        to_add.push((e.to, e.from, RelationshipKind::SubscribedBy));
                    }
                    RelationshipKind::Calls | RelationshipKind::CallsEndpoint => {
                        if e.kind == RelationshipKind::Calls {
                            to_add.push((e.to, e.from, RelationshipKind::CalledBy));
                        }
                        if let (Some(src_p), Some(dst_p)) =
                            (ctx.graph.owner_project(e.from), ctx.graph.owner_project(e.to))
                            && src_p != dst_p
                            && ctx.graph.node(src_p).kind() == NodeKind::Project
                            && ctx.graph.node(dst_p).kind() == NodeKind::Project
                        {
                            to_add.push((src_p, dst_p, RelationshipKind::DependsOn));
                        }
                    }
                    _ => {}
                }
            }
        }

        for (from, to, kind) in to_add {
            if ctx.graph.add_edge(from, to, kind, EdgeData::None).is_some() {
                stats.edges_added += 1;
            }
        }

        stats
    }
}
