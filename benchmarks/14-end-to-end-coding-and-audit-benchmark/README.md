# Case Study 14: End-to-End Coding & Polyglot Audit Benchmark (`CodeExplorer v2.5.10` vs `CBM v0.13.0` vs `Bare Agent`)

A clean, leak-free, 3-way end-to-end coding-agent benchmark measuring **real API tokens (`uncached input`, `cache_read`, `output`), cache-adjusted USD cost (`$`), wall-clock time, held-out unit tests, architectural boundary compliance, and polyglot audit Precision/Recall/F1** across **5 tasks and 3 distinct ecosystems**:

| Track & Task | Repository & Commit | Ecosystem | Arm Modes | Deterministic Grader |
| :--- | :--- | :--- | :--- | :--- |
| **Track A — Task 1** (`t1-twenty-api-key-revoke`) | `twentyhq/twenty @ 12e8fae4` (2.49M LOC) | TypeScript / NestJS / TypeORM | `ce`, `cbm`, `bare` | `tsgo --noEmit` + 5 held-out Jest behavioral specs + 4 `SIG-TWENTY` gates |
| **Track A — Task 2** (`t2-twenty-app-delete-public-domains`) | `twentyhq/twenty @ 12e8fae4` (2.49M LOC) | TypeScript / NestJS / TypeORM | `ce`, `cbm`, `bare` | `tsgo --noEmit` + 5 held-out Jest behavioral specs + 4 `SIG-TWENTY` gates |
| **Track A — Task 3** (`t3-twenty-subdomain-collision`) | `twentyhq/twenty @ 12e8fae4` (2.49M LOC) | TypeScript / NestJS / TypeORM | `ce`, `cbm`, `bare` | `tsgo --noEmit` + 5 held-out Jest behavioral specs + 4 `SIG-TWENTY` gates |
| **Track B — Task 4** (`t4-immich-polyglot-impact`) | `immich-app/immich @ 2153d22` (461K LOC) | TS + Python FastAPI + Kysely SQL + BullMQ | `ce`, `cbm`, `bare` | Strict JSON Precision/Recall/F1 vs `groundtruth/t4_immich_groundtruth.json` |
| **Track B — Task 5** (`t5-argocd-go-blast-radius`) | `argoproj/argo-cd @ 58eefc9` (4,803 files) | Go (CBM's #1 strongest language) | `ce`, `cbm`, `bare` | Strict JSON Precision/Recall/F1 + decoy rejection vs `groundtruth/t5_argocd_groundtruth.json` |

---

## Methodological Guarantees

1. **Zero Prompt Leakage & Zero Artificial Rule Cheatsheets:** All three system prompts (`prompts/agents/bare-agent.md`, `ce-agent.md`, `cbm-agent.md`) use only generic unrelated e-commerce examples (`OrderService`, `"order checkout refund"`) and contain zero artificial architectural cheatsheets. All arms operate against unmodified `twentyhq/twenty` (and its actual `CLAUDE.md`); `ce` additionally uses executable architectural gates (`ce gate check` against `.ce/gates/`), reflecting real brownfield production workflows where boundary rules live in executable CI gates rather than prose prompt paragraphs. Zero task keywords, target file names, or implementation hints appear in any agent prompt or task ticket.
2. **Real Native CLIs (Zero Hidden Local Servers):** Every arm runs its standard public CLI (`ce` v2.5.10, `codebase-memory-mcp cli` v0.13.0, or `rg`).
3. **Fairness to `CBM`:** Track B includes `argoproj/argo-cd` (Go) specifically because Go is `CBM`'s strongest language on the 7-language compiler oracle (`91.5%` F1), testing pure L1–L3 call-graph & receiver disambiguation rather than only L4/L5 features.
4. **Prompt-Cache Cost Accounting:** Every scorecard extracts exact per-turn `input_tokens` (uncached), `cache_read_tokens`, and `output_tokens` directly from the agent transcript (zero character-length estimates) and computes both **cache-adjusted USD cost** and **no-cache USD cost**, plus automated sandbox-purity verification.

---

## Quick Start

### 1. Index all 3 repositories for `CodeExplorer` (`v2.5.10`) and `CBM` (`v0.13.0`)

```bash
cd benchmarks/14-end-to-end-coding-and-audit-benchmark

python scripts/setup_workspace.py \
  --twenty /path/to/twenty \
  --immich /path/to/immich \
  --argocd /path/to/argo-cd \
  --ce-bin /path/to/ce \
  --cbm-bin /path/to/codebase-memory-mcp
```

### 2. Execute the 15 benchmark runs (5 tasks × 3 arms)

Open a fresh agent session on your chosen public model (e.g., Claude Opus) and follow [`ORCHESTRATOR_PROMPT.md`](./ORCHESTRATOR_PROMPT.md), which runs each arm in a clean isolated subagent conversation and grades every run immediately afterward.

### 3. Grade individual runs & aggregate the suite

```bash
# Track A coding task (after agent finishes edits on twenty):
node scripts/grade_coding_task.mjs \
  --repo /path/to/twenty --feature 1 --arm ce --label t1-ce \
  --conv <subagent-conversation-id> --ce-bin /path/to/ce --reset

# Track B audit task (after agent outputs strict JSON to a file):
python scripts/grade_audit_task.py \
  --task t4 --arm ce --repo /path/to/immich \
  --output-file /tmp/t4-ce.json --conv <subagent-conversation-id> --label t4-ce

# Aggregate all 15 runs into Markdown tables + results/suite_summary.json:
python scripts/analyze_suite.py --results-dir ./results --price-in 5 --price-cache 0.5 --price-out 25
```
