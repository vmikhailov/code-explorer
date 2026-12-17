# CodeExplorer — Master Product & Engineering Roadmap

This document is the single source of truth for **CodeExplorer (`ce`)** milestones, active architectural proposals in [`docs/proposals/`](../proposals/), and the priority-ordered product & engineering backlog.

**Last Updated:** 2026-12-17 (`v2.3.0`)

---

## 1. Delivered Foundations (Archived in [`docs/archive/`](../archive/) & Shipped in `v2.0`–`v2.3.0`)

All core ingestion, native Rust v2 engine, 90-parser polyglot coverage, Cypher transpilation, local SQLite scale, clustering, zero-debt SIG gates, and MCP parity foundations are shipped and verified in production:

| Milestone | Shipped Scope | Spec / Archive |
| :--- | :--- | :--- |
| **Native Rust v2 Engine & Standalone Distribution** (`v2.0.0`–`v2.3.0`) | Zero-dependency native Rust engine (`38` workspace crates + embedded `cypher-sql` compiler), `.ce/graph.db` SQLite v8 (`mimalloc` + `rayon` + parallel `WalkBuilder` discovery), `19` CLI $\leftrightarrow$ MCP tools (`ce scan`, `ce context`, `ce evidence`, `ce doctor`, `ce blueprint` v1), 6 standalone platform binaries (`win`/`osx`/`linux` × `x64`/`arm64`), and platform-bundled VSIX packages with simplified binary resolution. | [`indexer-v2-architecture.md`](../architecture/indexer-v2-architecture.md), [`FULL_PARITY_ROADMAP.md`](../FULL_PARITY_ROADMAP.md) |
| **Creation-Time Evidence & In-Place Incremental Indexing** (`v2.3.0`) | Creation-time `SymbolEvidenceProps` on L4 semantic edges and `RolledUpEvidenceProps` (`evidence_ids`, `evidence_count`, `evidence_truncated`, cap `200`) on L5 architectural rollups inside `graph.db` v8 (zero extra tables), shared `ce-analysis::evidence` query engine powering HTTP/CLI (`ce evidence`)/MCP (`get_evidence`), and `O(dirty files)` in-place WAL incremental updates with live L5 rollup recomputation and automatic orphan L4 resource pruning. | [`indexer-v2-architecture.md`](../architecture/indexer-v2-architecture.md), [`CHANGELOG.md`](../../CHANGELOG.md) |
| **90 Pure-UAST File Parsers, 46 Project Parsers & Top-3 Cloud Parity** (`v2.0.0`–`v2.2.1`) | `26` isolated pure-UAST parser crates (`0` `std::fs`, `0` raw `.kind()`), **Starlark / Bazel / Buck2** (former `P5`), Pulumi, Serverless, Reverse Proxies (Nginx/HAProxy/Envoy/Traefik), 6 server-side HTML template engines, procedural PL/SQL & T-SQL, WSDL/XSD, Cypher, KQL, Gherkin, HTTP, T4, Spring SPI, Systemd, Helm `.tpl`, Jsonnet, full AWS / Azure / GCP parity, upgraded C# / TypeScript / Kotlin / Java grammars (`955/955` archive repos clean, `−94%` `ScanIssue`s), and O(1) `KnownUnparsedExtensions`. | [`supported-languages.md`](../supported-languages.md), [`parser-architecture.md`](../architecture/parser-architecture.md) |
| **Pure Ontology, Scoped Ignore & Zero-Debt SIG Gates** (`v2.0.0`–`v2.2.0`) | Pure `ce-ontology` schema crate (`semantic_classifiers.rs` removed, `SIG-RS-B-008` at `0` violations), scoped per-ecosystem `ProjectParser::ignore_dirs()` + `.ceignore`, **58 built-in starter SIG gates** (`starter_gates.yaml`), and **`14/14` self-hosting Rust architectural gates** (`SIG-RS-B-001..008`, `SIG-RS-C-001..006`) passing with `0` violations and `0` baselined debt. | [`PURE_ONTOLOGY_PROPOSAL.md`](../proposals/PURE_ONTOLOGY_PROPOSAL.md), [`SCOPED_IGNORE_PROVIDERS_PROPOSAL.md`](../proposals/SCOPED_IGNORE_PROVIDERS_PROPOSAL.md) |
| **5-Layer Ontology & SQLite Schema v8 (`nid`, Native Columns & Numeric Enums)** (`v1.70`–`v2.2.x`) | Canonical 5-layer graph schema (`GraphKindCodec`), explicit `nid INTEGER PRIMARY KEY`, promoted `name`/`path`/`file_path` columns, 12 closed ontology enums stored as compact `u8` integers with typed Cypher enum constants (`LiteralRole.Business`, `ScopeKind.Catch`, ...) and automatic `RETURN` string decoding, concurrent WAL readers + Cypher index pushdowns, and Windows-safe SQLite Online Backup swap. | [`ontology-model.md`](../architecture/ontology-model.md), [`NUMERIC_ENUM_PROPERTIES_AND_CYPHER_CONSTANTS_PROPOSAL.md`](../proposals/NUMERIC_ENUM_PROPERTIES_AND_CYPHER_CONSTANTS_PROPOSAL.md) |
| **Complete UAST, Loop Context, Argument Provenance & Memory Compaction** (`v1.79`–`v2.2.1`) | Full UAST node population, `CallSiteExecutionContext` (`in_loop`, `loop_depth`, `is_conditional`, `in_try`, `in_lock`, `is_awaited`), `:Parameter` / `:CallArgument` `FLOWS_TO` provenance, `:Scope` hierarchy, and polynomial loop gates (`SIG-M-R-003`, `SIG-M-R-004`). | [`uast-completion-and-lightweight-flow-analysis-proposal.md`](../archive/uast-completion-and-lightweight-flow-analysis-proposal.md), [`uast-performance-and-loop-semantics-proposal.md`](../archive/uast-performance-and-loop-semantics-proposal.md) |
| **Semantic Invariant Gates v2, Clustering & Web Views** (`v1.52`–`v2.2.1`) | Node-returning Cypher gates, call-site coordinates, SHA-256 monotonic ratchets, `--format sarif` / `--format github`, Leiden clustering, `DeploymentMapView`, `CicdPipelineView`, `OntologyExplorerView`, `ProjectDependenciesView`, `ProjectMapView`, `UniversalGraphMap` + `InspectorSidebarView`, and `code-explorer.app` SPA (`/architectures`, `/ontology`, `/benchmarks`). | [`CHANGELOG.md`](../../CHANGELOG.md) |

---

## 2. Active Priorities (`P1` -> `P5`)

With scanning, storage, clustering, gates, and MCP mature at 700-project / 1M-node scale, engineering focus shifts to **interactive architectural visualization**, **subgraph extraction for refactoring**, **zero-install web/CI adoption**, and the **Enterprise team server**.

### P1 — VS Code Extension Visualizations v2 (`System · Modules · Code · Data`)
- **Proposal:** [`vscode-extension-architecture-v2-proposal.md`](../proposals/vscode-extension-architecture-v2-proposal.md) & [`layered-ontology-and-flow-visualization-proposal.md`](../proposals/layered-ontology-and-flow-visualization-proposal.md)
- **Status:** 🟡 **In Progress**
- **Shipped:**
  - [x] `EngineSupervisor` FSM, `HostRpcBroker`, `GraphSessionStore`, and simplified bundled-VSIX binary resolution (`v2.2.1`).
  - [x] `OntologyExplorerView`, `ProjectDependenciesView`, `ProjectMapView`, `DeploymentMapView`, `CicdPipelineView`, auto-clustered `System Map`, and contextual `InspectorSidebarView`.
- **Remaining Scope:**
  - [ ] Unify remaining legacy views onto the shared session shell and `InspectorSidebarView`, retiring legacy standalone drawers in `App.tsx` and decomposing `DomainArchitectureView.tsx`.
  - [ ] Complete the remaining scale-level views & overlays:
    - **System**: unified `Service Flow` (directional runtime HTTP/gRPC/messaging flow).
    - **Modules**: seamless drill-down `Cluster -> Project -> Module Map` with Layer 5 classical horizontal layers & diagnostic overlays.
    - **Code**: dedicated **`Class Map`** (types, inheritance, DI wiring) and **`Call Flow`** (end-to-end trace from `Endpoint` / `EntryPoint` to tables and external calls).
    - **Data**: dedicated **`Database Map`** (shared-DB ownership topology) and **`Data Flow`** (`Writers -> Table / Topic -> Readers` lineage view).

### P2 — Interactive Subgraph Extraction & Refactoring Workbench (Cut / Seam Analysis)
- **Proposal:** [`service-blueprint-and-adversarial-parity-v2-proposal.md`](../proposals/service-blueprint-and-adversarial-parity-v2-proposal.md)
- **Status:** 🟡 **Partially Shipped** (`ce-blueprint` v1 4-stage `Extract -> Rearchitect -> Dump -> Follow` shipped in CLI & MCP; interactive Cut/Seam UI and `ce-blueprint` v2 obligations/waivers/selftest remain open).
- **Scope:**
  - [x] **`ce-blueprint` v1 (`ce blueprint` / `manage_service_blueprint`)**: 4-stage service migration extraction and tracking workflow.
  - [ ] **Subgraph Isolation & Cut Calculation**: Multi-select nodes (classes, folders, modules, or services) to isolate the target interior + 1-hop boundary ring and compute cut cost (interior edges, inbound/outbound seams, bidirectional cycle & shared-DB cut blockers).
  - [ ] **Interactive What-If Boundary Editing**: Toggle boundary candidates in/out of the subgraph on the canvas and recalculate seam count and cycle blockers in real time.
  - [ ] **One-Click Outputs (Gates & MCP)**:
    - **Lock Boundary as Gate**: Export the chosen cut boundary into `.ce/gates/*.yaml` with an automatic `ratchet` baseline.
    - **Export Refactoring Pack (`ce slice --cut` / MCP)** & **`ce-blueprint` v2**: Emit deterministic extraction manifests with seven-family obligations, ADR waivers, and mutation `selftest`.

### P3 — Zero-Install Web Showcase, PR Architectural Guard & Authoring DX
- **Proposals:** [`web-graph-snapshot-and-live-explorer-proposal.md`](../proposals/web-graph-snapshot-and-live-explorer-proposal.md), [`ontology-visualization-and-cypher-intellisense-proposal.md`](../proposals/ontology-visualization-and-cypher-intellisense-proposal.md)
- **Status:** 🟡 **Partially Shipped**
- **Shipped:**
  - [x] `code-explorer.app` SPA with `/architectures`, `/ontology`, and `/benchmarks` pages.
  - [x] `proto/ontology-schema.json`, `/api/ontology`, and `OntologyExplorerView`.
  - [x] `--format sarif` (SARIF v2.1.0) and `--format github` output formats on `ce gate check`.
- **Remaining Scope:**
  - [ ] **Web Graph Snapshot & Live Demo** (`ce export --web` compact JSON `30–120 KB` gzip + read-only browser viewer at `code-explorer.app/demo` for flagship OSS repos; Phase 2: on-demand `code-explorer.app/<owner>/<repo>` public scanner).
  - [ ] **PR Architectural Guard (`ce gate check --since <git-ref>`)** — Sub-second diff-scoped gate check + turnkey GitHub Action posting PR architectural delta & violation summaries.
  - [ ] **Downloadable Gate Packs (`ce gate install <pack>`)** — Install curated SIG packs (`clean-architecture`, `hexagonal`, `modular-monolith`, `cqrs`, `microservices-isolation`) directly from `code-explorer.app/architectures`.
  - [ ] **Cypher & SIG Template IntelliSense** — Context-aware label, relationship, property, and `{alias.property}` autocomplete inside `CypherEditor.tsx` and `GateEditorView.tsx`.

### P4 — Team & Enterprise Platform (Shared PostgreSQL Graph & Library Registry)
- **Proposals:** [`preindexed-library-registry-and-enterprise-graph-branching-proposal.md`](../proposals/preindexed-library-registry-and-enterprise-graph-branching-proposal.md), [`code-explorer-cloud-saas-architecture-plan.md`](../proposals/code-explorer-cloud-saas-architecture-plan.md)
- **Status:** ⚪ **Open (Strategic Platform Track)**
- **Scope:**
  - [ ] **Enterprise Graph Server on PostgreSQL + Git Branch Delta Overlays**: Store immutable `main` base graphs + lightweight per-PR `branch_tombstones` / `branch_nodes` / `branch_edges` overlays for sub-second multi-repo CI governance and cross-repo contract verification.
  - [ ] **Pre-Indexed Library Registry (with CodePassport)**: Hydrate `:Package` boundaries with public API + transitive side-effect snapshots across 70,000+ open-source and private packages without indexing `node_modules` locally.
  - [x] **Storage v8 Compact Enums** ([`NUMERIC_ENUM_PROPERTIES_AND_CYPHER_CONSTANTS_PROPOSAL.md`](../proposals/NUMERIC_ENUM_PROPERTIES_AND_CYPHER_CONSTANTS_PROPOSAL.md)): Persisted all 12 closed ontology enum properties as compact `u8` integers with typed compile-time Cypher enum constants and automatic string decoding (`PRAGMA user_version = 8`).

### P5 — Additional Languages & Build Ecosystems (`Starlark` / Bazel / Buck2)
- **Status:** ✅ **Completed (`v2.1.2`–`v2.2.1`)**
- **Shipped Scope:**
  - [x] **Starlark Parser & Bazel / Buck2 Discovery** (`.bzl`, `.star`, `MODULE.bazel`, `WORKSPACE*`, `BUILD*`, `BUCK`) shipped in `ce-parser-infra` alongside 89 other registered file parsers and 45 other project manifest parsers (total **90 file / 46 project parsers** across 26 modular Rust crates).

---

## 3. Dependency Flow

```mermaid
flowchart TD
    P5["P5. Starlark / Bazel / Buck2 & 90 Parsers\n(COMPLETED in v2.1.2-v2.2.1)"]
    P1["P1. VS Code Visualizations v2\n(In Progress: Unified Shell + Class/Call/DB/Data Flow)"]
    P2["P2. Subgraph Cut & Blueprint v2\n(Partially Shipped: Blueprint v1 done; Cut UI + Lock Gate open)"]
    P3A["P3a. WebGraphSnapshot & Live Demo\n(ce export --web + code-explorer.app/demo)"]
    P3B["P3b. PR Diff Guard, Gate Packs & Cypher IntelliSense\n(ce gate check --since + ce gate install + IntelliSense)"]
    P4["P4. Enterprise PostgreSQL Graph & Library Registry\n(Branch Delta Overlays + CodePassport)"]

    P5 -.-> P1
    P1 --> P2
    P1 --> P3A
    P2 --> P3B
    P3B --> P4
```

---

## 4. Proposals Status Index (`docs/proposals/`)

| Proposal | Status | Notes |
| :--- | :--- | :--- |
| [`PURE_ONTOLOGY_PROPOSAL.md`](../proposals/PURE_ONTOLOGY_PROPOSAL.md) | ✅ Completed (`v2.2.0`) | `semantic_classifiers.rs` removed; `SIG-RS-B-008` at `0` violations. |
| [`SCOPED_IGNORE_PROVIDERS_PROPOSAL.md`](../proposals/SCOPED_IGNORE_PROVIDERS_PROPOSAL.md) | ✅ Completed (`v2.1`–`v2.2.1`) | Per-ecosystem `ignore_dirs()` + `.ceignore` + parallel `WalkBuilder`. |
| [`REFACTORING_CHECKLIST.md`](../proposals/REFACTORING_CHECKLIST.md) | ✅ Completed (`v2.0.0`) | All v1 parity refactoring gates verified. |
| [`REFACTORING_CHECKLIST_V2.md`](../proposals/REFACTORING_CHECKLIST_V2.md) | ✅ Completed (`v2.0`–`v2.2.0`) | Pure UAST + zero-debt SIG gates. |
| [`REFACTORING_CHECKLIST_V3.md`](../proposals/REFACTORING_CHECKLIST_V3.md) | ✅ Completed (`v2.0`–`v2.2.0`) | `METHOD_SINK_TABLE` & `canonical_scope_kind` removed; Packet B MCP/CLI shipped. |
| [`PARSERS_MIGRATION_PLAN.md`](../proposals/PARSERS_MIGRATION_PLAN.md) | ✅ Completed (`v2.0`–`v2.2.1`) | 15 C# assemblies migrated and surpassed (90 file / 46 project parsers). |
| [`MIGRATION_ISSUES.md`](../proposals/MIGRATION_ISSUES.md) | ✅ Completed / Historical | Rust v2 migration complete (`[ISSUE-008]` tracked as ongoing accuracy work). |
| [`PARITY_AUDIT_COLLINSON.md`](../proposals/PARITY_AUDIT_COLLINSON.md) | ✅ Completed / Historical | Pre-v2 parity audit; resolved in `v2.0.0`. |
| [`vscode-extension-architecture-v2-proposal.md`](../proposals/vscode-extension-architecture-v2-proposal.md) | 🟡 In Progress | Core shell, FSM, Deployment/CI/CD/Ontology/Project views & bundled VSIX shipped; `Class`/`Call`/`Data` views & shell cleanup open. |
| [`ontology-visualization-and-cypher-intellisense-proposal.md`](../proposals/ontology-visualization-and-cypher-intellisense-proposal.md) | 🟡 Partially Shipped | Schema export, `/api/ontology`, and `OntologyExplorerView` shipped; Cypher IntelliSense open. |
| [`layered-ontology-and-flow-visualization-proposal.md`](../proposals/layered-ontology-and-flow-visualization-proposal.md) | 🟡 Partially Shipped | Call-site loop/execution flags & Project/Deployment/CI/CD views shipped; Layer 5 horizontal layers & telemetry overlays open. |
| [`service-blueprint-and-adversarial-parity-v2-proposal.md`](../proposals/service-blueprint-and-adversarial-parity-v2-proposal.md) | 🟡 Partially Shipped | `ce-blueprint` v1 shipped; v2 obligations/waivers/selftest open. |
| [`web-graph-snapshot-and-live-explorer-proposal.md`](../proposals/web-graph-snapshot-and-live-explorer-proposal.md) | ⚪ Proposed | `ce export --web` and `code-explorer.app/demo` open. |
| [`NUMERIC_ENUM_PROPERTIES_AND_CYPHER_CONSTANTS_PROPOSAL.md`](../proposals/NUMERIC_ENUM_PROPERTIES_AND_CYPHER_CONSTANTS_PROPOSAL.md) | ✅ Completed (`graph.db` v8) | 12 closed ontology enums stored as compact `u8` codes; typed Cypher enum constants, typo diagnostics & auto-decoding shipped (`language` kept open-ended). |
| [`code-explorer-cloud-saas-architecture-plan.md`](../proposals/code-explorer-cloud-saas-architecture-plan.md) | ⚪ Proposed / Draft | Approved architecture baseline for multi-repo SaaS. |
| [`preindexed-library-registry-and-enterprise-graph-branching-proposal.md`](../proposals/preindexed-library-registry-and-enterprise-graph-branching-proposal.md) | ⚪ Proposed / Concept | PostgreSQL branch overlays & CodePassport package registry. |
