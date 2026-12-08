//! Stage 5.2: Workspace constant & UAST `config_kv` folding into unresolved `call_slices`.

use ce_ontology::{NodeData, NodeKind};
use rustc_hash::FxHashMap;

use crate::graph::NodeIdx;
use crate::passes::{GraphPass, PassContext, PassStats};

pub struct ConstantsPass;

impl GraphPass for ConstantsPass {
    fn name(&self) -> &'static str {
        "5.2_constants"
    }

    fn run(&self, ctx: &mut PassContext<'_>) -> PassStats {
        let mut stats = PassStats::default();
        if ctx.scratch.const_tables.is_empty() && ctx.scratch.config_kv.is_empty() {
            return stats;
        }

        // Exported workspace-wide unique constants (`name -> Some(value)`, `None` if ambiguous).
        let mut global_consts: FxHashMap<String, Option<String>> = FxHashMap::default();
        for entries in ctx.scratch.const_tables.values() {
            for e in entries {
                if !e.is_exported {
                    continue;
                }
                match global_consts.get_mut(&e.name) {
                    None => {
                        global_consts.insert(e.name.clone(), Some(e.value.clone()));
                    }
                    Some(slot) if slot.as_deref() != Some(e.value.as_str()) => {
                        *slot = None;
                    }
                    _ => {}
                }
            }
        }

        // Project-scoped and global config key-value index (`key_low -> value`).
        let mut config_by_key: FxHashMap<String, String> = FxHashMap::default();
        for entries in ctx.scratch.config_kv.values() {
            for e in entries {
                config_by_key
                    .entry(e.key.to_ascii_lowercase())
                    .or_insert_with(|| e.value.clone());
                if let Some(tail) = e.key.rsplit(['.', ':']).next() {
                    config_by_key
                        .entry(tail.to_ascii_lowercase())
                        .or_insert_with(|| e.value.clone());
                }
            }
        }

        // Build per-file local constant lookup for fast resolution.
        let mut local_lookup: FxHashMap<(NodeIdx, &str), &str> = FxHashMap::default();
        for (&fidx, entries) in &ctx.scratch.const_tables {
            for e in entries {
                local_lookup.insert((fidx, e.name.as_str()), e.value.as_str());
            }
        }

        // Fold unresolved `call_slices`.
        let mut resolved_updates: Vec<(usize, String)> = Vec::new();
        for (i, cs) in ctx.scratch.call_slices.iter().enumerate() {
            if cs.resolved_value.is_some() {
                continue;
            }
            let raw = cs.raw_expr.trim();
            if raw.is_empty() {
                continue;
            }
            let ident = raw.rsplit(['.', ':']).next().unwrap_or(raw).trim();
            let owner_file = ctx.graph.owner_file(cs.caller);

            let folded = owner_file
                .and_then(|f| local_lookup.get(&(f, ident)).copied().map(str::to_owned))
                .or_else(|| global_consts.get(ident).and_then(Clone::clone))
                .or_else(|| config_by_key.get(&raw.to_ascii_lowercase()).cloned());
            if let Some(val) = folded {
                resolved_updates.push((i, val));
            }
        }

        for (i, val) in resolved_updates {
            ctx.scratch.call_slices[i].resolved_value = Some(val);
            stats.refs_resolved += 1;
        }

        // Fold simple constant target placeholders on `ExternalService` nodes.
        let ext_nodes = ctx.graph.collect_kind(NodeKind::ExternalService);
        for idx in ext_nodes {
            let folded = if let NodeData::ExternalService(es) = ctx.graph.data(idx) {
                let t = es.target.trim();
                if !t.starts_with("http://") && !t.starts_with("https://") && !t.starts_with('/') {
                    global_consts
                        .get(t)
                        .and_then(Clone::clone)
                        .or_else(|| config_by_key.get(&t.to_ascii_lowercase()).cloned())
                } else {
                    None
                }
            } else {
                None
            };
            if let Some(val) = folded
                && let NodeData::ExternalService(es) = ctx.graph.data_mut(idx)
            {
                es.target = val;
            }
        }

        stats
    }
}
