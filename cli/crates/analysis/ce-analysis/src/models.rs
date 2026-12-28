//! Response and request models for `ce-analysis`, serializable to YAML and JSON.

use serde::{Deserialize, Serialize};

use crate::error::Result;

/// Output serialization format for analysis reports.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum OutputFormat {
    #[default]
    Yaml,
    Json,
}

impl OutputFormat {
    /// Parse a format string (`"yaml"` or `"json"`), case-insensitively.
    pub fn parse(s: &str) -> Self {
        if s.trim().eq_ignore_ascii_case("json") {
            Self::Json
        } else {
            Self::Yaml
        }
    }
}

/// Format any serializable analysis report to YAML or pretty JSON.
pub fn format_report<T: Serialize>(value: &T, format: OutputFormat) -> Result<String> {
    match format {
        OutputFormat::Yaml => Ok(serde_yaml::to_string(value)?),
        OutputFormat::Json => Ok(serde_json::to_string_pretty(value)?),
    }
}

/// Convenience helper to format a report directly as YAML.
pub fn to_yaml<T: Serialize>(value: &T) -> Result<String> {
    Ok(serde_yaml::to_string(value)?)
}

/// Convenience helper to format a report directly as JSON.
pub fn to_json<T: Serialize>(value: &T) -> Result<String> {
    Ok(serde_json::to_string_pretty(value)?)
}

// ---------------------------------------------------------------------------
// 1. Architecture Map
// ---------------------------------------------------------------------------

/// High-level workspace statistics in the architecture map.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct WorkspaceStats {
    pub total_projects: usize,
    pub total_files: u64,
    pub total_nodes: u64,
    pub total_project_dependencies: u64,
}

/// Architectural inventory entry for a single project/module.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ProjectArchitectureEntry {
    pub name: String,
    #[serde(skip_serializing_if = "String::is_empty", default)]
    pub language: String,
    #[serde(skip_serializing_if = "String::is_empty", default)]
    pub path: String,
    pub layer: String,
    #[serde(skip_serializing_if = "is_false", default)]
    pub is_library: bool,
    #[serde(skip_serializing_if = "Vec::is_empty", default)]
    pub dependencies: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty", default)]
    pub databases: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty", default)]
    pub ingress: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty", default)]
    pub egress: Vec<String>,
}

/// Output of `get_architecture_map` (`overview` view).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ArchitectureMapReport {
    pub workspace: String,
    #[serde(skip_serializing_if = "String::is_empty", default)]
    pub path: String,
    pub stats: WorkspaceStats,
    pub projects: Vec<ProjectArchitectureEntry>,
    #[serde(skip_serializing_if = "Vec::is_empty", default)]
    pub databases: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty", default)]
    pub external_services: Vec<String>,
}

// ---------------------------------------------------------------------------
// 2. Project Dependencies
// ---------------------------------------------------------------------------

/// Scope filter for `get_project_dependencies`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum DependencyScope {
    #[default]
    All,
    Runtime,
    Build,
}

impl DependencyScope {
    pub fn parse(s: &str) -> Self {
        let trimmed = s.trim();
        if trimmed.eq_ignore_ascii_case("runtime") {
            Self::Runtime
        } else if trimmed.eq_ignore_ascii_case("build") {
            Self::Build
        } else {
            Self::All
        }
    }
}

/// Directed project-to-project or project-to-package dependency edge.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProjectDependencyEdge {
    pub project: String,
    pub dependency: String,
    pub dependency_type: String,
    #[serde(skip_serializing_if = "String::is_empty", default)]
    pub version: String,
    #[serde(skip_serializing_if = "String::is_empty", default)]
    pub scope: String,
}

/// Per-project inbound/outbound dependency summary when `project_filter` is provided.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProjectDependencySummary {
    pub project: String,
    pub total_outgoing: usize,
    pub more_outgoing: usize,
    pub outgoing_dependencies: Vec<String>,
    pub incoming_dependencies: Vec<String>,
}

/// Output of `get_project_dependencies`.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ProjectDependenciesReport {
    pub total_edges: usize,
    pub truncated: bool,
    #[serde(skip_serializing_if = "Vec::is_empty", default)]
    pub edges: Vec<ProjectDependencyEdge>,
    #[serde(skip_serializing_if = "Vec::is_empty", default)]
    pub projects: Vec<ProjectDependencySummary>,
}

// ---------------------------------------------------------------------------
// 3. Find Symbol
// ---------------------------------------------------------------------------

/// Single ranked symbol match returned by `find_symbol`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SymbolResult {
    pub kind: String,
    pub name: String,
    #[serde(skip_serializing_if = "String::is_empty", default)]
    pub full_name: String,
    #[serde(skip_serializing_if = "String::is_empty", default)]
    pub file_path: String,
    pub start_line: i64,
    #[serde(skip_serializing_if = "is_zero_i64", default)]
    pub end_line: i64,
    #[serde(skip_serializing_if = "String::is_empty", default)]
    pub project: String,
    pub score: f32,
}

/// Output of `find_symbol`.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct FindSymbolReport {
    pub query: String,
    pub total_matches: usize,
    pub matches: Vec<SymbolResult>,
}

// ---------------------------------------------------------------------------
// 4. Call Chain & Callers
// ---------------------------------------------------------------------------

/// A single node along a directed call chain.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CallChainNode {
    pub id: String,
    pub name: String,
    #[serde(skip_serializing_if = "String::is_empty", default)]
    pub symbol: String,
    #[serde(skip_serializing_if = "String::is_empty", default)]
    pub file_path: String,
    #[serde(skip_serializing_if = "is_zero_i64", default)]
    pub start_line: i64,
}

/// One discovered path from `start_function` to `end_function`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CallChainPath {
    pub depth: usize,
    pub nodes: Vec<CallChainNode>,
}

/// Output of `get_call_chain`.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct CallChainReport {
    pub start_function: String,
    pub end_function: String,
    pub max_depth: usize,
    pub chains_found: usize,
    pub chains: Vec<CallChainPath>,
}

/// One inbound caller/reference targeting a symbol or resource.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CallerEntry {
    pub target_name: String,
    pub target_kind: String,
    pub caller_name: String,
    pub caller_kind: String,
    pub relationship: String,
    #[serde(skip_serializing_if = "String::is_empty", default)]
    pub project_name: String,
    #[serde(skip_serializing_if = "String::is_empty", default)]
    pub location: String,
}

/// One candidate returned when a bare symbol name matches declarations in multiple projects.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AmbiguousMatch {
    pub symbol: String,
    pub kind: String,
    #[serde(skip_serializing_if = "String::is_empty", default)]
    pub project: String,
    #[serde(skip_serializing_if = "String::is_empty", default)]
    pub file: String,
    #[serde(skip_serializing_if = "is_zero_i64", default)]
    pub line: i64,
}

/// Output of `get_callers`.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct CallersReport {
    pub target: String,
    #[serde(default = "default_true")]
    pub resolved: bool,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub status: Option<String>,
    pub include_tests: bool,
    pub total_callers: usize,
    pub more_callers: usize,
    pub callers: Vec<CallerEntry>,
    #[serde(skip_serializing_if = "Vec::is_empty", default)]
    pub ambiguous_matches: Vec<AmbiguousMatch>,
    #[serde(skip_serializing_if = "Vec::is_empty", default)]
    pub suggestions: Vec<String>,
}

// ---------------------------------------------------------------------------
// 5. Analyze Code Impact
// ---------------------------------------------------------------------------

/// One direct or transitive dependent affected by modifying a symbol.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ImpactDependent {
    pub dependent_type: String,
    pub dependent_name: String,
    pub relationship: String,
    pub hop: usize,
    pub is_test: bool,
    #[serde(skip_serializing_if = "String::is_empty", default)]
    pub project_name: String,
    #[serde(skip_serializing_if = "String::is_empty", default)]
    pub location: String,
}

/// Output of `analyze_code_impact`.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct CodeImpactReport {
    pub symbol: String,
    #[serde(default = "default_true")]
    pub resolved: bool,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub status: Option<String>,
    #[serde(skip_serializing_if = "String::is_empty", default)]
    pub risk_level: String,
    pub total_dependents: usize,
    pub more_dependents: usize,
    pub direct_dependents: Vec<ImpactDependent>,
    pub transitive_dependents: Vec<ImpactDependent>,
    #[serde(skip_serializing_if = "Vec::is_empty", default)]
    pub impacted_files: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty", default)]
    pub impacted_projects: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty", default)]
    pub ambiguous_matches: Vec<AmbiguousMatch>,
    #[serde(skip_serializing_if = "Vec::is_empty", default)]
    pub suggestions: Vec<String>,
}

// ---------------------------------------------------------------------------
// 6. Inspect Data Lineage
// ---------------------------------------------------------------------------

/// A SQL or ORM query referencing a database table.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LineageQueryEntry {
    pub name: String,
    #[serde(skip_serializing_if = "String::is_empty", default)]
    pub file_path: String,
    #[serde(skip_serializing_if = "String::is_empty", default)]
    pub sql: String,
}

/// Complete lineage summary for one database table.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct TableLineageEntry {
    pub table_name: String,
    #[serde(skip_serializing_if = "Vec::is_empty", default)]
    pub entities: Vec<String>,
    pub writers_count: usize,
    #[serde(skip_serializing_if = "Vec::is_empty", default)]
    pub writers: Vec<String>,
    pub readers_count: usize,
    #[serde(skip_serializing_if = "Vec::is_empty", default)]
    pub readers: Vec<String>,
    pub upstream_callers_count: usize,
    #[serde(skip_serializing_if = "Vec::is_empty", default)]
    pub upstream_callers: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty", default)]
    pub queries: Vec<LineageQueryEntry>,
    #[serde(skip_serializing_if = "Vec::is_empty", default)]
    pub references_tables: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty", default)]
    pub referenced_by_tables: Vec<String>,
    #[serde(skip_serializing_if = "String::is_empty", default)]
    pub sub_kind: String,
    #[serde(skip_serializing_if = "String::is_empty", default)]
    pub columns: String,
}

/// Output of `inspect_data_lineage`.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct DataLineageReport {
    pub query: String,
    pub tables_matched: usize,
    pub tables: Vec<TableLineageEntry>,
}

// ---------------------------------------------------------------------------
// 7. Get Affected Tests
// ---------------------------------------------------------------------------

/// A production or test symbol resolved from modified file paths / symbol names.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChangedSymbolEntry {
    pub id: String,
    pub name: String,
    pub kind: String,
    #[serde(skip_serializing_if = "String::is_empty", default)]
    pub file_path: String,
    pub start_line: i64,
}

/// A test method transitively reaching one or more modified symbols.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AffectedTestEntry {
    pub test_name: String,
    #[serde(skip_serializing_if = "String::is_empty", default)]
    pub test_symbol: String,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub class_name: Option<String>,
    #[serde(skip_serializing_if = "String::is_empty", default)]
    pub file_path: String,
    pub start_line: i64,
    pub framework: String,
    pub depth: usize,
    pub reason: String,
    pub call_path: Vec<String>,
    pub affected_target: String,
}

/// A unified git-diff hunk line range for a modified file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChangedHunk {
    pub file: String,
    pub start_line: i64,
    pub end_line: i64,
}

/// A group of affected tests belonging to a single test class or test file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AffectedTestGroup {
    pub group_name: String,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub class_name: Option<String>,
    pub file_path: String,
    pub test_framework: String,
    pub affected_test_count: usize,
    pub total_test_count: usize,
    pub all_tests_affected: bool,
    pub methods: Vec<AffectedTestEntry>,
}

/// Output of `get_affected_tests`.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct AffectedTestsReport {
    pub changed_symbols_count: usize,
    pub affected_tests_count: usize,
    pub changed_symbols: Vec<ChangedSymbolEntry>,
    pub affected_tests: Vec<AffectedTestEntry>,
    #[serde(skip_serializing_if = "Vec::is_empty", default)]
    pub affected_test_classes: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty", default)]
    pub groups: Vec<AffectedTestGroup>,
    #[serde(
        rename = "runnerCommands",
        alias = "runner_commands",
        skip_serializing_if = "std::collections::BTreeMap::is_empty",
        default
    )]
    pub runner_commands: std::collections::BTreeMap<String, String>,
}

/// Static test coverage summary (`ce test --coverage-status`).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct StaticCoverageReport {
    pub mode: String,
    pub coverage_status: String,
    pub total_classes: usize,
    pub covered_classes_count: usize,
    pub uncovered_classes_count: usize,
    pub class_coverage_percentage: f64,
    pub total_methods: usize,
    pub covered_methods_count: usize,
    pub uncovered_methods_count: usize,
    pub method_coverage_percentage: f64,
    #[serde(skip_serializing_if = "Vec::is_empty", default)]
    pub covered_classes: Vec<CoveredClassEntry>,
    #[serde(skip_serializing_if = "Vec::is_empty", default)]
    pub uncovered_classes: Vec<UncoveredClassEntry>,
    pub methods: Vec<StaticCoverageMethodEntry>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CoveredClassEntry {
    pub name: String,
    pub file_path: String,
    pub project: String,
    pub covered_methods_count: usize,
    pub total_methods_count: usize,
    pub method_coverage_percentage: f64,
    pub total_covering_tests: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UncoveredClassEntry {
    pub name: String,
    pub file_path: String,
    pub project: String,
    pub method_count: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StaticCoverageMethodEntry {
    pub name: String,
    pub symbol: String,
    pub file_path: String,
    pub start_line: i64,
    pub covered: bool,
    pub covering_tests_count: usize,
}

/// Summary metadata for the indexed graph (`get_metadata`).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct GraphMetadataReport {
    pub total_nodes: u64,
    pub total_edges: u64,
}

/// Single inbound/outbound usage edge for a graph node (`get_node_usages`).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NodeUsageEntry {
    pub source_id: String,
    pub source_name: String,
    pub source_kind: String,
    pub relationship: String,
    #[serde(skip_serializing_if = "String::is_empty", default)]
    pub file_path: String,
}

/// All usages targeting a graph node (`get_node_usages`).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct NodeUsagesReport {
    pub target_id: String,
    pub target_name: String,
    pub target_kind: String,
    pub total: usize,
    pub usages: Vec<NodeUsageEntry>,
}

fn is_zero_i64(v: &i64) -> bool {
    *v == 0
}

fn is_false(v: &bool) -> bool {
    !*v
}

fn default_true() -> bool {
    true
}
