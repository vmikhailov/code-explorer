# Parser & UAST Architecture Specification

- **Status:** Active Normative Standard
- **Applies To:** `ce-uast`, `ce-parser-sdk`, `parsers/common`, `parsers/infra`, `parsers/<platform>`, `ce-semantics`, `ce-indexing`, `ce-cli` *(retires `ce-parsers-shared`, `ce-parsers-oop`, `ce-parsers-procedural`, `ce-parsers-functional`, `ce-parsers-infra`)*
- **Core Invariant:** **Any parser frontend inside — ONLY canonical UAST outside (for both files and project manifests).**

---

## 1. Fundamental Architectural Principle

CodeExplorer separates **how a source file is lexed and parsed** from **how code architecture is analyzed and turned into a graph**.

> [!IMPORTANT]
> **The Single-Output Law:**
> Every parser — both **file parsers (`FileParser`)** and **project/manifest parsers (`ProjectParser`)** — is a pure, stateless `1 file (&str) -> ParseResult<(UastArena, NodeId)>` function that produces **only** a canonical UAST document in `ce-uast` and **nothing else**.
>
> A parser MUST NEVER perform disk I/O (`std::fs`), traverse directories, or emit `ParsedFile`, `ExtractedNode`, `ExtractedEdge`, `UnresolvedRef`, `FileSemantics`, or graph IDs. This is enforced **at compile time by Cargo**: parser crates (`parsers/*`) have **zero** dependency on `ce-ontology` or `ce-semantics`.

### What Is Free Inside a Parser

Inside a parser's private frontend module, any parsing mechanism is permitted:
- **Tree-sitter grammars** (with pre-resolved `u16 kind_id` lookup tables for zero-overhead dispatch),
- **Custom hand-written parsers** (recursive descent, state-machine lexers, line/block scanners),
- **Format-specific parsers** (XML, YAML, TOML, JSON, HCL, SQL, Protobuf, GraphQL),
- **Composite / embedded parsers** (e.g. Razor `.razor`/`.cshtml` lowering HTML/directives into `UiElement`/`Annotation` nodes and delegating `@code { ... }` blocks to the C# UAST frontend).

The internal parse tree, cursor, token stream, or third-party AST **is a private implementation detail**. It MUST be lowered into `UastArena` and dropped before the parser returns. No raw CST/AST type may ever cross the parser boundary.

### What Is Enforced Outside a Parser

Every consumer downstream of the parser operates **exclusively on `UastArena`** (and the graph IR derived from it) and has **zero** dependency on `tree-sitter` or any raw frontend crate:
1. **`ce dump-uast` & `ce-uast-diff.py`** — serializes the exact `UastArena` produced by any `FileParser` or `ProjectParser` (and can stream a composite `Workspace -> Project -> Document` view via `ce dump-uast --project`).
2. **Layer 2 Project & Inheritance Resolver (`ce-semantics` / `ce-indexing`)** — consumes manifest `UastArena`s to construct the workspace/project tree, deepest-match ownership, and cross-manifest inheritance (`Directory.Build.props`, `Directory.Packages.props`, `.sln -> .csproj`, Cargo `[workspace.dependencies]`, parent `pom.xml`, `pnpm-workspace.yaml`, `tsconfig.json` `extends`).
3. **Universal Layer 3 Extractor (`ce-semantics::uast_extractor`)** — traverses each file's `UastArena` in a **single streaming pass** to produce `ParsedFile` (nodes, edges, unresolved references, scopes, complexity/SIG metrics, parameter & call-slice signals) and full `FileSemantics` (call sites, decorators, base types, member types, methods, imports, UI elements, SQL statements).
4. **Strictly Bounded Platform UAST Hook (`ce-semantics/src/<platform>/`)** — handles genuinely platform-specific semantics (e.g. C# top-level `EntryPoint`, Razor `@page` routes, XAML `x:Class` view bindings, `appsettings.json` / `wrangler.toml` config rules) by reading **only `&UastArena`**.
5. **Layer 4 Declarative Framework & Library Extensions (`ExtensionRegistry` in `ce-semantics`)** — matches `FileSemantics` + `SemanticContext` (package dependencies, imports) to emit `Endpoint`, `ExternalService`, `DatabaseTable`, `Topic`, `CloudService`, `EntryPoint`, etc.
6. **Layer 5 Cross-File & Cross-Project Resolution (`ce-indexing`)** — operates solely on `ParsedFile` outputs.

### 1.1 Current As-Is Violation (Baseline Being Retired)

Prior to this standard, parser crates, traits, and project detection had four structural defects:
- **Inverted trait (`ce-parsers-shared/src/parser.rs`):** `parse(&self, ctx) -> ParseResult<ParsedFile>` was the mandatory method, so every parser directly built graph IR (`ExtractedNode`, `ExtractedEdge`, `UnresolvedRef`, `FileSemantics`) and invoked Layer 4 `ExtensionRegistry::apply(...)` itself. Meanwhile `parse_to_uast` was secondary and defaulted to calling `self.parse(ctx)` and reverse-projecting `ParsedFile -> UastArena` via `uast_bridge.rs`.
- **Unwired universal extractor + double parsing:** `ce_parsers_shared::uast_extractor::extract_from_uast` had **0 production callers**. Instead, `ce-indexing` (`scanner/mod.rs`, `scanner/incremental.rs`) ran a double-parse loop per file:
  1. `parser.parse(&ctx)` -> `ParsedFile` (raw-AST walker inside each language parser)
  2. `parser.parse_to_uast(&ctx)` -> `UastArena` (second full parse of the same file)
  3. `enrich_parsed_file_with_uast(...)` -> patches `ParsedFile` on top of UAST
- **Paradigm-split crates tearing ecosystems apart:** `.NET` was scattered across `ce-parsers-oop` (`csharp`, `vb`), `ce-parsers-functional` (`fsharp`), and `ce-parsers-infra` (`bicep`); `JVM` was split across `oop` (`java`, `kotlin`, `groovy`) and `functional` (`scala`, `clojure`); `GraphQLParser` was duplicated in both `typescript/frameworks/graphql.rs` and `ce-parsers-infra/src/graphql.rs`.
- **Hardcoded manifest monolith & dead plugin trait:** All Layer 2 project manifest parsing was hardcoded inside `ce-indexing/src/projects/` (~200 KB) and `ce-indexing/src/config_enrichment/`, while `ce_parsers_shared::ProjectDetector` had **0 implementations and 0 callers**.
- **Concrete example (`csharp/`):** `CSharpParser` had three separate CST consumers (`CSharpWalker` in `mod.rs`/`walker.rs`, `uast/body.rs`, and `uast/mod.rs`), while `RazorParser` (`razor.rs`) and `XamlParser` (`xaml.rs`) built `ParsedFile` directly and relied on `uast_bridge.rs` for UAST.

This specification defines the single target architecture that replaces all of the above.

---

## 2. End-to-End Pipeline Architecture

```mermaid
flowchart LR
    Manifest["Manifest File (&str)<br/>.csproj, .sln, Cargo.toml, package.json"]
    Src["Source / Config File (&str)"]

    subgraph Frontends ["Parser Crates (parsers/* — Zero ce-ontology, Zero std::fs)"]
        direction TB
        ProjP["ProjectParser<br/>(parsers/&lt;platform&gt;/src/projects/)"]
        FileP["FileParser<br/>(Tree-sitter CST or Custom Parser)<br/>Raw AST dropped immediately"]
    end

    ProjUAST[("Manifest UastArena<br/>(Workspace / Project / Deps / Refs)")]
    FileUAST[("File UastArena<br/>(Streaming: 1 file at a time)")]

    subgraph Downstream ["Downstream Pipeline (ce-semantics & ce-indexing — Zero tree-sitter)"]
        direction TB
        Dump["ce dump-uast<br/>(File & --project streaming JSONL)"]
        L2["Layer 2 Project & Inheritance Resolver<br/>Deepest-Match Ownership + 3-Tier Dispatch"]
        L3["Universal Layer 3 Extractor<br/>ce-semantics::uast_extractor<br/>Nodes, Edges, Scopes, Metrics, Signals, FileSemantics"]
        Hook["Bounded Platform UAST Hook<br/>ce-semantics/src/&lt;platform&gt;/"]
        L4["Layer 4 ExtensionRegistry<br/>(Declarative Library & Config Rules)"]
        L5["Layer 5 Resolution & SQLite Writer<br/>(ce-indexing)"]

        L2 --> L3 --> Hook --> L4 --> L5
    end

    Manifest --> ProjP --> ProjUAST
    ProjUAST --> Dump
    ProjUAST --> L2
    Src --> FileP --> FileUAST
    FileUAST --> Dump
    FileUAST --> L3
```

### Single-Parse & Streaming-Memory Guarantees

Every manifest and source file is parsed **exactly once** per indexing run:
- **Manifests:** One `ProjectParser::parse_manifest_to_uast` call per manifest file yields its compact `(UastArena, NodeId)`.
- **Source files (streaming `O(1 file)` RAM):** On a single global Rayon thread pool, each worker runs `file -> FileParser::parse_to_uast -> extract_from_uast -> drop(UastArena)` (or reuses a thread-local arena via `clear()`). Full file ASTs for an entire project are **never** held simultaneously in RAM.
- **Scopes & metrics:** `ce_uast::enricher::analyze_function_body_scopes_with_profile` runs directly on each `FunctionDeclaration.body` / `LambdaExpression.body` `NodeId` inside the **same** `UastArena` — never by re-parsing a method body with a second converter.
- **No second enrichment pass:** `ce-indexing` never re-parses a file after extraction.

---

## 3. Workspace Layout, Crate Boundaries & Trait Contracts

### 3.1 Acyclic 5-Layer Crate DAG (Compile-Time Enforced by Cargo)

Cargo forbids cyclic crate dependencies at compile time. The workspace enforces a strict wall between **syntax frontends (`parsers/*`)** and **graph semantics (`ce-semantics`)**:

```text
Layer 0:  ce-uast                 (UastArena, NodePayload [code + project], string_pool, splice_from, dump, enricher)
             ▲               ▲
Layer 1:  ce-parser-sdk      │    (FileParser, ProjectParser, PlatformPlugin, ParserId, ParserRegistry, ParseContext, ts_helpers)
             ▲               │
Layer 2:  parsers/common     │    (ce-parser-common: json, yaml, toml, xml, sql, cypher, kql, wsdl, proto, graphql, thrift, avro, prisma, gherkin, http_file, markdown, shell, make)
             ▲               │
          parsers/infra      │    (ce-parser-infra: docker, helm_tpl, jsonnet, kubernetes, terraform, cloudformation, ansible, ci_pipeline, openapi, nix, pulumi, rego, reverse_proxy, serverless, starlark, systemd)
             ▲               │
Layer 3:  parsers/<platform> │    (1 Cargo crate per platform — ZERO inter-platform deps, ZERO ce-ontology!)
             │               │
             │          ce-semantics  (UniversalUastExtractor, ParsedFile, FileSemantics, ExtensionRegistry, ids,
             │               ▲         Layer 2 manifest inheritance resolver, src/<platform>/{profiles,libraries,configs,hooks} — ZERO tree-sitter!)
             └───────┬───────┘
                     ▼
Layer 4:  ce-indexing & ce-cli    (composition root, discovery, deepest-match ownership, Rayon streaming runner, Layer 5 resolution, SQLite writer)
```

| Crate | Allowed Dependencies | Forbidden Dependencies | Responsibility |
| :--- | :--- | :--- | :--- |
| `ce-uast` | `serde` | `tree-sitter`, `ce-ontology`, `ce-indexing` | Arena-backed UAST data model (syntax + project/workspace `NodePayload`), lazy `string_pool`, `splice_from`, `dump`, language-agnostic scope/metric `enricher`. |
| `ce-parser-sdk` | `ce-uast`, `rustc-hash`, `thiserror`, optional `tree-sitter` helper module | `ce-ontology`, `ce-semantics`, `ce-indexing`, `tree-sitter-*` grammars | `ParserId`, `FileParser`, `ProjectParser`, `PlatformPlugin`, `ParserRegistry`, `ParseContext`, `ParseError`, `define_node_kinds!`, `ts_helpers`. |
| `parsers/common` (`ce-parser-common`) | `ce-uast`, `ce-parser-sdk`, `cypher-sql`, format parser crates (`serde_json`, `serde_yaml`, `toml`, `tree-sitter-proto`, `tree-sitter-graphql`, `arborium-thrift`, `tree-sitter-bash`, `tree-sitter-powershell`, `tree-sitter-make`) | `ce-ontology`, `ce-semantics`, `ce-indexing`, any `parsers/<platform>` | Reusable cross-platform file parsers (`dotenv`, `properties`, `json`, `xml`, `yaml`, `toml`, `sql`, `cypher`, `kql`, `markdown`, `proto`, `graphql`, `thrift`, `avro`, `wsdl`, `prisma`, `gherkin`, `http_file`, `jupyter`, `shell`, `make`) exporting typed `ParserId` constants. |
| `parsers/infra` (`ce-parser-infra`) | `ce-uast`, `ce-parser-sdk`, `ce-parser-common`, infra grammar crates | `ce-ontology`, `ce-semantics`, `ce-indexing`, any `parsers/<platform>` | Cloud/deploy/CI/contract file parsers (`docker`, `helm_tpl`, `jsonnet`, `kubernetes`, `terraform`, `cloudformation`, `ansible`, `ci_pipeline`, `openapi`, `nix`, `pulumi`, `rego`, `reverse_proxy`, `serverless`, `starlark`, `systemd`). |
| `parsers/<platform>` (`ce-parser-<platform>`) | `ce-uast`, `ce-parser-sdk`, optionally `ce-parser-common`, platform-private raw parser crates (`tree-sitter-*`, `arborium-*`) | `ce-ontology`, `ce-semantics`, `ce-indexing`, `ce-storage`, **any other `parsers/<platform>`** | Pure UAST `files/` + `projects/` parsers and `PlatformPlugin` registration. Cannot physically reference `ParsedFile`, `ExtractedNode`, or `NodeKind`. |
| `ce-semantics` | `ce-uast`, `ce-ontology`, `ce-parser-sdk`, `rustc-hash`, `serde_json` | **`tree-sitter`**, any `tree-sitter-*` / `arborium-*` crate, `parsers/*` | `UniversalUastExtractor`, `ParsedFile`, `FileSemantics`, `ExtensionRegistry`, `ids`, Layer 2 cross-manifest UAST inheritance resolver, and per-platform `src/<platform>/` (`profiles.rs`, `libraries/`, `configs.rs`, bounded `hooks.rs`). |
| `ce-indexing` | `ce-uast`, `ce-parser-sdk`, `ce-semantics`, `ce-ontology`, `ce-storage`, `rayon` | **`tree-sitter`**, `parsers/*` | Global manifest discovery, deepest-match ownership, 3-tier `FileParser` dispatch, streaming Rayon pipeline, Layer 5 resolution, bulk SQLite writer. |
| `ce-cli` | All workspace crates (supports optional Cargo feature flags per platform) | — | Composition root registering all enabled `PlatformPlugin`s and `PlatformSemantics` bundles. |

> [!CAUTION]
> **Compile-Time & Zero-Cycle Guarantees:**
> 1. **Zero graph types in parsers:** Because `parsers/*` cannot depend on `ce-ontology` or `ce-semantics`, it is **structurally uncompilable** for any file or project parser to construct `ParsedFile`, `ExtractedNode`, `ExtractedEdge`, `NodeKind`, or graph IDs.
> 2. **Zero `tree-sitter` in semantics/indexing:** Neither `ce-semantics` nor `ce-indexing` depends on `tree-sitter`.
> 3. **Zero inter-platform dependencies:** Platform crates (`dotnet`, `jvm`, `js`, ...) NEVER depend on each other. Cross-platform embedded code (e.g. `<script>` in `.razor`, fenced code blocks in `.md`) is resolved lazily at runtime through `ctx.registry` by `ParserId`/extension with a `max_embed_depth` recursion guard, then spliced via `UastArena::splice_from`.

### 3.2 Platform Crate Catalog (`cli/crates/parsers/`)

Strictly **one Cargo crate per platform** (no catch-all "other" or paradigm crates):

| Layer | Crate Directory | Crate Name | Included File & Project Parsers |
| :--- | :--- | :--- | :--- |
| Shared | `parsers/common` | `ce-parser-common` | `dotenv`, `properties`, `json` (+ `.webmanifest`), `xml`, `yaml`, `toml`, `sql` (+ `.psql`/`.tps`/`.tpb`/`.sqm`/`.surql`), `cypher`, `kql`, `markdown`, `proto`, `graphql`, `thrift`, `avro`, `wsdl` (`.wsdl`/`.xsd`), `prisma`, `gherkin` (`.feature`), `http_file` (`.http`/`.rest`), `jupyter`, `shell` (bash/fish/powershell/batch), `make` |
| Shared | `parsers/infra` | `ce-parser-infra` | `docker` (Dockerfile + Compose), `helm_tpl` (`.tpl`), `jsonnet` (`.jsonnet`/`.libsonnet`), `kubernetes`, `terraform`, `cloudformation`, `ansible`, `ci_pipeline`, `openapi`, `nix`, `pulumi`, `rego`, `reverse_proxy`, `serverless`, `starlark` (+ `.bzlmod`), `systemd` (`.service`/`.timer`/`.socket`). Projects: Terraform, dbt, Bazel/Buck2, Pulumi, Serverless |
| Platform | `parsers/dotnet` | `ce-parser-dotnet` | Files: `csharp`, `fsharp`, `vb`, `razor` (`.razor`/`.cshtml`/`.aspx`/`.ascx`/`.asmx`/`.asax`/`.ashx`/`.svc`/`.asp`), `xaml` (`.xaml`/`.axaml`), `bicep`, `t4` (`.tt`/`.t4`/`.ttinclude`). Projects: `.csproj`/`.fsproj`/`.vbproj`/`.sqlproj`/`.proj`/`.dcproj`/`.shproj`/`.projitems`/`.njsproj`, `.sln`/`.slnx`, `Directory.Build.props`, `Directory.Packages.props`, `packages.config` |
| Platform | `parsers/jvm` | `ce-parser-jvm` | Files: `java`, `kotlin`, `groovy`, `scala`, `clojure`, `jvm_views`, `android`, `aidl` (`.aidl`), `spring_spi` (`.imports`/`.factories`). Projects: `pom.xml`, `build.gradle(.kts)`, `settings.gradle(.kts)`, `*.sbt`, `project.clj`, `deps.edn` |
| Platform | `parsers/js` | `ce-parser-js` | Files: `typescript` (TS/JS), `sfc` (Vue/Svelte/Astro), `js_template` (`.hbs`/`.handlebars`/`.ejs`/`.mustache`/`.njk`/`.eta`). Projects: `package.json`, `tsconfig.json`, `pnpm-workspace.yaml`, `project.json` (Nx), `wrangler.toml`/`wrangler.jsonc`, `deno.json*`, `rush.json` |
| Platform | `parsers/beam` | `ce-parser-beam` | Files: `elixir`, `erlang`. Projects: `mix.exs`, `rebar.config` |
| Platform | `parsers/cpp` | `ce-parser-cpp` | Files: `c`, `cpp`, `cmake`. Projects: `CMakeLists.txt`, `*.vcxproj`, `meson.build`, `vcpkg.json`, `conanfile.*` *(reuses `make::ID` from `common`)* |
| Platform | `parsers/apple` | `ce-parser-apple` | Files: `swift`, `objc`. Projects: `Package.swift`, `*.xcodeproj` / `Podfile` |
| Platform | `parsers/python` | `ce-parser-python` | Files: `python`, `jinja` (`.j2`/`.jinja`/`.jinja2`/`.liquid`/`.tera`/`.mako`). Projects: `pyproject.toml`, `requirements*.txt`, `setup.py`, `setup.cfg`, `Pipfile`, `environment.yml` (Conda) |
| Platform | `parsers/go` | `ce-parser-go` | Files: `go`, `gotemplate` (`.tmpl`/`.gohtml`/`.gotmpl`). Projects: `go.mod`, `go.work` |
| Platform | `parsers/rust` | `ce-parser-rust` | Files: `rust`. Projects: `Cargo.toml` |
| Platform | `parsers/zig` | `ce-parser-zig` | Files: `zig`. Projects: `build.zig`, `build.zig.zon` |
| Platform | `parsers/php` | `ce-parser-php` | Files: `php`, `blade` (`*.blade.php`), `twig` (`.twig`). Projects: `composer.json` |
| Platform | `parsers/ruby` | `ce-parser-ruby` | Files: `ruby`, `erb` (`.erb`/`.rhtml`/`.eex`/`.heex`/`.leex`). Projects: `Gemfile`, `*.gemspec` |
| Platform | `parsers/dart` | `ce-parser-dart` | Files: `dart`. Projects: `pubspec.yaml` |
| Platform | `parsers/haskell` | `ce-parser-haskell` | Files: `haskell`. Projects: `*.cabal`, `stack.yaml`, `cabal.project` |
| Platform | `parsers/ocaml` | `ce-parser-ocaml` | Files: `ocaml`. Projects: `dune-project`, `*.opam` |
| Platform | `parsers/lua` | `ce-parser-lua` | Files: `lua`. Projects: `*.rockspec` |
| Platform | `parsers/perl` | `ce-parser-perl` | Files: `perl`. Projects: `cpanfile`, `Makefile.PL`, `META.json` |
| Platform | `parsers/abap` | `ce-parser-abap` | Files: `abap`. Projects: `.abapgit.xml` |
| Platform | `parsers/cobol` | `ce-parser-cobol` | Files: `cobol`. Projects: *(copybook/source project marker rules)* |
| Platform | `parsers/coldfusion` | `ce-parser-coldfusion` | Files: `coldfusion`. Projects: `box.json`, `Application.cfc` |
| Platform | `parsers/scientific` | `ce-parser-scientific` | Files: `r` (`.r`/`.R`/`.rmd`), `julia` (`.jl`), `fortran` (`.f90`–`.f08`/`.f`/`.for`/`.fpp`). Projects: `DESCRIPTION`, `Project.toml`, `fpm.toml` |
| Platform | `parsers/enterprise` | `ce-parser-enterprise` | Files: `apex` (`.cls`/`.trigger`), `delphi` (`.pas`/`.dpr`/`.dpk`/`.pp`/`.lpr`). Projects: `sfdx-project.json`, `*.dproj` |
| Platform | `parsers/web3` | `ce-parser-web3` | Files: `solidity` (`.sol`), `move` (`.move`). Projects: `foundry.toml`, `Move.toml` |
| Platform | `parsers/hdl` | `ce-parser-hdl` | Files: `verilog` (`.sv`/`.v`/`.svh`/`.vh`), `vhdl` (`.vhd`/`.vhdl`) |

### 3.3 Canonical Internal Crate Layout (Rust 2024 Style — No `mod.rs`)

All crates use **Rust 2024 module layout** (`foo.rs` + sibling `foo/` directory; **never** `foo/mod.rs`). Every platform crate and its matching `ce-semantics` module follow the exact same layout:

```text
cli/crates/parsers/dotnet/
  Cargo.toml              # edition.workspace = true; deps: ce-uast, ce-parser-sdk, ce-parser-common, raw parsers ONLY
  src/
    lib.rs                # DotnetPlatform: PlatformPlugin, register(), re-exports ParserId constants
    files.rs              # declares file-parser submodules & shared helpers
    files/
      csharp.rs           # CSharpParser: FileParser + pub const ID: ParserId = ParserId("csharp")
      csharp/
        kinds.rs          # define_node_kinds! (pre-resolved u16 kind_id table)
        uast.rs           # single full-file CST -> UastArena lowering pass (tree_sitter private here)
      fsharp.rs
      fsharp/{kinds.rs, uast.rs}
      vb.rs
      vb/{kinds.rs, uast.rs}
      razor.rs            # composite parser: HTML/directives + lazy ctx.registry lookup + splice_from
      xaml.rs             # reuses ce-parser-common::xml or private XML lowering -> UastArena
      bicep.rs
    projects.rs           # declares project-parser submodules
    projects/
      csproj.rs           # .csproj / .fsproj / .vbproj / Directory.Build.props / Directory.Packages.props
      sln.rs              # .sln / .slnx aggregator manifest parser
  tests/
    uast_fixtures.rs      # pure in-memory &str -> (UastArena, NodeId) tests (zero std::fs)

cli/crates/ce-semantics/src/
  lib.rs                  # PlatformSemantics registry, parse_file_via_uast(), resolve_projects_from_uast()
  uast_extractor.rs       # universal Layer 3 extractor (UastArena -> ParsedFile + FileSemantics)
  uast_extractor/
    arg_collector.rs
  project_resolver.rs     # universal Layer 2 cross-manifest inheritance resolver (pure UAST -> project graph)
  dotnet.rs
  dotnet/
    profiles.rs           # CSHARP_SEMANTIC_PROFILE, CSHARP_SCOPE_PROFILE
    hooks.rs              # strictly bounded UAST-only hooks (top-level EntryPoint, Razor @page, XAML x:Class)
    configs.rs            # appsettings.json, web.config semantic rules over JSON/XML UastArena
    libraries.rs          # ExtensionRegistry catalogs (EF Core, ASP.NET Core, MassTransit, Dapper, Refit, ...)
  jvm.rs + jvm/
  js.rs  + js/
  ...
```

Within any parser crate (`parsers/*`), `tree_sitter` (or any raw third-party AST crate) MAY ONLY be imported inside `src/files/<lang>/kinds.rs`, `src/files/<lang>/uast.rs` (or a single-file `src/files/<lang>.rs` when no submodule is needed), and private manifest parser helpers under `src/projects/`.

### 3.4 Trait Contracts (Immediate Hard Cutover — No Transition Mode)

There is **no transitional dual-pipeline mode** (no `uses_uast_pipeline()` flag, no legacy `parse()` fallback, no `uast_bridge.rs`, and no `enrich_parsed_file_with_uast`). The contracts are enforced at compile time from day 1.

#### A. Syntax Contracts (`ce-parser-sdk` — zero `ce-ontology`)

```rust
/// Strongly-typed parser identifier exported as `pub const ID: ParserId` by each `FileParser`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ParserId(pub &'static str);

/// Pure, stateless single-file parser: 1 file (&str) -> canonical (UastArena, NodeId).
pub trait FileParser: Send + Sync {
    fn id(&self) -> ParserId;
    fn extensions(&self) -> &'static [&'static str];
    fn filenames(&self) -> &'static [&'static str] { &[] }
    fn matches_path(&self, _rel_path: &str) -> bool { false }
    fn is_test_file(&self, rel_path: &str) -> bool;
    fn should_skip_file(&self, _rel_path: &str) -> bool { false }
    fn runtime_family(&self) -> u8 { 0 }

    /// The sole parsing method. Must perform zero disk I/O and drop all raw ASTs before returning.
    /// Syntax errors MUST produce a best-effort partial `UastArena`; return `Err` only on fatal failures.
    fn parse_to_uast(&self, ctx: &ParseContext<'_>) -> ParseResult<(UastArena, NodeId)>;
}

/// Pure, stateless manifest parser + declarative collection of preferred `FileParser` IDs.
pub trait ProjectParser: Send + Sync {
    fn id(&self) -> ParserId;
    fn ecosystem(&self) -> &'static str;
    fn manifest_patterns(&self) -> &'static [&'static str];
    fn is_aggregator_manifest(&self, _file_name: &str) -> bool { false }
    fn is_config_file(&self, _file_name: &str) -> bool { false }
    fn ignore_dirs(&self) -> &'static [&'static str] { &[] }

    /// Declarative collection of file parsers used by projects of this kind
    /// (platform-local + reused `ce_parser_common::*::ID` / `ce_parser_infra::*::ID`).
    fn preferred_parsers(&self) -> &'static [ParserId];

    /// Parses a single manifest file into canonical project/workspace UAST nodes (zero `std::fs`).
    fn parse_manifest_to_uast(&self, ctx: &ParseContext<'_>) -> ParseResult<(UastArena, NodeId)>;
}

/// Entry point implemented once per platform crate (`parsers/<platform>/src/lib.rs`).
pub trait PlatformPlugin {
    fn name(&self) -> &'static str;
    fn register(&self, registry: &mut ParserRegistry);
}
```

- `ParseContext<'a>` carries `file_path`, `source`, `project_name`, `is_test_project`, `embed_depth` (guarded by `MAX_EMBED_DEPTH`), and a read-only handle `&'a ParserRegistry` so composite parsers (Razor `<script>`, Vue/Svelte `<script>`, Markdown code fences) can invoke other `FileParser`s lazily by `ParserId`/extension without cross-platform crate dependencies.
- `ParserRegistry::parsers_for_project(&self, project: &dyn ProjectParser)` resolves `preferred_parsers()` into `&[Arc<dyn FileParser>]` with zero duplicate `Arc` instantiation; a workspace test asserts every referenced `ParserId` is registered.

#### B. Semantics Contract (`ce-semantics` — zero `tree-sitter`)

```rust
pub trait LanguageSemantics: Send + Sync {
    fn parser_id(&self) -> ParserId;
    fn scope_profile(&self) -> ScopeAnalysisProfile<'static> { ScopeAnalysisProfile::default() }
    fn semantic_profile(&self) -> &'static LanguageSemanticProfile { &LanguageSemanticProfile::EMPTY }
    fn extension_registry(&self) -> Option<&'static ExtensionRegistry> { None }
    fn classify_call_literal_role(&self, callee: &str, value: &str, is_numeric: bool) -> CallLiteralRole {
        classify_call_literal_role_generic(callee, value, is_numeric)
    }

    /// Strictly bounded UAST-only hook (default no-op).
    fn apply_uast_semantics<'a>(
        &self,
        _arena: &UastArena,
        _root: NodeId,
        _ctx: &SemanticFileContext<'a>,
        _out: &mut UastExtractOutput<'a>,
    ) {}
}
```

- **Anti-loophole guardrail:** `apply_uast_semantics` lives in `ce-semantics` (never inside `parsers/*`) and MUST NOT become a replacement for legacy `walker.rs` files. It is permitted **only** for genuinely platform-specific constructs that cannot be represented by `LanguageSemanticProfile` or `ExtensionRegistry` (e.g. C# top-level `EntryPoint` promotion, Razor `@page` routes, XAML `x:Class` view links). Any pattern recurring in 2+ languages or expressible declaratively MUST live in `UniversalUastExtractor` or `ExtensionRegistry`.

#### C. Single Orchestrated Pipeline (`ce-semantics::parse_file_via_uast`)

```rust
pub fn parse_file_via_uast(
    parser: &dyn FileParser,
    semantics: &dyn LanguageSemantics,
    ctx: &ParseContext<'_>,
    sem_file_ctx: &SemanticFileContext<'_>,
) -> ParseResult<ParsedFile> {
    // 1. Frontend: source -> canonical UAST (raw parser dies here; zero ontology access)
    let (arena, root) = parser.parse_to_uast(ctx)?;

    // 2. Universal Layer 3 extraction: UAST -> ParsedFile + full FileSemantics
    //    (`UastExtractOutput.semantics: FileSemantics` carries calls, decorators,
    //     base_types, member_types, and methods)
    let mut out = extract_from_uast(&arena, root, sem_file_ctx, semantics);

    // 3. Strictly bounded language-specific UAST-only semantic hook
    semantics.apply_uast_semantics(&arena, root, sem_file_ctx, &mut out);

    // 4. Layer 4 declarative framework & library extensions
    if let Some(registry) = semantics.extension_registry() {
        let sem_ctx = SemanticContext {
            file_path: ctx.file_path,
            project_name: ctx.project_name.unwrap_or("default"),
            imports: &out.imports,
            project_packages: sem_file_ctx.project_packages,
            is_test: out.is_test,
        };
        registry.apply(&out.semantics, &sem_ctx, &mut out.parsed);
    }

    Ok(out.parsed)
}
```

### 3.5 Nested Projects, Deepest-Match Ownership & 3-Tier Dispatch

Outer projects **never** know what nested projects live inside their directory subtree (e.g. `Api.csproj` containing `ClientApp/package.json`, `package.json` containing `src-tauri/Cargo.toml`, or monorepo roots). Therefore `ProjectParser` never walks directories; `ce-indexing` runs a 3-phase global algorithm:

1. **Global Manifest Discovery (single directory walk):** Match every file at any depth against all registered `ProjectParser::manifest_patterns()` and parse each manifest into its own `(UastArena, NodeId)`.
2. **Deepest-Match Ownership & Cross-Manifest Inheritance:**
   - Every non-manifest file is owned by the **deepest (nearest-ancestor) non-aggregator project** whose root contains that file (`Api/ClientApp/src/App.tsx` → `ClientApp`, while `Api/Program.cs` → `Api`).
   - **Aggregators & property sheets** (`.sln`, `pnpm-workspace.yaml`, Cargo `[workspace]`, `go.work`, `Directory.Build.props`, `Directory.Packages.props`, parent `pom.xml`) build `CONTAINS_PROJECT` links and propagate inherited properties/dependency versions inside `ce-semantics::project_resolver`, without swallowing child project files.
3. **3-Tier `FileParser` Dispatch (streaming on one global Rayon pool):**
   For a file owned by project `P`, select the first matching `FileParser` in strict order:
   1. **`P.preferred_parsers()`** (project's declared `ParserId` collection — highest priority, allowing ecosystem-specific overrides such as `.xaml`, `.razor`, `.resx`, or platform configs).
   2. **Shared `common` + `infra` parsers** (`sql`, `proto`, `graphql`, `docker`, `yaml`, `json`, `toml`, `xml`, `markdown`, `shell`, `make`, `k8s`, `terraform`, `ci_pipeline`, `openapi`, ... — so every `ProjectParser` does not have to repeat universal formats).
   3. **Global `FileParserRegistry` fallback** (indexes standalone non-native files inside a project that lacks a nested manifest, e.g. `Api/wwwroot/site.js` or `Api/scripts/migrate.py`, while keeping `owner = Api`).

---

## 4. Canonical UAST Structural Completeness Contract

A UAST tree is **not** a flat bag of nodes built merely to satisfy `ce dump-uast`. It is the **sole syntactic representation** of the program for all downstream analysis.

Therefore, every UAST producer MUST populate the typed structural fields of `ce_uast::NodePayload` rather than collapsing children into untyped `SyntaxListKind::General` containers.

### 4.1 Mandatory Structural Fields

| `NodePayload` Variant | Required Typed Fields | Downstream Consumers |
| :--- | :--- | :--- |
| `Document` | `children` (with `SyntaxListKind::TopLevelStatement` wrapper for top-level executable statements where the language distinguishes them) | File root, top-level `EntryPoint` detection |
| `NamespaceDeclaration` | `name`, `modifiers`, `is_file_scoped`, `children` | Namespace stack, FQN construction, file `namespace` property |
| `ImportDeclaration` | `source`, `alias`, `modifiers`, `is_reexport`, `is_wildcard`, `specifiers` | `Imports` edges, `SemanticContext.imports`, symbol resolution |
| `TypeDeclaration` | `kind`, `name`, `modifiers`, `annotations`, `base_types`, `members` | `Type` nodes, `InheritsFrom` / `Implements` (`BaseTypeClause`), `DecoratorSite`, `BaseTypeSite` |
| `ImplDeclaration` | `target_type`, `trait_type`, `annotations`, `members` | Rust/Go-style trait/inherent impl binding |
| `FunctionDeclaration` | `kind`, `name`, `receiver_type`, `modifiers`, `annotations`, `parameters`, `return_type`, `body` | `Function` nodes, `MethodSite`, `DecoratorSite`, `FnParamSignal`, `Scope`/complexity analysis directly on `body` |
| `ParameterDeclaration` | `name`, `modifiers`, `passing_mode`, `type_ref`, `default_value`, `pattern`, `annotations` | `Parameter` nodes, `UsesType`, `FnParamSignal`, constructor DI (`MemberTypeSite`/param injection) |
| `MemberDeclaration` | `kind`, `name`, `modifiers`, `type_ref`, `initializer`, `annotations` | `Member` nodes (field/property/event/const/enum), `MemberTypeSite`, `DecoratorSite`, `UsesType` |
| `VariableDeclaration` | `name`, `modifiers`, `is_global`, `type_ref`, `initializer` | Local/global `var_bindings`, `UastValueEnv` constant propagation, `UsesType` |
| `Annotation` | `name`, `arguments` (each argument as `Argument` or expression) | `DecoratorSite` (ASP.NET routes, Refit, NestJS, Spring, FastAPI, `[Fact]`/`#[test]`) |
| `BaseTypeClause` | `type_ref` (`TypeReference`), `is_interface` | `BaseTypeSite`, `InheritsFrom` / `Implements` |
| `TypeReference` | `kind`, `name`, `type_args` | Generic unwrapping (`DbSet<T>`, `ILogger<T>`, `Task<T>`, `Option<T>`), `UsesType` |
| `BlockStatement` | `statements`, `has_comment` | `Scope` boundaries, `EmptyCatch` (comment inside empty catch suppresses false positive) |
| `ControlFlowStatement` | `kind`, `is_async`, `condition`, `body`, `else_branch`, `catches`, `finally_block`, `children` | Cyclomatic complexity, `Scope` nesting (`Loop`, `Try`, `If`, `Switch`, `Using`, `Lock`), `LinearScanInLoop` |
| `CatchClause` | `exception_type`, `binding`, `body` | `ScopeKind::Catch`, `EmptyCatch` detection |
| `ReturnStatement` | `expression` | Dataflow / return value extraction |
| `CallExpression` | `kind`, `semantics`, `callee`, `receiver`, `method`, `arguments` (`Argument` nodes) | `Calls` / `Instantiates`, `CallSite`, `CallLiteral`, `CallArgument`, `CallSliceSignal`, `LinearScanInLoop` |
| `Argument` | `name` (named arg label or empty), `expression` | Positional & named argument extraction, `CallLiteral` role classification |
| `LiteralExpression` | `kind`, `value` | `CallLiteral`, `MagicNumber`, SQL literal inspection, route templates |
| `InterpolatedStringExpression` | `parts` | Dynamic route/URL/SQL detection, template string handling |
| `IdentifierExpression` | `name`, `role` | Variable/type/receiver resolution, `CallArgument` |
| `MemberAccessExpression` | `object`, `member` | Fluent call chains, property access, qualified names |
| `IndexExpression` | `object`, `index` | Collection/dictionary access |
| `BinaryExpression` / `UnaryExpression` / `AssignmentExpression` / `ConditionalExpression` | `operator`, `left`/`right` / `operand` / `condition`/`consequence`/`alternative` | Boolean complexity (`&&`, `\|\|`, `??`, `?:`), `await` detection, assignment dataflow, string concatenation folding |
| `LambdaExpression` | `name`, `is_async`, `parameters`, `body` | `LambdaScope`, nested calls, minimal API / callback route handlers |
| `CollectionExpression` / `KeyValueExpression` / `TypeCastExpression` / `ParenthesizedExpression` / `Pattern` / `EffectBlock` | Typed child slots | Config/object literals, type casts, pattern matching, monadic effect blocks |
| `UiElement` | `tag_name`, `attributes`, `children` | JSX/TSX, Razor, XAML, Vue/Svelte/Angular component rendering (`Renders`) & bindings |
| `SqlStatement` | `operation`, `raw_sql` | Direct `.sql` files and embedded SQL extraction (`QueriesDb`) |

#### Project & Workspace `NodePayload` Variants (Unified in `ce_uast::NodePayload`)

To preserve the single-output law for `ProjectParser` **without** putting every source file's AST into one monolithic RAM arena, `UastArena` is created **per manifest file** (while source files stream through per-file arenas). Keep all fields compact (`SourceSlice`, `NodeRange`, small `u8` enums) so `size_of::<NodePayload>()` does not grow:

| `NodePayload` Variant | Required Typed Fields | Downstream Consumers |
| :--- | :--- | :--- |
| `WorkspaceDeclaration` | `name`, `ecosystem`, `members` (`ProjectReference` / glob slices), `dependencies`, `properties` | `.sln`, `.slnx`, Cargo `[workspace]`, `pnpm-workspace.yaml`, `go.work`, Maven parent `pom.xml`, `settings.gradle` |
| `ProjectDeclaration` | `name`, `package_name`, `ecosystem`, `project_type`, `role_hint`, `is_test`, `dependencies`, `project_refs`, `properties`, `entries` | `.csproj`/`.fsproj`/`.vbproj`, `Cargo.toml`, `package.json`, `pom.xml`, `build.gradle`, `go.mod`, `pyproject.toml`, `composer.json`, ... |
| `PropertySheetDeclaration` | `ecosystem`, `kind` (e.g. build props, central package versions, tsconfig base), `extends`, `dependencies`, `properties` | `Directory.Build.props`, `Directory.Packages.props`, `tsconfig.json`, `global.json` |
| `PackageDependency` | `name`, `version`, `scope`, `is_workspace_inherited` | Layer 2 `Package` nodes + `DEPENDS_ON` edges, `SemanticContext.project_packages` |
| `ProjectReference` | `target_path`, `alias`, `kind` (project ref, solution member, include/exclude glob) | Local `Project -> Project` `DEPENDS_ON` / `CONTAINS_PROJECT` edges |
| `BuildProperty` | `key`, `value` | Target framework (`net9.0`), SDK type (`Microsoft.NET.Sdk.Web`), scripts, compiler flags, role classification |
| `FileEntry` | `path`, `kind` (source, config, content, resource, excluded) | Explicit file includes/excludes declared in manifests (e.g. MSBuild `<Compile>`/`<Content>`, `.xcodeproj`, `CMakeLists.txt`) |

Adding these variants does **not** affect `ce-uast-diff.py` parity on code files because code `FileParser`s never emit them.

### 4.2 Dump Serializer Invariance (`ce-uast/src/dump.rs`)

Populating typed fields (`annotations`, `base_types`, `parameters`, `return_type`, `arguments`, `condition`, `body`, `else_branch`, `catches`, `finally_block`, etc.) MUST NOT break `ce dump-uast` / `ce-uast-diff.py` parity:
- Each child node belongs to **exactly one** parent slot in `UastArena` (never duplicated across both a typed slot and a fallback `children` list).
- `ce-uast/src/arena.rs` (`UastArena::visit_direct_children`) visits a node's typed child slots in **fixed deterministic structural slot order** (e.g. `annotations` → `base_types` → `members`, `annotations` → `parameters` → `return_type` → `body`), and `ce-uast/src/dump.rs` projects that traversal into the canonical `ce1`-compatible JSONL schema (`k`, `s`, `sub`, `n`, `m`, `val`, `c`). When populating previously empty typed slots, verify `dump.rs` / `visit_direct_children` slot order matches `ce1` (or sort by span in `dump.rs` if `ce1` emits children in source order).
- Therefore, the **exact same `UastArena`** simultaneously achieves:
  - 100% `ce-uast-diff.py` parity with `ce1`, AND
  - 100% structural completeness for `UniversalUastExtractor` and Layer 4 extensions.

### 4.3 Memory & Performance Invariants

1. **Zero per-node heap strings (with lazy `string_pool` for synthesized strings):** All identifiers, operators, literal lexemes, and paths present verbatim in `ctx.source` MUST be zero-copy `SourceSlice` byte offsets into `ctx.source`. For synthesized or unescaped values (e.g. project name inferred from `Api.csproj` filename stem, XML/JSON unescape, normalized path), `UastArena` provides a lazy `strings: String` pool addressed via high-bit-tagged `SourceSlice` (`start` bit 31 = arena pool, bit 31 = 0 = `ctx.source`), allocating **0 bytes** for regular code files.
2. **Contiguous arena storage & streaming lifetime:** All nodes live in `UastArena::nodes` (`Vec<UastNode>`) and all child lists live in `UastArena::children` (`Vec<NodeId>`), pre-sized from `ctx.source.len()` and reusable per worker thread via `UastArena::clear()`. Each manifest gets its own compact arena; source-file arenas are dropped immediately after Layer 3/4 extraction.
3. **Zero string-based Tree-sitter kind matching on hot paths:** Tree-sitter frontends MUST pre-resolve grammar `kind_id: u16` values once via `define_node_kinds!` (`LazyLock`).
4. **Immediate CST disposal:** `tree_sitter::Tree` (and any custom parser scratch state) MUST be dropped before `parse_to_uast` / `parse_manifest_to_uast` returns.
5. **Single-pass traversal:** Both CST → UAST lowering and UAST → `ParsedFile` extraction run in $O(N)$ linear time over node count with bounded stack depth.

---

## 5. Frontend Categories & Lowering Guidelines

### 5.1 Category A — Tree-sitter Code Languages
*C#, TypeScript/TSX/JS, Java, Python, Go, Rust, Kotlin, PHP, C/C++, Ruby, Swift, Scala, F#, Elixir, Haskell, OCaml, Lua, Groovy, Perl, Bash/Shell.*

- Implement `src/files/<lang>.rs` (`FileParser` + `pub const ID: ParserId`), `src/files/<lang>/kinds.rs` (`define_node_kinds!`), and `src/files/<lang>/uast.rs` (single full-file lowering pass). Do not use `mod.rs`.
- Never create a separate `uast/body.rs` for function bodies.
- Extract modifiers via `ce_parser_sdk::extract_uast_modifiers` (or language-exact rules matching `ce1`) directly into `SyntaxModifiers`.
- Preserve `BlockStatement.has_comment` by checking comment siblings/children inside block nodes during CST traversal before dropping comment tokens.

### 5.2 Category B — Custom / Non-Tree-sitter & Composite Template Parsers
*Razor (`.razor`/`.cshtml`/`.aspx`), XAML (`.xaml`/`.axaml`), SQL (`.sql`), Protobuf (`.proto`), GraphQL (`.graphql`), Thrift, Prisma, CFML.*

- Cross-platform formats (`json`, `yaml`, `toml`, `xml`, `sql`, `proto`, `graphql`, `thrift`, `prisma`, `markdown`, `shell`, `make`) live in **`parsers/common`** (`ce-parser-common`) and are reused across platforms via `ParserId` — never duplicated inside a platform crate.
- Platform-specific templates (`razor`, `xaml`, `sfc`, `jvm_views`) live inside their own platform's `src/files/`.
- Keep the custom lexer/scanner/XML parser private inside `<lang>.rs` / `<lang>/uast.rs`.
- Lower into standard `UastArena` constructs:
  - **UI templates (Razor, XAML):** `UiElement` for tags/components, `KeyValueExpression` for tag attributes/bindings, `Annotation` for directives (`@page`, `@inject`, `@model`), `ImportDeclaration` for `@using` / `clr-namespace:`, `BaseTypeClause` for `@inherits` / `x:Class` code-behind.
  - **Embedded host code (Razor `@code { ... }` / `<script>`, Vue/Svelte `<script>`, Markdown fenced code):** resolve the target `FileParser` lazily via `ctx.registry` (incrementing `ctx.embed_depth`, stopping at `MAX_EMBED_DEPTH` — never importing another platform crate), invoke `parse_to_uast` on the embedded slice, and splice into the parent `UastArena` via `UastArena::splice_from(&mut self, child_arena, child_root, byte_offset, line_offset)` which rebases **both** `TextSpan` and every `SourceSlice` (including interned `string_pool` slices) across all `NodePayload` variants. Never hand-roll per-parser span rebasing.
  - **SQL (`.sql`):** `SqlStatement { operation, raw_sql }` plus `TypeDeclaration` / `FunctionDeclaration` for DDL (`CREATE TABLE`, `CREATE PROCEDURE`, `CREATE VIEW`).
  - **IDL / Schema (Protobuf, GraphQL, Thrift, Prisma):** `NamespaceDeclaration` (`package`), `ImportDeclaration` (`import`), `TypeDeclaration` (`message`/`service`/`enum`/`model`), `FunctionDeclaration` (`rpc`/query/mutation), `MemberDeclaration` (fields with `TypeReference`).

### 5.3 Category C — Infrastructure, Config & Documentation Parsers (`parsers/infra`)
*Dockerfile, Docker Compose, Kubernetes YAML, Terraform/HCL, CloudFormation, CI Pipelines (GitHub Actions / GitLab CI / Azure Pipelines), OpenAPI, Ansible, Nix, Rego, Starlark.*

- Reuse `ce-parser-common` (`yaml`, `json`, `toml`, `xml`) privately inside `parsers/infra` and emit canonical `UastArena` nodes (`Document`, `TypeDeclaration`, `MemberDeclaration`, `ImportDeclaration`, `CallExpression`, `KeyValueExpression`, `LiteralExpression`, `Annotation`).
- Platform-specific config semantics (`appsettings.json`, `web.config`, `wrangler.toml`, `application.yml`) live in `ce-semantics/src/<platform>/configs.rs` operating over the standard JSON/XML/TOML/YAML `UastArena`.
- Map domain semantics (Kubernetes `Deployment`/`Service`, OpenAPI `Endpoint`, Dockerfile stages/base images, Terraform `CloudService` resources, CI jobs) in `ce-semantics` (`apply_uast_semantics` or `ExtensionRegistry`), never by bypassing UAST.

### 5.4 Category D — Project & Workspace Manifest Parsers (`src/projects/`)
*`.csproj`/`.fsproj`/`.vbproj`, `.sln`/`.slnx`, `Directory.*.props`, `Cargo.toml`, `package.json`, `tsconfig.json`, `pnpm-workspace.yaml`, `pom.xml`, `build.gradle(.kts)`, `go.mod`, `go.work`, `pyproject.toml`, `composer.json`, `Gemfile`, `pubspec.yaml`, `CMakeLists.txt`, `Package.swift`, `mix.exs`, etc.*

- Implement `ProjectParser` inside `parsers/<platform>/src/projects/<manifest>.rs`.
- Perform **zero `std::fs`** calls: parse only the single `ctx.source` buffer into `WorkspaceDeclaration`, `ProjectDeclaration`, `PropertySheetDeclaration`, `PackageDependency`, `ProjectReference`, `BuildProperty`, and `FileEntry` nodes inside `UastArena`.
- Declare `preferred_parsers() -> &'static [ParserId]` using compile-time `ID` constants from the platform's own `files/` plus reused `ce_parser_common::*::ID` / `ce_parser_infra::*::ID`.
- Leave all cross-manifest inheritance and version merging (`Directory.Packages.props` → `.csproj`, Cargo `[workspace.dependencies]`, parent `pom.xml`, `pnpm-workspace.yaml`) to `ce-semantics::project_resolver`.

---

## 6. Prohibited Anti-Patterns & Automated Enforcement

The following patterns are **architectural violations** and MUST be rejected in code review and CI:

| # | Forbidden Pattern | Why It Violates the Architecture |
| :--- | :--- | :--- |
| 1 | Calling `tree_sitter` in `ce-semantics`, `ce-indexing`, or outside `files/<lang>/{uast,kinds}.rs` | Leaks raw CST across the parser boundary; duplicates extraction logic per language. |
| 2 | Adding `ce-ontology` or `ce-semantics` as a dependency of any `parsers/*` crate | Breaks the compile-time Single-Output Law (`FileParser`/`ProjectParser` -> UAST only). |
| 3 | Direct `Cargo.toml` dependency between two `parsers/<platform>` crates | Risks cycles and couples unrelated platforms; use lazy `ctx.registry` lookup by `ParserId` instead. |
| 4 | Calling `std::fs` or walking directories inside any `FileParser` or `ProjectParser` | Breaks purity, unit testability, nested-project isolation, and single-pass Rayon scheduling. |
| 5 | Maintaining two UAST converters per language (e.g. `uast.rs` + `uast/body.rs`) | Doubles maintenance cost and creates silent divergence between file UAST and body scopes. |
| 6 | Re-parsing files in `ce-indexing` (e.g. `enrich_parsed_file_with_uast`) | Doubles parse latency and hides incomplete UAST extraction behind a patch layer. |
| 7 | Reverse projection (`ParsedFile -> UastArena` via `uast_bridge`) | Inverts dataflow direction; UAST must be the source of `ParsedFile`, never its projection. |
| 8 | Dumping children flat into `SyntaxListKind::General` while leaving typed `NodePayload` slots empty | Makes UAST unusable by `UniversalUastExtractor` and forces downstream hacks. |
| 9 | Raw source regex scraping in Layer 3/4 for constructs representable in UAST | Fragile, misses scoping/comments/nesting, violates canonical AST ownership. |
| 10 | Language-specific `if lang == "csharp"` branches inside `UniversalUastExtractor` | Breaks language agnosticism; use `LanguageSemanticProfile`, `ScopeAnalysisProfile`, or `ce-semantics/src/<platform>/hooks.rs`. |
| 11 | Legacy `mod.rs` module files inside new/migrated Rust 2024 crates (`parsers/*`, `ce-semantics`) | Violates repository Rust 2024 `foo.rs` + `foo/` layout standard. |
| 12 | Duplicating cross-platform formats (e.g. `graphql`, `sql`, `yaml`) inside a platform crate | Re-creates duplicate parsers; shared formats belong exclusively in `parsers/common` or `parsers/infra`. |

### Automated Architectural Guardrail (Workspace Test)

A workspace integration test (`cargo test`) enforces these invariants automatically on every migrated crate:
1. **`Cargo.toml` dependency wall:** No `parsers/*` crate depends on `ce-ontology`, `ce-semantics`, `ce-indexing`, `ce-storage`, or another `parsers/<platform>` crate; neither `ce-semantics` nor `ce-indexing` depends on `tree-sitter`.
2. **Import & I/O boundary check:** No file under `parsers/*` uses `std::fs` (outside `tests/`). Within `parsers/*`, `tree_sitter` appears only inside `src/files/<lang>/{uast,kinds}.rs` (or single-file `src/files/<lang>.rs`).
3. **No dual converter & Rust 2024 layout:** No `body.rs` duplicate converter and no `mod.rs` files exist inside migrated crates.
4. **Registered `ParserId` integrity:** Every `ParserId` returned by every `ProjectParser::preferred_parsers()` resolves in `ParserRegistry` after registering all `PlatformPlugin`s.
5. **Dual parity verification:** Every migrated platform passes both `ce-uast-diff.py` (UAST parity) and `ce-diff` (Layer 1–4 graph parity) against `ce1`.

---

## 7. Platform Migration Playbook

After Wave 0 establishes the crate skeleton and compile-time walls, platforms MUST be migrated **one platform crate at a time**. Do not start the next platform until the current one passes every gate below with zero regressions.

### Step-by-Step Checklist (Per Platform)

1. **Inventory Legacy Extraction:**
   - Catalog every `NodeKind`, `RelationshipKind`, node property, `UnresolvedRef`, `FileSemantics` entry (`CallSite`, `DecoratorSite`, `BaseTypeSite`, `MemberTypeSite`, `MethodSite`), manifest rule (from `ce-indexing/src/projects/`), config rule (from `ce-indexing/src/config_enrichment/`), and special case (entry points, SQL, `DbContext`, test detection) produced by the legacy parser.
2. **Create Pure Platform Crate (`cli/crates/parsers/<platform>/` — Rust 2024 layout):**
   - Add `Cargo.toml` depending only on `ce-uast`, `ce-parser-sdk`, (optionally `ce-parser-common`), and private raw parser crates (zero `ce-ontology`).
   - Implement `src/files/<lang>.rs` (+ `<lang>/{kinds.rs, uast.rs}`), exporting `pub const ID: ParserId`, merging any legacy `uast/body.rs` into the single full-file converter, and populating all mandatory typed `NodePayload` fields (§4.1).
   - Implement `src/projects/<manifest>.rs` (`ProjectParser` returning manifest `UastArena` + `preferred_parsers() -> &'static [ParserId]`, zero `std::fs`).
   - Export `<Platform>Platform: PlatformPlugin` in `src/lib.rs`.
   - Verify `ce-uast-diff.py` stays at target `full-exact` parity.
3. **Extend Universal Extractor & Project Resolver (`ce-semantics`) — Generically Only:**
   - Ensure `UastExtractOutput` carries full `semantics: FileSemantics` (calls, decorators, `base_types`, `member_types`, `methods`).
   - Add any missing language-agnostic extraction capability (`TypeReference` unwrapping, SQL literal classification, `UiElement` renders, cross-manifest inheritance rule) using only `UastArena` + declarative profiles — zero language-name branches.
4. **Add Platform Semantics Module (`cli/crates/ce-semantics/src/<platform>/`):**
   - Port `profiles.rs` (`LanguageSemanticProfile`, `ScopeAnalysisProfile`), `libraries.rs` (`ExtensionRegistry`), `configs.rs` (platform config semantics over JSON/XML/TOML/YAML UAST), and strictly bounded `hooks.rs` (`apply_uast_semantics`).
   - Zero `tree-sitter` imports.
5. **Wire Composition Root & Delete Legacy Code:**
   - Register `<Platform>Platform` + semantics bundle in `ce-cli`.
   - **Delete** legacy raw-CST walkers (`walker.rs`, `helpers.rs`, `attributes.rs`, `uast/body.rs`) and corresponding hardcoded branches from `ce-indexing/src/projects/` and `ce-indexing/src/config_enrichment/`.
   - Register the crate in the automated architectural guardrail test (§6).
6. **Verify All Gates Before Moving On:**
   - `cargo clippy --workspace --lib --bins -- -D warnings` — 0 warnings.
   - `cargo test --workspace` — 100% pass (including architectural guardrail & `ParserId` integrity tests).
   - `ce-uast-diff.py` — 100% `full-exact` UAST parity on benchmark repos.
   - `ce-diff` — Layer 1–4 graph parity on benchmark repos (zero regressions vs pre-migration baseline).

---

## 8. Migration Status Matrix

| Wave | Scope | Current State | Target State |
| :--- | :--- | :--- | :--- |
| **Wave 0 (Foundation & Walls)** | `ce-uast`, `ce-parser-sdk`, `ce-semantics`, `ce-indexer-v2`, `parsers/common`, `parsers/infra` | **DONE** — `ce-uast` project nodes + `string_pool` + `splice_from`; `ce-parser-sdk` zero-ontology; `ce-semantics` zero-`tree-sitter` + `project_resolver` + `UniversalUastExtractor`; `parsers/common` (12 shared formats) + `parsers/infra` (10 cloud/CI/contract formats) pure UAST; `ce-indexer-v2` sole production engine across `ce-cli`, `ce-server`, and `ce-http-server`; legacy `ce-indexing`, `ce-parsers-shared`, and `uast_bridge.rs` deleted; `architecture_invariants` enforces all §6 walls automatically across all 22 `parsers/*` crates and `ce-semantics`. | **Full hard cutover:** delete `uast_bridge.rs`, `ce-parsers-shared`, and legacy `ce-indexing`; enforce compile-time & CI walls across all parser crates, `ce-semantics`, and `ce-indexer-v2`. |
| **Wave 1 (Reference Platform)** | **`parsers/dotnet`** + `ce-semantics/src/dotnet` | **DONE** — pure UAST `parsers/dotnet` crate (`files/{csharp,fsharp,vb,razor,xaml,bicep}` + `projects/{csproj,sln}`, Rust 2024 layout, zero `ce-ontology`, zero `std::fs`) + `ce-semantics/src/dotnet/{profiles,libraries,configs,hooks}` (zero `tree-sitter`); wired into `ce-cli` & `ce-http-server`; verified by `dotnet_uast_e2e` & `architecture_invariants`. | Complete reference platform crate (`files/` + `projects/` -> pure UAST, Rust 2024 layout) + `ce-semantics/src/dotnet/{profiles,libraries,configs,hooks}`; legacy walkers deleted. |
| **Wave 2 (Core Tier-1 Platforms)** | `parsers/js`, `parsers/jvm`, `parsers/python`, `parsers/go`, `parsers/rust` | **DONE** — all 5 pure UAST platform crates (`ce-parser-{js,jvm,python,go,rust}`) with `files/` + `projects/` and matching `ce-semantics/src/{js,jvm,python,go,rust}` modules wired into `ce-cli` & `ce-http-server`; duplicated GraphQL parser eliminated (reuses `parsers/common`). | Pure per-platform UAST crates + `ce-semantics/src/<platform>/`; legacy walkers deleted. |
| **Wave 3 (Systems & BEAM Platforms)** | `parsers/cpp`, `parsers/apple`, `parsers/zig`, `parsers/beam` | **DONE** — all 4 pure UAST platform crates (`ce-parser-{cpp,apple,zig,beam}`) with `files/` + `projects/` (reusing `ce-parser-common::make::ID` where applicable) and matching `ce-semantics/src/{cpp,apple,zig,beam}` modules wired into `ce-cli` & `ce-http-server`. | Pure per-platform UAST crates + `ce-semantics/src/<platform>/`; legacy walkers deleted. |
| **Wave 4 (Remaining Platforms)** | `parsers/php`, `parsers/ruby`, `parsers/dart`, `parsers/haskell`, `parsers/ocaml`, `parsers/lua`, `parsers/perl`, `parsers/abap`, `parsers/cobol`, `parsers/coldfusion` | **DONE** — all 10 pure UAST platform crates (`ce-parser-{php,ruby,dart,haskell,ocaml,lua,perl,abap,cobol,coldfusion}`) + `ce-semantics/src/<platform>` modules wired into `ce-cli` & `ce-http-server`; legacy paradigm crates `ce-parsers-{oop,procedural,functional,infra}` completely deleted. | 1 pure UAST crate per platform + `ce-semantics/src/<platform>/`; retire old `ce-parsers-{oop,procedural,functional,infra}` crates completely. |
