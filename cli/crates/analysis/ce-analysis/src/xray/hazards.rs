//! Multi-Hop Loop/Lock I/O Hazards (`Loop | Lock -> CALLS*2..6 -> DB | ExternalService`)
//! and Co-Mutation Split-Brain Table Anomalies.

use std::collections::VecDeque;

use ce_ontology::ScopeKind;
use ce_storage::XrayGraphSnapshot;
use rustc_hash::{FxHashMap, FxHashSet};
use serde::{Deserialize, Serialize};

use super::strata::WorkspaceStrata;

/// A loop or lock scope whose outgoing call reaches a database query or external network service
/// through 2..=6 inter-procedural hops (invisible to single-file AST linters).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TransitiveLoopLockHazard {
    pub trigger_kind: String,
    pub caller_function: String,
    pub caller_file: String,
    pub call_line: u32,
    pub loop_depth: u8,
    pub hop_count: usize,
    pub cross_module_hops: usize,
    pub sink_kind: String,
    pub sink_target: String,
    /// Ordered call chain `["caller (file:line)", "hop1 (file)", ..., "sink_fn (file)"]`.
    pub call_chain: Vec<String>,
}

/// Two tables that are almost always mutated together (`>= 85%` co-write probability across `>= 4`
/// writers), except for 1-2 functions that write the primary table without updating its companion.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CoMutationAnomaly {
    pub primary_table: String,
    pub companion_table: String,
    pub shared_writers: usize,
    pub primary_total_writers: usize,
    pub co_write_ratio: f64,
    pub missing_companion_writers: Vec<CoMutationOutlier>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CoMutationOutlier {
    pub function_name: String,
    pub file_path: String,
    pub line: u32,
}

fn format_fn_loc(snap: &XrayGraphSnapshot, fn_idx: u32, line_override: Option<u32>) -> String {
    let f = &snap.functions[fn_idx as usize];
    let path = f
        .file_idx
        .map(|fi| snap.files[fi as usize].path.as_str())
        .unwrap_or("<unknown>");
    let ln = line_override.unwrap_or(f.start_line);
    if ln > 0 {
        format!("{} ({path}:{ln})", f.name)
    } else {
        format!("{} ({path})", f.name)
    }
}

/// Finds multi-hop (`2..=6` call hops) paths from loop or lock scopes into un-cached DB/external sinks.
pub fn detect_loop_lock_io_hazards(
    snap: &XrayGraphSnapshot,
    strata: &WorkspaceStrata,
    limit: usize,
) -> Vec<TransitiveLoopLockHazard> {
    let fn_count = snap.functions.len();
    if fn_count == 0 {
        return Vec::new();
    }

    let cache_set: FxHashSet<u32> = snap.cache_fns.iter().copied().collect();

    // Label each direct sink function with its most specific `(sink_kind, sink_target)`.
    let mut direct_sink: FxHashMap<u32, (&'static str, String)> = FxHashMap::default();
    for &db_fn in &snap.db_query_fns {
        direct_sink.entry(db_fn).or_insert(("Database", "SQL query".to_owned()));
    }
    for acc in &snap.table_accesses {
        let tbl_name = &snap.tables[acc.table_idx as usize].name;
        let label = if acc.is_write {
            format!("Table:{tbl_name} [WRITE]")
        } else {
            format!("Table:{tbl_name} [READ]")
        };
        direct_sink.insert(acc.fn_idx, ("SQL Table", label));
    }
    for &(fn_idx, ext_idx) in &snap.external_calls {
        let ext_name = &snap.external_services[ext_idx as usize].name;
        direct_sink
            .entry(fn_idx)
            .or_insert(("ExternalService", ext_name.clone()));
    }

    if direct_sink.is_empty() {
        return Vec::new();
    }

    // Build reverse call graph over production non-cached functions (including polymorphic bridges).
    let is_eligible_fn = |fidx: u32| -> bool {
        let fn_row = &snap.functions[fidx as usize];
        if fn_row.is_test || cache_set.contains(&fidx) {
            return false;
        }
        !fn_row
            .file_idx
            .is_some_and(|fi| snap.files[fi as usize].is_test || snap.files[fi as usize].is_generated)
    };

    let mut rev_adj: Vec<Vec<u32>> = vec![Vec::new(); fn_count];
    for call in &snap.fn_calls {
        if call.from_fn != call.to_fn
            && is_eligible_fn(call.from_fn)
            && is_eligible_fn(call.to_fn)
        {
            rev_adj[call.to_fn as usize].push(call.from_fn);
        }
    }
    // If `impl_fn` implements `contract_fn`, calls to `contract_fn` may dispatch to `impl_fn`,
    // so in reverse reachability `impl_fn` reaches backwards into `contract_fn`.
    for &(impl_fn, contract_fn) in &snap.fn_implements {
        if impl_fn != contract_fn && is_eligible_fn(impl_fn) && is_eligible_fn(contract_fn) {
            rev_adj[impl_fn as usize].push(contract_fn);
        }
    }
    for nbrs in &mut rev_adj {
        nbrs.sort_unstable();
        nbrs.dedup();
    }

    // Multi-source reverse BFS from all direct sinks up to depth 5 (`next_hop` toward sink).
    const MAX_SUFFIX_HOPS: u8 = 5;
    let mut dist = vec![u8::MAX; fn_count];
    let mut next_toward_sink = vec![u32::MAX; fn_count];
    let mut root_sink = vec![u32::MAX; fn_count];
    let mut queue: VecDeque<u32> = VecDeque::new();

    let mut sink_indices: Vec<u32> = direct_sink.keys().copied().filter(|&f| is_eligible_fn(f)).collect();
    sink_indices.sort_unstable();
    for s in sink_indices {
        dist[s as usize] = 0;
        next_toward_sink[s as usize] = s;
        root_sink[s as usize] = s;
        queue.push_back(s);
    }

    while let Some(curr) = queue.pop_front() {
        let d = dist[curr as usize];
        if d >= MAX_SUFFIX_HOPS {
            continue;
        }
        let rs = root_sink[curr as usize];
        for &pred in &rev_adj[curr as usize] {
            if dist[pred as usize] == u8::MAX {
                dist[pred as usize] = d + 1;
                next_toward_sink[pred as usize] = curr;
                root_sink[pred as usize] = rs;
                queue.push_back(pred);
            }
        }
    }

    // Index `ScopeKind::Lock` line spans per file so any call inside a lock span is flagged too.
    let mut lock_spans_by_file: FxHashMap<u32, Vec<(u32, u32)>> = FxHashMap::default();
    for sc in &snap.scopes {
        if sc.kind == ScopeKind::Lock && sc.end_line >= sc.start_line {
            lock_spans_by_file
                .entry(sc.file_idx)
                .or_default()
                .push((sc.start_line, sc.end_line));
        }
    }

    // Scan loop/lock call edges whose callee reaches a sink in >= 1 extra hops (`total_hops >= 2`).
    let mut best_per_caller_sink: FxHashMap<(u32, u32), TransitiveLoopLockHazard> =
        FxHashMap::default();

    for call in &snap.fn_calls {
        if call.from_fn == call.to_fn || !is_eligible_fn(call.from_fn) {
            continue;
        }
        let suffix_d = dist[call.to_fn as usize];
        // Require `suffix_d >= 1` (`total_hops = suffix_d + 1 >= 2`) so we report genuinely
        // multi-hop inter-procedural hazards that single-function linters cannot see.
        if suffix_d == u8::MAX || suffix_d == 0 {
            continue;
        }

        let caller = &snap.functions[call.from_fn as usize];
        let in_lock = caller.file_idx.is_some_and(|fi| {
            call.line > 0
                && lock_spans_by_file
                    .get(&fi)
                    .is_some_and(|spans| spans.iter().any(|&(s, e)| call.line >= s && call.line <= e))
        });

        if !call.in_loop && !in_lock {
            continue;
        }

        let sink_fn = root_sink[call.to_fn as usize];
        let Some(&(sink_kind, ref sink_target)) = direct_sink.get(&sink_fn) else {
            continue;
        };

        // Reconstruct shortest chain `caller -> to_fn -> ... -> sink_fn`
        let mut chain_fns: Vec<u32> = Vec::with_capacity(suffix_d as usize + 2);
        chain_fns.push(call.from_fn);
        let mut cur = call.to_fn;
        for _ in 0..=suffix_d {
            chain_fns.push(cur);
            if cur == sink_fn {
                break;
            }
            cur = next_toward_sink[cur as usize];
            if cur == u32::MAX {
                break;
            }
        }

        let mut cross_mod = 0usize;
        for win in chain_fns.windows(2) {
            if let (Some(fa), Some(fb)) = (
                snap.functions[win[0] as usize].file_idx,
                snap.functions[win[1] as usize].file_idx,
            ) && strata.fine_of_file[fa as usize] != strata.fine_of_file[fb as usize]
            {
                cross_mod += 1;
            }
        }
        // Require at least one cross-file hop so purely intra-file helpers don't crowd out real cross-module hazards.
        let crosses_files = chain_fns.windows(2).any(|w| {
            snap.functions[w[0] as usize].file_idx != snap.functions[w[1] as usize].file_idx
        });
        if !crosses_files {
            continue;
        }

        let mut call_chain = Vec::with_capacity(chain_fns.len());
        for (i, &fidx) in chain_fns.iter().enumerate() {
            let ln = if i == 0 && call.line > 0 {
                Some(call.line)
            } else {
                None
            };
            call_chain.push(format_fn_loc(snap, fidx, ln));
        }

        let trigger_kind = if in_lock && call.in_loop {
            "Lock+Loop".to_owned()
        } else if in_lock {
            "Lock".to_owned()
        } else {
            "Loop".to_owned()
        };
        let caller_file = caller
            .file_idx
            .map(|fi| snap.files[fi as usize].path.clone())
            .unwrap_or_default();
        let hop_count = chain_fns.len().saturating_sub(1);
        let eff_depth = call.loop_depth.max(u8::from(call.in_loop));

        let cand = TransitiveLoopLockHazard {
            trigger_kind,
            caller_function: caller.name.clone(),
            caller_file,
            call_line: if call.line > 0 { call.line } else { caller.start_line },
            loop_depth: eff_depth,
            hop_count,
            cross_module_hops: cross_mod,
            sink_kind: sink_kind.to_owned(),
            sink_target: sink_target.clone(),
            call_chain,
        };

        let key = (call.from_fn, sink_fn);
        let replace = best_per_caller_sink
            .get(&key)
            .is_none_or(|prev| cand.hop_count < prev.hop_count);
        if replace {
            best_per_caller_sink.insert(key, cand);
        }
    }

    let mut hazards: Vec<TransitiveLoopLockHazard> = best_per_caller_sink.into_values().collect();
    hazards.sort_by(|a, b| {
        let a_lock = a.trigger_kind != "Loop";
        let b_lock = b.trigger_kind != "Loop";
        b_lock
            .cmp(&a_lock)
            .then_with(|| b.cross_module_hops.cmp(&a.cross_module_hops))
            .then_with(|| b.loop_depth.cmp(&a.loop_depth))
            .then_with(|| b.hop_count.cmp(&a.hop_count))
            .then_with(|| a.caller_file.cmp(&b.caller_file))
    });
    hazards.truncate(limit);
    hazards
}

/// Detects paired database tables that are mutated together across >= 85% of write cones, except
/// for 1-2 outlier handlers/functions that write `primary_table` without `companion_table`.
pub fn detect_co_mutation_anomalies(
    snap: &XrayGraphSnapshot,
    limit: usize,
) -> Vec<CoMutationAnomaly> {
    if snap.tables.len() < 2 {
        return Vec::new();
    }

    // 1. Direct table writes per production function, expanded 1 call hop upward so service/handler
    //    functions delegating to single-table helper methods form complete 2-hop write cones.
    let mut direct_writes: FxHashMap<u32, FxHashSet<u32>> = FxHashMap::default();
    for acc in &snap.table_accesses {
        if !acc.is_write {
            continue;
        }
        let fn_row = &snap.functions[acc.fn_idx as usize];
        if fn_row.is_test {
            continue;
        }
        if fn_row
            .file_idx
            .is_some_and(|fi| snap.files[fi as usize].is_test || snap.files[fi as usize].is_generated)
        {
            continue;
        }
        direct_writes
            .entry(acc.fn_idx)
            .or_default()
            .insert(acc.table_idx);
    }

    if direct_writes.is_empty() {
        return Vec::new();
    }

    let mut write_cone = direct_writes.clone();
    let mut called_writers: FxHashSet<u32> = FxHashSet::default();
    for call in &snap.fn_calls {
        if call.from_fn == call.to_fn {
            continue;
        }
        let caller = &snap.functions[call.from_fn as usize];
        if caller.is_test
            || caller
                .file_idx
                .is_some_and(|fi| snap.files[fi as usize].is_test || snap.files[fi as usize].is_generated)
        {
            continue;
        }
        if let Some(callee_tbls) = direct_writes.get(&call.to_fn) {
            called_writers.insert(call.to_fn);
            let slot = write_cone.entry(call.from_fn).or_default();
            for &t in callee_tbls {
                slot.insert(t);
            }
        }
    }

    // Keep root/orchestrator write cones (exclude pure single-table leaf DAO helpers that are
    // already folded into caller cones so leaf helpers aren't misreported as missing writes).
    let mut writers_of_table: FxHashMap<u32, FxHashSet<u32>> = FxHashMap::default();
    for (fn_idx, tbls) in &write_cone {
        if tbls.len() == 1 && called_writers.contains(fn_idx) {
            continue;
        }
        for &t in tbls {
            writers_of_table.entry(t).or_default().insert(*fn_idx);
        }
    }

    let active_tables: Vec<u32> = writers_of_table
        .iter()
        .filter(|(_, w)| w.len() >= 5)
        .map(|(&t, _)| t)
        .collect();

    let mut anomalies = Vec::new();
    for &t1 in &active_tables {
        let Some(w1) = writers_of_table.get(&t1) else {
            continue;
        };
        for &t2 in &active_tables {
            if t1 == t2 {
                continue;
            }
            let Some(w2) = writers_of_table.get(&t2) else {
                continue;
            };
            let shared = w1.intersection(w2).count();
            if shared < 4 {
                continue;
            }
            let missing_cnt = w1.len().saturating_sub(shared);
            if missing_cnt == 0 || missing_cnt > 2 {
                continue;
            }
            let ratio = shared as f64 / w1.len() as f64;
            if ratio < 0.85 {
                continue;
            }

            let mut outliers = Vec::new();
            for &fn_idx in w1.difference(w2) {
                let fn_row = &snap.functions[fn_idx as usize];
                let fp = fn_row
                    .file_idx
                    .map(|fi| snap.files[fi as usize].path.clone())
                    .unwrap_or_default();
                outliers.push(CoMutationOutlier {
                    function_name: fn_row.name.clone(),
                    file_path: fp,
                    line: fn_row.start_line,
                });
            }
            outliers.sort_by(|a, b| a.file_path.cmp(&b.file_path).then_with(|| a.line.cmp(&b.line)));

            anomalies.push(CoMutationAnomaly {
                primary_table: snap.tables[t1 as usize].name.clone(),
                companion_table: snap.tables[t2 as usize].name.clone(),
                shared_writers: shared,
                primary_total_writers: w1.len(),
                co_write_ratio: ratio,
                missing_companion_writers: outliers,
            });
        }
    }

    anomalies.sort_by(|a, b| {
        b.shared_writers
            .cmp(&a.shared_writers)
            .then_with(|| a.primary_table.cmp(&b.primary_table))
            .then_with(|| a.companion_table.cmp(&b.companion_table))
    });
    anomalies.truncate(limit);
    anomalies
}
