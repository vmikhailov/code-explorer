<div align="center">
  <img src="https://raw.githubusercontent.com/vmikhailov/code-explorer/main/media/github-social-preview.png" alt="CodeExplorer" width="80%" />


<p align="center">
  Author &amp; Contact: <strong>Viacheslav Mikhailov</strong> — <a href="https://www.linkedin.com/in/vgmikhailov">LinkedIn</a> • <a href="https://t.me/vmikhailov">Telegram (@vmikhailov)</a>
</p>


[![Website](https://img.shields.io/badge/Website-code--explorer.app-8b5cf6.svg)](https://code-explorer.app)
[![License: MIT](https://img.shields.io/badge/License-MIT-yellow.svg)](https://github.com/vmikhailov/code-explorer/blob/main/LICENSE)
[![Homebrew](https://img.shields.io/badge/Homebrew-vmikhailov%2Ftap%2Fce-orange.svg)](https://github.com/vmikhailov/homebrew-tap)
[![VS Marketplace](https://vsmarketplacebadges.dev/version/vmikhailov.code-explorer-vscode.svg?label=Marketplace)](https://marketplace.visualstudio.com/items?itemName=vmikhailov.code-explorer-vscode)
[![Open VSX](https://img.shields.io/open-vsx/v/vmikhailov/code-explorer-vscode?label=Open%20VSX)](https://open-vsx.org/extension/vmikhailov/code-explorer-vscode)
[![LinkedIn](https://img.shields.io/badge/LinkedIn-Viacheslav_Mikhailov-0A66C2?logo=linkedin&logoColor=white)](https://www.linkedin.com/in/vgmikhailov)
[![Telegram](https://img.shields.io/badge/Telegram-@vmikhailov-26A5E4?logo=telegram&logoColor=white)](https://t.me/vmikhailov)

</div>

## See your architecture and control it deterministically

**CodeExplorer** gives you and your coding agent the ability to see your architecture and control it deterministically. It turns any codebase into a live, always-up-to-date map of how your services, APIs, queues, and data actually connect — helping teams onboard faster, catch architectural drift before it reaches production, and give AI coding assistants accurate system-wide context without your code ever leaving your machine.

1. **Live Architecture Maps (`VS Code`)** — See how microservices, HTTP/gRPC/GraphQL endpoints, message flows, and database tables actually connect straight from source code, replacing stale hand-drawn diagrams.
2. **Accurate Context for AI Agents (`CLI & MCP`)** — Give coding agents (Claude Code, Cursor, Copilot, Windsurf, Gemini CLI) exact call chains, blast radius, and data lineage so they make safer edits on complex repositories instead of grepping blindly across files.
3. **Deterministic Architecture Guardrails (`Invariant Gates`)** — Enforce cross-service, layer, and data-ownership rules automatically in CI, with baseline ratcheting so teams block net-new violations immediately on existing brownfield code.

<p align="center">
  <img src="https://raw.githubusercontent.com/vmikhailov/code-explorer/main/media/all_services.png" alt="CodeExplorer Service Topology in VS Code" width="100%" />
</p>

<p align="center">
  <a href="#built-in-rust--10-faster-than-most-code-graphs">Speed</a> •
  <a href="#installation">Installation</a> •
  <a href="#quick-start">Quick Start</a> •
  <a href="#cli--mcp-surface">CLI &amp; MCP</a> •
  <a href="#semantic-invariant-gates">Invariant Gates</a> •
  <a href="#vs-code-extension">VS Code</a> •
  <a href="#graph-ontology--languages">Ontology &amp; Languages</a> •
  <a href="#benchmarks">Benchmarks</a> •
  <a href="#scope-limitations--privacy">Scope &amp; Privacy</a>
</p>

---

## Built in Rust — ~10× Faster Than Most Code Graphs

Most code-graph tools bog down on large repositories, pull heavy embedding models, or cap indexing at a few thousand files. CodeExplorer is a single native Rust binary backed by local SQLite:

- **`< 1 second`** — standard services and frameworks
- **`~4 seconds`** — half-million-line codebases, with sub-second updates on edits
- **`~30 seconds`** — **2.5M-line** monorepos (25K files, full architecture + SQL + queues), where other tools take minutes
- **`< 10 ms`** — instant MCP queries and startup, with no background daemon, model downloads, or file-count limits

→ **[Benchmark: 8 open-source AI code graphs compared at scale](https://code-explorer.app/blog/engineering/benchmarking-ai-code-graphs)**

---

## Installation

Under the hood, CodeExplorer v2 is a zero-dependency native Rust engine that indexes polyglot repositories into a single local SQLite database (`.ce/graph.db`) with a built-in Cypher-to-SQL compiler. It ships as a standalone native binary and a platform-bundled VS Code extension — no .NET/JVM/Node runtime, Docker container, or external graph database server is required.

```bash
# macOS & Linux (Homebrew)
brew install vmikhailov/tap/ce

# Windows (WinGet — works in cmd, PowerShell, and Git Bash)
winget install vmikhailov.CodeExplorer

# Windows (standalone installer script — works in cmd, PowerShell, and Git Bash)
powershell -NoProfile -ExecutionPolicy Bypass -Command "irm https://code-explorer.app/install.ps1 | iex"

# Standalone binary installer (macOS / Linux)
curl -fsSL https://code-explorer.app/install.sh | sh

# VS Code / Cursor / Windsurf / Antigravity extension (ships with native 'ce' binary bundled inside)
code --install-extension vmikhailov.code-explorer-vscode
```

Prebuilt standalone native archives (`osx-arm64`, `osx-x64`, `linux-x64`, `linux-arm64`, `win-x64`, `win-arm64`) and platform-specific VSIX packages are attached to [GitHub Releases](https://github.com/vmikhailov/code-explorer/releases/latest). Extension builds are published on the [Visual Studio Marketplace](https://marketplace.visualstudio.com/items?itemName=vmikhailov.code-explorer-vscode) and [Open VSX Registry](https://open-vsx.org/extension/vmikhailov/code-explorer-vscode). For agent plugins (Antigravity, Claude Code, Gemini CLI, Cursor, Codex), see [`vmikhailov/code-explorer-plugin`](https://github.com/vmikhailov/code-explorer-plugin): run `/plugin marketplace add vmikhailov/code-explorer-plugin` then `/plugin install code-explorer@code-explorer` in Claude Code, or `gemini extensions install https://github.com/vmikhailov/code-explorer-plugin` in Gemini CLI. *(Looking for the v1 C#/.NET codebase? It is archived on the [`legacy/v1`](https://github.com/vmikhailov/code-explorer/tree/legacy/v1) branch at `v1.110.0`.)*

---

## Quick Start

```bash
# 1. Initialize workspace (.ce/) and index into .ce/graph.db (or: ce init; ce scan)
ce scan --init

# 2. Explore architecture, blast radius, and SQL table lineage
ce map
ce impact OrderService.CreateOrder
ce lineage orders

# 3. Run ad-hoc Cypher or evaluate architectural gates
ce query "MATCH (a:Project)-[:DEPENDS_ON]->(b:Project) RETURN a.name, b.name"
ce gate check

# 4. Diagnose index health, parse issues, or uncovered framework/XML gaps
ce doctor --gaps

# 5. Configure MCP and agent instructions for Cursor, Claude Code, VS Code, Windsurf, etc.
ce configure all
```

---

## CLI & MCP Surface

CodeExplorer exposes the same 19 tools across the terminal CLI (`ce <command> [--json]`) and the `stdio` Model Context Protocol server (`ce mcp`).

```json
{
  "mcpServers": {
    "code-explorer": {
      "command": "ce",
      "args": ["mcp"]
    }
  }
}
```

| CLI Command | MCP Tool | Purpose |
| :--- | :--- | :--- |
| `ce scan [path]` | `scan_workspace` | Incrementally index workspace into `.ce/graph.db` (pass `--init` on first run, or `ce init; ce scan`). |
| `ce context "<task>"` | `get_task_context` | One-shot task subgraph with focal symbols, call chains, SQL table owners, active gates, and file read plan. |
| `ce taxonomy` | `get_taxonomy` | Active graph ontology schema, node/edge specs (`--kind`), or index status (`--status`). |
| `ce map [project]` | `get_architecture_map` | Workspace overview, zoomed C1 to C3 / tier topologies, and Mermaid or C4 export. |
| `ce clusters` | `get_workspace_clusters` | Deterministic role & business-domain clustering and coarsened workspace subgraphs (`ce slice`). |
| `ce deps [project]` | `get_project_dependencies` | Directed project-to-project and package dependencies (`all`, `runtime`, `build`). |
| `ce contracts <service>` | `get_service_contracts` | Service ingress/egress contracts, handler coordinates, and cross-service flows. |
| `ce symbol <name>` / `ce search` | `find_symbol` | Substring AST lookup and hybrid trigram + vector search across symbols, routes, and tables. |
| `ce outline [path]` | `get_file_outline` | Structural AST outline of a file or directory without reading full source text. |
| `ce snippets <file:s-e>` | `fetch_code_snippets` | Batch reader for exact 1-based source line ranges on disk. |
| `ce callers <target>` | `get_callers` | Direct inbound callers/consumers, or concrete interface/DI implementations (`-m <method>`). |
| `ce trace <start> <end>` | `get_call_chain` | Directed invocation paths between functions or cross-service flows (`trace flow`). |
| `ce impact <symbol>` | `analyze_code_impact` | Multi-hop upstream and downstream blast radius across callers, endpoints, and projects. |
| `ce lineage <table>` | `inspect_data_lineage` | SQL queries, ORM entities, functions, and services reading or writing a table. |
| `ce test [impact\|coverage]` | `get_affected_tests` | Test Impact Analysis from diffs/symbols and static test reachability coverage. |
| `ce gate [check\|anomalies]` | `check_semantic_gates` | Evaluate Semantic Invariant Gates (`SIG-*`), baselines, or dead-code/god-object checks. |
| `ce query "<cypher>"` | `execute_custom_read_cypher` | Execute read-only Cypher queries or saved `.ce/queries/` templates. |
| `ce blueprint <cmd>` | `manage_service_blueprint` | Extract, rearchitect, dump, and track service migration blueprints. |
| `ce evidence <edge\|node\|db>` | `get_evidence` | Inspect creation-time `file:line` provenance backing architectural edges, resources, and databases. |

*Additional workspace helpers*: `ce doctor` (`--issues`, `--gaps`, `--report`, `--anonymize` for index health, parse errors, and framework/XML coverage gaps), `ce detector [list|validate|schema]` (pluggable `.ce/detectors/*.yaml` Layer-4 detectors), `ce status` (node/edge summary), `ce export` (standalone Mermaid/C4 diagrams), `ce serve` (WebSocket/HTTP server for VS Code), and `ce clear` (reset index).

---

## Semantic Invariant Gates

Linters check syntax and style within single files. Semantic Invariant Gates (SIG) verify structural and cross-service invariants across the full graph using declarative YAML rules (`.ce/gates/*.yaml`) and a **Zero-Match Contract** (`0` rows = pass; `≥1` rows = violation with `file:line:column` coordinates).

```yaml
id: SIG-P-B-001
name: Clean Architecture Layer Isolation
category: Architectural
platform: agnostic
scope: Module
dimension: Boundaries
severity: Error
target: "{target.name}"
message: "Core project '{source.name}' cannot depend on '{target.name}'"
query: |
  MATCH (source:Project)-[:DEPENDS_ON]->(target:Project)
  WHERE source.name CONTAINS "Core" AND target.name CONTAINS "Infrastructure"
  RETURN source, target
ratchet:
  enabled: true
  baseline: baselines/SIG-P-B-001.json
```

To adopt strict rules in brownfield repositories without fixing legacy violations upfront, gates support **SHA-256 ratchet baselines** (`.ce/baselines/*.json`):

```bash
# 1. Freeze existing violations as tolerated baseline debt
ce gate ratchet --update

# 2. Pass when only baselined debt exists; fail (exit 1) on any net-new violation
ce gate check --format markdown >> $GITHUB_STEP_SUMMARY
```

When legacy violations are removed, re-running `ce gate ratchet --update` tightens the ceiling so resolved debt cannot return.

---

## VS Code Extension

<p align="center">
  <img src="https://raw.githubusercontent.com/vmikhailov/code-explorer/main/media/selected_services.png" alt="Focused Sub-Graph and Inspector in VS Code" width="100%" />
</p>

The VS Code webview renders concentric service orbits with automatic viewport-aware icon, orbit, and font sizing, architectural tiers, upstream/downstream **Project Flow** graphs, **Cloud Deployment & Infrastructure Maps** (nested AWS, Google Cloud, Azure, Cloudflare, Kubernetes, Pulumi, Serverless, Reverse Proxies, and Docker Compose zones), **CI/CD Pipeline Maps** (GitHub Actions, GitLab CI, Azure Pipelines, CircleCI, Google Cloud Build, Jenkins, Bitbucket Pipelines, Argo Workflows & ArgoCD), **Mermaid** diagrams (with Dagre and ELK layouts), dependency matrices, and an interactive **Ontology Explorer**. Intermediate pass-through services or message brokers (Kafka, RabbitMQ, SQS, Pub/Sub) can be collapsed while keeping dashed producer-to-consumer links intact. A shared **Contextual Inspector** sidebar adapts automatically to the active view (Architecture, CI/CD & Deployment flows, or Ontology) with direct jumps to source lines, and the gate runner separates `[NEW]` violations from `[TOL]` baselined items.

### Business Domain Identification & 3-Mode Clustering

Static heuristics can group projects by technical role, but business boundaries require domain context. CodeExplorer includes an interactive **Identify Domains** studio right inside VS Code:

- **Zero-upload AI domain discovery**: Runs through the AI model you already use in your IDE (Copilot, Antigravity, Claude Code, Codex CLI, or your own OpenAI-compatible / Ollama endpoint) connected to CodeExplorer's local read-only MCP server (`ce mcp`). The model explores the architecture graph without reading source code and proposes a domain breakdown.
- **Interactive Domain Studio**: Review and refine domains before saving to `.ce/domains.json` — switch between flat **List** and folder **Tree** views, sort by name, path, language, or role, and reorganize modules or entire folders with `Ctrl`/`Shift` multi-select and drag-and-drop.
- **`Off | By Role | By Domain` clustering**: Switch cleanly on the Architecture Map between flat projects, deterministic role grouping (no naming heuristics), and your committed business domains. In domain view, private databases and topics stay encapsulated inside their owning domain while cross-domain calls, messaging flows, and shared infrastructure remain visible.

---

## Graph Ontology & Languages

Every entity in `.ce/graph.db` belongs to a 5-layer schema (interactive reference at [code-explorer.app/ontology](https://code-explorer.app/ontology) and [`docs/ontology.md`](./docs/ontology.md)):

1. Layer 1 (Physical): `Workspace`, `Folder`, `File`, `GitSettings`.
2. Layer 2 (Project): `Project`, `Package`, `EntryPoint`, `DEPENDS_ON`.
3. Layer 3 (Syntactic & Dataflow): `Type`, `Function`, `Member`, `Parameter`, `CallArgument`, `CallLiteral`, `Scope`, `CALLS`, `IMPLEMENTS`.
4. Layer 4 (Semantic Architecture): `Workload` (`Service`, `App`, `Worker`, `CliTool`), `Module` (`Library`, `TestSuite`), `Endpoint`, `Message`, `Topic`, `ExternalService`, `Policy`, `Job`, `Cache`, `Transaction`, `Database`, `DbSchema`, `Table`, `Query`, `Procedure`, `Cloud`, `CloudResource`.
5. Layer 5 (Cross-Service & Domain): Resolved cross-project `CALLS`, `HANDLES_QUERY`, `HANDLES_COMMAND`, `HANDLES_EVENT`, `PUBLISHES_TO`, `SUBSCRIBES_TO`, `READS_FROM`, `WRITES_TO`, `OWNS`, plus `Domain` and `BoundedContext` groupings.

<p align="center">
  <a href="https://code-explorer.app/ontology">
    <img src="https://raw.githubusercontent.com/vmikhailov/code-explorer/main/media/ontology_l4_l5.jpg" alt="CodeExplorer Layers 4 and 5 Semantic and Domain Ontology" width="100%" />
  </a>
</p>

Pre-resolved `u16` Tree-sitter CST grammars, SQL/Cypher/HCL/YAML/config parsers, and declarative framework & cloud SDK catalogs extract architectural semantics across **91 registered file parsers and 46 project manifest parsers** organized into 26 modular platform crates (full registry in [`docs/supported-languages.md`](./docs/supported-languages.md) and [code-explorer.app/architectures](https://code-explorer.app/architectures)):

| Language | Maturity | Files & Manifests | Representative Frameworks & Semantics |
| :--- | :--- | :--- | :--- |
| **C# / .NET** | Stable | `.cs`, `.razor`, `.asmx`, `.asax`, `.tt`, `.csproj`, `.sqlproj`, `.proj`, `.dcproj`, `.shproj`, `.sln`, `.slnx` | ASP.NET Core, Minimal APIs, WebForms/SOAP (`.asmx`/`.asax`), T4, gRPC, HttpClient, EF Core, Dapper, MassTransit, Wolverine, Hangfire, MediatR, AWS/GCP/Azure SDKs |
| **TypeScript / JS** | Stable | `.ts`, `.tsx`, `.js`, `.jsx`, `package.json`, `tsconfig.json`, `wrangler.*`, `deno.json*`, `rush.json` | NestJS (REST, GraphQL, DI, `@Module` cycles), Next.js, Express, Fastify, Hono, tRPC, Prisma, TypeORM, Kysely, BullMQ, Cloudflare/GCP/AWS/Azure SDKs |
| **Go** | Stable | `.go`, `.gohtml`, `go.mod` | Gin, Fiber, Echo, `net/http`, gRPC, Watermill, Asynq, Kafka-Go, GORM, `sqlx`, `sqlc`, Ent, Go Templates, GCP/AWS/Azure/Cloudflare SDKs |
| **Java & Groovy** | Stable | `.java`, `.groovy`, `.xhtml`, `.imports`, `.factories`, `pom.xml`, `build.gradle` | Spring Boot/Cloud (+ SPI `AutoConfiguration.imports` & `spring.factories`), Quarkus, Micronaut, JBoss Seam 2, JSF/Facelets, GWT/UiBinder, JPA/Hibernate, Liquibase, MyBatis, jOOQ, Kafka, OpenFeign, GCP/AWS/Azure SDKs |
| **Kotlin & Android** | Stable | `.kt`, `.kts`, `.aidl`, `.sqm`, `AndroidManifest.xml` | Spring, Ktor, Exposed, Room, SQLDelight, Android AIDL IPC, Coroutines, Retrofit/OkHttp, Hilt/Koin, Jetpack Compose, GCP/AWS/Azure SDKs |
| **Python** | Stable | `.py`, `.ipynb`, `.j2`, `.mako`, `pyproject.toml`, `requirements.txt`, `environment.yml` | FastAPI, Litestar, Django, Flask, Jinja2/Mako, Jupyter notebooks (Python/SQL cells), Conda, SQLAlchemy, Celery, Dramatiq, FastStream, Temporal, GCP/AWS/Azure & AI/Vertex SDKs |
| **Rust** | Stable | `.rs`, `Cargo.toml` | Axum, Actix Web, Tonic gRPC, Reqwest, SQLx, SeaORM, Diesel, Tokio, GCP/AWS/Azure SDKs |
| **PHP** | Stable | `.php`, `.blade.php`, `.twig`, `.phtml`, `.inc`, `composer.json` | Symfony, Laravel, Blade/Twig templates, Zend Framework 1 (PSR-0 & PSR-4), Kirby CMS, Doctrine ORM/DBAL, Nette Database, PDO, GCP/AWS/Azure PHP SDKs |
| **Perl** | Stable | `.pl`, `.pm`, `.t`, `cpanfile`, `Makefile.PL` | Packages, cron/CLI entrypoints, `DBI` SQL & heredoc lineage, `Switch`, `LWP::UserAgent`, `Mail::Sendmail` |
| **SQL, Cypher & KQL** | Stable | `.sql`, `.psql`, `.pks`, `.pkb`, `.tps`, `.tpb`, `.pls`, `.plsql`, `.sqm`, `.surql`, `.cypher`, `.kql` & embedded SQL | PostgreSQL/PL/pgSQL, Oracle PL/SQL packages/types/procedures/triggers, T-SQL, MySQL, SQLite/SQLDelight, SurrealQL, ClickHouse, BigQuery, OpenCypher (Neo4j/Memgraph), Azure KQL DDL & `READS_FROM` / `WRITES_TO` lineage |
| **Terraform / IaC / Proxies** | Stable | `.tf`, `.tofu`, `.bicep`, ARM `deploymentTemplate.json`, CloudFormation/SAM, AWS CDK, `Pulumi.yaml`, `serverless.yml`, `.service`/`.timer`, `.tpl`, `.jsonnet`, `nginx.conf`, `haproxy.cfg`, `envoy*.yaml`, `traefik.*` | Full AWS, Google Cloud, Azure, Cloudflare, Kubernetes/Helm, Systemd units, Jsonnet, Pulumi, Serverless Framework, and reverse-proxy ingress routing (`Ingress` -> upstream `ServiceCall`) |
| **CI/CD & Containers** | Stable | `.github/workflows/*`, `.gitlab-ci.yml`, `azure-pipelines.yml`, `.circleci/config.yml`, `cloudbuild*.yml`, `Jenkinsfile*`, `bitbucket-pipelines.yml`, Argo, `Dockerfile*`, `docker-compose*` | Job/step execution DAGs (`needs` / `waitFor`), GitOps workflows, container workloads, image classification, deploy targets |
| **ColdFusion** | Stable | `.cfc`, `.cfm`, `box.json` | Components, functions, `cfquery` SQL lineage, outbound HTTP calls |
| **+ 74 Additional Parsers** | Stable | C, C++ (`vcxproj`/Meson/vcpkg/Conan), COBOL, ABAP, Salesforce Apex, Delphi, R/Rmd, Julia, Fortran, Solidity, Move, SystemVerilog/Verilog, VHDL, Ruby/ERB, Elixir EEx/HEEx, Liquid/Tera/Mako, Handlebars/EJS/Eta, Swift, Dart, Scala (`*.sbt`), Elixir, Erlang, F#, Clojure, Haskell, OCaml, Zig, Lua, VB.NET, ObjC, Razor/Blazor/ASP, XAML/Avalonia, T4, JSF/JSP, Vue/Svelte/Astro, Android AIDL, WSDL/XSD, Proto, GraphQL, Thrift, Avro, OpenAPI, Prisma, Gherkin (`.feature`), HTTP (`.http`/`.rest`), Bicep, CloudFormation, K8s/Helm, Systemd, Jsonnet, Ansible, Nix, CMake, Make, Bazel/Starlark (`.bzlmod`), Rego, Shell (Bash/Fish/PowerShell/Batch), Android XML, Markdown, DotEnv, Properties/INI, JSON/Webmanifest, TOML, YAML, XML, dbt | Full 91-file / 46-project parser registry in [`docs/supported-languages.md`](./docs/supported-languages.md) |

### Pluggable YAML Detectors & Coverage Diagnostics (`ce doctor` & `ce detector`)

When onboarding legacy or internal stacks, `ce doctor --gaps` audits `.ce/graph.db` and the file tree to surface unhandled file extensions, unrecognized XML dialects, unmatched framework packages, and modules missing expected endpoints or database lineage (use `--report --anonymize` for NDA-safe sharing).

Teams and AI agents can close Layer-4 framework gaps without recompiling `ce` by dropping declarative YAML detectors into `.ce/detectors/*.yaml` (or `~/.ce/detectors/*.yaml`):

```yaml
schema_version: 1
id: internal-rpc-bus
name: Internal RPC & Event Bus
languages: [java, kotlin]
library_role: messaging
packages: ["com.acme.platform:rpc-bus*"]
messaging_brokers:
  - protocol: acme-bus
    listener_annotations: [BusSubscriber]
    producer_annotations: [BusPublisher]
    publish_methods: [publishEvent]
```

Run `ce detector schema --template` to scaffold a detector, `ce detector validate --strict` to check ontology and regex safety, and `ce scan` to re-index automatically when detector files change.

---

## Benchmarks

- **`3.8×–11.8×` faster indexing, `3.1×` smaller DB & `30×` faster MCP startup** vs Google Cloud `SpannerCG` across `7` OSS repos (`twenty` 2.49M LOC: `31.1 s` / `448 MB` vs `3m 14s` / `1.37 GB`; `100%` vs `67%` L1–L3 recall, `97.1%` vs `0%` SQL/queues) — [Case 12](./benchmarks/12-code-explorer-vs-spannercg/README.md).
- **Up to `68.8×` faster indexing & `216×` faster incremental updates** vs `code-review-graph` (`laravel`: `3.88 s` / `63 MB` vs `4m 27s` / `858 MB`; `fastapi`: `0.72 s` vs `40.44 s`) — [Case 11](./benchmarks/11-code-explorer-vs-code-review-graph/README.md).
- **`25×` fewer tokens & `7×` faster** on a 324-service enterprise audit vs `ripgrep` (`100%` vs `82%` recall, `0` missed services) — [Case 02](./benchmarks/02-enterprise-microservices-deep-audit/README.md).
- **`2.40×` fewer input tokens & `1.61×` faster** on zero-spoiler feature coding in `twentyhq/twenty` (`36.8k` files, zero architectural cheatsheets), passing `15/15` specs & `12/12` architectural gates while `Bare` shipped a cross-module `SIG-TWENTY-003` breach — [Case 09](./benchmarks/09-zero-spoiler-context-pack-vs-bare-agent/README.md).
- **`100%` code recall & `97.5%` DB/queue recall** across `371` ground-truth items (`19×` faster than `Graphify`, `2.5–3.3×` faster than `codebase-memory-mcp`) — [Cases 03](./benchmarks/03-code-explorer-vs-codebase-memory-mcp/README.md) & [04](./benchmarks/04-code-explorer-vs-graphify/README.md).

Full methodology, raw transcripts, and all 13 reproducible case studies: **[Benchmarking 8 Open-Source AI Code Graphs](https://code-explorer.app/blog/engineering/benchmarking-ai-code-graphs)** · **[`benchmarks/README.md`](./benchmarks/README.md)** · **[code-explorer.app/benchmarks](https://code-explorer.app/benchmarks)**.

---

## Scope, Limitations & Privacy

### Where It Fits
* Compared to LSP and SCIP indexers (`Sourcegraph`, `Serena`), which give compiler-exact symbol resolution and single-language refactoring edits, CodeExplorer maps cross-service architecture (endpoints, queues, SQL lineage, blast radius) and works well alongside an LSP server.
* Compared to security CPGs (`CodeQL`, `Joern`), CodeExplorer needs no build step and indexes polyglot services into one graph, though it is not an interprocedural taint or vulnerability scanner.
* Compared to single-language architecture test libraries (`ArchUnit`, `NetArchTest`, `dependency-cruiser`), one Cypher query language checks boundaries across all languages, services, and databases at once.

### Limitations
Analysis is static: reflection, dynamic dispatch, and URLs or topic names assembled at runtime can be missed, though string constants and simple concatenations are resolved. Call resolution relies on Tree-sitter syntax, imports, and DI bindings rather than full compiler type-checking, and cross-service edges are resolved within one indexed workspace (monorepo or multi-repo parent folder).

### Building from Source (Rust)
```bash
cargo build --release --manifest-path cli/Cargo.toml -p ce-cli
```

### Privacy & License
All parsing, indexing, Cypher execution, gate checks, and MCP requests run locally against `.ce/graph.db` with zero telemetry. Every platform VSIX ships with the native `ce` binary bundled inside and makes zero runtime download requests.

Released under the [MIT License](LICENSE).
