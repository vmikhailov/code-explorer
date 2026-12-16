# Refactoring & Architecture Checklist v3 (`code-explorer-rs`)

**Status:** ✅ Completed (`v2.0.0`–`v2.2.0` — `ce-parsers-shared` / `METHOD_SINK_TABLE` / `canonical_scope_kind` removed in favor of pure-UAST `ce-parser-sdk` + `ce-semantics`, `ce-analysis` & `ce-indexing` hardcodes externalized with `14/14` SIG gates at `0` violations, and all Packet B MCP/CLI parity items including `get_workspace_clusters`, `get_task_context`, `doctor`, `detector`, `configure`, `export`, and `serve` shipped).

> **Verification of Refactoring v2 (verified directly against codebase):**
> - **DONE:** `is_test_file_path` reduced to language-agnostic `is_generic_test_dir`; per-language conventions moved to `LanguageParser::is_test_file`.
> - **DONE:** `classify_call_literal_role` migrated to typed `CallLiteralRole` + `has_word_token` (fixes `.contains("log")` false positives).
> - **DONE:** Naive `.split()` SQL extractor and `is_valid_sql_table_ident` removed; replaced by `ce-parsers-shared/src/sql/`.
> - **DONE:** `LINEAR_SCAN_METHODS` / `FUNCTIONAL_LOOP_METHODS` removed from `ce-uast/src/enricher/scopes.rs`.
> - **DONE:** `KNOWN_VENDORED_JS_LIBRARIES` (dead code) and `AST_QUALIFIERS` (raw strings in `ce-gates`) removed.
> - **DONE:** `emit_external_service_call` refactored onto dedicated RFC 3986 `ce-parsers-shared/src/uri.rs` + `ids::external_service_id` + `Option<String>` return.
> - **DONE:** Layer 3 `string_literal_count` / `string_match_arms` metrics added + `SIG-RS-B-007`, `SIG-RS-C-002`, `SIG-RS-C-003` gates created.
> - **DONE:** Production files `> 1,000 LOC`: **0** (was 5). Production `.unwrap()`: **1** (was 12).
> - **CARRIED OVER TO V3:** `ce-analysis/src/helpers.rs` (`TEST_FRAMEWORK_BY_EXT`, `LIFECYCLE_HELPER_NAMES`, `BUILD_DEV_PACKAGES`), `ce-indexing/src/post_index/*` framework tables (`caches.rs`, `jobs_policies.rs`, `transactions.rs`, `apply_nestjs_global_prefixes`), and the last 1 production `.unwrap()`.

---

## 1. Replace `canonical_scope_kind` & Hardcoded Scope Names with Typed `ScopeKind`

### Current violation (`crates/ce-parsers-shared/src/ast_common.rs:172-245`)
- `canonical_scope_kind(raw: &str)` matches language-specific keywords (`"switch"`, `"match"`, `"if"`, `"defer"`, `"with"`, `"using"`, `"except"`) inside `ce-parsers-shared` instead of receiving a typed enum from language parsers / UAST.
- `emit_scope_node_with_edge` (lines 239–245) then maps canonical kinds back to **arbitrary single-language names**:
  - `"branch"` → `"if"` (even for `switch`/`match`)
  - `"resource"` → `"using"` (even for Python `with` and Go `defer`)
  - `"task_spawn"` → `"goroutine"` (even for Rust `tokio::spawn` and C# `Task.Run`)

### Target architecture
1. Define a typed `ScopeKind` enum (`Branch`, `Loop`, `Try`, `Catch`, `Finally`, `Lock`, `Resource`, `TaskSpawn`, ...) in `ce-ontology` (or re-export from `ce-uast`), with `.as_str()` only at serialization boundaries.
2. Each `LanguageParser` / UAST lowering maps its syntax directly to `ScopeKind` (and optionally passes the real source construct label like `"defer"` / `"with"` / `"tokio::spawn"` as `display_name`).
3. Delete `canonical_scope_kind` and the reverse `"goroutine"` / `"using"` match from `ce-parsers-shared/src/ast_common.rs`.

---

## 2. Remove Cross-Language `METHOD_SINK_TABLE` from `ce-parsers-shared/src/param_catalog.rs`

### Current violation (`crates/ce-parsers-shared/src/param_catalog.rs:11-188`)
- Single flat 145-entry table mixing 6 ecosystems (.NET Dapper/EF/Npgsql/Serilog, JS/TS Prisma/axios/winston/pino, Python SQLAlchemy/subprocess/logging, Go `database/sql`/`net/http`/`os/exec`, Java JDBC/Log4j, PHP `error_log`).
- Causes **cross-language false positives** because `lookup_method_sink` matches `eq_ignore_ascii_case` globally without language scoping:
  - `text(x)` (Python SQLAlchemy) falsely flags arg 0 as `SqlQuery` in TS/C#/Rust/Go.
  - `raw(x)` (JS Knex) falsely flags arg 0 as `SqlQuery` in every language.
  - `spawn(x)` (Node `child_process`) falsely flags Rust `tokio::spawn` / `std::thread::spawn` as `CommandOrScript`.
  - `GetAsync(x)` (.NET `HttpClient`) falsely flags `IDistributedCache.GetAsync(key)` as `UrlOrRoute`.
- Duplicates method signatures already declared in per-language `ExtensionRegistry` rules (`SqlSinkRule`, `OutboundHttpRule`, `MessagingRule`).
- Runs an `O(145)` linear scan (`METHOD_SINK_TABLE.iter().find(...)`) with `eq_ignore_ascii_case` per dot-suffix on every call argument.

### Target architecture
1. Move language-specific sink tables onto `LanguageParser::resolve_parameter_nature(&self, callee: &str, arg_index: u32) -> Option<ParameterNature>` (or derive per-language `FxHashMap<(&'static str, u32), ParameterNature>` in O(1) directly from each language's `ExtensionRegistry` + stdlib sink list).
2. Keep only `ParameterNature` and genuinely language-agnostic `OBJECT_PROP_ROLES` (`sql`, `url`, `uri`, etc.) in `ce-parsers-shared/src/param_catalog.rs`.

---

## 3. Finish Removing Language/Framework Hardcodes from `ce-analysis/src/helpers.rs` (Carried over from V2)

### Current violation (`crates/ce-analysis/src/helpers.rs:76-211`)
- `TEST_FRAMEWORK_BY_EXT` (`cs`, `go`, `py`, `ts`, `tsx`, `js`, `jsx`, `java`, `rs` → `dotnet`/`pytest`/`jest`/`cargo-test`) was merely moved from `if/else` into a `const` slice (bypassing `CallLiteral` gate `SIG-RS-B-007`), leaving language hardcodes inside `ce-analysis`.
- `LIFECYCLE_HELPER_NAMES` mixes Jest (`beforeeach`), MSTest (`classinitialize`), .NET `IDisposable` (`dispose`), and even a repo-specific helper (`runcliasync`).
- `BUILD_DEV_PACKAGES` hardcodes JS/TS packages (`jest`, `vitest`, `ts-jest`, ...) inside `ce-analysis`.

### Target architecture
- Persist `test_framework` (from `ProjectDetector` / `LanguageParser`) on `Project` / `File` nodes during Layer 2/3, and read it in `ce-analysis` instead of guessing from file extension.
- Move per-ecosystem test lifecycle hooks and dev-package lists to each language's `LanguageParser` / `ProjectDetector`.

---

## 4. Decouple Framework Tables from `ce-indexing/src/post_index/` (Carried over from V2)

### Current violations
- `crates/ce-indexing/src/post_index/caches.rs:12-61`: `CACHE_READ_METHODS` / `CACHE_WRITE_METHODS` / `CACHE_INVALIDATE_METHODS` (C# `IMemoryCache`/`IDistributedCache`/`OutputCache`, Redis `setex`/`psetex`, Spring `Cacheable`/`CacheEvict`).
- `crates/ce-indexing/src/post_index/jobs_policies.rs:10-34`: `ANONYMOUS_ATTRS` / `AUTH_ATTRS` (ASP.NET `Authorize`, Spring `PreAuthorize`/`Secured`, NestJS `Roles`).
- `crates/ce-indexing/src/post_index/transactions.rs:10-47`: `EXPLICIT_TX_METHODS` (`BeginTransactionAsync`, Prisma `$transaction`, TypeORM `startTransaction`) and `CONTEXTUAL_TX_RECEIVERS` (`entitymanager`, `datasource`).
- `crates/ce-indexing/src/post_index/mod.rs:24`: `apply_nestjs_global_prefixes` (entirely NestJS-specific pass inside `ce-indexing`).

### Target architecture
- Express cache, auth-policy, transaction, and global-prefix semantics through per-language `DeclarativeExtension` / post-index hook traits so `ce-indexing/src/post_index/` operates purely on semantic tags/edges rather than raw framework names.

---

## 5. Close Remaining Hygiene & Gate Gaps

1. **Remove the last 1 production `.unwrap()`** (check via `rg "\.unwrap\(\)" crates/ --glob "!*test*.rs" --glob "!tests/**"`).
2. **Extend `SIG-RS-C-003` to `Member` (`const`/`static`) string arrays**: ensure moving hardcoded lists from `if/else` into `const FOO: &[&str]` (like `TEST_FRAMEWORK_BY_EXT` or `METHOD_SINK_TABLE`) is also caught by `ce gate check`.

---

## 5.5 Full Output-Contract Parity with C# MCP & CLI (Packet B)

Input schemas (`17/17` MCP tools, `0` schema diffs) and Packet A output contracts (`fetch_code_snippets`, `get_file_outline`, `execute_custom_read_cypher`, `get_taxonomy` / `statusOnly`, `check_semantic_gates listOnly`) are aligned 1-to-1 with C#. Complete the remaining Packet B output-contract parity items:

1. **`get_workspace_clusters` (`ce-analysis` / `ce-server`):** port full Leiden clustering from C# `WorkspaceClusterService` returning identical keys (`boundary_edges`, `clusters`, `coarsened_unit_count`, `elapsed_ms`, `hub_threshold`, `raw_project_count`, `resolution`, `shared_libraries`, `standalone_total_count`, `standalone_units`).
2. **`get_task_context` (`ce-intent`):** align output bundle schema with C# `TaskContextCompiler` (`anchors`, `guardrails`, `inboundCallersAndRoutes`, `outboundSideEffects`, `query`, `readPlan`, `serviceMethods`).
3. **`ce-analysis` report wrappers:** align `get_architecture_map`, `get_project_dependencies`, `find_symbol`, `get_callers`, `analyze_code_impact`, `get_service_contracts`, and `check_semantic_gates` single-gate report (`baselineCount`, `newViolations`, `toleratedViolations`, `matchingViolations`, `coordinate`) with C# compact YAML/text output.
4. **Remaining 4 utility CLI commands:** port `doctor`, `detector`, `configure`, `export` (and WebSocket `serve` mode for VS Code Extension).

---

## 6. Verification Gate

1. `cargo clippy --workspace --all-targets -- -D warnings` (0 warnings).
2. `cargo test --workspace` (100% pass).
3. `ce scan . && ce gate check` in `code-explorer-rs` (`0` failed gates across `SIG-RS-B-001..007` and `SIG-RS-C-001..003`).
