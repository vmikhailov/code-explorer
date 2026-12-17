# Case Study 03: Comparative Evaluation of `CodeExplorer` (`ce`) vs `codebase-memory-mcp` (`CBM`)

> **Scope & Impartiality Disclosure**: This benchmark evaluates two open-source Model Context Protocol (MCP) codebase graph engines—**`CodeExplorer` (`ce` `v2.3.0`, Native Rust)** and **`codebase-memory-mcp` (`CBM` `v0.12.1`)**—across two open-source TypeScript/polyglot monorepos (`twentyhq/twenty` at `24,527` tracked files / `~2.49M` LOC and `immich-app/immich` at `3,205` tracked files / `~461k` LOC).
>
> Because the two tools target different abstraction depths—**`CBM`** is a fast, lightweight **Layer 1–3 structural AST & call-graph indexer**, whereas **`ce`** runs a **Layer 1–5 semantic and global architectural ontology pipeline** (including ORM tables, SQL/repository read/write lineage, message queue topology, and monorepo sub-project boundaries)—a single flat score across all categories would be methodologically unfair to `CBM`. We therefore separate the evaluation into three distinct parts:
> 1. **Part 1 — Head-to-Head on Common Ground (`C1`, `C2`, `C6`, `C7` + Cold Indexing Speed & Footprint):** Direct competition strictly on capabilities supported by both tools (`130` deterministically sampled ground-truth items).
> 2. **Part 2 — Extended L4/L5 Architectural Capabilities (`C3`, `C4`, `C5`, `C8`, `C9`, `C10`, `C11`):** Standalone evaluation of `ce` on architectural and data-lineage categories (`241` ground-truth items) that `CBM` does not model by design.
> 3. **Part 3 — MCP Server Tool Surface, Warm Stdio Latency & Agent Ergonomics:** Comparison of the MCP tools exposed to AI agents (`19` consolidated tools in `ce v2` vs `17` in `CBM`), cold startup, single-shot warm JSON-RPC round-trip latency, and response payload ergonomics.
>
> **Transparency Note on v2 Architecture & Re-Run:** `ce` was re-evaluated on the native Rust v2 engine (`v2.3.0`, `graph.db` v8) against the exact same frozen commits (`12e8fae4`, `2153d22f`) and frozen `seed=42` ground truth (`FREEZE.txt`). Historical `.NET v1.75.0` indexing rows are retained in `results/indexing-telemetry.txt` for comparison. All `ce v2.3.0` results use strictly generic, zero-hack static analysis (inherited-field receiver resolution, ECMAScript `<Type>.name` reflection, interprocedural broker-wrapper propagation, `SetMetadata`/`Reflector` metadata-flow consumer discovery, DI token-factory resolution, WHATWG `new URL` + `RequestInit`, and typed config-class defaults), while intentionally pruning unresolved variable-only `fetch(url)` calls instead of emitting synthetic `unknown-service` placeholders. `CBM` `v0.12.1` results remain unchanged from its official `win32-x64` release binary.

---

## 1. Experimental Setup & Methodology

### 1.1 Tools Under Test
- **`ce` (`code-explorer` native binary)**: `v2.3.0` (Native Rust, 5-layer AST & architectural ontology pipeline, SQLite `graph.db` v8 backend, `19` consolidated MCP tools).
- **`CBM` (`codebase-memory-mcp`)**: `v0.12.1` (`win32-x64` native Go/CGo binary, Tree-sitter + SQLite graph backend, `17` MCP tools).

### 1.2 Target Repositories (Pinned Commits)
| Repository | Pinned Commit SHA | Scale | Primary Stack & Architecture |
| :--- | :--- | :--- | :--- |
| **`twenty`** (`twentyhq/twenty`) | `12e8fae471865e9dab60c0b0fd59f318505c804e` | `24,527` files (`~2.49M` LOC) | Enterprise TypeScript monorepo (`46` packages): NestJS, GraphQL (`@Resolver`), REST (`@Controller`), TypeORM (`WorkspaceScopedRepository`), BullMQ, React |
| **`immich`** (`immich-app/immich`) | `2153d22f34349de690cd98890ee4c635808da638` | `3,205` files (`~461k` LOC) | Polyglot monorepo (`21` sub-projects): TypeScript/NestJS, Kysely ORM, BullMQ (`JobOf<QueueName>`), Python/FastAPI ML service, Dart/Flutter mobile app, Svelte web UI, Rust |

### 1.3 Ground Truth & Scoring Rules
- **100% Automated Ground Truth:** All ground-truth files ([`groundtruth/*.csv`](./groundtruth/)) are generated deterministically from repository source files by `build_groundtruth.py` using fixed random seed `42` (`random.Random(42)`) and zero manual CSV curation.
- **Integer `0–100` Recall Scale:** All Recall scores in [`results/scores.csv`](./results/scores.csv) and this report are integers on a `0–100` scale (`round(100 * Matched / GT)`), reported alongside exact `Matched / GT` ratios and `Total Extracted` counts.
- **Why Precision Is Not Reported as a Percentage:** Ground-truth files (`12–20` items per category) are **stratified random samples** of the codebase, whereas both tools extract the **entire population** of endpoints, calls, and inheritance edges across the repository (often hundreds or thousands of rows). Dividing sample matches by full-repo extraction count is mathematically invalid; instead, we report `Total Extracted` alongside sample `Recall (0–100)`.

---

## 2. Executive Summary

| Benchmark Dimension | **`ce` (`v2.3.0`, Rust)** | **`CBM` (`v0.12.1`)** | Objective Assessment |
| :--- | :---: | :---: | :--- |
| **Cold Indexing Speed (`twenty` + `immich`)** | **`39.9 s`** (`0.67 min`) | `117.5 s` (`1.96 min`) | **`ce` is faster on BOTH repos**: **`4.52×` faster on `immich`** (`4.56 s` vs `20.60 s`) and **`2.74×` faster on `twenty`** (`35.37 s` vs `96.90 s`) |
| **Peak RAM / DB Size (`twenty`)** | **`1,893 MB` / `449 MB`** | `2,076 MB` / `843 MB` | **`ce` uses less RAM and produces a smaller SQLite DB on both repos** (**`449.5 MB` vs `842.5 MB` on `twenty`**, **`67.2 MB` vs `282.0 MB` on `immich` — 4.2× smaller**) |
| **Part 1: Head-to-Head Matched (`C1, C2, C6, C7`)** | **99 / 130** | 49 / 130 | Direct competition on Endpoints, Outbound HTTP, Call Graph, and Inheritance |
| **Part 1: Head-to-Head Micro-Recall (`0–100`)** | **76** | 38 | **`immich`: `68` vs `50`** (`45/66` vs `33/66`); **`twenty`: `84` vs `25`** (`54/64` vs `16/64`) |
| **Part 1: Head-to-Head Macro-Recall (`0–100`)** | **72** | 36 | Unweighted average across the 8 head-to-head evaluations |
| **Part 1: Category Wins / Ties / Losses (of 8)** | **7 W / 1 T / 0 L** | 0 W / 1 T / 7 L | Ties on `immich C7` (`15` vs `15`); `ce` wins all 7 remaining categories (`0` losses) |
| **Part 2: `ce` L4/L5 Ontology Recall (`C3–C5, C8–C11`)** | **97.5** (`235 / 241`) | *Not modeled (L1–L3 only)* | **`96.8%` on `twenty` (`120/124`)** and **`98.3%` on `immich` (`115/117`)** via generic zero-hack static analysis (metadata-reflection discovery, broker-wrapper & DI-token propagation) |
| **Part 3: MCP Tool Surface & Warm Query Latency** | **19 tools** (`1.5–264 ms`, `7.6–7.9 ms` cold init) | **17 tools** (`6.5–287 ms`) | `ce` beats `CBM` on `get_architecture_map`, `get_taxonomy` (`18–42×`), `find_symbol` (`18–22×`), `get_callers` (`2.7–3.6×`, 1 turn), Cypher (`24–45×`), and `immich` outline; `CBM` is `1.8×` faster on `twenty` outline (`40.5 ms` vs `71.0 ms`) |

---

## 3. Part 1: Head-to-Head Comparison on Common Ground (`L1–L3`)

### 3.1 Cold Indexing Speed, Resource Footprint & Parse Health

Both tools were executed from a cold state (`Remove-Item .ce/graph.db*` and a fresh `CBM_CACHE_DIR`) on the same Windows SSD workstation:

| Metric | `twenty` — **`ce` (`v2.3.0`)** | `twenty` — **`CBM`** | `immich` — **`ce` (`v2.3.0`)** | `immich` — **`CBM`** |
| :--- | :---: | :---: | :---: | :---: |
| **Repository Scale** | 24,527 tracked (`36,569` parsed files) | 24,527 files (~2.49M LOC) | 3,205 tracked (`2,669` parsed files) | 3,205 files (~461k LOC) |
| **Cold Index Wall Time** | **`35.37 s`** (`engine 34.88 s`) | `96.90 s` (`1.6 min`) | **`4.56 s`** (`engine 4.42 s`) | `20.60 s` |
| **Peak Working Set (RAM)** | **`1,893 MB`** | `2,076 MB` | **`402 MB`** | `595 MB` |
| **SQLite DB Size on Disk** | **`449.5 MB`** | `842.5 MB` | **`67.2 MB`** | `282.0 MB` |
| **Graph Nodes Extracted** | `586,260` | `251,750` | `100,209` | `164,125` (incl. 141k `Variable` nodes) |
| **Graph Edges Extracted** | `1,686,488` | `914,479` | `295,838` | `246,561` |
| **Parse / Analysis Warnings** | **0** | 209 `parse_partial`, 1 `unusable` | **0** | 4 `parse_partial` |

**Analysis of Indexing Performance (`ce v2.3.0` Native Rust Phase Breakdown):**
- On medium-sized repositories (`immich`), **`ce` indexes `4.52×` faster than `CBM` (`4.56 s` vs `20.60 s`)**, uses **`1.48×` less RAM (`402 MB` vs `595 MB`)**, and produces a **`4.2×` smaller SQLite database** (`67.2 MB` vs `282.0 MB`, partly because `CBM` indexes 141,286 local `Variable` nodes).
- On large monorepos (`twenty`), **`ce` indexes `2.74×` faster than `CBM` (`35.37 s` vs `96.90 s`)**, uses less peak RAM (`1,893 MB` vs `2,076 MB`), and produces a **`1.87×` smaller SQLite database (`449.5 MB` vs `842.5 MB`) despite storing `2.33×` more nodes (`586,260` vs `251,750`) and `1.84×` more edges (`1,686,488` vs `914,479`)**. Breaking down `ce`'s `34.88 s` engine time on `twenty`:
  - **Discovery + Layer 1 & 2 (File tree & project boundaries across 36,569 files):** `0.70 s` (`699 ms`)
  - **Layer 3 & 4 (Parallel Rust Tree-sitter AST, UAST & framework semantics):** `13.52 s`
  - **Layer 5 (Global symbol resolution, constant folding, arg propagation & late binding):** `9.92 s`
  - **SQLite `graph.db` v8 persistence, 17 indices & FTS5 identifier index:** `10.72 s`

---

### 3.2 Semantic Recall on Common Ground (`C1`, `C2`, `C6`, `C7`)

These four categories test core code-graph capabilities supported by both tools:
- **`C1` (Incoming HTTP / GraphQL Endpoints):** `(:Endpoint)-[:EXPOSED_BY]->(:Function)` in `ce` vs. `(:Method)-[:HANDLES]->(:Route)` in `CBM`.
- **`C2` (Outbound HTTP Calls):** `(:ExternalService)` and `:CALLS_ENDPOINT` in `ce` vs. `(:Function)-[:HTTP_CALLS]->(:Route)` in `CBM`.
- **`C6` (Call Graph — Intra-Class + Cross-Class DI Service Calls):** Automatically sampled by [`scripts/build_groundtruth.py`](./scripts/build_groundtruth.py) from both `public` service methods (called across files via NestJS constructor DI `this.<service>.<method>()`) and `private` helper methods (called intra-class via `this.<method>()`).
- **`C7` (Class Inheritance & Interface Implementation):** `(:Type)-[:INHERITS_FROM|IMPLEMENTS]->(:Type)` in `ce` vs. `(:Class)-[:INHERITS|IMPLEMENTS]->(:Class|Interface)` in `CBM`.

| Category | Description | Repo | GT | **`ce` Matched** | **`ce` Recall (`0–100`)** | **`ce` Total Extracted** | **`CBM` Matched** | **`CBM` Recall (`0–100`)** | **`CBM` Total Extracted** | Winner |
| :--- | :--- | :--- | :-: | :---: | :---: | :---: | :---: | :---: | :---: | :---: |
| **C1** | Incoming HTTP / GraphQL Endpoints | `twenty` | 20 | **20 / 20** | **100** | 1,474 | 0 / 20 | 0 | 4 | **`ce`** |
| **C1** | Incoming HTTP / FastAPI Endpoints | `immich` | 20 | **20 / 20** | **100** | 663 | 18 / 20 | 90 | 271 | **`ce`** (close) |
| **C2** | Outbound HTTP Calls (`fetch` / clients) | `twenty` | 12 | **6 / 12** | **50** | 157 | 3 / 12 | 25 | 196 | **`ce`** |
| **C2** | Outbound HTTP Calls (`fetch` / clients) | `immich` | 6 | **2 / 6** | **33** | 63 | 0 / 6 | 0 | 48 | **`ce`** |
| **C6** | Call Graph (Intra-Class + DI Service Calls) | `twenty` | 12 | **12 / 12** | **100** | 19 | 9 / 12 | 75 | 10 | **`ce`** |
| **C6** | Call Graph (Intra-Class + DI Service Calls) | `immich` | 20 | **20 / 20** | **100** | 121 | 12 / 20 | 60 | 97 | **`ce`** |
| **C7** | Class Inheritance & `implements` | `twenty` | 20 | **16 / 20** | **80** | 1,571 | 4 / 20 | 20 | 250 | **`ce`** |
| **C7** | Class Inheritance & `implements` | `immich` | 20 | **3 / 20** | **15** | 612 | **3 / 20** | **15** | 564 | **Tie** |

#### Part 1 Aggregate Score Summary (`0–100` Scale)

| Subset | **`ce` Matched / GT** | **`ce` Micro-Recall** | **`ce` Macro-Recall** | **`CBM` Matched / GT** | **`CBM` Micro-Recall** | **`CBM` Macro-Recall** |
| :--- | :---: | :---: | :---: | :---: | :---: | :---: |
| **`twenty` (Common Ground)** | **54 / 64** | **84** | **83** | 16 / 64 | 25 | 30 |
| **`immich` (Common Ground)** | **45 / 66** | **68** | **62** | 33 / 66 | 50 | 41 |
| **Part 1 Combined Total** | **99 / 130** | **76** | **72** | **49 / 130** | **38** | **36** |

#### Detailed Analysis of Part 1 Differences
1. **Call Graph (`C6` — `100` vs `75` on `twenty`, `100` vs `60` on `immich`):**
   - Both tools accurately resolve **intra-class helper calls** (`this.helperMethod()`), where `CBM` matches **9/9** intra-class items on `twenty` (Recall `75` overall) and **12/12** intra-class items on `immich` (Recall `60` overall). Note that `ce` models nested object-literal arrow functions (`hooks.configureImmichDatabaseDump`, `handlers.[SyncRequestType.AssetsV1]`, `started.startStream`) as distinct child `:Function` nodes linked to their enclosing method via `[:DECLARES]`, matching **100%** (`12/12` on `twenty` and `20/20` on `immich`) when traversing `OPTIONAL MATCH (enclosing:Function)-[:DECLARES]->(caller)`.
   - The gap on the remaining items comes from **NestJS Dependency Injection calls** (`this.publicDomainService.findByDomain()`, `this.service.updateAll()`). In TypeScript, NestJS services declare injected dependencies as constructor parameter properties (`constructor(private readonly service: SomeService)`), including fields inherited from base classes (`extends BaseService`). `ce` resolves constructor parameter properties and inherited base-class fields to their target classes across files, whereas `CBM` does not resolve method calls on constructor-injected fields.
2. **Incoming Endpoints (`C1` — `100` vs `90` on `immich`, `100` vs `0` on `twenty`):**
   - On `immich` (standard `@Controller('albums')` + Python FastAPI `@app.get('/ping')`), `CBM` achieves **90** (`18/20`), missing only 2 controllers whose route prefixes use TypeScript enum constants (`@Controller(RouteKey.Asset)`).
   - On `twenty`, REST controllers use template-literal route prefixes (`` @Controller(`${ApiPath.Rest}/metadata/fields`) ``) and the primary API surface uses NestJS GraphQL (`@Resolver`, `@Query`, `@Mutation`). `CBM` misclassifies template-literal `@Controller` decorators as outbound `HTTP_CALLS` rather than `HANDLES -> Route` and does not index GraphQL `@Resolver` operations (`0/20`).
3. **Outbound HTTP (`C2` — `50` vs `25` on `twenty`, `33` vs `0` on `immich`):**
   - `ce v2.3.0` folds typed config-class defaults (`ConfigVariables.ENTERPRISE_API_URL`, `registry.npmjs.org`) through `config.get(...)` and template literals (`twenty`: `6/12` concrete external hosts `twenty.com`, `registry.npmjs.org`, `api.github.com`), and parses standard WHATWG `new URL('predict', url)` + `{ method: 'POST' }` calls (`immich`: `2/6`, including the real polyglot TypeScript → Python FastAPI `POST:/predict` call), while intentionally pruning opaque runtime-only `fetch(url)` / `fetch(...args)` calls instead of emitting synthetic `unknown-service` placeholders. `CBM` matches **25** (`3/12`) on `twenty` and `0/6` on `immich`.
4. **Class Inheritance & Interfaces (`C7` — Tie `15` vs `15` on `immich`, `ce` leads `80` vs `20` on `twenty`):**
   - On `immich`, **both tools tie at `15` (`3/20`)** because 17 of the 20 sampled classes use functional mixin base classes (`export class AlbumResponseDto extends createZodDto(AlbumResponseSchema) {}`) imported from external npm packages.
   - On `twenty`, `ce` scores **80** (`16/20`) vs `CBM`'s **20** (`4/20`) because `ce` extracts TypeScript `implements` relationships, resolves cross-package base classes (`twenty-shared` $\to$ `twenty-server`), and resolves workspace mixin factory bases (`extends WorkspaceMigrationRunnerActionHandler(...)`).

---

## 4. Part 2: Extended L4/L5 Architectural Capabilities (`ce` Standalone)

In addition to Layer 1–3 AST and call graphs, `ce` executes Layer 4 (Semantic) and Layer 5 (Global) passes to construct an architectural ontology covering asynchronous queues, ORM database tables, code-to-table read/write lineage, and monorepo sub-project boundaries. Because `CBM` does not model these entities, Part 2 evaluates `ce` standalone against the `241` ground-truth items across `twenty` and `immich`:

| Category | Capability Tested | Repo | GT | **`ce` Matched / GT** | **`ce` Recall (`0–100`)** | **`ce` Total Extracted** |
| :--- | :--- | :--- | :-: | :---: | :---: | :--- |
| **C3-producers** | Queue / Job Producers (`PUBLISHED_BY` / `PUBLISHES_TO`) | `twenty` | 19 | **19 / 19** | **100** | 356 producer links |
| **C3-producers** | Queue / Job Producers (`PUBLISHED_BY` / `PUBLISHES_TO`) | `immich` | 20 | **19 / 20** | **95** | 95 producer links |
| **C3-consumers** | Queue / Job Consumers (`SUBSCRIBED_BY` / `SUBSCRIBES_TO`) | `twenty` | 19 | **19 / 19** | **100** | 331 consumer links |
| **C3-consumers** | Queue / Job Consumers (`SUBSCRIBED_BY` / `SUBSCRIBES_TO`) | `immich` | 17 | **17 / 17** | **100** | 68 consumer links |
| **C8-topics** | Symbolic / Enum Queue Topic Resolution | `twenty` | 20 | **20 / 20** | **100** | 687 producer + consumer links |
| **C8-topics** | Symbolic / Enum Queue Topic Resolution | `immich` | 19 | **19 / 19** | **100** | 163 producer + consumer links |
| **C4** | Database Tables (`TypeORM` / `Kysely`) | `twenty` | 17 | **17 / 17** | **100** | 234 `:Table` nodes |
| **C4** | Database Tables (`TypeORM` / `Kysely`) | `immich` | 18 | **18 / 18** | **100** | 151 `:Table` nodes |
| **C5** | Code-to-Table Read/Write Lineage | `twenty` | 18 | **18 / 18** | **100** | 11,645 `READS_FROM` / `WRITES_TO` edges |
| **C5** | Code-to-Table Read/Write Lineage | `immich` | 10 | **10 / 10** | **100** | 3,487 `READS_FROM` / `WRITES_TO` edges |
| **C10-schema** | Table Columns & Entity Members (`:Member`) | `twenty` | 17 | **13 / 17** | **76** | 1,694 `Table -> Entity -> Member` links |
| **C10-schema** | Table Columns & Entity Members (`:Member`) | `immich` | 20 | **19 / 20** | **95** | 777 `Table -> Entity -> Member` links |
| **C9-services** | Monorepo Sub-Projects (`:Project`) | `twenty` | 8 | **8 / 8** | **100** | 24 `:Project` nodes |
| **C9-services** | Monorepo Sub-Projects (`:Project`) | `immich` | 7 | **7 / 7** | **100** | 29 `:Project` nodes |
| **C11-queries** | 6 End-to-End Architectural Cypher Queries | `twenty` | 6 | **6 / 6** | **100** | 82 rows across 6 queries |
| **C11-queries** | 6 End-to-End Architectural Cypher Queries | `immich` | 6 | **6 / 6** | **100** | 88 rows across 6 queries |
| **Part 2 Total** | **All L4/L5 Architectural Categories** | **Both** | **241** | **235 / 241** | **97.5** (Micro) / **98** (Macro) | **96.8% on `twenty` (`120/124`); 98.3% on `immich` (`115/117`)** |

**Notes on Part 2 Extraction & Remaining Edge Cases:**
- **Zero-Hack Queue Wrapper & Metadata Reflection Resolution (`C3`/`C8`: `100%` on `twenty`, `95–100%` on `immich`):** Rather than hardcoding repository-specific decorators or queue classes, `ce v2.3.0` resolves both architectures through generic compiler-level passes: (1) interprocedural propagation from broker SDK calls (`Queue.add`, `Queue.addBulk`, `upsertJobScheduler`, `new Worker`) across inherited fields, interface boundaries, and array/object wrappers; (2) `SetMetadata`/`Reflector` metadata-key proof connecting custom consumer decorators to real broker worker sinks; and (3) DI parameter-decorator token resolution (`Inject(...)`). The single missed `immich C3-producers` row (`LibraryService.onConfigInit`) invokes `queue()` inside a nested cron callback (`onTick: () => ...`), where `ce` accurately attributes `PUBLISHES_TO -> LibraryScanQueueAll` to the `onTick` function node itself.
- **Composite Relation Columns (`C10-schema` on `twenty`, Recall `76`):** `ce` matched `13/17` sampled table columns because several TypeORM entities define composite relation columns without explicit `@Column` decorators on the child class.

---

## 5. Part 3: MCP Server Tool Surface, Latency & Agent Ergonomics

To evaluate how AI coding agents interact with both tools over the Model Context Protocol, `bench_mcp.py` spawned both MCP servers over persistent JSON-RPC stdio sessions (`ce mcp` vs `codebase-memory-mcp.exe`), inspected their `tools/list` schemas, and measured warm round-trip latency and response payload sizes on both repositories (raw telemetry saved in [`results/mcp-benchmark.json`](./results/mcp-benchmark.json)).

### 5.1 Functional Comparison of MCP Tool Surfaces (`19` Consolidated Tools in `ce v2` vs `17` Tools in `CBM`)

In `v2.3.0`, `ce` exposes **`19` cohesive, low-schema-overhead tools** (consolidated from 36 granular v1 tools, saving agent prompt tokens while adding one-shot task context packs `get_task_context`, Leiden domain clustering `get_workspace_clusters`, service blueprints `manage_service_blueprint`, and evidence drill-down `get_evidence`).

### 5.2 Warm MCP Stdio Latency & Payload Comparison

| MCP Operation | Repo | **`ce` Tool (`v2.3.0`)** | **`ce` Latency** | **`ce` Payload** | **`CBM` Tool** | **`CBM` Latency** | **`CBM` Payload** | Ergonomics & Output Notes |
| :--- | :--- | :--- | :---: | :---: | :--- | :---: | :---: | :--- |
| **Cold MCP Startup (`initialize`)** | `immich` / `twenty` | `ce mcp` | **`7.6 ms` / `7.9 ms`** | `7.0 MB` RSS | `codebase-memory-mcp` | — | — | Native Rust binary initializes in `<8 ms` with `~7–12 MB` RSS |
| **Architecture Overview** | `immich` | `get_architecture_map` | **`38.1 ms`** | `13.4 KB` | `get_architecture` | `117.5 ms` | `3.4 KB` | **`ce` is 3.1× faster** and maps sub-projects, DBs, ingress & egress |
| **Architecture Overview** | `twenty` | `get_architecture_map` | **`264.1 ms`** | `29.1 KB` | `get_architecture` | `286.9 ms` | `6.1 KB` | **`ce` is faster (`264 ms` vs `287 ms`)** across the 24.5k-file monorepo |
| **Graph Schema (1st call)** | `immich` | `get_taxonomy` | **`2.0 ms`** | `8.3 KB` | `get_graph_schema` | `35.6 ms` | `1.0 KB` | **`ce` is 18× faster (`2.0 ms` vs `35.6 ms`)** with compact ontology summary |
| **Graph Schema (1st call)** | `twenty` | `get_taxonomy` | **`2.1 ms`** | `8.8 KB` | `get_graph_schema` | `72.0 ms` | `1.0 KB` | **`ce` is 34× faster (`2.1 ms` vs `72.0 ms`)** |
| **Graph Schema (Cached)** | `immich` | `get_taxonomy` | **`1.7 ms`** | `8.3 KB` | `get_graph_schema` | `40.9 ms` | `1.0 KB` | **`ce` is 24× faster (`1.7 ms`)** |
| **Graph Schema (Cached)** | `twenty` | `get_taxonomy` | **`1.8 ms`** | `8.8 KB` | `get_graph_schema` | `75.3 ms` | `1.0 KB` | **`ce` is 42× faster (`1.8 ms`)** |
| **Symbol Search (`AuthService`)** | `immich` | `find_symbol` | **`3.1 ms`** | `2.3 KB` | `search_graph` | `55.6 ms` | `1.1 KB` | **`ce` is 18× faster (`3.1 ms` vs `55.6 ms`)** |
| **Symbol Search (`AuthService`)** | `twenty` | `find_symbol` | **`4.5 ms`** | `1.1 KB` | `search_graph` | `97.5 ms` | `0.8 KB` | **`ce` is 22× faster (`4.5 ms` vs `97.5 ms`)** |
| **Inbound Callers (`validate`)** | `immich` | `get_callers` | **`2.1 ms`** | **`0.9 KB`** | `trace_path` | `7.5 ms` | `18.6 KB` (`ambiguous`) | **`ce` is 3.6× faster and resolves callers in 1 call**; `CBM` returns `ambiguous` (62 candidates) |
| **Inbound Callers (`validate`)** | `twenty` | `get_callers` | **`2.4 ms`** | **`4.7 KB`** | `trace_path` | `6.5 ms` | `45.6 KB` (`ambiguous`) | **`ce` is 2.7× faster and resolves callers in 1 call**; `CBM` dumps 45.6 KB of 67 candidates |
| **File Outline (`auth.*`)** | `immich` | `get_file_outline` | **`12.7 ms`** | `10.2 KB` | `get_file_outline` | `17.3 ms` | `4.8 KB` | **`ce` is 1.4× faster (`12.7 ms` vs `17.3 ms`)** |
| **File Outline (`auth.*`)** | `twenty` | `get_file_outline` | `71.0 ms` | `14.1 KB` | `get_file_outline` | **`40.5 ms`** | `7.8 KB` | **`CBM` is 1.8× faster** on 24.5k-file outline lookup |
| **Cypher Query (`LIMIT 10`)** | `immich` | `execute_custom_read_cypher` | **`1.6 ms`** | `0.1 KB` | `query_graph` | `38.1 ms` | `0.3 KB` | **`ce` is 24× faster** (`1.6 ms` vs `38.1 ms`) |
| **Cypher Query (`LIMIT 10`)** | `twenty` | `execute_custom_read_cypher` | **`1.6 ms`** | `0.2 KB` | `query_graph` | `71.2 ms` | `0.3 KB` | **`ce` is 45× faster** (`1.6 ms` vs `71.2 ms`) |
| **Data Lineage (`user` substring)** | `immich` | `inspect_data_lineage` | **`7.4 ms`** | `33.9 KB` | *N/A* | — | — | `ce`-exclusive: traces SQL/ORM table readers & writers across `*user*` tables |
| **Data Lineage (`user` substring)** | `twenty` | `inspect_data_lineage` | **`5.2 ms`** | `16.5 KB` | *N/A* | — | — | `ce`-exclusive: traces SQL/ORM table readers & writers across `*user*` tables |
| **Project Dependencies** | `twenty` | `get_project_dependencies` | **`29.8 ms`** | `5.3 KB` | *N/A* | — | — | `ce`-exclusive: inter-package dependency graph (`5.0 ms` on `immich`) |
| **Semantic Invariant Gates** | `twenty` | `check_semantic_gates` | **`1.5 ms`** | `0.2 KB` | *N/A* | — | — | `ce`-exclusive: empty-suite baseline overhead (`0` gates configured on target repo) |

---

## 6. Impartial Summary of Trade-Offs & Engineering Backlog

### 6.1 Where `codebase-memory-mcp` (`CBM`) Excels
1. **Large-Monorepo File Outline Latency:** On `twenty`, `CBM`'s `get_file_outline` (`40.5 ms`) remains `1.8×` faster than `ce` (`71.0 ms`).
2. **Compact Response Payloads on Structural Queries:** `CBM`'s `get_architecture` (`3.4–6.1 KB`) and `get_graph_schema` (`1.0 KB`) return minimal structural summaries when full L4/L5 ontology metadata is not needed.
3. **Unique Workflow Tools (`compare_graphs`, `manage_adr`, `ingest_traces`, `search_code`):** `CBM` provides built-in graph snapshot diffing across git branches, Architecture Decision Record (ADR) management, OpenTelemetry runtime trace ingestion, and regex code search inside the same MCP binary.

### 6.2 Where `CodeExplorer` (`ce v2.3.0`, Native Rust) Excels
1. **2.7–4.5× Faster Cold Indexing, Lower RAM & Up to 4.2× Smaller SQLite DB:** `ce v2` indexes `immich` in **`4.56 s`** (`4.52×` faster than `CBM`'s `20.6 s`, `402 MB` vs `595 MB` RAM, `67.2 MB` vs `282 MB` DB) and `twenty` in **`35.37 s`** (`2.74×` faster than `CBM`'s `96.9 s`, `1,893 MB` vs `2,076 MB` RAM, `449.5 MB` vs `842.5 MB` DB) while extracting `2.33×` more nodes and `1.84×` more edges with `0` parse warnings.
2. **Higher Recall on Framework-Driven TypeScript (`76` vs `38` Micro-Recall, `7W / 1T / 0L` in Part 1):** `ce` resolves cross-file NestJS constructor-injected and inherited-field service calls (`C6`: `100` vs `60–75`), GraphQL `@Resolver` and template-literal REST controllers (`C1`: `100` vs `0–90`), concrete config-folded and WHATWG `new URL` outbound HTTP calls (`C2`: `50` vs `25` on `twenty`, `33` vs `0` on `immich`), and TypeScript `implements` + cross-package + mixin-factory base classes (`C7`: `80` vs `20` on `twenty`).
3. **Layer 4 & Layer 5 Architectural Ontology (`97.5%` Combined Part 2 Recall — `235/241` with Zero Hacks):** `ce` models ORM database tables (`TypeORM`, `Kysely` — `100%` on both repos), SQL/repository read/write lineage (`11,645` edges on `twenty`, `3,487` on `immich` — `100%` on both repos), BullMQ producers, consumers, and symbolic enum/class topics across both direct decorators and custom wrapper/reflection layers (`95–100%` on both repos), and monorepo sub-project boundaries (`100%` on both repos).
4. **1.5–4.5 ms MCP Queries & Single-Round-Trip Caller Resolution:** Over persistent stdio, `ce v2` initializes in **`7.6–7.9 ms`** (`7.0 MB` RSS), runs `get_taxonomy` in **`1.7–2.1 ms`** (`18–42×` faster), `find_symbol` in **`3.1–4.5 ms`** (`18–22×` faster), `get_callers` in **`2.1–2.4 ms`** (resolving callers in 1 call instead of returning an ambiguous candidate dump), and Cypher queries in **`1.6 ms`** (`24–45×` faster).

### 6.3 Actionable Engineering Backlog for `ce` Identified by This Benchmark
1. **Resolve External Package Mixin Base Classes (`C7` on `immich`, Recall `15`):** Extend call-expression base class resolution beyond workspace factories to external npm package helpers (`extends createZodDto(Schema)` from `nestjs-zod`).
2. **Propagate Composite Relation Columns (`C10-schema` on `twenty`, Recall `76`):** Link composite relation columns defined without explicit `@Column` decorators to child `:Table` nodes.
3. **Configurable Variable-URL Outbound HTTP Capture (`C2`):** Optionally surface opaque runtime-only HTTP client calls (`fetch(url)`, `fetch(...args)`) under a dedicated opt-in mode without adding synthetic `unknown-service` nodes to default service maps.

---

## 7. Repository Artifacts in This Folder

- [`results/scores.csv`](./results/scores.csv) — Verified evaluation scorecard across all 32 Part 1 and Part 2 evaluations (`0–100` integer Recall scale).
- [`results/mcp-benchmark.json`](./results/mcp-benchmark.json) — Raw JSON-RPC stdio latency, payload size, and `tools/list` telemetry for `ce v2.3.0` (`19` tools) and `CBM` (`17` tools).
- [`results/indexing-telemetry.txt`](./results/indexing-telemetry.txt) — Cold indexing wall-clock time, peak working set (RAM), and SQLite database size measurements.
- [`results/pinned-shas.txt`](./results/pinned-shas.txt) — Exact commit SHAs tested for `twenty` and `immich`.
- [`groundtruth/`](./groundtruth/) — Deterministically sampled ground-truth CSVs (`twenty-c*.csv`, `immich-c*.csv`), Cypher query specs (`*-c11-queries.md`), and SHA256 freeze manifest (`FREEZE.txt`).
- [`scripts/`](./scripts/) — Reproducible ground-truth generator ([`build_groundtruth.py`](./scripts/build_groundtruth.py)), automated query/recall evaluator ([`evaluate_ce_vs_cbm.py`](./scripts/evaluate_ce_vs_cbm.py)), and MCP stdio latency benchmark ([`bench_mcp.py`](./scripts/bench_mcp.py)).
