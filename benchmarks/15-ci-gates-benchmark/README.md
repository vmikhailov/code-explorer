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

## Verified GitHub Actions `ubuntu-latest` Results (Runs [#52198454640](https://github.com/vmikhailov/code-explorer/actions/runs/52198454640) & [#52207194873](https://github.com/vmikhailov/code-explorer/actions/runs/52207194873))

Every engine ran in parallel on an identical ephemeral `ubuntu-latest` runner (4 vCPU, 16 GB RAM, Linux `ext4`, 30-minute timeout cap). Raw JSON output is stored in [`results/ci-gates-summary.json`](./results/ci-gates-summary.json).

| Engine | Cold Index | Rule Check | Total CI Run | Peak RAM | Disk | Expressible (L1–L3 / L4) | Phantom Cross-Pkg Calls | PR Caught | Ratchet / SARIF |
| :--- | :---: | :---: | :---: | :---: | :---: | :---: | :---: | :---: | :---: |
| *CodeExplorer Lite (parity ref)* | *17.24&nbsp;s* | *0.38&nbsp;s (native)* | *17.63&nbsp;s* | *1,781&nbsp;MB* | *301&nbsp;MB* | *10/10 · 0/10* | *0* | *Yes* | *Yes / Yes* |
| **ripwire** (`v0.7.3`) | **33.65&nbsp;s** | N/A *(edit-check)* | 33.66&nbsp;s<sup>1</sup> | **1,019&nbsp;MB** | **100&nbsp;MB** | 0/10 · 0/10 | &minus; | No | No / No |
| **CodeExplorer Full** (`v2.5.10`) | 36.92&nbsp;s | 1.32&nbsp;s *(native)* | **38.24&nbsp;s** | 2,046&nbsp;MB | 447&nbsp;MB | **10/10 · 10/10** | **0** | **Yes** | **Yes / Yes** |
| **CBM** (`v0.13.0`) | 95.66&nbsp;s | **0.85&nbsp;s** *(DIY)* | 1m&nbsp;37s | &minus;<sup>2</sup> | 802&nbsp;MB | 10/10 · 0/10 *(DIY)* | 676 | Yes | No / No |
| **SpannerCG** (`v0.1.19`) | 2m&nbsp;58s | 1.28&nbsp;s *(DIY)* | 2m&nbsp;59s | 4,068&nbsp;MB | 1.34&nbsp;GB | 10/10 · 0/10 *(DIY)* | 3,360 | Yes | No / No |
| **code-review-graph** | 6m&nbsp;28s | 1.46&nbsp;s *(DIY)* | 6m&nbsp;29s | 1,285&nbsp;MB | 2.79&nbsp;GB | 10/10 · 0/10 *(DIY)* | **0** | Yes | No / No |
| **Graphify** | 11m&nbsp;09s | 3.24&nbsp;s *(DIY)* | 11m&nbsp;12s | 1,776&nbsp;MB | 438&nbsp;MB | 10/10 · 0/10 *(DIY)* | 1 | Yes | No / No |
| **gortex** (`v0.64.15`) | 13m&nbsp;12s<sup>3</sup> | 2.97&nbsp;s *(DIY)* | 13m&nbsp;15s | 4,242&nbsp;MB | 4.01&nbsp;GB | 10/10 · 0/10 *(DIY)* | **0** | Yes | No / No |
| **repowise** | 22m&nbsp;48s | 1.53&nbsp;s *(DIY)* | 22m&nbsp;49s | 4,102&nbsp;MB | 2.08&nbsp;GB | 10/10 · 0/10 *(DIY)* | 1,083 | Yes | No / No |

*(1) ripwire ran its built-in `--edit-check` complexity delta (0.003 s) only and missed the injected PR violation. (2) CBM spawns a detached background worker, so `/usr/bin/time -v` on the CLI wrapper measured only the 16.7 MB client stub. (3) gortex ran in follow-up job [#52207194873](https://github.com/vmikhailov/code-explorer/actions/runs/52207194873) on the same `ubuntu-latest` runner after adding `symbol_ids` dictionary join support for v0.64.15 and daemon `VmHWM` peak RSS capture from `/proc/<pid>/status`.*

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
