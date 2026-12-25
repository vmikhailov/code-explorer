# Orchestrator Launcher Prompt (Paste into a Fresh Claude Opus Chat)

Copy and paste the block below into a **new Antigravity conversation with Claude Opus selected** (so all subagents inherit Claude Opus and produce clean, isolated `transcript.jsonl` files with exact `input_tokens`, `cache_read_tokens`, and `output_tokens`). Replace the local paths in `## Paths` if running on a different machine.

---

```markdown
You are orchestrating **Case Study 14** (`benchmarks/14-end-to-end-coding-and-audit-benchmark`): a 3-way end-to-end coding & polyglot audit benchmark comparing **`ce` (`CodeExplorer v2.5.10`)**, **`cbm` (`codebase-memory-mcp v0.13.0`)**, and **`bare` (`ripgrep` + `read_file`)** across 5 tasks (15 subagent runs total).

## Paths (Fill in Your Local Paths)
- `BENCH_DIR`: `/path/to/code-explorer/benchmarks/14-end-to-end-coding-and-audit-benchmark`
- `TWENTY_DIR`: `/path/to/twenty`
- `IMMICH_DIR`: `/path/to/immich`
- `ARGOCD_DIR`: `/path/to/argo-cd`
- `CE_BIN`: `ce`
- `CBM_BIN`: `codebase-memory-mcp`
- `TSGO_CMD`: `npx --prefix <TWENTY_DIR> tsc -p <TWENTY_DIR>/packages/twenty-server/tsconfig.json --incremental false --noEmit` *(or local `tsgo` binary with `--declaration false --incremental false --noEmit`)*

## Strict Execution Protocol
1. **First**, read the 3 agent system prompts (`prompts/agents/ce-agent.md`, `cbm-agent.md`, `bare-agent.md`) and 5 task prompts (`prompts/tasks/t1..t5.md`) from `BENCH_DIR`.
2. **Define 3 clean subagents** (`define_subagent` with `EnableWriteTools: true`, `EnableMCPTools: false`, `EnableSubagentTools: false`) — one per arm (`bench14_ce`, `bench14_cbm`, `bench14_bare`). Always invoke with `Model: "inherit"` so every subagent runs on the exact same model (Claude Opus).
3. **Never give a subagent any file path outside its target repo, any ground-truth hint, or any keywords beyond the verbatim task prompt.** Substitute `<REPO_DIR>`, `<CE_BIN>`, `<CBM_BIN>`, `<CBM_PROJECT>` (`bench14_twenty`, `bench14_immich`, `bench14_argocd`), and `<TSGO_CMD>` cleanly before invoking each subagent.
4. **Track A (`t1`, `t2`, `t3` on `TWENTY_DIR`) — MUST run strictly ONE AT A TIME** (because all 9 coding runs edit `TWENTY_DIR`):
   - Before each run, ensure `TWENTY_DIR` is clean (`git status --short -- packages` empty).
   - Launch ONE subagent for `(task, arm)` (e.g. `t1-ce`), wait for it to finish, note its `conversationId`.
   - Immediately grade and reset:
     `node "<BENCH_DIR>/scripts/grade_coding_task.mjs" --repo "<TWENTY_DIR>" --feature <1|2|3> --arm <ce|cbm|bare> --label <tN-arm> --conv <conversationId> --ce-bin "<CE_BIN>" --reset`
   - Repeat for all 9 Track A combinations: `t1-bare`, `t1-cbm`, `t1-ce`, `t2-bare`, `t2-cbm`, `t2-ce`, `t3-bare`, `t3-cbm`, `t3-ce`.
5. **Track B (`t4` on `IMMICH_DIR`, `t5` on `ARGOCD_DIR`) — Read-only (can run in parallel batches of 3 arms per task!):**
   - Launch `t4-bare`, `t4-cbm`, `t4-ce` in parallel on `IMMICH_DIR`, save each subagent's JSON reply to a temp file, and grade each via:
     `python "<BENCH_DIR>/scripts/grade_audit_task.py" --task t4 --arm <arm> --repo "<IMMICH_DIR>" --output-file <tmp.json> --conv <conversationId> --label t4-<arm>`
   - Launch `t5-bare`, `t5-cbm`, `t5-ce` in parallel on `ARGOCD_DIR`, save each JSON reply, and grade via `grade_audit_task.py --task t5 ...`.
6. **Final aggregation:**
   Run `python "<BENCH_DIR>/scripts/analyze_suite.py" --results-dir "<BENCH_DIR>/results"` and present the complete Markdown tables (including cache-adjusted `$`, uncached vs cache-read tokens, output tokens, Jest specs, SIG gates, and audit F1/decoy hits).
```
