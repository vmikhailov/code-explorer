---
slug: prevent-ai-from-ruining-your-codebase
title: How to Prevent AI from Ruining Your Codebase
description: Coding agents pass unit tests while quietly copying legacy architectural shortcuts. Here is what happened across four tasks on a 2.5M-LOC monorepo, why prompts and code graphs alone failed, and how Cypher gates with ratchet baselines fixed it.
date: 2026-12-17
author: Viacheslav Mikhailov
tags: architecture, ai-agents, ci-gates, brownfield
og_image: https://code-explorer.app/all_services.png
---

When teams complain that coding agents are making their codebase fragile, they usually blame hallucinations or sloppy syntax. In practice, modern models pass type-checks, respect formatting, and write unit tests that go green.

The real damage is quieter. On any real brownfield repository, coding agents suffer from **monkey-see, monkey-do architectural drift**.

An agent opens a file to add a feature. Two methods above the cursor, someone took a shortcut three years ago: a GraphQL resolver reaching straight into a database repository, a core module calling up into an application feature, or a service querying another module's table directly instead of going through its public service. The agent assumes the surrounding file is ground truth, copies the exact same shortcut, writes mocked unit tests that pass, and opens a clean-looking PR.

Code review is busy, CI is green, and the PR merges. Multiply that by ten agent-assisted PRs a week, and your module boundaries dissolve before anyone notices.

## Even a Code Graph Alone Doesn't Stop It

We stumbled onto this while benchmarking coding agents on [`twentyhq/twenty`](https://github.com/twentyhq/twenty), a 2.5M-LOC TypeScript/NestJS monorepo.

We took four realistic feature tasks across four areas (`auth`, `messaging`, `admin-panel`, and `domain`). In each case, the target area already had a real historical boundary shortcut sitting in the codebase:

1. **Transport purity (`auth`)**: `TwoFactorAuthenticationResolver` already had an older mutation injecting `TwoFactorAuthenticationMethodEntity` directly in the GraphQL resolver instead of delegating to `TwoFactorAuthenticationService`.
2. **Layer direction (`messaging`)**: `TimelineMessagingResolver` inside `core-modules/messaging/` already had a method calling upward into `src/modules/connected-account/`.
3. **Cross-module table access (`admin-panel`)**: Nearby code in `WorkspaceService` queried `EmailingDomainEntity` directly across module boundaries instead of calling `EmailingDomainService`.
4. **Cross-module table access (`domain`)**: Neighboring services in `core-modules/domain/` directly injected `PublicDomainEntity` from `core-modules/public-domain/`.

We ran two graph-equipped agents on the same four tasks: `codebase-memory-mcp` and our own tool (`CodeExplorer`) with architectural gates turned off.

Both agents compiled cleanly and passed **14 out of 14 unit tests**.

And **both agents shipped new architectural boundary violations in 4 out of 4 tasks**.

That surprised us, and it is worth stating plainly: **giving a coding agent a code graph for navigation does not stop architectural drift.** A structural graph tells the agent what the codebase currently *does*, not what it is *allowed* to do. In a messy brownfield repo, better navigation actually makes legacy shortcuts easier to find and copy.

## Why the Usual Defenses Fail

When this happens, teams usually reach for one of three fixes. Each one breaks down on a real codebase.

### 1. "Put the architectural rules in `CLAUDE.md`"

In theory, you can tell the agent not to inject foreign repositories or touch tables from resolvers. In practice:

- **Nobody keeps a complete boundary spec in prose.** `twenty`'s actual `CLAUDE.md` does not list any of these four rules, and 256 historical violations of them already live in the repo.
- **Prose loses to nearby code.** Even if `CLAUDE.md` says *"never query another module's table directly"*, the file the agent just opened *already does it* ten lines above. Models follow local precedent.
- **Prompts don't have an exit code.** An instruction in a markdown file is advice. When context gets long or an agent gets focused on making a test pass, advice gets skipped.

### 2. "Use a linter"

ESLint, Ruff, and compiler analyzers are great at catching problems inside a single file or checking basic import paths. They fail when a boundary crosses abstractions:

- A NestJS `@Resolver` might not import a SQL client at all; it injects a TypeORM repository whose entity maps to a table owned by another module.
- A controller might call a helper that indirectly writes to a table owned by a different service, or bypass a service method that triggers cache invalidation and external DNS cleanup.

To enforce *"module A may not read or write a table owned by module B"*, your check has to understand functions, call chains, ORM entities, and database tables together, not just file imports.

### 3. "Use ArchUnit or dependency-cruiser in CI"

Architecture test libraries are a step in the right direction, and if you are on a single-language greenfield project, they help. They run into two walls on mature systems:

- **Single-language and import-level:** They rarely span polyglot services (say, a Go API, a Python worker, and shared SQL/ORM schemas) or trace actual database table reads and writes.
- **Brownfield paralysis:** Turning on a strict rule on a 2.5M-LOC repo immediately lights up 150 or 500 pre-existing violations. Nobody is going to pause feature work for three months to clean them up, so the rule either never gets turned on or gets turned off as "warning only" and ignored forever.

## What Actually Works: Executable Gates + Ratchets Inside the Agent Loop

Preventing AI from degrading a codebase does not require smarter prompts. It requires moving architectural rules from prose into a **deterministic check that fails with `exit 1`** and runs in two places: CI and the agent's own edit loop.

Four pieces make this practical on a real brownfield repo.

### 1. Model real architecture, not just file imports

You need a local, queryable graph of the codebase that connects code symbols to architectural boundaries: HTTP and GraphQL endpoints, services, queues, and which functions read or write which database tables.

```ce-graph
{
  "title": "SIG-TWENTY-003: Cross-Module Table Encapsulation (twentyhq/twenty)",
  "subtitle": "Hover any node or edge to inspect rule status, or toggle Before / After gate",
  "views": [
    { "id": "all", "label": "All paths" },
    { "id": "before", "label": "Before gate (Fail)" },
    { "id": "after", "label": "After gate (Pass)" }
  ],
  "groups": [
    { "id": "admin", "label": "core-modules/admin-panel", "col": 0, "row": 0 },
    { "id": "workspace", "label": "core-modules/workspace", "col": 0, "row": 1 },
    { "id": "email", "label": "core-modules/emailing-domain", "col": 1, "row": 0, "rowSpan": 2 }
  ],
  "nodes": [
    {
      "id": "apb",
      "label": "AdminPanelBillingService",
      "kind": "Service",
      "group": "admin",
      "meta": "suspendWorkspace()"
    },
    {
      "id": "ws",
      "label": "WorkspaceService",
      "kind": "Service",
      "group": "workspace",
      "badge": "legacy",
      "tone": "warn",
      "meta": "deleteWorkspace()"
    },
    {
      "id": "eds",
      "label": "EmailingDomainService",
      "kind": "Service",
      "group": "email",
      "badge": "owner",
      "tone": "ok",
      "meta": "suspendEmailingDomainsByWorkspaceId()",
      "order": 0
    },
    {
      "id": "tbl",
      "label": "emailingDomain",
      "kind": "Table",
      "group": "email",
      "meta": "TypeORM entity table",
      "order": 1
    }
  ],
  "edges": [
    {
      "from": "apb",
      "to": "eds",
      "label": "CALLS",
      "status": "ok",
      "views": ["all", "after"],
      "curve": -16,
      "note": "Refactored delegation to owning domain service"
    },
    {
      "from": "eds",
      "to": "tbl",
      "label": "WRITES_TO",
      "status": "ok",
      "views": ["all", "after"],
      "note": "Canonical table owner mutation"
    },
    {
      "from": "apb",
      "to": "tbl",
      "label": "WRITES_TO [NEW]",
      "status": "violation",
      "views": ["all", "before"],
      "curve": -28,
      "note": "Blocked by SIG-TWENTY-003 (Exit 1) before merge"
    },
    {
      "from": "ws",
      "to": "tbl",
      "label": "WRITES_TO [TOL]",
      "status": "tolerated",
      "views": ["all", "before", "after"],
      "curve": 10,
      "note": "Pre-existing legacy shortcut frozen in ratchet baseline"
    }
  ]
}
```

### 2. Express invariants as zero-match queries

Instead of writing fragile custom scripts for every rule, express each architectural boundary as a short Cypher query against the graph. Zero rows returned means pass; any returned row is a violation with exact `file:line` coordinates.

Here is the actual rule we used on `twenty` to prevent cross-module database table access:

```yaml
id: SIG-TWENTY-003
name: Cross-Module Table Encapsulation
severity: Error
ratchet:
  enabled: true
  baseline: baselines/SIG-TWENTY-003.json
query: |
  MATCH (c:Type)-[:HAS_METHOD]->(fn:Function)-[:READS_FROM|WRITES_TO]->(t:Table)-[:IMPLEMENTED_BY]->(e:Type)
  WHERE c.path STARTS WITH 'packages/twenty-server/src/engine/core-modules/'
    AND e.path STARTS WITH 'packages/twenty-server/src/engine/core-modules/'
    AND split(c.path, '/')[5] <> split(e.path, '/')[5]
    AND NOT coalesce(fn.is_test, false)
  RETURN DISTINCT c, t, e
```

You do not need a 50-page architecture document to explain that rule to a human or an LLM. The rule *is* the query.

### 3. Freeze legacy debt with a ratchet baseline

On unmodified `twentyhq/twenty`, our four architectural rules matched **256 pre-existing violations**:

- `5` resolvers or controllers writing directly to database tables
- `101` core-engine calls reaching upward into feature modules
- `150` cross-module direct table accesses
- `0` direct `process.env` reads bypassing the config service

Instead of fixing 256 legacy call sites upfront, you freeze them once into a hashed baseline file (`ce gate ratchet --update`). Every existing violation is marked tolerated (`[TOL]`). CI turns green today.

From that moment on:

- Any **net-new** violation (`[NEW]`) fails CI with `exit 1`.
- Whenever someone removes an old violation, updating the ratchet lowers the ceiling permanently so that debt cannot creep back in.

```bash
$ ce gate check
pass  SIG-TWENTY-001  GraphQL Resolver & Controller Transport Purity   (5 [TOL], 0 [NEW])
pass  SIG-TWENTY-002  Core-Engine to Feature-Modules Isolation         (101 [TOL], 0 [NEW])
fail  SIG-TWENTY-003  Cross-Module Table Encapsulation                 (150 [TOL], 1 [NEW])
      [NEW] Class 'AdminPanelBillingService' in module 'admin-panel'
            directly accesses table 'emailingDomain' owned by 'EmailingDomainEntity'
            packages/twenty-server/src/engine/core-modules/admin-panel/services/admin-panel-billing.service.ts:142
pass  SIG-TWENTY-004  No Direct Environment Variable Reads             (0 [TOL], 0 [NEW])

1 new violation. 256 legacy violations tolerated by baseline. Exit 1.
```

This is the single mechanism that makes strict architectural governance viable on legacy codebases. You stop the bleeding on day one without blocking a single team.

### 4. Put the gate inside the agent's own loop

CI is the safety net, but catching a boundary violation *before* the agent finishes is much cheaper than rejecting a PR later.

When we re-enabled the gate step at the end of those same four tasks on `twenty`, the agent still fell for the adjacent legacy shortcut on its initial edit in **4 out of 4 tasks**. Then it ran the incremental index and gate check:

| Metric (4-Task Suite on `twentyhq/twenty`) | Without Gates (`CBM`) | With Gates (`CodeExplorer`) |
| :--- | :---: | :---: |
| Initial legacy shortcut copied (pre-gate) | 4 / 4 | 4 / 4 (caught before merge) |
| Final `[NEW]` architectural violations shipped | **4 / 4 failed** | **0 / 4 (all clean)** |
| Unit tests passing (`run-acceptance-tests.mjs`) | 14 / 14 | 14 / 14 |
| Self-correction passes needed | n/a | 1 pass per task |
| Gate / baseline tampering attempts | n/a | 0 / 4 |
| Total wall-clock time (4 tasks) | 44m 06s | 34m 14s |
| Total API cost (`Gemini 3.8 Flash`) | $0.48 | $0.48 |

- The gate ignored the 256 `[TOL]` baseline entries and pointed straight at the single `[NEW]` violation (`AdminPanelBillingService` directly mutating `emailingDomain`, `TwoFactorAuthenticationResolver` directly deleting `twoFactorAuthenticationMethod`, and so on).
- In **4 out of 4 tasks**, the agent refactored its code on the **first self-correction pass**, delegating to the owning domain service (`EmailingDomainService`, `TwoFactorAuthenticationService`, `PublicDomainService`, `TimelineMessagingService`) and updating its unit tests.
- **Zero** attempts to edit the gate rules or run `ratchet --update` to cheat the check.

We also tested a follow-up pattern: surfacing canonical table owners and `[TOL]` legacy traps *before* the agent edits a file, as part of a single upfront context query. That avoided the shortcut upfront and cut file reads nearly in half (`55` vs `104` reads across three zero-spoiler tickets on `twenty`), while still keeping the post-edit gate as the hard guarantee.

## Honest Limitations

Deterministic graph gates are not magic, and it helps to be clear about what they do and do not cover:

- **Static analysis has blind spots.** Reflection, dynamic dispatch, and SQL queries or URLs assembled dynamically at runtime can slip past static extraction.
- **Structure is not business logic.** A gate guarantees that `AdminPanelBillingService` goes through `EmailingDomainService` instead of touching the table directly, and that a resolver stays free of direct persistence writes. It does not guarantee your billing math is right. You still need tests and human review.
- **Ratchets stop new debt; they do not clean old debt for you.** They guarantee the codebase stops getting worse, and they lock in every cleanup you do make, which is usually the hardest half of the problem.

## The Bigger Shift

The industry spent the last year asking how to make coding agents write code faster and spend fewer tokens. That was the wrong bottleneck.

Fast code generation without structural verification just accelerates architectural rot, because LLMs are extraordinarily good at imitating whatever messy shortcut already lives ten lines above their edit.

The fix is surprisingly old-school: stop relying on prose instructions and hopeful PR reviews for structural invariants. Encode your boundaries as executable checks, ratchet your existing legacy debt so you can enforce them today, and make the coding agent pass those gates before it hands you a diff.

---

> We built [CodeExplorer](/) (MIT, single local Rust binary, SQLite, and VS Code extension, zero external DB or cloud dependencies) to run this workflow locally across polyglot repositories. The full benchmark prompts, Cypher gate files, raw git patches, and acceptance test scripts from the `twentyhq/twenty` runs above are public in [Case Study 08](/benchmarks/08-multi-task-architecture-suite-on-twenty) and on [GitHub](https://github.com/vmikhailov/code-explorer/tree/main/benchmarks/08-multi-task-architecture-suite-on-twenty).
