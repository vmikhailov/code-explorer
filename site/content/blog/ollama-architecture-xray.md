---
slug: ollama-architecture-xray
section: architecture-x-ray
repo: ollama/ollama
stack: Go, C/C++, Objective-C, TypeScript
title: "Inside Ollama: 42% MLX, Three HTTP Servers, and Direct Edits to VS Code's SQLite DB"
description: We indexed ollama/ollama (516K LOC, commit 51c2b71d) in 5.48 seconds with CodeExplorer. The graph shows an MLX-first engine, 67 HTTP endpoints across four API protocols, 18 coding-agent launchers, and a CLI that writes directly to VS Code's state.vscdb.
date: 2026-12-18
author: Viacheslav Mikhailov
tags: architecture-x-ray, ollama, go, mlx, sqlite
og_image: https://code-explorer.app/og/ollama-512.png
cover_image: /og/ollama-cover.jpg
scan_commit: 51c2b71d
scan_loc: 516,093 LOC
scan_files: 1,607 files
scan_projects: 7 projects
scan_time: 5.48s
scan_graph: 112.9K nodes · 307.1K edges
findings: Runtime shift: 42% of all functions (7,921 / 18,853) live in mlx/ and mlxrunner/ | HTTP surface: Three separate HTTP servers exposing 67 endpoints across 4 API protocols | IDE DB edits: CLI launcher closes VS Code to write directly to state.vscdb | Agent launchers: 18 built-in coding-agent launchers alongside a React + SQLite desktop app
---

Most engineers still describe Ollama as a Go wrapper around `llama.cpp`. When we indexed [`ollama/ollama`](https://github.com/ollama/ollama) (commit `51c2b71d`, 516,093 lines across 1,607 code files) in 5.48 seconds with CodeExplorer, the graph showed a very different codebase.

Only 219 of the repository's 18,853 functions live in `llama/`, with another 329 in `llm/`. Meanwhile, 7,921 functions (42% of the entire repository) sit inside `mlx/` and `mlxrunner/`. Around that dual runtime, Ollama now ships three separate HTTP servers, 67 endpoints covering four API protocols, a React desktop app backed by SQLite, and 18 coding-agent launchers, including one that closes VS Code to write directly to its internal `state.vscdb` database.

## Where the 18,853 functions actually live

Running `ce scan --init` on a shallow clone produced 112,925 nodes and 307,091 relationships across seven projects (`Ollama`, `ollama`, `app`, `mlx`, `OllamaMLX`, `OllamaXGrammar`, and `ollama-llama-server`). Grouping functions by top-level directory immediately exposes the shift in weight:

| Directory | Files | Functions | Share | Role |
| :--- | ---: | ---: | ---: | :--- |
| `mlxrunner/` | 535 | 4,556 | 24.2% | Native Go MLX runtime, 33 model implementations, HTTP runner, XGrammar |
| `mlx/` | 128 | 3,365 | 17.8% | Go bindings + generated C-API bridge (`generated.h`, `generated.c`) |
| `cmd/` | 114 | 2,299 | 12.2% | CLI commands and 18 coding-agent / editor launchers (`cmd/launch/`) |
| `app/` | 211 | 2,168 | 11.5% | Desktop app: macOS/Windows WebView host, React UI, SQLite chat store |
| `model/` | 180 | 1,333 | 7.1% | Shared model definitions, tokenizers, and multimodal adapters |
| `server/` | 79 | 1,061 | 5.6% | Main HTTP daemon (`routes.go`), GPU scheduler (`sched.go`), registry client |
| `create/` | 75 | 430 | 2.3% | Modelfile / safetensors conversion pipeline |
| `llm/` | 31 | 329 | 1.7% | Subprocess lifecycle and HTTP client for `llama-server` |
| `llama/` | 11 | 219 | 1.2% | C++ compatibility layer (`llama-ollama-compat.cpp`) and `llama/server` |

The MLX subsystem is a full inference stack of its own. `mlx/generator/main.go` code-generates `mlx/generated.h` (1,365 declarations) and `mlx/generated.c` (658 functions) for the MLX C API. On top of that, `mlxrunner/` includes a C++ CMake library for constrained decoding (`mlxrunner/xgrammar/native`) and 33 model architecture directories under `mlxrunner/model/` (`qwen3_5`, `qwen4_exp`, `gemma4`, `glm5`, `deepseek_v41`, `nemotron_h`, `cohere2_moe`, `molmo3`, `lfm3`, `inkling2`, and others).

The cross-package call graph confirms that center of gravity: `mlxrunner` to `mlx` accounts for 3,117 cross-package function calls, more than 30 times the next largest cross-directory edge (`server` to `manifest` at 95 calls).

## Three HTTP servers and four API protocols

One surprise from extracting endpoints was that Ollama runs three distinct HTTP servers inside the same repository: the main daemon (`server/routes.go`), a dedicated MLX runner server (`mlxrunner/server.go`), and a local backend for the desktop app (`app/ui/ui.go`).

```ce-graph
{
  "title": "Ollama Server Topology and Runtime Dispatch (commit 51c2b71d)",
  "subtitle": "Click any node or edge to inspect files, or switch views to isolate inference vs desktop storage",
  "views": [
    { "id": "all", "label": "All layers" },
    { "id": "inference", "label": "Inference dispatch" },
    { "id": "desktop", "label": "Desktop and storage" }
  ],
  "legend": [
    { "label": "MLX path (42% of fns)", "tone": "ok" },
    { "label": "Daemon / GGUF / Desktop", "tone": "default" },
    { "label": "Desktop -> Daemon HTTP", "tone": "tolerated" }
  ],
  "groups": [
    { "id": "desktop", "label": "app/ui/", "col": 0, "row": 0 },
    { "id": "server", "label": "server/", "col": 0, "row": 1, "rowSpan": 2 },
    { "id": "store", "label": "app/store/database.go", "col": 1, "row": 0 },
    { "id": "mlx", "label": "mlxrunner/ + mlx/", "col": 1, "row": 1 },
    { "id": "llama", "label": "llm/ + llama/", "col": 1, "row": 2 }
  ],
  "nodes": [
    {
      "id": "ui",
      "label": "Desktop WebUI",
      "kind": "App",
      "group": "desktop",
      "badge": "React",
      "meta": "WebView + app/ui/ui.go"
    },
    {
      "id": "api",
      "label": "Daemon HTTP API",
      "kind": "Service",
      "group": "server",
      "badge": "67 routes",
      "meta": "routes.go (3,772 LOC)",
      "order": 0
    },
    {
      "id": "sched",
      "label": "Model Scheduler",
      "kind": "Service",
      "group": "server",
      "badge": "GPU",
      "meta": "sched.go (IsMLX() split)",
      "order": 1
    },
    {
      "id": "db",
      "label": "db.sqlite",
      "kind": "Database",
      "group": "store",
      "badge": "6 tables",
      "meta": "chats, messages, settings"
    },
    {
      "id": "mlx",
      "label": "MLX Runner",
      "kind": "Service",
      "group": "mlx",
      "badge": "7,921 fns",
      "tone": "ok",
      "meta": "mlxrunner/server.go + XGrammar"
    },
    {
      "id": "llama",
      "label": "llama-server",
      "kind": "Service",
      "group": "llama",
      "badge": "548 fns",
      "meta": "llm/llama_server.go subprocess"
    }
  ],
  "edges": [
    {
      "from": "ui",
      "to": "db",
      "label": "SQLite Store",
      "status": "default",
      "views": ["all", "desktop"],
      "note": "app/store/database.go owns 6 tables across 18 schema migrations"
    },
    {
      "from": "ui",
      "to": "api",
      "label": "/api/*",
      "status": "tolerated",
      "views": ["all", "desktop"],
      "note": "Desktop app calls local daemon and cloud passthrough routes"
    },
    {
      "from": "api",
      "to": "sched",
      "label": "DISPATCHES",
      "status": "default",
      "views": ["all", "inference"],
      "note": "ChatHandler and GenerateHandler (36 callees each) request loaded runners from Scheduler"
    },
    {
      "from": "sched",
      "to": "mlx",
      "label": "IsMLX() -> Client",
      "status": "ok",
      "views": ["all", "inference"],
      "curve": -18,
      "note": "server/sched.go:650 spawns mlxrunner.NewClient() for MLX models"
    },
    {
      "from": "sched",
      "to": "llama",
      "label": "GGUF -> Subprocess",
      "status": "default",
      "views": ["all", "inference"],
      "curve": 10,
      "note": "server/sched.go:640 spawns llm.NewLlamaServer() for GGUF models"
    }
  ]
}
```

`server/routes.go` is 3,772 lines in a single file, and `ChatHandler` and `GenerateHandler` sit near the top of the repository's fan-out chart with 36 distinct callees each. Inside `GenerateRoutes()` (`server/routes.go:2393-2492`), the daemon now speaks four protocols at once:

- Native Ollama routes (`/api/generate`, `/api/chat`, `/api/embed`, `/api/pull`, `/api/push`, `/api/create`, `/api/ps`).
- OpenAI-compatible routes (`/v1/chat/completions`, `/v1/completions`, `/v1/embeddings`, `/v1/models`, `/v1/responses`, `/v1/responses/compact`, plus `/v1/audio/transcriptions`, `/v1/audio/translations`, and `/v1/audio/speech`).
- Anthropic Messages API (`POST /v1/messages`), translated through `middleware.AnthropicMessagesMiddleware` straight into the same `s.ChatHandler`.
- Proxy, decision, and cloud routes: `ANY /api/codex/*path` (`codexDesktopProxy`), `POST /v1/systemone` (a typed decision endpoint returning answer probabilities), `GET /api/balance`, `GET /api/usage`, `POST /api/experimental/web_search`, and `POST /api/experimental/web_fetch`, alongside `cloudPassthroughMiddleware` for remote models.

Downstream in `server/sched.go:640-651`, the scheduler splits execution on a single boolean check: if `!req.model.IsMLX()`, it launches `llm.NewLlamaServer(...)` (`llm/llama_server.go`, 3,117 lines); otherwise it creates an `mlxrunner.NewClient(...)` pointing at the internal HTTP server in `mlxrunner/server.go` (`/v1/completions`, `/v1/score`, `/v1/tokenize`, `/v1/detokenize`, `/v1/embeddings`, `/v1/audio/speech`).

## Why Ollama's CLI opens VS Code's internal SQLite database

When we ran a data-lineage query over every `Table` node in the graph, six tables made immediate sense: `settings`, `chats`, `messages`, `tool_calls`, `attachments`, and `users` all belong to the desktop app's SQLite database in `app/store/database.go` (1,405 lines, 18 migrations from `migrateV1ToV2` through `migrateV18ToV19`).

Two other table accesses stood out immediately.

```ce-graph
{
  "title": "SQLite Table Data Lineage Inside ollama/ollama",
  "subtitle": "Click any node or edge to inspect exact file paths and SQL operations",
  "views": [
    { "id": "all", "label": "All SQLite paths" },
    { "id": "vscode", "label": "VS Code state.vscdb" },
    { "id": "appdb", "label": "Ollama db.sqlite" }
  ],
  "legend": [
    { "label": "Owning store", "tone": "ok" },
    { "label": "Cross-boundary SQLite access", "tone": "tolerated" },
    { "label": "External app database", "tone": "violation" }
  ],
  "groups": [
    { "id": "cli-vscode", "label": "cmd/launch/vscode.go", "col": 0, "row": 0 },
    { "id": "cli-onboard", "label": "internal/onboarding/app_state.go", "col": 0, "row": 1 },
    { "id": "app-store", "label": "app/store/database.go", "col": 0, "row": 2 },
    { "id": "ext-vscdb", "label": "VS Code globalStorage/state.vscdb", "col": 1, "row": 0 },
    { "id": "ollama-db", "label": "Ollama db.sqlite", "col": 1, "row": 1, "rowSpan": 2 }
  ],
  "nodes": [
    {
      "id": "vsc",
      "label": "VSCode.ShowInModelPicker",
      "kind": "CliTool",
      "group": "cli-vscode",
      "badge": "CLI",
      "tone": "warn",
      "meta": "Quit() then sql.Open(state.vscdb)"
    },
    {
      "id": "onb",
      "label": "readAppCompletion",
      "kind": "Function",
      "group": "cli-onboard",
      "badge": "CLI",
      "tone": "warn",
      "meta": "mode=ro&_query_only=1"
    },
    {
      "id": "store",
      "label": "Desktop Store",
      "kind": "Service",
      "group": "app-store",
      "badge": "owner",
      "tone": "ok",
      "meta": "18 schema migrations (v1 to v19)"
    },
    {
      "id": "item",
      "label": "ItemTable",
      "kind": "Table",
      "group": "ext-vscdb",
      "badge": "external",
      "tone": "violation",
      "meta": "chatModelPickerPreferences"
    },
    {
      "id": "settings",
      "label": "settings",
      "kind": "Table",
      "group": "ollama-db",
      "meta": "onboarding_version, schema_version",
      "order": 0
    },
    {
      "id": "chats",
      "label": "chats / messages",
      "kind": "Table",
      "group": "ollama-db",
      "meta": "attachments, tool_calls, users",
      "order": 1
    }
  ],
  "edges": [
    {
      "from": "vsc",
      "to": "item",
      "label": "READS + WRITES",
      "status": "violation",
      "views": ["all", "vscode"],
      "curve": -12,
      "note": "cmd/launch/vscode.go:393-436 reads chat.cachedLanguageModels.v2 and writes chatModelPickerPreferences"
    },
    {
      "from": "onb",
      "to": "settings",
      "label": "READS_FROM",
      "status": "tolerated",
      "views": ["all", "appdb"],
      "curve": -10,
      "note": "internal/onboarding/app_state.go:62-65 reads settings directly from CLI outside app/store"
    },
    {
      "from": "store",
      "to": "settings",
      "label": "OWNS",
      "status": "ok",
      "views": ["all", "appdb"],
      "curve": -18,
      "note": "app/store/database.go owns settings schema and migrations"
    },
    {
      "from": "store",
      "to": "chats",
      "label": "OWNS",
      "status": "ok",
      "views": ["all", "appdb"],
      "curve": 10,
      "note": "All writes to chats, messages, attachments, tool_calls, and users stay inside app/store/database.go"
    }
  ]
}
```

First, `Table: ItemTable` appeared inside `cmd/launch/vscode.go`. That is VS Code's internal `globalStorage/state.vscdb` database. When configuring VS Code integration, `VSCode.Quit()` (`cmd/launch/vscode.go:82-120`) shuts down running VS Code processes (`osascript` on macOS, `Stop-Process -Force` on Windows, `pkill` on Linux) and polls until the editor flushes its in-memory state to disk. Then `ShowInModelPicker()` (`cmd/launch/vscode.go:364-441`) opens `state.vscdb`, reads `chat.cachedLanguageModels.v2` and `chatModelPickerPreferences`, and updates `ItemTable` directly so Ollama's configured models appear in GitHub Copilot Chat's dropdown:

```go
// cmd/launch/vscode.go:393-436
db.QueryRow("SELECT value FROM ItemTable WHERE key = 'chatModelPickerPreferences'").Scan(&prefsJSON)
db.QueryRow("SELECT value FROM ItemTable WHERE key = 'chat.cachedLanguageModels.v2'").Scan(&cacheJSON)
// ... maps configured model names to VS Code numeric IDs ("ollama/Ollama/4") ...
db.Exec("INSERT OR REPLACE INTO ItemTable (key, value) VALUES ('chatModelPickerPreferences', ?)", string(data))
```

Second, every write to Ollama's own `db.sqlite` stays cleanly inside `app/store/database.go`, with one deliberate exception: `internal/onboarding/app_state.go:39-72` (`readAppCompletion`) opens the desktop database directly from the CLI in read-only mode (`mode=ro&_query_only=1`) to check whether the user already finished onboarding in the desktop app. To stay backward-compatible, it even hardcodes knowledge of a specific desktop migration (`schema >= 1 && schema <= 16` from migration `16 -> 17`).

Neither of those SQLite couplings shows up in `go.mod`, import graphs, or a search for `db.sqlite`. They surfaced in one data-lineage pass over `Table` nodes across Go, Objective-C, and TypeScript.

## Eighteen agent launchers and a macOS installer for Claude and ChatGPT

The second surprise sits inside `cmd/launch/`. What started as a local model runner now ships launchers and config patchers for 18 external coding agents and editors: `claude`, `claude_desktop`, `cline`, `codex`, `codex_app`, `copilot`, `deepseek_harness`, `droid`, `hermes`, `kimi`, `muse`, `omp`, `openclaw`, `opencode`, `pi`, `poolside`, `qwen`, and `vscode`.

`cmd/launch/codex_app.go` alone is 2,822 lines and 157 functions, making it the third-largest Go file in the entire repository behind `server/routes.go` (3,772 lines) and `llm/llama_server.go` (3,117 lines). `cmd/launch/claude_desktop.go` adds another 1,205 lines.

External-service extraction also flagged three unexpected hostnames inside `app/cmd/app/app_darwin.m` (1,817 lines of Objective-C): `claude.com`, `chatgpt.com`, and `persistent.oaistatic.com`. Lines 18 to 55 of `app_darwin.m` hardcode the download URLs for Claude Desktop (`https://claude.com/download`) and OpenAI's Codex macOS disk image (`https://persistent.oaistatic.com/codex-app-prod/Codex.dmg`), complete with native `NSAlert` prompts asking `"Restart ChatGPT to add Ollama models?"`.

## Reproducing these queries locally

If you want to inspect `ollama/ollama` yourself or run the same X-Ray against another repository, install `ce` and run:

```bash
git clone --depth 1 https://github.com/ollama/ollama.git
cd ollama
ce scan --init --clear
```

The three Cypher queries behind the tables and graphs in this post:

```cypher
-- 1. Function count by top-level subsystem
MATCH (f:Function)
WHERE f.path IS NOT NULL
RETURN split(f.path, '/')[0] AS dir, count(f) AS fns
ORDER BY fns DESC
LIMIT 15;

-- 2. Every database table and every function that reads or writes it
MATCH (fn:Function)-[r:READS_FROM|WRITES_TO]->(t:Table)
RETURN t.name, type(r) AS op, fn.name, fn.path
ORDER BY t.name, op;

-- 3. Highest fan-out orchestrator functions (excluding tests)
MATCH (caller:Function)-[:CALLS]->(target:Function)
WHERE caller.path IS NOT NULL AND NOT caller.path CONTAINS '_test.'
RETURN caller.name, caller.path, count(DISTINCT target) AS callees
ORDER BY callees DESC
LIMIT 15;
```

---

> Indexed on [`ollama/ollama`](https://github.com/ollama/ollama) at commit `51c2b71d` (December 17, 2026) using [CodeExplorer](/) (MIT, single local Rust binary + SQLite). Every file path, function count, and SQL query above was verified directly against the cloned source tree.
