# CodeExplorer — See Your Architecture and Control It Deterministically

**CodeExplorer** gives you and your coding agent the ability to see your architecture and control it deterministically. It turns any codebase into a live, always-up-to-date map of how your services, APIs, queues, and data actually connect — helping teams onboard faster, catch architectural drift before it reaches production, and give AI coding assistants (`Claude Code`, `Cursor`, `GitHub Copilot`, `Windsurf`, `Antigravity`, `Gemini CLI`) accurate system-wide context without your code ever leaving your machine.

1. **Live Architecture Maps (`VS Code`)** — See how microservices, HTTP/gRPC/GraphQL endpoints, message flows, cloud infrastructure, and database tables actually connect straight from source code, replacing stale hand-drawn diagrams.
2. **Accurate Context for AI Agents (`CLI & MCP`)** — Give coding agents exact call chains, blast radius, creation-time evidence, and SQL/ORM data lineage across 19 MCP tools so they make safer edits on complex repositories instead of grepping blindly across files.
3. **Deterministic Architecture Guardrails (`Invariant Gates`)** — Enforce cross-service, layer, security, and data-ownership rules automatically in VS Code and CI, with baseline ratcheting so teams block net-new violations immediately on existing brownfield code.

Under the hood, CodeExplorer runs **100% locally** via a platform-bundled native Rust engine (`ce`) backed by a single local SQLite database (`.ce/graph.db`) with a built-in Cypher query engine — zero cloud dependencies, zero Docker containers, and zero telemetry.

<p align="center">
  <img src="https://raw.githubusercontent.com/vmikhailov/code-explorer/main/media/all_services.png" alt="CodeExplorer Macro Service Topology & Concentric Orbits" width="100%" />
</p>
<p align="center">
  <em>Macro service topology projected across concentric architectural tiers with transitive message-broker routing.</em>
</p>

---

## Why CodeExplorer? (Plain AI + `ripgrep` vs. CodeExplorer Graph)

As codebases grow past ~150k LOC, AI coding agents hit a context saturation wall: they run dozens of blind `grep` searches, burn millions of tokens, hallucinate boundaries, and cut architectural corners in 1,000-line PRs.

CodeExplorer replaces blind text search with a **deterministic architectural knowledge graph** across **91 file parsers and 46 project manifest formats**, paired with **executable architectural gates**.

### Enterprise Benchmark (324 Microservices, ~14,000 Files)

| Metric | Plain AI Agent (`ripgrep` + file reads) | AI Agent + **CodeExplorer MCP** | Improvement |
| :--- | :--- | :--- | :--- |
| **Analysis Time** | 30 min | **< 4 min** | **7.6× faster** |
| **Token Consumption** | 17.2M tokens | **393K tokens** | **44× fewer tokens** |
| **Agent Effort** | 142 shell commands, 114 file reads, 14 scripts | **18 graph queries, 0 file reads** | **Deterministic** |
| **Blast-Radius Recall** | 82% *(missed 9 services behind env vars)* | **100% recall** *(all services & DB tables found)* | **Zero missed services** |

---

## 1. Model Context Protocol (MCP) Server for AI Agents

When you run **`CodeExplorer: Initialize & Scan Workspace`**, the extension automatically indexes your repository and provisions agent configurations (`.mcp.json`, `CLAUDE.md`, `.cursor/mcp.json`, `.github/copilot-instructions.md`) so your AI coding assistant immediately gains architectural vision:

| MCP Tool | What It Gives Your AI Agent |
| :--- | :--- |
| `get_task_context` | Builds a one-shot task subgraph with focal symbols, call chains, SQL table owners, active gates, and a surgical file read plan. |
| `get_architecture_map` | Instant helicopter view of all services, projects, databases, message queues, and ingress/egress endpoints in `<1,000` tokens. |
| `analyze_code_impact` | Multi-hop downstream blast radius before refactoring an interface, class, endpoint, or contract. |
| `inspect_data_lineage` | Traces every service, ORM entity (EF Core, Dapper, Prisma, JPA, SQLAlchemy), and raw SQL query reading or writing a database table. |
| `get_call_chain` | End-to-end call graph across methods, controllers, gRPC handlers, and background consumers. |
| `get_project_dependencies` | Inbound and outbound project references, Cargo/npm/NuGet/Maven/Go/PyPI packages, and layer dependencies. |
| `execute_custom_read_cypher` | Executes read-only **Cypher** queries (`MATCH (s:Service)-[:WRITES_TO]->(t:Table) RETURN s.name, t.name`) or saved `.ce/queries/` templates directly over SQLite. |

---

## 2. Semantic Invariant Gates (SIG) & Ratchet Baselines

Human reviewers cannot manually verify architectural purity across 1,000-line AI-generated Pull Requests. **Semantic Invariant Gates (SIG)** enforce executable architectural rules written in Cypher over the codebase graph — both live inside the VS Code **Gates** dock and in CI/CD (`ce gate check`).

* **58 Built-In Starter Gates** across 5 dimensions:
  * **Boundaries (`SIG-P-B-*`)**: Clean Architecture layer isolation, cyclic dependency detection, cross-domain database access prevention.
  * **Integrity & Security (`SIG-M-I-*`, `SIG-S-*`)**: Hardcoded credentials/endpoints, unauthenticated routes, SQL injection sinks, missing resilience policies.
  * **Data Lineage (`SIG-D-*`)**: Orphaned tables, shared-database coupling across microservices, dual-write anti-patterns.
  * **Runtime Parity (`SIG-R-*`)**: Dead endpoints, unconsumed message broker topics, DI registration mismatches.
* **Ratchet Baselines (Adopt on Legacy Codebases in 10 Seconds)**:
  * Baseline existing technical debt with one click in the **Gates** panel (`Update Baseline`).
  * CodeExplorer tracks `baselined_violations` vs. `new_violations`: legacy debt won't block your build, **any new violation introduced by an AI agent or developer immediately fails the gate**, and fixing old violations automatically tightens the ratchet.

```yaml
id: SIG-CUSTOM-001
name: No Direct Controller-to-Database Access
severity: error
description: Controllers must not bypass Application/Domain services to query SQL tables directly.
query: |
  MATCH (c:Type)-[:DECLARES]->(m:Function)-[:CALLS*1..2]->(q)-[:READS_FROM|WRITES_TO]->(t:Table)
  WHERE c.name ENDS WITH 'Controller'
  RETURN c.name AS controller, m.name AS method, t.name AS table, c.file_path AS file
```

<p align="center">
  <img src="https://raw.githubusercontent.com/vmikhailov/code-explorer/main/media/selected_services.png" alt="Focused Sub-Graph Neighborhood & Custom Orbits" width="100%" />
</p>
<p align="center">
  <em>Focused sub-graph inspection isolating a service neighborhood, custom orbits, and transitive dependencies.</em>
</p>

---

## 3. Interactive Architecture Cockpit in VS Code

* **Multiple Topology & Infrastructure Projections**:
  * **Architecture Map (`Off | By Role | By Domain`)**: 2D interactive graph with Concentric Orbits (with automatic icon, orbit, and font sizing), Swimlanes, Dependency Matrix, and **Mermaid** (Dagre / ELK Layered / ELK Force) layouts. Switch seamlessly between flat projects, deterministic role clusters, and your team's business domains (encapsulating private databases/topics while surfacing cross-domain calls and shared infrastructure).
  * **Business Domain Identification Studio**: Connect your own IDE model (Copilot, Antigravity, Claude Code, Codex CLI, or OpenAI-compatible / Ollama endpoint) to CodeExplorer's local read-only MCP server (`0` source lines uploaded) to propose business domains. Refine them in List or folder-Tree views with sorting, `Ctrl`/`Shift` multi-select, and drag-and-drop, then commit to `.ce/domains.json`.
  * **Project Flow & C1 Context**: Focused upstream/downstream dependency columns for any selected service or library, surfacing HTTP/gRPC endpoints, databases, external APIs, and message topics.
  * **Deployment & Infrastructure Map**: Nested cloud zones for AWS, Google Cloud (GCP), Azure, Cloudflare, Kubernetes/Helm, Pulumi, Serverless, Reverse Proxies, and Docker Compose organized into Edge & Ingress, Workloads & Compute, Data & Messaging, and Storage & Secrets layers with click-to-trace highlighting.
  * **CI/CD Pipeline Map**: Execution DAGs across GitHub Actions, GitLab CI, Azure Pipelines, CircleCI, Google Cloud Build, Jenkins, Bitbucket Pipelines, Argo Workflows, and ArgoCD.
  * **Ontology Explorer**: Live interactive browser of your workspace's active node kinds, relationship types, and counts.
* **Contextual Inspector Sidebar**:
  * Automatically adapts to the active view (**Architecture**, **CI/CD & Deployment Flow**, or **Ontology**) to inspect inbound/outbound calls, SQL table lineage, message topics, cloud descriptors, and direct source jumps — plus **Orbits**, **Hidden**, and **Gates** panels.
* **Transitive Broker Contraction**: When intermediate Kafka/RabbitMQ/SQS/Pub/Sub broker nodes are hidden, CodeExplorer synthesizes dashed producer-to-consumer edges so async event flows stay visible.
* **Cypher Query Bar**: Filter and highlight live subgraphs using Cypher queries directly from the cockpit toolbar.

<p align="center">
  <img src="https://raw.githubusercontent.com/vmikhailov/code-explorer/main/media/project_flow.png" alt="Project Flow, Service Cards & C1 Context" width="100%" />
</p>
<p align="center">
  <em>Project Flow view showing upstream callers, exposed endpoints, downstream services, and database/broker lineage.</em>
</p>

---

## Getting Started

1. Open any workspace folder in VS Code, Cursor, Windsurf, or VSCodium.
2. Open the **CodeExplorer** view from the Activity Bar or click **`Code Graph`** in the status bar.
3. Click **`Initialize & Scan Workspace`** — CodeExplorer bundles the native `ce` binary for Windows (`x64`/`arm64`), macOS (`arm64`/`x64`), and Linux (`x64`/`arm64`), builds `.ce/graph.db`, and configures MCP for your AI agents.
4. Explore interactive diagrams under **Architecture Diagrams** or enforce architectural rules under **Semantic Invariant Gates**.

---

## Polyglot Language & Framework Coverage

* **C# / .NET** (`.cs`, `.razor`, `.asmx`, `.asax`, `.tt`, `.csproj`, `.sqlproj`, `.proj`, `.dcproj`, `.shproj`, `.sln`, `.slnx`): Tree-sitter CST & UAST, ASP.NET Core, Minimal APIs, WebForms/SOAP, T4, gRPC, EF Core, Dapper, MassTransit, MediatR, Azure/AWS/GCP SDKs & AWS CDK
* **TypeScript / JavaScript** (`.ts`, `.tsx`, `.js`, `.jsx`, `package.json`, `wrangler.*`): NestJS, Express, Next.js, React, Vue, Angular, Svelte, Prisma, TypeORM, Drizzle, Cloudflare/GCP/AWS/Azure SDKs & AWS CDK
* **Java** (`.java`, `.imports`, `.factories`, `pom.xml`, `build.gradle`): Spring Boot (+ SPI `AutoConfiguration.imports` & `spring.factories`), Spring Cloud, Feign, Kafka, RabbitMQ, Hibernate/JPA, JDBC, GCP/AWS/Azure SDKs & AWS CDK
* **Kotlin & Android** (`.kt`, `.kts`, `.aidl`, `.sqm`, `AndroidManifest.xml`): Spring Boot, Ktor, Android Components, AIDL IPC & Intents, SQLDelight, Retrofit, Room, gRPC, Hilt/Koin, Jetpack Compose, GCP/AWS/Azure SDKs
* **Python** (`.py`, `pyproject.toml`, `requirements.txt`): FastAPI, Flask, Django, SQLAlchemy, Celery, `requests`, `httpx`, `aiohttp`, GCP/AWS/Azure, AWS CDK & Vertex AI SDKs
* **Go** (`.go`, `go.mod`): Gin, Fiber, Echo, Chi, `net/http`, gRPC, `database/sql`, `pgx`, GORM, GCP/AWS/Azure/Cloudflare SDKs & AWS CDK
* **Rust** (`.rs`, `Cargo.toml`): Axum, Actix Web, Tonic gRPC, Reqwest, SQLx, SeaORM, Diesel, Tokio, GCP/AWS/Azure SDKs
* **PHP** (`.php`, `.phtml`, `.inc`, `composer.json`): Symfony, Laravel, Zend Framework 1, Kirby CMS, Doctrine ORM/DBAL, Nette Database, PDO, Smarty/Twig, GCP/AWS/Azure PHP SDKs
* **Perl** (`.pl`, `.pm`, `.t`, `cpanfile`): Packages, cron/CLI entrypoints, `DBI` SQL lineage, `Switch`, `LWP::UserAgent`, `Mail::Sendmail`
* **Terraform / IaC / Cloud** (`.tf`, `.tofu`, `.bicep`, ARM `deploymentTemplate.json`, CloudFormation/SAM, AWS CDK, `.service`/`.timer`, `.tpl`, `.jsonnet`): Full Google Cloud, AWS, Microsoft Azure, Cloudflare & Kubernetes/Helm catalogs
* **SQL, Cypher & KQL Lineage** (`.sql`, `.psql`, `.tps`, `.tpb`, `.sqm`, `.surql`, `.cypher`, `.kql` & embedded SQL strings): T-SQL, PostgreSQL, MySQL, SQLite/SQLDelight, SurrealQL, Oracle PL/SQL, ClickHouse, BigQuery, Cypher, Azure KQL
* **ColdFusion / CFML** (`.cfc`, `.cfm`, `box.json`): Components, `cfquery` SQL lineage, `cfhttp`, wirebox DI
* **+ 79 Additional File & Manifest Parsers** ([full 91-file / 46-project parser registry](https://github.com/vmikhailov/code-explorer/blob/main/docs/supported-languages.md)): C, C++ (`vcxproj`/Meson/vcpkg/Conan), COBOL, ABAP, Salesforce Apex, Delphi, R/Rmd, Julia, Fortran, Solidity, Move, SystemVerilog/Verilog, VHDL, Ruby/ERB, Elixir EEx/HEEx, Jinja2/Django/Liquid/Tera/Mako, Laravel Blade, Symfony Twig, Go Templates, Handlebars/EJS/Eta, Swift, Dart/Flutter, Scala (`*.sbt`), Elixir/Phoenix, Erlang, F#, Clojure, Haskell, OCaml, Zig, Lua, VB.NET, Objective-C, Razor/Blazor/ASP, XAML/Avalonia, T4, JSF/JSP, Spring SPI, Vue/Svelte/Astro SFCs, Android AIDL, Jupyter Notebooks, PL/SQL, Cypher, KQL, Gherkin (`.feature`), HTTP (`.http`/`.rest`), WSDL/XSD, Protobuf/gRPC, GraphQL, Thrift, Avro, OpenAPI/AsyncAPI, Prisma, Bicep, Azure ARM, CloudFormation/SAM, Pulumi, Serverless Framework, Kubernetes/Helm (`.tpl`), Systemd, Jsonnet, Ansible, Docker/Compose, Nginx/HAProxy/Envoy/Traefik reverse proxies, GitHub/GitLab/Azure/CircleCI/Google Cloud Build/Jenkins/Bitbucket/Argo CI, Nix, CMake, Make, Bazel/Starlark (`.bzlmod`), Deno, Rush, Conda, OPA Rego, Bash/Fish/PowerShell/Batch, Android XML, Markdown, DotEnv, Properties/INI, JSON/Webmanifest, TOML, YAML, XML, dbt

---

## Extension Settings

| Setting | Default | Description |
| :--- | :--- | :--- |
| `codeExplorer.executablePath` | `""` | Custom path to the `ce` binary. Leave empty to use the native binary bundled inside the extension. |
| `codeExplorer.serverPort` | `0` | Port for the local CodeExplorer server (`0` assigns an ephemeral port automatically). |
| `codeExplorer.idleTimeout` | `60` | Seconds of inactivity before the background server process stops when no panels are open. |

---

## Links & Documentation

* **Website & Interactive Playground**: [https://code-explorer.app](https://code-explorer.app)
* **Supported Languages & Formats (91 File / 46 Project Parsers)**: [`docs/supported-languages.md`](https://github.com/vmikhailov/code-explorer/blob/main/docs/supported-languages.md)
* **GitHub Repository & Benchmarks**: [https://github.com/vmikhailov/code-explorer](https://github.com/vmikhailov/code-explorer)
* **Homebrew Tap (macOS & Linux)**: [`vmikhailov/tap/ce`](https://github.com/vmikhailov/homebrew-tap)
* **License**: MIT

