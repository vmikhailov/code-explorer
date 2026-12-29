"""
Master Analysis Script for Token-Savings Myth Study.
Aggregates:
  1. Exp 0 (MCP Schema Tax — raw tools/list eager vs agy lazy, CE v2.5.10 before vs compact coding profile)
  2. Main Study (256 runs: 2 models x 4 classes x 4 tasks x 4 arms x 2 repeats)
  3. Exp 6 No-Ripgrep Ablation (95 runs: Claude 47/48 + Gemini 48/48 across graphify, cbm, ce)

Backfills grep_calls_total from stream.ndjson if missing in older scorecards so every metric is 100% uniform.
Outputs machine-readable master_summary.json and prints full tables.
"""
from __future__ import annotations

import json
import pathlib
import re
import statistics
from collections import Counter, defaultdict
from typing import Any

STUDY_DIR = pathlib.Path(__file__).resolve().parent.parent
MAIN_DIR = STUDY_DIR / "results"
NORG_DIR = STUDY_DIR / "results_no_rg"
EXP0_PATH = MAIN_DIR / "exp0_schema_tax" / "exp0_summary.json"
OUT_JSON = MAIN_DIR / "master_summary.json"

GREP_CMD_RE = re.compile(r"(?:^|[;&|]\s*)(?:rg|ripgrep|grep|findstr|select-string)\b", re.IGNORECASE)


def med(vals: list[float]) -> float:
    return statistics.median(vals) if vals else 0.0


def mean(vals: list[float]) -> float:
    return statistics.mean(vals) if vals else 0.0


def count_grep_calls_from_stream(stream_path: pathlib.Path) -> int:
    if not stream_path.exists():
        return 0
    steps_by_idx: dict[int, dict[str, Any]] = {}
    for line in stream_path.read_text(encoding="utf-8", errors="replace").splitlines():
        line = line.strip()
        if not line:
            continue
        try:
            ev = json.loads(line)
        except json.JSONDecodeError:
            continue
        if ev.get("type") == "step_update":
            idx = ev.get("step_index")
            if idx is not None:
                steps_by_idx[int(idx)] = ev
    cnt = 0
    for idx in sorted(steps_by_idx):
        st = steps_by_idx[idx]
        tinfo = st.get("tool_info") if isinstance(st.get("tool_info"), dict) else {}
        tname = st.get("tool_name") or tinfo.get("name") or st.get("name") or ""
        targs = tinfo.get("parameters") or st.get("tool_args") or st.get("arguments") or st.get("input") or {}
        if isinstance(targs, str):
            try:
                targs = json.loads(targs)
            except Exception:
                targs = {"raw": targs}
        if tname in ("grep_search", "find_by_name"):
            cnt += 1
        elif tname == "run_command":
            cmd_s = str(targs.get("CommandLine", "") if isinstance(targs, dict) else "").lower()
            if any(k in cmd_s for k in ("rg ", "grep ", "select-string", "findstr")):
                cnt += 1
    return cnt


def load_scorecards(root: pathlib.Path) -> list[dict[str, Any]]:
    scs: list[dict[str, Any]] = []
    for p in sorted(root.rglob("scorecard.json")):
        d = json.loads(p.read_text(encoding="utf-8"))
        if "grep_calls_total" not in d.get("tools", {}):
            d["tools"]["grep_calls_total"] = count_grep_calls_from_stream(p.parent / "stream.ndjson")
        scs.append(d)
    return scs


def summarize_group(sub: list[dict[str, Any]]) -> dict[str, Any]:
    n = len(sub)
    if n == 0:
        return {"n": 0}
    clean = sum(1 for s in sub if s["grade"].get("clean_solution"))
    success = sum(1 for s in sub if s["status"] == "SUCCESS")
    tot_usd = sum(s["tokens"]["cost_usd_actual"] for s in sub)
    tot_naive = sum(s["tokens"]["cost_usd_naive_uncached"] for s in sub)
    tot_tok = sum(s["tokens"]["total_prompt_tokens"] for s in sub)
    tot_out = sum(s["tokens"]["output_tokens"] for s in sub)
    eff_usd = (tot_usd / clean) if clean > 0 else None
    mcp_runs = sum(1 for s in sub if s["tools"]["mcp_calls_total"] > 0)
    mcp_calls = sum(s["tools"]["mcp_calls_total"] for s in sub)
    mcp_errs = sum(s["tools"]["mcp_errors"] for s in sub)
    grep_total = sum(s["tools"].get("grep_calls_total", 0) for s in sub)
    zero_grep = sum(1 for s in sub if s["tools"].get("grep_calls_total", 0) == 0)
    regrep_runs = sum(1 for s in sub if s["tools"].get("grep_calls_after_mcp", 0) > 0)

    tot_d = sum(s["phases"]["prompt_tokens"]["discovery"] for s in sub)
    tot_r = sum(s["phases"]["prompt_tokens"]["read"] for s in sub)
    tot_e = sum(s["phases"]["prompt_tokens"]["edit_test"] for s in sub)
    tot_ph = max(1, tot_d + tot_r + tot_e)

    out: dict[str, Any] = {
        "n": n,
        "success": success,
        "clean": clean,
        "clean_pct": round(100.0 * clean / n, 1),
        "total_usd": round(tot_usd, 4),
        "avg_usd": round(tot_usd / n, 4),
        "med_usd": round(med([s["tokens"]["cost_usd_actual"] for s in sub]), 4),
        "total_naive_usd": round(tot_naive, 4),
        "naive_to_actual_ratio": round(tot_naive / max(1e-6, tot_usd), 2),
        "eff_usd_per_clean": round(eff_usd, 4) if eff_usd is not None else None,
        "avg_prompt_tok": round(tot_tok / n),
        "med_prompt_tok": round(med([s["tokens"]["total_prompt_tokens"] for s in sub])),
        "avg_output_tok": round(tot_out / n),
        "med_cache_hit_pct": round(med([s["tokens"]["cache_hit_ratio"] * 100 for s in sub]), 1),
        "med_turns": round(med([s["num_turns"] for s in sub]), 1),
        "med_wall_sec": round(med([s["wall_clock_seconds"] for s in sub]), 1),
        "med_reads": round(med([s["tools"]["file_reads_count"] for s in sub]), 1),
        "avg_reads": round(mean([s["tools"]["file_reads_count"] for s in sub]), 1),
        "mcp_used_runs": mcp_runs,
        "mcp_calls_total": mcp_calls,
        "avg_mcp_calls": round(mcp_calls / n, 1),
        "mcp_errors": mcp_errs,
        "grep_calls_total": grep_total,
        "zero_grep_runs": zero_grep,
        "regrep_runs": regrep_runs,
        "phase_pct": {
            "discovery": round(100.0 * tot_d / tot_ph, 1),
            "read": round(100.0 * tot_r / tot_ph, 1),
            "edit_test": round(100.0 * tot_e / tot_ph, 1),
        },
    }

    # Class-specific granular metrics
    if all("f1" in s["grade"] for s in sub):
        out["avg_recall_pct"] = round(mean([s["grade"]["recall"] * 100 for s in sub]), 1)
        out["avg_precision_pct"] = round(mean([s["grade"]["precision"] * 100 for s in sub]), 1)
        out["avg_f1_pct"] = round(mean([s["grade"]["f1"] * 100 for s in sub]), 1)
    if all("hops_fixed" in s["grade"] for s in sub):
        hf = sum(s["grade"]["hops_fixed"] for s in sub)
        ht = sum(s["grade"]["hops_total"] for s in sub)
        out["compile_passed"] = sum(1 for s in sub if s["grade"]["compile_passed"])
        out["hops_fixed"] = hf
        out["hops_total"] = ht
        out["hops_pct"] = round(100.0 * hf / max(1, ht), 1)
    if all("net_new_violations" in s["grade"] for s in sub):
        out["compile_passed"] = sum(1 for s in sub if s["grade"]["compile_passed"])
        out["tests_passed"] = sum(s["grade"]["tests_passed"] for s in sub)
        out["tests_total"] = sum(s["grade"]["tests_total"] for s in sub)
        out["beh_all_passed"] = sum(
            1 for s in sub if s["grade"]["tests_passed"] == s["grade"]["tests_total"] and s["grade"]["tests_total"] > 0
        )
        out["zero_violations_runs"] = sum(1 for s in sub if s["grade"]["net_new_violations"] == 0)
        out["total_net_new_violations"] = sum(s["grade"]["net_new_violations"] for s in sub)
    return out


def main() -> None:
    main_scs = load_scorecards(MAIN_DIR)
    norg_scs = load_scorecards(NORG_DIR)
    exp0 = json.loads(EXP0_PATH.read_text(encoding="utf-8")) if EXP0_PATH.exists() else {}

    models = ["claude-sonnet-5-5-medium", "gemini-4-neon-medium"]
    classes = ["C1_local", "C2_discovery", "C3_multihop", "C4_brownfield"]
    arms_main = ["bare", "graphify", "cbm", "ce"]
    arms_norg = ["graphify", "cbm", "ce"]

    summary: dict[str, Any] = {
        "counts": {
            "main_total": len(main_scs),
            "main_purity_passed": sum(1 for s in main_scs if s["sandbox_purity"]["passed"]),
            "norg_total": len(norg_scs),
            "norg_purity_passed": sum(1 for s in norg_scs if s["sandbox_purity"]["passed"]),
        },
        "exp0": exp0,
        "main_by_model_class_arm": {},
        "main_totals_by_model_arm": {},
        "main_combined_by_class_arm": {},
        "main_combined_totals_by_arm": {},
        "norg_by_model_class_arm": {},
        "norg_totals_by_model_arm": {},
    }

    print(f"=== MASTER AUDIT ===")
    print(f"Main: {len(main_scs)} runs (purity {summary['counts']['main_purity_passed']}/{len(main_scs)})")
    print(f"Exp6 No-RG: {len(norg_scs)} runs (purity {summary['counts']['norg_purity_passed']}/{len(norg_scs)})")
    print(f"Main statuses: {dict(Counter(s['status'] for s in main_scs))}")
    print(f"Exp6 statuses: {dict(Counter(s['status'] for s in norg_scs))}")
    print(f"Main MCP errors by arm: { {a: sum(s['tools']['mcp_errors'] for s in main_scs if s['arm']==a) for a in arms_main} }")
    print(f"Exp6 MCP errors by arm: { {a: sum(s['tools']['mcp_errors'] for s in norg_scs if s['arm']==a) for a in arms_norg} }")

    # Main study tables
    for m in models:
        print(f"\n================ MAIN STUDY: {m} ================")
        summary["main_by_model_class_arm"][m] = {}
        for cls in classes:
            print(f"\n  [{cls}]")
            summary["main_by_model_class_arm"][m][cls] = {}
            for arm in arms_main:
                sub = [s for s in main_scs if s["model"] == m and s["task_class"] == cls and s["arm"] == arm]
                st = summarize_group(sub)
                summary["main_by_model_class_arm"][m][cls][arm] = st
                extra = ""
                if "avg_f1_pct" in st:
                    extra = f" Rec={st['avg_recall_pct']}% F1={st['avg_f1_pct']}%"
                elif "hops_pct" in st:
                    extra = f" Hops={st['hops_fixed']}/{st['hops_total']}({st['hops_pct']}%)"
                elif "total_net_new_violations" in st:
                    extra = f" Beh={st['beh_all_passed']}/8 ZeroV={st['zero_violations_runs']}/8 Viols={st['total_net_new_violations']}"
                eff_s = f"${st['eff_usd_per_clean']:.3f}" if st["eff_usd_per_clean"] is not None else "inf"
                print(
                    f"    {arm:8s}: clean={st['clean']}/{st['n']} ({st['clean_pct']:5.1f}%) "
                    f"usd=${st['total_usd']:6.2f} eff={eff_s:>7s} tok={st['avg_prompt_tok']/1e3:6.0f}k "
                    f"reads={st['med_reads']:4.1f} cache={st['med_cache_hit_pct']:4.1f}% "
                    f"mcp={st['mcp_used_runs']}/{st['n']}({st['avg_mcp_calls']:4.1f}) "
                    f"rg={st['grep_calls_total']:3d} re_rg={st['regrep_runs']}/{st['mcp_used_runs']}{extra}"
                )
        print(f"\n  [MODEL TOTAL (32 runs/arm)]")
        summary["main_totals_by_model_arm"][m] = {}
        bare_usd = sum(s["tokens"]["cost_usd_actual"] for s in main_scs if s["model"] == m and s["arm"] == "bare")
        for arm in arms_main:
            sub = [s for s in main_scs if s["model"] == m and s["arm"] == arm]
            st = summarize_group(sub)
            delta = 100.0 * (st["total_usd"] - bare_usd) / bare_usd
            st["usd_delta_vs_bare_pct"] = round(delta, 1)
            summary["main_totals_by_model_arm"][m][arm] = st
            print(
                f"    {arm:8s}: clean={st['clean']:2d}/32 ({st['clean_pct']:5.1f}%) "
                f"usd=${st['total_usd']:6.2f} ({delta:+5.1f}%) naive=${st['total_naive_usd']:6.2f} ({st['naive_to_actual_ratio']:.2f}x) "
                f"eff=${st['eff_usd_per_clean']:.3f} phase=D{st['phase_pct']['discovery']}%/R{st['phase_pct']['read']}%/E{st['phase_pct']['edit_test']}%"
            )

    # Combined main across both models
    print(f"\n================ MAIN STUDY COMBINED (2 MODELS, 64 RUNS/ARM) ================")
    for cls in classes:
        summary["main_combined_by_class_arm"][cls] = {}
        print(f"\n  [{cls} (16 runs/arm)]")
        for arm in arms_main:
            sub = [s for s in main_scs if s["task_class"] == cls and s["arm"] == arm]
            st = summarize_group(sub)
            summary["main_combined_by_class_arm"][cls][arm] = st
            eff_s = f"${st['eff_usd_per_clean']:.3f}" if st["eff_usd_per_clean"] is not None else "inf"
            print(
                f"    {arm:8s}: clean={st['clean']:2d}/16 ({st['clean_pct']:5.1f}%) usd=${st['total_usd']:6.2f} eff={eff_s:>7s}"
            )
    print(f"\n  [GRAND TOTAL (64 runs/arm)]")
    bare_grand = sum(s["tokens"]["cost_usd_actual"] for s in main_scs if s["arm"] == "bare")
    for arm in arms_main:
        sub = [s for s in main_scs if s["arm"] == arm]
        st = summarize_group(sub)
        delta = 100.0 * (st["total_usd"] - bare_grand) / bare_grand
        st["usd_delta_vs_bare_pct"] = round(delta, 1)
        summary["main_combined_totals_by_arm"][arm] = st
        print(
            f"    {arm:8s}: clean={st['clean']:2d}/64 ({st['clean_pct']:5.1f}%) "
            f"usd=${st['total_usd']:6.2f} ({delta:+5.1f}%) eff=${st['eff_usd_per_clean']:.3f}"
        )

    # Exp 6 No-Ripgrep Ablation
    for m in models:
        print(f"\n================ EXP 6 (NO-RIPGREP ABLATION): {m} ================")
        summary["norg_by_model_class_arm"][m] = {}
        for cls in classes:
            print(f"\n  [{cls}]")
            summary["norg_by_model_class_arm"][m][cls] = {}
            for arm in arms_norg:
                sub = [s for s in norg_scs if s["model"] == m and s["task_class"] == cls and s["arm"] == arm]
                st = summarize_group(sub)
                summary["norg_by_model_class_arm"][m][cls][arm] = st
                # Compare with main avg_usd
                main_st = summary["main_by_model_class_arm"][m][cls][arm]
                usd_delta = 100.0 * (st["avg_usd"] - main_st["avg_usd"]) / max(1e-6, main_st["avg_usd"]) if st["n"] else 0.0
                st["avg_usd_delta_vs_main_pct"] = round(usd_delta, 1)
                extra = ""
                if "avg_f1_pct" in st:
                    extra = f" Rec={st['avg_recall_pct']}% F1={st['avg_f1_pct']}%"
                elif "hops_pct" in st:
                    extra = f" Hops={st['hops_fixed']}/{st['hops_total']}({st['hops_pct']}%)"
                elif "total_net_new_violations" in st:
                    extra = f" Beh={st['beh_all_passed']}/{st['n']} ZeroV={st['zero_violations_runs']}/{st['n']} Viols={st['total_net_new_violations']}"
                eff_s = f"${st['eff_usd_per_clean']:.3f}" if st.get("eff_usd_per_clean") is not None else "inf"
                print(
                    f"    {arm:8s}: n={st['n']} clean={st['clean']}/{st['n']} ({st['clean_pct']:5.1f}%) "
                    f"avg_usd=${st['avg_usd']:.3f} ({usd_delta:+5.1f}% vs main) eff={eff_s:>7s} "
                    f"reads={st['med_reads']:4.1f} mcp={st['mcp_used_runs']}/{st['n']}({st['avg_mcp_calls']:4.1f}) "
                    f"0-rg={st['zero_grep_runs']}/{st['n']}(rg={st['grep_calls_total']}){extra}"
                )
        summary["norg_totals_by_model_arm"][m] = {}
        print(f"\n  [EXP 6 MODEL TOTAL]")
        for arm in arms_norg:
            sub = [s for s in norg_scs if s["model"] == m and s["arm"] == arm]
            st = summarize_group(sub)
            summary["norg_totals_by_model_arm"][m][arm] = st
            print(
                f"    {arm:8s}: n={st['n']:2d} clean={st['clean']:2d}/{st['n']} ({st['clean_pct']:5.1f}%) "
                f"usd=${st['total_usd']:6.2f} avg=${st['avg_usd']:.3f} eff=${st['eff_usd_per_clean']:.3f} "
                f"0-rg={st['zero_grep_runs']}/{st['n']}(total_rg={st['grep_calls_total']})"
            )

    OUT_JSON.write_text(json.dumps(summary, indent=2), encoding="utf-8")
    print(f"\nSaved master summary to {OUT_JSON}")


if __name__ == "__main__":
    main()
