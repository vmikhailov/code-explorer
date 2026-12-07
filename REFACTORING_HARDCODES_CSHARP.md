# C# Hardcode Elimination & Rust-Parity Refactoring Guide (`code-explorer`)

This guide mirrors `code-explorer-rs` (`REFACTORING_CHECKLIST_V2.md` / `REFACTORING_CHECKLIST_V3.md`) so the C# engine maintains **100% architectural and behavioral parity** with the Rust rewrite.

Every item below is directly tracked by the new graph metrics (`string_literal_count` on `Function` & `Member`, `string_match_arms` on `Function`) and enforced by **`SIG-M-I-007`** (`.codeexplorer/gates/architectural/sig-m-i-007-no-hardcoded-string-tables-in-core.yaml`).

---

## 1. Decompose `PlatformParameterCatalog.MethodRegistry` (131 literals)
- **File:** `cli/src/Core/CodeExplorer.Core/Semantics/PlatformParameterCatalog.cs:42`
- **Problem:** Single flat 131-entry table mixing .NET, JS/TS, Python, Go, Java, and PHP sinks. Matched case-insensitively across all languages, causing cross-language false positives (`text()`, `raw()`, `spawn()`, `GetAsync()` on cache keys).
- **Fix:**
  1. Move language-specific sink signatures onto each language's `IParser` / `DeclarativeExtension` registry (or build per-language O(1) `FrozenDictionary<(string, int), ParameterNature>`).
  2. Keep only `ParameterNature` and genuinely language-agnostic `UnambiguousObjectPropertyRoles` (`sql`, `url`, `uri`) in `CodeExplorer.Core`.

---

## 2. Refactor `CallSemanticClassifier` (146 literals in `Classify`, 37 in `FormattingMethodNames`)
- **File:** `cli/src/Core/CodeExplorer.Core/Analysis/Layers/Layer4_Semantic/Sql/CallSemanticClassifier.cs:86,114`
- **Problem:** Hardcodes JS/Jest, C#/ASP.NET, and Go/Java callee names directly inside `CodeExplorer.Core` and uses broad substring checks.
- **Fix:**
  1. Replace raw string role returns with a typed `CallLiteralRole` enum.
  2. Delegate language/framework-specific callee classification to `IParser` implementations.
  3. Use token/word-boundary matching (so `"login"`, `"catalog"`, `"dialog"` never match `"log"`).

---

## 3. Clean Up `Layer3ScopeTreeEnricher` Language Leaks
- **File:** `cli/src/Core/CodeExplorer.Indexing/Analysis/Layers/Layer3_Syntactic/Layer3ScopeTreeEnricher.cs:35-55`
- **Problem:** Hardcodes JS/C# iteration methods (`FunctionalIterationMethods`: `forEach`, `map`, `Select`, `Where`, `All`, `Any`), spawn methods (`ConcurrentSpawnMethods`), and fixed single-language scope display names (`ScopeNameUsing`, `ScopeNameGoroutine`).
- **Fix:**
  1. Move `FunctionalIterationMethods` / `ConcurrentSpawnMethods` / linear-scan method sets into per-language UAST profiles supplied by each `IParser`.
  2. Emit typed `ScopeKind` and let each language's syntax converter provide the native construct display name (`using`, `with`, `defer`, `tokio::spawn`, `goroutine`).

---

## 4. Remove Language Extension & Framework Tables from Core/Indexing/Analysis
- **Files & symbols (detected by `SIG-M-I-007`):**
  - `cli/src/Core/CodeExplorer.Analysis/Analysis/Services/WorkspaceDoctorService.cs:108,140` (`IgnoredNonCodeExtensions` = 126, `FrameworkHintKeywords` = 198)
  - `cli/src/Core/CodeExplorer.Core/Analysis/Layers/Layer1_Physical/WorkspaceFileFilter.cs:449` (`KnownVendoredJsLibraries` = 34)
  - `cli/src/Core/CodeExplorer.Indexing/Analysis/Layers/Layer2_Boundaries/SourcelessManifestDetector.cs:10` (`SourceCodeExtensions` = 34)
  - `cli/src/Core/CodeExplorer.Storage/Database/TestIntelligenceService.cs:1043` (`BuildRunnerCommands` = 117)
- **Fix:**
  1. Query registered `IParser` / `IProjectParser` instances for supported source extensions, vendored/generated skip rules, and test runner commands instead of maintaining duplicate static lists in `Core`/`Indexing`/`Analysis`/`Storage`.
  2. Persist `test_framework` on `Project` / `File` nodes during Layer 2/3 so `TestIntelligenceService` reads it from the graph.

---

## 5. Decouple Framework Lists from Layer 5 Global Enrichers
- **Files:**
  - `cli/src/Core/CodeExplorer.Indexing/Analysis/Layers/Layer5_Global/CacheLineageEnricher.cs`
  - `cli/src/Core/CodeExplorer.Indexing/Analysis/Layers/Layer5_Global/PolicyAuthorizationEnricher.cs`
  - `cli/src/Core/CodeExplorer.Indexing/Analysis/Layers/Layer5_Global/ScheduledJobEnricher.cs`
  - `cli/src/Core/CodeExplorer.Indexing/Analysis/Layers/Layer5_Global/Layer5GlobalAnalyzer.Messaging.cs:715`
- **Fix:** Express cache read/write/evict methods, auth attributes (`Authorize`, `PreAuthorize`, `Roles`), scheduled job attributes, and messaging broker patterns via per-language `DeclarativeExtension` metadata rather than hardcoded framework arrays in Layer 5.

---

## 6. Extract RFC 3986 URI Parser for `EndpointSemanticAnalyzer.CreateExternalServiceNode` (110 literals)
- **File:** `cli/src/Core/CodeExplorer.Indexing/Analysis/Layers/Layer4_Semantic/Analyzers/EndpointSemanticAnalyzer.cs:566`
- **Problem:** Ad-hoc string checks for URL schemes/hosts (`http:/`, `https://`), mixing node identity with per-call `http_method`/`url`/`line` properties.
- **Fix:** Extract a dedicated RFC 3986 `UriTargetParser` (matching Rust `ce-parsers-shared/src/uri.rs`) supporting authority URIs (`https://`, `grpc://`, `ws://`, `wss://`, `cf-binding://`, IPv6) and opaque URIs (`refit:/...`, `aws:s3`). Store `scheme`/`host`/`port` on `ExternalService` nodes and `http_method`/`url`/`line` strictly on `ServiceCall` edges.

---

## 7. Eliminate Legacy Duplicates
1. **`KnownDbEnginesAndNames` (40 literals duplicated):** exists identically in both `cli/src/Core/CodeExplorer.Core/Common/ResourceNamingHelper.cs:11` and `cli/src/Core/CodeExplorer.Indexing/Analysis/Layers/Layer5_Global/PostIndexAnalyzer.DatabaseConsolidation.cs:7` — unify to a single source of truth.
2. **`NestedSqlParser.ExtendedSqlKeywords` (129 literals):** `cli/src/Core/CodeExplorer.Core/Analysis/Layers/Layer4_Semantic/Sql/NestedSqlParser.cs:957` — consolidate with the multi-dialect `SqlTokenizer` introduced in `v1.109.5`.

---

## 8. Ratchet Reduction Workflow (`SIG-M-I-007`)
After completing each section above:
1. Build and run full tests:
   ```powershell
   dotnet build cli/CodeExplorer.slnx -c Release
   dotnet test cli/CodeExplorer.slnx -c Release --no-build -m:1
   ```
2. Rescan and shrink the baseline:
   ```powershell
   dotnet cli/.Build/bin_Release_AnyCPU_net10.0/CodeExplorer/ce.dll scan . --clear
   dotnet cli/.Build/bin_Release_AnyCPU_net10.0/CodeExplorer/ce.dll gate ratchet --update --gate SIG-M-I-007
   dotnet cli/.Build/bin_Release_AnyCPU_net10.0/CodeExplorer/ce.dll gate check
   ```
3. Verify `Failed: 0` across all architectural and platform gates.
