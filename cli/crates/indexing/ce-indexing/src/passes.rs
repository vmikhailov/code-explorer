//! Layer 5 explicit `GraphPass` DAG runner over [`WorkGraph`] and [`AnalysisScratch`].

pub mod arg_propagation;
pub mod attribution;
pub mod caches;
pub mod complexity;
pub mod constants;
pub mod cqrs;
pub mod databases;
pub mod derived_edges;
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
use crate::options::{IndexOptions, IndexStats, PassTelemetry};
use crate::progress::{ProgressPhase, ProgressTracker, layer5_pass_weight};
use crate::semantics::SemanticsRegistry;

/// Mutable execution context handed to each Layer 5 [`GraphPass`].
pub struct PassContext<'a> {
    pub graph: &'a mut WorkGraph,
    pub scratch: &'a mut AnalysisScratch,
    pub parsers: &'a ParserRegistry,
    pub semantics: &'a SemanticsRegistry,
    pub options: &'a IndexOptions,
}

/// Delta metrics emitted by a single [`GraphPass`] execution.
#[derive(Debug, Default, Clone, Copy)]
pub struct PassStats {
    pub nodes_added: usize,
    pub nodes_pruned: usize,
    pub edges_added: usize,
    pub edges_pruned: usize,
    pub refs_resolved: usize,
}

/// Uniform interface implemented by every Stage 5.x transformation over `WorkGraph`.
pub trait GraphPass: Send + Sync {
    fn name(&self) -> &'static str;
    fn run(&self, ctx: &mut PassContext<'_>) -> PassStats;
}

/// Executes all canonical Layer 5 passes (Stages 5.1 → 5.9) in strict deterministic order.
pub fn run_layer5_passes(
    options: &IndexOptions,
    parsers: &ParserRegistry,
    semantics: &SemanticsRegistry,
    graph: &mut WorkGraph,
    scratch: &mut AnalysisScratch,
    stats: &mut IndexStats,
    tracker: &ProgressTracker,
) {
    let pipeline: [&dyn GraphPass; 14] = [
        &route_prefixes::RoutePrefixesPass,
        &constants::ConstantsPass,
        &symbol_resolution::SymbolResolutionPass,
        &arg_propagation::ArgPropagationPass,
        &late_binding::LateBindingPass,
        &cqrs::CqrsPass,
        &transactions::TransactionsPass,
        &caches::CachesPass,
        &jobs_policies::JobsPoliciesPass,
        &orm_sensitivity::OrmSensitivityPass,
        &databases::DatabasesPass,
        &complexity::ComplexityPass,
        &attribution::AttributionPass,
        &derived_edges::DerivedEdgesPass,
    ];

    let total_passes = pipeline.len();
    let total_weight: f32 = pipeline
        .iter()
        .map(|p| layer5_pass_weight(p.name()))
        .sum();
    let mut completed_weight = 0.0_f32;

    let mut ctx = PassContext {
        graph,
        scratch,
        parsers,
        semantics,
        options,
    };

    for (idx, pass) in pipeline.into_iter().enumerate() {
        let pass_name = pass.name();
        let t0 = Instant::now();
        let delta = pass.run(&mut ctx);
        let elapsed_ms = t0.elapsed().as_millis() as u64;
        completed_weight += layer5_pass_weight(pass_name);
        let frac = if total_weight > 0.0 {
            completed_weight / total_weight
        } else {
            (idx + 1) as f32 / total_passes as f32
        };

        if pass_name == "5.3_symbol_resolution" {
            stats.unresolved_refs_resolved = delta.refs_resolved;
            tracker.report_step(
                ProgressPhase::Layer5,
                frac,
                Some(pass_name),
                idx + 1,
                total_passes,
                format!(
                    "Resolved {}/{} global cross-references ({} edges) in {}ms",
                    stats.unresolved_refs_resolved,
                    stats.unresolved_refs_total,
                    delta.edges_added,
                    elapsed_ms
                ),
            );
        } else {
            tracker.report_step(
                ProgressPhase::Layer5,
                frac,
                Some(pass_name),
                idx + 1,
                total_passes,
                format!(
                    "Pass {}/{}: {} ({}ms)",
                    idx + 1,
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
        });
    }
}
