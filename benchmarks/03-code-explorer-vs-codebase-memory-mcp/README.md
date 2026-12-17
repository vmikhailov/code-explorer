# Case Study 03: Comparative Evaluation of `CodeExplorer` (`ce`) vs `codebase-memory-mcp` (`CBM`)

> **Scope & Impartiality Disclosure**: This benchmark evaluates two open-source Model Context Protocol (MCP) codebase graph engines—**`CodeExplorer` (`ce` `v2.3.1`, Native Rust)** and **`codebase-memory-mcp` (`CBM` `v0.13.0`)**—across two open-source TypeScript/polyglot monorepos (`twentyhq/twenty` at `24,527` tracked files / `~2.49M` LOC and `immich-app/immich` at `3,205` tracked files / `~461k` LOC).
>
> Because the two tools target different abstraction depths—**`CBM`** is a fast, lightweight **Layer 1–3 structural AST & call-graph indexer**, whereas **`ce`** runs a **Layer 1–5 semantic and global architectural ontology pipeline** (including ORM tables, SQL/repository read/write lineage, message queue topology, and monorepo sub-project boundaries)—a single flat score across all categories would be methodologically unfair to `CBM`. We therefore separate the evaluation into three distinct parts:
> 1. **Part 1 — Head-to-Head on Common Ground (`C1`, `C2`, `C6`, `C7` + Cold Indexing Speed & Footprint):** Direct competition strictly on capabilities supported by both tools (`130` deterministically sampled ground-truth items).
> 2. **Part 2 — Extended L4/L5 Architectural Capabilities (`C3`, `C4`, `C5`, `C8`, `C9`, `C10`, `C11`):** Standalone evaluation of `ce` on architectural and data-lineage categories (`241` ground-truth items) that `CBM` does not model by design.
> 3. **Part 3 — MCP Server Tool Surface, Warm Stdio Latency & Agent Ergonomics:** Comparison of the MCP tools exposed to AI agents (`19` consolidated tools in `ce v2` vs `17` in `CBM`), cold startup, single-shot warm JSON-RPC round-trip latency, and response payload ergonomics.
>
> **Transparency Note on v2 Architecture & Re-Run:** Both engines were re-evaluated sequentially on an idle Windows workstation (`1.7–5.5%` baseline CPU) using their latest native releases—**`ce v2.3.1`** (`graph.db` v9) and **`CBM v0.13.0`** (official `windows-amd64` release binary)—against the exact same frozen commits (`12e8fae4`, `2153d22f`) and frozen `seed=42` ground truth (`FREEZE.txt`). Historical `.NET v1.75.0` and `CBM v0.12.1` runs remain preserved in git history for reference. All `ce v2.3.1` results use strictly generic, zero-hack static analysis (inherited-field receiver resolution, ECMAScript `<Type>.name` reflection, interprocedural broker-wrapper propagation, `SetMetadata`/`Reflector` metadata-flow consumer discovery, DI token-factory resolution, demand-driven backward provenance slicing for URLs & HTTP client `baseURL` factories, server-uniqueness hostless route matching, external `ImportedType` base resolution, and a canonical `ArbitraryInternetResource` node for confirmed runtime-dynamic HTTP calls hidden from default architecture maps).

---

## 1. Experimental Setup & Methodology

### 1.1 Tools Under Test
- **`ce` (`code-explorer` native binary)**: `v2.3.1` (Native Rust, 5-layer AST & architectural ontology pipeline, SQLite `graph.db` v9 backend, `19` consolidated MCP tools).
- **`CBM` (`codebase-memory-mcp`)**: `v0.13.0` (`windows-amd64` native Go/CGo binary, Tree-sitter + SQLite graph backend, `17` MCP tools).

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

| Benchmark Dimension | **`ce` (`v2.3.1`, Rust)** | **`CBM` (`v0.13.0`)** | Objective Assessment |
| :--- | :---: | :---: | :--- |
| **Cold Indexing Speed (`twenty` + `immich`)** | **`41.2 s`** (`0.69 min`) | `108.0 s` (`1.80 min`) | **`ce` is faster on BOTH repos**: **`3.34×` faster on `immich`** (`4.77 s` vs `15.91 s`) and **`2.53×` faster on `twenty`** (`36.38 s` vs `92.11 s`) |
| **Peak RAM / DB Size (`twenty`)** | **`1,994 MB` / `450 MB`** | `2,352 MB` / `739 MB` | **`ce` uses less RAM and produces a smaller SQLite DB on both repos** (**`449.7 MB` vs `738.7 MB` on `twenty`**, **`67.2 MB` vs `225.1 MB` on `immich` — 3.3× smaller**) |
| **Part 1: Head-to-Head Matched (`C1, C2, C6, C7`)** | **130 / 130** | 65 / 130 | Direct competition on Endpoints, Outbound HTTP, Call Graph, and Inheritance (`CBM` rose from `49/130` in `v0.12.1` to `65/130` in `v0.13.0`) |
| **Part 1: Head-to-Head Micro-Recall (`0–100`)** | **100** | 50 | **`immich`: `100` vs `58`** (`66/66` vs `38/66`); **`twenty`: `100` vs `42`** (`64/64` vs `27/64`) |
| **Part 1: Head-to-Head Macro-Recall (`0–100`)** | **100** | 47 | Unweighted average across the 8 head-to-head evaluations |
| **Part 1: Category Wins / Ties / Losses (of 8)** | **8 W / 0 T / 0 L** | 0 W / 0 T / 8 L | `ce` wins all 8 head-to-head categories (`100` recall across every category, `0` losses) |
| **Part 2: `ce` L4/L5 Ontology Recall (`C3–C5, C8–C11`)** | **97.5** (`235 / 241`) | *Not modeled (L1–L3 only)* | **`96.8%` on `twenty` (`120/124`)** and **`98.3%` on `immich` (`115/117`)** via generic zero-hack static analysis (metadata-reflection discovery, broker-wrapper & DI-token propagation) |
| **Part 3: MCP Tool Surface & Warm Query Latency** | **19 tools** (`1.4–12.1 ms`, `10.4–12.9 ms` cold init) | **17 tools** (`25.5–266.2 ms`, `3,411–3,434 ms` cold init) | **`ce` wins every benchmarked MCP operation on both repos**: `get_architecture_map` (`9.4–22×`), `get_taxonomy` (`12–41×`), `find_symbol` (`16–23×`), `get_callers` (`9–11×`, 1 turn), `get_file_outline` (`13–22×`), and Cypher (`22–36×`) |

---

## 3. Part 1: Head-to-Head Comparison on Common Ground (`L1–L3`)

### 3.1 Cold Indexing Speed, Resource Footprint & Parse Health

Both tools were executed sequentially from a cold state (removing `.ce/graph.db*` for `ce` and `<repo>.db*` from `~/.cache/codebase-memory-mcp/` for `CBM v0.13.0`) on the same idle Windows SSD workstation:

| Metric | `twenty` — **`ce` (`v2.3.1`)** | `twenty` — **`CBM` (`v0.13.0`)** | `immich` — **`ce` (`v2.3.1`)** | `immich` — **`CBM` (`v0.13.0`)** |
| :--- | :---: | :---: | :---: | :---: |
| **Repository Scale** | 24,527 tracked (`36,569` parsed files) | 24,527 tracked (`41,258` indexed) | 3,205 tracked (`2,669` parsed files) | 3,205 tracked (`3,072` indexed) |
| **Cold Index Wall Time** | **`36.38 s`** | `92.11 s` (`1.54 min`) | **`4.77 s`** | `15.91 s` |
| **Peak Working Set (RAM)** | **`1,994 MB`** | `2,352 MB` | **`409 MB`** | `657 MB` |
| **SQLite DB Size on Disk** | **`449.7 MB`** | `738.7 MB` | **`67.2 MB`** | `225.1 MB` |
| **Graph Nodes Extracted** | `586,373` | `252,451` | `100,256` | `164,234` (incl. local `Variable` nodes) |
| **Graph Edges Extracted** | `1,688,587` | `941,371` | `296,329` | `246,152` |
| **Parse / Analysis Warnings** | **0** | `0.5%` partial, `1` unusable | **0** | `4.4%` partial, `4` unusable |

**Analysis of Indexing Performance (`ce v2.3.1` Native Rust Phase Breakdown):**
- On medium-sized repositories (`immich`), **`ce` indexes `3.34×` faster than `CBM v0.13.0` (`4.77 s` vs `15.91 s`)**, uses **`1.60×` less RAM (`409 MB` vs `657 MB`)**, and produces a **`3.35×` smaller SQLite database** (`67.2 MB` vs `225.1 MB`, partly because `CBM` indexes local `Variable` nodes).
- On large monorepos (`twenty`), **`ce` indexes `2.53×` faster than `CBM v0.13.0` (`36.38 s` vs `92.11 s`)**, uses **`1.18×` less peak RAM (`1,994 MB` vs `2,352 MB`)**, and produces a **`1.64×` smaller SQLite database (`449.7 MB` vs `738.7 MB`) despite storing `2.32×` more nodes (`586,373` vs `252,451`) and `1.79×` more edges (`1,688,587` vs `941,371`)**. Typical engine phase breakdown for `ce` on `twenty` (`~35–36 s` total wall time):
  - **Discovery + Layer 1 & 2 (File tree & project boundaries across 36,569 files):** `0.73 s` (`732 ms`)
  - **Layer 3 & 4 (Parallel Rust Tree-sitter AST, UAST & framework semantics):** `13.58 s`
  - **Layer 5 (Global symbol resolution, constant folding, arg propagation, backward provenance [`107 ms`] & late binding):** `10.24 s`
  - **SQLite `graph.db` v9 persistence, 17 indices & FTS5 identifier index:** `10.65 s`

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
| **C1** | Incoming HTTP / FastAPI Endpoints | `immich` | 20 | **20 / 20** | **100** | 653 | 18 / 20 | 90 | 271 | **`ce`** (close) |
| **C2** | Outbound HTTP Calls (`fetch` / clients) | `twenty` | 12 | **12 / 12** | **100** | 289 | 3 / 12 | 25 | 186 | **`ce`** |
| **C2** | Outbound HTTP Calls (`fetch` / clients) | `immich` | 6 | **6 / 6** | **100** | 78 | 0 / 6 | 0 | 49 | **`ce`** |
| **C6** | Call Graph (Intra-Class + DI Service Calls) | `twenty` | 12 | **12 / 12** | **100** | 19 | 11 / 12 | 92 | 16 | **`ce`** (close) |
| **C6** | Call Graph (Intra-Class + DI Service Calls) | `immich` | 20 | **20 / 20** | **100** | 121 | 17 / 20 | 85 | 106 | **`ce`** |
| **C7** | Class Inheritance & `implements` | `twenty` | 20 | **20 / 20** | **100** | 2,139 | 13 / 20 | 65 | 1,391 | **`ce`** |
| **C7** | Class Inheritance & `implements` | `immich` | 20 | **20 / 20** | **100** | 1,014 | 3 / 20 | 15 | 564 | **`ce`** |

#### Part 1 Aggregate Score Summary (`0–100` Scale)

| Subset | **`ce` Matched / GT** | **`ce` Micro-Recall** | **`ce` Macro-Recall** | **`CBM` Matched / GT** | **`CBM` Micro-Recall** | **`CBM` Macro-Recall** |
| :--- | :---: | :---: | :---: | :---: | :---: | :---: |
| **`twenty` (Common Ground)** | **64 / 64** | **100** | **100** | 27 / 64 | 42 | 46 |
| **`immich` (Common Ground)** | **66 / 66** | **100** | **100** | 38 / 66 | 58 | 48 |
| **Part 1 Combined Total** | **130 / 130** | **100** | **100** | **65 / 130** | **50** | **47** |

#### Detailed Analysis of Part 1 Differences
1. **Call Graph (`C6` — `100` vs `92` on `twenty`, `100` vs `85` on `immich`):**
   - `CBM v0.13.0` significantly improved TypeScript member-call resolution over `v0.12.1` (`9/12 -> 11/12` on `twenty` and `12/20 -> 17/20` on `immich`). Note that `ce` models nested object-literal arrow functions (`hooks.configureImmichDatabaseDump`, `handlers.[SyncRequestType.AssetsV1]`, `started.startStream`) as distinct child `:Function` nodes linked to their enclosing method via `[:DECLARES]`, matching **100%** (`12/12` on `twenty` and `20/20` on `immich`) when traversing `OPTIONAL MATCH (enclosing:Function)-[:DECLARES]->(caller)`.
   - The remaining `CBM` misses come from cross-file NestJS constructor-injected and base-class-inherited fields (`extends BaseService`), which `ce` resolves generically across files.
2. **Incoming Endpoints (`C1` — `100` vs `90` on `immich`, `100` vs `0` on `twenty`):**
   - On `immich` (standard `@Controller('albums')` + Python FastAPI `@app.get('/ping')`), `CBM` achieves **90** (`18/20`), missing only 2 controllers whose route prefixes use TypeScript enum constants (`@Controller(RouteKey.Asset)`).
   - On `twenty`, REST controllers use template-literal route prefixes (`` @Controller(`${ApiPath.Rest}/metadata/fields`) ``) and the primary API surface uses NestJS GraphQL (`@Resolver`, `@Query`, `@Mutation`). `CBM` still emits only `4` `HANDLES -> Route` edges on `twenty` and does not index GraphQL `@Resolver` operations (`0/20`).
3. **Outbound HTTP (`C2` — `100` vs `25` on `twenty`, `100` vs `0` on `immich`):**
   - `ce v2.3.1` (`graph.db` v9) pairs demand-driven interprocedural backward provenance slicing (`5.4b_backward_provenance`) with server-uniqueness hostless route matching: on `immich` (`6/6`), it resolves cross-language TypeScript $\to$ Python FastAPI `GET:/ping` and `POST:/predict`, slices nested `getEnv()` destructuring + ternary branches + `new URL` into both `version.immich.cloud` and `version.dev.immich.cloud`, and binds opaque runtime-only calls (`fetch(url)`, `fetch(...args)`) to a single canonical `ArbitraryInternetResource` (`target_kind = dynamic`, hidden from `get_architecture_map` by default). On `twenty` (`12/12`), it slices object-parameter URL helpers (`buildRegistryCdnUrl` $\to$ `unpkg.com`), constructor/factory `baseURL` injection (`GoogleRecaptchaDriver` $\to$ `www.google.com`), and typed config defaults (`twenty.com`, `registry.npmjs.org`, `api.github.com`), while binding the 4 truly runtime-dynamic URLs to `ArbitraryInternetResource`. `CBM v0.13.0` matches **25** (`3/12`) on `twenty` and `0/6` on `immich`.
4. **Class Inheritance & Interfaces (`C7` — `100` vs `15` on `immich`, `100` vs `65` on `twenty`):**
   - `ce` materializes deduplicated external `ImportedType` nodes (`Type { kind: 'imported', is_external: true } -[:DECLARED_IN]-> Package`) for unresolved `INHERITS_FROM` / `IMPLEMENTS` bases imported from external packages without polluting `USES_TYPE` or outranking local workspace types in `find_symbol`.
   - On `immich`, `ce` scores **100** (`20/20`) vs `CBM`'s **15** (`3/20`) by resolving external package bases and functional mixin factories (`CommandRunner` from `nest-commander`, `16× createZodDto` from `nestjs-zod`) alongside workspace base classes.
   - On `twenty`, `CBM v0.13.0` jumped from `4/20` (`20`) to **65** (`13/20`) on workspace TypeScript inheritance/implements, while `ce` reaches **100** (`20/20`) by additionally resolving workspace mixin factory bases (`extends WorkspaceMigrationRunnerActionHandler(...)`) and external TypeScript interfaces (`MigrationInterface` from `typeorm`).

---

## 4. Part 2: Extended L4/L5 Architectural Capabilities (`ce` Standalone)

In addition to Layer 1–3 AST and call graphs, `ce` executes Layer 4 (Semantic) and Layer 5 (Global) passes to construct an architectural ontology covering asynchronous queues, ORM database tables, code-to-table read/write lineage, and monorepo sub-project boundaries. Because `CBM` does not model these entities, Part 2 evaluates `ce` standalone against the `241` ground-truth items across `twenty` and `immich`:

| Category | Capability Tested | Repo | GT | **`ce` Matched / GT** | **`ce` Recall (`0–100`)** | **`ce` Total Extracted** |
| :--- | :--- | :--- | :-: | :---: | :---: | :--- |
| **C3-producers** | Queue / Job Producers (`PUBLISHED_BY` / `PUBLISHES_TO`) | `twenty` | 19 | **19 / 19** | **100** | 356 producer links |
| **C3-producers** | Queue / Job Producers (`PUBLISHED_BY` / `PUBLISHES_TO`) | `immich` | 20 | **19 / 20** | **95** | 95 producer links |
| **C3-consumers** | Queue / Job Consumers (`SUBSCRIBED_BY` / `SUBSCRIBES_TO`) | `twenty` | 19 | **19 / 19** | **100** | 436 consumer links |
| **C3-consumers** | Queue / Job Consumers (`SUBSCRIBED_BY` / `SUBSCRIBES_TO`) | `immich` | 17 | **17 / 17** | **100** | 68 consumer links |
| **C8-topics** | Symbolic / Enum Queue Topic Resolution | `twenty` | 20 | **20 / 20** | **100** | 792 producer + consumer links |
| **C8-topics** | Symbolic / Enum Queue Topic Resolution | `immich` | 19 | **19 / 19** | **100** | 163 producer + consumer links |
| **C4** | Database Tables (`TypeORM` / `Kysely`) | `twenty` | 17 | **17 / 17** | **100** | 235 `:Table` nodes |
| **C4** | Database Tables (`TypeORM` / `Kysely`) | `immich` | 18 | **18 / 18** | **100** | 151 `:Table` nodes |
| **C5** | Code-to-Table Read/Write Lineage | `twenty` | 18 | **18 / 18** | **100** | 6,704 `READS_FROM` / `WRITES_TO` edges |
| **C5** | Code-to-Table Read/Write Lineage | `immich` | 10 | **10 / 10** | **100** | 2,186 `READS_FROM` / `WRITES_TO` edges |
| **C10-schema** | Table Columns & Entity Members (`:Member`) | `twenty` | 17 | **13 / 17** | **76** | 1,695 `Table -> Entity -> Member` links |
| **C10-schema** | Table Columns & Entity Members (`:Member`) | `immich` | 20 | **19 / 20** | **95** | 777 `Table -> Entity -> Member` links |
| **C9-services** | Monorepo Sub-Projects (`:Project`) | `twenty` | 8 | **8 / 8** | **100** | 24 `:Project` nodes |
| **C9-services** | Monorepo Sub-Projects (`:Project`) | `immich` | 7 | **7 / 7** | **100** | 29 `:Project` nodes |
| **C11-queries** | 6 End-to-End Architectural Cypher Queries | `twenty` | 6 | **6 / 6** | **100** | 62 rows across 6 queries |
| **C11-queries** | 6 End-to-End Architectural Cypher Queries | `immich` | 6 | **6 / 6** | **100** | 68 rows across 6 queries |
| **Part 2 Total** | **All L4/L5 Architectural Categories** | **Both** | **241** | **235 / 241** | **97.5** (Micro) / **98** (Macro) | **96.8% on `twenty` (`120/124`); 98.3% on `immich` (`115/117`)** |

**Notes on Part 2 Extraction & Remaining Edge Cases:**
- **Zero-Hack Queue Wrapper & Metadata Reflection Resolution (`C3`/`C8`: `100%` on `twenty`, `95–100%` on `immich`):** Rather than hardcoding repository-specific decorators or queue classes, `ce v2.3.1` resolves both architectures through generic compiler-level passes: (1) interprocedural propagation from broker SDK calls (`Queue.add`, `Queue.addBulk`, `upsertJobScheduler`, `new Worker`) across inherited fields, interface boundaries, and array/object wrappers; (2) `SetMetadata`/`Reflector` metadata-key proof connecting custom consumer decorators to real broker worker sinks; and (3) DI parameter-decorator token resolution (`Inject(...)`). The single missed `immich C3-producers` row (`LibraryService.onConfigInit`) invokes `queue()` inside a nested cron callback (`onTick: () => ...`), where `ce` accurately attributes `PUBLISHES_TO -> LibraryScanQueueAll` to the `onTick` function node itself.
- **Composite Relation Columns (`C10-schema` on `twenty`, Recall `76`):** `ce` matched `13/17` sampled table columns because several TypeORM entities define composite relation columns without explicit `@Column` decorators on the child class.

---

## 5. Part 3: MCP Server Tool Surface, Latency & Agent Ergonomics

To evaluate how AI coding agents interact with both tools over the Model Context Protocol, `bench_mcp.py` spawned both MCP servers over persistent JSON-RPC stdio sessions (`ce mcp` vs `codebase-memory-mcp.exe`), inspected their `tools/list` schemas, and measured warm round-trip latency and response payload sizes on both repositories (raw telemetry saved in [`results/mcp-benchmark.json`](./results/mcp-benchmark.json)).

### 5.1 Functional Comparison of MCP Tool Surfaces (`19` Consolidated Tools in `ce v2` vs `17` Tools in `CBM`)

In `v2.3.1`, `ce` exposes **`19` cohesive, low-schema-overhead tools** (consolidated from 36 granular v1 tools, saving agent prompt tokens while adding one-shot task context packs `get_task_context`, Leiden domain clustering `get_workspace_clusters`, service blueprints `manage_service_blueprint`, and evidence drill-down `get_evidence`).

### 5.2 Warm MCP Stdio Latency & Payload Comparison

| MCP Operation | Repo | **`ce` Tool (`v2.3.1`)** | **`ce` Latency** | **`ce` Payload** | **`CBM` Tool (`v0.13.0`)** | **`CBM` Latency** | **`CBM` Payload** | Ergonomics & Output Notes |
| :--- | :--- | :--- | :---: | :---: | :--- | :---: | :---: | :--- |
| **Cold MCP Startup (`initialize`)** | `immich` / `twenty` | `ce mcp` | **`10.4 ms` / `12.9 ms`** | `6.9 MB` RSS | `codebase-memory-mcp` | `3,433.9 ms` / `3,410.7 ms` | `28–29 MB` RSS | **`ce` initializes 264×–330× faster** (`~10–13 ms` vs `3.4 s`) with `~4×` lower RSS |
| **Architecture Overview** | `immich` | `get_architecture_map` | **`11.7 ms`** | `14.0 KB` | `get_architecture` | `110.1 ms` | `2.9 KB` | **`ce` is 9.4× faster** and maps sub-projects, DBs, ingress & egress |
| **Architecture Overview** | `twenty` | `get_architecture_map` | **`12.1 ms`** | `30.4 KB` | `get_architecture` | `266.2 ms` | `5.6 KB` | **`ce` is 22.0× faster (`12.1 ms` vs `266.2 ms`)** across the 24.5k-file monorepo |
| **Graph Schema (1st call)** | `immich` | `get_taxonomy` | **`2.8 ms`** | `8.5 KB` | `get_graph_schema` | `34.3 ms` | `1.0 KB` | **`ce` is 12.3× faster (`2.8 ms` vs `34.3 ms`)** with compact ontology summary |
| **Graph Schema (1st call)** | `twenty` | `get_taxonomy` | **`2.2 ms`** | `9.0 KB` | `get_graph_schema` | `71.2 ms` | `1.0 KB` | **`ce` is 32.4× faster (`2.2 ms` vs `71.2 ms`)** |
| **Graph Schema (Cached)** | `immich` | `get_taxonomy` | **`1.7 ms`** | `8.5 KB` | `get_graph_schema` | `48.1 ms` | `1.0 KB` | **`ce` is 28.3× faster (`1.7 ms`)** |
| **Graph Schema (Cached)** | `twenty` | `get_taxonomy` | **`1.8 ms`** | `9.0 KB` | `get_graph_schema` | `74.5 ms` | `1.0 KB` | **`ce` is 41.4× faster (`1.8 ms`)** |
| **Symbol Search (`AuthService`)** | `immich` | `find_symbol` | **`4.3 ms`** | `2.5 KB` | `search_graph` | `66.9 ms` | `0.9 KB` | **`ce` is 15.6× faster (`4.3 ms` vs `66.9 ms`)** |
| **Symbol Search (`AuthService`)** | `twenty` | `find_symbol` | **`4.7 ms`** | `1.2 KB` | `search_graph` | `110.1 ms` | `0.8 KB` | **`ce` is 23.4× faster (`4.7 ms` vs `110.1 ms`)** |
| **Inbound Callers (`validate`)** | `immich` | `get_callers` | **`2.8 ms`** | **`1.0 KB`** | `trace_path` | `25.5 ms` | `15.6 KB` (`ambiguous`) | **`ce` is 9.1× faster and resolves callers in 1 call**; `CBM` returns `ambiguous` candidates |
| **Inbound Callers (`validate`)** | `twenty` | `get_callers` | **`2.8 ms`** | **`4.9 KB`** | `trace_path` | `31.3 ms` | `42.3 KB` (`ambiguous`) | **`ce` is 11.2× faster and resolves callers in 1 call**; `CBM` dumps 42.3 KB of candidates |
| **File Outline (`auth.*`)** | `immich` | `get_file_outline` | **`2.5 ms`** | `10.9 KB` | `get_file_outline` | `32.6 ms` | `3.9 KB` | **`ce` is 13.0× faster (`2.5 ms` vs `32.6 ms`)** |
| **File Outline (`auth.*`)** | `twenty` | `get_file_outline` | **`2.8 ms`** | `14.9 KB` | `get_file_outline` | `60.8 ms` | `6.7 KB` | **`ce` is 21.7× faster (`2.8 ms` vs `60.8 ms`)** on 24.5k-file outline lookup |
| **Cypher Query (`LIMIT 10`)** | `immich` | `execute_custom_read_cypher` | **`2.1 ms`** | `0.2 KB` | `query_graph` | `46.4 ms` | `0.3 KB` | **`ce` is 22.1× faster** (`2.1 ms` vs `46.4 ms`) |
| **Cypher Query (`LIMIT 10`)** | `twenty` | `execute_custom_read_cypher` | **`1.9 ms`** | `0.3 KB` | `query_graph` | `67.9 ms` | `0.5 KB` | **`ce` is 35.7× faster** (`1.9 ms` vs `67.9 ms`) |
| **Data Lineage (`user` substring)** | `immich` | `inspect_data_lineage` | **`10.7 ms`** | `39.6 KB` | *N/A* | — | — | `ce`-exclusive: traces SQL/ORM table readers & writers across `*user*` tables |
| **Data Lineage (`user` substring)** | `twenty` | `inspect_data_lineage` | **`5.8 ms`** | `16.8 KB` | *N/A* | — | — | `ce`-exclusive: traces SQL/ORM table readers & writers across `*user*` tables |
| **Project Dependencies** | `twenty` | `get_project_dependencies` | **`3.9 ms`** | `5.5 KB` | *N/A* | — | — | `ce`-exclusive: inter-package dependency graph (`3.2 ms` on `immich`) |
| **Semantic Invariant Gates** | `twenty` | `check_semantic_gates` | **`1.4 ms`** | `0.2 KB` | *N/A* | — | — | `ce`-exclusive: empty-suite baseline overhead (`1.4 ms` on `immich`) |

---

## 6. Impartial Summary of Trade-Offs & Engineering Backlog

### 6.1 Where `codebase-memory-mcp` (`CBM`) Excels
1. **Compact Response Payloads on Structural Queries:** `CBM`'s `get_architecture` (`2.9–5.6 KB`) and `get_graph_schema` (`1.0 KB`) return minimal structural summaries when full L4/L5 ontology metadata is not needed.
2. **Unique Workflow Tools (`compare_graphs`, `manage_adr`, `ingest_traces`, `search_code`):** `CBM` provides built-in graph snapshot diffing across git branches, Architecture Decision Record (ADR) management, OpenTelemetry runtime trace ingestion, and regex code search inside the same MCP binary.

### 6.2 Where `CodeExplorer` (`ce v2.3.1`, Native Rust) Excels
1. **2.5–3.3× Faster Cold Indexing, Lower RAM & Up to 3.3× Smaller SQLite DB:** `ce v2` indexes `immich` in **`4.77 s`** (`3.34×` faster than `CBM v0.13.0`'s `15.91 s`, `409 MB` vs `657 MB` RAM, `67.2 MB` vs `225.1 MB` DB) and `twenty` in **`36.38 s`** (`2.53×` faster than `CBM v0.13.0`'s `92.11 s`, `1,994 MB` vs `2,352 MB` RAM, `449.7 MB` vs `738.7 MB` DB) while extracting `2.32×` more nodes and `1.79×` more edges with `0` parse warnings.
2. **100% Part 1 Recall Across Framework-Driven TypeScript (`100` vs `50` Micro-Recall, `8W / 0T / 0L`):** `ce` resolves cross-file NestJS constructor-injected and inherited-field service calls (`C6`: `100` vs `85–92`), GraphQL `@Resolver` and template-literal REST controllers (`C1`: `100` vs `0–90`), interprocedurally sliced URLs, factory-injected `baseURL`s, unique-server cross-language routes, and dynamic `ArbitraryInternetResource` HTTP calls (`C2`: `100` vs `0–25`), and TypeScript `implements` + cross-package + external `ImportedType` bases/mixins (`C7`: `100` vs `15–65`).
3. **Layer 4 & Layer 5 Architectural Ontology (`97.5%` Combined Part 2 Recall — `235/241` with Zero Hacks):** `ce` models ORM database tables (`TypeORM`, `Kysely` — `100%` on both repos), SQL/repository read/write lineage (`6,704` non-test edges on `twenty`, `2,186` on `immich` — `100%` on both repos), BullMQ producers, consumers, and symbolic enum/class topics across both direct decorators and custom wrapper/reflection layers (`95–100%` on both repos), and monorepo sub-project boundaries (`100%` on both repos).
4. **1.4–12.1 ms MCP Queries Across Every Operation & Single-Round-Trip Caller Resolution:** Over persistent stdio, `ce v2.3.1` initializes in **`10.4–12.9 ms`** (`6.9 MB` RSS vs `3,411–3,434 ms` and `28–29 MB` RSS for `CBM v0.13.0`) and beats `CBM` on every measured MCP operation on both repos: `get_architecture_map` in **`11.7–12.1 ms`** (`9.4–22×` faster), `get_file_outline` in **`2.5–2.8 ms`** (`13–22×` faster), `get_taxonomy` in **`1.7–2.8 ms`** (`12–41×` faster), `find_symbol` in **`4.3–4.7 ms`** (`16–23×` faster), `get_callers` in **`2.8 ms`** (resolving callers in 1 call instead of returning an ambiguous candidate dump), and Cypher queries in **`1.9–2.1 ms`** (`22–36×` faster).

### 6.3 Actionable Engineering Backlog for `ce` Identified by This Benchmark
1. **Propagate Composite Relation Columns (`C10-schema` on `twenty`, Recall `76`):** Link composite relation columns defined without explicit `@Column` decorators to child `:Table` nodes.
2. **Nested Cron Callback Attribution (`C3-producers` on `immich`, Recall `95`):** Optionally surface callback-enclosing parent methods alongside the `onTick` lambda node itself in producer rollups.

---

## 7. Repository Artifacts in This Folder

- [`results/scores.csv`](./results/scores.csv) — Verified evaluation scorecard across all 32 Part 1 and Part 2 evaluations (`0–100` integer Recall scale).
- [`results/mcp-benchmark.json`](./results/mcp-benchmark.json) — Raw JSON-RPC stdio latency, payload size, and `tools/list` telemetry for `ce v2.3.1` (`19` tools) and `CBM` (`17` tools).
- [`results/indexing-telemetry.txt`](./results/indexing-telemetry.txt) — Cold indexing wall-clock time, peak working set (RAM), and SQLite database size measurements.
- [`results/pinned-shas.txt`](./results/pinned-shas.txt) — Exact commit SHAs tested for `twenty` and `immich`.
- [`groundtruth/`](./groundtruth/) — Deterministically sampled ground-truth CSVs (`twenty-c*.csv`, `immich-c*.csv`), Cypher query specs (`*-c11-queries.md`), and SHA256 freeze manifest (`FREEZE.txt`).
- [`scripts/`](./scripts/) — Reproducible ground-truth generator ([`build_groundtruth.py`](./scripts/build_groundtruth.py)), automated query/recall evaluator ([`evaluate_ce_vs_cbm.py`](./scripts/evaluate_ce_vs_cbm.py)), and MCP stdio latency benchmark ([`bench_mcp.py`](./scripts/bench_mcp.py)).
