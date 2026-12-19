//! Leiden vs. Physical Folder Divergence ("Architectural Impostors") and Pass-Through
//! Wormhole Facades ("Linter-Bypass Relays").

use ce_storage::XrayGraphSnapshot;
use rustc_hash::{FxHashMap, FxHashSet};
use serde::{Deserialize, Serialize};

use crate::leiden::detect_leiden_communities;

use super::strata::WorkspaceStrata;

/// A file whose physical module directory disagrees sharply with its topological dependency
/// neighborhood and Leiden community (`own_module_edges <= 1`, `>= 80%` edges in one foreign module).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ArchitecturalImpostor {
    pub file_path: String,
    pub physical_module: String,
    pub topological_module: String,
    pub own_module_edges: usize,
    pub topological_module_edges: usize,
    pub total_edges: usize,
    pub pull_ratio: f64,
}

/// A low-complexity pass-through relay file bridging caller modules to target modules that have
/// near-zero direct coupling (`Wormhole / Facade Smuggling`).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FacadeTunnel {
    pub file_path: String,
    pub facade_module: String,
    pub loc: u32,
    pub max_cognitive_complexity: u16,
    pub inbound_files: usize,
    pub outbound_files: usize,
    pub caller_modules: Vec<String>,
    pub target_modules: Vec<String>,
    /// Direct edges bypassing this facade between `caller_modules` and `target_modules`.
    pub direct_bypass_edges: usize,
}

pub fn detect_impostors_and_facades(
    snap: &XrayGraphSnapshot,
    strata: &WorkspaceStrata,
    limit: usize,
) -> (Vec<ArchitecturalImpostor>, Vec<FacadeTunnel>) {
    let n = snap.files.len();
    if n == 0 {
        return (Vec::new(), Vec::new());
    }

    // Build production file dependency edges (falling back to cross-file calls if needed).
    let mut dir_edges: Vec<(u32, u32)> = Vec::new();
    if !snap.file_deps.is_empty() {
        for &(u, v) in &snap.file_deps {
            let fu = &snap.files[u as usize];
            let fv = &snap.files[v as usize];
            if !fu.is_test && !fv.is_test && !fu.is_generated && !fv.is_generated && u != v {
                dir_edges.push((u, v));
            }
        }
    } else {
        let mut seen: FxHashSet<(u32, u32)> = FxHashSet::default();
        for call in &snap.fn_calls {
            if let (Some(u), Some(v)) = (
                snap.functions[call.from_fn as usize].file_idx,
                snap.functions[call.to_fn as usize].file_idx,
            ) && u != v
            {
                let fu = &snap.files[u as usize];
                let fv = &snap.files[v as usize];
                if !fu.is_test && !fv.is_test && !fu.is_generated && !fv.is_generated
                    && seen.insert((u, v))
                {
                    dir_edges.push((u, v));
                }
            }
        }
    }

    if dir_edges.is_empty() {
        return (Vec::new(), Vec::new());
    }

    // 1. Run Leiden community detection on undirected weighted file graph.
    let mut undir_weights: FxHashMap<(usize, usize), f64> = FxHashMap::default();
    let mut out_neighbors: Vec<Vec<u32>> = vec![Vec::new(); n];
    let mut in_neighbors: Vec<Vec<u32>> = vec![Vec::new(); n];
    let mut mod_pair_direct_counts: FxHashMap<(String, String), usize> = FxHashMap::default();

    for &(u, v) in &dir_edges {
        out_neighbors[u as usize].push(v);
        in_neighbors[v as usize].push(u);
        let a = (u as usize).min(v as usize);
        let b = (u as usize).max(v as usize);
        *undir_weights.entry((a, b)).or_default() += 1.0;

        let mu = &strata.fine_of_file[u as usize];
        let mv = &strata.fine_of_file[v as usize];
        if mu != mv {
            *mod_pair_direct_counts
                .entry((mu.clone(), mv.clone()))
                .or_default() += 1;
        }
    }

    let leiden_edges: Vec<(usize, usize, f64)> = undir_weights
        .into_iter()
        .map(|((u, v), w)| (u, v, w))
        .collect();
    let communities = detect_leiden_communities(n, &leiden_edges, 1.0);

    // Majority physical module of each Leiden community.
    let mut comm_mod_votes: FxHashMap<usize, FxHashMap<String, usize>> = FxHashMap::default();
    for (fi, &comm) in communities.iter().enumerate() {
        let f = &snap.files[fi];
        if f.is_test || f.is_generated {
            continue;
        }
        *comm_mod_votes
            .entry(comm)
            .or_default()
            .entry(strata.fine_of_file[fi].clone())
            .or_default() += 1;
    }
    let mut comm_dominant_mod: FxHashMap<usize, String> = FxHashMap::default();
    for (comm, votes) in comm_mod_votes {
        if let Some((dom, _)) = votes
            .into_iter()
            .max_by(|(ma, ca), (mb, cb)| ca.cmp(cb).then_with(|| mb.cmp(ma)))
        {
            comm_dominant_mod.insert(comm, dom);
        }
    }

    // Aggregate baseline incident-edge distribution per physical module so systematic split trees
    // (e.g. C/C++ source trees where every file in `lib/` includes headers in `include/`) are not
    // misclassified as single-file impostors.
    let mut mod_total_incident: FxHashMap<&str, usize> = FxHashMap::default();
    let mut mod_pair_incident: FxHashMap<(&str, &str), usize> = FxHashMap::default();
    for (fi, f) in snap.files.iter().enumerate() {
        if f.is_test || f.is_generated {
            continue;
        }
        let pm = strata.fine_of_file[fi].as_str();
        let deg = out_neighbors[fi].len() + in_neighbors[fi].len();
        *mod_total_incident.entry(pm).or_default() += deg;
        for &nbr in out_neighbors[fi].iter().chain(in_neighbors[fi].iter()) {
            let nm = strata.fine_of_file[nbr as usize].as_str();
            *mod_pair_incident.entry((pm, nm)).or_default() += 1;
        }
    }

    let mut impostors = Vec::new();
    for (fi, f) in snap.files.iter().enumerate() {
        if f.is_test || f.is_generated {
            continue;
        }
        let phys_mod = &strata.fine_of_file[fi];
        if phys_mod == "." {
            continue;
        }
        let total_deg = out_neighbors[fi].len() + in_neighbors[fi].len();
        if total_deg < 8 {
            continue;
        }

        let mut mod_counts: FxHashMap<&str, usize> = FxHashMap::default();
        for &nbr in out_neighbors[fi].iter().chain(in_neighbors[fi].iter()) {
            let m = strata.fine_of_file[nbr as usize].as_str();
            *mod_counts.entry(m).or_default() += 1;
        }
        let own_edges = mod_counts.get(phys_mod.as_str()).copied().unwrap_or(0);
        if own_edges > 1 {
            continue;
        }

        let Some((&best_mod, &best_cnt)) = mod_counts
            .iter()
            .filter(|(m, _)| {
                **m != phys_mod.as_str()
                    && **m != "."
                    && !m.starts_with(&format!("{phys_mod}/"))
                    && !phys_mod.starts_with(&format!("{m}/"))
            })
            .max_by_key(|(_, cnt)| **cnt)
        else {
            continue;
        };

        // Peer baseline: ensure this pull toward `best_mod` is anomalous relative to `phys_mod`'s peers.
        let peer_total = mod_total_incident
            .get(phys_mod.as_str())
            .copied()
            .unwrap_or(0)
            .saturating_sub(total_deg);
        let peer_to_best = mod_pair_incident
            .get(&(phys_mod.as_str(), best_mod))
            .copied()
            .unwrap_or(0)
            .saturating_sub(best_cnt);
        let peer_share = if peer_total > 0 {
            peer_to_best as f64 / peer_total as f64
        } else {
            0.0
        };
        if peer_share >= 0.30 {
            continue;
        }

        let pull = best_cnt as f64 / total_deg as f64;
        let leiden_dom = comm_dominant_mod
            .get(&communities[fi])
            .map(String::as_str)
            .unwrap_or("");
        if pull >= 0.80 && best_cnt >= 7 && leiden_dom == best_mod {
            impostors.push(ArchitecturalImpostor {
                file_path: f.path.clone(),
                physical_module: phys_mod.clone(),
                topological_module: best_mod.to_owned(),
                own_module_edges: own_edges,
                topological_module_edges: best_cnt,
                total_edges: total_deg,
                pull_ratio: pull,
            });
        }
    }

    impostors.sort_by(|a, b| {
        b.topological_module_edges
            .cmp(&a.topological_module_edges)
            .then_with(|| a.file_path.cmp(&b.file_path))
    });
    impostors.truncate(limit);

    // 2. Max cognitive complexity per file for pass-through facade detection.
    let mut max_cog_of_file = vec![0u16; n];
    for fn_row in &snap.functions {
        if let Some(fi) = fn_row.file_idx {
            let slot = &mut max_cog_of_file[fi as usize];
            *slot = (*slot).max(fn_row.cognitive);
        }
    }

    let mut tunnels = Vec::new();
    for (fi, f) in snap.files.iter().enumerate() {
        if f.is_test || f.is_generated || f.loc > 300 {
            continue;
        }
        let max_cog = max_cog_of_file[fi];
        if max_cog > 3 {
            continue;
        }
        let in_len = in_neighbors[fi].len();
        let out_len = out_neighbors[fi].len();
        if in_len < 6 || out_len < 3 {
            continue;
        }

        let self_mod = &strata.coarse_of_file[fi];
        let mut caller_mods: FxHashSet<String> = FxHashSet::default();
        for &caller in &in_neighbors[fi] {
            let cm = &strata.coarse_of_file[caller as usize];
            if cm != self_mod && cm != "." {
                caller_mods.insert(cm.clone());
            }
        }
        let mut target_mods: FxHashSet<String> = FxHashSet::default();
        for &target in &out_neighbors[fi] {
            let tm = &strata.coarse_of_file[target as usize];
            if tm != self_mod && tm != "." && !caller_mods.contains(tm) {
                target_mods.insert(tm.clone());
            }
        }
        if caller_mods.is_empty() || target_mods.is_empty() {
            continue;
        }

        // Count direct coarse-stratum edges between `caller_mods` and `target_mods` that do NOT go
        // through `self_mod` — true smuggling facades bridge strata that otherwise stay isolated (<= 3 edges).
        let mut direct_bypass = 0usize;
        for &(u, v) in &dir_edges {
            if u as usize == fi || v as usize == fi {
                continue;
            }
            let cu = &strata.coarse_of_file[u as usize];
            let cv = &strata.coarse_of_file[v as usize];
            if caller_mods.contains(cu) && target_mods.contains(cv) {
                direct_bypass += 1;
            }
        }
        if direct_bypass > 3 {
            continue;
        }

        let mut c_vec: Vec<String> = caller_mods.into_iter().collect();
        c_vec.sort();
        let mut t_vec: Vec<String> = target_mods.into_iter().collect();
        t_vec.sort();

        tunnels.push(FacadeTunnel {
            file_path: f.path.clone(),
            facade_module: self_mod.clone(),
            loc: f.loc,
            max_cognitive_complexity: max_cog,
            inbound_files: in_len,
            outbound_files: out_len,
            caller_modules: c_vec,
            target_modules: t_vec,
            direct_bypass_edges: direct_bypass,
        });
    }

    tunnels.sort_by(|a, b| {
        (b.inbound_files * b.outbound_files)
            .cmp(&(a.inbound_files * a.outbound_files))
            .then_with(|| a.direct_bypass_edges.cmp(&b.direct_bypass_edges))
            .then_with(|| a.file_path.cmp(&b.file_path))
    });
    tunnels.truncate(limit);

    (impostors, tunnels)
}
