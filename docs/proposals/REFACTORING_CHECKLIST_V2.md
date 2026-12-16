# Refactoring & Architecture Checklist v2 (`code-explorer-rs`)

**Status:** ✅ Completed (`v2.0.0`–`v2.2.0` — verified in `REFACTORING_CHECKLIST_V3.md` and completed with `14/14` zero-debt SIG gates in `v2.2.0`).

> **Baseline status after Refactoring v1:**
> - Raw SQL outside `ce-storage`: **0** (was 71)
> - `rusqlite` isolated exclusively to `ce-storage`
> - `ce-server` decoupled from `ce-parsers-tier1` / `ce-parsers-tier2`
> - God files `> 1,300 LOC`: **0** (was 19, up to 3,746 LOC)
> - Production `.unwrap()` / `.expect()`: **12** (down from 52)
> - All inline `#[cfg(test)]` modules extracted to dedicated test files

This v2 checklist targets the **next architectural layer**: eliminating language/framework hardcodes leaking into shared/core crates (`SIG-P-B-007` Plugin Isolation & Core Zero Domain Hardcodes) and finishing the last few hygiene items.

---

## 1. Eliminate Language-Specific `is_test_file` Hardcodes (Duplicated Across 4 Crates)

### Current violation
Test-file filename conventions (`.spec.ts`, `.stories.`, `_test.go`, `test_*.py`, `tests.cs`, `test.java`, `test.kt`) are hardcoded and duplicated in **4 separate core/shared crates**:
1. `crates/ce-parsers-shared/src/ast_common.rs` (`is_test_file_path`) — also causes cross-language false positives because `file_name.starts_with("test_")` (a Python/pytest convention) marks non-Python production files like `test_runner.rs` or `test_connection.ts` as tests.
2. `crates/ce-indexing/src/post_index/mod.rs:234` (`lower.contains(".test.")`, etc.)
3. `crates/ce-analysis/src/helpers.rs:160` (`ends_with_ascii_ignore_case(p, "tests.cs")`, etc.)
4. `crates/ce-intent/src/context.rs:304` (`lower.contains(".test.")`, etc.)

### Target architecture
1. **Two clean responsibilities:**
   - **Test project / library detection** (`is_test_project`: e.g. `*.Tests.csproj`, Playwright E2E, Rust test harness) → owned by each ecosystem's **Project Detector (Layer 2)**.
   - **Test file detection inside production projects** (`foo_test.go`, `Button.test.tsx`, `src/test/java/*Test.java`, `test_*.py`) → add a method on `LanguageParser`:
     ```rust
     fn is_test_file(&self, rel_path: &str) -> bool {
         is_generic_test_dir(rel_path) // default: generic /tests/, /__tests__/, /spec/, /e2e/
     }
     ```
     Each language parser overrides only its own conventions (`GoParser` → `_test.go`, `PythonParser` → `test_*.py` / `*_test.py`, `TypeScriptParser` → `.spec.` / `.test.` / `.stories.`, `CSharpParser` → `Test.cs` / `Tests.cs`, `JavaParser` / `KotlinParser` → `Test.*` / `Tests.*`, `RustParser` → `_test.rs` / `_tests.rs` / `tests.rs`).
2. **Persist once, read everywhere:**
   - Compute `is_test = owner_project.is_test || language_parser.is_test_file(rel_path)` during Layer 2/3 and store it on `File` / `Function` / `Type` nodes.
   - Delete duplicate filename heuristics from `ce-indexing/src/post_index/mod.rs`, `ce-analysis/src/helpers.rs`, and `ce-intent/src/context.rs`; read the persisted `is_test` graph property instead.
   - Keep only `is_generic_test_dir(rel_path)` (truly language-agnostic directory segments) in `ce-parsers-shared`.

---

## 1.5 Replace Hardcoded `classify_call_literal_role` in `ce-parsers-shared`

### Current violation (`crates/ce-parsers-shared/src/ast_common.rs:69-139`)
- Returns raw stringly-typed `&'static str` (`"Logging"`, `"Assertion"`, `"Exception"`, `"Config"`, `"Routing"`, `"QueryBuilder"`, `"Formatting"`, `"Reflection"`, `"Numeric"`, `"Business"`) instead of a typed enum in `ce-ontology`.
- Hardcodes language- and framework-specific callee names directly inside `ce-parsers-shared`:
  - JS/Jest: `console.`, `tobe`, `toequal`, `tomatch`, `tothrow`, `padstart`, `padend`
  - C#/ASP.NET/FluentAssertions: `should`, `mapget`, `mappost`, `mapput`, `mapdelete`, `mappatch`, `getvariable`
  - Go/C/Java/Rust: `sprintf`, `printf`, `println`
- Uses broad substring checks that produce false positives (`lower_callee.contains("log")` misclassifies `login`, `logout`, `catalog`, `dialog`, `blog` as `"Logging"`).

### Target architecture
1. Define a typed `CallLiteralRole` enum in `ce-ontology` (with `.as_str()` only at serialization boundaries).
2. Move language/framework-specific callee rules onto `LanguageParser::classify_call_literal_role(&self, callee, value, is_numeric) -> Option<CallLiteralRole>` (or data-driven rule tables per language), keeping only minimal, exact-token language-agnostic fallbacks in `ce-parsers-shared` (and replacing `.contains("log")` with token/boundary matching).

---

## 1.6 Replace Naive `.split()` SQL Extractor & `is_valid_sql_table_ident` Keyword Blacklist

### Current violation
- `crates/ce-parsers-shared/src/ast_common.rs:354-490` (`extract_sql_table_ops` + `is_valid_sql_table_ident`): splits raw SQL on whitespace/punctuation and takes the immediately following token after `FROM`/`JOIN`/`INTO`/`UPDATE`/`TABLE`, then patches false positives with an 84-keyword blacklist (`is_valid_sql_table_ident`).
- Strips quotes (`"order"`, `[group]`, `` `check` ``) before calling `is_valid_sql_table_ident`, silently dropping valid quoted table names that collide with SQL keywords.
- Duplicated in `crates/ce-parsers-tier1/src/csharp/attributes.rs:408` (`extract_sql_table_ops`) and called by 8 parsers including `crates/ce-parsers-tier2/src/sql.rs:345` itself.

### Target architecture
1. Port the C# `v1.109.5` multi-dialect SQL tokenizer + state-machine table/CTE extractor (verified against `sqlglot` across 1,274 real SQL files: 94.2% Write / 92.9% Read Recall) into a dedicated module (`ce-parsers-shared/src/sql/` or a standalone `ce-sql` crate).
2. Route both `ce-parsers-tier2/src/sql.rs` and all embedded-SQL call sites (C#, Java, Kotlin, Rust, TS, ColdFusion, Perl, Script) through the real SQL tokenizer/extractor.
3. Delete `extract_sql_table_ops` (both copies in `ast_common.rs` and `csharp/attributes.rs`) and `is_valid_sql_table_ident` completely.

---

## 2. Remove Language/Ecosystem Hardcodes from `ce-indexing/src/scanner/`

### Current violation
- `crates/ce-indexing/src/scanner/filters.rs:93-170` (`should_skip_file_name`): hardcodes language-specific generated/minified suffixes (`.pb.go`, `.pb.gw.go`, `_generated.go`, `.d.ts`, `.min.js`, `.bundle.js`, `_debug.ts`) directly inside `ce-indexing`.
- `crates/ce-indexing/src/scanner/mod.rs:192-242`: hardcodes `is_shell_script_file`, Go-project `.js`/`.ts` exclusion (`owner.language == "go"`), and PHP `composer.json` / `is_project_specific_config_file("php", fname)` directly inside `WorkspaceScanner::scan`.
- `crates/ce-indexing/src/resolver/mod.rs:531`: hardcodes `.py` extension check.

### Target architecture
- Add `fn should_skip_file(&self, file_name: &str) -> bool { false }` to `LanguageParser` so Go owns `.pb.go`/`_generated.go`, TypeScript/JS owns `.d.ts`/`.min.js`/`.bundle.js`, etc.
- Expose project-level config file matching (`is_config_file`) and cross-language exclusion rules through a `ProjectDetector` trait rather than `if owner.language == "go"` / `if is_php_proj` branches inside `WorkspaceScanner`.

---

## 3. Decouple Language Project Detectors from `ce-indexing/src/projects/`

### Current violation
All ecosystem manifest parsers and role classifiers (`package.json`, `nx.json`, `.csproj`, `Cargo.toml`, `go.mod`, `pom.xml`, `composer.json`, `pyproject.toml`, `express` framework checks, `_test.go` heuristics) live inside `crates/ce-indexing/src/projects/` (`mod.rs` is 1,051 LOC + `manifests.rs`, `js_classify.rs`, `heuristics.rs`).

### Target architecture
- Define a `ProjectDetector` trait in `ce-parsers-shared` (mirroring `IProjectParser` in C#):
  - `manifest_file_names(&self) -> &[&str]`
  - `detect_project(&self, ctx: &ProjectDetectContext) -> Option<DetectedProject>`
  - `is_config_file(&self, file_name: &str) -> bool`
- Move each language's manifest & role detector into its corresponding parser module (`ce-parsers-tier1` / `ce-parsers-tier2`) and register them via `ProjectDetectorRegistry` alongside `ParserRegistry`.
- `ce-indexing/src/projects/` shrinks to a generic orchestration & ownership-trie engine (~250–300 LOC) with zero language hardcodes.

---

## 3.5 Eliminate Remaining Language/Framework Hardcodes in `ce-uast`, `post_index`, `ce-analysis`, `ce-gates`

### Current violations
1. **`ce-uast` (must be 100% language-agnostic):**
   - `crates/ce-uast/src/enricher/scopes.rs:46-79`: `LINEAR_SCAN_METHODS` (19 C# LINQ methods: `FirstOrDefault`, `SingleOrDefault`, `Any`, `Where`, `Find`...) and `FUNCTIONAL_LOOP_METHODS` (11 JS/TS methods: `forEach`, `map`, `flatMap`, `filter`, `reduce`, `some`...) hardcoded inside universal UAST enricher.
2. **`ce-indexing/src/post_index/` (framework rules inside generic post-indexer):**
   - `crates/ce-indexing/src/post_index/caches.rs:12-61`: `CACHE_READ_METHODS` / `CACHE_WRITE_METHODS` / `CACHE_INVALIDATE_METHODS` + `enrich_caches` (C# `IMemoryCache`/`IDistributedCache`/`OutputCache`, Redis `setex`/`psetex`, Java Spring `Cacheable`/`CacheEvict`).
   - `crates/ce-indexing/src/post_index/jobs_policies.rs:10-34,223`: `ANONYMOUS_ATTRS` / `AUTH_ATTRS` (ASP.NET, Spring, NestJS) and `detect_job_kind` mixing Hangfire (`BackgroundJob.Enqueue`), `Cron`, and React paths (`.jsx`, `.tsx`, `/components/`, `/hooks/`).
   - `crates/ce-indexing/src/post_index/transactions.rs:10-47`: `EXPLICIT_TX_METHODS` (`BeginTransactionAsync`, Prisma `$transaction`, TypeORM `startTransaction`) and `CONTEXTUAL_TX_RECEIVERS` (`entitymanager`, `datasource`).
   - `crates/ce-indexing/src/post_index/mod.rs:20`: `apply_nestjs_global_prefixes` (entirely NestJS-specific pass inside `ce-indexing`).
3. **`ce-indexing/src/scanner/`:**
   - `crates/ce-indexing/src/scanner/mod.rs:30`: `KNOWN_VENDORED_JS_LIBRARIES` (34 JS libs, marked `#[allow(dead_code)]` — remove dead code or move to JS/TS parser).
4. **`ce-analysis/src/helpers.rs:81-195`:**
   - `BUILD_DEV_PACKAGES` (15 JS packages: `jest`, `vitest`, `ts-jest`...), `is_test_location` (duplicate of `is_test_file_path`), `is_lifecycle_or_helper_name` (Jest/MSTest/IDisposable mix), and `detect_test_framework` (`.cs`, `.go`, `.java`, `.rs` → `cargo-test`).
5. **`ce-gates`:**
   - `crates/ce-gates/src/models.rs:333-370`: `AST_QUALIFIERS` (`:Function:`, `:Class:`, `:Method:`...) hardcoded as raw strings instead of `NodeKind` from `ce-ontology`.
   - `crates/ce-gates/src/engine/template.rs:309-335`: `SOURCE_NODE_NAMES` / `TARGET_NODE_NAMES` / `is_relationship_alias` heuristic variable-name lists.

### Target architecture
- Move language-specific method/attribute classifications to `LanguageParser` / ecosystem plugins (or declarative per-language profiles) so `ce-uast`, `ce-analysis`, and `ce-indexing/post_index` operate on semantic tags/traits rather than raw framework names.
- Replace `AST_QUALIFIERS` in `ce-gates/src/models.rs` with `NodeKind`.

---

## 3.6 Graph-Enforced Anti-Hardcode Gates (`SIG-RS-B-007`, `SIG-RS-C-002`, and Layer 3 Literal Metrics)

Two executable gates are now added to `.codeexplorer/gates/`:
- **`SIG-RS-B-007`** (`Core Zero Language & Framework Hardcodes`) — fails if any core crate (`ce-uast`, `ce-parsers-shared`, `ce-analysis`, `ce-gates`, `ce-indexing/src/{scanner,post_index,resolver}`) passes language extensions or framework tokens as `CallLiteral` arguments.
- **`SIG-RS-C-002`** (`Disallow Hardcoded String Classifier Functions in Core`) — fails if any core function contains `>= 12` distinct non-logging/formatting `CallLiteral` values.

### Engine enhancement for static arrays & `match` tables (enables `SIG-RS-C-003`)
Because `CallLiteral` only captures call-site arguments (and does not see `const FOO: &[&str] = &[...]` or `match ext { ".cs" => ... }`), add two lightweight numeric properties during Layer 3 extraction (zero extra graph nodes):
- `string_literal_count` on `Function` and `Member` (`const` / `static` / `readonly`) nodes.
- `string_match_arms` on `Function` nodes.
Then add `SIG-RS-C-003` checking `coalesce(n.string_literal_count, 0) >= 10 OR coalesce(n.string_match_arms, 0) >= 6` in language-agnostic core crates.

---

## 4. Trim Remaining Files > 1,000 LOC

Only 5 production files still exceed 1,000 LOC; split each into focused submodules (`< 750 LOC`):
1. `crates/ce-parsers-tier1/src/csharp/uast.rs` (1,219 LOC)
2. `crates/ce-parsers-tier1/src/typescript/uast.rs` (1,096 LOC)
3. `crates/ce-indexing/src/projects/mod.rs` (1,051 LOC — largely resolved by Section 3)
4. `crates/ce-indexing/src/resolver/mod.rs` (1,049 LOC)
5. `crates/ce-indexing/src/scanner/mod.rs` (1,020 LOC — largely resolved by Section 2)

---

## 5. Final Type-Safety & Hygiene Pass

### 5.1 Remove the last 12 production `.unwrap()` / `.expect()` calls (outside `LazyLock`)
- Replace remaining `.unwrap()` / `.expect()` calls in production code with `let Some(...)` or `?`, then enforce in root `Cargo.toml`:
  ```toml
  [workspace.lints.clippy]
  unwrap_used = "warn"
  expect_used = "warn"
  ```

### 5.2 Replace remaining stringly-typed `NodeKind` checks outside `ce-ontology`
- `crates/ce-analysis/src/impact.rs` (2 hits)
- `crates/ce-analysis/src/service.rs` (1 hit)
- `crates/ce-server/src/tools.rs` (2 hits)

### 5.3 Post-parity workspace directory unification
- Once C# side-by-side parity testing is complete, unify `.ce` / `.codeexplorer` resolution across `ce-gates/src/repository.rs`, `ce-server/src/workspace.rs`, and `ce-cli/src/main.rs` into one shared `WorkspacePaths` resolver.

---

## 6. Verification Gate

1. `cargo clippy --workspace --all-targets -- -D warnings` (0 warnings).
2. `cargo test --workspace` (100% pass).
3. Differential parity check on `ATS`, `Collinson`, `Molnia`, and `code-explorer` (0 regressions in `nodes`/`edges` counts and 41/41 SIG gates).
