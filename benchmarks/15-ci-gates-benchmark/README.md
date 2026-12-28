# Benchmark 15: Single CI Run (Cold Index + 20 Architectural Gates on `twentyhq/twenty`)

Reproducible GitHub Actions (`ubuntu-latest`) and local harness measuring **one complete pull-request CI run** across 8 open-source code-graph engines (+ `CodeExplorer Lite` as an L1–L3 parity reference) on [`twentyhq/twenty @ 12e8fae4`](https://github.com/twentyhq/twenty/tree/12e8fae471865e9dab60c0b0fd59f318505c804e) (2.49M LOC, 24,527 TypeScript files).

## What Each CI Run Measures

1. **Inject 1 realistic PR violation** into `packages/twenty-server/src/engine/core-modules/billing/services/billing-plan.service.ts` (directly importing and calling `assertIssuerIsPublishedOrThrow` from `core-modules/auth/utils/` — violating `SIG-CI-L3-08`).
2. **Phase 1 — Cold Index** on a clean ephemeral workspace (30-minute timeout cap), recording wall-clock time, peak RSS (`/usr/bin/time -v`), and index disk footprint.
3. **Phase 2 — 20 Architectural Boundary Checks**:
   - **10 Common L1–L3 rules (`SIG-CI-L3-01`..`10`)**: cross-module call boundaries expressible on any queryable call-graph database (`CodeExplorer`, `CBM`, `SpannerCG`, `code-review-graph`, `repowise`, `Graphify`, `gortex`).
   - **10 Architectural L4 rules (`SIG-CI-L4-11`..`20`)**: resolver/controller direct DB reads & writes, cross-module ORM/SQL table encapsulation, direct BullMQ queue publishing, outbound HTTP calls, and shared table mutations.
   - For **CodeExplorer**, Phase 2 runs native `ce gate check --format sarif` with committed SHA-256 ratchet baselines (`baselines/`, suppressing 424 pre-existing brownfield violations and failing with `exit 1` on the single net-new PR violation).
   - For **queryable competitors without a native gate engine**, Phase 2 runs a single-pass DIY Python SQLite/JSON evaluator (`run_ci_gates_bench.py`) executing all 10 L1–L3 rules against each engine's generated index and checking whether the injected PR violation is caught.
   - For **ripwire** (flat binary cache, no DB), Phase 2 runs its native `--edit-check` on the modified file.

## Running Locally or in GitHub Actions

```bash
# Run on GitHub Actions (ubuntu-latest, all 8 engines in parallel):
gh workflow run bench-ci-gates.yml --repo vmikhailov/code-explorer

# Run locally for a single engine:
python benchmarks/15-ci-gates-benchmark/run_ci_gates_bench.py \
  --engine ce_full \
  --repo /path/to/twenty \
  --out results/ci_ce_full.json
```
