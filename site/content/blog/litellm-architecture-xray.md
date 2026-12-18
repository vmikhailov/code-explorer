---
slug: litellm-architecture-xray
section: architecture-x-ray
repo: BerriAI/litellm
stack: Python, Rust, TypeScript, SQL, Prisma, Terraform
title: "Inside LiteLLM: 73 Core-to-Proxy Inversions, 38-File SQL Sprawl, and a 23,740-Line Server File"
description: We indexed BerriAI/litellm (5.73M LOC across 16,600 files at commit cbe95ee2) in 60.19 seconds with CodeExplorer. The graph reveals 73 upward calls from core SDK modules into litellm/proxy/, 38 non-repository files writing raw SQL against core identity and spend tables, and fail-open empty catches in guardrail and route checks.
date: 2026-12-18
author: Viacheslav Mikhailov
tags: architecture-x-ray, litellm, python, rust, fastapi, prisma
og_image: https://code-explorer.app/og/litellm-512.png
cover_image: /og/litellm-cover.jpg
scan_commit: cbe95ee2
scan_loc: 5.73M LOC
scan_files: 16,600 files
scan_projects: 115 projects
scan_time: 60.19s
scan_graph: 959.9K nodes · 3.29M edges
findings: Core-to-proxy inversions: 73 upward calls from 24 core SDK files into litellm/proxy/ | SQL ownership sprawl: 38 non-repository files writing raw SQL to identity and spend tables | Server monolith: 23,740-line litellm/proxy/proxy_server.py | Fail-open guards: Empty catch blocks in guardrail and route permission checks
---

Most developers treat [`BerriAI/litellm`](https://github.com/BerriAI/litellm) as a lightweight Python SDK that normalizes LLM provider APIs, with an optional proxy server layered on top. When we indexed commit `cbe95ee2` (5,734,701 lines across 16,600 files, 115 projects, and 1,302 HTTP endpoints) in 60.19 seconds with CodeExplorer, the dependency graph showed the two halves fused together.

More than half of the repository's code (`3,283,479` lines across `6,641` files) sits in `tests/`, while the `litellm/` package mixes Python, a `3,115`-file React dashboard, and `99` Rust crates (`488,000` lines). Inside the Python runtime, `litellm/proxy/proxy_server.py` has grown to `23,740` lines, `24` core SDK files call upward into `litellm/proxy/` across `73` call sites, and `38` non-repository files run direct SQL against core identity and spend tables.

## Where the 5.73 million lines actually live

Running `ce scan --init --clear` on a shallow clone produced `959,881` nodes and `3,285,661` relationships in a `685.13 MB` SQLite graph (`0` scan issues in `ce doctor`). Grouping files and lines by top-level directory and major `litellm/` subsystems shows how much weight sits outside the Python LLM adapters:

| Subsystem | Files | LOC | Share (LOC) | Role |
| :--- | ---: | ---: | ---: | :--- |
| `tests/` | 6,641 | 3,283,479 | 57.3% | Unit, integration, E2E, and UI test suites (`165,745` functions) |
| `litellm/ui/` | 3,115 | 562,309 | 9.8% | TypeScript/React admin dashboard (`31,363` functions) |
| `litellm/proxy/` | 1,192 | 521,492 | 9.1% | FastAPI gateway, auth, guardrails, spend tracking (`1,218` endpoints) |
| `litellm/rust/` | 2,044 | 488,000 | 8.5% | `99` Rust crates (`litellm-gateway`, `litellm-repositories`, `litellm-auth`) |
| `litellm/llms/` | 1,207 | 304,125 | 5.3% | Provider request/response adapters (`15,150` functions) |
| `litellm/integrations/` | 307 | 91,220 | 1.6% | Observability, billing exports (`cloudzero`, `focus`), `lens` |
| `litellm/litellm_core_utils/` | 143 | 71,121 | 1.2% | Core logging, tokenizers, prompt factories (`3,897` functions) |
| `litellm/deploy/` | 263 | 57,581 | 1.0% | Terraform (`aws`, `gcp`), Helm charts, Docker images |
| `litellm/types/` | 273 | 46,587 | 0.8% | Shared Pydantic models and TypedDict definitions |
| `litellm/router_rust/` + `rust_bridge/` | 94 | 37,674 | 0.7% | PyO3 bindings and Rust router host adapters |

By language, Python accounts for `4,564,053` LOC (`10,411` files), TypeScript for `581,455` LOC (`3,240` files), and Rust for `481,871` LOC (`1,741` `.rs` files). That Rust tree ships in production packages: `litellm/packaging/litellm-core/pyproject.toml` builds a PyO3 extension (`litellm.rust_bridge._rust`), and `litellm/packaging/litellm-proxy/pyproject.toml` ships a standalone `litellm-gateway` Rust binary alongside the Python server.

## What built-in anomaly detection catches (and what needs Cypher)

Before writing custom queries, we ran `ce gate anomalies --project litellm --mode all --limit 30`. Built-in detectors immediately isolated the repository's largest god objects and monolithic classes without a single line of Cypher:

| Symbol | File | LOC | Cyclomatic Complexity | Role |
| :--- | :--- | ---: | ---: | :--- |
| `<module_init>` | `litellm/proxy/proxy_server.py:1` | 23,739 | N/A | Gateway app, `738` functions, `106` endpoints in one file |
| `BaseLLMHTTPHandler` | `litellm/llms/custom_httpx/llm_http_handler.py:1138` | 14,261 | N/A | Single class carrying provider HTTP dispatch (`15,399`-LOC file) |
| `<module_init>` | `litellm/utils.py:1` | 13,159 | N/A | Core utility bucket (`validate_environment` is `425` LOC, CC=`163`) |
| `<module_init>` | `litellm/proxy/utils.py:1` | 12,437 | N/A | Proxy globals, Prisma client wrapper, email, cache helpers |
| `Logging` | `litellm/litellm_core_utils/litellm_logging.py:1408` | 6,245 | N/A | Core logging class inside a `10,593`-LOC module |
| `<module_init>` | `litellm/main.py:1` | 10,385 | N/A | SDK entrypoints (`embedding` at line `7409` is `1,072` LOC, CC=`220`) |
| `MCPServerManager` | `litellm/proxy/mcp_server/mcp_server_manager.py:2243` | 6,575 | N/A | MCP tool registry and server lifecycle manager |

`proxy_server.py` alone holds `738` functions (`19,860` lines of function bodies) and `106` FastAPI endpoints. Its `load_config()` method (`litellm/proxy/proxy_server.py:6791`, `876` LOC, CC=`154`) mutates `28` module-level `global` variables in a single block (`lines 6800 to 6828`), which helps explain why downstream modules keep importing `litellm.proxy.proxy_server` directly for shared state.

Built-in `ce gate anomalies` also surfaced `30` dead-code candidates in `litellm/rust/crates/` and `litellm/enterprise/`.

However, its `empty_catches` list returned `[]` for `--project litellm`, and built-in anomaly modes do not inspect cross-module layering inversions or SQL table ownership sprawl. Those three structural problems required targeted Cypher queries (`ce query`) and custom `SIG-*` gates.

## Core SDK packages calling upward into `litellm/proxy/`

In `pyproject.toml` and `litellm/packaging/litellm-core/pyproject.toml`, LiteLLM separates the core SDK from the `[project.optional-dependencies].proxy` server runtime. As `pyproject.toml:113-115` notes for thin client installs, core code is not supposed to pull in `proxy`.

In the call graph, the dependency runs in both directions. `litellm/proxy/` makes `1,834` calls down into `litellm/litellm_core_utils/` and `678` calls into `litellm/llms/`.

Going the opposite way, `73` resolved calls across `24` core files reach upward from SDK, provider, response, router, and secret-manager packages into `31` distinct files under `litellm/proxy/`:

| Core Caller Subsystem | Core Files | Proxy Calls | Target Proxy Files | Examples |
| :--- | ---: | ---: | ---: | :--- |
| `litellm/responses/` | 4 | 32 | 9 | `litellm_proxy_mcp_handler.py` (`28` calls), `mcp_streaming_iterator.py` |
| `litellm/llms/` | 10 | 22 | 13 | `anthropic/messages/native/streaming_iterator.py`, `caller_model_checks.py` |
| `litellm/litellm_core_utils/` | 4 | 12 | 8 | `litellm_logging.py` (`7` calls), `realtime_streaming.py`, `health_check_helpers.py` |
| `litellm/router_rust/` | 3 | 3 | 2 | `core.py` (`reject_unregistered_deployment_guardrails`), `shaping.py`, `access.py` |
| `litellm/google_genai/` | 1 | 2 | 2 | `streaming_iterator.py` (`route_streaming_logging_to_handler`) |
| `litellm/secret_managers/` | 1 | 1 | 1 | `aws_secret_manager.py` (`compute_sigv4_hmac_in_fips_provider_in_a_fips_build`) |
| `litellm/router_strategy/` | 1 | 1 | 1 | `complexity_router.py` (`choose_cached_model`) |

```ce-graph
{
  "title": "Bidirectional Core SDK to Proxy Coupling in BerriAI/litellm (commit cbe95ee2)",
  "subtitle": "Click any node or edge to inspect exact call counts and file:line coordinates",
  "views": [
    { "id": "all", "label": "All edges" },
    { "id": "inversions", "label": "Upward inversions (73)" },
    { "id": "downward", "label": "Expected proxy -> core" }
  ],
  "legend": [
    { "label": "Expected downward call", "tone": "ok" },
    { "label": "Upward SDK -> proxy inversion", "tone": "violation" },
    { "label": "Shared proxy monolith", "tone": "tolerated" }
  ],
  "groups": [
    { "id": "core", "label": "Core SDK & Providers (24 files)", "col": 0, "row": 0, "rowSpan": 3 },
    { "id": "proxy", "label": "litellm/proxy/ (1,192 files)", "col": 1, "row": 0, "rowSpan": 3 }
  ],
  "nodes": [
    {
      "id": "core_utils",
      "label": "core_utils / secrets / router",
      "kind": "Module",
      "group": "core",
      "badge": "6 files, 14 calls",
      "meta": "litellm_logging, aws_secret_manager",
      "order": 0
    },
    {
      "id": "llms",
      "label": "llms/ + google_genai/",
      "kind": "Library",
      "group": "core",
      "badge": "11 files, 24 calls",
      "meta": "streaming_iterator, http_handler",
      "order": 1
    },
    {
      "id": "responses",
      "label": "responses/ + router_rust/",
      "kind": "Module",
      "group": "core",
      "badge": "7 files, 35 calls",
      "meta": "proxy_mcp_handler, session_handler",
      "order": 2
    },
    {
      "id": "proxy_runtime",
      "label": "proxy_server.py + utils + hooks",
      "kind": "Service",
      "group": "proxy",
      "badge": "30 upward calls",
      "tone": "warn",
      "meta": "23,740-LOC server + common_utils",
      "order": 0
    },
    {
      "id": "proxy_auth",
      "label": "proxy/auth, guardrails, mcp",
      "kind": "Module",
      "group": "proxy",
      "badge": "43 upward calls",
      "meta": "auth_checks, guardrail_helpers, mcp",
      "order": 1
    }
  ],
  "edges": [
    {
      "from": "proxy_runtime",
      "to": "core_utils",
      "label": "1,834 calls",
      "status": "ok",
      "views": ["all", "downward"],
      "curve": -28,
      "note": "Expected downward calls from litellm/proxy/ into litellm_core_utils/"
    },
    {
      "from": "proxy_runtime",
      "to": "llms",
      "label": "678 calls",
      "status": "ok",
      "views": ["all", "downward"],
      "curve": 36,
      "note": "Expected downward calls from litellm/proxy/ into llms/ provider adapters"
    },
    {
      "from": "core_utils",
      "to": "proxy_runtime",
      "label": "13 calls (hooks, utils)",
      "status": "violation",
      "views": ["all", "inversions"],
      "curve": -28,
      "note": "litellm_core_utils (11: hooks, utils.py, common_request_processing.py, spend_tracking, realtime, pre_call) + secret_managers (1: fips_sigv4.py) + router_strategy (1: cache_aware_routing.py)"
    },
    {
      "from": "core_utils",
      "to": "proxy_auth",
      "label": "1 call (auth_checks.py)",
      "status": "violation",
      "views": ["all", "inversions"],
      "curve": -54,
      "note": "litellm/litellm_core_utils/realtime_streaming.py:1477 calls can_key_call_resolved_model"
    },
    {
      "from": "llms",
      "to": "proxy_runtime",
      "label": "15 calls (+ sys.modules)",
      "status": "violation",
      "views": ["all", "inversions"],
      "curve": 28,
      "note": "pass_through_endpoints (8), common_request_processing.py (4), common_utils (2), hooks (1), plus http_handler.py:202 sys.modules probe"
    },
    {
      "from": "llms",
      "to": "proxy_auth",
      "label": "9 calls (MCP, auth)",
      "status": "violation",
      "views": ["all", "inversions"],
      "curve": 26,
      "note": "mcp_server (4), guardrails (3), auth (2) across anthropic, bedrock, and openai handlers"
    },
    {
      "from": "responses",
      "to": "proxy_runtime",
      "label": "2 calls (+ sys.modules)",
      "status": "violation",
      "views": ["all", "inversions"],
      "curve": 62,
      "note": "litellm_proxy_mcp_handler.py calls hooks (1) and litellm_pre_call_utils.py (1); session_handler.py:1121 probes sys.modules"
    },
    {
      "from": "responses",
      "to": "proxy_auth",
      "label": "33 calls (MCP, auth)",
      "status": "violation",
      "views": ["all", "inversions"],
      "curve": 22,
      "note": "responses/mcp/ (30 calls to mcp_server) + router_rust/ (2 calls to auth, 1 call to guardrails)"
    }
  ]
}
```

Inspecting the actual Python source reveals why those edges stay hidden from top-level packaging checks: they use inline lazy imports or `sys.modules` probes. In `litellm/responses/mcp/litellm_proxy_mcp_handler.py`, the file even carries a comment explaining why the import sits inside the method body:

```python
# litellm/responses/mcp/litellm_proxy_mcp_handler.py:1072-1073
# Import here to avoid circular import
from litellm.proxy.proxy_server import proxy_logging_obj
```

`litellm/litellm_core_utils/litellm_logging.py` has seven separate proxy calls across its `10,593` lines: emitting guardrail metrics via `ProxyLogging.emit_guardrail_action_metrics` (`line 3067`), finalizing auto-router baseline cache estimates (`lines 4726` and `4732`), constructing native dynamic rate limiters (`lines 8290`, `8292`, `8916`), and computing auto-router savings (`line 9976`). In `litellm/llms/custom_httpx/http_handler.py:202-212`, connection reuse probes `sys.modules` directly:

```python
# litellm/llms/custom_httpx/http_handler.py:202-206
if "litellm.proxy.proxy_server" not in sys.modules:
    return None
from litellm.proxy import proxy_server

candidate: Final = proxy_server.shared_aiohttp_sessions.get(expected_keepalive_timeout)
```

The same pattern repeats across provider streaming and auth checks: `litellm/llms/anthropic/messages/native/streaming_iterator.py` (`lines 638, 671, 956`), `litellm/google_genai/streaming_iterator.py` (`lines 114, 411`), `litellm/litellm_core_utils/health_check_helpers.py:210-223`, `litellm/litellm_core_utils/realtime_streaming.py:1468-1485`, `litellm/llms/anthropic/messages/caller_model_checks.py:99-123`, `litellm/router_rust/core.py:4659-4664`, and `litellm/secret_managers/aws_secret_manager.py:131-134`.

One edge case showed up in `litellm/llms/bedrock/base_aws_llm.py:1824` (`get_credentials`) and `litellm/llms/base_llm/managed_resources/base_managed_resource.py:223` (`async_set_cache`), where dynamic Python call resolution matched injected callback/cache methods against identically named proxy functions; our `SIG-P-B-001` gate explicitly filters out those generic method names so every remaining hit is a verified proxy dependency.

### Measuring `rg` against `ce query` for boundary breaches

Searching for `litellm.proxy` with `ripgrep` (`rg 15.2.0`) from the repository root (`rg -n "litellm\.proxy" .`) returns **37,943 matches across 2,600 files**. Even narrowing the search to `litellm/` while excluding proxy folders and test files (`rg -n "litellm\.proxy" litellm -g "!**/proxy/**" -g "!*test*"`) still returns **549 matches across 193 files**.

Those 193 files mix `integrations/` (`34` files), `models/` (`18`), `repositories/` (`15`), `enterprise/` (`14`), `rust/` fixtures (`12`), `deploy/` manifests (`11`), `ui/` (`3`), and `scripts/` (`4`) together with actual core SDK imports.

By contrast, a single `ce query` over `(caller:Function)-[r:CALLS]->(target:Function)` isolates the exact **24 core files** and **73 call lines** without touching Dockerfiles, Terraform docs, or Rust fixture generators.

## Empty catch blocks in auth, guardrails, and agent endpoints

Across the repository, `346` non-test functions carry `has_empty_catch = true`, with `98` inside `litellm/proxy/`. Filtering to the security-sensitive subdirectories (`litellm/proxy/auth/`, `litellm/proxy/guardrails/`, `litellm/proxy/policy_engine/`, and `litellm/proxy/agent_endpoints/`) narrows the list to **18 functions**.

Reading each hit on disk separates benign fail-closed guards from genuine silent failures. On the safe side, `enforce_key_ip_allowlist` (`litellm/proxy/auth/auth_utils.py:244-253`) catches `ValueError` on malformed IPs and immediately falls through to `raise HTTPException(status.HTTP_403_FORBIDDEN, ...)`, and `validate_loopback_redirect_uri` (`litellm/proxy/mcp_server/oauth_utils.py:898-908`) catches `ValueError` and falls through to `_oauth_invalid_request(...)`.

Four other sites in that `18`-function set fail open or drop audit/failure hooks silently:

1. **AWS Bedrock guardrail response parsing (`litellm/proxy/guardrails/guardrail_hooks/bedrock_guardrails.py:2399-2409`)**:
   ```python
   # litellm/proxy/guardrails/guardrail_hooks/bedrock_guardrails.py:2399-2409
   # Check if the guardrail would block content
   try:
       _json_response: Final[BedrockGuardrailResponse] = response.json()
       bedrock_guardrail_response: Final = BedrockGuardrailResponse(**_json_response)
       if self._should_raise_guardrail_blocked_exception(bedrock_guardrail_response):
           return "guardrail_intervened"
   except Exception:
       pass

   return "success"
   ```
   When AWS Bedrock returns HTTP `200`, any JSON decode error or Pydantic schema mismatch in `BedrockGuardrailResponse` is caught by `except Exception: pass`, causing `_get_bedrock_guardrail_response_status` to return `"success"` instead of `"guardrail_failed_to_respond"`.

2. **Enterprise route access check (`litellm/proxy/auth/route_checks.py:163-171`)**:
   ```python
   # litellm/proxy/auth/route_checks.py:163-171
   @staticmethod
   def check_route_enabled(route: str) -> None:
       try:
           from litellm_enterprise.proxy.auth.route_checks import EnterpriseRouteChecks

           EnterpriseRouteChecks.should_call_route(route=route)
       except HTTPException as e:
           raise e
       except Exception:
           pass
   ```
   Called by both `RouteChecks.should_call_route` (`line 182`) and `litellm/proxy/admin_mcp.py:123`, `check_route_enabled` re-raises `HTTPException` but silently swallows every other exception (`ImportError`, `AttributeError`, `RuntimeError`) and returns `None`.

3. **MCP sampling tag-policy budget check (`litellm/proxy/mcp_server/sampling_handler.py:991-1007`)**: `apply_client_tag_policy_pre_auth` merges `x-litellm-tags` before `common_checks` runs, and the comment at lines `993-994` notes that without this pre-merge, header-supplied tags bypass per-tag budget enforcement. Lines `1004-1007` wrap the call in `except Exception: pass` with an explicit comment (`# Non-fatal: tag merge is defense-in-depth; don't block sampling if the merge utility is unavailable or fails.`), so the fallback is deliberate, though it emits no warning log when a failure drops header tag merging.

4. **A2A agent failure hook (`litellm/proxy/agent_endpoints/a2a_endpoints.py:1270-1277`)**: When `invoke_agent_a2a` hits an unhandled exception, `await proxy_logging_obj.post_call_failure_hook(...)` is wrapped in `except Exception: pass`, discarding failure-logging errors before returning the JSON-RPC error response.

### Why `rg` misses multi-line empty catches

Running `rg -n "except\b" litellm/proxy/auth litellm/proxy/guardrails -g "!*test*"` returns **775 matches across 119 files**, most of which log, re-raise, or return explicit error objects. Writing a multiline regex (`rg -n -U "except\b[^\n]*:\r?\n\s+pass\b"`) drops the count to `34` lines (`17` blocks) in `auth/` and `guardrails/`, but misses any `except` block where comments sit between `except` and `pass`, such as `validate_loopback_redirect_uri` (`oauth_utils.py:901-904`, two comment lines before `pass`) or `condition_evaluator.py:103-105`. Because CodeExplorer evaluates AST `Scope` nodes (`s.is_empty = true` and `Function.has_empty_catch = true`), comments inside the handler do not hide the empty body.

## Direct SQL sprawl outside `litellm/repositories/`

LiteLLM maintains a dedicated persistence directory (`litellm/repositories/`, `49` Python modules, `645` functions) with typed repositories such as `VerificationTokenRepository` and `SpendLogsRepository` that delegate to PyO3 Rust bindings (`RustKeyRepository`, `RustSpendLogRepository`).

Yet querying `(fn:Function)-[r:READS_FROM|WRITES_TO]->(t:Table)` across non-test, non-script files shows raw SQL bypassing `litellm/repositories/` and `litellm/proxy/db/` across `38` files and `106` table access edges:

| Core Table | Total Non-Test Files | `litellm/repositories/` | `litellm/proxy/db/` | Bypass Files (`proxy/`, `integrations/`, `responses/`) |
| :--- | ---: | ---: | ---: | ---: |
| `LiteLLM_VerificationToken` | 25 | 6 | 1 | 18 |
| `LiteLLM_TeamTable` | 24 | 5 | 2 | 17 |
| `LiteLLM_UserTable` | 20 | 5 | 0 | 15 |
| `LiteLLM_SpendLogs` | 13 | 1 | 3 | 9 |

```ce-graph
{
  "title": "SQL Table Ownership Sprawl Across LiteLLM Modules (commit cbe95ee2)",
  "subtitle": "Click nodes or edges to compare intended repository owners against bypass modules",
  "views": [
    { "id": "all", "label": "All table access" },
    { "id": "bypass", "label": "Repository bypasses (106 edges)" },
    { "id": "owners", "label": "Intended owners" }
  ],
  "legend": [
    { "label": "Repository / DB owner", "tone": "ok" },
    { "label": "Proxy endpoints / helpers", "tone": "tolerated" },
    { "label": "Integrations & SDK bypass", "tone": "violation" }
  ],
  "groups": [
    { "id": "callers", "label": "Codebase Modules", "col": 0, "row": 0, "rowSpan": 4 },
    { "id": "tables", "label": "PostgreSQL / Prisma Tables", "col": 1, "row": 0, "rowSpan": 4 }
  ],
  "nodes": [
    {
      "id": "repos",
      "label": "repositories/ + proxy/db/",
      "kind": "Library",
      "group": "callers",
      "badge": "Intended owner",
      "tone": "ok",
      "meta": "49 Python repos + Rust repositories",
      "order": 0
    },
    {
      "id": "mgmt",
      "label": "proxy/management_endpoints/",
      "kind": "Endpoint",
      "group": "callers",
      "badge": "raw query_raw",
      "tone": "warn",
      "meta": "key, team, budget endpoints + helpers",
      "order": 1
    },
    {
      "id": "finops",
      "label": "integrations/ (FinOps)",
      "kind": "Module",
      "group": "callers",
      "badge": "4-table JOINs",
      "tone": "violation",
      "meta": "cloudzero, focus, lens database.py",
      "order": 2
    },
    {
      "id": "resp",
      "label": "responses/session_handler.py",
      "kind": "Module",
      "group": "callers",
      "badge": "SDK -> SQL",
      "tone": "violation",
      "meta": "sys.modules probe -> SpendLogs SQL",
      "order": 3
    },
    {
      "id": "vt",
      "label": "LiteLLM_VerificationToken",
      "kind": "Table",
      "group": "tables",
      "badge": "18 bypass files",
      "tone": "violation",
      "meta": "25 non-test non-script files total",
      "order": 0
    },
    {
      "id": "tt",
      "label": "LiteLLM_TeamTable",
      "kind": "Table",
      "group": "tables",
      "badge": "17 bypass files",
      "tone": "violation",
      "meta": "24 non-test non-script files total",
      "order": 1
    },
    {
      "id": "ut",
      "label": "LiteLLM_UserTable",
      "kind": "Table",
      "group": "tables",
      "badge": "15 bypass files",
      "tone": "violation",
      "meta": "20 non-test non-script files total",
      "order": 2
    },
    {
      "id": "sl",
      "label": "LiteLLM_SpendLogs",
      "kind": "Table",
      "group": "tables",
      "badge": "9 bypass files",
      "tone": "warn",
      "meta": "13 non-test non-script files total",
      "order": 3
    }
  ],
  "edges": [
    {
      "from": "repos",
      "to": "vt",
      "label": "7 files",
      "status": "ok",
      "views": ["all", "owners"],
      "curve": -12,
      "note": "6 files in repositories/ + 1 in proxy/db/"
    },
    {
      "from": "repos",
      "to": "sl",
      "label": "4 files",
      "status": "ok",
      "views": ["all", "owners"],
      "curve": -72,
      "note": "spend_logs_repository.py + 3 files in proxy/db/"
    },
    {
      "from": "mgmt",
      "to": "vt",
      "label": "14 proxy files",
      "status": "tolerated",
      "views": ["all", "bypass"],
      "curve": 12,
      "note": "key_management_endpoints.py:8616, user_agent_analytics_endpoints.py, bulk_user_deletion.py"
    },
    {
      "from": "mgmt",
      "to": "ut",
      "label": "11 proxy files",
      "status": "tolerated",
      "views": ["all", "bypass"],
      "curve": 74,
      "note": "team_endpoints.py:5456-5457, scim_v2.py, internal_user_endpoints.py"
    },
    {
      "from": "finops",
      "to": "vt",
      "label": "4 integrations",
      "status": "violation",
      "views": ["all", "bypass"],
      "curve": 18,
      "note": "cloudzero/database.py:82, focus/database.py:94, lens/proxy/collection_endpoints.py:121, lens/proxy/model_gateway.py:185,190"
    },
    {
      "from": "finops",
      "to": "tt",
      "label": "3 integrations",
      "status": "violation",
      "views": ["all", "bypass"],
      "curve": -8,
      "note": "Raw multi-table PostgreSQL JOINs across VerificationToken, TeamTable, UserTable"
    },
    {
      "from": "resp",
      "to": "sl",
      "label": "session_handler.py",
      "status": "violation",
      "views": ["all", "bypass"],
      "curve": -10,
      "note": "litellm/responses/litellm_completion_transformation/session_handler.py:1138 reads LiteLLM_SpendLogs"
    }
  ]
}
```

The most duplicated SQL lives inside FinOps export integrations (`litellm/integrations/cloudzero/database.py:81-108` and `litellm/integrations/focus/database.py:93-107`). Both modules embed nearly identical multi-table PostgreSQL `JOIN`s across `"LiteLLM_DailyUserSpend"`, `"LiteLLM_VerificationToken"`, `"LiteLLM_TeamTable"`, and `"LiteLLM_UserTable"`, then dynamically import `litellm.proxy.utils.query_raw_rows` and `litellm.proxy.spend_tracking.key_metadata_recovery.fill_missing_api_key_aliases` to execute them:

```python
# litellm/integrations/cloudzero/database.py:81-87,103-105
        FROM "LiteLLM_DailyUserSpend" dus
        LEFT JOIN "LiteLLM_VerificationToken" vt ON dus.api_key = vt.token
        LEFT JOIN "LiteLLM_TeamTable" tt ON vt.team_id = tt.team_id
        LEFT JOIN "LiteLLM_UserTable" ut ON dus.user_id = ut.user_id
        ...
            from litellm.proxy.utils import query_raw_rows

            db_response: Final = await query_raw_rows(client.db, query, *params)
```

The same boundary leak appears inside the SDK's Responses API handler (`litellm/responses/litellm_completion_transformation/session_handler.py:1121-1138`), which checks `"litellm.proxy.proxy_server" not in sys.modules`, imports `prisma_client` and `query_raw_rows`, and queries `"LiteLLM_SpendLogs"` directly.

Meanwhile, FastAPI endpoints (`key_management_endpoints.py:8616-8630`, `team_endpoints.py:5456-5457`, `budget_management_endpoints.py:657`) and maintenance jobs (`master_key_migration.py:208-233`, `reset_budget_job.py:2416-2418`) construct raw SQL with f-string table and column interpolation (`f'SELECT budget_limits FROM "{source.table}" WHERE "{source.id_column}" = $1::text'`).

### Measuring `rg` against `ce query` for table sprawl

Running `rg -n "LiteLLM_VerificationToken" .` across the repo yields **1,229 matches across 284 files**. Excluding tests inside `litellm/` (`rg -n "LiteLLM_VerificationToken" litellm -g "!*test*"`) still returns **442 matches across 110 files**: `25` `proxy-extras` migration and check scripts, `schema.prisma`, `models/`, `types/`, `ui/` components, `rust/` crates, `enterprise/`, and `repositories/`.

A single `ce query` over `READS_FROM|WRITES_TO` filters out schema definitions, TypeScript models, and migration files automatically, landing directly on the `18` files querying `LiteLLM_VerificationToken` outside `repositories/` and `proxy/db/`.

## Reproducing queries and enforcing invariants with SIG gates

To reproduce every metric and query locally:

```bash
git clone --depth 1 https://github.com/BerriAI/litellm.git
cd litellm
git rev-parse HEAD   # cbe95ee202fe85b002d6abf90ddbbd049e1d4c70
ce scan --init --clear --diagnostics timings
ce gate anomalies --project litellm --mode all --limit 30
```

The four Cypher queries behind the tables and graphs in this post:

```cypher
-- 1. Subsystem file and LOC breakdown inside litellm/
MATCH (f:File)
WHERE f.path STARTS WITH 'litellm/'
RETURN split(f.path, '/')[1] AS subdir, count(f) AS files, sum(coalesce(f.loc, 0)) AS loc
ORDER BY loc DESC
LIMIT 20;

-- 2. Core SDK / provider / response calls into litellm/proxy/ (SIG-P-B-001)
MATCH (caller:Function)-[r:CALLS]->(target:Function)
WHERE (caller.path STARTS WITH 'litellm/litellm_core_utils/'
    OR caller.path STARTS WITH 'litellm/llms/'
    OR caller.path STARTS WITH 'litellm/responses/'
    OR caller.path STARTS WITH 'litellm/router_strategy/'
    OR caller.path STARTS WITH 'litellm/router_rust/'
    OR caller.path STARTS WITH 'litellm/secret_managers/'
    OR caller.path STARTS WITH 'litellm/google_genai/')
  AND NOT caller.path CONTAINS 'test'
  AND target.path STARTS WITH 'litellm/proxy/'
  AND NOT target.path CONTAINS 'test'
  AND NOT target.name IN [
    'append', 'chain', 'date', 'version', 'error', 'debug', 'stage',
    'mark', 'served', 'rewrite', 'prepare', 'to_json', 'classify',
    'write_field', 'close', 'http_get', 'http_post', 'keys', 'event',
    'python', 'store', 'async_set_cache', 'async_get_cache', 'get_credentials'
  ]
RETURN caller.path, caller.name, r.line, target.path, target.name
ORDER BY caller.path, r.line;

-- 3. Empty catch functions in proxy security, auth, and guardrails (SIG-M-I-001)
MATCH (f:Function)
WHERE f.has_empty_catch = true
  AND (f.path STARTS WITH 'litellm/proxy/auth/'
    OR f.path STARTS WITH 'litellm/proxy/guardrails/'
    OR f.path STARTS WITH 'litellm/proxy/policy_engine/'
    OR f.path STARTS WITH 'litellm/proxy/agent_endpoints/')
  AND NOT f.path CONTAINS 'test'
RETURN f.path, f.name, f.start_line, f.end_line
ORDER BY f.path, f.start_line;

-- 4. Direct SQL access to core tables outside repositories/ and proxy/db/ (SIG-P-B-002)
MATCH (fn:Function)-[r:READS_FROM|WRITES_TO]->(t:Table)
WHERE t.name IN [
    'LiteLLM_VerificationToken',
    'LiteLLM_TeamTable',
    'LiteLLM_UserTable',
    'LiteLLM_SpendLogs'
  ]
  AND fn.path STARTS WITH 'litellm/'
  AND NOT fn.path CONTAINS 'test'
  AND NOT fn.path STARTS WITH 'litellm/repositories/'
  AND NOT fn.path STARTS WITH 'litellm/proxy/db/'
  AND NOT fn.path STARTS WITH 'litellm/scripts/'
  AND NOT fn.path CONTAINS '/scripts/'
RETURN t.name, type(r) AS op, fn.path, fn.name, r.line
ORDER BY t.name, fn.path, r.line;
```

To lock existing technical debt and fail CI on any net-new boundary inversion, empty catch in security paths, or repository bypass, we placed three Semantic Invariant Gate manifests under `.ce/gates/architectural/`:

```yaml
# .ce/gates/architectural/sig-p-b-001.yaml
id: SIG-P-B-001
category: Architectural
platform: agnostic
scope: Module
dimension: Boundaries
name: "Disallow Core SDK & Provider Modules Calling Into litellm/proxy/"
severity: Error
description: "Core SDK, provider, response, router, and secret-manager packages under litellm/ must not depend upward on litellm/proxy/ runtime modules."
remediation: "Inject proxy capabilities through a core-defined protocol/hook interface registered at proxy startup instead of importing litellm.proxy.* inside core modules."
target: "{target.path}:{target.name}"
message: "Core module '{caller.name}' ({caller.path}) calls proxy symbol '{target.name}' in {target.path} at line {r.line}"
thresholds:
  warning: 1
  error: 1
query: |
  MATCH (caller:Function)-[r:CALLS]->(target:Function)
  WHERE (caller.path STARTS WITH 'litellm/litellm_core_utils/'
      OR caller.path STARTS WITH 'litellm/llms/'
      OR caller.path STARTS WITH 'litellm/responses/'
      OR caller.path STARTS WITH 'litellm/router_strategy/'
      OR caller.path STARTS WITH 'litellm/router_rust/'
      OR caller.path STARTS WITH 'litellm/secret_managers/'
      OR caller.path STARTS WITH 'litellm/google_genai/')
    AND NOT caller.path CONTAINS 'test'
    AND target.path STARTS WITH 'litellm/proxy/'
    AND NOT target.path CONTAINS 'test'
    AND NOT target.name IN [
      'append', 'chain', 'date', 'version', 'error', 'debug', 'stage',
      'mark', 'served', 'rewrite', 'prepare', 'to_json', 'classify',
      'write_field', 'close', 'http_get', 'http_post', 'keys', 'event',
      'python', 'store', 'async_set_cache', 'async_get_cache', 'get_credentials'
    ]
  RETURN caller, r, target
ratchet:
  enabled: true
  baseline: baselines/SIG-P-B-001.json
```

```yaml
# .ce/gates/architectural/sig-m-i-001.yaml
id: SIG-M-I-001
category: Architectural
platform: agnostic
scope: Method
dimension: Rules
name: "Disallow Empty Catch Blocks in Proxy Security, Auth, and Guardrail Paths"
severity: Error
description: "Auth checks, guardrail hooks, policy evaluators, and agent endpoints must not silently swallow exceptions with bare pass blocks that can mask failures or fail open."
remediation: "Handle specific expected error types explicitly, fail closed on security/guardrail parsing failures, and log or propagate unexpected errors."
target: "{f.name}"
message: "Function '{f.name}' in {f.path}:{f.start_line} contains an empty catch block (has_empty_catch = true)"
thresholds:
  warning: 1
  error: 1
query: |
  MATCH (f:Function)
  WHERE f.has_empty_catch = true
    AND (f.path STARTS WITH 'litellm/proxy/auth/'
      OR f.path STARTS WITH 'litellm/proxy/guardrails/'
      OR f.path STARTS WITH 'litellm/proxy/policy_engine/'
      OR f.path STARTS WITH 'litellm/proxy/agent_endpoints/')
    AND NOT f.path CONTAINS 'test'
  RETURN f
ratchet:
  enabled: true
  baseline: baselines/SIG-M-I-001.json
```

```yaml
# .ce/gates/architectural/sig-p-b-002.yaml
id: SIG-P-B-002
category: Architectural
platform: agnostic
scope: Module
dimension: Boundaries
name: "Disallow Direct SQL Access to Core Identity & Spend Tables Outside Repositories"
severity: Error
description: "HTTP endpoints, integrations, and SDK transformation modules must access LiteLLM_VerificationToken, LiteLLM_TeamTable, LiteLLM_UserTable, and LiteLLM_SpendLogs through litellm/repositories/ (or litellm/proxy/db/) rather than embedding direct SQL."
remediation: "Move table queries and mutations into the owning module under litellm/repositories/ and call typed repository methods."
target: "{t.name}"
message: "Function '{fn.name}' ({fn.path}) performs direct SQL access on '{t.name}' outside litellm/repositories/ and litellm/proxy/db/"
thresholds:
  warning: 1
  error: 1
query: |
  MATCH (fn:Function)-[r:READS_FROM|WRITES_TO]->(t:Table)
  WHERE t.name IN [
      'LiteLLM_VerificationToken',
      'LiteLLM_TeamTable',
      'LiteLLM_UserTable',
      'LiteLLM_SpendLogs'
    ]
    AND fn.path STARTS WITH 'litellm/'
    AND NOT fn.path CONTAINS 'test'
    AND NOT fn.path STARTS WITH 'litellm/repositories/'
    AND NOT fn.path STARTS WITH 'litellm/proxy/db/'
    AND NOT fn.path STARTS WITH 'litellm/scripts/'
    AND NOT fn.path CONTAINS '/scripts/'
  RETURN fn, r, t
ratchet:
  enabled: true
  baseline: baselines/SIG-P-B-002.json
```

Running `ce gate ratchet --update` snapshots all existing violations into `.ce/baselines/*.json`, and `ce gate check` passes with exit code `0`:

```text
STATUS       ID           CATEGORY       PLATFORM  SCOPE   VIOLATIONS  NAME
------------------------------------------------------------------------------------------------------------------------------------------------------
[TOLERATED]  SIG-M-I-001  Architectural  agnostic  Method  18 tol      Disallow Empty Catch Blocks in Proxy Security, Auth, and Guardrail Paths
[TOLERATED]  SIG-P-B-001  Architectural  agnostic  Module  73 tol      Disallow Core SDK & Provider Modules Calling Into litellm/proxy/
[TOLERATED]  SIG-P-B-002  Architectural  agnostic  Module  106 tol     Disallow Direct SQL Access to Core Identity & Spend Tables Outside Repositories
------------------------------------------------------------------------------------------------------------------------------------------------------
Total: 3 gates | Passed: 3 | Warnings: 0 | Failed: 0 | Duration: 1076ms
```

From here, refactoring `litellm/integrations/cloudzero/database.py` and `litellm/integrations/focus/database.py` onto `litellm/repositories/` and replacing `bedrock_guardrails.py:2405` and `route_checks.py:170` with explicit fail-closed returns lets `ce gate ratchet --update` shrink the baselines monotonically while blocking new regressions on every pull request.

---

> Indexed on [`BerriAI/litellm`](https://github.com/BerriAI/litellm) at commit `cbe95ee2` (`cbe95ee202fe85b002d6abf90ddbbd049e1d4c70`, December 18, 2026) using [CodeExplorer](/) (`ce 2.3.2`, MIT, single local Rust binary + SQLite). Every file path, line range, `rg` comparison, Cypher query, and `SIG-*` baseline count above was verified directly against the cloned source tree.
