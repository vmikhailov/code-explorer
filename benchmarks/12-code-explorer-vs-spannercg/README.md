# Case Study 12: `CodeExplorer` (`ce`) vs Google Cloud `SpannerCG`

> **Scope & Impartiality Disclosure**: This benchmark compares **`CodeExplorer` (`ce v2.5.10`, Native Rust + SQLite + Cypher)** against Google Cloud's **`SpannerCG` (`@google-cloud/spannercg v0.1.19`, Node.js 22 `node:sqlite` + `web-tree-sitter` WASM)** sequentially on the same idle Windows SSD workstation across **12 pinned open-source repositories**:
> 1. **Track 1 — Large Monorepos & 371-Item Frozen Ground Truth (`twentyhq/twenty @ 12e8fae4`, `2.49M` LOC; `immich-app/immich @ 2153d22`, `461K` LOC):** Exact same frozen commits and `seed=42` ground truth from [Case Study 03 (`CBM`)](../03-code-explorer-vs-codebase-memory-mcp/README.md) and [Case Study 04 (`Graphify`)](../04-code-explorer-vs-graphify/README.md), producing a direct **4-way engine comparison** plus stdio MCP startup & warm query latency.
> 2. **Track 2 — Polyglot Speed, Footprint & Incremental Sync (`flask`, `gin`, `fastapi`, `ollama`, `laravel`):** Exact same commits, 2-file edits, and CLI queries from [Case Study 11 (`code-review-graph`)](../11-code-explorer-vs-code-review-graph/README.md).
> 3. **Track 3 — 7-Language Compiler & Runtime Call-Graph Oracle (`gin`, `hono`, `serde_json`, `FluentValidation`, `gson`, `kotlinpoet`, `flask`):** Independent ground truth (`4,390` direct calls / `7,575` valid precision edges) published in [Case Study 13](../13-eight-engine-and-7lang-oracle/README.md).
>
> **Architecture & Packaging Transparency:**
> - **Official npm release configuration:** Both tools ran in local zero-cloud mode (`ce scan . --init --clear --progress quiet` vs `node --liftoff-only --disable-warning=ExperimentalWarning --disable-warning=MetadataLookupWarning dist/bin/codegraph.js index -q .`). Passing SpannerCG's own bundled runtime flags directly avoided any extra re-exec overhead on Windows. Per `@google-cloud/spannercg v0.1.19`'s `package.json` and `.github/workflows/npm-publish.yml`, the official npm package ships pure JS + `web-tree-sitter` WASM and does **not** bundle the repo's optional from-source Rust N-API crate (`codegraph-kernel`). Even when compiled from source, `codegraph-kernel` accelerates only AST extraction; reference resolution, SQLite persistence, and MCP serving remain in Node.js/TypeScript.
> - **Where SpannerCG differentiates:** SpannerCG is designed primarily as a **shared team graph hosted on Google Cloud Spanner** (index once in CI, query across uncloned repos without local indexing) and supports optional **`--scip` overlays** for compiler-exact L3 symbol references when CI runs each language's compiler toolchain. Here both tools run zero-build static analysis (`--scip` omitted) for apples-to-apples local comparison; note that even with `--scip`, SpannerCG's schema (`22` node kinds, `12` edge kinds) does not model SQL/ORM tables, data lineage, message queues, Cypher queries, or deterministic CI architecture gates.

---

## 1. Executive Summary

| Benchmark Dimension | **`CodeExplorer` (`v2.5.10`)** | **`Google SpannerCG` (`v0.1.19`)** | Objective Comparison |
| :--- | :---: | :---: | :--- |
| **Cold Indexing (`7` OSS repos)** | **`0.15 s – 32.33 s`** *(Lite ref: `0.12 s – 15.83 s`)* | `1.84 s – 193.66 s` (`3m 14s`) | **`ce` wins 7/7 (`3.9× – 12.3×` faster Full; `6.2× – 15.3×` Lite ref)** |
| **Peak Indexing RAM (`7` repos)** | **`47 MB – 1,968 MB`** | `322 MB – 4,356 MB` | **`ce` wins 7/7 (`2.2× – 6.9×` less RAM)** |
| **SQLite DB Size (`7` repos)** | **`2.4 MB – 446.6 MB`** | `5.1 MB – 1,373.6 MB` (`1.37 GB`) | **`ce` wins 7/7 (`1.9× – 3.2×` smaller)** while storing `1.6× – 3.6×` more nodes |
| **2-File Incremental Sync (`7` repos)** | **`0.14 s – 5.36 s`** *(Lite ref on `ollama`: **`0.40 s`**)* | `1.04 s – 9.20 s` | **`ce` wins 6/7 at full L1–L5 (`1.2× – 7.4×` faster)** and **7/7 at L1–L3 parity (`6.3×` faster on `ollama`)** |
| **7-Language Compiler Oracle (`4,390` calls)** | **`93.8%` Macro F1** (`92.6%` R / `93.5%` P, `317` FP) | `72.2%` Macro F1 (`73.5%` R / `66.2%` P, `1,878` FP) | **`ce` wins F1 in 7/7 languages (+21.6 pts)** with **`5.9×` fewer false positives** |
| **Part 1 Recall (Common L1–L3, `130` items)** | **`122 / 130` (`93.8%`)** | `87 / 130` (`66.9%`) | **`ce`: 5 Wins, 3 Ties, 0 Losses** (`SpannerCG` ties `C6` `32/32` & `twenty C1` `20/20`) |
| **Part 2 Scope (L4–L5 Arch/SQL/Queues, `241` items)** | **`233 / 241` (`96.7%`)** | `0 / 241` (`0%`) | Not modeled in `SpannerCG` (`22` code-only node kinds, no Cypher or CI gates) |
| **MCP Cold Startup & RSS (`twenty`)** | **`12.0 ms`** (`8.1 → 12.5 MB`) | `267.0 ms` (`241.8 → 337.4 MB`) | **`ce` starts `22×` faster with `27×` less RAM** |
| **First Cold-Open MCP Query (`twenty`)** | **`15.4 ms`** (`find_symbol`) | `2,282.2 ms` (`spannercg_search`) | **`ce` is `148×` faster** on cold DB open (`93×` faster TTFA: `27.4 ms` vs `2,549 ms`) |
| **Warm MCP Queries (`twenty`)** | **`2.5 – 9.9 ms`** *(impact: `248.4 ms` / `12.1 KB`)* | `74.1 – 4,542.6 ms` *(impact: `100.4 ms` / `3.2 KB`)* | **`ce` is `18× – 459×` faster** on search/callers/outline/overview; on `twenty` impact, `ce` returns `3.8×` richer multi-layer blast radius |

---

## 2. Track 1: Large Monorepos (`immich` & `twenty`)

### 2.1 Cold Indexing, Incremental Sync, Memory & SQLite Footprint

| Metric | `immich` — **`ce v2.5.10`** | `immich` — **`SpannerCG v0.1.19`** | `twenty` — **`ce v2.5.10`** | `twenty` — **`SpannerCG v0.1.19`** |
| :--- | :---: | :---: | :---: | :---: |
| **Pinned Commit & Scale** | `2153d22` (`3,205` tracked, `461K` LOC) | `2153d22` (`2,611` indexed files) | `12e8fae4` (`24,527` tracked, `2.49M` LOC) | `12e8fae4` (`36,934` indexed files) |
| **Cold Index Wall Time** | **`3.70 s`** (`5.2×` faster; Lite ref `2.04 s`) | `19.28 s` | **`32.33 s`** (`6.0×` faster; Lite ref `15.83 s`) | `193.66 s` (`3m 14s`) |
| **2-File Incremental Sync** | **`1.53 s`** (`1.2×` faster; Lite ref `0.46 s`) | `1.88 s` | **`5.36 s`**\* (`1.7×` faster; Lite ref `1.51 s`) | `9.20 s` |
| **Peak Working Set (RAM)** | **`378 MB`** (`3.6×` less) | `1,360 MB` | **`1,968 MB`** (`2.2×` less) | `4,356 MB` (`4.36 GB`) |
| **SQLite DB Size on Disk** | **`65.5 MB`** (`2.2×` smaller) | `143.4 MB` | **`446.6 MB`** (`3.1×` smaller) | **`1,373.6 MB` (`1.37 GB`)** |
| **Graph Nodes Extracted** | `93,426` (`42` node kinds) | `46,820` (`18` node kinds) | `583,355` (`47` node kinds) | `372,993` (`15` node kinds) |
| **Graph Edges Extracted** | `312,112` | `153,787` | `1,680,602` | `1,006,100` |
| **Unresolved Refs Table** | `0` (resolved / materialized) | `104,708` rows | `0` (resolved / materialized) | `595,360` rows |

*\*On `twenty`, starred incremental timing adds real methods and call expressions to two TypeScript classes (forcing real edge updates).*

> **Why SpannerCG's SQLite file reaches `1.37 GB` on `twenty`:** SpannerCG stores string primary keys (`nodes.id`), FTS5 text indexes over full docstrings and signatures, `182,100` standalone `import` nodes, and `595,360` unresolved reference rows. CodeExplorer uses compact integer `nid` keys + JSONB payloads and deduplicated external `ImportedType` nodes, storing **1.56× more nodes** and **1.67× more edges** in **3.08× less disk space**.

---

### 2.2 Frozen 371-Item Ground Truth Recall (`seed=42`)

#### Part 1: Head-to-Head on Common Ground (`C1`, `C2`, `C6`, `C7` — `130` Items)

| Category | Description | Repo | GT | **`ce v2.5.10`** | **`SpannerCG v0.1.19`** | Winner |
| :--- | :--- | :--- | :-: | :---: | :---: | :---: |
| **C1** | Incoming HTTP / GraphQL Endpoints | `twenty` | 20 | **20 / 20 (100%)** (`1,474` total) | **20 / 20 (100%)** (`297` total)* | **Tie** |
| **C1** | Incoming HTTP / FastAPI Endpoints | `immich` | 20 | **20 / 20 (100%)** (`653` total) | 19 / 20 (95%) (`386` total) | **`ce`** (close) |
| **C2** | Outbound HTTP Calls (`fetch` / clients) | `twenty` | 12 | **6 / 12 (50%)** (`198` total)*** | 0 / 12 (0%) | **`ce`** |
| **C2** | Outbound HTTP Calls (`fetch` / clients) | `immich` | 6 | **4 / 6 (67%)** (`25` total)*** | 0 / 6 (0%) | **`ce`** |
| **C6** | Call Graph (Intra-Class + DI Calls) | `twenty` | 12 | **12 / 12 (100%)** (`19` total) | **12 / 12 (100%)** (`22` total) | **Tie** |
| **C6** | Call Graph (Intra-Class + DI Calls) | `immich` | 20 | **20 / 20 (100%)** (`122` total) | **20 / 20 (100%)** (`152` total) | **Tie** |
| **C7** | Class Inheritance & `implements` | `twenty` | 20 | **20 / 20 (100%)** (`2,895` total) | 13 / 20 (65%) (`1,436` total)** | **`ce`** |
| **C7** | Class Inheritance & `implements` | `immich` | 20 | **20 / 20 (100%)** (`1,058` total) | 3 / 20 (15%) (`562` total)** | **`ce`** |
| **Part 1 Total** | **Combined Common Ground (`8` evals)** | **Both** | **130** | **122 / 130 (`93.8%`)** | **87 / 130 (`66.9%`)** | **`ce` (5W / 3T / 0L)** |

*Notes on Part 1:*
- **\*`C1` Incoming Endpoints:** SpannerCG genuinely outperforms `CBM` (`18/40`) and `Graphify` (`0/40` strict) on incoming endpoints (`39/40`), extracting both NestJS `@Controller`/`@Get`/`@Post` and GraphQL `@Query`/`@Mutation` decorators (`MUTATION setEnterpriseKey`). It misses only Python FastAPI `GET /` (`machine-learning/immich_ml/main.py:156`) and leaves TypeScript enum/template prefixes unresolved literally (e.g. `GET /${ApiPath.Auth}/google-apis`), whereas `ce` folds enum constants into resolved URL route templates and extracts `1,474` vs `297` endpoints on `twenty`.
- **\*\*`C7` External Base Types:** Like `CBM` and `Graphify`, SpannerCG places external base classes (`MigrationInterface`, `CommandRunner`, `createZodDto`) into `unresolved_refs` (`1,281` rows on `immich`, `706` on `twenty`) instead of materializing external nodes in `nodes`/`edges`. While those raw names appear in `unresolved_refs`, they are unreachable via `extends`/`implements` graph traversal.
- **\*\*\*`C2` Outbound HTTP (`v2.5.10`):** CodeExplorer intentionally omits 8 purely dynamic `fetch(url)` / `fetch(...args)` sites rather than fabricating phantom `ExternalService` nodes from bare variables.

#### Part 2: Extended L4/L5 Architectural Capabilities (`241` Items)

| Category | Capability Tested | `twenty` **`ce`** | `immich` **`ce`** | **`SpannerCG v0.1.19`** |
| :--- | :--- | :---: | :---: | :---: |
| **C3-producers** | Queue / Job Producers (`PUBLISHED_BY`) | **19 / 19 (100%)** | **19 / 20 (95%)** | *Not modeled (`0`)* |
| **C3-consumers** | Queue / Job Consumers (`SUBSCRIBED_BY`) | **19 / 19 (100%)** | **16 / 17 (94%)** | *Not modeled (`0`)* |
| **C4** | ORM Database Tables (`TypeORM` / `Kysely`) | **17 / 17 (100%)** | **18 / 18 (100%)** | *Not modeled (`0`)* |
| **C5** | Code-to-Table Read/Write Lineage | **17 / 18 (94%)** | **10 / 10 (100%)** | *Not modeled (`0`)* |
| **C8-topics** | Resolved Symbolic / Enum Queue Topics | **20 / 20 (100%)** | **19 / 19 (100%)** | *Not modeled (`0`)* |
| **C9-services** | Monorepo Sub-Projects (`:Project`) | **8 / 8 (100%)** | **7 / 7 (100%)** | *Not modeled (`0`)* |
| **C10-schema** | Table Columns & Entity Members | **13 / 17 (76%)** | **19 / 20 (95%)** | *Not modeled (`0`)* |
| **C11-queries** | 6 Multi-Hop Architectural Cypher Queries | **6 / 6 (100%)** | **6 / 6 (100%)** | *No query language (`0`)* |
| **Part 2 Total** | **Extended L4/L5 Architecture** | **119 / 124 (96.0%)** | **114 / 117 (97.4%)** | **`0 / 241 (0%)`** |

---

### 2.3 Seven-Language Compiler & Runtime Call-Graph Oracle (`Case 13`)

Independent ground truth across 539 production source files (**4,390 direct calls** / **7,575 valid precision calls**; full reproduction kit in [Case Study 13](../13-eight-engine-and-7lang-oracle/README.md)):

| Language (Repo) | Direct GT | **`ce v2.5.10` Full & Lite** (`R / P / F1`, FP) | **`SpannerCG v0.1.19`** (`R / P / F1`, FP) | F1 Delta |
| :--- | :---: | :---: | :---: | :---: |
| **Go** (`gin`) | 473 | **100.0% / 98.0% / 99.0%** (`11` FP) | 90.9% / 71.6% / 80.1%* (`189` FP) | **`+18.9 pts`** |
| **Java** (`gson`) | 964 | **98.3% / 97.4% / 97.9%** (`26` FP) | 89.3% / 76.1% / 82.2% (`280` FP) | **`+15.7 pts`** |
| **C#** (`FluentValidation`) | 336 | **96.1% / 98.0% / 97.0%** (`8` FP) | 75.3% / 71.4% / 73.3% (`130` FP) | **`+23.7 pts`** |
| **TypeScript** (`hono`) | 819 | **96.6% / 93.9% / 95.2%** (`53` FP) | 76.7% / 63.0% / 69.2% (`380` FP) | **`+26.0 pts`** |
| **Python** (`flask`) | 194 | **91.2%** / 98.3% / **94.7%** (`4` FP) | 80.9% / **99.0%** / 89.1% (`3` FP) | **`+5.6 pts`** |
| **Kotlin** (`kotlinpoet`) | 628 | **84.9% / 89.2% / 87.0%** (`68` FP) | 57.3% / 63.8% / 60.4% (`224` FP) | **`+26.6 pts`** |
| **Rust** (`serde_json`) | 976 | **83.8% / 87.8% / 85.7%** (`147` FP) | 55.1% / 48.1% / 51.4% (`672` FP) | **`+34.3 pts`** |
| **7-Language Total** | **4,390** | **93.8% Macro F1 · 92.6% R · 93.5% P** (`317` FP) | 72.2% Macro F1 · 73.5% R · 66.2% P (`1,878` FP) | **`+21.6 pts`** |

*\*On Go (`gin`), filtering SpannerCG's 174 `provenance="heuristic"` edges lifts its Go precision to 83.2% and Go F1 to 86.9% with zero recall loss. Note: in our initial `v2.5.6` run, SpannerCG beat CodeExplorer on Go call recall (`90.9%` vs `47.8%`); fixing Go receiver/closure resolution and cross-language external-receiver scoping in `v2.5.10` brought Go recall to `100.0%` (`99.0%` F1).*

---

### 2.4 Four-Way Engine Matrix on Identical Frozen Commits (`twenty` + `immich`)

Combined with [Case Study 03 (`CBM`)](../03-code-explorer-vs-codebase-memory-mcp/README.md) and [Case Study 04 (`Graphify`)](../04-code-explorer-vs-graphify/README.md) on the exact same frozen commits (`12e8fae4`, `2153d22`) and `371`-item ground truth:

| Engine | Runtime / Backend | `twenty` Cold Scan | `immich` Cold Scan | `twenty` DB Size | Part 1 Recall (`130`) | Part 2 L4–L5 (`241`) | MCP Cold Init (`twenty`) |
| :--- | :--- | :---: | :---: | :---: | :---: | :---: | :---: |
| **`CodeExplorer v2.5.10`** | Native Rust + SQLite + Cypher | **`32.3 s`** | **`3.7 s`** | **`447 MB`** | **`93.8%` (`122/130`)** | **`96.7%` (`233/241`)** | **`12 ms` (`13 MB`)** |
| **`Google SpannerCG v0.1.19`** | Node 22 + WASM + `node:sqlite` | `193.7 s` (`3m 14s`) | `19.3 s` | `1,374 MB` | `66.9%` (`87/130`) | `0%` *(not modeled)* | `267 ms` (`337 MB`)* |
| **`CBM v0.13.0`** | Native Go/CGo + SQLite | `92.1 s` (`1m 32s`) | `15.9 s` | `739 MB` | `50.0%` (`65/130`) | `0%` *(not modeled)* | `3,434 ms` |
| **`Graphify v0.9.130`** | Python + NetworkX JSON | `691.5 s` (`11m 31s`) | `46.9 s` | `363 MB` JSON | `36.9%` (`48/130`) | `0%` *(not modeled)* | `21,001 ms` (`1,073 MB`) |

*\*SpannerCG lazy-opens its SQLite database on the first tool call (`2,282 ms` on `twenty`), so effective cold time-to-first-answer is `2,549 ms` vs `27.4 ms` for `ce` (`93×` faster).*

---

## 3. MCP Stdio Startup, Memory & Warm Query Latency

Both servers were benchmarked over direct stdio JSON-RPC (`ce mcp --workspace <repo> -q` vs `node --liftoff-only ... serve --mcp --no-watch --path <repo>` with `SPANNERCG_NO_DAEMON=1`). Every tool call was verified non-error and non-empty.

| Operation | `immich` **`ce`** | `immich` **`SpannerCG`** | `twenty` **`ce`** | `twenty` **`SpannerCG`** | Notes |
| :--- | :---: | :---: | :---: | :---: | :--- |
| **Cold MCP `initialize`** | **`13.7 ms`** | `268.1 ms` (`20×`) | **`12.0 ms`** | `267.0 ms` (`22×`) | SpannerCG lists `1` default tool (`spannercg_explore`, `9` total) vs `21` in `ce` |
| **Process RSS (init → warm)** | **`8.1 → 12.3 MB`** | `88.6 → 153.3 MB` | **`8.1 → 12.5 MB`** | `241.8 → 337.4 MB` | **`12× – 27×` lower RSS memory** |
| **1st Query (Cold DB Open)** | **`15.3 ms`** (`2.5 KB`) | `60.5 ms` (`1.0 KB`) | **`15.4 ms`** (`1.2 KB`) | **`2,282.2 ms`** (`1.7 KB`) | **`148×` faster** first query on `twenty` |
| **Warm Symbol Search (`AuthService`)** | **`4.0 ms`** | `6.8 ms` (`1.7×`) | **`5.6 ms`** | `114.9 ms` (`20.5×`) | `find_symbol` vs `spannercg_search` |
| **Inbound Callers (`validate`)** | **`4.5 ms`** | `9.9 ms` (`2.2×`) | **`4.1 ms`** | `74.1 ms` (`18.1×`) | `get_callers` vs `spannercg_callers` |
| **File Outline** | **`5.0 ms`** (`10.9 KB`) | `11.1 ms` (`4.3 KB`) | **`3.4 ms`** (`14.9 KB`) | `132.6 ms` (`8.6 KB`) | `get_file_outline` vs `spannercg_node(symbolsOnly=true)` |
| **Impact Analysis (`AuthService`)** | **`2.6 ms`** (`0.7 KB`) | `15.4 ms` (`9.7 KB`) | `248.4 ms` (`12.1 KB`) | **`100.4 ms`** (`3.2 KB`) | On `twenty`, `ce` computes full multi-layer transitive impact (`12.1 KB`, `3.8×` payload) vs SpannerCG's bounded depth-2 symbol cap (`3.2 KB`); `ce` is `5.9×` faster on `immich` |
| **Overview / Explore** | **`8.9 ms`** (`12.0 KB`) | `401.4 ms` (`19.6 KB`) | **`9.9 ms`** (`29.7 KB`) | `4,542.6 ms` (`17.6 KB`) | `get_architecture_map` vs `spannercg_explore` (reads source snippets from disk) |
| **Taxonomy / File Tree** | **`2.5 ms`** | `13.0 ms` (`5.2×`) | **`2.5 ms`** | `209.5 ms` (`84×`) | `get_taxonomy` vs `spannercg_files(maxDepth=2)` |
| **Cypher / Data Lineage / CI Gates** | **`6.2 / 14.0 / 2.9 ms`** | *N/A* | **`2.4 / 6.1 / 2.5 ms`** | *N/A* | Exclusive to `ce` |

---

## 4. Track 2: Polyglot Benchmark Across 5 OSS Repositories (`Case 11` Parity)

Exact same 5 repositories, pinned commits, 2-file source edits, and CLI query targets used in [Case Study 11 (`code-review-graph`)](../11-code-explorer-vs-code-review-graph/README.md):

| Repository (Lang) | Cold: `ce` | Cold: `SpannerCG` | Speedup | Incr (2f): `ce` | Incr (2f): `SpannerCG` | Incr Speedup | Peak RAM (`ce` vs `SCG`) | DB Size (`ce` vs `SCG`) |
| :--- | :---: | :---: | :---: | :---: | :---: | :---: | :---: | :---: |
| **`flask`** (Python, `49943b5`) | **`0.15 s`** | `1.84 s` | **`12.3×`** | **`0.14 s`** | `1.04 s` | **`7.4×`** | `47` vs `322 MB` | **`2.4`** vs `5.1 MB` |
| **`gin`** (Go, `fb80bbd`) | **`0.20 s`** | `2.31 s` | **`11.5×`** | **`0.19 s`** | `1.25 s` | **`6.6×`** | `51` vs `351 MB` | **`2.7`** vs `7.8 MB` |
| **`fastapi`** (Python, `a667b69`) | **`0.70 s`** | `5.71 s` | **`8.2×`** | **`0.33 s`** | `2.13 s` | **`6.5×`** | `122` vs `783 MB` | **`12.4`** vs `32.5 MB` |
| **`ollama`** (Go + C++, `660a5de`) | **`3.99 s`** | `15.39 s` | **`3.9×`** | `4.09 s`* | **`2.50 s`** | `0.6×`* | `442` vs `1,445 MB` | **`63.8`** vs `124.1 MB` |
| **`laravel`** (PHP, `82955e4`) | **`3.83 s`** | `20.12 s` | **`5.3×`** | **`0.57 s`** | `3.22 s` | **`5.6×`** | `328` vs `1,932 MB` | **`61.4`** vs `194.9 MB` |

*\*L1–L3 Parity Check on `ollama` (Go + C++):* Default `ce scan` on `ollama` maintains **3.6× more nodes (`116,839` vs `32,634` + `108,827` unresolved refs)** and runs a full global L5 cross-language linker pass on incremental edits. When matched at **L1–L3 parity** with SpannerCG:

| Mode on `ollama` (`660a5de`) | Cold Scan | 2-File Incremental | SQLite DB |
| :--- | :---: | :---: | :---: |
| **`SpannerCG v0.1.19`** (L1–L3) | `15.39 s` | `2.50 s` | `124.1 MB` |
| **`ce scan --max-layer 3 --profile arch`** (Lite parity ref) | **`2.48 s`** (`6.2×` faster) | **`0.40 s`** (**`6.3×` faster**) | **`41.2 MB`** (`3.0×` smaller) |

---

## 5. Reproducibility Commands

```bash
# CodeExplorer v2.5.10 (cold build + 2-file incremental + L1-L3 parity ref)
ce scan . --init --clear --progress quiet
ce scan . --progress quiet
ce scan . --init --clear --max-layer 3 --profile arch --progress quiet

# Google Cloud SpannerCG v0.1.19 (local node:sqlite mode, bundled runtime flags)
node --liftoff-only --disable-warning=ExperimentalWarning --disable-warning=MetadataLookupWarning \
  dist/bin/codegraph.js index -q .
node --liftoff-only --disable-warning=ExperimentalWarning --disable-warning=MetadataLookupWarning \
  dist/bin/codegraph.js sync -q .

# Direct stdio MCP servers
ce mcp --workspace <repo> -q
SPANNERCG_NO_DAEMON=1 SPANNERCG_NO_WATCH=1 node --liftoff-only ... dist/bin/codegraph.js serve --mcp --no-watch --path <repo>

# 7-language compiler oracle reproduction (Case Study 13)
cd benchmarks/13-eight-engine-and-7lang-oracle
python run_7lang_bench.py --clone --engines ce,ce_lite,spannercg
```

---

## 6. Key Takeaways

1. **SpannerCG is the strongest L1–L3 competitor on incoming routes and Python precision:** It beats both `CBM` (`50%`) and `Graphify` (`37%`) on the frozen 130-item benchmark (`66.9%` recall, `100%` call graph, `39/40` incoming REST/GraphQL routes), edges precision on Python (`99.0%` vs `98.3%`), and indexes `laravel` `13×` faster than `code-review-graph` (`20.1 s` vs `266.7 s`).
2. **Native Rust + compact SQLite + receiver-context scoping win decisively on speed, footprint, latency, and call-graph accuracy:** Across 7 repositories, `ce v2.5.10` Full indexes **`3.9× – 12.3×` faster**, uses **`2.2× – 6.9×` less RAM**, writes **`1.9× – 3.2×` smaller SQLite databases** (`446.6 MB` vs `1.37 GB` on `twenty`), leads all 7 compiler/runtime call-graph oracles (**`93.8%` vs `72.2%` Macro F1**, **`5.9×` fewer false positives**), starts MCP **`22×` faster** (`12 ms` vs `267 ms`) with **`27×` less RSS** (`12.5 MB` vs `337.4 MB`), and answers the first cold query on `twenty` **`148×` faster** (`15.4 ms` vs `2,282 ms`).
3. **Different architectural layers, different operational models:** Choose SpannerCG when a platform team wants a centralized Cloud Spanner cluster serving compiler-verified `--scip` symbol graphs across hundreds of uncloned repositories. Choose CodeExplorer when you want **zero-infrastructure local speed + full L4/L5 architecture** — SQL tables and read/write lineage, message queues, outbound HTTP provenance, arbitrary Cypher queries, interactive VS Code architecture maps, and deterministic zero-token CI ratchet gates (`ce gate`).
