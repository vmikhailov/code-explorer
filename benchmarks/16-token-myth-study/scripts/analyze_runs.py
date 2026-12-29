"""
Aggregate all Token-Savings Myth Study scorecards into summary.json + Markdown report.
"""
from __future__ import annotations

import json
import pathlib
import statistics
from collections import defaultdict
from typing import Any

STUDY_DIR = pathlib.Path(__file__).resolve().parent.parent
RESULTS_DIR = STUDY_DIR / "results"


def median_safe(vals: list[float]) -> float:
    return round(statistics.median(vals), 4) if vals else 0.0


def main() -> None:
    scorecards: list[dict[str, Any]] = []
    for p in sorted(RESULTS_DIR.rglob("scorecard.json")):
        try:
            scorecards.append(json.loads(p.read_text(encoding="utf-8")))
        except Exception:
            continue

    if not scorecards:
        print("No scorecards found yet in", RESULTS_DIR)
        return

    groups: dict[tuple[str, str, str], list[dict[str, Any]]] = defaultdict(list)
    for sc in scorecards:
        groups[(sc["model"], sc["task_class"], sc["arm"])].append(sc)

    summary_rows = []
    lines = ["# Token-Savings Myth Study — Live Summary", ""]

    models = sorted({sc["model"] for sc in scorecards})
    classes = ["C1_local", "C2_discovery", "C3_multihop", "C4_brownfield"]
    arms = ["bare", "graphify", "cbm", "ce"]

    for model in models:
        lines.append(f"## Model: `{model}`")
        lines.append("")
        for cls in classes:
            present_arms = [a for a in arms if (model, cls, a) in groups]
            if not present_arms:
                continue
            lines.append(f"### {cls}")
            lines.append("")
            lines.append("| Arm | Runs | Clean % | Med Turns | Med Prompt Tok | Med Uncached | Med USD | Eff. USD / Clean | Med Reads | Re-Grep Rate | Med Wall (s) |")
            lines.append("| :--- | :---: | :---: | :---: | :---: | :---: | :---: | :---: | :---: | :---: | :---: |")
            for arm in present_arms:
                scs = groups[(model, cls, arm)]
                n = len(scs)
                clean_cnt = sum(1 for s in scs if s.get("grade", {}).get("clean_solution"))
                total_usd = sum(s["tokens"]["cost_usd_actual"] for s in scs)
                eff_usd = f"${total_usd / clean_cnt:.4f}" if clean_cnt > 0 else "INF"

                row = {
                    "model": model,
                    "class": cls,
                    "arm": arm,
                    "runs": n,
                    "clean_count": clean_cnt,
                    "clean_pct": round(100.0 * clean_cnt / n, 1),
                    "med_turns": median_safe([s["num_turns"] for s in scs]),
                    "med_prompt_tokens": int(median_safe([s["tokens"]["total_prompt_tokens"] for s in scs])),
                    "med_uncached_tokens": int(median_safe([s["tokens"]["uncached_input_tokens"] for s in scs])),
                    "med_usd": median_safe([s["tokens"]["cost_usd_actual"] for s in scs]),
                    "effective_usd_per_clean": round(total_usd / clean_cnt, 5) if clean_cnt > 0 else None,
                    "med_file_reads": median_safe([s["tools"]["file_reads_count"] for s in scs]),
                    "med_re_grep_rate": median_safe([s["tools"]["re_grep_rate"] for s in scs]),
                    "med_wall_s": median_safe([s["wall_clock_seconds"] for s in scs]),
                }
                summary_rows.append(row)
                lines.append(
                    f"| `{arm}` | {n} | {row['clean_pct']}% ({clean_cnt}/{n}) | {row['med_turns']:.1f} | "
                    f"{row['med_prompt_tokens']:,} | {row['med_uncached_tokens']:,} | ${row['med_usd']:.4f} | "
                    f"{eff_usd} | {row['med_file_reads']:.1f} | {row['med_re_grep_rate']*100:.1f}% | {row['med_wall_s']:.1f} |"
                )
            lines.append("")

    (RESULTS_DIR / "summary.json").write_text(json.dumps(summary_rows, indent=2), encoding="utf-8")
    report = "\n".join(lines)
    (RESULTS_DIR / "SUMMARY.md").write_text(report, encoding="utf-8")
    print(report)


if __name__ == "__main__":
    main()
