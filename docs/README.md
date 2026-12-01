# CodeExplorer Documentation Portal 📚

**Executable Architecture Intelligence for Engineers & AI Coding Agents.**  
AI agents and linters see individual files, not system architecture. **CodeExplorer (`ce`)** extracts a deterministic 5-layer graph of every service, module, endpoint, queue, and database table—powering interactive architecture views in VS Code, context-minimal MCP tools, and monotonic Semantic Invariant Gates (`SIG`) in CI.

This portal organizes architectural specifications, active design proposals, benchmark registries, roadmap tracking, and historical archives.

---

## 🗺️ Documentation Map

```
site/                                         # Interactive Web Documentation Portal (https://code-explorer.app)
├── index.html                                # Web Documentation & Interactive Landing Page
├── benchmarks.html                           # Reproducible Agent & Engine Benchmark Suite
├── deploy.sh                                 # Production Deployment Script
└── README.md                                 # Site Development & Operations Guide

docs/                                         # Technical Architecture & Reference Specifications
├── README.md                                 # This Documentation Portal & Index
├── ontology.md                               # Live Auto-Generated Ontology Reference (50 Nodes, 64 Edges)
│
├── architecture/                             # Core Technical Architecture & Foundations
│   ├── ontology-model.md                     # 5-Layer Decoupled Graph Ontology Specification
│   ├── ingestion-pipeline.md                 # 5-Stage Streaming Ingestion Pipeline & SQLite v7 Persistence
│   ├── query-engine.md                       # SQLite Graph Database & Cypher-to-SQL Compiler
│   ├── uast-structure.md                     # Canonical UAST Node Hierarchy & Dataflow Reference
│   ├── fractal-orthogonal-invariant-matrix.md# Fractal Orthogonal Invariant Matrix (FOIM 5x4) Specification
│   └── vscode-extension.md                   # Interactive VS Code Extension Architecture
│
├── roadmap/                                  # Product & Engineering Priorities
│   └── README.md                             # Master Product & Engineering Roadmap (Single Source of Truth)
│
├── proposals/                                # Active Technical Proposals (Not Yet 100% Shipped)
│   ├── vscode-extension-architecture-v2-proposal.md         # P1: Unified Diagram Shell, RPC Broker & 9-View Suite
│   ├── layered-ontology-and-flow-visualization-proposal.md  # P1: Directional Layered Flow & Diagnostic Overlays
│   ├── web-graph-snapshot-and-live-explorer-proposal.md     # P3: ce export --web & Live Browser Explorer
│   ├── ontology-visualization-and-cypher-intellisense-proposal.md # P3: Cypher & SIG Template IntelliSense
│   ├── preindexed-library-registry-and-enterprise-graph-branching-proposal.md # P4: Enterprise Server & Package Registry
│   └── universal-parser-proposal.md          # P5: Profile-Driven UniversalAstVisitor & Swift/C++ PoC
│
├── examples/                                 # Reusable Gate Packs & Audit Queries
│   ├── gates/                                # Starter YAML Semantic Invariant Gates
│   └── audit-queries/                        # Parameterized Cypher Architecture Audit Queries
│
├── benchmarks/                               # Polyglot Repositories for Autonomous Testing
│   ├── README.md                             # Benchmark Methodology & Evaluation Guide
│   ├── flagship-projects.md                  # Top 50 Flagship Projects (Monorepos, Full Stacks)
│   └── compact-projects.md                   # Top 50 Compact Idiomatic Libraries (~1k–25k LOC)
│
└── archive/                                  # Completed Historical Proposals & Plans
    ├── ecosystem-library-expansion-wave2-proposal.md
    ├── partial-layer-and-in-memory-scanning-proposal.md
    ├── project-map-proposal.md
    ├── semantic-archetypes-and-yaml-projections-proposal.md
    ├── semantic-gates-v2-node-extraction-and-thresholds-proposal.md
    ├── uast-completion-and-lightweight-flow-analysis-proposal.md
    ├── uast-performance-and-loop-semantics-proposal.md
    ├── universal-edge-and-node-evidence-proposal.md
    ├── universal-graph-map-and-inspector-unification-proposal.md
    ├── roadmap-epics-v1.10-v1.55-todo.md
    ├── cross-service-detection.md
    ├── typed-cypher-queries-plan.md
    ├── domain-cleanup-and-generic-architecture-plan.md
    ├── semantic-resolution-and-hacks-cleanup-plan.md
    ├── library-parser-extraction.md
    └── self-descriptive-ontology-plan.md
```

---

## 📑 Active Document Catalog

| Document | Category | Status | Summary |
| :--- | :--- | :--- | :--- |
| [**`ontology.md`**](ontology.md) | Reference | **Live (Generated)** | Auto-generated dictionary of all 50 node types, 64 relationships, properties, and URN schemes. |
| [**`roadmap/README.md`**](roadmap/README.md) | Roadmap | **Active Master** | Master priority-ordered roadmap (`P1` Visualizations -> `P2` Subgraph Cut -> `P3` Web/CI -> `P4` Enterprise). |
| [**`architecture/ontology-model.md`**](architecture/ontology-model.md) | Architecture | **Active Standard** | 5-layer decoupled graph ontology (Physical, Project, Syntactic, Semantic, Logical). |
| [**`architecture/ingestion-pipeline.md`**](architecture/ingestion-pipeline.md) | Architecture | **Active Standard** | Streaming ingestion pipeline (`WorkspaceIndexer`), Tree-sitter/Superpower parsers, and bulk SQLite writer. |
| [**`architecture/query-engine.md`**](architecture/query-engine.md) | Architecture | **Active Standard** | SQLite v7 schema (`nodes`, `edges`), read connection pool, and OpenCypher-to-SQL compiler. |
| [**`architecture/uast-structure.md`**](architecture/uast-structure.md) | Architecture | **Active Standard** | Canonical UAST node hierarchy, execution context flags, and intra-procedural dataflow summaries. |
| [**`architecture/fractal-orthogonal-invariant-matrix.md`**](architecture/fractal-orthogonal-invariant-matrix.md) | Architecture | **Active Standard** | Formal FOIM $5 \times 4$ matrix governing Semantic Invariant Gates across scopes and dimensions. |
| [**`architecture/vscode-extension.md`**](architecture/vscode-extension.md) | Architecture | **Active Standard** | VS Code extension host supervision, RPC broker, and Webview graph architecture. |
| [**`proposals/vscode-extension-architecture-v2-proposal.md`**](proposals/vscode-extension-architecture-v2-proposal.md) | Proposal (`P1`) | **In Progress** | Unified diagram session core, renderer adapters, and canonical `System · Modules · Code · Data · Gates` views. |
| [**`proposals/layered-ontology-and-flow-visualization-proposal.md`**](proposals/layered-ontology-and-flow-visualization-proposal.md) | Proposal (`P1`) | **Active Proposal** | Directional layered `Project Flow`, horizontal `ArchLayer` containers, and diagnostic lenses. |
| [**`proposals/web-graph-snapshot-and-live-explorer-proposal.md`**](proposals/web-graph-snapshot-and-live-explorer-proposal.md) | Proposal (`P3`) | **Active Proposal** | `ce export --web` compact JSON contract and zero-install browser explorer (`code-explorer.app/demo`). |
| [**`proposals/ontology-visualization-and-cypher-intellisense-proposal.md`**](proposals/ontology-visualization-and-cypher-intellisense-proposal.md) | Proposal (`P3`) | **Partially Shipped** | `ontology-schema.json` & `OntologyExplorerView` shipped; Cypher & SIG template IntelliSense remaining. |
| [**`proposals/preindexed-library-registry-and-enterprise-graph-branching-proposal.md`**](proposals/preindexed-library-registry-and-enterprise-graph-branching-proposal.md) | Proposal (`P4`) | **Active Proposal** | PostgreSQL multi-repo server with Git branch delta overlays and pre-indexed package surface registry. |
| [**`proposals/universal-parser-proposal.md`**](proposals/universal-parser-proposal.md) | Proposal (`P5`) | **Scoped PoC** | Profile-driven `UniversalAstVisitor` parity experiment and `Swift` / `C++` onboarding. |
| [**`benchmarks/README.md`**](benchmarks/README.md) | Benchmarks | **Active Standard** | Polyglot benchmark suites and evaluation methodology. |

---

## 🧭 Where to Start

- **Checking priorities or picking up next work?** Start with the [Master Product & Engineering Roadmap](roadmap/README.md).
- **New to CodeExplorer's internals?** Read [5-Layer Graph Ontology](architecture/ontology-model.md) and [Ingestion Pipeline](architecture/ingestion-pipeline.md).
- **Writing or debugging Cypher queries & SIG gates?** Read the [Query Engine Guide](architecture/query-engine.md) and browse the [Live Ontology Reference](ontology.md).

---

## ✍️ Documentation Guidelines

1. **Strict English**: All documentation, code comments, and commit messages are written in English.
2. **Never Edit `ontology.md` Manually**: It is regenerated automatically during build by `OntologyGen`.
3. **Keep Architecture Aligned with Code**: Update `architecture/` whenever core storage, pipeline, or ontology contracts change.
4. **Archive Completed Proposals**: Once a proposal in `proposals/` is 100% delivered, move it to `archive/` with an `Archived / Completed` status header and record the summary in [`roadmap/README.md`](roadmap/README.md) and [`CHANGELOG.md`](../CHANGELOG.md).
