//! Cyclic Tangle Surgery: iterative Tarjan SCC, Eades-Lin-Szymanski greedy Minimum Feedback
//! Arc Set (FAS), and highest-impact surgical cut-edge identification.

use std::collections::BTreeSet;

use ce_storage::XrayGraphSnapshot;
use rustc_hash::{FxHashMap, FxHashSet};
use serde::{Deserialize, Serialize};

use super::strata::WorkspaceStrata;

/// Summary of a multi-file Strongly Connected Component (cyclic dependency tangle) and
/// the minimal surgical imports whose removal breaks or fractures the tangle.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CyclicTangle {
    pub file_count: usize,
    pub total_loc: u64,
    pub internal_edges: usize,
    /// Distinct modules trapped inside this cyclic rebuild cluster.
    pub modules_spanned: Vec<String>,
    /// Approximate Minimum Feedback Arc Set size needed to make the entire SCC acyclic.
    pub feedback_arc_count: usize,
    /// Top surgical edges to cut first (ranked by largest-sub-SCC reduction and cross-module span).
    pub surgical_cuts: Vec<SurgicalCutEdge>,
    /// Representative hub files inside the SCC (highest `min(in_deg, out_deg)` within the SCC).
    pub hub_files: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SurgicalCutEdge {
    pub from_file: String,
    pub to_file: String,
    pub crosses_modules: bool,
    /// Largest remaining SCC size if this single edge is severed.
    pub largest_scc_after_cut: usize,
    /// Number of files freed from the main cyclic core by severing this single edge.
    pub files_freed: usize,
}

/// Overview of all cyclic dependencies across the production file graph.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct TangleAnalysis {
    pub total_cyclic_files: usize,
    pub two_file_mutual_pairs: usize,
    pub multi_file_scc_count: usize,
    pub tangles: Vec<CyclicTangle>,
}

/// Iterative Tarjan's Strongly Connected Components over `0..n` (stack-safe on 100K+ nodes).
pub fn tarjan_scc(n: usize, adj: &[Vec<u32>]) -> Vec<Vec<u32>> {
    let mut index = 0u32;
    let mut indices = vec![u32::MAX; n];
    let mut lowlink = vec![0u32; n];
    let mut on_stack = vec![false; n];
    let mut tarjan_stack: Vec<u32> = Vec::new();
    let mut call_stack: Vec<(u32, usize)> = Vec::new();
    let mut sccs: Vec<Vec<u32>> = Vec::new();

    for start in 0..n {
        if indices[start] != u32::MAX {
            continue;
        }
        indices[start] = index;
        lowlink[start] = index;
        index += 1;
        on_stack[start] = true;
        tarjan_stack.push(start as u32);
        call_stack.push((start as u32, 0));

        while let Some((v, next_i)) = call_stack.last_mut() {
            let v_usize = *v as usize;
            let neighbors = &adj[v_usize];
            if *next_i < neighbors.len() {
                let w = neighbors[*next_i];
                *next_i += 1;
                let w_usize = w as usize;
                if indices[w_usize] == u32::MAX {
                    indices[w_usize] = index;
                    lowlink[w_usize] = index;
                    index += 1;
                    on_stack[w_usize] = true;
                    tarjan_stack.push(w);
                    call_stack.push((w, 0));
                } else if on_stack[w_usize] {
                    lowlink[v_usize] = lowlink[v_usize].min(indices[w_usize]);
                }
            } else {
                let v_done = *v;
                call_stack.pop();
                if let Some((parent, _)) = call_stack.last() {
                    let p_usize = *parent as usize;
                    lowlink[p_usize] = lowlink[p_usize].min(lowlink[v_done as usize]);
                }
                if lowlink[v_done as usize] == indices[v_done as usize] {
                    let mut comp = Vec::new();
                    while let Some(w) = tarjan_stack.pop() {
                        on_stack[w as usize] = false;
                        comp.push(w);
                        if w == v_done {
                            break;
                        }
                    }
                    sccs.push(comp);
                }
            }
        }
    }
    sccs
}

/// Eades-Lin-Szymanski greedy vertex ordering returning back-edges `(local_u, local_v)` whose
/// removal renders the induced directed graph acyclic.
fn greedy_feedback_arc_set(k: usize, out_adj: &[Vec<usize>], in_adj: &[Vec<usize>]) -> Vec<(usize, usize)> {
    let mut alive = vec![true; k];
    let mut in_deg: Vec<usize> = in_adj.iter().map(Vec::len).collect();
    let mut out_deg: Vec<usize> = out_adj.iter().map(Vec::len).collect();
    let mut s1: Vec<usize> = Vec::with_capacity(k);
    let mut s2_rev: Vec<usize> = Vec::with_capacity(k);
    let mut remaining = k;

    while remaining > 0 {
        // 1. Drain sinks (`out_deg == 0`) into `s2`
        let mut progress = true;
        while progress {
            progress = false;
            for u in 0..k {
                if alive[u] && out_deg[u] == 0 {
                    alive[u] = false;
                    remaining -= 1;
                    s2_rev.push(u);
                    for &p in &in_adj[u] {
                        if alive[p] {
                            out_deg[p] = out_deg[p].saturating_sub(1);
                        }
                    }
                    progress = true;
                }
            }
        }
        // 2. Drain sources (`in_deg == 0`) into `s1`
        progress = true;
        while progress {
            progress = false;
            for u in 0..k {
                if alive[u] && in_deg[u] == 0 {
                    alive[u] = false;
                    remaining -= 1;
                    s1.push(u);
                    for & nxt in &out_adj[u] {
                        if alive[nxt] {
                            in_deg[nxt] = in_deg[nxt].saturating_sub(1);
                        }
                    }
                    progress = true;
                }
            }
        }
        // 3. Pick alive vertex maximizing `out_deg[u] - in_deg[u]`
        if remaining > 0 {
            let mut best_u = None;
            let mut best_delta = isize::MIN;
            for u in 0..k {
                if alive[u] {
                    let delta = out_deg[u] as isize - in_deg[u] as isize;
                    if delta > best_delta {
                        best_delta = delta;
                        best_u = Some(u);
                    }
                }
            }
            if let Some(u) = best_u {
                alive[u] = false;
                remaining -= 1;
                s1.push(u);
                for &nxt in &out_adj[u] {
                    if alive[nxt] {
                        in_deg[nxt] = in_deg[nxt].saturating_sub(1);
                    }
                }
                for &p in &in_adj[u] {
                    if alive[p] {
                        out_deg[p] = out_deg[p].saturating_sub(1);
                    }
                }
            }
        }
    }

    s1.extend(s2_rev.into_iter().rev());
    let mut rank = vec![0usize; k];
    for (pos, &u) in s1.iter().enumerate() {
        rank[u] = pos;
    }

    let mut back_edges = Vec::new();
    for (u, nbrs) in out_adj.iter().enumerate() {
        for &v in nbrs {
            if rank[u] > rank[v] {
                back_edges.push((u, v));
            }
        }
    }
    back_edges
}

/// Computes largest non-trivial SCC size on `0..k` when skipping a single edge `skip_edge`.
fn largest_scc_without_edge(k: usize, out_adj: &[Vec<usize>], skip_edge: (usize, usize)) -> usize {
    let mut adj_u32: Vec<Vec<u32>> = Vec::with_capacity(k);
    for (u, nbrs) in out_adj.iter().enumerate() {
        let mut row = Vec::with_capacity(nbrs.len());
        for &v in nbrs {
            if (u, v) != skip_edge {
                row.push(v as u32);
            }
        }
        adj_u32.push(row);
    }
    let sub_sccs = tarjan_scc(k, &adj_u32);
    let max_sz = sub_sccs.iter().map(Vec::len).max().unwrap_or(0);
    if max_sz <= 1 { 1 } else { max_sz }
}

pub fn analyze_cyclic_tangles(
    snap: &XrayGraphSnapshot,
    strata: &WorkspaceStrata,
    limit: usize,
) -> TangleAnalysis {
    let n = snap.files.len();
    if n == 0 {
        return TangleAnalysis::default();
    }

    let mut adj: Vec<Vec<u32>> = vec![Vec::new(); n];
    if !snap.file_deps.is_empty() {
        for &(u, v) in &snap.file_deps {
            let fu = &snap.files[u as usize];
            let fv = &snap.files[v as usize];
            if !fu.is_test && !fv.is_test && !fu.is_generated && !fv.is_generated && u != v {
                adj[u as usize].push(v);
            }
        }
    } else {
        let mut pair_set: FxHashSet<(u32, u32)> = FxHashSet::default();
        for call in &snap.fn_calls {
            if let (Some(u), Some(v)) = (
                snap.functions[call.from_fn as usize].file_idx,
                snap.functions[call.to_fn as usize].file_idx,
            ) && u != v
            {
                let fu = &snap.files[u as usize];
                let fv = &snap.files[v as usize];
                if !fu.is_test && !fv.is_test && !fu.is_generated && !fv.is_generated
                    && pair_set.insert((u, v))
                {
                    adj[u as usize].push(v);
                }
            }
        }
    }

    // Count all direct 2-file mutual cycles `u <-> v` (`u < v`) across production files.
    let mut edge_set: FxHashSet<(u32, u32)> = FxHashSet::default();
    for (u, nbrs) in adj.iter().enumerate() {
        for &v in nbrs {
            edge_set.insert((u as u32, v));
        }
    }
    let mut two_file_mutual_pairs = 0usize;
    for &(u, v) in &edge_set {
        if u < v && edge_set.contains(&(v, u)) {
            two_file_mutual_pairs += 1;
        }
    }

    let mut sccs = tarjan_scc(n, &adj);
    sccs.retain(|c| c.len() >= 2);
    let total_cyclic_files: usize = sccs.iter().map(Vec::len).sum();
    let mut multi_sccs: Vec<Vec<u32>> = sccs.into_iter().filter(|c| c.len() >= 3).collect();
    let multi_file_scc_count = multi_sccs.len();

    multi_sccs.sort_by_key(|a| std::cmp::Reverse(a.len()));
    multi_sccs.truncate(limit);

    let mut tangles = Vec::with_capacity(multi_sccs.len());
    for mut comp in multi_sccs {
        comp.sort_unstable();
        let k = comp.len();
        let mut global_to_local: FxHashMap<u32, usize> = FxHashMap::default();
        for (li, &gi) in comp.iter().enumerate() {
            global_to_local.insert(gi, li);
        }

        let mut out_adj: Vec<Vec<usize>> = vec![Vec::new(); k];
        let mut in_adj: Vec<Vec<usize>> = vec![Vec::new(); k];
        let mut internal_edges = 0usize;
        let mut total_loc = 0u64;
        let mut mod_set: BTreeSet<String> = BTreeSet::new();

        for (li, &gi) in comp.iter().enumerate() {
            let f = &snap.files[gi as usize];
            total_loc += f.loc as u64;
            mod_set.insert(strata.fine_of_file[gi as usize].clone());
            for &nbr in &adj[gi as usize] {
                if let Some(&lnbr) = global_to_local.get(&nbr) {
                    out_adj[li].push(lnbr);
                    in_adj[lnbr].push(li);
                    internal_edges += 1;
                }
            }
        }

        let fas = greedy_feedback_arc_set(k, &out_adj, &in_adj);
        let feedback_arc_count = fas.len();

        // Evaluate candidate cut edges from FAS (plus cross-module internal edges, capped at 64
        // so giant SCCs evaluate in milliseconds).
        let mut candidates: Vec<(usize, usize)> = fas;
        for (u, nbrs) in out_adj.iter().enumerate() {
            for &v in nbrs {
                if strata.fine_of_file[comp[u] as usize] != strata.fine_of_file[comp[v] as usize] {
                    candidates.push((u, v));
                }
            }
        }
        candidates.sort_unstable();
        candidates.dedup();
        // Prioritize edges with low local parallel redundancy (`out_deg == 1 || in_deg == 1` or cross-module).
        candidates.sort_by_key(|&(u, v)| {
            let cross =
                strata.fine_of_file[comp[u] as usize] != strata.fine_of_file[comp[v] as usize];
            let bottleneck = out_adj[u].len() == 1 || in_adj[v].len() == 1;
            (!bottleneck, !cross, out_adj[u].len() + in_adj[v].len())
        });
        candidates.truncate(48);

        let eval_exact = k <= 1_500;
        let mut cuts: Vec<SurgicalCutEdge> = candidates
            .into_iter()
            .map(|(u, v)| {
                let gu = comp[u] as usize;
                let gv = comp[v] as usize;
                let crosses = strata.fine_of_file[gu] != strata.fine_of_file[gv];
                let after = if eval_exact {
                    largest_scc_without_edge(k, &out_adj, (u, v))
                } else {
                    k
                };
                SurgicalCutEdge {
                    from_file: snap.files[gu].path.clone(),
                    to_file: snap.files[gv].path.clone(),
                    crosses_modules: crosses,
                    largest_scc_after_cut: after,
                    files_freed: k.saturating_sub(after),
                }
            })
            .collect();

        cuts.sort_by(|a, b| {
            b.files_freed
                .cmp(&a.files_freed)
                .then_with(|| b.crosses_modules.cmp(&a.crosses_modules))
                .then_with(|| a.from_file.cmp(&b.from_file))
        });
        cuts.truncate(5);

        let mut hubs: Vec<(usize, usize)> = (0..k)
            .map(|u| (u, in_adj[u].len().min(out_adj[u].len()) * 100 + in_adj[u].len() + out_adj[u].len()))
            .collect();
        hubs.sort_by_key(|a| std::cmp::Reverse(a.1));
        let hub_files: Vec<String> = hubs
            .into_iter()
            .take(4)
            .map(|(u, _)| snap.files[comp[u] as usize].path.clone())
            .collect();

        tangles.push(CyclicTangle {
            file_count: k,
            total_loc,
            internal_edges,
            modules_spanned: mod_set.into_iter().collect(),
            feedback_arc_count,
            surgical_cuts: cuts,
            hub_files,
        });
    }

    TangleAnalysis {
        total_cyclic_files,
        two_file_mutual_pairs,
        multi_file_scc_count,
        tangles,
    }
}
