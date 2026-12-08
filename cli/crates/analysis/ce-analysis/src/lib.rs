//! Graph intelligence services: architecture map, dependencies, symbol search,
//! call chains, callers, code impact, data lineage, and affected tests.

pub mod affected_tests;
pub mod architecture;
pub mod calls;
pub mod clusters;
pub mod error;
pub mod helpers;
pub mod impact;
pub mod leiden;
pub mod lineage;
pub mod models;
pub mod service;
pub mod views;

pub use clusters::{
    ClusterBoundaryEdgeDto, PlatformHubDto, SlicedUnitDto, WorkspaceClusterDto,
    WorkspaceClustersReport, WorkspaceSliceReport,
};
pub use error::{AnalysisError, Result};
pub use models::{
    AffectedTestEntry, AffectedTestsReport, ArchitectureMapReport, CallChainNode, CallChainPath,
    CallChainReport, CallerEntry, CallersReport, ChangedSymbolEntry, CodeImpactReport,
    DataLineageReport, DependencyScope, FindSymbolReport, ImpactDependent, LineageQueryEntry,
    OutputFormat, ProjectArchitectureEntry, ProjectDependenciesReport, ProjectDependencyEdge,
    ProjectDependencySummary, StaticCoverageMethodEntry, StaticCoverageReport, SymbolResult,
    TableLineageEntry, WorkspaceStats, format_report, to_json, to_yaml,
};
pub use service::AnalysisService;

#[cfg(test)]
mod unit_tests;
