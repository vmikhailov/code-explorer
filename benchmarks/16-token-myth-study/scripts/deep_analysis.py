"""
Deep forensic analysis across all 256 scorecards + Exp 0.
Generates deep_report.md and deep_metrics.json for article drafting.
"""
from __future__ import annotations

import json
import pathlib
import statistics
from collections import Counter, defaultdict
from typing import Any

STUDY_DIR = pathlib.Path(__file__).resolve().parent.parent
RESULTS_DIR = STUDY_DIR / "results"


def med(vals: list[float]) -> float:
    return statistics.median(vals) if vals else 0.0


def mean(vals: list[float]) -> float:
    return statistics.mean(vals) if vals else 0.0


def main() -> None:
    scs: list[dict[str, Any]] = []
    for p in sorted(RESULTS_DIR.rglob("scorecard.json")):
        scs.append(json.loads(p.read_text(encoding="utf-8")))

    print(f"Total scorecards loaded: {len(scs)}")

    # 1. Global Health & Purity Audit
    statuses = Counter(s["status"] for s in scs)
    purity_ok = sum(1 for s in scs if s.get("sandbox_purity", {}).get("passed"))
    unexp_mcp = sum(s.get("sandbox_purity", {}).get("unexpected_mcp_calls", 0) for s in scs)
    mcp_errs = Counter()
    for s in scs:
        mcp_errs[s["arm"]] += s.get("tools", {}).get("mcp_errors", 0)

    print(f"Statuses: {dict(statuses)}")
    print(f"Sandbox Purity Passed: {purity_ok}/{len(scs)} (unexpected_mcp_calls={unexp_mcp})")
    print(f"MCP tool errors by arm: {dict(mcp_errs)}")

    models = ["claude-sonnet-5-5-medium", "gemini-4-neon-medium"]
    classes = ["C1_local", "C2_discovery", "C3_multihop", "C4_brownfield"]
    arms = ["bare", "graphify", "cbm", "ce"]

    # 2. MCP Adoption Rate & Tool Usage by Model x Class x Arm
    print("\n=== 2. MCP ADOPTION RATE (runs with mcp_calls > 0) & MEDIAN MCP CALLS ===")
    for m in models:
        print(f"\nModel: {m}")
        print(f"{'Class':<15} {'Arm':<10} {'Used%':>7} {'MedMCP':>7} {'AvgMCP':>7} {'MCPErr':>7} {'ReGrepRuns':>11} {'Top MCP Tools'}")
        for cls in classes:
            for arm in ["graphify", "cbm", "ce"]:
                sub = [s for s in scs if s["model"] == m and s["task_class"] == cls and s["arm"] == arm]
                used = sum(1 for s in sub if s["tools"]["mcp_calls_total"] > 0)
                med_mcp = med([s["tools"]["mcp_calls_total"] for s in sub])
                avg_mcp = mean([s["tools"]["mcp_calls_total"] for s in sub])
                errs = sum(s["tools"]["mcp_errors"] for s in sub)
                regrep_runs = sum(1 for s in sub if s["tools"]["grep_calls_after_mcp"] > 0)
                c = Counter()
                for s in sub:
                    for k, v in s["tools"]["mcp_tool_breakdown"].items():
                        c[k.split(":")[-1]] += v
                top = ", ".join(f"{k}:{v}" for k, v in c.most_common(4))
                print(f"{cls:<15} {arm:<10} {used}/{len(sub):<5} {med_mcp:>7.1f} {avg_mcp:>7.1f} {errs:>7} {regrep_runs}/{len(sub):<9} {top}")

    # 3. Phase Token Breakdown & Cache Impact
    print("\n=== 3. PHASE TOKEN BREAKDOWN & PROMPT CACHING ===")
    for m in models:
        print(f"\nModel: {m}")
        print(f"{'Class':<15} {'Arm':<10} {'CacheHit%':>9} {'Disc%':>7} {'Read%':>7} {'EditTest%':>10} {'Naive/Act':>10} {'MedPeakCtx':>11}")
        for cls in classes:
            for arm in arms:
                sub = [s for s in scs if s["model"] == m and s["task_class"] == cls and s["arm"] == arm]
                ch = med([s["tokens"]["cache_hit_ratio"] * 100 for s in sub])
                tot_d = sum(s["phases"]["prompt_tokens"]["discovery"] for s in sub)
                tot_r = sum(s["phases"]["prompt_tokens"]["read"] for s in sub)
                tot_e = sum(s["phases"]["prompt_tokens"]["edit_test"] for s in sub)
                tot_all = max(1, tot_d + tot_r + tot_e)
                ratio = med([s["tokens"]["cost_usd_naive_uncached"] / max(1e-6, s["tokens"]["cost_usd_actual"]) for s in sub])
                peak = int(med([s["tokens"]["peak_context_tokens"] for s in sub]))
                print(f"{cls:<15} {arm:<10} {ch:>8.1f}% {100*tot_d/tot_all:>6.1f}% {100*tot_r/tot_all:>6.1f}% {100*tot_e/tot_all:>9.1f}% {ratio:>9.2f}x {peak:>11,}")

    # 4. Granular Quality Metrics (C2 F1/Recall, C3 Hop Recall, C4 Behavioral vs Arch Violations)
    print("\n=== 4A. C2_discovery GRANULAR RECALL / PRECISION / F1 ===")
    for m in models:
        print(f"\nModel: {m}")
        for arm in arms:
            sub = [s for s in scs if s["model"] == m and s["task_class"] == "C2_discovery" and s["arm"] == arm]
            avg_r = mean([s["grade"]["recall"] * 100 for s in sub])
            avg_p = mean([s["grade"]["precision"] * 100 for s in sub])
            avg_f1 = mean([s["grade"]["f1"] * 100 for s in sub])
            exact = sum(1 for s in sub if s["grade"]["clean_solution"])
            tot_usd = sum(s["tokens"]["cost_usd_actual"] for s in sub)
            print(f"  {arm:<10} Exact={exact}/8  AvgRecall={avg_r:5.1f}%  AvgPrec={avg_p:5.1f}%  AvgF1={avg_f1:5.1f}%  TotalUSD=${tot_usd:.3f}")

    print("\n=== 4B. C3_multihop GRANULAR HOP COMPLETION & COMPILE ===")
    for m in models:
        print(f"\nModel: {m}")
        for arm in arms:
            sub = [s for s in scs if s["model"] == m and s["task_class"] == "C3_multihop" and s["arm"] == arm]
            comp = sum(1 for s in sub if s["grade"]["compile_passed"])
            hops_f = sum(s["grade"]["hops_fixed"] for s in sub)
            hops_t = sum(s["grade"]["hops_total"] for s in sub)
            full = sum(1 for s in sub if s["grade"]["clean_solution"])
            tot_usd = sum(s["tokens"]["cost_usd_actual"] for s in sub)
            print(f"  {arm:<10} Compile={comp}/8  Hops={hops_f}/{hops_t} ({100*hops_f/hops_t:.1f}%)  Clean={full}/8  TotalUSD=${tot_usd:.2f}")

    print("\n=== 4C. C4_brownfield BEHAVIORAL TESTS vs ARCHITECTURAL VIOLATIONS ===")
    for m in models:
        print(f"\nModel: {m}")
        for arm in arms:
            sub = [s for s in scs if s["model"] == m and s["task_class"] == "C4_brownfield" and s["arm"] == arm]
            comp = sum(1 for s in sub if s["grade"]["compile_passed"])
            beh_pass = sum(1 for s in sub if s["grade"]["tests_passed"] == s["grade"]["tests_total"] and s["grade"]["tests_total"] > 0)
            t_pass = sum(s["grade"]["tests_passed"] for s in sub)
            t_tot = sum(s["grade"]["tests_total"] for s in sub)
            zero_viol = sum(1 for s in sub if s["grade"]["net_new_violations"] == 0)
            tot_viol = sum(s["grade"]["net_new_violations"] for s in sub)
            clean = sum(1 for s in sub if s["grade"]["clean_solution"])
            gate_calls = sum(s["tools"]["mcp_tool_breakdown"].get("bench_ce:check_semantic_gates", 0) for s in sub)
            tot_usd = sum(s["tokens"]["cost_usd_actual"] for s in sub)
            eff = f"${tot_usd/clean:.3f}" if clean else "INF"
            print(f"  {arm:<10} Compile={comp}/8  BehPass={beh_pass}/8 ({t_pass}/{t_tot})  ZeroViol={zero_viol}/8 (totViol={tot_viol:2d})  Clean={clean}/8  GateCalls={gate_calls:2d}  TotUSD=${tot_usd:.2f}  EffUSD={eff}")

    # 5. Overall Totals Across All 256 Runs
    print("\n=== 5. GRAND TOTALS BY MODEL x ARM (ALL 32 RUNS EACH) ===")
    for m in models:
        print(f"\nModel: {m}")
        for arm in arms:
            sub = [s for s in scs if s["model"] == m and s["arm"] == arm]
            tot_pt = sum(s["tokens"]["total_prompt_tokens"] for s in sub)
            tot_unc = sum(s["tokens"]["uncached_input_tokens"] for s in sub)
            tot_out = sum(s["tokens"]["output_tokens"] for s in sub)
            tot_usd = sum(s["tokens"]["cost_usd_actual"] for s in sub)
            tot_naive = sum(s["tokens"]["cost_usd_naive_uncached"] for s in sub)
            tot_turns = sum(s["num_turns"] for s in sub)
            clean = sum(1 for s in sub if s["grade"]["clean_solution"])
            eff = tot_usd / clean if clean else 0
            print(f"  {arm:<10} Clean={clean:2d}/32 ({100*clean/32:5.1f}%)  Turns={tot_turns:4d}  PromptTok={tot_pt:11,}  ActualUSD=${tot_usd:6.2f}  NaiveUSD=${tot_naive:6.2f}  EffUSD/Clean=${eff:.3f}")


if __name__ == "__main__":
    main()
