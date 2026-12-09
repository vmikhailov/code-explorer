# CodeExplorer Feature Parity Checklist: C# v1 (`code-explorer-cs`) vs Rust v2 (`v2.0.0`)

Сводный чеклист по фактическому состоянию кода (`code-explorer-cs` vs `code-explorer` v2, актуализировано по результатам 4-этапной дифференциальной проверки на `D:\Work\ce-repos-archive`).

> **Актуальный статус:**
> - **Подключено и закрыто до функционального паритета с `ce1`:**
>   - Полный движок **`ce-semantics`** подключён к `ce-indexer-v2` через строго типизированный [`ce-semantics/src/typed_bridge.rs`](../cli/crates/indexing/ce-semantics/src/typed_bridge.rs) + [`ce-indexer-v2/src/ce_bridge.rs`](../cli/crates/indexing/ce-indexer-v2/src/ce_bridge.rs): все **21 платформенный бандл**, полный `ExtensionRegistry::apply` (`base_type_rules`, `entity_set_rules`, `decorator_rules`, `method_convention_rules`, call-правила по `imports + project_packages`), все **UAST-хуки** (`dotnet` Razor/XAML/Bicep/F#/VB, `infra` Docker/K8s/Terraform/CloudFormation/Ansible/CI/OpenAPI/Nix/Rego/Starlark, `common` Proto/GraphQL/Thrift/Prisma/Shell/Make, `js` SFC/Vue/Svelte/Astro, `jvm` views/Android/Kotlin/Groovy/Scala/Clojure) и все **3 конфиг-парсера** (`appsettings*.json`, `web.config`, `wrangler.*`, `application*.yml`, `bootstrap*.yml`, `persistence.xml`, `web.xml`).
>   - **Layer 2 & Layer 5:** `packages.config`, раскрытие `$(SolutionDir)`/`$(MSBuildThisFileDirectory)`, фильтрация мета-манифестов без исходников, 2-проходный `symbol_resolution.rs` (приоритет импортированных файлов, иерархия наследования/интерфейсов, cross-project перегрузки методов), `TableOwnershipEnricher` (`OWNS`) + консолидация `Database -[:CONTAINS]-> Table`, `Topic -[:TRIGGERS]-> subscriber` и `HostedIn` для `Container`/`CloudService`.
>   - **CLI & надёжность:** добавлены `ce coverage` (с `--threshold`) и `ce domain <list|add|remove|assign|unassign>`, убраны 22 дублирующих зависимости `ce-parser-*` из `ce-http-server`, добавлен fallback на **SQLite Online Backup API** в `ce-storage/src/writer_v2.rs` против Windows `os error 32`.
>   - **SIG Gates:** **11/11 PASS (`Failed: 0`)** на живом `.codeexplorer/graph.db` (закрыты `SIG-RS-B-001`, `SIG-RS-C-002`, `SIG-RS-C-003`).
> - **Осталось за рамками базового паритета / на дошлифовку:** форматная сверка Stage 4 (`same-db` YAML/Mermaid-форматирование в `ce-analysis`), а `CodeIntent` осознанно вынесен в отдельный трек переработки с нуля.

---

## Сводная матрица готовности

| Подсистема | C# v1 (`code-explorer-cs`) | Rust v2 (`code-explorer`) | Статус |
| --- | --- | --- | --- |
| **Онтология (`NodeKind` / `RelationshipKind`)** | `55` / `82` | `58` / `84` (+`Container`, `Document`, `Pipeline`, `Documents`, `Renders`) | **100%+** |
| **Парсеры (архитектура & покрытие)** | 15 `.csproj`, 81.3K LOC (UAST только на 6 языках) | 22 крейта, 53.3K LOC (100% pure UAST, `0` `std::fs`, `0` `.kind()`) | **Stage 1: 88/93 EXACT (94.6%)** |
| **Библиотечная семантика (`Libraries/` + hooks + configs)** | 328 файлов (7 языков) + `Components/` + конфиги | 87 файлов в `ce-semantics`, **21/21 бандл + все хуки + все конфиги + `ExtensionRegistry::apply` + `NestedSqlParser` подключены; 7/7 языков — 0 недостающих паттернов библиотек** | **100% паттернов (7/7 языков)** |
| **Пайплайн L1–L5** | 67 файлов `Layers/` (`L1..L5`) | 14 пассов + `layer1/2/3_4` + `typed_bridge` + `ce_bridge` | **~90%** (`GitSettings`, `ProjectRole`, `OWNS`, `TRIGGERS`, `HOSTED_IN`, иерархия/перегрузки, `inc_noop_ok 6/6`) |
| **Built-in SIG Gates (`starter_gates`)** | `62` SIG ID (`55` общих + `7` self-hosting C# v1) | `58` SIG ID (`55` общих + `3` новых; self-hosting в `.codeexplorer/gates/SIG-RS-*` — **11/11 PASS**) | **100% пользовательских** (`55/55`) |
| **CLI команды** | `35` verbs (вкл. скрытые alias) | `34` commands + `2` alias (`coverage`, `domain`, `domains`, `ingest`, +`blueprint`) | **100% команд** |
| **MCP tools (`ce mcp`)** | `17` tools | `18` tools (+`manage_service_blueprint`) | **100%+** |
| **HTTP REST & WebSocket (`ce serve`)** | `26` HTTP routes / `22` WS cmds | `31` `/api/*` routes / все `22` WS cmds (`ParserRegistry` инъецируется из `ce-cli`) | **100%+** |
| **CodeIntent / Local AI (`ce intent`/`model`)** | `NativeIntentPredictor` + `OpenAI` + worker | Не работает; заглушка Leiden + no-op `model` | **Вне scope parity (полная переделка с нуля)** |
| **Service Blueprint (`ce-blueprint`)** | Нет | 4-stage `Extract -> Rearchitect -> Dump -> Follow` (CLI + MCP) | **v2-only (готово)** |

---

## P0 — Критические блокеры паритета (закрыты)

### 1. Подключение `ce-semantics` к `ce-indexer-v2` (типизированно, без `serde_json::Value`)
Полная интеграция выполнена: [`ce-semantics/src/typed_bridge.rs`](../cli/crates/indexing/ce-semantics/src/typed_bridge.rs) + [`ce-indexer-v2/src/ce_bridge.rs`](../cli/crates/indexing/ce-indexer-v2/src/ce_bridge.rs) подключают все 21 платформенный бандл, полный `ExtensionRegistry::apply`, все платформенные UAST-хуки и конфиг-парсеры (`json`/`xml`/`yaml`/`toml`), а `main.rs`, `blueprint_cmd.rs`, `dispatcher.rs` и `mutations.rs` вызывают `SemanticsRegistry::with_all_platforms()`.

- [x] Перевести правила `ce-semantics` на типизированные `ce_ontology::NodeData` / `EdgeData` через `typed_bridge.rs` + `ce_bridge.rs` (без `serde_json::Value` в `ce-indexer-v2`).
- [x] Зарегистрировать все 21 платформенный бандл `ce-semantics` в `ce-indexer-v2` (`SemanticsRegistry::with_all_platforms()`).
- [x] Подключить `configs.rs` (`appsettings*.json`, `web.config`, `app.config`, `application*.yml`, `bootstrap*.yml`, `persistence.xml`, `web.xml`, `wrangler.*`) и все платформенные `hooks.rs` (вкл. Razor `RENDERS`, XAML, Bicep, Docker, K8s, CI, OpenAPI, Vue/Svelte/Astro, JSP, Android).
- [x] Подключить [`ce-semantics/src/infra/terraform.rs`](../cli/crates/indexing/ce-semantics/src/infra/terraform.rs) (Terraform ресурсы, модули, `CloudResource`).
- [x] Подключить [`ce-semantics/src/sql/`](../cli/crates/indexing/ce-semantics/src/sql/) (`NestedSqlParser` — извлечение `Table`/`Procedure`/`Query` из SQL-литералов подключено в `ce-indexer-v2/src/semantics.rs`).
- [x] Удалить временные fallback-таблицы из `ce-indexer-v2/src/semantics.rs` (и вынести `detect_db_engine_from_conn_str`, `classify_field_sensitivity`, `LanguageSemanticProfile::EMPTY` и `DEFAULT_IGNORE_DIRS` в `ce-semantics/src/typed_bridge.rs`).

### 2. Сверка полноты `Libraries/` (328 файлов в C# v1 vs каталоги `ce-semantics`)
Автоматический аудит `SupportedPatterns` по всем 7 языкам (`code-explorer-cs` vs `ce-semantics`) — **0 недостающих библиотек**:
- [x] **C# / .NET** (`56` файлов в `Parsers.CSharp/Libraries` vs `ce-semantics/src/dotnet/`): `0` пропусков (полное покрытие).
- [x] **TypeScript / JS** (`78` файлов в `Parsers.TypeScript/Libraries` vs `ce-semantics/src/js/`): добавлены 10 недостающих расширений в [`js/libraries/catalog_3.rs`](../cli/crates/indexing/ce-semantics/src/js/libraries/catalog_3.rs) (`ai-sdk-ts`, `nestjs-cqrs`, `trpc`, `pothos-graphql`, `temporal-ts`, `angular-core`, `remix-react-router`, `effect-ts`, `vscode-ext`, `js-test-build`) — `0` пропусков.
- [x] **Go** (`53` файла vs `ce-semantics/src/go/`): добавлены 3 расширения в [`go/libraries/catalog_2.rs`](../cli/crates/indexing/ce-semantics/src/go/libraries/catalog_2.rs) (`go-kit-kratos`, `otel-prometheus-go`, `go-test`) — `0` пропусков.
- [x] **Java + Kotlin** (`54 + 22 = 76` файлов vs `ce-semantics/src/jvm/`): добавлен `spring-cloud-gateway` в [`jvm/libraries/java_catalog_3.rs`](../cli/crates/indexing/ce-semantics/src/jvm/libraries/java_catalog_3.rs) — `0` пропусков по Java и Kotlin.
- [x] **Python** (`46` файлов vs `ce-semantics/src/python/`): добавлены `di-container-python` и `python-test` в [`python/libraries/catalog_2.rs`](../cli/crates/indexing/ce-semantics/src/python/libraries/catalog_2.rs) (FastAPI/Litestar/Flask/Django-Ninja маршруты покрываются в [`python/hooks.rs`](../cli/crates/indexing/ce-semantics/src/python/hooks.rs)) — `0` пропусков.
- [x] **Rust** (`19` файлов vs `ce-semantics/src/rust/`): `0` пропусков.
- [x] **PHP** (`ce-semantics/src/php/libraries.rs` + `hooks.rs`): добавлены `slim-router`, `doctrine-orm-dbal`, `symfony-http-messenger` и `php-test` (дополнительно к Laravel, Symfony `#[Route]`, WordPress, PDO/mysqli, Guzzle, Predis/PhpRedis).
- [x] **Component classifiers (`Components/`):** классификация ролей (`Service`, `Library`, `CliTool`, `TestSuite`, `WebApp`) реализована графо-топологически в [`passes/attribution.rs`](../cli/crates/indexing/ce-indexer-v2/src/passes/attribution.rs) без хардкода пакетов в ядре.

---

## P1 — Глубина пайплайна L1–L5 (`ce-indexer-v2`)

В C# v1 слой индексации содержит `62` файла (`L1:3, L2:6, L3:11, L4:3, L5:39`); в `ce-indexer-v2` сейчас 14 компактных пассов (`1,633 LOC` суммарно).

### Layer 1–2 (топология и проекты)
- [x] **`GitSettings` и `UsesGit`:** извлечение `.git/HEAD` и `.git/config` в [`discovery.rs`](../cli/crates/indexing/ce-indexer-v2/src/discovery.rs), создание `ws:git` в [`layer1.rs`](../cli/crates/indexing/ce-indexer-v2/src/pipeline/layer1.rs) и рёбер `UsesGit` в [`attribution.rs`](../cli/crates/indexing/ce-indexer-v2/src/passes/attribution.rs) (`1/1` на всех проверенных репо).
- [x] **Scoped `ignore_dirs()` в [`discovery.rs`](../cli/crates/indexing/ce-indexer-v2/src/discovery.rs):** исключения применяются строго к поддеревьям с совпавшим манифестом (устранена потеря 662 файлов в JS/TS монорепах `packages/*`).
- [x] **`.NET` `<Reference Include="...">`, многострочные `<PackageReference>`, `packages.config` и `$(SolutionDir)`:** поддержаны в [`csproj.rs`](../cli/crates/parsers/dotnet/src/projects/csproj.rs) и [`project_resolver.rs`](../cli/crates/indexing/ce-indexer-v2/src/project_resolver.rs).
- [x] **`SourcelessManifestDetector`:** мета-манифесты без исходников не получают ложную роль `Library` в [`attribution.rs`](../cli/crates/indexing/ce-indexer-v2/src/passes/attribution.rs).
- [x] **Дедупликация `Package` vs локальный `Project`:** в [`project_resolver.rs`](../cli/crates/indexing/ce-indexer-v2/src/project_resolver.rs) зависимости на локальные проекты больше не дублируются узлами `Package`.

### Layer 3 (синтаксис и сигналы)
- [x] **Внешние вызовы и импорты в графе (для SIG):** добавлены декларативные [`ApiCapabilityRule`](../cli/crates/indexing/ce-semantics/src/semantics.rs) в `ce-semantics` (`ApiInUse` + `CALLS` для `fs::read_to_string`, `File::open`, `node.kind()`, `first_child_of_kind` и др. — на живом скане `code-explorer` фиксируются **14 `ApiInUse`-узлов**, `SIG-RS-B-004` и `SIG-RS-C-001` реально срабатывают на нарушениях и проверены e2e-тестом [`sig_external_calls.rs`](../cli/crates/apps/ce-cli/tests/sig_external_calls.rs)) и внешние импорты `File -[:DEPENDS_ON]-> Package` в [`symbol_resolution.rs`](../cli/crates/indexing/ce-indexer-v2/src/passes/symbol_resolution.rs) (**314 рёбер** на `code-explorer`).
- [ ] **Константы и декодирование значений:** опциональная сверка `passes/constants.rs` с C# `AstValueResolver.Decoding` / `AstTemplateResolver` / `RouteDictionaryRegistry`.
- [ ] **Файловые сигналы (`Layer3FileSignalEnricher`):** опционально `InternalsVisibleTo` (friend assemblies) через UAST.
- [x] **Относительные импорты и C/C++ `#include` resolver:** реализовано разрешение `./`/`../`, индексных файлов (`index`/`mod`/`__init__`) и суффикс-матчинг `#include "dir/header.h"` по наибольшему общему префиксу пути в [`symbol_resolution.rs`](../cli/crates/indexing/ce-indexer-v2/src/passes/symbol_resolution.rs) (проверено e2e-тестом).
- [ ] **Lambda & visibility scopes:** опциональная сверка `Layer3LambdaScopeEnricher`, `Layer3ScopeVisibilityPass`.

### Layer 4–5 (глобальный резолв и пост-индекс)
- [x] **Консолидация БД (`PostIndexAnalyzer.DatabaseConsolidation`):** в [`passes/databases.rs`](../cli/crates/indexing/ce-indexer-v2/src/passes/databases.rs) добавлены `DbContext -> Database` (без дублирования конфиг-БД) и `Database -[:CONTAINS]-> Table`.
- [x] **Владение таблицами (`TableOwnershipEnricher`):** добавлены рёбра `Project -[:OWNS]-> Table` в [`passes/databases.rs`](../cli/crates/indexing/ce-indexer-v2/src/passes/databases.rs).
- [x] **Топология хостинга и сервисов (`HostBoundaries`):** в [`passes/jobs_policies.rs`](../cli/crates/indexing/ce-indexer-v2/src/passes/jobs_policies.rs) и `ce-semantics` хуках связаны `Container`/`CloudService` (`HostedIn`) и `CloudResource` (`DependsOn`).
- [x] **Триггеры (`Layer5TriggersResolver`):** добавлены `Job -[:TRIGGERS]-> Function` и `Topic -[:TRIGGERS]-> subscriber` в [`passes/jobs_policies.rs`](../cli/crates/indexing/ce-indexer-v2/src/passes/jobs_policies.rs).
- [x] **Резолв символов (`symbol_resolution.rs`):** 2-проходный резолв с приоритетом импортированных файлов, обход иерархии наследования/интерфейсов (`InheritsFrom`/`Implements`), нормализация дженериков/nullable и поддержка cross-project перегрузок методов.
- [ ] **Messaging / CQRS:** допроверить на Stage 3 `passes/cqrs.rs` на реальных MassTransit/MediatR/Kafka репо.
- [ ] **Прунинг шума (`OntologyPruner`):** при необходимости по результатам Stage 3 diff.
- [x] **Нормализация рёбер и метрики (`Layer5ComplexityPropagator`):** цикл-безопасная пропагация `caller_loop_depth` / `effective_loop_depth` в [`passes/complexity.rs`](../cli/crates/indexing/ce-indexer-v2/src/passes/complexity.rs).
- [x] **Инкрементальный `SemanticGraphDiffer`:** `inc_noop_ok = True` (6/6) + `incremental_equiv` тест зелёный.

---

## P2 — CLI, Built-in SIG Gates и качество кода

### CLI-команды (100% команд портировано)
- [x] `ce coverage` (`--project`, `--path`, `--status`, `--limit`, `--uncovered-only`, `--covered-only`, `--threshold`, `--format` в [`cli.rs`](../cli/crates/apps/ce-cli/src/cli.rs) / [`commands_extended.rs`](../cli/crates/apps/ce-cli/src/commands_extended.rs)).
- [x] `ce domain <list|add|remove|assign|unassign>` (управление `.codeexplorer/domains.json` и `--reassign`, переиспользует `ce-http-server::mutations`).
- [x] `ce domains` (compatibility alias на `clusters` в [`cli.rs`](../cli/crates/apps/ce-cli/src/cli.rs)).
- [x] `ce ingest` (compatibility alias на `scan` в [`cli.rs`](../cli/crates/apps/ce-cli/src/cli.rs)).
- [x] Паритет редких флагов существующих команд: `ce query` (`-q/--query`, `-f/--file`, `-n/--name`, `-l/--list`, `--show`, `-p/--param`, `--limit`, `--format yaml|json|csv|tsv`), `ce test` (позиционный `impact|coverage|<file>`, `--files`, `--symbols`, `--git`, `--git-base`, `--max-depth`, `--uncovered-only`/`--covered-only`/`--threshold`, `-f/--format`), `ce gate check` (`-s/--scope`, `--dimension`, `--file`, `--symbol`, `--target`, `-o/--offset`, `--all`); исправлен debug stack overflow в `clap` через вынос `QueryArgs`/`TestArgs`/`GateCheckArgs` в `Box`.

### Встроенные SIG-гейты ([`starter_gates.yaml`](../cli/crates/analysis/ce-gates/src/starter_gates.yaml): 58 пользовательских гейтов)
- [x] Все **55** переносимых встроенных гейтов из C# v1 портированы (+`3` новых Rust-гейта: `SIG-M-R-002`, `SIG-P-B-006`, `SIG-S-R-001`).
- **Осознанно не добавляются в публичный `ce gate init` (`starter_gates.yaml`):** 7 внутренних self-hosting C# v1 гейтов самого `CodeExplorer` (`SIG-P-B-007`, `SIG-P-B-008`, `SIG-P-B-009`, `SIG-P-B-011`, `SIG-P-B-013`, `SIG-P-B-014`, `SIG-S-B-002` — содержали хардкод `CodeExplorer.Parsers.*`, `Layer2_Boundaries`, `Layer5_Global`, `FileStreamReader` и заменены в v2 на `.codeexplorer/gates/SIG-RS-*`).

### Собственные SIG-гейты репозитория (**11/11 PASS, `Failed: 0`**)
- [x] **`SIG-RS-B-001` (0):** убран прямой `rusqlite` из [`ce-cli/Cargo.toml`](../cli/crates/apps/ce-cli/Cargo.toml) ([`ce_diff.rs`](../cli/crates/apps/ce-cli/src/bin/ce_diff.rs) переведён на `ce_storage::GraphStore`).
- [x] **`SIG-RS-C-002` (0):** вынесены классификаторы `detect_db_engine_from_conn_str`, `classify_config_kv_entry`, `classify_param_nature_generic` и `classify_field_sensitivity` в [`ce-semantics/src/typed_bridge.rs`](../cli/crates/indexing/ce-semantics/src/typed_bridge.rs).
- [x] **`SIG-RS-C-003` (0):** вынесены `LanguageSemanticProfile::EMPTY`, `DEFAULT_IGNORE_DIRS` и 4 таблицы линейных сканов `ce-uast/src/enricher/scopes.rs` в `ScopeAnalysisProfile` + `ce_semantics::typed_bridge::default_vocab`.
- [ ] Опционально: добавить расширенные v2-гейты (`SIG-RS-B-009`..`015`, `Q-001`..`003`).

### Техническая гигиена и Windows-надёжность
- [x] **Windows atomic swap (`os error 32`):** в [`ce-storage/src/writer_v2.rs`](../cli/crates/core/ce-storage/src/writer_v2.rs) добавлен автоматический fallback на **SQLite Online Backup API** (проверено юнит-тестом и живым `ce scan . --clear -o .codeexplorer\graph.db` при открытом handle IDE).
- [x] **Убрать дублирование 22 парсеров в `ce-http-server`:** все 22 зависимости `ce-parser-*` удалены из [`ce-http-server/Cargo.toml`](../cli/crates/apps/ce-http-server/Cargo.toml), `Arc<ParserRegistry>` инъецируется через `ServerContext.parsers` из `ce-cli`.
- [x] **Убрать вызов `seed_test_sql` из прод-кода:** в [`dx_commands.rs`](../cli/crates/apps/ce-cli/src/dx_commands.rs#L441-L448) `rw.seed_test_sql(...)` заменён на типизированные методы `ce-storage` (`reset_intent_errors()`, `clear_intents()`).

---

## P3 — Верификация и отдельные треки (вне v1 parity)

- **CodeIntent (`ce-intent`, `ce intent`, `ce model`) — ИСКЛЮЧЁН из v1 parity:**
  - Текущая реализация не работает и не портируется из C# v1 (`NativeIntentPredictor` / `OpenAiIntentPredictor` / `ModelManager` / `IntentProcessManager`).
  - Подсистема `CodeIntent` будет **полностью спроектирована и переписана с нуля** отдельным треком. *(При чистке убрать `seed_test_sql` из [`dx_commands.rs`](../cli/crates/apps/ce-cli/src/dx_commands.rs#L441-L448).)*
- [ ] **Анализ и проекции (`CodeExplorer.Analysis`):** проверить на Этапе 4 паритет всех views (`overview`, `c1`, `c2`, `c3`, `layers`, `domain`, `bounded-context`, `services`, `database`, `project-map`, `class-map`), batch edge evidence и `IdentifierVectorEncoder` (hybrid search ranking).
- [x] **Дифференциальная верификация (4 этапа `scripts/parity/`):**
  - [x] Этап 1 — [`stage1_uast_parity.py`](../scripts/parity/stage1_uast_parity.py): **88/93 EXACT (94.6%)** на 6 UAST-языках (`java 19/19`, `go 6/6`, `python 16/17`, `csharp 28/30`, `typescript 10/11`, `rust 9/10`; возвращена консистентность `MemberDecl[Field]` в C# UAST с распаковкой `VariableDeclaration` в [`extract.rs`](../cli/crates/indexing/ce-indexer-v2/src/extract.rs)).
  - [x] Этап 2 — [`stage2_graph_l3_parity.py`](../scripts/parity/stage2_graph_l3_parity.py): **`PROP = 0`** на всех 6 языках (`cs-lazycache -N=31`, `java-resilience4j-demo -N=18`, `rs-bb8 -N=17`, `go-httprouter -N=13`, `py-backoff -N=38`); основные `+N` — `Parameter`/`CallArgument`/`CallLiteral` (v2 Full эмитит на L3 vs v1 colored-only на L5).
  - [x] Этап 3 — [`stage3_graph_l5_parity.py`](../scripts/parity/stage3_graph_l5_parity.py) (`--check-incremental`): **`PROP = 0`** на всех 6 языках, `inc_noop_ok = True` (6/6), починен формат `Endpoint` (`GET:/route`) в [`ce_bridge.rs`](../cli/crates/indexing/ce-indexer-v2/src/ce_bridge.rs) (`java-resilience4j-demo -N`: `71 -> 29`), совпали `GitSettings` (`1/1`), `Service/CliTool/Library` на `cs-lazycache`, `Endpoint` на `java-resilience4j-demo` (`42/42`), `Function` на `rs-bb8` (`176/176`), `Type` на `ts-sequelize` (`1181/1181`).
  - [x] Этап 4 — [`stage4_mcp_cli_parity.py`](../scripts/parity/stage4_mcp_cli_parity.py) (`--mode same-db` на `cs-lazycache`): все 18 MCP и 14 CLI кейсов возвращают полные данные, `cli:query` = `EXACT 467/467`; `ce2` CLI совпадает с `ce2` MCP байт-в-байт по `map` (`1812`/`1257`), `callers` (`674`), `impact` (`9222`), `lineage` (`268`), `test` (`2364`), `clusters` (`753`), а `get_task_context` возвращает полный контекст (`18266`/`23378`). Оставшиеся diff на Stage 4 — чисто форматные различия YAML/JSON/Mermaid-сериализации между `ce1` и `ce2`.
  - [ ] При необходимости добавить исключения `!/scripts/parity/**` и `!/scripts/*.py` в [`.gitignore`](../.gitignore#L45) (сейчас `/scripts/*` всё игнорирует).

---

## Что в Rust v2 уже **лучше** C# v1 (сохранить и не откатить)
- [x] **100% pure-UAST парсеры** (22 изолированных крейта, `0` `std::fs`, `0` `.kind()`, `0` прямого создания графа) — 45+ языков вместо ~15.
- [x] **Расширенная онтология:** `+3 NodeKind` (`Container`, `Document`, `Pipeline`), `+2 RelationshipKind` (`Documents`, `Renders`).
- [x] **Строгая типизация `NodeData` / `EdgeData`** и `NodeIdx(u32)` арена в `ce-indexer-v2`.
- [x] **Транзитивная изоляция кросс-проектных вызовов** в `symbol_resolution.rs` (нет ложных `DEPENDS_ON`).
- [x] **Единый `strip_utf8_bom`** во всех построчных парсерах и манифестах.
- [x] **Встроенный `ce-blueprint`** (CLI `ce blueprint` + MCP `manage_service_blueprint`).
- [x] **Standalone native binaries** без .NET runtime.
