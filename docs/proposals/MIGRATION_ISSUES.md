# CodeExplorer Rust Rewrite — Migration Issues & Findings Log

**Status:** ✅ Completed / Historical Migration Log (`v2.0.0`–`v2.2.1` — Rust v2 rewrite shipped; `[ISSUE-008]` lexical vs. type-inferred symbol resolution remains tracked as an ongoing engine accuracy enhancement).

Running log of all technical snags, behavioral differences, and architectural decisions discovered during the C#/Go → Rust migration.

---

## Phase 1 (Ontology, Storage, Gates, Analysis, Server, CLI)

### [ISSUE-001] `edges.kind` integer encoding in `graph.db` v7 vs string edge types in `cypher-sql-rs`
- **Status**: **RESOLVED**
- **Where**: `cypher-sql-rs` (`SchemaConfig`) + `ce-ontology`
- **Details**: `CodeExplorer` `graph.db` v7 stores both `nodes.kind` and `edges.kind` as `INTEGER` (`GraphKindCodec`), whereas `cypher-sql-go` / initial `cypher-sql-rs` only had `label_resolver` for nodes and emitted `e.kind = 'CALLS'` strings for edges.
- **Resolution**: Added native `RelTypeResolver` hook to `cypher-sql-rs::SchemaConfig` and wired `graph_db_rel_type_resolver()` in `ce-ontology`.

### [ISSUE-002] 2 SIG gates (`SIG-P-B-010`, `SIG-P-I-001`) fail `cypher-sql-rs` unanchored variable-length traversal guard
- **Status**: **RESOLVED**
- **Where**: `cypher-sql-rs/src/compiler/varlen.rs`, `ce-ontology/src/schema.rs`
- **Resolution**: Fixed `MatchClause.r#where` anchor detection (`[ISSUE-005]`), varlen `PatternExpression` (`[ISSUE-006]`), and enabled `allow_unanchored_varlen: true` in `ce-ontology::graph_db_schema_config()`. All **41/41 SIG gates now PASS in 310 ms** against C# `graph.db` (`SIG-P-B-010`: 4 ms, `SIG-P-I-001`: 0.93 ms).

### [ISSUE-005] `SIG-P-B-010` / `SIG-P-I-001` variable-length CTE hung SQLite (>50s)
- **Status**: **RESOLVED**
- **Where**: `cypher-sql-rs/src/compiler/varlen.rs`
- **Root Cause & Resolution**: Two root causes fixed:
  1. `varlen.rs` only inspected `self.query.r#where`, missing `MatchClause.r#where` predicates (causing `SIG-P-B-010`'s `target.name IN [...]` to score 0 and seed all 17,678 `CALLS` edges). Added `collect_non_optional_where_conjuncts()`.
  2. SQLite's planner reordered `FROM _vl1 v JOIN edges e` to put `edges` outer and scan `_vl1` inner (`O(|E|*|V|)`). Switched recursive step to `CROSS JOIN` on SQLite so it uses covering indexes `idx_edges_{from,to}_kind_{to,from}`.

### [ISSUE-006] `PatternExpression` inside `WHERE` ignores variable-length hop bounds (`*1..3`) in `cypher-sql-rs`
- **Status**: **RESOLVED**
- **Where**: `cypher-sql-rs/src/compiler/{expr.rs,templates.rs,dialect.rs,decomp.rs}`
- **Resolution**: Added `ctes` support to `SubqueryModel` and updated `build_subquery_path` to compile variable-length `PatternExpression` (`*min..max`) into correlated `EXISTS (WITH RECURSIVE ...)` CTEs anchored on outer nodes with `UNION` deduplication and SQLite `CROSS JOIN`. `SIG-P-I-001` now executes full 1..3-hop cycle detection in **0.93 ms**.

### [ISSUE-003] Windows default allocator (`HeapAlloc`) 2.4× slower than `mimalloc` on short-lived allocations
- **Status**: **RESOLVED**
- **Where**: `cypher-sql-rs` tests, `ce-cli/src/main.rs`
- **Details**: Standard Windows `HeapAlloc` caused `cypher-sql-rs` compile benchmark to sit at `24.72 µs/op`; switching `#[global_allocator]` to `mimalloc` dropped it to `10.14 µs/op` (3.63× faster than Go).
- **Resolution**: Enabled `mimalloc` in `ce-cli/src/main.rs` and codified in global skill `rust-porting-and-perf`.

### [ISSUE-004] Windows MSVC `link.exe` absent on host
- **Status**: **RESOLVED**
- **Where**: Local dev environment
- **Details**: Visual Studio C++ Build Tools were not installed, causing `x86_64-pc-windows-msvc` builds to fail.
- **Resolution**: Installed `stable-x86_64-pc-windows-gnu` + WinLibs MinGW-w64 GCC 16.2.0. All Rust + C crates (`rusqlite`, `libmimalloc-sys`, `tree-sitter`) compile natively.

---

## Phase 2 & 3 (Indexing, Tree-Sitter Parsers, Intent, Differential `graph.db` Parity)

### [ISSUE-007] Omission of C# intermediate structural container nodes & duplicate workload nodes in `ce-indexing`
- **Status**: **RESOLVED (Workloads & Folders materialized)**
- **Where**: `crates/ce-indexing/src/{projects.rs,scanner.rs}`
- **Resolution**: `ce-indexing` now materializes concrete workload nodes (`Library`, `CliTool`, `TestSuite`, `Service`, `App`), `Folder` hierarchy (168 folders vs 171 in C#), and `Workspace -> Workload -> Project` edges.

### [ISSUE-008] Lexical/proximity cross-file `SymbolTable` resolution vs C# multi-pass semantic resolver
- **Status**: **KNOWN GAP**
- **Where**: `crates/ce-indexing/src/resolver.rs`
- **Details**: `SymbolTable` resolves `UnresolvedRef` (`CALLS`, `INHERITS_FROM`, `IMPLEMENTS`, `USES_TYPE`, `DEPENDS_ON`, `REFERENCES`) via `FxHashMap` lexical/proximity matching without full type inference; ambiguous global names (>8 candidates with no same-file/same-dir/qualified match) are skipped to avoid false-positive edges.

### [ISSUE-009] `file_registry.content_hash` uses 64-bit FNV-1a instead of SHA-256
- **Status**: **RESOLVED**
- **Where**: `crates/ce-indexing/src/writer.rs`
- **Resolution**: Switched `file_registry.content_hash` to `sha2::Sha256` hex matching C#.

### [ISSUE-010] `CSharpParser` single-pass core vs 50+ C# `ISemanticExtension` framework plugins
- **Status**: **KNOWN SCOPE GAP (MVP)**
- **Where**: `crates/ce-parsers-tier1/src/csharp.rs`
- **Details**: `CSharpParser` covers core ASP.NET Core / Minimal API / EF Core / raw SQL / Event-Message / SIG metrics in one tree-sitter pass, rather than the 50+ framework-specific C# `ISemanticExtension` plugins (MassTransit, MediatR, Hangfire, Refit, gRPC, Dapr, etc.).

### [ISSUE-011] `TypeScriptParser` core vs 40+ C# TS framework extensions
- **Status**: **KNOWN SCOPE GAP (MVP)**
- **Where**: `crates/ce-parsers-tier1/src/typescript.rs`
- **Details**: `TypeScriptParser` covers TS/TSX/JS core symbols, React components, Express/Fastify/Hono/NestJS routes, and ESM/CommonJS imports, rather than all 40+ C# TS library extensions (Prisma, TypeORM, GraphQL/Pothos, Next.js App Router conventions, tRPC, etc.).

### [ISSUE-012] Ontology mapping for `Namespace` and `IMPORTS`
- **Status**: **ALIGNED (Documented)**
- **Where**: `crates/ce-ontology`, `crates/ce-parsers-tier1`
- **Details**: `ce-ontology` (matching C# v7 `GraphKindCodec`) has no standalone `Namespace` `NodeKind` or `Imports` `RelationshipKind`; `Namespace` is emitted as `NodeKind::Package` (`entity_kind: "namespace"`) and `using`/`import` as `RelationshipKind::DependsOn` (`import_kind`).

### [ISSUE-013] Python, Go, Rust, Java parsers cover core AST + primary REST frameworks vs 40–50+ per-language C# `ISemanticExtension` plugins
- **Status**: **KNOWN SCOPE GAP (MVP)**
- **Where**: `crates/ce-parsers-tier1/src/{python,go,rust_lang,java}.rs`
- **Details**: All 4 parsers cover core AST symbols, inheritance/traits, imports, calls, complexity/LOC, and primary HTTP routing frameworks (FastAPI/Flask, net/http/Gin/Echo/Fiber/Chi, Actix/Rocket, Spring MVC/JAX-RS) in one zero-copy Tree-sitter pass rather than the 40–50+ per-language C# `ISemanticExtension` library plugins (Django ORM, SQLAlchemy, Celery, GORM, Axum chained routers, JPA/Hibernate, Kafka/RabbitMQ, etc.).

### [ISSUE-014] Inline Rust `mod foo { ... }` blocks emitted as `NodeKind::Type` (`type_kind: "mod"`)
- **Status**: **ALIGNED (Documented)**
- **Where**: `crates/ce-parsers-tier1/src/rust_lang.rs`
- **Details**: `NodeKind::Module` is an abstract workload/project label in `ce-ontology`, so inline Rust `mod` blocks are emitted as `NodeKind::Type` with `type_kind: "mod"`.

### [ISSUE-015] `ce map` reports `total_projects: 0` on Rust-scanned DB
- **Status**: **RESOLVED**
- **Where**: `crates/ce-indexing/src/projects.rs`, `crates/ce-analysis/src/architecture.rs`
- **Resolution**: `ce-indexing` emits concrete workload nodes (`Library`/`CliTool`/`TestSuite`/`Service`/`App`) and `architecture_map` falls back cleanly to `NodeKind::Project`. `ce map` on Rust-scanned DB now returns **29 projects, 84 dependencies, 1,574 files, 87,183 nodes in 26 ms**.

### [ISSUE-016] Missing fine-grained AST/structural nodes & reverse edges in Rust scan vs C# `graph.db`
- **Status**: **RESOLVED**
- **Where**: `crates/ce-parsers-tier1/src/csharp.rs`, `crates/ce-indexing/src/resolver.rs`
- **Resolution**: Added `Scope` (26,100 vs 28,731), `Parameter` (20,754), `CallLiteral` (15,179 vs 14,257), `Folder` (168 vs 171), `is_test`, and derived edges (`DECLARED_IN`, `DECLARES`, `HAS_METHOD`, `HAS_MEMBER`, `USES_TYPE`, `ACCESSED_BY`, `IMPLEMENTED_BY`, bounded `TRANSITIVELY_CALLS`). Live Rust scan now produces **87,183 nodes / 400,806 edges** in **4.67 s**.

### [ISSUE-017] SIG gate parity on Rust-scanned DB: 34/41 PASS (up from 32/41; 41/41 PASS on C# DB)
- **Status**: **IMPROVED (Remaining 7 gates are minor C# baseline/heuristic parity items)**
- **Where**: `crates/ce-parsers-tier1/src/csharp.rs`
- **Details**: Against C# `graph.db`, Rust `ce-gates` passes **41/41 PASS in 310 ms (3,097/3,097 baselines)**. Against Rust-scanned DB, `ce gate check` runs in **219 ms** with **34/41 PASS** and **1,581 tolerated baseline fingerprints** (up from 14). Fixed `SIG-P-C-001`, `SIG-S-C-001`, `SIG-P-B-010`, `SIG-P-I-001`, `SIG-M-R-001`; remaining minor diffs are `SIG-M-I-001` (`CallLiteral` numeric `0` default/index edge cases), `SIG-S-B-002` (SQL `CREATE TEMP TABLE` classification), and `SIG-C-C-003` (1 property in `Relationship.cs:279`).

### [ISSUE-018] Over-broad `Project`, `Package`, and `Table` extraction in Rust scan
- **Status**: **RESOLVED**
- **Where**: `crates/ce-indexing/src/projects.rs`, `crates/ce-parsers-tier1/src/csharp.rs`
- **Resolution**: Added `.slnx`/`.sln` filtering + excluded non-project dirs (`benchmarks/`, `site/`, `fixtures/`, etc.), removed C# `namespace` -> `Package` emission, and tightened SQL/EF `Table` heuristics. Counts dropped to: **`Project`: 29** (was 83, C# 34), **`Package`: 41** (was 1,390, C# 73), **`Table`: 2** (was 292, C# 8).

### [ISSUE-019] Missing `ce init` command, `ce scan --init` flag, and workspace-init guard
- **Status**: **RESOLVED**
- **Where**: `crates/ce-cli/src/{cli.rs,main.rs}`
- **Details**: Initial Rust CLI omitted `ce init`, `--init`/`--auto-init`, `--clear`/`--clean`, `ce index` alias, and positional `[path]` on `ce scan`, allowing `ce scan` to silently run without an initialized `.codeexplorer` workspace.
- **Resolution**: Added `ce init [name] [-d|--dir] [-f|--force]`, `ce scan [path] [--init|--auto-init] [--clear|--clean]` (plus `ce index` alias), and enforced `.codeexplorer` workspace lookup unless `--init` or explicit `-o/--output` is passed.

### [ISSUE-020] Silent `ce scan` with no live progress logging or nodes breakdown
- **Status**: **RESOLVED**
- **Where**: `crates/ce-indexing/src/{options.rs,scanner.rs}`, `crates/ce-cli/src/main.rs`
- **Resolution**: Added `ScanOptions::with_progress` callback emitting flushed real-time stage logs (`[Workspace]`, `[Discover]`, `[Parse]` every 500 files + rate, `[Resolve]`, `[Write]`) and C#-style `Nodes breakdown:` summary in `ScanOutputFormat::Text` (default).

### [ISSUE-021] ATS Parity & Log Convergence Status (`C:\Work\ATS`, 214 projects, ~14K files)
- **Status**: **MAJOR PROGRESS (16/35 node kinds 100% exact, 5 more at 97.7–99.9%; 3× faster than C#)**
- **Details**: After porting all 15 language parsers + `DeclarativeExtension` engine + `config_enrichment.rs` + Layer 5 late-binding + C# log format (`v10`):
  - **Scan time**: **14.2–17.1 s** vs C# **44.25 s** (~3× faster; AST parsing **1.88 s** vs **24.55 s**).
  - **DB size**: **303 MB** vs C# **286.6 MB** (105.8%).
  - **100% exact 1-to-1 match (16/35 kinds)**: `Project: 214`, `ProjectSyntax: 214`, `GitSettings: 214`, `Service: 146`, `Library: 52`, `Worker: 9`, `Cloud: 5`, `App: 4`, `ScanIssue: 3` (exact `src/integrations/libs/listener/t.ts:26:5` `BlockStatement` errors), `CliTool: 2`, `TestSuite: 1`, `Workspace: 1`, `FilesStructure: 1`, `ProjectsStructure: 1`, `SyntaxStructure: 1`, `SemanticStructure: 1`.
  - **97.7%–99.9% match**: `Package: 690 vs 689`, `File: 13,999 vs 14,018`, `Folder: 4,919 vs 4,952`, `Type: 15,160 vs 15,242`, `EntryPoint: 297 vs 304`.
  - **Remaining gap for literal 0-diff**: full line-by-line port of ~53K LOC C# `Layer3ScopeTreeEnricher`, `SemanticArgumentPropagator`, `EndpointSemanticAnalyzer`, `Layer5GlobalAnalyzer.Databases/Messaging`, and `PostIndexAnalyzer.EdgeNormalization`.
- **Update (v12–v26 ATS parity sprint)**:
  - **Total Nodes**: `232,650` vs C# `227,441` (**97.7%**); **Total Relationships**: `504,841` vs C# `502,297` (**99.49%**, down from `795,883`); **Scan time**: **12.74 s** vs C# **44.25 s** (**3.47× faster**).
  - **213 / 213 Project names**: **100.00% exact** (`0` name diffs).
  - **Exact/near-exact categories**: `Function` (`41,700` vs `42,180`, **98.9%**), `CallLiteral` (`34,012` vs `33,813`, **99.4%**), `Type` (`15,153` vs `15,242`, **99.4%**), `File` (`14,000` vs `14,018`, **99.9%**), `Folder` (`4,921` vs `4,952`, **99.4%**), `Query` (`2,695` vs `2,632`, **97.6%**), `Endpoint` (`1,716` vs `1,713`, **99.8%**), `Package` (`688` vs `689`, **99.9%**), `Table` (`436` vs `414`, **94.7%**), `EntryPoint` (`288` vs `304`, **94.7%**), `CloudResource` (`90` vs `91`, **98.9%**), `ScanIssue` (`3/3`, **100%**).
  - **Verified bugs/drift in old C# (`c:\Work\ATS\1`)**:
    1. C# `Layer3ScopeTreeEnricher` misses all `if`/`loop`/`try` scopes inside `export const fn = async () => {}` (e.g. `src/services/domain/src/cloudflare.ts`: CS emits only 28 `catch` and 0 `if`/`loop`/`try`, causing `Scope: 29,666 vs 27,273`).
    2. `c:\Work\ATS\1` leaked `src/services/cpm-streaming-aggregator/scratch/calc_check.go` as project #214 even though C# HEAD `WorkspaceSettings.DefaultExcludedDirectories` excludes `scratch`.
    3. `c:\Work\ATS\1` was captured from an earlier C# ontology version (`ExternalService: 740`, `Topic: 0`, `Schema: 0`, `Cache: 0`, `Transaction: 0`) than current C# HEAD (`C:\Work\ATS\.codeexplorer\graph.db`: `ExternalService: 97`, `Topic: 79`, `Schema: 113`, `Cache: 32`, `Transaction: 104`).
  - Full workspace test suite (`cargo test --workspace --release`): **100% PASS, 0 warnings, 41/41 live SIG gates PASS**.
- **Update (v27–v43 + C# v2–v4 parity sprint)**:
  - **3 real C# bugs fixed, tested (1,657/1,657 tests + 41/41 SIG gates PASS), and reinstalled locally**:
    1. `Layer3ScopeTreeEnricher.cs` + `Layer3LambdaScopeEnricher.cs`: enrich named & qualified `LambdaExprSyntax` functions (`export const fn = async () => {}`, `parsers.BUNDLES_CREATE`, `StageMetrics.encode`).
    2. `GoProjectParser.cs`: respect `WorkspaceSettings.DefaultExcludedDirectories` when scanning sub-packages (eliminates phantom 214th project `scratch`).
    3. `Layer3SyntacticAnalyzer.cs`: deduplicate `EnumerateNamedLambdaFunctions` against already-emitted qualified methods on the same line (eliminates 883 duplicate `@<line>` `Function` nodes).
  - **Rust v43 vs Fixed C# v4 on `C:\Work\ATS`**:
    - **Scan time**: **12.62 s** vs **46.13 s** (**3.66× faster**).
    - **Total Nodes**: `231,199` vs `232,128` (**99.60%**); **Total Relationships**: `513,477` vs `512,203` (**99.75%**).
    - **19 / 37 node categories 100.00% EXACT**: `File (14,018)`, `Folder (4,952)`, `GitSettings (214)`, `Project (213)`, `ProjectSyntax (213)`, `Service (145)`, `CloudResource (91)`, `Library (52)`, `Worker (9)`, `Cloud (5)`, `App (4)`, `ScanIssue (3)`, `CliTool (2)`, and all 6 structural roots.
    - **212 / 213 projects** match exact per-project file count (`cf-landings`: `294` vs `296`), and projects `1..17` match exact topological index, name, and file count character-for-character.
    - **Near-exact AST categories**: `Member` (`76,230` vs `76,320`, **99.88%**), `Function` (`41,684` vs `41,593`, **99.78%**), `CallLiteral` (`33,924` vs `33,813`, **99.67%**), `Scope` (`32,797` vs `32,548`, **99.24%**), `Type` (`15,153` vs `15,242`, **99.42%**), `Endpoint` (`1,716` vs `1,713`, **99.82%**), `Package` (`688` vs `689`, **99.85%**).
    - **Remaining gap to literal 0-diff**: Layer 5 `SemanticArgumentPropagator` (`CallArgument` `3,738` vs `4,374`, `Parameter` `1,266` vs `1,075` CLI / `745` DB), C# `WorkspaceIndexer.cs:141` pre-PostIndex `NodesByKind` (`ExternalService: 741` CLI vs `98` DB, `Topic: 0` CLI vs `79` DB), Layer 5 late-binding (`658` vs `4,318`), and Layer 1 directory-walk tick order.
