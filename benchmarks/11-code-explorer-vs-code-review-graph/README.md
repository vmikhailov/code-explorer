# Case Study 11: `CodeExplorer` vs `code-review-graph`

Head-to-head local benchmark comparing **CodeExplorer `v2.5.10`** (native Rust release binary) against **[`code-review-graph` `v2.4.0.1`](https://github.com/tirth8205/code-review-graph)** (Python 3.12.14 via `uv`) on the same Windows workstation and pinned commits.

The corpus combines three repositories from `code-review-graph`'s own README (`flask`, `gin`, `fastapi`), two mid-to-large repositories (`ollama`, `laravel`), plus the large monorepos (`immich`, `twenty`) and 7-language compiler/runtime call-graph oracle from [Case Study 13](../13-eight-engine-and-7lang-oracle/README.md).

---

## 1. Cold Full Build Time

Commands: `ce scan . --init --clear --progress quiet` vs `code-review-graph build --repo .`.

| Repo | Commit | `ce v2.5.10` Full (Lite ref) | `crg 2.4.0.1` (Python) | Speedup (Full) |
| :--- | :--- | ---: | ---: | ---: |
| `pallets/flask` | `49943b5` | **0.15 s** *(0.12 s)* | 6.78 s | **45.2×** |
| `gin-gonic/gin` | `fb80bbd` | **0.20 s** *(0.17 s)* | 4.56 s | **22.8×** |
| `fastapi/fastapi` | `a667b69` | **0.70 s** *(0.59 s)* | 40.44 s | **57.8×** |
| `ollama/ollama` | `660a5de` | **3.99 s** *(2.48 s)* | 80.15 s | **20.1×** |
| `laravel/framework` | `82955e4` | **3.83 s** *(2.92 s)* | 266.65 s (4m 27s) | **69.6×** |
| `immich-app/immich` | `2153d22` | **3.70 s** *(2.04 s)* | 80.88 s | **21.9×** |
| `twentyhq/twenty` | `12e8fae4` | **32.33 s** *(15.83 s)* | 819.23 s (13m 39s) | **25.3×** |

---

## 2. Incremental Update (2-File Source Edit)

Modified two source files per repository (structural edits on `laravel`, `immich`, and `twenty`), then ran `ce scan . --progress quiet` vs `code-review-graph update --repo .`.

| Repo | `ce v2.5.10` Full (Lite ref) | `crg 2.4.0.1` | Speedup (Full) |
| :--- | ---: | ---: | ---: |
| `pallets/flask` | **0.14 s** *(0.10 s)* | 5.18 s | **37.0×** |
| `gin-gonic/gin` | **0.19 s** *(0.13 s)* | 3.48 s | **18.3×** |
| `fastapi/fastapi` | **0.33 s** *(0.25 s)* | 29.95 s | **90.8×** |
| `ollama/ollama` | **4.09 s** *(0.40 s)* | 17.51 s | **4.3×** *(43.8× Lite)* |
| `laravel/framework` | **0.57 s** *(0.48 s)* | 142.54 s (2m 23s) | **250.1×** |
| `immich-app/immich` | **1.53 s** *(0.46 s)* | 12.12 s | **7.9×** |
| `twentyhq/twenty` | **5.36 s** *(1.51 s)* | 88.37 s | **16.5×** |

---

## 3. Cold CLI Query Latency (`search` & `callers`)

Commands: `ce find <symbol> -f json` vs `code-review-graph search <symbol>`, and `ce callers <symbol> -f json` vs `code-review-graph query callers_of <symbol>`.

| Repo | Symbol | Search: `ce` | Search: `crg` | Callers: `ce` | Callers: `crg` |
| :--- | :--- | ---: | ---: | ---: | ---: |
| `flask` | `route` | **30.8 ms** | 349.6 ms (11.4×) | **45.7 ms** | 330.2 ms (7.2×) |
| `gin` | `ServeHTTP` | **33.0 ms** | 336.2 ms (10.2×) | **30.5 ms** | 317.5 ms (10.4×) |
| `fastapi` | `include_router` | **29.2 ms** | 379.1 ms (13.0×) | **40.3 ms** | 314.4 ms (7.8×) |
| `ollama` | `GenerateHandler` | **31.7 ms** | 347.4 ms (11.0×) | **39.7 ms** | 782.9 ms (19.7×) |
| `laravel` | `resolve` | **71.1 ms** | 372.1 ms (5.2×) | **28.3 ms** | 345.4 ms (12.2×) |

---

## 4. Graph Richness & SQLite Footprint

| Repo | `ce v2.5.10` Nodes / Edges | `ce` DB Size | `crg` Nodes / Edges | `crg` DB Size | Footprint Ratio |
| :--- | ---: | ---: | ---: | ---: | ---: |
| `flask` | 4,325 / 10,700 | **2.4 MB** | 1,978 / 8,860 | 15.9 MB | **6.6× smaller** |
| `gin` | 4,182 / 12,247 | **2.7 MB** | 1,961 / 18,691 | 28.1 MB | **10.4× smaller** |
| `fastapi` | 19,205 / 52,566 | **12.4 MB** | 13,172 / 56,875 | 116.7 MB | **9.4× smaller** |
| `ollama` | 116,839 / 335,347 | **63.8 MB** | 26,574 / 294,946 | 494.8 MB | **7.8× smaller** |
| `laravel` | 84,214 / 251,833 | **61.4 MB** | 46,087 / 419,953 | 857.8 MB | **14.0× smaller** |
| `immich` | 93,426 / 312,112 | **65.5 MB** | 29,129 / 213,070 | 268.9 MB | **4.1× smaller** |
| `twenty` | 583,355 / 1,680,602 | **446.6 MB** | 188,243 / 1,389,145 | 2.60 GB | **6.0× smaller** |

- **`code-review-graph`** indexes 6–7 code-level node kinds (`File`, `Class`, `Function`, `Test`, `YamlPath`, `JsonPath`, `DocSection`), while keeping peak RAM lean (`1,262 MB` on `twenty`, `244 MB` on `immich`).
- **`CodeExplorer`** indexes 22–47 node kinds across all 5 architectural layers (projects/packages, HTTP/gRPC endpoints, SQL tables & lineage, topics/queues, external/cloud services, CI/CD, and L5 cluster snapshots) while keeping SQLite files **4.1× to 14.0× smaller**.

---

## 5. Call-Graph Accuracy (7-Language Compiler Oracle, `Case 13`)

Across the 7 independent compiler/runtime oracles (**4,390 direct calls** / **7,575 valid precision calls** in [Case Study 13](../13-eight-engine-and-7lang-oracle/README.md)):
- **`CodeExplorer v2.5.10` (Full & Lite):** **93.8% Macro F1** (`92.6%` Micro Recall, `93.5%` Micro Precision, `317` FP)
- **`code-review-graph v2.4.0.1`:** **66.5% Macro F1** (`61.8%` Micro Recall, `78.4%` Micro Precision, `803` FP; strongest on Go precision at `96.7%`, weakest on Kotlin `37.8%` and C# `52.7%`)
- On the 130-item common L1–L3 checklist (`twenty` + `immich`), `ce` scores **122/130 (`93.8%`)** vs `53/130` (`40.8%`) for `crg` (`32/32` tie on `C6` calls, `21/40` on inheritance, `0/40` routes, `0/18` outbound HTTP).

---

## Methodology & Fairness Notes
1. Both tools ran with their default full-build settings (`ce scan . --init --clear` vs `code-review-graph build --repo .`). `crg build` includes its default postprocessing (flows, FTS, communities); `ce scan` includes its default 5-layer UAST parsing, cross-file symbol & argument propagation, SQL/HTTP/Topic/Service inference, L5 cluster snapshot, and trigram FTS index.
2. `crg`'s ~315–380 ms floor on CLI queries reflects Python interpreter and dependency import startup; on `twenty` stdio MCP cold init + 1st query takes `5,979 ms` (`124.4 MB` RSS) vs `15.5–27.4 ms` (`8.1–12.5 MB` RSS) in `ce`.
3. On `ollama`, editing `server/routes.go` and `cmd/cmd.go` triggered cross-file L3/L5 re-resolution in `ce` (`4.09 s`), which remained **4.3× faster** than `crg update` (`17.51 s`), or **43.8× faster** in L1–L3 parity mode (`0.40 s`).
