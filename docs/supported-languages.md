# Supported Languages & Formats Registry

CodeExplorer v2 (`ce`) ships **91 registered file parsers** and **46 project/manifest parsers** organized across **26 modular `ce-parser-*` platform crates** (`ce-parser-dotnet`, `ce-parser-jvm`, `ce-parser-js`, `ce-parser-python`, `ce-parser-go`, `ce-parser-rust`, `ce-parser-cpp`, `ce-parser-apple`, `ce-parser-beam`, `ce-parser-php`, `ce-parser-ruby`, `ce-parser-dart`, `ce-parser-lua`, `ce-parser-perl`, `ce-parser-haskell`, `ce-parser-ocaml`, `ce-parser-zig`, `ce-parser-abap`, `ce-parser-cobol`, `ce-parser-coldfusion`, `ce-parser-scientific`, `ce-parser-enterprise`, `ce-parser-web3`, `ce-parser-hdl`, `ce-parser-common`, `ce-parser-infra`), backed by pre-resolved `u16` Tree-sitter CST kind tables and pure-Rust UAST/YAML/DSL extractors.

Verified against a **955-repository** real-world open-source benchmark suite across 57 categories (`0` reproducible crashes).

---

## 1. OOP & Application Languages (22 file parsers)

| # | Language / Format | Extensions / Path Matchers | Parser Engine | Layer 2 Build Manifests | Key Graph Entities |
|---:|---|---|---|---|---|
| 1 | **ABAP / ABAP Objects** | `.abap` (`.clas.abap`, `.intf.abap`, `.prog.abap`, `.fugr.abap`) | Pure Rust | `.abapgit.xml` | `Type`, `Function`, `EntryPoint`, `Table` (OpenSQL), `ExternalService`, `InheritsFrom`, `Calls` |
| 2 | **Salesforce Apex** | `.cls`, `.trigger` | Pure Rust | `sfdx-project.json` | `Type`, `Function`, `Endpoint` (`@RestResource`/`@Http*`), `EntryPoint` (triggers), `Table` (SOQL/DML), `ExternalService`, `Topic` (`EventBus`) |
| 3 | **C#** | `.cs` | `tree-sitter-c-sharp` | `.csproj`, `.sqlproj`, `.proj`, `.dcproj`, `.shproj`, `.projitems`, `.njsproj`, `.sln`, `.slnx` | `Type`, `Function`, `Member`, `Endpoint`, `Table`, `Query`, `Topic`, `ExternalService`, `Job`, `EntryPoint` |
| 4 | **Razor / Blazor / ASP.NET & Classic ASP** | `.razor`, `.cshtml`, `.aspx`, `.ascx`, `.asmx`, `.asax`, `.ashx`, `.svc`, `.asp` | Razor/ASP + `tree-sitter-c-sharp` (`@code`) | `.csproj` | `Type`, `Endpoint` (`@page`, SOAP `.asmx`/`.svc`, `.ashx`), `EntryPoint` (`Global.asax`), `Function`, `Renders`, `DependsOn` (`@inject`/`CodeBehind`/`#include`), `InheritsFrom` |
| 5 | **XAML / Avalonia AXAML** | `.xaml`, `.axaml` | Pure Rust | `.csproj` | `Type` (`x:Class`), `Renders`, `Calls` (events/`Command`), `DependsOn` (`x:DataType`, `clr-namespace`) |
| 6 | **T4 Text Templates** | `.tt`, `.t4`, `.ttinclude` | Pure Rust + `tree-sitter-c-sharp` (`<#+ ... #>`) | `.csproj` | `Function`, `Member` (template parameters), `DependsOn` (`assembly`/`import`/`include`) |
| 7 | **C++** | `.cpp`, `.cc`, `.cxx`, `.hpp`, `.hh`, `.hxx`, `.inl` | `tree-sitter-cpp` | `CMakeLists.txt`, `*.vcxproj`, `meson.build`, `vcpkg.json`, `conanfile.*` | `Type`, `Function`, `InheritsFrom`, `Calls`, `DependsOn` |
| 8 | **Dart / Flutter** | `.dart` | `arborium-dart` | `pubspec.yaml` | `Type`, `Function`, `EntryPoint`, `Endpoint`, `ExternalService`, `InheritsFrom`, `Calls` |
| 9 | **Delphi / Object Pascal** | `.pas`, `.dpr`, `.dpk`, `.pp`, `.lpr` | Pure Rust | `*.dproj` | `Type`, `Function`, `Table` (embedded SQL), `ExternalService` (`IdHTTP`/`RESTClient`), `InheritsFrom`, `Calls` |
| 10 | **Groovy / Gradle** | `.groovy`, `.gradle`, `.gvy` | `arborium-groovy` | `build.gradle` | `Type`, `Function`, `EntryPoint`, `Endpoint`, `ExternalService`, `InheritsFrom`, `Calls` |
| 11 | **TypeScript / JavaScript** | `.ts`, `.tsx`, `.mts`, `.cts`, `.js`, `.jsx`, `.mjs`, `.cjs` | `tree-sitter-typescript` / `javascript` | `package.json`, `tsconfig.json`, `wrangler.*`, `project.json`, `deno.json*`, `rush.json` | `Type`, `Function`, `Member`, `Endpoint`, `Table`, `Query`, `Topic`, `ExternalService`, `EntryPoint` |
| 12 | **SFC (Vue / Svelte / Astro)** | `.vue`, `.svelte`, `.astro` | SFC + `tree-sitter-ts/js` | `package.json` | `Type`, `Function`, `Renders`, `Calls`, `DependsOn` |
| 13 | **Python** | `.py`, `.pyi` | `tree-sitter-python` | `pyproject.toml`, `requirements.txt`, `environment.yml` (Conda) | `Type`, `Function`, `Endpoint`, `Table`, `Query`, `Topic`, `ExternalService`, `Job`, `EntryPoint` |
| 14 | **Java** | `.java` | `tree-sitter-java` | `pom.xml`, `build.gradle` | `Type`, `Function`, `Member`, `Endpoint`, `Table`, `Query`, `Topic`, `ExternalService`, `Job`, `EntryPoint` |
| 15 | **JVM Views (JSF/Facelets & JSP)** | `.xhtml`, `.jsp`, `.jspx` | Pure Rust | `pom.xml`, `build.gradle` | `Type`, `DependsOn` (templates/imports/beans), `Calls` (`#{bean.method}`) |
| 16 | **Spring Boot SPI Descriptors** | `.imports` (`AutoConfiguration.imports`), `.factories` (`spring.factories`) | Pure Rust | `pom.xml`, `build.gradle` | `EntryPoint` (`spring-autoconfig`, `spring-factory`), `ImplementedBy`, `DependsOn` |
| 17 | **Kotlin** | `.kt`, `.kts` | `tree-sitter-kotlin-ng` | `build.gradle.kts`, `pom.xml` | `Type`, `Function`, `Endpoint`, `Table`, `Topic`, `ExternalService`, `EntryPoint` |
| 18 | **Objective-C / ObjC++** | `.m`, `.mm` | `arborium-objc` | `Package.swift`, `CMakeLists.txt` | `Type`, `Function`, `Member`, `EntryPoint`, `ExternalService`, `InheritsFrom`, `Calls` |
| 19 | **PHP** | `.php`, `.phtml`, `.inc` | `tree-sitter-php` | `composer.json` | `Type`, `Function`, `Endpoint`, `Table`, `Topic`, `ExternalService` |
| 20 | **Ruby** | `.rb`, `.rake` | `tree-sitter-ruby` | `Gemfile` | `Type`, `Function`, `Endpoint`, `Table`, `ExternalService`, `InheritsFrom` |
| 21 | **Swift** | `.swift` | `tree-sitter-swift` | `Package.swift` | `Type`, `Function`, `ExternalService`, `InheritsFrom`, `Calls` |
| 22 | **VB.NET** | `.vb` | `arborium-vb` | `.vbproj`, `.sln`, `.slnx` | `Type`, `Function`, `Member`, `EntryPoint`, `Endpoint`, `ExternalService`, `InheritsFrom` |

---

## 2. Systems, Procedural, Scientific, Web3 & HDL Languages (15 file parsers)

| # | Language | Extensions / Path Matchers | Parser Engine | Layer 2 Build Manifests | Key Graph Entities |
|---:|---|---|---|---|---|
| 23 | **C** | `.c`, `.h` | `tree-sitter-c` | `CMakeLists.txt`, `*.vcxproj`, `meson.build`, `vcpkg.json`, `conanfile.*` | `Type`, `Function`, `Calls`, `DependsOn` |
| 24 | **COBOL** | `.cob`, `.cbl`, `.cpy`, `.cobol` | `arborium-cobol` + fixed/free-format pass | COBOL project layout | `Type` (`PROGRAM-ID`), `EntryPoint`, `Function`, `Table` (`EXEC SQL`), `Calls` (`CALL`/`PERFORM`/`EXEC CICS`), `DependsOn` (`COPY`) |
| 25 | **Go** | `.go` | `tree-sitter-go` | `go.mod` | `Type`, `Function`, `Endpoint`, `Table`, `Query`, `Topic`, `ExternalService`, `EntryPoint` |
| 26 | **Rust** | `.rs` | `tree-sitter-rust` | `Cargo.toml` | `Type`, `Function`, `Endpoint`, `Table`, `Query`, `Topic`, `ExternalService`, `EntryPoint` |
| 27 | **Zig** | `.zig` | `arborium-zig` | `build.zig.zon`, `build.zig` | `Type`, `Function`, `EntryPoint`, `Calls`, `DependsOn` |
| 28 | **Lua** | `.lua` | `arborium-lua` | `*.rockspec` | `Function`, `ExternalService`, `Calls`, `DependsOn` |
| 29 | **Perl** | `.pl`, `.pm`, `.t` | `ts-parser-perl` | `cpanfile`, `Makefile.PL` | `Type`, `Function`, `Endpoint`, `Table`, `Calls` |
| 30 | **ColdFusion / CFML** | `.cfm`, `.cfc`, `.cfml` | Pure Rust | `box.json` | `Type`, `Function`, `Endpoint`, `Table`, `Query` |
| 31 | **R / R Markdown** | `.r`, `.R`, `.rmd`, `.Rmd` | Pure Rust + SQL chunk splice | `DESCRIPTION` | `Type` (R6/S4), `Function`, `Endpoint` (Plumber), `Table` (DBI/SQL chunks), `ExternalService` (`httr`/`httr2`), `DependsOn` |
| 32 | **Julia** | `.jl` | Pure Rust | `Project.toml` | `Type`, `Function`, `Endpoint` (Genie), `Table` (LibPQ/DBInterface), `ExternalService` (`HTTP`), `DependsOn` |
| 33 | **Fortran** | `.f90`, `.f95`, `.f03`, `.f08`, `.f`, `.for`, `.fpp` | Pure Rust | `fpm.toml` | `Type` (derived types), `Function` (subroutines/functions/programs), `Calls`, `DependsOn` |
| 34 | **Solidity** | `.sol` | Pure Rust | `foundry.toml` | `Type` (contracts/interfaces/libraries), `Function`, `Endpoint` (`external` RPC), `Topic` (`event`), `InheritsFrom`, `Calls` |
| 35 | **Move (Aptos / Sui)** | `.move` | Pure Rust | `Move.toml` | `Type` (structs), `Function`, `Endpoint` (`entry fun` RPC), `Calls`, `DependsOn` |
| 36 | **SystemVerilog / Verilog** | `.sv`, `.v`, `.svh`, `.vh` | Pure Rust | — | `Type` (modules/interfaces/packages), `Function` (functions/tasks), `Instantiates` (hardware submodules), `DependsOn` |
| 37 | **VHDL** | `.vhd`, `.vhdl` | Pure Rust | — | `Type` (entities/architectures/packages), `Function` (functions/procedures), `Instantiates` (component/entity instances), `DependsOn` |

---

## 3. Functional Languages (7 file parsers)

| # | Language | Extensions / Path Matchers | Parser Engine | Layer 2 Build Manifests | Key Graph Entities |
|---:|---|---|---|---|---|
| 38 | **Clojure / ClojureScript** | `.clj`, `.cljs`, `.cljc` | `arborium-clojure` | `deps.edn`, `project.clj` | `Type`, `Function`, `EntryPoint`, `Endpoint`, `ExternalService`, `Calls`, `DependsOn` |
| 39 | **Elixir** | `.ex`, `.exs` | `arborium-elixir` | `mix.exs` | `Type`, `Function`, `Endpoint` (Phoenix), `Table` (Ecto), `ExternalService`, `Calls` |
| 40 | **Erlang** | `.erl`, `.hrl` | `arborium-erlang` | `mix.exs` | `Type`, `Function`, `InheritsFrom` (`-behaviour`), `ExternalService`, `Calls` |
| 41 | **F#** | `.fs`, `.fsi`, `.fsx` | `arborium-fsharp` | `.fsproj`, `.sln`, `.slnx` | `Type`, `Function`, `EntryPoint`, `Endpoint` (Giraffe/Saturn), `ExternalService`, `InheritsFrom` |
| 42 | **Haskell** | `.hs` | `arborium-haskell` | `*.cabal`, `package.yaml` | `Type`, `Function`, `EntryPoint`, `ExternalService`, `DependsOn` |
| 43 | **OCaml** | `.ml`, `.mli` | `arborium-ocaml` | `dune-project`, `dune` | `Type`, `Function`, `ExternalService`, `DependsOn` |
| 44 | **Scala** | `.scala`, `.sc` | `tree-sitter-scala` | `*.sbt` (`build.sbt`, `plugins.sbt`, `version.sbt`) | `Type`, `Function`, `Endpoint`, `InheritsFrom`, `Calls` |

---

## 4. Server-Side HTML Templates (6 file parsers)

All 6 template parsers extract template inheritance/includes (`DependsOn`), macros/sections/defines (`Function`), HTML `<form action>` & HTMX `hx-*` calls (`ExternalService` / `RelativeRoute` late-bound to backend `Endpoint`s), and splice inline `<script>` / host-language blocks into native UAST.

| # | Template Engine | Extensions / Path Matchers | Parser Engine | Key Graph Entities |
|---:|---|---|---|---|
| 45 | **Jinja2 / Django / Liquid / Tera / Mako** | `.j2`, `.jinja`, `.jinja2`, `.liquid`, `.tera`, `.mako`, `templates/**/*.html` | Pure Rust + TS splice | `Function` (`macro`), `ExternalService` (forms/HTMX/`url_for`), `DependsOn` (`extends`/`include`) |
| 46 | **Laravel Blade** | `*.blade.php` | Pure Rust + PHP/TS splice | `Function` (`@section`), `ExternalService` (forms/HTMX/`route`), `DependsOn` (`@extends`/`@include`) |
| 47 | **Symfony Twig** | `.twig` | Pure Rust + TS splice | `Function` (`macro`), `ExternalService` (forms/HTMX/`path`), `DependsOn` (`extends`/`include`) |
| 48 | **Ruby ERB / Elixir EEx & HEEx** | `.erb`, `.rhtml`, `.eex`, `.heex`, `.leex` | Pure Rust + Ruby/TS splice | `ExternalService` (forms/HTMX), `DependsOn` (`render partial`), inline host calls |
| 49 | **Go HTML Templates** | `.tmpl`, `.gohtml`, `.gotmpl` | Pure Rust + TS splice | `Function` (`define`), `ExternalService` (forms/HTMX), `DependsOn` (`template`) |
| 50 | **Handlebars / Mustache / EJS / Nunjucks / Eta** | `.hbs`, `.handlebars`, `.mustache`, `.ejs`, `.njk`, `.eta` | Pure Rust + TS splice | `Function` (macros/blocks), `ExternalService` (forms/HTMX), `DependsOn` (partials/includes) |

---

## 5. Infrastructure, Proxies, CI/CD, Contracts, Query Languages, Notebooks & Config (41 file parsers)

| # | Format / Language | Extensions / Path Matchers | Parser Engine | Key Graph Entities |
|---:|---|---|---|---|
| 51 | **Terraform / OpenTofu / HCL** | `.tf`, `.hcl`, `.tofu`, `.tfvars`, `terragrunt.hcl` | Pure Rust HCL | `Cloud`, `CloudResource`, `Database`, `DataSet`, `Table`, `Topic`, `Endpoint`, `Job`, `Policy`, `Project` |
| 52 | **Azure Bicep** | `.bicep`, `.bicepparam` | `tree-sitter-bicep` | `CloudResource`, `Database`, `Topic` |
| 53 | **AWS CloudFormation / SAM** | `.template`, CFN/SAM `.yaml`/`.yml`/`.json` | `serde_yaml` | `CloudResource`, `Table`, `Database`, `Topic`, `Endpoint` |
| 54 | **Pulumi** | `Pulumi.yaml`, `Pulumi.yml`, `Pulumi.*.yaml` | `serde_yaml` | `Project`, `CloudResource`, `Database`, `Table`, `Topic` |
| 55 | **Serverless Framework** | `serverless.yml`, `serverless.yaml`, `serverless.*.yml` | `serde_yaml` | `Project`, `CloudResource`, `Endpoint`, `Topic`, `Job`, embedded CFN `Database`/`Table` |
| 56 | **Ansible** | `playbooks/*.yml`, `tasks/*.yml`, `handlers/*.yml`, `site.yml`, `playbook.yml`, `converge.yml` | `serde_yaml` | `Job`, `Function`, `DependsOn` (roles & task includes) |
| 57 | **Kubernetes / Helm / Kustomize** | K8s YAML, `Chart.yaml`, `kustomization.yaml` | `serde_yaml` | `CloudResource`, `Ingress`, `Exposes` |
| 58 | **Helm Named Templates** | `.tpl` (`_helpers.tpl`) | Pure Rust | `Function` (`define`), `Calls` (`include`/`template`) |
| 59 | **Jsonnet** | `.jsonnet`, `.libsonnet` | Pure Rust | `Function`, `Member`, `DependsOn` (`import`/`importstr`/`importbin`) |
| 60 | **Systemd Units** | `.service`, `.timer`, `.socket` | Pure Rust | `Container` (`.service`/`.socket`), `Job` (`.timer`), `EntryPoint` (`ExecStart`), `DependsOn` (`Requires`/`Wants`/`After`) |
| 61 | **Docker / Docker Compose** | `.dockerfile`, `.containerfile`, `Dockerfile*`, `docker-compose*.yml/.yaml` | Pure Rust / `serde_yaml` | `Container`, `CloudResource`, `Database`, `Service` |
| 62 | **CI/CD & GitOps Pipelines** | `.github/workflows/*.yml`, `action.yml`, `.gitlab-ci.yml`, `azure-pipelines.yml`, `.circleci/config.yml`, `cloudbuild*.yml`, `Jenkinsfile*`, `bitbucket-pipelines.yml`, Argo Workflows & ArgoCD YAML | Pure Rust / `serde_yaml` | `Pipeline`, `Job`, `Function`, `CloudResource`, `DependsOn` |
| 63 | **Reverse Proxies & Ingress** | `nginx.conf`, `*.nginx`, `conf.d/*.conf`, `sites-*/*`, `haproxy.cfg`, `envoy*.yaml`, `traefik*.yml/.toml` | Pure Rust / `serde_yaml` | `Ingress`, `Endpoint` (routes), `ExternalService` (upstream `proxy_pass`/backends), `ServiceCall` |
| 64 | **Protocol Buffers / gRPC** | `.proto` | `tree-sitter-proto` | `Type`, `ContractDeclaration` (`grpc`) |
| 65 | **Apache Thrift IDL** | `.thrift` | `arborium-thrift` | `Type`, `ContractDeclaration` (`thrift`) |
| 66 | **Apache Avro** | `.avsc`, `.avdl` | Pure Rust / `serde_json` | `Type` (records/enums), `ContractDeclaration` (`avro`) |
| 67 | **WSDL & XML Schema (XSD)** | `.wsdl`, `.xsd` | Pure Rust XML | `Type` (services/portTypes/messages/complexTypes), `ContractDeclaration` (`soap`), `ExternalService` (`soap:address`), `DependsOn` (`import`/`include`) |
| 68 | **GraphQL SDL** | `.graphql`, `.gql`, `.graphqls` | `tree-sitter-graphql` | `Type`, `ContractDeclaration` (`graphql`) |
| 69 | **OpenAPI / Swagger / AsyncAPI** | `openapi.*`, `swagger.*`, `asyncapi.*` | `serde_yaml` | `ContractDeclaration`, `Topic`, `Type` |
| 70 | **Prisma Schema** | `.prisma` | Pure Rust | `Database`, `Table` (`@@map`), `Member`, `Type`, `DependsOn` |
| 71 | **SQL, Procedural SQL, SQLDelight & SurrealQL** | `.sql`, `.ddl`, `.dml`, `.sq`, `.pgsql`, `.psql`, `.mysql`, `.pks`, `.pkb`, `.pls`, `.plsql`, `.prc`, `.fnc`, `.trg`, `.vw`, `.tps`, `.tpb`, `.sqm`, `.surql` | Pure Rust SQL/PL-SQL | `Type` (packages), `Function` (procedures/functions/triggers), `Table`, `Query`, `ReadsFrom`/`WritesTo` |
| 72 | **OpenCypher** | `.cypher` | Native `cypher-sql` AST | `Query` (`cypher` — operations, node labels, relationship types, `$parameters`) |
| 73 | **KQL (Kusto Query Language)** | `.kql` | Pure Rust | `Query` (`kql`), `Table`, `ReadsFrom` |
| 74 | **Gherkin / BDD** | `.feature` | Pure Rust | `Type` (`Feature`), `Function` (`Scenario`/`Scenario Outline`/`Background`), tags (`is_test`) |
| 75 | **HTTP Request Files** | `.http`, `.rest` | Pure Rust | `Function` (requests with `@var` interpolation), `ExternalService` |
| 76 | **Jupyter Notebooks** | `.ipynb` | `serde_json` + Python/SQL cell splice | `Type`, `Function`, `Table` (`%%sql`), `ExternalService`, `Calls` |
| 77 | **Nix** | `.nix` | `tree-sitter-nix` | `Function`, `Type`, `DependsOn` |
| 78 | **CMake** | `CMakeLists.txt`, `.cmake` | `tree-sitter-cmake` | `Function`, `DependsOn` |
| 79 | **Make** | `Makefile`, `.mk`, `.mak` | `tree-sitter-make` | `Function` (targets), `DependsOn` |
| 80 | **Bazel / Starlark** | `BUILD`, `BUILD.bazel`, `WORKSPACE`, `MODULE.bazel`, `BUCK`, `.bzl`, `.bazel`, `.bzlmod`, `.star` | `tree-sitter-starlark` | `Project`, `Package`, `Function`, `DependsOn` |
| 81 | **OPA Rego** | `.rego` | `arborium-rego` | `Policy`, `Function` (rules), `DependsOn` |
| 82 | **Shell / Scripts** | `.sh`, `.bash`, `.zsh`, `.fish`, `.bats`, `.ps1`, `.psm1`, `.psd1`, `.bat`, `.cmd` | `tree-sitter-bash` / `powershell` + Pure Rust (Fish/Batch) | `Function`, `Calls`, `DependsOn` |
| 83 | **Android Manifest / XML** | `AndroidManifest.xml`, Android XML | Pure Rust | `EntryPoint`, `Endpoint`, `Type` |
| 84 | **Android AIDL (IPC Contracts)** | `.aidl` | Pure Rust | `Type` (interfaces/parcelables/enums/unions), `Function` (IPC methods), `DependsOn` |
| 85 | **Markdown** | `.md`, `.mdx` | Pure Rust | `File`, headings & links |
| 86 | **DotEnv** | `.env`, `.env.*` | Pure Rust | `Member` (env keys & service URL bindings) |
| 87 | **Properties / INI / Conf** | `.properties`, `.ini`, `.cfg`, `.cnf`, `.conf` | Pure Rust | Structured config keys, `Database`/`Cache`/service URL bindings |
| 88 | **JSON / JSONC / Web Manifest** | `.json`, `.jsonc`, `.webmanifest` | Pure Rust | Structured config keys, service/endpoint bindings |
| 89 | **TOML** | `.toml` | Pure Rust | Structured config keys & manifest tables |
| 90 | **YAML** | `.yaml`, `.yml` | `serde_yaml` | Structured config keys & deployment manifests |
| 91 | **XML** | `.xml`, `.config`, `.resx` | Pure Rust | Structural XML nodes, `.config`/Spring/web descriptors |

---

## 6. Cloud Provider & SDK Coverage (IaC + 8 Language Registries)

| Cloud / Platform | Infrastructure-as-Code (`terraform`, `bicep`, `cloudformation`, `pulumi`, `serverless`, `wrangler`, `k8s`, `ci_pipeline`, `reverse_proxy`) | Declarative SDK Registries (`TS/JS`, `Go`, `Python`, `C#/.NET`, `Java`, `Kotlin`, `Rust`, `PHP`) |
|---|---|---|
| **Google Cloud (GCP)** | Cloud SQL, AlloyDB, Spanner, Bigtable, Firestore, Datastore, Memorystore, BigQuery (`DataSet`/`Table`), Dataform/Dataplex/Looker, Pub/Sub (+ Lite), Cloud Tasks, Eventarc, Cloud Run (+ v2 Jobs), Cloud Functions, GKE, Compute Engine, Load Balancing & Cloud Armor, API Gateway/Apigee, Cloud DNS, GCS, Filestore, Secret Manager, KMS, IAM/IAP/Org Policy, Artifact Registry, Dataflow/Dataproc/Composer/Workflows/Vertex AI, Cloud Logging/Monitoring, **Cloud Build (`cloudbuild*.yaml`)** | All 8 languages: GCS, Firestore, Spanner, Bigtable, Datastore, BigQuery, Pub/Sub, Cloud Tasks, Workflows, Scheduler, Secret Manager, KMS, Cloud SQL / AlloyDB dialers, Vertex AI / GenAI |
| **AWS** | RDS / Aurora / Global Clusters / Proxy, DynamoDB / Keyspaces, ElastiCache / MemoryDB / DAX, DocumentDB, Neptune, OpenSearch (+ Serverless), Redshift (+ Serverless), Timestream, Glue / Athena / LakeFormation, SQS, SNS, Kinesis / Firehose, MSK (+ Serverless), Amazon MQ, EventBridge / Pipes, API Gateway v1/v2, AppSync, ALB/NLB, Lambda URL, VPC Lattice, CloudFront, ECS / EKS / App Runner / Amplify, Step Functions, Batch, EMR, CodeBuild / CodePipeline, S3 / EFS / FSx, Secrets Manager, KMS, SSM, IAM, Cognito, WAFv2, Bedrock / SageMaker, ECR, CloudWatch / X-Ray, **CloudFormation / SAM**, **AWS CDK** (TS/Python/Java/.NET/Go), **Pulumi**, **Serverless Framework** | All 8 languages (`@aws-sdk/*`, `boto3`, `AWSSDK.*`, `aws-sdk-go-v2`, `aws-sdk-rust`, `software.amazon.awssdk`, `aws.sdk.kotlin`, `aws-sdk-php` + **AWS CDK**): S3, DynamoDB, SQS, SNS, Kinesis, EventBridge, Secrets Manager, SSM, KMS, Lambda, Step Functions, Bedrock, Cognito |
| **Microsoft Azure** | Azure SQL / Managed Instance / Elastic Pool, Flexible PostgreSQL/MySQL, Cosmos DB (SQL/Mongo/Gremlin/Cassandra + Containers), Azure Cache / Redis Enterprise, AI Search, Azure Data Explorer (Kusto), Synapse Analytics, Data Factory, Service Bus, Event Hubs, Event Grid, Storage Queues / Tables / Blobs, SignalR / Web PubSub, API Management, Application Gateway, Front Door, Traffic Manager, Container Apps (+ Jobs), App Service, Functions, AKS, Logic Apps, Batch, Automation, Stream Analytics, Azure OpenAI / Cognitive Services, ML Workspace, Key Vault, App Configuration, ACR, Log Analytics / App Insights, RBAC / Entra ID / WAF, **Azure Bicep**, **Azure ARM JSON Templates (`deploymentTemplate.json`)**, **Azure Pipelines**, **Pulumi** | All 8 languages (`Azure.*`, `@azure/*`, `azure.*`, `azure-sdk-for-go`, `com.azure.*`, `azure_*`, `microsoft/azure-storage-*`): Blob/Table/Queue Storage, Cosmos DB, Service Bus, Event Hubs, Event Grid, Key Vault, App Configuration, Azure OpenAI |
| **Cloudflare** | Workers, D1, KV Namespaces, R2 Buckets, Queues, Hyperdrive, Pages, Routes/Custom Domains, Cron Triggers, DNS Records & Zones, Access / Zero Trust Policies, Rulesets (`wrangler.toml` / `wrangler.jsonc` + Terraform) | Cloudflare Workers bindings (TS/JS), Cloudflare Go SDK |
| **Kubernetes / Docker / Ingress** | Deployments, StatefulSets, DaemonSets, Services, Ingresses, Jobs, CronJobs, ConfigMaps, Secrets, PVs/PVCs, NetworkPolicies, Helm Charts & Releases, Kustomize, ArgoCD/Argo Workflows, Dockerfiles & Docker Compose, Nginx/HAProxy/Envoy/Traefik reverse proxies | Container & workload attribution across Deployment Map and CI/CD Pipeline Map |

---

## 7. Layer 2 Project & Package Manifests (46 project parsers)

In addition to Layer 3 source parsers, `ce-indexing` discovers workspace projects, workloads, and package dependencies from **46 project parsers**:

- **.NET (2)**: `.csproj`, `.fsproj`, `.vbproj`, `.sqlproj`, `.proj` (MSBuild Traversal aggregator), `.dcproj`, `.shproj`, `.projitems`, `.njsproj`, `Directory.Build.props`, `Directory.Packages.props`, `packages.config`, `.sln`, `.slnx` (`dotnet.csproj`, `dotnet.sln`)
- **JavaScript / TypeScript / Cloudflare (6)**: `package.json` / `pnpm-workspace.yaml`, `tsconfig.json`, `project.json` (Nx), `wrangler.toml` / `wrangler.jsonc` / `wrangler.json`, `deno.json` / `deno.jsonc`, `rush.json`
- **JVM (4)**: `pom.xml`, `build.gradle`, `build.gradle.kts`, `*.sbt` (`build.sbt`, `plugins.sbt`, `version.sbt`), `deps.edn` / `project.clj`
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
