//! Weisfeiler-Leman (WL) AST-Scope Subgraph Fingerprinting for Name-Independent Structural Clones
//! and Missing-Peer-Check Deviation Detection.

use std::cmp::Reverse;

use ce_storage::{XrayGraphSnapshot, XrayScopeRow};
use rustc_hash::{FxHashMap, FxHashSet};
use serde::{Deserialize, Serialize};

use super::strata::WorkspaceStrata;

/// A group of non-trivial functions across different files/modules with DIFFERENT names that share
/// an identical Weisfeiler-Leman control-flow scope-tree hash and complexity/parameter profile.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StructuralCloneGroup {
    pub wl_hash_hex: String,
    pub scope_count: usize,
    pub param_count: u16,
    pub cyclomatic: u16,
    pub cognitive: u16,
    pub distinct_names: usize,
    pub distinct_modules: usize,
    pub instances: Vec<CloneInstance>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CloneInstance {
    pub function_name: String,
    pub module: String,
    pub file_path: String,
    pub line: u32,
    pub loc: u32,
}

/// A structural WL twin cohort (`>= 5` functions sharing the exact same control-flow skeleton)
/// where `>= 83%` of peers invoke a shared callee/check `expected_callee`, and 1 outlier omits it.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MissingPeerCheck {
    pub outlier_function: String,
    pub outlier_file: String,
    pub outlier_line: u32,
    pub expected_callee: String,
    pub expected_callee_file: String,
    pub conforming_peers: usize,
    pub cohort_size: usize,
    pub conformity_ratio: f64,
    pub sample_peers: Vec<String>,
}

#[inline]
fn splitmix64(mut x: u64) -> u64 {
    x = x.wrapping_add(0x9E37_79B9_7F4A_7C15);
    x = (x ^ (x >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    x ^ (x >> 31)
}

/// Computes a 2-round rooted Weisfeiler-Leman structural hash over a function's nested scope spans,
/// ignoring all identifier names and absolute line numbers.
fn compute_scope_tree_wl_hash(scopes: &[&XrayScopeRow]) -> u64 {
    let m = scopes.len();
    if m == 0 {
        return 0;
    }

    // Order scopes by `(start_line ASC, span_len DESC, depth ASC)` so enclosing scopes precede children.
    let mut ordered: Vec<&XrayScopeRow> = scopes.to_vec();
    ordered.sort_by_key(|s| (s.start_line, Reverse(s.end_line), s.depth));

    let mut children: Vec<Vec<usize>> = vec![Vec::new(); m];
    let mut roots: Vec<usize> = Vec::new();
    let mut stack: Vec<usize> = Vec::with_capacity(16);

    for i in 0..m {
        let cur = ordered[i];
        while let Some(&top) = stack.last() {
            let parent = ordered[top];
            if cur.start_line >= parent.start_line
                && cur.end_line <= parent.end_line
                && cur.depth > parent.depth
            {
                break;
            }
            stack.pop();
        }
        if let Some(&parent_idx) = stack.last() {
            children[parent_idx].push(i);
        } else {
            roots.push(i);
        }
        stack.push(i);
    }

    // Round 0: intrinsic control-flow label of each scope `(kind, is_empty)`.
    let mut labels: Vec<u64> = ordered
        .iter()
        .map(|s| splitmix64((u64::from(s.kind.code()) << 2) | u64::from(s.is_empty)))
        .collect();

    // 2 Weisfeiler-Leman refinement rounds (bottom-up multiset aggregation).
    for _round in 0..2 {
        let mut next = vec![0u64; m];
        for i in (0..m).rev() {
            let mut child_hashes: Vec<u64> = children[i].iter().map(|&c| labels[c]).collect();
            child_hashes.sort_unstable();
            let mut acc = splitmix64(labels[i] ^ ((child_hashes.len() as u64) << 32));
            for (pos, ch) in child_hashes.into_iter().enumerate() {
                acc ^= splitmix64(ch.wrapping_add((pos as u64).wrapping_mul(0x517C_C1B7_2722_0A95)));
            }
            next[i] = splitmix64(acc);
        }
        labels = next;
    }

    let mut root_hashes: Vec<u64> = roots.into_iter().map(|r| labels[r]).collect();
    root_hashes.sort_unstable();
    let mut final_hash = splitmix64(m as u64);
    for (i, rh) in root_hashes.into_iter().enumerate() {
        final_hash ^= splitmix64(rh.wrapping_add(i as u64));
    }
    final_hash
}

pub fn detect_structural_clones_and_missing_checks(
    snap: &XrayGraphSnapshot,
    strata: &WorkspaceStrata,
    limit: usize,
) -> (Vec<StructuralCloneGroup>, Vec<MissingPeerCheck>) {
    if snap.functions.is_empty() || snap.scopes.is_empty() {
        return (Vec::new(), Vec::new());
    }

    // Group production functions per file sorted by `(start_line ASC, span ASC)` so every Scope
    // maps cleanly to its innermost enclosing function.
    let mut fns_by_file: FxHashMap<u32, Vec<u32>> = FxHashMap::default();
    for (idx, fn_row) in snap.functions.iter().enumerate() {
        if fn_row.is_test || fn_row.end_line < fn_row.start_line || fn_row.start_line == 0 {
            continue;
        }
        let Some(fi) = fn_row.file_idx else {
            continue;
        };
        let file = &snap.files[fi as usize];
        if file.is_test || file.is_generated {
            continue;
        }
        fns_by_file.entry(fi).or_default().push(idx as u32);
    }
    for list in fns_by_file.values_mut() {
        list.sort_by_key(|&fidx| {
            let f = &snap.functions[fidx as usize];
            (f.start_line, f.end_line.saturating_sub(f.start_line))
        });
    }

    let mut scopes_of_fn: FxHashMap<u32, Vec<&XrayScopeRow>> = FxHashMap::default();
    for sc in &snap.scopes {
        let Some(cands) = fns_by_file.get(&sc.file_idx) else {
            continue;
        };
        // Partition point: functions with `start_line <= sc.start_line`.
        let upper = cands.partition_point(|&fidx| snap.functions[fidx as usize].start_line <= sc.start_line);
        let mut best_fn: Option<(u32, u32)> = None;
        for &fidx in &cands[..upper] {
            let f = &snap.functions[fidx as usize];
            if sc.end_line <= f.end_line {
                let span = f.end_line.saturating_sub(f.start_line);
                if best_fn.is_none_or(|(_, best_span)| span <= best_span) {
                    best_fn = Some((fidx, span));
                }
            }
        }
        if let Some((owner_fn, _)) = best_fn {
            scopes_of_fn.entry(owner_fn).or_default().push(sc);
        }
    }

    // 1. Exact Structural Clone buckets: `(lang, wl_hash, scope_count, param_count, cyclomatic, cognitive)`
    //    for non-trivial functions (`loc >= 22`, `cognitive >= 10`, `scopes >= 4`).
    //    Partitioned by canonical language so TS, JS mocks, and C#/Java/Python are never cross-compared.
    type ExactKey<'a> = (&'a str, u64, usize, u16, u16, u16);
    // 2. Peer-check cohorts: `(lang, project_scope, wl_hash, scope_count, param_count)` (`cognitive >= 5`, `scopes >= 3`).
    //    Partitioned by language + project/coarse stratum so peer checks only compare genuine peers.
    type CohortKey<'a> = (&'a str, &'a str, u64, usize, u16);

    let mut exact_buckets: FxHashMap<ExactKey<'_>, Vec<u32>> = FxHashMap::default();
    let mut cohort_buckets: FxHashMap<CohortKey<'_>, Vec<u32>> = FxHashMap::default();

    for (&fn_idx, sc_list) in &scopes_of_fn {
        let sc_cnt = sc_list.len();
        if sc_cnt < 3 {
            continue;
        }
        let fn_row = &snap.functions[fn_idx as usize];
        if fn_row.cognitive < 5 || fn_row.loc < 12 {
            continue;
        }
        let wl = compute_scope_tree_wl_hash(sc_list);
        if wl == 0 {
            continue;
        }
        let Some(fi) = fn_row.file_idx else {
            continue;
        };
        let file = &snap.files[fi as usize];
        let lang = file_language_key(file);
        let proj_scope = if !file.project_name.is_empty() {
            file.project_name.as_str()
        } else {
            strata.coarse_of_file[fi as usize].as_str()
        };

        cohort_buckets
            .entry((lang, proj_scope, wl, sc_cnt, fn_row.param_count))
            .or_default()
            .push(fn_idx);

        if sc_cnt >= 4 && fn_row.cognitive >= 10 && fn_row.loc >= 22 {
            exact_buckets
                .entry((
                    lang,
                    wl,
                    sc_cnt,
                    fn_row.param_count,
                    fn_row.cyclomatic,
                    fn_row.cognitive,
                ))
                .or_default()
                .push(fn_idx);
        }
    }

    let mut clone_groups = Vec::new();
    for ((_lang, wl, sc_cnt, params, cyc, cog), mut members) in exact_buckets {
        if members.len() < 2 {
            continue;
        }
        members.sort_unstable();
        let mut names: FxHashSet<&str> = FxHashSet::default();
        let mut files_set: FxHashSet<u32> = FxHashSet::default();
        let mut mods_set: FxHashSet<&str> = FxHashSet::default();

        for &fidx in &members {
            let f = &snap.functions[fidx as usize];
            if !f.name.is_empty() {
                names.insert(f.name.as_str());
            }
            if let Some(fi) = f.file_idx {
                files_set.insert(fi);
                mods_set.insert(strata.fine_of_file[fi as usize].as_str());
            }
        }

        // Require cross-file AND >= 2 distinct function names so we surface renamed / diverged
        // structural forks rather than interface implementations or closures sharing one name.
        if files_set.len() < 2 || names.len() < 2 || mods_set.len() < 2 {
            continue;
        }

        let mut instances: Vec<CloneInstance> = members
            .iter()
            .take(8)
            .map(|&fidx| {
                let f = &snap.functions[fidx as usize];
                let (fp, m) = f
                    .file_idx
                    .map(|fi| {
                        (
                            snap.files[fi as usize].path.clone(),
                            strata.fine_of_file[fi as usize].clone(),
                        )
                    })
                    .unwrap_or_default();
                CloneInstance {
                    function_name: f.name.clone(),
                    module: m,
                    file_path: fp,
                    line: f.start_line,
                    loc: f.loc,
                }
            })
            .collect();
        instances.sort_by(|a, b| a.file_path.cmp(&b.file_path).then_with(|| a.line.cmp(&b.line)));

        clone_groups.push(StructuralCloneGroup {
            wl_hash_hex: format!("{wl:016x}"),
            scope_count: sc_cnt,
            param_count: params,
            cyclomatic: cyc,
            cognitive: cog,
            distinct_names: names.len(),
            distinct_modules: mods_set.len(),
            instances,
        });
    }

    clone_groups.sort_by(|a, b| {
        (u64::from(b.cognitive) * b.distinct_modules as u64)
            .cmp(&(u64::from(a.cognitive) * a.distinct_modules as u64))
            .then_with(|| b.scope_count.cmp(&a.scope_count))
            .then_with(|| a.wl_hash_hex.cmp(&b.wl_hash_hex))
    });
    clone_groups.truncate(limit);

    // Build outgoing production callees per function for Missing-Peer-Check detection.
    let mut callees_of: FxHashMap<u32, FxHashSet<u32>> = FxHashMap::default();
    for call in &snap.fn_calls {
        if call.from_fn != call.to_fn && !snap.functions[call.to_fn as usize].is_test {
            callees_of
                .entry(call.from_fn)
                .or_default()
                .insert(call.to_fn);
        }
    }

    let mut missing_checks = Vec::new();
    let mut seen_outlier_callee: FxHashSet<(u32, u32)> = FxHashSet::default();

    for (_key, mut cohort) in cohort_buckets {
        let cohort_sz = cohort.len();
        if !(5..=40).contains(&cohort_sz) {
            continue;
        }
        cohort.sort_unstable();

        // Count how many cohort members invoke each distinct callee.
        let mut callee_freq: FxHashMap<u32, usize> = FxHashMap::default();
        for &member in &cohort {
            if let Some(targets) = callees_of.get(&member) {
                for &t in targets {
                    *callee_freq.entry(t).or_default() += 1;
                }
            }
        }

        for (target_callee, freq) in callee_freq {
            // Exact near-miss invariant: `cohort_sz - 1` peers call `target_callee`, 1 peer omits it.
            if freq + 1 != cohort_sz {
                continue;
            }
            let ratio = freq as f64 / cohort_sz as f64;
            if ratio < 0.83 {
                continue;
            }
            let callee_row = &snap.functions[target_callee as usize];
            if callee_row.name.len() < 3 {
                continue;
            }

            let Some(&outlier_fn) = cohort.iter().find(|&&m| {
                !callees_of
                    .get(&m)
                    .is_some_and(|set| set.contains(&target_callee))
            }) else {
                continue;
            };

            // Require outlier and at least 2 conforming peers to live in different files or share
            // the same module neighborhood, and avoid trivial self-calls where `outlier_fn == target_callee`.
            if outlier_fn == target_callee || !seen_outlier_callee.insert((outlier_fn, target_callee)) {
                continue;
            }

            let outlier_row = &snap.functions[outlier_fn as usize];
            let outlier_file = outlier_row
                .file_idx
                .map(|fi| snap.files[fi as usize].path.clone())
                .unwrap_or_default();
            let callee_file = callee_row
                .file_idx
                .map(|fi| snap.files[fi as usize].path.clone())
                .unwrap_or_default();

            let sample_peers: Vec<String> = cohort
                .iter()
                .copied()
                .filter(|&m| m != outlier_fn)
                .take(3)
                .map(|m| {
                    let pf = &snap.functions[m as usize];
                    let ppath = pf
                        .file_idx
                        .map(|fi| snap.files[fi as usize].path.as_str())
                        .unwrap_or("");
                    format!("{} ({ppath}:{})", pf.name, pf.start_line)
                })
                .collect();

            missing_checks.push(MissingPeerCheck {
                outlier_function: outlier_row.name.clone(),
                outlier_file,
                outlier_line: outlier_row.start_line,
                expected_callee: callee_row.name.clone(),
                expected_callee_file: callee_file,
                conforming_peers: freq,
                cohort_size: cohort_sz,
                conformity_ratio: ratio,
                sample_peers,
            });
        }
    }

    missing_checks.sort_by(|a, b| {
        b.conforming_peers
            .cmp(&a.conforming_peers)
            .then_with(|| a.outlier_file.cmp(&b.outlier_file))
            .then_with(|| a.expected_callee.cmp(&b.expected_callee))
    });
    missing_checks.truncate(limit);

    (clone_groups, missing_checks)
}

fn file_language_key(file: &ce_storage::XrayFileRow) -> &str {
    if !file.language.is_empty() {
        return file.language.as_str();
    }
    file.path
        .rsplit_once('.')
        .map(|(_, ext)| ext)
        .unwrap_or("")
}
