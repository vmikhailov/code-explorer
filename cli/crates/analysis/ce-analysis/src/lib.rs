//! Graph intelligence services: architecture map, dependencies, symbol search,
//! call chains, callers, code impact, data lineage, and affected tests.

pub mod affected_tests;
pub mod architecture;
pub mod calls;
pub mod clusters;
pub mod context_pack;
pub mod error;
pub mod helpers;
pub mod impact;
pub mod leiden;
pub mod lineage;
pub mod models;
pub mod service;
pub mod views;

pub use affected_tests::{
    build_runner_commands_from_groups, format_coverage_markdown, format_impact_markdown,
    parse_diff_hunks,
};
pub use clusters::{
    ClusterBoundaryEdgeDto, PlatformHubDto, SlicedUnitDto, WorkspaceClusterDto,
    WorkspaceClustersReport, WorkspaceSliceReport,
};
pub use context_pack::{
    ContextActiveRule, ContextAnchor, ContextGateRule, ContextGuardrails, ContextPackReport,
    ContextPackRequest, ContextReadPlanEntry, LegacyTrapEntry, ModuleWiringSummary,
    OwningModuleEntry, TableOwnershipSummary, extract_search_concepts,
};
pub use error::{AnalysisError, Result};
pub use models::{
    AffectedTestEntry, AffectedTestGroup, AffectedTestsReport, ArchitectureMapReport,
    CallChainNode, CallChainPath, CallChainReport, CallerEntry, CallersReport, ChangedHunk,
    ChangedSymbolEntry, CodeImpactReport, CoveredClassEntry, DataLineageReport, DependencyScope,
    FindSymbolReport, GraphMetadataReport, ImpactDependent, LineageQueryEntry, NodeUsageEntry,
    NodeUsagesReport, OutputFormat, ProjectArchitectureEntry, ProjectDependenciesReport,
    ProjectDependencyEdge, ProjectDependencySummary, StaticCoverageMethodEntry,
    StaticCoverageReport, SymbolResult, TableLineageEntry, UncoveredClassEntry, WorkspaceStats,
    format_report, to_json, to_yaml,
};
pub use service::AnalysisService;

#[cfg(test)]
mod unit_tests;
