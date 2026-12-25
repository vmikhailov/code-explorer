#!/usr/bin/env python3
"""
Deterministic Grader for Track B Polyglot Audit Tasks (Task 4: immich, Task 5: argo-cd).

Grades the agent's strict JSON output against source-verified ground truth (Precision,
Recall, F1, exact decoy rejection on Go receiver collisions), plus extracts exact API
token counts & prompt-cache USD cost from Antigravity transcript.jsonl.

Usage:
  python scripts/grade_audit_task.py \
    --task t4 --arm ce --repo /path/to/immich \
    --output-file /path/to/agent_out.json --conv <conversation-id> --label t4-ce
"""
from __future__ import annotations

import argparse
import json
import os
import re
import sys
from datetime import datetime
from pathlib import Path

BENCH_ROOT = Path(__file__).resolve().parent.parent
GT_DIR = BENCH_ROOT / "groundtruth"
APPDATA_BRAIN_DIR = Path.home() / ".gemini" / "antigravity" / "brain"


def norm_path(p: str) -> str:
    s = (p or "").replace("\\", "/").strip()
    s = re.sub(r"^\./", "", s)
    # Strip any absolute prefix before known roots
    for marker in ("/server/src/", "/applicationset/", "/cmd/", "/controller/", "/hack/", "/pkg/", "/server/", "/util/"):
        idx = s.lower().find(marker)
        if idx > 0:
            s = s[idx + 1:]
            break
    return s.lower()


def norm_name(n: str) -> str:
    s = (n or "").strip()
    if s.endswith("()"):
        s = s[:-2]
    if "." in s:
        s = s.rsplit(".", 1)[-1]
    return s.lower()


def extract_json_block(raw: str) -> dict:
    raw = raw.strip()
    m = re.search(r"```(?:json)?\s*(\{.*\})\s*```", raw, re.S)
    if m:
        return json.loads(m.group(1))
    start = raw.find("{")
    end = raw.rfind("}")
    if start != -1 and end > start:
        return json.loads(raw[start : end + 1])
    raise ValueError("No JSON object found in agent output")


def score_sets(pred: set, gt: set) -> dict:
    tp = len(pred & gt)
    fp = sorted(pred - gt)
    fn = sorted(gt - pred)
    rec = round((tp / len(gt) * 100.0), 1) if gt else 100.0
    prec = round((tp / len(pred) * 100.0), 1) if pred else 0.0
    f1 = round((2 * prec * rec / (prec + rec)), 1) if (prec + rec) > 0 else 0.0
    return {
        "gt": len(gt),
        "pred": len(pred),
        "tp": tp,
        "fp_count": len(fp),
        "fn_count": len(fn),
        "recall_pct": rec,
        "precision_pct": prec,
        "f1_pct": f1,
        "fp_sample": [list(x) if isinstance(x, tuple) else x for x in fp[:10]],
        "fn_sample": [list(x) if isinstance(x, tuple) else x for x in fn[:10]],
    }


def grade_t4(pred: dict, gt: dict) -> dict:
    sections = {}
    for tbl in ("asset", "asset_file"):
        gt_s = {norm_path(x) for x in gt["sql_writers"][tbl]}
        pr_s = {norm_path(x) for x in (pred.get("sql_writers") or {}).get(tbl, [])}
        sections[f"sql_writers.{tbl}"] = score_sets(pr_s, gt_s)

    gt_ml = {(norm_path(x["file"]), norm_name(x["method"]), "/" + x["route"].strip("/").lower()) for x in gt["ml_outbound_http"]}
    pr_ml = {(norm_path(x.get("file", "")), norm_name(x.get("method", "")), "/" + str(x.get("route", "")).strip("/").lower()) for x in (pred.get("ml_outbound_http") or [])}
    sections["ml_outbound_http"] = score_sets(pr_ml, gt_ml)

    for job in ("FileDelete", "AssetDelete"):
        gt_p = {norm_path(x) for x in gt["async_jobs"][job]["producers"]}
        pr_p = {norm_path(x) for x in ((pred.get("async_jobs") or {}).get(job) or {}).get("producers", [])}
        sections[f"async_jobs.{job}.producers"] = score_sets(pr_p, gt_p)

        gt_c = {(norm_path(x["file"]), norm_name(x["method"])) for x in gt["async_jobs"][job]["consumers"]}
        pr_c = {(norm_path(x.get("file", "")), norm_name(x.get("method", ""))) for x in ((pred.get("async_jobs") or {}).get(job) or {}).get("consumers", [])}
        sections[f"async_jobs.{job}.consumers"] = score_sets(pr_c, gt_c)

    return aggregate_sections(sections)


def grade_t5(pred: dict, gt: dict) -> dict:
    sections = {}
    for key in ("get_settings_callers", "get_repository_callers", "list_repositories_callers"):
        gt_s = {(norm_path(x["file"]), norm_name(x["function"])) for x in gt[key]}
        pr_s = {(norm_path(x.get("file", "")), norm_name(x.get("function", ""))) for x in (pred.get(key) or [])}
        sections[key] = score_sets(pr_s, gt_s)

    gt_impl = {(norm_path(x["file"]), norm_name(x["type"])) for x in gt["argodb_implementations"]}
    pr_impl = {(norm_path(x.get("file", "")), norm_name(x.get("type", ""))) for x in (pred.get("argodb_implementations") or [])}
    sections["argodb_implementations"] = score_sets(pr_impl, gt_impl)

    decoys = {norm_path(x) for x in gt.get("known_decoys", [])}
    pred_files = set()
    for key in ("get_repository_callers", "list_repositories_callers"):
        for x in pred.get(key) or []:
            pred_files.add(norm_path(x.get("file", "")))
    hit_decoys = sorted(pred_files & decoys)

    res = aggregate_sections(sections)
    res["decoy_hits"] = hit_decoys
    res["decoys_clean"] = len(hit_decoys) == 0
    return res


def aggregate_sections(sections: dict) -> dict:
    tot_gt = sum(s["gt"] for s in sections.values())
    tot_pred = sum(s["pred"] for s in sections.values())
    tot_tp = sum(s["tp"] for s in sections.values())
    tot_fp = sum(s["fp_count"] for s in sections.values())
    rec = round((tot_tp / tot_gt * 100.0), 1) if tot_gt else 100.0
    prec = round((tot_tp / tot_pred * 100.0), 1) if tot_pred else 0.0
    f1 = round((2 * prec * rec / (prec + rec)), 1) if (prec + rec) > 0 else 0.0
    return {
        "micro_gt": tot_gt,
        "micro_pred": tot_pred,
        "micro_tp": tot_tp,
        "micro_fp": tot_fp,
        "micro_recall_pct": rec,
        "micro_precision_pct": prec,
        "micro_f1_pct": f1,
        "sections": sections,
    }


def extract_telemetry(conv_id: str, repo_dir: str, arm: str, price_in: float, price_cache: float, price_out: float) -> dict | None:
    if not conv_id:
        return None
    full_p = APPDATA_BRAIN_DIR / conv_id / ".system_generated" / "logs" / "transcript_full.jsonl"
    comp_p = APPDATA_BRAIN_DIR / conv_id / ".system_generated" / "logs" / "transcript.jsonl"
    log_p = full_p if full_p.exists() else comp_p
    if not log_p.exists():
        return {"error": f"Transcript not found for {conv_id}"}

    repo_norm = repo_dir.replace("\\", "/").lower().rstrip("/") + "/"
    first_ts = last_ts = None
    turns = calls = uncached = cached = out_tok = 0
    tool_bd: dict[str, int] = {}
    purity_issues: list[str] = []

    for line in log_p.read_text(encoding="utf-8").splitlines():
        if not line.strip():
            continue
        s = json.loads(line)
        if s.get("created_at"):
            try:
                ts = datetime.fromisoformat(s["created_at"].replace("Z", "+00:00")).timestamp()
                first_ts = ts if first_ts is None else min(first_ts, ts)
                last_ts = ts if last_ts is None else max(last_ts, ts)
            except Exception:
                pass
        if s.get("type") == "PLANNER_RESPONSE":
            turns += 1
            uncached += int(s.get("input_tokens") or 0)
            cached += int(s.get("cache_read_tokens") or 0)
            out_tok += int(s.get("output_tokens") or 0)
            for tc in s.get("tool_calls") or []:
                calls += 1
                name = tc.get("name") or "unknown"
                tool_bd[name] = tool_bd.get(name, 0) + 1
                args = tc.get("args") or {}
                if name in ("read_file", "edit_file", "write_file"):
                    p = str(args.get("Path", "")).replace("\\", "/").lower()
                    if (repo_norm != "/" and not p.startswith(repo_norm)) or "/.ce/" in p or "/.codeexplorer/" in p:
                        purity_issues.push if False else purity_issues.append(f"Step {s.get('step_index')}: unauthorized {name} '{args.get('Path')}'")
                if name == "run_command":
                    cmd = str(args.get("CommandLine", "")).lower()
                    if arm == "bare" and ("ce.exe" in cmd or "codebase-memory-mcp" in cmd or re.search(r"\bce\s+(scan|context|query|gate|lineage|callers)\b", cmd)):
                        purity_issues.append(f"Step {s.get('step_index')}: bare arm invoked graph CLI")
                    if arm == "cbm" and ("ce.exe" in cmd or re.search(r"\bce\s+(scan|context|query|gate|lineage|callers)\b", cmd)):
                        purity_issues.append(f"Step {s.get('step_index')}: cbm arm invoked ce CLI")
                    if arm == "ce" and "codebase-memory-mcp" in cmd:
                        purity_issues.append(f"Step {s.get('step_index')}: ce arm invoked cbm CLI")

    cost_with_cache = (uncached / 1e6) * price_in + (cached / 1e6) * price_cache + (out_tok / 1e6) * price_out
    cost_no_cache = ((uncached + cached) / 1e6) * price_in + (out_tok / 1e6) * price_out
    tot_in = uncached + cached
    return {
        "conversation_id": conv_id,
        "wall_clock_seconds": round(last_ts - first_ts, 1) if first_ts and last_ts else 0.0,
        "llm_turns": turns,
        "total_tool_calls": calls,
        "tool_breakdown": tool_bd,
        "api_uncached_input_tokens": uncached,
        "api_cache_read_tokens": cached,
        "api_total_input_tokens": tot_in,
        "api_output_tokens": out_tok,
        "cache_hit_ratio_pct": round(cached / tot_in * 100.0, 1) if tot_in else 0.0,
        "pricing_usd_per_mtok": {"inPerM": price_in, "cacheReadPerM": price_cache, "outPerM": price_out},
        "estimated_cost_usd_with_cache": round(cost_with_cache, 4),
        "estimated_cost_usd_no_cache": round(cost_no_cache, 4),
        "purity_passed": len(purity_issues) == 0,
        "purity_issues": purity_issues,
    }


def main():
    ap = argparse.ArgumentParser(description="Grade Track B audit JSON output + telemetry")
    ap.add_argument("--task", required=True, choices=["t4", "t5"])
    ap.add_argument("--arm", required=True, choices=["ce", "bare", "cbm"])
    ap.add_argument("--repo", default="", help="Repo path for purity verification")
    ap.add_argument("--output-file", required=True, help="File containing agent's JSON output")
    ap.add_argument("--conv", default="", help="Antigravity conversation ID for transcript telemetry")
    ap.add_argument("--label", default="", help="Results subfolder label (e.g. t4-ce)")
    ap.add_argument("--out-dir", default=str(BENCH_ROOT / "results"))
    ap.add_argument("--price-in", type=float, default=5.0)
    ap.add_argument("--price-cache", type=float, default=0.5)
    ap.add_argument("--price-out", type=float, default=25.0)
    args = ap.parse_args()

    raw_out = Path(args.output_file).read_text(encoding="utf-8")
    pred = extract_json_block(raw_out)
    gt_file = GT_DIR / ("t4_immich_groundtruth.json" if args.task == "t4" else "t5_argocd_groundtruth.json")
    gt = json.loads(gt_file.read_text(encoding="utf-8"))

    scores = grade_t4(pred, gt) if args.task == "t4" else grade_t5(pred, gt)
    telemetry = extract_telemetry(args.conv, args.repo, args.arm, args.price_in, args.price_cache, args.price_out)

    summary = {
        "track": "B-polyglot-audit",
        "label": args.label or f"{args.task}-{args.arm}",
        "task": args.task,
        "arm": args.arm,
        "scores": scores,
        "telemetry": telemetry,
    }

    if args.label:
        odir = Path(args.out_dir) / args.label
        odir.mkdir(parents=True, exist_ok=True)
        (odir / "scorecard.json").write_text(json.dumps(summary, indent=2), encoding="utf-8")
        (odir / "agent_output.json").write_text(json.dumps(pred, indent=2), encoding="utf-8")

    print(json.dumps(summary, indent=2))


if __name__ == "__main__":
    main()
