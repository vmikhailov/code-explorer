//! Stage 5.9: Materializes canonical inverse & cross-project derived edges.

use ce_ontology::{EdgeData, NodeKind, RelationshipKind};
use rustc_hash::{FxHashMap, FxHashSet};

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

        // Map `Project` -> its semantic role node (`Service`, `Worker`, `App`, `Library`, `CliTool`, `TestSuite`).
        let mut proj_to_role: FxHashMap<NodeIdx, NodeIdx> = FxHashMap::default();
        for nidx in ctx.graph.alive_nodes() {
            let k = ctx.graph.node(nidx).kind();
            if matches!(
                k,
                NodeKind::Service
                    | NodeKind::Worker
                    | NodeKind::App
                    | NodeKind::Library
                    | NodeKind::CliTool
                    | NodeKind::TestSuite
            ) {
                for e in ctx.graph.out_edges(nidx) {
                    if e.kind == RelationshipKind::BelongsTo
                        && ctx.graph.node(e.to).kind() == NodeKind::Project
                    {
                        proj_to_role.insert(e.to, nidx);
                    }
                }
            }
        }

        let push_proj_edge = |list: &mut Vec<(NodeIdx, NodeIdx, RelationshipKind)>,
                                  src_proj: NodeIdx,
                                  dst_proj: NodeIdx,
                                  kind: RelationshipKind| {
            if src_proj == dst_proj {
                return;
            }
            list.push((src_proj, dst_proj, kind));
            if let (Some(&src_role), Some(&dst_role)) =
                (proj_to_role.get(&src_proj), proj_to_role.get(&dst_proj))
                && src_role != dst_role
            {
                list.push((src_role, dst_role, kind));
            }
        };

        // 0. Canonical `Role -[:IMPLEMENTED_BY]-> Project` alongside `BELONGS_TO`.
        for (&proj_idx, &role_idx) in &proj_to_role {
            to_add.push((role_idx, proj_idx, RelationshipKind::ImplementedBy));
        }

        // 1. Canonical inverse edges + L4->L5 Workload (`Service`/`Worker`/`App`/`CliTool`) roll-ups.
        for nidx in ctx.graph.alive_nodes() {
            let src_kind = ctx.graph.node(nidx).kind();
            let src_role_opt = if src_kind == NodeKind::Project {
                proj_to_role.get(&nidx).copied()
            } else {
                ctx.graph
                    .owner_project(nidx)
                    .and_then(|p| proj_to_role.get(&p).copied())
            };

            if src_kind == NodeKind::Endpoint
                && let Some(role_idx) = src_role_opt
            {
                to_add.push((role_idx, nidx, RelationshipKind::Exposes));
            }

            for e in ctx.graph.out_edges(nidx) {
                let dst_kind = ctx.graph.node(e.to).kind();
                match e.kind {
                    RelationshipKind::Implements => {
                        to_add.push((e.to, e.from, RelationshipKind::ImplementedBy));
                    }
                    RelationshipKind::PublishesTo | RelationshipKind::Publishes => {
                        if e.kind == RelationshipKind::PublishesTo {
                            to_add.push((e.to, e.from, RelationshipKind::PublishedBy));
                        }
                        if dst_kind == NodeKind::Topic
                            && let Some(role_idx) = src_role_opt
                        {
                            to_add.push((role_idx, e.to, RelationshipKind::PublishesTo));
                        }
                    }
                    RelationshipKind::SubscribesTo | RelationshipKind::Consumes => {
                        if e.kind == RelationshipKind::SubscribesTo {
                            to_add.push((e.to, e.from, RelationshipKind::SubscribedBy));
                        }
                        if dst_kind == NodeKind::Topic
                            && let Some(role_idx) = src_role_opt
                        {
                            to_add.push((role_idx, e.to, RelationshipKind::SubscribesTo));
                        }
                    }
                    RelationshipKind::Owns
                        if src_kind == NodeKind::Project && dst_kind == NodeKind::Table =>
                    {
                        if let Some(role_idx) = src_role_opt {
                            to_add.push((role_idx, e.to, RelationshipKind::Owns));
                        }
                    }
                    RelationshipKind::UsesDb
                        if src_kind == NodeKind::Project && dst_kind == NodeKind::Database =>
                    {
                        if let Some(role_idx) = src_role_opt {
                            to_add.push((role_idx, e.to, RelationshipKind::UsesDb));
                        }
                    }
                    RelationshipKind::ServiceCall if dst_kind == NodeKind::ExternalService => {
                        if src_kind == NodeKind::Function {
                            to_add.push((e.to, e.from, RelationshipKind::CalledBy));
                        }
                        if let Some(role_idx) = src_role_opt {
                            to_add.push((role_idx, e.to, RelationshipKind::ServiceCall));
                        }
                    }
                    RelationshipKind::CallsEndpoint => {
                        if let (Some(sp), Some(dp)) =
                            (ctx.graph.owner_project(e.from), ctx.graph.owner_project(e.to))
                        {
                            push_proj_edge(&mut to_add, sp, dp, RelationshipKind::ServiceCall);
                        }
                    }
                    RelationshipKind::DependsOn
                        if src_kind == NodeKind::Project && dst_kind == NodeKind::Project =>
                    {
                        if let (Some(&sr), Some(&dr)) =
                            (proj_to_role.get(&e.from), proj_to_role.get(&e.to))
                            && sr != dr
                        {
                            to_add.push((sr, dr, RelationshipKind::DependsOn));
                        }
                    }
                    _ => {}
                }
            }
        }

        // 2. Roll up cross-project pub/sub messaging (`Publisher -> Topic <- Subscriber`) into `ServiceCall`.
        for tidx in ctx.graph.collect_kind(NodeKind::Topic) {
            let mut publishers: FxHashSet<NodeIdx> = FxHashSet::default();
            let mut consumers: FxHashSet<NodeIdx> = FxHashSet::default();
            for e in ctx.graph.in_edges(tidx) {
                let owner = if ctx.graph.node(e.from).kind() == NodeKind::Project {
                    Some(e.from)
                } else {
                    ctx.graph.owner_project(e.from)
                };
                let Some(pidx) = owner else {
                    continue;
                };
                match e.kind {
                    RelationshipKind::Publishes | RelationshipKind::PublishesTo => {
                        publishers.insert(pidx);
                    }
                    RelationshipKind::Consumes
                    | RelationshipKind::Subscribes
                    | RelationshipKind::SubscribesTo => {
                        consumers.insert(pidx);
                    }
                    _ => {}
                }
            }
            for &pub_p in &publishers {
                for &sub_p in &consumers {
                    push_proj_edge(&mut to_add, pub_p, sub_p, RelationshipKind::ServiceCall);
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
