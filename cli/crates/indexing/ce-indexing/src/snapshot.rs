//! Versioned per-file (`FileSnapshot`) and per-manifest (`ManifestSnapshot`) cache records.
//!
//! Uses file-local `LocalNodeIdx(u32)` handles so merging cached snapshots into [`WorkGraph`]
//! is pure integer rebasing with zero re-parsing of unchanged files.

use ce_ontology::{
    CallLiteralRole, EdgeData, GraphNode, NodeKind, ParameterNature, RelationshipKind,
};
use serde::{Deserialize, Serialize};

use crate::graph::scratch::{
    ConfigEntry, ConstEntry, FileDbHints, FunctionScratchHints, TypeScratchHints,
};

/// Bump whenever [`FileSnapshot`] or [`ManifestSnapshot`] layout changes.
pub const SNAPSHOT_FORMAT_VERSION: u32 = 1;

/// Wrapper stored in `file_registry.snapshot_json`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum StoredSnapshot {
    File(Box<FileSnapshot>),
    Manifest(Box<ManifestSnapshot>),
}

/// File-local dense node index inside a [`FileSnapshot`] (rebased to `NodeIdx` on merge).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[repr(transparent)]
pub struct LocalNodeIdx(pub u32);

impl LocalNodeIdx {
    #[inline]
    pub const fn index(self) -> usize {
        self.0 as usize
    }
}

/// Edge connecting two nodes inside the same snapshot, or targeting a file-local node from a
/// sentinel (`FILE_NODE_LOCAL = LocalNodeIdx(0)` represents the owning `File` node).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LocalEdge {
    pub from: LocalNodeIdx,
    pub to: LocalNodeIdx,
    pub kind: RelationshipKind,
    #[serde(default, skip_serializing_if = "EdgeData::is_none")]
    pub data: EdgeData,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LocalUnresolvedRef {
    pub source: LocalNodeIdx,
    pub target_name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub receiver: Option<String>,
    pub kind: RelationshipKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub line: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub col: Option<u32>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LocalVarBinding {
    pub scope: LocalNodeIdx,
    pub var_name: String,
    pub type_name: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LocalFnParam {
    pub function: LocalNodeIdx,
    pub position: u16,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub data_type: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub nature: Option<ParameterNature>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LocalCallSlice {
    pub caller: LocalNodeIdx,
    pub callee_name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub receiver: Option<String>,
    pub arg_index: u16,
    pub raw_expr: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resolved_value: Option<String>,
    pub role: CallLiteralRole,
    pub line: u32,
}

/// Owned, cacheable call-site record captured during Layer 3 extraction so Layer 4
/// `ExtensionRegistry` rules can re-run without Tree-sitter re-parsing when only project
/// dependencies change.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CachedCallSite {
    pub enclosing: LocalNodeIdx,
    pub receiver: String,
    pub method: String,
    pub args: Vec<CachedArg>,
    pub line: u32,
    pub col: u32,
}

/// Owned argument literal/expression inside [`CachedCallSite`] / [`CachedDecoratorSite`].
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CachedArg {
    pub raw: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub string_value: Option<String>,
    pub is_numeric: bool,
}

/// Owned decorator/attribute record captured during Layer 3 extraction.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CachedDecoratorSite {
    pub target: LocalNodeIdx,
    pub owner: LocalNodeIdx,
    pub target_name: String,
    pub name: String,
    pub args: Vec<CachedArg>,
    pub is_type_level: bool,
    pub line: u32,
}

/// Owned `Member` type annotation record captured during Layer 3 extraction (e.g. `DbSet<Order>`).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CachedMemberTypeSite {
    pub owner: LocalNodeIdx,
    pub member: LocalNodeIdx,
    pub member_name: String,
    pub type_raw: String,
    pub line: u32,
}

/// Owned base-type clause record captured during Layer 3 extraction.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CachedBaseTypeSite {
    pub owner: LocalNodeIdx,
    pub owner_name: String,
    pub base_raw: String,
    pub is_interface: bool,
    pub line: u32,
}

/// Owned SQL statement extracted directly from `NodePayload::SqlStatement` or SQL string literals.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CachedSqlSite {
    pub enclosing: LocalNodeIdx,
    pub operation: String,
    pub raw_sql: String,
    pub line: u32,
}

/// Owned Layer 3 semantic inputs retained in [`Layer3FilePayload`].
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct CachedFileSemantics {
    pub imports: Vec<String>,
    pub calls: Vec<CachedCallSite>,
    pub decorators: Vec<CachedDecoratorSite>,
    pub member_types: Vec<CachedMemberTypeSite>,
    pub base_types: Vec<CachedBaseTypeSite>,
    pub sql_sites: Vec<CachedSqlSite>,
    pub has_top_level_statements: bool,
    pub first_top_level_line: Option<u32>,
}

/// Pure Layer 3 extraction result for one file (`LocalNodeIdx(0)` is reserved for the `File` node).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Layer3FilePayload {
    pub file_language: Option<String>,
    pub file_namespace: Option<String>,
    pub file_loc: u32,
    pub is_test: bool,
    pub runtime_family: u8,
    /// Layer 3 nodes starting at `LocalNodeIdx(1)` (`LocalNodeIdx(0)` = owning Layer 1 `File`).
    pub nodes: Vec<GraphNode>,
    pub edges: Vec<LocalEdge>,
    pub unresolved_refs: Vec<LocalUnresolvedRef>,
    pub var_bindings: Vec<LocalVarBinding>,
    pub fn_params: Vec<LocalFnParam>,
    pub call_slices: Vec<LocalCallSlice>,
    pub consts: Vec<ConstEntry>,
    pub config_kv: Vec<ConfigEntry>,
    pub type_hints: Vec<(LocalNodeIdx, TypeScratchHints)>,
    pub fn_hints: Vec<(LocalNodeIdx, FunctionScratchHints)>,
    pub semantics: CachedFileSemantics,
}

/// Edge connecting an L4 node (`l4_idx`) or L3 node (`l3_idx`) inside [`Layer4FilePayload`].
#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum SnapshotNodeRef {
    File,
    Layer3(LocalNodeIdx),
    Layer4(u32),
    /// Global/shared node referenced by canonical ID (e.g. `Table`, `Database`, `Topic`).
    ById(String),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Layer4Edge {
    pub from: SnapshotNodeRef,
    pub to: SnapshotNodeRef,
    pub kind: RelationshipKind,
    #[serde(default, skip_serializing_if = "EdgeData::is_none")]
    pub data: EdgeData,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LocalRouteMount {
    pub target_hint: String,
    pub prefix: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Layer4UnresolvedRef {
    pub source: SnapshotNodeRef,
    pub target_name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub receiver: Option<String>,
    pub kind: RelationshipKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub line: Option<u32>,
}

/// Pure Layer 4 semantic extraction output for one file.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Layer4FilePayload {
    pub nodes: Vec<GraphNode>,
    pub edges: Vec<Layer4Edge>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub unresolved_refs: Vec<Layer4UnresolvedRef>,
    pub route_mounts: Vec<LocalRouteMount>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub global_route_prefix: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub db_hints: Option<FileDbHints>,
}

/// Complete cached snapshot for a single source or config file.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FileSnapshot {
    pub format_version: u32,
    pub parser_id: String,
    pub rel_path: String,
    pub content_hash: String,
    pub layer3: Layer3FilePayload,
    /// Hash of `(owner_project_id, sorted project_packages, semantics_version)`.
    pub layer4_context_hash: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub layer4: Option<Layer4FilePayload>,
}

/// Kind of manifest declaration extracted from a manifest `UastArena`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ManifestKind {
    Workspace,
    Project,
    PropertySheet,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ManifestDependency {
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scope: Option<String>,
    pub is_workspace_inherited: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ManifestProjectRef {
    pub target_path: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub alias: Option<String>,
    pub is_workspace_member: bool,
}

/// Single parsed manifest/workspace/property-sheet declaration lowered from manifest `UastArena`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ParsedManifestData {
    pub kind: ManifestKind,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub package_name: Option<String>,
    pub ecosystem: String,
    pub project_type: String,
    pub role: NodeKind,
    pub is_test: bool,
    pub is_aggregator: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub extends: Option<String>,
    pub dependencies: Vec<ManifestDependency>,
    pub project_refs: Vec<ManifestProjectRef>,
    pub properties: Vec<(String, String)>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub excluded_paths: Vec<String>,
}

/// Cached pure extraction output for a single project/workspace manifest file.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ManifestSnapshot {
    pub format_version: u32,
    pub parser_id: String,
    pub rel_path: String,
    pub rel_dir: String,
    pub content_hash: String,
    pub declarations: Vec<ParsedManifestData>,
}
