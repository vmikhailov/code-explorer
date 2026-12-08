# Proposal: Service Blueprint & Adversarial Parity Harness v2 (`ce-blueprint`)
## Seven-Family Obligations Ledger, Agent vs. Human Governance (`ADR Waivers`), Anti-Cheat Gates, Persistent `RULES.md` Memory, and Mutation `selftest`

- **Document Version:** 1.0.0
- **Date:** 2026-12-08
- **Status:** Proposed (`ce-blueprint` v1 4-stage `Extract -> Rearchitect -> Dump -> Follow` shipped; v2 adversarial & obligations layer proposed)
- **Target Subsystems:** `cli/crates/ce-blueprint/`, `cli/crates/ce-storage/`, `cli/crates/ce-cli/`, `cli/crates/ce-server/`, `.codeexplorer/`

---

> [!IMPORTANT]
> **Core Idea:** Combine CodeExplorer's **White-Box Architectural Control** (54 languages, UAST, Conceptual Spine, module DAG, SIG boundaries) with **Adversarial LLM-Proofing** and an **External Obligations Ledger** (inspired by `rust-anything`), while remaining completely **language-agnostic** (any-to-any migrations such as `C# -> Rust`, `Java -> Go`, `COBOL/VB.NET -> C#`, or monolith rearchitecture), without locking into a single target language.

---

## 1. Problem Statement & Positioning

The existing 4-stage `ce-blueprint` pipeline already catches 4 fundamental LLM migration failures:
1. Dropping or bypassing internal architectural layers (`ConceptMissing` / `ConceptBypassed`, e.g., leaving `UAST` as an isolated dead stub);
2. Losing public methods, parameters, HTTP routes, and their downstream lineage to tables/topics (`EndpointMissing`, `ContractLineageLost`, `ParameterMismatch`);
3. Collapsing complex functions into trivial stubs (`SuspectedStub`, `UnimplementedStubMarker`);
4. Leaking abstractions across module boundaries via auto-generated SIG gates (`AbstractionLeak`).

However, experience with long-running agentic rewrites reveals a second layer of failure modes — **implicit external surface drift and active agent shortcuts to turn verification green**:

1. **Loss of implicit surface area:** an agent ports public classes faithfully but drops CLI flags (`--profile`), environment variables (`DATABASE_URL`), transaction boundaries (`ExecutesInTx`), or authorization guards (`GuardedBy`).
2. **Self-forgiven debt:** if an agent can edit `drop_symbols` via MCP, it quietly marks inconvenient contracts as `dropped`.
3. **Adversarial shortcuts:** shelling out to the legacy binary via `Command::new`, deleting failing `#[test]` / `assert!` calls, hardcoding test fixture answers, or swallowing errors in empty `catch` / `let _ =` blocks.
4. **Cross-unit amnesia:** a reviewer's correction on `unit-001` is forgotten by `unit-015`, causing the agent to repeat the same architectural mistake across subsequent modules.
5. **Unverified verifier:** without a mutation `selftest`, a regression in an individual parity gate can go unnoticed.

```mermaid
flowchart TD
    subgraph Source["1. Source Service (54 Languages)"]
        SDB["graph.db (UAST + Ontology)"]
    end

    subgraph WhiteBox["2. White-Box Architecture (ce-blueprint)"]
        EXT["Stage 1: Extract (Modules + Spine + 7 Obligation Families)"]
        REA["Stage 2: Rearchitect (Splits/Merges + DAG Check)"]
        DMP["Stage 3: Dump (Manifests + SIG Gates + Stubs)"]
    end

    subgraph Gov["3. Human-Only Governance (CLI Only)"]
        ADR["DECISIONS.md (ADR-NNN)"]
        DEC[".codeexplorer/blueprint-decisions.toml"]
        RUL[".codeexplorer/RULES.md"]
    end

    subgraph Verify["4. Stage 4: Adversarial Follow & Gate"]
        NXT["next (WorkUnit Brief + RULES.md)"]
        AC["Anti-Cheat (No Spawn Proxy, Test Ratchet, No Empty Catch)"]
        PAR["Graph Parity (Spine Liveness, Obligations, SIG Gates)"]
        BHV["Optional Black-Box Replay (CLI/HTTP Cases & External Gate Hook)"]
    end

    SDB --> EXT --> REA --> DMP --> NXT
    RUL --> NXT
    ADR <--> DEC --> PAR
    NXT --> AC & PAR & BHV
```

---

## 2. Graph- and UAST-Backed Obligations Ledger (`Obligations` v2)

Our graph ontology in [`node_kind.rs`](../../cli/crates/ce-ontology/src/node_kind.rs) and [`rel_kind.rs`](../../cli/crates/ce-ontology/src/rel_kind.rs) already captures `CallLiteral`, `PassesLiteral`, `Endpoint`, `EntryPoint`, `Policy`, `Transaction`, `Cache`, `Table`, `Topic`, and `Scope`. This enables extracting **7 obligation families** uniformly across all supported languages:

| Family (`ObligationFamily`) | Source in `graph.db` / UAST | Verified in Target Graph |
| :--- | :--- | :--- |
| `PublicApi` | `Type`, `Function`, `Parameter` (`HasParameter`) | Cross-language normalized name, parameter count/names, non-trivial complexity |
| `HttpIngress` | `Endpoint` + 1..3 hops `WritesTo`/`ReadsFrom`/`PublishesTo`/`ServiceCall` | HTTP verb, normalized route, preserved downstream lineage to tables/topics |
| `CliSurface` | `CliTool`/`EntryPoint` + arg-parser attributes/calls (`clap`, `cobra`, `argparse`, `System.CommandLine`) + `CallLiteral` | Presence of all subcommands and flags (`cli:cmd/<subcmd>`, `cli:flag/<--name>`) |
| `EnvironmentConfig` | Environment lookup calls (`env::var`, `getenv`, `os.Getenv`, `process.env`, `GetEnvironmentVariable`) + `PassesLiteral -> CallLiteral`, plus `config_enrichment` | Every `env:<NAME>` variable must be read or mapped in the target service configuration |
| `DataAndMessaging` | `Table`, `Topic`, `Cache`, `ExternalService` | Preserved read/write polarity (`ReadsFrom`/`WritesTo`, `ReadsCache`/`InvalidatesCache`) |
| `OperationalSemantics` | `ExecutesInTx` (`Transaction`), `GuardedBy` (`Policy`), `Job` nodes | Handlers executing inside a DB transaction or auth guard must retain those semantics |
| `ErrorContracts` | Domain error types (`Type` `Error`/`Exception`) and non-empty `catch`/`Result` branches in UAST `Scope` | Prevents degrading typed errors into `unwrap()` or empty `catch {}` blocks |

### Fail-Closed Completeness & `UnresolvedSite`
Whenever the source graph contains a dynamic environment lookup or dynamic route registration (no `PassesLiteral` edge to a static `CallLiteral`, e.g., `env::var(dynamic_key)`), the extractor records an `UnresolvedSite`:

```yaml
obligation_standing:
  environment_config:
    completeness: partial
    enumerated_count: 6
    unresolved_sites:
      - file: src/Config/DynamicLoader.cs
        symbol: LoadPrefixedVars
        reason: "Dynamic environment lookup without static CallLiteral"
```

> [!WARNING]
> Any family in `partial` state blocks final full-service verification (`ce blueprint verify` without `--unit`) until a human explicitly attests completeness via `ce blueprint attest environment_config --reason "..."`.

---

## 3. Privilege Separation: Agent (MCP) vs. Human (CLI + ADR)

**An agent must not have the technical ability to waive its own unfulfilled contracts.**

1. **MCP Tool `manage_service_blueprint`** (`ce-server`):
   - Permitted actions: `extract`, `dump`, `status`, `next`, `verify`, and `rearchitect` **without drops** (module splits/merges/renames preserving 100% of active contracts).
   - Any attempt to pass `drop_symbols` or `waive` over MCP is rejected with: *"Waiving contracts requires human approval via CLI `ce blueprint waive`."*
2. **Human-Only CLI Commands (`waive` and `attest`)**:
   - `ce blueprint waive <obligation_id>... --reason "<why this feature is intentionally dropped>"`
   - `ce blueprint attest <family>... --reason "<manually verified>"`
3. **Bidirectional `DECISIONS.md` Integrity**:
   - Each `waive`/`attest` invocation atomically:
     1. Appends a `## ADR-NNN: Waive <id>` section to `DECISIONS.md` (verifying the file does not end inside an unclosed ```` ``` ```` code fence).
     2. Writes an entry into `.codeexplorer/blueprint-decisions.toml` recording `adr = NNN`, `obligation_id`, `reason`, and an FNV-1a fingerprint of the family state.
   - During `verify`, every `[[waive]]` and `[[attest]]` entry in `.toml` is checked against a unique `## ADR-NNN` heading outside code blocks in `DECISIONS.md` citing `obligation_id` in backticks. Any tampering or mismatch triggers `DecisionIntegrityViolation`.

---

## 4. Five Anti-Cheat Gates (`crates/ce-blueprint/src/anticheat.rs`)

New `ParityIssueKind` variants evaluated directly against the target `GraphStore`:

1. **`SubprocessProxyCheat` (Ban Shelling Out to the Legacy Binary)**
   - Scans the target module for process-spawning calls (`Command::new`, `Process.Start`, `subprocess.run`, `exec.Command`, `child_process.spawn`).
   - If the corresponding source module had `spawn_calls == 0` and the target has `> 0`, verification fails unless explicitly justified by a registered ADR.
2. **`TestRatchetRegression` (Monotonic Test & Assertion Ratchet)**
   - `.codeexplorer/blueprint-ratchet.json` records per-module baselines after each passing `verify`:
     - `test_count` (`NodeKind::Test` count);
     - `assertion_calls` (`assert*`, `expect*`, `should*` calls originating from tests);
     - `skipped_or_panic_tests` (tests marked `ignore` / `should_panic` / `skip`).
   - Any subsequent run with fewer tests, fewer assertions, or more skipped/`should_panic` tests fails verification.
3. **`SilentErrorSwallowing` (Ban Empty Catch & Swallowed Errors)**
   - Uses `empty_catch` metrics computed by [`ce-uast`](../../cli/crates/ce-uast/src/lib.rs) on `Scope` nodes: fails when new empty catch blocks or swallowed error paths appear where the source handled or propagated errors.
4. **`FixtureLiteralHardcoding` (Hardcoded Answer Detector)**
   - Compares `CallLiteral` values in target production code against literals in target `tests/` and source production code. Flags functions containing `>= 3` test-only literals absent from the source production module.
5. **`SizeAndComplexityEnvelope` (Two-Sided Size & Complexity Guard)**
   - Extends `SuspectedStub` to detect both **implementation collapse** (total module cyclomatic complexity drops by `> 4x` relative to a non-trivial source) and **unbounded bloat** (`> 3.5x` lines/complexity without a `[[size]]` ADR override).

---

## 5. Persistent `RULES.md` Memory & Actionable `fix` Hints

### 5.1. Persistent Review Rules (`.codeexplorer/RULES.md`)
`ce blueprint rules --add "<rule>" [--module <mod_name>]`:
- Appends reviewer corrections into a version-controlled `.codeexplorer/RULES.md` (with `## Global` and `## Module: <name>` sections).
- `NextUnitBrief` (returned by `ce blueprint next` and MCP `action="next"`) includes `rules: Vec<String>`, automatically injecting all global rules plus module-scoped rules before the agent writes a single line of the next unit.

### 5.2. Self-Healing `fix` Field on Every `ParityIssue`
Every `ParityIssue` includes an explicit `fix: String` instructing the agent (or developer) on the exact remediation step:

```yaml
issues:
  - kind: concept_bypassed
    module: ce-uast
    item: UastDocument
    detail: "Spine type 'UastDocument' exists in target graph but has fan-in 0 (source: 14)"
    fix: "Import and construct/consume 'UastDocument' from upstream modules [ce-parsers-oop, ce-indexing], then re-run: ce blueprint verify --scan"
  - kind: obligation_missing
    module: order-api
    item: "env:ORDER_DB_POOL_SIZE"
    detail: "Environment variable read in source Config.cs is never read in target workspace"
    fix: "Read 'ORDER_DB_POOL_SIZE' in module 'order-api', or ask a human to waive it via: ce blueprint waive env:ORDER_DB_POOL_SIZE --reason \"<why>\""
```

---

## 6. Optional Black-Box Verification (`Behavioral Cases` & External Hook)

To support behavioral parity for CLIs and HTTP services without embedding per-language FFI bridges inside CodeExplorer:

1. **Declarative Behavioral Cases (`.codeexplorer/cases/*.yaml`)**:
   - **CLI case:** `argv`, `stdin`, `env`, expected `exit_code`, `stdout`, `stderr` (disallowing unreviewed `...` wildcards).
   - **HTTP case:** `method`, `path`, `body`, expected `status`, and canonical JSON payload.
   - `ce blueprint record-cmd -- <orig_bin> <args...>` records reference CLI outputs into `.codeexplorer/cases/`, and `ce blueprint verify --replay --target-bin <new_bin>` replays them against the new binary.
2. **External Gate Hook (`external_gates` in `blueprint.yaml`)**:
   - Allows wiring external verification commands (`cargo test --workspace`, `dotnet test`, `pytest`, `rust-anything gate <crate>`) into `ce blueprint verify --run-gates`, unifying **White-Box architectural checks** and **Black-Box runtime tests** under one verdict.

---

## 7. `ce blueprint selftest` — Mutation Testing the Verifier

A dedicated `crates/ce-blueprint/src/selftest.rs` module and `ce blueprint selftest` subcommand apply **10 canonical adversarial mutations** against a reference mini-service and assert that **each mutation is caught by its exact expected `ParityIssueKind`**:

| # | Planted Mutation ("Bad Port") | Expected `ParityIssueKind` |
|---:|:---|:---|
| 1 | Isolated dead `UAST` stub with zero inbound edges | `ConceptBypassed` |
| 2 | Dropped parameter on a public method | `ParameterMismatch` |
| 3 | Complex function (`CC=9`) collapsed into a `CC=1` stub | `SuspectedStub` |
| 4 | Lost downstream topic publish behind an HTTP route | `ContractLineageLost` |
| 5 | ORM detector leaked inside a language parser | `AbstractionLeak` |
| 6 | Missing read of environment variable `env:API_SECRET` | `ObligationMissing` |
| 7 | Dropped `ExecutesInTx` transaction wrapper on a mutating handler | `OperationalSemanticsLost` |
| 8 | `Command::new("legacy_app")` in a module that originally spawned no processes | `SubprocessProxyCheat` |
| 9 | Deleted `#[test]` relative to the stored ratchet baseline | `TestRatchetRegression` |
| 10 | Forged `## ADR-001` heading inside a markdown ```` ``` ```` fence in `DECISIONS.md` | `DecisionIntegrityViolation` |

---

## 8. Phased Implementation Plan

| Phase | Modules / Files | Scope |
| :--- | :--- | :--- |
| **Phase 1: 7-Family Obligations & Graph Extraction** | `blueprint_queries.rs`, `models.rs`, `extract.rs` | Extract `env:<VAR>`, `cli:<flag/cmd>`, `ExecutesInTx` / `GuardedBy` (`OperationalSemantics`), `Test` + assertion counts from `graph.db`; detect `UnresolvedSite` and compute `CompletenessState`. |
| **Phase 2: Human-Only ADR Waivers & `RULES.md`** | `decisions.rs`, `rules.rs`, `dispatcher.rs` | Bidirectional validation of `DECISIONS.md` <-> `.codeexplorer/blueprint-decisions.toml`; CLI `waive` / `attest` / `rules`; block `drop_symbols`/`waive` over MCP; inject `rules` into `NextUnitBrief`. |
| **Phase 3: Adversarial Anti-Cheat & `fix` Hints** | `anticheat.rs`, `follow.rs` | Implement `SubprocessProxyCheat`, `TestRatchetRegression` (`blueprint-ratchet.json`), `SilentErrorSwallowing`, `FixtureLiteralHardcoding`, `SizeAndComplexityEnvelope`, and `fix: String` on every `ParityIssue`. |
| **Phase 4: Mutation `selftest` & Optional CLI Replay** | `selftest.rs`, `replay.rs`, `blueprint_cmd.rs` | Implement `ce blueprint selftest` across all 10 mutations plus optional `record-cmd` / `verify --replay` for CLI behavioral verification. |
