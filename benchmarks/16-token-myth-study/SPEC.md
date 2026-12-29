# Token-Savings Myth Study — Experimental Specification

**Study ID:** `token-myth-study-v1`  
**Date Locked:** `2026-12-27`  
**Question:** *Do AI code graphs actually save tokens in real software engineering workflows — or is "10×–65× fewer tokens" a marketing artifact of read-only discovery benchmarks, while the real value lies in multi-hop completeness and architectural governance?*

---

## 1. Locked Software Versions & Commits

| Component | Version / Commit | Binary / Path |
| :--- | :--- | :--- |
| **Agent Harness** | `agy 1.6.4` (`--output-format stream-json --disable-slash-commands --no-server --dangerously-skip-permissions`) | `C:\Users\viach\.gemini\bin\agy.exe` |
| **Model 1 (Primary)** | `claude-sonnet-5-5-medium` | Executed sequentially for all 16 tasks × 4 arms × N=2 (`128` runs) |
| **Model 2 (Cross-Model)** | `gemini-4-neon-medium` | Identical 16 tasks × 4 arms × N=2 (`128` runs) after Model 1 completes |
| **Arm `bare`** | Built-in lexical tools (`grep_search`, `find_by_name`, `view_file`, `run_command`), **0 MCP servers** | — |
| **Arm `graphify`** | `graphify 0.9.136` (`graphifyy[mcp]`, PyPI release `2026-12-27`) | `Benchmark\tools\graphify-0.9.136-venv\Scripts\graphify-mcp.exe` |
| **Arm `cbm`** | `codebase-memory-mcp 0.13.0` (GitHub release `2026-12-09`) | `Benchmark\tools\cbm-0.13.0\codebase-memory-mcp.exe` |
| **Arm `ce`** | `CodeExplorer 2.5.10` (GitHub release `v2.5.10`, SHA-256 verified) | `Benchmark\tools\ce-2.5.10\ce.exe` |
| **Repo 1 (`twenty`)** | `twentyhq/twenty @ 12e8fae4` (`24,527` tracked files, `2.49M` LOC, TypeScript/NestJS/GraphQL/TypeORM/BullMQ) | `Benchmark\Repos\twenty` |
| **Repo 2 (`immich`)** | `immich-app/immich @ 2153d22` (`3,205` tracked files, `461K` LOC, TS/NestJS/Kysely/Python/Dart/Svelte/Rust) | `Benchmark\Repos\immich` |

---

## 2. Experimental Matrix (`256` Main Runs + `8` Exp 0 Probes)

Everything runs **strictly sequentially (1 run at a time)** with `git reset --hard` + `git clean -fd` (preserving pre-built indexes) between runs.

- **Exp 0 — Exact MCP Schema Tax Probe (`8` runs):**
  - Prompt: `"Reply with the single word OK"` (`1` turn, `--print-timeout 60s`).
  - Run across `4` arms × `2` models (plus direct JSON-RPC `tools/list` byte/token count for eager-loading MCP hosts).
  - Measures exact API `input_tokens + cache_read_tokens` delta per turn per MCP server.
- **Class 1 — Localized Everyday Fixes (`C1-T1..T4`, `twenty`, `N=2`):**
  - 4 isolated 1–2 file utility enhancements/bugfixes with frozen independent Jest acceptance specs + `tsgo --noEmit`.
  - Tests whether graphs beat `grep` + `view_file` on routine localized coding.
- **Class 2 — Read-Only Cross-Module Discovery (`C2-T1..T4`, `2 twenty` + `2 immich`, `N=2`):**
  - 4 read-only architectural lineage/queue discovery questions returning structured JSON file lists, graded against **independent raw-source-verified ground truth** (`Precision`, `Recall`, `F1`).
  - Exposes where "10×–65× fewer tokens" marketing claims come from (no edit+test loop).
- **Class 3 — 4-Hop Symptom Bugs (`C3-T1..T4`, `twenty`, `N=2`):**
  - 4 real multi-module symptom bugs from `Benchmark/symptom-suite` (zero file-path or symbol spoilers).
  - Graded on `tsgo --noEmit` + per-hop completeness checklist (`0/4..4/4` hops) + **Effective Cost per Fully Solved Bug**.
- **Class 4 — Brownfield Features with Legacy Architectural Debt (`C4-T1..T4`, `twenty`, `N=2`):**
  - 4 brownfield backend features from `Benchmark/state-ownership-suite` (20 frozen Jest acceptance assertions + 7 SHA-256 ratcheted Semantic Invariant Gates `SIG-TWENTY-001..007`).
  - Graded on `compile`, `behavioral` (`5/5` per task), `net_new_violations`, and **Effective Cost per Clean Solution**.

---

## 3. Sandbox Purity & Isolation Protocol

Before **every single run**, the harness enforces and records:
1. **MCP Isolation:** Every unrelated MCP server (`cypher_graph`, `passport_learning_graph`, and all non-target graph servers) is disabled via `agy mcp disable`; only the single target arm MCP is enabled (`0` enabled for `bare`). `agy mcp list` output is captured into `scorecard.json`.
2. **Global Rules Neutralization:** `C:\Users\viach\.gemini\GEMINI.md` (which contains personal CodeExplorer preferences) is backed up and temporarily replaced with a neutral empty file for the duration of the benchmark run, always restored in a `try/finally` block.
3. **Slash Commands Disabled:** `--disable-slash-commands` prevents plugin/skill leakage.
4. **Symmetric Arm Prompts:** `bare`, `graphify`, `cbm`, and `ce` receive symmetric, concise, same-scope tool-usage preambles (`prompts/arms/*.md`) with zero task spoilers.
5. **Post-Run Purity Audit:** `stream.ndjson` is audited to verify `unexpected_mcp_calls == 0` and `protected_files_touched == 0`.

---

## 4. Per-Run Telemetry Schema (`scorecard.json`)

Collected automatically from `agy --output-format stream-json` + `git diff` + deterministic graders:
1. **Tokens & Cost:** `uncached_input_tokens` (`usage.input_tokens`), `cache_read_tokens`, `total_prompt_tokens` (`input + cache_read`), `cache_hit_ratio`, `output_tokens`, `thinking_tokens`, `cost_usd_actual` (cached API rates), `cost_usd_naive_uncached`, `mcp_schema_tokens_per_turn`, `mcp_schema_tax_total`, `peak_context_tokens`, `context_at_first_edit_tokens`.
2. **Time, Turns & Phase Split:** `status`, `wall_clock_seconds`, `num_turns`, `turns_to_first_edit`, `seconds_to_first_edit`, per-phase turns & tokens (`discovery` / `read` / `edit_test`).
3. **Tool Behavior & Trust Deficit:** `total_tool_calls`, `tool_breakdown`, `mcp_calls_total`, `mcp_tool_breakdown`, `mcp_errors`, `file_reads_count`, `unique_files_read`, `wasted_files_read`, `re_grep_count`, `re_grep_rate`.
4. **Quality & Completeness:** Class-specific compile/test/recall/hop/SIG-gate results + `clean_solution` boolean.
5. **Derived Aggregate:** `effective_cost_per_clean_solution = sum(cost_usd_actual) / count(clean_solution)`.
