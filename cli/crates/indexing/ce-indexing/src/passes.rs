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

    let mut ctx = PassContext {
        graph,
        scratch,
        parsers,
        semantics,
        options,
    };

    for pass in pipeline {
        let t0 = Instant::now();
        let delta = pass.run(&mut ctx);
        let elapsed_ms = t0.elapsed().as_millis() as u64;
        if pass.name() == "5.3_symbol_resolution" {
            stats.unresolved_refs_resolved = delta.refs_resolved;
            options.emit(
                crate::options::log_tags::L5,
                format_args!(
                    "Resolved {}/{} global cross-references ({} edges) in {}ms.",
                    stats.unresolved_refs_resolved,
                    stats.unresolved_refs_total,
                    delta.edges_added,
                    elapsed_ms
                ),
            );
        }
        stats.pass_telemetry.push(PassTelemetry {
            name: pass.name(),
            elapsed_ms,
            nodes_added: delta.nodes_added,
            nodes_pruned: delta.nodes_pruned,
            edges_added: delta.edges_added,
            edges_pruned: delta.edges_pruned,
            refs_resolved: delta.refs_resolved,
        });
    }
}
