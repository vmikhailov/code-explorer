use serde::{Deserialize, Serialize};

/// Input parameters for `get_task_context`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TaskContextRequest {
    /// Natural-language task description, bug report, or feature request.
    pub task: String,
    /// Optional case-insensitive project/service name or path filter.
    #[serde(default)]
    pub project_filter: Option<String>,
    /// Maximum number of ranked symbols to return (default: 15).
    #[serde(default = "default_max_symbols")]
    pub max_symbols: usize,
    /// Maximum number of ranked files to return (default: 12).
    #[serde(default = "default_max_files")]
    pub max_files: usize,
    /// Maximum number of 1-hop call/dependency neighborhood edges to return (default: 25).
    #[serde(default = "default_max_neighborhood_edges")]
    pub max_neighborhood_edges: usize,
    /// Include test files/symbols even when the task does not mention tests (default: false).
    #[serde(default)]
    pub include_tests: bool,
    /// Optional workspace root used to load `.codeexplorer/domains.json` overrides.
    #[serde(skip)]
    pub workspace_root: Option<std::path::PathBuf>,
}

impl TaskContextRequest {
    /// Creates a request with sensible defaults for a given task description.
    pub fn new(task: impl Into<String>) -> Self {
        Self {
            task: task.into(),
            project_filter: None,
            max_symbols: default_max_symbols(),
            max_files: default_max_files(),
            max_neighborhood_edges: default_max_neighborhood_edges(),
            include_tests: false,
            workspace_root: None,
        }
    }
}

const fn default_max_symbols() -> usize {
    15
}

const fn default_max_files() -> usize {
    12
}

const fn default_max_neighborhood_edges() -> usize {
    25
}

/// Compact, ranked context bundle produced by `get_task_context`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct TaskContextBundle {
    pub task: String,
    pub extracted_keywords: Vec<String>,
    pub exact_identifiers: Vec<String>,
    pub detected_intents: Vec<String>,
    pub architecture_clusters: Vec<ClusterHit>,
    pub symbols: Vec<RankedSymbol>,
    pub files: Vec<RankedFile>,
    #[serde(rename = "readPlan", alias = "read_plan", default)]
    pub read_plan: Vec<ReadPlanEntry>,
    #[serde(
        rename = "inboundCallersAndRoutes",
        alias = "inbound_callers_and_routes",
        skip_serializing_if = "Vec::is_empty",
        default
    )]
    pub inbound_callers_and_routes: Vec<String>,
    #[serde(
        rename = "outboundSideEffects",
        alias = "outbound_side_effects",
        skip_serializing_if = "Vec::is_empty",
        default
    )]
    pub outbound_side_effects: Vec<String>,
    #[serde(
        rename = "serviceMethods",
        alias = "service_methods",
        skip_serializing_if = "Vec::is_empty",
        default
    )]
    pub service_methods: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty", default)]
    pub guardrails: Vec<TaskGuardrailEntry>,
    pub call_neighborhood: Vec<NeighborhoodEdge>,
    pub data_entities: Vec<DataEntityHit>,
    pub summary: String,
}

/// Exact 1-based line range recommended for surgical agent file reading.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReadPlanEntry {
    pub file_path: String,
    pub start_line: i64,
    pub end_line: i64,
    pub symbol: String,
    pub reason: String,
}

/// Applicable Semantic Invariant Gate guardrail for files in the task subgraph.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TaskGuardrailEntry {
    pub gate_id: String,
    pub name: String,
    pub severity: String,
    pub baseline_debt_on_files: usize,
}

/// Architecture project, service, library, or bounded context relevant to the task.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ClusterHit {
    pub name: String,
    pub kind: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub domain: Option<String>,
    pub matched_symbol_count: usize,
    pub score: f32,
}

/// Ranked graph symbol matched against the task keywords and identifiers.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RankedSymbol {
    pub node_id: String,
    pub name: String,
    pub full_name: String,
    pub kind: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub file_path: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub start_line: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub project: Option<String>,
    pub score: f32,
    pub matched_terms: Vec<String>,
}

/// Ranked source file aggregated from matched symbols and cached file intents.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RankedFile {
    pub file_path: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub project: Option<String>,
    pub score: f32,
    pub symbol_count: usize,
    pub top_symbols: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub domain: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub layer: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub intent_summary: Option<String>,
}

/// 1-hop structural relationship around top-ranked seed symbols.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NeighborhoodEdge {
    pub from_id: String,
    pub from_name: String,
    pub from_kind: String,
    pub relationship: String,
    pub to_id: String,
    pub to_name: String,
    pub to_kind: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub file_path: Option<String>,
}

/// Relevant database table, database, topic, or API endpoint discovered for the task.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DataEntityHit {
    pub name: String,
    pub kind: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub file_path: Option<String>,
    pub score: f32,
}

/// Service surface summary (endpoints, published topics, subscribed topics).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ServiceSurface {
    pub service: String,
    pub endpoints: Vec<String>,
    pub publishes: Vec<String>,
    pub subscribes: Vec<String>,
}

/// Service data lineage summary (databases and tables accessed by a service).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ServiceDataLineage {
    pub service: String,
    pub databases: Vec<String>,
    pub tables: Vec<String>,
}

/// Service dependency summary (libraries, outbound service calls, inbound callers).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ServiceDependencies {
    pub service: String,
    pub referenced_libraries: Vec<String>,
    pub calls_services: Vec<String>,
    pub called_by: Vec<String>,
}
