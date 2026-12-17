# Indexer v2 (`ce-indexer-v2`) Pipeline Architecture Specification

- **Status:** Active Normative Standard (Companion to [`parser-architecture.md`](./parser-architecture.md))
- **Applies To:** `ce-ontology`, `ce-semantics`, `ce-indexer-v2`, `ce-storage`, `ce-cli` *(retires legacy `ce-indexing` once complete)*
- **Core Invariant:** **Pure UAST in — Typed Ontology (`NodeData`) + Opaque Handles (`NodeIdx`) inside — Canonical `graph.db` out.**

---

## 1. Fundamental Architectural Principles

[`parser-architecture.md`](./parser-architecture.md) enforces that every `FileParser` and `ProjectParser` is a pure function `1 file (&str) -> ParseResult<(UastArena, NodeId)>`. This document defines everything **downstream of `UastArena`**: turning manifest and source UAST trees into a deterministic, queryable, incrementally maintainable SQLite knowledge graph (`graph.db`).

> [!IMPORTANT]
> **The Five Laws of `ce-indexer-v2`:**
> 1. **Typed Ontology Over String Maps:** Every graph node carries a strongly-typed `ce_ontology::NodeData` variant — **never** a stringly-typed `Vec<(String, serde_json::Value)>` property bag. There are zero alias keys (`loc` vs `line_count`, `decorators` vs `annotations`, `type_kind` vs `kind`) and zero language-specific persistence exceptions (`if is_rust`).
> 2. **Persisted Graph ≠ Scratch State:** Intermediate L2–L5 analysis signals (`const_kv`, `config_kv`, `db_imports`, `route_mounts`, `var_bindings`, `fn_params`, `call_slices`, `unresolved_refs`) live exclusively in a typed `AnalysisScratch` side-table keyed by `NodeIdx(u32)`. Before persistence, `AnalysisScratch` is simply dropped — **zero** property blacklists or post-hoc `retain(...)` scrubbing.
> 3. **Opaque Integer Handles (`NodeIdx(u32)`):** Inside `WorkGraph`, every edge, index, and scratch record points to `NodeIdx(u32)`, never `String` IDs. Updating a node's canonical ID (e.g. prepending a router mount prefix to an `Endpoint`) updates a single entry in `O(1)` with **zero** edge scanning, and `NodeIdx` maps directly to SQLite `nodes.nid` on bulk write.
> 4. **Strict Monotonic Layering (`L1 -> L2 -> L3 -> L4 -> L5`):** Every `NodeKind` and `RelationshipKind` has a single canonical creator stage. When `--max-layer N` is set, stages `> N` simply **do not execute**. Late deletion (`retain_layers_1_to_3`) does not exist.
> 5. **Single Disk Read (Zero `std::fs` in L4/L5):** Source, manifest, and config files are read **once** during ingestion. Config enrichment (`appsettings.json`, `wrangler.toml`, `application.yml`, `.env`) operates solely on `UastArena` produced by `parsers/common` — never by re-reading files from disk in Layer 4.

### 1.1 Legacy `ce-indexing` Defects Being Retired

`ce-indexer-v2` is built from scratch in a separate crate (`cli/crates/ce-indexer-v2/`) to eliminate six structural flaws accumulated during the C# → Rust port in `cli/crates/ce-indexing/` (~880 KB):

| Defect in Legacy `ce-indexing` | Concrete Location | Root Cause | Eliminated In `ce-indexer-v2` By |
| :--- | :--- | :--- | :--- |
| **~300-line property scrubber (`finalize_persisted_node_schema`)** | `scanner/pipeline.rs` | 55 parsers emitted inconsistent string keys (`loc`/`line_count`, `kind`/`type_kind`/`member_kind`, `decorators`/`annotations`/`attributes` as array or CSV, `is_synthetic`/`is_module_init`), plus scratch keys leaked into `node.properties`. | `ce_ontology::NodeData` typed structs + separate `AnalysisScratch` + single `UniversalUastExtractor`. |
| **Language-specific schema hacks (`if is_rust`)** | `scanner/pipeline.rs` | Patching Rust `Function` (`is_async`/`is_unsafe`) vs C#/TS to mimic C# `ce1` serialization quirks, while stripping `is_async`, `is_static`, `has_empty_catch`, `magic_number_count`. | One uniform canonical `NodeData` schema across all languages (zero `ce1` quirks). |
| **Post-hoc layer pruning (`retain_layers_1_to_3`)** | `scanner/pipeline.rs` | Mixed-layer nodes/edges dumped into one `Vec` and trimmed right before SQLite write. | Strict stage boundaries: stop immediately after `options.max_layer`. |
| **Re-reading config files from disk in Layer 4** | `config_enrichment/` (~60 KB) | Bypasses `ParserRegistry` and calls `std::fs` against `root: &Path`. | Config rules in `ce-semantics/src/<platform>/configs.rs` reading JSON/YAML/TOML/XML `UastArena`. |
| **Hardcoded manifest monolith** | `projects/` (~200 KB) | Manifest parsing, role heuristics, and inheritance tightly coupled in `ce-indexing`. | `ProjectParser` → manifest `UastArena` + `ce-semantics::project_resolver`. |
| **String-keyed `Vec<ExtractedNode>` + edge rewriting** | `resolver/` (~125 KB) + `post_index/` (~320 KB) | Every pass rebuilds its own `HashMap<String, _>` over raw `Vec`s; `apply_global_route_prefixes` scans all edges to rename `old_id -> new_id`. | Indexed `WorkGraph` using `NodeIdx(u32)` handles + shared adjacency lists + `GraphPass` DAG. |

*(Minor legacy bug also retired: `pipeline.rs` printed `total/total` instead of `resolved/total` in Layer 5 cross-reference progress logs.)*

---

## 2. End-to-End Indexing Pipeline

```mermaid
flowchart TD
    FS["Workspace Filesystem"]
    P0["Phase 0: Discovery & Fast Metadata Diff<br/>(single ignore-aware walk + content_hash)"]
    Cache[("SQLite graph.db (v8)<br/>file_registry + Creation-Time Evidence")]
    P1["Phase 1 (Layer 1): Physical Topology<br/>Workspace, FilesStructure, Folder, File, GitSettings"]
    P2["Phase 2 (Layer 2): Manifest UAST & Project Resolution<br/>ProjectParser -> UastArena -> project_resolver<br/>(Deepest-Match Ownership + Cross-Manifest Inheritance)"]
    P3["Phase 3 (Layer 3): Streaming File Extraction<br/>3-Tier Dispatch -> thread-local UastArena -> Per-File Delta<br/>(Rayon global pool; incremental mode parses only dirty files)"]

    Gate3{"max_layer <= 3?"}

    P4["Phase 4 (Layer 4): Semantic Enrichment<br/>UAST Config Rules + Bounded Hooks + ExtensionRegistry<br/>(Zero std::fs; per-file + workspace detectors)"]

    Gate4{"max_layer == 4?"}

    WG["Assemble Deterministic WorkGraph + AnalysisScratch<br/>(snapshots merged in sorted rel_path order; NodeIdx handles)"]
    P5["Phase 5 (Layer 5): Explicit GraphPass DAG<br/>5.1 Route Prefixes -> 5.2 Constants -> 5.3 Symbols -> 5.4 Arg Prop<br/>-> 5.5 Late Binding -> 5.6 Domain Enrichers -> 5.7 Complexity<br/>-> 5.8 Attribution -> 5.9 Derived & Structural Edges"]
    P6["Phase 6: Drop AnalysisScratch, Project ScanProfile & Persist<br/>Direct NodeIdx -> nid bulk insert + merge-sort indices + FTS5<br/>(Atomic temp-file swap on full rebuild; in-place WAL delta on incremental)"]
    DB[("graph.db<br/>(SQLite v8)")]

    FS --> P0
    Cache <--> P0
    P0 --> P1 --> P2 --> P3 --> Gate3
    Gate3 -- "yes" --> P6
    Gate3 -- "no" --> P4 --> Gate4
    Gate4 -- "yes" --> P6
    Gate4 -- "no" --> WG --> P5 --> P6 --> DB
    P6 -. "update file_registry + L5 evidence" .-> Cache
```

### Phase Summary & Layer Stop Points

| Phase | Ontology Layer | Input | Output | Parallelism | Memory Footprint |
| :--- | :--- | :--- | :--- | :--- | :--- |
| **0. Discovery** | — | `workspace_root`, `ScanOptions`, `file_registry` | Classified file list (`Unchanged`, `Modified`, `Added`, `Deleted`) split into manifests vs source/config files | Parallel or fast single walk (`ignore` crate) | `O(files)` paths & hashes |
| **1. Physical Topology** | Layer 1 | Discovered directory & file list | `Workspace`, `FilesStructure`, `Folder`, `File`, `GitSettings`, `ScanIssue` | Single-threaded deterministic sort | Compact `NodeIdx` vectors |
| **2. Project Discovery & Inheritance** | Layer 2 | Manifest files (`Added`/`Modified` parsed via `ProjectParser`; `Unchanged` loaded from cache) | `ProjectsStructure`, `Project`, `Package`, `Project -> Project` edges, `OwnershipIndex` (deepest-match), resolved `project_packages` | Parallel manifest parse (Rayon), deterministic `project_resolver` merge | `O(manifests)` arenas (dropped immediately after snapshot) |
| **3. Streaming Syntax Extraction** | Layer 3 | Owned/root source & config files + `OwnershipIndex` | Per-file typed L3 `NodeData`, local edges, L3 scratch signals, `FileSemantics` inputs | Single global Rayon thread pool; thread-local `UastArena` reused via `clear()` | **`O(threads)` live `UastArena`s** — never whole-project UAST |
| **4. Semantic Enrichment** | Layer 4 | Per-file L3 output + `UastArena` + `SemanticsRegistry` | Typed L4 `NodeData` (`Endpoint`, `EntryPoint`, `ExternalService`, `Table`, `Query`, `Topic`, `CloudService`, `Cache`, ...) + symbol-level `SymbolEvidenceProps` edges | Same Rayon pass as Phase 3 (incremental mode runs only on dirty files) | Streaming per file; **zero `std::fs`** |
| **5. Global Resolution & Post-Index** | Layer 5 | Deterministic `WorkGraph` + `AnalysisScratch` assembled from all snapshots (sorted by `rel_path`) | Resolved cross-file/cross-project edges, late-bound calls, grounded targets, operational nodes, loop complexity, layer attribution, derived edges | Deterministic sequential `GraphPass` DAG (internal read-only parallel scans via Rayon where profitable) | `O(nodes + edges)` dense typed structs (no `serde_json::Value` maps) |
| **6. Persist** | — | `WorkGraph` (`AnalysisScratch` dropped!) + `ScanProfile` | `graph.db` (`nodes`, `edges`, `file_registry`, `metadata`, preserved `intents`, contentless `identifier_fts`) | Single SQLite write transaction (indices built post-insert via merge-sort) | Streaming serialization straight into SQLite JSONB |

---

## 3. Crate Placement, Dependencies & Rust 2024 Layout

During development, the new indexer lives in a **dedicated parallel crate** `cli/crates/ce-indexer-v2/` so legacy `ce-indexing` stays intact until cutover. `ce-cli` selects it via `--engine v2` (e.g. `ce scan . --engine v2 --clear`). Once all acceptance gates pass, `ce-indexing` is deleted and `ce-indexer-v2` becomes the sole indexer crate.

### 3.1 Dependency Boundaries

| Crate | Allowed Dependencies | Forbidden Dependencies |
| :--- | :--- | :--- |
| `ce-ontology` | `serde`, `cypher-sql` | `tree-sitter`, `ce-uast`, `rusqlite`, `parsers/*` |
| `ce-semantics` | `ce-uast`, `ce-ontology`, `ce-parser-sdk`, `rustc-hash`, `serde` | **`tree-sitter`**, `parsers/*`, `rusqlite`, `std::fs` (outside tests) |
| `ce-indexer-v2` | `ce-uast`, `ce-parser-sdk`, `ce-semantics`, `ce-ontology`, `ce-storage`, `ignore`, `rayon`, `rustc-hash`, `sha2`, `serde`, `thiserror` | **`tree-sitter`**, **`parsers/*`**, **`ce-indexing`** (zero coupling to legacy!) |
| `ce-storage` | `ce-ontology`, `rusqlite`, `serde`, `serde_json`, `thiserror` | `tree-sitter`, `ce-uast`, `parsers/*`, `ce-indexer-v2` |

> [!CAUTION]
> **`ce-indexer-v2` MUST NOT import anything from legacy `ce-indexing`.**
> Copying or importing legacy helpers (`ExtractedNode`, `finalize_persisted_node_schema`, `config_enrichment`, `projects/`) directly defeats the purpose of the clean rewrite.

### 3.2 Canonical Rust 2024 Module Layout (No `mod.rs`)

```text
cli/crates/ce-indexer-v2/
  Cargo.toml                  # edition.workspace = true (Rust 2024)
  src/
    lib.rs                    # public IndexerV2, IndexOptions, IndexStats, IndexError
    options.rs                # IndexOptions, ScanProfile, IgnorePolicy, ProgressSink
    error.rs                  # IndexError (thiserror)
    discovery.rs              # Phase 0: ignore-aware walk, metadata check, SHA-256 hashing
    ownership.rs              # Phase 2: deepest-match project ownership trie / prefix map + 3-tier dispatch
    snapshot.rs               # FileSnapshot, ManifestSnapshot, SNAPSHOT_FORMAT_VERSION, codec
    graph.rs                  # WorkGraph, NodeIdx(u32), EdgeIdx(u32), adjacency & lookup indices
    graph/
      scratch.rs              # AnalysisScratch typed side-tables (dropped before persist)
      compact.rs              # tombstone compaction + dense NodeIdx -> SQLite nid remap
      profile.rs              # ScanProfile (Full / Compact / Arch) projection policy
    pipeline.rs               # Phase 0 -> 6 orchestrator & deterministic snapshot merge
    pipeline/
      layer1.rs               # Physical topology builder (Workspace, Folder, File, GitSettings)
      layer2.rs               # Manifest parse/cache + call into ce-semantics::project_resolver
      layer3_4.rs             # Rayon streaming FileParser + UAST extraction + L4 enrichment
    passes.rs                 # GraphPass trait, PassContext, PassMask, PassStats, runner
    passes/
      route_prefixes.rs       # Stage 5.1: cross-file route_mounts & global_route_prefix
      constants.rs            # Stage 5.2: workspace constant & config_kv folding
      symbol_resolution.rs    # Stage 5.3: SymbolTable + runtime-family isolation + var_bindings
      arg_propagation.rs      # Stage 5.4: inter-procedural fn_params & call_slices propagation
      late_binding.rs         # Stage 5.5: target grounding + ExternalService -> Endpoint/EntryPoint
      cqrs.rs                 # Stage 5.6a: CQRS message/handler linking
      transactions.rs         # Stage 5.6b: transaction boundary detection
      caches.rs               # Stage 5.6c: cache read/invalidation lineage
      jobs_policies.rs        # Stage 5.6d: scheduled jobs, authorization policies, cloud hosting
      orm_sensitivity.rs      # Stage 5.6e: ORM entities & PII/sensitivity propagation
      databases.rs            # Stage 5.6f: Query deduplication, db_resources, DbSchema materialization
      complexity.rs           # Stage 5.7: call-graph caller_loop_depth & effective_loop_depth
      attribution.rs          # Stage 5.8: architectural layer classification & normalization
      derived_edges.rs        # Stage 5.9: DECLARED_IN, BELONGS_TO, LOCATED_IN & rollups
    persist.rs                # Phase 6: atomic SQLite bulk writer adapter over ce-storage
  tests/
    determinism.rs            # 1-thread vs N-thread identical graph assertion
    incremental_equiv.rs      # incremental scan == clean full scan equivalence tests
    layer_isolation.rs        # --max-layer 1..5 strict node/edge layer assertions
```

---

## 4. Clean Canonical Ontology Schema (`ce-ontology::NodeData` & `EdgeData`)

### 4.1 Schema Policy: Clean v2 Canonical Properties on v7-Compatible Tables

- **SQLite table DDL stays v7-compatible** (`nodes`, `edges`, `file_registry`, `metadata`, `intents`, contentless FTS5 `identifier_fts`), so `ce-storage`, `cypher-sql`, `ce-analysis`, `ce-gates`, `ce-intent`, `ce-server` (MCP), and `ce-http-server` continue operating without table rewrites.
- **JSONB node properties follow a single clean, uniform canonical schema — NO `ce1` quirks:**
  - Zero language exceptions (e.g. `is_async`, `is_static`, `is_unsafe`, `has_empty_catch`, `magic_number_count`, `parameter_count`, `return_type` are emitted consistently for **every** language where applicable — never "keep `is_async` only for Rust").
  - Zero duplicate alias keys (`loc` only, never `line_count`; `start_line`/`end_line` only, never `line_start`/`line_end`; `kind` only, never `type_kind`/`member_kind`/`scope_kind`/`literal_kind`; `attributes` only as a canonical structured type, never mixed `decorators`/`annotations`/CSV vs array).
  - Zero post-hoc default-key patching: defaults are expressed directly on Rust structs.
  - Database `metadata` records `indexer_engine = "v2"` and `ontology_schema = "canonical-v2"` so tools can distinguish v2-indexed graphs cleanly.

### 4.2 Strongly-Typed `NodeData` & `EdgeData`

Every node's `NodeKind` is **derived** from `NodeData::kind(&self)` — it is impossible for a node's `kind` tag and its payload fields to disagree.

```rust
/// Canonical graph node inside `WorkGraph` and `FileSnapshot`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GraphNode {
    /// Deterministic canonical string ID persisted in `nodes.id`.
    pub id: String,
    /// Display name persisted in `nodes.name`.
    pub name: String,
    /// Workspace-relative path (files, folders, projects, symbols).
    pub path: Option<String>,
    /// Declaring source file path (Layer 3/4 symbols).
    pub file_path: Option<String>,
    /// Strongly-typed per-kind properties serialized straight to `nodes.properties` JSONB.
    pub data: NodeData,
}

impl GraphNode {
    #[inline]
    pub const fn kind(&self) -> NodeKind {
        self.data.kind()
    }

    #[inline]
    pub const fn layer(&self) -> OntologyLayer {
        self.data.kind().layer()
    }
}
```

Representative typed property structs (all compact value types — zero `serde_json::Value` maps):

| Layer | `NodeData` Variant | Representative Typed Fields (`#[serde(skip_serializing_if = ...)]` where sparse) |
| :--- | :--- | :--- |
| **L1** | `Workspace(WorkspaceProps)` | `root_path`, `repository_url` |
| **L1** | `FilesStructure` / `ProjectsStructure` / `SyntaxStructure` / `SemanticStructure` / `LogicalStructure` | Unit variants (zero heap overhead) |
| **L1** | `Folder(FolderProps)` | `depth: u16` |
| **L1** | `File(FileProps)` | `full_path`, `language: &'static str` / `String`, `artifact_role: ArtifactRole`, `extension`, `size_bytes: u64`, `loc: u32`, `is_test: bool`, `namespace: Option<String>` |
| **L1** | `GitSettings(GitSettingsProps)` | `branch`, `remote_url`, `commit_sha` |
| **L1** | `ScanIssue(ScanIssueProps)` | `severity: IssueSeverity`, `code`, `message`, `line: Option<u32>` |
| **L2** | `Project(ProjectProps)` | `project_type`, `ecosystem`, `language`, `role: NodeKind`, `package_name`, `package_version`, `is_test: bool`, `target_framework`, `layer: Option<ArchLayerProps>` *(populated by Stage 5.8)* |
| **L2** | `Package(PackageProps)` | `ecosystem`, `version: Option<String>`, `scope: Option<DependencyScope>`, `is_workspace_inherited: bool` |
| **L3** | `ProjectSyntax(ProjectSyntaxProps)` | `project_name` |
| **L3** | `Type(TypeProps)` | `kind: TypeKind`, `symbol`, `visibility: Visibility`, `is_exported: bool`, `is_abstract: bool`, `is_static: bool`, `is_partial: bool`, `is_sealed: bool`, `is_test: bool`, `start_line: u32`, `end_line: u32`, `start_col: u32`, `end_col: u32`, `loc: u32`, `attributes: Vec<String>` |
| **L3** | `Function(FunctionProps)` | `kind: FunctionKind`, `symbol`, `visibility: Visibility`, `is_exported: bool`, `is_async: bool`, `is_static: bool`, `is_unsafe: bool`, `is_abstract: bool`, `is_module_init: bool`, `is_test: bool`, `start_line: u32`, `end_line: u32`, `start_col: u32`, `end_col: u32`, `loc: u32`, `parameter_count: u16`, `return_type: Option<String>`, `cyclomatic_complexity: u16`, `cognitive_complexity: u16`, `caller_loop_depth: u16`, `effective_loop_depth: u16`, `has_empty_catch: bool`, `magic_number_count: u16`, `attributes: Vec<String>` |
| **L3** | `Member(MemberProps)` | `kind: MemberKind`, `symbol`, `visibility: Visibility`, `data_type: Option<String>`, `variable_type: VariableKind`, `is_static: bool`, `is_constant: bool`, `is_readonly: bool`, `is_test: bool`, `start_line: u32`, `end_line: u32`, `loc: u32`, `string_literal_count: u16`, `initializer_preview: Option<String>`, `attributes: Vec<String>` |
| **L3** | `Parameter(ParameterProps)` | `position: u16`, `data_type: Option<String>`, `passing_mode`, `has_default: bool`, `nature: ParameterNature`, `attributes: Vec<String>` |
| **L3** | `Scope(ScopeProps)` | `kind: ScopeKind`, `depth: u16`, `start_line: u32`, `end_line: u32`, `loc: u32`, `is_empty: bool`, `has_comment: bool`, `has_linear_scan: bool` |
| **L3** | `CallLiteral(CallLiteralProps)` | `kind: LiteralKind`, `role: CallLiteralRole`, `value: String`, `line: u32`, `col: u32`, `arg_index: u16` |
| **L3** | `CallArgument(CallArgumentProps)` | `name: Option<String>`, `position: u16`, `expression: String`, `line: u32` |
| **L4** | `Endpoint(EndpointProps)` | `protocol: EndpointProtocol`, `http_method: EndpointVerb`, `route: String`, `framework: Option<String>`, `is_spec_contract: bool`, `line: u32` |
| **L4** | `EntryPoint(EntryPointProps)` | `kind: EntryPointKind`, `line: u32` |
| **L4** | `ExternalService(ExternalServiceProps)` | `protocol`, `http_method: Option<EndpointVerb>`, `target_url_or_route`, `service_name: Option<String>`, `line: u32` |
| **L4** | `Database` / `DbSchema` / `Table` / `Query` | Typed engine/schema/table/SQL-operation fields (`sensitivity: DataSensitivity`, `operation`, `raw_sql_preview`) |
| **L4** | `Topic` / `Message` / `Cache` / `Transaction` / `Policy` / `Job` / `CloudService` / `CloudResource` / `Container` / `Pipeline` / `Document` | Compact typed structs matching `ce-ontology` domain enums (`domain_enums.rs`, `data_sensitivity.rs`, `endpoint_verb.rs`, `project_taxonomy.rs`) |

> [!NOTE]
> **Typed `EdgeData`:** Most edges carry `EdgeData::None` (`properties = NULL` in SQLite, zero allocation). Only attributed edges store compact typed variants (`EdgeData::Call { line, col, is_dynamic }`, `EdgeData::Dependency { version, scope }`, `EdgeData::LiteralArg { arg_index, role }`, `EdgeData::DataAccess { operation }`, `EdgeData::Confidence { score, origin }`).

### 4.3 Layer Ownership Matrix (`NodeKind::layer()`)

Every `NodeKind` declares `pub const fn layer(self) -> OntologyLayer` (`L1`, `L2`, `L3`, `L4`, `L5`) in `ce-ontology`. Both `ce-indexer-v2` debug assertions and `tests/layer_isolation.rs` verify that no phase emits a node or edge belonging to a higher layer than `options.max_layer`.

---

## 5. In-Memory `WorkGraph` & `AnalysisScratch`

### 5.1 Dense Handle-Based `WorkGraph`

```rust
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
#[repr(transparent)]
pub struct NodeIdx(pub u32);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
#[repr(transparent)]
pub struct EdgeIdx(pub u32);

pub struct GraphEdge {
    pub from: NodeIdx,
    pub to: NodeIdx,
    pub kind: RelationshipKind,
    pub data: EdgeData,
    pub alive: bool,
}

pub struct WorkGraph {
    nodes: Vec<GraphNode>,
    alive: Vec<bool>,
    edges: Vec<GraphEdge>,

    // Shared indices maintained once (never rebuilt per pass!)
    id_to_idx: FxHashMap<String, NodeIdx>,
    edge_dedup: FxHashSet<(NodeIdx, RelationshipKind, NodeIdx)>,
    by_kind: [Vec<NodeIdx>; NodeKind::COUNT],
    out_edges: Vec<Vec<EdgeIdx>>,
    in_edges: Vec<Vec<EdgeIdx>>,
    file_by_path: FxHashMap<String, NodeIdx>,
    project_by_dir: FxHashMap<String, NodeIdx>,
    node_owner_file: Vec<Option<NodeIdx>>,
    node_owner_project: Vec<Option<NodeIdx>>,
}
```

Key architectural properties:
- **Zero edge rewriting on rename:** `graph.rename_node_id(idx, new_id)` removes the old key from `id_to_idx`, inserts `new_id -> idx`, and updates `nodes[idx].id` in **`O(1)`**. Every incoming and outgoing `GraphEdge` already stores `NodeIdx` and requires zero updates.
- **Tombstone pruning without index invalidation:** Removing a pruned internal `ExternalService` or duplicate `Query` marks `alive[idx] = false` (never `Vec::remove` / `swap_remove` mid-pipeline, so existing `NodeIdx` handles never shift). In Phase 6, `compact.rs` assigns contiguous SQLite `nid = 1..=alive_count` via a flat `Vec<Option<i64>>` remap table.
- **Zero redundant graph scans:** Passes iterate `graph.nodes_of_kind(NodeKind::Endpoint)` or `graph.out_edges(fn_idx)` directly instead of scanning all 200,000+ nodes.
- **Idempotent insertion:** `add_node_or_get(node)` and `add_edge(from, to, kind, data)` enforce uniqueness on canonical `(id)` and `(from, kind, to)` automatically.

### 5.2 Strictly Ephemeral `AnalysisScratch`

All inter-pass metadata that MUST NOT be persisted to `graph.db` lives outside `GraphNode`:

```rust
#[derive(Default)]
pub struct AnalysisScratch {
    /// Unresolved symbolic references emitted by L3/L4 (resolved in Stage 5.3).
    pub unresolved_refs: Vec<ScratchUnresolvedRef>,
    /// File/function-scoped variable type bindings (`(scope_node, var_name, type_name)`).
    pub var_bindings: Vec<VarBinding>,
    /// Layer 3 function parameter flow signals (Stage 5.4).
    pub fn_params: Vec<FnParamSignal>,
    /// Layer 3 call-argument slice signals (Stages 5.2 & 5.4).
    pub call_slices: Vec<CallSliceSignal>,
    /// Per-file constant definitions (`const FOO = "/api/v1"`) folded in Stage 5.2.
    pub const_tables: FxHashMap<NodeIdx, FileConstTable>,
    /// Parsed config key-value pairs extracted from JSON/YAML/TOML/XML/.env UAST.
    pub config_kv: FxHashMap<NodeIdx, Vec<ConfigEntry>>,
    /// Router mount prefixes (`app.use("/users", usersRouter)`) consumed by Stage 5.1.
    pub route_mounts: Vec<RouteMount>,
    /// Project-level global route prefixes (`app.setGlobalPrefix("api")`) consumed by Stage 5.1.
    pub global_route_prefixes: FxHashMap<NodeIdx, String>,
    /// Per-file database heuristic hints (`imports`, declared schemas, SQL schemas) for Stage 5.6f.
    pub file_db_hints: FxHashMap<NodeIdx, FileDbHints>,
    /// Auxiliary type hints (`is_db_context`, `selector`, `framework`, `extends`/`implements` raw names).
    pub type_hints: FxHashMap<NodeIdx, TypeScratchHints>,
    /// Auxiliary function hints (`is_extension`, `is_constructor`, `receiver_type`, `trait_name`).
    pub fn_hints: FxHashMap<NodeIdx, FunctionScratchHints>,
}
```

At the entry of Phase 6, `drop(scratch)` releases all intermediate memory at once. It is **impossible** for a scratch field to leak into SQLite `nodes.properties`.

---

## 6. Layer 5 Pass Engine (`GraphPass` DAG)

Every Layer 5 transformation implements a uniform trait:

```rust
pub struct PassContext<'a> {
    pub graph: &'a mut WorkGraph,
    pub scratch: &'a mut AnalysisScratch,
    pub parsers: &'a ParserRegistry,
    pub semantics: &'a SemanticsRegistry,
    pub options: &'a IndexOptions,
}

#[derive(Debug, Default, Clone, Copy)]
pub struct PassStats {
    pub nodes_added: usize,
    pub nodes_pruned: usize,
    pub edges_added: usize,
    pub edges_pruned: usize,
    pub refs_resolved: usize,
}

pub trait GraphPass: Send + Sync {
    fn name(&self) -> &'static str;
    fn run(&self, ctx: &mut PassContext<'_>) -> PassStats;
}
```

The runner logs exact per-pass elapsed time and `PassStats` (including accurate `refs_resolved / unresolved_refs.len()`).

### Canonical Layer 5 Execution Order

| Stage | Pass Module | Reads | Writes / Mutates |
| :--- | :--- | :--- | :--- |
| **5.1** | `passes/route_prefixes.rs` | `Endpoint` nodes, `scratch.route_mounts`, `scratch.global_route_prefixes` | Updates `EndpointProps.route` & `graph.rename_node_id(idx, ...)` in `O(1)` (zero edge rewrites). |
| **5.2** | `passes/constants.rs` | `scratch.const_tables`, `scratch.config_kv`, `scratch.call_slices`, `CallLiteral` | Folds constant/config expressions into grounded call slices & resolved literals. |
| **5.3** | `passes/symbol_resolution.rs` | `Type`, `Function`, `Member`, `scratch.unresolved_refs`, `scratch.var_bindings`, `runtime_family` | Builds `SymbolTable` (respecting `runtime_family` cross-language isolation) and emits resolved `Calls`, `UsesType`, `InheritsFrom`, `Implements`, `Imports`, `Renders` edges. |
| **5.4** | `passes/arg_propagation.rs` | Resolved `Calls` edges, `scratch.fn_params`, `scratch.call_slices` | Propagates constant/config literal arguments across intra- and inter-procedural call chains. |
| **5.5** | `passes/late_binding.rs` | `ExternalService`, `Endpoint`, `EntryPoint`, propagated call literals | Grounds dynamic targets, binds internal HTTP/gRPC/RPC calls (`CALLS_ENDPOINT`), and tombstones resolved synthetic internal `ExternalService` nodes. |
| **5.6a** | `passes/cqrs.rs` | `Function`, `Type`, `scratch.fn_params`, `scratch.unresolved_refs` | Materializes `Message` nodes and `PublishesTo` / `Handles` / `Dispatches` CQRS edges. |
| **5.6b** | `passes/transactions.rs` | `Function`, CQRS & `Calls` edges, `LanguageSemanticProfile` | Materializes `Transaction` nodes and `ExecutesInTx` edges. |
| **5.6c** | `passes/caches.rs` | `Function`, `scratch.var_bindings`, `scratch.unresolved_refs`, `LanguageSemanticProfile` | Materializes `Cache` nodes and `ReadsCache` / `InvalidatesCache` edges. |
| **5.6d** | `passes/jobs_policies.rs` | `Function`, `Type`, `attributes`, `scratch.unresolved_refs`, `LanguageSemanticProfile` | Materializes `Job` & `Policy` nodes (`GuardedBy`, `Schedules`) and cloud hosting links. |
| **5.6e** | `passes/orm_sensitivity.rs` | `Type`, `Member`, `Table`, `scratch.type_hints`, `LanguageSemanticProfile` | Links ORM entities to `Table`s and propagates `DataSensitivity` tags (PII/credentials/financial). |
| **5.6f** | `passes/databases.rs` | `Database`, `Table`, `Query`, `scratch.file_db_hints` | Deduplicates identical `Query` nodes (tombstoning dupes), links `db_resources`, materializes `DbSchema` nodes. |
| **5.7** | `passes/complexity.rs` | `Function`, `Scope` (loop nesting), resolved `Calls` graph | Propagates `caller_loop_depth` and `effective_loop_depth` along the call graph (cycle-safe fixed-point). |
| **5.8** | `passes/attribution.rs` | `Project`, `Database`, `Endpoint`, `ExternalService`, dependency graph | Classifies project architectural layers (`ArchLayerProps`), canonicalizes database names, normalizes ownership attribution. |
| **5.9** | `passes/derived_edges.rs` | All alive nodes & edges | Materializes `DECLARED_IN`, `BELONGS_TO`, `LOCATED_IN`, structural rollups, and normalizes canonical edge directions. |

### Determinism Guarantee

Parallelism in Phases 2–4 MUST NEVER affect graph output:
- Before assembling `WorkGraph`, `ManifestSnapshot`s and `FileSnapshot`s are sorted lexicographically by normalized UTF-8 `rel_path` (`/` separators).
- Within each snapshot, nodes and edges preserve deterministic UAST traversal order.
- Running `ce-indexer-v2` with `RAYON_NUM_THREADS=1` vs `RAYON_NUM_THREADS=16` MUST produce **byte-for-byte equivalent** node sets, edge sets, canonical IDs, and properties.

---

## 7. Creation-Time Evidence & In-Place Incremental Indexing (`graph.db` v8)

Rather than duplicating the graph into a separate snapshot cache (which scales `O(workspace)` on every single-file edit), `ce-indexing` records **creation-time provenance directly in `graph.db` v8** and performs **`O(dirty files)` in-place WAL delta updates** against `graph.db` itself.

### 7.1 Creation-Time Evidence Model (`ce-ontology::EdgeData`)

Zero new SQLite tables and zero duplicate `EVIDENCED_BY` edges are added:

- **Layer 4 symbol-level semantic edges** (`SERVICE_CALL`, `CALLS_ENDPOINT`, `PUBLISHES_TO`, `SUBSCRIBES_TO`, `READS_FROM`, `WRITES_TO`, `QUERIES_DB`, `PERSISTED_IN`, `CONFIGURES`, `EXPOSED_BY`, etc.) carry typed `SymbolEvidenceProps` (`file_path`, `line`, `line_end`, `operation`, `evidence_kind: EvidenceKind`) directly in `edges.properties` JSONB.
- **Layer 5 rolled-up edges** (`Service`/`Project` → `Service`/`ExternalService`/`Database`/`Topic`/`Table`/`Package` and `Type` → `Table`) carry `RolledUpEvidenceProps` (`evidence_ids` as canonical `"from_id|KIND|to_id"` strings capped at `DEFAULT_EVIDENCE_CAP = 200`, exact `evidence_count`, and `evidence_truncated`).
- **Structural L1/L3 edges** (`CONTAINS`, `HAS_METHOD`, `HAS_MEMBER`, `HAS_PARAMETER`, ...) remain `EdgeData::None` (`NULL` in SQLite, zero heap overhead).
- Consumers (`ce-analysis::evidence`, HTTP `/api/architecture/*-evidence`, CLI `ce evidence`, and MCP `get_evidence`) hydrate recorded `evidence_ids` in bounded batched SQL queries (`confidence: "recorded"`), preferring call-site `edge.line` over enclosing symbol `start_line`.

### 7.2 In-Place Evidence-Driven Incremental Algorithm (`pipeline/incremental.rs` + `ce-storage/src/incremental.rs`)

1. **Fast Metadata Diff (Phase 0):** Compare `(size_bytes, last_modified_utc)` against `file_registry` and verify `config_fingerprint` (which includes `.ce/settings.json` and `.ce/detectors/*.yaml`), `semantics_version`, `scan_profile`, and `max_layer`.
   - **Zero-change fast path:** 0 changed/deleted files → exit immediately in milliseconds.
   - **Timestamp-only fast path:** For mtime-changed files whose SHA-256 `content_hash` still matches `file_registry`, update `file_registry` timestamps in-place without parsing or mutating the graph.
2. **Scope Guards & Clean Fallbacks:**
   - Manifest edits (`.csproj`, `Cargo.toml`, `package.json`, `pom.xml`, ...), router-mount/global-prefix edits, cross-service/role-shifting `Endpoint` changes, or bulk edits (`≥ 20%` or `> 200` files) fall back cleanly to an atomic full rebuild.
   - Project-scoped config edits expand to the owning `Project`'s source files.
3. **O(dirty) Hydrate + Parse + Local L5:**
   - Hydrate only the lightweight project/L4 skeleton and symbol candidates referenced by `scratch.unresolved_refs` from `graph.db`.
   - Re-parse **only** added/modified files (L3 + L4) and run local Layer 5 passes (`Constants`, `SymbolResolution`, `ArgPropagation`, `LateBinding`, `CQRS`, `Transactions`, `Caches`, `JobsPolicies`, `OrmSensitivity`).
4. **Single-Transaction WAL Delta Commit & L5 Reconciliation (`IndexedGraphWriter::apply_incremental_delta`):**
   - Preserve existing `nid`s (and all inbound edges from untouched files) for surviving canonical `id`s; delete vanished file-owned nodes, update `identifier_fts` (`contentless_delete=1`), and preserve `intents` for unchanged files.
   - Recompute affected rolled-up `RolledUpEvidenceProps` from **all live symbol-level edges** in `graph.db` (removing rolled-up edges when `evidence_count` drops to `0`, and remaining exact even when `evidence_truncated == true`).
   - Automatically prune orphaned shared Layer 4 resources (`ExternalService`, `Table`, `Topic`, `Query`, `Procedure`, `Cache`, `Transaction`, `Policy`, `Job`, `Message`) whose live incoming symbol-level evidence drops to `0`.
   - Refresh `file_registry` and `taxonomy_v2_json` in `metadata` before committing the WAL transaction.

---

## 8. SQLite Persistence & `ScanProfile` Projection

### 8.1 Compatibility With `ce-storage` v7 DDL

`ce-indexer-v2` writes into the exact `ce-storage` tables (`nodes`, `edges`, `file_registry`, `metadata`, `intents`, `identifier_fts`) without requiring breaking DDL migrations:

| Table | How `ce-indexer-v2` Writes It |
| :--- | :--- |
| `nodes` | `nid` = compacted `1..=N` from `NodeIdx`; `id`, `kind`, `name`, `path`, `file_path`; `properties` = `serde_json` serialized `NodeData` stored via SQLite `jsonb(?)`. |
| `edges` | `from_id`, `to_id` = remapped integer `nid`s (zero string lookup!); `kind`; `properties` = `NULL` for `EdgeData::None` else `jsonb(?)`. |
| `file_registry` | `relative_path`, `content_hash`, `last_modified_utc`, `size_bytes`, `project_path` (no duplicated AST/snapshot cache blobs — `graph.db` itself is the incremental store). |
| `metadata` | Writes `fts_mode = "contentless_nid"`, `indexer_engine = "v2"`, `ontology_schema = "canonical-v2"`, `semantics_version = "v2.2"`, `config_fingerprint`, `scan_profile`, `max_layer`, `last_scan_utc`, `taxonomy_v2_json`. |
| `intents` | Preserved for unchanged `(file_path, content_hash)` entries across both incremental deltas and full rebuilds. |
| `identifier_fts` | Contentless FTS5 trigram index (`contentless_delete=1`, `rowid = nodes.nid`, `full_name`) updated in-place on incremental commits and bulk-built on full rebuilds. |

### 8.2 Bulk Write & Crash Safety

1. **Drop `AnalysisScratch`** before opening SQLite write transaction.
2. **Atomic temp-file rebuild:** On full/rebuild writes, write into `graph.db.tmp-<pid>` with `apply_read_write_pragmas`, `create_v7_tables` (**without** secondary indices), bulk-insert `nodes`, `edges`, `file_registry`, `metadata`, copied `intents`, then invoke `create_v7_indices` (sequential B-tree merge-sort) and `create_compact_fts`, commit, checkpoint WAL, and atomically rename over `graph.db`. Active MCP/HTTP read-only connections never observe a partial database.

### 8.3 `ScanProfile` Projection Policy

`ScanProfile` controls **only which fine-grained L3 node kinds are emitted** during Phase 6 compaction — it **never** renames or rewrites keys inside `NodeData`:

| `ScanProfile` | `Type`, `Function`, `Member`, `Parameter` | `Scope` | `CallArgument` | `CallLiteral` | Intended Use |
| :--- | :---: | :---: | :---: | :---: | :--- |
| `Full` *(default)* | All | All | All | All | Full SIG gates, `ce-blueprint` obligations, lossless audits |
| `Compact` | All | All | All | Drops formatting/punctuation/test-only noise | Smaller `graph.db` with full SIG fidelity |
| `Arch` | All | Omitted | Omitted | Omitted | Lean architecture/call-graph visualizations & ultra-fast storage |

*(Note: `Scope` and `CallLiteral` are ALWAYS available in-memory during Phases 3–5 so complexity, loop depth, constant folding, and late binding produce identical architectural edges across all three profiles!)*

---

## 9. Downstream Consumer Readiness

Because `ce-indexer-v2` preserves uniform, strongly-typed `NodeData` and lossless L3–L5 relationships:
- **`ce-analysis` & `cypher-sql`:** Queries (`get_architecture_map`, `find_symbol`, `get_call_chain`, `analyze_code_impact`, `inspect_data_lineage`, `get_affected_tests`) run unchanged on the v7-compatible tables, with cleaner, predictable property names.
- **`ce-gates` (SIG):** Metrics (`cyclomatic_complexity`, `cognitive_complexity`, `caller_loop_depth`, `effective_loop_depth`, `has_empty_catch`, `magic_number_count`, `is_async`, `is_unsafe`, `visibility`) are guaranteed present with canonical types across every language.
- **`ce-blueprint` v2 (Obligations Ledger):** All 7 obligation families (`PublicApi`, `HttpIngress`, `CliSurface`, `EnvironmentConfig`, `DataAndMessaging`, `OperationalSemantics`, `ErrorContracts`) read cleanly from typed `NodeData` (`CallLiteral`, `Endpoint`, `EntryPoint`, `Table`, `Topic`, `Cache`, `Transaction`, `Policy`, `Job`, `Scope`) without brittle string-key fallbacks.

---

## 10. Prohibited Anti-Patterns & Automated Guardrails

| # | Forbidden Pattern | Why It Violates `ce-indexer-v2` |
| :--- | :--- | :--- |
| 1 | `Vec<(String, serde_json::Value)>` or `HashMap<String, Value>` on graph nodes | Re-introduces stringly-typed schema drift, alias keys, and millions of heap allocations. |
| 2 | Any post-hoc schema scrubber (`finalize_persisted_node_schema`, `retain` key blacklists) | Indicates broken `NodeData` typing or scratch data leaking into nodes. |
| 3 | Any post-hoc layer trimmer (`retain_layers_1_to_3`) | Indicates phase boundaries are leaking higher-layer nodes during lower-layer execution. |
| 4 | Language-name branches (`if lang == "rust"`) in persistence or `WorkGraph` | Breaks uniform canonical ontology. |
| 5 | Calling `std::fs` inside Layer 4 config enrichment or any Layer 5 `GraphPass` | Re-reads disk and breaks UAST-only purity and snapshot determinism. |
| 6 | String `from_id` / `to_id` edges inside `WorkGraph` or edge-renaming loops | Wastes memory/CPU and causes O(E) rewrites when canonical IDs mutate. |
| 7 | Importing `ce-indexing`, `tree-sitter`, or any `parsers/*` crate inside `ce-indexer-v2` | Pollutes clean architecture with legacy code or raw parser coupling. |
| 8 | Legacy `mod.rs` files inside `ce-indexer-v2` | Violates repository Rust 2024 `foo.rs` + `foo/` module layout standard. |
| 9 | Unsorted Rayon output merging into `WorkGraph` | Breaks thread-count determinism (`1` vs `N` threads). |

### Mandatory Workspace Verification Tests

1. **Dependency wall test:** `ce-indexer-v2/Cargo.toml` has zero dependency on `ce-indexing`, `tree-sitter`, or `parsers/*`; no `mod.rs` exists under `ce-indexer-v2/src/`.
2. **I/O boundary test:** `std::fs` appears only in `discovery.rs`, `pipeline/layer2.rs`, `pipeline/layer3_4.rs` (single file read), and `persist.rs` — never in `passes/*`, `graph/*`, or `ce-semantics`.
3. **Layer isolation test (`tests/layer_isolation.rs`):** Scanning with `--max-layer k` (`k ∈ 1..=5`) produces **only** nodes and edges where `.layer() <= k`.
4. **Determinism test (`tests/determinism.rs`):** Scanning with 1 Rayon thread vs N threads yields identical sorted `(id, kind, name, path, properties)` and `(from_id, kind, to_id, properties)`.
5. **Incremental equivalence test (`tests/incremental_equiv.rs`):** Modify, add, delete source files and manifests (including `Directory.Packages.props` and `package.json`), run incremental scan, and assert **100% equivalence** against a clean `--clear` full scan (and confirm `intents` preserved for untouched files).

---

## 11. Phased Implementation & Cutover Plan

`ce-indexer-v2` is built incrementally in lockstep with [`parser-architecture.md`](./parser-architecture.md) Waves 0–4:

| Milestone | Scope | Deliverable & Verification Gate |
| :--- | :--- | :--- |
| **M1: Typed Ontology & Graph Core** | `ce-ontology` (`NodeData`, `EdgeData`, `NodeKind::layer()`) + `ce-indexer-v2` (`WorkGraph`, `AnalysisScratch`, `compact`, `profile`) | Unit tests for `NodeIdx` O(1) rename, tombstone compaction → dense `nid`, `NodeData` JSONB roundtrip, zero `serde_json::Value` maps. |
| **M2: L1–L3 Pipeline + Cache + CLI Flag** | `discovery.rs`, `ownership.rs` (deepest-match + 3-tier dispatch), `layer1.rs`, `layer2.rs`, `layer3_4.rs`, `snapshot.rs`, `persist.rs`, `ce scan --engine v2` | End-to-end scan of a real C#/.NET repo with `parsers/dotnet` at `--max-layer 3`; passes `layer_isolation`, `determinism`, and `incremental_equiv`. |
| **M3: Layer 4 UAST Semantics & Configs** | Wire `LanguageSemantics::apply_uast_semantics`, `ExtensionRegistry`, and `ce-semantics` config rules over JSON/YAML/TOML/XML UAST (zero `std::fs`) | Endpoints, external services, tables, topics, `appsettings.json` / `wrangler.toml` extracted purely from UAST; L4-only cache invalidation test passes. |
| **M4: Layer 5 `GraphPass` DAG** | Port Stages 5.1–5.9 onto `WorkGraph` + `NodeIdx` + `AnalysisScratch` (`passes/*.rs`) | Full L1–L5 scan green; all starter SIG gates (`ce gate check`) pass; `ce-analysis` MCP queries verified against `v2` `graph.db`. |
| **M5: Cutover & Legacy Retirement (DONE)** | Delete legacy `cli/crates/indexing/ce-indexing/` & `cli/crates/parsers/ce-parsers-shared/`; switch `ce-cli`, `ce-server`, and `ce-http-server` unconditionally to `ce-indexer-v2` + pure `ce-parser-sdk` | **DONE** — `ce-indexer-v2` is now the sole indexing engine across CLI (`ce scan`, `--watch`, `ce init`, `ce serve`), MCP, and HTTP/WebSocket servers; legacy `ce-indexing` and `ce-parsers-shared` deleted and enforced by `architecture_invariants.rs`. |
