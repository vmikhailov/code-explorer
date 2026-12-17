# CodeExplorer Feature Parity Checklist: C# v1 (`code-explorer-cs`) vs Rust v2 (`v2.0.0`)

Сводный чеклист по фактическому состоянию кода (`code-explorer-cs` vs `code-explorer` v2, актуализировано по результатам 4-этапной дифференциальной проверки на `D:\Work\ce-repos-archive`).

> **Актуальный статус:**
> - **Подключено и закрыто до функционального паритета с `ce1` (Waves 1–4):**
>   - Полный движок **`ce-semantics`** подключён к `ce-indexer-v2` через строго типизированный [`ce-semantics/src/typed_bridge.rs`](../cli/crates/indexing/ce-semantics/src/typed_bridge.rs) + [`ce-indexer-v2/src/ce_bridge.rs`](../cli/crates/indexing/ce-indexer-v2/src/ce_bridge.rs): все **21 платформенный бандл**, полный `ExtensionRegistry::apply`, все **UAST-хуки** (вкл. `php`, `typescript`, `javascript`, `python`, `csharp`, `dotnet` Razor/XAML/Bicep/F#/VB, `infra` Docker/K8s/Terraform/CloudFormation/Ansible/CI/OpenAPI/Nix/Rego/Starlark, `common` Proto/GraphQL/Thrift/Prisma/Shell/Make, `js` Next.js App Router/SFC/Vue/Svelte/Astro, `jvm` views/Android/Kotlin/Groovy/Scala/Clojure) и все **конфиг-парсеры** (вкл. `package.json` `EntryPoint`s, `appsettings*.json`, `web.config`, `wrangler.*`, `application*.yml`, `bootstrap*.yml`, `persistence.xml`, `web.xml`, content-detected CloudFormation/OpenAPI/K8s/Ansible YAML).
>   - **Stage 1 UAST (18 репо / 315 файлов, `--no-cache`):** **276/315 EXACT (87.6%)**, **289/315 struct-exact (91.7%)**, **`0 only_ce1`** (`cs-lazycache 30/30`, `java-resilience4j-demo 19/19`, `java-netflix-dgs-examples 21/21`, `py-backoff 17/17`, `go-httprouter 6/6`, `rs-bb8 10/10` — все **100%**; `py-tenacity 13/19` и `py-pyjwt 16/25` с 0 `Literal`-диффами после фикса Python f-strings; `rs-tokio-tungstenite 10/11` и `rs-realworld-axum-sqlx 10/12` -> **33/33 Rust семантически exact**; на базовых 93 файлах — **92/93 EXACT / 93/93 семантически**).
>   - **Полный 45-языковой архивный прогон (`D:\Work\ce-repos-archive`, 45/45 языков PASS `ce2 scan`, `rc=0`):** устранён UTF-8 filename panic в `ce-parser-sdk/src/registry.rs` (`erlang/erl-cowboy` `rc=101 -> rc=0`, `7,140` функций), добавлены `package.json` `EntryPoint`s (`ts-sequelize 0 -> 31`, `ts-feathersjs 0 -> 78`, `ts-supertest 0 -> 1`), Next.js App Router (`prisma-papermark` `Endpoint 0 -> 295`, `Table 79`, `EntryPoint 4`), глубокие правила FastAPI (`response_model`/`status_code`/`Depends`) и ASP.NET/EF Core (`[Authorize]`/`MapGroup`/`ToTable`), PHP Doctrine/Symfony/API-Platform (`php-api-platform` `Table 27 -> 411`, `Endpoint 7 -> 134`, `*-bundle.js` шум убран: `Fn 46,013 -> 24,750`), SQL/dbt `CREATE TABLE` (`sql-chinook 26` чистых таблиц / `0` ложных, `sql-jaffle-shop 1 -> 6`), YAML-хуки CloudFormation (`cfn-widdix CloudResource 0 -> 1,039`), CI `Pipeline` (`ruby-sinatra 3`, `cfn-widdix 6`, `ts-sequelize 20`), OpenAPI (`bicep-todo-aca Endpoint 10 -> 34`), Ansible (`CR 13`, `Job 96`, `Fn 330`) и Lua assignment-style функции (`lua-lapis Fn 14 -> 493`).
>   - **Layer 2–5 & инкрементальный паритет:** `0` крэшей/ошибок, **`inc_noop_ok = True` (100%)**, **`0 PROP diffs`**; закрыты `constants.rs`, `cqrs.rs`, `InternalsVisibleTo`, `Visibility` + test isolation, lambda/loop scopes, SQL `CREATE TABLE`, отсев тестового HTTP-шума `ExternalService` и webpack/minified бандлов (`*.chunk.*`, `*-bundle.*`).
>   - **Stage 4, Analysis & VS Code HTTP/WS (`ce-http-server`):** все **11 архитектурных views** проверены в YAML + Mermaid, портирован 128-dim `IdentifierVectorEncoder` + FTS5 `ORDER BY rank`, проверены все **31 `/api/*` REST route и 22 WS-команды** (`Layer1..5`/`CALLS` в `/api/nodes`, multi-ID `node-evidence`, `ServiceContractDto` в `/api/contracts/{service}`, `thresholds`/`missingColumns`/параметризованный Cypher, `UPGRADE_SCHEMA` progress events, RFC 6455 fragmented frames).
>   - **Тесты & SIG Gates:** **`130/130` workspace lib tests + `63/63` integration tests (`ce-http-server`/`ce-cli`/`ce-indexer-v2`) PASS (0 warnings)**, **`11/11` SIG Gates PASS (`Failed: 0`, `52ms`)** на живом self-scan (`2.09s`, `171,499` nodes, `224,237` edges).
> - **Осталось за рамками базового паритета / на дошлифовку:** оставшиеся различия Stage 4 `same-db` — осознанно более богатые YAML/Mermaid-форматы v2. *(Примечание по скоупу: `CodeIntent` выделен в отдельный greenfield-трек вне v1 parity.)*

---

## Сводная матрица готовности

| Подсистема | C# v1 (`code-explorer-cs`) | Rust v2 (`code-explorer`) | Статус |
| --- | --- | --- | --- |
| **Онтология (`NodeKind` / `RelationshipKind`)** | `55` / `82` | `58` / `84` (+`Container`, `Document`, `Pipeline`, `Documents`, `Renders`) | **100%+** |
| **Парсеры (архитектура & покрытие)** | 15 `.csproj`, 81.3K LOC (UAST только на 6 языках) | 22 крейта, 53.3K LOC (100% pure UAST, `0` `std::fs`, `0` `.kind()`, **45/45 языков архива PASS**) | **Stage 1 (315 ф.): 276/315 EXACT (87.6%) / 289 struct-exact (91.7%), `0 only_ce1`** |
| **Библиотечная семантика (`Libraries/` + hooks + configs)** | 328 файлов (7 языков) + `Components/` + конфиги | 87 файлов в `ce-semantics`, **21/21 бандл + все live-хуки + все конфиги + `package.json` EntryPoints + Next.js/FastAPI/ASP.NET/EF Core/PHP Doctrine+Symfony/SQL+dbt/CFN/CI/OpenAPI/Ansible** | **100%+ (7/7 языков + Tier-2 IaC/SQL/PHP/Lua)** |
| **Пайплайн L1–L5** | 67 файлов `Layers/` (`L1..L5`) | 14 пассов + `layer1/2/3_4` + `typed_bridge` + `ce_bridge` | **~99%** (`130/130` lib + `63/63` integration tests, `inc_noop_ok 100%`, `0 PROP diffs`) |
| **Built-in SIG Gates (`starter_gates`)** | `62` SIG ID (`55` общих + `7` self-hosting C# v1) | `58` SIG ID (`55` общих + `3` новых; self-hosting в `.codeexplorer/gates/SIG-RS-*` — **11/11 PASS**) | **100% пользовательских** (`55/55`) |
| **CLI команды** | `35` verbs (вкл. скрытые alias) | `34` commands + `2` alias (`coverage`, `domain`, `domains`, `ingest`, +`blueprint`) | **100% команд** |
| **MCP tools (`ce mcp`)** | `17` tools | `19` tools (+`manage_service_blueprint`, +`get_evidence`) | **100%+** |
| **HTTP REST & WebSocket (`ce serve`)** | `26` HTTP routes / `22` WS cmds | `31` `/api/*` routes / все `22` WS cmds (полный VS Code protocol audit + E2E, `ParserRegistry` инъецируется из `ce-cli`) | **100%+** |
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
- [x] **Константы и декодирование значений:** [`passes/constants.rs`](../cli/crates/indexing/ce-indexer-v2/src/passes/constants.rs) расширен до полного паритета с `AstValueResolver.Decoding` / `AstTemplateResolver` / `RouteDictionaryRegistry` (`ConstLookup` для файловых/экспортируемых констант и `config_kv`, unquote/unescape, `+`-конкатенация, `${CONST}`/`{CONST}`-интерполяция, резолв `Endpoint`/`ExternalService` route-префиксов с сохранением route-параметров `{id}`).
- [x] **Файловые сигналы (`Layer3FileSignalEnricher` + `InternalsVisibleTo`):** парсинг `<InternalsVisibleTo Include="..." />` и `[assembly: InternalsVisibleTo]` в [`csproj.rs`](../cli/crates/parsers/dotnet/src/projects/csproj.rs) + сбор и учёт friend-проектов (`build_friend_projects`) в [`symbol_resolution.rs`](../cli/crates/indexing/ce-indexer-v2/src/passes/symbol_resolution.rs).
- [x] **Относительные импорты и C/C++ `#include` resolver:** реализовано разрешение `./`/`../`, индексных файлов (`index`/`mod`/`__init__`) и суффикс-матчинг `#include "dir/header.h"` по наибольшему общему префиксу пути в [`symbol_resolution.rs`](../cli/crates/indexing/ce-indexer-v2/src/passes/symbol_resolution.rs) (проверено e2e-тестом).
- [x] **Lambda & visibility scopes:** прунинг вложенных именованных лямбд и учёт `effective_loop_depth` / `max_loop_depth` для функциональных циклов (`ForEach`/`Select`/`map`) в [`ce-uast/src/enricher/scopes.rs`](../cli/crates/core/ce-uast/src/enricher/scopes.rs); полная проверка `Visibility::{Private, Protected, Internal}`, изоляции prod->test и `InternalsVisibleTo` в [`symbol_resolution.rs`](../cli/crates/indexing/ce-indexer-v2/src/passes/symbol_resolution.rs).

### Layer 4–5 (глобальный резолв и пост-индекс)
- [x] **Консолидация БД (`PostIndexAnalyzer.DatabaseConsolidation`):** в [`passes/databases.rs`](../cli/crates/indexing/ce-indexer-v2/src/passes/databases.rs) добавлены `DbContext -> Database` (без дублирования конфиг-БД) и `Database -[:CONTAINS]-> Table`.
- [x] **Владение таблицами (`TableOwnershipEnricher`):** добавлены рёбра `Project -[:OWNS]-> Table` в [`passes/databases.rs`](../cli/crates/indexing/ce-indexer-v2/src/passes/databases.rs).
- [x] **Топология хостинга и сервисов (`HostBoundaries`):** в [`passes/jobs_policies.rs`](../cli/crates/indexing/ce-indexer-v2/src/passes/jobs_policies.rs) и `ce-semantics` хуках связаны `Container`/`CloudService` (`HostedIn`) и `CloudResource` (`DependsOn`).
- [x] **Триггеры (`Layer5TriggersResolver`):** добавлены `Job -[:TRIGGERS]-> Function` и `Topic -[:TRIGGERS]-> subscriber` в [`passes/jobs_policies.rs`](../cli/crates/indexing/ce-indexer-v2/src/passes/jobs_policies.rs).
- [x] **Резолв символов (`symbol_resolution.rs`):** 2-проходный резолв с приоритетом импортированных файлов, обход иерархии наследования/интерфейсов (`InheritsFrom`/`Implements`), нормализация дженериков/nullable и поддержка cross-project перегрузок методов.
- [x] **Messaging / CQRS:** [`passes/cqrs.rs`](../cli/crates/indexing/ce-indexer-v2/src/passes/cqrs.rs) расширен (вложенные дженерики `IRequestHandler<IdentifiedCommand<T,R>,R>`, мульти-интерфейсы, классовые и метод-аннотации, typed-паблишеры, мосты `Topic` `PublishesTo`/`SubscribesTo`) и проверен на 5 реальных репо: `cs-eshop` (`Message 29/29`, `HandlesEvent 25/25`, `HandlesCommand 16`), `cs-ardalis-clean-arch` (`Message 23/23`, `HandlesCommand 13/13`, `HandlesQuery 10/10`, `HandlesEvent 7/7`), `cs-clean-architecture`, `cs-confluent-kafka`, `java-spring-kafka`.
- [x] **Прунинг шума (`OntologyPruner` / `ExternalService` / `.chunk.js`):** отсечён тестовый HTTP-шум `ExternalService` в [`ce-indexer-v2/src/semantics.rs`](../cli/crates/indexing/ce-indexer-v2/src/semantics.rs) + [`ce-semantics/src/semantics.rs`](../cli/crates/indexing/ce-semantics/src/semantics.rs) (`ts-supertest 242 -> 0`, `go-httprouter 25 -> 0`), исправлена композиция ASP.NET `[Route]`+`[Http*]` (`cs-lazycache`: 3 чистых endpoint), исключены webpack-бандлы `*.chunk.{js,mjs,cjs}` в [`parsers/js`](../cli/crates/parsers/js/src/files/typescript.rs) (`java-netflix-dgs-examples` Functions `1,432 -> 85`).
- [x] **Нормализация рёбер и метрики (`Layer5ComplexityPropagator`):** цикл-безопасная пропагация `caller_loop_depth` / `effective_loop_depth` в [`passes/complexity.rs`](../cli/crates/indexing/ce-indexer-v2/src/passes/complexity.rs).
- [x] **Инкрементальный `SemanticGraphDiffer`:** `inc_noop_ok = True` (**18/18** на архивном прогоне по 6 языкам) + `incremental_equiv` тест зелёный.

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

## P3 — Верификация и дошлифовка

- [x] **Анализ и проекции (`CodeExplorer.Analysis`):**
  - Все **11 архитектурных views** (`overview`, `c1`, `c2`, `c3`, `layers`, `domain`, `bounded-context`, `services`, `database`, `project-map`, `class-map`) реализованы и верифицированы в YAML + Mermaid на `cs-lazycache` и `cs-eshop` (в [`ce-analysis/src/{views,architecture,clusters,lineage}.rs`](../cli/crates/analysis/ce-analysis/src/views.rs) + [`ce-server/src/{dispatcher,handlers_extended,tools}.rs`](../cli/crates/apps/ce-server/src/dispatcher.rs)), включая `USES_DB`-привязку БД к проектам, edge-aware fallback на `NodeKind::Project` для `ce2`-БД, метаданные `sub_kind`/`columns` в `inspect_data_lineage`, `databases`/`topics`/`entry_points` в `get_service_contracts`, `matchMode`/`methodName`/`resolution` в MCP-диспетчере.
  - **`IdentifierVectorEncoder` & hybrid search:** 128-dim L2-нормализованный FNV-1a векторный энкодер (full-norm `3.5`, acronym `2.5`, subtokens `2.0`, 3/4-grams) портирован в [`ce-analysis/src/service.rs`](../cli/crates/analysis/ce-analysis/src/service.rs) + добавлен `ORDER BY rank` для FTS5 в [`ce-storage/src/hybrid_search.rs`](../cli/crates/core/ce-storage/src/hybrid_search.rs) (на `cs-eshop` exact/subtoken/acronym/typo запросы 5/5 зелёные).
  - **Batch edge & database evidence:** в [`ce-http-server/src/evidence.rs`](../cli/crates/apps/ce-http-server/src/evidence.rs) реализован перебор всех пар `sourceIds × targetIds`, reverse `Topic` `PUBLISHED_BY`/`SUBSCRIBED_BY`, fallback `Package -> IMPLEMENTED_BY` и чтение реальных `Database` `engine`/`schema` (покрыто юнит-тестами).
- [x] **Дифференциальная верификация (4 этапа `scripts/parity/`):**
  - [x] Этап 1 — [`stage1_uast_parity.py`](../scripts/parity/stage1_uast_parity.py): на полном 18-репо / 315-файловом прогоне (`--no-cache`) — **276/315 EXACT (87.6%)**, **289/315 struct-exact (91.7%)**, **`0 only_ce1`** (`cs-lazycache 30/30`, `java-resilience4j-demo 19/19`, `java-netflix-dgs-examples 21/21`, `py-backoff 17/17`, `go-httprouter 6/6`, `rs-bb8 10/10` — все 100%; `py-tenacity 13/19` и `py-pyjwt 16/25` с 0 `Literal`-диффами; `rs-tokio-tungstenite 10/11` и `rs-realworld-axum-sqlx 10/12` -> **33/33 Rust семантически exact**; на базовых 93 файлах — **92/93 EXACT / 93/93 семантически**).
  - [x] Этап 2 — [`stage2_graph_l3_parity.py`](../scripts/parity/stage2_graph_l3_parity.py): **6/6 OK, `PROP = 0`**; в `ts-sequelize` извлечены +104 реальных именованных функции (`extract.rs` + `parsers/js`), устранён `Member`-leak (`917/917` полей и `1,931/1,936` методов классов совпали).
  - [x] Этап 3 — [`stage3_graph_l5_parity.py`](../scripts/parity/stage3_graph_l5_parity.py) (`--check-incremental`) + 45-языковой архивный прогон: **45/45 языков архива PASS (`rc=0`)**, **`inc_noop_ok = True`**, **`0 PROP diffs`**; закрыты UTF-8 panic (`erl-cowboy`), `package.json` `EntryPoint`s (`ts-sequelize 31`, `ts-feathersjs 78`, `ts-supertest 1`), Next.js App Router (`prisma-papermark Endpoint 295`), PHP Doctrine/Symfony (`php-api-platform Table 411`, `Endpoint 134`, `*-bundle.js` пропущен), SQL/dbt (`sql-chinook 26` чистых таблиц, `sql-jaffle-shop 6`), CloudFormation (`cfn-widdix CR 1,039`), CI `Pipeline`, OpenAPI (`bicep-todo-aca Endpoint 34`), Ansible (`CR 13`, `Job 96`) и Lua (`lua-lapis Fn 493`).
  - [x] Этап 4 — [`stage4_mcp_cli_parity.py`](../scripts/parity/stage4_mcp_cli_parity.py) (`--mode same-db` на `cs-lazycache`): **32/32 кейса (18 MCP + 14 CLI) без ошибок**, `cli:query` = `EXACT 467/467`, `manage_service_blueprint = OK`, `get_service_contracts` (`389 -> 1448`), `inspect_data_lineage` (`394 -> 422`), все 11 views проверены в YAML и Mermaid на `cs-lazycache` и `cs-eshop`. Оставшиеся diff на Stage 4 — осознанно более богатые YAML/JSON/Mermaid-форматы v2.
  - [x] **Тесты & SIG Gates:** `130/130` workspace lib tests + `63/63` integration tests (`ce-http-server`, `ce-cli`, `ce-indexer-v2`) PASS (0 warnings), `11/11` SIG Gates PASS (`0` violations).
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
