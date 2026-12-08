//! Stage 5.7: Cycle-safe call-graph propagation of `caller_loop_depth` and `effective_loop_depth`.

use ce_ontology::{NodeData, NodeKind, RelationshipKind};
use rustc_hash::FxHashMap;

use crate::graph::NodeIdx;
use crate::passes::{GraphPass, PassContext, PassStats};

/// Caps loop propagation to guard against recursive cycles inflating depth unboundedly.
const MAX_LOOP_DEPTH_CAP: u16 = 8;

pub struct ComplexityPass;

impl GraphPass for ComplexityPass {
    fn name(&self) -> &'static str {
        "5.7_complexity"
    }

    fn run(&self, ctx: &mut PassContext<'_>) -> PassStats {
        let fns = ctx.graph.collect_kind(NodeKind::Function);
        if fns.is_empty() {
            return PassStats::default();
        }

        let mut local_depth: FxHashMap<NodeIdx, u16> = FxHashMap::default();
        let mut caller_depth: FxHashMap<NodeIdx, u16> = FxHashMap::default();
        let mut call_edges: Vec<(NodeIdx, NodeIdx)> = Vec::new();

        for &fidx in &fns {
            let local = ctx
                .scratch
                .fn_hints
                .get(&fidx)
                .map(|h| h.local_max_loop_depth)
                .unwrap_or(0);
            local_depth.insert(fidx, local);
            caller_depth.insert(fidx, 0);

            for e in ctx.graph.out_edges(fidx) {
                if e.kind == RelationshipKind::Calls
                    && e.to != fidx
                    && ctx.graph.node(e.to).kind() == NodeKind::Function
                {
                    call_edges.push((fidx, e.to));
                }
            }
        }

        // Fixed-point relaxation along `caller -> callee`.
        for _ in 0..MAX_LOOP_DEPTH_CAP {
            let mut changed = false;
            for &(caller, callee) in &call_edges {
                let c_local = local_depth.get(&caller).copied().unwrap_or(0);
                let c_in = caller_depth.get(&caller).copied().unwrap_or(0);
                let propagated = c_local.saturating_add(c_in).min(MAX_LOOP_DEPTH_CAP);
                if propagated == 0 {
                    continue;
                }
                let entry = caller_depth.entry(callee).or_insert(0);
                if propagated > *entry {
                    *entry = propagated;
                    changed = true;
                }
            }
            if !changed {
                break;
            }
        }

        for &fidx in &fns {
            let local = local_depth.get(&fidx).copied().unwrap_or(0);
            let incoming = caller_depth.get(&fidx).copied().unwrap_or(0);
            let eff = local.saturating_add(incoming).min(MAX_LOOP_DEPTH_CAP);
            if let NodeData::Function(fp) = ctx.graph.data_mut(fidx) {
                fp.caller_loop_depth = incoming;
                fp.effective_loop_depth = fp.effective_loop_depth.max(eff);
            }
        }

        PassStats::default()
    }
}
