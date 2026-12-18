---
slug: langchain-architecture-xray
section: architecture-x-ray
repo: langchain-ai/langchain
stack: Python, Pydantic, HTTPX, SQLite
title: "Inside LangChain: 28 Upward Partner Inversions, 841 Shim Files, and xAI Calling OpenAI Privates"
description: We indexed langchain-ai/langchain (459K LOC across 2,850 files and 23 packages at commit 849d718) in 3.31 seconds with CodeExplorer. The graph exposes 28 undeclared upward edges from partner SDKs into top-level langchain, xAI calling private BaseChatOpenAI methods across packages, 14 bidirectional call cycles inside langchain-core, and an unofficial ChatGPT OAuth HTTP server inside langchain-openai.
date: 2026-12-18
author: Viacheslav Mikhailov
tags: architecture-x-ray, langchain, python, pydantic, llm
og_image: https://code-explorer.app/og/langchain-512.png
cover_image: /og/langchain-cover.jpg
scan_commit: 849d718
scan_loc: 459,541 LOC
scan_files: 2,850 files
scan_projects: 23 packages
scan_time: 3.31s
scan_graph: 69.5K nodes · 198.8K edges
findings: Partner inversions: 28 undeclared upward edges from partner SDKs into top-level langchain | Private coupling: langchain-xai calling private BaseChatOpenAI methods across packages | Core cycles: 14 bidirectional call cycles inside langchain-core | Hidden runtime: Unofficial ChatGPT OAuth HTTP server inside langchain-openai
---

On paper, [`langchain-ai/langchain`](https://github.com/langchain-ai/langchain) is a layered Python monorepo: `langchain-core` defines base abstractions at the bottom, 15 partner packages (`langchain-openai`, `langchain-anthropic`, `langchain-xai`, `langchain-deepseek`, and siblings) implement provider adapters in the middle, and top-level `langchain` orchestrates agents on top.

When we indexed commit `849d718` (`459,541` lines across `2,850` files, `23` packages, and `19,449` functions) in `3.31` seconds with CodeExplorer, the graph told a different story. Three partner packages (`langchain-anthropic`, `langchain-openai`, and `langchain-fireworks`) reach upward into top-level `langchain` across `28` production inheritance and call edges that never appear in `[project.dependencies]`. `langchain-xai` calls a private `BaseChatOpenAI._use_responses_api` method in four separate streaming and parsing paths. Inside the supposedly vendor-agnostic `langchain-core`, nine provider-specific files sit alongside `14` direct bidirectional call cycles. And `841` of the `1,321` production files under `langchain_classic/` are thin re-export shims wired to a single `create_importer` function.

## Where the 459,541 lines (and 2,850 files) actually live

Running `ce scan . --init` on a shallow clone produced `69,497` nodes and `198,843` relationships in a `42.41 MB` SQLite graph (`0` scan issues in `ce doctor`). Across the repository, `257,543` lines (`1,949` files) sit in production code and `201,998` lines (`901` files) sit in test suites.

Breaking the monorepo down by package exposes a stark split between file count and actual code volume:

| Package | Files | Total LOC | Prod Files / LOC | Role |
| :--- | ---: | ---: | ---: | :--- |
| `langchain-core` | 381 | 141,454 | 193 / 72,745 | Base abstractions (`Runnable`, `BaseChatModel`, messages, prompts, callbacks) |
| `langchain-classic` | 1,588 | 88,485 | 1,326 / 70,839 | Legacy v0 chains, agents, memory, and `langchain_community` proxy shims |
| `langchain` | 175 | 61,974 | 64 / 20,558 | New v1 agent runtime (`create_agent`, `AgentMiddleware`, `init_chat_model`) |
| `langchain-openai` | 113 | 41,351 | 40 / 18,011 | OpenAI / Azure / Responses / Decisions / ChatGPT OAuth adapter (`6,346`-LOC base) |
| `langchain-anthropic` | 53 | 23,296 | 23 / 8,382 | Claude chat models, tool middleware, prompt caching (`3,775`-LOC `chat_models.py`) |
| `langchain-openrouter` | 21 | 16,208 | 11 / 12,043 | OpenRouter chat integration |
| `langchain-tests` | 40 | 10,890 | 25 / 10,041 | Standard unit and integration test suites shared across partners |
| `langchain-fireworks` | 39 | 10,205 | 17 / 5,381 | Fireworks AI chat, completion, rerank, and prompt caching middleware |
| `langchain-text-splitters` | 26 | 8,775 | 17 / 3,821 | Standalone document chunking library |
| `langchain-qdrant` | 41 | 6,999 | 12 / 4,034 | Qdrant vector store and FastEmbed sparse embeddings |
| `langchain-huggingface` | 30 | 6,703 | 18 / 5,787 | Hugging Face Hub and local pipeline adapters |
| Remaining 12 packages + root | 343 | 43,201 | 203 / 25,901 | `.github`, `ollama`, `perplexity`, `groq`, `mistralai`, `typesafe`, `chroma`, `model-profiles`, `xai`, `deepseek`, `exa`, `nomic`, plus root configs |

Two numbers jump off the table immediately.

First, `langchain-classic` holds **55.7% of all files in the repository** (`1,588` of `2,850`), while the modern `langchain` v1 package contains just `64` production files (`20,558` LOC). Yet `langchain-classic` averages only `53` lines per production file.

The call graph explains why. Ranking every function in the repository by distinct callers puts a compatibility shim ahead of every model, chain, and agent API:

| Rank | Function | File | Distinct Callers | Role |
| ---: | :--- | :--- | ---: | :--- |
| 1 | `create_importer` | `libs/langchain/langchain_classic/_api/module_import.py` | 844 | Lazy re-export proxy forwarding legacy imports to `langchain_community` |
| 2 | `invoke` | `libs/core/langchain_core/language_models/chat_models.py` | 608 | Core synchronous chat model invocation |
| 3 | `create_agent` | `libs/langchain_v1/langchain/agents/factory.py` | 232 | v1 agent graph factory |
| 4 | `stream` | `libs/core/langchain_core/language_models/chat_models.py` | 174 | Core synchronous token streaming |
| 5 | `ainvoke` | `libs/core/langchain_core/language_models/chat_models.py` | 150 | Core asynchronous chat model invocation |

Of the `1,321` production files inside `libs/langchain/langchain_classic/`, exactly **841 files (63.7%)** call `create_importer`. Nearly two-thirds of the largest package in the monorepo is a compatibility forwarding layer keeping old v0 import paths alive.

## Partner packages reaching upward into top-level `langchain`

If you only inspect `[project.dependencies]` in each partner package's `pyproject.toml`, the architecture looks strictly acyclic:

- `libs/partners/anthropic/pyproject.toml:24-28` declares `anthropic`, `langchain-core`, and `pydantic`.
- `libs/partners/openai/pyproject.toml:24-29` declares `langchain-core`, `certifi`, `openai`, and `tiktoken`.
- `libs/partners/fireworks/pyproject.toml:24-30` declares `langchain-core`, `fireworks-ai`, `openai`, `requests`, and `aiohttp`.

None of them declare `langchain` as a runtime dependency. Instead, `langchain` appears only inside `[dependency-groups].test` (`anthropic/pyproject.toml:57`, `openai/pyproject.toml:62`, `fireworks/pyproject.toml:54`), because declaring it as a runtime dependency would create an explicit PyPI install cycle with `libs/langchain_v1/pyproject.toml:34-52`, where `langchain` lists `anthropic`, `openai`, `fireworks`, `xai`, `deepseek`, and seven other partners as `[project.optional-dependencies]`.

The code graph tells a different story. Because LangChain v1 placed its new `AgentMiddleware` and `AgentState` base classes inside `libs/langchain_v1/langchain/agents/middleware/types.py` instead of `langchain-core`, three partner packages depend directly upward on top-level `langchain` across **28 production edges** (`13` class inheritances and `15` calls):

| Partner Package | `INHERITS_FROM` | `CALLS` | Total Upward Edges | Production Classes / Symbols Reaching Upward |
| :--- | ---: | ---: | ---: | :--- |
| `langchain-anthropic` | 7 | 13 | 20 | `ClaudeBashToolMiddleware` (`ShellToolMiddleware`), `_StateClaudeFileToolMiddleware`, `_FilesystemClaudeFileToolMiddleware`, `StateFileSearchMiddleware`, `AnthropicPauseTurnMiddleware`, `AnthropicPromptCachingMiddleware`, plus `ModelRequest` / `ModelRequest.override(...)` calls |
| `langchain-openai` | 5 | 2 | 7 | `OpenAIAutoModeMiddleware`, `OpenAIModelRouterMiddleware`, `_ModelRouterState` (`AgentState`), `OpenAIModerationMiddleware`, `OpenAIPromptCachingMiddleware`, plus `ModelRequest` / `ModelRequest.override(...)` calls (`prompt_caching.py:93`) |
| `langchain-fireworks` | 1 | 0 | 1 | `FireworksPromptCachingMiddleware` (`AgentMiddleware`) |

```ce-graph
{
  "title": "Partner-to-Core Architecture vs Actual Upward & Sibling Edges (commit 849d718)",
  "subtitle": "Switch views to separate expected downward dependencies from upward partner -> langchain inversions and cross-partner OpenAI coupling",
  "views": [
    { "id": "all", "label": "All edges" },
    { "id": "inversions", "label": "Upward inversions (28)" },
    { "id": "siblings", "label": "Cross-partner coupling" }
  ],
  "legend": [
    { "label": "Expected downward edge", "tone": "ok" },
    { "label": "Upward partner -> langchain inversion", "tone": "violation" },
    { "label": "Cross-partner private/base coupling", "tone": "tolerated" }
  ],
  "groups": [
    { "id": "top", "label": "Top Layer: langchain v1 (64 prod files)", "col": 0, "row": 0 },
    { "id": "partners", "label": "Middle Layer: libs/partners/* (15 SDKs)", "col": 0, "row": 1, "rowSpan": 2 },
    { "id": "core", "label": "Base Layer: langchain-core (193 prod files)", "col": 1, "row": 0, "rowSpan": 3 }
  ],
  "nodes": [
    {
      "id": "lc_v1",
      "label": "langchain (v1)",
      "kind": "Library",
      "group": "top",
      "badge": "AgentMiddleware",
      "tone": "warn",
      "meta": "libs/langchain_v1/langchain/agents/middleware/types.py"
    },
    {
      "id": "anthropic",
      "label": "langchain-anthropic",
      "kind": "Library",
      "group": "partners",
      "badge": "20 upward edges",
      "meta": "7 INHERITS_FROM + 13 CALLS -> langchain",
      "order": 0
    },
    {
      "id": "openai",
      "label": "langchain-openai",
      "kind": "Library",
      "group": "partners",
      "badge": "6,346-LOC base",
      "tone": "warn",
      "meta": "5 INHERITS_FROM + 2 CALLS -> langchain; BaseChatOpenAI",
      "order": 1
    },
    {
      "id": "fireworks",
      "label": "langchain-fireworks",
      "kind": "Library",
      "group": "partners",
      "badge": "1 upward edge",
      "meta": "FireworksPromptCachingMiddleware",
      "order": 2
    },
    {
      "id": "xai_ds",
      "label": "langchain-xai + deepseek",
      "kind": "Library",
      "group": "partners",
      "badge": "Subclasses OpenAI",
      "meta": "ChatXAI (4 private calls) + ChatDeepSeek",
      "order": 3
    },
    {
      "id": "lc_core",
      "label": "langchain-core",
      "kind": "Library",
      "group": "core",
      "badge": "229 Runnable subs",
      "meta": "14 internal call cycles + 9 vendor modules"
    }
  ],
  "edges": [
    {
      "from": "lc_v1",
      "to": "lc_core",
      "label": "84 calls, 3 inherits",
      "status": "ok",
      "views": ["all"],
      "note": "Expected downward dependency from langchain v1 onto langchain-core"
    },
    {
      "from": "anthropic",
      "to": "lc_core",
      "label": "61 calls, 14 inherits",
      "status": "ok",
      "views": ["all"],
      "note": "Expected downward dependency from langchain-anthropic onto langchain-core"
    },
    {
      "from": "openai",
      "to": "lc_core",
      "label": "95 calls, 19 inherits",
      "status": "ok",
      "views": ["all"],
      "note": "Expected downward dependency from langchain-openai onto langchain-core"
    },
    {
      "from": "anthropic",
      "to": "lc_v1",
      "label": "7 inherits + 13 calls",
      "status": "violation",
      "views": ["all", "inversions"],
      "curve": -26,
      "note": "middleware/{anthropic_tools,bash,file_search,pause_turn,prompt_caching}.py inherit AgentMiddleware / ShellToolMiddleware from langchain"
    },
    {
      "from": "openai",
      "to": "lc_v1",
      "label": "5 inherits + 2 calls",
      "status": "violation",
      "views": ["all", "inversions"],
      "curve": 24,
      "note": "middleware/{auto_mode,model_router,openai_moderation,prompt_caching}.py inherit AgentMiddleware / AgentState; model_router.py imports init_chat_model directly at module top level"
    },
    {
      "from": "fireworks",
      "to": "lc_v1",
      "label": "1 inherit",
      "status": "violation",
      "views": ["all", "inversions"],
      "curve": 46,
      "note": "libs/partners/fireworks/langchain_fireworks/middleware/prompt_caching.py:76 inherits AgentMiddleware"
    },
    {
      "from": "xai_ds",
      "to": "openai",
      "label": "BaseChatOpenAI + 4 _use_responses_api()",
      "status": "tolerated",
      "views": ["all", "siblings"],
      "curve": -32,
      "note": "ChatXAI and ChatDeepSeek inherit BaseChatOpenAI; ChatXAI calls private BaseChatOpenAI._use_responses_api at chat_models.py:633, 641, 674, 729"
    },
    {
      "from": "fireworks",
      "to": "openai",
      "label": "2 calls (OpenAI)",
      "status": "tolerated",
      "views": ["all", "siblings"],
      "curve": 30,
      "note": "langchain_fireworks validate_environment calls OpenAI client construction"
    }
  ]
}
```

How each partner handles that undeclared upward import varies by file. The resolved calls target `ModelRequest.override(...)` in `langchain/agents/middleware/types.py` (for example `return request.override(model_settings={**settings, "prompt_cache_key": key})` at `langchain_openai/middleware/prompt_caching.py:93` and `return request.override(**overrides)` at `langchain_anthropic/middleware/prompt_caching.py:165`), not `typing_extensions.override`. `langchain-anthropic` wraps its top-level `langchain` import defensively in `prompt_caching.py:19-32` with a manual error telling users to `pip install langchain`. `langchain-openai`'s model router skips the guard entirely and imports `langchain` unconditionally at module import time:

```python
# libs/partners/openai/langchain_openai/middleware/model_router.py:9-19
from langchain.agents.middleware.types import (
    AgentMiddleware,
    AgentState,
    ContextT,
    ModelRequest,
    ModelResponse,
    ResponseT,
    TracePolicy,
    omit_payload,
)
from langchain.chat_models import init_chat_model
```

That same file revealed a second surprise: **parallel duplicate router implementations sitting on opposite sides of the package boundary**. Both `libs/langchain_v1/langchain/agents/middleware/model_router.py` (`ModelRouterMiddleware`, `ModelChoice`, `_ModelRouterState`, `_QUESTION_ID = "model_route"`) and `libs/partners/openai/langchain_openai/middleware/model_router.py` (`OpenAIModelRouterMiddleware`, its own `ModelChoice`, its own `_ModelRouterState`, `_QUESTION_NAME = "model_route"`) implement the same agent model-routing middleware, with the v1 copy storing `ChoiceAnswer` from `langchain_core.decisions` and the OpenAI copy storing a separate `ModelRoute(TypedDict)` backed by `langchain_openai.decisions`.

### Measuring `rg` against `ce query` for upward partner edges

Searching the repository with `ripgrep` for `from langchain\.` returns **446 matches** across the monorepo, **80 matches** under `libs/partners/`, and **42 matches** even after excluding `**/tests/**` (mixing docstrings, optional `TYPE_CHECKING` blocks, and inline examples). A single `ce query` over `INHERITS_FROM|CALLS` separates those 42 text hits down to the exact **13 production subclass relationships** and **15 resolved production calls** across `langchain-anthropic`, `langchain-openai`, and `langchain-fireworks`.

## Sibling partner coupling: xAI and DeepSeek riding `BaseChatOpenAI` internals

Most developers assume each partner integration package (`langchain-xai`, `langchain-deepseek`, `langchain-openai`) is isolated behind `langchain-core`'s `BaseChatModel`.

The cross-partner inheritance and call graph shows a tighter reality: both `ChatXAI` (`libs/partners/xai/langchain_xai/chat_models.py:65`) and `ChatDeepSeek` (`libs/partners/deepseek/langchain_deepseek/chat_models.py:114`) inherit directly from `BaseChatOpenAI` inside `libs/partners/openai/langchain_openai/chat_models/base.py` — a **6,346-line** file.

That cross-package inheritance reaches deep into private implementation details. In `langchain-xai`, four production methods call `BaseChatOpenAI._use_responses_api` directly (plus `super()._stream_responses` and `super()._astream_responses`):

```python
# libs/partners/xai/langchain_xai/chat_models.py:631-643
def _stream(self, *args: Any, **kwargs: Any) -> Iterator[ChatGenerationChunk]:
    """Route to Chat Completions or Responses API."""
    if self._use_responses_api({**kwargs, **self.model_kwargs}):
        return super()._stream_responses(*args, **kwargs)
    return super()._stream(*args, **kwargs)

async def _astream(
    self, *args: Any, **kwargs: Any
) -> AsyncIterator[ChatGenerationChunk]:
    """Route to Chat Completions or Responses API."""
    if self._use_responses_api({**kwargs, **self.model_kwargs}):
        async for chunk in super()._astream_responses(*args, **kwargs):
            yield chunk
```

The same private `_use_responses_api` check repeats at `chat_models.py:674` (`_create_chat_result`) and `chat_models.py:729` (`_convert_chunk_to_generation_chunk`). Even Pydantic validator naming has to work around `langchain-openai` internals — both `langchain-deepseek` (`chat_models.py:296-300`) and `langchain-xai` (`chat_models.py:496-500`) carry the exact same warning comment:

```python
"""Set package version in metadata.

Named uniquely to avoid shadowing `BaseChatOpenAI._set_openai_chat_version`;
Pydantic replaces same-named validators rather than chaining them.
"""
```

In terms of blast radius, changing a private method or validator inside `BaseChatOpenAI` affects **5 production classes across 3 separate PyPI packages** (`langchain-openai`, `langchain-xai`, and `langchain-deepseek`). Even `libs/langchain_v1/pyproject.toml:46-49` hints that external partner packages (`langchain-baseten`) have followed the same pattern of subclassing `BaseChatOpenAI`.

## An unofficial ChatGPT OAuth server inside `langchain-openai`

While inspecting `langchain-openai`, CodeExplorer's Layer 4 external service extraction flagged a second surprise. Out of all 15 partner SDKs, only `langchain-openai` issues direct HTTP calls to OAuth authentication endpoints:

- `https://auth.openai.com/oauth/token`
- `https://auth.openai.com/api/accounts/deviceauth/usercode`
- `https://auth.openai.com/api/accounts/deviceauth/token`
- `https://api.openai.com/auth`

All four resolve to a single `1,046`-line module, `libs/partners/openai/langchain_openai/chatgpt_oauth.py`, built to authenticate `_ChatOpenAICodex` via ChatGPT subscription OAuth rather than a standard OpenAI API key:

```python
# libs/partners/openai/langchain_openai/chatgpt_oauth.py:56-68
CHATGPT_CLIENT_ID = "app_EMoamEEZ73f0CkXaXp7hrann"
CHATGPT_AUTHORIZE_URL = "https://auth.openai.com/oauth/authorize"
CHATGPT_TOKEN_URL = "https://auth.openai.com/oauth/token"  # noqa: S105
CHATGPT_DEVICE_CODE_URL = "https://auth.openai.com/api/accounts/deviceauth/usercode"
CHATGPT_DEVICE_TOKEN_URL = "https://auth.openai.com/api/accounts/deviceauth/token"  # noqa: S105
CHATGPT_DEVICE_REDIRECT_URI = "https://auth.openai.com/deviceauth/callback"
CHATGPT_AUTH_CLAIMS_NAMESPACE = "https://api.openai.com/auth"
DEFAULT_REDIRECT_HOST = "localhost"
DEFAULT_REDIRECT_PORT = 1455
DEFAULT_REDIRECT_PATH = "/auth/callback"
DEFAULT_SCOPE = "openid profile email offline_access"
DEFAULT_REFRESH_SKEW = timedelta(minutes=5)
DEFAULT_STORE_PATH = Path.home() / ".langchain" / "chatgpt-auth.json"
```

The module embeds a hardcoded `CHATGPT_CLIENT_ID`, starts a local `http.server` on `localhost:1455/auth/callback`, launches the system browser via `webbrowser`, and persists refresh tokens to `~/.langchain/chatgpt-auth.json`. Its module docstring (`lines 17-24`) explicitly labels the flow *"Experimental and unofficial — These helpers are not an official OpenAI API integration"*. For security reviewers auditing third-party LLM SDKs, an outbound-endpoint graph catches an embedded local OAuth callback server immediately without reading all 40 production files in `langchain-openai`.

## Inside the "vendor-agnostic" `langchain-core`: 9 vendor files and 14 call cycles

`langchain-core` is the base dependency shared by all 21 libraries in the monorepo (`141,454` LOC, `193` production files). Built-in anomaly detection (`ce gate anomalies --project langchain-core`) immediately flags where complexity concentrates:

| Symbol | File | LOC | Role / Blast Radius |
| :--- | :--- | ---: | :--- |
| `<module_init>` | `libs/core/langchain_core/runnables/base.py:1` | 6,716 | Largest module in the entire repository |
| `Runnable` | `libs/core/langchain_core/runnables/base.py:196` | 2,652 | **229 production subclasses across 17 packages** |
| `<module_init>` | `libs/core/langchain_core/callbacks/manager.py:1` | 2,796 | Sync/async callback orchestration and custom event dispatch |
| `<module_init>` | `libs/core/langchain_core/messages/utils.py:1` | 2,491 | Message coercion, trimming, and serialization helpers |
| `BaseChatModel` | `libs/core/langchain_core/language_models/chat_models.py:352` | 2,462 | **21 production subclasses across 13 packages** |
| `<module_init>` | `libs/core/langchain_core/tools/base.py:1` | 1,948 | Tool schema validation, execution, and injection |

Running a cycle query over `CALLS` edges inside `langchain-core` reveals two structural patterns that file trees alone obscure.

First, **nine vendor-specific modules live inside `langchain-core` itself**: seven message block translators under `libs/core/langchain_core/messages/block_translators/` (`anthropic.py`, `bedrock.py`, `bedrock_converse.py`, `google_genai.py`, `google_vertexai.py`, `groq.py`, `openai.py`) and two OpenAI output parsers (`output_parsers/openai_functions.py`, `output_parsers/openai_tools.py`).

Second, `langchain-core` contains **14 direct bidirectional file-level call cycles (`A <-> B`)** — seven between `messages/block_translators/__init__.py` and each of the seven vendor translator files, plus seven across the core runtime subsystems:

```ce-graph
{
  "title": "14 Direct Bidirectional Module Call Cycles Inside langchain-core (commit 849d718)",
  "subtitle": "Click any edge to inspect the exact files forming mutual A <-> B call loops inside the core package",
  "views": [
    { "id": "all", "label": "All 14 cycles" },
    { "id": "runtime", "label": "Core runtime (7)" },
    { "id": "translators", "label": "Vendor translators (7)" }
  ],
  "legend": [
    { "label": "Core runtime A <-> B call cycle", "tone": "violation" },
    { "label": "Translator registry <-> vendor cycle", "tone": "tolerated" }
  ],
  "groups": [
    { "id": "runnables", "label": "runnables/ & callbacks/", "col": 0, "row": 0, "rowSpan": 2 },
    { "id": "tools", "label": "tools/, prompts/, utils/", "col": 1, "row": 0 },
    { "id": "messages", "label": "messages/ & block_translators/", "col": 1, "row": 1 }
  ],
  "nodes": [
    {
      "id": "r_config",
      "label": "runnables/config.py",
      "kind": "Module",
      "group": "runnables",
      "badge": "2 cycles",
      "tone": "warn",
      "meta": "get_callback_manager_for_config <-> manager.py, tools/base.py",
      "order": 0
    },
    {
      "id": "cb_mgr",
      "label": "callbacks/manager.py",
      "kind": "Module",
      "group": "runnables",
      "badge": "2,796 LOC",
      "meta": "dispatch_custom_event imports runnables/config.py inline",
      "order": 1
    },
    {
      "id": "r_base",
      "label": "runnables/base.py + graph.py",
      "kind": "Module",
      "group": "runnables",
      "badge": "6,716 LOC",
      "meta": "Cycles with tools/convert.py and runnables/graph_png.py",
      "order": 2
    },
    {
      "id": "tools_base",
      "label": "tools/base.py + convert.py",
      "kind": "Module",
      "group": "tools",
      "badge": "3 cycles",
      "meta": "Cycles with runnables/config.py, runnables/base.py, function_calling.py",
      "order": 0
    },
    {
      "id": "prompts_chat",
      "label": "prompts/chat.py + lm/_utils.py",
      "kind": "Module",
      "group": "tools",
      "badge": "2 cycles",
      "meta": "prompts/chat.py <-> messages/base.py; lm/_utils.py <-> openai.py",
      "order": 1
    },
    {
      "id": "bt_init",
      "label": "block_translators/__init__.py",
      "kind": "Module",
      "group": "messages",
      "badge": "7 cycles",
      "tone": "warn",
      "meta": "Mutual calls with all 7 vendor translators",
      "order": 0
    },
    {
      "id": "bt_vendors",
      "label": "7 vendor translators + messages/base.py",
      "kind": "Module",
      "group": "messages",
      "badge": "7 vendors",
      "meta": "anthropic, bedrock, bedrock_converse, google_genai, google_vertexai, groq, openai",
      "order": 1
    }
  ],
  "edges": [
    {
      "from": "r_config",
      "to": "cb_mgr",
      "label": "config.py <-> manager.py",
      "status": "violation",
      "views": ["all", "runtime"],
      "curve": -18,
      "note": "runnables/config.py:572,593 call CallbackManager.configure; callbacks/manager.py:2687,2762 import ensure_config & get_callback_manager_for_config locally"
    },
    {
      "from": "r_config",
      "to": "tools_base",
      "label": "config.py <-> tools/base.py",
      "status": "violation",
      "views": ["all", "runtime"],
      "curve": -16,
      "note": "Mutual production calls between runnables/config.py and tools/base.py"
    },
    {
      "from": "r_base",
      "to": "tools_base",
      "label": "base.py <-> tools/convert.py",
      "status": "violation",
      "views": ["all", "runtime"],
      "curve": 18,
      "note": "Mutual calls between runnables/base.py and tools/convert.py (plus runnables/graph.py <-> runnables/graph_png.py and tools/base.py <-> utils/function_calling.py)"
    },
    {
      "from": "prompts_chat",
      "to": "bt_vendors",
      "label": "2 cycles (chat.py, _utils.py)",
      "status": "violation",
      "views": ["all", "runtime"],
      "curve": 20,
      "note": "messages/base.py <-> prompts/chat.py and language_models/_utils.py <-> messages/block_translators/openai.py"
    },
    {
      "from": "bt_init",
      "to": "bt_vendors",
      "label": "7 vendor cycles",
      "status": "tolerated",
      "views": ["all", "translators"],
      "curve": -22,
      "note": "block_translators/__init__.py <-> anthropic, bedrock, bedrock_converse, google_genai, google_vertexai, groq, openai"
    }
  ]
}
```

Inspecting `callbacks/manager.py:2756-2763` confirms the cycle is handled by deferring imports inside function bodies, with a lint suppression attached:

```python
# libs/core/langchain_core/callbacks/manager.py:2756-2763
# Import locally to prevent circular imports.
from langchain_core.runnables.config import (  # noqa: PLC0415
    ensure_config,
    get_callback_manager_for_config,
)

config = ensure_config(config)
callback_manager = get_callback_manager_for_config(config)
```

Meanwhile, `get_callback_manager_for_config` (`libs/core/langchain_core/runnables/config.py:572`) and `get_async_callback_manager_for_config` (`config.py:593`) call right back into `CallbackManager.configure` and `AsyncCallbackManager.configure` in `callbacks/manager.py`.

## Measuring the inheritance meme: 8 hops to `BaseModel`, 6 hops across 3 packages

LangChain's deep class hierarchies are a recurring joke in Python engineering circles, so we measured the exact `INHERITS_FROM` hop counts across all production classes in the monorepo.

The deepest production chain belongs to `ReasoningStructuredOutputParser` in `libs/partners/perplexity/langchain_perplexity/output_parsers.py:67` — **8 hops** to `BaseModel`, `ABC`, and `Generic`:

```text
ReasoningStructuredOutputParser          (langchain-perplexity/output_parsers.py:67)
  -> PydanticOutputParser                (langchain-core/output_parsers/pydantic.py:19)
    -> JsonOutputParser                  (langchain-core/output_parsers/json.py:32)
      -> BaseCumulativeTransformOutputParser (langchain-core/output_parsers/transform.py:99)
        -> BaseTransformOutputParser     (langchain-core/output_parsers/transform.py:28)
          -> BaseOutputParser            (langchain-core/output_parsers/base.py:140)
            -> RunnableSerializable      (langchain-core/runnables/base.py:2851)
              -> Serializable / Runnable (langchain-core/load/serializable.py:107, runnables/base.py:196)
                -> BaseModel / ABC / Generic
```

Standard chat models are nearly as deep, and cross three separate packages before reaching Pydantic:

```text
ChatXAI / ChatDeepSeek                   (langchain-xai or langchain-deepseek)
  -> BaseChatOpenAI                      (langchain-openai/chat_models/base.py)
    -> BaseChatModel                     (langchain-core/language_models/chat_models.py:352)
      -> BaseLanguageModel               (langchain-core/language_models/base.py)
        -> RunnableSerializable          (langchain-core/runnables/base.py:2851)
          -> Serializable / Runnable     (langchain-core)
            -> BaseModel / ABC / Generic
```

Another notable shift appears in the most-inherited base classes across the repository: `AgentMiddleware` already has **233 transitive subclasses** (`35` in production across `langchain`, `langchain-anthropic`, `langchain-openai`, and `langchain-fireworks`, plus `198` in tests) — more than `BaseChatModel` (`69` total), `BaseTool` (`38`), or legacy `Chain` (`33`). In the v1 codebase, middleware has overtaken chains as the primary extension surface.

## Reproducing the findings and locking them with Semantic Invariant Gates

Every number in this write-up comes from four Cypher queries against `.ce/graph.db`:

```cypher
-- 1. Production file & LOC distribution by package
MATCH (f:File)
RETURN f.project_name AS pkg, count(f) AS files, sum(coalesce(f.loc, 0)) AS loc
ORDER BY loc DESC;

-- 2. Shim ratio inside langchain-classic
MATCH (caller)-[:CALLS]->(callee:Function {name: 'create_importer'})
WHERE caller.file_path STARTS WITH 'libs/langchain/langchain_classic/'
RETURN count(DISTINCT caller.file_path) AS shim_files, count(*) AS shim_calls;

-- 3. Partner packages depending upward on top-level langchain (SIG-P-B-001)
MATCH (caller)-[r:INHERITS_FROM|CALLS]->(target)
WHERE caller.file_path STARTS WITH 'libs/partners/'
  AND NOT caller.file_path CONTAINS '/tests/'
  AND target.file_path STARTS WITH 'libs/langchain_v1/'
  AND NOT target.file_path CONTAINS '/tests/'
RETURN caller.project_name, type(r) AS rel, count(*) AS cnt
ORDER BY caller.project_name, rel;

-- 4. Direct bidirectional module call cycles inside langchain-core (SIG-P-C-001)
MATCH (f1:Function)-[:CALLS]->(f2:Function), (f3:Function)-[:CALLS]->(f4:Function)
WHERE f1.project_name = 'langchain-core'
  AND f2.project_name = 'langchain-core'
  AND NOT f1.file_path CONTAINS '/tests/'
  AND NOT f2.file_path CONTAINS '/tests/'
  AND f1.file_path = f4.file_path
  AND f2.file_path = f3.file_path
  AND f1.file_path < f2.file_path
RETURN DISTINCT f1.file_path AS source_file, f2.file_path AS target_file;
```

To freeze existing violations and fail CI on any new upward partner import, cross-partner private call, or core call cycle, we added three Semantic Invariant Gate manifests under `.ce/gates/architectural/`:

```yaml
# .ce/gates/architectural/sig-p-b-001.yaml
id: SIG-P-B-001
category: Architectural
platform: agnostic
scope: Module
dimension: Boundaries
name: "Disallow Partner Packages Depending Upward on Top-Level langchain"
severity: Error
description: "Partner integration packages under libs/partners/ must depend only on langchain-core, never upward on top-level langchain (libs/langchain_v1/)."
remediation: "Extract shared AgentMiddleware / AgentState protocols into langchain-core so partner packages depend strictly downward."
target: "{target.file_path}:{target.name}"
message: "Partner symbol '{caller.name}' ({caller.file_path}) depends upward on '{target.name}' in {target.file_path}"
thresholds:
  warning: 1
  error: 1
query: |
  MATCH (caller)-[r:INHERITS_FROM|CALLS]->(target)
  WHERE caller.file_path STARTS WITH 'libs/partners/'
    AND NOT caller.file_path CONTAINS '/tests/'
    AND target.file_path STARTS WITH 'libs/langchain_v1/'
    AND NOT target.file_path CONTAINS '/tests/'
  RETURN caller, r, target
ratchet:
  enabled: true
  baseline: baselines/SIG-P-B-001.json
```

```yaml
# .ce/gates/architectural/sig-p-b-002.yaml
id: SIG-P-B-002
category: Architectural
platform: agnostic
scope: Module
dimension: Boundaries
name: "Disallow Cross-Partner Calls to Private Methods of Another Partner"
severity: Error
description: "Partner SDK packages under libs/partners/ must not couple to private (_*) methods or internals of sibling partner packages such as langchain-openai."
remediation: "Promote shared OpenAI-compatible wire logic into a public adapter interface in langchain-core instead of calling private BaseChatOpenAI internals across packages."
target: "{target.file_path}:{target.name}"
message: "Partner '{caller.project_name}' ({caller.file_path}:{caller.name}) calls private sibling symbol '{target.name}' in {target.project_name}"
thresholds:
  warning: 1
  error: 1
query: |
  MATCH (caller:Function)-[r:CALLS]->(target:Function)
  WHERE caller.file_path STARTS WITH 'libs/partners/'
    AND target.file_path STARTS WITH 'libs/partners/'
    AND caller.project_name <> target.project_name
    AND NOT caller.file_path CONTAINS '/tests/'
    AND NOT target.file_path CONTAINS '/tests/'
    AND target.name STARTS WITH '_'
  RETURN caller, r, target
ratchet:
  enabled: true
  baseline: baselines/SIG-P-B-002.json
```

```yaml
# .ce/gates/architectural/sig-p-c-001.yaml
id: SIG-P-C-001
category: Architectural
platform: agnostic
scope: Module
dimension: Boundaries
name: "Disallow Direct Bidirectional Module Call Cycles Inside langchain-core"
severity: Error
description: "Production modules inside langchain-core must not form direct bidirectional A <-> B call cycles across files."
remediation: "Break mutual file calls by extracting shared types/helpers into a leaf module or inverting callbacks via protocols."
target: "{source_file} <-> {target_file}"
message: "Direct call cycle between {source_file} and {target_file}"
thresholds:
  warning: 1
  error: 1
query: |
  MATCH (f1:Function)-[:CALLS]->(f2:Function), (f3:Function)-[:CALLS]->(f4:Function)
  WHERE f1.project_name = 'langchain-core'
    AND f2.project_name = 'langchain-core'
    AND NOT f1.file_path CONTAINS '/tests/'
    AND NOT f2.file_path CONTAINS '/tests/'
    AND f1.file_path = f4.file_path
    AND f2.file_path = f3.file_path
    AND f1.file_path < f2.file_path
  RETURN DISTINCT f1.file_path AS source_file, f2.file_path AS target_file
ratchet:
  enabled: true
  baseline: baselines/SIG-P-C-001.json
```

Running `ce gate ratchet --update` snapshots the current counts into `.ce/baselines/*.json`, and `ce gate check` passes cleanly while blocking any new regression:

```text
STATUS       ID           CATEGORY       PLATFORM  SCOPE   VIOLATIONS  NAME
---------------------------------------------------------------------------------------------------------------------------------------------
[TOLERATED]  SIG-P-B-001  Architectural  agnostic  Module  28 tol      Disallow Partner Packages Depending Upward on Top-Level langchain
[TOLERATED]  SIG-P-B-002  Architectural  agnostic  Module  4 tol       Disallow Cross-Partner Calls to Private Methods of Another Partner
[TOLERATED]  SIG-P-C-001  Architectural  agnostic  Module  14 tol      Disallow Direct Bidirectional Module Call Cycles Inside langchain-core
---------------------------------------------------------------------------------------------------------------------------------------------
Total: 3 gates | Passed: 3 | Warnings: 0 | Failed: 0 | Duration: 22590ms
```

Moving `AgentMiddleware` and `AgentState` protocols down into `langchain-core` would eliminate all 28 `SIG-P-B-001` upward inversions in a single refactor — and let `ce gate ratchet --update` shrink the baseline to zero without risking new partner-to-`langchain` cycles slipping back in.

---

> Indexed on [`langchain-ai/langchain`](https://github.com/langchain-ai/langchain) at commit `849d718` (`849d7189db394b0287395d54f295448929a2f0b3`, December 18, 2026) using [CodeExplorer](/) (`ce 2.4.1`, MIT, single local Rust binary + SQLite). Every file path, line number, `rg` comparison, Cypher query, and `SIG-*` baseline count above was verified directly against the cloned source tree.
