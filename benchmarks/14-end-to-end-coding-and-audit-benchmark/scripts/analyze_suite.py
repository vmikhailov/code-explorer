#!/usr/bin/env python3
"""
Aggregate all Case Study 14 scorecards (5 tasks x 3 arms: ce, bare, cbm)
into clean Markdown tables and results/suite_summary.json.

Usage:
  python scripts/analyze_suite.py --results-dir ./results --price-in 5 --price-cache 0.5 --price-out 25
"""
from __future__ import annotations

import argparse
import json
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
ARMS = ["ce", "cbm", "bare"]
ARM_LABELS = {"ce": "CodeExplorer v2.5.10", "cbm": "CBM v0.13.0", "bare": "Bare Agent (rg)"}
TRACK_A = ["t1", "t2", "t3"]
TRACK_B = ["t4", "t5"]


def recompute_cost(t: dict, pin: float, pcache: float, pout: float) -> tuple[float, float]:
    u = int(t.get("api_uncached_input_tokens") or 0)
    c = int(t.get("api_cache_read_tokens") or 0)
    o = int(t.get("api_output_tokens") or 0)
    with_cache = (u / 1e6) * pin + (c / 1e6) * pcache + (o / 1e6) * pout
    no_cache = ((u + c) / 1e6) * pin + (o / 1e6) * pout
    return with_cache, no_cache


def main():
    ap = argparse.ArgumentParser(description="Aggregate Case Study 14 scorecards")
    ap.add_argument("--results-dir", default=str(ROOT / "results"))
    ap.add_argument("--price-in", type=float, default=5.0, help="Uncached input $/MTok")
    ap.add_argument("--price-cache", type=float, default=0.5, help="Cache read $/MTok")
    ap.add_argument("--price-out", type=float, default=25.0, help="Output $/MTok")
    args = ap.parse_args()

    rdir = Path(args.results_dir).resolve()
    cards: dict[tuple[str, str], dict] = {}
    for p in sorted(rdir.glob("*/scorecard.json")):
        d = json.loads(p.read_text(encoding="utf-8"))
        cards[(d["task"], d["arm"])] = d

    if not cards:
        print(f"No scorecards found under {rdir}")
        return

    print("## Track A: Constructive Brownfield Coding (`twenty`, Tasks 1-3)\n")
    print("| Task | Arm | Compile | Jest Specs | SIG New Viol. | Turns | Reads | Time (s) | Uncached In | Cache Read | Output | Cost (w/ Cache) | Purity |")
    print("| :--- | :--- | :---: | :---: | :---: | :---: | :---: | :---: | :---: | :---: | :---: | :---: | :---: |")
    for task in TRACK_A:
        for arm in ARMS:
            c = cards.get((task, arm))
            if not c:
                continue
            t = c.get("telemetry") or {}
            cost_c, _ = recompute_cost(t, args.price_in, args.price_cache, args.price_out)
            reads = (t.get("tool_breakdown") or {}).get("read_file", 0)
            print(
                f"| {task} | {ARM_LABELS[arm]} | {'PASS' if c['compile_passed'] else 'FAIL'} | "
                f"{c['behavioral_passed']}/{c['behavioral_total']} | {c['new_sig_violations']} | "
                f"{t.get('llm_turns', 0)} | {reads} | {t.get('wall_clock_seconds', 0):.1f} | "
                f"{t.get('api_uncached_input_tokens', 0):,} | {t.get('api_cache_read_tokens', 0):,} | "
                f"{t.get('api_output_tokens', 0):,} | ${cost_c:.3f} | {'OK' if t.get('purity_passed', True) else 'WARN'} |"
            )

    print("\n## Track B: Polyglot Architecture & Go Blast-Radius Audits (Tasks 4-5)\n")
    print("| Task | Arm | Recall | Precision | Micro F1 | Decoys Clean | Turns | Reads | Time (s) | Uncached In | Cache Read | Output | Cost (w/ Cache) | Purity |")
    print("| :--- | :--- | :---: | :---: | :---: | :---: | :---: | :---: | :---: | :---: | :---: | :---: | :---: | :---: |")
    for task in TRACK_B:
        for arm in ARMS:
            c = cards.get((task, arm))
            if not c:
                continue
            sc = c.get("scores") or {}
            t = c.get("telemetry") or {}
            cost_c, _ = recompute_cost(t, args.price_in, args.price_cache, args.price_out)
            reads = (t.get("tool_breakdown") or {}).get("read_file", 0)
            dec = "n/a" if "decoys_clean" not in sc else ("YES" if sc["decoys_clean"] else f"NO ({len(sc.get('decoy_hits', []))})")
            print(
                f"| {task} | {ARM_LABELS[arm]} | {sc.get('micro_recall_pct', 0):.1f}% | "
                f"{sc.get('micro_precision_pct', 0):.1f}% | {sc.get('micro_f1_pct', 0):.1f}% | {dec} | "
                f"{t.get('llm_turns', 0)} | {reads} | {t.get('wall_clock_seconds', 0):.1f} | "
                f"{t.get('api_uncached_input_tokens', 0):,} | {t.get('api_cache_read_tokens', 0):,} | "
                f"{t.get('api_output_tokens', 0):,} | ${cost_c:.3f} | {'OK' if t.get('purity_passed', True) else 'WARN'} |"
            )

    print("\n## Combined 5-Task Totals by Arm\n")
    print("| Arm | Runs | Coding Specs | Audit Mean F1 | Turns | Reads | Time (s) | Uncached In | Cache Read | Total In | Output | Cost (w/ Cache) | Cost (No Cache) |")
    print("| :--- | :---: | :---: | :---: | :---: | :---: | :---: | :---: | :---: | :---: | :---: | :---: | :---: |")
    totals_out = {}
    for arm in ARMS:
        arm_cards = [cards[(t, arm)] for t in TRACK_A + TRACK_B if (t, arm) in cards]
        if not arm_cards:
            continue
        sp_p = sum(c["behavioral_passed"] for c in arm_cards if c["track"] == "A-coding")
        sp_t = sum(c["behavioral_total"] for c in arm_cards if c["track"] == "A-coding")
        aud_f1s = [c["scores"]["micro_f1_pct"] for c in arm_cards if c["track"] == "B-polyglot-audit"]
        mean_f1 = sum(aud_f1s) / len(aud_f1s) if aud_f1s else 0.0
        turns = sum((c.get("telemetry") or {}).get("llm_turns", 0) for c in arm_cards)
        reads = sum(((c.get("telemetry") or {}).get("tool_breakdown") or {}).get("read_file", 0) for c in arm_cards)
        secs = sum((c.get("telemetry") or {}).get("wall_clock_seconds", 0.0) for c in arm_cards)
        unc = sum((c.get("telemetry") or {}).get("api_uncached_input_tokens", 0) for c in arm_cards)
        cac = sum((c.get("telemetry") or {}).get("api_cache_read_tokens", 0) for c in arm_cards)
        out = sum((c.get("telemetry") or {}).get("api_output_tokens", 0) for c in arm_cards)
        cost_c = (unc / 1e6) * args.price_in + (cac / 1e6) * args.price_cache + (out / 1e6) * args.price_out
        cost_nc = ((unc + cac) / 1e6) * args.price_in + (out / 1e6) * args.price_out
        print(
            f"| **{ARM_LABELS[arm]}** | {len(arm_cards)}/5 | {sp_p}/{sp_t} | {mean_f1:.1f}% | "
            f"{turns} | {reads} | {secs:.1f} | {unc:,} | {cac:,} | {unc+cac:,} | {out:,} | "
            f"**${cost_c:.3f}** | ${cost_nc:.3f} |"
        )
        totals_out[arm] = {
            "runs": len(arm_cards),
            "coding_specs_passed": sp_p,
            "coding_specs_total": sp_t,
            "audit_mean_f1_pct": round(mean_f1, 1),
            "turns": turns,
            "file_reads": reads,
            "wall_clock_seconds": round(secs, 1),
            "uncached_input_tokens": unc,
            "cache_read_tokens": cac,
            "total_input_tokens": unc + cac,
            "output_tokens": out,
            "cost_usd_with_cache": round(cost_c, 4),
            "cost_usd_no_cache": round(cost_nc, 4),
        }

    out_path = rdir / "suite_summary.json"
    out_path.write_text(
        json.dumps(
            {
                "pricing_usd_per_mtok": {"in": args.price_in, "cache_read": args.price_cache, "out": args.price_out},
                "totals": totals_out,
                "runs": {f"{k[0]}-{k[1]}": v for k, v in sorted(cards.items())},
            },
            indent=2,
        ),
        encoding="utf-8",
    )
    print(f"\nSaved -> {out_path}")


if __name__ == "__main__":
    main()
