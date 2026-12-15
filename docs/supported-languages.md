# Supported Languages & Formats Registry

CodeExplorer v2 (`ce`) ships **80 registered file parsers** and **46 project/manifest parsers** organized across **26 modular `ce-parser-*` platform crates** (`ce-parser-dotnet`, `ce-parser-jvm`, `ce-parser-js`, `ce-parser-python`, `ce-parser-go`, `ce-parser-rust`, `ce-parser-cpp`, `ce-parser-apple`, `ce-parser-beam`, `ce-parser-php`, `ce-parser-ruby`, `ce-parser-dart`, `ce-parser-lua`, `ce-parser-perl`, `ce-parser-haskell`, `ce-parser-ocaml`, `ce-parser-zig`, `ce-parser-abap`, `ce-parser-cobol`, `ce-parser-coldfusion`, `ce-parser-scientific`, `ce-parser-enterprise`, `ce-parser-web3`, `ce-parser-hdl`, `ce-parser-common`, `ce-parser-infra`), backed by pre-resolved `u16` Tree-sitter CST kind tables and pure-Rust UAST/YAML/DSL extractors.

Verified against a **912-repository** real-world open-source benchmark suite (`912 / 912` passing, `0` crashes, `0` timeouts).

---

## 1. OOP & Application Languages (20 file parsers)

| # | Language / Format | Extensions / Path Matchers | Parser Engine | Layer 2 Build Manifests | Key Graph Entities |
|---:|---|---|---|---|---|
| 1 | **ABAP / ABAP Objects** | `.abap` (`.clas.abap`, `.intf.abap`, `.prog.abap`, `.fugr.abap`) | Pure Rust | `.abapgit.xml` | `Type`, `Function`, `EntryPoint`, `Table` (OpenSQL), `ExternalService`, `InheritsFrom`, `Calls` |
| 2 | **Salesforce Apex** | `.cls`, `.trigger` | Pure Rust | `sfdx-project.json` | `Type`, `Function`, `Endpoint` (`@RestResource`/`@Http*`), `EntryPoint` (triggers), `Table` (SOQL/DML), `ExternalService`, `Topic` (`EventBus`) |
| 3 | **C#** | `.cs` | `tree-sitter-c-sharp` | `.csproj`, `.sln`, `.slnx` | `Type`, `Function`, `Member`, `Endpoint`, `Table`, `Query`, `Topic`, `ExternalService`, `Job`, `EntryPoint` |
| 4 | **Razor / Blazor / WebForms** | `.razor`, `.cshtml`, `.aspx`, `.ascx` | Razor + `tree-sitter-c-sharp` (`@code`) | `.csproj` | `Type`, `Endpoint` (`@page`), `Function`, `Renders`, `DependsOn` (`@inject`/`@model`), `InheritsFrom` |
| 5 | **XAML / Avalonia AXAML** | `.xaml`, `.axaml` | Pure Rust | `.csproj` | `Type` (`x:Class`), `Renders`, `Calls` (events/`Command`), `DependsOn` (`x:DataType`, `clr-namespace`) |
| 6 | **C++** | `.cpp`, `.cc`, `.cxx`, `.hpp`, `.hh`, `.hxx`, `.inl` | `tree-sitter-cpp` | `CMakeLists.txt`, `*.vcxproj`, `meson.build`, `vcpkg.json`, `conanfile.*` | `Type`, `Function`, `InheritsFrom`, `Calls`, `DependsOn` |
| 7 | **Dart / Flutter** | `.dart` | `arborium-dart` | `pubspec.yaml` | `Type`, `Function`, `EntryPoint`, `Endpoint`, `ExternalService`, `InheritsFrom`, `Calls` |
| 8 | **Delphi / Object Pascal** | `.pas`, `.dpr`, `.dpk`, `.pp`, `.lpr` | Pure Rust | `*.dproj` | `Type`, `Function`, `Table` (embedded SQL), `ExternalService` (`IdHTTP`/`RESTClient`), `InheritsFrom`, `Calls` |
| 9 | **Groovy / Gradle** | `.groovy`, `.gradle`, `.gvy` | `arborium-groovy` | `build.gradle` | `Type`, `Function`, `EntryPoint`, `Endpoint`, `ExternalService`, `InheritsFrom`, `Calls` |
| 10 | **TypeScript / JavaScript** | `.ts`, `.tsx`, `.mts`, `.cts`, `.js`, `.jsx`, `.mjs`, `.cjs` | `tree-sitter-typescript` / `javascript` | `package.json`, `tsconfig.json`, `wrangler.*`, `project.json`, `deno.json*`, `rush.json` | `Type`, `Function`, `Member`, `Endpoint`, `Table`, `Query`, `Topic`, `ExternalService`, `EntryPoint` |
| 11 | **SFC (Vue / Svelte / Astro)** | `.vue`, `.svelte`, `.astro` | SFC + `tree-sitter-ts/js` | `package.json` | `Type`, `Function`, `Renders`, `Calls`, `DependsOn` |
| 12 | **Python** | `.py`, `.pyi` | `tree-sitter-python` | `pyproject.toml`, `requirements.txt`, `environment.yml` (Conda) | `Type`, `Function`, `Endpoint`, `Table`, `Query`, `Topic`, `ExternalService`, `Job`, `EntryPoint` |
| 13 | **Java** | `.java` | `tree-sitter-java` | `pom.xml`, `build.gradle` | `Type`, `Function`, `Member`, `Endpoint`, `Table`, `Query`, `Topic`, `ExternalService`, `Job`, `EntryPoint` |
| 14 | **JVM Views (JSF/Facelets & JSP)** | `.xhtml`, `.jsp`, `.jspx` | Pure Rust | `pom.xml`, `build.gradle` | `Type`, `DependsOn` (templates/imports/beans), `Calls` (`#{bean.method}`) |
| 15 | **Kotlin** | `.kt`, `.kts` | `tree-sitter-kotlin-ng` | `build.gradle.kts`, `pom.xml` | `Type`, `Function`, `Endpoint`, `Table`, `Topic`, `ExternalService`, `EntryPoint` |
| 16 | **Objective-C / ObjC++** | `.m`, `.mm` | `arborium-objc` | `Package.swift`, `CMakeLists.txt` | `Type`, `Function`, `Member`, `EntryPoint`, `ExternalService`, `InheritsFrom`, `Calls` |
| 17 | **PHP** | `.php`, `.phtml`, `.inc` | `tree-sitter-php` | `composer.json` | `Type`, `Function`, `Endpoint`, `Table`, `Topic`, `ExternalService` |
| 18 | **Ruby** | `.rb`, `.rake` | `tree-sitter-ruby` | `Gemfile` | `Type`, `Function`, `Endpoint`, `Table`, `ExternalService`, `InheritsFrom` |
| 19 | **Swift** | `.swift` | `tree-sitter-swift` | `Package.swift` | `Type`, `Function`, `ExternalService`, `InheritsFrom`, `Calls` |
| 20 | **VB.NET** | `.vb` | `arborium-vb` | `.vbproj`, `.sln`, `.slnx` | `Type`, `Function`, `Member`, `EntryPoint`, `Endpoint`, `ExternalService`, `InheritsFrom` |

---

## 2. Systems, Procedural, Scientific, Web3 & HDL Languages (15 file parsers)

| # | Language | Extensions / Path Matchers | Parser Engine | Layer 2 Build Manifests | Key Graph Entities |
|---:|---|---|---|---|---|
| 21 | **C** | `.c`, `.h` | `tree-sitter-c` | `CMakeLists.txt`, `*.vcxproj`, `meson.build`, `vcpkg.json`, `conanfile.*` | `Type`, `Function`, `Calls`, `DependsOn` |
| 22 | **COBOL** | `.cob`, `.cbl`, `.cpy`, `.cobol` | `arborium-cobol` + fixed/free-format pass | COBOL project layout | `Type` (`PROGRAM-ID`), `EntryPoint`, `Function`, `Table` (`EXEC SQL`), `Calls` (`CALL`/`PERFORM`/`EXEC CICS`), `DependsOn` (`COPY`) |
| 23 | **Go** | `.go` | `tree-sitter-go` | `go.mod` | `Type`, `Function`, `Endpoint`, `Table`, `Query`, `Topic`, `ExternalService`, `EntryPoint` |
| 24 | **Rust** | `.rs` | `tree-sitter-rust` | `Cargo.toml` | `Type`, `Function`, `Endpoint`, `Table`, `Query`, `Topic`, `ExternalService`, `EntryPoint` |
| 25 | **Zig** | `.zig` | `arborium-zig` | `build.zig.zon`, `build.zig` | `Type`, `Function`, `EntryPoint`, `Calls`, `DependsOn` |
| 26 | **Lua** | `.lua` | `arborium-lua` | `*.rockspec` | `Function`, `ExternalService`, `Calls`, `DependsOn` |
| 27 | **Perl** | `.pl`, `.pm`, `.t` | `ts-parser-perl` | `cpanfile`, `Makefile.PL` | `Type`, `Function`, `Endpoint`, `Table`, `Calls` |
| 28 | **ColdFusion / CFML** | `.cfm`, `.cfc`, `.cfml` | Pure Rust | `box.json` | `Type`, `Function`, `Endpoint`, `Table`, `Query` |
| 29 | **R / R Markdown** | `.r`, `.R`, `.rmd`, `.Rmd` | Pure Rust + SQL chunk splice | `DESCRIPTION` | `Type` (R6/S4), `Function`, `Endpoint` (Plumber), `Table` (DBI/SQL chunks), `ExternalService` (`httr`/`httr2`), `DependsOn` |
| 30 | **Julia** | `.jl` | Pure Rust | `Project.toml` | `Type`, `Function`, `Endpoint` (Genie), `Table` (LibPQ/DBInterface), `ExternalService` (`HTTP`), `DependsOn` |
| 31 | **Fortran** | `.f90`, `.f95`, `.f03`, `.f08`, `.f`, `.for`, `.fpp` | Pure Rust | `fpm.toml` | `Type` (derived types), `Function` (subroutines/functions/programs), `Calls`, `DependsOn` |
| 32 | **Solidity** | `.sol` | Pure Rust | `foundry.toml` | `Type` (contracts/interfaces/libraries), `Function`, `Endpoint` (`external` RPC), `Topic` (`event`), `InheritsFrom`, `Calls` |
| 33 | **Move (Aptos / Sui)** | `.move` | Pure Rust | `Move.toml` | `Type` (structs), `Function`, `Endpoint` (`entry fun` RPC), `Calls`, `DependsOn` |
| 34 | **SystemVerilog / Verilog** | `.sv`, `.v`, `.svh`, `.vh` | Pure Rust | — | `Type` (modules/interfaces/packages), `Function` (functions/tasks), `Instantiates` (hardware submodules), `DependsOn` |
| 35 | **VHDL** | `.vhd`, `.vhdl` | Pure Rust | — | `Type` (entities/architectures/packages), `Function` (functions/procedures), `Instantiates` (component/entity instances), `DependsOn` |

---

## 3. Functional Languages (7 file parsers)

| # | Language | Extensions / Path Matchers | Parser Engine | Layer 2 Build Manifests | Key Graph Entities |
|---:|---|---|---|---|---|
| 36 | **Clojure / ClojureScript** | `.clj`, `.cljs`, `.cljc` | `arborium-clojure` | `deps.edn`, `project.clj` | `Type`, `Function`, `EntryPoint`, `Endpoint`, `ExternalService`, `Calls`, `DependsOn` |
| 37 | **Elixir** | `.ex`, `.exs` | `arborium-elixir` | `mix.exs` | `Type`, `Function`, `Endpoint` (Phoenix), `Table` (Ecto), `ExternalService`, `Calls` |
| 38 | **Erlang** | `.erl`, `.hrl` | `arborium-erlang` | `mix.exs` | `Type`, `Function`, `InheritsFrom` (`-behaviour`), `ExternalService`, `Calls` |
| 39 | **F#** | `.fs`, `.fsi`, `.fsx` | `arborium-fsharp` | `.fsproj`, `.sln`, `.slnx` | `Type`, `Function`, `EntryPoint`, `Endpoint` (Giraffe/Saturn), `ExternalService`, `InheritsFrom` |
| 40 | **Haskell** | `.hs` | `arborium-haskell` | `*.cabal`, `package.yaml` | `Type`, `Function`, `EntryPoint`, `ExternalService`, `DependsOn` |
| 41 | **OCaml** | `.ml`, `.mli` | `arborium-ocaml` | `dune-project`, `dune` | `Type`, `Function`, `ExternalService`, `DependsOn` |
| 42 | **Scala** | `.scala`, `.sc` | `tree-sitter-scala` | `build.sbt` | `Type`, `Function`, `Endpoint`, `InheritsFrom`, `Calls` |

---

## 4. Server-Side HTML Templates (6 file parsers)

All 6 template parsers extract template inheritance/includes (`DependsOn`), macros/sections/defines (`Function`), HTML `<form action>` & HTMX `hx-*` calls (`ExternalService` / `RelativeRoute` late-bound to backend `Endpoint`s), and splice inline `<script>` / host-language blocks into native UAST.

| # | Template Engine | Extensions / Path Matchers | Parser Engine | Key Graph Entities |
|---:|---|---|---|---|
| 43 | **Jinja2 / Django Templates** | `.j2`, `.jinja`, `.jinja2`, `templates/**/*.html` | Pure Rust + TS splice | `Function` (`macro`), `ExternalService` (forms/HTMX/`url_for`), `DependsOn` (`extends`/`include`) |
| 44 | **Laravel Blade** | `*.blade.php` | Pure Rust + PHP/TS splice | `Function` (`@section`), `ExternalService` (forms/HTMX/`route`), `DependsOn` (`@extends`/`@include`) |
| 45 | **Symfony Twig** | `.twig` | Pure Rust + TS splice | `Function` (`macro`), `ExternalService` (forms/HTMX/`path`), `DependsOn` (`extends`/`include`) |
| 46 | **Ruby ERB** | `.erb`, `.rhtml` | Pure Rust + Ruby/TS splice | `ExternalService` (forms/HTMX), `DependsOn` (`render partial`), inline Ruby calls |
| 47 | **Go HTML Templates** | `.tmpl`, `.gohtml`, `.gotmpl` | Pure Rust + TS splice | `Function` (`define`), `ExternalService` (forms/HTMX), `DependsOn` (`template`) |
| 48 | **Handlebars / Mustache / EJS / Nunjucks** | `.hbs`, `.handlebars`, `.mustache`, `.ejs`, `.njk` | Pure Rust + TS splice | `Function` (macros/blocks), `ExternalService` (forms/HTMX), `DependsOn` (partials/includes) |

---

## 5. Infrastructure, Proxies, CI/CD, Contracts, Data, Notebooks & Config (32 file parsers)

| # | Format / Language | Extensions / Path Matchers | Parser Engine | Key Graph Entities |
|---:|---|---|---|---|
| 49 | **Terraform / OpenTofu / HCL** | `.tf`, `.hcl`, `.tofu`, `.tfvars`, `terragrunt.hcl` | Pure Rust HCL | `Cloud`, `CloudResource`, `Database`, `DataSet`, `Table`, `Topic`, `Endpoint`, `Job`, `Policy`, `Project` |
| 50 | **Azure Bicep** | `.bicep`, `.bicepparam` | `tree-sitter-bicep` | `CloudResource`, `Database`, `Topic` |
| 51 | **AWS CloudFormation / SAM** | `.template`, CFN/SAM `.yaml`/`.yml`/`.json` | `serde_yaml` | `CloudResource`, `Table`, `Database`, `Topic`, `Endpoint` |
| 52 | **Pulumi** | `Pulumi.yaml`, `Pulumi.yml`, `Pulumi.*.yaml` | `serde_yaml` | `Project`, `CloudResource`, `Database`, `Table`, `Topic` |
| 53 | **Serverless Framework** | `serverless.yml`, `serverless.yaml`, `serverless.*.yml` | `serde_yaml` | `Project`, `CloudResource`, `Endpoint`, `Topic`, `Job`, embedded CFN `Database`/`Table` |
| 54 | **Ansible** | `playbooks/*.yml`, `tasks/*.yml`, `handlers/*.yml`, `site.yml`, `playbook.yml`, `converge.yml` | `serde_yaml` | `Job`, `Function`, `DependsOn` (roles & task includes) |
| 55 | **Kubernetes / Helm / Kustomize** | K8s YAML, `Chart.yaml`, `kustomization.yaml` | `serde_yaml` | `CloudResource`, `Ingress`, `Exposes` |
| 56 | **Docker / Docker Compose** | `.dockerfile`, `.containerfile`, `Dockerfile*`, `docker-compose*.yml/.yaml` | Pure Rust / `serde_yaml` | `Container`, `CloudResource`, `Database`, `Service` |
| 57 | **CI/CD & GitOps Pipelines** | `.github/workflows/*.yml`, `action.yml`, `.gitlab-ci.yml`, `azure-pipelines.yml`, `.circleci/config.yml`, `cloudbuild*.yml`, `Jenkinsfile*`, `bitbucket-pipelines.yml`, Argo Workflows & ArgoCD YAML | Pure Rust / `serde_yaml` | `Pipeline`, `Job`, `Function`, `CloudResource`, `DependsOn` |
| 58 | **Reverse Proxies & Ingress** | `nginx.conf`, `*.nginx`, `Caddyfile*`, `haproxy.cfg`, `envoy*.yaml`, `traefik*.yml/.toml`, `httpd.conf`, `apache2.conf` | Pure Rust / `serde_yaml` | `Endpoint` (ingress routes), `ExternalService` (upstream `proxy_pass`/backends), `ServiceCall` |
| 59 | **Protocol Buffers / gRPC** | `.proto` | `tree-sitter-proto` | `Type`, `Endpoint` (gRPC) |
| 60 | **Apache Thrift IDL** | `.thrift` | `arborium-thrift` | `Type`, `Endpoint` (`THRIFT`) |
| 61 | **Apache Avro** | `.avsc`, `.avdl` | Pure Rust / `serde_json` | `Type` (records/enums), `Message`, `Endpoint` (Avro RPC protocols) |
| 62 | **GraphQL SDL** | `.graphql`, `.gql`, `.graphqls` | `tree-sitter-graphql` | `Type`, `Endpoint` |
| 63 | **OpenAPI / Swagger / AsyncAPI** | `openapi.*`, `swagger.*`, `asyncapi.*` | `serde_yaml` | `Endpoint`, `Topic`, `Type` |
| 64 | **Prisma Schema** | `.prisma` | Pure Rust | `Database`, `Table` (`@@map`), `Member`, `Type`, `DependsOn` |
| 65 | **SQL & Procedural SQL (PL/SQL, T-SQL, PL/pgSQL)** | `.sql`, `.ddl`, `.dml`, `.pks`, `.pkb`, `.pls`, `.plsql`, `.prc`, `.fnc`, `.trg`, `.vw` | Pure Rust SQL/PL-SQL | `Type` (packages), `Function` (procedures/functions/triggers), `Table`, `Query`, `ReadsFrom`/`WritesTo` |
| 66 | **Jupyter Notebooks** | `.ipynb` | `serde_json` + Python/SQL cell splice | `Type`, `Function`, `Table` (`%%sql`), `ExternalService`, `Calls` |
| 67 | **Nix** | `.nix` | `tree-sitter-nix` | `Function`, `Type`, `DependsOn` |
| 68 | **CMake** | `CMakeLists.txt`, `.cmake` | `tree-sitter-cmake` | `Function`, `DependsOn` |
| 69 | **Make** | `Makefile`, `.mk`, `.mak` | `tree-sitter-make` | `Function` (targets), `DependsOn` |
| 70 | **Bazel / Starlark** | `BUILD`, `BUILD.bazel`, `WORKSPACE`, `MODULE.bazel`, `BUCK`, `.bzl`, `.bazel`, `.star` | `tree-sitter-starlark` | `Project`, `Package`, `Function`, `DependsOn` |
| 71 | **OPA Rego** | `.rego` | `arborium-rego` | `Policy`, `Function` (rules), `DependsOn` |
| 72 | **Shell / Scripts** | `.sh`, `.bash`, `.zsh`, `.ps1`, `.psm1`, `.psd1`, `.bat`, `.cmd` | `tree-sitter-bash` / `powershell` | `Function`, `Calls` |
| 73 | **Android Manifest / XML** | `AndroidManifest.xml`, Android XML | Pure Rust | `EntryPoint`, `Endpoint`, `Type` |
| 74 | **Markdown** | `.md`, `.mdx` | Pure Rust | `File`, headings & links |
| 75 | **DotEnv** | `.env`, `.env.*` | Pure Rust | `Member` (env keys & service URL bindings) |
| 76 | **Properties / INI / Conf** | `.properties`, `.ini`, `.cfg`, `.cnf`, `.conf` | Pure Rust | Structured config keys, `Database`/`Cache`/service URL bindings |
| 77 | **JSON / JSONC** | `.json`, `.jsonc` | Pure Rust | Structured config keys, service/endpoint bindings |
| 78 | **TOML** | `.toml` | Pure Rust | Structured config keys & manifest tables |
| 79 | **YAML** | `.yaml`, `.yml` | `serde_yaml` | Structured config keys & deployment manifests |
| 80 | **XML** | `.xml`, `.config`, `.xsd`, `.wsdl` | Pure Rust | Structural XML nodes, `.config`/Spring/web descriptors |

---

## 6. Cloud Provider & SDK Coverage (IaC + 8 Language Registries)

| Cloud / Platform | Infrastructure-as-Code (`terraform`, `bicep`, `cloudformation`, `pulumi`, `serverless`, `wrangler`, `k8s`, `ci_pipeline`, `reverse_proxy`) | Declarative SDK Registries (`TS/JS`, `Go`, `Python`, `C#/.NET`, `Java`, `Kotlin`, `Rust`, `PHP`) |
|---|---|---|
| **Google Cloud (GCP)** | Cloud SQL, AlloyDB, Spanner, Bigtable, Firestore, Datastore, Memorystore, BigQuery (`DataSet`/`Table`), Dataform/Dataplex/Looker, Pub/Sub (+ Lite), Cloud Tasks, Eventarc, Cloud Run (+ v2 Jobs), Cloud Functions, GKE, Compute Engine, Load Balancing & Cloud Armor, API Gateway/Apigee, Cloud DNS, GCS, Filestore, Secret Manager, KMS, IAM/IAP/Org Policy, Artifact Registry, Dataflow/Dataproc/Composer/Workflows/Vertex AI, Cloud Logging/Monitoring, **Cloud Build (`cloudbuild*.yaml`)** | All 8 languages: GCS, Firestore, Spanner, Bigtable, Datastore, BigQuery, Pub/Sub, Cloud Tasks, Workflows, Scheduler, Secret Manager, KMS, Cloud SQL / AlloyDB dialers, Vertex AI / GenAI |
| **AWS** | RDS, Aurora, DynamoDB, ElastiCache, MemoryDB, DocumentDB, Neptune, OpenSearch, Redshift, Glue/Athena, SQS, SNS, Kinesis, MSK, MQ, EventBridge, API Gateway, ALB/NLB, Lambda, ECS, EKS, S3, EFS, Secrets Manager, KMS, SSM, IAM, WAFv2, Route 53, CloudFront, CloudFormation/SAM, **Pulumi**, **Serverless Framework** | AWS SDK v2/v3, `boto3`, `AWSSDK.*`, `aws-sdk-go-v2`, `aws-sdk-rust`, `software.amazon.awssdk`: S3, DynamoDB, SQS, SNS, Kinesis, EventBridge, Secrets Manager, Lambda |
| **Microsoft Azure** | Azure SQL, Flexible PostgreSQL/MySQL, Cosmos DB, Azure Cache for Redis, AI Search, Service Bus, Event Hubs, Event Grid, API Management, Container Apps, App Service, AKS, Storage Accounts, Key Vault, RBAC, Azure Bicep, Azure Pipelines, Pulumi | `Azure.*`, `@azure/*`, `azure.*`, `azure-sdk-for-go`, `com.azure.*`, `azure_*`: Blob Storage, Cosmos DB, Service Bus, Event Hubs, Key Vault |
| **Cloudflare** | Workers, D1, KV Namespaces, R2 Buckets, Queues, Hyperdrive, Pages, Routes/Custom Domains, Cron Triggers, DNS Records & Zones, Access / Zero Trust Policies, Rulesets (`wrangler.toml` / `wrangler.jsonc` + Terraform) | Cloudflare Workers bindings (TS/JS), Cloudflare Go SDK |
| **Kubernetes / Docker / Ingress** | Deployments, StatefulSets, DaemonSets, Services, Ingresses, Jobs, CronJobs, ConfigMaps, Secrets, PVs/PVCs, NetworkPolicies, Helm Charts & Releases, Kustomize, ArgoCD/Argo Workflows, Dockerfiles & Docker Compose, Nginx/Caddy/HAProxy/Envoy/Traefik/Apache reverse proxies | Container & workload attribution across Deployment Map and CI/CD Pipeline Map |

---

## 7. Layer 2 Project & Package Manifests (46 project parsers)

In addition to Layer 3 source parsers, `ce-indexing` discovers workspace projects, workloads, and package dependencies from **46 project parsers**:

- **.NET (2)**: `.csproj`, `.fsproj`, `.vbproj`, `.sln`, `.slnx` (`dotnet.csproj`, `dotnet.sln`)
- **JavaScript / TypeScript / Cloudflare (6)**: `package.json` / `pnpm-workspace.yaml`, `tsconfig.json`, `project.json` (Nx), `wrangler.toml` / `wrangler.jsonc` / `wrangler.json`, `deno.json` / `deno.jsonc`, `rush.json`
- **JVM (4)**: `pom.xml`, `build.gradle`, `build.gradle.kts`, `build.sbt`, `deps.edn` / `project.clj`
- **C / C++ (5)**: `CMakeLists.txt`, `*.vcxproj`, `meson.build`, `vcpkg.json`, `conanfile.txt` / `conanfile.py`
- **Python (2)**: `pyproject.toml` / `requirements.txt` / `setup.py`, `environment.yml` / `environment.yaml` (Conda)
- **Rust / Go / Zig (3)**: `Cargo.toml`, `go.mod` / `go.work`, `build.zig.zon`
- **PHP / Ruby / Perl / Lua / ColdFusion (5)**: `composer.json`, `Gemfile`, `cpanfile` / `Makefile.PL`, `*.rockspec`, `box.json`
- **Mobile & Cross-Platform (2)**: `pubspec.yaml` (Dart/Flutter), `Package.swift` (Swift/ObjC)
- **Functional (3)**: `mix.exs` (Elixir/Erlang), `*.cabal` / `package.yaml` (Haskell), `dune-project` (OCaml)
- **Enterprise & Mainframe (4)**: `.abapgit.xml` (ABAP), COBOL project layouts, `sfdx-project.json` (Salesforce DX), `*.dproj` (Delphi)
- **Scientific & Data (3)**: `DESCRIPTION` (R), `Project.toml` (Julia), `fpm.toml` (Fortran)
- **Web3 (2)**: `foundry.toml` (Solidity/Foundry), `Move.toml` (Aptos/Sui Move)
- **Data, Monorepo Build & Infrastructure (5)**: Terraform module directories (`.tf` / `.tofu` / `terragrunt.hcl`), **dbt** (`dbt_project.yml`), **Bazel / Buck2** (`MODULE.bazel`, `WORKSPACE*`, `BUILD*`, `BUCK`), **Pulumi** (`Pulumi.yaml`), **Serverless Framework** (`serverless.yml`)
