# CodeExplorer — Master Product & Engineering Roadmap

This document is the single source of truth for **CodeExplorer (`ce`)** milestones, active architectural proposals in [`docs/proposals/`](../proposals/), and the priority-ordered product & engineering backlog.

**Last Updated:** 2026-12-01 (`v1.109.4`)

---

## 1. Delivered Foundations (Archived in [`docs/archive/`](../archive/))

All core ingestion, polyglot parsing, Cypher transpilation, local SQLite scale, clustering, and MCP parity foundations are shipped and verified in production:

| Milestone | Shipped Scope | Spec / Archive |
| :--- | :--- | :--- |
| **5-Layer Ontology & SQLite Schema v7 (`nid` + Native Columns)** (`v1.70`–`v1.109.4`) | 50 node kinds and 64 relationship kinds (`GraphKindCodec`), explicit `nid INTEGER PRIMARY KEY`, promoted `name`/`path`/`file_path` columns, concurrent WAL `SqliteReadConnectionPool` + `2 GB` `mmap_size`, Cypher index pushdowns, and automatic `VACUUM` on `--clear` (`1M` nodes / `700` projects in milliseconds). | [`ontology-model.md`](../architecture/ontology-model.md), [`query-engine.md`](../architecture/query-engine.md) |
| **Streaming Polyglot Scanner, 14 Parser Assemblies & 313+ Framework Detectors** (`v1.73`–`v1.108`) | Zero-source-read Layer 1 directory discovery, fused per-project Layer 3/4 streaming with immediate buffer eviction, custom Tree-sitter grammars + `Superpower` combinators across C#, TypeScript/JS, Java, Kotlin, Python, Go, Rust, PHP, Perl, SQL (8 dialects + Liquibase), Terraform/Terragrunt, Groovy, GWT, JSF/Seam, ColdFusion, and Android, plus pluggable `.codeexplorer/detectors/*.yaml` (`ce detector`). | [`semantic-archetypes-and-yaml-projections-proposal.md`](../archive/semantic-archetypes-and-yaml-projections-proposal.md), [`ecosystem-library-expansion-wave2-proposal.md`](../archive/ecosystem-library-expansion-wave2-proposal.md), [`partial-layer-and-in-memory-scanning-proposal.md`](../archive/partial-layer-and-in-memory-scanning-proposal.md) |
| **Complete UAST, Loop Context, Argument Provenance & Memory Compaction** (`v1.79`–`v1.108`) | Full UAST node population, `CallSiteExecutionContext` (`in_loop`, `loop_depth`, `is_conditional`, `in_try`, `in_lock`, `is_awaited`), `:Parameter` / `:CallArgument` `FLOWS_TO` provenance, `:Scope` hierarchy, post-Layer-4 AST body eviction (`SIG-P-B-014`), and polynomial loop gates (`SIG-M-R-003`, `SIG-M-R-004`). | [`uast-completion-and-lightweight-flow-analysis-proposal.md`](../archive/uast-completion-and-lightweight-flow-analysis-proposal.md), [`uast-performance-and-loop-semantics-proposal.md`](../archive/uast-performance-and-loop-semantics-proposal.md) |
| **Semantic Invariant Gates v2 & 41+ Built-In Gate Catalog** (`v1.52`–`v1.98`) | Node-returning Cypher gates (`RETURN src, r, tgt`), call-site coordinates, parameterized templates, warning/error thresholds, SHA-256 monotonic `RatchetService`, CQRS / 12-Factor / Data-Sensitivity starter gates, `--format sarif` (SARIF v2.1.0), and `--format github`. | [`semantic-gates-v2-node-extraction-and-thresholds-proposal.md`](../archive/semantic-gates-v2-node-extraction-and-thresholds-proposal.md) |
| **Creation-Time Provenance, C3 Project Map & Universal Graph Map** (`v1.69`–`v1.84`) | Creation-time `evidence_ids` & rolled-up Layer 4/5 edge provenance, C3 `Project Map` with module lifting and SCC cycle detection (`SIG-C-B-004`), and `<UniversalGraphMap />` + 4-tab `InspectorSidebarView`. | [`universal-edge-and-node-evidence-proposal.md`](../archive/universal-edge-and-node-evidence-proposal.md), [`project-map-proposal.md`](../archive/project-map-proposal.md), [`universal-graph-map-and-inspector-unification-proposal.md`](../archive/universal-graph-map-and-inspector-unification-proposal.md) |
| **Deterministic Architectural Clustering & 1-to-1 CLI/MCP Surface** (`v1.88`–`v1.109.1`) | Hub-separated Leiden clustering, `FanOutPool` & `Shared Libraries` separation, `.codeexplorer/clusters.json`, lazy server/UI cluster expansion (`ce clusters`, `get_workspace_clusters`), one-shot task context (`ce context`, `get_task_context`), and 16-tool CLI $\leftrightarrow$ MCP equivalence. | [`CHANGELOG.md`](../../CHANGELOG.md) |

---

## 2. Active Priorities (`P1` -> `P5`)

With scanning, storage, clustering, gates, and MCP mature at 700-project / 1M-node scale, engineering focus shifts to **interactive architectural visualization**, **subgraph extraction for refactoring**, **zero-install web/CI adoption**, and the **Enterprise team server**.

### P1 — VS Code Extension Visualizations v2 (`System · Modules · Code · Data`)
- **Proposal:** [`vscode-extension-architecture-v2-proposal.md`](../proposals/vscode-extension-architecture-v2-proposal.md) & [`layered-ontology-and-flow-visualization-proposal.md`](../proposals/layered-ontology-and-flow-visualization-proposal.md)
- **Status:** 🟡 **In Progress** (`EngineSupervisor` FSM, `HostRpcBroker`, `GraphSessionStore`, `OntologyExplorerView`, `ProjectDependenciesView`, and auto-clustered `System Map` shipped; Webview view consolidation remaining).
- **Remaining Scope:**
  1. Unify all views onto the shared session shell and `InspectorSidebarView`, retiring legacy standalone drawers in `App.tsx` and decomposing `DomainArchitectureView.tsx`.
  2. Complete and polish the canonical deterministic diagram suite across all four scale levels:
     - **System**: `System / Cluster Map` + unified `Service Flow` (directional runtime HTTP/gRPC/messaging flow).
     - **Modules**: `Project Dependencies` + `Layer Dependencies (Tiers)` + seamless drill-down `Cluster -> Project -> Module Map` (with directional layered flow & diagnostic overlays).
     - **Code**: **`Class Map`** (types, inheritance, DI wiring) and **`Call Flow`** (end-to-end trace from `Endpoint` / `EntryPoint` to tables and external calls).
     - **Data**: **`Database Map`** (shared-DB ownership topology) and **`Data Flow`** (`Writers -> Table / Topic -> Readers` lineage view).

### P2 — Interactive Subgraph Extraction & Refactoring Workbench (Cut / Seam Analysis)
- **Status:** ⚪ **Next Flagship Workflow** (builds directly on P1 views, `ce slice`, SIG ratchets, and MCP).
- **Scope:**
  1. **Subgraph Isolation & Cut Calculation**: Multi-select nodes (classes, folders, modules, or services) to isolate the target interior + 1-hop boundary ring and compute cut cost:
     - *Interior edges* (move cleanly together),
     - *Inbound / Outbound seams* (future public interfaces, DTOs, or API contracts),
     - *Cut blockers* (bidirectional `A <-> B` compile/runtime cycles and shared database table `READS_FROM`/`WRITES_TO` contention).
  2. **Interactive What-If Boundary Editing**: Toggle boundary candidates in/out of the subgraph on the canvas and recalculate seam count and cycle blockers in real time.
  3. **One-Click Outputs (Gates & MCP)**:
     - **Lock Boundary as Gate**: Export the chosen cut boundary into `.codeexplorer/gates/*.yaml` with an automatic `ratchet` baseline so new cross-boundary couplings cannot regress while refactoring is in progress.
     - **Export Refactoring Pack (`ce slice --cut` / MCP)**: Emit a deterministic extraction manifest (files moving unmodified, exact seam call sites requiring interfaces/adapters, cycle blockers, and affected tests) for AI coding agents or developers.

### P3 — Zero-Install Web Showcase, PR Architectural Guard & Authoring DX
- **Proposals:**
  - [`web-graph-snapshot-and-live-explorer-proposal.md`](../proposals/web-graph-snapshot-and-live-explorer-proposal.md) — **Phase 1**: `ce export --web` compact JSON (`30–120 KB` gzip) + lightweight read-only browser viewer (`code-explorer.app/demo`) showcasing interactive graphs of flagship OSS repositories (`twenty`, `OrchardCore`, `argo-cd`) with zero install; **Phase 2**: on-demand `code-explorer.app/<owner>/<repo>` public scanner.
  - **PR Architectural Guard (`ce gate check --since <git-ref>`)** — Sub-second diff-scoped gate check + turnkey GitHub Action posting PR architectural delta & violation summaries (building on existing `--format sarif` and `--format github`).
  - **Architecture Encyclopedia & `ce gate install <pack>`** — Curated downloadable SIG packs (`clean-architecture`, `hexagonal`, `modular-monolith`, `cqrs`, `microservices-isolation`) paired with `code-explorer.app/architectures`.
  - [`ontology-visualization-and-cypher-intellisense-proposal.md`](../proposals/ontology-visualization-and-cypher-intellisense-proposal.md) — `proto/ontology-schema.json`, `/api/ontology`, and `OntologyExplorerView` are shipped; remaining scope is context-aware OpenCypher & `{alias.property}` IntelliSense inside `CypherEditor.tsx` and `GateEditorView.tsx`.

### P4 — Team & Enterprise Platform (Shared PostgreSQL Graph & Library Registry)
- **Proposal:** [`preindexed-library-registry-and-enterprise-graph-branching-proposal.md`](../proposals/preindexed-library-registry-and-enterprise-graph-branching-proposal.md)
- **Status:** ⚪ **Strategic Platform Track**
- **Scope:**
  1. **Enterprise Graph Server on PostgreSQL + Git Branch Delta Overlays**: Port PostgreSQL Cypher compilation into `CodeExplorer.Cypher`, store immutable `main` base graphs + lightweight per-PR `branch_tombstones` / `branch_nodes` / `branch_edges` overlays for sub-second multi-repo CI governance and cross-repo contract verification.
  2. **Pre-Indexed Library Registry (with CodePassport)**: Persist compact public API + transitive side-effect snapshots across 70,000+ open-source and private corporate packages so `:Package` boundaries hydrate without indexing `node_modules` or decompiling binaries locally.

### P5 — Additional Languages & Build Ecosystems (`Starlark` / Bazel / Buck2)
- **Status:** ⚪ **Backlog** (`Swift`, `C++`, and 54 language/infra parsers are shipped in v2; archived R&D note: [`universal-parser-proposal.md`](../archive/v1-csharp/universal-parser-proposal.md)).
- **Scope:**
  - **Starlark Parser & Layer 2 Manifest Discovery** (`.bzl`, `.star`, `BUILD`, `BUILD.bazel`, `WORKSPACE`, `MODULE.bazel`): parse Starlark functions, `load()` imports, macros/rules, and Bazel/Buck2 target dependency edges (`deps`, `srcs`, `exports`) into the unified graph and UAST.

---

## 3. Dependency Flow

```mermaid
flowchart TD
    P1["P1. VS Code Visualizations v2\n(Unified Shell + Class/Call/DB/Data Flow Views)"]
    P2["P2. Subgraph Extraction & Refactoring Workbench\n(What-If Cut Preview + Lock as Gate + Agent Cut Pack)"]
    P3A["P3a. WebGraphSnapshot & Live Demo\n(ce export --web + code-explorer.app/demo)"]
    P3B["P3b. PR Diff Guard, Gate Packs & Cypher IntelliSense\n(ce gate check --since + ce gate install)"]
    P4["P4. Enterprise PostgreSQL Graph & Library Registry\n(Branch Delta Overlays + Pre-Indexed Packages)"]
    P5["P5. Additional Languages & Build Ecosystems\n(Starlark / Bazel / Buck2)"]

    P1 --> P2
    P1 --> P3A
    P2 --> P3B
    P3B --> P4
```
