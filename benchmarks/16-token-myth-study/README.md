# Benchmark 16: Code Graphs Don't Save Tokens (351 Agent Runs Across Two Models)

Full article: [Code Graphs Don't Save Tokens: We Measured 351 Agent Runs Across Two Models](https://code-explorer.app/blog/engineering/code-graphs-dont-save-tokens)

Detailed raw report: [FINAL_REPORT.md](./FINAL_REPORT.md) · Study specification: [SPEC.md](./SPEC.md)

## What is included in this directory

- `tasks/catalog.json` — all 16 task definitions across C1 (local edits), C2 (discovery), C3 (multi-hop debugging), and C4 (brownfield features).
- `prompts/` — exact task prompts plus symmetric arm preambles (`arms/` and `arms_no_rg/`).
- `gates/` — all 7 architectural gate YAMLs (`SIG-TWENTY-001` to `SIG-TWENTY-007`) and frozen SHA-256 violation baselines.
- `graders/` — frozen Jest acceptance test specs.
- `scripts/` — isolated sequential runner (`run_study.py`), C2 ground-truth verifier (`verify_c2_gt.py`), scorecard aggregator (`master_analysis.py`), and chart generator (`generate_charts.py`).
- `results/`, `results_no_rg/`, `results_ce26_pilot/`, `results_ce26_pilot_no_rg/` — all 359 per-run `scorecard.json` files, `git diff` artifacts, `exp0_summary.json`, and `master_summary.json`. *(Raw streaming `.ndjson` transcripts and Graphify's 404 MB prebuilt `graph.json` index are omitted from Git for repository size.)*

## Reproduce

```bash
# 1. Measure eager tools/list schema payload and 1-turn agy delta (Exp 0)
python scripts/run_study.py --exp0

# 2. Run the sequential isolated main matrix (resumable, 1 run at a time)
python scripts/run_study.py --model gemini-4-neon-medium --repeats 2
python scripts/run_study.py --model claude-sonnet-5-5-medium --repeats 2

# 3. Run the no-ripgrep ablation across graph arms (Exp 6)
python scripts/run_study.py --ablation no-rg --model gemini-4-neon-medium --repeats 1
python scripts/run_study.py --ablation no-rg --model claude-sonnet-5-5-medium --repeats 1

# 4. Aggregate all scorecards into master_summary.json and regenerate charts
python scripts/master_analysis.py
python scripts/generate_charts.py
```
