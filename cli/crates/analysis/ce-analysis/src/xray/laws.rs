//! Near-pure (97.5%+) architectural law mining, shadow SQL table access detection,
//! and deviant error-swallowing call-site mining.

use ce_storage::XrayGraphSnapshot;
use rustc_hash::{FxHashMap, FxHashSet};
use serde::{Deserialize, Serialize};

use super::DiscoveredGateSpec;
use super::strata::WorkspaceStrata;

/// A directed dependency law inferred automatically from strong edge asymmetry (`A -> B >> B -> A`).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NearPureLayerLaw {
    pub upper_module: String,
    pub lower_module: String,
    pub forward_edges: usize,
    pub reverse_edges: usize,
    pub purity: f64,
    /// Violating `(lower_file, upper_file)` production edges breaking the inferred hierarchy.
    pub violations: Vec<(String, String)>,
    pub suggested_gate: DiscoveredGateSpec,
}

/// An outlier module touching a database table that is overwhelmingly owned by another module.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ShadowTableAccess {
    pub table_name: String,
    pub owner_module: String,
    pub owner_fn_count: usize,
    pub total_fn_count: usize,
    pub ownership_purity: f64,
    pub write_only_scope: bool,
    /// Outlier `(module, function_name, file_path, start_line)` entries.
    pub outliers: Vec<ShadowTableOutlier>,
    pub suggested_gate: DiscoveredGateSpec,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ShadowTableOutlier {
    pub module: String,
    pub function_name: String,
    pub file_path: String,
    pub line: u32,
    pub is_write: bool,
}

/// Statistical call-site deviation where almost all callers propagate errors for a target function,
/// while 1-2 callers invoke it inside a function/scope with an empty catch block.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DeviantCallSite {
    pub target_function: String,
    pub target_file: String,
    pub total_prod_callers: usize,
    pub swallowing_callers: usize,
    pub conformity_ratio: f64,
    pub touches_persistence_or_external: bool,
    pub deviant_callers: Vec<DeviantCallerEntry>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DeviantCallerEntry {
    pub caller_function: String,
    pub caller_file: String,
    pub call_line: u32,
}

fn parent_prefix(module: &str) -> &str {
    module.rsplit_once('/').map(|(p, _)| p).unwrap_or("")
}

fn sanitize_gate_slug(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut prev_dash = false;
    for ch in raw.chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_uppercase());
            prev_dash = false;
        } else if !prev_dash && !out.is_empty() {
            out.push('-');
            prev_dash = true;
        }
    }
    while out.ends_with('-') {
        out.pop();
    }
    if out.len() > 28 {
        out.truncate(28);
        while out.ends_with('-') {
            out.pop();
        }
    }
    out
}

/// Mines near-pure directed layer laws across both coarse strata and sibling fine modules.
pub fn discover_layer_laws(
    snap: &XrayGraphSnapshot,
    strata: &WorkspaceStrata,
    limit: usize,
) -> Vec<NearPureLayerLaw> {
    let mut results = Vec::new();
    let mut seen_pairs: FxHashSet<(String, String)> = FxHashSet::default();

    // Evaluate both coarse-stratum edges and sibling fine-module edges.
    for (bucket_vec, require_shared_parent) in [
        (&strata.coarse_of_file, false),
        (&strata.fine_of_file, true),
    ] {
        let mut pair_edges: FxHashMap<(String, String), Vec<(u32, u32)>> = FxHashMap::default();

        if !snap.file_deps.is_empty() {
            for &(u, v) in &snap.file_deps {
                let fu = &snap.files[u as usize];
                let fv = &snap.files[v as usize];
                if fu.is_test || fv.is_test || fu.is_generated || fv.is_generated {
                    continue;
                }
                let mu = &bucket_vec[u as usize];
                let mv = &bucket_vec[v as usize];
                if mu == mv || mu == "." || mv == "." {
                    continue;
                }
                // Ignore ancestor/descendant bucket overlaps.
                if mu.starts_with(&format!("{mv}/")) || mv.starts_with(&format!("{mu}/")) {
                    continue;
                }
                if require_shared_parent && parent_prefix(mu) != parent_prefix(mv) {
                    continue;
                }
                pair_edges
                    .entry((mu.clone(), mv.clone()))
                    .or_default()
                    .push((u, v));
            }
        } else {
            // Fallback to cross-file function calls when `File -[:DEPENDS_ON]-> File` is absent.
            for call in &snap.fn_calls {
                let Some(u) = snap.functions[call.from_fn as usize].file_idx else {
                    continue;
                };
                let Some(v) = snap.functions[call.to_fn as usize].file_idx else {
                    continue;
                };
                if u == v {
                    continue;
                }
                let fu = &snap.files[u as usize];
                let fv = &snap.files[v as usize];
                if fu.is_test || fv.is_test || fu.is_generated || fv.is_generated {
                    continue;
                }
                let mu = &bucket_vec[u as usize];
                let mv = &bucket_vec[v as usize];
                if mu == mv || mu == "." || mv == "." {
                    continue;
                }
                if mu.starts_with(&format!("{mv}/")) || mv.starts_with(&format!("{mu}/")) {
                    continue;
                }
                if require_shared_parent && parent_prefix(mu) != parent_prefix(mv) {
                    continue;
                }
                pair_edges
                    .entry((mu.clone(), mv.clone()))
                    .or_default()
                    .push((u, v));
            }
        }

        let keys: Vec<(String, String)> = pair_edges.keys().cloned().collect();
        for (a, b) in keys {
            if a >= b {
                continue;
            }
            let ab_list = pair_edges.get(&(a.clone(), b.clone())).map(Vec::as_slice).unwrap_or(&[]);
            let ba_list = pair_edges.get(&(b.clone(), a.clone())).map(Vec::as_slice).unwrap_or(&[]);
            if ab_list.is_empty() || ba_list.is_empty() {
                continue;
            }

            let ((upper, lower), fwd_list, rev_list) = if ab_list.len() >= ba_list.len() {
                ((a, b), ab_list, ba_list)
            } else {
                ((b, a), ba_list, ab_list)
            };

            let fwd = fwd_list.len();
            let rev = rev_list.len();
            let total = fwd + rev;
            let purity = fwd as f64 / total as f64;

            if fwd < 25 || rev > 6 || purity < 0.975 {
                continue;
            }
            if !seen_pairs.insert((upper.clone(), lower.clone())) {
                continue;
            }

            let mut violations: Vec<(String, String)> = rev_list
                .iter()
                .map(|&(u, v)| {
                    (
                        snap.files[u as usize].path.clone(),
                        snap.files[v as usize].path.clone(),
                    )
                })
                .collect();
            violations.sort();
            violations.dedup();

            let gate_id = format!(
                "SIG-XRAY-LAYER-{}-{}",
                sanitize_gate_slug(lower.rsplit('/').next().unwrap_or(&lower)),
                sanitize_gate_slug(upper.rsplit('/').next().unwrap_or(&upper))
            );
            let cypher = format!(
                "MATCH (a:File)-[r:DEPENDS_ON]->(b:File)\n\
                 WHERE a.path STARTS WITH '{lower}/'\n  \
                   AND b.path STARTS WITH '{upper}/'\n  \
                   AND NOT coalesce(a.is_test, false)\n  \
                   AND NOT coalesce(b.is_test, false)\n\
                 RETURN a, r, b"
            );
            let suggested_gate = DiscoveredGateSpec {
                id: gate_id,
                name: format!("Disallow Reverse Imports From {lower} Into {upper}"),
                dimension: "Boundaries".to_owned(),
                description: format!(
                    "Inferred {pct:.1}%-pure dependency law ({fwd} edges {upper} -> {lower} vs {rev} reverse).",
                    pct = purity * 100.0
                ),
                remediation: format!(
                    "Move shared contracts down into '{lower}/' or a lower foundation module instead of importing '{upper}/'."
                ),
                target: "{a.path}".to_owned(),
                message: format!("Reverse layer import: '{{a.path}}' imports '{{b.path}}' ({lower} -> {upper})"),
                query: cypher,
                current_violations: violations.len(),
            };

            results.push(NearPureLayerLaw {
                upper_module: upper,
                lower_module: lower,
                forward_edges: fwd,
                reverse_edges: rev,
                purity,
                violations,
                suggested_gate,
            });
        }
    }

    results.sort_by(|x, y| {
        y.forward_edges
            .cmp(&x.forward_edges)
            .then_with(|| x.reverse_edges.cmp(&y.reverse_edges))
            .then_with(|| x.lower_module.cmp(&y.lower_module))
    });
    results.truncate(limit);
    results
}

/// Discovers de-facto single-owner SQL tables that have 1-2 shadow writers/accessors outside the owning module.
pub fn discover_shadow_table_accesses(
    snap: &XrayGraphSnapshot,
    strata: &WorkspaceStrata,
    limit: usize,
) -> Vec<ShadowTableAccess> {
    let mut per_table: FxHashMap<u32, Vec<(u32, bool)>> = FxHashMap::default();
    for acc in &snap.table_accesses {
        let fn_row = &snap.functions[acc.fn_idx as usize];
        if fn_row.is_test {
            continue;
        }
        if let Some(fi) = fn_row.file_idx
            && (snap.files[fi as usize].is_test || snap.files[fi as usize].is_generated)
        {
            continue;
        }
        per_table
            .entry(acc.table_idx)
            .or_default()
            .push((acc.fn_idx, acc.is_write));
    }

    let mut findings = Vec::new();

    for (tbl_idx, entries) in per_table {
        let table_name = &snap.tables[tbl_idx as usize].name;
        if table_name.len() < 2 {
            continue;
        }

        // Prefer analyzing write ownership first if >= 5 writers exist; otherwise analyze all accessors.
        let write_entries: Vec<(u32, bool)> =
            entries.iter().copied().filter(|&(_, w)| w).collect();
        let (scoped, write_only) = if write_entries.len() >= 5 {
            (write_entries, true)
        } else {
            (entries, false)
        };

        // Deduplicate by function index (keeping `is_write = true` if both read & write occur).
        let mut fn_write_map: FxHashMap<u32, bool> = FxHashMap::default();
        for (fidx, is_w) in scoped {
            let slot = fn_write_map.entry(fidx).or_insert(false);
            *slot = *slot || is_w;
        }
        if fn_write_map.len() < 5 {
            continue;
        }

        let mut by_mod: FxHashMap<String, Vec<(u32, bool)>> = FxHashMap::default();
        for (fidx, is_w) in fn_write_map {
            let Some(fi) = snap.functions[fidx as usize].file_idx else {
                continue;
            };
            let m = &strata.fine_of_file[fi as usize];
            by_mod.entry(m.clone()).or_default().push((fidx, is_w));
        }
        if by_mod.len() < 2 {
            continue;
        }

        let total_fns: usize = by_mod.values().map(Vec::len).sum();
        let Some((owner_mod, owner_fns)) = by_mod
            .iter()
            .max_by(|(ma, va), (mb, vb)| va.len().cmp(&vb.len()).then_with(|| mb.cmp(ma)))
        else {
            continue;
        };
        let owner_count = owner_fns.len();
        let purity = owner_count as f64 / total_fns as f64;
        if owner_count < 4 || purity < 0.80 {
            continue;
        }

        let mut outliers = Vec::new();
        for (m, fns) in &by_mod {
            if m == owner_mod || fns.len() > 2 {
                continue;
            }
            for &(fidx, is_w) in fns {
                let fn_row = &snap.functions[fidx as usize];
                let fp = fn_row
                    .file_idx
                    .map(|fi| snap.files[fi as usize].path.clone())
                    .unwrap_or_default();
                outliers.push(ShadowTableOutlier {
                    module: m.clone(),
                    function_name: fn_row.name.clone(),
                    file_path: fp,
                    line: fn_row.start_line,
                    is_write: is_w,
                });
            }
        }
        if outliers.is_empty() || outliers.len() > 3 {
            continue;
        }
        outliers.sort_by(|a, b| a.file_path.cmp(&b.file_path).then_with(|| a.line.cmp(&b.line)));

        let rel_clause = if write_only {
            "WRITES_TO"
        } else {
            "READS_FROM|WRITES_TO"
        };
        let gate_id = format!("SIG-XRAY-TABLE-{}", sanitize_gate_slug(table_name));
        let escaped_tbl = table_name.replace('\'', "\\'");
        let cypher = format!(
            "MATCH (fn:Function)-[:QUERIES_DB*0..1]->(q)-[r:{rel_clause}]->(t:Table)\n\
             WHERE t.name = '{escaped_tbl}'\n  \
               AND NOT coalesce(fn.file_path, fn.path, '') STARTS WITH '{owner_mod}/'\n  \
               AND NOT coalesce(fn.is_test, false)\n\
             RETURN DISTINCT fn, t"
        );
        let suggested_gate = DiscoveredGateSpec {
            id: gate_id,
            name: format!("Enforce '{table_name}' Table Ownership in {owner_mod}"),
            dimension: "DataOwnership".to_owned(),
            description: format!(
                "{pct:.1}% of {mode} functions ({owner_count}/{total_fns}) for table '{table_name}' live in '{owner_mod}'.",
                pct = purity * 100.0,
                mode = if write_only { "writer" } else { "accessor" }
            ),
            remediation: format!(
                "Route '{table_name}' queries through a repository or service owned by '{owner_mod}'."
            ),
            target: "{fn.name}".to_owned(),
            message: format!("Out-of-boundary table access to '{table_name}' outside '{owner_mod}'"),
            query: cypher,
            current_violations: outliers.len(),
        };

        findings.push(ShadowTableAccess {
            table_name: table_name.clone(),
            owner_module: owner_mod.clone(),
            owner_fn_count: owner_count,
            total_fn_count: total_fns,
            ownership_purity: purity,
            write_only_scope: write_only,
            outliers,
            suggested_gate,
        });
    }

    findings.sort_by(|a, b| {
        b.write_only_scope
            .cmp(&a.write_only_scope)
            .then_with(|| b.owner_fn_count.cmp(&a.owner_fn_count))
            .then_with(|| a.table_name.cmp(&b.table_name))
    });
    findings.truncate(limit);
    findings
}

/// Discovers functions whose callers almost universally propagate errors (>= 92%), except for 1-2
/// deviant callers containing an empty catch block (`Bugs as Deviant Behavior`).
pub fn discover_deviant_call_sites(
    snap: &XrayGraphSnapshot,
    limit: usize,
) -> Vec<DeviantCallSite> {
    let mut sensitive_fns: FxHashSet<u32> = snap.db_query_fns.iter().copied().collect();
    for &(fidx, _) in &snap.external_calls {
        sensitive_fns.insert(fidx);
    }
    // Propagate sensitivity 1 hop backwards so direct wrappers around DB/external sinks count too.
    let mut one_hop_sensitive = sensitive_fns.clone();
    for call in &snap.fn_calls {
        if sensitive_fns.contains(&call.to_fn) {
            one_hop_sensitive.insert(call.from_fn);
        }
    }

    // Group distinct production callers `(caller_fn, min_line)` per target function.
    let mut callers_of: FxHashMap<u32, FxHashMap<u32, u32>> = FxHashMap::default();
    for call in &snap.fn_calls {
        if call.from_fn == call.to_fn {
            continue;
        }
        let caller = &snap.functions[call.from_fn as usize];
        let callee = &snap.functions[call.to_fn as usize];
        if caller.is_test || callee.is_test {
            continue;
        }
        if caller
            .file_idx
            .is_some_and(|fi| snap.files[fi as usize].is_generated)
            || callee
                .file_idx
                .is_some_and(|fi| snap.files[fi as usize].is_generated)
        {
            continue;
        }
        let entry = callers_of
            .entry(call.to_fn)
            .or_default()
            .entry(call.from_fn)
            .or_insert(call.line);
        if call.line > 0 && (*entry == 0 || call.line < *entry) {
            *entry = call.line;
        }
    }

    let mut out = Vec::new();
    for (target_idx, caller_map) in callers_of {
        let total = caller_map.len();
        if total < 12 {
            continue;
        }
        let mut deviant = Vec::new();
        for (caller_idx, call_line) in caller_map {
            let caller = &snap.functions[caller_idx as usize];
            if caller.has_empty_catch {
                let caller_file = caller
                    .file_idx
                    .map(|fi| snap.files[fi as usize].path.clone())
                    .unwrap_or_default();
                deviant.push(DeviantCallerEntry {
                    caller_function: caller.name.clone(),
                    caller_file,
                    call_line,
                });
            }
        }
        let bad = deviant.len();
        if bad == 0 || bad > 2 {
            continue;
        }
        let conformity = (total - bad) as f64 / total as f64;
        if conformity < 0.92 {
            continue;
        }
        deviant.sort_by(|a, b| {
            a.caller_file
                .cmp(&b.caller_file)
                .then_with(|| a.call_line.cmp(&b.call_line))
        });

        let target = &snap.functions[target_idx as usize];
        let target_file = target
            .file_idx
            .map(|fi| snap.files[fi as usize].path.clone())
            .unwrap_or_default();

        out.push(DeviantCallSite {
            target_function: target.name.clone(),
            target_file,
            total_prod_callers: total,
            swallowing_callers: bad,
            conformity_ratio: conformity,
            touches_persistence_or_external: one_hop_sensitive.contains(&target_idx),
            deviant_callers: deviant,
        });
    }

    out.sort_by(|a, b| {
        b.touches_persistence_or_external
            .cmp(&a.touches_persistence_or_external)
            .then_with(|| b.total_prod_callers.cmp(&a.total_prod_callers))
            .then_with(|| a.target_function.cmp(&b.target_function))
    });
    out.truncate(limit);
    out
}
