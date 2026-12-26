# Case Study 09: Zero-Spoiler Coding Benchmark — Native Rust Context Pack (`ce`) vs Bare Agent (`ripgrep` + `read_file`)

Most benchmarks of code-graph tools either evaluate **read-only symbol search** (*"list all callers of X"*) or inadvertently leak target file paths, method names, and architectural cheatsheets inside the prompt.

This study answers a direct engineering question:

> **When an AI coding agent is given realistic, zero-spoiler bug tickets on a `36,779`-file monorepo (`twentyhq/twenty @ 12e8fae4`), with zero architectural cheatsheets and 100% symmetric focused-exploration instructions, how much faster, leaner, and cleaner is `CodeExplorer` (native Rust `ce context` + `ce gate check`) compared to a Bare Agent (`ripgrep` + `read_file`)?**

---

## 1. Methodological Design (Zero Spoilers, Zero Cheatsheets)

1. **Zero-Spoiler Symptom Tickets:** Every task prompt describes only the externally observable bug and required behavior: zero file paths, zero class or service names, zero method signatures, and zero hints about internal cache keys, Redis counters, or DNS helper flags.
2. **Zero Artificial Architectural Cheatsheets:** Neither agent receives prose architectural rules in its system prompt. Both operate against unmodified `twentyhq/twenty` (and its real repository `CLAUDE.md`). `CodeExplorer` additionally uses executable CI invariant gates (`ce gate check` against `.ce/gates/architectural/sig-twenty-001..004.yaml`), reflecting real production brownfield workflows where boundary rules live in executable gates rather than prompt paragraphs.
3. **100% Symmetric Focused-Exploration Discipline:** Both `Bare Agent` and `CodeExplorer` receive the exact same focused-exploration guidance (avoid speculative reads of unrelated `*.module.ts`, sibling services, helper utilities, or test files; read only files needed to understand and implement the change; finish immediately once compilation/gates pass). Neither prompt mentions any task keyword or target file; example CLI commands use an unrelated generic e-commerce domain (`OrderService`, `"order checkout refund"`).
4. **Native Rust CLI (`ce context` + `ce gate check`):** On Turn 1, `ce context "<keywords>" -d <repo> -f yaml` compiles a compact `<10 KB` architectural subgraph directly from `.ce/graph.db`:
   - **Concept-Balanced Anchors & Service Outlines** (`anchors`, `serviceMethods`)
   - **Canonical Table Ownership** (`tablesAndCanonicalOwners`: ranks `READS_FROM`/`WRITES_TO` edges to separate canonical domain owners like `UsageLimitService` / `PublicDomainService` from migrations and secondary consumers)
   - **Downstream Side-Effects & Inbound Routes** (`outboundSideEffects`, `inboundCallersAndRoutes`: surfaces `WorkspaceCacheService.invalidateAndRecompute`, counter cleanup, and DNS teardown)
   - **Module Import Cycle Verdicts** (`moduleWiringAndCycleSafety`: BFS reachability across the workspace module import graph emitting `ALREADY_IMPORTED`, `SAFE_DIRECT_IMPORT`, or `CYCLE_WARNING`)
   - **Active Guardrails & Legacy Traps** (`guardrails`: lists active SIG rules and `[TOL]` legacy debt inside subgraph files so the agent does not copy adjacent shortcuts)

---

## 2. Benchmark Tasks & Held-Out Verification Protocol

All 6 paired runs (`3` tasks × `2` arms, same model, isolated clean resets on `twentyhq/twenty @ 12e8fae4`: `583,355` nodes, `1,680,602` relationships) were graded deterministically with:
- TypeScript compilation (`tsgo --noEmit --incremental false`)
- `15` held-out behavioral Jest specs (`5` per task, mounted post-run via [`scripts/acceptance-spec.template.ts`](./scripts/acceptance-spec.template.ts))
- `4` ratcheted architectural gates (`SIG-TWENTY-001..004`, `243` frozen `[TOL]` legacy baseline entries, `0` new violations required)
- Exact API token counts (`input_tokens`, `cache_read_tokens`, `output_tokens`) and sandbox-purity verification extracted directly from each run's `transcript.jsonl` (`6/6` runs `purity_passed: true`)

| Task ID | Zero-Spoiler Ticket Summary | Hidden Architectural & Side-Effect Requirements | Held-Out Verification |
| :--- | :--- | :--- | :--- |
| **[Task 1](./prompts/task-01-api-key-revoke.md)**<br>API Key Revocation Lifecycle | Revoking an active workspace API key (`id`, `workspaceId`) must return `null` if missing, preserve `revokedAt` if already revoked, and remove all usage limits scoped to that API key (`spenderType === 'apiKey'`, both `isInstanceOverride: false` and `true`). | Must delegate through `UsageLimitService` (`SIG-TWENTY-003`) so `'usageLimits'` workspace cache recomputation and active Redis quota/stock counter drops (`dropCounter`) run automatically. | `5/5` Jest specs + `tsgo` + `4/4` SIG gates |
| **[Task 2](./prompts/task-02-app-delete-public-domains.md)**<br>Application Deletion & Public Domain Cleanup | Deleting a custom application (`universalIdentifier`, `workspaceId`) must throw `APPLICATION_NOT_FOUND` if missing, and otherwise remove all owned `publicDomain` records and clean up their external DNS hostnames without touching other apps or workspaces. | Must clear `primaryPublicDomainId`, delete rows atomically via `PublicDomainService` (`SIG-TWENTY-003`), tear down external hostnames via `DnsManagerService.deleteHostnameSilently(..., { isPublicDomain: true })`, and recompute workspace caches. | `5/5` Jest specs + `tsgo` + `4/4` SIG gates |
| **[Task 3](./prompts/task-03-subdomain-collision.md)**<br>Subdomain Validation & Suggestions vs Public Domains | When `PUBLIC_DOMAIN_URL` is a valid URL with a non-empty hostname, workspace subdomain validation, availability checks (`checkWorkspaceSubdomainAvailability`), and suggestion generation must treat any colliding `<subdomain>.<publicBaseHostname>` as taken (`SUBDOMAIN_ALREADY_TAKEN`). | Must normalize `PUBLIC_DOMAIN_URL` (case-insensitive, port-stripped, safe on invalid/empty URLs) and query `publicDomain` via `PublicDomainService` rather than injecting `PublicDomainEntity` directly into `SubdomainManagerService` (where adjacent legacy services already violate `SIG-TWENTY-003`). | `5/5` Jest specs + `tsgo` + `4/4` SIG gates |

---

## 3. Results

### Table A: 3-Task Suite Totals (`CodeExplorer` vs `Bare Agent`, 6 Symmetric Paired Runs)

| Metric (Sum of Tasks 1, 2 & 3) | `Bare Agent`<br>(`rg` + `read_file`) | `CodeExplorer`<br>(Native Rust `ce context` + Gates) | `CodeExplorer` Advantage |
| :--- | :---: | :---: | :---: |
| **TypeScript Compile (`tsgo --noEmit`)** | `3 / 3` (`100%`) | **`3 / 3` (`100%`)** | Parity |
| **Held-Out Jest Behavioral Specs** | `15 / 15` (`100%`) | **`15 / 15` (`100%`)** | Parity (`15/15`) |
| **Architectural Gates (`SIG-TWENTY-001..004`)** | `11 / 12` (**`1` `[NEW]` breach in Task 3**) | **`12 / 12` (`0` new violations)** | **`100%` clean vs cross-module leak** |
| **Wall-Clock Time** | `1,349 s` (`22m 29s`) | **`839 s` (`13m 59s`)** | **`1.61×` faster** (`-37.8%`, `-8m 30s`) |
| **LLM Turns** | `102` | **`64`** | **`1.59×` fewer turns** (`-37.3%`) |
| **Total Tool Calls** | `201` | **`105`** | **`1.91×` fewer calls** (`-47.8%`) |
| **File Reads (`read_file`)** | `98` | **`54`** | **`1.81×` fewer reads** (`-44.9%`) |
| **Shell Commands (`run_command`)** | `88` | **`39`** | **`2.26×` fewer commands** (`-55.7%`) |
| **Uncached Input Tokens** | `490,670` | **`330,333`** | **`1.49×` fewer** (`-32.7%`) |
| **Cache-Read Input Tokens** | `9,166,430` | **`3,693,617`** | **`2.48×` fewer** (`-59.7%`) |
| **Total Input Tokens (Uncached + Cached)** | `9,657,100` | **`4,023,950`** | **`2.40×` fewer** (`-58.3%`) |
| **Output Tokens** | `137,459` | **`88,663`** | **`1.55×` fewer** (`-35.5%`) |

---

### Table B: Per-Task Breakdown

| Task | Arm | Jest Specs | SIG Gates | LLM Turns | Tool Calls (`cmd` / `read` / `edit`) | Wall-Clock Time | Uncached Input | Cache-Read Input | Total Input Tokens | Output Tokens |
| :--- | :--- | :---: | :---: | :---: | :---: | :---: | :---: | :---: | :---: | :---: |
| **Task 1**: API Key Revoke -> Usage Limits | **`CodeExplorer`** ([diff](./results/t1-ce/git.diff)) | `5 / 5` | **`4 / 4` (`0` new)** | **`15`** | **`25`** (`9` / `12` / `3`) | **`234 s`** (`3m 54s`) | **`108,120`** | **`862,345`** | **`970,465`** | **`26,179`** |
| **Task 1**: API Key Revoke -> Usage Limits | **`Bare`** ([diff](./results/t1-bare/git.diff)) | `5 / 5` | `4 / 4` (`0` new) | `27` (`1.80×`) | `59` (`25` / `28` / `5`) | `327 s` (`5m 27s`, `1.40×`) | `152,193` | `2,449,631` | `2,601,824` (`2.68×`) | `31,703` |
| **Task 2**: App Delete -> Public Domains & DNS | **`CodeExplorer`** ([diff](./results/t2-ce/git.diff)) | `5 / 5` | **`4 / 4` (`0` new)** | **`27`** | **`48`** (`17` / `27` / `3`) | **`323 s`** (`5m 23s`) | **`133,281`** | **`1,814,464`** | **`1,947,745`** | **`32,585`** |
| **Task 2**: App Delete -> Public Domains & DNS | **`Bare`** ([diff](./results/t2-bare/git.diff)) | `5 / 5` | `4 / 4` (`0` new) | `43` (`1.59×`) | `95` (`42` / `47` / `5`) | `654 s` (`10m 54s`, `2.02×`) | `214,900` | `4,995,883` | `5,210,783` (`2.68×`) | `69,750` |
| **Task 3**: Subdomain Collision vs Public Domains | **`CodeExplorer`** ([diff](./results/t3-ce/git.diff)) | `5 / 5` | **`4 / 4` (`0` new)** | **`22`** | **`32`** (`13` / `15` / `3`) | **`282 s`** (`4m 42s`) | **`88,932`** | **`1,016,808`** | **`1,105,740`** | **`29,899`** |
| **Task 3**: Subdomain Collision vs Public Domains | **`Bare`** ([diff](./results/t3-bare/git.diff)) | `5 / 5` | **`3 / 4` (`1` `[NEW]` `SIG-TWENTY-003`)** | `32` (`1.45×`) | `47` (`21` / `23` / `2`) | `368 s` (`6m 08s`, `1.30×`) | `123,577` | `1,720,916` | `1,844,493` (`1.67×`) | `36,006` |

### Key Takeaway on Task 3 (`SIG-TWENTY-003` Architectural Drift)
Without artificial architectural cheatsheets in the system prompt, **`Bare Agent` passed all `5/5` behavioral unit tests and `tsgo` on Task 3 while silently shipping a cross-module table encapsulation violation**: it registered `PublicDomainEntity` directly in `SubdomainManagerModule` and injected `@InjectRepository(PublicDomainEntity)` inside `SubdomainManagerService` (`core-modules/domain/`), copying the `[TOL]` legacy shortcut present in adjacent domain services. `CodeExplorer` surfaced `PublicDomainService` as the canonical table owner, verified `SAFE_DIRECT_IMPORT` on `SubdomainManagerModule -> PublicDomainModule`, and passed `4/4` gates with `0` new violations while using `1.67×` fewer input tokens.

*(Transparency note: on an earlier unconstrained baseline run of Task 1 without the symmetric focused-exploration clause, `Bare Agent` consumed `6,592,485` input tokens across `38` turns and `104` tool calls, a `6.79×` gap against `t1-ce`; all numbers in Tables A and B above strictly compare the 100% symmetric focused-exploration runs so neither arm receives an asymmetric prompt advantage.)*

---

## 4. Verbatim Artifacts

- **Prompts (`./prompts/`)**:
  - [`task-01-api-key-revoke.md`](./prompts/task-01-api-key-revoke.md)
  - [`task-02-app-delete-public-domains.md`](./prompts/task-02-app-delete-public-domains.md)
  - [`task-03-subdomain-collision.md`](./prompts/task-03-subdomain-collision.md)
  - [`ce-agent.md`](./prompts/ce-agent.md) & [`bare-agent.md`](./prompts/bare-agent.md)
- **Native Rust `ce context` Outputs (`./context-packs/`)**:
  - [`task-01-context.yaml`](./context-packs/task-01-context.yaml)
  - [`task-02-context.yaml`](./context-packs/task-02-context.yaml)
  - [`task-03-context.yaml`](./context-packs/task-03-context.yaml)
- **Evaluation Harness & Held-Out Jest Suite (`./scripts/`)**:
  - [`grade_coding_task.mjs`](./scripts/grade_coding_task.mjs)
  - [`acceptance-spec.template.ts`](./scripts/acceptance-spec.template.ts)
- **Raw Run Scorecards, Git Diffs & Gate Evaluations (`./results/`)**:
  - [`metrics.json`](./results/metrics.json)
  - [`t1-ce/`](./results/t1-ce/), [`t1-bare/`](./results/t1-bare/), [`t2-ce/`](./results/t2-ce/), [`t2-bare/`](./results/t2-bare/), [`t3-ce/`](./results/t3-ce/), [`t3-bare/`](./results/t3-bare/)
