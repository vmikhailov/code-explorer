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

        // 1. Canonical inverse edges + project-level roll-ups of `CallsEndpoint` & `Project -[:DEPENDS_ON]-> Project`.
        for nidx in ctx.graph.alive_nodes() {
            let src_kind = ctx.graph.node(nidx).kind();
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
                    RelationshipKind::Calls => {
                        to_add.push((e.to, e.from, RelationshipKind::CalledBy));
                    }
                    RelationshipKind::CallsEndpoint => {
                        if let (Some(sp), Some(dp)) =
                            (ctx.graph.owner_project(e.from), ctx.graph.owner_project(e.to))
                        {
                            push_proj_edge(&mut to_add, sp, dp, RelationshipKind::ServiceCall);
                        }
                    }
                    RelationshipKind::DependsOn
                        if src_kind == NodeKind::Project
                            && ctx.graph.node(e.to).kind() == NodeKind::Project =>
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

        // 3. Roll up shared `Table` data coupling (`Writer/Owner -> Table <- Reader/Writer`) into `DependsOn`.
        for tbl_idx in ctx.graph.collect_kind(NodeKind::Table) {
            let mut writers: FxHashSet<NodeIdx> = FxHashSet::default();
            let mut readers: FxHashSet<NodeIdx> = FxHashSet::default();
            for e in ctx.graph.in_edges(tbl_idx) {
                let owner = if ctx.graph.node(e.from).kind() == NodeKind::Project {
                    Some(e.from)
                } else {
                    ctx.graph.owner_project(e.from)
                };
                let Some(pidx) = owner else {
                    continue;
                };
                match e.kind {
                    RelationshipKind::WritesTo
                    | RelationshipKind::Owns
                    | RelationshipKind::PersistedIn => {
                        writers.insert(pidx);
                    }
                    RelationshipKind::ReadsFrom => {
                        readers.insert(pidx);
                    }
                    _ => {}
                }
            }
            // Only couple small bounded sets of services sharing a table (avoid ultra-generic tables).
            if writers.len() + readers.len() <= 8 {
                for &r in &readers {
                    for &w in &writers {
                        push_proj_edge(&mut to_add, r, w, RelationshipKind::DependsOn);
                    }
                }
                if writers.len() >= 2 && writers.len() <= 5 {
                    let wlist: Vec<NodeIdx> = writers.into_iter().collect();
                    for i in 0..wlist.len() {
                        for j in (i + 1)..wlist.len() {
                            push_proj_edge(&mut to_add, wlist[i], wlist[j], RelationshipKind::DependsOn);
                        }
                    }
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
