//! Stage 5.4: Inter-procedural call-argument propagation across resolved `Calls` edges.

use ce_ontology::RelationshipKind;
use rustc_hash::FxHashMap;

use crate::graph::NodeIdx;
use crate::passes::{GraphPass, PassContext, PassStats};

const MAX_PROPAGATION_ROUNDS: usize = 4;

pub struct ArgPropagationPass;

impl GraphPass for ArgPropagationPass {
    fn name(&self) -> &'static str {
        "5.4_arg_propagation"
    }

    fn run(&self, ctx: &mut PassContext<'_>) -> PassStats {
        let mut stats = PassStats::default();
        if ctx.scratch.fn_params.is_empty() || ctx.scratch.call_slices.is_empty() {
            return stats;
        }

        // `(fn_idx, position) -> param_name`.
        let mut param_names: FxHashMap<(NodeIdx, u16), String> = FxHashMap::default();
        for fp in &ctx.scratch.fn_params {
            param_names.insert((fp.function, fp.position), fp.name.clone());
        }

        // `(caller, callee_short_name) -> Vec<callee_idx>` from resolved `Calls` edges.
        let mut call_targets: FxHashMap<(NodeIdx, String), Vec<NodeIdx>> = FxHashMap::default();
        for caller in ctx.graph.alive_nodes() {
            for e in ctx.graph.out_edges(caller) {
                if e.kind == RelationshipKind::Calls {
                    let cname = ctx.graph.node(e.to).name.clone();
                    call_targets.entry((caller, cname)).or_default().push(e.to);
                }
            }
        }

        // `(callee_fn, param_name) -> unique constant value across call sites`.
        let mut param_values: FxHashMap<(NodeIdx, String), Option<String>> = FxHashMap::default();

        for _ in 0..MAX_PROPAGATION_ROUNDS {
            let mut changed = false;

            for cs in &ctx.scratch.call_slices {
                let Some(ref val) = cs.resolved_value else {
                    continue;
                };
                let Some(callees) = call_targets.get(&(cs.caller, cs.callee_name.clone())) else {
                    continue;
                };
                for &callee in callees {
                    let Some(pname) = param_names.get(&(callee, cs.arg_index)) else {
                        continue;
                    };
                    let key = (callee, pname.clone());
                    match param_values.get_mut(&key) {
                        None => {
                            param_values.insert(key, Some(val.clone()));
                            changed = true;
                        }
                        Some(slot) if slot.as_deref() != Some(val.as_str()) => {
                            *slot = None;
                        }
                        _ => {}
                    }
                }
            }

            for cs in &mut ctx.scratch.call_slices {
                if cs.resolved_value.is_some() {
                    continue;
                }
                let raw = cs.raw_expr.trim();
                if let Some(Some(val)) = param_values.get(&(cs.caller, raw.to_owned())) {
                    cs.resolved_value = Some(val.clone());
                    stats.refs_resolved += 1;
                    changed = true;
                }
            }

            if !changed {
                break;
            }
        }

        stats
    }
}
