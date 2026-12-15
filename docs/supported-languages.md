# Supported Languages & Formats Registry

CodeExplorer v2 (`ce`) ships **59 registered file parsers** and **29 project/manifest parsers** organized across **22 modular `ce-parser-*` platform crates** (`ce-parser-dotnet`, `ce-parser-jvm`, `ce-parser-js`, `ce-parser-python`, `ce-parser-go`, `ce-parser-rust`, `ce-parser-cpp`, `ce-parser-apple`, `ce-parser-beam`, `ce-parser-php`, `ce-parser-ruby`, `ce-parser-dart`, `ce-parser-lua`, `ce-parser-perl`, `ce-parser-haskell`, `ce-parser-ocaml`, `ce-parser-zig`, `ce-parser-abap`, `ce-parser-cobol`, `ce-parser-coldfusion`, `ce-parser-common`, `ce-parser-infra`), backed by pre-resolved `u16` Tree-sitter CST kind tables and pure-Rust UAST/YAML/DSL extractors.

Verified against a **912-repository** real-world open-source benchmark suite (`912 / 912` passing, `0` crashes, `0` timeouts).

---

## 1. OOP & Application Languages (18 file parsers)

| # | Language / Format | Extensions / Path Matchers | Parser Engine | Layer 2 Build Manifests | Key Graph Entities |
|---:|---|---|---|---|---|
| 1 | **ABAP / ABAP Objects** | `.abap` (`.clas.abap`, `.intf.abap`, `.prog.abap`, `.fugr.abap`) | Pure Rust | `.abapgit.xml` | `Type`, `Function`, `EntryPoint`, `Table` (OpenSQL), `ExternalService`, `InheritsFrom`, `Calls` |
| 2 | **C#** | `.cs` | `tree-sitter-c-sharp` | `.csproj`, `.sln`, `.slnx` | `Type`, `Function`, `Member`, `Endpoint`, `Table`, `Query`, `Topic`, `ExternalService`, `Job`, `EntryPoint` |
| 3 | **Razor / Blazor / WebForms** | `.razor`, `.cshtml`, `.aspx`, `.ascx` | Razor + `tree-sitter-c-sharp` (`@code`) | `.csproj` | `Type`, `Endpoint` (`@page`), `Function`, `Renders`, `DependsOn` (`@inject`/`@model`), `InheritsFrom` |
| 4 | **XAML / Avalonia AXAML** | `.xaml`, `.axaml` | Pure Rust | `.csproj` | `Type` (`x:Class`), `Renders`, `Calls` (events/`Command`), `DependsOn` (`x:DataType`, `clr-namespace`) |
| 5 | **C++** | `.cpp`, `.cc`, `.cxx`, `.hpp`, `.hh`, `.hxx`, `.inl` | `tree-sitter-cpp` | `CMakeLists.txt` | `Type`, `Function`, `InheritsFrom`, `Calls`, `DependsOn` |
| 6 | **Dart / Flutter** | `.dart` | `arborium-dart` | `pubspec.yaml` | `Type`, `Function`, `EntryPoint`, `Endpoint`, `ExternalService`, `InheritsFrom`, `Calls` |
| 7 | **Groovy / Gradle / Jenkins** | `.groovy`, `.gradle`, `.gvy`, `Jenkinsfile*` | `arborium-groovy` | `build.gradle` | `Type`, `Function`, `EntryPoint`, `Endpoint`, `ExternalService`, `InheritsFrom`, `Calls` |
| 8 | **TypeScript / JavaScript** | `.ts`, `.tsx`, `.mts`, `.cts`, `.js`, `.jsx`, `.mjs`, `.cjs` | `tree-sitter-typescript` / `javascript` | `package.json`, `tsconfig.json`, `wrangler.*`, `project.json` | `Type`, `Function`, `Member`, `Endpoint`, `Table`, `Query`, `Topic`, `ExternalService`, `EntryPoint` |
| 9 | **SFC (Vue / Svelte / Astro)** | `.vue`, `.svelte`, `.astro` | SFC + `tree-sitter-ts/js` | `package.json` | `Type`, `Function`, `Renders`, `Calls`, `DependsOn` |
| 10 | **Python** | `.py`, `.pyi` | `tree-sitter-python` | `pyproject.toml` | `Type`, `Function`, `Endpoint`, `Table`, `Query`, `Topic`, `ExternalService`, `Job`, `EntryPoint` |
| 11 | **Java** | `.java` | `tree-sitter-java` | `pom.xml`, `build.gradle` | `Type`, `Function`, `Member`, `Endpoint`, `Table`, `Query`, `Topic`, `ExternalService`, `Job`, `EntryPoint` |
| 12 | **JVM Views (JSF/Facelets & JSP)** | `.xhtml`, `.jsp`, `.jspx` | Pure Rust | `pom.xml`, `build.gradle` | `Type`, `DependsOn` (templates/imports/beans), `Calls` (`#{bean.method}`) |
| 13 | **Kotlin** | `.kt`, `.kts` | `tree-sitter-kotlin-ng` | `build.gradle.kts`, `pom.xml` | `Type`, `Function`, `Endpoint`, `Table`, `Topic`, `ExternalService`, `EntryPoint` |
| 14 | **Objective-C / ObjC++** | `.m`, `.mm` | `arborium-objc` | `Package.swift`, `CMakeLists.txt` | `Type`, `Function`, `Member`, `EntryPoint`, `ExternalService`, `InheritsFrom`, `Calls` |
| 15 | **PHP** | `.php`, `.phtml`, `.inc` | `tree-sitter-php` | `composer.json` | `Type`, `Function`, `Endpoint`, `Table`, `Topic`, `ExternalService` |
| 16 | **Ruby** | `.rb`, `.rake` | `tree-sitter-ruby` | `Gemfile` | `Type`, `Function`, `Endpoint`, `Table`, `ExternalService`, `InheritsFrom` |
| 17 | **Swift** | `.swift` | `tree-sitter-swift` | `Package.swift` | `Type`, `Function`, `ExternalService`, `InheritsFrom`, `Calls` |
| 18 | **VB.NET** | `.vb` | `arborium-vb` | `.vbproj`, `.sln`, `.slnx` | `Type`, `Function`, `Member`, `EntryPoint`, `Endpoint`, `ExternalService`, `InheritsFrom` |

---

## 2. Systems & Procedural Languages (8 file parsers)

| # | Language | Extensions / Path Matchers | Parser Engine | Layer 2 Build Manifests | Key Graph Entities |
|---:|---|---|---|---|---|
| 19 | **C** | `.c`, `.h` | `tree-sitter-c` | `CMakeLists.txt` | `Type`, `Function`, `Calls`, `DependsOn` |
| 20 | **COBOL** | `.cob`, `.cbl`, `.cpy`, `.cobol` | `arborium-cobol` + fixed/free-format pass | COBOL project layout | `Type` (`PROGRAM-ID`), `EntryPoint`, `Function`, `Table` (`EXEC SQL`), `Calls` (`CALL`/`PERFORM`/`EXEC CICS`), `DependsOn` (`COPY`) |
| 21 | **Go** | `.go` | `tree-sitter-go` | `go.mod` | `Type`, `Function`, `Endpoint`, `Table`, `Query`, `Topic`, `ExternalService`, `EntryPoint` |
| 22 | **Rust** | `.rs` | `tree-sitter-rust` | `Cargo.toml` | `Type`, `Function`, `Endpoint`, `Table`, `Query`, `Topic`, `ExternalService`, `EntryPoint` |
| 23 | **Zig** | `.zig` | `arborium-zig` | `build.zig.zon`, `build.zig` | `Type`, `Function`, `EntryPoint`, `Calls`, `DependsOn` |
| 24 | **Lua** | `.lua` | `arborium-lua` | `*.rockspec` | `Function`, `ExternalService`, `Calls`, `DependsOn` |
| 25 | **Perl** | `.pl`, `.pm`, `.t` | `ts-parser-perl` | `cpanfile`, `Makefile.PL` | `Type`, `Function`, `Endpoint`, `Table`, `Calls` |
| 26 | **ColdFusion / CFML** | `.cfm`, `.cfc`, `.cfml` | Pure Rust | `box.json` | `Type`, `Function`, `Endpoint`, `Table`, `Query` |

---

## 3. Functional Languages (7 file parsers)

| # | Language | Extensions / Path Matchers | Parser Engine | Layer 2 Build Manifests | Key Graph Entities |
|---:|---|---|---|---|---|
| 27 | **Clojure / ClojureScript** | `.clj`, `.cljs`, `.cljc` | `arborium-clojure` | `deps.edn`, `project.clj` | `Type`, `Function`, `EntryPoint`, `Endpoint`, `ExternalService`, `Calls`, `DependsOn` |
| 28 | **Elixir** | `.ex`, `.exs` | `arborium-elixir` | `mix.exs` | `Type`, `Function`, `Endpoint` (Phoenix), `Table` (Ecto), `ExternalService`, `Calls` |
| 29 | **Erlang** | `.erl`, `.hrl` | `arborium-erlang` | `mix.exs` | `Type`, `Function`, `InheritsFrom` (`-behaviour`), `ExternalService`, `Calls` |
| 30 | **F#** | `.fs`, `.fsi`, `.fsx` | `arborium-fsharp` | `.fsproj`, `.sln`, `.slnx` | `Type`, `Function`, `EntryPoint`, `Endpoint` (Giraffe/Saturn), `ExternalService`, `InheritsFrom` |
| 31 | **Haskell** | `.hs` | `arborium-haskell` | `*.cabal`, `package.yaml` | `Type`, `Function`, `EntryPoint`, `ExternalService`, `DependsOn` |
| 32 | **OCaml** | `.ml`, `.mli` | `arborium-ocaml` | `dune-project`, `dune` | `Type`, `Function`, `ExternalService`, `DependsOn` |
| 33 | **Scala** | `.scala`, `.sc` | `tree-sitter-scala` | `build.sbt` | `Type`, `Function`, `Endpoint`, `InheritsFrom`, `Calls` |

---

## 4. Infrastructure, Contracts, Data, Config, Build & Scripts (26 file parsers)

| # | Format / Language | Extensions / Path Matchers | Parser Engine | Key Graph Entities |
|---:|---|---|---|---|
| 34 | **Terraform / OpenTofu / HCL** | `.tf`, `.hcl`, `.tofu`, `.tfvars`, `terragrunt.hcl` | Pure Rust HCL | `Cloud`, `CloudResource`, `Database`, `DataSet`, `Table`, `Topic`, `Endpoint`, `Job`, `Policy`, `Project` |
| 35 | **Azure Bicep** | `.bicep`, `.bicepparam` | `tree-sitter-bicep` | `CloudResource`, `Database`, `Topic` |
| 36 | **AWS CloudFormation / SAM** | `.template`, CFN/SAM `.yaml`/`.yml`/`.json` | `serde_yaml` | `CloudResource`, `Table`, `Database`, `Topic`, `Endpoint` |
| 37 | **Ansible** | `playbooks/*.yml`, `tasks/*.yml`, `handlers/*.yml`, `site.yml`, `playbook.yml`, `converge.yml` | `serde_yaml` | `Job`, `Function`, `DependsOn` (roles & task includes) |
| 38 | **Kubernetes / Helm / Kustomize** | K8s YAML, `Chart.yaml`, `kustomization.yaml` | `serde_yaml` | `CloudResource`, `Ingress`, `Exposes` |
| 39 | **Docker / Docker Compose** | `.dockerfile`, `.containerfile`, `Dockerfile*`, `docker-compose*.yml/.yaml` | Pure Rust / `serde_yaml` | `Container`, `CloudResource`, `Database`, `Service` |
| 40 | **CI/CD Pipelines** | `.github/workflows/*.yml`, `.gitlab-ci.yml`, `azure-pipelines.yml`, `.circleci/config.yml`, `cloudbuild*.yml/.yaml` | `serde_yaml` | `Pipeline`, `Job`, `Function`, `DependsOn` |
| 41 | **Protocol Buffers / gRPC** | `.proto` | `tree-sitter-proto` | `Type`, `Endpoint` (gRPC) |
| 42 | **Apache Thrift IDL** | `.thrift` | `arborium-thrift` | `Type`, `Endpoint` (`THRIFT`) |
| 43 | **GraphQL SDL** | `.graphql`, `.gql`, `.graphqls` | `tree-sitter-graphql` | `Type`, `Endpoint` |
| 44 | **OpenAPI / Swagger / AsyncAPI** | `openapi.*`, `swagger.*`, `asyncapi.*` | `serde_yaml` | `Endpoint`, `Topic`, `Type` |
| 45 | **Prisma Schema** | `.prisma` | Pure Rust | `Database`, `Table` (`@@map`), `Member`, `Type`, `DependsOn` |
| 46 | **SQL** | `.sql`, `.ddl`, `.psql`, `.plsql` | `tree-sitter-sequel` + linear fallback | `Table`, `Query`, `Function`, `Procedure` |
| 47 | **Nix** | `.nix` | `tree-sitter-nix` | `Function`, `Type`, `DependsOn` |
| 48 | **CMake** | `CMakeLists.txt`, `.cmake` | `tree-sitter-cmake` | `Function`, `DependsOn` |
| 49 | **Make** | `Makefile`, `.mk`, `.mak` | `tree-sitter-make` | `Function` (targets), `DependsOn` |
| 50 | **Bazel / Starlark** | `BUILD`, `WORKSPACE`, `.bzl`, `.bazel`, `.star` | `tree-sitter-starlark` | `Function`, `DependsOn` |
| 51 | **OPA Rego** | `.rego` | `arborium-rego` | `Policy`, `Function` (rules), `DependsOn` |
| 52 | **Shell / Scripts** | `.sh`, `.bash`, `.zsh`, `.ps1`, `.psm1`, `.psd1`, `.bat`, `.cmd` | `tree-sitter-bash` / `powershell` | `Function`, `Calls` |
| 53 | **Android Manifest / XML** | `AndroidManifest.xml`, Android XML | Pure Rust | `EntryPoint`, `Endpoint`, `Type` |
| 54 | **Markdown** | `.md`, `.mdx` | Pure Rust | `File`, headings & links |
| 55 | **DotEnv** | `.env`, `.env.*` | Pure Rust | `Member` (env keys & service URL bindings) |
| 56 | **JSON / JSONC** | `.json`, `.jsonc` | Pure Rust | Structured config keys, service/endpoint bindings |
| 57 | **TOML** | `.toml` | Pure Rust | Structured config keys & manifest tables |
| 58 | **YAML** | `.yaml`, `.yml` | `serde_yaml` | Structured config keys & deployment manifests |
| 59 | **XML** | `.xml`, `.config`, `.xsd`, `.wsdl` | Pure Rust | Structural XML nodes, `.config`/Spring/web descriptors |

---

## 5. Cloud Provider & SDK Coverage (IaC + 8 Language Registries)

| Cloud / Platform | Infrastructure-as-Code (`terraform`, `bicep`, `cloudformation`, `wrangler`, `k8s`, `ci_pipeline`) | Declarative SDK Registries (`TS/JS`, `Go`, `Python`, `C#/.NET`, `Java`, `Kotlin`, `Rust`, `PHP`) |
|---|---|---|
| **Google Cloud (GCP)** | Cloud SQL, AlloyDB, Spanner, Bigtable, Firestore, Datastore, Memorystore, BigQuery (`DataSet`/`Table`), Dataform/Dataplex/Looker, Pub/Sub (+ Lite), Cloud Tasks, Eventarc, Cloud Run (+ v2 Jobs), Cloud Functions, GKE, Compute Engine, Load Balancing & Cloud Armor, API Gateway/Apigee, Cloud DNS, GCS, Filestore, Secret Manager, KMS, IAM/IAP/Org Policy, Artifact Registry, Dataflow/Dataproc/Composer/Workflows/Vertex AI, Cloud Logging/Monitoring, **Cloud Build (`cloudbuild*.yaml`)** | All 8 languages: GCS, Firestore, Spanner, Bigtable, Datastore, BigQuery, Pub/Sub, Cloud Tasks, Workflows, Scheduler, Secret Manager, KMS, Cloud SQL / AlloyDB dialers, Vertex AI / GenAI |
| **AWS** | RDS, Aurora, DynamoDB, ElastiCache, MemoryDB, DocumentDB, Neptune, OpenSearch, Redshift, Glue/Athena, SQS, SNS, Kinesis, MSK, MQ, EventBridge, API Gateway, ALB/NLB, Lambda, ECS, EKS, S3, EFS, Secrets Manager, KMS, SSM, IAM, WAFv2, Route 53, CloudFront, CloudFormation/SAM | AWS SDK v2/v3, `boto3`, `AWSSDK.*`, `aws-sdk-go-v2`, `aws-sdk-rust`, `software.amazon.awssdk`: S3, DynamoDB, SQS, SNS, Kinesis, EventBridge, Secrets Manager, Lambda |
| **Microsoft Azure** | Azure SQL, Flexible PostgreSQL/MySQL, Cosmos DB, Azure Cache for Redis, AI Search, Service Bus, Event Hubs, Event Grid, API Management, Container Apps, App Service, AKS, Storage Accounts, Key Vault, RBAC, Azure Bicep, Azure Pipelines | `Azure.*`, `@azure/*`, `azure.*`, `azure-sdk-for-go`, `com.azure.*`, `azure_*`: Blob Storage, Cosmos DB, Service Bus, Event Hubs, Key Vault |
| **Cloudflare** | Workers, D1, KV Namespaces, R2 Buckets, Queues, Hyperdrive, Pages, Routes/Custom Domains, Cron Triggers, DNS Records & Zones, Access / Zero Trust Policies, Rulesets (`wrangler.toml` / `wrangler.jsonc` + Terraform) | Cloudflare Workers bindings (TS/JS), Cloudflare Go SDK |
| **Kubernetes / Docker** | Deployments, StatefulSets, DaemonSets, Services, Ingresses, Jobs, CronJobs, ConfigMaps, Secrets, PVs/PVCs, NetworkPolicies, Helm Charts & Releases, Kustomize, Dockerfiles & Docker Compose services | Container & workload attribution across Deployment Map and CI/CD Pipeline Map |

---

## 6. Layer 2 Project & Package Manifests (29 project parsers)

In addition to Layer 3 source parsers, `ce-indexing` discovers workspace projects, workloads, and package dependencies from **29 project parsers**:

- **.NET**: `.csproj`, `.fsproj`, `.vbproj`, `.sln`, `.slnx` (`dotnet.csproj`, `dotnet.sln`)
- **JavaScript / TypeScript / Cloudflare**: `package.json`, `tsconfig.json`, `project.json` (Nx), `wrangler.toml` / `wrangler.jsonc` / `wrangler.json`
- **JVM**: `pom.xml`, `build.gradle`, `build.gradle.kts`, `build.sbt`, `deps.edn` / `project.clj`
- **Rust / Go / Python / Zig / C & C++**: `Cargo.toml`, `go.mod`, `pyproject.toml`, `build.zig.zon`, `CMakeLists.txt`
- **PHP / Ruby / Perl / Lua / ColdFusion**: `composer.json`, `Gemfile`, `cpanfile` / `Makefile.PL`, `*.rockspec`, `box.json`
- **Mobile & Cross-Platform**: `pubspec.yaml` (Dart/Flutter), `Package.swift` (Swift/ObjC)
- **Functional & Enterprise**: `mix.exs` (Elixir/Erlang), `*.cabal` / `package.yaml` (Haskell), `dune-project` (OCaml), `.abapgit.xml` (ABAP), COBOL project layouts
- **Data & Infrastructure**: Terraform module directories (`.tf` / `.tofu` / `terragrunt.hcl`), **dbt** (`dbt_project.yml`)
