# Changelog

All notable changes to the CodeExplorer project (CLI, MCP Server, and VS Code Extension) are documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [2.6.1] - 2026-12-31

### Fixed
- **Blazor `@inject` & C# Generic DI Service Resolution (`ce-parser-dotnet`, `ce-semantics`, `ce-indexing`) — fixes [#20](https://github.com/vmikhailov/code-explorer/issues/20) & [#21](https://github.com/vmikhailov/code-explorer/issues/21) via [#25](https://github.com/vmikhailov/code-explorer/pull/25) (thanks @peopleworks!)**:
  - Lowered Razor `@inject T Name` directives to property `MemberDeclaration` nodes alongside the existing annotation (matching `[Inject]`), linking calls through injected services inside `@code` blocks (including nested generics such as `IRepo<int, Order>`).
  - Taught C# / Razor local variable inference about `GetRequiredService<T>()`, `GetService<T>()`, `GetRequiredKeyedService<T>()`, and `GetKeyedService<T>()` so `var x = sp.GetRequiredService<T>()` types `x` and resolves downstream calls on `x`.
- **Rust 1.97 Clippy Cleanup (`ce-storage`)**:
  - Removed redundant `drop(push_uniq)` in `graph_grep.rs` (`clippy::drop_non_drop`).

## [2.6.0] - 2026-12-30

### Added
- **Semantic Graph Search (`graph_grep`) & File Cards Index (`ce-storage`, `ce-indexing`, `ce-server`, `ce-cli`)**:
  - Added materialized `file_cards` + contentless `file_keys_fts` index (`--key-index standard|extended`, persisted in `graph.db` and incrementally updated on file edits) enabling sub-10 ms semantic discovery across tables, events, routes, declared symbols, and references with exact `COUNT(*)` / `exhaustive` / `omitted` guarantees.
  - Replaced `find_symbol` with `graph_grep` in `--profile coding` (10 tools, ~1,134 tokens eager schema overhead) and added `graph_grep` to `--profile full` (22 tools) while keeping `find_symbol` callable for backward compatibility.
  - Added compact TSV wire format, `scope` (`production` / `tests` / `all`), `view` (`files` / `symbols`), lazy `ARCH_BADGE` annotations from `.ce/gates/*.yaml`, and `# STATUS: ... exhaustive=... index_fresh=true` headers on `get_callers` and `inspect_data_lineage`.
- **Typed `ParsingOptions` & Settings Precedence (`ce-indexing`, `ce-server`, `ce-http-server`, `ce-cli`)**:
  - Introduced `ParsingOptions` (`KeyIndexMode::Standard | Extended`, `max_layer`, `profile`, etc.) with deterministic precedence (`CLI > .ce/settings.json > existing graph.db metadata > defaults`) via `IndexOptions::from_workspace_settings` and `IndexOptions::for_existing_db`, ensuring incremental refreshes and `ce mcp` auto-watch always preserve the active scan configuration.

### Fixed
- **TypeORM `EntityManager` & Chained `getRepository()` Write Lineage (`ce-indexing`)**:
  - Resolved `EntityManager.<op>(EntityClass, ...)` (`manager.update(WorkspaceEntity, ...)`) and chained `*.getRepository(EntityClass).<op>(...)` calls to Layer 4 `WRITES_TO` / `READS_FROM` table edges.

### Changed
- **Code Hygiene & Shared Parser Helpers (`ce-parser-sdk`, `cypher-sql`, `ce-storage`, `ce-indexing`, `ce-parser-*`) — addresses [#24](https://github.com/vmikhailov/code-explorer/issues/24)**:
  - Removed dead duplicate `ce-indexing/src/passes/clusters/leiden.rs` (~340 LOC), leaving `ce-analysis::leiden` as the single implementation.
  - Consolidated shared C-style comment/string masking, balanced-delimiter utilities, UAST call/string-argument builders, and dotted-identifier call scanning into `ce-parser-sdk::helpers` across 12 language parsers (`hx`, `vala`, `dlang`, `bpmn`, `tcl`, `apex`, `delphi`, `julia`, `r`, `cue`, `moonscript`, `cython`).
  - Collapsed the mirrored `prev_declared` / `target_already_declared` join block in `cypher-sql/src/compiler/compiler.rs` and extracted the shared `node_is_test_sql` helper in `ce-storage/src/call_lineage_queries.rs`.
  - Updated historical v1 links in `docs/proposals/ontology-visualization-and-cypher-intellisense-proposal.md` to reference `ce-ontology`.

## [2.5.11] - 2026-12-28

### Added
- **Live Background File Watcher & Auto-Refreshing Gates in `ce mcp` (`ce-server`, `ce-cli`)**:
  - `ce mcp` now runs an OS-native debounced file watcher (`notify`: `ReadDirectoryChangesW` / `inotify` / `FSEvents`, zero idle CPU, opt-out via `--no-watch`) that automatically tracks the active workspace (including dynamic client roots and sticky workspaces) and incrementally refreshes `.ce/graph.db` on source/manifest edits.
  - `check_semantic_gates` now synchronously runs a serialized incremental refresh before evaluating gates so edits made immediately prior to a gate check are always reflected without requiring a manual `scan_workspace` call first; removed the obsolete *"before checking gates"* instruction from `scan_workspace` tool descriptions.
- **Compact MCP Coding Tool Profile (`ce-server`, `ce-cli`)**:
  - Added `--profile coding|full` (`CE_MCP_PROFILE`, defaulting to `coding`) to `ce mcp`, advertising the 10 core coding/verification tools in `tools/list` (~1,030 tokens vs ~6,109 tokens in `full` — **5.9× lower eager schema overhead**) while keeping all 21 tools callable via `tools/call` for full backward compatibility.
- **Cypher-SQL Schema Property Defaults (`cypher-sql`, `ce-ontology`)**:
  - Added `PropertyDefault` schema support in `cypher-sql` (`CASE WHEN props IS NOT NULL THEN COALESCE(json_extract(...), default) END`) and registered compactly omitted boolean/counter defaults in `ce-ontology`, allowing Cypher queries and starter SIG gates to write `NOT t.is_test`, `c.is_empty`, `r.loop_depth > 0`, etc. directly without `coalesce(...)` wrappers while preserving `NULL` on unmatched `OPTIONAL MATCH` rows.
- **VS Code Extension Improvements (`vscode-extension`)**:
  - Added Cypher TextMate grammar & language configuration (`syntaxes/`, `language-configuration.json`), redesigned `SettingsView` with a unified `ModelPicker` (`modelOptions.ts`), and streamlined `DomainIdentifierView` and `llmBridgeService`.

### Fixed
- **Unresolved Symbol Detection in `callers` and `impact` (`ce-analysis`, `ce-server`, `ce-cli`) — fixes [#22](https://github.com/vmikhailov/code-explorer/issues/22)**:
  - Distinguished non-existent/typo symbols from existing symbols with zero callers/dependents by returning `resolved: false`, `status: symbol_not_found`, omitting `risk_level` (instead of reporting a misleading `risk_level: NONE`), and attaching up to 5 closest symbol `suggestions` from the hybrid/trigram index.
  - CLI `ce callers` and `ce impact` now exit with non-zero exit code `2` when the target symbol is not found while keeping exit code `0` for existing symbols with zero callers.
  - Added tolerant MCP parameter aliases (`target`/`name`/`symbol` in `get_callers`; `symbolName`/`symbol`/`name` in `analyze_code_impact`) and wired the `clear` flag in `handle_scan_workspace`.
- **Workspace & Gate Cleanup (`ce-gates`, `cli`)**:
  - Removed the retired `ce-intent` crate from the Rust workspace and cleaned up starter gate queries to leverage schema property defaults.

## [2.5.10] - 2026-12-25

### Fixed
- **External Receiver Context Scoping & Multi-Language Call-Graph Resolution (`ce-indexing`, `ce-semantics`, `ce-parser-*`)**:
  - Generalized `ResolvedRecvType::External` across all languages using per-file external import tracking (`external_file_imports` from `file_imported_symbols` and external `Package` dependencies), workspace-namespace awareness, and explicit non-workspace type/cast classification (`(ParameterizedType) x`, `List<T>`, `Objects.deepEquals`, `de::Error::custom`, `zmij::Buffer::new()...to_owned()`).
  - Eliminated cross-project stdlib shadowing by blocking `type_impls` dispatch on external or test-only interfaces in production code, preventing known external receivers from hijacking workspace-typed extension methods (`this IRuleBuilderOptions`), and preventing external crate/module chains from falling through to project-wide unique-name lookups.
  - Added Rust `::`-qualified associated-call chaining (`crate::Deserializer::from_str(&s).deserialize_bool()` via `Self` return type), Rust `$ufcs:` self-forwarding fallback on external trait paths, and Rust module `self`/`::` import symbol extraction (`use serde::de::{self, ...}`, `use core::iter`).
  - Added sound declared type-parameter CRTP tracking (`$tdecl:<T>`), lexicon-driven self-returning scope methods (`apply`/`also`/`tap`), Kotlin DSL signature-guided overload disambiguation (`$dsl@pos:`), KMP sibling `actual` resolution, Java/C#/Kotlin/Python UAST call & receiver extraction improvements.
  - Lifted 7-language compiler/runtime call-graph accuracy from **87.6% → 93.8% Macro F1** (**92.6% Micro Recall / 93.5% Micro Precision**, leading all 7 languages: Go 99.0%, Java 97.9%, C# 97.0%, TypeScript 95.2%, Python 94.7%, Kotlin 87.0%, Rust 85.7%) and verified 56/56 repositories in the multi-language benchmark archive with 0 failures and 0 panics.

## [2.5.9] - 2026-12-24

### Fixed
- **Cross-File Symbol Resolution at `--max-layer 3` (`ce-indexing`)**:
  - Uncoupled Layer 3 cross-file symbol resolution (`SymbolResolutionPass` via `run_l3_symbol_resolution_only`) from the `--max-layer 5` gate in both full scans (`pipeline.rs`) and incremental updates (`pipeline/incremental.rs`), with calibrated `ProgressPhase::SymbolResolution` weights (`progress.rs`).
  - `--max-layer 3 --profile arch` (`CodeExplorer Lite`) now resolves cross-file `CALLS`, `IMPORTS`, `INHERITS_FROM`, and `IMPLEMENTS` edges cleanly without leaking Layer 4/5 nodes (lifting 7-language compiler-verified call-graph Macro F1 from 44.8% to 87.6% — matching full L1–L5 mode — while scanning `twenty` to 1.05M edges in 16.4 s).

## [2.5.8] - 2026-12-24

### Added
- **15 New Language & Format Parsers (`ce-parser-*`, `ce-parser-sdk`)**:
  - Added native UAST parsers for **JCL** (`ce-parser-cobol`), **BPMN**, **Haxe** (`.hx`), **Tcl**, **Vala**, and **Velocity** (`.vm`) (`ce-parser-common`), **Assembly**, **CUDA**, and **D** (`ce-parser-cpp`), **Bicep** (`ce-parser-dotnet`), **Delphi DFM** (`ce-parser-enterprise`), **CUE** (`ce-parser-infra`), **MoonScript** (`ce-parser-lua`), **Cython** (`ce-parser-python`), and **Haml** (`ce-parser-ruby`), plus expanded SBT, Bazel, Docker, reverse-proxy, and template extraction.
- **Infrastructure Isolation Pass (`ce-indexing`)**:
  - Added `InfraIsolationPass` (`passes/infra_isolation.rs`) alongside updated ontology/storage schemas and attribution rules to isolate infrastructure-only nodes and IaC trees cleanly from application service topology.

### Fixed
- **Multi-Language Call-Graph Resolution Precision & Recall (`ce-indexing`, `ce-semantics`, `ce-parser-*`)**:
  - **Go**: resolved local receiver variables, method values, and calls nested inside closures (raising compiler-verified call-graph F1 on `gin` from 62.9% to 98.8%).
  - **Rust**: normalized `&mut` / lifetime prefixes on `impl` targets and extracted call expressions inside macro `token_tree` arguments such as `tri!(self.parse_whitespace())` (lifting `serde_json` MIR call-graph F1 from 52.8% to 78.0%).
  - **Kotlin & Java**: added extension-function receiver fields, `companion object` projection (`has_companion_object_projection`), fluent builder `origin_file` pinning, KMP test-directory recognition, and Java 21 unnamed pattern (`_`) switch handling (lifting `kotlinpoet` F1 from 64.5% to 74.4% and `gson` to 94.7%).
  - **C#**: resolved static extension methods with a competing class-method guard (lifting `FluentValidation` Roslyn F1 from 85.9% to 91.2%).
  - **Python**: resolved dot-relative imports (`.ctx`, `.sansio.app`, `from . import cli`), function-local imports, `Instantiates -> CALLS __init__` projection, and `super()` `InheritsFrom` traversal (lifting `flask` runtime-traced F1 from 78.4% to 83.8%).
  - **Receiver & HTTP Precision**: filtered call/index markers and outer dotted-chain types out of `ReceiverTypeIndex` (`ce_bridge.rs`) and stopped fabricating phantom `ExternalService` nodes from bare dynamic `fetch(url)` / `fetch(...args)` expressions.

## [2.5.7] - 2026-12-24

### Added
- **Cross-Command `--project` Scoping (`ce-gates`, `ce-cli`, `ce-server`, `ce-analysis`)**:
  - Added `--project <name>` to `ce gate check`, `ce gate details`, and `ce xray`, as well as MCP `check_semantic_gates` (`projectName` / `projectFilter`) and `run_architecture_xray` (`projectFilter`).
  - Introduced `ce_gates::ProjectViolationScope` and `ce_gates::ViolationScopeFilter` (`filter_gate_result` / `filter_gate_report`) so project/file/symbol/target filters accurately recompute per-gate statuses and aggregate `failed` / `new_violations` counts, while keeping `--offset` / `--limit` pagination strictly at display/serialization time.
  - Projected `XrayGraphSnapshot` (`filter_xray_snapshot_by_project`) cleanly onto the selected project, densely remapping `tables`, `external_services`, `table_accesses`, `external_calls`, and projected node/edge totals.

### Fixed
- **CLI Output, Discovery & Piping (`ce-cli`)**:
  - Fixed `ce dependencies --project <name>` rendering empty `SOURCE` and `TARGET` columns by reading canonical `project`, `dependency`, and `dependency_type` fields in `human_fmt.rs`.
  - Fixed `ce export` failing with an MCP standby error when invoked without `-d .` by auto-resolving `.ce/graph.db` via `resolve_workspace`.
  - Fixed `ce taxonomy` displaying an empty `CONNECTIONS` column by loading full typed relationship signatures from `GraphStore::get_taxonomy()`.
  - Eliminated `BrokenPipe` panics when piping `ce` output (e.g., `| head` or `| Select-Object -First N`) by routing all CLI stdout writers through typed `io::ErrorKind::BrokenPipe` handling.
- **Diagram Scoping, Performance & Cluster Naming (`ce-analysis`, `ce-storage`)**:
  - Scoped `Databases` and `ExternalServices` in `ce map --view c3` and `ce export -t architecture --project <name>` strictly to entities referenced by the filtered project, and suppressed unresolved `{...}` external placeholders.
  - Replaced the unscoped 4-hop full-workspace join in `ce map --view project-map` with an indexed two-step query (`GraphStore::query_scoped_type_edges`), cutting `project-map` latency from >30s hangs to tens of milliseconds.
  - Upgraded `ce export -t bounded-contexts` cluster naming (`synthesize_cluster_label`) to workspace-wide TF-IDF with ubiquitous prefix suppression (`>= 45%` document frequency) so sibling clusters receive distinct, meaningful labels instead of colliding on shared prefixes.
- **SIG Placeholders & Detector Precision (`ce-gates`, `ce-indexing`, `ce-semantics`, `ce-analysis`)**:
  - Fixed unresolved `{s.line}` and `{callee.transitive_loop_depth}` placeholders in `SIG-SCOPE-001` and `SIG-M-R-004` via `start_line` template fallback and default formatting (`{callee.transitive_loop_depth|0}`).
  - Eliminated `SIG-12F-003` (Hardcoded Secrets) false positives on `null` / `false` literals, `process.env.*` / `os.environ` / `import.meta.env.*` expressions, and unquoted member expressions at extraction and propagation time (`extract.rs`, `arg_propagation.rs`, polyglot `[env_access_prefixes]` lexicon).
  - Fixed `ExternalService` false positives like `http://{input}` from `startsWith('http://')` by stripping `scheme://` before checking concrete path segments in `late_binding.rs`.
  - Distinguished client-side browser storage (`BrowserStorage` via `[browser_storage_packages]` such as Dexie/IndexedDB/localForage when no server DB driver is present) from server `Database` nodes in `databases.rs`.
  - Partitioned `ce xray` structural clone and missing-peer-check cohorts by `(language, project_scope)` using persisted `File.language` so functions from unrelated languages and projects are never cross-compared.

## [2.5.6] - 2026-12-22

### Fixed
- **`By Role` Clustering & L5 Query Projection (`ce-http-server`, `ce-indexing`)**:
  - Retained Databases, Topics, and External Services touched by even a single role cluster (e.g., all backend microservices grouped under `Services`) on the `By Role` overview instead of dropping them via the multi-owner threshold, while keeping them collapsed into `Shared Databases` / `Shared Topics` / `External Services` when `>= 2` instances exist.
  - Augmented `By Role` edge resolution (`collect_visible_edges_and_infra`) with L4 role-node IDs (`App`, `Service`, `Worker`, `CliTool`, `Library`) so outgoing and incoming edges attached to role nodes are preserved for standalone projects and expanded cluster members without double-counting.
  - Fixed sub-cluster drill-down and breadcrumb matching by stamping `parent_cluster_id`, `clusterId`, and exact sub-cluster `domain` metadata on expanded members, projecting `subcluster -> hidden subcluster` edges onto visible collapsed parent clusters, and pooling singleton ecosystem stragglers in `build_sub_clusters` so 1-project sub-clusters are never materialized.
  - Fixed `build_l5_topo_edge` categorization so `DEPENDS_ON` edges emit `category: "library"` (instead of `"dependency"`, which rendered as blue `CALLS`), `ServiceCall` emits `"service_call"`, and `IntegratesWith` / `UsesApi` emit `"external"`.
  - Preserved standalone Infrastructure / IaC projects (`terraform`, `terragrunt`, `hcl`, `helm`, `kubernetes`, `docker`) in `By Role` when unclustered.
- **`By Role` Cluster Collapse & Visibility Guards (`vscode-extension`)**:
  - Updated `handleCollapseCluster` in `App.tsx` to also collapse child sub-clusters delimited with `:` (`${cleanId}:`).
  - Prevented per-leaf heuristics (`hideSingleConnectionDbs`, `hidePrivateLibs`, `hideFoundationLibs`) in `DomainArchitectureView.tsx` from hiding collapsed cluster nodes (`Shared Databases`, `Shared Libraries`).

## [2.5.5] - 2026-12-22

### Added
- **Import-Driven Ancestor Dependency Inheritance (`ce-indexing`)**:
  - Extended `SymbolResolutionPass` with language-agnostic ancestor walk-up over Layer 2 `Project -[:CONTAINS]-> Project` hierarchies so nested sub-projects with hoisted manifests inherit only the ancestor `Package` and workspace `Project` dependencies their source files actually import (`is_workspace_inherited: true`, preserving `version` and `scope` and tagging test-file imports as `scope: "test"`).
- **Frontend Application Entrypoint Signals (`ce-semantics`, `ce-parser-js`, `ce-indexing`)**:
  - Added `EntryPointRole::FrontendApp` (`react_root`, `vue_root`, `angular_bootstrap`, `frontend_mount`, `vite_config`) to the semantic lexicon and typed bridge, fixing `angular_bootstrap` misattribution as `ServiceBootstrap`.
  - Distinguished Vite app configs (`vite_config`, `framework: "vite"`) from Vite library mode (`lib:` / `build.lib` / `vite-plugin-dts`) and non-Vite `defineConfig` configs (`vitest.config.*`, `eslint.config.*`), which stay `build_config`.
  - Detected frontend bundler CLI scripts (`vite`, `next`, `nuxt`, `astro`, `react-scripts`, `webpack-dev-server`, `svelte-kit`, `expo`, `ng`) in `package.json` `scripts` when local dependencies are hoisted to an ancestor workspace.

### Fixed
- **L4 `App` Role Attribution (`ce-indexing`, `ce-parser-js`, `ce-http-server`)**:
  - Moved final `App` vs `Library` / `Service` / `CliTool` attribution to Layer 4 `AttributionPass` combining manifest hints, inherited/direct frontend packages, `EntryPointRole::FrontendApp` entrypoints, and incoming dependency counts—correctly attributing hoisted nested frontend sub-apps and frontend shell apps that also expose helper `bin` scripts as `App` (`UiPresentation`) without misclassifying UI libraries or backend services.
- **Webview Outline Control Icons (`vscode-extension`)**:
  - Completed migration of toolbar, header, and view control icons across webview panels (`C1SystemContextView`, `BoundedContextMapView`, `MermaidDiagramView`, `DomainIdentifierView`, `SettingsView`, `Icons.tsx`) to consistent monochrome outline SVG icons.

## [2.5.4] - 2026-12-22

### Added
- **Smart Grouping in Visibility Inspector (`vscode-extension`)**:
  - Added multi-key automatic node grouping (`smartGrouping.ts`) by `Name Prefix / Namespace`, `Directory / Repository`, domain, and structural attributes with configurable depth, bucket previews, and one-click group collapse across `DomainArchitectureView` and `UniversalGraphMap`.
- **Plain Terraform & OpenTofu Subtree Aggregation (`ce-indexing`)**:
  - Added Layer 2 structural subtree aggregation (`pipeline/terraform_tree.rs`) that collapses cohesive nested plain Terraform / OpenTofu directories under a shared root `:Project` while preserving all Layer 3–5 files, cloud resources, module dependencies, and externally referenced module catalogs.

### Improved & Fixed
- **Clustering, Evidence & Indexing Passes (`ce-http-server`, `ce-indexing`, `ce-semantics`, `ce-analysis`)**:
  - Refined L5 cluster projection, evidence lookup, Docker/infra hooks, messaging/CQRS/route-prefix/database attribution passes, and strict language-isolation boundaries in `ce-indexing`.
- **VS Code UI, Icons & Status Polish (`vscode-extension`, `ce-ontology`)**:
  - Updated ontology icons (`Scope` → `bracket`, `Transaction` → `shield`), synchronized entity badges and icon registry, polished status bar & workspace progress coordinator, and refined concentric/orbit layout and inspector panels.

## [2.5.3] - 2026-12-21

### Added
- **Streamlined Concentric Auto-Layout with `Air` & `Gap` Toolbar Controls (`vscode-extension`)**:
  - Replaced five competing manual geometry/typography sliders (`Node Air`, `Orbit Distance`, `Min Distance on Orbit`, `Base Icon Size`, `Font Size`) in Settings with two compact toolbar sliders (**`Air`** and **`Gap`**) plus **Display Density** presets (`Compact`, `Balanced`, `Airy`) inside Settings (`DomainSettingsPanel.tsx`).
  - Added deterministic **Orbit 0 2-opt circular ordering** (`optimizeOrbit0Order`), **edge-density-aware radial corridors**, **label-safe arc clearance**, **automatic sparse orbit merging** (`compactSparseOrbits`, merging adjacent orbits with `<= 10` combined nodes), and viewport-solved on-screen legibility (`computeAutoLayoutSizing`).
  - Added **geometric orbit-centered Fit** (`computeConcentricOrbitFit`) centering `(0, 0)` and framing every concentric orbit ring rather than node center-of-mass, triggered automatically after drilling into clusters, navigating breadcrumbs, or toggling `Show Externals`.
- **Domain Edge Breakdown & Inline Lazy Evidence (`ce-http-server`, `vscode-extension`)**:
  - Emitted `bundled_items_json` and canonical `count` / `call_count` / `label` / `category` properties on rolled-up domain edges in `cluster_projector.rs`, and rendered concrete `source → target` service connections with inline lazy-loaded code evidence inside `Connection Details` (`DeclarativeInspector.tsx`, `DomainInspector.tsx`).

### Fixed
- **Ontology Map Layout & Sidebar Workspace Title (`vscode-extension`)**:
  - Removed the leftover `390px` right-hand grid column from `.ontology-body-split` so Ontology Map fills 100% of the canvas width, and updated tree-view descriptions from `4-layer` to `5-layer`.
  - Updated the CodeExplorer sidebar view to display the active workspace/folder name (`CodeExplorer: <Workspace>`) dynamically instead of repeating `CodeExplorer: CodeExplorer Graph`.

## [2.5.2] - 2026-12-21

### Added
- **Homogeneous Infrastructure Grouping & Private Domain Encapsulation (`ce-http-server`)**:
  - Automatically encapsulated single-domain (or `.ce/domains.json`-pinned via `databases`/`topics`/`caches`/`externals`) infrastructure inside its owning domain on the overview (`private_db_count`, `private_topic_count`, `private_external_count`), revealing it as first-class internal domain members (`is_private_infra = "true"`) upon drill-down.
  - Grouped multi-domain shared infrastructure (`>= 2` items of the same kind, leaving singletons unwrapped) into homogeneous top-level clusters (`Shared Databases`, `Shared Topics`, `Shared Caches`, `External Services`, `Shared Libraries`) while emitting touched shared resources concretely whenever a domain is expanded.
- **Multi-Level Breadcrumb Navigation & `Show Externals` Boundary Toggle (`vscode-extension`)**:
  - Added a dedicated compact breadcrumb bar below the Architecture Map header (`All › Domain / Shared * › Sub-cluster › Service`) with one-click ancestor jump, `← Back` / `Esc` step-back, automatic collapse of temporarily expanded groups, and `1-hop` / `2-hop` depth controls in service focus mode (`navBreadcrumbs.ts`).
  - Added a **`Show Externals`** checkbox (default `OFF`, persisted across navigation in-session) with live `(+N ext)` neighbor badge that toggles 1-hop external portals (concrete shared databases, topics, external APIs, and neighboring domains) rendered with dimmed dashed boundary styling (`.external-portal` / `.external-portal-edge`).
  - Preserved semantic icons and colors (`Database`, `Topic`, `Cache`, `ExternalService`, `Library`) on collapsed `SharedInfra` hexagon cluster nodes.

## [2.5.1] - 2026-12-21

### Added
- **Android AIDL Parser & Expanded File/Manifest Coverage (`ce-parser-*`, 91 File / 46 Project Parsers)**:
  - Added pure-UAST Android `.aidl` IPC contract parser (`ce-parser-jvm`, emitting `NamespaceDeclaration`, `ImportDeclaration`, `TypeDeclaration`, and IPC `FunctionDeclaration` nodes).
  - Expanded extension and manifest support across SQL dialects (`.psql`, `.tps`, `.tpb`, `.sqm` SQLDelight, `.surql` SurrealQL), Bazel/Starlark (`.bzlmod`), Fish Shell (`.fish` with dedicated `lower_fish` UAST lowering), MSBuild (`*.sqlproj`, `*.proj` Traversal aggregators as `PropertySheetDeclaration`), SBT (`*.sbt` with `plugins.sbt`/`version.sbt` as `PropertySheetDeclaration`), and HTML templates (`.liquid`, `.tera`, `.mako`, `.eex`, `.heex`, `.leex`, `.eta`).
- **3-Way Clustering (`off | role | domain`), Server-Side Type Grouping & Domain Editor Tree (`ce-http-server`, `vscode-extension`)**:
  - Added `ClusterMode` (`off`, `role`, `domain`) projection from `.ce/domains.json` with server-side type visibility & category grouping (`apply_type_visibility_and_grouping`) applied prior to graph size guards, transitive hidden-topic edge contraction, and hierarchical domain editing (`domainEditorTree.ts`, `DomainIdentifierView`).
  - Added readable terminal formatting (`human_fmt.rs`) for CLI inspection commands alongside `--json` output and doubled default webview graph limits (`300` nodes / `3000` edges).

### Fixed
- **JS/TS ORM Dialect Extraction & Database Plausibility (`ce-semantics`, `ce-indexing`)**:
  - Extracted concrete SQL database engines (`PostgreSQL`, `MySQL`, `SqlServer`, `SQLite`, `Oracle`) directly from JS/TS ORM config literals (`dialect:` for Sequelize/`@nestjs/sequelize`, `type:` for TypeORM/`@nestjs/typeorm`/MikroORM, `client:` for Knex).
  - Prevented non-imported SQL driver `SqlSinkRule`s with empty `receiver_hints` and no SQL literal from hijacking unrelated `.query()`/`.execute()` calls (such as TypeORM `QueryBuilder.execute()`).
  - Prioritized explicit ORM-config databases and file-imported SQL drivers over manifest dependency ordering in `DatabasesPass`, and stopped synthesizing phantom `via: "package"` databases for unused manifest dependencies (e.g. template-copied `mysql` next to `pg` or services with zero SQL code/imports).
- **Parser `ScanIssue` Elimination Across 955-Repo Archive Audit (`ce-parser-dotnet`, `ce-parser-js`, `ce-parser-sdk`, `ce-indexing`)**:
  - Spliced multi-block T4 `<#+ ... #>` class-feature blocks into a single line-preserving C# buffer, extended Razor `@code` inline markup sanitization (`@if`/`@foreach`/`@switch` and bare `@Expr` lines), and suppressed false-positive `unsafe` C# `*p++` / `*p--` pointer syntax errors via verification-backed re-parsing.
  - Skipped Qt Linguist `.ts` XML files and elFinder `*.html.js` snippets, routed `@flow`-annotated `.js`/`.jsx` files to TSX, suppressed upstream `tree-sitter-typescript` grammar quirks (`<!--` in strings/templates, `String.raw`, NUL bytes, ES2025 `import ... with`, contextual `accessor(` methods), and broadened unexpanded template guards (`package {{`, Handlebars `{{#...}}`, `%%PLACEHOLDER%%`).
  - Switched Layer 3–4 file scheduling to a hybrid `>= 128 KiB` LPT + `rel_path` locality sort to reduce cold-disk seek stalls on large repositories.
- **Domain Cluster Zoom & Expand Actions (`ce-http-server`, `vscode-extension`)**:
  - Standardized domain cluster properties (`is_cluster`, `cluster_id`, `parent_cluster_id`, `member_count`, `members_preview_json`, `private_*_count`) and fixed cluster ID resolution so both **`Zoom Into Group`** (drill-down) and **`Expand on Map`** (in-place expand) work reliably for Domain and Role clusters.

## [2.5.0] - 2026-12-20

### Added
- **Business Domain Identification & Live Domain Governance (`vscode-extension`, `ce-http-server`, `ce-ontology`)**:
  - Added AI-assisted business domain discovery (`CodeExplorer: Identify Business Domains (AI)` / `DomainIdentifierView`), multi-provider LLM model effort grouping (`LlmBridgeService`), `.ce/domains.json` team persistence, and interactive domain/bounded-context mutations over REST & WebSocket.
  - Added `WorkspaceProgressCoordinator` unifying indexing, migration, and domain-analysis progress across the VS Code status bar, tree view, and graph panels.
- **Zero-Config Graph Architecture X-Ray Engine (`ce xray` / `ce-analysis`, `ce-storage`, `ce-cli`)**:
  - Added `ce xray` (alias `discover`) over a flat CSR snapshot (`GraphStore::load_xray_snapshot`), automatically uncovering 97.5%+ asymmetric layer laws with ready-to-save `SIG-XRAY-*` gates, iterative Tarjan SCC tangles with greedy Minimum Feedback Arc Set & single-edge surgical cuts, Leiden topological folder impostors & pass-through facade tunnels, multi-hop (`2..=6`) loop/lock I/O hazards, SQL co-mutation split-brain anomalies, deviant empty-catch call sites, and 2-round Weisfeiler-Leman structural AST clones.
- **Automatic In-Place SQLite `graph.db` Schema Migration (`ce-storage`)**:
  - Added exclusive-locked in-place schema and JSONB enum upgrades (`v1..v8` -> `v9`) on `GraphStore::open`, `open_read_only`, and incremental `IndexedGraphWriter` loads so existing workspace databases upgrade transparently without rescanning from scratch.

### Fixed
- **Cross-Package PSR-4 Namespace Resolution, SQL & Windows Debug Stack Hygiene (`ce-indexing`, `ce-semantics`, `ce-cli`, `ce-http-server`)**:
  - Resolved multi-segment backslash PSR-4 namespace imports (`use Foo\Bar\Baz;`) deterministically across sibling monorepo manifests so undeclared cross-package dependencies and calls surface in `File -[:DEPENDS_ON]-> File` and Pass 2 symbol resolution.
  - Excluded L2 workspace aggregators from architecture projections, prevented HTTP `request.query(...)` getters from classifying bare parameter keys as SQL tables, required ANSI `(` / `;` boundaries after SQL `CALL` so English prose (`"Call to undefined method..."`) never emits phantom `Procedure` nodes, and boxed large `clap` subcommand structs inside the 32 MB `ce-main` thread to prevent 1 MB Windows debug-build stack overflows.

## [2.4.4] - 2026-12-19

### Fixed
- **Local Type Resolution & File-Scoped Rule Activation (`ce-semantics`)**:
  - Fixed `ExtensionRegistry::apply` passing project-wide `active` into `file_active`, eliminating cross-file false-positive rule leakage across unrelated libraries.
  - Added `DeclarativeExtension::receiver_types`, `LocalTypeEnv` (`var_bindings` capture on untyped fields, `self.x = Foo(...)` assignments, PascalCase constructors, and static factories), transparent wrapper unwrapping (`[transparent_type_wrappers]`), and `[non_datastore_receiver_types]` hard-rejection so library rules fire on matching client types (including under DI / `global using`) rather than generic variable names.
- **Per-Service Cloud SDK Extensions & Catalog Hygiene (`ce-semantics`)**:
  - Split catch-all AWS, Azure, and Google Cloud SDK mega-bundles into dedicated per-service extensions with explicit `receiver_types` across C#/.NET, Go, TypeScript/JS, and Python (adding `azure-table-dotnet`, `azure-queue-dotnet`, `aws-ses-dotnet`, and per-service `google.cloud.*` / `azure.*` Python extensions), removed bare `"client"` hints from DynamoDB/cloud `Query`/`Scan` rules in PHP/Rust/Python, and enforced these invariants in `tests/semantics_catalogs.rs`.
- **Database, Cache, Topic & ExternalService Plausibility (`ce-indexing`, `ce-semantics`)**:
  - Deduplicated databases by `(project, engine)` and consolidated synthetic `{Engine}.{Project}` databases across `DEPENDS_ON`-connected components while preserving isolated per-microservice databases; excluded pure Redis caching packages (`*Caching*`) from `:Database` inference; added `UseNpgsql` and `UseMySql` EF Core provider rules; and added `NHibernate/Linq2Db`, `linq2db`, `mybatis`, `exposed`, `jdbi`, `peewee` to `[generic_orm_db_names]`.
  - Canonicalized `Cache` node names (`DistributedCache`, `HybridCache`, `MemoryCache`, `Redis`, `Memcached`) instead of raw local variable names (`_cache`, `_memoryCache`) and unified `memory-distributed-cache` into `MemoryCache`.
  - Filtered generic type parameters (`object?`, `TRequest`) from `Topic`/`Message` nodes, removed Quartz scheduler jobs from `Topic`, pruned passive-config-only raw HTTP URLs (`appsettings*.json`, `.env`) from `ExternalService` and inter-service call rollups, and rejected dotted PascalCase property chains on non-gRPC targets.
  - Updated `apply_outbound_http_rules` and `LateBindingPass` so fixed SaaS/Cloud/LLM SDK calls (`stripe:api`, `aws:lambda`, `gcp:kms`, `llm:*`) emit concrete `ExternalService` nodes preserving their `provider:service` name instead of parsing entity IDs into `ArbitraryInternetResource` or truncating names to bare `api`.
- **T-SQL, Manifest, Kubernetes & Discovery Precision (`ce-semantics/sql`, `ce-parser-js`, `ce-parser-jvm`, `ce-parser-infra`)**:
  - Added `SqlTokenKind::Fetch`, cursor declaration tracking (`DECLARE <name> CURSOR`), `FETCH ... FROM <cursor>` skipping, and T-SQL `UPDATE [alias] ... FROM <RealTable> [AS] <alias>` alias resolution so cursors and update aliases no longer emit phantom `Table` nodes.
  - Classified asset/template-build-only `package.json` packages as `Library`, recognized Spring Cloud server starters (`spring-cloud-config-server`, `spring-cloud-starter-netflix-eureka-server`, `spring-boot-admin-starter-server`) as `Service` in Maven, filtered unresolved `helm_expr` placeholders in Kubernetes manifests, and added `.semgrep` to `[default_ignore_dirs]`.
- **Symbol Resolution Performance & TypeScript ESM Imports (`ce-indexing`, `ce-semantics/js`)**:
  - Replaced repeated linear scans with `O(1)` scoped lookup maps and early exits across `SymbolResolutionPass` (7.2x faster `pass2b_calls`).
  - Added TypeScript ESM `.js`/`.jsx`/`.mjs`/`.cjs` → `.ts`/`.tsx`/`.mts`/`.cts` source resolution, `@/`/`~/`/`#/` path-alias stripping, and Node.js built-in module guards in `ce-semantics/src/js/profiles.rs` so stdlib imports never fuzzy-match workspace files.

## [2.4.3] - 2026-12-19

### Fixed
- **Honest L2 Manifest Parsers & Workspace Resolution (`ce-parser-go`, `ce-parser-rust`, `ce-parser-haskell`, `ce-parser-dotnet`, `ce-parser-jvm`, `ce-parser-js`, `ce-parser-php`, `ce-indexing`)**:
  - Updated `gomod.rs` to distinguish `// indirect` transitive dependencies (`DependencyScope::Optional`) from direct dependencies, added Go web/gRPC server packages to `GO_SEMANTIC_PROFILE.web_service_packages`, stripped `/v2`/`/v3` module suffixes, and ignored `optional`/`peer` scopes during role and DB-engine inference (`AttributionPass`, `DatabasesPass`).
  - Updated `cargo.rs` to ignore `optional = true` dependencies and respect `[workspace] exclude`, kept library crates without `[[bin]]` from promoting to `Service`/`Worker`, added Rust `web_service_packages`, and stopped emitting `EntryPoint` for build/test scripts (`build.rs`, `setup.py`, `conftest.py`).
  - Updated `composer.rs` to gate web-framework hints on `Runtime` dependencies (ignoring `require-dev`) and respect explicit Composer library types (`library`, `symfony-bundle`, `drupal-module`, `wordpress-plugin`, etc.); updated `package_json.rs` to recognize npm `directories.bin` CLIs, distinguish library watch/release scripts and `publishConfig`/`peerDependencies` packages from apps, and preserve hybrid root apps alongside `pnpm-workspace.yaml`.
  - Updated `gradle.rs` for Android convention plugins and Ktor catalog plugins (`libs.plugins.ktor`, `ktorLibs.server`), fixed multi-level Maven workspace hierarchies, updated `cabal.rs` (`executable` + web dep) and `csproj.rs` (`<PackAsTool>true</PackAsTool>`), and resolved same-directory `.sln` vs `.csproj`/`.vbproj` ID collisions in `project_resolver.rs`.
  - Added typed `ManifestDependency.is_dev_or_test` in `project_resolver.rs` so `dev`/`test` dependencies stay in the graph as `Package` nodes without contaminating Layer 4 production rule activation or self-implementation checks on non-test projects.
- **Self-Implementation Suppression, Cache/CQRS Precision & Attribution (`ce-indexing`, `ce-semantics`)**:
  - Added `produced_packages` + same-engine/same-broker self-implementation suppression (`SemanticContext::is_self_implemented` / `is_suppressed_by_self_impl`) so libraries implementing a DB driver, broker client, or cache client (e.g., `spring-data-redis`, `nats.java`) do not self-trigger sibling driver rules for the same engine/broker.
  - Upgraded `CachesPass` with receiver type & `initializer_preview` resolution, `@Cacheable`/`@CachePut`/`@CacheEvict`/`[ResponseCache]` wiring, Caffeine methods, cache-library producer precedence, and externalized `[cache_dependency_packages]` (removing Python stdlib `lru_cache`).
  - Fixed `CqrsPass::prune_test_only_topics_and_messages` so structural `Contains` edges no longer block pruning of test/sample `Message` nodes, filtered CQRS marker interface definitions (`INotification`, `IRequest`, etc.), propagated hosted workspace `Job` modules onto deployable `Service`/`App` hosts, and added Android WorkManager to `KOTLIN_SEMANTIC_PROFILE`.
- **Strict Protocol, Cloud & Declarative Infra Extractors (`ce-parser-sdk`, `ce-parser-infra`, `ce-semantics`, `ce-parser-abap`)**:
  - Hardened C#/Go gRPC extractors with positive gRPC proof and import guards; required EF Core extension activation for context-receiver `EntitySetRule` heuristics; split Python's bundled ORM/DuckDB extensions and required ORM imports before bare `Base`/`Document` matching; filtered `.NET` generic type params (`TKey`/`TValue`) and VB.NET `.designer.vb` URL literals; split Kotlin short REST annotations (`@Delete`, etc.) to require framework imports; scoped Java Axon receivers; and hardened ABAP OpenSQL against internal-table statements.
  - Added `FileParser::matches_content` (`KubernetesParser`) to sniff Kubernetes YAML manifests outside `k8s/` folders, externalized `[container_image_infra]` in `cloud_catalog.txt` for Kubernetes workloads, mapped CloudFormation ElastiCache to `Cache` and cloud object-storage/secrets (`AWS S3`, `Azure Blob`, `GCS`, `django-storages`, `firebase-messaging-kotlin`) to `CloudResource`, and suppressed `wrangler.*` / `serverless.yml` / CloudFormation in test/docs/example directories.
  - Removed in-process `wordpress-hooks` messaging rule and added `wordpress-wpdb` DB support; preserved E2E tests while filtering inline unit tests (`fp.is_test`) and Rust `#[cfg(all(test, ...))]` modules.
- **ArgPropagation, HTTP Rule Isolation & Database/Table Hygiene (`ce-indexing`, `ce-semantics`)**:
  - Stopped `ArgPropagationPass` from fabricating phantom `Table` nodes out of arbitrary non-SQL expressions passed to `query`/`sql` parameters, restricting new table creation to SQL strings, known tables, `QueryBuilder` literals, or externalized `[table_parameter_tokens]` string literals.
  - Stopped receiver-scoped `OutboundHttpRule` builder methods from leaking into `http_client_methods`; excluded externalized `[static_asset_extensions]` from SPA relative URL rebinding; scoped `is_e2e_browser_test_node` while pruning `docs/`/`examples/`/`scripts/` external services.
  - Updated `prune_test_only_databases` to inspect real code/config callers (`UsesDb | QueriesDb | Configures`), rejected empty-projection `SELECT FROM` and Oracle/MSSQL catalog views, protected JVM/Android reverse-DNS packages across all `src/<sourceSet>/(java|kotlin|groovy|scala)/` roots, and expanded `PathScopeLexicon` (`test-utils`, `itests`, `sample-*`, `*-samples`, etc.).
- **320-Repository Blind Audit Verification (Sets 1–4, 0 Failures, 14/14 SIG Gates Pass)**:
  - Verified across 320 blind-audited repositories spanning 4 disjoint sets (Set 1: 100 repos, Set 2: 100 repos, Set 3: 60 repos, Set 4: 60 unseen repos): out-of-sample Set 2 improved `Service` F1 `0.61 -> 0.73`, `Database` F1 `0.61 -> 0.72` (100% recall), `Table` F1 `0.72 -> 0.79` (100% recall), `Cache` F1 `0.51 -> 0.62`, `MessageBus` F1 `0.55 -> 0.61`, and cut `TestSuite -> Service` errors `-85%`; unseen Set 4 achieved `100%` recall on `Database`, `Table` (97% entity recall), `ExternalService`, and `Endpoint`, with `Package` F1 `0.95` across all sets.

## [2.4.2] - 2026-12-18

### Fixed
- **Manifest-First Project Role & Test/Sample Classification (`ce-indexing`, `ce-semantics`, `ce-parser-dotnet`)**:
  - Added lexicon-driven test/benchmark/sample/docs path & project classifiers (`PathScopeLexicon` in `semantic_lexicon.txt`) so test suites (`__tests__`, `testFixtures`, `tests_cfg`, `testdata`, `*-testsuite`, `BenchmarkDotNet`, `com.android.test`) and example/docs/playground/config subprojects are no longer promoted into production `Service`, `App`, `CliTool`, or `Worker` workloads (`TestSuite` accuracy jumped `20.3% -> 71.3%` across 100 blind-audited repos; `TestSuite -> Service` dropped `76 -> 26` and `TestSuite -> Worker` dropped `9 -> 0`).
  - Stopped `AttributionPass` from promoting manifest-declared `Library` projects to `Service` or `Worker` without an executable entrypoint or service bootstrap, ignored test/docs/example `EntryPoint` nodes and `dev`/`test` dependency scopes, kept Cargo `[lib]`-only crates (`ecosystem == "rust"`) strictly as `Library`, excluded Android `DeepLink` endpoints from HTTP server attribution, and recognized legacy ASP.NET Framework `ProjectTypeGuids` (`349c5851-65df-11da-9384-00065b846f21`) in `csproj.rs`.
- **Cache Precision (`CachesPass`)**:
  - Required both an explicit cache dependency in the owning project and an explicit memory-cache receiver (`IMemoryCache`, `MemoryCache`, `Caffeine`, `MokaCache`, `Ehcache`, `CacheManager`, `HybridCache`) before emitting `CacheEngineKind::Memory`, eliminating bare `*cache*.get/set` variable false positives (`Cache` repo FPs dropped `45 -> 17`, with `NodeKind::Cache`-only FPs down `-96%`).
- **Database & Table Hygiene (`DatabasesPass`, `ce-semantics/sql`)**:
  - Stopped synthesizing phantom `Database.<proj>` nodes from bare regex `Query` hits without surviving non-test `Table` activity and stopped synthesizing `{Engine}.{proj}` databases purely from manifest driver packages on standalone `Library` projects with zero SQL/table activity; canonicalized engine aliases (`postgres`/`PostgreSQL`, `sqlite`/`sqlite3`, `mssql`/`SQL Server`, `mongo`/`MongoDB`, `mysql`/`mariadb`) and generic ORM placeholders (`diesel-db`, `pooled-db`, `jdbc-db`, `sea-orm-db`, `jpa-db`, `jdbi-db`, `go-datastore`), and pruned test-named (`*_test`) and test/docs/example-only `Database` nodes.
  - Added Oracle/SQL catalog views (`USER_TABLES`, `ALL_CONSTRAINTS`, `DBA_*`, etc.) and SQL trigger keywords (`OF`, `OLD`, `NEW`), rejected template/expression table names (`{`, `}`, `$`, `%`, `:`, JS member chains), pruned `down.sql` rollback-only and test/docs/example-only tables (`TEST_FIXTURE_OR_SAMPLE` dropped `364 -> 2`, `SQL_KEYWORD_OR_GARBAGE` dropped `77 -> 7`), and canonically merged duplicate migration tables.
- **External Service, Endpoint & Messaging Hygiene (`LateBindingPass`, `RoutePrefixesPass`, `CqrsPass`, `JobsPoliciesPass`, `jvm/hooks.rs`, `kotlin_catalog.rs`)**:
  - Removed Kotlin Coroutines `Flow`/`Channel` (`coroutines-channel`) from distributed message-broker rules, stopped emitting Android OS `<intent-filter>` broadcast actions as REST `Endpoint` nodes, rejected `%...%` template topics, and pruned MIME-type false routes (`/text/html`, `/application/json`, etc.) and test/docs/example-only `Endpoint`, `Topic`, `Message`, and `Job` nodes (plus primitive/generic type-name messages).
  - Rejected code-expression characters (`(`, `)`, `` ` ``, `{`, `}`, `?`, `;`) in `ExternalService` hosts and SPA templates, added HTTP client library names (`okhttp`, `reqwest`, `ureq`, `java-httpclient`, `axios`, `httpx`, `hyper`, `rest-template`, etc.) and proxy headers (`True-Client-IP`, `X-Forwarded-For`) to `non_service_hosts`, skipped `ArbitraryInternetResource` rebinding for `Library` callers, and pruned unbound leading-`/` relative paths, private/local dev hosts (`192.168.*`, `10.*`, `*.test`, `*.example`, `*.local`), and test/passive metadata-only (`*.gradle`, `gradle.properties`, `*.sh`, `*.http`, `docs/`, `scripts/`) external services.

## [2.4.1] - 2026-12-18

### Fixed
- **False Inter-Service Calls from Passive Configuration Files (`ce-indexing`)**:
  - Updated `LateBindingPass` (`is_passive_config_file_caller` backed by `KnownUnparsedExtensions::is_config_ext`) so URLs declared in passive configuration files (`appsettings*.json`, `*.yaml`, `*.toml`, `*.config`, `*.env`, `*.properties`) do not synthesize `Project -> Project` `SERVICE_CALL` edges without an executable caller in code (preserving API gateway manifests such as `ocelot.*` and `yarp.*`). Eliminates false service-to-service fan-out when shared base-URI blocks are duplicated across microservice configs.
- **Database & Cache Classification Hygiene (`ce-semantics`)**:
  - Updated `apply_data_store_rules` so `db_engine = "Cache"` rules emit canonical `NodeKind::Cache` (`cache:<name>`) + `ReadsCache`/`WritesCache`/`InvalidatesCache` edges instead of `NodeKind::Database` + `UsesDb`.
  - Filtered non-database connection strings (Azure Storage / Azurite `UseDevelopmentStorage=true`, `DefaultEndpointsProtocol=`, `AccountKey=`; message brokers `amqp://`, `Endpoint=sb://`, `EventBus`, `ServiceBus`, `NotificationHub`) and structureless placeholder values (`"SECRET"`, `"TODO"`) out of `Database` / `SqlServer` inference in `build_db_config_node` and `.NET` config extraction.
  - Mapped shell DB CLI tools (`sqlcmd`, `psql`, `mysql`, `sqlite3`, `bq`) in `common_hooks.rs` to their canonical database engine names (`SQL Server`, `PostgreSQL`, `MySQL`, `SQLite`, `BigQuery`) instead of emitting tool-named database nodes.

## [2.4.0] - 2026-12-18

### Added
- **Native Layer 5 `:Cluster` Ontology Nodes & Scan-Time Materialization (`ce-ontology`, `ce-indexing`, `ce-storage`, `ce-http-server`)**:
  - Added canonical `NodeKind::Cluster` (`id = 61`, `OntologyLayer::L5`) with typed `ClusterProps` (`cluster_id`, `display_name`, `cluster_kind`, `is_sub_cluster`, `parent_cluster_id`, `unit_count`, `project_count`, `sub_cluster_count`, `private_*_count`, `languages`, `tier`, `zone`, `is_library`, `members_preview_json`), queryable natively in Cypher, MCP, SIG gates, and Ontology Explorer (Layer 5).
  - Added Layer 5 `ClusterPass` (`5.10_clusters`) running after `5.9_derived_edges` (and `IndexedGraphWriter::replace_l5_clusters` on incremental scans for 0-diff full-vs-incremental parity, with `.ce/clusters.json` tracked in `config_fingerprint`). All materialized edges obey strict top-down/same-layer ontology direction (`LogicalStructure -> Cluster`, `Cluster -> Cluster`, `Cluster -> Project`, `Cluster -> Database/Topic/ExternalService`) with zero upward edges from lower layers.
  - Split `DomainMap` / `Clusters` reads into two distinct SQL query paths: **Clusters ON (`view=clusters`, `l5-graph`)** reads only top-level `:Cluster` nodes, unclustered standalone projects, and direct `CONTAINS` drill-downs without running Leiden/coarsening at query time; **Clusters OFF (`clustered=false`)** runs a fast SQL pre-flight entity count guard (`flat-preflight-guard`) before loading flat domain entities (`flat-direct`).
- **Large-Graph Rendering Safety Limits & `GraphTooLargeGuard` (`ce-http-server`, `vscode-extension`)**:
  - Added configurable VS Code settings `codeExplorer.graph.maxNodes` (default `150`, `0` = unlimited) and `codeExplorer.graph.maxEdges` (default `1500`, `0` = unlimited) propagated live to both the HTTP/WS server (`maxNodes`, `maxEdges`, `force`) and all webview graph canvases (`80` for Matrix / `80` nodes + `250` edges for Mermaid).
  - Added server-side pre-flight short-circuits (`ProjectDependencies` and flat `DomainMap`) and a shared `GraphTooLargeGuard` UI card offering instant 1-hop project scoping, switching to L5 clustered mode, opening the Node Grid table, editing limits, or explicitly overriding with **"Load anyway"**.

### Fixed
- **UI Startup Request Storm & `O(N²)`/`O(N³)` Layout Freezes on 600+ Project Workspaces (`vscode-extension`)**:
  - Fixed `App.tsx` startup/post-scan request storm to request only the active view and populate the project scope picker via lightweight `GET /api/projects` (bumped to 5,000 projects).
  - Eliminated quadratic/cubic layout bottlenecks in `concentricLayout.ts`, `concentricEquispacedLayout.ts`, `concentricPolarForceLayout.ts`, and `FlowGraphView.tsx`, and added auto-collapse (>40 items) and filter controls in `LayeredArchitectureView.tsx`.

## [2.3.2] - 2026-12-17

### Added
- **Hierarchical Terragrunt Tree Aggregation (`ce-parser-infra`, `ce-indexing`, `ce-semantics`)**:
  - Recognized Terragrunt v0.68+ `root.hcl` alongside `terragrunt.hcl` and extracted all Terragrunt block dependencies (`terraform.source` including local paths, Terragrunt path macros, registry URLs, and cross-repo git module URLs; `dependency.config_path`; `dependencies.paths`; `include.path` / `find_in_parent_folders(...)`; and `read_terragrunt_config(...)`).
  - Aggregated nested leaf `terragrunt.hcl` directories into their enclosing Terragrunt root `Project` (including custom `find_in_parent_folders(...)` root files for pure leaves) with deduplicated inter-project dependency projection and zero self-loops, while keeping standalone `terragrunt.hcl` units, mixed `*.tf + terragrunt.hcl` directories, and regular Terraform/OpenTofu modules intact.
  - Wired Layer 4/5 `CONFIGURES` edges from Terragrunt `inputs.*` and `tfvars.*` members to module `var.*` declarations scoped to the owning project and its direct dependencies.

### Fixed
- **100-Repo Polyglot Incremental Indexing Parity & SQLite Merge Performance (`ce-storage`, `ce-indexing`, `ce-parser-sdk`)**:
  - Eliminated all `NodeIdx`-order tie-breaking in `SymbolResolutionPass`, scoped `type_impls` to workspace-defined types, separated concrete superclasses from transitive `IMPLEMENTS`, and moved directory-scoped package rules (`FileParser::shares_directory_package_scope()`) and non-code import filtering (`ArtifactRole` + `KnownUnparsedExtensions`) into the parser SDK & ontology with zero hardcoded extension lists.
  - Completed incremental hydration & SQLite WAL delta parity across 100 polyglot repositories (41 ecosystems, 3.38M nodes, 9.43M edges — 100/100 exact 0-diff vs clean scans): preserved cross-file methods, `Member` line-shift `ACCESSED_BY` edges, multi-file `Endpoint` projections, `OWNS`/`USES_DB` lineage, transitive `IMPLEMENTS` closure, and switched Step 5/6/7 merge queries to indexed `CROSS JOIN` + `EXISTS` plans (cutting large-repo incremental persist latency by up to 20×).
  - Hardened constant folding for SQL table names, non-literal local shadowing, and shared bare `ExternalService` expressions, and protected dual manifest+source (`*.tf` / `terragrunt.hcl`) subdirectories from manifestless vendor cleanup.

## [2.3.1] - 2026-12-17

### Added
- **External `ImportedType` Bases, Polyglot `ValueExpr` Backward Provenance Slicer & `ArbitraryInternetResource` (`graph.db` v9)**:
  - Materialized deduplicated external `ImportedType` nodes (`TypeKind::Imported`, `is_external = true`, `DECLARED_IN -> Package`) for unresolved `INHERITS_FROM` / `IMPLEMENTS` bases and functional mixins imported from external packages without polluting `USES_TYPE` or outranking local workspace types in `find_symbol`.
  - Added polyglot `ValueExpr` IR and demand-driven interprocedural `5.4b_backward_provenance` slicer to trace outbound HTTP URLs, nested config/env destructuring, ternary branches, helper parameters, and constructor/factory `baseURL` injection across files.
  - Replaced hardcoded probe-route lists with generic server-uniqueness hostless route matching across workspace services, and introduced a canonical `ArbitraryInternetResource` fallback (`target_kind = dynamic`, excluded from `get_architecture_map` by default) for confirmed runtime-dynamic HTTP calls.

### Changed
- **Indexed SQLite Query Plans & O(1) Graph Counts (`ce-storage`, `ce-server`)**:
  - Updated `get_graph_counts` and `query_node_count_by_kind` to read persisted O(1) node/edge/kind counts from `metadata.taxonomy_v2_json` (falling back to `COUNT(*)` only for legacy/synthetic DBs).
  - Flipped `query_project_edge_targets`, `query_edges_between_kinds`, `query_project_dependencies_by_kinds`, and `query_file_outline` to explicit `CROSS JOIN` plans driven by the selective indexed side (`idx_nodes_kind_name`, `idx_nodes_kind_path`, `idx_edges_to_kind_from`, `idx_edges_from_kind_to`), cutting `get_architecture_map` latency by 5.8–22×, `get_file_outline` by 5.5–26×, and `get_project_dependencies` by up to 7.8× on large monorepos.

### Fixed
- **Evidence Provenance, Aspire Metadata & Incremental Equivalence (`ce-indexing`, `ce-storage`, `ce-analysis`, `ce-http-server`)**:
  - Fixed .NET Aspire `project_type` metadata preservation, `RolledUpEvidenceProps` merge count accounting, full incremental graph equivalence, `lineStart = 1` fallback for file-backed evidence, and symbol call-site enrichment on manifest `DEPENDS_ON` edges.
  - Pruned unbound non-RPC/non-GraphQL single-segment loopback `ExternalService` placeholders while preserving valid GraphQL/gRPC and unique-server cross-service endpoint bindings.

## [2.3.0] - 2026-12-17

### Added
- **Creation-Time Evidence Provenance (`ce-ontology`, `ce-indexing`, `ce-analysis`)**:
  - Added typed `EvidenceKind`, `SymbolEvidenceProps` (`file_path`, `line`, `line_end`, `operation`, `evidence_kind`), and `RolledUpEvidenceProps` (`evidence_ids`, `evidence_count`, `evidence_truncated`, `cap = 200`) to `ce-ontology::EdgeData` inside `graph.db` v8 (zero new SQLite tables, zero duplicate edges; structural L1/L3 edges stay `EdgeData::None`).
  - Recorded symbol-level provenance across all 26 language/infra hooks via `ce-semantics::typed_bridge` and `ce-indexing::semantics` (`SEMANTICS_VERSION = "v2.2"`), and aggregated rolled-up provenance across Layer 5 passes (`LateBindingPass`, `OrmSensitivityPass`, `DatabasesPass`, `DerivedEdgesPass`) for architectural `Service`/`Project` edges and `Type -> Table` links.
  - Built shared `ce-analysis::evidence` batched lookup engine (`confidence: "recorded" | "inferred"`, call-site `edge.line` priority over enclosing symbol `start_line`) powering HTTP `/api/architecture/edge-evidence`, `/node-evidence`, and `/api/database/evidence`.
- **CLI `ce evidence` & MCP `get_evidence` (`19` MCP Tools)**:
  - Added `ce evidence edge|node|db` CLI subcommands and the `get_evidence` MCP tool so developers and AI agents can inspect exact `file:line` provenance backing architectural edges, semantic resources, and databases.
- **Evidence-Driven In-Place Incremental Indexing (`ce-storage` + `ce-indexing`)**:
  - Implemented `O(dirty files)` in-place WAL delta updates (`IndexedGraphWriter::apply_incremental_delta` and `pipeline/incremental.rs`) without sidecar snapshot caches: re-parses only modified/added files, preserves `nid`s and inbound edges from untouched files for surviving symbols, recomputes affected rolled-up Layer 5 `RolledUpEvidenceProps` from live symbol-level edges, automatically prunes orphaned shared Layer 4 resources (`ExternalService`, `Table`, `Topic`, `Query`, `Cache`, `Transaction`, `Policy`, `Job`, `Message`), maintains `identifier_fts` (`contentless_delete=1`), and preserves `intents` for unchanged files.
  - Added fast `MetadataOnly` timestamp refresh when `mtime` changes without altering SHA-256 content hashes, with clean fallbacks for manifests, configs, router mounts, role-shifting endpoints, and bulk edits (`>= 20%`).
- **`graph.db` v8 Numeric Enum Storage**:
  - Compacted ontology enum properties to numeric codes in `graph.db` v8 with typed Cypher enum constant translation in `cypher-sql` and `ce-storage`.
- **Inter-Procedural Broker Wrapper Propagation, Metadata-Key Reflection, DI Token Forwarding & Go Module Resolution**:
  - Added backward inter-procedural `DynamicTopicSink` propagation in `CqrsPass` across `CALLS` and `IMPLEMENTS`/`INHERITS_FROM` wrapper boundaries (direct parameters, destructured objects, and array/collection wrappers), plus ECMAScript `Class.name` / Python `Class.__name__` reflection folding in `ConstantsPass` for declared `Type` nodes.
  - Added **Metadata-Key Reflection Discovery** (`SetMetadata`/`Reflect.defineMetadata` ↔ `reflector.get*`/`Reflect.getMetadata` proven reachable to real broker consumer sinks) and **DI Token-Factory Forwarding** (`Inject(...)` parameter decorators bound to graph-proven broker wrapper types) in `CqrsPass`, emitting `SUBSCRIBES_TO` / `PUBLISHES_TO` + `EntryPoint(message-consumer)` with creation-time `SymbolEvidenceProps` and zero hardcoded application decorators.
  - Added `lookup_inherited_var_type` (resolving inherited base-class fields on `this.field.method()`), Go `go.mod` module-path import & package-qualified call resolution in `SymbolResolutionPass`, TypeScript mixin `extends Mixin(Base)` lowering, NestJS `@MessagePattern`/`@EventPattern`/`@GrpcMethod` `EXPOSED_BY` links, and declarative `table_arg_methods` for Kysely query-builder table lineage.
  - Replaced full-table scans in `get_architecture_map` (`query_project_architecture_props`) and MCP `get_file_outline` (`(f:File)<-[:DECLARED_IN]-(n)`) with indexed SQLite queries, and removed benchmark-specific catalog patterns in favor of pure framework contracts.

### Fixed
- **Undirected `OPTIONAL MATCH` Cartesian Product & Unbounded SQLite Memory (`cypher-sql`, `ce-storage`)**:
  - Fixed a bug in `cypher-sql` where undirected `OPTIONAL MATCH (a)-[r]-(b)` lifted `b.nid = CASE WHEN ...` into `outer_extra_on` without preserving an inner link between `r` and `b`, causing SQLite to materialize a full `edges × nodes` Cartesian subquery. Added an outer-independent inner endpoint link, a Cartesian guard in `can_wrap_paren`, and an `EXISTS`-guarded flat `LEFT JOIN` rewrite for single-hop SQLite `OPTIONAL MATCH` (`O(deg(anchor))` index lookups, zero subquery materialization).
  - Switched `ce-storage` SQLite connections from `PRAGMA temp_store = MEMORY` to `PRAGMA temp_store = FILE` and configured a default `2 GiB` `PRAGMA hard_heap_limit` (overridable via `CE_SQLITE_MAX_HEAP_MB`) so no complex Cypher query can exhaust host virtual memory.
- **Zero-Change Fast Path with Custom Detectors**:
  - Removed the stale `!discovery.custom_detectors.is_empty()` guard in `can_skip_unchanged_workspace` so workspaces with `.ce/detectors/*.yaml` hit the millisecond no-op fast path (invalidated accurately via `config_fingerprint`).

## [2.2.1] - 2026-12-16

### Added
- **Expanded Parser Extension Coverage**:
  - Mapped `.json5` (`JsonParser`), `.bats` (`ShellParser`), `.sq` / `.pgsql` / `.mysql` (`SqlParser`), and `.podspec` (`RubyParser`).
  - Expanded `KnownUnparsedExtensions` (`known_extensions.txt`) with common build, media, lock, font, and archive extensions, cutting `ce doctor --gaps` noise by 61% across the 955-repo archive without masking real languages.

### Changed
- **Upgraded Tree-sitter Grammars Across 4 Languages (C#, TypeScript/TSX, Kotlin, Java)**:
  - **C#**: Upgraded `tree-sitter-c-sharp` with C# 13–15 constructs (`ref partial struct`, `scoped params`, contextual `async`/`await`/`and`/`or`/`not`, NUL char literal, and LINQ discard range variables `from _ in ...` / `let _ = ...` / `join _ in ...`).
  - **TypeScript / TSX**: Upgraded `tree-sitter-typescript` (regenerated on `tree-sitter-javascript@0.25.0`) with TS 5.0 `export type *` / `export type * as`, `const in out` variance annotations, object-type ASI, template literal escapes, reserved tuple labels, and ES2025 `using` / `await using` declarations.
  - **Kotlin**: Migrated from frozen `tree-sitter-kotlin-ng` to `fwcd/tree-sitter-kotlin` with updated UAST node mappings.
  - **Java**: Upgraded `tree-sitter-java` with varargs type-use annotations, qualified record patterns, and JEP 513 flexible constructor bodies.
  - Validated across the full 955-repository archive: **955/955 clean scans (0 crashes or timeouts)** and **−94% total `ScanIssue`s**.
- **Parallel Workspace Discovery & Milestone Progress**:
  - Parallelized `discover_workspace` using `ignore::WalkBuilder::build_parallel()` and removed blanket `.mdx` scanning outside Markdown doc directories (fixing pathological cold-disk scans on large Mintlify doc repos).
  - Refined `ce scan` and SQLite writer progress reporting with cleaner milestone summaries.
- **Simplified VS Code Extension Binary Resolution**:
  - Streamlined binary discovery in `vscode-extension` to resolve strictly the bundled VSIX `bin/ce` binary (with explicit `codeExplorer.executablePath` override), removing legacy PATH/monorepo fallback complexity.

### Fixed
- **Razor & Server-Side HTML Template Parsing**:
  - Hardened Razor and HTML template parsers against malformed directive/tag edge cases and improved embedded C# splicing accuracy.
- **Lazy `ce doctor` Execution, `dead_code` Exclusions & UTF-8 Safety**:
  - Made `ce doctor --issues` and `ce doctor --gaps` skip unrelated DB/filesystem work.
  - Excluded CI action steps, `<module_init>`, and `EntryPoint`-triggered or handler-bound functions from `dead_code` anomaly false positives.
  - Replaced byte-index string slicing with byte-slice ASCII checks in `EndpointVerb` and `cluster_projector` to prevent UTF-8 boundary panics on non-ASCII inputs.

## [2.2.0] - 2026-12-16

### Added
- **+10 New Native File Parsers (90 Registered File Parsers / 46 Project Parsers)**:
  - **`ce-parser-common`**: Added **WSDL & XML Schema (XSD)** (`.wsdl`, `.xsd` — SOAP `ContractDeclaration`, `ExternalService` from `<soap:address>`, message/complexType schemas), **OpenCypher** (`.cypher` powered by our native `cypher-sql` AST with label/relationship/parameter metadata), **KQL** (`.kql` Azure Kusto queries & `Table` lineage), **Gherkin / BDD** (`.feature` test specs), and **HTTP Request Files** (`.http`, `.rest` with `@var` interpolation & outbound calls). Extended `JsonParser` with `.webmanifest`.
  - **`ce-parser-dotnet`**: Added **T4 Text Templates** (`.tt`, `.t4`, `.ttinclude` with C# `<#+ ... #>` block splicing), extended `CsprojParser` with `.dcproj`, `.shproj`, `.projitems`, and `.njsproj`, and extended `RazorParser` with ASP.NET SOAP/WebForms/Classic ASP (`.asmx`, `.asax`, `.ashx`, `.svc`, `.asp`) emitting SOAP `Endpoint` and `Global.asax` `EntryPoint` nodes.
  - **`ce-parser-jvm`**: Added **Spring Boot SPI Descriptors** (`.imports` for `AutoConfiguration.imports` and `.factories` for `spring.factories` with multiline continuations) linking registered auto-configuration classes as `EntryPoint`s.
  - **`ce-parser-infra`**: Added **Systemd Units** (`.service`, `.timer`, `.socket` -> `Container` / `Job` / `EntryPoint` / `DEPENDS_ON`), **Helm Named Templates** (`.tpl` -> `define` / `include` / `template`), and **Jsonnet** (`.jsonnet`, `.libsonnet`).
- **Top-3 Cloud Parity (AWS, Microsoft Azure & Google Cloud)**:
  - Expanded the Terraform resource catalog (`aws_*`, `azurerm_*`, `azuread_*`) to parity with GCP across databases, analytics datasets/tables, messaging, API gateways, batch/workflow jobs, and IAM/WAF policies.
  - Added unified `Microsoft.*` and `AWS::*` classifiers powering **Azure Bicep**, **Azure ARM JSON templates** (`deploymentTemplate.json`), and **AWS CloudFormation / SAM** (YAML & JSON).
  - Added **AWS CDK** recognition (`aws-cdk-lib`, `aws_cdk`, `software.amazon.awscdk`, `Amazon.CDK`, `aws-cdk-go`) and expanded AWS & Azure SDK catalogs across all 8 languages (including `azure-sdk-kotlin` and `aws-sdk-php` / `azure-sdk-php`).
- **O(1) `KnownUnparsedExtensions` Registry & Graph-Aware `ce doctor`**:
  - Added centralized `LazyLock<FxHashMap>` `KnownUnparsedExtensions` registry in `ce-semantics` (reused by Layer 1 artifact classification and `ce doctor --gaps`) and upgraded `ce doctor` to respect `.gitignore`/`.ceignore`, skip binary files, and report accurate `ScanIssue` line numbers, languages, and single-line syntax snippets.

### Changed
- **Zero-Debt Architectural Gates (`14 / 14` Gates Passing with `0` Violations)**:
  - Eliminated all remaining baselined string-matching and path-heuristic violations across `SIG-RS-C-004`, `SIG-RS-C-005`, and `SIG-RS-C-006` via externalized lexicon tables (`semantic_lexicon.txt`, `sql_lexicon.txt`, `cloud_catalog.txt`, `known_extensions.txt`, `generic_test_dirs.txt`, `modifier_tokens.txt`) and typed enum dispatch across indexing, HTTP server, and VS Code extension views.
- **Updated Documentation**:
  - Updated `README.md`, `docs/supported-languages.md`, `docs/architecture/parser-architecture.md`, `vscode-extension/README.md`, and `gemini-extension.json` for the 90-file / 46-project parser registry and Top-3 cloud parity.

### Fixed
- **C# `#pragma warning` Trailing Prose Sanitizer**:
  - Added zero-allocation byte-preserving sanitization of free-text comments after `#pragma warning disable|restore` warning IDs so valid Roslyn pragmas never trigger Tree-sitter syntax errors.
- **Recall, Python/SQL Extraction & CI Workflows**:
  - Wired live L4 hooks, dual-manifest resolution, improved Python/SQL extraction & late binding accuracy, and parallelized CI release verification workflows.

## [2.1.2] - 2026-12-15

### Added
- **Phase 2 Build, Workspace & IaC Manifest Parsers (+10 Project Parsers & +2 IaC File Parsers)**:
  - Added **Bazel / Buck2** (`MODULE.bazel`, `WORKSPACE*`, `BUILD*`, `BUCK`), **Pulumi** (`Pulumi.yaml` with Layer 4 `CloudResource`/`Database`/`Table`/`Topic` semantics), and **Serverless Framework** (`serverless.yml` with Layer 4 `Endpoint`, `Topic`, `Job`, and embedded CloudFormation resource semantics) in `ce-parser-infra`.
  - Added C/C++ project & package parsers for **Visual Studio `.vcxproj`**, **Meson** (`meson.build`), **vcpkg** (`vcpkg.json`), and **Conan** (`conanfile.txt` / `conanfile.py`) in `ce-parser-cpp`.
  - Added **Deno** (`deno.json` / `deno.jsonc` workspaces and `npm:`/`jsr:` imports) and **Rush** (`rush.json`) workspace parsers in `ce-parser-js`, plus **Conda** (`environment.yml` / `environment.yaml`) in `ce-parser-python`.
- **Procedural SQL & 6 Server-Side HTML Template Engines**:
  - Extended `SqlParser` to parse **Oracle PL/SQL, T-SQL, and PL/pgSQL** packages (`PACKAGE [BODY]`), procedures, functions, triggers, and dollar-quoted (`$$...$$`) / batch-delimited (`GO`, `/`) routines across `.pks`, `.pkb`, `.pls`, `.plsql`, `.prc`, `.fnc`, `.trg`, `.vw` with automatic `Table` read/write lineage.
  - Added shared HTML template parsing (`html_template.rs`) and 6 native parsers for **Jinja2 / Django** (`.j2`, `.jinja*`, `templates/**/*.html`), **Laravel Blade** (`*.blade.php`), **Symfony Twig** (`.twig`), **Ruby ERB** (`.erb`, `.rhtml`), **Go HTML Templates** (`.tmpl`, `.gohtml`, `.gotmpl`), and **Handlebars / Mustache / EJS / Nunjucks** (`.hbs`, `.ejs`, `.mustache`, `.njk`), extracting template inheritance/includes, macros/blocks, `<form action>` & HTMX `hx-*` calls (`ExternalService` / `RelativeRoute`), and splicing inline `<script>` / host-language blocks into native UAST.
- **4 New Polyglot Domain Parser Crates (9 Languages + 7 Project Manifests)**:
  - **`ce-parser-scientific`**: **R & R Markdown** (`.r`, `.Rmd` with SQL chunk splicing, R6/S4 classes, Plumber API endpoints, `httr`/`DBI` semantics, `DESCRIPTION`), **Julia** (`.jl` with Genie routes, `HTTP`, `LibPQ`, `Project.toml`), and **Fortran** (`.f90`–`.f08`, `.f`, `.for`, `.fpp`, `fpm.toml`).
  - **`ce-parser-enterprise`**: **Salesforce Apex** (`.cls`, `.trigger` with `@RestResource`/`@Http*` endpoints, trigger `EntryPoint` + `Table`, inline SOQL `[SELECT ...]`, `HttpRequest`, `EventBus`, `sfdx-project.json`) and **Delphi / Object Pascal** (`.pas`, `.dpr`, `.dpk`, `.pp`, `.lpr`, `*.dproj`, embedded SQL & HTTP semantics).
  - **`ce-parser-web3`**: **Solidity** (`.sol` contracts/inheritance, `external` RPC endpoints, `event` topics, `foundry.toml`) and **Move** (`.move` Aptos/Sui modules, `entry fun` RPC endpoints, `Move.toml`).
  - **`ce-parser-hdl`**: **SystemVerilog / Verilog** (`.sv`, `.v`, `.svh`, `.vh`) and **VHDL** (`.vhd`, `.vhdl`) module/entity hierarchies and hardware submodule instantiations.
- **Updated Parser Registry Documentation**:
  - Updated `README.md`, `docs/supported-languages.md`, `vscode-extension/README.md`, `gemini-extension.json`, and site catalogs to reflect the full **80 registered file parsers** and **46 project manifest parsers** across **26 modular platform crates**.

## [2.1.1] - 2026-12-15

### Added
- **Reverse-Proxy & API Gateway Parser (`ReverseProxyParser`)**:
  - Added pure-UAST parsing and Layer 4 `Ingress` + upstream `ExternalService` (`SERVICE_CALL` / `EXPOSES`) resolution for **Nginx** (`nginx.conf`, `*.nginx`, `conf.d/*.conf`, `sites-{available,enabled}/*`), **HAProxy** (`haproxy.cfg`), **Envoy** (`envoy.yaml`/`yml`), and **Traefik** (YAML & TOML routers/services), supporting REST, gRPC, WebSocket, and TCP upstream routes.
- **Expanded CI/CD & GitOps Pipeline Coverage**:
  - Added **Jenkinsfile** (Declarative & Scripted `stage`/`parallel`/`agent`/`sh`/`build job:`), **Bitbucket Pipelines** (`bitbucket-pipelines.yml`), **GitHub Composite & Reusable Actions** (`action.yml`/`action.yaml`), **Argo Workflows** (`Workflow`, `CronWorkflow`, `WorkflowTemplate` DAG `dependencies`/`depends` and `steps`), and **ArgoCD** (`Application`, `ApplicationSet` `Deploys` lineage).
  - Moved `Jenkinsfile` ownership from `GroovyParser` to `CiPipelineParser` so JVM repositories emit structured `Pipeline` stage graphs.
- **Apache Avro, Jupyter Notebooks & Properties/INI Parsers (`ce-parser-common`)**:
  - Added **Avro** (`.avsc`, `.avpr`, `.avdl`) schema and protocol RPC `ContractDeclaration` extraction.
  - Added **Jupyter Notebook** (`.ipynb`) parsing via `UastArena::splice_from_synthetic`, delegating code cells and cell magics (`%%sql`, `%%bigquery`, `%%bash`, `%%sh`, `%%ts`, etc.) to registered language parsers while neutralizing IPython line magics and reusing full Python Layer 4 semantics.
  - Added **Properties / INI / CFG / CONF** (`PropertiesParser`) with declarative `ExtractionPolicy` filtering and removed the hardcoded `.properties` fallback in `ce-indexing`.

### Fixed
- **Pooled UAST Slices in `uast_extractor`**:
  - Switched `ce-semantics` UAST extraction from `SourceSlice::as_trimmed(src)` to `arena.slice_trimmed(..., src)` so interned and synthetic-spliced `SourceSlice` values resolve cleanly across Layer 3 and Layer 4.
- **Evidence Queries & Linux Test Isolation**:
  - Resolved `file_path` via `DECLARED_IN` in HTTP server evidence queries (`ce-http-server`) and isolated `XDG_CONFIG_HOME` in VS Code MCP registration tests.

## [2.1.0] - 2026-12-15

### Added
- **First-Class `ContractDeclaration` & `Telemetry` Ontology Nodes**:
  - Separated API contract schemas (`.proto`, OpenAPI YAML/JSON, GraphQL SDL) from runtime server `Endpoint` nodes via `NodeKind::ContractDeclaration` with `IMPLEMENTS_CONTRACT` and `USES_CONTRACT` relationships, and separated observability/tracing spans (OpenTelemetry `StartActivity`, etc.) from external network dependencies via `NodeKind::Telemetry` and `EMITS_TELEMETRY`.
  - Moved Polly resilience policies to `Policy` (`GUARDED_BY`) and message consumers (`.NET` `IConsumer`/`IMessageHandler`/`IIntegrationEventHandler` and JVM `@Incoming`/`@KafkaListener`/`@RabbitListener`/`@JmsListener`/`@SqsListener`) to `EntryPoint(kind: "message-consumer")` + `Topic(SUBSCRIBES_TO)` instead of synthetic `Endpoint` nodes.
- **Disambiguated `ce impact` / `ce callers` & Cross-Service Blast Radius**:
  - Added `--file`, `--project`, `--all`, and scoped `Project::Symbol` / `path::Symbol` targeting (with `ambiguous_matches` reporting) across CLI and MCP tools.
  - Extended `ce impact` to traverse cross-service `CALLS_ENDPOINT` and `PUBLISHES_TO -> Topic <- SUBSCRIBES_TO` boundaries.
- **CI/CD Pipeline Map, Cloud Deployment Map & GCP Terraform/Cloud Build Rules**:
  - Added `/api/view?view=cicd` and `/api/view?view=deployment` views with topological staging and expanded GCP Terraform/SDK/Cloud Build detectors.
- **Unified `--diagnostics` / `--progress` Flags & Calibrated Phase Progress**:
  - Added monotonic, empirically calibrated scan progress across discovery, L1–L5 passes, and SQLite persistence, plus unified `--diagnostics` timing telemetry.
- **Declarative `ExtractionPolicy` & Anti-Hardcode Architectural Gates (`SIG-RS-C-004..006`)**:
  - Added declarative `ExtractionPolicy` in `ce-parser-sdk` and replaced ad-hoc path/name string heuristics with explicit manifest descriptors and graph-topology checks.

### Changed
- **Major Indexing & Storage Performance Improvements**:
  - Added `RestRouteTrie` route matching, parallel Layer 5 symbol resolution, zero-alloc cloud linking, `DECLARED_IN`-backed `file_path` resolution, and compact hashed AST node IDs (`ty:`, `fn:`, `mb:`, `pm:`, `sc:`, `lit:`, `arg:`).
- **Strict Layer-Scoped Cypher Labels (`schema.rs`)**:
  - Scoped `:Project` strictly to Layer 2 manifest projects and `:Service`/`:App`/`:Worker`/`:Library`/`:TestSuite` strictly to Layer 4/5 semantic roles, eliminating cross-layer double counting.

### Fixed
- **Declarative Client & Contract-First Binding Accuracy**:
  - Fixed JVM declarative HTTP/gRPC clients (`@RegisterRestClient`, `@FeignClient`, `@HttpExchange`, `@Client`, `@GrpcClient`) to emit `ExternalService` rather than server `Endpoint`s, added `@GrpcService` server detection, fixed MicroProfile `@Channel` direction (`Emitter` vs `Multi`/`Publisher`), and added contract-first OpenAPI server `Endpoint` materialization with literal-over-param route specificity and per-caller HTTP verb matching.
- **Strict Compile-Time Project Isolation, Outbox Pub/Sub & Scoped ORM Lineage**:
  - Enforced manifest project dependency boundaries in `symbol_resolution` (while honoring explicit relative file and namespace imports and preserving cross-boundary `Project -[:DEPENDS_ON]-> Project` edges on subtree scans), added 1–2 hop outbox/wrapper `PUBLISHES_TO` propagation, scoped fallback `PERSISTED_IN` and `OWNS` strictly to owning projects, and removed cross-project global member table bleed.
- **C# Raw String SQL, File-Scoped Namespaces & Minimal API Authorization**:
  - Added C# raw string literal (`"""..."""`) and assignment SQL extraction, fixed `is_file_scoped` namespace propagation in `extract.rs`, propagated Minimal API `.RequireAuthorization()` onto mapped endpoints, filtered build wrappers (`mvnw`, `gradlew`) and EF snapshots, and flagged auto-generated source headers via `File.is_generated`.
- **Cypher Compiler & CLI/MCP Quality Fixes**:
  - Fixed `GROUP BY` promoted column alias ambiguity and `[:A|:B]` relationship alternation in `cypher-sql`, fixed `--data-dir` handling across CLI commands, fixed `ce contracts` scoping for dotted project folders, and deduplicated standalone `.sql` seed queries in `ce lineage`.

## [2.0.1] - 2026-12-14

### Changed
- **Improved VS Code Architecture Diagrams, Swimlanes, Mermaid & Cluster Projection**:
  - Enhanced `cluster_projector`, `project_map`, `topology`, and `views_project` projections along with VS Code `DomainArchitectureView`, `DomainMermaidView`, `swimlanesLayout`, `concentricLayout`, `DeclarativeInspector`, and `Icons`.
- **No Implicit Starter-Gate Fallback in HTTP/VS Code**:
  - Workspaces without `.ce/gates/` now cleanly report `0` gates instead of falling back to the full built-in starter catalog; starter gates are scaffolded only on explicit `ce gate init` / `POST /api/gates/init`.
- **Faster CI & Native Release Builds**:
  - Enabled parallel ThinLTO codegen (`codegen-units = 16`), added a fast `[profile.ci]` profile with `lld` on Linux, cached `cypher-sql` in CI, and upgraded all GitHub Actions workflows to native Node 24 actions.

### Fixed
- **Eliminated Quadratic Self-Join in `SIG-DDD-001`**:
  - Rewrote `SIG-DDD-001` (`DDD - No Shared Table Writes Across Services`) to filter distinct `(service, table)` pairs before joining writers, cutting execution on 1 GB+ monorepo graphs from >20s timeouts down to ~600ms.
- **Late-Binding & Documentation Polish**:
  - Refined `late_binding` resolution and updated `README.md` with business-first overview and accurate `.ce/graph.db` / `ce scan --init` instructions.

## [2.0.0] - 2026-12-12

### Breaking Changes
- **Workspace Data Directory Moved from `.codeexplorer/` to `.ce/`**:
  - Graph storage and workspace configuration now live under `.ce/` (`.ce/graph.db`, `.ce/gates/`, `.ce/queries/`, `.ce/settings.json`, `.ce/domains.json`, `.ce/detectors/`, `.ce/baselines/`), overridable via `CE_DATA_DIR`.
  - **Upgrading from v1 (`v1.x`)**: copy any custom gates, queries, settings, or detectors from `.codeexplorer/` into `.ce/` and run `ce scan --clear` to rebuild `.ce/graph.db` (existing `.codeexplorer/` folders are ignored by the scanner and can be deleted once migrated).
- **Standalone Native Binary Replaces `.NET` Tooling**:
  - Dropped the `.NET 10` runtime requirement, `dotnet tool` shim discovery, and runtime GitHub binary downloads in the VS Code extension. VS Code Extension `2.0.0` bundles the native `ce` binary directly inside each platform-specific VSIX (`>= 2.0.0` engine required).

### Changed
- **Complete Native Rust Engine Rewrite (`cli/crates/*`)**:
  - Replaced the v1 C#/.NET indexing, query, MCP, and HTTP/WebSocket daemon engine with a ground-up native Rust workspace organized across `core` (`ce-ontology`, `ce-uast`, `ce-parser-sdk`, `ce-storage`, embedded `cypher-sql`), `parsers/*` (22 isolated pure-UAST crates), `indexing` (`ce-indexing`, `ce-semantics`), `analysis` (`ce-analysis`, `ce-gates`, `ce-blueprint`, `ce-intent`), and `apps` (`ce-server`, `ce-http-server`, `ce-cli`) with zero external runtime dependencies. The final C# v1 release (`v1.110.0`) is archived on the `legacy/v1` branch.
  - Preserved SQLite Graph Schema v7, all 18 MCP tools, 34 CLI commands (+ aliases), 31 REST endpoints, 22 WebSocket commands, and 58 built-in Semantic Invariant Gates (`55/55` portable v1 gates + 3 new Rust gates).
- **Platform-Bundled VS Code Extension VSIX Packages (Zero Runtime Downloads)**:
  - Bundled the stripped native `ce` binary directly inside 6 platform-specific VSIX packages (`win32-x64`, `win32-arm64`, `darwin-arm64`, `darwin-x64`, `linux-x64`, `linux-arm64`) with automatic SQLite Online Backup fallback on Windows file locks.

### Added
- **22 Pure-UAST Parser Crates (45+ Languages & Infrastructure Formats)**:
  - All language and manifest parsers emit typed UAST arenas in-memory with zero filesystem I/O and zero stringly-typed Tree-sitter CST matching, backed by 21 declarative `ce-semantics` framework bundles, nested SQL parsing, and config/IaC hooks across OOP, procedural, functional, SQL, and IaC/config ecosystems.
- **Service Blueprint Migration Workflow (`ce blueprint` & `manage_service_blueprint`)**:
  - Added 4-stage `extract -> rearchitect -> dump -> follow` architectural migration blueprints across CLI and MCP.
- **Project Dependencies `Calls` Mode, Tolerance (`Min >= X`) & Refined Orbital Layout**:
  - Added a `Manifest | Calls` toggle and real-time `Min >= X` call-count tolerance filter in the VS Code Project Dependencies view (with optional `+ Type References`, `Hide Isolated Projects`, and dashed `0-call` wiring highlighting in `Manifest` mode).
  - Anchored `CliTool` entry points on Orbit 0 alongside `App`/`Ingress`, split Orbit 4 (`Databases & Storage`) and Orbit 5 (`External Services & Libraries`) into distinct default rings, and switched orbit guide badges to a compact condensed font.
- **Live Monotonic Scan Progress Streaming**:
  - Added monotonic percentage and phase progress telemetry (`L1`–`L5` and SQLite flush) across `ce scan`, WebSocket `SCAN_PROGRESS_EVENT`, and the VS Code progress UI.

### Fixed
- **Cross-Crate Qualified Call Resolution & Import Isolation (`symbol_resolution.rs`)**:
  - Resolved crate- and module-qualified free-function calls without explicit `use` imports (`dep_crate::[mod::]fn()`, `crate::mod::fn()`), prioritized declared external packages over fuzzy file-stem collisions, and blocked cross-project resolution into unrelated test fixtures.
- **Production-Pure Edge Evidence, Project Maps & Database Consolidation**:
  - Filtered `is_test` calls out of production edge evidence and Project Map library links (preserving them for explicit `TESTS` edges and `TestSuite` projects), and prevented dev-dependencies, test SQL fixtures, and generic `.get()` calls from spawning synthetic `Database` or `Topic` nodes.

## [1.110.0] - 2026-12-07

### Added
- **Syntactic String-Literal Density Metrics & Hardcode Table Gate (`FunctionNode`, `MemberNode`, `Layer3LiteralMetricsEnricher`, `Layer3ScopeTreeEnricher`, `SIG-M-I-007`)**:
  - Enriched `Function` and `Member` ontology nodes with `string_literal_count` (count of string and raw-string literals inside function bodies and member initializers) and `Function` nodes with `string_match_arms` (count of string literal patterns across `switch`/`match` arms), and regenerated `proto/ontology-schema.json`, `docs/ontology.md`, and the website Ontology Explorer.
  - Added architectural Semantic Invariant Gate `SIG-M-I-007` (*Disallow Hardcoded String Dispatch & Lookup Tables in Core*) to detect oversized hardcoded string lookup arrays and dispatch tables leaking language- or framework-specific rules into core modules.
- **VS Code Extension Forward-Compatibility for Native `v2.x` Engine & Contract Test Suite (`processManager.ts`, `rustEngineContract.test.ts`)**:
  - Preserved active `ce serve` daemon sessions when an explicit `codeExplorer.executablePath` / `CE_EXECUTABLE` override is configured or when connected to a `>= 2.0.0` native engine without restarting on `1.x` SemVer pattern checks, and added a full TypeScript host-to-engine HTTP/WebSocket contract E2E test suite.

## [1.109.7] - 2026-12-06

### Fixed
- **Next.js App Router Wrapped Route Handlers, UAST Scope Enrichment & Go/C# Parity (`NextJsLibraryParser`, `Layer3ScopeTreeEnricher`, `Layer3LambdaScopeEnricher`, `SyntaxDeclarationNamePopulator`, `CSharpSyntaxConverter`, `GoSyntaxConverter`, `GoProjectParser`, `InMemoryGraphMaintenance`, `DumpUastCommandHandler`)**:
  - Detected wrapped Next.js App Router HTTP method exports (`export const GET = withAuthApiRoute(...)`, `createPreviewGetHandler()`) via `VariableDeclarator` inside `ExportStatement` alongside `export function` handlers.
  - Extracted dedicated `Layer3LambdaScopeEnricher` and `SyntaxDeclarationNamePopulator`, refined C#/Go UAST syntax conversion and scope-tree enrichment, and added diagnostic `dump-uast` CLI command support.
- **VS Code Webview $O(1)$ Node Lookup & Graph Rendering Performance (`App.tsx`, `DomainArchitectureView.tsx`, `ProjectFlowView.tsx`, `C1FocusEgoView.tsx`, `UniversalGraphMap.tsx`)**:
  - Replaced linear `nodes.find(...)` scans inside edge loops with `Map`-backed $O(1)$ lookups across the drawer and architecture views.

## [1.109.6] - 2026-12-03

### Fixed
- **Polyglot Call-Graph Scoping, Function-Local Python Imports & `pyproject.toml` Discovery (`#18`)**:
  - **Scoped `CALLS_METHOD` & Cross-Language Call Isolation (`Layer3SyntacticAnalyzer.Enrichment`, `Layer5SymbolVisibilityResolver`, `CodeExplorerRepository.Callers`)**: Preserved chained/member receivers (such as `Path(__file__).resolve()`) in `<module_init>` call references instead of stripping them down to bare method names, blocked direct `CALLS` resolution across incompatible language runtimes (e.g. TypeScript $\to$ Python), prevented unqualified calls in module-scoped languages from binding to unrelated class methods, and deduplicated `TypeMethodCallersQuery` when a caller already links directly to the target `Type`.
  - **Function-Scoped Python Imports & Class Instantiation (`PythonImportAndBindingHelper`, `PythonFileVisitor`, `PythonFileParser`, `Layer5ImportCandidateResolver`, `Layer5AnalysisParser`)**: Extracted full `ImportSpecifier` bindings from top-level and function-local `from ... import ...` / `import ...` statements (including relative and sibling-script modules), added `.py`/`.pyi`/`/__init__.py` candidate resolution, inferred local variable class bindings from Python constructor assignments (`writer = ClassName(...)`), and linked Python class instantiation calls to both the `Type` and its `__init__` method.
  - **Polyglot Root `pyproject.toml` Coexistence & PEP 621 Dependencies (`PyProjectTomlDependencyExtractor`, `PythonProjectParser`, `Layer2BoundariesAnalyzer`, `Layer3ProjectFileStreamer`, `McpLineageFormatter`)**: Disambiguated `Project` and `ProjectSyntax` node IDs when multiple primary ecosystems share a directory (such as `go.mod` + `pyproject.toml` at workspace root) with language-aware file ownership, extracted `[project].name` and PEP 621 `dependencies = [...]` / `[project.optional-dependencies]` / `[dependency-groups]` arrays, and matched `get_project_dependencies(projectFilter=...)` against package names and normalized hyphen/underscore identifiers.

## [1.109.5] - 2026-12-02

### Fixed
- **SQL Tokenizer & Multi-Dialect Parser Resilience (`SqlTokenizer`, `SqlTokenReader`, `BaseSqlParser`, `BaseSqlParser.Schema`)**:
  - Made `SqlTokenizer.TryTokenizeFast` resilient to dialect-specific operators (`||`, `~`, `!`, `&`, `^`, `\`, `#`, `@>`, `@@ROWCOUNT`, `$` inside identifiers) instead of aborting tokenization and dropping the entire SQL script, and restricted backslash quote escaping to `E'...'` strings.
  - Fixed data-modifying CTEs (`WITH ... AS (UPDATE/INSERT/DELETE/MERGE ...) SELECT ...`) so write targets inside CTE bodies are captured without swallowing the outer `SELECT`.
  - Fixed an unconsumed `(` before `SkipToMatchingRightParen()` in `ParseSingleTableReference` that caused `FROM func(...)`, `FROM table (NOLOCK)`, and `JOIN LATERAL (...)` to swallow the remainder of the SQL file to EOF.
  - Added support for `JOIN LATERAL`, parenthesized top-level queries and joins (`(SELECT ...) UNION (SELECT ...)`, `FROM (a JOIN b)`), `WITHIN GROUP (ORDER BY ...)` before `FROM`, `EXPLAIN`, `CREATE TABLE/VIEW ... PARTITION BY / OPTIONS(...) AS SELECT`, T-SQL `GO` batch separators, `DELETE TOP (N)`, aliased `UPDATE`/`DELETE ... FROM Table AS alias` target resolution, and T-SQL routine bodies (`WITH EXECUTE AS`, `BEGIN TRAN`, semicolon-free `IF`/`WHILE` blocks). Verified across 1,274 real SQL files (7 dialects): Write Recall `33.3% -> 94.2%` (`100%` PostgreSQL), Read Recall `43.4% -> 92.9%` (`97%` PostgreSQL).
- **Rust / Axum Router Extraction & Cargo Crate Classification (`AxumLibraryParser`, `RustFileVisitor`, `RustProjectParser.Manifest`)**:
  - Stripped module qualifiers (`routing::delete`, `axum::routing::delete`) so qualified HTTP methods no longer fall back to `GET`, emitted a distinct leaf `EntryPoint` for every method in chained handlers (`get().post()`, `patch().delete()`), and stopped pushing Axum `EntryPoint` nodes onto `SymbolStack` so adjacent `.route(...)` calls no longer cross-bleed handlers.
  - Included `src/main.rs` and `src/lib.rs` during Cargo manifest capability inspection and classified binary crates (`TcpListener::bind`, `poller`/`processor`/`daemon` workers, and binary-only `CliTool` / migrator crates) accurately instead of falling back to `Library`.
- **Zero-Gates Warning in `ce gate check` (`GateCommandHandler`)**:
  - Printed an explicit `[WARN]` message with instructions to rename `*.yaml.example` templates when `0` active semantic invariant gates are evaluated, instead of reporting a green pass.

## [1.109.4] - 2026-11-30

### Fixed
- **Automatic SQLite `VACUUM` & WAL Truncation on `ce scan --clear` / `ce clear` (`SqliteGraphClient.Schema`)**:
  - Executed `VACUUM; PRAGMA wal_checkpoint(TRUNCATE);` inside `WipeDatabaseFastAsync` immediately after dropping tables (before recreating indices), reclaiming accumulated SQLite freelist pages in milliseconds so repeated clean rescans never bloat `.codeexplorer/graph.db` (e.g. `957 MB -> 88 MB` on `code-explorer`, `996 MB -> 278 MB` on large multi-repo workspaces).

## [1.109.3] - 2026-11-30

### Fixed
- **SQLite Graph Schema v7 — Explicit `nid` Primary Key & Promoted Node Columns (`SqliteGraphClient`, `StreamingBulkLoadSession`, `SqliteCompiler`, `TestIntelligenceService`, `IdentifierSearchEngine`)**:
  - Replaced implicit `nodes.rowid` edge references with an explicit `nid INTEGER PRIMARY KEY` alongside `id TEXT NOT NULL UNIQUE`, guaranteeing `edges.from_id / to_id` integrity across SQLite `VACUUM` operations and eliminating accidental rowid renumbering, with an automatic in-place `v6 -> v7` migration.
  - Promoted the three hottest node attributes (`name`, `path`, `file_path`) to first-class columns on `nodes` and stripped them from `properties` JSONB on write, replacing 5 `json_extract(...)` expression indices with native column indices and compiling Cypher property accesses directly to native columns (`json_patch` reconstruction on whole-node reads). Achieved `1.3×–2.2×` faster name/path/grouping/1-hop SQLite queries and `~10%` faster full 41-gate `ce gate check` runs while reducing compacted database size.

## [1.109.2] - 2026-11-28

### Fixed
- **Large-Workspace Local SQLite & Architecture View Performance (`SqliteCompiler`, `SqliteReadConnectionPool`, `SqliteGraphClient`, `ArchitectureViewEngine`, `WorkspaceCoarsener`, `EndpointScoringEngine`, `ServerRouteBuilderExtensions`)**:
  - **Cypher-to-SQLite Index Pushdowns**: Compiled `labels(n)[0] = '...'`, `labels(n)[0] IN [...]`, `GROUP BY labels(n)[0]`, and `count(n)` directly to integer `n.kind` / `COUNT(n.rowid)` index scans on `idx_nodes_kind`, eliminated unnecessary `nodes` joins on anonymous unconstrained pattern endpoints (such as `MATCH ()-[r]->() RETURN count(r)`), and anchored unconstrained-head patterns (`MATCH (a)-[r]->(b:Label)`) on the first constrained target node (`15×` faster label breakdown queries on 1M-node graphs).
  - **Concurrent WAL Read Connection Pool & `2 GB` `mmap_size`**: Added `SqliteReadConnectionPool` for lock-free concurrent read-only SQLite WAL queries (with automatic drain before bulk loads, wipes, and schema migrations), raised 64-bit `mmap_size` to `2 GB`, split `TryGetRawEntityKindCountsAsync` into a covering-index `UNION ALL`, and switched `/api/status` to `GetGraphCountsAsync` (`6.8s -> 4ms` warm, `4.1×` faster concurrent UI request bursts).
  - **Shared Base Topology Cache, $O(1)$ Path Owner Lookup & Orphan `ExternalService` Pruning**: Added `ProjectPathOwnerIndex`, `GraphTopologyCloner`, and shared LRU caches (`BaseTopologyCache`, `DomainArchitectureCache`), replaced $O(N \times E)$ linear scans in `DomainMap`, `LiftTransitiveSemanticRelations`, `EndpointScoringEngine.MatchCall`, and `WorkspaceCoarsener.ResolveUnitCore`, parallelized coarsener/cluster read queries via `Task.WhenAll`, and pruned disconnected/test-only `ExternalService` nodes from `SystemContext` and `Tiers` (`13.4×` faster cold `DomainMap`, `102×` faster `ServiceFlow`, `125×` faster warm `SystemContext`, and `7.7×` smaller `SystemContext` JSON payloads on 650+ project workspaces).

## [1.109.1] - 2026-11-28

### Fixed
- **Cross-Cluster & Expanded-Cluster Edge Projection (`ClusterSnapshotBuilder`, `ClusterGraphProjector`, `ArchitectureViewEngine.Clusters`, `WorkspaceSubgraphService.Clustering`)**:
  - Projected coarsened unit-graph edges (`service_call`, `internal_pkg`, `package_dep`, `shared_table`, `shared_topic`) alongside `RawDomain` infrastructure edges so all `ce clusters` boundary edges render on collapsed cluster maps and split cleanly into specific unit-to-cluster and intra-cluster edges when a cluster or sub-cluster is expanded.
  - Projected expanded clusters at coarsened `SubgraphUnit` granularity (matching `cluster.UnitCount` 1-to-1 instead of exploding multi-module repositories into raw subproject fragments) and decomposed `ArchitectureViewEngine.Clusters` into `ClusterSnapshotBuilder` and `ClusterGraphProjector`.
- **Webview Expanded Cluster Visibility, Bundled Edge Breakdown & Auto-Fit (`DomainArchitectureView.tsx`, `clusterNodeHelpers.ts`, `domainIslandsLayout.ts`)**:
  - Exempted members of explicitly expanded clusters (`parentClusterId`) from default `Library` type hiding so expanding library/UI-shell clusters or mixed service/library clusters never drops nodes or cross-cluster edges.
  - Parsed `bundled_items_json` into the Connection Inspector so clicking a bundled inter-cluster edge lists the underlying `sourceUnit -> targetUnit` interactions, enabled cluster double-click expansion in 3D Orbital mode, and auto-fitted concentric layouts on cluster expand/collapse.
- **Referenced-Only `Shared Libraries` Cluster (`WorkspaceSubgraphService.Clustering`, `ClusterSnapshotBuilder`)**: Restricted `Shared Libraries` (`shared-libraries`) to library units with at least one inbound dependent (`inboundCount > 0`), routing zero-inbound libraries through `FanOutPool` / `Standalone` classification instead of polluting `shared-libraries`.

## [1.109.0] - 2026-11-28

### Added
- **Unified Architectural Clustering Engine, `ce clusters` CLI & `get_workspace_clusters` MCP Parity (`WorkspaceSubgraphService`, `WorkspaceCoarsener`, `ClusterManagementService`, `ClustersCommandHandler`, `McpGraphHandler`)**:
  - Unified workspace partitioning under `clusters` (`ce clusters`, `ce clusters -c <cluster>`, `ce map --view clusters`; `ce domains` retained as a hidden compatibility alias) with full MCP parity via `get_workspace_clusters` (cluster overview, single-cluster/sub-cluster drill-down via `clusterName`, and Personalized PageRank slicing via `seeds`) and `get_architecture_map` (`view="clusters"`, including Mermaid/C4 cluster diagrams).
  - Separated `Shared Libraries` (`shared-libraries`) into their own dedicated cluster, added structural twin / fan-out pool clustering (`FanOutPool`, e.g. grouping large sets of leaf integration services with automatic sub-clusters when `> 24` units), merged split same-stem sibling clusters, added Clean-Architecture layer-suffix slice coarsening for large single-repo solutions, and persisted custom cluster overrides in `.codeexplorer/clusters.json` (with transparent fallback to `.codeexplorer/domains.json`).
- **Server-Side Auto-Clustered Architecture Map & Lazy Cluster Expansion (`ArchitectureViewEngine.Clusters`, `ServerRouteBuilderExtensions`, `WebSocketServerHandler`, `DomainArchitectureView`, `App`)**:
  - Automatically projects collapsed cluster graphs with bundled inter-cluster edges and hidden private infrastructure (exposing only shared databases/topics at cluster boundaries) on large workspaces (`>= 22` services/libraries), backed by an in-memory snapshot cache (`GET /api/clusters`, `GET /api/view` with `clustered` and `expanded`).
  - Added interactive cluster and sub-cluster expand/collapse in the VS Code Extension via double-click, context menu, Inspector sidebar, and HUD controls (`Clusters On/Off`, `Collapse (N)`).

### Fixed
- **$O(\deg)$ Incremental 2-Opt Concentric Layout & 3D Canvas Controls (`concentricLayout.ts`, `UniversalGraph3DCanvas.tsx`)**: Replaced full $O(N + |E|)$ graph cost recomputation inside the 2-opt pairwise swap loop with $O(\deg(u) + \deg(v))$ delta evaluation to eliminate main-thread freezes on dense orbits, and refined 3D orbital camera FOV, zoom/pitch bounds, vertical axis inversion, and semantic edge category colors.

## [1.108.3] - 2026-11-28

### Fixed
- **Nested Git Repo Project Discovery & Language Fallback (`Layer2BoundariesAnalyzer`)**: Moved manifestless nested git repository fallback from top-down Pass 1 into Pass 1.5 (running only when Pass 1 found no manifest-backed projects inside the repo) so multi-project container repositories no longer swallow child Terraform modules or script projects. Updated `ResolveConfiguredProjectParser` to use full `SubtreeLanguageCounts` across all supported languages and return `null` when no source files exist instead of defaulting empty/YAML-only repos to `php`.
- **YAML Sequence Mapping Key Tokenization (`YamlConfigurationFileParser`)**: Stripped the YAML sequence item indicator (`"- "`) and advanced effective indentation before parsing `key: value` entries inside sequences (e.g., `- instanceEndPoint: https://...`), eliminating leading-dash/leading-space config keys and `ExternalService` names.
- **Dataflow-Backed Shared-Table Edges (`WorkspaceCoarsener`)**: Required at least one `WRITES_TO` writer in the workspace before emitting `shared_table` coupling edges in `ce domains` and `ce slice`, naturally excluding read-only system catalogs without hardcoded schema denylists.
- **Local Tool Packaging (`scripts/update-local.ps1`)**: Cleared cached `cli/.Build/publish_<Configuration>*` directories before `dotnet pack` so stale dependency DLLs with newer timestamps cannot survive MSBuild incremental copy.

## [1.108.2] - 2026-11-28

### Changed
- **Single-Line Per-Project Scan Progress & Monotonic Progress Bar (`PipelineLoggers`, `Layer3SyntacticAnalyzer`, `Layer4SemanticAnalyzer`)**: Removed redundant per-project `Enriched project` log lines now that Layer 3 and Layer 4 execute in a single fused per-project streaming pass, keeping concise `Scanning project k/N: <Name> (<Files> files)...` logs and advancing overall progress monotonically (`14% -> 68%`) across projects.

## [1.108.1] - 2026-11-27

### Fixed
- **4.6× Faster Cold Scan on 600+ Repository Polyglot Workspaces (`Layer3ProjectFileStreamer`, `Layer2ProjectParser`, `ConfigurationIndex`, `ConfigurationParser`, `LibraryConfigurationRegistry`, `SemanticParseContext`, `LateBindingEndpointIndex`, `EndpointScoringEngine`, `PostIndexAnalyzer`, `InMemoryGraphMaintenance`)**:
  - Replaced $O(F \times P)$ linear project-prefix scans in `GroupFilesByEnclosingProject`, `BuildFileToProjectMap`, and `FindOwningProjectForId` with zero-allocation `ReadOnlySpan<char>` directory dictionary lookups.
  - Filtered OpenAPI/Swagger/AsyncAPI specification documents out of `ConfigurationIndex.Register`, indexed discovered config URLs by file (`GetDiscoveredUrlsForFile`), added lock-free snapshot reads in `LibraryConfigurationRegistry.TryProcess`, deduplicated multi-tenant config `SERVICE_CALL` edges and semantic child insertions (`TryAddChildOnce`, `ResolveWorkloadIdByProjectId`), and released parsed config buffers immediately after Layer 3 registration.
  - Added multi-axis `LateBindingEndpointIndex` (by GraphQL route, target project ID with per-domain match caching, normalized static route stems, and `EntryPoint` index) in `Layer5AnalysisParser.PerformLateBindingAsync` and throttled console progress logging to 3-second intervals.
  - Rewrote `EndpointScoringEngine.LevenshteinDistance` on 1D `stackalloc int` with mathematical length-bound pruning, cached prepared project match variants, precomputed `PreparedServiceProjectCatalog` across `PurgePhantomExternalServices` and `MaterializeDirectProjectRelationships`, and fast-pathed typed relationship property extraction in `InMemoryGraphMaintenance`.
- **TypeScript / TSX Untyped Destructured Function Type Recovery & Diagnostic Deduplication (`TypeScriptParseErrorRecovery`, `TypeScriptSyntaxConverter`, `TreeSitterSyntaxBuilder`, `Layer3SyntacticAnalyzer`)**: Added cold-path length-preserving normalization for valid TypeScript untyped destructured parameters inside parenthesized function types (e.g. `(({ table }) => React.ReactNode)`) where upstream `tree-sitter-typescript` emitted false-positive `ERROR` nodes, and guarded `RecordDocumentDiagnostics` with `SymbolFlags.HasParseIssues` so genuine syntax warnings are recorded once per file.
- **Aligned Per-Project Layer 3 & Layer 4 Progress Logs (`PipelineLoggers`, `Layer3SyntacticAnalyzer`, `Layer4SemanticAnalyzer`)**: Unified Layer 3 and Layer 4 per-project log lines (`Scanning project k/N: <Name> (<Files> files)...` and `Enriched project k/N: <Name>...`) on every project with matching 1-to-1 indices and without redundant percentage suffixes.

## [1.108.0] - 2026-11-27

### Added
- **Intra- & Inter-Procedural Polynomial Complexity Metrics (`ScopeNode`, `FunctionNode`, `LoopSourceKind`, `Layer3LoopComplexityClassifier`, `Layer5ComplexityPropagator`)**: Added syntactic loop-source classification (`Bounded`, `Partitioned`, `Collection`, `Unpartitioned`), disguised $O(N)$ linear-scan counting inside loops (`linear_scan_count`, `loop_linear_scan_count`, `effective_loop_depth`, `has_unpartitioned_loop`), and Tarjan-SCC-condensed inter-procedural loop amplification propagation (`caller_loop_depth`, `transitive_loop_depth`) with full recursion (`DFS`) immunity across `Scope` and `Function` ontology nodes.
- **Polynomial Complexity Semantic Invariant Gates (`SIG-M-R-003`, `SIG-M-R-004`)**: Added two built-in agnostic architectural gates — `SIG-M-R-003` (*Disallow Linear Collection Scans Inside Loops*) and `SIG-M-R-004` (*Inter-Procedural Polynomial Complexity Ceiling*) — to prevent hidden $O(N^2)$ collection scans inside loops and cross-function loop amplification over unpartitioned workspace/lookup collections.

### Fixed
- **Eliminated Hidden Quadratic Hotspots Across Indexing, Post-Index, Gate Engine & Architecture Views (`PostIndexAnalyzer`, `Layer5RuntimeCallBinder`, `Layer5GoSymbolHelper`, `Layer3IncludePathResolver`, `ResourceReconciliationService`, `RouteDictionaryRegistry`, `AstScopeResolver`, `GateExecutionEngine`, `ArchitectureViewEngine`, `Layer4SemanticAnalyzer`)**: Replaced `List.Remove` in loops (`PostIndexAnalyzer.PruneUnverifiedConfigDbEdges`) with single-pass `HashSet` + `RemoveAll`, indexed referencing services by library ID and projects by ID/name/path across database consolidation and `RunInMemoryAsync`, eliminated the non-Go `KnownFiles` fallback scan in `AddGoPackageDirectoryCandidates` and `AppendIncludePathCandidates`, indexed `ServiceCall` edges by `(From, To)` pair and pre-filtered callable host targets in `Layer5RuntimeCallBinder`, added `_resourcesByEngine` / `_resourcesByDbType` indices in `ResourceReconciliationService.ResolveResource`, pre-indexed `archGraph.Nodes` and evidence scopes in `ArchitectureViewEngine`, and removed per-row list allocations and LINQ scans in `GateExecutionEngine.ParseViolations` and `AstScopeResolver`.

## [1.107.3] - 2026-11-27

### Changed
- **Fused Per-Project `L3 + L4 + UploadSubtree + Evict` Streaming Pipeline & Streaming SQLite Bulk Writer (`ProjectStreamingPipeline`, `StreamingBulkLoadSession`, `ProjectSummaryBuilder`, `OntologyUploader`, `PipelineMemoryEvictor`, `SIG-P-B-014`)**: Fused Layer 3 AST parsing, Layer 4 semantic enrichment, subtree persistence, and per-project AST/scope-body eviction into a single streaming loop backed by `StreamingBulkLoadSession` (prepared row-ID `INSERT`/`UPDATE` statements with deferred telemetry/forward edges) and flat `ProjectScanSummary` exports (preserving C# `<InternalsVisibleTo>` and `[assembly: InternalsVisibleTo(...)]` friend assembly visibility), cutting peak scan RAM while retaining full `ScopeNode` and `CallLiteral` fidelity in `graph.db`.

### Fixed
- **Eliminated $O(P_{\text{tf}} \times F_{\text{all}})$ Layer 4 Hang on Large Terraform/Terragrunt Workspaces (`TerraformSemanticEnricher`, `TerraformWorkspaceCache`, `Layer4SemanticAnalyzer`)**: Cached workspace-wide HCL module states, normalized file/directory sets, and duplicate resource short-name indices once per scan in `TerraformWorkspaceCache` (`SharedEnrichmentCache`) instead of rebuilding `AllFiles`/`AllProjects` hash sets and reparsing HCL modules on every Terraform project (~41s/project -> <1ms/project), and replaced linear `IsEnclosedInProject`, `tableIdRemap`, and `SemanticStructure.Children` scans in Layer 4 with $O(1)$ lookups.
- **Eliminated 12-Minute $O(R \times N)$ Layer 5 Global Cross-Reference Bottlenecks (`Layer5GlobalAnalyzer`, `Layer5SymbolCatalogHelper`, `Layer5ImportCandidateResolver`, `Layer3IncludePathResolver`, `Layer5GoSymbolHelper`)**: Indexed bindings by file (`BindingsByFile`) for `TryResolveMediatorMessageDispatch` (replacing full-workspace `BindingsLookup` scans on `.execute`/`.query`/`.send`/`.publish` calls), replaced linear `ProjectsInDepGraph` prefix scans in `FindDepGraphProjectKey` with zero-allocation `ReadOnlySpan<char>` parent-directory probes, indexed global bindings by `(VariableName, ScopeId)` + `BaseTypesByDerived`, and replaced full-workspace `KnownFiles` / `FileScopedSymbols` scans with `FilesByFileName`, `GoFilesByDir`, and `SymbolsByFile` dictionaries.

## [1.107.2] - 2026-11-27

### Fixed
- **Strict Entry-Point Topological BFS Orbital Distribution (`concentricLayout.ts`, `ArchitectureViewEngine.ProjectDependencies.cs`, `ProjectDependenciesView.tsx`, `TopologyAndCycleAnalyzer.cs`)**: Restricted `Orbit 1` (`First Echelon` / `First-Layer Dependencies`) strictly to direct 1-hop neighbors of `Orbit 0` entry points (`App`, `FrontendApp`, `Ingress`) when entry points exist, using the `0 inbound && >0 outbound` root heuristic only as a fallback when no explicit entry points exist, and aligned `Project Dependencies` (`DEPENDS_ON` + `SERVICE_CALL`) and `Project Map` (`TopologyAndCycleAnalyzer`) to the same entry-point topological BFS layering.
- **Single-Flight Binary Download Semaphore & Cross-Window Lock (`binaryManager.ts`, `processManager.ts`)**: Added an in-memory single-flight resolution promise in `BinaryManager.resolveCliBinary` and `ProcessManager.findExecutable` plus a cross-process filesystem lock (`download.lock`) around binary downloads so concurrent startup triggers (`startServer`, `registerMcpServer`, `checkForUpdates`) share a single download instead of downloading the CLI archive in parallel.

## [1.107.1] - 2026-11-27

### Fixed
- **Unified `Function` + `Query` Data Lineage (`McpLineageFormatter`, `McpContextPackBuilder.LineageAndGates`, `inspect_data_lineage.cypher`)**: Retained top-level and unlinked `Query` readers/writers (falling back to `coalesce(fn.name, q.name)` and `q.file_path:q.line` when no `ACCESSED_BY -> Function` edge exists) and unified `Function` and `Query` table accessors across `inspect_data_lineage` and `get_task_context`.
- **Path-Disambiguated Duplicate Class Names in `get_task_context` (`McpContextPackBuilder`)**: Grouped table ownership candidates and `serviceMethods` outlines by `(Owner, FilePath)` instead of bare class short name (appending `(filePath)` when duplicate class names exist across repositories or Python 2/3 copies) and preserved file paths on outbound side effects and inbound callers when line numbers are `0`.
- **Manifestless Leaf `.git` Repository Boundary Fallback (`Layer1PhysicalAnalyzer`, `Layer2BoundariesAnalyzer`)**: Ensured every leaf `.git` repository root containing source files is promoted to its own `Project` boundary by dominant subtree language even when no manifest or single-language heuristic matches directly.
- **PHP `camelCase` String-Keyed Factory & Cross-Repo `include_path` Resolution (`PhpFileParser`, `Layer3SyntacticAnalyzer`, `Layer5GlobalAnalyzer`)**: Executed PHP constant and factory map extraction before method call resolution, expanded `camelCase` factory keys (`$this->datasource('dbPos')` -> `WL_Db_Pos`, `Db_Pos`, `DbPos`, `Pos`) with class-property and inheritance bindings prioritizing known workspace `TypeSymbols`, and added suffix-based `include_path` (`require_once` / `include`) file and symbol resolution across Layer 3 and Layer 5.

## [1.107.0] - 2026-11-27

### Added
- **Interactive 3D Graph Canvas & Project Dependencies View (`UniversalGraph3DCanvas`, `ProjectDependenciesView`, `UniversalGraphMap`, `DomainArchitectureView`)**: Added interactive 3D graph projection modes (`echelon`, `gyro`, `sphere`) alongside 2D layouts in `UniversalGraphMap` and `DomainArchitectureView`, plus a dedicated tiered `Project Dependencies` architecture view (`Core & Foundation Kernel` through `External Packages`) in the VS Code Extension.
- **Project Manifest Single-Pass Ownership Gate (`SIG-P-B-013`)**: Added an architectural invariant gate verifying that project manifests are parsed once inside `IProjectParser` into `ParsedProjectDescriptor` / `ParsedProjectManifestMetadata` with zero direct file reads in Layer 2 boundary orchestration.

### Changed
- **Unified `WorkspaceIndexer.IndexAsync` & Per-Layer Context Decomposition (`WorkspaceIndexer`, `Layer1Context`..`Layer5Context`, `SemanticParseContext`, `IntentContext`, `Layer1Result`..`Layer5Result`)**: Unified full, subtree, and incremental indexing into a single compact `WorkspaceIndexer.IndexAsync` pipeline (`IncrementalScanPlanner`, `DatabasePersistenceWriter`, `FileRegistrySynchronizer`) and replaced the monolithic `ParsingContext` and `.Prev` result chains with narrow per-layer contexts and flat layer results so AST syntax trees, directory indices, and Git registries are deterministically released before Layer 5.
- **Stateless `FileStreamReader` & Scoped `WorkspaceDirectoryIndex`**: Replaced `PhysicalFileStore` with stateless pooled `FileStreamReader` streaming and scoped `WorkspaceDirectoryIndex` directory lookups.
- **Dedicated `CodeExplorer.Intent` Assembly & Central Package Management (`cli/Directory.Packages.props`)**: Extracted `LLamaSharp` local GGUF inference, domain clustering, and model management into `CodeExplorer.Intent` and migrated all 27 .NET projects to NuGet Central Package Management.

### Fixed
- **Callable `SERVICE_CALL` Target Validation (`Layer5RuntimeCallBinder`, `Layer5GlobalAnalyzer`, `PostIndexAnalyzer`, `WorkspaceCoarsener`)**: Blocked inbound `SERVICE_CALL` edges targeting `terraform`, `shell`, `powershell`, `ScriptProject`, `Library`, and `Test` projects, required host/service-name matched targets to expose at least one `Endpoint` or RPC `EntryPoint`, removed unseparated suffix matching (`"actions"` -> `*-github-actions`) and `exactAny` library fallback in `FindMatchingServiceProject`, and rejected generic single-word target tokens (`prod`, `dev`, `roles`, `helm`, `login`, `key_vault`, `config`, `common`, `actions`, `scripts`, `branches`, `infra`, `modules`).
- **`Table` Extraction Hygiene & `shared_table` Cross-Domain Noise Suppression (`ResourceNamingHelper`, `DeclarativeExtendedRules`, `SqlAlchemyLibraryParser`, `NestedSqlParser`, `EndpointSemanticAnalyzer`, `WorkspaceCoarsener`)**: Rejected `Table` identifiers containing newlines/tabs, length `<= 2`, SQL catalog views (`information_schema.*`, `pg_catalog.*`, `sys.*`, `columns`, `tables`, `schemata`, `key_column_usage`, `table_constraints`), dynamic Python argument names (`attrs`), and classless `MatchesClassHierarchyRule` body matches (`*Plugin`), while suppressing unqualified generic table names (`users`, `groups`, `roles`, `events`, `logs`, `tasks`, `jobs`, `items`, `config`, `settings`, `locations`, `metadata`, `audit`), scoping `shared_table` keys by `(schema/db, table)`, capping `unit_degree <= 5`, and applying `1 / log2(2 + unit_degree)` IDF damping in `ce domains` and `ce slice`.
- **Deduplicated `internal_pkg` vs `package_dep` Subgraph Signals (`WorkspaceCoarsener`)**: Deduplicated `(source_unit, target_unit, package_name)` across `Project -[:DEPENDS_ON]-> Package <-[:PRODUCES]- Project` (`internal_pkg`) and `Project -[:DEPENDS_ON]-> Project` (`package_dep`) so internal package dependencies are weighted once under `internal_pkg:<name>`.
- **Loopback `ExternalService` Purge (`PostIndexAnalyzer`)**: Purged `localhost`, `localhost:<port>`, `127.0.0.1`, `0.0.0.0`, and `::1` from persisted `ExternalService` nodes and `Project -[:SERVICE_CALL]-> ExternalService` edges while preserving Layer 3 -> Layer 5 `http://localhost:<port>/...` internal `Endpoint` late-binding.
- **Cached Compiled Wildcard Regexes in `SemanticExtensionRegistry`**: Deduplicated compiled wildcard import patterns across parser instances in a bounded cache and raised the glob match timeout from `100ms` to `5s` to eliminate repeated `DynamicMethod` JIT compilation and spurious `RegexMatchTimeoutException` failures under GC contention.

## [1.106.4] - 2026-11-27

### Changed
- **Zero-Source-Read Folder Walk & On-Demand Per-Project Streaming in Layer 3 (`Layer1PhysicalAnalyzer`, `UnifiedWorkspaceScanPlan`, `Layer3ProjectFileStreamer`, `Layer3SyntacticAnalyzer`, `WorkspaceCandidateEnumerator`)**: Replaced double directory enumeration (`GetFiles()` + `GetDirectories()` / `FileInfo[]`) with a single `FileSystemEnumerable` pass per non-ignored folder (`SinglePassDirectoryReader`) and eliminated the upfront Layer 1 `Streaming physical files` pass over source files — Layer 1 now reads only project manifests while Layer 3 streams, hashes, checks content-level minification, and parses source files on demand per project and immediately evicts file text buffers.

## [1.106.3] - 2026-11-27

### Fixed
- **Multi-Repo Container Scope Finalization & Child Repository File Preservation (`Layer1PhysicalAnalyzer`, `UnifiedWorkspaceScanPlan`, `PhpProjectParser`, `PerlProjectParser`, `PythonProjectParser`)**: Fixed a post-order candidate demotion bug in `v1.106.2` where loose scripts/files in a multi-repository umbrella root caused child repository source files collected after `ownedStartIdx` to be demoted out of `OwnedCandidates`, and deferred final project-scope resolution and candidate file collection to an $O(D)$ in-memory pass over the populated `ScopedDirectoryTreeNode` tree (`0` extra disk reads) while bounding `HasAncestor*Project` checks at `.git` repository boundaries so manifestless PHP, Perl, and Python repositories inside multi-repo workspaces preserve all source and configuration files.

## [1.106.2] - 2026-11-26

### Changed
- **Single-Pass Scoped Directory & Project Boundary Discovery (`Layer1PhysicalAnalyzer`, `Layer2BoundariesAnalyzer`, `GitIgnoreTrieMatcher`, `UnifiedWorkspaceScanPlan`)**: Unified physical directory traversal and project-scope filtering into a single top-down/bottom-up pass with incremental per-folder `GitIgnoreScopeChain` Trie compilation (`GitIgnoreTrieMatcher`), parent-scoped candidate parser filtering (blocking manifestless fallback projects inside owned projects while allowing explicit nested manifests), inline project-scoped file collection, and $O(1)$ bottom-up `SubtreeLanguageCounts` / `DescendantGitRepoCount` / `HasSourceFiles` rollups — eliminating `RefreshContainerProjectParsers`, the separate `CollectCandidateFiles` pass, and Layer 2's duplicate directory forest rebuild.

## [1.106.1] - 2026-11-26

### Fixed
- **Eliminated 2-Minute Layer-1 Pause Between `Discovering directory tree` and `Streaming physical files` (`PhysicalFileStore`, `GitIgnoreMatcher`, `Layer1PhysicalAnalyzer`, `WorkspaceFileFilter`)**: Replaced $O(D^2)$ full-dictionary scans in `PhysicalFileStore.GetCachedDirectChildDirectories` and `EnumerateCachedFilesInSubtree` with an $O(1)$ parent-to-child directory index, indexed `.gitignore` rules by directory scope in `GitIgnoreMatcher` (evaluating only ancestor scopes instead of all rules across 100+ repositories), skipped redundant `MatchDirectProjectParsers` probes in `RefreshContainerProjectParsers`, cached supported file extensions, and parallelized `CollectCandidateFiles`.

## [1.106.0] - 2026-11-26

### Added
- **Multi-Repo Domain Partitioning (`ce domains`)**: Coarsens nested `Project -[:CONTAINS]-> Project` and multi-module repository hierarchies into root units, projects IDF-weighted signals (`DEPENDS_ON`, internal `Package`s, shared `Topic`s & `Table`s, and verified `SERVICE_CALL`s), extracts high in-degree **Shared Platform / Commons** hubs (`--hub-threshold`), isolates standalone repositories via WCC, and partitions bounded-context domains using deterministic **Leiden community detection** (`--resolution`).
- **Task-Focused Subgraph Slicing (`ce slice <seeds...>`)**: Runs **Personalized PageRank (PPR)** with automatic hub dampening from 1+ seed repositories, services, `/endpoint` routes, or database tables (`--max-repos`, `--alpha`), and optionally writes a ready-to-open VS Code multi-root `.code-workspace` file (`--write-workspace`).
- **Provenance Metadata on Cross-Project Edges (`Relationship`)**: Added `reason` (`package_dep`, `local_project_ref`, `submodule_lib`, `runtime_http`, `runtime_entrypoint`, `runtime_host`), `source_dep`, and `matched_endpoint` properties on cross-project relationships.

### Fixed
- **Ecosystem-Scoped `Project -[:DEPENDS_ON]-> Project` Resolution (`Layer2BoundariesAnalyzer`, `ProjectNodeFactory`)**: Enforced strict package ecosystem compatibility (`npm`, `jvm`, `pypi`, `nuget`, `go`, `cargo`, `composer`, `cpan`, `rubygems`, `terraform`), preserved full `@scope/pkg` npm and `groupId:artifactId` Maven/Gradle coordinates without short-name stripping (`@actions/core` never matches a Java `core` module), and blocked generic directory short names (`core`, `common`, `src`, `lib`, `service`, `utils`) from registering unscoped package aliases.
- **Separation of Runtime HTTP `SERVICE_CALL` from Build-Time `DEPENDS_ON` (`Layer5GlobalAnalyzer`, `Layer5RuntimeCallBinder`)**: Emitted verified cross-service HTTP/RPC bindings as `SERVICE_CALL` rather than `Project -[:DEPENDS_ON]-> Project`, excluded `Test` callers and `Library`/`Test` targets from runtime service-call synthesis, and required either an explicit host/service-name match or `>= 2` non-generic static route segments for cross-repository HTTP calls.

## [1.105.4] - 2026-11-26

### Fixed
- **Layer 1 Physical Scan Progress Reporting Every 1,000 Files (`Layer1PhysicalAnalyzer`, `PipelineLoggers`)**: Added periodic progress logs and UI notifications every `1,000` files during both directory tree discovery (`Discovering directory tree: X files across Y folders...`) and parallel physical file streaming (`Streaming physical files: X/Total (Z%)...`), eliminating silent startup pauses on large multi-hundred-project workspaces.
- **SQLite Fresh Bulk-Load Edge Cleanup & Conflict Clause Alignment (`SqliteGraphClient`, `SqliteGraphClient.BulkLoad`)**: Cleared `edges` alongside `nodes` before fresh bulk-load commits and aligned `ON CONFLICT(from_id, kind, to_id)` with `idx_edges_from_kind_to`.

## [1.105.3] - 2026-11-26

### Fixed
- **Multi-Manifest Project Language Detection (`PythonProjectParser`, `Layer2BoundariesAnalyzer`)**: Prevented root `requirements.txt` (or tooling `pyproject.toml`) from overriding `package.json` + `tsconfig.json` in TypeScript/JavaScript repositories with `0` `.py` files, and ranked coexisting primary project parsers by actual source file count in the subtree.
- **Database Extraction Noise & First-Class Snowflake Support (`ConfigurationParser`, `ResourceNamingHelper`, `Layer3FileSignalEnricher`, `NestedSqlParser`, `PostIndexAnalyzer`)**: Fixed `oauth2` keys matching `h2` (`realms/.../protocol/openid-connect/token` misclassified as H2), rejected generic config/identifier/placeholder tokens (`self`, `url`, `uri`, `src`, `string`, `driver-class-name`, `template-connection-url`, `project_0`..`project_9`) and unexpanded YAML/Ansible templates, and added first-class `Snowflake` (`analytics`) engine recognition.
- **ExternalService Extraction Noise (`NetworkEntityValidator`, `ConfigurationIndex`, `EndpointSemanticAnalyzer`, `AngularOidcLibraryParser`)**: Filtered config property keys (`metadataUrl`, `tokenIssuerPrefix`, `token-url`, `token`, `scope`, `*-base-url`, `*PriUrl`), unresolved member expressions (`self.*`, `args.*`), UI/doc words and semver strings (`More info`, `home`, `icon`, `wrong`, `0.0.1`, `" conda"`), and placeholder domains (`test.com`, `example.com`, `your-org.*`), while normalizing colon-delimited config keys (`destination:endpoints:elasticsearch` -> `elasticsearch`).
- **Table Extraction Noise & Schema Separator Recovery (`SqlAlchemyLibraryParser`, `ResourceNamingHelper`, `SqlFileParser`, `BaseSqlParser`, `EndpointSemanticAnalyzer`)**: Guarded Python `Table(...)` against CLI display table libraries (`rich.table`, `prettytable`) and suppressed `"SQLAlchemy: Table"` fallbacks, rejected invalid SQL table tokens (`PYTHONPATH" =`, `for`, `com`, `Old`, unparsed template fragments), and recovered missing `.` separators on `PUBLIC`/`DBO`-prefixed table names (`PUBLICoutbox_event_audit` -> `PUBLIC` + `outbox_event_audit`).
- **Java Multi-Module Gradle & Maven Role Classification (`JavaProjectParser`, `ProjectEntityClassifierRegistry`)**: Restricted `Service` classification in multi-module Gradle and Maven repositories to subprojects with an executable boot/application plugin, `Dockerfile`, or runnable `@SpringBootApplication`/`main` entrypoint, classifying shared `/core/*` submodules as `Library` and `unit-test` / `*-test-utils` submodules as `Test`.

## [1.105.2] - 2026-11-26

### Fixed
- **Python 3.11+ / 3.14 Syntax Support (PEP 758 & PEP 646)**: Updated the bundled ABI-14 `tree-sitter-python` grammar (`vmikhailov/tree-sitter-python`) and `PythonSyntaxConverter` to parse unparenthesized comma-separated `except` and `except*` clauses (`except E1, E2, E3:`) and starred unpacking expressions inside subscript brackets (`np.r_[*[...]]`, `Generic[*Ts]`) with zero false `ScanIssue`s.
- **Terraform / HCL Multiline Tuple & Comprehension Continuation (`HclParser`)**: Fixed binary operator continuation (`&&`, `||`, `==`, `!=`, ternary `? :`, postfix `...`) following multiline `[...]` tuples, `[for ... in ... : ...]` comprehensions, and `func([...])` calls inside `.tf` and `.tftest.hcl` `assert` blocks.
- **`ce doctor` Large-Graph Query Performance & `--timeout` Flag (`WorkspaceDoctorService`, `DoctorOptions`)**: Replaced unlabelled `(p)` scans and full-graph 4-hop `Type -> Function` joins in `ce doctor --gaps` with indexed `:Workload`/`:Module`/path lookups and targeted `LIMIT 1` probes so ~1M-node / 2M-edge graphs complete in milliseconds, and added `--timeout <seconds>` (default `60`s).

## [1.105.1] - 2026-11-26

### Fixed
- **Layer-2 Package Alias Priority (`Layer2ProjectParser.RegisterPackageAlias`)**: Prevented `Test` projects (e.g. duplicated repositories under `test/`) from overwriting production libraries/services in `PackageToProjectMap` during directory scanning, and prioritized explicit `Library` projects when resolving package aliases so cross-project `DEPENDS_ON` and Layer-5 library-to-service lifting stay intact.
- **TypeScript / NestJS Library Classification (`TypeScriptProjectParser.Manifest`)**: Preserved `is_library` and `manifest_type: library` for web-framework libraries (e.g. NestJS shared listener libraries) that declare `peerDependencies`, `publishConfig`, `npm publish` scripts, or `exports`/`types`/`typings` without a primary app launch script (`start`/`start:prod`/`serve`), while keeping minimal apps with only `main` classified as services.

## [1.105.0] - 2026-11-26

### Added
- **Google Web Toolkit (GWT) Support (`GwtXmlParser` + `GwtLibraryParser`)**: Parses `*.gwt.xml` module descriptors (`<entry-point>`, `<servlet>`, `<inherits>`) and `*.ui.xml` UiBinder templates (companion view class, `<ui:with>`, `<ui:style>`), plus `@RemoteServiceRelativePath`, `RemoteServiceServlet`, and `ActionHandler` RPC endpoints.
- **Groovy File Parser (`GroovyFileParser`)**: Parses `*.groovy` source and build/automation scripts to extract imports, classes/traits/interfaces/enums, methods, and call sites.

### Fixed
- **Facelets XHTML & Seam EL Call Resolution (`FaceletsXhtmlParser`, `SeamLibraryParser`, `Layer5GlobalAnalyzer`)**: Resolved `@Name("...")` / `@Named("...")` backing-bean aliases in Layer 5 (`USES_TYPE` and `CALLS`), expanded JavaBean EL property expressions (`#{bean.totalDocuments}` -> `getTotalDocuments` / `isTotalDocuments`), preserved exact template line numbers, and attached edges directly to the view `File` and `Endpoint` nodes.
- **Seam `components.xml` Graph Wiring (`SeamXmlParser`)**: Fixed `<component class="..."/>` and `<event type="..."/>` references to emit `USES_TYPE` instead of FK-only `REFERENCES`, and extracted `<resteasy:application resource-path-prefix="..."/>` endpoints and JMS queue references.
- **Hibernate GenericDAO & Session Write Lineage (`SpringDataRepositoryHelper`, `JpaLibraryParser`)**: Registered `@Entity` classes without explicit `@Table(name = "...")`, matched generic DAO / `EntityHome` classes (`extends AbstractDAOImpl<Entity, ID>`), added `makePersistent` / `makeTransient` / `saveOrUpdate` write prefixes while excluding `createQuery` / `createCriteria` query factories, and resolved direct `Session` / `EntityManager` write calls.

## [1.104.0] - 2026-11-26

### Added
- **Pluggable Declarative L4 YAML Detectors (`.codeexplorer/detectors/*.yaml`)**: Teams and AI agents can now author workspace-scoped (`.codeexplorer/detectors/`) and global (`~/.codeexplorer/detectors/`) Layer-4 framework and library detectors in YAML without modifying or recompiling C# code. Supports all 10 `DeclarativeSemanticExtension` rule families (`annotation_endpoints`, `inbound_route_calls`, `outbound_http`, `sql_sinks`, `orm_tables`, `messaging_brokers`, `data_store_access`, `service_call_sinks`, `annotation_sinks`, `class_hierarchy_sinks`), canonical language aliases, Layer-2 project role classification (`library_role`), `ce doctor` package coverage integration, strict ontology/ReDoS validation, explicit `override: true` protection against accidental shadowing of built-in imperative detectors, scan-scoped workspace isolation, and automatic incremental cache invalidation (`detectors_hash`).
- **`ce detector` CLI Command (`list | validate | schema`)**: Added `ce detector list` (`--custom`, `-l <lang>`, `-f table|json|yaml`), `ce detector validate` (`--strict`), and `ce detector schema` (`--template`, JSON Schema 2020-12) for inspecting, validating, and generating declarative YAML detectors.

## [1.103.0] - 2026-11-26

### Added
- **Liquibase XML Changelog Parser (`LiquibaseXmlParser`)**: Parses `<databaseChangeLog>` XML files (`*changelog*.xml`, `/changelogs/`, `/liquibase/`) to extract DDL `Table` nodes (`createTable`, `addColumn`, `dropTable`, `renameTable`, `modifyDataType`, `createIndex`, constraints, DML), foreign-key `REFERENCES` edges, inline `<sql>` queries, and `<sqlFile>` / `<include>` references.
- **JBoss Seam 2 Support (`SeamLibraryParser` + `SeamXmlParser`)**: Extracts `@Name` component exports, `@In`/`@Out` dependencies, `@Observer`/`@RaiseEvent`/`Events.raiseEvent` event bus `Topic` links, plus XML routing and wiring from `pages.xml`, `urlrewrite.xml`, and `components.xml`.
- **JSF / Facelets XHTML Parser (`FaceletsXhtmlParser`)**: Parses `*.xhtml` views to extract page `Endpoint` routes, `<ui:composition>`/`<ui:include>` template links, navigation outcomes, and EL backing-bean bindings (`#{bean.action}`).

### Fixed
- **Global `WEB-INF` Exclusion Bug**: Removed `"WEB-INF"` from `ColdFusionProjectParser.ExcludedFolders`, which previously caused `WorkspaceFileFilter` to skip `WEB-INF/` descriptors (`pages.xml`, `components.xml`, `urlrewrite.xml`, Facelets templates) across all Java EE repositories.
- **`ce doctor` Coverage Attribution**: Fixed `Endpoint`/`Database`/`Table` project attribution by matching Layer 4 semantic module names and honoring `IProjectParser.ManifestExtensions` (eliminating false `.csproj` extension gaps and false `MissingEndpoints` on Java web modules).

## [1.102.0] - 2026-11-26

### Added
- **Self-Improvement Diagnostics Command `ce doctor` (`WorkspaceDoctorService`, `DoctorCommandHandler`, `DoctorOptions`)**:
  - Added `ce doctor` to inspect workspace index health, grouped `ScanIssue` parsing/visitor errors (`--issues`), and parser/framework coverage gaps (`--gaps`): unhandled code/markup file extensions (including compound suffixes like `.gwt.xml`), unhandled XML dialects (root element + `xmlns` via XXE-safe `XmlReader`, e.g. Liquibase, Seam 2, JSF/Facelets), unmatched external framework/library packages against `SemanticExtensionRegistry`, and graph coverage anomalies (e.g. web/DB/messaging projects with 0 extracted endpoints/tables/topics).
  - Added `--report` / `--anonymize` (redacting file paths and project names for NDA-safe sharing), `-f text|markdown|yaml|json`, and `-o <path>` file export.

---

## [1.101.4] - 2026-11-26

### Fixed
- **Multi-Language Outbound AST Slot & Type Preservation (`RouteDictionaryRegistry`, `HttpClientLibraryParser`, `GoAstHelper`, `DeclarativeOutboundAndSecurityHelper`, `PythonAstHelper`, `AstHelper.Routes`)**:
  - Updated outbound HTTP client extractors across C# (`$"..."`, `+`), Go (`fmt.Sprintf`), Java (`RestTemplate` / `WebClient` concatenation), Python (`f"..."`), and TypeScript (`` `...` ``) along with `RouteDictionaryRegistry` (`PreserveWholeSegmentPlaceholders`, `RecordRawTemplate`, `ResolveTemplatePath`) so `ExternalServiceNode.CanonicalRoute` preserves exact variable names and inferred AST parameter types (`/api/v1/bundles/{bundleId:uuid}`, `/api/v1/bundles/{bundleId:string}/orders/{orderId:int}`) while maintaining legacy `/*` paths on `ExternalServiceNode.Path` for backward compatibility.
- **Zero-Regex Bijective Canonical Sub-Parsers for Topics, SQL Tables, DSNs, and RPC Contracts (`TopicCanonicalParser`, `TableCanonicalParser`, `DsnCanonicalParser`, `RpcCanonicalParser`, `EndpointSemanticAnalyzer`)**:
  - Added 4 zero-regex (`ReadOnlySpan<char>`) bijective canonical sub-parsers in `CodeExplorer.Core/Parser/Canonical/` and enriched `TopicNode` (`canonical_topic`, `canonical_shape`), `TableNode` (`canonical_table`, `canonical_shape`), and `DatabaseNode` (`canonical_dsn`, `canonical_shape`) without mutating static entity or table names.
- **Canonical Target Grounding & Cross-Service Endpoint Parameter `FLOWS_TO` Dataflow (`SemanticTargetGrounder`, `SemanticArgumentPropagator`)**:
  - Indexed `EndpointNode` and `TopicNode` by `CanonicalShape` in `SemanticTargetGrounder` with parameter type compatibility checks, and added `PropagateCrossServiceEndpointParameterFlows` in `SemanticArgumentPropagator` to link caller route parameters (`ParameterNode`) to matched endpoint handler parameters (`ParameterNode`) via `FLOWS_TO` across `CALLS_ENDPOINT` boundaries.

---

## [1.101.3] - 2026-11-26

### Fixed
- **Zero-Regex Bijective Canonical Route Normalization & $O(1)$ Layer 5 Hash-Join (`RouteCanonicalParser`, `EndpointSemanticAnalyzer`, `Layer5GlobalAnalyzer`, `EndpointScoringEngine`)**:
  - Added `RouteCanonicalParser` (`ReadOnlySpan<char>`, zero regexes), `RouteParamType`, and `RouteDialect` to normalize route templates across ASP.NET (`{id:guid}`), Express/NestJS/Gin (`:id`, `:id(int)`), Flask/Django (`<int:id>`, `<path:subpath>`), Next.js/SvelteKit (`[id]`, `[...slug]`), and outbound client calls (`/users/42/orders`, `/users/${userId}/orders`) into a bijectively reversible canonical grammar (`{name:type}` / `{=literal:type}` / `{*name:path}`) and structural shape (`canonical_shape`, e.g. `/users/{}/orders`) without mutating static segment names (`/users` $\neq$ `/user`).
  - Enriched untyped route parameters with handler parameter types extracted from AST method signatures (`Guid`/`UUID` -> `uuid`, `int`/`int64` -> `int`, `ParseUUIDPipe` -> `uuid`) and verified parameter type compatibility during endpoint scoring and Layer 5 late binding, disambiguating typed endpoint overloads (`GET /users/{id:int}` vs `GET /users/{id:guid}`).
  - Indexed endpoints by `CanonicalShape` in `Layer5GlobalAnalyzer` and cached parsed `CanonicalRoute` instances on `EndpointMatchCandidate`, accelerating `EndpointScoringEngine` by `5.34x` and Layer 5 late-binding by `86.0x` on 2M candidate pairs.
- **Architectural & Platform Semantic Invariant Gates Hardening (`SIG-C-R-002`, `SIG-M-R-002`, `SIG-S-I-001`, `SIG-M-I-006`, `SIG-P-B-012`)**:
  - Replaced unbounded static `ConcurrentDictionary` caches in library parsers and `ArchitectureViewEngine` with scan-scoped / bounded caches (`SIG-C-R-002`), eliminated sync-over-async calls in storage and analysis (`SIG-M-R-002`), converted manual quote-escaping queries to parameterized bindings (`SIG-S-I-001`), promoted inline static regex calls to compiled regexes with explicit timeouts (`SIG-M-I-006`), and replaced ad-hoc Cypher string splitting with `CypherQueryParser.Parse` (`SIG-P-B-012`).

---

## [1.101.2] - 2026-11-26

### Fixed
- **Go Selector Call Receiver Preservation, Implicit Interface Dispatch & Package-Qualified Types (`Reference`, `GoFileVisitor`, `GoFileParser`, `Layer5GoSymbolHelper`)**:
  - Preserved explicit `ReceiverName` across C# `with` record clones on unqualified `Reference.TargetName`, fixing a bug where package-qualified calls like `errors.New(...)` lost their package receiver and resolved via same-project fallback to Go constructors (`store.New` -> `initPG` / `initSQLite`), polluting C3 endpoint dependencies with schema DDL queries.
  - Added structural Go interface satisfaction (`ResolveImplicitGoInterfaces`) so method calls on Go interfaces (e.g. `SessionStore.RevokeSession`) link to implementing structs (`Store.RevokeSession`), and avoided synthesizing duplicate `Type` nodes in sibling receiver-only `.go` files.
  - Qualified cross-package Go type references (`*auth.Manager` vs `*eastereggs.Manager`) while skipping `UsesType` edges on external/stdlib Go package types (`*http.Client`), and resolved `go.mod` paths relative to `absoluteWorkspacePath` across single-binary and multi-binary layouts.
- **Zero-Argument `URL.Query()` SQL Filtering & Test Query Scoping (`DeclarativeSemanticExtension`, `EndpointSemanticAnalyzer`, `ArchitectureViewEngine`)**:
  - Excluded zero-argument `.Query()` calls and `*.URL.Query()` receivers from SQL sink and datastore rules (eliminating false `PostgreSQL: Query` nodes on Go `net/http` / `net/url`), and propagated `is_test` onto `QueryNode` so `*_test.go` queries do not leak into C3 component maps.
- **Automatic Incremental `ce scan` Invalidation & Parallel Pipeline Thread Safety (`WorkspaceIndexer`, `SqliteGraphClient`, `ParsingContext`)**:
  - Persisted `indexer_version` in the SQLite `metadata` table and automatically triggered a clean full rescan (`clear: true`) when `ce scan` detects a newer CLI indexer binary on an unchanged workspace.
  - Synchronized concurrent `ParsingContext` dependency and symbol collection mutations during parallel Layer 3 semantic enrichment, and moved cross-layer registries (`ResourceReconciliationService`, `SemanticExtensionRegistry`) into layer-neutral pipeline/parser directories.
- **`inspect_data_lineage` Query Latency Optimization (`CypherQueryParser`, `McpLineageFormatter`)**:
  - Added a bounded AST parse cache in `CypherQueryParser` and optimized multi-branch lineage union queries with `UNION ALL`, keeping `inspect_data_lineage` well under the 50 ms SLA on 100k-node graphs.

### Removed
- **`PeerMesh` & `COORDINATES_WITH` Ontology Concept**:
  - Removed the synthetic `PeerMesh` Layer 4 entity and `COORDINATES_WITH` relationship across CLI analyzers, storage, VS Code extension webviews, ontology documentation, and website topology views.

---

## [1.101.1] - 2026-11-25

### Fixed
- **Go Standard `cmd/<bin>/main.go` Module Layout & Cross-Package Symbol Resolution (`GoProjectParser`, `GoFileVisitor`, `Layer5GlobalAnalyzer`)**:
  - Kept single-binary Go modules (`go.mod` + `cmd/<app>/main.go` + `internal/*` without a root `main.go`) as one unified `Project` instead of splitting `cmd/<app>/main.go` into an isolated binary project, while linking `LocalDependencyPaths` from multi-binary `cmd/*` subprojects back to the parent module.
  - Added Go UAST package-import namespace specifiers, struct field/method-receiver/parameter/short-var (`:=`) type bindings, chained field receiver resolution (`s.store.SaveHistory`), sibling package file method resolution, and `USES_TYPE` extraction across struct fields, signatures, and composite literals, eliminating false-positive `dead_code` findings on live exported Go constructors, structs, and route handlers.
- **`get_service_contracts` Ingress Endpoint Discovery & Multi-Database Go Driver Canonicalization (`ArchitectureViewEngine`, `ResourceSemanticAnalyzer`, `ResourceNamingHelper`, `GoSqlite3LibraryParser`)**:
  - Expanded `GetServiceContractsAsync` to resolve `Endpoint` nodes across `EXPOSES`, `DECLARED_IN`, and `IMPLEMENTED_BY -> Project` paths, and inferred `net/http` framework metadata for Go standard-library HTTP services.
  - Added `pgx`, `lib/pq`, `pgdriver`, and `modernc.org/sqlite` / `glebarez/sqlite` / `zombiezen.com/go/sqlite` driver matching, normalized `PostgreSQL (pgx)` engine names in `ResourceNamingHelper.NormalizeEngineName`, and resolved file-scoped drivers for `database/sql` so services combining `pgx` and `SQLite` retain both databases.
- **C3 Endpoint-to-DDL Over-Approximation & Raw-SQL Data Lineage (`GoFileVisitor`, `EndpointSemanticAnalyzer`, `DiagramExporter`)**:
  - Fixed `GoFileVisitor` route handler `ImplementedBy` references (including middleware-wrapped handlers like `mux.HandleFunc("POST /api/...", s.withAuth(s.handleAsk))`) and suppressed fallback `ExposedBy` edges from `EndpointNode` to the enclosing route-registration constructor (`NewServer`), preventing unrelated endpoints (e.g. `POST /api/auth/logout`) from inheriting `CREATE TABLE` schema-init queries in C3 views.
  - Extended `DiagramExporter.GenerateDataLineageDiagramAsync` (`view: "lineage"`) with `projectFilter` scoping and raw-SQL `Function` / `Type` / `Query` (`READS_FROM`, `WRITES_TO`, `DEFINES`) table lineage alongside ORM `PERSISTED_IN` mappings.

---

## [1.101.0] - 2026-11-25

### Added
- **Cross-File Route Prefix Resolution for Go, FastAPI, and Express (`ConstantRegistry`, `GoAstHelper`, `FastApiLibraryParser`, `PythonAstHelper`, `ExpressLibraryParser`)**:
  - **Go Package-Scoped Constant Resolution & Chained Receiver Unwrapping**: Added `ConstantRegistry.RegisterPackageScoped` / `TryResolvePackageScoped` keyed by package directory with ambiguity guards, and chained call-receiver unwrapping (`r.server.Router().Fiber().Post(...)`) in `GoAstHelper.ResolveRoutePrefix`.
  - **FastAPI Cross-Module `include_router` Mount Resolution**: Added `PythonAstHelper.CollectImportTargets` to resolve aliased (`from a.b import router as r`), plain (`from a.b import r`), and relative (`from .routers import ofp`) imports so `include_router(..., prefix=...)` binds mount prefixes to the declaring module path.
  - **Express Factory-Call Mount Resolution**: Extended `ExpressLibraryParser` to resolve factory-mounted routers (`app.use('/data/', serve_data.init(options))`, `app.use(mount, serve_font(options))`) from local relative modules while ignoring external npm middleware packages.
- **Uniform `route` Property on `EndpointNode` & Single-Pass Generic DB-Wrapper Signal Detection (`EndpointSemanticAnalyzer`, `Layer3FileSignalEnricher`, `ResourceSemanticAnalyzer`)**:
  - Populated `route` alongside `route_template` on `EndpointNode` (`coalesce(ep.route_template, ep.route)` across projections and MCP context packs).
  - Added single-pass Layer 3 SQL call-shape, SQL-literal (excluding Salesforce SOQL lookalikes), and schema-qualified table candidate signals (`HasSqlClientCallShape`, `HasSqlLiteralEvidence`, `SqlSchemaCandidates`) for architecture-neutral in-house database wrapper detection in Layer 4.

---

## [1.100.0] - 2026-11-24

### Added
- **Layer 3 Control & Resource `Scope` Ontology (`ScopeNode`, `ScopeKind`, `Layer3ScopeTreeEnricher`)**:
  - **Replaced `CatchClause` with Generalized `Scope` Entity (`ScopeNode`, `ScopeKind`)**: Replaced the single-purpose `CatchClauseNode` in Layer 3 (`Syntax Structure`) with a strongly-typed `ScopeNode` (`{workspaceId}:scope:{filePath}:{kind}:{line}:{col}`) and `ScopeKind` enum (`try`, `catch`, `finally`, `loop`, `branch`, `resource`, `lock`, `unsafe`, `task_spawn`), preserving backward compatibility for `:CatchClause` queries via `OntologyEnumMaps`.
  - **Hierarchical Scope Containment & Execution Cost Tracking (`Layer3ScopeTreeEnricher`)**: Builds nested `Function -[:DECLARES]-> Scope` and `Scope -[:CONTAINS]-> Scope` trees across control-flow and resource blocks (`try` / `catch` / `finally`, `for` / `foreach` / `while` / functional iteration loops, `if` / `switch` branches, `using` / `await using` / `defer` resources, `lock` / `synchronized` critical sections, and `goroutine` / `Task.Run` / `spawn` task spawns), tracking `depth`, `loop_depth`, `await_count`, `branch_count`, `target_type`, `is_async`, `is_empty`, `has_comment`, and `statement_count`.
  - **Function-Level Complexity & Async-in-Loop Metrics (`FunctionNode`)**: Enriched `FunctionNode` with `cyclomatic_complexity`, depth-weighted `cognitive_complexity`, `max_nesting_depth`, `max_loop_depth`, and `loop_await_count`.
  - **Scope Starter Gates (`StarterGateTemplates`)**: Added starter gates `SIG-SCOPE-001` (`scope-no-sequential-await-in-loop.yaml.example`), `SIG-SCOPE-002` (`scope-cognitive-complexity-ceiling.yaml.example`), and `SIG-SCOPE-003` (`scope-no-resource-or-await-inside-loop-or-lock.yaml.example`), and updated `SIG-M-I-005` (`No Empty Catch Blocks`), `SIG-SEC-005`, and `find_refactor_empty_catches.cypher` to query `Scope { kind: 'catch' }`.

---

## [1.99.0] - 2026-11-24

### Added
- **Compiled Reverse Call-Chain Trie & `Superpower` Island-Grammar Call-Chain Combinators (`CodeExplorer.Core`, `CompiledCallChainTrie`, `DeclarativeCallChainCombinators`, `CompiledDeclarativeRuleIndex`)**:
  - **Project-Compiled Call-Chain Reverse Trie (`CompiledCallChainTrie`)**: Compiles all declarative library rules (`InboundRouteCallRules`, `DataStoreAccessRules`, `MessagingBrokerRules`, `ServiceCallSinkRules`, `SqlSinkRules`, `OutboundHttpRules`) of a single extension or project-fused library bundle into a zero-allocation reverse call-chain tree automaton (`FrozenDictionary<string, TrieTerminalAction[]>.AlternateLookup<ReadOnlySpan<char>>` root terminals + `ulong` bitmask selector transitions).
  - **Multi-Hop Fluent, Variable-Split & Nested Callback Chain Resolution**: Evaluates arbitrary-depth fluent database/ORM chains (`db.table("orders").where(...).andWhere(...).update(...)`), variable-split query/collection handles (`const q = db.table("invoices").where(...); await q.delete()` via `SyntaxDocument.AllVariables`), chained and nested callback HTTP route groups (`router.group("/api/v1").group("/orders").post("/cancel")`, `app.route("/api/v3", r => r.group("/users", u => u.delete("/purge")))`), fluent outbound HTTP client builders (`webClient.post().uri("...").header(...).retrieve()`), and nested messaging builders (`pulsar.newMessage().topic("...").sendAsync()`, `sns.publish(PublishRequest.builder().topicArn("...").build())`) in a single `O(L)` inward pass from the outermost call node.
  - **Precise `READS_FROM` vs `WRITES_TO` Differentiation & Target Extraction**: Extended `DataStoreAccessRule`, `InboundRouteCallRule`, `OutboundHttpRule`, and `MessagingBrokerRule` with `TargetSelectorMethods`, `ReadMethodNames`, `WriteMethodNames`, `GroupMethodNames`, `ResolveFluentChains`, and `ResolveChainedRouteGroups`, plus generic type argument (`session.Query<Customer>()` -> `Customer`) and class literal (`mongo.find(q, Invoice.class)` -> `Invoice`) entity extraction.
  - **`Superpower` Island-Grammar Combinator Engine (`DeclarativeCallChainCombinators`, `DeclarativeCallChainAstHelper`)**: Added zero-allocation `TokenListParser<CallChainTokenKind, T>` island-grammar combinators with thread-static step and token array pooling and `SyntaxStringPool.Intern` string deduplication.

---

## [1.98.0] - 2026-11-23

### Added
- **313+ Multi-Language Library Parsers & 717-Repository Validation Corpus (`CodeExplorer.Parsers.*`, `scripts/`)**:
  - **Java (`CodeExplorer.Parsers.Java`)**: Implemented full declarative lineage for `SpringDataRedis` and `SpringDataElasticsearch`, and added 9 new library parsers covering `Quartz / JobRunr / ShedLock`, `Camunda / Zeebe / Flowable / Temporal`, `Netflix DGS / GraphQL Java`, `Javalin / Helidon / Armeria / Ratpack`, `Cassandra / Neo4j / Couchbase`, `RocketMQ / NATS / ActiveMQ / JMS`, `MyBatis-Plus / QueryDSL / Blaze-Persistence`, `Spring Security / OAuth2 / Keycloak`, and `Micrometer / OpenTelemetry / HikariCP / Flyway / Liquibase / MapStruct`.
  - **Kotlin (`CodeExplorer.Parsers.Kotlin`)**: Implemented full AST and declarative extraction across all 10 Kotlin library parsers (`KtorServer`, `KtorClient`, `Exposed`, `Ktorm`, `Koin`, `KotlinxSerialization`, `SpringCloudStreamKotlin`, `ArrowKotlin`, `GraphQlKotlin`, `MicronautKotlin`), and added `SpringBootKotlinLibraryParser`, `AiCloudSdkKotlinLibraryParser` (`Koog / LangChain4j / AWS / GCP SDK`), and `RealmRoomKMongoKotlinLibraryParser`.
  - **C# (`CodeExplorer.Parsers.CSharp`)**: Implemented `StripeLibraryParser` and added `SqlKataRepoDbLibraryParser`, `FusionCacheDotNetLibraryParser`, `AkkaProtoActorBrighterLibraryParser`, `ElsaWorkflowCoreLibraryParser`, and `IdentityOpenIddictCasbinOcelotLibraryParser`.
  - **TypeScript (`CodeExplorer.Parsers.TypeScript`)**: Added `ElysiaH3NitroAdonisTsLibraryParser` (`Elysia`, `H3`, `Nitro`, `AdonisJS`, `Feathers`) and `AgendaTriggerMastraDiTsLibraryParser` (`Agenda`, `Trigger.dev`, `Mastra`, `Inversify`, `TSyringe`).
  - **Python (`CodeExplorer.Parsers.Python`)**: Added `DjangoNinjaBlackSheepRobynFalconLibraryParser`, `BeaniePiccoloPrismaDuckDbPythonLibraryParser`, and `TaskiqHueyFaustNatsGraphQlPythonLibraryParser`.
  - **Go (`CodeExplorer.Parsers.Go`)**: Added `HertzGoFrameIrisHumaGoaLibraryParser`, `SquirrelBobSqlBoilerCacheKvGoLibraryParser`, and `FranzGoNsqPulsarCronAuthGoLibraryParser`.
  - **Rust (`CodeExplorer.Parsers.Rust`)**: Added `PoemSalvoWarpLocoRustLibraryParser`, `RedisMongoNoSqlRustLibraryParser`, `GraphQlWebSocketRustLibraryParser`, and `JobsActorsAiRustLibraryParser`.
  - **717-Repository Validation Corpus (`scripts/multilang-repositories.json`, `scripts/run-multilang-validation.ps1`)**: Validated 717 open-source repositories across Java, Kotlin, C#, TypeScript, Python, Go, and Rust (`100%` pass rate across `829,817` source files, `17.9M` nodes, and `43.2M` relationships).
- **Layer 4 Data Sensitivity & Security Starter Gates (`CodeExplorer.Core`, `CodeExplorer.Gates`, `CodeExplorer.Indexing`)**:
  - Added `DataSensitivity`, `FileNode` directive tracking, Django REST Framework authorization enrichment, and starter security gates `SIG-SEC-002..005`.

### Fixed
- **Core Parser & Layer 2/3/5 Performance and Reliability Fixes (`CodeExplorer.Core`, `CodeExplorer.Indexing`, `CodeExplorer.Parsers.CSharp`, `CodeExplorer.Parsers.Go`)**:
  - Fixed an infinite token loop in `BaseSqlParser.ParseSingleCte` and `BaseSqlParser.Schema` when parsing malformed SQL CTE column lists by guaranteeing cursor advancement on unrecognized tokens.
  - Fixed a `NullReferenceException` in `ConstantRegistry.ExtractProjectName` when `Urn.DeclaringFilePath` is whitespace, and fixed an `ArgumentException` in `Layer2BoundariesAnalyzer.RelativizeSourceReachability` when multiple absolute paths normalize to the same relative directory key.
  - Eliminated `O(N^2)` full-file text scanning in `GrpcCSharpLibraryParser.IsGrpcClientCall` and `O(N^2)` AST `Descendants()` traversal in `GrpcGoLibraryParser` by short-circuiting on `O(1)` receiver/parameter checks first.
  - Memoized `Layer5GlobalAnalyzer.TryResolveFunctionInCandidateFile` across all barrel re-export (`export * from`) depths with cycle detection, and replaced `O(M^2)` overload deduplication in `DeduplicateSameFileOverloads` with `O(M)` `HashSet` lookup.

---

## [1.97.0] - 2026-11-22

### Added
- **Layer 4 Behavioral Ontology Expansion — Cache, Transactions, Policies, Jobs & Table Ownership (`CodeExplorer.Core`, `CodeExplorer.Cypher`, `CodeExplorer.Indexing`, `CodeExplorer.Gates`)**:
  - **Phase 1 — Cache Regions & Invalidation Lineage (`CacheNode`, `CacheLineageEnricher`)**: Added Layer 4 `Cache` entity (`sub_kind: memory | distributed | redis | memcached | hybrid | http_output`, `key_pattern`, `framework`) and typed Layer 5 edges `READS_CACHE`, `WRITES_CACHE`, and `INVALIDATES_CACHE` across .NET (`IMemoryCache`, `IDistributedCache`, `HybridCache`, `StackExchange.Redis`, `[OutputCache]`), Java (`@Cacheable`, `@CachePut`, `@CacheEvict`, `RedisTemplate`, `Redisson`), TypeScript, Python, Go, and PHP, plus starter gate `SIG-CACHE-001` (write without cache invalidation).
  - **Phase 2 — Database Transaction Boundaries (`TransactionNode`, `TransactionBoundaryEnricher`)**: Added Layer 4 `Transaction` entity (`sub_kind: explicit | declarative | pipeline_behavior | ambient`, `is_read_only`), `WRAPS -> Function`, and downstream call-stack propagation of `EXECUTES_IN_TX -> Transaction` across `@Transactional`, `TransactionScope`, `BeginTransaction*`, MediatR `IPipelineBehavior`, TypeORM/Prisma/Sequelize transactions, Go `BeginTx`, Python `transaction.atomic`, and PHP `DB::transaction`, plus starter gates `SIG-TX-001` (outbound HTTP inside DB transaction), `SIG-TX-002` (multi-table write command outside transaction), and `SIG-TX-003` (dual DB + broker write without Outbox).
  - **Phase 3 — Authorization Policies & Guards (`PolicyNode`, `PolicyAuthorizationEnricher`)**: Added Layer 4 `Policy` entity (`sub_kind: authenticated | role | permission | custom_guard | anonymous`), `Endpoint|Message -[:GUARDED_BY]-> Policy`, `Policy -[:ENFORCED_BY]-> Function`, and `Policy -[:IMPLEMENTED_BY]-> Type` across ASP.NET `[Authorize]`/`RequireAuthorization`, NestJS `@UseGuards`/`@Public`, Spring Security `@PreAuthorize`/`@Secured`/`@RolesAllowed`, FastAPI `Depends(get_current_user*)`, and Symfony `#[IsGranted]`, plus starter gate `SIG-SEC-001` (unguarded state-mutating endpoints).
  - **Phase 4 — Scheduled Jobs & Workflows (`JobNode`, `ScheduledJobEnricher`)**: Added Layer 4 `Job` entity (`sub_kind: cron | recurring | fire_and_forget | workflow | activity | background_worker`), `Workload -[:EXPOSES]-> Job`, and `Job -[:TRIGGERS]-> Function` across Spring `@Scheduled`, Quartz, Hangfire, `BackgroundService`, NestJS `@Cron`/`@Interval`/BullMQ, Celery, Temporal, Go `cron`, and Symfony Scheduler, plus starter gate `SIG-JOB-001` (scheduled cron state mutations).
  - **Phase 5 — ORM Entity Mapping & Module/Context Table Ownership (`TableOwnershipEnricher`, `OrmSchemaEnricher`)**: Formalized `Table -[:IMPLEMENTED_BY]-> Type` and added `Module -[:OWNS]-> Table` and `BoundedContext -[:OWNS]-> Table` ownership inference, unlocking starter gates `SIG-DDD-001` (shared table writes across Services) and `SIG-DDD-002` (cross-module direct table bypass).

### Fixed
- **SQL Receiver Disambiguation in Mediator Dispatch & Raw SQL Quote Stripping (`CodeExplorer.Indexing`, `CodeExplorer.Core`)**:
  - Guarded `TryResolveMediatorMessageDispatch` against treating database/ORM execution calls (`_db.ExecuteAsync`, `conn.Execute`, `jdbcTemplate.query`) as in-process mediator command dispatches when multiple handlers coexist in the same file.
  - Stripped enclosing string quotes on `SyntacticSymbolKind.Query` symbols in `BaseParserVisitor` so raw SQL read/write statements consistently emit `READS_FROM` and `WRITES_TO` lineage across languages.

---

## [1.96.0] - 2026-11-22

### Added
- **CQRS & Domain Message Ontology (`CodeExplorer.Core`, `CodeExplorer.Cypher`, `CodeExplorer.Indexing`, `CodeExplorer.Gates`)**:
  - **Layer 4 `Message` Entity & Typed Handler Edges**: Added first-class `Message` node (`NodeKind.Message`, `MessageNode`, `sub_kind: query | command | event | notification`, `framework`) in Layer 4 (`Layer4_Semantic`) with strict downward provenance (`TRIGGERS -> Function`, `IMPLEMENTED_BY -> Type`, `DECLARED_IN -> File`, `Module -[:CONTAINS]-> Message`) and typed Layer 5 handler relationships (`HANDLES_QUERY`, `HANDLES_COMMAND`, `HANDLES_EVENT`).
  - **Polyglot `CqrsMessageEnricher`**: Extracts `Message` contracts and typed handler relationships across C# (MediatR `IRequestHandler`, `IQueryHandler`, `ICommandHandler`, `INotificationHandler`, MassTransit `IConsumer`), TypeScript (`@nestjs/cqrs` `@QueryHandler`/`@CommandHandler`/`@EventsHandler` and interface-based `implements IQueryHandler<T>`), Java (Axon `@QueryHandler`/`@CommandHandler`/`@EventSourcingHandler`/`@SagaEventHandler`, Spring `@EventListener`, `QueryHandler` interfaces), PHP (Symfony Messenger `#[AsMessageHandler]`, DDD `QueryHandler`/`CommandHandler`/`DomainEventSubscriber`), Python, Go, and Rust, and bridges dispatcher calls (`Send`, `Publish`, `execute`) to resolved handler functions.
  - **Language-Agnostic CQRS Starter Gates & Multi-Document YAML Gate Packs (`SIG-CQRS-001..003`, `GateSerializer`)**: Simplified built-in CQRS starter templates in `FileGateRepository` to traverse `[:HANDLES_QUERY]->(:Message)` without language-specific generic string filters or `coalesce` boilerplate, and added multi-document YAML (`---`) support in `GateSerializer.DeserializeGates` so gate packs can bundle multiple rules in a single `.yaml` file.

### Fixed
- **TypeScript `implements` Extraction & Multi-Extension Declaration Discovery (`CodeExplorer.Core`, `CodeExplorer.Parsers.Java`)**:
  - Fixed `BaseParserVisitor` unwrapping nested TypeScript `class_heritage -> implements_clause` nodes and removed an obsolete `InterfaceClauseNodeTypes` guard so `Type.implements` and `IMPLEMENTS` edges are populated in TypeScript and Rust.
  - Fixed `CompiledDeclarativeRuleIndex.CreateFusedExtension` forwarding `DiscoverDeclarations` across all active declarative extensions in a project, and added AST-level `DiscoverDeclarations` + repository receiver call-site lineage (`repo.save*` / `repo.delete*` / `repo.find*`) to `JpaLibraryParser` and `SpringDataMongoLibraryParser`.

---

## [1.95.1] - 2026-11-21

### Fixed
- **Multi-Hop Semantic Gate Location & Path Deduplication (`CodeExplorer.Gates`)**:
  - Fixed `GateExecutionEngine` splicing downstream edge call-site line numbers onto upstream source files when evaluating multi-hop variable-length Cypher paths (`[:CALLS*0..4]`). Edge call-site coordinates now override `srcNode` coordinates only when the relationship originates in the same source file.
  - Added `RETURN DISTINCT` and intermediate writer formatting (`{w.name} -> {target.name}`) to the three built-in CQRS starter templates (`SIG-CQRS-001`, `SIG-CQRS-002`, `SIG-CQRS-003`) to eliminate duplicate violation rows across multi-hop interface/implementation paths.

---

## [1.95.0] - 2026-11-21

### Added
- **Data Schema (ERD), Views, Stored Procedures, DB Functions & Triggers (`CodeExplorer.Core`, `CodeExplorer.Parsers.Sql`, `CodeExplorer.Indexing`, `CodeExplorer.Analysis`, `CodeExplorer.Cypher`)**:
  - **Foreign Key & Column Schema Extraction**: Added `REFERENCES` relationship (`Table -[:REFERENCES]-> Table`), `sub_kind` (`table`, `view`, `materialized_view`), and compact `columns` JSON metadata (`name`, `type`, `pk`, `nullable`, `unique`, `fk`) on `TableNode`. Extended `BaseSqlParser` (`BaseSqlParser.Schema.cs`) and `SqlFileParser` (`SqlSchemaHelper`) to parse `CREATE TABLE` column definitions, primary/foreign key constraints, and `ALTER TABLE ADD COLUMN` / `ADD CONSTRAINT ... FOREIGN KEY` migrations.
  - **Views, Stored Procedures, DB Functions & Triggers**: Extended `ProcedureNode` with `sub_kind` (`procedure`, `function`, `trigger`), `trigger_table`, and `trigger_event`. Added parsing for `CREATE [MATERIALIZED] VIEW`, PostgreSQL dollar-quoted (`$$...$$` / `$tag$...$tag$`) functions/procedures, and `CREATE TRIGGER` (PostgreSQL `EXECUTE FUNCTION` and T-SQL/MySQL/SQLite inline bodies). Emits direct `View -[:READS_FROM]-> Table`, `Procedure -[:READS_FROM|WRITES_TO]-> Table`, `Procedure -[:CALLS]-> Procedure`, and cross-file `Table -[:TRIGGERS]-> Procedure` edges.
  - **Universal ORM Schema & Foreign-Key Enrichment (`OrmSchemaEnricher`)**: Automatically populates `Table.columns` and `Table -[:REFERENCES]-> Table` edges from mapped ORM entities (`IMPLEMENTED_BY`) across EF Core, TypeORM, JPA, and Python ORMs when SQL DDL files are not present.
  - **Mermaid `erDiagram` Export & Expanded `inspect_data_lineage`**: Added `DiagramExporter.GenerateErDiagramAsync` wired to `--type er|erd|schema|data_schema`, and extended `inspect_data_lineage` (`McpLineageFormatter`) to surface `subKind`, `columns`, `referencesTables`, `referencedByTables`, `dependentViews`, `procedures`, and `triggers`.

---

## [1.94.0] - 2026-11-21

### Added
- **Enterprise Java / JVM Parser Expansion (`CodeExplorer.Parsers.Java`, `CodeExplorer.Core`, `CodeExplorer.Indexing`)**:
  - **Spring Data Repository → Table / Collection Lineage**: Added `SpringDataRepositoryHelper` and extended `JpaLibraryParser` and `SpringDataMongoLibraryParser` to discover `@Table(name = ...)` / `@Document(collection = ...)` entity mappings and emit `ACCESSED_BY`, `READS_FROM` (`find*`, `get*`, `count*`, `exists*`, etc.), and `WRITES_TO` (`save*`, `delete*`, `remove*`, `update*`, etc.) lineage edges on `JpaRepository`, `CrudRepository`, `PagingAndSortingRepository`, `ReactiveCrudRepository`, `R2dbcRepository`, and `MongoRepository` interfaces and derived query methods.
  - **JMS / ActiveMQ / Artemis / IBM MQ / Solace (`SpringJmsLibraryParser`)**: Added messaging listener and producer extraction for `@JmsListener`, `JmsTemplate.convertAndSend` / `send` / `receive*`, `MessageProducer.send`, and `MessageListener` across `jakarta.jms.*`, `javax.jms.*`, and `org.springframework.jms.*`, plus `JMS` endpoint recognition in `EndpointSemanticAnalyzer`.
  - **SOAP / JAX-WS / Spring-WS / Apache CXF (`SoapJaxWsLibraryParser`)**: Added inbound SOAP endpoint extraction (`@WebService` + `@WebMethod`, Spring-WS `@Endpoint` + `@PayloadRoot` / `@SoapAction`) and outbound SOAP client detection (`WebServiceTemplate.marshalSendAndReceive` / `sendSourceAndReceiveToResult`, `@WebServiceRef` / `@WebServiceClient`).
  - **Spring Background Scheduling, Async & Caching (`SpringRuntimeLibraryParser`)**: Emits `EntryPointNode`s for `@Scheduled` background workers (`cron`, `fixedRate`, `fixedDelay`) and records `@Async` and `@Cacheable` / `@CacheEvict` / `@CachePut` / `@Caching` references.
  - **Spring 6 `RestClient` & WebFlux `RouterFunctions`**: Added `InboundRouteCallRules` for WebFlux `RouterFunctions.route().GET("/...", handler::list)` and `RequestPredicates` in `SpringMvcLibraryParser`, expanded `HttpClientJavaLibraryParser` with Spring 6 `RestClient` fluent methods, and prioritized `InboundRouteCallRules` before `OutboundHttpRules` in `DeclarativeSemanticExtension`.
  - **Lombok / Field DI, Parameter Bindings & Method References**: Added `RawTypeBinding` extraction for Java formal parameters and record components in `JavaFileVisitor`, and mapped Java `method_reference` (`handler::list`) to `MemberAccessExprSyntax` in `JavaSyntaxConverter`.
  - **Multi-module Maven & Gradle Resolution (`JavaBuildManifestHelper`)**: Added Maven parent POM property interpolation (`${project.groupId}`, `${project.version}`, `<properties>`), multi-argument & nested `:a:b` Gradle `settings.gradle(.kts)` `include(...)` parsing, sibling `project(":common")` resolution relative to the Gradle root, and `gradle/libs.versions.toml` Version Catalog dependency resolution.
  - **Isolated Visualization 2.0 Phase 2 Core & Enterprise Audit Cypher Query Pack**: Added isolated `CallFlow`, `DatabaseMap`, and `DataFlow` backend projections with `/api/catalog/*` routes, isolated VS Code `DiagramRegistry`, `GraphSessionStore`, and `ViewPersistenceService`, and six enterprise architecture/performance audit Cypher queries under `docs/examples/audit-queries/`.

---

## [1.93.0] - 2026-11-21

### Added
- **CQRS Semantic Invariant Gate Starter Templates & End-to-End Mediator / ORM / SQL Data-Lineage Resolution (`CodeExplorer.Gates`, `CodeExplorer.Core`, `CodeExplorer.Indexing`, `CodeExplorer.Parsers.CSharp`)**:
  - Added three CQRS starter Semantic Invariant Gate templates to `ce gate init`: `cqrs-query-no-writes.yaml.example` (`SIG-CQRS-001` — Query handlers and query services must be side-effect free), `cqrs-no-query-to-command-calls.yaml.example` (`SIG-CQRS-002` — Queries must not invoke Command handlers), and `cqrs-http-get-read-only.yaml.example` (`SIG-CQRS-003` — HTTP `GET` endpoints must be strictly read-only across the call chain).
  - Added MediatR / CQRS command and query dispatch resolution (`Send`, `Publish`, `ExecuteCommandAsync`, `ExecuteQueryAsync`, and inline `new <TCommand|TQuery>(...)` constructor arguments) in `Layer5AnalysisParser` to link endpoints and callers directly to `<TMessage>Handler.Handle`, plus module/namespace affinity scoring (`ScoreScopeAffinity`) when resolving multi-module interface implementations.
  - Extended `EfCoreLibraryParser` with `DbSet<T>` read/write lineage extraction (`WRITES_TO` on `Add`, `AddAsync`, `AddRange`, `Update`, `Remove`, `ExecuteUpdateAsync`, `ExecuteDeleteAsync`, and `EntityState.Modified`; `READS_FROM` on `FirstOrDefaultAsync`, `SingleOrDefaultAsync`, `ToListAsync`, `FindAsync`, `AnyAsync`, `CountAsync`) and pre-activated project-level `GlobalUsings.cs` / `global using` directives and package dependencies in `Layer3SyntacticParser`.
  - Extended `DapperLibraryParser` with `QueryFirstAsync`, `QueryFirstOrDefaultAsync`, `QuerySingleAsync`, `QuerySingleOrDefaultAsync`, `ExecuteReaderAsync`, and `ExecuteScalarAsync`, added compile-time `nameof(...)` evaluation in `AstValueResolver` and raw triple-quoted interpolated string (`$"""..."""`) delimiter stripping in `Layer3ArgumentExpressionEvaluator`, and separated SQL `UPDATE` target tables (`WRITES_TO`) from subquery / `FROM` / `USING` read tables (`READS_FROM`) in `NestedSqlParser` and `SemanticTargetGrounder`.

---

## [1.92.0] - 2026-11-20

### Added
- **Twelve-Factor App (`12-Factor`) Ontology Basis & Starter Gate Templates (`CodeExplorer.Core`, `CodeExplorer.Indexing`, `CodeExplorer.Gates`)**:
  - Added `is_static` (`MemberNode.IsStatic`) to `:Member` ontology nodes and enriched `is_static` / `is_constant` extraction across Tree-sitter UAST declarations (`SyntaxModifiers.Static`, `Const`, `ReadOnly`, and source modifier keyword inspection) and non-Tree-sitter `RawVariable` symbols so mutable static process state (`m.is_static = true AND coalesce(m.is_constant, false) = false`) can be queried directly in Cypher (Factor VI: *Processes*).
  - Extended `PlatformParameterCatalog` with file-logging sink signatures (`WriteTo.File`, `AddFile`, `FileAppender`, `RollingFileAppender`, `FileHandler`, `RotatingFileHandler`, `TimedRotatingFileHandler`, `transports.File`, `winston.transports.File`, `pino.destination`, `error_log`), options-object property keys (`filename`, `filePath`), and dotted receiver suffix matching so file-based log sinks are classified as `CallArgument {nature: 'FilePath'}` (Factor XI: *Logs*).
  - Added four starter Twelve-Factor Semantic Invariant Gate templates (`12factor-dependencies-no-unpinned-packages.yaml.example` / `SIG-12F-002`, `12factor-config-no-hardcoded-connections.yaml.example` / `SIG-12F-003`, `12factor-processes-no-mutable-static-state.yaml.example` / `SIG-12F-006`, and `12factor-logs-no-file-log-sinks.yaml.example` / `SIG-12F-011`) to `ce gate init`.

---

## [1.91.3] - 2026-11-20

### Fixed
- **Staged Indexing Pipeline Memory Compaction & Pre-PostIndex Layer Eviction (`CodeExplorer.Core`, `CodeExplorer.Indexing`)**:
  - Added `SyntaxDocument.Compact()`, `SyntaxTree.Compact()`, `SyntaxTree.ReleaseDocument()`, and `PipelineMemoryEvictor` to release UAST `SyntaxDocument` trees and file `SourceText` strings immediately in Layer 3 for files without deferred Layer 4 AST schema/endpoint requirements, and eliminated duplicate `RawImports` / `RawVariables` / `RawTypeBindings` buffers across `Layer3SyntacticParser` and `SyntaxTree`.
  - Precomputed incremental `FileGraphSnapshot` footprints prior to Layer 4 persistence so `OntologyUploader` immediately clears per-node `References` lists after transferring them to `GlobalReferences` and filters `TreeRelationships` to retain only PostIndex-relevant edges in memory.
  - Evicted non-PostIndex layers and buffers in `Layer5AnalysisParser` prior to `PostIndexAnalyzer.RunInMemoryAsync` (releasing `GlobalReferences`, `RawImports`, `RawVariables`, `RawTypeBindings`, `FileScopedSymbols`, `SymbolScopes`, `FunctionAnalysisSignals`, Layer 1 `FolderNode` trees, Layer 3 `SyntaxStructure` / `ProjectSyntaxNode` containers, `TypeNode` / `FunctionNode` / `MemberNode` / `CallLiteralNode` / `CatchClauseNode` instances, and `SyntaxTrees` while preserving `KnownFunctionIds` and hoisted Layer 4 semantic nodes).

---

## [1.91.2] - 2026-11-20

### Fixed
- **Prevent Manifestless `.git` Root Detection from Shadowing Terraform/Terragrunt and Typed Ecosystem Repositories (`CodeExplorer.Parsers.Python`, `CodeExplorer.Parsers.Php`, `CodeExplorer.Parsers.Perl`)**:
  - Added `.tf`, `.tofu`, `terragrunt.hcl`, `root.hcl`, and ColdFusion/JVM manifests (`box.json`, `Application.cfc`, `Application.cfm`) plus non-scripting source file counts (`otherCodeCount`) to `IsPythonContainerRoot`, `IsPhpApplicationOrContainerRoot`, and `IsPerlContainerRoot` so git repositories belonging to Terraform/Terragrunt or other ecosystems with auxiliary `.py`/`.php`/`.pl` scripts are never claimed by a manifestless Python/PHP/Perl root project.
- **Next.js App Router Conventions Excluded from `find_refactor_dead_code` (`CodeExplorer.Analysis`)**:
  - Excluded Next.js App Router HTTP route handlers (`GET`, `POST`, `PUT`, `PATCH`, `DELETE`, `HEAD`, `OPTIONS` in `route.ts`/`route.tsx`/`route.js`/`route.jsx`), lifecycle/metadata hooks (`generateMetadata`, `generateStaticParams`, `generateViewport`, `middleware`, `proxy`, `register`, `onRequestError`), and exported page/layout/error/loading/robots/sitemap/manifest convention functions from `find_refactor_dead_code`.
- **Incremental Indexing Snapshot & Stale Node Purge for `CatchClauseNode` (`CodeExplorer.Indexing`, `CodeExplorer.Storage`)**:
  - Added `CatchClauseNode` to `FileSnapshotBuilder` and `SqliteGraphClient.Schema` incremental file-purge cleanup so editing comments or statements inside a `catch` block triggers incremental re-indexing and removes stale `CatchClause` nodes.

---

## [1.91.1] - 2026-11-19

### Changed
- **MCP Tool Descriptions & Server Instructions for Live File Watcher (`CodeExplorer.Server`)**:
  - Updated `DefaultServerInstructions` and the `[Description]` attributes on `scan_workspace` and `check_semantic_gates` to explicitly clarify that the MCP server runs a live file watcher refreshing `.codeexplorer/graph.db` automatically in real time as files change (so agents should query or run `check_semantic_gates` directly after routine edits and reserve `scan_workspace` for unindexed repository onboarding, major branch switches, or explicit `clear=true` rebuilds), and documented `'empty_catches'` anomaly detection in `check_semantic_gates`.

---

## [1.91.0] - 2026-11-19

### Added
- **Multi-Repo `.git` Boundary Detection & Explicit `.codeexplorer/settings.json` `"projects"` Support (`CodeExplorer.Core`, `CodeExplorer.Indexing`, `CodeExplorer.Parsers.Php`, `CodeExplorer.Parsers.Python`, `CodeExplorer.Parsers.Perl`)**:
  - Added nested `.git` repository boundary tracking (`PhysicalFileStore.RegisterGitRepositoryRoot` / `HasChildGitRepositories`) and `Dockerfile` / `compose.yaml` / `docker-compose.yml` container triggers so multi-repository workspaces without package manifests automatically detect each nested git repository as its own `Project` while preventing the umbrella parent directory from swallowing child repositories.
  - Added `"projects": [{"name": "...", "path": "...", "language": "..."}]` support in `.codeexplorer/settings.json` (`WorkspaceSettings.Projects`) for declaring explicit project boundaries and names in manifestless workspaces.
- **`ce query` Output Formats (`--format json|csv|tsv`), Positional Built-In Query Execution & Optional `$projectName` (`CodeExplorer`, `CodeExplorer.Analysis`)**:
  - Added `--format yaml|json|csv|tsv` to `ce query`.
  - Allowed passing built-in or saved custom query names directly as the positional argument to `ce query <query_name>` (in addition to `-n <query_name>`), and made `$projectName` / `$projectFilter` optional across built-in queries (`find_refactor_*`, `get_project_entry_points`, `get_architecture_map_project`, `get_project_dependencies_filtered`) so omitting `-p projectName=...` runs workspace-wide.
- **Module Copy Drift Built-In Query (`find_module_copy_drift`) (`CodeExplorer.Analysis`)**:
  - Added built-in Cypher query `find_module_copy_drift` comparing duplicate or forked module files across projects/folders by `content_hash` and `line_count` (`identical` vs `drifted` and `lineDelta`).
- **Architecture Boundary Starter Gates in `ce gate init` (`CodeExplorer.Gates`, `CodeExplorer`)**:
  - Expanded `ce gate init` with starter `.yaml.example` templates for protected table write boundaries (`table-write-boundary.yaml.example`), forbidden direct external service calls (`external-service-boundary.yaml.example`), and raw SQL outside the data-access layer (`no-raw-sql-outside-dal.yaml.example`).

### Fixed
- **Unified `Query -> Table` and `Function -> Table` Data Lineage Edges & Filtered Unrelated Queries (`CodeExplorer.Core`, `CodeExplorer.Indexing`, `CodeExplorer.Parsers.Php`, `CodeExplorer.Parsers.Perl`, `CodeExplorer.Analysis`)**:
  - Fixed PHP and Perl `QueryNode` table references to pass the canonical table name so Layer 5 materializes `(Query)-[:READS_FROM|WRITES_TO]->(Table)` alongside `(Function)-[:READS_FROM|WRITES_TO]->(Table)`.
  - Updated `NestedSqlParser.TryDetectSqlDependencies`, `BaseParserVisitor`, and `Layer3SyntacticParser` to emit and propagate `ReadsFrom` / `WritesTo` references from embedded SQL queries to enclosing functions (and `<module_init>`), and expanded `McpLineageFormatter` to traverse `(Table)<-[:WRITES_TO|READS_FROM]-(Query)-[:ACCESSED_BY]->(Function)` while filtering out unrelated queries in `inspect_data_lineage`.
- **Duplicate Class Disambiguation in `get_task_context` (`CodeExplorer.Analysis`)**:
  - Grouped `serviceMethods` in `McpContextPackBuilder` by `OwnerId` instead of `OwnerName` and deduplicated method entries so two copies of a class in different folders are listed with their respective file paths instead of merged.
- **PHP Chained & String-Keyed Factory Method Calls & Constant Resolution in `ExternalService` Names (`CodeExplorer.Parsers.Php`, `CodeExplorer.Parsers.Perl`, `CodeExplorer.Indexing`)**:
  - Added extraction and candidate target resolution for chained PHP method calls (`)->method(`) and string-keyed factory/datasource invocations (`$this->datasource('orders')->markPaidByIds($ids)`).
  - Added PHP (`const`, `define`) and Perl (`use constant`) constant extraction and late Layer 4 resolution so command socket calls using `self::CONST`, `Class::CONST`, or Perl constants resolve to the underlying command name on `ExternalService` nodes.
- **Concrete Class Fallback in `ce callers <Class> -m <method>` (`CodeExplorer.Analysis`, `CodeExplorer`, `CodeExplorer.Server`)**:
  - Updated `ResolveCallTargetAsync` to fall back to `GetCallersAsync("<Class>.<method>")` when `<Class>` is a concrete class with no interface/subclass implementations.
- **Vendored JavaScript Filtering & Post-Scan WAL Checkpointing (`CodeExplorer.Core`, `CodeExplorer.Storage`, `CodeExplorer`)**:
  - Classified third-party frontend libraries under `/assets/js/<lib>/`, `/public/js/<lib>/`, `/vendor/`, and known library names (`select2`, `slick`, `bootstrap`, `jquery`, `tinymce`, etc.) as `artifact_role: "vendor"` and excluded `vendor` files from `find_refactor_*` anomaly queries.
  - Added `PRAGMA wal_checkpoint(TRUNCATE);` after bulk load and identifier search index rebuilds so `graph.db-wal` is truncated immediately after `ce scan`, and added `wal_size_bytes` / `wal_size_mb` / `total_storage_mb` to `ce status`.

---

## [1.90.14] - 2026-11-19

### Fixed
- **Polyglot Monorepo Root Isolation, Container Project Detection & Vendored Bundle Absorption (`CodeExplorer.Parsers.Php`, `CodeExplorer.Parsers.Perl`, `CodeExplorer.Parsers.Python`, `CodeExplorer.Parsers.TypeScript`, `CodeExplorer.Core`, `CodeExplorer.Indexing`)**:
  - Restricted `PhpProjectParser.IsPhpApplicationOrContainerRoot` and `PerlProjectParser.IsPerlContainerRoot` child-directory counting strictly to internal structure/module subdirectories (`InternalPhpSubfolders` / `InternalPerlSubfolders`) so multi-repository workspace roots containing root documentation files (`MANIFEST.md`, `.gitignore`) and 2+ sibling PHP/Perl repositories are never claimed as a single root project swallowing manifestless sibling repositories.
  - Added `PythonProjectParser.IsPythonContainerRoot` (with `SubtreeHasOtherEcosystemManifests` guard) so Docker/coverage-rooted or multi-package Python repositories without `pyproject.toml` / `requirements.txt` are detected as first-class `Python` projects in Pass 1 and absorb nested Perl/PHP/Python module directories (`libs/*`, `cronjobs/*`, `api/*`).
  - Absorbed nested PHP/Perl/Python/Script subdirectories (`3rdParty/Retail`, `kirby-*`) and vendored frontend asset directories (`jquery-ui-*.custom`, `Stuk-jszip`) into their enclosing repository project via full relative path segment checks in `CanContainNestedProject` and `TypeScriptProjectParser.IsVendoredFrontendAssetDirectory`.
  - Added post-discovery `RefreshContainerProjectParsers` in `Layer1PhysicalParser` and included `python` / `script` in `WorkspaceFileFilter.MatchFileSupportedProjectParsers` so container projects whose manifests or source files reside in child directories propagate their `ActiveParsers` after `PhysicalFileStore` is fully populated.
  - Demoted per-10,000 in-memory bulk-staging log messages (`PersistedNodesProgress` / `PersistedRelationshipsProgress`) to `LogLevel.Debug` so console logs report only the deduplicated `CommitBulkLoadAsync` database flush.

---

## [1.90.13] - 2026-11-19

### Fixed
- **C3 Component View Discovery (`CodeExplorer.Analysis`)**:
  - Updated `ArchitectureViewEngine.GetComponentViewAsync` to traverse `ProjectSyntax -> CONTAINS -> Type` and `Project -> CONTAINS -> File <- DECLARED_IN <- Endpoint/EntryPoint/Query/Table` alongside direct containment, resolving empty `c3` views on real indexed workspaces while preserving `is_test = false` filtering and `file_path` metadata.
- **Structural Anomaly Detection: Noise Filtering, God Functions & Empty Catch Blocks (`CodeExplorer.Analysis`, `CodeExplorer.Server`, `CodeExplorer`)**:
  - Filtered `is_test = true`, `<module_init>`, `Jest:*` suites, `.config.*`, `jest.setup`, `jest.env`, and `.d.ts` files from `find_refactor_dead_code.cypher`, and excluded test classes from `find_refactor_god_objects.cypher`.
  - Added built-in `find_refactor_god_functions.cypher` (oversized production functions, React components, hooks, and route handlers >150 LOC) and `find_refactor_empty_catches.cypher` (production empty `CatchClause` blocks with exact line numbers), wired into `check_semantic_gates(anomalies=...)` and `ce gate check --anomalies all|dead_code|god_objects|empty_catches`.

---

## [1.90.12] - 2026-11-19

### Fixed
- **PHP, Perl, Python & Script Project Boundary Consolidation (`CodeExplorer.Parsers.Php`, `CodeExplorer.Parsers.Perl`, `CodeExplorer.Parsers.Python`, `CodeExplorer.Parsers.Script`, `CodeExplorer.Indexing`)**:
  - Implemented `CanContainNestedProject(...)` and container-root detection in `PhpProjectParser` and `PerlProjectParser` (`IsPhpApplicationOrContainerRoot`, `IsPerlContainerRoot`), and removed the `depth < 5` ancestor cap in `HasAncestorPhpProject` / `HasAncestorPerlProject` so Zend Framework 1 / MVC view folders (`application/modules/v1..v10/views/scripts/<controller>/*.phtml`), bundled CMS folders (`kirby-*/site/accounts/*`), and Perl package subfolders (`db/`, `billing/`, `payment/`, `mreg/`, `tools/`, `promos/`, ...) are absorbed into their enclosing service project rather than spawning 190+ separate sub-projects.
  - Updated `PythonProjectParser.IsProjectDirectory` and `ParseDependenciesAsync` to recognize `requirements/requirements.txt` at the parent service directory while rejecting `requirements/` folders that contain zero `.py` files in their subtree (`0 files` ghost project).
  - Updated `ScriptProjectParser.IsScriptContainerRoot` and Pass 2 coverage tracking in `Layer2ProjectParser.ScanProjectsInDirectoriesAsync` so multi-folder Python/script services without a root manifest are consolidated into a single container project (`<service>.Scripts`) instead of creating separate `*.Scripts` projects for each module subdirectory.
- **Dangling Symlink Handling & Classic Mac CR (`\r`) Line-Ending Normalization (`CodeExplorer.Core`, `CodeExplorer.Indexing`)**:
  - Normalized bare `\r` (classic Mac CR not followed by `\n`) to `\n` in-place during `PhysicalFileStore.StreamAndAnalyzeFileAsync` so `tree-sitter-python` emits `NEWLINE` tokens between CR-delimited statements instead of reporting syntax errors on legacy `\r`-only Python files.
  - Handled broken symlinks (`FileNotFoundException` / `DirectoryNotFoundException`) cleanly in `Layer1PhysicalParser.StreamCandidateFileAsync` with a single 1-line warning (`SkippingBrokenSymlink`) and evicted the dangling entry from `PhysicalFileStore` so no broken `FileNode` is passed to Layer 3.

---

## [1.90.11] - 2026-11-19

### Fixed
- **ExternalService Deduplication & SQLite Boolean Purge Parity (`CodeExplorer.Indexing`)**:
  - Canonicalized cloud SDK `ExternalService` node IDs in `ResourceSemanticAnalyzer` from per-project `{projectId}es:cloud:{parserId}` to workspace-scoped `{workspaceId}:es:cloud:{normalizedSlug}`, eliminating duplicate cloud `ExternalService` nodes across multi-project monorepos and matching `ConfigurationParser`.
  - Updated `PostIndexAnalyzer.IdentifyPhantomExternalServicesToPurge` to recognize SQLite `json_extract` numeric boolean flags (`"1"`) alongside `"true"` for `inferred_from_identifier`, `is_external`, `inferred_from_path`, and `is_relative_path`, and to unconditionally purge `inferred_from_identifier` carrier nodes after Layer 5 endpoint binding.

---

## [1.90.10] - 2026-11-19

### Fixed
- **C# Tree-sitter Grammar: `in`/`out` Typed Lambda Parameters & Pointer-Cast Dereferences (`CodeExplorer.TreeSitter`, `scripts/build-tree-sitter-natives.ps1`)**:
  - Updated pinned `tree-sitter-c-sharp` grammar to `0976026f` so lambda expressions whose first parameter carries an `in` or `out` modifier (e.g., `(in CompilationAnalyzerContext c, string name) => c.ReportRequiredSymbolNotFound(name)`) and pointer dereferences of pointer casts or parenthesized expressions (e.g., `var addr = *(long*)&command;`) parse cleanly with zero `ScanIssue` syntax errors on `martinothamar/Mediator`.

---

## [1.90.9] - 2026-11-19

### Changed
- **Stage-by-Stage & Total Scan Duration Telemetry in Indexing Logs (`CodeExplorer.Core`, `CodeExplorer.Indexing`, `CodeExplorer`)**:
  - Updated `PipelineLoggers` (`Layer1LogMessages`, `Layer2LogMessages`, `Layer3LogMessages`, `Layer4LogMessages`, `Layer5LogMessages`, `PipelineLogMessages`), `WorkspaceIndexer`, and `ScanCommandHandler` to record and log the exact elapsed time (`{ElapsedMs:N0}ms`) of every pipeline stage (`Layer 1` through `Layer 5`, cross-reference resolution, late-binding, incremental file registry synchronization) as well as total indexing duration (`{ElapsedMs:N0}ms ({ElapsedSeconds:F2}s)`).

---

## [1.90.8] - 2026-11-18

### Changed
- **Layer 1 Physical Discovery & `GitIgnoreMatcher` Performance Optimization (`CodeExplorer.Core`, `CodeExplorer.Indexing`, `CodeExplorer.Parsers.CSharp`)**:
  - Split `GitIgnoreMatcher` evaluation into `IsIgnoredDirectory(relativePath, out keptForLaterNegation)` and `IsIgnoredFile(relativePath, skipDirectoryOnlyRules)` so files inside verified non-ignored directories bypass all directory-only `.gitignore` regexes (`node_modules/`, `dist/`, `build/`, `bin/`, `obj/`), eliminating millions of redundant `Regex.Match` evaluations on large repositories.
  - Refactored `Layer1PhysicalParser.DiscoverDirectoryTree` to check directory exclusion and `.gitignore` rules before hitting `dirInfo.GetFiles()`, and to reuse in-memory `dirInfo.GetFiles()` / `dirInfo.GetDirectories()` arrays for `.git`, `.gitignore`, `.codeexplorerignore`, and `.vscode` detection instead of issuing separate `File.Exists` / `Directory.Exists` syscalls per folder.
  - Added fast candidate manifest/trigger pre-filtering in `WorkspaceFileFilter.MatchDirectoryProjectParsers` (`includeFallback: false`) and replaced `File.Exists` with `PhysicalFileStore.FileExistsInCachedDirectory` in `CSharpProjectParser.OnDirectoryScan`, accelerating Layer 1 physical discovery by `~1.5x–1.9x` across `Twenty`, `OrchardCore`, and `Cal.com`.

---

## [1.90.7] - 2026-11-18

### Fixed
- **Fallback `ScriptProject` Subdirectory Coverage Tracking in Layer 2 (`CodeExplorer.Indexing`)**:
  - Updated `coveredPaths` in Pass 2 of `Layer2ProjectParser.ScanProjectsInDirectoriesAsync` (`Layer2BoundariesAnalyzer.Scanning.cs`) to append newly created fallback `ScriptProject` roots as they are discovered so nested subdirectories (e.g., `scripts/helpers` under `scripts/`) are covered by their parent script project instead of spawning duplicate `ScriptProject` nodes.

---

## [1.90.6] - 2026-11-18

### Changed
- **Layer 2 Directory Subtree Pruning, In-Memory `PhysicalFileStore` Resolution & Driver Memoization (`CodeExplorer.Core`, `CodeExplorer.Indexing`, `CodeExplorer.Parsers.CSharp`, `CodeExplorer.Parsers.TypeScript`, `CodeExplorer.Parsers.Java`, `CodeExplorer.Parsers.Kotlin`)**:
  - Added bottom-up `SubtreeHasCandidateManifest` propagation in `Layer2ProjectParser.BuildDirectoryForest` (`Layer2BoundariesAnalyzer.TreeWalker.cs`) so directory subtrees with no candidate manifest files are pruned in `O(1)` without evaluating project parsers.
  - Updated `PhysicalFileStore.ReadAllText` / `ReadAllTextAsync` to short-circuit negative lookups against cached Layer 1 `_directoryFiles` listings without hitting `File.Exists` on disk, and added `PhysicalFileStore.EnumerateCachedFilesInSubtree` for in-memory subtree queries in `TypeScriptProjectParser.ExtractTsConfigPathDependencies`, `CSharpProjectParser`, and `SourcelessManifestDetector`.
  - Memoized `DetectDriverForProjectInLayer2` across projects and directories, eliminated redundant `Directory.EnumerateDirectories` / `File.Exists` syscalls in `CSharpProjectParser`, `JavaProjectParser`, and `KotlinProjectParser`, and removed per-file list allocations in `SharedFileParserRegistry.CanParse` (accelerating Layer 2 by `5.6x` on `OrchardCore`, `3.6x` on `Cal.com`, and `1.8x` on `Twenty`).

---

## [1.90.5] - 2026-11-18

### Changed
- **Hierarchical Top-Down Directory Traversal & Nested Project Scoping in Layer 2 (`CodeExplorer.Core`, `CodeExplorer.Indexing`, `CodeExplorer.Parsers.TypeScript`)**:
  - Replaced flat directory iteration in `Layer2ProjectParser.ScanProjectsInDirectoriesAsync` with a recursive top-down directory tree walker (`Layer2BoundariesAnalyzer.TreeWalker.cs`) that evaluates project parsers before entering a directory, descends into unmatched directories as plain folders, and transitions into an `EnclosingProjectScope` once a project boundary is matched.
  - Added `IProjectParser.CanContainNestedProject` (`DefaultCanContainNestedProject` and `TypeScriptProjectParser.CanContainNestedProject`) so an enclosing leaf project blocks nested manifests inside `src/`, `templates/`, or absorbed subpaths (merging their dependencies into the enclosing project) while allowing workspace/build orchestrators and explicit `SubProjects` (`angular.json`, `nest-cli.json`) to descend into child projects.
  - Updated `Layer2ProjectParser.FindProjectForFilePath` so a root build orchestrator (`IsBuildOrchestrator == true`, `Path == ""`) never acts as a fallback owner for files in unclaimed subdirectories.

---

## [1.90.4] - 2026-11-18

### Fixed
- **Monorepo Workspace Root Filtering & Deployment Config Database False-Positive Prevention (`CodeExplorer.Analysis`, `CodeExplorer.Core`, `CodeExplorer.Indexing`, `CodeExplorer.Parsers.TypeScript`)**:
  - Propagated `is_build_orchestrator = "true"` for monorepo workspace roots in `TypeScriptProjectParser` and `ProjectEntityClassifierRegistry`, and excluded build orchestrator roots (and their orphaned databases) from `ArchitectureViewEngine.BuildBaseArchitectureTopologyAsync` so monorepo roots no longer appear as `Library` nodes with `USES_DB` edges on architecture diagrams.
  - Updated `ConfigurationParser` and `DatabaseConfigurationDescriptor` to skip `podman-compose` and Helm `/templates/*.yaml|yml` files, tightened SQLite `.db`/`.sqlite`/`.sqlite3` matching to file-extension boundaries (preventing Helm expressions like `.Values.db.internal` from creating `SQLite` nodes), and stopped `PostIndexAnalyzer` from exempting build-orchestrator roots from unverified config `USES_DB` pruning.

---

## [1.90.3] - 2026-11-18

### Fixed
- **Relative Path Filtering in `FileWatcher` & Non-Colliding PHP/Perl `ExcludedFolders` (`CodeExplorer.Indexing`, `CodeExplorer.Parsers.Php`, `CodeExplorer.Parsers.Perl`)**:
  - Updated `FileWatcher.ShouldIgnore` to evaluate directory exclusions against workspace-relative paths (`Path.GetRelativePath`) rather than absolute OS paths, and removed OS-temp colliding folder names (`tmp`, `var`, `local`, `cache`) from `PhpProjectParser.ExcludedFolders` and `PerlProjectParser.ExcludedFolders` so workspaces located under `/tmp`, `/var/folders`, or `AppData/Local/Temp` are never ignored.

---

## [1.90.2] - 2026-11-18

### Fixed
- **CLI Single-File Parser Assembly Anchoring, Browserify/Webpack Bundle Skipping & PHP/Perl Extractor Hardening (`CodeExplorer`, `CodeExplorer.Indexing`, `CodeExplorer.Core`, `CodeExplorer.Parsers.Php`, `CodeExplorer.Parsers.Perl`, `CodeExplorer.Storage`)**:
  - Anchored `CodeExplorer.Parsers.Php` and `CodeExplorer.Parsers.Perl` in `BuiltInParserAssemblyLoader`, `CodeExplorer.csproj`, and `TrimmerRoots.xml` so single-file CLI binaries load both parser assemblies at startup.
  - Extended `WorkspaceFileFilter.IsMinifiedBytes` / `IsMinifiedText` to detect Browserify (`function(_dereq_,module,exports)`), Webpack (`__webpack_require__`, `webpackUniversalModuleDefinition`), and UMD pre-bundled JavaScript artifacts (such as 2 MB `openpgp.js` distributions) in Layer 1 so Layer 3 does not hang parsing multi-megabyte third-party JS bundles.
  - Replaced backreference lookahead SQL string matching in `PhpDatabaseSqlExtractor` and `PerlDatabaseAndExternalExtractor` with linear-time non-backtracking patterns, added PHP `$sql = "..."` / `<<<EOSQL` heredoc, `WL_Db`, `table_name` / `join_with_table`, `WL_Socket_Mreg`, and `WL_Socket_KimJong` (`KJS`) extraction, and excluded `ON DUPLICATE KEY UPDATE` column names from table extraction.
  - Fixed `TestIntelligenceService.BuildRunnerCommands` (`get_affected_tests`) so mixed `.NET` test framework labels (`nunit`, `xunit`, `dotnet`) merge into a single `|`-delimited `dotnet test --filter` command instead of overwriting, and restricted `TraverseReverseToTestsAsync` to `NodeKind.Function` nodes.

---

## [1.90.1] - 2026-11-18

### Fixed
- **MCP Tool Surface Verification & `get_task_context` Schema Metadata (`CodeExplorer.Server`, `CodeExplorer.Tests`)**:
  - Updated `get_task_context` tool description to include explicit usage differentiation guidelines (`Use when...`) and synchronized the registered MCP tool manifest expectation (`16` tools) in `McpIntegrationTests`.

---

## [1.90.0] - 2026-11-18

### Added
- **PHP & Perl Language Parsers, Framework Extractors & Upgrade Risk Markers (`CodeExplorer.Parsers.Php`, `CodeExplorer.Parsers.Perl`, `CodeExplorer.Indexing`)**:
  - Added `CodeExplorer.Parsers.Php` supporting Composer (`composer.json`, `composer.lock`) and standalone PHP directory projects (`.php`, `.phtml`, `.inc`), `PSR-4` namespaces/imports alongside legacy `PSR-0` / `PEAR` class naming (`Foo_Bar_Controller`), Symfony `@Route` / `#[Route]` and Zend Framework 1 (`Zend_Controller_Action`) endpoints, Kirby CMS controllers/templates, Doctrine ORM/DBAL (`@ORM\Table`, `@ORM\Entity`), `Zend_Db_Table` (`$_name`), Nette Database (`->table(...)`), PDO, and `mysql_query` (`php7-mysql-shim`) SQL table lineage (`READS_FROM` / `WRITES_TO`), `Mreg\Request` / `Mreg_Request` (`MREG`) and mailer (`SMTP`) external service calls, Smarty/Twig template imports, per-method cyclomatic complexity, and PHP 8 / MySQL 8 upgrade risk markers (`upgrade_risks`, `has_group_by_without_order_by`).
  - Added `CodeExplorer.Parsers.Perl` supporting CPAN (`cpanfile`, `Makefile.PL`, `Build.PL`) and standalone Perl module/script directories (`.pl`, `.pm`, `.t`), `package` declarations, `use` / `require` / `use base` / `use parent` inheritance, resilient `Switch.pm` (`switch`/`case`) parsing with `switch_module` upgrade risk tagging, cron/CLI `.pl` script `Endpoint` extraction (`CRON` / `CLI`), `DBI` SQL and heredoc (`<<SQL`) table lineage, and `PTF::XClient` (`MREG`), `Mail::Sendmail` / `MIME::Lite` (`SMTP`), and `LWP::UserAgent` / `WWW::Mechanize` (`HTTP`) external calls.
- **One-Shot Task Context Pack (`ce context`, `get_task_context`, `GET /api/context`) & NestJS `@Module` Cycle Safety (`CodeExplorer.Analysis`, `CodeExplorer.Server`, `CodeExplorer`, `CodeExplorer.Parsers.TypeScript`)**:
  - Added `McpContextPackBuilder`, CLI `ce context "<query>"`, MCP `get_task_context`, and HTTP `GET /api/context` to compile focal anchor symbols, 1-hop service/class method inventories, inbound/outbound call chains, SQL table lineage with canonical owner services, active Semantic Invariant Gates + baselined legacy debt traps, and a prioritized file read plan in a single call.
  - Extended `NestJsLibraryParser` and `Layer5GlobalAnalyzer` to extract `@Module` / `@NgModule` `imports` (`DEPENDS_ON`) and `providers` / `controllers` / `exports` (`USES_TYPE`) edges between module classes and compute `<1 ms` pairwise module cycle safety verdicts (`SAFE_DIRECT_IMPORT` / `CYCLE_WARNING` / `ALREADY_IMPORTED`) in `moduleWiringAndCycleSafety`.

---

## [1.89.7] - 2026-11-18

### Fixed & Improved
- **Hybrid Manifest + Terraform Layer 4 Enrichment & Terragrunt `include` Nodes/Edges (`CodeExplorer.Indexing`, `CodeExplorer.Parsers.Terraform`)**:
  - Fixed a bug in `Layer4SemanticParser.EnrichProjectsSemanticsAsync` where repositories containing a primary language manifest (`pyproject.toml`, `requirements.txt`, `package.json`, `.csproj`, `go.mod`, `Cargo.toml`) alongside `.tf` / `.hcl` files only executed the primary language's `IProjectParser.EnrichProjectAsync` and skipped `TerraformProjectParser.EnrichProjectAsync`, leaving Terraform nodes without reference edges. Layer 4 now runs `EnrichProjectAsync` across all project parsers matching the project's parsed `SyntaxTree` languages.
  - Added Terragrunt `include` / `include "<name>"` declaration nodes (`Type` with `kind: "dependency"`), `HclRefKind.Include` reference extraction (`include.<name>.locals.<attr>`), and `DEPENDS_ON` (`via: "terragrunt.include"`) edges connecting `include` blocks to parent `.hcl` files and their `local.*` declarations.

---

## [1.89.6] - 2026-11-18

### Fixed & Improved
- **Cross-Repo Terraform/Terragrunt Wiring, Per-Input/Environment Symbols & `CloudResource` Line Coordinates (`CodeExplorer.Parsers.Terraform`, `CodeExplorer.Core`)**:
  - Expanded top-level Terragrunt `inputs` (both object literals and `merge(...)` calls, plus nested maps) into individual `Member` nodes (`inputs.<key>`) with `initializer_expression` and line coordinates, and extracted resource `environment { variables = { ... } }` entries as `Member` nodes (`env.<KEY>`) wired from the enclosing `CloudResource`.
  - Populated `output_name` / `out` and `reference_expression` / `ref` on intra-unit and cross-unit `dependency.<name>.outputs.<attr>` `DEPENDS_ON` edges, and linked `dependency.<name>` references directly to target `output.<attr>` declarations across Terragrunt units.
  - Added workspace-local sibling repository resolution (`TryResolveWorkspaceSiblingRepo`) and subrepo `${get_repo_root()}` / `local.*` path resolution in `TerraformPathResolver` and `TerraformProjectParser` so `git::https://.../<repo>.git//<subpath>` module sources resolve against sibling repositories in multi-repo workspaces.
  - Added `start_line` and `end_line` properties alongside `line` and `line_end` on `CloudResourceNode` and included `CloudResource` in `get_file_outline` and `find_symbol`.
- **Flow-Style YAML Parsing in `fetch_code_snippets` & SQL View/CTE Extraction (`CodeExplorer.Analysis`, `CodeExplorer.Parsers.Sql`)**:
  - Fixed `ToonYamlSerializer.ParseYamlOrJson` to support top-level flow arrays/objects (`[{file_path: ..., start_line: ...}]`) and block sequences of flow objects (`- {file_path: ...}`), and fixed workspace root resolution precedence in `FetchCodeSnippetsAsync`.
  - Extended `SqlFileParser` to extract `CREATE VIEW ... AS SELECT`, `CREATE TABLE ... AS SELECT`, and `WITH` CTE table dependencies.

---

## [1.89.5] - 2026-11-17

### Removed & Improved
- **Zero-Regex SQL Lexer, O(1) Token Reader & Complete `ScriptDom` Removal (`CodeExplorer.Core`, `CodeExplorer.Indexing`)**:
  - Removed the legacy `Microsoft.SqlServer.TransactSql.ScriptDom` NuGet dependency (~11 MB) from `CodeExplorer.Core` and `CodeExplorer.Indexing`, consolidating all file and inline SQL dependency extraction onto the built-in multi-dialect `BaseSqlParser` (`PostgreSql`, `TSql`, `MySql`, `BigQuery`, `ClickHouse`, `PlSql`, `Soql`, `Ansi`) with support for nested `(SELECT ...)` subqueries, `FROM (SELECT ...)`, `ALTER TABLE`, `CREATE VIEW ... AS SELECT`, `REPLACE INTO`, and foreign-key `REFERENCES`.
  - Added a direct `ReadOnlySpan<char>` SQL lexer (`SqlTokenizer.TryTokenizeFast`) backed by `FrozenDictionary.AlternateLookup<ReadOnlySpan<char>>` keyword dispatch and backed `SqlTokenReader` with an `O(1)` `Token<SqlToken>[]` array instead of `O(N)` `IEnumerable` `.Count()` / `.ElementAt()` walks.
- **Parallel Layer 5 Cross-Reference Resolution, SQLite Bulk-Load Tuning & TypeORM Fast Guard (`CodeExplorer.Indexing`, `CodeExplorer.Storage`, `CodeExplorer.Parsers.TypeScript`)**:
  - Parallelized stateless global cross-reference resolution (`Calls`, `DependsOn`, `Instantiates`, `UsesType`, `AccessedBy`, `ImplementedBy`, `ReadsFrom`, `WritesTo`) across CPU cores in `Layer5AnalysisParser` with a `ConcurrentDictionary`-backed import candidate cache.
  - Enabled `PRAGMA temp_store = MEMORY` for in-RAM index sorting during SQLite bulk loads, added a constant-folded `jsonb('{}')` prepared insert path for telemetry-free edges, and skipped redundant post-bulk `CreateIndices()` and `PRAGMA optimize` passes on fresh workspace scans.
  - Added a fast enclosing-text guard in `TypeOrmLibraryParser.TryResolveLocalRepositoryAlias` to avoid full `VariableDeclarator` subtree scans when no repository reference is present.

---

## [1.89.4] - 2026-11-16

### Fixed & Improved
- **Layer 3 Syntactic Throughput, Server GC & Declarative Lookup Caching (`CodeExplorer`, `CodeExplorer.Core`, `CodeExplorer.Indexing`, `CodeExplorer.Parsers.*`)**:
  - Enabled `ServerGarbageCollection` on the CLI host (`CodeExplorer.csproj`) to eliminate Workstation GC stop-the-world thread stalls and `SharedArrayPool` trim pauses during multi-core `Parallel.ForAsync` syntax parsing.
  - Cached `FrozenDictionary.AlternateLookup<ReadOnlySpan<char>>` instances in `CompiledDeclarativeRuleIndex` and `ParsingContext` and switched `DeclarativeRuleEvaluator` node-kind dispatch to direct `TryGetValue`, removing per-AST-node struct copy write barriers on hot syntax traversal paths.
  - Added fast source substring guards in `ExpressLibraryParser`, `NestJsLibraryParser`, and `FastApiLibraryParser` `DiscoverDeclarations` passes to skip full-AST walks on files without framework router or app declarations.
  - Ordered project files by descending byte size (LPT scheduling) in `Layer3SyntacticParser.StreamProjectSyntaxTreesAsync` so large files begin parsing immediately rather than straggling at the tail of parallel batches, and extracted `FileSnapshotBuilder` from `WorkspaceIndexer`.
- **Incremental MCP `scan_workspace`, Live `FileWatcher` & Targeted Changesets (`CodeExplorer.Analysis`, `CodeExplorer.Server`, `CodeExplorer.Indexing`, `CodeExplorer`)**:
  - Updated MCP `scan_workspace` (`clear: false`) to use `WorkspaceIndexer.IndexIncrementalAsync` with cached `WorkspaceIndexer` and `FileWatcher` instances on `CodeExplorerRepository` (`enableFileWatchers: true` in `CodeExplorer.Server`).
  - Added `FileRegistry.ComputeChangesetForKnownPaths` and `knownChangedFiles` fast-path handling in `WorkspaceIndexer.IndexIncrementalAsync`, `FileWatcher`, and `ScanCommandHandler` (`--watch`) so watcher batches process modified paths directly without full-workspace directory walks.
- **TypeORM Local Repository Alias Lineage (`CodeExplorer.Parsers.TypeScript`)**:
  - Added `TryResolveLocalRepositoryAlias` in `TypeOrmLibraryParser` so TypeORM queries invoked through local variable aliases (`const repo = this.userRepository; repo.save(...)`) resolve entity/table lineage accurately.

---

## [1.89.3] - 2026-11-16

### Fixed & Improved
- **Project-Scoped Layer 1 Topology, Parallel Single-Read Streaming & Worktree Exclusion (`CodeExplorer.Indexing`, `CodeExplorer.Core`, `CodeExplorer.Parsers.*`)**:
  - Replaced single-threaded blind directory file scanning in `Layer1PhysicalParser` with a two-phase project-boundary topology pass followed by bounded parallel single-pass file streaming (`Parallel.ForEachAsync`), computing file registry SHA-256 digests in memory during the initial read so `SyncFileRegistryAsync` performs zero redundant disk reads.
  - Added automatic detection and exclusion of nested linked Git worktree checkouts (`GitSettingsParser.IsGitWorktreeDirectory`) and expanded default tool directory exclusions (`.codex`, `.superpowers`, `.opencode`, `.windsurf`, `worktrees`) so agent worktrees nested inside a repository no longer duplicate workspace graphs.
  - Scoped project configuration file matching (`IsConfigurationFile`) to the active enclosing project's parser(s), pruned empty structural `:Folder` branches directly in Layer 1, removed global `.json` over-matching in `KotlinProjectParser`, excluded lockfiles and compose manifests (`pnpm-lock.yaml`, `docker-compose.yml`, `mkdocs.yml`) in `YamlConfigurationParser`, and fixed root-project (`Path == ""`) coverage in `Layer2ProjectParser` fallback script detection.
- **Fast Database Reset on Full Rescan (`CodeExplorer.Storage`, `CodeExplorer`)**:
  - Updated `WipeDatabaseFastAsync`, `ScanCommandHandler`, and `WorkspaceIndexer` so full workspace rescans (`--clear` or empty `file_registry`) skip `UpgradeSchemaAsync` migrations and reset SQLite tables directly to `CurrentSchemaVersion` via `DROP TABLE IF EXISTS` instead of row-by-row `DELETE` over indexed tables.

---

## [1.89.2] - 2026-11-16

### Fixed
- **CLI `ce gate` Workspace Directory Flag Resolution (`CodeExplorer`)**:
  - Updated `GateOptions` and `GateAnomaliesCommandHandler` so passing `-d <path>` on `ce gate` subcommands (including `ce gate anomalies <project> -d <dir>`) resolves the target workspace directory consistently with all other `ce` commands while preserving `-d <Dimension>` filtering for valid `InvariantDimension` values (`Boundaries`, `Rules`, `Contract`, `Resources`).

---

## [1.89.1] - 2026-11-15

### Fixed
- **TypeScript Tree-sitter Grammar & Native Stamp Verification (`CodeExplorer.TreeSitter`, `scripts/build-tree-sitter-natives.ps1`, `cli/Directory.Build.targets`)**:
  - Updated pinned `tree-sitter-typescript` grammar to `70491717` so inline `import('...').Type` expressions nested inside arrays, unions, and generic type arguments parse without syntax errors.
  - Updated `EnsureTreeSitterNativeBuiltOuter` in `cli/Directory.Build.targets` to always invoke `build-tree-sitter-natives.ps1`'s commit-hash stamp check so grammar SHA bumps rebuild local native libraries automatically.
- **Terraform HCL Indexed Attribute Tokenization (`CodeExplorer.Parsers.Terraform`)**:
  - Added `.Try()` backtracking to fractional and exponent numeric sub-parsers in `HclTokenizer` so indexed resource traversal expressions (e.g., `kubernetes_namespace.this.metadata.0.name`) tokenize cleanly without consuming the trailing `.` separator.

---

## [1.89.0] - 2026-11-15

### Added, Fixed & Improved
- **Self-Hosted Tree-sitter Interop (`CodeExplorer.TreeSitter`) & Unified Parser Assemblies (`CodeExplorer.Parsers.*`)**:
  - Replaced external `TreeSitter.DotNet` NuGet packages with an in-tree `LibraryImport` P/Invoke binding (`CodeExplorer.TreeSitter`) and a reproducible native grammar build pipeline (`scripts/build-tree-sitter-natives.ps1`) targeting `win-x64`, `win-arm64`, `linux-x64`, `linux-arm64`, `osx-x64`, and `osx-arm64`.
  - Standardized all 13 parser projects under `CodeExplorer.Parsers.*` (`Android`, `CSharp`, `ColdFusion`, `Go`, `Java`, `Kotlin`, `Python`, `Rust`, `Script`, `Shared`, `Sql`, `Terraform`, `TypeScript`).
- **100% 1-to-1 CLI $\leftrightarrow$ MCP Tool Equivalence (`CodeExplorer`, `CodeExplorer.Analysis`)**:
  - Extracted shared YAML/Mermaid/C4 formatting from `CodeExplorer.Server` into `CodeExplorer.Analysis.Mcp` (`McpResultFormatter`, `McpGateFormatter`, `McpImpactFormatter`, `McpLineageFormatter`).
  - Added CLI subcommands `ce map`, `ce outline`, `ce snippets`, `ce lineage`, and `ce gate anomalies`, and upgraded `--json` across all 15 CLI commands (`scan`, `map`, `deps`, `symbol`, `outline`, `snippets`, `call-chain`, `callers`, `impact`, `contracts`, `lineage`, `tests`, `gate check`, `taxonomy`, `query`) to emit the exact same payload as the corresponding 15 MCP tools.
- **Streamlined 3-Package NuGet SDK Distribution (`CodeExplorer.Cli`, `CodeExplorer.Cypher`, `CodeExplorer.Indexing`)**:
  - Consolidated published NuGet packages into 3 self-contained packages: `CodeExplorer.Cli` (global tool, reduced from ~300 MB to ~70 MB by stripping unused native `LLamaSharp` backends), `CodeExplorer.Cypher` (standalone OpenCypher engine), and `CodeExplorer.Indexing` (unified polyglot AST + ontology indexing SDK bundling `CodeExplorer.Core`, `CodeExplorer.TreeSitter`, all 13 `CodeExplorer.Parsers.*` assemblies, and cross-platform native Tree-sitter grammars).
- **LLM Token Optimization & Parameter Parity Across the 15-Tool MCP Surface (`CodeExplorer.Analysis`, `CodeExplorer.Server`)**:
  - **`check_semantic_gates` Bounded Actionable Summary**: Evaluating a gate suite without `gateId` now returns a compact summary header + 1-line tabular row per gate (`[id, status, severity, newViolations, tolerated, name]`) with `0` tolerated debt items leaked when `includeTolerated=false` (cutting clean-suite responses on large repositories from ~65K tokens to ~150 tokens). When any gate fails, `failedGates` surfaces `remediation` and up to `5` new violations per failed gate without raw SHA-256 `Fingerprint`, internal `NodeId`, or Cypher `Query` payloads; suite, single-gate, and `listOnly=true` modes now honor all filters (`category`, `platform`, `scope`, `dimension`, `includeTolerated`, `fileFilter`, `groupBy`, `limit`).
  - **`get_project_dependencies` Parameter Parity**: Now enforces `limit` (`1..500`), `type` (`all`, `runtime`, `build`), and case-insensitive substring `projectFilter` matching across inbound and outbound project/package edges.
  - **`inspect_data_lineage` & `get_service_contracts(direction='entry_points')`**: `inspect_data_lineage` now resolves `READS_FROM`, `WRITES_TO`, and `IMPLEMENTED_BY` edges via primary-key-indexed lookups (surfacing ORM entities, readers, writers, and SQL queries cleanly); `entry_points` resolves handler file paths accurately, deduplicates multi-path rows, strips internal `ws:sym:` IDs, and bounds large service payloads.
  - **`analyze_code_impact`, `get_callers`, `find_symbol`, & `get_affected_tests`**: Exact-first symbol resolution + DI method-caller and 2-hop transitive traversal in `analyze_code_impact` (cutting 465K-node repository latency from ~11s to <30ms); deduplicated inbound/table/method callers in `get_callers`; compact workspace-relative tabular output without `ws:sym:` / `NodeId` duplication in `find_symbol` (`substring` & `hybrid`) and `get_affected_tests` (impact & coverage modes).
  - **Cypher `UNION` & `CALL` Parameter Isolation (`CodeExplorer.Cypher`)**: Fixed SQLite parameter index (`@p0..@pN`) and CTE counter propagation across multi-branch `UNION` / `UNION ALL` and `CALL { ... }` subqueries in `SqliteCompiler` so literal parameters in earlier branches are never overwritten by later branches.

---

## [1.88.0] - 2026-11-15

### Added & Changed
- **Consolidated 15-Tool MCP Surface & Server Coherence Optimization (`CodeExplorer.Server`, `CodeExplorer.Analysis`)**:
  - Consolidated the MCP server surface from 32 tools down to **15 orthogonal tools** (14 pure `ReadOnly=true` tools plus `scan_workspace`), cutting eager MCP schema prompt overhead by >50% while preserving 100% of underlying `CodeExplorerRepository` and `ce` CLI capabilities:
    - `get_architecture_map` now supports `view` (`overview`, `c1`, `c2`, `c3`, `project-map`, `tiers`, `lineage`, `cqrs`) and `format` (`yaml`, `mermaid`, `c4`), absorbing `get_architecture_view` and `export_architecture_diagram`.
    - `get_service_contracts` now supports `direction` modes `entry_points` and `flow` (`entryPoint`, `maxDepth`), absorbing `get_project_entry_points` and `trace_cross_service_flow`.
    - `find_symbol` now supports `matchMode` (`substring`, `hybrid`) and extended ontology entity filters (`Type`, `Endpoint`, `Table`, `Topic`, `Project`), absorbing `search_identifiers`.
    - `get_callers` now accepts optional `methodName` to resolve concrete interface/abstract method implementations, absorbing `resolve_call_target`.
    - `get_affected_tests` now supports static call-graph reachability coverage (`coverageStatus`, `projectName`, `pathPrefix`, `limit`), absorbing `get_test_coverage`.
    - `check_semantic_gates` now supports `listOnly=true` and structural anomaly scans (`anomalies` + `projectName`), absorbing `list_semantic_gates` and `find_refactoring_opportunities`.
    - `get_taxonomy` now accepts optional `kind` (single node-kind schema specification) and `statusOnly=true` (workspace index health), absorbing `get_node_definition` and `get_workspace_status`.
    - `execute_custom_read_cypher` now supports `savedQuery`, `parameters`, and `listSaved=true` for `.codeexplorer/queries/` templates, absorbing `execute_project_query` and `list_project_queries`.
    - `scan_workspace` auto-initializes `.codeexplorer/graph.db` on first run and rebuilds cleanly with `clear=true`, absorbing `init_workspace` and `clear_workspace_index`, and resolves workspace-relative `path` arguments accurately against `workspacePath`.

---

## [1.87.3] - 2026-11-15

### Fixed
- **Dual-Target Global Tool Package (`net11.0` + `net10.0`)**:
  - `CodeExplorer.Cli` and all SDK libraries now multi-target `net11.0;net10.0` (shared `CeTargetFrameworks` in `cli/Directory.Build.props`). The tool package ships both `tools/net11.0/any` and `tools/net10.0/any`, so `dotnet tool install/update -g CodeExplorer.Cli` works again on machines with only the .NET 10 SDK (previously failed with `Settings file 'DotnetToolSettings.xml' was not found in the package`).
  - `net11.0` stays the primary target: native single-file binaries (Homebrew, GitHub Releases) and test suites are built on `net11.0`; .NET 11 hosts automatically pick the `net11.0` tool build.
  - Note: the `net10.0` revert described in `1.80.2` was never applied to the code, so releases `1.80.2` to `1.87.2` were `net11.0`-only. This release is the actual fix.

## [1.87.2] - 2026-11-15

### Fixed & Improved
- **Incremental Scan Cross-Layer Edge Preservation & TypeScript Constructor DI Resolution (`CodeExplorer.Indexing`, `CodeExplorer.Storage`)**:
  - Preserved unmodified files' `Type`, `Table`, `Query`, and cross-module Dependency Injection relationships during incremental `ce scan` (`WorkspaceIndexer`, `Layer1PhysicalAnalyzer`, `Layer3SyntacticAnalyzer`, `Layer5GlobalAnalyzer`, `OntologyUploader`, and `SqliteGraphClient.PostIndex`) so dirty-file rescans update modified TypeORM/NestJS services in seconds without resetting unchanged modules' database lineage or DI call edges.
- **Benchmarks Suite — Case Study 07 (`twentyhq/twenty`: Real-Life Feature Implementation & Architectural Self-Healing)**:
  - Published **Case Study 07** (`benchmarks/07-agent-feature-ce-vs-cbm-on-twenty/` and `code-explorer.app/benchmarks/07-agent-feature-ce-vs-cbm-on-twenty`) evaluating end-to-end feature coding and architectural guardrails (`CodeExplorer` vs `codebase-memory-mcp`) under 100% symmetric, zero-hint prompts.

---

## [1.87.1] - 2026-11-14

### Improved
- **MCP Tool Definition Quality Score (TDQS) & Schema Annotations (`CodeExplorer.Server`)**:
  - Added explicit MCP tool annotations (`Title`, `ReadOnly`, `Destructive`, `Idempotent`, `OpenWorld`) across all 32 registered MCP tools in `McpGraphHandler`.
  - Added `[AllowedValues]` and `[Range]` data annotations on constrained tool parameters so `tools/list` emits native JSON Schema `enum` and numeric range bounds.
  - Enriched all MCP tool and parameter descriptions with explicit sibling disambiguation, usage boundaries, parameter interaction rules, indexing prerequisites, and return-payload contracts aligned with the Glama TDQS specification.

---

## [1.87.0] - 2026-11-14

### Added & Improved
- **Terraform / OpenTofu / Terragrunt HCL2 Parser & Cloud Ontology Refinements (`CodeExplorer.Parser.Terraform`, `CodeExplorer.Indexing`)**:
  - Extended `HclTokenizer`, `HclParser`, and `HclReferenceCollector` to support single-character comparison/unary/division operators (`>`, `<`, `!`, `/`), `%{ if ... }` / `%{ for ... in ... }` template directives, multi-segment provider functions (`provider::aws::arn_parse(...)`), `for`-comprehension bound variables containing underscores, and per-block syntax error recovery with `SyntaxError` diagnostics.
  - Added `.tfvars` variable assignment nodes (`DEPENDS_ON { via = "tfvars" }`) and Terragrunt configuration block reference extraction (`terraform`, `inputs`, `generate`, `remote_state`, `include`).
  - Added literal vs. module-qualified database and topic naming so literal resource names reconcile with application databases/topics on `Layer 5` while parameterized module resources across subdirectories remain distinct.
  - Enabled nested Terraform/Terragrunt module boundary discovery in `SourcelessManifestDetector`, preserved `CONFIGURES` edges in `PostIndexAnalyzer`, and added a 9-repository public GitHub corpus test suite.
- **VS Code Extension Engine Lifecycle Supervisor & Typed RPC Architecture (`vscode-extension`)**:
  - Introduced `EngineSupervisor`, `EngineLifecycleFsm`, `HostRpcBroker`, `WebviewRpcClient`, and `StatusBarController` for deterministic engine process lifecycle management and typed host-webview RPC communication.
- **Complete SQLite Decoupling in `CodeExplorer.Analysis` (`CodeExplorer.Analysis`, `CodeExplorer.Storage`, `CodeExplorer.Core`)**:
  - Moved `IdentifierSearchEngine` and `TestIntelligenceService` into `CodeExplorer.Storage` behind `IGraphClient` abstractions and relocated shared test/vector models into `CodeExplorer.Core`.

---

## [1.86.0] - 2026-11-13

### Added & Improved
- **Dedicated `CodeExplorer.Storage` Assembly & SQLite Driver Isolation (`CodeExplorer.Storage`, `CodeExplorer.Core`, `CodeExplorer.Analysis`)**:
  - Extracted SQLite graph persistence (`SqliteGraphClient` and all partial files, `SqliteCypherFunctions`) into a dedicated `CodeExplorer.Storage` assembly and NuGet package.
  - Moved SQLite FTS5 / vector search (`IdentifierSearchEngine` and `IdentifierVectorEncoder`) from `CodeExplorer.Core` to `CodeExplorer.Analysis`.
  - Removed `Microsoft.Data.Sqlite`, `Dapper`, and `SQLitePCLRaw.bundle_e_sqlite3` from `CodeExplorer.Core` so `CodeExplorer.Core` and `CodeExplorer.Indexing` remain 100% storage-driver-agnostic.
  - Extended `SIG-P-B-007` (`Parser Plug-in Project Isolation`) to enforce strict assembly boundaries across `CodeExplorer.Core`, `CodeExplorer.Storage`, `CodeExplorer.Indexing`, `CodeExplorer.Gates`, and `CodeExplorer.Analysis`.

---

## [1.85.0] - 2026-11-13

### Added & Improved
- **Unified `CodeExplorer.Indexing` Assembly & Bundled Parser Package (`CodeExplorer.Indexing`, `CodeExplorer.Core`, `CodeExplorer.Analysis`)**:
  - Extracted the 5-layer indexing pipeline (`Layer 1` Physical through `Layer 5` Global, `WorkspaceIndexer`, `PostIndexAnalyzer`, and `Incremental`) into a dedicated `CodeExplorer.Indexing` assembly and NuGet package.
  - Bundled all `CodeExplorer.Parser.*` assemblies directly inside `CodeExplorer.Indexing` (`<IsPackable>false</IsPackable>` on individual parser projects) and removed circular/upward couplings from `CodeExplorer.Core` and `CodeExplorer.Indexing` to `CodeExplorer.Analysis`.
- **100% In-Memory Graph Pipeline & Single-Transaction SQLite Commit (`InMemoryGraphMaintenance`, `InMemoryGraphRepository`, `SqliteGraphClient`)**:
  - Refactored `Layer 5`, `PostIndexAnalyzer`, and `MaterializeLogicalStructureAsync` (`Domain` / `BoundedContext` synthesis, database consolidation, edge normalization, and project deduplication) to execute 100% in memory prior to the single final `CommitBulkLoadUnlockedAsync` SQLite flush.
  - Added `InMemoryGraphRepository.SaveToAsync(IGraphClient)` so graphs indexed purely in memory can be persisted to SQLite on demand.
  - Preserved zero-allocation `OntologyNode` and `Relationship` fast paths during in-memory post-processing (`WritePropertiesUtf8`), reducing `Layer 5 + PostIndex + DB Flush` latency by ~27%.
- **Terraform IaC Parser & `:CloudResource` / `DEPLOYS` Ontology (`CodeExplorer.Parser.Terraform`)**:
  - Added `TerraformProjectParser` and `TerraformFileParser` (`.tf`, `.tfvars`, `.hcl`) with `:CloudResource` node and `DEPLOYS` relationship extraction.

---

## [1.84.1] - 2026-11-13

### Fixed
- **Project Map & `UniversalGraphMap` Node Grouping**:
  - Implemented full **Category Grouping** (`group:kind:<Kind>`) and **Custom Node Grouping** (`group:custom:<id>`) in `UniversalGraphMap.tsx` so grouping on the Project Map works identically to the Architecture Map.
  - Added intra-group `internalConnections` tracking and external edge rebundling (preserving `originalSourceId` and `originalTargetId` for the Connection Inspector).
  - Connected all `InspectorSidebarView` grouping actions (`TOGGLE_TYPE_GROUPING`, `CREATE_CUSTOM_GROUP`, `TOGGLE_CUSTOM_GROUP_COLLAPSE`, `DELETE_CUSTOM_GROUP`, `UNGROUP_NODE`, `REMOVE_FROM_GROUP`) along with canvas `Shift/Ctrl/Cmd+Click` multi-selection, floating group action bar, double-click group expand, and right-click node context menu.

---

## [1.84.0] - 2026-11-13

### Added & Improved
- **Dedicated `IFileParser` and `IProjectParser` Pipeline Separation (`CodeExplorer.Core`, `CodeExplorer.Parser.*`)**:
  - Decoupled syntactic AST file parsing (`IFileParser` — `*FileParser.cs`) from Layer 2 project manifest and dependency discovery (`IProjectParser` — `*ProjectParser.cs`) across C#, Go, Java, Kotlin, Python, Rust, SQL, and TypeScript/JavaScript.
  - Eliminated monolithic dual-purpose parser classes and ratcheted `SIG-C-R-001` (God Class Prohibition), `SIG-M-I-001`, and `SIG-M-I-005` baselines down (`SIG-C-R-001` reduced to `0` violations).
- **MCP Symbol Search Precision, Path Normalization, Sticky Standby Workspace, and Directory Outlines (`b0f801cd`)**:
  - Improved `find_symbol` ranking and precision, normalized cross-platform file paths in MCP queries, added sticky standby workspace retention across MCP tool invocations, and supported directory paths in `get_file_outline`.
- **SPA Routing & Clean Sitemap URLs (`39ddd48a`, `01acc4c4`)**:
  - Switched non-root SPA routes on `code-explorer.app` to `createRoot` on direct refresh and unified clean extensionless URLs across sitemap and navigation.

## [1.83.0] - 2026-11-12
### Added
- **Ontology v2.0 Polymorphic Inheritance, `:Cloud`, `:DbSchema`, and `EXTENDS` Visualization**:
  - Introduced multi-level ontology inheritance (`:Module` -> `:Workload` / `:Library` / `:TestSuite` and `:Workload` -> `:Service` / `:App` / `:Worker` / `:CliTool`) with polymorphic OpenCypher label matching (`MATCH (m:Module)`, `MATCH (w:Workload)`, `WHERE n:Workload`, `labels(n)`).
  - Replaced legacy `:CloudService` with `:Cloud` (`{workspaceId}:cloud:{provider}`) + `-[:HOSTED_IN]->(:Cloud)` across `:Workload`, `:ExternalService`, `:Database`, and `:Topic`, retired legacy `:ApiInUse` and `USES_API` from Layer 4 emission and the public ontology schema, and introduced `:Database -[:CONTAINS]-> :DbSchema -[:CONTAINS]-> :Table | :Procedure`.
  - Scoped runtime and contract relationships unambiguously across subtypes (`:Workload -[:SERVICE_CALL]-> :Service | :ExternalService`, `:Service -[:EXPOSES]-> :Endpoint`, `:Service -[:COORDINATES_WITH]-> :PeerMesh`, `:Worker -[:SUBSCRIBES_TO]-> :Topic`) and eliminated duplicate `CONTAINS` edges to `:Endpoint`, `:ApiInUse`, and `:ExternalService`.
  - Updated Ontology Explorer (VS Code Extension and `code-explorer.app/ontology`) with layer filters, in-window expand/fit, interactive per-hierarchy collapse/expand toggles (`+N` / `−`), a draggable floating entity inspector overlay, and dashed `EXTENDS` generalization arrows with hollow triangle arrowheads.
- **Elastic Spring-Force Ontology Simulation (`OntologyForceGraph.tsx`, `ontologyGraphLayout.ts`, `ontology-graph-client.mjs`)**:
  - Added live 60fps D3-style spring-force graph simulation with degree-weighted elastic link pull during node drag, smooth spring relaxation on pointer release, coordinate preservation across filter/`EXTENDS` toggles, interactive `Air` (`0.1x` to `2.4x`) and `Hub` (`0.0x` to `5.0x`) spacing sliders, full non-colliding edge label rendering, and a `Freeze` physics pinning toggle across both the VS Code Extension and `code-explorer.app/ontology`.
- **Vite + React + TypeScript SPA Website (`site/`)**:
  - Migrated `code-explorer.app` to a unified Vite + React + TypeScript Single-Page Application with instant client-side routing across `/`, `/ontology`, `/architectures`, `/benchmarks`, `/benchmarks/:slug`, and `/privacy`.

### Fixed
- **Standalone Trimmed Release Binary & Clean-Environment Installation (`TrimmerRoots.xml`, `WorkspaceLocator.cs`, `launch.mjs`, `InitCommandHandler.cs`, `GateOptions.cs`, `install.ps1`, `release.yml`)**:
  - Preserved `ce`, `CodeExplorer.Core`, `CodeExplorer.Cypher`, and `CodeExplorer.Server` in `TrimmerRoots.xml` so `-p:PublishTrimmed=true` single-file release binaries retain C# compiler-generated anonymous types required by Dapper SQL parameterization during `ce scan`.
  - Updated `WorkspaceLocator.Find` and `plugins/code-explorer/mcp/launch.mjs` to store managed binaries in platform application data (`%LOCALAPPDATA%\CodeExplorer\bin` / `~/.local/share/codeexplorer/bin`) and ignore home-directory or global-state-only `.codeexplorer` folders (`last_workspace.txt`, `bin/`) when resolving project workspaces.
  - Added positional workspace directory support to `ce init <dir>` and `ce gate check <dir>`, added Windows ARM64 (`win-arm64`) detection to `site/install.ps1`, and raised the `build-matrix` job timeout in `.github/workflows/release.yml` to prevent `macos-latest` runner queue cancellations.

## [1.82.0] - 2026-11-12

### Added
- **Consent-First MCP Registration in VS Code Extension (`mcpRegistration.ts`, `processManager.ts`, `extension.ts`, `package.json`)**:
  - Added non-blocking startup consent prompt (`Register MCP` / `Later` / `Don't Ask Again`, controlled by `codeExplorer.mcp.promptToRegister`) when CodeExplorer is not yet registered in the host IDE's MCP configuration.
  - Registered native VS Code MCP provider (`codeExplorer.mcpProvider` via `vscode.lm.registerMcpServerDefinitionProvider`) gated strictly by user consent, alongside global config writers for VS Code, Cursor, Google Antigravity, Windsurf, and Claude Code.
  - Added interactive multi-select `CodeExplorer: Register MCP Server for AI Agents` (`codeExplorer.registerMcp`) command so users can pick exact target IDEs/agents at any time.
- **Multi-Agent Marketplace Plugin Bundle (`plugins/code-explorer/`, `.claude-plugin/`, `.cursor-plugin/`, `.agents/plugins/`, `gemini-extension.json`)**:
  - Added native plugin manifests, `SKILL.md` routing instructions, `AGENTS.md` exploration rules, and zero-dependency `plugins/code-explorer/mcp/launch.mjs` stdio launcher (resolving local binaries or auto-provisioning from GitHub Releases) for Claude Code, Cursor, OpenAI Codex, Gemini CLI, and Google Antigravity.
- **Interactive Ontology Explorer & Schema Generator (`OntologyExplorerView.tsx`, `OntologyForceGraph.tsx`, `ArchitectureViewEngine.OntologyServices.cs`, `ServerRouteBuilderExtensions.Ontology.cs`, `CodeExplorer.OntologyGen`)**:
  - Added interactive 5-layer graph ontology map (`codeExplorer.openOntologyMap`, `GET /api/ontology`, and WebSocket schema queries) with force-directed canvas rendering, layer/category filtering, relationship inspection, and live entity counts.
  - Added `JsonSchemaRenderer` and generated canonical `proto/ontology-schema.json` alongside updated `docs/ontology.md` and relationship definitions (`TESTS`, `TRANSITIVELY_CALLS`, `ATTRIBUTED_TO`).
- **Website Interactive Ontology & Architecture Showcase (`site/ontology.html`, `site/architectures.html`)**:
  - Added interactive ontology explorer and real-world open-source architecture showcase pages on `code-explorer.app`.

### Improved & Fixed
- **CLI `ce configure` Global Executable Resolution (`McpCommandResolver.cs`, `ConfigureOptions.cs`, `ConfigureCommandHandler.cs`, `CursorAdapter.cs`, `VsCodeAdapter.cs`)**:
  - Added `--command-path` flag and automatic full-path fallback (`Environment.ProcessPath`) when writing global MCP configs while `ce` is not on system `PATH`.
  - Updated Cursor global Windows config path to `~/.cursor/mcp.json` and added `ConfigScope.Global` (`User/mcp.json` with `"servers"` / `"type": "stdio"`) support to `VsCodeAdapter`.

## [1.81.0] - 2026-11-12

### Added
- **Semantic Gates CI/CD Output Formats (`GateCommandHandler.CiFormats.cs`, `GateOptions.cs`)**:
  - Added `--format sarif` (SARIF v2.1.0 schema output with rule descriptors, severity levels, physical locations with `startLine`/`startColumn`, `codeExplorerViolationHash/v1` fingerprints, and ratchet baseline suppressions).
  - Added `--format github` (GitHub Actions workflow annotations `::error` and `::warning` with escaped file, line, column, and rule metadata) across `ce gate check`, `ce gate details`, and `ce gate violations`.

### Fixed & Improved
- **Gate Editor 0-Row Node Query Validation (`WebSocketServerHandler.Endpoints.cs`)**:
  - Fixed `TestGateQueryAsync` so OpenCypher queries returning bound graph entities (`RETURN fn, r, tgt` or `RETURN DISTINCT f`) with zero current violations no longer report false-positive `missingColumns` (`file`, `line`, `symbol`).
- **Universal Edge & Node Evidence Provenance Merging (`EvidenceProvenanceHelper.cs`, `PostIndexAnalyzer.cs`, `PostIndexAnalyzer.Databases.Helpers.cs`, `SqliteGraphClient.PostIndexMaintenance.cs`)**:
  - Added `EvidenceProvenanceHelper.PropagateEdgeProvenance` and merged `evidence_ids`, `call_sites`, and `operation` across multiple consolidated database edges in `UploadProjectDatabaseRelationshipsAsync` and transitive library-lifted edges in `LiftTransitiveSemanticRelations`.
  - Included `READS_FROM` and `WRITES_TO` relationships in `LoadDatabaseCandidateRelationshipsAsync` during Layer 5 database canonicalization.
- **Structured Diagnostics on `GetNodeUsagesAsync` (`ArchitectureViewEngine.DatabaseEvidence.cs`, `WebSocketProtocol.cs`)**:
  - Replaced silent `catch` blocks in `GetNodeUsagesAsync` with `RecordEvidenceWarning` and `NodeUsagesResponseDto.Warnings`, ratcheting down the `SIG-M-I-005` baseline.

## [1.80.5] - 2026-11-11

### Changed & Improved
- **MCP & CLI Surface Cleanup (`McpGraphHandler.cs`, `McpGraphHandler.Tools.cs`, `CodeExplorerRepository.Lineage.cs`, `Program.cs`, `HelpDisplay.cs`)**:
  - Temporarily hidden experimental **Domains & Bounded Contexts** from MCP (`get_bounded_contexts`, `manage_domain`, `assign_service_domain`, and `'domain'` view/diagram modes) and CLI (`ce domain`, `ce intent`, `ce model`, `ce scan --intent`) while keeping underlying ontology and services intact for upcoming architecture rework.
  - Filtered `Domain`, `BoundedContext`, `LogicalStructure`, `BELONGS_TO_DOMAIN`, and intent/domain properties from `get_taxonomy` / `ce taxonomy`, `scan_workspace`, and `get_workspace_status` summaries.

## [1.80.4] - 2026-11-11

### Fixed
- **Project Map Direct Source Root Files (`ProjectMapPartitioner.cs`, `ProjectMapBuilder.cs`, `ProjectMapClassifier.cs`)**:
  - Stopped collapsing non-recursive files inside `src/` into a single shared `(root files)` or `src` bucket during folder/submodule partitioning; each direct file in `src/` now renders as its own individual `File` node alongside sibling folder modules.
  - Prevented `DeriveFileModuleName` from naming root `src/index.*` functional modules `src` by skipping transparent source-root directory segments (`src`, `source`, `sources`).
  - Excluded JS/TS bundler, linter, test-runner config files (`eslint.config.*`, `jest.config.*`, `next.config.*`, `postcss.config.*`, `tailwind.config.*`, `prettier.config.*`, `vitest.config.*`, `playwright.config.*`, etc.) and ambient `.d.ts` declarations from distorting `DetectSourceRoot` share calculation.

## [1.80.3] - 2026-11-11

### Changed & Improved
- **VS Code Extension Tree Simplification (codeExplorerTreeProvider.ts, codeExplorerTreeHelpers.ts, package.json)**:
  - Hidden experimental **Domains & Bounded Contexts** (Bounded Context Map, Domains & Bounded Contexts tree section, and AI intent distillation menu actions) from the sidebar tree while retaining the underlying modules for upcoming v2 architecture rework.
  - Extracted strongly-named tree item, icon, and label constants and documented optional file-probe catch blocks, reducing baseline technical debt on SIG-M-I-001 and SIG-M-I-005.
- **Architecture v2 Proposal (docs/proposals/vscode-extension-architecture-v2-proposal.md)**:
  - Added comprehensive 4-phase architectural specification for the System · Modules · Code · Data · Gates tree, hexagonal GraphSessionStore + renderer adapters, and single-broker EngineSupervisor RPC lifecycle.
## [1.80.1] - 2026-11-11

### Added & Improved
- **Tree-Sitter Go 1.26 Grammar Patch & Receiver Method Linking (`GoFileVisitor.Receivers.cs`, `GoParser.cs`)**:
  - Updated Go grammar and parser to support Go 1.26 language features.
  - Implemented struct receiver method resolution, cross-linking receiver methods to their parent types and updating member declarations.
  - Enhanced generated file filtering heuristics in Go workspaces.
- **OpenCypher Engine Pattern Comprehension Joins (`SqliteCompiler.VariablePaths.cs`)**:
  - Fixed pattern comprehension joins and variable-length path resolution in the SQLite Cypher compiler.
- **Core Parser Safeguard (`TreeSitterSyntaxBuilder.cs`)**:
  - Added `MaxAstDepth` safeguard to prevent stack overflow when parsing pathologically nested syntax trees.
- **Multi-Language Validation Test Harness**:
  - Added automated multi-language scanning verification harness across 120 target repositories (`scripts/multilang-repositories.json`, `scripts/run-multilang-validation.ps1`).
- **Benchmark Case Study 06: Pre-Commit Architectural Guard (`benchmarks/06-precommit-architectural-guard/`)**:
  - Added Case Study 06 on `argoproj/argo-cd` demonstrating deterministic 398 ms pre-commit architectural guard (`ce gate check`) vs 4m 24s iterative agent search.
  - Published interactive case study page to website (`site/benchmarks/06-precommit-architectural-guard.html`) and updated benchmark catalogs.
- **Architectural Gate Invariance Compliance (`ArchitectureViewEngine.ProjectMap.cs`)**:
  - Extracted column names and path separators to named constants in project map fallback queries to satisfy `SIG-M-I-001`.

## [1.80.0] - 2026-11-11

### Added & Improved
- **Full Upgrade to .NET 11 (`net11.0`) & Zero-Warning Trimming**:
  - Migrated all 21 projects across `cli/src/` and `cli/tests/` to target .NET 11 (`net11.0`) and C# 14.
  - Upgraded GitHub Actions CI and Release build workflows to .NET SDK `11.0.x`.
  - Delivered up to **2.47× faster** AST rule evaluation (163 ms vs 402 ms across 3,000 files / 504k visits) and ~11% faster synthetic graph query latency via .NET 11 JIT and runtime optimizations.
  - Enabled assembly trimming (`PublishTrimmed=true`) with targeted trim-safe ontology annotations and `TrimmerRoots.xml`, shrinking standalone binary footprints by **41.6%** (from 91.7 MB down to **53.6 MB**) with zero trim warnings and 100% test and architectural gate parity.
  - Transitioned single-file publishing profiles to modern in-memory assembly loading, deprecating `IncludeAllContentForSelfExtract` and achieving zero compilation/publish warnings (`NETSDK1244`).
- **Resilient Project Map File & Project Discovery (`ArchitectureViewEngine.ProjectMap.cs`)**:
  - Eliminated rigid dependencies on explicit `(Project)-[:CONTAINS]->(File)` edges by using `MATCH (p:Project) OPTIONAL MATCH (p)-[:CONTAINS]->(f:File)` with fallback counting via `f.project_name = p.name` and path prefix matching.
  - Added resilient fallback resolution in `LoadProjectMapFilesAsync` to locate project files even in workspaces where `CONTAINS` edges were omitted or interrupted during bulk ingestion.
  - Guaranteed `projectRels` persistence in `ctx.TreeRelationships` during Layer 3 parsing.
- **Dedicated VS Code Output Channels for Tool Lifecycle & Protocol Logs (`extension.ts`)**:
  - Separated tool execution / binary management logs and communication protocol traffic into two distinct VS Code output channels: `CodeExplorer` and `CodeExplorer (Protocol)`.
- **Inspector Header UI Clean-up (`InspectorSidebarView.tsx`)**:
  - Removed the redundant dock button from the inspector sidebar header, decluttering the view controls.
- **Cypher Recursive Path Limit Safeguard (`SqliteCompiler.cs`)**:
  - Implemented `MaxPathTraversals` safeguard across compiled Cypher path traversals to protect against unbounded recursion.

## [1.79.0] - 2026-11-10

### Added & Improved
- **Semantic Argument & Parameter Provenance in Knowledge Graph (`Parameter`, `CallArgument`, `HAS_PARAMETER`, `PASSES_ARGUMENT`, `FLOWS_TO`, `TARGETED_BY`)**:
  - Extended the Layer 3 ontology with strongly-typed `:Parameter` (`ParameterNode`) and `:CallArgument` (`CallArgumentNode`) nodes materialized strictly for semantically colored call/parameter slots (`ParameterNature != Unspecified`), alongside 4 orthogonal enum dimensions (`ParameterNature`, `ArgumentProvenance`, `ExpressionRole`, `ConstantValueKind`) and `ConstantValueClassifier` while preserving `:CallLiteral` / `[:PASSES_LITERAL]` for `SIG-M-I-001`.
  - Added intra-procedural AST slicing (`Layer3SemanticArgumentCollector`, `Layer3ArgumentExpressionEvaluator`) and expanded `PlatformParameterCatalog` across positional sinks, parameter attributes/decorators (`[FromRoute]`, `@Query`, `@Mutation`), and options-object keys (`sql`, `text`, `query`, `url`, `uri`, `endpoint`, `baseURL`, `path`, `topic`, `queue`, `routingKey`, `connectionString`, `headers`, `auth`), tracing literals, constants, fields, caller parameters, env/config lookups, `??` / `||` / `?:` fallbacks, `+` concatenations, and interpolated templates.
  - Added Layer 5 interprocedural fixed-point parameter coloring (`MaxInterproceduralHops = 6` across `CALLS`, `IMPLEMENTS`, and `INHERITS_FROM`), top-down composite template assembly (`SemanticArgumentPropagator`), and downward Layer 4 $\to$ Layer 3 `[:TARGETED_BY]` target grounding (`SemanticTargetGrounder` linking `Table`, `Procedure`, `Endpoint`, `ExternalService`, `Topic`, and `Database` to `:CallArgument`).
- **Superpower 3.0.0 Multi-Dialect Combinator SQL Parser (`BaseSqlParser` + 8 Dialects)**:
  - Replaced regex-based SQL table extraction with a typed `Superpower` parser-combinator hierarchy (`SqlTokenizer`, `SqlStatementAst`, `BaseSqlParser`, `SqlDialectDetector`, `SqlDialectParserFactory`) supporting **ANSI SQL**, **PostgreSQL** (`::type`, `DISTINCT ON`, `RETURNING`, `$tag$`), **MySQL** (backtick identifiers, `STRAIGHT_JOIN`, `ON DUPLICATE KEY UPDATE`), **T-SQL** (`[bracket]` identifiers, `TOP (N)`, `WITH (NOLOCK)`, `EXEC`, `MERGE`), **PL/SQL** (`CONNECT BY`, `MERGE`, package procedures), **BigQuery** (backtick `project.dataset.table`, `UNNEST`), **ClickHouse** (`FINAL`, `PREWHERE`, `SAMPLE`, `ENGINE = ...`), and **Salesforce SOQL** (`SELECT ... FROM Object__c`, relationship dot-paths), eliminating prose/log/HTML/header SQL false positives.

## [1.78.1] - 2026-11-10

### Added & Improved
- **Project Map Node Grouping & Right-Click Context Menu (`UniversalGraphMap.tsx`)**:
  - Implemented category grouping (`groupedTypes`) for Project Map entity kinds (`Module`, `Type`, `Table`, `Topic`, `EntryPoint`, etc.) and custom arbitrary node grouping (`customGroups`) via canvas multi-selection (`Shift+Click`) and the Inspector sidebar.
  - Added full right-click context menu on nodes with `Group Selected`, `Add to group`, `Group all downstream (N)`, `Ungroup / Expand`, `Hide Node`, `Hide Downstream`, and `Hide all {kind}s`.
- **Flat YAML Array Serialization for Single-Variable Queries (`ToonYamlSerializer`)**:
  - Formatted single-column query results (`result.Columns.Count == 1`) as flat YAML arrays (`- <value>`) instead of repeating key dictionaries (`- col: <value>`), saving 30–50% tokens on lists of paths, names, and identifiers for LLM prompts.
  - Formatted single-column entity objects (`RETURN f`) as clean object arrays without synthetic column wrappers (`- f:`).
- **Post-Indexing Bulk Loading Fix (`SqliteGraphClient.PostIndex.cs`)**:
  - Fixed typed `Relationship` instantiation for `_bulkRelationships` entries during post-indexing bulk loads of `TransitivelyCalls` and `AttributedTo` edges.
- **OpenCypher `EXISTS { ... }` / `COUNT { ... }` Subqueries, Sliced Aggregation Stage Materialization, & `OPTIONAL MATCH` Decomposition (`CodeExplorer.Cypher`)**:
  - Added full OpenCypher `EXISTS { ... }` and `COUNT { ... }` brace subquery expressions (supporting full subqueries with `RETURN`, return-less `MATCH ... WHERE ...`, and shorthand pattern predicates, lifting uncorrelated recursive path CTEs to top-level `WITH RECURSIVE`).
  - Automatically materialized `WITH ..., collect(...) AS alias` aggregation stages into `_stage_k` CTEs (preserving declared relationships and properties) whenever `WITH ... WHERE` or `UNWIND` evaluates list quantifiers (`any`/`all`/`none`/`single`), comprehensions, or `IN` predicates over aggregated aliases, and materialized `RETURN` / `ORDER BY` aggregations wrapped in `json_each` subqueries (such as `collect(p.name)[0..5]`).
  - Preserved named relationship and head node variables (`acc2.properties`), tail-anchored fixed-length patterns, `count(DISTINCT ...)`, and variable-length exclusion (`*1..2`) in `OPTIONAL MATCH` subquery decomposition, fixed non-aggregating `WITH` clauses polluting downstream `RETURN` `GROUP BY` keys, and added native JSON array concatenation for OpenCypher list `+` expressions (`collect(b.extends) + [t.extends]`).
- **Inline Scalar Arrays in Tabular YAML & Standard MCP Server Instructions (`ToonYamlSerializer`, `CodeExplorer.Server`)**:
  - Kept multi-column Cypher result sets with 1D scalar `collect(...)` array columns in compact `columns` / `rows` tabular YAML format (`3–4×` smaller than verbose per-row object sequences) with lossless nested flow-array parsing.
  - Added standard MCP `ServerInstructions` and concise general ontology semantics in `get_taxonomy` (`attributes` direct symbol scope, `extends`/`implements` vs `INHERITS_FROM`/`IMPLEMENTS`, and `ACCESSED_BY.operation`).

## [1.78.0] - 2026-11-10

### Added & Improved
- **Multi-Language Syntactic Annotations / Attributes / Decorators (`attributes` on `TypeNode`, `FunctionNode`, `MemberNode`)**:
  - Populated `DeclarationSyntax.Annotations` across C#, TypeScript/JavaScript, Python, Java, and Rust at the Universal AST (`UAST`) level (`TreeSitterSyntaxPopulator` and sibling decorator propagation in `TreeSitterSyntaxBuilder`), exposing a canonical comma-separated `attributes` property on `Type`, `Function`, and `Member` nodes.
- **Systemic Member Call Tracking (`ACCESSED_BY`, `OF_TYPE`), C# Extension Methods, & Non-Test Call Isolation**:
  - Added `(m:Member)-[:ACCESSED_BY {operation, line}]->(fn:Function)` and `(m:Member)-[:OF_TYPE]->(t:Type)` edges in Layer 5 global resolution (including inherited base-class members), stripped generic type arguments (`<...>`) from C# member call names, registered C# extension methods (`this T receiver`) under `ReceiverType.MethodName`, preferred direct receiver-type members over extension overloads in `SelectVisibleSymbolCandidate`, and isolated non-test production code from resolving calls or interface implementations to test mocks.
- **Multi-Hop `OPTIONAL MATCH` `LEFT JOIN ON` Conjunct Pushdown (`CodeExplorer.Cypher`)**:
  - Fixed `SQLite Error 1: 'ON clause references tables to its right'` on multi-hop `OPTIONAL MATCH` patterns with compound `WHERE` predicates by decomposing `WHERE` expressions into top-level `AND` conjuncts and attaching each conjunct to the earliest `LEFT JOIN ... ON` clause where all its referenced variables are bound, and kept 1-hop `OPTIONAL MATCH` patterns anchored at `Target` as flat `LEFT JOIN` joins.
- **Global Multi-Workspace MCP Resolution (`roots/list` + Standby Isolation)**:
  - Enabled a single global MCP server registration (`ce configure <target> --scope global`) to work dynamically across multiple workspaces without hardcoding `WORKSPACE_ROOT` or `cwd` in global configs: resolves explicit `workspacePath` tool arguments first, HTTP `?ws=` query parameters or `--root`/`WORKSPACE_ROOT` server pins second, dynamic MCP client `roots/list` (`roots/list_changed` invalidation + `%3A` file URI decoding + multi-root disambiguation) third, and isolated Standby Mode fourth (never falling back to process `CWD` or `last_workspace.txt`).
- **Lossless `ACCESSED_BY` Multi-Operation Merging, Canonical Unaliased Cypher Columns, & Polyglot Root Isolation**:
  - Merged distinct `operation` values across intra-batch and cross-batch edge deduplication (`EvidenceProvenanceHelper.MergeRelationships` + `SqliteGraphClient._bulkRelationships`) so functions invoking multiple operations on the same injected member preserve all distinct operations (e.g., `"GetAsync, QueryIndex, SaveAsync"`).
  - Emitted canonical OpenCypher column aliases (`c.name`, `labels(c)`, `type(r)`, `count(DISTINCT m)`) for unaliased `RETURN` items in `SqliteCompiler.BuildSelectColumns`, lowered `ToonYamlSerializer` scalar tabular threshold to `>= 5` rows, preserved `""` vs `null` in tabular cells, and quoted comma-containing strings inside YAML flow rows.
  - Isolated `LinkNestedSubProjects` in `Layer2BoundariesAnalyzer.Scanning` by language ecosystem so root build `package.json` manifests in polyglot repositories never synthesize cross-ecosystem `DEPENDS_ON` edges to nested C# `.csproj` projects.

## [1.77.3] - 2026-11-10

### Fixed & Improved
- **Custom Tree-Sitter Grammars (C#, TypeScript, JavaScript) (`build-tree-sitter-natives.ps1`)**:
  - Updated `vmikhailov/tree-sitter-c-sharp` (`37498446`) to support `#if` preprocessor blocks inside `attribute_argument_list` (including trailing commas inside `#if` branches) and external scanner `NUL_CHARACTER_LITERAL_CONTENT` (`0x00` byte inside `'...'` character literals).
  - Updated `vmikhailov/tree-sitter-typescript` (`4f96ecde`) and added `vmikhailov/tree-sitter-javascript` (`1f0ac36f`) across all 6 native RIDs so contextual `using` identifiers in assignment expressions (`using = ...`) and member expressions parse with 0 syntax errors.
- **Scoped Python `"attribute"` CST Alias in `SyntaxKindResolver` (`SyntaxNodes.cs`)**:
  - Restricted `SyntaxKindResolver.Matches(node, "attribute")` matching `MemberAccessExprSyntax` to Python documents only (`node.Document?.LanguageName == "python"`), eliminating false-positive `OPTIONS:/` and `GET:/` endpoints on C# `.Options` and `.Get(...)` member accesses in `AspNetCoreLibraryParser`.
- **Scan Issue Diagnostics & VS Code Server Health**:
  - Added `ScanIssue` summary diagnostics in `ce scan` / `ce status` and resilient server endpoint/binary discovery in the VS Code extension.

## [1.77.2] - 2026-11-10

### Fixed & Optimized
- **Recursive CTE Neighbor Anchor Pushdown & `WITH ... ORDER BY ...` Support (`CodeExplorer.Cypher`)**:
  - Extended `BuildAnchorFilterConditions` and `ScoreAnchorSelectivity` in `SqliteCompiler.VariablePaths` to push 1-hop non-optional neighbor constraints (`EXISTS` semi-join over adjacent edges/nodes and `WHERE` predicates) into recursive CTE anchors and walk from the higher-selectivity endpoint (`5.7×` faster multi-hop `Endpoint -> Function -> CALLS*0..3 -> Function -> Table` lineage queries on large monorepos).
  - Added support for `ORDER BY`, `SKIP`, and `LIMIT` clauses inside `WITH` pipeline stages (`ClauseParsers.With` and `SqliteCompiler.ProcessStageSplitCte`).
- **Compact Tabular YAML Serialization for Multi-Row Scalar Queries (`ToonYamlSerializer`)**:
  - Updated `ToonYamlSerializer.SerializeYaml(CypherQueryResult)` to emit `columns: [...]\nrows:\n- [...]` for flat scalar query results with `> 25` rows, avoiding repeated column keys per row and keeping multi-row CLI/MCP query responses within inline output budgets.
- **BullMQ Exported Class `@Processor` Scope Resolution (`BullMqLibraryParser`)**:
  - Fixed `BullMqLibraryParser` to inspect `ClassDeclaration` children inside `ExportStatement` parents when resolving `@Processor(...)` decorators on `export class ...` workers, preventing duplicate `<module_init>` `SUBSCRIBED_BY` edges.

## [1.77.1] - 2026-11-10

### Changed & Refactored
- **Superpower Combinator GraphQL Parser (`GraphQLFileParser` / `GraphQLDocumentExtractor`)**:
  - Replaced imperative character/token loops in `GraphQLDocumentExtractor` with a declarative `Superpower` tokenizer (`TokenizerBuilder<GraphQLToken>`) and parser combinator pipeline (`TokenListParser<GraphQLToken, T>`), properly handling GraphQL block strings (`"""..."""`), inline fragments (`... on Query`), field aliases, directives, and template literal interpolations (`${...}`).
- **SQLite Schema DDL & Test Suite Optimization**:
  - Moved the legacy `file_registry.size_bytes` column check out of `CreateTablesAndAuxiliaryIndices()` into `TryRunSchemaMigrator` (`fromVersion < 6`) and removed redundant index drop/recreate operations on fresh database connections.
  - Removed obsolete `JsonSerializer` microbenchmarks and legacy comparison helpers from `NodeFactoryTests`, replaced `JsonSerializer`/`JsonElement` test helpers in `SqliteCypherFunctions` with zero-DOM `Utf8JsonReader`, and consolidated redundant test database schema conversions (`[OneTimeSetUp]` + direct `JSONB` DDL).

## [1.77.0] - 2026-11-10

### Added & Changed
- **Direct Service-to-Caller Edge (`CALLED_BY`) & Functional Target Enforcement**:
  - Added direct `Service|ExternalService -[:CALLED_BY]-> Function` edges (`CalledByRelationship` / `PostIndexAnalyzer.CalledBy`) so HTTP/gRPC client callers can be discovered in a single hop from target `Service` nodes.
  - Restricted `CALLED_BY`, `PUBLISHED_BY`, and `SUBSCRIBED_BY` relationships strictly to functional `Function` symbols (`ProcedureSymbols`), moving top-level declarative messaging registrations onto `<module_init>` (`FunctionNode`) and BullMQ `@Processor` queue bindings onto worker handler methods (`process` / `handle` / `execute`) so `File` nodes are never targeted as callers, publishers, or subscribers.
- **Interprocedural Messaging Dataflow & GCP PubSub / Kubernetes DNS Resolution**:
  - Extended `GcpLibraryParser`, `AstHelper`, `AstScopeResolver`, and `Layer5GlobalAnalyzer` to resolve PubSub topics across helper factory methods (`.topic(param)`), interprocedural parameter propagation (`ArgFlow` on `CALLS`), array destructuring (`const [topic] = await ...get()`), class field call-expression initializers, constructor assignments, 0-arg getters, and full GCP resource paths (`projects/<project>/topics/<name>`).
  - Extended `ConstantRegistry` environment variable derivation to preserve `_TOPIC` suffixes when stripping `_SUB*` consumer keys and check project constants before algorithmic fallback.
  - Extended `PostIndexAnalyzer.EdgeNormalization` to resolve multi-segment internal Kubernetes service hostnames (`<svc>.internal-service-<svc>.<cluster>`) to workspace `Service` projects.

## [1.76.0] - 2026-11-10

### Added & Changed
- **Unified Token-Minimal YAML Output Across CLI (`ce`) and MCP Tools**:
  - Replaced verbose JSON and Markdown table outputs across all `ce` CLI commands (`status`, `taxonomy`, `search`, `callers`, `trace`, `deps`, `contracts`, `query`, `queries`, `test`, `coverage`, `intent`, `ingest`) and MCP tools with compact, token-efficient YAML (`ToonYamlSerializer.SerializeYaml` / `SerializeObject`).
  - Removed legacy `format` parameters (`json`, `markdown`, `mermaid`) from `CodeExplorerRepository` and `McpGraphHandler`, standardizing on a single deterministic YAML representation.
- **Attribute-Driven 5-Layer Ontology Taxonomy (`ce taxonomy` / `get_taxonomy`)**:
  - Grouped `nodes:` in `ce taxonomy` and MCP `get_taxonomy` into the 5 canonical ontology layers (`L1_physical`, `L2_boundaries`, `L3_syntactic`, `L4_semantic`, `L5_logical`) derived directly from `[OntologyNode(layer: ...)]`, with `common_properties: [id, name, path, project_id]` and flat grouped `relationships:` (`REL: [SrcA|SrcB -> DstA|DstB]`).
  - Added `bool isSystem = false` to `[OntologyProperty]` and annotated all internal/UI properties across `CompositeNode` and Layer 1–5 ontology records, eliminating hardcoded exclusion sets (`IgnoredTaxonomyLabels`, `IgnoredTaxonomyUiProperties`, `TaxonomyCommonProperties`) in favor of reflection-driven `OntologyRegistry` metadata (`IsSystemNode`, `IsSystemProperty`, `CommonPropertyKeys`).
- **CLI Streamlining**:
  - Removed the redundant `ce view` command (`ViewCommandHandler` / `ViewOptions`), consolidating ontology and layer inspection into `ce taxonomy` and workspace summaries into `ce status`.

## [1.75.2] - 2026-11-09

### Changed & Refactored
- **Ontology-Driven UAST Value & Scope Resolution (`AstValueResolver`, `AstScopeResolver`, `ConstantRegistry`)**:
  - Eliminated string-based receiver and configuration heuristics (`"this."`, `"self."`, `"base."`, `"config."`, `"settings"`, `"broker"`) across `AstValueResolver`, `AstScopeResolver`, `ConstantRegistry`, and `AstHelper` in favor of first-class UAST properties (`ParameterPassingMode.Receiver`, `MemberAccessExprSyntax.IsSelfOrSuperAccess`, `MemberAccessExprSyntax.IsEnvironmentLookup`, `CallExprSyntax.ValueSemantics`, and `SyntaxNode.IsScopeBoundary`).
  - Added project-scoped leaf constant indexing (`_projectConstantsByLeaf`) and lexical receiver-type resolution (`AstScopeResolver.TryResolveExpressionTypeName`) so cross-class configuration properties (`this.pubSubConfig.topicName`, `brokerConfig.OrdersTopic`) resolve deterministically without cross-project leakage.
  - Added `Urn` ontology predicates (`IsSymbol`, `IsFile`, `IsProcedure`, `HasDeclaringFilePath`, `DeclaringFilePath`) and `Reference` / `CallExprSyntax` receiver metadata (`ReceiverName`, `MemberName`, `HasExplicitReceiver`), replacing ad-hoc URN and dot-splitting in Layer 3 and Layer 5.
  - Extended `TreeSitterSyntaxPopulator` to populate `AnnotationSyntax.Arguments` for key-value attribute arguments (e.g. Rust `#[serde(default = "fn")]`) and `AstValueResolver.TryResolveBinary` to evaluate nullish/logical fallback expressions (`||`, `??`).

## [1.75.1] - 2026-11-09

### Changed & Fixed
- **On-the-Fly Tree-sitter Native Grammar Cross-Compilation (`cli/.Build/runtimes`)**:
  - Removed 18 precompiled `.dll`, `.so`, and `.dylib` native binaries from source control (`cli/src/Parsers/CodeExplorer.Parser.Shared/runtimes/`) and replaced them with on-the-fly cross-compilation into `cli/.Build/runtimes/<rid>/native/` via `scripts/build-tree-sitter-natives.ps1` and `cli/Directory.Build.targets` using portable Zig CC (`0.13.0`).
  - Consolidated CI release output and intermediate build artifacts under `cli/.Build/`.
- **TypeScript / TSX Grammar & Semantic Extraction Refinements**:
  - Extended `tree-sitter-typescript` and `tree-sitter-tsx` grammar patches to support contextual keywords `unique`, `unknown`, and `never` in `_reserved_identifier` (e.g., `i < unique.length`) and embedded NUL bytes (`\0`) inside template literals.
  - Resolved curried method invocations (`this.service.method()(arg)`), TypeScript enum-backed controller route prefixes (`@Controller(RouteKey.Asset)`), BullMQ `@Processor` / `@OnJob` queue bindings, and Drizzle/SQL table name validation across monorepo packages.

## [1.75.0] - 2026-11-08

### Added & Changed
- **Strongly-Typed Graph Ontology & SQLite Schema v6 (`NodeKind` & `RelationshipKind`)**:
  - Replaced stringly-typed `Node.Kind`, `Relationship.Kind`, and `Reference.Kind` properties with canonical `NodeKind` and `RelationshipKind` enums across the entire indexing pipeline, database layer, and query engine.
  - Upgraded SQLite graph schema to **v6** (`nodes.kind INTEGER NOT NULL` and `edges.kind INTEGER NOT NULL`) backed by zero-allocation `FrozenDictionary` bidirectional codecs (`GraphKindCodec`), eliminating string allocations and reducing database storage footprint.
  - Tightened `SIG-C-C-001` (`Disallow Stringly-Typed Taxonomies and Classifications`) to strictly enforce enum typing on all `*Kind`, `*Category`, `*Role`, `*Severity`, `*Protocol`, and `*Visibility` properties across production classes.
- **Single-Pass `IAsyncEnumerable` Layer 3 Syntactic Pipeline (`StreamProjectSyntaxTreesAsync`)**:
  - Refactored `Layer3SyntacticParser` from a two-pass project loop into a single-pass `IAsyncEnumerable` pipeline (`StreamProjectSyntaxTreesAsync`) that streams projects, parses ASTs into UAST (`SyntaxDocument` / `SyntaxTree`), and immediately executes language visitors (`ProcessVisitor`), component parsers (`EnrichWithSyntax`), and workspace symbol registration (`RegisterSyntaxTreeWorkspaceSymbols`).
  - Updated Layer 3 progress logging to report project index, completion percentage, project name, and file count once at the start of each project scan.
- **`PostIndexAnalyzer` Single Responsibility Separation**:
  - Extracted all raw SQL and persistence operations out of `PostIndexAnalyzer` into `IGraphClient` (`SqliteGraphClient.PostIndexMaintenance` and `InMemoryGraphRepository`) with strongly-typed DTOs (`PostIndexGraphModels`), keeping `PostIndexAnalyzer` purely focused on post-index domain and call-graph analysis logic.

## [1.74.0] - 2026-11-07

### Added
- **100% Unified Declarative Semantic Extension Engine (`DeclarativeSemanticExtension` & `CompiledDeclarativeRuleIndex`)**:
  - Migrated all remaining imperative `ISemanticExtension` library parsers across **Kotlin** (19), **Java** (38), **Rust** (14), **C#** (48), **Go** (36), **Python** (40), and **TypeScript** (55) — **250 library parsers in total** — to inherit from `DeclarativeSemanticExtension`.
  - Added `AnnotationSinkRule`, `ClassHierarchySinkRule`, and `CustomAstRule` declarative rule primitives (`DeclarativeExtendedRules`) with $O(1)$ node-type bucket dispatch and fused single-pass execution via `CompiledDeclarativeRuleIndex.GetOrCreateFused` (~7x AST semantic evaluation speedup).
  - Added `SyntaxKindResolver.GetCanonicalNodeTypes` to automatically normalize language-specific Tree-sitter node types (`invocation_expression`, `call`, `decorator`, `attribute_item`, `method_definition`, `function_definition`, etc.) into canonical UAST node kinds during `CompiledDeclarativeRuleIndex` compilation.
- **Native Tree-Sitter TypeScript & TSX Grammar Enhancements**:
  - Updated cross-platform native `tree-sitter-typescript` and `tree-sitter-tsx` binaries (`win-x64`, `win-arm64`, `linux-x64`, `linux-arm64`, `osx-x64`, `osx-arm64`) to natively parse `<typeof import(...)>` type arguments, `abstract override readonly` property modifier orderings, TSX generic tagged template expressions, and bare `&` characters in JSX text with zero syntax diagnostics.

### Changed
- **SQLite Graph Schema v5 & Deferred Index Bulk Loading**:
  - Upgraded SQLite graph schema to **v5** with compact partial expression indices (`WHERE json_extract(properties, '$.name') IS NOT NULL` on `idx_nodes_kind_name` and `idx_nodes_name_kind`) and restored `idx_nodes_kind` for fast `ROWID`-ordered kind scans (`find_symbol` SLA < 15ms on 100k-node graphs).
  - Implemented deferred secondary index creation during full database bulk loads (`DropSecondaryIndicesAsync` / `EnsureSecondaryIndicesAsync`) for faster initial workspace indexing.

## [1.73.0] - 2026-11-07

### Added
- **Polyglot Ecosystem Library Expansion (59 New Framework & Library Parsers Across C#, Java, Kotlin, TypeScript, Python, and Go)**:
  - **Phase 1 — Task Queues, Schedulers & Message Brokers (15 Parsers)**:
    - **Python**: `CeleryLibraryParser` (`@app.task`, `@shared_task`, `.delay()`, `.apply_async()`), `DramatiqLibraryParser` (`@dramatiq.actor`, `.send()`), `RqRedisStreamsLibraryParser` (`Queue.enqueue()`, `xadd()`, `xreadgroup()`).
    - **C#**: `HangfireLibraryParser` (`BackgroundJob.Enqueue`, `RecurringJob.AddOrUpdate`), `QuartzNetLibraryParser` (`IJob`, `AddJob<T>`), `WolverineLibraryParser` (`IMessageBus.InvokeAsync`, `PublishAsync`), `CapLibraryParser` (`[CapSubscribe]`, `ICapPublisher.PublishAsync`), `MassTransitSagaLibraryParser` (`MassTransitStateMachine<T>`, `Event<T>`).
    - **TypeScript**: `InngestLibraryParser` (`inngest.createFunction`, `inngest.send`), `BullLegacyLibraryParser` (`queue.process`, `queue.add`).
    - **Go**: `WatermillLibraryParser` (`router.AddHandler`, `publisher.Publish`), `AsynqLibraryParser` (`mux.HandleFunc`, `asynq.NewTask`).
    - **Java**: `ApacheCamelLibraryParser` (`RouteBuilder.from(...).to(...)`), `ApachePulsarLibraryParser` (`@PulsarListener`, `PulsarTemplate.send`), `AxonFrameworkLibraryParser` (`@CommandHandler`, `@EventHandler`, `@SagaEventHandler`, `CommandGateway.send`).
    - Extended `DeclarativeSemanticExtension` (`MessagingBrokerRule`) to support C# `invocation_expression` (`argument` unwrapping and receiver expression resolution) and Python `call` nodes.
  - **Phase 2 — Web, RPC, Serverless & Modular Kotlin Extensions (16 Parsers)**:
    - **TypeScript**: `TrpcLibraryParser` (`publicProcedure`/`protectedProcedure` `.query()` / `.mutation()`), `HonoLibraryParser` (`app.get`/`post`/`put`/`delete`/`patch`), `RemixLibraryParser` (`export async function loader` / `action`), `GraphQlYogaApolloLibraryParser` (`createYoga`, `ApolloServer`, resolver maps).
    - **Python**: `LitestarLibraryParser` (`@get`, `@post`, `@put`, `@delete`, `@patch`), `StrawberryGraphQlLibraryParser` (`@strawberry.type`, `@strawberry.field`, `@strawberry.mutation`).
    - **Go**: `GoZeroLibraryParser` (`rest.WithMiddlewares`, `server.AddRoutes`), `GqlGenLibraryParser` (`Mutation()` / `Query()` resolver bindings), `CentrifugeWebSocketGoLibraryParser` (`centrifuge.New`, `gorilla/websocket.Upgrader`, `nhooyr.io/websocket.Accept`).
    - **Java**: `OpenFeignRetrofitLibraryParser` (`@FeignClient`, Retrofit `@GET`/`@POST`/`@PUT`/`@DELETE`).
    - **C#**: `AzureFunctionsLibraryParser` (`[Function]`, `[FunctionName]`, `[HttpTrigger]`, `[ServiceBusTrigger]`, `[QueueTrigger]`, `[TimerTrigger]`).
    - **Kotlin**: Extracted modular `ISemanticExtension` parsers (`KtorServerLibraryParser`, `KtorClientLibraryParser`, `MicronautKotlinLibraryParser`, `GraphQlKotlinLibraryParser`, `SpringCloudStreamKotlinLibraryParser`).
  - **Phase 3 — Modern ORMs & SQL Mappers (12 Parsers)**:
    - **Kotlin**: `ExposedLibraryParser` (`Table`, `IntIdTable`, `LongIdTable`, `UUIDTable`, DSL CRUD operations), `KtormLibraryParser` (`Table<T>`, `database.from()`).
    - **Python**: `TortoiseOrmLibraryParser` (`models.Model`, `Meta.table`), `MotorMongoLibraryParser` (`AsyncIOMotorClient`, `db["collection"]` operations).
    - **Go**: `SqlxGoLibraryParser` (`db.Select`, `db.Get`, `db.NamedExec`), `EntGoLibraryParser` (`ent.Schema`, client entity CRUD), `BunGoLibraryParser` (`bun.BaseModel`, `db.NewSelect().Model(...)`).
    - **Java**: `MyBatisLibraryParser` (`@Mapper`, `@Select`, `@Insert`, `@Update`, `@Delete`), `JdbiLibraryParser` (`@SqlQuery`, `@SqlUpdate`), `R2dbcLibraryParser` (`ReactiveCrudRepository`, `@Table`, `@Query`).
    - **C#**: `MartenLibraryParser` (`IDocumentSession.Query<T>()`, `Store()`, `Events.Append()`).
    - **TypeScript**: `MikroOrmKyselyLibraryParser` (MikroORM `@Entity` and Kysely `.selectFrom()` / `.insertInto()` / `.updateTable()` / `.deleteFrom()`).
  - **Phase 4 — Cloud SDKs, Resilience, Observability, DI & Testing (11 Parsers)**:
    - **Cloud SDKs**: `AwsSdkDotNetLibraryParser` (C# `IAmazonS3`, `IAmazonSQS`, `IAmazonStepFunctions`), `AwsSdkJavaLibraryParser` (Java `S3Client`, `SqsClient`, `SnsClient`, `DynamoDbClient`), `AwsSdkGoLibraryParser` (Go `s3.NewFromConfig`, `sqs.NewFromConfig`, `dynamodb.NewFromConfig`), `Boto3LibraryParser` (Python `boto3.client(...)`, `boto3.resource(...)`).
    - **Resilience & Observability**: `PollyResilienceLibraryParser` (C#), `OpenTelemetryDotNetLibraryParser` (C# `ActivitySource.StartActivity`), `Resilience4jLibraryParser` (Java `@CircuitBreaker`, `@Retry`, `@RateLimiter`, `@Bulkhead`).
    - **Kotlin & TypeScript Ecosystem**: `KoinLibraryParser` (`module { single / factory / viewModel }`), `ArrowKotlinLibraryParser` (`either`, `Raise<E>`), `KotlinxSerializationLibraryParser` (`@Serializable`, `@SerialName`), `TestingLibraryParser` (React Testing Library / MSW).
  - **Phase 5 — Distributed Workflows (Temporal) & AI SDKs (6 Parsers)**:
    - **Temporal**: `TemporalTypeScriptLibraryParser` (`proxyActivities`, `executeChild`, `defineSignal`, `defineQuery`), `TemporalPythonLibraryParser` (`@workflow.defn`, `@activity.defn`, `workflow.execute_activity`), `TemporalGoLibraryParser` (`workflow.ExecuteActivity`, `workflow.ExecuteChildWorkflow`), `TemporalJavaLibraryParser` (`@WorkflowInterface`, `@WorkflowMethod`, `@ActivityInterface`, `@ActivityMethod`).
    - **AI / LLM SDKs**: `AiSdkTypeScriptLibraryParser` (Vercel AI SDK `generateText`, `streamText`, `generateObject`, OpenAI, LangChain), `AiSdkPythonLibraryParser` (OpenAI, Anthropic, LangChain, LlamaIndex).

## [1.72.1] - 2026-11-06

### Fixed & Optimized
- **Layer 1 Physical Discovery (`--clear` Fast Path)**:
  - Skipped redundant SHA-256 content hashing for source files during fresh scans (`--clear`), hashing only project manifests for project change tracking (`PhysicalFileStore`, `Layer1PhysicalAnalyzer`).
- **Layer 3 Syntactic Analysis & Tree-Sitter TypeScript**:
  - Replaced $O(N)$ linear fallback scans in `ConstantRegistry.TryResolve` with $O(1)$ indexed dictionary lookups (`_globalConstantsByLeaf` and `_projectConstantsByKey`), eliminating severe slowdowns on constants-heavy TypeScript/monorepo projects.
  - Removed dead `POTENTIAL_TYPE` AST reference emission on every `identifier` / `type_identifier` token in `BaseParserVisitor` and restricted call-context enrichment to `CALLS` references, reducing `GlobalReferences` volume by ~75% on large monorepos.
  - Suppressed benign Tree-sitter TypeScript grammar errors (`typeof import(...)` and `abstract override readonly`).
- **Layer 5 Global Cross-Reference Resolution & Post-Index Analysis**:
  - Added project-scoped function indices (`FunctionsByProject`), target resolution caching (`CandidateCache`), and $O(1)$ relationship deduplication in `Layer5GlobalAnalyzer`.
  - Replaced 100,000-caller forward BFS with 15-hop backward BFS from sink targets in `PostIndexAnalyzer.CallGraph`, pre-filtered database domain consolidation candidates in `PostIndexAnalyzer.Databases.InMemory`, and skipped pure AST containment edges during transitive lifting.
  - Deferred `identifier_index` / `identifier_fts` rebuild to lazy initialization on first search (`IdentifierSearchEngine.EnsureIndexAsync`), removing synchronous FTS5 tokenization overhead from `ce scan`.

## [1.72.0] - 2026-11-06

### Added
- **Multi-Ecosystem Architecture Coverage (Go, Java, Kotlin)**:
  - **Go Frameworks & Transport Protocols**:
    - Added `GrpcGatewayGoLibraryParser` extracting REST routes (`/api/v1/...`) and HTTP methods from gRPC-Gateway protobuf-generated Go files.
    - Added `FasthttpLibraryParser` supporting high-performance Fasthttp routers and routing tables (`[]endpoints.Endpoint{ Route: ..., Methods: ... }`).
    - Added `BeegoLibraryParser` supporting Beego v1/v2 route hierarchies (`NewNamespace`, `NSRouter`, `AutoRouter`) and Beego ORM models (`orm.RegisterModel`, `QueryTable`).
    - Extended `GrpcGoLibraryParser` with strict disambiguation between business RPC services and infrastructure metrics interfaces.
    - Extended `GoRedisLibraryParser` with Redigo pool and legacy client command extractions.
  - **Java Frameworks & RPC Protocols**:
    - Added `PanacheOrmLibraryParser` supporting Quarkus Panache Active Record and Repository patterns, linking entities to database tables.
    - Added `QuarkusJaxRsLibraryParser` and `OpenApiFileParser` extracting RESTEasy Reactive endpoints and OpenAPI specifications.
    - Added `QuarkusMessagingLibraryParser` for SmallRye Reactive Messaging / Kafka channels (`fights`, `team-stats`).
    - Added `MyBatisXmlMapperParser` parsing MyBatis XML mappers, binding `<select>`, `<insert>`, `<update>`, `<delete>` SQL queries to DAO interfaces by `namespace` + `id`, and normalizing token parameters (`#{...}`, `${...}`).
    - Added `DubboLibraryParser` and `DubboXmlParser` extracting Apache Dubbo RPC providers and `@DubboReference` consumers across `dubbo://` and `tri://` (Triple / gRPC), with Layer 5 contract late-binding (`CALLS_ENDPOINT`).
    - Added `SpringDataRedisLibraryParser` and `SpringDataElasticsearchLibraryParser`.
    - Added placeholder configuration resolution in `ConfigurationIndex.ResolvePlaceholders` (e.g. `${offers.api.version}`) and declarative HTTP client detection (`@Client` -> `ExternalService`).
  - **Kotlin Frameworks & Multiplatform Support**:
    - Added Ktor Server routing DSL parser resolving nested route hierarchies (`routing { route(...) { get(...) { } } }`).
    - Added JetBrains Exposed ORM support (`Table`, `IntIdTable`, `LongIdTable`, `UUIDTable`, query operations `selectAll`, `insert`, `deleteWhere`).
    - Added Android Room ORM support: canonical `@Entity(tableName = "...")` resolution, `@Dao` multiline triple-quoted SQL queries (`"""..."""`), and CRUD annotations (`@Insert`, `@Update`, `@Delete`, `@Upsert`).
    - Added Retrofit client interface extraction (`@GET`, `@POST`, etc.) emitting `ExternalServiceNode` with `CALLS` / `SERVICE_CALL`, eliminating false server endpoints.
    - Unified `SpringFrameworkConfigurationDescriptor` in `CodeExplorer.Parser.Shared` across Java and Kotlin.
    - Added Kotlin MyBatis SQL annotations (`@Select`, `@Insert`, `@Update`, `@Delete`, `@SelectProvider`) and Spring Data `CrudRepository` / `JpaRepository` derived query method linking to entity tables.
    - Added relational database detection and consolidation for H2 (`jdbc:h2:...`) and MySQL (`jdbc:mysql:...`).

---
## [1.71.0] - 2026-11-06

### Added
- **Strongly-Typed & Tabular Graph Query API (`IGraphClient`)**:
  - Added `QueryAsync<T>`, `QueryFirstOrDefaultAsync<T>`, `QueryScalarAsync<T>`, and `ExecuteCypherAsync` (returning `CypherQueryResult`, `CypherRow`, and `CypherValue` structs) to `IGraphClient`, `SqliteGraphClient`, and `InMemoryGraphRepository`.
  - Introduced `DbRowMaterializer` and `CypherValueParser` for direct SQLite `SqliteDataReader` and binary JSONB materialization without intermediate JSON string serialization.
- **Semantic Invariant Gates `SIG-S-B-003` & `SIG-C-C-003`**:
  - Added `SIG-S-B-003` (*Disallow Untyped Graph Query JSON Parsing*) prohibiting `JsonDocument.Parse`, `ExecuteQueryAsync`, and `ExecuteRawAsync` across production code.
  - Added `SIG-C-C-003` (*Core Ontology Dynamic Property Purity*) enforcing strongly-typed ontology node and relationship properties without untyped `Dictionary<string, object>` bags.

### Removed
- **Eliminated Untyped Graph Query & `JsonDocument.Parse` APIs**:
  - Removed `IGraphClient.ExecuteQueryAsync` and `ExecuteRawAsync` along with legacy `JsonHelper` and `JsonElementExtensions`.
  - Replaced all 256+ `JsonDocument.Parse` usages across CLI, analysis engines, parsers, MCP server, WebSocket handlers, and test suites with strongly-typed DTOs, `QueryAsync<T>`, and `CypherQueryResult`.

---

## [1.70.1] - 2026-11-05

### Changed
- **Typed Graph Repository & LINQ-to-Cypher Workspace/Project Queries**:
  - Added `WorkspaceEntity` and `ProjectEntity` to LINQ-to-Cypher (`GraphContext.Workspaces` and `GraphContext.Projects`) with zero-allocation SQLite JSONB property readers.
  - Added `IGraphRepository.GetWorkspaceAsync` (`PersistedGraphRepository`, `InMemoryGraphRepository`, and `NodeFactory.ToWorkspaceNode`) and replaced raw `ExecuteQueryAsync` + `JsonDocument.Parse` calls in `Layer1PhysicalAnalyzer`, `CodeExplorerRepository`, and `StatusCommandHandler`.
- **Centralized Ontology & Extension Constants**:
  - Consolidated local `Prop*` and `Ext*` string constants across analysis and projection engines (`GraphProjectionEngine`, `UniversalCypherEdgeLifter`, `EndpointSemanticAnalyzer`, `Layer1PhysicalAnalyzer`, `Layer2BoundariesAnalyzer`, `Layer3SyntacticAnalyzer`, `Layer5GlobalAnalyzer`, `TreeSitterSyntaxBuilder`) into `OntologyConstants.PropertyNames`, `OntologyConstants.ExtensionKeys`, `OntologyConstants.ManifestFields`, and `SyntaxFields`.
- **Parser-Owned Manifest Detection**:
  - Removed hardcoded `IsAuxiliaryMetadataFile` from `Layer1PhysicalAnalyzer` and delegated auxiliary manifest ownership (`tsconfig.json`, `tsconfig.base.json`, `jsconfig.json`, `project.json`, `ng-package.json`, `.nuspec`, `Directory.Packages.props`) to `TypeScriptParser` and `CSharpParser`.

---

## [1.70.0] - 2026-11-05

### Added
- **Strongly-Typed 1-Byte Taxonomy Enums (`SIG-C-C-001` Enforcement)**:
  - Migrated stringly-typed classification properties (`*Type`, `*Kind`, `*Category`, `Role`, `Direction`, `Action`, `Visibility`, `Status`, `Format`, `Target`, `Scope`) across all 17 `OntologyNode` classes, AST (`SyntaxNode`), `SyntacticSymbol`, core analysis models (`ProjectMap`, `GraphEntity`), and MCP/WebSocket DTOs to 1-byte `: byte` `enum` types (`TypeKind`, `MemberKind`, `EndpointType`, `DatabaseType`, `BrokerType`, `TransportType`, `ExternalType`, `ConfigurationType`, `SemanticResourceKind`, `SyntaxNodeKind`, `SyntacticSymbolKind`, `CallSemanticRole`, `AstSymbolKind`, `PackageSourceKind`, etc.).
  - Implemented zero-allocation static lookup tables (`TaxonomyEnumMaps`) and custom JSON/YAML converters preserving full backward compatibility with OpenCypher string queries and wire protocols.
  - Enforced gate `SIG-C-C-001` (*Disallow Stringly-Typed Taxonomies and Classifications*) with zero file or property exemptions across all production layers.
- **Pipeline IO Boundary Gate (`SIG-P-B-011`) & Layer 3 File Signal Enricher**:
  - Added architectural gate `SIG-P-B-011` (*Pipeline IO Boundary: No File Reads Above Layer 3*) with zero tolerance, prohibiting direct filesystem reads (`File.ReadAllText*`, `File.ReadAllLines*`, `File.ReadLines*`, `File.ReadAllBytes*`, `File.Open*`, `StreamReader`) above Layer 3.
  - Introduced `Layer3FileSignalEnricher` to extract database driver/pool/ORM/schema signals (`db_engine`, `db_type`, `db_orm`, `db_declared_schema`, `sql_dialect`) once during Layer 3 analysis using already in-memory file content.
- **Multi-Project Resource Reconciliation**:
  - Extended `CanonicalResource` with multi-project ownership (`ProjectIds` and `BelongsToProject(projectId)`), eliminating fragile file-path prefix matching in `ResourceSemanticAnalyzer` when projects share configuration files or connection strings.

### Changed
- **AST & Symbol Memory Footprint Optimization**:
  - Removed 4 unused reference fields (`Name`, `ReturnType`, `Parameters`, `BaseTypes`) from `SyntaxNode`, saving 32 bytes per AST node across millions of nodes.
  - Replaced eager `Dictionary<string, object>` allocations on `SyntacticSymbol` (`CallLiteral` and `CatchClause`) with compact scalar fields (`Text`, `Callee`, `ArgIndex`, `Role`, `IsDecorator`, `RequestType`, `IsEmptyCatch`, `HasCatchComment`) and lazy dictionary initialization.
  - Added zero-copy `ReadOnlySpan<char>` string deduplication in `StringPool` and `SyntaxToken` using `GetAlternateLookup<ReadOnlySpan<char>>()`.
- **NuGet Package Metadata**:
  - Added `<PackageReadmeFile>README.md</PackageReadmeFile>` and bundled `README.md` across all `CodeExplorer.*` packages to eliminate missing readme warnings during packing.

---

## [1.69.0] - 2026-11-05

### Added
- **Unified Graph Projection Pipeline (C#)**:
  - Implemented 4-stage graph projection pipeline (`IGraphProjectionEngine`, `GraphProjectionRequest`, `UniversalCypherEdgeLifter`, `TopologyAndCycleAnalyzer`, `GraphProjectionEngine`).
  - Lifts leaf symbol invocations, type bindings, and resource access queries up to target containers (`Project` for C2, `Type/Class` for C3).
  - Integrated Tarjan SCC cycle detection and BFS topological tier classification (Tiers 0..6: Ingress, Application, Core, DataAccess, Foundation, Transports/Libraries, Databases/Storage).
- **Universal Graph Map & Native Secondary Sidebar Synchronization (React / VS Code)**:
  - Full two-way state synchronization between `<UniversalGraphMap />` and the native VS Code 4-tab `InspectorSidebarView` (`Info`, `Orbits / Lanes`, `Visibility`, `Settings`).
  - Declarative slots for `inspectorOverviewSlot` (metrics, cycle banners, isolate action) and `visibilityPresetsSlot` (`Cycles Only`, `Hide Utilities`, `Hide Resources`).
  - Double-click node navigation directly to source files in the editor.
  - Retained strict architectural independence between `ProjectMapView` and `DomainArchitectureView` conforming to `SIG-P-B-010`.

---

## [1.68.0] - 2026-11-02

### Added
- **Architectural Archetypes for Packages & Projects**:
  - Implemented automated archetype classification into 7 distinct architectural roles: \PureUtility\, \ClientUi\, \CliTool\, \Framework\, \BackendService\, \DatabaseDriver\, and \NativeAddon\.
  - Archetype-aware behavioral risk evaluation preventing false-positive flags on CLI tools, build frameworks, and backend services.
  - Added \rchetype\ property to \PackageNode\ and \ProjectNode\ in ontology schema.
- **Backward Provenance Slicing & Symbolic De-obfuscation**:
  - Added inter-procedural AST backward dataflow slicer (\AstBackwardProvenanceSlicer\) to trace argument origin through parameter chains and caller invocations.
  - Distinguished verified caller-driven parameter propagation from hardcoded, tainted, or obfuscated execution sinks.
  - Implemented symbolic evaluation and de-obfuscation for Base64, Hex, and concatenated string payloads in dynamic execution sinks (\val\, \child_process.exec\).
- **Compound Threat & Toxic Combination Detection**:
  - Formalized multi-capability toxic threat patterns:
    - \TOXIC-001 (Credential Harvester)\: Environment secret reading combined with outbound network egress.
    - \TOXIC-002 (Steganographic Dropper)\: Decoded/obfuscated payload combined with dynamic code execution or subprocess spawning.
    - \TOXIC-003 (Install-Time Trojan)\: Lifecycle install hook (\postinstall\) invoking subprocesses with network egress.
    - \TOXIC-004 (Key Exfiltrator)\: Host credential access (\~/.ssh\, \~/.aws\, \.env\) paired with network sinks.
- **Cross-Version Baseline Consistency & Range Resolution**:
  - Historical behavioral drift calibration comparing candidate packages against known historical baselines to eliminate false positives on established libraries.
  - Two-stage npm version resolution supporting semver ranges (\^22\, \~1.0\), partial versions, and dist-tags (\latest\).
  - Real-time scan progress streaming via WebSocket hub (\PassportWebSocketHub\) and reactive UI updates.
  - Redesigned Operational Reach with neutral monospace micro-tags (\.reach-tag\), isolating alert colors strictly to the Safety Verdict column.
  - Direct report inspection links and resolved version indicators in scan catalog.

---

## [1.66.2] - 2026-10-29

### Fixed
- **Project Map Class Dependency Lifting & Sibling Interface Isolation**:
  - Eliminated phantom dependency edges and false circular dependency cliques between sibling classes implementing the same interface (e.g. all 15 `ICommand` implementations in `commands.ts` forming an all-to-all bidirectional cycle).
  - Ensured `IMPLEMENTS` relationships are strictly used to declare interface conformance and are excluded from generating class-to-class dependency edges.
  - Enforced that interface implementation classes never resolve polymorphic interface references to sibling implementations of that same interface.
  - Restricted `INHERITS_FROM` edge lifting to concrete base classes only, disallowing interface inheritance from resolving to sibling implementations.
  - Prevented intra-file calls to unattached helper functions from falling back to an arbitrary primary class in multi-class files.
  - Deduplicated raw type and symbol edges in `ProjectMapBuilder` to prevent duplicate edge counts and call sample accumulations.

---

## [1.66.1] - 2026-10-28

### Fixed
- **HUD Control Heights Unification & Overlap Prevention**:
  - Unified all HUD controls (buttons, dropdown selects, search inputs, slider groups) across `ProjectMapView`, `DomainArchitectureView`, `BoundedContextMapView`, and `C1SystemContextView` to a standard uniform height of `26px` with `box-sizing: border-box`.
  - Added responsive `flex-wrap: wrap` and row gaps (`6px` - `8px`) to parent toolbar rows and child control containers, preventing horizontal overflow, clipping, and collisions in split editor and narrow pane layouts.
  - Centered search input action buttons (`✕` clear button and match count badge) with dynamic input right-padding to strictly prevent text overlap.
  - Added `flex-shrink: 0` and `white-space: nowrap` across buttons and badges, plus ellipsis text truncation on project selector to protect toolbars against runaway layout expansion.
- **Tree View Gate Evaluation State Isolation**:
  - Fixed single-gate evaluation in `GateStateManager` by matching returned gate results strictly by `gateId`, resolving a bug where evaluating an individual gate caused the first gate in the suite (`SIG-A-B-001`) to overwrite the clicked gate item in place in the tree.
  - Ensured backend CLI endpoint `/api/gates/check` preloads configured gates when evaluating a single target, preserving full suite context.
- **Redundant Gate Edit Action Removal**:
  - Removed duplicate raw YAML/JSON edit button (`codeExplorer.openGateYaml`) from the tree item inline menu, leaving the primary Visual Gate Editor (`codeExplorer.editGate`) inline while retaining YAML editing in the context menu.

---

## [1.66.0] - 2026-10-28

### Added
- **Semantic Invariant Gates `SIG-C-B-003` & `SIG-P-B-010`**:
  - `SIG-C-B-003` (Passive View Generation Purity): Strictly disallows view engines (`ArchitectureViewEngine`, `ProjectMapBuilder`) from performing ambient disk I/O or synthesizing ad-hoc runtime graph mutations.
  - `SIG-P-B-010` (C2 / C3 Architecture View Independence): Prohibits `ProjectMapView` (C3 internal module map) from delegating to, embedding, or wrapping `DomainArchitectureView` (C2 cross-service domain map) or `BaseGraphMap`.
- **AST-Driven UI Host Boundary Resolution**:
  - Integrated `VsCodeLibraryParser` and `Layer5GlobalAnalyzer.HostBoundaries` to discover webview entrypoints, resolving assets like `dist/webview.js` to source components and emitting formal `INSTANTIATES` relationships.

### Fixed
- **Canvas View Lifecycle & Empty View Recovery (Mermaid â Cytoscape)**:
  - Fixed vanishing nodes and NaN zoom when switching back from Mermaid flowchart to Default/Concentric or COSE layout.
  - Added non-zero DOM container dimension polling and explicit `cy.resize()` + `cy.fit()` checks before executing layout, preventing viewport collapse against 0×0 unmounted dimensions.
- **Dedicated C3 Project Map Architecture**:
  - Decoupled `ProjectMapView` into an independent canvas component with its own Cytoscape instance, SVG concentric tier rings, swimlane guides, and right-docked element inspector.
  - Removed transitional wrapper `BaseGraphMap.tsx`.
- **Backend Edge Preservation & Query Determinism**:
  - Enhanced `ArchitectureViewEngine.ProjectMap.cs` to prevent silent edge drops on non-empty relative symbol file paths.

---

## [1.65.11] - 2026-10-27

### Fixed
- **HUD Control Groups Extra Border & Button Wrapping**:
  - Removed redundant outer border, background, and padding from `.domain-hud-control-group` and `.domain-hud-layout-select`, eliminating double-border framing around the layout dropdown and viewport controls.
  - Added non-breaking spaces (`&nbsp;` / `\u00A0`) and enforced `white-space: nowrap` on HUD action buttons (`⛶ Fit` and `🔄 Refresh`), preventing text from awkwardly wrapping below icons.

---

## [1.65.10] - 2026-10-27

### Changed
- **Relocated Project Map Stats from HUD Header to Info Panel**:
  - Removed wrapping stat pills (`entrypoints`, `classes`, `deps`, `resources`, `⚠️ cycles`) from the main canvas HUD header (`ProjectMapView`), keeping the project selector clean, compact, and single-line.
  - Added rich **Project Overview** card in the Graph Inspector's Info tab when no element is selected, displaying macro project metrics (EntryPoints, Classes/Modules, Dependencies, Resources), source file count, interactive dependency cycle isolation toggle, and canvas hints.
  - Added compact stat strip at the top of the Info tab during node or edge inspection, allowing continuous visibility of project-level metrics alongside granular element details.

---

## [1.65.9] - 2026-10-27

### Fixed
- **VS Code Extension Inspector Theme Integration**:
  - Replaced hardcoded deep navy background (`#0b0f19`) across all Graph Inspector views (`InspectorSidebarView`, `DomainOrbitsPanel`, `DomainSettingsPanel`, and empty states) with native VS Code sidebar background token `var(--vscode-sideBar-background, #181818)`.
  - Replaced hardcoded context banner header background with `var(--vscode-sideBarSectionHeader-background, rgba(255, 255, 255, 0.03))` and themed border `var(--vscode-sideBar-border, var(--vscode-widget-border, rgba(255, 255, 255, 0.08)))`.
  - Added native VS Code sidebar foreground and background styles to Inspector webview body (`body.ce-inspector-webview-body`), ensuring seamless visual integration across VS Code Dark Modern, Dark+, High Contrast, and Light themes.

---

## [1.65.8] - 2026-10-27

### Fixed
- **VS Code Extension Inspector Activity Bar Contribution & Unhide Reveal**:
  - Moved `code-explorer-inspector` from `viewsContainers.secondarySidebar` into `viewsContainers.activitybar`, guaranteeing the dedicated Inspector icon (`media/icon-inspector.svg`) is always permanently visible in the primary Activity Bar dock.
  - Added explicit `"icon": "media/icon-inspector.svg"` to `codeExplorerInspectorView` under `contributes.views` so the icon is preserved when dragged or moved to the Secondary Side Bar or Panel.
  - Fixed `GraphInspectorViewProvider.reveal` and HUD `FOCUS_INSPECTOR_VIEW` handler to execute `codeExplorerInspectorView.open` directly. This automatically unhides the view if marked hidden in user workbench state, expands the host container (Activity Bar, Secondary Side Bar, or bottom Panel), and focuses the Inspector without triggering the focus-toggle blur bug.
  - Users can now click the Inspector icon directly in the Activity Bar or right-click to "Move to Secondary Side Bar" for permanent right-docked inspection.
- **Express Route Handler References & Entrypoint Distribution**:
  - Extracted route handler method references and improved Project Map entrypoint distribution in CLI AST analyzer.

---

## [1.65.7] - 2026-10-27

### Added
- **Base Icon Size Setting & Sizing Baseline Computation**:
  - Added a dedicated **Base Icon Size** control in the Settings tab (`DomainSettingsPanel`) under Node & Edge Appearance (`28px - 84px`, default `52px`, step `2px`, with quick reset).
  - Persisted base icon size per diagram type (`base_icon_size_<layout>`) with fallback to global settings, preserving user preferences across layout switches.
  - Used `baseIconSize` as the baseline across all node and icon size computations in `styledVisibleNodes`:
    - Uniform sizing scales proportionally across all architectural node kinds (applications, services, databases, libraries, groups).
    - `sqrt-weight` and `degree` dynamic sizing modes scale their baseline, minimum/maximum bounds, and growth curves proportionally relative to the chosen base icon size.
  - Integrated `baseIconSize` into `computeSwimlanesLayout` to scale vertical slot heights, gaps, and lane columns proportionally, ensuring clean layout balance.

---

## [1.65.6] - 2026-10-27

### Added
- **Dynamic Lanes Sidebar Integration for Swimlanes View**:
  - Dynamically adapts the 2nd sidebar tab from **Orbits** to **Lanes** when the active layout is `swimlanes` on both the Architecture Map and Project Map.
  - Parameterized unit naming, tooltips, and axis labels across `InspectorSidebarView`, `DomainOrbitsPanel`, and the floating legend dock without duplicating components or logic:
    - Tab button displays `Lanes` with the active lane count badge.
    - Header displays `Architectural Lanes` (or `Orbit Rings` in concentric mode).
    - Top axis marker reads `Ingress (Left)` instead of `Center`; bottom axis marker reads `Databases (Right)` instead of `Periphery`.
    - Directional reordering actions read `Move toward ingress (left lane)` / `Move toward storage (right lane)`.
  - Reused the unified underlying tier/slot model (`OrbitConfig`, `effectiveOrbitTier`, `hiddenOrbitTiers`):
    - Reordering lanes shifts the swimlane columns horizontally on the canvas.
    - Toggling lane visibility cleanly hides and restores all microservices, modules, and resources belonging to that lane.
    - Dragging kind chips dynamically reassigns entities between lanes.
    - Hovering highlights all nodes belonging to the hovered lane.
  - Added `populatedLanes` metadata and custom lane titles to `computeSwimlanesLayout` for both domain architectures and project maps.

---

## [1.65.5] - 2026-10-27

### Added
- **Database Schema Upgrade Progress & Visibility**:
  - Added user-facing notifications during automatic on-the-fly database schema migrations (`TryRunSchemaMigrator`), outputting progress to stderr and logs when upgrading between schema versions (e.g. `v3 -> v4`).
  - Added warning notification when a database was created by a newer CLI schema version (`v5 > v4`), advising the user to upgrade their CodeExplorer CLI.
  - Added `WasMigratedOnOpen` and `MigratedFromVersion` tracking to `IGraphClient` and `SqliteGraphClient`.
  - Enhanced `ce status` (human output and JSON) to reflect `(upgraded from vX)` and `(newer than CLI vX)`.

---

## [1.65.4] - 2026-10-27

### Added
- **Native Real Mermaid Flowchart View**:
  - Implemented real Mermaid diagram rendering (`DomainMermaidView`) using `mermaid.render()` with full dark theme support, interactive pan & zoom, and SVG viewport.
  - Automatically synthesizes clean, idiomatic Mermaid flowchart definitions (`flowchart TD`) from active graph nodes and edges, grouping them into clean architectural subgraphs (Endpoints & Ingress, Application & Domain Core, Foundation & Utilities, Databases & Storage, Message Brokers & Topics, External Services).
  - Integrated interactive toolbar with Zoom in/out, Zoom percentage reset, Raw Mermaid Markdown viewer toggle (`{ } Code` / `👁️ Diagram`), and 1-click Copy Mermaid source action (`📋 Copy`).
  - Added node selection on SVG element click to trigger deep inspection in the Info sidebar.
  - Updated Project Map layout selector to feature real Mermaid alongside Default (Concentric), Swimlanes, and Force.

---

## [1.65.3] - 2026-10-27

### Changed
- **4 Dedicated Sidebar Tabs**:
  - Restored clean 4-tab sidebar architecture:
    1. **Info**: Inspect selected microservice, database, cloud resource, or interaction edge.
    2. **Orbits**: Dedicated concentric orbit rings and hierarchy panel (`DomainOrbitsPanel`) with tier drag-and-drop reordering, merge, split, reset, and tier visibility toggles.
    3. **Visibility**: Dedicated visibility and filtering panel (`DomainVisibilityPanel`) with architectural presets, entity type toggles, and node grouping.
    4. **Settings**: Dedicated settings panel (`DomainSettingsPanel`) containing all layout/geometry parameters (Air/Spacing, Orbit Distance, Min Distance on Orbit, Auto-recalc, Re-layout) and appearance controls (Node Content, Node Sizing, Line Style, Edge Labels, Font Size, Line Curvature, Wheel Zoom Speed) previously housed under gear menus.

---

## [1.65.2] - 2026-10-27

### Fixed
- **VS Code Extension Secondary Side Bar Inspector Reveal**:
  - Fixed `GraphInspectorViewProvider.reveal` and `FOCUS_INSPECTOR_VIEW` message handler so that clicking the canvas HUD **Inspector** button guarantees the view container (`workbench.view.extension.code-explorer-inspector`) and Secondary Side Bar (`workbench.action.focusAuxiliaryBar`) are activated and uncollapsed before focusing the webview pane (`codeExplorerInspectorView.focus`).
  - Resolved issue where `codeExplorerInspectorView.focus` silently no-ops and bypasses error recovery when the Auxiliary Bar is collapsed or hidden.

---

## [1.65.1] - 2026-10-27

### Fixed
- **SVG Overlay Guide Text Fitting & Overlap Prevention**:
  - Fixed an issue where swimlane, concentric, sector, and island guide headers severely overflowed their boundary pills and collided with adjacent columns when zoomed out:
    - Replaced unbounded `1 / zoom` font scaling with a bounded zoom factor (`[0.75, 1.35]`).
    - Dynamically constrained font sizes based on maximum available box width (`maxTextWidth`).
    - Added automatic label truncation with ellipsis for ultra-narrow columns.
    - Enforced strict text boundary clamping using SVG `textLength={maxTextWidth}` and `lengthAdjust="spacingAndGlyphs"`, guaranteeing text never exceeds container bounds.
    - Added full native tooltip `<title>` showing unabbreviated titles and counts on hover.
  - Increased swimlane column width from 280px to 300px with optimized 100px inter-lane spacing for cleaner readability.

---

## [1.65.0] - 2026-10-27

### Added
- **Project Map Diagram Layout Simplification & Mermaid Flow**:
  - Streamlined layout options on the Project Map (C3 Internal Structure) to 4 focused diagram algorithms:
    - **🎯 Default**: Original Concentric layout (`concentric`).
    - **🏊 Swimlanes**: Pipeline layout (`swimlanes`) with dedicated 5-tier project map lanes.
    - **🧜 Mermaid Flow**: Native Top-Down (TD) hierarchical directed acyclic graph layout powered by `cytoscape-dagre`.
    - **🌐 Force**: Force-directed layout (`cose`).
  - Retained the complete 10-layout suite for Architecture Map (C1/C2) via dynamic `allowedLayouts` configuration on `<BaseGraphMap />`.
- **Project Map Architectural Swimlanes**:
  - Replaced microservice echelon labels with 5 clean code-level architectural lanes for Project Map:
    - Lane 0: 🚀 Endpoints & Ingress (Tier 0 — Controllers, API/CLI entrypoints)
    - Lane 1: ⚙️ Application Handlers (Tier 1 — Handlers, orchestrators)
    - Lane 2: 🏛️ Domain Core (Tier 2 — Domain services, core business logic)
    - Lane 3: 💾 Repositories & Foundation (Tiers 3 & 4 — Repositories, engines, utility models)
    - Lane 4: 🗄️ Databases & Storage (Tiers 5 & 6 — Tables, datasets, external message buses)
- **Per-Diagram Settings & Metric Persistence**:
  - Scoped node spacing (Node Air factor), concentric orbit distance, and minimum distance on orbit per individual diagram type:
    - Persisted under `${storagePrefix}spacing_${layoutName}`, `${storagePrefix}orbit_distance_${layoutName}`, and `${storagePrefix}min_orbit_dist_${layoutName}`.
    - Switching diagram layouts immediately restores each layout's own saved spacing and distances instead of overriding them globally.

---

## [1.64.2] - 2026-10-27

### Added
- **Node Context Menu Grouping Actions ("Add to group" & "Group all downstream")**:
  - Added an **"Add to group"** submenu flyout to the canvas right-click context menu on nodes:
    - Lists all existing custom groups with live member counts and checkmark indicators.
    - Clicking any existing group immediately assigns the node (or any multi-selected nodes) into that group.
    - Includes a **+ New Group...** option to instantly create a new custom group containing the active or multi-selected nodes.
    - Fully accessible with hover and click interactions, zero-flicker bridge, and smart horizontal boundary flipping when opened near viewport edges.
  - Added a **"Group all downstream"** context menu action:
    - Analyzes transitive downstream topology using BFS traversal along outgoing dependency edges.
    - Dynamically displays downstream node count (e.g. Group all downstream (3)), automatically disabling when no downstream nodes exist.
    - One-click groups all reachable downstream dependencies into a collapsed composite node named Downstream of <nodeName>.

---
## [1.64.1] - 2026-10-27

### Added
- **Wildcards, Regular Expressions & Select-All in Node Grouping**:
  - Enhanced the custom group creation search in `DomainSettingsPanel` and `DomainVisibilityPanel` with `matchesSearchPattern`:
    - **Wildcard matching**: Supports `*` and `?` patterns (e.g. `user-*`, `*Service`, `*.Tests`, `api?`).
    - **RegExp literals & expressions**: Supports explicit `/pattern/flags` (e.g. `/^user-\d+$/i`) and implicit regular expressions (e.g. `(auth|billing)`, `^order-`).
    - **Resilient fallback**: Incomplete regex expressions while typing gracefully fall back to substring and token matching without throwing errors.
  - Added a **"Select All Matching"** / **"Deselect Matching"** action button in the group creator dialog to quickly multi-select or unselect all filtered candidates with 1 click across successive searches.

---

## [1.64.0] - 2026-10-27

### Added
- **Unified Settings Tab in Secondary Sidebar (`DomainSettingsPanel`)**:
  - Merged options previously split across the "Orbits" and "Visibility" sidebar tabs into a single, comprehensive **"Settings"** tab (`DomainSettingsPanel.tsx`).
  - Unified sections:
    - **Layout & Spacing**: Node Air spacing slider, Orbit Distance (concentric only), Min Distance on Orbit (concentric only), and Auto-recalc toggle with Re-layout action.
    - **Appearance & Styling**: Node Content mode (Icon, Code, Metric), Node Size mode (Uniform, √Weight, Degree), Line Style (Bezier, Straight, Bypass Orbits), Edge Labels on Hover, Font Size, Line Curvature, and Wheel Zoom Sensitivity sliders.
    - **Architectural Presets**: Project Map presets (Cycles Only, Hide Utilities, Hide Resources) and global presets (Single-connection DBs, Isolated Nodes, Transitive Edges).
    - **Entity Types & Filters**: Entity kind badges with count, click-to-hide/show toggles, and ⊞ one-click grouping into summary nodes.
    - **Node Groups**: Category groups and custom summary group creator (+ New Group) with inline member filter and selection.
    - **Orbits Hierarchy**: Center-to-Periphery concentric orbit cards with drag-and-drop reordering, move buttons (▲/▼), split, eye visibility toggles, and draggable kind chips.
    - **Hidden Entities**: Live search and unhide list with reason tags and "Restore All" header action.

### Changed
- **HUD Graph Layout Selector**:
  - Moved the Graph Layout algorithm dropdown (`<select className="domain-layout-dropdown">`) directly into the HUD toolbar (`domain-hud-primary-row`), providing 1-click access to all layout algorithms (`Concentric`, `Equispaced`, `Barycentric`, `Polar Force`, `Domain Sectors`, `Swimlanes`, `Domain Islands`, `Hive Plot`, `Force COSE`) without requiring sidebar navigation.
- **Default Graph Layout**:
  - Set default graph layout across both Architecture Map and Project Map to **`concentric` (Original Concentric)**, changing the Project Map default from `concentric-barycentric`.

---

## [1.63.1] - 2026-10-27

### Fixed
- **Tree-Sitter Benign CST Grammar Recovery Filtering**:
  - Filtered known benign Tree-sitter CST recovery `ERROR` tokens from being recorded as `ScanIssue` nodes:
    - TSX: Raw ampersands (`&`) in JSX text nodes parsed by `tree-sitter-tsx` as prospective unclosed HTML entities.
    - C#: Contextual keyword `with` used as a variable name in `foreach (var with in ...)` or property access (`with.Where`), and LINQ query expression clauses (`from ... in ... select ...`) declared inside property/field initializers.

---

## [1.63.0] - 2026-10-27

### Added
- **Physical Ontology `ScanIssue` Node (`ScanIssueNode`) & Unswallowed Pipeline Diagnostics**:
  - Introduced `ScanIssue` (`ScanIssueNode`, prefix `issue`, `NodeKind.ScanIssue`) in `Layer 1: File Structure`, connected via `CONTAINS` from `File`, `Folder`, and `FilesStructure` and outbound `DECLARED_IN` to `File`.
  - Captures top-level Tree-sitter CST syntax errors (`ERROR` nodes) into `SyntaxDocument.Diagnostics` during `TreeSitterSyntaxConverterBase.Parse` and records structured diagnostics (`stage`, `category`, `severity`, `message`, `start_line`, `end_line`, `start_col`, `end_col`, `exception_type`, `language`) across Layers 1–5 instead of silently swallowing exceptions.
  - Queryable via OpenCypher (`MATCH (f:File)-[:CONTAINS]->(i:ScanIssue) RETURN f.name, i.stage, i.category, i.start_line, i.message`).

### Fixed
- **React `.tsx` Tree-Sitter Grammar Selection**:
  - Fixed `TypeScriptParser.ParseDocument` passing the `"typescript"` grammar instead of `"tsx"` when parsing `.tsx` files, eliminating false-positive JSX syntax errors (`Syntax error in type_parameters near 'div'`) and uncovering 40,000+ previously unindexed AST call and member references in React/TSX components.

### Changed
- **Per-Language Tree-Sitter UAST Converters & Unified `LibraryRole.TestFramework`**:
  - Extracted dedicated language-specific CST-to-UAST converters (`CSharpSyntaxConverter`, `TypeScriptSyntaxConverter`, `PythonSyntaxConverter`, `GoSyntaxConverter`, `JavaSyntaxConverter`, `RustSyntaxConverter`) inheriting from `TreeSitterSyntaxConverterBase`, and unified test framework detection via `LibraryRole.TestFramework`.
- **Layer 3–5 & Post-Index Throughput Optimizations (~20% Faster End-to-End Clean Scan)**:
  - Replaced 28,000 `json(n.properties)` + `JsonDocument.Parse` allocations in `IdentifierSearchEngine.RebuildIndexAsync` with direct SQLite `json_extract` on binary `JSONB`, parallelized `IdentifierVectorEncoder.Encode` via `Parallel.For`, and dropped/recreated `identifier_index` secondary indices around bulk population (**2x faster post-index phase**).
  - Enqueued Layer 4 and Layer 5 relationship/node uploads onto the background persistence channel (`EnqueueUploadRelationshipsAsync` / `EnqueueUploadNodesAsync`) prior to `WaitForQueueDrainedAsync()`.
  - Pre-grouped symbol references by `ScopeSymbolId` (`ToLookup`) in `WorkspaceIndexer.SyncFileRegistryAsync` and used a prepared `SqliteCommand` in `SaveFileRegistryEntriesAsync`.

---

## [1.62.1] - 2026-10-27

### Changed
- **Enrichment & Persistence Pipeline Optimization (2x Faster Indexing)**:
  - **Prepared SQLite Parameterized Commands**: Replaced dynamic multi-row SQL string building and per-batch `SqliteParameter` allocations in `SqliteGraphClient.UploadNodesAsync`, `UploadRelationshipsAsync`, `SavePostIndexResultsAsync`, and `IdentifierSearchEngine.RebuildIndexAsync` with single prepared parameterized `SqliteCommand` instances (`cmd.Prepare()`) and eliminated per-node dictionary cloning.
  - **Sub-Second Layer 4 Semantic Enrichment (`< 40ms` per project)**: Added in-memory `PackageNode` driver resolution and cross-run cache reset in `ResourceSemanticAnalyzer`, fast substring pre-filters in `DetectDeclaredSchemas` and `ScanFileTextForSchema` to skip unnecessary AST walks and regexes, zero-allocation `AsSpan().EnumerateLines()` in `FindDatabaseUsageLine`, in-memory parser lookup and $O(1)$ `HashSet<string>` child deduplication in `Layer4SemanticAnalyzer`, and early non-Rust exit in `SemanticTopologySynthesizer`.
  - **Layer 5 & Post-Index Consolidation**: Added an immediate early exit in `PostIndexAnalyzer.PruneUnverifiedConfigDbEdges` when no config-derived database nodes exist (avoiding redundant full-workspace disk reads), preserved binary `jsonb(@p)` format in `NormalizeEdgesAsync`, and removed redundant mid-pipeline `ANALYZE` and orphan-edge table scans.

---

## [1.62.0] - 2026-10-27

### Added
- **`ce status` Schema Versioning**:
  - Added ontology schema version (`schema_version: 1.0.0`) reporting to `ce status` in both terminal formatted output and raw JSON mode.
- **Compiled IL-Emitted `NodeFactory`**:
  - Replaced the legacy `JsonSerializer` dictionary mapping roundtrip in `Node.FromNode(IOntologyNode)` and `Relationship.FromRelationship` with lightweight, dynamically emitted Expression Tree IL converters (`NodeFactory`), achieving an **18.5x performance speedup** (from 10.2 µs/op down to 0.58 µs/op) and eliminating heap serialization allocations during SQLite graph persistence.
- **Clean Registry-Driven Wildcard & Relative Import Matching**:
  - Completely refactored `BaseParserVisitor` into a clean, decoupled mechanism by removing hardcoded vendor strings (`amqplib`, `rabbitmq`, `pubsub`, etc.) and delegating import resolution entirely to `SemanticExtensionRegistry.MatchAll`.
  - Added compiled glob regex matching (`_wildcardPatterns`) and relative path normalization (`./` and `../`) to `SemanticExtensionRegistry`, supporting arbitrary glob patterns (e.g. `*rabbit*`, `*pubsub*`, `*EventBus*`) with strict specificity ordering.

### Fixed
- **SQL Parser False Positive Table Detection**:
  - Eliminated noise and spurious table node creation in `NestedSqlParser` caused by SQL keywords (`their`, `test`, `table_`), SQLite JSON virtual table helpers (`json_each`), temporary/deleted markers (`temp_*`, `del_rec`), and procedural identifiers, ensuring strict accuracy for `MATCH (t:Table) RETURN t`.

### Changed
- **Indexing Throughput & AST Performance**:
  - Optimized AST visitor traversal fast-path in `BaseParserVisitor` by skipping non-symbol syntax tokens and leaf expressions (`TokenSyntax`, primitive statements).
  - Streamlined SQLite transaction batches and memory allocations during Layer 4 and Layer 5 indexing.

---

## [1.61.0] - 2026-10-26

### Added
- **`ce gate details` & Streamlined `ce gate check`**:
  - Added `details` action to `ce gate` CLI (`ce gate details [-g <gate-id>]`) for deep-dive failure inspection, providing rule descriptions, remediation instructions, and complete tabular/JSON/Markdown violation listings with pagination and filters (`--limit`, `--offset`, `--only-new`, `--tolerated`, `--file`, `--symbol`, `--target`).
  - Streamlined `ce gate check` to output concise, high-level evaluation summaries and counts only (Gate ID, status, severity, category, scope, and new vs tolerated violations) without flooding CI or developer terminal logs with violation tables, appending an actionable tip pointing to `ce gate details`.
  - Maintained complete JSON and Markdown schema parity between summary-only (`check`) and drill-down (`details`) evaluations.
- **Cypher LINQ Query Capabilities & Schema Evolution**:
  - Expanded strongly-typed LINQ-to-Cypher expression translation and SQL query compilation for graph entities.

### Changed
- **Unified Build Output Architecture & Nullability Hardening**:
  - Centralized all build artifacts and intermediate objects across projects under `.Build/` (`BaseIntermediateOutputPath` and `OutputPath`), simplifying cleanup and artifact packaging.
  - Hardened C# nullable reference type annotations across `SqliteGraphClient`, `PostIndexAnalyzer`, `TestIntelligenceService`, and Cypher expression trees.

---

## [1.60.0] - 2026-10-26

### Added
- **Roslyn-Style Universal `*Syntax` AST Architecture (`SyntaxDocument`, `SyntaxNode`, `UniversalSyntaxBuilder`, `SyntaxValueEvaluator`)**:
  - Introduced a strongly-typed, managed C# `*Syntax` hierarchy (`SyntaxDocument`, `SyntaxNode`, `DeclarationSyntax`, `StatementSyntax`, `ExprSyntax`, `TypeRefSyntax`, `BindingPatternSyntax`, `SqlStmtSyntax`, `TokenSyntax`, `UnmappedSyntax`) in `CodeExplorer.Core.Parser.Syntax` as a lossless union across all 12 supported languages (C#, TypeScript, JavaScript, Python, Java, Go, Rust, Kotlin, SQL, GraphQL, ColdFusion, and AndroidManifest).
  - Enforced a strict compiler boundary (`PrivateAssets="compile"` on `TreeSitter.DotNet` in `CodeExplorer.Core.csproj` and removed `TreeSitter.DotNet` references from all parser assemblies): `UniversalSyntaxBuilder.Parse` is the sole translation boundary that converts the native Tree-sitter CST into a managed `SyntaxDocument` and immediately disposes the unmanaged `Tree` and `Parser`.
  - Added `SyntaxValueEvaluator` in Layer 3 to evaluate variable initializers, constant references, string concatenations, template interpolations, and embedded SQL fragments (`SqlStmtSyntax`) directly onto `ExprSyntax.ResolvedValue` and `SyntaxDocument.AllSqlStatements`.
  - Eliminated secondary `File.ReadAllText` disk re-reads in Layer 4 semantic extensions by sharing `SyntaxDocument.SourceText` and zero-allocation `SyntaxNode.AsSpan()` slices across Layers 3, 4, and 5.
- **Project Map C3 Aggregation & Edge Evidence Refinements**:
  - Improved `ProjectMapBuilder`, `ProjectMapGraphMapper`, `ArchitectureViewEngine.ProjectMap`, and `ArchitectureViewEngine.EdgeEvidence` for cleaner C3 structural grouping, external boundary collapsing, and evidence resolution.
  - Updated `inspectorSchema.ts` in the VS Code Extension to align inspector badge and metadata rendering with the canonical ontology.

---

## [1.59.3] - 2026-10-26

### Fixed
- **Strict Ontology Entity Rendering & Unified Diagram Color Standard**:
  - Removed all view-side entity-type guessing and remapping in `DomainArchitectureView`, `DomainVisibilityPanel`, `ProjectMapView`, and `projectMapModel`: node types (`node.kind`) and visibility legend filters now come strictly from backend ontology without frontend overrides or synthetic `(root files)` buckets.
  - Standardized node and edge colors across `DomainArchitectureView`, `ProjectMapView`, `BoundedContextMapView`, `C1SystemContextView`, `DomainMatrixView`, and `DeclarativeInspector` using the Architecture Map palette: direct calls (`service_call` / `CALLS` / `DEPENDS_ON`) are rendered in green (`#34d399`), database links in purple (`#c084fc`), messaging in dashed amber (`#fbbf24`), and core class/service entities in canonical red (`#e53935`) without per-orbit color overrides.
  - Fixed `ProjectMapView` initial load race condition (`Failed to fetch` on startup) by subscribing to `useServerTransport()` connection readiness and adding automatic startup retries.
  - Updated `ProjectMapBuilder` and `ArchitectureViewEngine.ProjectMap` to map C3 nodes strictly to canonical ontology entities (`Endpoint`, `EntryPoint`, `Type`, `Table`, `Procedure`, `Database`, `Topic`, `ExternalService`) and preserve subproject kinds in multi-project workspaces.

---

## [1.59.2] - 2026-10-25

### Fixed
- **VS Code Extension Secondary Side Bar Container & Inspector Reveal**:
  - Restored dedicated view container for Graph Inspector & Controls in the Secondary Side Bar (`viewsContainers.secondarySidebar`), placing the Inspector panel in the right sidebar (next to Chat/Copilot) by default while allowing full drag-and-drop flexibility across the primary sidebar or bottom panel.
  - Fixed `GraphInspectorViewProvider.reveal` and HUD "Inspector" button behavior: explicitly executing `codeExplorerInspectorView.focus` to guarantee that VS Code opens the host container (Auxiliary Bar, Primary Sidebar, or Panel) even if collapsed or closed, expands the view, and brings the inspector into view wherever it is docked.
  - Added shortcut button `codeExplorer.focusInspector` to the `CodeExplorer Graph` sidebar view title bar (`view/title`).

---

## [1.59.1] - 2026-10-25

### Changed
- **Unified Product Positioning & Documentation (`Make AI Coding Agents Production-Safe`)**:
  - Updated VS Code Marketplace metadata (`package.json` display name, description, and `https://code-explorer.app` homepage) and extension documentation (`vscode-extension/README.md`).
  - Synchronized root `README.md`, `docs/README.md`, `benchmarks/README.md`, `site/index.html`, `site/llms.txt`, and `site/.well-known/mcp/server-card.json` with the unified value proposition and 450-module enterprise benchmark metrics.

---

## [1.59.0] - 2026-10-25

### Added
- **Hierarchical Project Boundary Discovery (`IProjectParser.TryParse`) & Nested `SubProjects`**:
  - Added `IProjectParser.TryParse(ProjectParseContext, out ProjectParseResult?)` returning a primary `ParsedProjectDescriptor` with nested `SubProjects`, `AbsorbedSubpaths`, `ExcludedSubpaths`, `ParserClaimMode` (`AbsorbSecondaryInDirectory`, `StopAllOtherParsersInDirectory`, `None`), and optional `AdditionalSiblingProjects` when multiple independent manifests share the same directory without a Primary/Secondary relationship (e.g. multiple `.csproj` files).
  - Added Cloudflare Workers (`wrangler.toml`, `wrangler.jsonc`, `wrangler.json`) boundary parsing in `TypeScriptParser` and `JavaScriptParser`, automatically absorbing embedded `workers-site/` manifests into the parent worker project (`AbsorbedSubpaths`) and excluding static asset buckets (`public_src/`, `public/`).
  - Added declarative `SubProjects` extraction for `angular.json` and `nest-cli.json` workspaces, embedded `webview/` absorption for VS Code extensions, and build-orchestrator detection (`is_build_orchestrator="true"`).
  - Linked enclosing parent and nested child projects in Layer 2 via `(:Project)-[:CONTAINS]->(:Project)` and `parent_project_id`.
- **Many-to-Many Shared File Ownership (`(:Project)-[:CONTAINS]->(:File)`)**:
  - Updated `Layer3SyntacticParser` to support multiple sibling projects in the same directory and to link files reused across projects via relative imports (when no explicit `Library` project owns the target file) with `(:Project)-[:CONTAINS]->(:File)` edges on both projects without duplicating AST parsing.
- **SubProjects & Build-Orchestrator Filtering on `Project Map`**:
  - Updated `ArchitectureViewEngine.ProjectMap` and `ProjectMapBuilder` to render nested `SubProjects` (`pm_type="subproject"`) as first-level components on a parent project's `Project Map`, while excluding static asset directories (`public_src`, `public`) and build-tool scripts (`gulpfile.js`, `minify-*.js`, `webpack.config.js`).

---

## [1.58.2] - 2026-10-25

### Fixed
- **Bounded Context Project Name Preservation**:
  - Preserved exact project/service names (`projectName`) in `ArchitectureViewEngine.CategorizeBoundedContext` while retaining PascalCase word-splitting for domain-derived bounded context display names when `projectName` is not supplied.

---

## [1.58.1] - 2026-10-25

### Fixed
- **Domain & Bounded Context Display Name Formatting**:
  - Restored human-readable domain display name formatting (`WorkspaceConventions.FormatDomainDisplayName`) in `ArchitectureViewEngine.ExtractDomainKey` and PascalCase word-splitting in `ArchitectureViewEngine.ClassifyBoundedContext` after the `v1.58.0` merge.

---

## [1.58.0] - 2026-10-25

### Added
- **Ontology Separation: Layer 2 `EntryPoint` vs Layer 4 `Endpoint` Contracts**:
  - Moved `EntryPointNode` from Layer 4 (`Layer4_Semantic`) to Layer 2 (`Layer2_Boundaries`) and introduced the `HAS_ENTRYPOINT` relationship (`(:Project)-[:HAS_ENTRYPOINT]->(:EntryPoint)`).
  - Promoted all external network and messaging ingress contracts—including WebSockets (`WS`), SignalR Hubs (`HUB`), WCF (`WCF`), Orleans Grains (`GRAIN` / `RPC`), and Message Broker Consumers (`MSG`, `Consumer:`, `kafka:`, `rabbitmq:`, `eventbus:`, `masstransit:`, `gcp:`, `sqs:`)—to Layer 4 `EndpointNode` (`(:Service|:Worker)-[:EXPOSES]->(:Endpoint)`).
  - Added binary/process `EntryPoint` detection (`main-method`, `top-level`, `script-main`) across C# (`CSharpFileVisitor`), Go (`GoFileVisitor`), and Python (`PythonFileVisitor`), alongside frontend/runtime bootstrap entry points (`React:Root`, `Vue:Root`, `Angular:Bootstrap`, `Svelte:Mount`, `Vite:Config`, `Nest:Bootstrap`, `cli`, `cron`, `activity`, `provider`, `channel`).
- **Declarative Layer 3/4 Universal Parser Engine**:
  - Introduced `LanguageSyntaxProfile` and `DeclarativeSemanticExtension` (YAML-driven framework rule packs) to unify AST symbol extraction and library/framework semantics across Java, Go, Rust, Python, Kotlin, C#, and TypeScript.

### Fixed
- **Eliminated False-Positive `EntryPoint` Emissions & Cross-Project `DEPENDS_ON` Leakage**:
  - Removed `EntryPointNode` emissions from in-process event/command dispatchers (`MediatRLibraryParser`, `NestJsCqrsLibraryParser`, Spring `@EventListener`), preserving internal `SUBSCRIBES_TO` -> `Topic` (`is_internal="true"`) routing.
  - Stopped `AngularCoreLibraryParser` from emitting `EntryPointNode` on every `@Component` and `@NgModule` class (only `bootstrapApplication` / `bootstrapModule` emit `Angular:Bootstrap`), keeping component classes as `TypeNode` (`Class`) with `framework: "Angular"`.
  - Updated JS/TS test framework parsers (`JestVitestLibraryParser`, `MochaLibraryParser`, `CypressLibraryParser`, `PlaywrightLibraryParser`) to emit `FunctionNode` with `is_test="true"` instead of `EntryPointNode`.
  - Removed the synthetic `(ep:EntryPoint)-[:IMPLEMENTED_BY]->(fn)` `USES_TYPE` edge synthesis from `ArchitectureViewEngine.ProjectMap` and tightened cross-project `CALLS` / `TRIGGERS` resolution guards in `Layer5GlobalAnalyzer.Messaging`, eliminating false `DEPENDS_ON` edges between backend adapters and frontend apps.

---

## [1.57.0] - 2026-10-24

### Added
- **Universal `<BaseGraphMap />` & Migrated `ProjectMapView`**:
  - Extracted universal `<BaseGraphMap />` component (`BaseGraphMap.tsx`) unifying layout engines, HUD controls, search, multi-select grouping, orbit management, and right-docked sidebar across `Architecture Map` and `Project Map`.
  - Migrated `ProjectMapView` onto `<BaseGraphMap />` with `Concentric: Barycentric` layout, `√Weight` node sizing, and `Icon + Metric` (`19f`, `7f`) content mode by default.
- **Standalone `Architecture Matrix` View**:
  - Extracted **Architecture Matrix** (`codeExplorer.openArchitectureMatrix`) as a dedicated view in the left **Architecture Diagrams** sidebar tree, removing the legacy `Grid` mode (`DomainGridView`) and `Gates` tab from the map sidebar.
- **Declarative 6-Zone Inspector (`<DeclarativeInspector />`) & Tier Explainability**:
  - Added schema-driven 6-zone node inspector (`inspectorSchema.ts`, `DeclarativeInspector.tsx`) with `tierReason` explainability under the Tier badge explaining why each node was placed on its orbit.
- **Semantic Node Shapes, `Concentric: Barycentric` Layout & Split HUD Menus**:
  - Added semantic Cytoscape shapes (`ellipse` for executable/code nodes and modules vs `round-rectangle` for databases, tables, procedures, topics, and external services).
  - Added `Node Content` (`Icon Only`, `Icon + Code`, `Icon + Metric`) and `Node Size` (`Uniform`, `√Weight`, `Connections`) modes, plus `🪐 Concentric: Barycentric` layout.
  - Split the HUD display menu into two dedicated menus: **`📐 View`** (layout & visual representation types) and **`🎛️ Parameters`** (sliders & tuning), fixing left-edge clipping.

### Fixed
- **Project Map Module Partitioning, Visual Differentiation & Edge Lifting**:
  - Fixed path normalization in `ArchitectureViewEngine.ProjectMap` so `EntryPoint`, `Endpoint`, `Member`, and `Query` nodes with absolute paths are matched alongside workspace-relative `File`, `Type`, and `Function` nodes.
  - Included `TRIGGERS` edges and synthesized `USES_TYPE` edges from `Type->Member` (`m.data_type`) and `EntryPoint` handlers (capturing C# constructor DI and MediatR command/handler dependencies).
  - Filtered out non-code, boilerplate, and generated files (`GlobalUsings.cs`, `appsettings*.json`, `Migrations/`, `*.Designer.cs`, `*ModelSnapshot.cs`, `wwwroot/`) and internal MediatR pseudo-topics (`ws:top:mediatr:*`).
  - Added automatic depth-2 submodule expansion when a single top-level folder holds $\ge 45\%$ of project files (e.g. expanding `Application/` into `Application/Commands`, `Application/Queries`, `Application/DomainEventHandlers`, etc.).
  - Differentiated Project Map modules visually by architectural tier (`Ingress`, `AppLogic`, `Core`, `DataAccess`, `Foundation`) with distinct colors, icons, and tags.

---

## [1.56.0] - 2026-10-22

### Added
- **Project Map (C3 internal module view)**:
  - New `project-map` architecture view (`ArchitectureViewType.ProjectMap`) for a single project. It groups non-test files into folder modules: it detects the source root (e.g. `src/main/java/com/acme/billing`), drops to sub-folder or file granularity for flat projects, and merges anything beyond 30 modules into `(other)`.
  - Lifts `CALLS` / `USES_TYPE` / `IMPLEMENTS` / `INHERITS_FROM` symbol edges into module→module dependencies with reference counts, distinct files and up to 8 caller→callee evidence samples (`file:line`).
  - Links modules to the tables, topics, external services and databases their files access, including `Query`→`Table` hops.
  - Rings are classified from topology first: endpoint/entry-point evidence, fan-in/fan-out, instability `I = Ce / (Ca + Ce)` and data-access share. Folder names are only used to break ties.
  - Detects dependency cycles of any length with strongly connected components (Tarjan), not just A↔B pairs.
  - Available as `ce view -l project-map -s <project>`, MCP `get_architecture_view(level: "project-map")`, `GET /api/view?view=project-map&scope=<project>` and WebSocket `GET_VIEW`.
  - View-only projection: no new node labels, relationship types or persisted properties. Module nodes reuse the existing `Folder` / `File` kinds.
- **VS Code: Project Map panel**:
  - New **Project Map** entry right below **Architecture Map** in the sidebar.
  - Concentric rings (Ingress → Application → Core → Data → Foundation → Resources) with neighbour-aware ordering, pan/zoom, project selector, and **Utilities** / **Resources** toggles.
  - A **⚠️ N module cycles** filter isolates cyclic modules; cyclic edges are drawn as amber dashed arcs.
  - Inspector shows module metrics, the reason for its ring, dependencies in both directions, its files, and click-to-code evidence for every dependency.
  - **Open in Project Map** action in the Architecture Map inspector, and a suggestion banner on single-project workspaces.

---

## [1.55.1] - 2026-10-22

### Fixed
- **C# & TypeScript Library Parser Recursion & Cycle Guards (`StackOverflowException`)**:
  - Fixed unbounded mutual recursion (`TryResolveVariableUri` $\leftrightarrow$ `FindUriInScope` $\leftrightarrow$ `ExtractUriFromExpression`) in `HttpClientLibraryParser`, `RestSharpLibraryParser`, and `AspNetCoreLibraryParser.MinimalApis` when resolving self-referential or circular variable assignments (`url = $"{url}/..."`, `url = string.Format(url, ...)`).
  - Threaded hop depth limits (`depth <= 8`) and visited variable cycle tracking (`HashSet<string>`) across all variable/scope URI and route group resolvers.
  - Guarded expression unwrapping loops in `GcpLibraryParser` against self-referential fallback nodes.

---

## [1.55.0] - 2026-10-22

### Added
- **Strict 5-Layer Ontology Hierarchy & Zero Upward Edges**:
  - Standardized ontology layer taxonomy: `Layer 1: File Structure`, `Layer 2: Project Structure`, `Layer 3: Syntax Structure`, `Layer 4: Semantic Structure`, `Layer 5: Logical Structure`.
  - Enforced strict unidirectional ontology layer invariant (Zero Upward Edges): edges originate at their source node layer and may only point horizontally (intra-layer) or downward (grounding to lower layers).
  - Persisted Level 5 Logical Structure nodes (`LogicalStructureNode`, `DomainNode`, `BoundedContextNode`) directly in the graph database (`SIG-O-B-003`).
- **Decoupled Syntactic & Semantic Analyzers**:
  - Eliminated `ISyntaxEnricher` and parser-specific enrichers; AST member and variable extraction is handled cleanly in `Layer3SyntacticAnalyzer`, and semantic resource extraction in `ResourceSemanticAnalyzer`.
- **UI & Diagram Enhancements**:
  - Updated `/api/ontology/layers` and VS Code TreeView to report the standardized 5 ontology layers with Layer 5 logical domain entities (`Domain`, `BoundedContext`).
  - Reordered Architecture Diagrams in the VS Code sidebar from High Level to Low Level: `Bounded Context Map` › `Architecture Map` › `Architecture Tiers` › `Project Flow`.
  - Added node presentation badges and icons for `Domain` (`🌐`) and `BoundedContext` (`🧩`).

---

## [1.54.1] - 2026-10-22

### Fixed
- **Domain Topology & Semantic Runtime Refinements**:
  - Refined semantic runtime correlation and domain topology resolution across bounded contexts.

---

## [1.54.0] - 2026-10-22

### Improved
- **Architecture Graph Group Sizing**:
  - Increased group node card dimensions on the architecture canvas for improved label readability and badge layout.

---

## [1.53.5] - 2026-10-21

### Fixed & Improved
- **Domain Map & Inspector Refinements**:
  - Materialized library macro-edges in `Layer5GlobalAnalyzer` (`1.53.5`).
  - Enabled `Library` and `Test` workload categories in the Domain Architecture Map (`1.53.4`).
  - Added configurable orbit layout reordering, merging, and splitting with domain filtering (`1.53.3`).
  - Added business domain sectors, center UI hub, minimum orbit node distance, wrap-around separation, and 2-opt link crossing optimization (`1.53.2`).
  - Fixed inspector header overlap, converted evidence sections to collapsible cards, and fixed evidence layout scrollbars (`1.53.1`).

---

## [1.53.0] - 2026-10-21

### Added
- **Universal Edge & Node Code Evidence Inspector**:
  - Added `GET /api/architecture/edge-evidence` (including grouped macro-edges) and `GET /api/architecture/node-evidence` endpoints returning unified `ArchitectureEvidenceItemDto` items.
  - Added `EdgeEvidenceSection` and `NodeEvidenceSection` in the VS Code architecture inspector UI to trace any architectural node or arrow directly to the exact source files, lines, symbols, and configuration entries that produced it.

---

## [1.52.1] - 2026-10-21

### Fixed
- **Shared File Parser Registry & Topic Case Preservation**:
  - Centralized shared file parser registry across language analyzers, preserved canonical broker topic ID casing, and improved scoped constant resolution.

---

## [1.52.0] - 2026-10-21

### Added
- **Architectural Evolution & Topology Gates**:
  - Added built-in Semantic Invariant Gates `SIG-P-B-007` (Orphaned Project Modules), `SIG-P-B-008` (Unbounded Fan-Out), and `SIG-P-B-009` (Cross-Domain Data Coupling), expanding the `BuiltInGateCatalog` to 31 polyglot and architectural gates.
  - Enhanced database evidence scoping (`EvidenceScope`) and two-hop `Table` / `Procedure` traversal.

---

## [1.51.4] - 2026-10-21

### Performance & Fixed
- **Cypher Syntax Highlighting & Indexer Optimization**:
  - Replaced regex-based Cypher highlighting in the VS Code extension with a single-pass tokenizer to prevent markup corruption (`1.51.4`).
  - Eliminated Phase 0b regex backtracking and optimized post-index symbol queries (`1.51.3`).
  - Introduced `ProjectParserRole.Fallback` for `ScriptProjectParser` and deduplicated `WorkspaceFileFilter` extensions (`1.51.1` – `1.51.2`).

---

## [1.51.0] - 2026-10-20

### Added
- **Dynamic Platform-Driven Workspace File Filter**:
  - Replaced hardcoded file extension lists with a dynamic `WorkspaceFileFilter` that queries connected platform and file parsers at runtime.

---

## [1.50.0] - 2026-10-20

### Added
- **Enterprise .NET Legacy Support (WCF, EF6, XML Config)**:
  - Added `WcfLibraryParser` for `[ServiceContract]`, `[OperationContract]`, and WCF client channel resolution.
  - Added `.NET` XML configuration parsing (`web.config` / `app.config` connection strings, WCF bindings/endpoints, appSettings) and Entity Framework 6 (`DbContext` / `ObjectContext` / EDMX) support.
  - Added desktop application workload classification (`WinForms`, `WPF`).
- **Unified Hybrid Release Distribution**:
  - Streamlined GitHub Actions release pipeline to build native standalone binaries (`win-x64`, `osx-arm64`) alongside the universal `codeexplorer.cli` NuGet tool package fallback.

---

## [1.49.4] - 2026-10-20

### Fixed
- **TypeScript AST Guards & Pub/Sub Resolution**:
  - Added recursion depth guards across TypeScript `AstHelper` functions (`1.49.4`).
  - Preserved hop depth through TypeScript template expressions (`1.49.3`).
  - Resolved GCP Pub/Sub topic names from subscription config paths and prevented path concatenation on URL prefixes (`1.49.2`).
  - Formatted server logs cleanly in the VS Code Output channel (`1.49.1`).

---

## [1.49.0] - 2026-10-20

### Added
- **Rust Workspace Resolution & AWS SDK for Rust**:
  - Added Cargo workspace member resolution, `AwsSdkRustLibraryParser` (S3, SQS, SNS, DynamoDB, Lambda, Kinesis), and gate invariance decomposition.

---

## [1.48.7] - 2026-10-20

### Fixed & Improved
- **Webview Group Persistence, Smooth Transitions & God Class Decomposition**:
  - Eliminated loading flash and node flicker when toggling custom groups (`1.48.7`).
  - Preserved webview UI state in-memory across tab switches (`1.48.6`) and revived webview panels across VS Code restarts (`1.48.4`).
  - Added deterministic workspace port derivation (`1.48.5`).
  - Added `SIG-C-R-001` (God Class Prohibition gate) and decomposed large classes across Core, Cypher, Parsers, and Extension into focused partial/modular files (`1.48.1` – `1.48.3`).

---

## [1.48.0] - 2026-10-19

### Added
- **Visual Node Grouping & Edge Bundling in Architecture Map**:
  - Added collapsible visual node groups, custom user-defined groups, automatic edge bundling across group boundaries, and internal connection extraction in the Domain Architecture View.

---

## [1.47.2] - 2026-10-19

### Added & Fixed
- **Database Decision Evidence & Strict Evidence-Based DB Creation**:
  - Enforced strict evidence-based database node creation (`SIG-O-B-002`), singular/plural DB consolidation, and `Redis.<domain>` naming (`1.47.2`).
  - Added Database Decision & Query Evidence inspector in the Architecture Map (`1.47.1`).

---

## [1.47.0] - 2026-10-19

### Added
- **Full 5-Layer Rust Language Support (`CodeExplorer.Parser.Rust`)**:
  - Delivered `RustSyntaxExtractor` (`tree-sitter-rust`), `CargoProjectParser`, `RustTypeResolver`, and 12 Rust ecosystem library parsers (`axum`, `actix-web`, `rocket`, `tonic`, `reqwest`, `sqlx`, `sea-orm`, `diesel`, `rdkafka`, `lapin`, `async-nats`, `tokio`).
  - Added 4 Rust Semantic Invariant Gates: `SIG-R-S-001` (Unsafe Block Audit), `SIG-R-A-001` (Async Lock Across Await), `SIG-R-C-001` (Unwrap/Expect in Production), and `SIG-R-D-001` (Raw SQL Injection Guard).

---

## [1.46.22] - 2026-10-19

### Added & Fixed
- **Workload Roles (`PrimaryRole` + `SecondaryRoles`), Circular Badges & Parity Gates**:
  - Introduced `PrimaryRole` + `SecondaryRoles` workload classification so hybrid services (e.g., API + Background Worker) preserve all runtime personas (`1.46.15`).
  - Added `SIG-O-B-001` enforcing 1-to-1 parity between Layer 4 runtime entities and the Domain Architecture Map (`1.46.16`).
  - Redesigned graph nodes with circular SVG role badges (`SVC`, `DB`, `MSG`, `EXT`, `APP`, `WRK`, `CLI`, `LIB`), dynamic text wrapping, and radial group clustering (`1.46.17` – `1.46.22`).
  - Unified `ServerTransport` injection across `GraphPanel` and Webviews, eliminating race conditions during startup (`1.46.7` – `1.46.14`).

---

## [1.46.6] - 2026-10-17

### Fixed
- **Webview Transport Event Loop Lifecycle**:
  - Resolved hanging test suite in Node 24 where native `WebSocket` instantiation triggered indefinite reconnection timers without `.unref()`.
  - Added `MAX_RECONNECT_ATTEMPTS = 8` cap in `WebviewServerTransport`, marking state as `error` on exhaustion instead of retrying indefinitely.
  - Unrefed all reconnect and keep-alive timers (`unref()`) to prevent holding the Node.js event loop open during unit testing or teardown.
  - Restricted native WebSocket instantiation in `connect()` strictly to browser webview environments (`window !== undefined`) or explicit test mock factories (`wsFactory`).
  - Added explicit `disconnect()` / `dispose()` teardown in unit tests and enforced a 15-minute timeout on CI and Release workflows.

---

## [1.46.0] - 2026-10-17

### Added
- **Visual Semantic Invariant Gate Editor (`GateEditorView`)**:
  - Added a full-view interactive Semantic Invariant Gate editor in the VS Code webview with live OpenCypher syntax highlighting, dry-run evaluation preview, and YAML schema validation.

---

## [1.45.0] - 2026-10-16

### Added & Improved
- **First-Class TestSuite Workloads & Decoupled View Generators**:
  - Added first-class `TestSuite` workload detection with beaker icons (`🧪`) and dedicated visibility toggles (`1.45.0` – `1.45.2`).
  - Fixed $O(N \times M)$ scan bottleneck in `IdentifierSearchEngine` (`1.45.3`).

---

## [1.44.0] - 2026-10-15

### Added
- **Webview Visibility Panel & Compact/TOON Outputs**:
  - Added interactive Visibility filter panel in the Architecture Webview to toggle node categories, workload roles, and edge kinds.
  - Defaulted CLI and MCP query outputs to token-efficient compact/TOON formats.

---

## [1.43.0] - 2026-10-15

### Added
- **CLI `ce callers` & `ce impact` Commands**:
  - Added first-class `ce callers` and `ce impact` CLI commands with cross-service route resolution.

---

## [1.42.0] - 2026-10-15

### Added
- **In-Process Identifier Vector Search**:
  - Added fast in-process identifier and semantic token search across indexed graph symbols.

---

## [1.41.8] - 2026-10-15

### Added
- **Workspace Scan Exclusions (`.codeexplorer/settings.json`)**:
  - Added support for gitignore/glob-style workspace exclusion patterns in `.codeexplorer/settings.json` (`{ "exclude": [...] }`), automatically created by `ce init`.
  - `GitIgnoreMatcher` and `WorkspaceIndexer` now load `.codeexplorer/settings.json` exclusions and automatically prune stale `Project` and symbol nodes when manifests are excluded during incremental rescans.
  - Added **Settings** item under `Management` in the CodeExplorer sidebar (`codeExplorer.openWorkspaceSettings`) and **Exclude from Scan** (`codeExplorer.excludeFromScan`) in the VS Code Explorer context menu, with automatic incremental rescan on save.

---

## [1.41.7] - 2026-10-15

### Added
- **Unified Server Transport Layer (`ServerTransport`)**:
  - Centralized all extension-to-server HTTP communication (`get`, `post`), lifecycle management, and event subscriptions into `ServerTransport`.
  - **Lifetime Sticky Port Allocation**: Allocates a dedicated free TCP port once per VS Code window lifetime and retains it across server restarts, ensuring WebSocket and HTTP endpoints never drift when multiple VS Code windows are open.
  - **Pub/Sub Event Bus**: Added typed state events (`onDidChangeState`, `onDidServerStart`, `onDidServerStop`) and topic-based subscriptions (`subscribe`/`publish`).
  - **Liveness Watchdog & Auto-Restart with Circuit Breaker**: Periodic HTTP health checks, automatic exponential-backoff restart on unexpected server exit, sliding-window crash circuit breaker, and transparent retry on transient socket errors.

### Fixed
- **Multi-Window Connection Loss & Concurrent Starter Gate Race**:
  - Disabled premature 60s server self-termination (`--idle-timeout 0`) when a second VS Code window is in the background without an active WebSocket tab.
  - Fixed concurrent `IOException` race in `FileGateRepository.InitStarterGatesAsync` when multiple processes initialize starter gate files simultaneously.

---

## [1.41.4] - 2026-10-14

### Added & Improved
- **Direct Gate YAML Editing**:
  - Added an **«Edit»** button opposite each Semantic Invariant Gate in the webview (`DomainGatesPanel`), opening the gate's `.yaml` file directly in the VS Code editor.
  - Added an **«Edit YAML»** action button in the expanded details section of each gate card next to Evaluate and Ratchet.
  - Added an inline edit pencil icon (`codeExplorer.openGateYaml`) and context menu action for gate items in the Left Sidebar TreeView (`codeExplorerView`).
  - Added command `codeExplorer.openGateYaml`: resolves gate YAML paths from `.codeexplorer/gates/**`, automatically generating a starter YAML template if editing a built-in gate that hasn't been extracted to disk yet.

---

## [1.41.3] - 2026-10-14

### Changed & Improved
- **Explicit On-Demand Gate Evaluation**:
  - Eliminated automatic execution of Semantic Invariant Gates on extension activation, tree view loading, or panel opening. Gates are now evaluated **strictly upon explicit user request** (e.g. clicking "Check" in the header, clicking "Evaluate" on an individual gate card, or executing the evaluation command).
  - Updated backend `GET /api/gates` to return lightweight gate definition metadata (manifest schemas and Pending status in ~1ms without Cypher queries) whenever `evaluate != true` and no cached evaluation exists.
  - Refactored `GateStateManager.loadSuite()` to retrieve definitions via `GET /api/gates` without triggering background or automatic Cypher graph executions.
  - Enhanced UI for non-evaluated gate suites:
    - Left Sidebar TreeView: displays `{total} configured · Not evaluated` on the root section and clean neutral circle-outline icons for pending gates.
    - Right Webview (`DomainGatesPanel`): displays neutral `{total} gates` badge, informative `{total} gates configured · Click "Check" to evaluate` subtitle, and `NOT CHECKED` badges with explicit "Evaluate" buttons on cards.

---

## [1.41.2] - 2026-10-14

### Added
- **Centralized Gate State Manager (`GateStateManager`)**:
  - Implemented a unified single-source-of-truth service (`GateStateManager`) in the VS Code extension host managing gate suite summaries, evaluation lifecycles, and ratchet operations.
  - Eliminated duplicate gate calculations: both the Left Sidebar TreeView and Right Webview (`DomainGatesPanel`) query through `GateStateManager` rather than dispatching independent HTTP evaluation requests.
  - Added in-flight request deduplication: concurrent requests for gate evaluations attach to the single active calculation promise, preventing redundant Cypher query executions.
  - Integrated bidirectional event broadcasting (`onDidChangeSuite` -> `GATES_UPDATED`), ensuring all open webviews and sidebar tree items reactively update in real time with synchronized pass/fail metrics, spinners, and violation details.

### Performance & Caching
- **Backend Gate Suite In-Memory Caching (`ce serve`)**:
  - Added thread-safe in-memory caching (`SemaphoreSlim` + `_cachedGateSuite`) in `WebSocketServerHandler`.
  - `GET /api/gates` now serves cached gate results in sub-millisecond time.
  - Caches are automatically invalidated on incremental scans (`ce scan`), explicit check requests (`POST /api/gates/check`), ratchet updates (`POST /api/gates/ratchet`), or starter gate initialization (`POST /api/gates/init`).

---

## [1.41.1] - 2026-10-14

### Fixed
- **Domain Gates Panel Layout & Card Flexbox Compression**:
  - Fixed flex-shrink squishing on collapsed gate cards by enforcing `flexShrink: 0`, `minHeight: 38px`, and dedicated icon wrapper spans in `DomainGatesPanel.tsx`, preventing card headers, chevrons, and status badges from clipping.
  - Added `no-body-padding` and `overflowX: 'hidden'` to `DomainGatesPanel` to eliminate double scrollbars and nested flexbox container compression.
  - Aligned panel header title to `Invariant Gates` with full tooltip to prevent truncated ellipsis (`Semantic Invariant G...`) in docked sidebar layouts.
  - Capped rendered violations in the webview to the first 100 items with an overflow indicator to safeguard UI performance on large violation sets.
- **Call Semantic Classifier & Hardcoded Arguments Gate (SIG-M-I-001)**:
  - Enhanced `CallSemanticClassifier` to categorize standard string manipulations (`Replace`, `ReplaceAll`, `Split`, `Substring`, `Slice`, `Trim`, `ToLower`, `ToUpper`, etc.), JSON serialization, client storage (`Cookie.get`/`Cookie.set`), URL parameters (`URLSearchParams`), and browser DOM methods into `Formatting`, `Storage`, and `WebAPI` semantic roles.
  - Updated `SIG-M-I-001` YAML gate manifests in `.codeexplorer/gates/` to ensure `AND coalesce(lit.role, 'Business') = 'Business'` is consistently evaluated, eliminating thousands of false positives on platform utilities.

---

## [1.41.0] - 2026-10-14

### Added
- **Asynchronous & Individual Semantic Invariant Gate Evaluation**:
  - Added fast gate definitions retrieval (`GET /api/gates?evaluate=false`) allowing the VS Code extension tree provider to display the full gate suite immediately without blocking.
  - Implemented asynchronous background evaluation queue in the VS Code TreeView with real-time per-gate progress indicators (clock/watch icon, "Evaluating..." state, dynamic count of evaluated gates in the root item).
  - Supported `Pending` and `Evaluating` statuses across the VS Code TreeView and DomainGatesPanel webview.

### Performance
- **Cypher Subquery Optimization (Subquery JOIN vs CROSS JOIN)**:
  - Eliminated `CROSS JOIN` from `BuildSubqueryPath` in `SqliteCompiler.Expressions.cs`, allowing the SQLite query optimizer to dynamically reorder correlated subquery tables and utilize edge indexes (`idx_edges_to_kind_from`, `idx_edges_from_kind_to`).
  - Achieved up to 1,300x faster evaluation on complex pattern expression gates (e.g. `SIG-A-B-001` Call Lineage Provenance reduced from 14.8s to 15ms).

### Fixed
- **Messaging Flow Direction and Pub/Sub Topic Normalization**:
  - Enforced canonical data flow direction (`Topic -> Service` for subscriptions, `Service -> Topic` for publications) across `ArchitectureViewEngine` and `ProjectFlowView`.
  - Subscriber services now strictly attach subscription edges to their incoming socket (`receives`), preventing inverted outbound dashed arrows from their `sends` socket into topics.
  - Added broker-aware topic name normalization in `Layer5AnalysisParser`, canonicalizing broker topics to kebab-case while preserving in-memory event class names (`mediatr`, `cqrs`, `spring`).

---

## [1.40.0] - 2026-10-14

### Added
- **BigQuery and ClickHouse Go Semantic Parsers**:
  - Added `BigQueryGoLibraryParser` to extract BigQuery datasets, tables, query strings, and `USES_DB` relationships to `bigquery` from Go services using `cloud.google.com/go/bigquery`.
  - Added `ClickHouseGoLibraryParser` to extract ClickHouse tables, batch operations, DDL/DML queries, and `USES_DB` relationships to `clickhouse` from Go services using `github.com/ClickHouse/clickhouse-go/v2`.
- **GCP Pub/Sub Go Messaging Parser & Normalized Ingest Pipelines**:
  - Enhanced `PubSubGoLibraryParser` to extract topics and subscriptions across composite literals (`WorkerDef` streaming pipelines), struct event tags (`event_type`), topic constants, and client publishing/receiving.
  - Normalized GCP Pub/Sub topics to kebab-case while preserving snake_case raw identifiers for backwards compatibility.
- **Workload Semantic Edge Lifting & Architecture Views**:
  - Fixed symbol-level and project-level edge lifting in `ArchitectureViewEngine` when projects are upgraded to `Service`, `Worker`, or `App` workload nodes, ensuring edges to topics, databases, and external services are properly re-anchored to the upgraded workload node.
  - Preserved project directory paths and metadata during workload node promotion.

---

## [1.39.0] - 2026-10-13

### Added
- **Pothos Code-First GraphQL Schema Support**:
  - Added `PothosLibraryParser` semantic extension supporting single-field (`queryField`, `mutationField`, `subscriptionField`) and batch (`queryFields`, `mutationFields`, `subscriptionFields`, `queryType`, `mutationType`, `subscriptionType`) root definitions across any `SchemaBuilder` instance (`clientBuilder`, `adminBuilder`, `monitoringBuilder`, etc.).
  - Inline `resolve` and `subscribe` arrow functions are automatically qualified with their owning field name (e.g. `publishedItems.resolve`, `auditLogs.resolve`) and linked to the `Endpoint` via `TRIGGERS` and `EXPOSED_BY`.
- **Native `.graphql` / `.gql` Parser & Apollo Client Operations**:
  - Added `GraphQLFileParser` and `GraphQLDocumentExtractor` to parse executable GraphQL operations (`query`, `mutation`, `subscription`) and SDL root types (`type Query`, `type Mutation`, `type Subscription`), resolving field aliases, inline fragments, and multi-root-field selection sets without relying on hook naming heuristics.
  - Enhanced `GraphQLClientLibraryParser` to extract operation definitions and root field selections from both `gql` template literals and compiled `TypedDocumentNode` AST objects in TypeScript/JavaScript codegen files, linking `useQuery(<Op>Document)` and `client.query({ query: <Op>Document })` calls.
- **Generic DI Container Type Resolution in TypeScript**:
  - Inferred target class bindings from generic type arguments in both chained calls (`ctx.container.resolve<AuditLogRepo>('auditLogRepo').list(...)`) and local variable assignments (`const repo = ctx.container.resolve<PublishedItemRepo>(...)`).
- **End-to-End GraphQL Late Binding & MCP Query Support**:
  - Connected frontend GraphQL operations and hooks directly to backend Pothos resolvers (`Component -> use...Query -> <field>.resolve -> Repo.method`).
  - Enabled direct lookup by `graphql_field` and `graphql_operation` in `find_symbol`, `get_project_entry_points`, `get_call_chain`, and `analyze_code_impact`.

---

## [1.38.0] - 2026-10-13

### Added
- **Semantic Invariant Gates UI in VS Code Extension**:
  - Added interactive **Semantic Invariant Gates** tree view in the VS Code sidebar and a dedicated dockable Gates panel in the architecture webview.
  - Added one-click gate execution, ratchet baseline updates, and clickable violation navigation directly to `file:line:col` in the editor.
- **Multi-Occurrence Violation Fingerprinting & Gate API Endpoints**:
  - Added occurrence-indexed SHA-256 baseline fingerprinting so multiple violations of the same rule within a single symbol are tracked deterministically.
  - Exposed HTTP and WebSocket API endpoints (`/api/gates`, `/api/gates/check`, `/api/gates/ratchet`) for real-time IDE integration.

### Performance
- **Cypher Recursive CTE Predicate Pushdown**:
  - Pushed `WHERE` predicates directly into recursive CTE anchor queries and added support for undirected variable-length path patterns.
- **Single-Pass File Hashing**:
  - Eliminated double file reads during indexing by computing SHA-256 content hashes in a single pass and isolated architecture view cache keys per workspace.

### Changed
- **Core Engine Modularization**:
  - Decomposed `ArchitectureViewEngine`, `SqliteGraphClient`, and `PostIndexAnalyzer` into focused partial class modules for maintainability and adherence to method-length invariants.

---

## [1.37.0] - 2026-10-13

### Added
- **Unified Right-Hand Inspector Sidebar in Domain Architecture Map**:
  - Consolidated `Info`, `Orbits`, and `Hidden` panels into a single right-hand sidebar with a segmented tab switcher, maximizing canvas area from the left edge.
  - Added a dedicated **Fit** button to the Project Flow toolbar and preserved manual viewport zoom/pan when expanding cards or connection handles.
- **Expanded Polyglot Semantic Extensions (35 Sample Projects Matrix)**:
  - **TypeScript / JavaScript Testing**: Added AST semantic extensions for **Jest**, **Vitest**, **Mocha**, **Cypress**, and **Playwright**.
  - **Frontend Frameworks**: Added AST semantic extensions for **React**, **Vue**, **Angular Core**, **Svelte**, and **Vite** (`React.lazy`, `defineAsyncComponent`, `@Component`, `@NgModule`).
  - **Cloud & Analytical SDKs**: Added semantic extensions for **Stripe**, **AWS SDK** (SQS, S3, DynamoDB), **Azure SDK** (Service Bus, Blob Storage, Cosmos DB), **ClickHouse**, and **BigQuery**.
  - **HTTP & Web Frameworks**: Added Node.js HTTP client extensions (`request`, `undici`, `urllib`), Python web/HTTP extensions (**Flask**, **Django**, `requests`, `httpx`, `aiohttp`), Go web/database extensions (**Gin**, **Fiber**, **Echo**, `net/http`, `resty`, `pgx`), and Java messaging extensions (**Spring Kafka**, **Spring RabbitMQ**).
- **Strongly-Typed Dependency Categories & Gate `SIG-C-C-001`**:
  - Introduced `DependencyCategory` enum (`Library`, `ServiceCall`, `Database`, `Messaging`, `Configuration`, `UnidentifiedDependency`) and gate `SIG-C-C-001` (Disallow Stringly-Typed Taxonomies).
- **CLI Ergonomics (`ce scan` & `ce gate`)**:
  - Added `--auto-init`, `--auto-scan`, and `--clear` options to streamline one-command workspace onboarding and CI checks.

### Fixed
- **TypeScript Module Import Call Resolution & JS/TS Monorepo `packages/` Support**:
  - Resolved function calls across ES module imports and workspace packages (closing #3).
  - Preserved `packages/` directories in JS/TS monorepos (`pnpm-workspace.yaml`, `lerna.json`, `turbo.json`) while still excluding NuGet `packages/` caches (closing #2).
- **Library vs. Service Call Classification**:
  - Fixed external package dependencies (`Package` nodes) being misclassified as `service_call` instead of `library`.

### Performance
- **Massive Indexing, Preloading & Subpath Clear Speedups**:
  - Replaced unindexed `json_each` virtual table scans in `SqliteGraphClient` with temporary indexed B-tree tables and added `idx_nodes_name_kind`, reducing Layer 5 symbol preloading on large monorepos from 22 minutes to under 400ms.
  - Eliminated over 2.8 billion redundant string comparisons in Layer 4, Layer 5 late binding, and `PostIndexAnalyzer` via `O(Files)` project pre-grouping and route memoization.
  - Optimized `DeleteSubpathHierarchyAsync` with index-directed recursive CTE joins (`INDEXED BY idx_edges_from_kind_to`), cutting subtree clear time from 5 minutes to under 1 second.

---

## [1.36.0] - 2026-10-12

### Added
- **Dynamic Table Template Literals**:
  - Normalized BigQuery table shard wildcards (`table_*`) and dynamic template interpolations.
- **Fast SQLite Subpath Clear**:
  - Migrated subtree deletion to Dapper recursive CTE queries for sub-second workspace resets.

---

## [1.35.0] - 2026-10-12

### Added
- **Dapper Graph Persistence & `routing-controllers` Support**:
  - Migrated `SqliteGraphClient` queries to Dapper and deconstructed hardcoded workspace conventions.
  - Added TypeScript semantic support for `routing-controllers` decorators (`@JsonController`, `@Get`, `@Post`, etc.).

---

## [1.34.0] - 2026-10-11

### Added
- **Extended Semantic Roles for Call Literals & Attributes**:
  - Added `FormAccess`, `Storage`, `WebAPI`, `TestIdentifier`, and `State` semantic roles to `CallSemanticClassifier` to separate UI/browser primitives from business literals in `SIG-M-I-001`.
  - Added `IComponentLibraryParser.IsTestSource` for authoritative test file classification across Jest, Vitest, Mocha, Cypress, Playwright, Jasmine, and Karma.
  - Added dogfooding gate `SIG-M-R-001` (Method Length Ceiling <= 500 LOC) and refactored core engine methods to achieve zero violations.

### Fixed
- **Stale Node Pruning on Incremental Rescan**:
  - Automatically removes outdated AST nodes and edges when modified files undergo structural changes.
- **OpenCypher Single-Node Pattern Predicates**:
  - Fixed Cypher parser support for anonymous single-node pattern expressions in `WHERE` and `EXISTS` clauses (e.g. `NOT (:Endpoint { path: es.path })`).

---

## [1.33.0] - 2026-10-11

### Added
- **Catch Clause AST Modeling & Gate `SIG-M-I-005` (No Empty Catch Blocks)**:
  - Introduced `CatchClauseNode` in Layer 3 AST across C#, TypeScript/JavaScript, Java, and Python, tracking empty blocks (`is_empty`) and explanatory comments (`has_comment`).
- **Call Literal Semantic Classification**:
  - Added `CallSemanticClassifier` categorizing call arguments and decorators into `Routing`, `ParamBinding`, `Config`, `Logging`, `QueryBuilder`, `DI`, `Security`, `OrmMapping`, `Validation`, `Formatting`, `Exception`, and `Business`.

### Fixed
- **TypeScript Arrow Function Caller Attribution**:
  - Attributed calls inside object-literal property arrows (`rxResource({ loader: () => ... })`) and class field arrows (`load = () => ...`) to named `Function` scopes while keeping `map`/`filter` callbacks anonymous.

---

## [1.31.0] - 2026-10-11

### Added
- **Semantic Invariant Gates (SIG) & Architectural Ratchets (`ce gate`)**:
  - Introduced declarative architectural guardrails evaluated via OpenCypher queries over SQLite `graph.db` with a Zero-Match contract (0 rows = PASS).
  - **Monotonic Technical Debt Ratchets**: Baselines (`.codeexplorer/baselines/*.json`) ensure technical debt never increases (`N(t+1) <= N(t)`), blocking new regressions while tolerating legacy debt.
  - **Fractal Orthogonal Invariant Matrix (FOIM)**: Organized invariants across 5 Scopes (`Method`, `Class`, `Module`, `Service`, `System`) and 4 Dimensions (`Contract`, `Rules`, `Resources`, `Boundaries`).
  - Added CLI commands `ce gate check`, `ce gate list`, `ce gate ratchet [--update]`, `ce gate init`, and the `check_semantic_gates` MCP tool.

---

## [1.28.0] - 2026-10-08

### Fixed
- **Template String Global Prefixes & Copied Manifest Alignment**:
  - Resolved NestJS/Express global route prefixes defined via template literals and aligned project names when `package.json` manifests are copied into build output directories.

---

## [1.27.0] - 2026-10-08

### Fixed
- **Short Symbol Call Chains & Direct Caller Endpoint Edges**:
  - Fixed `ScopeMarker` null handling during indexing, improved resolution of short function names in `get_call_chain`, and emitted direct caller-to-endpoint edges.

---

## [1.26.0] - 2026-10-08

### Added
- **Lexical AST Destructuring Constant Resolution**:
  - Added support for resolving object-destructured route and configuration constants across TypeScript files and improved inter-service call linking.

---

## [1.25.0] - 2026-10-06

### Changed
- **Modular Engine Manager in VS Code Extension**:
  - Refactored engine discovery, version probing, and binary lifecycle management into modular components and removed platform-specific workarounds.

---

## [1.24.0] - 2026-10-05

### Added
- **Cached Engine Resolution & Collapsible Tree Hierarchy**:
  - Cached resolved CLI binary paths in the VS Code extension, improved engine version probing over `stderr`, and defaulted sidebar tree nodes to collapsed state for faster navigation.

---

## [1.21.0] - 2026-10-04

### Fixed
- **NestJS Destructured Route Prefixes & Controller Decorators**:
  - Resolved controller route prefixes imported via nested object destructuring and standardized CI test fixtures.

---

## [1.20.0] - 2026-10-03

### Added
- **Project-Scoped Endpoint IDs & Compact MCP Schemas**:
  - Scoped `EndpointNode` identifiers by project, applied global route prefixes consistently, filtered configuration placeholder topics, and compacted MCP tool descriptions to reduce token overhead.

---

## [1.19.0] - 2026-10-02

### Added
- **Typed Cypher Queries & LINQ Provider (`GraphContext`)**:
  - Added strongly-typed Cypher query execution via `GraphContext` and `CypherQueryable<T>`, translating C# LINQ expressions into OpenCypher ASTs.
- **Intelligent Endpoint Scoring Engine**:
  - Added score-based resolution for ambiguous cross-service endpoints and domain routing.

---

## [1.18.0] - 2026-10-01

### Added
- **Static Test Reachability Coverage (`ce coverage` & `get_test_coverage`)**:
  - Analyzes static test reachability across AST symbols (`Function`, `Type`, `Member`) with `--threshold <percent>` CI gating.
- **Test Impact Analysis (`ce test` & `get_affected_tests`)**:
  - Maps `git diff` hunks to affected AST symbols and traverses reverse reachability via bounded BFS to identify impacted test methods and generate runner commands (`.NET`, `pytest`, `go test`, `npm test`, `mvn test`).
  - Smart test grouping automatically collapses runner commands to the class level when all tests in a class are impacted and filters out fixture lifecycle methods (`SetUp`, `TearDown`).
- **MCP Client Auto-Configuration (`ce mcp configure`)**:
  - Automatically registers CodeExplorer MCP server in Claude Desktop, Cursor, Antigravity, Cline, Roo Code, and Windsurf.

### Fixed
- **Database Reconciliation & Schema Isolation**:
  - Prevented generic database engine names (`PostgreSQL`, `Redis`, `TypeORM`, `Prisma`) from being claimed as project-specific aliases across services.

---

## [1.17.0] - 2026-10-01

### Added
- **Config-Driven Enterprise Domain Modeling & Pluggable LLM Providers**:
  - Canonicalized macro-domains to enterprise DDD problem spaces, eliminated service/table domain fragmentation, and added pluggable LLM provider configuration.

---

## [1.16.0] - 2026-09-30

### Added
- **On-Demand Engine Downloader & Smart Version Probing**:
  - The VS Code extension automatically downloads, extracts, and updates the native CodeExplorer CLI binary (`win-x64`, `win-arm64`, `linux-x64`, `linux-arm64`, `osx-x64`, `osx-arm64`) from GitHub Releases.
  - Added `CodeExplorer: Check & Update Engine` (`codeExplorer.updateEngine`) and `CodeExplorer: What's New` (`codeExplorer.whatsNew`) commands.

### Changed
- **Lightweight Universal VSIX**:
  - Reduced VS Code extension package size from ~130 MB down to under 3 MB, with synchronized versioning across CLI, NuGet, and VS Code Marketplace.

---

## [1.15.0] - 2026-09-30

### Added
- **Pluggable Component Parsers & Multi-Role Layer Classification**:
  - Decoupled architectural layer classification into extensible component parsers assigning primary and secondary roles.
  - Added last-updated timestamp to `ce status` and updated worker node palette to fuchsia for high visual contrast.

---

## [1.14.0] - 2026-09-30

### Added
- **100k-Node Synthetic Benchmark & Parser Audit Suite**:
  - Validated SQLite graph query throughput, BFS traversals, and indexing SLAs at 100k-node enterprise scale, and optimized recursive CTE index usage.

---

## [1.13.0] - 2026-09-30

### Added
- **Incremental Indexing & File Watcher Mode**:
  - Added SHA-256 content hashing and AST diffing to re-index only modified files, plus a background file watcher performing sub-second delta updates in SQLite.

---

## [1.11.0] - 2026-09-29

### Added
- **Docked Studio HUD & Avoid-Inner Edge Routing**:
  - Added two-tier control bar with font size slider, curve deflection routing around inner nodes, and dashed styling for transitive dependencies.

---

## [1.10.0] - 2026-09-28

### Added
- **AI Intent Distillation & Bounded Context Map**:
  - Integrated small language model (SLM) two-stage architectural intent distillation, Bounded Context mapping, and `distill_architectural_intents` / `get_bounded_context_map` MCP tools.

---

## [1.9.0] - 2026-09-27

### Added
- **Code-Intent-Distill Analyzer & Data-Flow Constant Resolution**:
  - Added post-indexing capability extraction and compile-time constant evaluation for dynamic route patterns and messaging topics.

---

## [1.7.0] - 2026-09-24

### Added
- **ArchitectureViewEngine & 5-Layer Ontology Schema**:
  - Centralized domain modeling and graph projection engine over the 5-layer ontology schema.

---

## [1.5.0] - 2026-09-23

### Added
- **First-Class Semantic Entities & ColdFusion Parser**:
  - Promoted `Service`, `App`, and `Library` to first-class graph entities, added CFML/CFC/CFScript parser support, and added interactive Undo/Redo in the webview.

---

## [1.4.0] - 2026-09-21

### Added
- **VS Code Extension Launch & Frontend/RPC Parsers**:
  - Initial release of the CodeExplorer VS Code extension with DAG topological ranking, workspace rescan commands, and parsers for Angular HttpClient, OIDC, Refit, SignalR, and GraphQL clients.

---

## [1.3.0] - 2026-09-16

### Added
- **Distributed Actors & CQRS Event Sagas**:
  - Added support for Microsoft Orleans virtual actor grains, MongoDB collections, MediatR pipelines, and cross-service event publishing/subscribing.

---

## [1.2.0] - 2026-09-15

### Added
- **API Contract Extraction & Gateway Tracing**:
  - Automatic request/response DTO schema extraction and ingress-to-egress tracing through API gateways.

---

## [1.1.0] - 2026-09-15

### Added
- **Unified MCP Server & C4/Mermaid Diagram Export**:
  - Full MCP server tool suite (`get_architecture_map`, `find_symbol`, `get_call_chain`, `inspect_data_lineage`) and `ce export` command.

---

## [1.0.0] - 2026-09-15

### Added
- **Initial Release of CodeExplorer (`ce`)**:
  - Single-file cross-platform native CLI and `.NET` Global Tool (`codeexplorer.cli`), embedded SQLite graph engine with OpenCypher-to-SQL transpiler, and Tree-sitter AST parsers for C#, TypeScript/JavaScript, Python, Go, Java, and SQL.
