# Case Study 11: `CodeExplorer` vs `code-review-graph`

Head-to-head local benchmark comparing **CodeExplorer `v2.5.0`** (native Rust release binary) against **[`code-review-graph` `v2.4.0.1`](https://github.com/tirth8205/code-review-graph)** (Python 3.12.14 via `uv`) on the same Windows workstation and pinned commits.

The corpus combines three repositories from `code-review-graph`'s own README (`flask`, `gin`, `fastapi`) plus two larger real-world repositories (`ollama`, `laravel`) to measure how both engines scale from small libraries to multi-hundred-thousand-LOC codebases.

---

## 1. Cold Full Build Time

Commands: `ce scan . --init --clear --progress quiet` vs `code-review-graph build -q`.

| Repo | Commit | `ce 2.5.0` (Rust) | `crg 2.4.0.1` (Python) | Speedup |
| :--- | :--- | ---: | ---: | ---: |
| `pallets/flask` | `49943b5` | **0.33 s** | 6.78 s | **20.3×** |
| `gin-gonic/gin` | `fb80bbd` | **0.21 s** | 4.56 s | **22.0×** |
| `fastapi/fastapi` | `a667b69` | **0.72 s** | 40.44 s | **56.5×** |
| `ollama/ollama` | `660a5de` | **4.29 s** | 80.15 s | **18.7×** |
| `laravel/framework` | `82955e4` | **3.88 s** | 266.65 s (4m 27s) | **68.8×** |

---

## 2. Incremental Update (2-File Source Edit)

Appended a comment line to two source files per repository, then ran `ce scan . --progress quiet` vs `code-review-graph update -q`.

| Repo | `ce 2.5.0` | `crg 2.4.0.1` | Speedup |
| :--- | ---: | ---: | ---: |
| `pallets/flask` | **0.13 s** | 5.18 s | **39.2×** |
| `gin-gonic/gin` | **0.17 s** | 3.48 s | **20.3×** |
| `fastapi/fastapi` | **0.35 s** | 29.95 s | **86.2×** |
| `ollama/ollama` | **4.36 s** | 17.51 s | **4.0×** |
| `laravel/framework` | **0.66 s** | 142.54 s (2m 23s) | **216.1×** |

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

| Repo | `ce` Nodes / Edges | `ce` DB Size | `crg` Nodes / Edges | `crg` DB Size | Footprint Ratio |
| :--- | ---: | ---: | ---: | ---: | ---: |
| `flask` | 4,313 / 10,284 | **2.36 MB** | 1,978 / 8,860 | 15.85 MB | **6.7× smaller** |
| `gin` | 3,800 / 9,802 | **2.26 MB** | 1,961 / 18,691 | 28.09 MB | **12.4× smaller** |
| `fastapi` | 19,214 / 50,681 | **12.18 MB** | 13,172 / 56,875 | 116.69 MB | **9.6× smaller** |
| `ollama` | 113,333 / 308,299 | **60.87 MB** | 26,574 / 294,946 | 494.77 MB | **8.1× smaller** |
| `laravel` | 85,319 / 257,254 | **62.95 MB** | 46,087 / 419,953 | 857.79 MB | **13.6× smaller** |

- **`code-review-graph`** indexes 6–7 code-level node kinds (`File`, `Class`, `Function`, `Test`, `YamlPath`, `JsonPath`, `DocSection`).
- **`CodeExplorer`** indexes 22–37 node kinds across all 5 architectural layers (projects/packages, HTTP/gRPC endpoints, SQL tables & lineage, topics/queues, external/cloud services, CI/CD, and L5 cluster snapshots) while keeping SQLite files **6.7× to 13.6× smaller**.

---

## Methodology & Fairness Notes
1. Both tools ran with their default full-build settings (`ce scan . --init --clear` vs `code-review-graph build -q`). `crg build` includes its default postprocessing (flows, FTS, communities); `ce scan` includes its default 5-layer UAST parsing, cross-file symbol & argument propagation, SQL/HTTP/Topic/Service inference, L5 cluster snapshot, and trigram FTS index.
2. `crg`'s ~315–380 ms floor on CLI queries reflects Python interpreter and dependency import startup; over long-lived MCP stdio sessions, per-call latency is lower for both tools.
3. On `ollama`, editing `server/routes.go` and `cmd/cmd.go` triggered cross-file L3/L5 re-resolution in `ce` (`4.36 s`), which remained **4.0× faster** than `crg update` (`17.51 s`).
