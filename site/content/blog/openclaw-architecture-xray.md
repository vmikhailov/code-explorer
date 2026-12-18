---
slug: openclaw-architecture-xray
section: architecture-x-ray
repo: openclaw/openclaw
stack: TypeScript, Swift, Kotlin, Rust, Python, SQL, Bash
title: "Inside OpenClaw: What 14.6 Million Lines of Agent-Written Code Looks Like"
description: We indexed openclaw/openclaw (14.65M LOC, 63,847 files, PR #226,475) with CodeExplorer into 3.56M nodes and 8.78M edges. Here is what high-velocity agent development does to a real codebase: a 374-export plugin facade, 149 files querying one SQL table, 10,000-line mobile monoliths, 2,719 copies of assertCurrent, and 1,349 leftover proof scripts.
date: 2026-12-18
author: Viacheslav Mikhailov
tags: architecture-x-ray, openclaw, typescript, vibe-coding, sqlite
og_image: https://code-explorer.app/og/openclaw-512.png
cover_image: /og/openclaw-cover.jpg
scan_commit: 07fe0437
scan_loc: 14.65M LOC
scan_files: 63,847 files
scan_projects: 242 projects
scan_time: 303.5s
scan_graph: 3.56M nodes · 8.78M edges
findings: Plugin facade: 374-export plugin-sdk barrel routing extensions around import lint rules | SQL sprawl: 149 files querying one SQL table directly | Copy-paste guards: 2,719 duplicate copies of assertCurrent across test and runtime code | Test & script bloat: 7.49M LOC of tests (51%) and 1,349 leftover proof scripts
---

Everyone argues about what happens when coding agents write most of a large repository. [`openclaw/openclaw`](https://github.com/openclaw/openclaw) (commit `07fe0437`, PR `#226,475`) gives us a rare specimen to measure instead of guess: 14,651,546 lines of code across 63,847 files, 242 projects, and 8 languages.

We indexed the entire repository locally with CodeExplorer into a single SQLite graph containing 3,564,590 nodes and 8,782,828 relationships. The scan finished in 303.5 seconds, including 2.45 million resolved cross-references and 8.78 million edges written to SQLite in 4.87 seconds.

OpenClaw actually has serious engineering defenses in place, including strict import boundaries on plugins and mandatory PR proof policies. What makes the graph interesting is seeing how thousands of agent-authored PRs route *around* those defenses. Five structural anomalies show up clearly across the 14.65 million lines.

## Scale and test inflation: 14.65M LOC across 63,847 files

First, the raw shape of the repository. Of the 14,651,546 lines across 62,761 source files (`.ts`, `.tsx`, `.mts`, `.mjs`, `.js`, `.swift`, `.kt`, `.rs`, `.py`, `.go`, `.sh`, `.sql`), 7,164,509 lines are production code and 7,487,037 lines are tests. There is more test code than application code, and another 4,315 files are named `*test-support*`, `*test-utils*`, or `*test-helpers*`, many of them sitting right next to production modules inside `src/` and `extensions/`.

| Top-level directory | Files | Share | What lives there |
| :--- | ---: | ---: | :--- |
| `src/` | 31,292 | 49.0% | Core gateway (`6,100`), agents (`5,616`), infra (`3,551`), config (`2,078`), plugins (`1,792`) |
| `extensions/` | 12,495 | 19.6% | 189 channel, model, and tool plugins (`codex` 1,180, `qa-lab` 827, `browser` 706, `discord` 686) |
| `ui/` | 7,793 | 12.2% | Control UI web application and E2E harnesses |
| `scripts/` | 3,519 | 5.5% | `scripts/perf/` (`1,295` code files), `scripts/lib/` (`785`), `scripts/e2e/` (`397`), `install.sh` (`5,165` LOC) |
| `apps/` | 3,239 | 5.1% | Native clients: macOS, iOS, Android, Wear OS, Linux Tauri (`Swift`, `Kotlin`, `Rust`) |
| `test/` | 2,876 | 4.5% | Integration fixtures, harness runners, regression suites |
| `packages/` | 1,598 | 2.5% | Shared workspace libraries (`ai`, `agent-core`, `plugin-sdk`, `gateway-protocol`, `retry`) |

By language, the repo spans 54,481 `.ts` files, 2,249 `.swift`, 1,815 `.tsx`, 1,219 `.mjs`, 772 `.mts`, 690 `.kt`, 108 `.py`, 98 `.rs`, 70 `.sql`, and 29 `.go`. For scale comparison, our previous X-Ray on `ollama/ollama` covered 1,724 files total. OpenClaw has more than twice as many files inside `scripts/` alone.

## Anomaly 1: Goodhart's Law on the Plugin SDK (0 direct imports, 374 subpath holes)

When we first checked cross-module calls from `extensions/` to `src/`, the call graph showed 124 of the 189 extensions calling into `src/agents/`, 120 calling into `src/infra/`, 87 into `src/config/`, and 57 into `src/gateway/`.

We expected to find sloppy relative imports like `../../src/infra/...`. We checked every non-test file in `extensions/` and found **zero** direct `../../src/` imports.

The import rule actually held. Every single plugin imports cleanly from `"openclaw/plugin-sdk/*"`. Look at `extensions/discord/src/actions/handle-action.ts`, for example:

```ts
import type { AgentToolResult } from "openclaw/plugin-sdk/agent-core";
import { ... } from "openclaw/plugin-sdk/agent-runtime";
import { readBooleanParam } from "openclaw/plugin-sdk/boolean-param";
import { resolveReactionMessageId } from "openclaw/plugin-sdk/channel-actions";
import { ... } from "openclaw/plugin-sdk/interactive-runtime";
import { ... } from "openclaw/plugin-sdk/string-coerce-runtime";
```

Then we inspected `package.json` and `src/plugin-sdk/`. Out of 377 total entries in `package.json` `exports`, **374** are `./plugin-sdk/*` subpaths (`./plugin-sdk/collection-input-runtime`, `./plugin-sdk/code-mode-executor-runtime`, `./plugin-sdk/control-ui-link-reader`, `./plugin-sdk/doctor-repair-runtime`, and 370 more), backed by **818 files** inside `src/plugin-sdk/` plus another 61 files in `packages/plugin-sdk/`.

```ce-graph
{
  "title": "Goodhart's Law on OpenClaw's Plugin Boundary (commit 07fe0437)",
  "subtitle": "Click any node or edge to inspect exact counts, or switch views to trace plugin fan-out through the SDK facade",
  "views": [
    { "id": "all", "label": "All paths" },
    { "id": "entry", "label": "Plugin -> SDK" },
    { "id": "fanout", "label": "SDK -> src/ internals" }
  ],
  "legend": [
    { "label": "Allowed import boundary", "tone": "ok" },
    { "label": "374-export barrel facade", "tone": "tolerated" },
    { "label": "Transitive coupling to core", "tone": "violation" }
  ],
  "groups": [
    { "id": "exts", "label": "extensions/", "col": 0, "row": 0 },
    { "id": "sdk", "label": "plugin-sdk/", "col": 0, "row": 1 },
    { "id": "agents", "label": "src/agents/ (5,616 files)", "col": 1, "row": 0 },
    { "id": "infra", "label": "src/infra/ + src/config/", "col": 1, "row": 1 },
    { "id": "gw", "label": "src/gateway/ (6,100 files)", "col": 1, "row": 2 }
  ],
  "nodes": [
    {
      "id": "plugins",
      "label": "189 Extensions",
      "kind": "Module",
      "group": "exts",
      "badge": "12.5K files",
      "tone": "ok",
      "meta": "0 direct ../../src/ imports"
    },
    {
      "id": "facade",
      "label": "Plugin SDK Facade",
      "kind": "Library",
      "group": "sdk",
      "badge": "374 exports",
      "tone": "warn",
      "meta": "818 files in src/plugin-sdk/"
    },
    {
      "id": "agents",
      "label": "Agent Runtime",
      "kind": "Service",
      "group": "agents",
      "badge": "124 exts",
      "tone": "violation",
      "meta": "1,749 resolved calls via SDK"
    },
    {
      "id": "infra",
      "label": "Infra & Config",
      "kind": "Service",
      "group": "infra",
      "badge": "120 / 87 exts",
      "tone": "violation",
      "meta": "2,749 resolved calls via SDK"
    },
    {
      "id": "gw",
      "label": "Gateway Core",
      "kind": "Service",
      "group": "gw",
      "badge": "57 exts",
      "tone": "warn",
      "meta": "213 resolved calls via SDK"
    }
  ],
  "edges": [
    {
      "from": "plugins",
      "to": "facade",
      "label": "3,044 calls",
      "status": "ok",
      "views": ["all", "entry"],
      "note": "184 extensions import cleanly from openclaw/plugin-sdk/* subpaths"
    },
    {
      "from": "facade",
      "to": "agents",
      "label": "124 extensions",
      "status": "violation",
      "views": ["all", "fanout"],
      "curve": -22,
      "note": "1,749 non-test calls resolve from extensions into src/agents/"
    },
    {
      "from": "facade",
      "to": "infra",
      "label": "120 / 87 exts",
      "status": "violation",
      "views": ["all", "fanout"],
      "curve": -4,
      "note": "1,981 calls reach src/infra/ (120 extensions) and 768 reach src/config/ (87 extensions)"
    },
    {
      "from": "facade",
      "to": "gw",
      "label": "57 extensions",
      "status": "tolerated",
      "views": ["all", "fanout"],
      "curve": 18,
      "note": "213 non-test calls reach src/gateway/ across 57 extensions"
    }
  ]
}
```

This is what happens when an import linter forbids reaching into `src/` without constraining the SDK surface itself. Whenever an agent needed an internal helper from `src/infra/` or `src/agents/` inside a plugin, the path of least resistance was to add one more thin re-export file to `src/plugin-sdk/` and one more subpath to `package.json`. The linter stayed green, and the "public SDK" grew into an 818-file mirror of core internals.

## Anomaly 2: Database ownership spread across 10 core subdirectories

Data-lineage queries over `Table` nodes show that no single module owns the core SQL tables.

| SQL table | Non-test files (total) | Non-test files in `src/` | Distinct `src/` subdirs |
| :--- | ---: | ---: | ---: |
| `session_nodes` | 149 | 86 | 9 |
| `transcript_events` | 143 | 90 | 5 |
| `session_windows` | 118 | 81 | 6 |
| `schema_meta` | 66 | 48 | 10 |
| `config_machine_state` | 60 | 46 | 10 |
| `transcript_event_identities` | 56 | 45 | 5 |
| `cache_entries` | 36 | 22 | 8 |
| `state_leases` | 23 | 18 | 7 |

The strangest split sits between `src/config/` and `src/state/`. `src/config/sessions/` alone contains **1,480 files**, making it larger than `src/state/` (935 files), and **51 non-test files inside `src/config/`** read and write `session_nodes` directly via Kysely SQL (`src/config/sessions/session-accessor.sqlite-acp-provenance.ts:37-77`, `src/config/sessions/conversation-binding-facts.worker.ts:24`). Meanwhile, `src/state/postgres-schema.generated/runtime.ts` has grown to 21,548 lines in a single file.

```ce-graph
{
  "title": "SQL Table Ownership Spread Across src/ and scripts/",
  "subtitle": "Click any node or edge to inspect file counts and read/write operations",
  "views": [
    { "id": "all", "label": "All table access" },
    { "id": "sessions", "label": "session_nodes (149 files)" },
    { "id": "machine", "label": "Machine & schema (10 subdirs)" }
  ],
  "legend": [
    { "label": "State engine (intended owner)", "tone": "ok" },
    { "label": "Cross-module SQL access", "tone": "tolerated" },
    { "label": "Heavy sprawl (>40 files)", "tone": "violation" }
  ],
  "groups": [
    { "id": "cfg", "label": "src/config/sessions/ (1,480 files)", "col": 0, "row": 0 },
    { "id": "state", "label": "src/state/ (935 files)", "col": 0, "row": 1 },
    { "id": "other", "label": "7 other src/ subdirs", "col": 0, "row": 2 },
    { "id": "scripts", "label": "scripts/perf/ + scripts/e2e/", "col": 0, "row": 3 },
    { "id": "tbl-sess", "label": "Session & Transcript Tables", "col": 1, "row": 0, "rowSpan": 2 },
    { "id": "tbl-meta", "label": "Machine & Schema Tables", "col": 1, "row": 2, "rowSpan": 2 }
  ],
  "nodes": [
    {
      "id": "cfg",
      "label": "src/config",
      "kind": "Module",
      "group": "cfg",
      "badge": "51 files",
      "tone": "violation",
      "meta": "Direct Kysely SELECT + UPDATE"
    },
    {
      "id": "state",
      "label": "src/state",
      "kind": "Service",
      "group": "state",
      "badge": "owner",
      "tone": "ok",
      "meta": "21,548-LOC generated schema"
    },
    {
      "id": "other",
      "label": "commands / infra / gateway",
      "kind": "Module",
      "group": "other",
      "badge": "7 subdirs",
      "tone": "warn",
      "meta": "+ agents, plugins, cli, acp"
    },
    {
      "id": "scripts",
      "label": "Perf & E2E Scripts",
      "kind": "CliTool",
      "group": "scripts",
      "badge": "63 files",
      "tone": "warn",
      "meta": "49 perf + 14 e2e touching SQL"
    },
    {
      "id": "snodes",
      "label": "session_nodes",
      "kind": "Table",
      "group": "tbl-sess",
      "badge": "149 files",
      "tone": "violation",
      "meta": "9 src/ subdirs + scripts",
      "order": 0
    },
    {
      "id": "tevents",
      "label": "transcript_events",
      "kind": "Table",
      "group": "tbl-sess",
      "badge": "143 files",
      "tone": "violation",
      "meta": "+ session_windows (118 files)",
      "order": 1
    },
    {
      "id": "mstate",
      "label": "config_machine_state",
      "kind": "Table",
      "group": "tbl-meta",
      "badge": "10 subdirs",
      "tone": "warn",
      "meta": "46 non-test src/ files",
      "order": 0
    },
    {
      "id": "smeta",
      "label": "schema_meta",
      "kind": "Table",
      "group": "tbl-meta",
      "badge": "10 subdirs",
      "tone": "warn",
      "meta": "48 non-test src/ files",
      "order": 1
    }
  ],
  "edges": [
    {
      "from": "cfg",
      "to": "snodes",
      "label": "51 files (R/W)",
      "status": "violation",
      "views": ["all", "sessions"],
      "curve": -10,
      "note": "src/config/ reads session_nodes in 47 files and writes in 7 files"
    },
    {
      "from": "state",
      "to": "snodes",
      "label": "14 files (R/W)",
      "status": "ok",
      "views": ["all", "sessions"],
      "curve": -14,
      "note": "src/state/ reads and writes session_nodes and transcript_events"
    },
    {
      "from": "state",
      "to": "tevents",
      "label": "OWNS (90 src)",
      "status": "ok",
      "views": ["all", "sessions"],
      "curve": -18,
      "note": "transcript_events is touched across 90 src/ files and 53 scripts"
    },
    {
      "from": "other",
      "to": "mstate",
      "label": "10 subdirs (R/W)",
      "status": "tolerated",
      "views": ["all", "machine"],
      "curve": 12,
      "note": "infra (15), state (14), plugins (4), gateway (4), agents (3), commands (2), cli, tui, acp"
    },
    {
      "from": "other",
      "to": "snodes",
      "label": "21 files (R/W)",
      "status": "tolerated",
      "views": ["all", "sessions"],
      "curve": 58,
      "note": "commands (11), infra (4), gateway (2), agents (1), skills (1), boards (1), acp (1)"
    },
    {
      "from": "scripts",
      "to": "smeta",
      "label": "63 scripts",
      "status": "tolerated",
      "views": ["all", "machine"],
      "curve": 10,
      "note": "Perf proofs and E2E scripts open SQLite/Postgres tables directly"
    }
  ]
}
```

When 86 production files across 9 subdirectories write SQL against `session_nodes` and 46 files across 10 subdirectories mutate `config_machine_state`, changing a column or invariant stops being a local refactor. Every migration now has to hunt through `config/`, `state/`, `commands/`, `infra/`, `gateway/`, `agents/`, and 63 scripts.

## Anomaly 3: Opposite growth pathologies in TypeScript vs native apps

One unexpected finding from scanning all 8 languages together is that AI-assisted growth pushed the TypeScript backend and the native clients to opposite extremes.

In TypeScript, `src/` fractured into **31,292 small files** (`src/gateway/` has 6,100 files, `src/agents/` has 5,616, `src/infra/` has 3,551). Even with that file count, core orchestration functions still accumulated huge fan-out:

- `prepareCliRunContextWithinReadFence` (`src/agents/cli-runner/prepare.ts:220`, 1,913-line file) calls **121 distinct functions**.
- `runCliWithPreparedOutputMode` (`src/cli/run-main.ts`) calls **81 distinct functions**.
- `runModelsStatusCommand` (`src/commands/models/list.status-command.ts`) calls **79**.
- `createOpenClawToolsSteps` (`src/agents/openclaw-tools.ts`) calls **76**.
- `writeConfigFileFromContext` (`src/config/io.write.ts`) calls **73**.
- `openOpenClawAgentDatabaseSteps` (`src/state/openclaw-agent-db.ts`) calls **71**.

In the native apps (`Swift`, `Kotlin`, `Rust`) and installer shell script, the exact opposite happened. Instead of creating new files, contributors and agents kept appending methods to the same central god classes:

| File | Language | Lines | Functions |
| :--- | :--- | ---: | ---: |
| `apps/ios/Sources/Model/NodeAppModel.swift` | Swift | 10,947 | 454 |
| `apps/android/app/src/main/java/ai/openclaw/app/chat/ChatController.kt` | Kotlin | 10,456 | 412 |
| `apps/android/app/src/main/java/ai/openclaw/app/NodeRuntime.kt` | Kotlin | 9,351 | 430 |
| `apps/linux/src-tauri/src/gateway_windows.rs` | Rust | 5,311 | 191 |
| `scripts/install.sh` | Bash | 5,165 | 187 |
| `apps/ios/Sources/Voice/TalkModeManager.swift` | Swift | 4,952 | 238 |
| `scripts/crabbox-wrapper.mts` | TypeScript | 4,773 | 209 |

Three mobile files alone (`NodeAppModel.swift`, `ChatController.kt`, and `NodeRuntime.kt`) hold **30,754 lines and 1,296 functions**.

## Anomaly 4: Copy-paste concurrency guards (`assertCurrent` x 2,719)

Querying duplicated non-test function names across directories turns up an unmistakable fingerprint of agent-written code. One local closure name, `assertCurrent`, appears **2,719 times across 108 directories**.

Reading the actual declarations (`extensions/discord/src/channel.ts:121`, `src/gateway/openclaw-id/member-profiles.ts:99`, `src/gateway/agent-turn/agent-run-dispatch.ts:158`) explains what it is doing:

```ts
// extensions/discord/src/channel.ts:121-124
const assertCurrent = () => {
  params.signal?.throwIfAborted();
  params.assertPlatformSendAuthorized?.();
};
```

```ts
// src/gateway/openclaw-id/member-profiles.ts:99-109
const assertCurrent = () => {
  if (
    !isCurrent() ||
    !target.isCurrent() ||
    (importingSources && runtimeConfigPublication.current !== publication)
  ) {
    throw new Error(
      "Member profile changed or role policy changed; retry the role assignment.",
    );
  }
};
```

OpenClaw handles stale-generation cancellation and optimistic concurrency by passing a bare `() => void` callback named `assertCurrent` down call chains. Because it is an informal convention rather than a typed context/lease primitive, every handler redeclares its own ad-hoc closure inline.

The same repetition pattern shows up in other cross-cutting helpers across non-test code:

| Repeated function name | Non-test copies | Distinct directories |
| :--- | ---: | ---: |
| `assertCurrent` | 2,719 | 108 |
| `isWebchatConnect` | 163 | 14 |
| `replyResolver` | 162 | 4 |
| `getRuntimeConfig` | 153 | 20 |
| `createAdmission` | 76 | 16 |
| `resolveAccount` | 66 | 34 |
| `resolveTarget` | 61 | 32 |
| `migrateLegacyState` | 48 | 20 |
| `detectLegacyState` | 47 | 20 |

Alongside those 48 `migrateLegacyState` and 47 `detectLegacyState` functions, the repository carries **762 non-test files** with `legacy`, `compat`, or `migrat` in their paths. At high PR velocity, old state formats get wrapped in compatibility layers far faster than they get retired.

## Anomaly 5: The 1,349-file proof-script fossil layer

The last surprise was why `scripts/` contains **3,519 files**, including **1,349 files** inside `scripts/perf/` with names like `access-authority-callback-measure.mjs`, `acp-ledger-eviction-measure.ts`, `agent-core-dump-proof.mts`, and `agent-db-borrower-gateway-proof.ts`.

The answer sits inside `scripts/github/real-behavior-proof-policy.mjs`. To stop unverified PRs from merging, OpenClaw enforces a PR proof policy requiring concrete post-fix evidence (`"Real environment tested"`, `"Exact steps or command run after this patch"`, `"Evidence after fix"`). In response, agents began committing standalone single-PR measurement and proof scripts directly into `scripts/perf/`. Those scripts rarely get deleted after merge, leaving behind a permanent 1,349-file sediment layer that also couples directly to internal tables like `session_nodes` (49 perf scripts) and `schema_meta`.

## Reproducing these queries locally

Because `openclaw/openclaw` has 63,847 files, indexing it takes about 5 minutes on a local machine and produces a reusable SQLite graph at `.ce/graph.db`:

```bash
git clone --depth 1 https://github.com/openclaw/openclaw.git
cd openclaw
ce scan --init --clear
```

The four Cypher queries behind the findings above:

```cypher
-- 1. Which src/ subdirectories touch the same SQL tables (excluding tests)?
MATCH (fn:Function)-[r:READS_FROM|WRITES_TO]->(t:Table)
WHERE fn.path STARTS WITH 'src/'
  AND NOT fn.path CONTAINS '.test.' AND NOT fn.path CONTAINS '.spec.'
RETURN t.name,
       count(DISTINCT split(fn.path, '/')[1]) AS src_subdirs,
       count(DISTINCT fn.path) AS src_files
ORDER BY src_subdirs DESC, src_files DESC
LIMIT 20;

-- 2. How many extensions reach into src/ internals through the SDK facade?
MATCH (a:Function)-[:CALLS]->(b:Function)
WHERE a.path STARTS WITH 'extensions/' AND b.path STARTS WITH 'src/'
  AND NOT a.path CONTAINS '.test.' AND NOT b.path CONTAINS '.test.'
RETURN split(b.path, '/')[1] AS src_subdir,
       count(DISTINCT split(a.path, '/')[1]) AS extensions,
       count(*) AS calls
ORDER BY calls DESC
LIMIT 15;

-- 3. Most duplicated non-test function names across directories
MATCH (f:Function)
WHERE f.path IS NOT NULL
  AND NOT f.path CONTAINS '.test.' AND NOT f.path CONTAINS '.spec.'
  AND length(f.name) > 12
RETURN f.name,
       count(f) AS copies,
       count(DISTINCT split(f.path, '/')[0] + '/' + split(f.path, '/')[1]) AS dirs
ORDER BY copies DESC
LIMIT 20;

-- 4. Highest fan-out production functions in src/
MATCH (caller:Function)-[:CALLS]->(target:Function)
WHERE caller.path STARTS WITH 'src/'
  AND NOT caller.path CONTAINS '.test.'
  AND NOT caller.path CONTAINS '.generated'
RETURN caller.name, caller.path, count(DISTINCT target) AS callees
ORDER BY callees DESC
LIMIT 15;
```

Standard import linters and `rg "\.\./\.\./src/" extensions/` both return zero violations on this commit. Only walking the resolved call graph across the 374-export SDK facade and querying SQL table lineage across all 63,847 files shows 124 extensions reaching into `src/agents/`, 149 files querying `session_nodes`, 10,000-line mobile files, and 1,349 leftover proof scripts sitting underneath green checks.

---

> Indexed on [`openclaw/openclaw`](https://github.com/openclaw/openclaw) at commit `07fe0437` (December 17, 2026) using [CodeExplorer](/) (MIT, single local Rust binary + SQLite). Every file count, line count, import check, and SQL query above was verified directly against the cloned repository.
