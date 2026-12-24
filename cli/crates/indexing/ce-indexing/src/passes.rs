//! Layer 5 explicit `GraphPass` DAG runner over [`WorkGraph`] and [`AnalysisScratch`].

pub mod arg_propagation;
pub mod attribution;
pub mod backward_provenance;
pub mod caches;
pub mod clusters;
pub mod complexity;
pub mod constants;
pub mod cqrs;
pub mod databases;
pub mod derived_edges;
pub mod infra_isolation;
pub mod jobs_policies;
pub mod late_binding;
pub mod orm_sensitivity;
pub mod route_prefixes;
pub mod symbol_resolution;
pub mod transactions;

use std::time::Instant;

use ce_parser_sdk::ParserRegistry;

use crate::graph::scratch::AnalysisScratch;
use crate::graph::WorkGraph;
use crate::options::{
    IndexOptions, IndexStats, PassSubTiming, PassTelemetry, ScanDiagnostics, ScratchInputCounts,
};
use crate::progress::{ProgressPhase, ProgressTracker};
use crate::semantics::SemanticsRegistry;

/// Lightweight sub-progress reporter scoped to a single [`GraphPass`]'s
/// normalized `[start_frac, end_frac]` window inside its owning [`ProgressPhase`].
pub struct PassProgress<'a> {
    tracker: Option<&'a ProgressTracker>,
    phase: ProgressPhase,
    pass_name: &'static str,
    pass_idx: usize,
    total_passes: usize,
    start_frac: f32,
    end_frac: f32,
}

impl<'a> PassProgress<'a> {
    /// Returns a zero-cost no-op reporter for standalone unit tests calling [`GraphPass::run`].
    #[inline]
    pub const fn noop() -> Self {
        Self {
            tracker: None,
            phase: ProgressPhase::Layer5,
            pass_name: "",
            pass_idx: 0,
            total_passes: 0,
            start_frac: 0.0,
            end_frac: 0.0,
        }
    }

    /// Emits a structured `BlockStarted` event for a logical sub-block inside this pass.
    #[inline]
    pub fn begin_block(&self, local_fraction: f32, event: &'static str) {
        let Some(tracker) = self.tracker else {
            return;
        };
        let f = local_fraction.clamp(0.0, 1.0);
        let phase_frac = self.start_frac + (self.end_frac - self.start_frac) * f;
        tracker.begin_block(self.phase, phase_frac, Some(self.pass_name), event);
    }

    /// Emits a structured intra-block `Tick` with separate `event` name and optional `local_pct`
    /// (`0..=100`). Zero string formatting occurs when throttled/deduplicated.
    #[inline]
    pub fn tick(&self, local_fraction: f32, event: &'static str, local_pct: Option<u8>) {
        let Some(tracker) = self.tracker else {
            return;
        };
        let f = local_fraction.clamp(0.0, 1.0);
        let phase_frac = self.start_frac + (self.end_frac - self.start_frac) * f;
        tracker.report_tick(
            self.phase,
            phase_frac,
            Some(self.pass_name),
            self.pass_idx,
            self.total_passes,
            event,
            local_pct,
        );
    }

    /// Emits a structured `BlockCompleted` event for a logical sub-block inside this pass.
    #[inline]
    pub fn end_block(&self, local_fraction: f32, event: &'static str, detail: Option<&str>) {
        let Some(tracker) = self.tracker else {
            return;
        };
        let f = local_fraction.clamp(0.0, 1.0);
        let phase_frac = self.start_frac + (self.end_frac - self.start_frac) * f;
        tracker.end_block(
            self.phase,
            phase_frac,
            Some(self.pass_name),
            self.pass_idx,
            self.total_passes,
            event,
            detail,
        );
    }

    #[inline]
    pub fn report(&self, local_fraction: f32, message_fn: impl FnOnce() -> String) {
        let Some(tracker) = self.tracker else {
            return;
        };
        let f = local_fraction.clamp(0.0, 1.0);
        let phase_frac = self.start_frac + (self.end_frac - self.start_frac) * f;
        tracker.report_subprogress(
            self.phase,
            phase_frac,
            Some(self.pass_name),
            self.pass_idx,
            self.total_passes,
            message_fn,
        );
    }

    #[inline]
    pub fn milestone(&self, local_fraction: f32, message: impl Into<String>) {
        let Some(tracker) = self.tracker else {
            return;
        };
        let f = local_fraction.clamp(0.0, 1.0);
        let phase_frac = self.start_frac + (self.end_frac - self.start_frac) * f;
        tracker.report_milestone(
            self.phase,
            phase_frac,
            Some(self.pass_name),
            self.pass_idx,
            self.total_passes,
            message,
        );
    }
}

/// Mutable execution context handed to each Layer 5 [`GraphPass`].
pub struct PassContext<'a> {
    pub graph: &'a mut WorkGraph,
    pub scratch: &'a mut AnalysisScratch,
    pub parsers: &'a ParserRegistry,
    pub semantics: &'a SemanticsRegistry,
    pub options: &'a IndexOptions,
}

impl PassContext<'_> {
    /// Returns `true` when intra-pass profiling telemetry is requested via [`IndexOptions::diagnostics`].
    #[inline]
    pub fn profile_enabled(&self) -> bool {
        self.options.diagnostics.is_profile()
    }
}

/// Quantizes pass-local completion to 5% steps (`0, 5, 10, ..., 95, 100`) so
/// inner loops never spam logs with 1%-by-1% updates.
#[inline]
pub(crate) fn local_pct(done: usize, total: usize) -> u8 {
    if total == 0 || done >= total {
        return 100;
    }
    let raw = ((done as f32 / total as f32) * 100.0).clamp(0.0, 99.0) as u8;
    (raw / 5) * 5
}

/// Delta metrics emitted by a single [`GraphPass`] execution.
#[derive(Debug, Default, Clone)]
pub struct PassStats {
    pub nodes_added: usize,
    pub nodes_pruned: usize,
    pub edges_added: usize,
    pub edges_pruned: usize,
    pub refs_resolved: usize,
    pub sub_timings: Vec<PassSubTiming>,
    /// Optional concise completion summary (without trailing duration) emitted as a
    /// subtask milestone when the pass finishes.
    pub summary: Option<String>,
}

impl PassStats {
    #[inline]
    pub fn push_sub_timing(
        &mut self,
        stage: &'static str,
        elapsed_ms: u64,
        detail: Option<String>,
    ) {
        self.sub_timings.push(PassSubTiming {
            stage,
            elapsed_ms,
            detail,
        });
    }
}

/// Uniform interface implemented by every Stage 5.x transformation over `WorkGraph`.
pub trait GraphPass: Send + Sync {
    fn name(&self) -> &'static str;
    fn run(&self, ctx: &mut PassContext<'_>) -> PassStats;
    /// Executes the pass with an intra-pass progress reporter so heavy passes smoothly
    /// advance the percentage inside long loops instead of jumping in blocks.
    fn run_with_progress(
        &self,
        ctx: &mut PassContext<'_>,
        _progress: &PassProgress<'_>,
    ) -> PassStats {
        self.run(ctx)
    }
}

struct PassDescriptor<'p> {
    pass: &'p dyn GraphPass,
    weight: f32,
}

const TOTAL_POST_PARSE_PASSES: usize = 17;

/// Executes Layer 3 cross-file resolution passes (Stages 5.1 → 5.4: route prefixes,
/// constants, global symbol resolution, and inter-procedural call-argument propagation).
pub fn run_l3_resolution_passes(
    options: &IndexOptions,
    parsers: &ParserRegistry,
    semantics: &SemanticsRegistry,
    graph: &mut WorkGraph,
    scratch: &mut AnalysisScratch,
    stats: &mut IndexStats,
    tracker: &ProgressTracker,
) {
    if options.diagnostics.is_profile() {
        let const_entries: usize = scratch.const_tables.values().map(Vec::len).sum();
        let config_kv_entries: usize = scratch.config_kv.values().map(Vec::len).sum();
        let diag = stats
            .diagnostics
            .get_or_insert_with(ScanDiagnostics::default);
        diag.l5_inputs = Some(ScratchInputCounts {
            alive_nodes: graph.alive_node_count(),
            alive_edges: graph.alive_edge_count(),
            unresolved_refs: scratch.unresolved_refs.len(),
            call_slices: scratch.call_slices.len(),
            const_entries,
            const_files: scratch.const_tables.len(),
            var_bindings: scratch.var_bindings.len(),
            config_kv_entries,
            config_kv_files: scratch.config_kv.len(),
            fn_params: scratch.fn_params.len(),
            type_hints: scratch.type_hints.len(),
            fn_hints: scratch.fn_hints.len(),
            call_site_props: scratch.call_site_props.len(),
        });
    }
    let pipeline: [PassDescriptor<'_>; 4] = [
        PassDescriptor { pass: &route_prefixes::RoutePrefixesPass, weight: 0.3 },
        PassDescriptor { pass: &constants::ConstantsPass, weight: 12.0 },
        PassDescriptor { pass: &symbol_resolution::SymbolResolutionPass, weight: 32.0 },
        PassDescriptor { pass: &arg_propagation::ArgPropagationPass, weight: 45.0 },
    ];
    run_pass_batch(
        ProgressPhase::SymbolResolution,
        &pipeline,
        0,
        TOTAL_POST_PARSE_PASSES,
        options,
        parsers,
        semantics,
        graph,
        scratch,
        stats,
        tracker,
    );
}

/// Executes pure Layer 3 cross-file symbol resolution (`SymbolResolutionPass` only)
/// for `--max-layer 3` / `--max-layer 4` scans without running Layer 4/5 passes.
pub fn run_l3_symbol_resolution_only(
    options: &IndexOptions,
    parsers: &ParserRegistry,
    semantics: &SemanticsRegistry,
    graph: &mut WorkGraph,
    scratch: &mut AnalysisScratch,
    stats: &mut IndexStats,
    tracker: &ProgressTracker,
) {
    let pipeline: [PassDescriptor<'_>; 1] = [PassDescriptor {
        pass: &symbol_resolution::SymbolResolutionPass,
        weight: 1.0,
    }];
    run_pass_batch(
        ProgressPhase::SymbolResolution,
        &pipeline,
        0,
        1,
        options,
        parsers,
        semantics,
        graph,
        scratch,
        stats,
        tracker,
    );
}

/// Executes Layer 4 service, resource, and cross-service link identification passes
/// (Stages 5.5 → 5.9: late binding, CQRS, transactions, caches, jobs/policies, ORM,
/// databases, complexity, workload/service attribution, and derived roll-up links).
/// Returns total architectural/derived edges added.
pub fn run_l4_architecture_passes(
    options: &IndexOptions,
    parsers: &ParserRegistry,
    semantics: &SemanticsRegistry,
    graph: &mut WorkGraph,
    scratch: &mut AnalysisScratch,
    stats: &mut IndexStats,
    tracker: &ProgressTracker,
) -> usize {
    let pipeline: [PassDescriptor<'_>; 13] = [
        PassDescriptor { pass: &backward_provenance::BackwardProvenancePass, weight: 0.4 },
        PassDescriptor { pass: &late_binding::LateBindingPass, weight: 0.4 },
        PassDescriptor { pass: &cqrs::CqrsPass, weight: 0.8 },
        PassDescriptor { pass: &transactions::TransactionsPass, weight: 0.4 },
        PassDescriptor { pass: &caches::CachesPass, weight: 0.4 },
        PassDescriptor { pass: &jobs_policies::JobsPoliciesPass, weight: 0.8 },
        PassDescriptor { pass: &orm_sensitivity::OrmSensitivityPass, weight: 0.3 },
        PassDescriptor { pass: &databases::DatabasesPass, weight: 0.8 },
        PassDescriptor { pass: &complexity::ComplexityPass, weight: 0.4 },
        PassDescriptor { pass: &attribution::AttributionPass, weight: 0.4 },
        PassDescriptor { pass: &infra_isolation::InfraIsolationPass, weight: 0.3 },
        PassDescriptor { pass: &derived_edges::DerivedEdgesPass, weight: 5.0 },
        PassDescriptor { pass: &clusters::ClusterPass, weight: 0.5 },
    ];
    run_pass_batch(
        ProgressPhase::Layer4,
        &pipeline,
        4,
        TOTAL_POST_PARSE_PASSES,
        options,
        parsers,
        semantics,
        graph,
        scratch,
        stats,
        tracker,
    )
}

#[allow(clippy::too_many_arguments)]
fn run_pass_batch(
    phase: ProgressPhase,
    pipeline: &[PassDescriptor<'_>],
    pass_offset: usize,
    total_passes: usize,
    options: &IndexOptions,
    parsers: &ParserRegistry,
    semantics: &SemanticsRegistry,
    graph: &mut WorkGraph,
    scratch: &mut AnalysisScratch,
    stats: &mut IndexStats,
    tracker: &ProgressTracker,
) -> usize {
    let total_weight: f32 = pipeline.iter().map(|d| d.weight).sum();
    let mut completed_weight = 0.0_f32;
    let mut total_edges_added = 0usize;

    for (local_idx, desc) in pipeline.iter().enumerate() {
        let global_idx = pass_offset + local_idx;
        let pass = desc.pass;
        let pass_name = pass.name();
        let w = desc.weight;
        let start_frac = if total_weight > 0.0 {
            completed_weight / total_weight
        } else {
            local_idx as f32 / pipeline.len().max(1) as f32
        };
        completed_weight += w;
        let end_frac = if total_weight > 0.0 {
            completed_weight / total_weight
        } else {
            (local_idx + 1) as f32 / pipeline.len().max(1) as f32
        };

        let mut ctx = PassContext {
            graph,
            scratch,
            parsers,
            semantics,
            options,
        };
        let pass_progress = PassProgress {
            tracker: Some(tracker),
            phase,
            pass_name,
            pass_idx: global_idx + 1,
            total_passes,
            start_frac,
            end_frac,
        };

        let t0 = Instant::now();
        let delta = pass.run_with_progress(&mut ctx, &pass_progress);
        let elapsed_ms = t0.elapsed().as_millis() as u64;
        let frac = end_frac;
        total_edges_added += delta.edges_added;

        if pass_name == "5.3_symbol_resolution" {
            stats.unresolved_refs_resolved = delta.refs_resolved;
            tracker.report_milestone(
                phase,
                frac,
                Some(pass_name),
                global_idx + 1,
                total_passes,
                format!(
                    "Resolved {}/{} cross-references ({} edges) in {}ms.",
                    stats.unresolved_refs_resolved,
                    stats.unresolved_refs_total,
                    delta.edges_added,
                    elapsed_ms
                ),
            );
        } else if let Some(ref summary) = delta.summary {
            tracker.report_milestone(
                phase,
                frac,
                Some(pass_name),
                global_idx + 1,
                total_passes,
                format!("{summary} in {elapsed_ms}ms."),
            );
        } else {
            tracker.report_step(
                phase,
                frac,
                Some(pass_name),
                global_idx + 1,
                total_passes,
                format!(
                    "Pass {}/{}: {} ({}ms)",
                    global_idx + 1,
                    total_passes,
                    pass_name,
                    elapsed_ms
                ),
            );
        }
        stats.pass_telemetry.push(PassTelemetry {
            name: pass_name,
            elapsed_ms,
            nodes_added: delta.nodes_added,
            nodes_pruned: delta.nodes_pruned,
            edges_added: delta.edges_added,
            edges_pruned: delta.edges_pruned,
            refs_resolved: delta.refs_resolved,
            sub_timings: delta.sub_timings,
        });
    }
    total_edges_added
}
