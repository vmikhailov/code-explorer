//! Strictly ephemeral inter-pass analysis state (`AnalysisScratch`).
//!
//! All temporary L2–L5 signals live here — keyed by [`NodeIdx`] — and are **never** stored
//! inside `ce_ontology::NodeData`. Dropping `AnalysisScratch` before Phase 6 guarantees zero
//! scratch keys can leak into SQLite `nodes.properties` without any `retain(...)` blacklist.

use ce_ontology::{CallEdgeProps, CallLiteralRole, ParameterNature, RelationshipKind};
use rustc_hash::FxHashMap;
use serde::{Deserialize, Serialize};

use crate::graph::NodeIdx;

/// Unresolved cross-symbol reference emitted in Layer 3/4 and resolved in Stage 5.3.
#[derive(Debug, Clone)]
pub struct ScratchUnresolvedRef {
    pub source: NodeIdx,
    pub target_name: String,
    pub receiver: Option<String>,
    pub kind: RelationshipKind,
    pub line: Option<u32>,
    pub col: Option<u32>,
    pub runtime_family: u8,
}

/// File/function-scoped variable type binding (`var x: OrderService = ...`).
#[derive(Debug, Clone)]
pub struct VarBinding {
    pub scope: NodeIdx,
    pub var_name: String,
    pub type_name: String,
}

/// Layer 3 function parameter signal used by inter-procedural argument propagation (Stage 5.4).
#[derive(Debug, Clone)]
pub struct FnParamSignal {
    pub function: NodeIdx,
    pub position: u16,
    pub name: String,
    pub data_type: Option<String>,
    pub nature: Option<ParameterNature>,
}

/// Layer 3 call-argument slice signal used by constant folding (5.2) and arg propagation (5.4).
#[derive(Debug, Clone)]
pub struct CallSliceSignal {
    pub caller: NodeIdx,
    pub callee_name: String,
    pub receiver: Option<String>,
    pub arg_index: u16,
    pub raw_expr: String,
    pub resolved_value: Option<String>,
    pub role: CallLiteralRole,
    pub line: u32,
}

/// Constant definition (`const API_PREFIX = "/v1"`) scoped to a file.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ConstEntry {
    pub name: String,
    pub value: String,
    pub is_exported: bool,
    /// `true` when extracted from a single-string-argument factory/config call
    /// (e.g. `LINK_GENERATOR('domain-v2')`, `config.get('TOPIC_NAME')`); used only
    /// for service/endpoint/topic target folding, never for literal route rewriting.
    #[serde(default)]
    pub is_call_derived: bool,
}

/// Key-value configuration entry extracted purely from JSON/YAML/TOML/XML/`.env` UAST.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ConfigEntry {
    pub key: String,
    pub value: String,
    pub line: u32,
}

/// Router mount prefix (`app.use("/users", usersRouter)`) applied in Stage 5.1.
#[derive(Debug, Clone)]
pub struct RouteMount {
    pub source_file: NodeIdx,
    pub target_hint: String,
    pub prefix: String,
}

/// Per-file database heuristic hints consumed by Stage 5.6f (`passes/databases.rs`).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct FileDbHints {
    pub imports: Vec<String>,
    pub declared_schemas: Vec<String>,
    pub sql_schemas: Vec<String>,
    pub has_entity: bool,
    pub has_sql_literal: bool,
    pub has_sql_call: bool,
}

/// Auxiliary type hints kept out of persisted `TypeProps`.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct TypeScratchHints {
    pub is_db_context: bool,
    pub framework: Option<String>,
    pub selector: Option<String>,
    pub base_types: Vec<String>,
    #[serde(default)]
    pub bean_names: Vec<String>,
}

/// Auxiliary function hints kept out of persisted `FunctionProps`.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct FunctionScratchHints {
    pub is_extension: bool,
    pub receiver_type: Option<String>,
    pub trait_name: Option<String>,
    /// Maximum loop nesting depth local to this function's own `Scope` nodes.
    pub local_max_loop_depth: u16,
}

/// Unresolved parameterized broker publish/consume sink (`fn(param) -> broker.publish(param)` or
/// `new Worker(queueName, ...)`) captured before Stage 5.2 tombstones unresolved placeholder
/// `Topic` nodes, so Stage 5.6a can propagate concrete caller topics across wrapper functions,
/// interfaces, reflection metadata decorators, and DI token factories.
#[derive(Debug, Clone)]
pub struct DynamicTopicSink {
    pub publisher: NodeIdx,
    pub broker: Option<ce_ontology::BrokerKind>,
    pub raw_channel: String,
    pub is_consumer: bool,
}

/// Class- or method-level decorator site forwarded from Layer 3 for L5 metadata reflection analysis.
#[derive(Debug, Clone)]
pub struct DecoratorSiteSignal {
    pub target: NodeIdx,
    pub owner: Option<NodeIdx>,
    pub name: String,
    pub args: Vec<String>,
    pub is_type_level: bool,
    pub line: u32,
}

/// Parameter-level decorator site (e.g. `constructor(@InjectToken(arg) svc: Wrapper)`)
/// forwarded from Layer 3 for L5 DI token-factory resolution.
#[derive(Debug, Clone)]
pub struct ParamDecoratorSignal {
    pub function: NodeIdx,
    pub param_pos: u16,
    pub param_name: String,
    pub param_type: Option<String>,
    pub decorator_name: String,
    pub arg0: String,
    pub line: u32,
}

/// Resolved inter-procedural broker publish wrapper persisted in `metadata` (`cqrs_wrappers_v1`)
/// so incremental updates retain zero-hack wrapper propagation without re-parsing untouched
/// broker repository files.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BrokerWrapperSeed {
    pub fn_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub broker: Option<String>,
    pub param_pos: u16,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prop_key: Option<String>,
}

/// Ephemeral container holding all inter-pass L2–L5 indexing metadata.
#[derive(Debug, Default)]
pub struct AnalysisScratch {
    pub unresolved_refs: Vec<ScratchUnresolvedRef>,
    pub var_bindings: Vec<VarBinding>,
    pub fn_params: Vec<FnParamSignal>,
    pub call_slices: Vec<CallSliceSignal>,
    pub const_tables: FxHashMap<NodeIdx, Vec<ConstEntry>>,
    pub config_kv: FxHashMap<NodeIdx, Vec<ConfigEntry>>,
    pub route_mounts: Vec<RouteMount>,
    pub global_route_prefixes: FxHashMap<NodeIdx, String>,
    pub file_db_hints: FxHashMap<NodeIdx, FileDbHints>,
    pub type_hints: FxHashMap<NodeIdx, TypeScratchHints>,
    pub fn_hints: FxHashMap<NodeIdx, FunctionScratchHints>,
    pub call_site_props: FxHashMap<(NodeIdx, Option<u32>, Option<u32>, String), CallEdgeProps>,
    pub dynamic_topic_sinks: Vec<DynamicTopicSink>,
    pub decorator_sites: Vec<DecoratorSiteSignal>,
    pub param_decorators: Vec<ParamDecoratorSignal>,
    /// Per-file symbol-level imports: `file_idx -> Vec<(local_name, orig_name, raw_module_specifier)>`.
    pub file_imported_symbols: FxHashMap<NodeIdx, Vec<(String, String, String)>>,
    /// Demand-driven L5 backward provenance facts (`ValueExpr` IR) merged from non-test L3 files.
    pub provenance: crate::provenance::ProvenanceScratch,
    /// Pre-seeded broker wrappers loaded from `metadata.cqrs_wrappers_v1` during incremental scans.
    pub seeded_broker_wrappers: Vec<BrokerWrapperSeed>,
    /// Final resolved broker wrappers exported by `CqrsPass` during full scans for `metadata`.
    pub resolved_broker_wrappers: Vec<BrokerWrapperSeed>,
}
