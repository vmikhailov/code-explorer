//! Zero-config Graph Architecture X-Ray (`ce xray`).
//!
//! Runs five linear/near-linear mathematical detectors directly over [`XrayGraphSnapshot`]:
//! 1. **Near-Pure Architectural Laws & Deviant Calls** (`laws.rs`): 97.5%+ asymmetric layer rules,
//!    shadow SQL table writers/readers, and deviant error-swallowing call sites — with ready-to-save
//!    `SIG-XRAY-*` Cypher gates.
//! 2. **Cyclic Tangle Surgery** (`tangles.rs`): iterative Tarjan SCC + Eades-Lin-Szymanski greedy
//!    Minimum Feedback Arc Set + highest-impact surgical cut edges.
//! 3. **Architectural Impostors & Wormhole Facades** (`smuggling.rs`): Leiden community vs. physical
//!    directory divergence and low-complexity pass-through relays bridging isolated strata.
//! 4. **Multi-Hop Loop/Lock I/O Bombs & Co-Mutation Split-Brain** (`hazards.rs`): 2..=6 hop call
//!    chains from loops/locks into un-cached SQL/external sinks and forgotten paired table writes.
//! 5. **Weisfeiler-Leman Structural Clones & Missing Peer Checks** (`clones.rs`): name-independent
//!    AST scope-tree clones across modules and 1-of-N structural twins missing a shared check.

pub mod clones;
pub mod hazards;
pub mod laws;
pub mod smuggling;
pub mod strata;
pub mod tangles;

#[cfg(test)]
mod tests;

use std::fmt::Write as _;
use std::time::Instant;

use ce_storage::XrayGraphSnapshot;
use serde::{Deserialize, Serialize};

use crate::error::Result;
use crate::service::AnalysisService;

pub use clones::{CloneInstance, MissingPeerCheck, StructuralCloneGroup};
pub use hazards::{CoMutationAnomaly, CoMutationOutlier, TransitiveLoopLockHazard};
pub use laws::{
    DeviantCallSite, DeviantCallerEntry, NearPureLayerLaw, ShadowTableAccess, ShadowTableOutlier,
};
pub use smuggling::{ArchitecturalImpostor, FacadeTunnel};
pub use tangles::{CyclicTangle, SurgicalCutEdge, TangleAnalysis};

/// Auto-discovered Semantic Invariant Gate (`SIG-XRAY-*`) ready to serialize to `.ce/gates/`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DiscoveredGateSpec {
    pub id: String,
    pub name: String,
    pub dimension: String,
    pub description: String,
    pub remediation: String,
    pub target: String,
    pub message: String,
    pub query: String,
    pub current_violations: usize,
}

#[derive(Debug, Clone)]
pub struct XrayOptions {
    pub limit_per_section: usize,
}

impl Default for XrayOptions {
    fn default() -> Self {
        Self {
            limit_per_section: 10,
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct XrayTimingsMs {
    pub snapshot_load_ms: u64,
    pub analysis_ms: u64,
    pub total_ms: u64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct XraySummaryStats {
    pub workspace_name: String,
    pub total_nodes: usize,
    pub total_edges: usize,
    pub total_files: usize,
    pub prod_files: usize,
    pub total_loc: u64,
    pub prod_loc: u64,
    pub prod_functions: usize,
    pub resolved_file_imports: usize,
    pub resolved_fn_calls: usize,
    pub sql_tables: usize,
}

/// Complete report produced by `ce xray`.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct XrayReport {
    pub summary: XraySummaryStats,
    pub timings: XrayTimingsMs,
    pub layer_laws: Vec<NearPureLayerLaw>,
    pub shadow_table_accesses: Vec<ShadowTableAccess>,
    pub deviant_calls: Vec<DeviantCallSite>,
    pub tangles: TangleAnalysis,
    pub impostors: Vec<ArchitecturalImpostor>,
    pub facade_tunnels: Vec<FacadeTunnel>,
    pub loop_lock_hazards: Vec<TransitiveLoopLockHazard>,
    pub co_mutation_anomalies: Vec<CoMutationAnomaly>,
    pub structural_clones: Vec<StructuralCloneGroup>,
    pub missing_peer_checks: Vec<MissingPeerCheck>,
}

impl XrayReport {
    /// Collects all unique `SIG-XRAY-*` gate specifications discovered during this run.
    pub fn discovered_gates(&self) -> Vec<DiscoveredGateSpec> {
        let mut out = Vec::new();
        let mut seen = std::collections::HashSet::new();
        for law in &self.layer_laws {
            if seen.insert(law.suggested_gate.id.clone()) {
                out.push(law.suggested_gate.clone());
            }
        }
        for tbl in &self.shadow_table_accesses {
            if seen.insert(tbl.suggested_gate.id.clone()) {
                out.push(tbl.suggested_gate.clone());
            }
        }
        out
    }
}

/// Runs all 5 X-Ray algorithm suites in-memory over an [`XrayGraphSnapshot`].
pub fn analyze_xray_snapshot(snap: &XrayGraphSnapshot, opts: &XrayOptions) -> XrayReport {
    let t0 = Instant::now();
    let lim = opts.limit_per_section.max(1);

    let mut prod_files = 0usize;
    let mut total_loc = 0u64;
    let mut prod_loc = 0u64;
    for f in &snap.files {
        total_loc += u64::from(f.loc);
        if !f.is_test && !f.is_generated {
            prod_files += 1;
            prod_loc += u64::from(f.loc);
        }
    }
    let prod_functions = snap.functions.iter().filter(|f| !f.is_test).count();

    let ws_strata = strata::WorkspaceStrata::build(&snap.files);

    let layer_laws = laws::discover_layer_laws(snap, &ws_strata, lim);
    let shadow_table_accesses = laws::discover_shadow_table_accesses(snap, &ws_strata, lim);
    let deviant_calls = laws::discover_deviant_call_sites(snap, lim);
    let tangles_report = tangles::analyze_cyclic_tangles(snap, &ws_strata, lim.min(5));
    let (impostors, facade_tunnels) =
        smuggling::detect_impostors_and_facades(snap, &ws_strata, lim);
    let loop_lock_hazards = hazards::detect_loop_lock_io_hazards(snap, &ws_strata, lim);
    let co_mutation_anomalies = hazards::detect_co_mutation_anomalies(snap, lim);
    let (structural_clones, missing_peer_checks) =
        clones::detect_structural_clones_and_missing_checks(snap, &ws_strata, lim);

    let analysis_ms = t0.elapsed().as_millis() as u64;

    XrayReport {
        summary: XraySummaryStats {
            workspace_name: snap.workspace_name.clone(),
            total_nodes: snap.total_nodes,
            total_edges: snap.total_edges,
            total_files: snap.files.len(),
            prod_files,
            total_loc,
            prod_loc,
            prod_functions,
            resolved_file_imports: snap.file_deps.len(),
            resolved_fn_calls: snap.fn_calls.len(),
            sql_tables: snap.tables.len(),
        },
        timings: XrayTimingsMs {
            snapshot_load_ms: 0,
            analysis_ms,
            total_ms: analysis_ms,
        },
        layer_laws,
        shadow_table_accesses,
        deviant_calls,
        tangles: tangles_report,
        impostors,
        facade_tunnels,
        loop_lock_hazards,
        co_mutation_anomalies,
        structural_clones,
        missing_peer_checks,
    }
}

impl AnalysisService<'_> {
    /// Loads the compact X-Ray CSR snapshot from `GraphStore` and executes all X-Ray detectors.
    pub fn run_xray(&self, opts: &XrayOptions) -> Result<XrayReport> {
        let t_total = Instant::now();
        let snap = self.store().load_xray_snapshot()?;
        let load_ms = t_total.elapsed().as_millis() as u64;
        let mut rep = analyze_xray_snapshot(&snap, opts);
        rep.timings.snapshot_load_ms = load_ms;
        rep.timings.total_ms = t_total.elapsed().as_millis() as u64;
        Ok(rep)
    }
}

/// Formats an [`XrayReport`] as a clear, human-readable engineering report.
pub fn format_xray_markdown(rep: &XrayReport) -> String {
    let mut out = String::with_capacity(8192);
    let s = &rep.summary;
    let ws = if s.workspace_name.is_empty() {
        "workspace"
    } else {
        s.workspace_name.as_str()
    };

    let _ = writeln!(out, "# Architecture X-Ray: {ws}");
    let _ = writeln!(
        out,
        "{} prod files ({} LOC) | {} nodes, {} edges | {} tables | {}ms\n",
        s.prod_files,
        s.prod_loc,
        s.total_nodes,
        s.total_edges,
        s.sql_tables,
        rep.timings.total_ms,
    );

    // 1. Layer boundary violations
    let _ = writeln!(
        out,
        "## 1. Layer Boundary Violations ({})",
        rep.layer_laws.len()
    );
    if rep.layer_laws.is_empty() {
        let _ = writeln!(out, "None detected.\n");
    } else {
        for law in &rep.layer_laws {
            let _ = writeln!(
                out,
                "- {} -> {} ({:.1}% one-way: {} normal vs {} reverse) [gate: {}]",
                law.upper_module,
                law.lower_module,
                law.purity * 100.0,
                law.forward_edges,
                law.reverse_edges,
                law.suggested_gate.id,
            );
            for (src, dst) in law.violations.iter().take(4) {
                let _ = writeln!(out, "    reverse import: {src} -> {dst}");
            }
        }
        out.push('\n');
    }

    // 2. Circular dependencies & best imports to cut
    let _ = writeln!(
        out,
        "## 2. Circular Dependencies ({} cyclic files, {} mutual pairs, {} multi-file cycles)",
        rep.tangles.total_cyclic_files,
        rep.tangles.two_file_mutual_pairs,
        rep.tangles.multi_file_scc_count,
    );
    if rep.tangles.tangles.is_empty() {
        let _ = writeln!(out, "No multi-file dependency cycles detected.\n");
    } else {
        for (i, t) in rep.tangles.tangles.iter().enumerate() {
            let _ = writeln!(
                out,
                "- Cycle #{}: {} files ({} LOC, {} internal imports, {} module(s); breakable with {} cut(s))",
                i + 1,
                t.file_count,
                t.total_loc,
                t.internal_edges,
                t.modules_spanned.len(),
                t.feedback_arc_count,
            );
            for cut in t.surgical_cuts.iter().take(3) {
                let _ = writeln!(
                    out,
                    "    suggested cut: {} -> {} (untangles {} file(s){})",
                    cut.from_file,
                    cut.to_file,
                    cut.files_freed,
                    if cut.crosses_modules { ", cross-module" } else { "" },
                );
            }
        }
        out.push('\n');
    }

    // 3. Database ownership & paired-write anomalies
    let _ = writeln!(
        out,
        "## 3. Database Ownership & Paired Writes ({} direct-access outliers, {} missing paired writes)",
        rep.shadow_table_accesses.len(),
        rep.co_mutation_anomalies.len(),
    );
    if rep.shadow_table_accesses.is_empty() && rep.co_mutation_anomalies.is_empty() {
        let _ = writeln!(out, "No database ownership or paired-write anomalies detected.\n");
    } else {
        for st in &rep.shadow_table_accesses {
            let _ = writeln!(
                out,
                "- Table '{}' is owned by {} ({}/{} {} functions, {:.0}%) [gate: {}]",
                st.table_name,
                st.owner_module,
                st.owner_fn_count,
                st.total_fn_count,
                if st.write_only_scope { "writer" } else { "accessor" },
                st.ownership_purity * 100.0,
                st.suggested_gate.id,
            );
            for o in &st.outliers {
                let _ = writeln!(
                    out,
                    "    direct {}: {} ({}:{}) in {}",
                    if o.is_write { "writer" } else { "reader" },
                    o.function_name,
                    o.file_path,
                    o.line,
                    o.module,
                );
            }
        }
        for cm in &rep.co_mutation_anomalies {
            let _ = writeln!(
                out,
                "- Writing '{}' usually also updates '{}' ({}/{} call paths, {:.0}%), skipped in:",
                cm.primary_table,
                cm.companion_table,
                cm.shared_writers,
                cm.primary_total_writers,
                cm.co_write_ratio * 100.0,
            );
            for o in &cm.missing_companion_writers {
                let _ = writeln!(
                    out,
                    "    {} ({}:{})",
                    o.function_name, o.file_path, o.line
                );
            }
        }
        out.push('\n');
    }

    // 4. Database / network calls inside loops or locks & swallowed errors
    let _ = writeln!(
        out,
        "## 4. I/O Inside Loops or Locks ({}) & Swallowed Errors ({})",
        rep.loop_lock_hazards.len(),
        rep.deviant_calls.len(),
    );
    if rep.loop_lock_hazards.is_empty() && rep.deviant_calls.is_empty() {
        let _ = writeln!(out, "None detected.\n");
    } else {
        for h in &rep.loop_lock_hazards {
            let _ = writeln!(
                out,
                "- [{}, depth {}] {} ({}:{}) reaches {} ({}) in {} hop(s)",
                h.trigger_kind,
                h.loop_depth,
                h.caller_function,
                h.caller_file,
                h.call_line,
                h.sink_kind,
                h.sink_target,
                h.hop_count,
            );
            let _ = writeln!(out, "    path: {}", h.call_chain.join(" -> "));
        }
        for dc in &rep.deviant_calls {
            let _ = writeln!(
                out,
                "- Ignored error on '{}' ({}): {}/{} callers handle errors ({:.0}%){}",
                dc.target_function,
                dc.target_file,
                dc.total_prod_callers - dc.swallowing_callers,
                dc.total_prod_callers,
                dc.conformity_ratio * 100.0,
                if dc.touches_persistence_or_external { " [DB/external]" } else { "" },
            );
            for c in &dc.deviant_callers {
                let _ = writeln!(
                    out,
                    "    swallowed in: {} ({}:{})",
                    c.caller_function, c.caller_file, c.call_line
                );
            }
        }
        out.push('\n');
    }

    // 5. Misplaced files & pass-through wrappers
    let _ = writeln!(
        out,
        "## 5. Misplaced Files ({}) & Pass-Through Wrappers ({})",
        rep.impostors.len(),
        rep.facade_tunnels.len(),
    );
    if rep.impostors.is_empty() && rep.facade_tunnels.is_empty() {
        let _ = writeln!(out, "None detected.\n");
    } else {
        for imp in &rep.impostors {
            let _ = writeln!(
                out,
                "- {} lives in '{}', but {}/{} dependencies ({:.0}%) point to '{}' (own-module links: {})",
                imp.file_path,
                imp.physical_module,
                imp.topological_module_edges,
                imp.total_edges,
                imp.pull_ratio * 100.0,
                imp.topological_module,
                imp.own_module_edges,
            );
        }
        for ft in &rep.facade_tunnels {
            let _ = writeln!(
                out,
                "- Pass-through wrapper: {} ({} LOC) forwards {} caller file(s) [{}] -> {} target file(s) [{}]",
                ft.file_path,
                ft.loc,
                ft.inbound_files,
                ft.caller_modules.join(", "),
                ft.outbound_files,
                ft.target_modules.join(", "),
            );
        }
        out.push('\n');
    }

    // 6. Duplicate logic & possibly missing calls
    let _ = writeln!(
        out,
        "## 6. Duplicate Logic ({}) & Possibly Missing Calls ({})",
        rep.structural_clones.len(),
        rep.missing_peer_checks.len(),
    );
    if rep.structural_clones.is_empty() && rep.missing_peer_checks.is_empty() {
        let _ = writeln!(out, "None detected.\n");
    } else {
        for cg in &rep.structural_clones {
            let _ = writeln!(
                out,
                "- Similar logic ({} copies across {} modules, complexity {}):",
                cg.instances.len(),
                cg.distinct_modules,
                cg.cyclomatic,
            );
            for inst in cg.instances.iter().take(4) {
                let _ = writeln!(
                    out,
                    "    {} ({}:{}, {} LOC)",
                    inst.function_name,
                    inst.file_path,
                    inst.line,
                    inst.loc,
                );
            }
        }
        for mp in &rep.missing_peer_checks {
            let _ = writeln!(
                out,
                "- Possibly missing call '{}': {}/{} similar functions call it ({:.0}%), omitted in {} ({}:{})",
                mp.expected_callee,
                mp.conforming_peers,
                mp.cohort_size,
                mp.conformity_ratio * 100.0,
                mp.outlier_function,
                mp.outlier_file,
                mp.outlier_line,
            );
        }
    }

    out
}
