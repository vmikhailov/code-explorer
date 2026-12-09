//! Data models for the 4-stage Service Blueprint & Parity workflow:
//! `Extract -> Rearchitect -> Dump -> Follow`.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

pub const BLUEPRINT_SCHEMA_VERSION: u32 = 1;

/// Top-level machine- and human-readable service blueprint (`blueprint.yaml`).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ServiceBlueprint {
    pub schema_version: u32,
    pub source: BlueprintSourceMeta,
    pub target: BlueprintTargetMeta,
    pub modules: Vec<BlueprintModule>,
    pub spine: Vec<ConceptSpineEntry>,
    pub contracts: BlueprintContracts,
    #[serde(default)]
    pub layer_rules: Vec<LayerBoundaryRule>,
    pub units: Vec<WorkUnit>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BlueprintSourceMeta {
    pub workspace_name: String,
    pub db_path: String,
    pub languages: Vec<String>,
    pub total_files: usize,
    pub total_nodes: usize,
    pub total_edges: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BlueprintTargetMeta {
    pub language: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workspace_path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notes: Option<String>,
}

/// Target module / crate / project in the service architecture.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BlueprintModule {
    pub name: String,
    pub role: String,
    pub language: String,
    pub rel_dir: String,
    #[serde(default)]
    pub source_projects: Vec<String>,
    #[serde(default)]
    pub allowed_deps: Vec<String>,
    pub symbol_count: usize,
}

/// High-centrality architectural concept/hub that must remain alive and connected in the target
/// graph (prevents silent layer collapse such as dropping UAST).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ConceptSpineEntry {
    pub name: String,
    pub kind: String,
    pub module: String,
    pub source_fan_in: usize,
    pub source_fan_out: usize,
    #[serde(default)]
    pub upstream_modules: Vec<String>,
    #[serde(default)]
    pub downstream_modules: Vec<String>,
    #[serde(default = "default_true")]
    pub required: bool,
    #[serde(default)]
    pub status: ParityItemStatus,
}

#[inline]
fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct BlueprintContracts {
    #[serde(default)]
    pub endpoints: Vec<EndpointContract>,
    #[serde(default)]
    pub entry_points: Vec<EntryPointContract>,
    #[serde(default)]
    pub tables: Vec<DataContract>,
    #[serde(default)]
    pub topics: Vec<DataContract>,
    #[serde(default)]
    pub external_services: Vec<String>,
    #[serde(default)]
    pub public_symbols: Vec<PublicSymbolContract>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EndpointContract {
    pub method: String,
    pub route: String,
    pub module: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub handler: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tables: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub topics: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub external_services: Vec<String>,
    #[serde(default)]
    pub status: ParityItemStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub drop_reason: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EntryPointContract {
    pub name: String,
    pub kind: String,
    pub module: String,
    #[serde(default)]
    pub status: ParityItemStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub drop_reason: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DataContract {
    pub name: String,
    pub kind: String,
    pub writers: usize,
    pub readers: usize,
    #[serde(default)]
    pub status: ParityItemStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub drop_reason: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PublicSymbolContract {
    pub symbol_id: String,
    pub name: String,
    pub kind: String,
    pub module: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file_path: Option<String>,
    pub parameter_count: usize,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub parameters: Vec<String>,
    pub complexity: u32,
    pub call_out_count: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target_symbol: Option<String>,
    #[serde(default)]
    pub status: ParityItemStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub drop_reason: Option<String>,
}

/// Explicit abstraction boundary rule compiled into Semantic Invariant Gates (SIG) on `dump`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LayerBoundaryRule {
    pub id: String,
    pub from_module: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub forbidden_to_modules: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub forbidden_symbol_patterns: Vec<String>,
    pub rationale: String,
}

/// Topologically ordered implementation unit (bottom-up over the module dependency DAG).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WorkUnit {
    pub id: String,
    pub order: usize,
    pub module: String,
    pub title: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub depends_on: Vec<String>,
    #[serde(default)]
    pub symbols: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub endpoints: Vec<String>,
    pub source_complexity: u32,
    pub source_calls: usize,
    #[serde(default)]
    pub status: UnitStatus,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ParityItemStatus {
    #[default]
    Pending,
    Verified,
    Drifted,
    Dropped,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UnitStatus {
    #[default]
    Pending,
    InProgress,
    Verified,
    Dropped,
}

// =============================================================================
// Stage 2: Declarative Rearchitect Specification (`rearchitect.yaml`)
// =============================================================================

/// Declarative transformation rules applied to an extracted [`ServiceBlueprint`]
/// to reshape module boundaries, language, spine concepts, and layer rules while
/// guaranteeing 100% contract and symbol accounting.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct RearchitectSpec {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target_language: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notes: Option<String>,
    /// Direct 1-to-1 module renames (`old_name -> new_name`).
    #[serde(default)]
    pub rename_modules: BTreeMap<String, String>,
    /// Merge several legacy modules into a single cohesive module.
    #[serde(default)]
    pub merge_modules: Vec<ModuleMergeRule>,
    /// Split a monolith/tier module into multiple modules by file path or symbol pattern.
    #[serde(default)]
    pub split_modules: Vec<ModuleSplitRule>,
    /// Introduce net-new architectural modules/concepts (e.g. mandatory `ce-uast` spine crate).
    #[serde(default)]
    pub add_modules: Vec<NewModuleSpec>,
    /// Override allowed outgoing module dependencies (`module -> [allowed_dep, ...]`).
    #[serde(default)]
    pub allowed_deps: BTreeMap<String, Vec<String>>,
    /// Additional explicit abstraction boundary rules.
    #[serde(default)]
    pub layer_rules: Vec<LayerBoundaryRule>,
    /// Explicit human-approved feature/symbol drops (requires non-empty `reason`).
    #[serde(default)]
    pub drop_symbols: Vec<DropRule>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ModuleMergeRule {
    pub sources: Vec<String>,
    pub into: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub role: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rel_dir: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ModuleSplitRule {
    pub source: String,
    pub routes: Vec<SplitRoute>,
    pub fallback_module: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SplitRoute {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path_contains: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub symbol_contains: Option<String>,
    pub target_module: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub role: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NewModuleSpec {
    pub name: String,
    pub role: String,
    pub rel_dir: String,
    #[serde(default)]
    pub allowed_deps: Vec<String>,
    #[serde(default)]
    pub required_in_spine: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DropRule {
    pub pattern: String,
    pub reason: String,
}
