# CodeExplorer Feature Parity Checklist: C# v1 (`code-explorer-cs`) vs Rust v2 (`v2.0.0`)

Сводный чеклист по фактическому состоянию кода (`code-explorer-cs` vs `code-explorer` @ `92f35bba`).

> **Главный дисбаланс сейчас:** поверхность API (**Ontology**, **MCP**, **HTTP/WS**, **CLI**, **22 pure-UAST парсера**) готова на **90–100%+**, но движок семантики **`ce-semantics` (37,320 LOC, 21 платформа)** физически **не подключён** к `ce-indexer-v2` (в `ce-cli` он только в `[dev-dependencies]`, а `ce scan` создаёт пустой `SemanticsRegistry::new()`). Поэтому в рантайме Layer 4 сейчас работает только минимальный fallback.

---

## Сводная матрица готовности

| Подсистема | C# v1 (`code-explorer-cs`) | Rust v2 (`code-explorer`) | Статус |
| --- | --- | --- | --- |
| **Онтология (`NodeKind` / `RelationshipKind`)** | `55` / `82` | `58` / `84` (+`Container`, `Document`, `Pipeline`, `Documents`, `Renders`) | **100%+** |
| **Парсеры (архитектура & покрытие)** | 15 `.csproj`, 81.3K LOC (UAST только на 6 языках) | 22 крейта, 53.3K LOC (100% pure UAST, `0` `std::fs`, `0` `.kind()`) | **Архитектура 100%+**, нужен diff-прогон |
| **Библиотечная семантика (`Libraries/`)** | 319 файлов (7 языков) + `Components/` + конфиги | 37.3K LOC портировано в `ce-semantics`, **0% подключено к `ce-indexer-v2`** | **P0 блокер** |
| **Пайплайн L1–L5** | 62 файла (`L1:3, L2:6, L3:11, L4:3, L5:39`) | 14 пассов (`1,633 LOC`) + `layer1/2/3_4` | **~45–55%** (нужна глубина L4/L5) |
| **Built-in SIG Gates (`starter_gates`)** | `62` SIG ID | `58` SIG ID (`55` общих + `3` новых, `7` не хватает) | **89%** (`55/62`) |
| **CLI команды** | `35` verbs (вкл. скрытые alias) | `32` commands (+`blueprint`) | **~91%** (`3` команды + `1` alias) |
| **MCP tools (`ce mcp`)** | `17` tools | `18` tools (+`manage_service_blueprint`) | **100%+** |
| **HTTP REST & WebSocket (`ce serve`)** | `26` HTTP routes / `22` WS cmds | `31` `/api/*` routes / все `22` WS cmds | **100%+** |
| **CodeIntent / Local AI (`ce intent`/`model`)** | `NativeIntentPredictor` + `OpenAI` + worker | Не работает; заглушка Leiden + no-op `model` | **Вне scope parity (полная переделка с нуля)** |
| **Service Blueprint (`ce-blueprint`)** | Нет | 4-stage `Extract -> Rearchitect -> Dump -> Follow` (CLI + MCP) | **v2-only (готово)** |

---

## P0 — Критические блокеры паритета (без них граф L4–L5 пустой)

### 1. Подключение `ce-semantics` к `ce-indexer-v2` (типизированно, без `serde_json::Value`)
Сейчас [`ce-indexer-v2/Cargo.toml`](../cli/crates/indexing/ce-indexer-v2/Cargo.toml) не зависит от `ce-semantics`, а `main.rs`, `dispatcher.rs`, `blueprint_cmd.rs` и `mutations.rs` передают пустой `ce_indexer_v2::SemanticsRegistry::new()`.

- [ ] Перевести выход `ce-semantics` с legacy `ExtractedNode` (`serde_json::json!`) на типизированные `ce_ontology::NodeData` / `EdgeData` (и `Layer4Context` поверх `UastArena`, без `std::fs`).
- [ ] Зарегистрировать все 21 платформенный бандл `ce-semantics` в `ce-indexer-v2` (через единый `platform_wiring.rs` — без дублирования).
- [ ] Подключить `profiles.rs`, `libraries/` (declarative call-chain/decorator rules), `configs.rs` (`appsettings.json`, `web.config`, `application*.yml`, `bootstrap*.yml`, `persistence.xml`, `web.xml`, `wrangler.toml`, `k8s`/`compose`) и `hooks.rs` (вкл. Razor component `TypeDeclaration` -> рёбра `RENDERS`).
- [ ] Подключить [`ce-semantics/src/infra/terraform.rs`](../cli/crates/indexing/ce-semantics/src/infra/terraform.rs) (Terraform ресурсы, модули, `CloudResource`).
- [ ] Подключить [`ce-semantics/src/sql/`](../cli/crates/indexing/ce-semantics/src/sql/) (`NestedSqlParser` — извлечение `Table`/`Query` из SQL-литералов внутри C#/Go/Java/Python/TS/Rust/PHP).
- [ ] Удалить временные fallback-таблицы из `ce-indexer-v2/src/semantics.rs` (`DEFAULT_DECORATOR_ENDPOINT_RULES`, `classify_*`, `detect_db_engine_from_conn_str`) — это одновременно закроет **4 из 5** нарушений `SIG-RS-C-002` и **2** нарушения `SIG-RS-C-003`.

### 2. Сверка полноты `Libraries/` (319 файлов в C# v1 vs каталоги `ce-semantics`)
- [ ] **C# / .NET** (`55` файлов в `Parsers.CSharp/Libraries` vs ~60 записей в `ce-semantics/src/dotnet/libraries/`): сверить покрытие (EF Core, Dapper, ADO.NET, ASP.NET Minimal APIs, FastEndpoints, Carter, MassTransit + Saga, MediatR, Wolverine, NServiceBus, Rebus, CAP, Kafka/KafkaFlow, Hangfire, Quartz, Orleans, Akka/Brighter, HotChocolate, gRPC, WCF, Refit, RestSharp, Flurl, HttpClient URI resolution, YARP, Azure Functions/SDK, AWS SDK, Redis, FusionCache, Mongo, Marten, Neo4j, Elasticsearch/NEST, Couchbase, Linq2Db/NHibernate, SqlKata/RepoDb, Polly, OTel, SemanticKernel, Stripe, Identity/OpenIddict/Casbin/Ocelot, Elsa, xUnit/NUnit/MSTest).
- [ ] **TypeScript / JS** (`76` файлов в `Parsers.TypeScript/Libraries` vs ~52 записей в `ce-semantics/src/js/libraries/` — **вероятный недобор ~20+ библиотек**): провести поимённый diff с `code-explorer-cs` (`NestJS`, `Express`, `Fastify`, `Next.js`, `Hono`, `Koa`, `tRPC`, `Prisma`, `TypeORM`, `Drizzle`, `Sequelize`, `Mongoose`, `BullMQ`, `KafkaJS`, `amqplib`, `Axios`/`fetch`, `Angular`/`React`/`Vue`/`Svelte`, `Jest`/`Vitest`, etc.).
- [ ] **Go** (`51` файл vs ~42 записей в `ce-semantics/src/go/libraries/` — **проверить ~9 недостающих**): сверить `Gin`, `Echo`, `Fiber`, `Chi`, `Gorilla/Mux`, `Fasthttp`, `Beego`, `Hertz/GoFrame/Iris/Huma/Goa`, `Gorm`, `Ent`, `Bun`, `Sqlx`, `Sqlc`, `Pgx`, `Squirrel/Bob/SqlBoiler`, `gRPC`/`grpc-gateway`/`Connect/Twirp`, `GqlGen`, `Sarama`/`kafka-go`/`franz-go`, `NATS`, `RabbitMQ`, `Watermill`, `Temporal`, `Asynq`, `Machinery/River`, `Uber Fx/Wire`, `Dapr`, `BigQuery`/`ClickHouse`/`Firestore`/`PubSub`/`AWS SDK`.
- [ ] **Java + Kotlin** (`53 + 22 = 75` файлов vs ~100 записей в `ce-semantics/src/jvm/libraries/`): сверить `Spring MVC/Security/Data/Kafka/Rabbit/JMS/Batch/Events/GraphQL/Integration/Gateway`, `Quarkus`, `Micronaut`, `Vert.x`, `Dropwizard/Jersey`, `Javalin/Helidon/Armeria`, `Netty`, `JPA`, `JOOQ`, `JDBI`, `JdbcTemplate`, `R2DBC`, `MyBatis`/`MyBatis-Plus`/`QueryDSL`, `Panache`, `Dubbo`, `GWT`, `Seam`, `Liquibase`, `SOAP/JAX-WS`, `gRPC`, `Netflix DGS`, `OpenFeign/Retrofit`, `Akka/Pekko`, `Axon`, `Camel`, `Camunda/Zeebe`, `Temporal`, `Quartz/JobRunr`, `Resilience4j`, `LangChain4j/SpringAI`, Kotlin `Ktor`/`Exposed`/`Coroutines`/`Arrow`/`Dagger/Hilt`/`Apollo`/`Compose Navigation`.
- [ ] **Python** (`44` файла vs ~49 записей в `ce-semantics/src/python/libraries/`): сверить `FastAPI`, `Django`, `Flask`, `SQLAlchemy`, `Celery`, `Dramatiq`, `Pydantic`, `aiohttp`/`httpx`/`requests`, `Kafka`/`Rabbit`/`Redis`/`Mongo`, `pytest`.
- [ ] **Rust** (`18` файлов vs ~39 записей в `ce-semantics/src/rust/libraries/`): сверить `Axum`, `Actix`, `Rocket`, `Warp`, `Tonic`, `SQLx`, `Diesel`, `SeaORM`, `Reqwest`, `Redis`, `rdkafka`/`lapin`.
- [ ] **PHP** (`PhpFileParser.Endpoints.cs` 827 LOC vs `ce-semantics/src/php/` 700 LOC / ~7 записей): проверить Laravel/Symfony/Slim/Doctrine/PDO паритет.
- [ ] **Component classifiers (`Components/`)**: перенести классификаторы ролей проектов из `CSharp/Components` (`AspNetCore`, `Worker`, `Scheduler`, `YarpGateway`, `Library`, `Test`) и `TypeScript/Components/AngularComponentParser`.

---

## P1 — Глубина пайплайна L1–L5 (`ce-indexer-v2`)

В C# v1 слой индексации содержит `62` файла (`L1:3, L2:6, L3:11, L4:3, L5:39`); в `ce-indexer-v2` сейчас 14 компактных пассов (`1,633 LOC` суммарно).

### Layer 1–2 (топология и проекты)
- [ ] **`GitSettingsParser`:** извлечение узла `GitSettings` и ребра `UsesGit` (`.git/config`, remote URL, default branch).
- [ ] **`SourcelessManifestDetector`:** детекция мета-манифестов / проектов без исходников.
- [ ] **Дедупликация `Package` vs локальный `Project`:** в Cargo `[workspace.dependencies]` с `path = ...` сейчас может создаваться и `Project(cypher-sql)`, и `Package(cypher-sql)` (например, у `ce-ontology`).
- [ ] **`.NET` манифесты (`csproj.rs` / `xaml.rs`):** поддержать многострочные `<PackageReference Include="..."><Version>...</Version></PackageReference>` (или переиспользовать `ce-parser-common::xml`) и раскрытие макроса `$(SolutionDir)` в `ProjectReference`/`<Import>`.

### Layer 3 (синтаксис и сигналы)
- [ ] **Внешние вызовы и импорты в графе (критично для SIG):** сейчас в `CALLS` попадают **только** внутренние `Function`-узлы workspace — из-за этого `SIG-RS-B-004` (`fs::read_to_string`) и `SIG-RS-C-001` (`node.kind()`) в `ce gate check` возвращают `0` даже при нарушении. Добавить фиксацию внешних вызовов и внешних `use`/`import` (заодно откроются гейты на `.unwrap()`, `split_inclusive`+BOM, `use tree_sitter`).
- [ ] **Константы и декодирование значений:** сверить `passes/constants.rs` (116 LOC) с C# `AstConstantExtractor` / `AstValueResolver.Decoding` / `AstTemplateResolver` / `RouteDictionaryRegistry`.
- [ ] **Файловые сигналы (`Layer3FileSignalEnricher`):** `InternalsVisibleTo` (friend assemblies) и `DbContext` base connection string — через UAST без regex-хаков.
- [ ] **C/C++ `#include` resolver:** сверить с `Layer3IncludePathResolver`.
- [ ] **Lambda & visibility scopes:** сверить `Layer3LambdaScopeEnricher`, `Layer3ScopeVisibilityPass`, `Layer3LoopComplexityClassifier` (`effective_loop_depth` / `caller_loop_depth`).

### Layer 4–5 (глобальный резолв и пост-индекс)
- [ ] **Консолидация БД (`PostIndexAnalyzer.DatabaseConsolidation`):** сверить `passes/databases.rs` (91 LOC) с C# мерджем alias-БД из connection strings, `appsettings.json`, Docker Compose, K8s и Terraform.
- [ ] **Владение таблицами (`TableOwnershipEnricher`):** рёбра `Owns` (сервис -> таблица / схема) и детекция shared DB anti-pattern.
- [ ] **Топология хостинга и сервисов (`SemanticTopologySynthesizer`, `HostBoundaries`):** связывание `Workload` / `Container` / `Ingress` / `CloudResource` / `ServiceCall`.
- [ ] **Триггеры (`Layer5TriggersResolver`):** рёбра `Triggers` (cron, queue, HTTP webhook, Azure Functions).
- [ ] **Runtime call binding & grounding (`Layer5RuntimeCallBinder`, `SemanticTargetGrounder`, `Layer5GoSymbolHelper`, `Layer5ImportCandidateResolver`):** проверить полноту резолва в `passes/symbol_resolution.rs` (338 LOC) и `passes/late_binding.rs` (159 LOC) на Go/TS/C#/Java/Python.
- [ ] **Messaging / CQRS:** сверить `passes/cqrs.rs` (118 LOC) с `Layer5GlobalAnalyzer.Messaging` + `CqrsMessageEnricher` (`PublishesTo`/`SubscribesTo`/`HandlesCommand`/`HandlesEvent`/`HandlesQuery`).
- [ ] **Прунинг шума (`OntologyPruner`):** удаление висячих/пустых синтетических узлов, если требуется паритетом.
- [ ] **Нормализация рёбер и метрики (`PostIndexAnalyzer.EdgeNormalization`, `Layer5ComplexityPropagator`):** проверить `TransitivelyCalls`, `caller_loop_depth`, `effective_loop_depth`.
- [ ] **Инкрементальный `SemanticGraphDiffer`:** проверить 100% эквивалентность `scan` (после правки/переименования/удаления 1 файла) и `scan --clear` на реальных репо (Этап 3).

---

## P2 — CLI, Built-in SIG Gates и качество кода

### CLI-команды (3 команды + 1 alias отсутствуют относительно C# v1)
- [ ] `ce coverage` (`CoverageOptions.cs` — сейчас есть только флаг `--coverage` внутри `ce test`; добавить верхнеуровневый verb `coverage` или alias для обратной совместимости).
- [ ] `ce domain <list|add|remove|assign|unassign>` (`DomainOptions.cs` — управление `domains.json` и override-ами доменов из CLI; сейчас есть только в HTTP/WS `ADD_DOMAIN`/`DELETE_DOMAIN`/`SET_DOMAIN_OVERRIDE`).
- [ ] `ce domains` (`DomainsOptions.cs` — скрытый compatibility alias на `clusters`).
- [ ] `ce ingest` (`IngestOptions.cs` — решить: вернуть как alias для `scan` или осознанно выпилить в v2).
- [ ] Проверить паритет флагов существующих 31 команды (особенно `ce gate` — `27` опций в C#, `ce test` — `15` опций, `ce query` — `11` опций, `ce watch`).

### Встроенные SIG-гейты ([`starter_gates.yaml`](../cli/crates/analysis/ce-gates/src/starter_gates.yaml): 58 vs 62 в C# v1)
Добавить **7 недостающих** встроенных гейтов (из `BuiltInGateCatalog.{Evolution,PlatformAndResource}Gates.cs`):
- [ ] `SIG-P-B-007` (`Architectural`, `dotnet`)
- [ ] `SIG-P-B-008` (`Architectural`, `dotnet`)
- [ ] `SIG-P-B-009` (`Architectural`, `dotnet`)
- [ ] `SIG-P-B-011` (`Architectural`, `agnostic`)
- [ ] `SIG-P-B-013` (`Architectural`, `agnostic`)
- [ ] `SIG-P-B-014` (`Architectural`, `agnostic`)
- [ ] `SIG-S-B-002` (`Platform`, `dotnet`)

*(3 гейта уже есть только в Rust: `SIG-M-R-002`, `SIG-P-B-006`, `SIG-S-R-001`.)*

### 3 открытых собственных SIG-гейта репозитория (нужны `Failed: 0` до релиза)
- [ ] **`SIG-RS-B-001` (1):** убрать прямой `rusqlite` из [`ce-cli/Cargo.toml`](../cli/crates/apps/ce-cli/Cargo.toml#L51) (перевести [`ce_diff.rs`](../cli/crates/apps/ce-cli/src/bin/ce_diff.rs#L11) на `ce-storage` API).
- [ ] **`SIG-RS-C-002` (5):** закрыть после переноса таблиц `ce-indexer-v2/src/semantics.rs` (3), `passes/orm_sensitivity.rs:68` (1) и рефакторинга `ce-uast/src/dump.rs:577` (`unquote_uast_literal`, 1).
- [ ] **`SIG-RS-C-003` (7):** закрыть после переноса `semantics.rs` (`EMPTY`, `DEFAULT_DECORATOR_ENDPOINT_RULES`), `options.rs` (`DEFAULT_IGNORE_DIRS`), `ce-uast/src/enricher/scopes.rs:704-722` (4 константы).
- [ ] Добавить новые SIG-гейты под v2-архитектуру (`SIG-RS-B-009`..`015`, `Q-001`..`003`: 5-слойный DAG, запрет циклов `Project`, чистота `is_aggregator`, Rust 2024 без `mod.rs`/`body.rs`, наличие `tests/` у каждого парсера, целостность кросс-проектных `CALLS`).

### Техническая гигиена и Windows-надёжность
- [ ] **Windows atomic swap (`os error 32`):** в `ce-storage/src/writer_v2.rs` предусмотреть безопасную стратегию/fallback (например, SQLite Online Backup API или retry + понятная диагностика), когда `.codeexplorer/graph.db` открыта в режиме read-only процессом `ce.exe` из IDE.
- [ ] **Убрать дублирование 22 парсеров в `ce-http-server`:** [`mutations.rs`](../cli/crates/apps/ce-http-server/src/mutations.rs#L388-L410) напрямую регистрирует все 22 `ce-parser-*` крейта вместо инъекции `Arc<ParserRegistry>` из `ce-cli` (как в `ce-server`).
- [ ] **Убрать вызов `seed_test_sql` из прод-кода:** в [`dx_commands.rs`](../cli/crates/apps/ce-cli/src/dx_commands.rs#L441-L448) заменить `rw.seed_test_sql(...)` на типизированные методы `ce-storage` (`reset_intent_errors()`, `clear_intents()`).

---

## P3 — Верификация и отдельные треки (вне v1 parity)

- **CodeIntent (`ce-intent`, `ce intent`, `ce model`) — ИСКЛЮЧЁН из v1 parity:**
  - Текущая реализация не работает и не портируется из C# v1 (`NativeIntentPredictor` / `OpenAiIntentPredictor` / `ModelManager` / `IntentProcessManager`).
  - Подсистема `CodeIntent` будет **полностью спроектирована и переписана с нуля** отдельным треком. *(При чистке убрать `seed_test_sql` из [`dx_commands.rs`](../cli/crates/apps/ce-cli/src/dx_commands.rs#L441-L448).)*
- [ ] **Анализ и проекции (`CodeExplorer.Analysis`):** проверить на Этапе 4 паритет всех views (`overview`, `c1`, `c2`, `c3`, `layers`, `domain`, `bounded-context`, `services`, `database`, `project-map`, `class-map`), batch edge evidence и `IdentifierVectorEncoder` (hybrid search ranking).
- [ ] **Дифференциальная верификация (4 этапа `scripts/parity/`):**
  - [ ] Этап 1 — `stage1_uast_parity.py` (учитывать, что в `ce1` настоящий `TreeSitterSyntaxConverterBase` есть только у **6 языков**: `C#`, `Go`, `Java`, `Python`, `Rust`, `TS`).
  - [ ] Этап 2 — `stage2_graph_l3_parity.py` (через `ce1-l3-bin\ce.exe --max-layer 3`).
  - [ ] Этап 3 — `stage3_graph_l5_parity.py` (после подключения `ce-semantics`).
  - [ ] Этап 4 — `stage4_mcp_cli_parity.py` (через `ce mcp`, все 17 общих MCP tools + smoke для `manage_service_blueprint`, все CLI-команды, режимы A и B).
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
