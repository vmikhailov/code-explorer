# Case Study 13: Eight-Engine Code Graph Benchmark & 7-Language Compiler Call-Graph Oracle

Complete reproduction kit for **[I Benchmarked 8 Open-Source AI Code Graphs on Large Codebases (Up to 2.5M LOC)](https://code-explorer.app/blog/engineering/benchmarking-ai-code-graphs)**.

This directory publishes:
- **All 6 native compiler / runtime oracle generators** (`oracles/`): Go (`go/types`), TypeScript (`tsc` TypeChecker), Rust (`rustc --emit=mir`), C# (Roslyn `SemanticModel`), Java & Kotlin (`javac` / `kotlinc` `.class` bytecode), and Python (`pytest` under `sys.setprofile` + AST).
- **All 7 frozen ground-truth call graphs** (`groundtruth/*_oracle.json`, **4,390 direct production calls** and **7,575 valid precision calls** across **539 production source files**).
- **The portable evaluator & indexing harness** ([`run_7lang_bench.py`](./run_7lang_bench.py)) that clones the pinned commits, runs any subset of the 7 queryable engines, extracts internal production `CALLS` edges directly from each engine's SQLite/JSON store under identical normalization rules, and computes per-language F1, Macro F1, Micro Recall, Micro Precision, and Micro F1.
- **The stdio MCP cold-start harness** ([`bench_mcp_cold_start.py`](./bench_mcp_cold_start.py)) for Track 4.
- **Raw verified benchmark results** (`results/7lang_precision_recall.json`, `results/7lang_timings.json`).

---

## 1. Quick Start: Reproduce the 7-Language Compiler Oracle

### Using the frozen ground-truth JSONs (zero compiler toolchains needed)

```bash
cd benchmarks/13-eight-engine-and-7lang-oracle

# Clone all 7 pinned repositories and benchmark CodeExplorer Full + Lite:
python run_7lang_bench.py --clone --engines ce,ce_lite

# Add any installed competitors (auto-discovered on PATH or via env vars:
# CE_BIN, CBM_BIN, SPANNERCG_JS / SPANNERCG_BIN, REPOWISE_BIN, CRG_BIN, GRAPHIFY_PY, GORTEX_BIN):
python run_7lang_bench.py --engines ce,ce_lite,cbm,spannercg,repowise,crg,graphify,gortex
```

### Reference Results (`CodeExplorer v2.5.10`)

| Engine | Go | TS | Rust | C# | Java | Kotlin | Python | Macro F1 | Micro R | Micro P | Micro F1 |
| :--- | :---: | :---: | :---: | :---: | :---: | :---: | :---: | :---: | :---: | :---: | :---: |
| **CodeExplorer Full** | **99.0%** | **95.2%** | **85.7%** | **97.0%** | **97.9%** | **87.0%** | **94.7%** | **93.8%** | **92.6%** | **93.5%** | **93.0%** |
| *CodeExplorer Lite (parity ref)* | *99.0%* | *95.2%* | *85.7%* | *97.0%* | *97.9%* | *87.0%* | *94.7%* | *93.8%* | *92.6%* | *93.5%* | *93.0%* |
| **gortex** `v0.64.14` | 89.5% | 83.4% | 70.5% | 68.8% | 84.5% | 63.9% | 85.0% | 77.9% | 82.7% | 73.7% | 77.9% |
| **CBM** `v0.13.0` | 91.5% | 85.4% | 69.0% | 70.9% | 69.6% | 55.0% | 90.0% | 75.9% | 71.0% | 77.7% | 74.2% |
| **repowise** `v0.65.0` | 89.4% | 74.0% | 62.2% | 68.1% | 88.7% | 57.6% | 74.6% | 73.5% | 75.0% | 73.4% | 74.2% |
| **Graphify** `v0.9.130` | 85.1% | 80.8% | 61.1% | 67.2% | 91.0% | 56.2% | 72.1% | 73.4% | 70.4% | 80.7% | 75.2% |
| **SpannerCG** `v0.1.19` | 80.1% | 69.2% | 51.4% | 73.3% | 82.2% | 60.4% | 89.1% | 72.2% | 73.5% | 66.2% | 69.6% |
| **code-review-graph** `v2.4.0.1` | 81.2% | 82.6% | 53.9% | 52.7% | 81.8% | 37.8% | 75.7% | 66.5% | 61.8% | 78.4% | 69.1% |

---

## 2. Regenerating the 7 Compiler & Runtime Oracles from Scratch

Every JSON file in `groundtruth/` was generated directly from native compiler or runtime output on the pinned commits below (zero hand-edited edges):

| Language | Repository & Commit | Oracle Builder | How to Regenerate |
| :--- | :--- | :--- | :--- |
| **Go** | `gin-gonic/gin @ fb80bbd` | `oracles/go_types/` | `cd oracles/go_types && go run . ../../.repos/gin ../../groundtruth/gin_go_oracle.json` |
| **TypeScript** | `honojs/hono @ 4e045df` | `oracles/ts_oracle.mjs` | `node oracles/ts_oracle.mjs .repos/hono tsconfig.json groundtruth/hono_ts_oracle.json` *(requires `typescript` installed)* |
| **Rust** | `serde-rs/json @ fb0e084` | `oracles/rust_mir_oracle.py` | Emit MIR across 3 feature matrices (`cargo rustc --lib -- --emit=mir`, `--features float_roundtrip,raw_value`, `--features arbitrary_precision`), then run `python oracles/rust_mir_oracle.py .repos/serde_json mir_default.mir groundtruth/serde_json_rust_oracle.json mir_rt.mir mir_ap.mir` |
| **C#** | `FluentValidation @ 5903fa6` | `oracles/csharp_roslyn/` | `dotnet run --project oracles/csharp_roslyn -- .repos/fluentvalidation src/FluentValidation groundtruth/fluentvalidation_csharp_oracle.json` |
| **Java** | `google/gson @ e44a74a` | `oracles/jvm_class_oracle.py` | Compile `gson/src/main/java` with `javac 21` into `out_classes/`, then run `python oracles/jvm_class_oracle.py .repos/gson gson/src/main/java out_classes java groundtruth/gson_java_oracle.json` |
| **Kotlin** | `square/kotlinpoet @ 8d0b453` | `oracles/jvm_class_oracle.py` | Compile `:kotlinpoet:compileKotlinJvm` with Gradle, then run `python oracles/jvm_class_oracle.py .repos/kotlinpoet kotlinpoet/src/commonMain/kotlin,kotlinpoet/src/jvmMain/kotlin .repos/kotlinpoet/kotlinpoet/build/classes/kotlin/jvm/main kotlin groundtruth/kotlinpoet_kotlin_oracle.json` |
| **Python** | `pallets/flask @ 49943b5` | `oracles/python_flask_oracle.py` | Install Flask + `pytest` in a venv, then run `python oracles/python_flask_oracle.py .repos/flask groundtruth/flask_python_oracle.json` |

---

## 3. Exact CLI Invocations for All 8 Engines (Tracks 1, 2 & 3)

All eight engines ran sequentially, natively, in local zero-LLM and zero-build (`--scip` omitted) mode:

```bash
# 1. CodeExplorer Full (L1–L5) & CodeExplorer Lite (L1–L3 parity reference)
ce scan . --init --clear --progress quiet
ce scan . --init --clear --max-layer 3 --profile arch --progress quiet

# 2. Red Hat ripwire (v0.7.3)
ripwire . --cache=/tmp/rw.bin --json

# 3. codebase-memory-mcp / CBM (v0.13.0)
codebase-memory-mcp cli index_repository --repo-path . --name bench_repo --mode full

# 4. Google Cloud SpannerCG (v0.1.19, official npm package)
node --liftoff-only "$(which spannercg)" index --force --quiet .

# 5. repowise (v0.65.0, fastest zero-LLM index-only mode)
repowise init . --yes --no-prose --mode fast --no-editor-setup --no-workspace --no-cost-tracking --no-hook --no-distill-hook
repowise update . --working-tree --index-only --no-workspace --no-cost-tracking

# 6. gortex (v0.64.14, isolated daemon + SQLite store)
gortex daemon start --detach --backend-path /tmp/gortex.sqlite --no-progress
gortex track . --wait --wait-timeout 30m --loading-wait 30m --no-progress

# 7. Graphify (v0.9.130, zero-LLM code-only mode)
python -m graphify extract . --code-only --force

# 8. code-review-graph (v2.4.0.1)
code-review-graph build --repo .
code-review-graph update --repo .
```

### Track 4: MCP Cold Start & First-Query Latency

```bash
# CodeExplorer Full MCP cold init + first symbol lookup on twenty:
python bench_mcp_cold_start.py --cwd /path/to/twenty \
  --tool find_symbol --args '{"name":"AuthService"}' \
  -- ce mcp --workspace /path/to/twenty --quiet

# SpannerCG MCP cold init + first symbol lookup on twenty:
python bench_mcp_cold_start.py --cwd /path/to/twenty \
  --tool search_symbols --args '{"query":"AuthService"}' \
  -- node --liftoff-only /path/to/codegraph.js mcp /path/to/twenty
```

---

## 4. Pinned Repository Commits (Tracks 1–4)

| Repository | Commit | Track |
| :--- | :---: | :--- |
| `twentyhq/twenty` | `12e8fae4` | Track 1, 3.2, 3.3, 4 |
| `immich-app/immich` | `2153d22` | Track 1, 3.2, 3.3 |
| `laravel/framework` | `82955e4` | Track 2 |
| `ollama/ollama` | `660a5de` | Track 2 |
| `fastapi/fastapi` | `a667b69` | Track 2 |
| `pallets/flask` | `49943b5` | Track 2 & 3.1 |
| `gin-gonic/gin` | `fb80bbd` | Track 2 & 3.1 |
| `honojs/hono` | `4e045df` | Track 3.1 |
| `serde-rs/json` | `fb0e084` | Track 3.1 |
| `FluentValidation/FluentValidation` | `5903fa6` | Track 3.1 |
| `google/gson` | `e44a74a` | Track 3.1 |
| `square/kotlinpoet` | `8d0b453` | Track 3.1 |
