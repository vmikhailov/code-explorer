# Post-Parity Refactoring & Architecture Checklist (`code-explorer-rs`)

**Status:** ✅ Completed (`v2.0.0` — all items 1.1–5.4 verified in Section 5 below).

> **When to execute:** Only **after** functional parity with C# `ce` is complete and verified.
> **Explicit non-goal during parity:** Do **NOT** break side-by-side `.ce/graph.db` (Rust) + `.codeexplorer/gates/` & `.codeexplorer/baselines/` (shared with C# `ce`) until C# comparison is finished.

---

## 1. Storage & Database Driver Isolation (`SIG-P-B-002` / `SIG-S-B-001`)

### 1.1 Move SQLite bulk writer out of `ce-indexing` into `ce-storage`
- **Current violation:**
  - `crates/ce-indexing/src/writer.rs:6` imports `rusqlite::{params, Connection}` directly, executes `PRAGMA`s (`journal_mode`, `synchronous`, `user_version`, `wal_checkpoint`), and runs raw `INSERT INTO nodes/edges/file_registry/metadata`.
  - `crates/ce-indexing/src/error.rs:10` leaks `rusqlite::Error`.
- **Target:**
  - Move `SqliteGraphWriter` (and `FileRegistryEntry` / `WriteStats`) into `crates/ce-storage/src/writer.rs`.
  - Remove `rusqlite` dependency from `ce-indexing/Cargo.toml` completely (`ce-storage` must be the **only** crate depending on `rusqlite`).
- **Windows safety fix in `write_atomic` (`writer.rs:100-105`):**
  - Currently removes `output_db` before `rename(&tmp_path, output_db)`. If `rename` fails (e.g. antivirus/reader lock), the previous DB is permanently lost.
  - Use a safe swap strategy (rename old DB to `.bak`, rename `tmp` → `output_db`, delete `.bak`, restore `.bak` on failure) or `ReplaceFileW` on Windows.

### 1.2 Eliminate raw SQLite SQL outside `ce-storage`
- **Current violation (71 raw SQL lines across 6 files outside `ce-storage`):**
  - `crates/ce-analysis/src/calls.rs` (25 raw SQL lines, e.g. `L110-116`)
  - `crates/ce-analysis/src/lineage.rs` (13 raw SQL lines, e.g. `L33`)
  - `crates/ce-analysis/src/architecture.rs` (12 raw SQL lines, e.g. `L29`)
  - `crates/ce-analysis/src/impact.rs` (12 raw SQL lines, e.g. `L95`)
  - `crates/ce-analysis/src/affected_tests.rs` (8 raw SQL lines, e.g. `L59`)
  - `crates/ce-intent/src/context.rs` (`L510`: raw `json_extract(properties, '$.domain')`)
- **Target:**
  - Encapsulate table/column/JSONB SQL details (`nodes`, `edges`, `json_extract` / `jsonb_extract`, promoted columns `name`/`path`/`file_path`) inside typed query methods on `ce-storage::GraphStore` (or Cypher queries compiled via `cypher-sql-rs`).
  - No crate above `ce-storage` should reference SQLite table names or `json_extract(...)` directly.

---

## 2. Clean Architecture & Transport Purity (`SIG-P-B-003`)

### 2.1 Decouple `ce-server` from concrete parser crates
- **Current violation:**
  - `crates/ce-server/Cargo.toml` directly depends on all 9 crates, including `ce-parsers-tier1`, `ce-parsers-tier2`, and `ce-indexing`.
- **Target:**
  - Provide a single indexing/parser-registry facade (e.g. in `ce-indexing` or a dedicated `ce-app` composition crate) so `ce-server` only depends on application/query facades, not individual language parser crates.

### 2.2 Consolidate workspace directory & ignore-list constants
- **Current duplication (6 files across 4 crates):**
  - `.ce` / `.codeexplorer` resolution duplicated across `ce-cli/src/main.rs`, `ce-server/src/workspace.rs`, `ce-gates/src/repository.rs`, `ce-indexing/src/{options,projects,config_enrichment}.rs`.
  - Directory skip lists (`node_modules`, `.ce`, `.codeexplorer`, etc.) duplicated across `ce-indexing/src/{options,projects,config_enrichment}.rs`.
- **Target:**
  - Extract a single shared workspace/path resolver (supporting `.ce` with `.codeexplorer` fallback once side-by-side comparison is over — including in `ce-gates/src/repository.rs:22,108`) and a single `DEFAULT_IGNORED_DIRS` constant in `ce-indexing/src/options.rs`.

---

## 3. Break Up God Files (`SIG-C-R-001`)

19 files currently exceed 1,100 LOC. Split into cohesive submodules (aim for `< 600–800 LOC` per file):

| Priority | File | Current LOC | Suggested Split |
|---|---|---:|---|
| P0 | `crates/ce-parsers-tier1/src/typescript/core.rs` | 3,746 | `visitor.rs`, `symbols.rs`, `imports.rs`, `calls.rs`, `types.rs` |
| P0 | `crates/ce-parsers-tier1/src/csharp/mod.rs` | 3,183 | `visitor.rs`, `symbols.rs`, `attributes.rs`, `sql.rs`, `calls.rs` |
| P0 | `crates/ce-indexing/src/projects.rs` | 2,970 | Split per ecosystem (`dotnet.rs`, `rust.rs`, `node.rs`, `python.rs`, `go.rs`, `jvm.rs`, `php.rs`) |
| P0 | `crates/ce-parsers-tier1/src/typescript/frameworks.rs` | 2,821 | One file per framework (`express.rs`, `nestjs.rs`, `nextjs.rs`, `react.rs`, `typeorm.rs`, `prisma.rs`) |
| P0 | `crates/ce-parsers-tier2/src/kotlin/mod.rs` | 2,709 | `visitor.rs`, `symbols.rs`, `frameworks.rs`, `sql.rs` |
| P0 | `crates/ce-indexing/src/config_enrichment.rs` | 2,436 | Split by config format (`docker.rs`, `k8s.rs`, `env.rs`, `appsettings.rs`, `terraform.rs`) |
| P1 | `crates/ce-parsers-tier1/src/python/mod.rs` | 2,324 | `visitor.rs`, `symbols.rs`, `imports.rs`, `sql.rs` |
| P1 | `crates/ce-parsers-tier1/src/rust_lang/mod.rs` | 2,317 | `visitor.rs`, `symbols.rs`, `axum.rs`, `sqlx.rs` |
| P1 | `crates/ce-parsers-tier1/src/java/mod.rs` | 2,082 | `visitor.rs`, `symbols.rs`, `annotations.rs`, `sql.rs` |
| P1 | `crates/ce-parsers-tier1/src/{csharp,typescript,go,python,java,rust_lang}/libraries.rs` | 1,389–2,050 | Split by library family (HTTP, ORM/SQL, Messaging, Auth) |
| P2 | `crates/ce-indexing/src/{scanner,resolver}.rs`, `ce-gates/src/engine.rs`, `ce-parsers-tier2/src/php.rs` | 1,135–1,628 | Split into focused helper modules |

---

## 4. Type Safety & Panic Elimination (`SIG-C-C-001`)

### 4.1 Replace stringly-typed `NodeKind` / `RelationshipKind` outside `ce-ontology` (22 sites)
- `crates/ce-analysis/src/impact.rs:333-349` (`"Class"`, `"Type"`, `"Function"`)
- `crates/ce-analysis/src/service.rs:50-51` (`"Class"`, `"Interface"`, `"Type"`)
- `crates/ce-intent/src/context.rs:260-262` (`"Endpoint"`, `"Table"`, `"Database"`)
- Use `NodeKind` / `RelationshipKind` enums (and `.as_str()` only at serialization boundaries).

### 4.2 Remove `.unwrap()` / `.expect()` from production code (52 sites outside `LazyLock`)
- Replace with `let Some(...) = ... else { continue/return; }` or proper `Result` propagation, especially in:
  - `crates/ce-analysis/src/calls.rs:132` (`path.last().unwrap()`)
  - `crates/ce-gates/src/engine.rs:816` (`template[i..].chars().next().unwrap()`)
  - `crates/ce-parsers-shared/src/ast_common.rs:198`
  - `crates/ce-parsers-tier1/src/csharp/mod.rs:2074`
  - `crates/ce-parsers-tier2/src/android.rs` and `coldfusion.rs` (`cap.get(0).unwrap()`)
- Enforce in workspace `Cargo.toml` once cleaned up:
  ```toml
  [workspace.lints.clippy]
  unwrap_used = "warn"
  expect_used = "warn"
  ```

---

## 5. Verification Gate After Refactoring (COMPLETED)

- [x] **1.1**: `SqliteGraphWriter` moved to `crates/ce-storage/src/writer.rs` with Windows-safe `.bak` atomic swap; `rusqlite` removed from `ce-indexing`.
- [x] **1.2**: All raw SQLite SQL & `json_extract` calls encapsulated inside `ce-storage` (`queries.rs`, `analysis_queries.rs`, `call_lineage_queries.rs`); 0 raw SQL left in `ce-analysis/src` and `ce-intent/src`.
- [x] **2.1**: `ce-server` decoupled from `ce-parsers-tier1` and `ce-parsers-tier2` via injected `Arc<ParserRegistry>` from `ce-cli`.
- [x] **2.2**: `CE_DIR`, `LEGACY_CE_DIR`, `GRAPH_DB_FILE`, `DEFAULT_IGNORE_DIRS`, `NON_PROJECT_DIRS`, and `is_default_ignored_dir` centralized in `ce-indexing/src/options.rs` and reused across `ce-indexing`, `ce-server`, and `ce-cli`.
- [x] **3**: All 20 God files (`> 1,050 LOC`) split into cohesive submodules (`projects/`, `config_enrichment/`, `scanner/`, `resolver/`, `engine/`, `typescript/core/`, `typescript/frameworks/`, `csharp/`, `kotlin/`, `php/`, `rust_lang/`, `python/`, `java/`, `go/`, and all 6 `*/libraries/` catalogs). Zero `.rs` files in `crates/` exceed 1,050 LOC.
- [x] **4.1 & 4.2**: Replaced stringly-typed `NodeKind` matches in `ce-analysis` and `ce-intent`; eliminated all 37 non-regex production `.unwrap()`/`.expect()` calls.
- [x] **5.1**: `cargo clippy --workspace --all-targets -- -D warnings` — **0 warnings**.
- [x] **5.2**: `cargo test --workspace --release` — **100% PASS** across all 10 crates.
- [x] **5.3**: `C:\Work\ATS --clear` parity check — **231,199 nodes / 513,477 edges in 13.27s** (bit-for-bit identical to pre-refactoring `v43`; 99.60% nodes / 99.75% edges vs C# `v4`).
- [x] **5.4**: C# `code-explorer` SIG gates (`ce gate check`) — **41/41 PASS, Failed: 0**; Rust self-scan (`ce scan code-explorer-rs --init --clear`) — **16,278 nodes / 44,054 edges in 0.52s**, 0 architectural/God-class/boundary gate violations (`SIG-C-R-001`, `SIG-P-B-*`, `SIG-P-I-001`, `SIG-C-C-001`, `SIG-S-*` all PASS).
