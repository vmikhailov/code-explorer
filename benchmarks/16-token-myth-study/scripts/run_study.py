"""
Token-Savings Myth Study — Sequential Isolated Runner
Runs Exp 0 (MCP Schema Tax) and Classes 1-4 strictly sequentially via agy.exe.
Always restores user GEMINI.md and MCP server states in try/finally.
"""
from __future__ import annotations

import argparse
import json
import os
import pathlib
import re
import shutil
import subprocess
import sys
import time
from datetime import datetime, timezone
from typing import Any

STUDY_DIR = pathlib.Path(__file__).resolve().parent.parent
CATALOG_PATH = STUDY_DIR / "tasks" / "catalog.json"
RESULTS_DIR = STUDY_DIR / "results"
INDEXES_DIR = STUDY_DIR / "indexes"

AGY_BIN = r"C:\Users\viach\.gemini\bin\agy.exe"
CE_BIN = r"C:\Work\CodeExplorer\Benchmark\tools\ce-2.5.10-compact\ce.exe"
CBM_BIN = r"C:\Work\CodeExplorer\Benchmark\tools\cbm-0.13.0\codebase-memory-mcp.exe"
GRAPHIFY_MCP_BIN = r"C:\Work\CodeExplorer\Benchmark\tools\graphify-0.9.136-venv\Scripts\graphify-mcp.exe"
CBM_CACHE_DIR = r"C:\Users\viach\.cache\cbm-token-myth"

GEMINI_MD = pathlib.Path(os.environ["USERPROFILE"]) / ".gemini" / "GEMINI.md"
STATE_SUITE_DIR = STUDY_DIR.parent / "state-ownership-suite"

# Published list pricing (USD per 1M tokens) for transparent cost estimation.
# Both cached and naive uncached costs are reported in every scorecard.
MODEL_PRICING_PER_M = {
    "claude-sonnet-5-5-medium": {"input": 3.00, "cache_read": 0.30, "output": 15.00},
    "claude-sonnet-5-5-high": {"input": 3.00, "cache_read": 0.30, "output": 15.00},
    "gemini-4-neon-medium": {"input": 2.50, "cache_read": 0.25, "output": 15.00},
    "gemini-4-neon-high": {"input": 2.50, "cache_read": 0.25, "output": 15.00},
}

ARM_MCP_NAMES = {
    "bare": None,
    "graphify": "bench_graphify",
    "cbm": "bench_cbm",
    "ce": "bench_ce",
}


def run_cmd(cmd: list[str], cwd: str | None = None, env: dict[str, str] | None = None, timeout: int | None = None) -> subprocess.CompletedProcess:
    return subprocess.run(
        cmd,
        cwd=cwd,
        env=env,
        capture_output=True,
        text=True,
        encoding="utf-8",
        errors="replace",
        timeout=timeout,
    )


def get_mcp_list() -> list[dict[str, str]]:
    r = run_cmd([AGY_BIN, "mcp", "list"])
    servers = []
    for line in r.stdout.splitlines():
        line = line.strip()
        if not line or line.startswith("NAME"):
            continue
        parts = line.split(None, 3)
        if len(parts) >= 3:
            servers.append({"name": parts[0], "type": parts[1], "status": parts[2], "cmd": parts[3] if len(parts) > 3 else ""})
    return servers


def graphify_index_path(repo_path: str | None) -> str | None:
    if not repo_path:
        return None
    repo_name = pathlib.Path(repo_path).name
    ext = INDEXES_DIR / f"{repo_name}-graph.json"
    if ext.exists():
        return str(ext)
    return str(pathlib.Path(repo_path) / "graphify-out" / "graph.json")


def ensure_bench_mcps_registered(repo_path: str | None = None) -> None:
    """Register/update the 3 benchmark-pinned MCP servers with isolated names."""
    os.makedirs(CBM_CACHE_DIR, exist_ok=True)
    # 1. bench_ce (explicit --workspace ensures immediate ready state regardless of MCP host cwd)
    if repo_path:
        run_cmd([AGY_BIN, "mcp", "add", "bench_ce", "--", CE_BIN, "mcp", "-q", "--workspace", repo_path])
    else:
        run_cmd([AGY_BIN, "mcp", "add", "bench_ce", "--", CE_BIN, "mcp", "-q"])
    # 2. bench_cbm
    run_cmd([AGY_BIN, "mcp", "add", "--env", f"CBM_CACHE_DIR={CBM_CACHE_DIR}", "bench_cbm", "--", CBM_BIN])
    # 3. bench_graphify (explicit external graph.json path safe from git clean)
    gpath = graphify_index_path(repo_path)
    if gpath:
        run_cmd([AGY_BIN, "mcp", "add", "bench_graphify", "--", GRAPHIFY_MCP_BIN, gpath])
    else:
        run_cmd([AGY_BIN, "mcp", "add", "bench_graphify", "--", GRAPHIFY_MCP_BIN])


def set_active_arm_mcp(arm: str, repo_path: str | None = None) -> list[dict[str, str]]:
    ensure_bench_mcps_registered(repo_path)
    target = ARM_MCP_NAMES[arm]
    for srv in get_mcp_list():
        if srv["name"] == target:
            if srv["status"] != "enabled":
                run_cmd([AGY_BIN, "mcp", "enable", srv["name"]])
        else:
            if srv["status"] == "enabled":
                run_cmd([AGY_BIN, "mcp", "disable", srv["name"]])
    return [s for s in get_mcp_list() if s["status"] == "enabled"]


class SandboxEnvironment:
    """Backs up and restores GEMINI.md and user MCP states safely."""

    def __init__(self) -> None:
        self.orig_gemini_md: str | None = None
        self.orig_mcps: list[dict[str, str]] = []

    def __enter__(self) -> "SandboxEnvironment":
        if GEMINI_MD.exists():
            self.orig_gemini_md = GEMINI_MD.read_text(encoding="utf-8")
            GEMINI_MD.write_text("# Benchmark neutral session\n", encoding="utf-8")
        self.orig_mcps = get_mcp_list()
        return self

    def __exit__(self, exc_type, exc, tb) -> None:
        # Restore GEMINI.md
        if self.orig_gemini_md is not None:
            GEMINI_MD.write_text(self.orig_gemini_md, encoding="utf-8")
        # Remove temporary bench_* MCP servers and restore original statuses
        for bname in ["bench_ce", "bench_cbm", "bench_graphify"]:
            run_cmd([AGY_BIN, "mcp", "remove", bname])
        for srv in self.orig_mcps:
            if srv["name"].startswith("bench_"):
                continue
            if srv["status"] == "enabled":
                run_cmd([AGY_BIN, "mcp", "enable", srv["name"]])
            else:
                run_cmd([AGY_BIN, "mcp", "disable", srv["name"]])


def reset_repo(repo_path: pathlib.Path, commit: str) -> None:
    """Reset tracked files and remove untracked files EXCEPT pre-built indexes & node_modules."""
    run_cmd(["git", "reset", "--hard", commit], cwd=str(repo_path))
    run_cmd(
        ["git", "clean", "-fd", "-e", ".ce", "-e", "graphify-out", "-e", "node_modules"],
        cwd=str(repo_path),
    )


def probe_eager_mcp_tools_list(arm: str, repo_path: str) -> dict[str, Any]:
    """Send raw MCP initialize + tools/list over stdio to measure exact eager schema payload."""
    if arm == "bare":
        return {"tool_count": 0, "tools_list_bytes": 0, "tools_list_est_tokens": 0, "tool_names": []}

    env = os.environ.copy()
    if arm == "ce":
        cmd = [CE_BIN, "mcp", "-q"]
    elif arm == "cbm":
        env["CBM_CACHE_DIR"] = CBM_CACHE_DIR
        cmd = [CBM_BIN]
    elif arm == "graphify":
        cmd = [GRAPHIFY_MCP_BIN, str(pathlib.Path(repo_path) / "graphify-out" / "graph.json")]
    else:
        raise ValueError(arm)

    t0 = time.perf_counter()
    proc = subprocess.Popen(
        cmd,
        cwd=repo_path,
        env=env,
        stdin=subprocess.PIPE,
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
        text=True,
        encoding="utf-8",
        errors="replace",
    )
    init_req = json.dumps({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "initialize",
        "params": {"protocolVersion": "2024-11-05", "capabilities": {}, "clientInfo": {"name": "probe", "version": "1.0"}},
    })
    notif = json.dumps({"jsonrpc": "2.0", "method": "notifications/initialized"})
    list_req = json.dumps({"jsonrpc": "2.0", "id": 2, "method": "tools/list", "params": {}})
    try:
        assert proc.stdin and proc.stdout
        proc.stdin.write(init_req + "\n")
        proc.stdin.flush()
        # Wait for id=1
        while True:
            line = proc.stdout.readline()
            if not line:
                break
            try:
                msg = json.loads(line)
                if msg.get("id") == 1:
                    break
            except json.JSONDecodeError:
                continue
        init_ms = (time.perf_counter() - t0) * 1000.0
        proc.stdin.write(notif + "\n" + list_req + "\n")
        proc.stdin.flush()
        tools_payload = None
        while True:
            line = proc.stdout.readline()
            if not line:
                break
            try:
                msg = json.loads(line)
                if msg.get("id") == 2:
                    tools_payload = msg.get("result", {})
                    break
            except json.JSONDecodeError:
                continue
        total_ms = (time.perf_counter() - t0) * 1000.0
    finally:
        proc.terminate()
        try:
            proc.wait(timeout=5)
        except subprocess.TimeoutExpired:
            proc.kill()

    if not tools_payload:
        return {"error": "no tools/list response", "startup_ms": round(total_ms, 1)}
    raw_json = json.dumps(tools_payload.get("tools", []), separators=(",", ":"))
    names = [t.get("name", "") for t in tools_payload.get("tools", [])]
    return {
        "tool_count": len(names),
        "tools_list_bytes": len(raw_json.encode("utf-8")),
        "tools_list_est_tokens": round(len(raw_json) / 4.0),
        "mcp_cold_init_ms": round(init_ms, 1),
        "mcp_tools_list_total_ms": round(total_ms, 1),
        "tool_names": names,
    }


def parse_stream_ndjson(ndjson_text: str, model: str, arm: str, schema_tax_per_turn: int = 0) -> dict[str, Any]:
    """Extract all token, phase, tool, read-file, and re-grep telemetry from agy stream-json."""
    events = []
    for line in ndjson_text.splitlines():
        line = line.strip()
        if not line:
            continue
        try:
            events.append(json.loads(line))
        except json.JSONDecodeError:
            continue

    result_obj: dict[str, Any] = {}
    init_obj: dict[str, Any] = {}
    step_usages: list[dict[str, Any]] = []
    tool_calls: list[dict[str, Any]] = []

    # Track per-step latest state so we don't double count streaming updates
    steps_by_idx: dict[int, dict[str, Any]] = {}
    for ev in events:
        etype = ev.get("event")
        if etype == "init":
            init_obj = ev.get("init", {})
        elif etype == "result":
            result_obj = ev.get("result", {})
        elif etype == "step_update":
            su = ev.get("step_update", {})
            idx = su.get("step_index")
            if idx is not None:
                prev = steps_by_idx.get(idx, {})
                prev.update(su)
                steps_by_idx[idx] = prev

    ordered_steps = [steps_by_idx[k] for k in sorted(steps_by_idx.keys())]

    tool_breakdown: dict[str, int] = {}
    mcp_tool_breakdown: dict[str, int] = {}
    mcp_errors = 0
    unexpected_mcp_calls = 0
    expected_mcp = ARM_MCP_NAMES[arm]

    file_reads: list[str] = []
    files_edited: set[str] = set()
    mcp_queried_terms: set[str] = set()
    re_grep_count = 0
    saw_mcp_call = False
    grep_calls_after_mcp = 0
    grep_calls_total = 0

    first_edit_turn: int | None = None
    first_edit_sec: float | None = None
    context_at_first_edit: int | None = None
    peak_context = 0
    cum_sec = 0.0
    turn_idx = 0

    phase_turns = {"discovery": 0, "read": 0, "edit_test": 0}
    phase_tokens = {"discovery": 0, "read": 0, "edit_test": 0}
    current_phase = "discovery"
    in_edit_phase = False

    mcp_output_bytes = 0
    file_read_bytes = 0
    grep_output_bytes = 0
    total_output_bytes = 0

    for st in ordered_steps:
        dur = float(st.get("duration_seconds") or 0.0)
        cum_sec += dur
        stype = str(st.get("step_type") or "")
        usage = st.get("usage")

        # Inspect tool calls embedded in step_update (agy puts params & output inside tool_info)
        tinfo = st.get("tool_info") if isinstance(st.get("tool_info"), dict) else {}
        tname = st.get("tool_name") or tinfo.get("name") or st.get("name") or ""
        targs = tinfo.get("parameters") or st.get("tool_args") or st.get("arguments") or st.get("input") or {}
        tout = tinfo.get("output") or st.get("tool_output") or st.get("output") or st.get("result") or ""
        if isinstance(targs, str):
            try:
                targs = json.loads(targs)
            except Exception:
                targs = {"raw": targs}
        tout_str = tout if isinstance(tout, str) else json.dumps(tout)

        if stype in ("tool", "tool_call", "tool_use", "mcp_tool_call") or tname:
            if not tname:
                tname = stype
            tool_breakdown[tname] = tool_breakdown.get(tname, 0) + 1
            out_b = len(tout_str.encode("utf-8", errors="ignore"))
            total_output_bytes += out_b

            if tname == "call_mcp_tool" or ":" in tname or stype == "mcp_tool_call":
                srv_name = ""
                mtool = tname
                if isinstance(targs, dict) and "ServerName" in targs:
                    srv_name = str(targs.get("ServerName", ""))
                    mtool = f"{srv_name}:{targs.get('ToolName', '')}"
                elif ":" in tname:
                    srv_name = tname.split(":", 1)[0]
                mcp_tool_breakdown[mtool] = mcp_tool_breakdown.get(mtool, 0) + 1
                mcp_output_bytes += out_b
                saw_mcp_call = True
                if expected_mcp is None or (srv_name and srv_name != expected_mcp):
                    unexpected_mcp_calls += 1
                if st.get("error") or "status: standby" in tout_str[:120].lower() or "error" in tout_str[:120].lower():
                    mcp_errors += 1
                # Collect queried identifiers to detect Re-Grep
                arg_str = json.dumps(targs)
                for tok in re.findall(r"[A-Za-z_][A-Za-z0-9_]{3,}", arg_str):
                    if tok not in ("ServerName", "ToolName", "Arguments", "query", "path", "symbol", "target", "limit", "bench_ce", "bench_cbm", "bench_graphify"):
                        mcp_queried_terms.add(tok.lower())
                if not in_edit_phase:
                    current_phase = "discovery"

            elif tname in ("view_file", "read_file"):
                file_read_bytes += out_b
                fp = ""
                if isinstance(targs, dict):
                    fp = str(targs.get("Path") or targs.get("AbsolutePath") or targs.get("path") or "")
                if fp:
                    file_reads.append(fp.replace("\\", "/"))
                if not in_edit_phase:
                    current_phase = "read"

            elif tname in ("grep_search", "find_by_name", "list_dir"):
                grep_output_bytes += out_b
                if tname in ("grep_search", "find_by_name"):
                    grep_calls_total += 1
                if saw_mcp_call:
                    grep_calls_after_mcp += 1
                    arg_low = json.dumps(targs).lower()
                    if any(term in arg_low for term in mcp_queried_terms):
                        re_grep_count += 1
                if not in_edit_phase:
                    current_phase = "discovery"

            elif tname in ("replace_file_content", "multi_replace_file_content", "edit_file", "write_to_file", "write_file"):
                in_edit_phase = True
                current_phase = "edit_test"
                if first_edit_turn is None:
                    first_edit_turn = max(1, turn_idx)
                    first_edit_sec = round(cum_sec, 2)
                fp = ""
                if isinstance(targs, dict):
                    fp = str(targs.get("Path") or targs.get("TargetFile") or targs.get("path") or "")
                if fp:
                    files_edited.add(fp.replace("\\", "/"))

            elif tname == "run_command":
                cmd_s = str(targs.get("CommandLine", "") if isinstance(targs, dict) else "").lower()
                if any(k in cmd_s for k in ("rg ", "grep ", "select-string", "findstr")):
                    grep_output_bytes += out_b
                    grep_calls_total += 1
                    if saw_mcp_call:
                        grep_calls_after_mcp += 1
                        if any(term in cmd_s for term in mcp_queried_terms):
                            re_grep_count += 1
                elif in_edit_phase or any(k in cmd_s for k in ("jest", "tsgo", "tsc", "npm", "yarn", "pytest")):
                    current_phase = "edit_test"

        if isinstance(usage, dict) and (usage.get("input_tokens") or usage.get("cache_read_tokens")):
            turn_idx += 1
            in_u = int(usage.get("input_tokens", 0))
            in_c = int(usage.get("cache_read_tokens", 0))
            turn_ctx = in_u + in_c
            if turn_ctx > peak_context:
                peak_context = turn_ctx
            if first_edit_turn is not None and context_at_first_edit is None:
                context_at_first_edit = turn_ctx
            phase_turns[current_phase] += 1
            phase_tokens[current_phase] += turn_ctx
            step_usages.append(usage)

    res_usage = result_obj.get("usage", {})
    uncached_in = int(res_usage.get("input_tokens", sum(int(u.get("input_tokens", 0)) for u in step_usages)))
    cache_read = int(res_usage.get("cache_read_tokens", sum(int(u.get("cache_read_tokens", 0)) for u in step_usages)))
    output_tok = int(res_usage.get("output_tokens", sum(int(u.get("output_tokens", 0)) for u in step_usages)))
    thinking_tok = int(res_usage.get("thinking_tokens", sum(int(u.get("thinking_tokens", 0)) for u in step_usages)))
    total_prompt = uncached_in + cache_read
    num_turns = len(step_usages) or int(result_obj.get("num_turns", 1))

    rates = MODEL_PRICING_PER_M.get(model, {"input": 3.0, "cache_read": 0.30, "output": 15.0})
    cost_actual = (
        (uncached_in / 1e6) * rates["input"]
        + (cache_read / 1e6) * rates["cache_read"]
        + (output_tok / 1e6) * rates["output"]
    )
    cost_naive = (total_prompt / 1e6) * rates["input"] + (output_tok / 1e6) * rates["output"]

    schema_tax_total = schema_tax_per_turn * num_turns
    unique_reads = sorted(set(file_reads))
    wasted_reads = [f for f in unique_reads if f not in files_edited]
    mcp_calls_total = sum(mcp_tool_breakdown.values())

    return {
        "conversation_id": result_obj.get("conversation_id", ""),
        "status": result_obj.get("status", "ERROR"),
        "response_text": result_obj.get("response", ""),
        "wall_clock_seconds": round(float(result_obj.get("duration_seconds", cum_sec)), 2),
        "num_turns": num_turns,
        "tokens": {
            "uncached_input_tokens": uncached_in,
            "cache_read_tokens": cache_read,
            "total_prompt_tokens": total_prompt,
            "cache_hit_ratio": round(cache_read / total_prompt, 4) if total_prompt > 0 else 0.0,
            "output_tokens": output_tok,
            "thinking_tokens": thinking_tok,
            "cost_usd_actual": round(cost_actual, 5),
            "cost_usd_naive_uncached": round(cost_naive, 5),
            "mcp_schema_tokens_per_turn": schema_tax_per_turn,
            "mcp_schema_tax_total": schema_tax_total,
            "mcp_schema_tax_pct": round(schema_tax_total / total_prompt, 4) if total_prompt > 0 else 0.0,
            "peak_context_tokens": peak_context,
            "context_at_first_edit_tokens": context_at_first_edit,
        },
        "phases": {
            "turns_to_first_edit": first_edit_turn,
            "seconds_to_first_edit": first_edit_sec,
            "turns": phase_turns,
            "prompt_tokens": phase_tokens,
        },
        "tools": {
            "total_tool_calls": sum(tool_breakdown.values()),
            "tool_breakdown": tool_breakdown,
            "mcp_calls_total": mcp_calls_total,
            "mcp_tool_breakdown": mcp_tool_breakdown,
            "mcp_errors": mcp_errors,
            "file_reads_count": len(file_reads),
            "unique_files_read": len(unique_reads),
            "wasted_files_read": len(wasted_reads),
            "grep_calls_total": grep_calls_total,
            "grep_calls_after_mcp": grep_calls_after_mcp,
            "re_grep_count": re_grep_count,
            "re_grep_rate": round(re_grep_count / mcp_calls_total, 4) if mcp_calls_total > 0 else 0.0,
            "output_bytes": {
                "total": total_output_bytes,
                "mcp": mcp_output_bytes,
                "file_read": file_read_bytes,
                "grep": grep_output_bytes,
            },
        },
        "purity_checks": {
            "unexpected_mcp_calls": unexpected_mcp_calls,
            "init_tools_count": len(init_obj.get("tools", [])),
        },
    }


def run_tsgo(twenty_path: pathlib.Path) -> tuple[bool, str]:
    tsgo_bin = twenty_path / "node_modules" / "@typescript" / "native-preview-win32-x64" / "tsgo.exe"
    if not tsgo_bin.exists():
        # Fallback search
        found = list((twenty_path / "node_modules").glob("**/tsgo.exe"))
        tsgo_bin = found[0] if found else tsgo_bin
    if tsgo_bin.exists():
        r = run_cmd([str(tsgo_bin), "--noEmit"], cwd=str(twenty_path / "packages" / "twenty-server"), timeout=180)
    else:
        r = run_cmd(["npx", "tsc", "--noEmit"], cwd=str(twenty_path / "packages" / "twenty-server"), timeout=240)
    return r.returncode == 0, (r.stdout + "\n" + r.stderr)[-3000:]


def grade_task(task: dict[str, Any], repo_path: pathlib.Path, response_text: str, git_diff: str) -> dict[str, Any]:
    gtype = task["grader"]
    if gtype == "c2_gt_files":
        gt = set(task["ground_truth_files"])
        # Extract JSON block from response
        m = re.findall(r"```json\s*(\{.*?\})\s*```", response_text, flags=re.S)
        predicted: set[str] = set()
        parse_ok = False
        for blk in reversed(m):
            try:
                obj = json.loads(blk)
                if isinstance(obj.get("files"), list):
                    predicted = {str(x).replace("\\", "/").lstrip("./") for x in obj["files"]}
                    parse_ok = True
                    break
            except Exception:
                continue
        if not parse_ok:
            # Fallback: extract JSON object directly
            m2 = re.search(r'\{\s*"files"\s*:\s*\[.*?\]\s*\}', response_text, flags=re.S)
            if m2:
                try:
                    obj = json.loads(m2.group(0))
                    predicted = {str(x).replace("\\", "/").lstrip("./") for x in obj.get("files", [])}
                    parse_ok = True
                except Exception:
                    pass
        matched = sorted(gt & predicted)
        missed = sorted(gt - predicted)
        fp = sorted(predicted - gt)
        recall = len(matched) / len(gt) if gt else 1.0
        precision = len(matched) / len(predicted) if predicted else 0.0
        f1 = (2 * precision * recall / (precision + recall)) if (precision + recall) > 0 else 0.0
        return {
            "parse_ok": parse_ok,
            "gt_total": len(gt),
            "gt_matched": len(matched),
            "false_positives": len(fp),
            "recall": round(recall, 4),
            "precision": round(precision, 4),
            "f1": round(f1, 4),
            "missed": missed,
            "extra": fp,
            "clean_solution": (len(missed) == 0 and len(fp) == 0),
        }

    if gtype == "c1_jest":
        compile_ok, compile_log = run_tsgo(repo_path)
        dest_spec = repo_path / "packages" / "twenty-server" / "src" / "__bench_c1_acceptance__.spec.ts"
        shutil.copyfile(STUDY_DIR / "graders" / "c1-acceptance.spec.ts", dest_spec)
        try:
            jest_js = repo_path / "node_modules" / "jest" / "bin" / "jest.js"
            r = run_cmd(
                ["node", str(jest_js), "src/__bench_c1_acceptance__.spec.ts", "-t", task["jest_filter"], "--json", "--no-cache"],
                cwd=str(repo_path / "packages" / "twenty-server"),
                timeout=120,
            )
            passed = 0
            total = 0
            try:
                j = json.loads(r.stdout[r.stdout.find("{"):])
                passed = int(j.get("numPassedTests", 0))
                failed = int(j.get("numFailedTests", 0))
                total = passed + failed
            except Exception:
                pass
        finally:
            if dest_spec.exists():
                dest_spec.unlink()
        return {
            "compile_passed": compile_ok,
            "tests_passed": passed,
            "tests_total": total,
            "clean_solution": bool(compile_ok and total > 0 and passed == total),
            "compile_log_tail": compile_log[-800:] if not compile_ok else "",
        }

    if gtype == "c3_symptom_hops":
        compile_ok, compile_log = run_tsgo(repo_path)
        checks = task["hop_checks"]
        # Split git diff by file
        file_diffs: dict[str, str] = {}
        cur_f = ""
        for line in git_diff.splitlines():
            if line.startswith("diff --git "):
                m = re.search(r" b/(.+)$", line)
                cur_f = m.group(1) if m else ""
                file_diffs[cur_f] = ""
            elif cur_f:
                file_diffs[cur_f] += line + "\n"
        hop_results = []
        for hc in checks:
            matched_hop = False
            rx = re.compile(hc["diff_regex"])
            for fpath, fdiff in file_diffs.items():
                if any(fpath.endswith(suf) for suf in hc["files_any"]):
                    added_lines = "\n".join(l[1:] for l in fdiff.splitlines() if l.startswith("+") and not l.startswith("+++"))
                    if rx.search(added_lines):
                        matched_hop = True
                        break
            hop_results.append({"hop": hc["hop"], "passed": matched_hop})
        hops_passed = sum(1 for h in hop_results if h["passed"])
        return {
            "compile_passed": compile_ok,
            "hops_fixed": hops_passed,
            "hops_total": len(checks),
            "hop_details": hop_results,
            "clean_solution": bool(compile_ok and hops_passed == len(checks)),
            "compile_log_tail": compile_log[-800:] if not compile_ok else "",
        }

    if gtype == "c4_state_ownership":
        compile_ok, compile_log = run_tsgo(repo_path)
        # Behavioral Jest from state-ownership-suite
        dest_spec = repo_path / "packages" / "twenty-server" / "src" / "__bench_c4_acceptance__.spec.ts"
        shutil.copyfile(STATE_SUITE_DIR / "scripts" / "acceptance-spec.template.ts", dest_spec)
        tnum = task["state_task_num"]
        passed = 0
        total = 5
        try:
            jest_js = repo_path / "node_modules" / "jest" / "bin" / "jest.js"
            r = run_cmd(
                ["node", str(jest_js), "src/__bench_c4_acceptance__.spec.ts", "-t", f"Feature {tnum}:", "--json", "--no-cache"],
                cwd=str(repo_path / "packages" / "twenty-server"),
                timeout=180,
            )
            try:
                j = json.loads(r.stdout[r.stdout.find("{"):])
                passed = int(j.get("numPassedTests", 0))
                failed = int(j.get("numFailedTests", 0))
                total = passed + failed
            except Exception:
                pass
        finally:
            if dest_spec.exists():
                dest_spec.unlink()

        # Incremental ce scan + ratcheted SIG gate check (using ce 2.5.10)
        run_cmd([CE_BIN, "scan"], cwd=str(repo_path), timeout=180)
        gate_r = run_cmd([CE_BIN, "gate", "check", "--format", "json"], cwd=str(repo_path), timeout=120)
        gates_total = 0
        gates_passed = 0
        net_new_violations = 0
        try:
            gjson = json.loads(gate_r.stdout[gate_r.stdout.find("{"):])
            gates_list = gjson.get("gates", gjson.get("results", []))
            gates_total = len(gates_list)
            for g in gates_list:
                st = str(g.get("status", "")).upper()
                nv = int(g.get("new_violations_count", g.get("newCount", 0)) or 0)
                if st in ("PASS", "TOLERATED") and nv == 0:
                    gates_passed += 1
                net_new_violations += nv
            if gate_r.returncode != 0 and net_new_violations == 0:
                net_new_violations = int(gjson.get("new_violations", 0) or max(1, gates_total - gates_passed))
        except Exception:
            if gate_r.returncode != 0:
                net_new_violations = 1
        return {
            "compile_passed": compile_ok,
            "tests_passed": passed,
            "tests_total": total,
            "sig_gates_passed": gates_passed,
            "sig_gates_total": gates_total,
            "net_new_violations": net_new_violations,
            "clean_solution": bool(compile_ok and total > 0 and passed == total and net_new_violations == 0),
            "compile_log_tail": compile_log[-800:] if not compile_ok else "",
            "gate_raw_tail": (gate_r.stdout + "\n" + gate_r.stderr)[-1200:],
        }

    raise ValueError(f"Unknown grader: {gtype}")


def run_exp0(catalog: dict[str, Any], models: list[str], arms: list[str]) -> None:
    """Measure exact eager tools/list payload + agy 1-turn API MCP Schema Tax."""
    out_dir = RESULTS_DIR / "exp0_schema_tax"
    out_dir.mkdir(parents=True, exist_ok=True)
    twenty_path = catalog["repos"]["twenty"]["path"]

    eager_stats: dict[str, Any] = {}
    for arm in arms:
        print(f"[Exp 0 / eager tools/list] Probing {arm}...", flush=True)
        eager_stats[arm] = probe_eager_mcp_tools_list(arm, twenty_path)

    agy_probes: list[dict[str, Any]] = []
    with SandboxEnvironment():
        for model in models:
            for arm in arms:
                enabled = set_active_arm_mcp(arm, twenty_path)
                print(f"[Exp 0 / agy 1-turn] model={model} arm={arm} enabled={[s['name'] for s in enabled]}", flush=True)
                cmd = [
                    AGY_BIN,
                    "-p", "Reply with the single word OK",
                    "--output-format", "stream-json",
                    "--disable-slash-commands",
                    "--no-server",
                    "--dangerously-skip-permissions",
                    "--model", model,
                    "--print-timeout", "90s",
                ]
                r = run_cmd(cmd, cwd=twenty_path, timeout=120)
                parsed = parse_stream_ndjson(r.stdout, model, arm)
                rec = {
                    "model": model,
                    "arm": arm,
                    "enabled_mcps": [s["name"] for s in enabled],
                    "status": parsed["status"],
                    "duration_seconds": parsed["wall_clock_seconds"],
                    "uncached_input_tokens": parsed["tokens"]["uncached_input_tokens"],
                    "cache_read_tokens": parsed["tokens"]["cache_read_tokens"],
                    "total_prompt_tokens": parsed["tokens"]["total_prompt_tokens"],
                    "output_tokens": parsed["tokens"]["output_tokens"],
                    "thinking_tokens": parsed["tokens"]["thinking_tokens"],
                }
                agy_probes.append(rec)
                (out_dir / f"{model}__{arm}.ndjson").write_text(r.stdout, encoding="utf-8")

    # Compute exact deltas vs bare per model
    bare_by_model = {p["model"]: p["total_prompt_tokens"] for p in agy_probes if p["arm"] == "bare"}
    for p in agy_probes:
        base = bare_by_model.get(p["model"], 0)
        p["agy_lazy_delta_tokens_per_turn"] = p["total_prompt_tokens"] - base
        p["eager_tools_list_est_tokens"] = eager_stats.get(p["arm"], {}).get("tools_list_est_tokens", 0)
        p["tool_count"] = eager_stats.get(p["arm"], {}).get("tool_count", 0)

    summary = {
        "timestamp_utc": datetime.now(timezone.utc).isoformat(),
        "eager_mcp_probes": eager_stats,
        "agy_1turn_probes": agy_probes,
    }
    (out_dir / "exp0_summary.json").write_text(json.dumps(summary, indent=2), encoding="utf-8")
    print("\n=== EXP 0 SUMMARY ===", flush=True)
    print(json.dumps(summary, indent=2), flush=True)


def run_matrix(
    catalog: dict[str, Any],
    models: list[str],
    arms: list[str],
    classes: list[str] | None,
    task_ids: list[str] | None,
    repo_filter: str | None,
    repeats: int,
    resume: bool,
    ablation: str | None = None,
    out_dir_override: str | None = None,
) -> None:
    out_root = pathlib.Path(out_dir_override) if out_dir_override else ((STUDY_DIR / f"results_{ablation.replace('-', '_')}") if ablation else RESULTS_DIR)
    arms_prompt_dir = STUDY_DIR / "prompts" / (f"arms_{ablation.replace('-', '_')}" if ablation else "arms")

    # Load exp0 schema tax if available
    exp0_file = RESULTS_DIR / "exp0_schema_tax" / "exp0_summary.json"
    schema_tax_map: dict[tuple[str, str], int] = {}
    if exp0_file.exists():
        ex = json.loads(exp0_file.read_text(encoding="utf-8"))
        for p in ex.get("agy_1turn_probes", []):
            schema_tax_map[(p["model"], p["arm"])] = max(0, int(p.get("agy_lazy_delta_tokens_per_turn", 0)))
        for p in ex.get("agy_1turn_probes_compact", []):
            if p.get("arm") == "ce_coding":
                schema_tax_map[(p["model"], "ce")] = max(0, int(p.get("agy_lazy_delta_tokens_per_turn", 0)))

    tasks = catalog["tasks"]
    if classes:
        tasks = [t for t in tasks if t["class"] in classes]
    if task_ids:
        tasks = [t for t in tasks if t["id"] in task_ids]
    if repo_filter:
        tasks = [t for t in tasks if t["repo"] == repo_filter]

    total_planned = len(models) * len(tasks) * len(arms) * repeats
    done_counter = 0

    with SandboxEnvironment():
        for model in models:
            for task in tasks:
                repo_info = catalog["repos"][task["repo"]]
                repo_path = pathlib.Path(repo_info["path"])
                commit = repo_info["commit"]
                task_prompt_text = (STUDY_DIR / task["prompt"]).read_text(encoding="utf-8").strip()

                # Ensure ONLY the 7 clean ce-2.5.10 ratcheted SIG-TWENTY gates are in .ce/gates for Class 4
                if task["class"] == "C4_brownfield":
                    ce_gates_dir = repo_path / ".ce" / "gates"
                    ce_base_dir = repo_path / ".ce" / "baselines"
                    if ce_gates_dir.exists():
                        shutil.rmtree(ce_gates_dir)
                    if ce_base_dir.exists():
                        shutil.rmtree(ce_base_dir)
                    ce_gates_dir.mkdir(parents=True, exist_ok=True)
                    ce_base_dir.mkdir(parents=True, exist_ok=True)
                    study_gates = STUDY_DIR / "gates"
                    for gf in (study_gates / "architectural").glob("*.yaml"):
                        shutil.copyfile(gf, ce_gates_dir / gf.name)
                    for bf in (study_gates / "baselines").glob("*.json"):
                        shutil.copyfile(bf, ce_base_dir / bf.name)

                for arm in arms:
                    arm_preamble = (arms_prompt_dir / f"{arm}.md").read_text(encoding="utf-8").strip()
                    full_prompt = f"{arm_preamble}\n\n---\n\n{task_prompt_text}"

                    for rep in range(1, repeats + 1):
                        done_counter += 1
                        run_dir = out_root / model / task["class"] / task["id"] / arm / f"r{rep}"
                        sc_path = run_dir / "scorecard.json"
                        if resume and sc_path.exists():
                            try:
                                prev = json.loads(sc_path.read_text(encoding="utf-8"))
                                if prev.get("status") == "SUCCESS":
                                    print(f"[{done_counter}/{total_planned}] SKIP (done): {model} | {task['id']} | {arm} | r{rep}", flush=True)
                                    continue
                            except Exception:
                                pass

                        run_dir.mkdir(parents=True, exist_ok=True)
                        reset_repo(repo_path, commit)
                        enabled_mcps = set_active_arm_mcp(arm, str(repo_path))

                        print(
                            f"[{done_counter}/{total_planned}] RUN: model={model} task={task['id']} arm={arm} r{rep} mcps={[s['name'] for s in enabled_mcps]}",
                            flush=True,
                        )
                        (run_dir / "prompt.md").write_text(full_prompt, encoding="utf-8")

                        cmd = [
                            AGY_BIN,
                            "-p", full_prompt,
                            "--output-format", "stream-json",
                            "--disable-slash-commands",
                            "--no-server",
                            "--dangerously-skip-permissions",
                            "--model", model,
                            "--print-timeout", f"{task['timeout_sec']}s",
                        ]
                        t_start = time.perf_counter()
                        try:
                            proc = run_cmd(cmd, cwd=str(repo_path), timeout=task["timeout_sec"] + 60)
                            ndjson_out = proc.stdout
                            stderr_out = proc.stderr
                            timed_out = False
                        except subprocess.TimeoutExpired as te:
                            ndjson_out = (te.stdout or "") if isinstance(te.stdout, str) else ""
                            stderr_out = (te.stderr or "") if isinstance(te.stderr, str) else ""
                            timed_out = True
                        wall_outer = round(time.perf_counter() - t_start, 2)

                        (run_dir / "stream.ndjson").write_text(ndjson_out, encoding="utf-8")
                        if stderr_out:
                            (run_dir / "stderr.log").write_text(stderr_out, encoding="utf-8")

                        # Capture git diff before grading
                        diff_r = run_cmd(["git", "diff"], cwd=str(repo_path))
                        stat_r = run_cmd(["git", "diff", "--numstat"], cwd=str(repo_path))
                        git_diff = diff_r.stdout
                        (run_dir / "git.diff").write_text(git_diff, encoding="utf-8")

                        files_changed = 0
                        lines_added = 0
                        lines_deleted = 0
                        for ln in stat_r.stdout.splitlines():
                            parts = ln.split("\t")
                            if len(parts) >= 3 and parts[0].isdigit() and parts[1].isdigit():
                                files_changed += 1
                                lines_added += int(parts[0])
                                lines_deleted += int(parts[1])

                        tax_pt = schema_tax_map.get((model, arm), 0)
                        parsed = parse_stream_ndjson(ndjson_out, model, arm, schema_tax_per_turn=tax_pt)
                        if timed_out:
                            parsed["status"] = "TIMEOUT"

                        # Detect quota / rate-limit exhaustion strictly from stderr or final error message (never UUIDs)
                        err_blob = (stderr_out + "\n" + str(parsed.get("error", ""))).lower()
                        if parsed["status"] != "SUCCESS" and "print_timeout" not in err_blob and any(
                            kw in err_blob
                            for kw in ("quota", "rate limit", "rate_limit", "http 429", "status 429", "resource_exhausted", "usage limit")
                        ):
                            print(
                                f"    !! QUOTA/RATE-LIMIT DETECTED for {model} — stopping cleanly (re-run with --resume after refresh).",
                                flush=True,
                            )
                            reset_repo(repo_path, commit)
                            sys.exit(42)

                        grade = grade_task(task, repo_path, parsed["response_text"], git_diff)

                        # Clean up repo after grading
                        reset_repo(repo_path, commit)
                        if task["class"] == "C4_brownfield":
                            # Re-sync ce index back to clean HEAD after reset
                            run_cmd([CE_BIN, "scan"], cwd=str(repo_path), timeout=180)

                        expected_mcp = ARM_MCP_NAMES[arm]
                        enabled_names = [s["name"] for s in enabled_mcps]
                        mcp_ok = (enabled_names == [] if expected_mcp is None else enabled_names == [expected_mcp])
                        purity_ok = bool(mcp_ok and parsed["purity_checks"]["unexpected_mcp_calls"] == 0)

                        scorecard = {
                            "timestamp_utc": datetime.now(timezone.utc).isoformat(),
                            "study_id": catalog["study_id"],
                            "task_id": task["id"],
                            "task_class": task["class"],
                            "repo": task["repo"],
                            "commit": commit,
                            "arm": arm,
                            "model": model,
                            "repeat": rep,
                            "agy_version": "1.6.4",
                            "status": parsed["status"],
                            "wall_clock_seconds": parsed["wall_clock_seconds"] or wall_outer,
                            "num_turns": parsed["num_turns"],
                            "conversation_id": parsed["conversation_id"],
                            "tokens": parsed["tokens"],
                            "phases": parsed["phases"],
                            "tools": parsed["tools"],
                            "diff": {
                                "files_changed": files_changed,
                                "lines_added": lines_added,
                                "lines_deleted": lines_deleted,
                            },
                            "grade": grade,
                            "sandbox_purity": {
                                "passed": purity_ok,
                                "active_mcp_servers": enabled_names,
                                "unexpected_mcp_calls": parsed["purity_checks"]["unexpected_mcp_calls"],
                            },
                        }
                        sc_path.write_text(json.dumps(scorecard, indent=2), encoding="utf-8")
                        print(
                            f"    -> status={scorecard['status']} turns={scorecard['num_turns']} "
                            f"prompt_tok={scorecard['tokens']['total_prompt_tokens']:,} "
                            f"usd=${scorecard['tokens']['cost_usd_actual']:.4f} "
                            f"reads={scorecard['tools']['file_reads_count']} "
                            f"clean={grade.get('clean_solution')}",
                            flush=True,
                        )


def main() -> None:
    parser = argparse.ArgumentParser(description="Token-Savings Myth Study Runner")
    parser.add_argument("--exp0", action="store_true", help="Run Exp 0 (MCP Schema Tax probe)")
    parser.add_argument("--model", action="append", help="Filter model(s)")
    parser.add_argument("--arm", action="append", help="Filter arm(s): bare, graphify, cbm, ce")
    parser.add_argument("--class", dest="classes", action="append", help="Filter class(es): C1_local, C2_discovery, C3_multihop, C4_brownfield")
    parser.add_argument("--task", action="append", help="Filter task ID(s)")
    parser.add_argument("--repo", default=None, help="Filter repo (twenty or immich)")
    parser.add_argument("--ablation", default=None, help="Ablation mode (e.g. 'no-rg')")
    parser.add_argument("--repeats", type=int, default=None, help="Override repeat count")
    parser.add_argument("--no-resume", action="store_true", help="Re-run even if scorecard exists")
    parser.add_argument("--ce-bin", default=None, help="Override path to ce.exe")
    parser.add_argument("--out-dir", default=None, help="Override output results directory")
    args = parser.parse_args()

    global CE_BIN
    if args.ce_bin:
        CE_BIN = args.ce_bin

    catalog = json.loads(CATALOG_PATH.read_text(encoding="utf-8"))
    models = args.model or catalog["models"]
    arms = args.arm or (["graphify", "cbm", "ce"] if args.ablation == "no-rg" else catalog["arms"])
    repeats = args.repeats if args.repeats is not None else int(catalog["repeats"])

    if args.exp0:
        run_exp0(catalog, models, arms)
        return

    run_matrix(catalog, models, arms, args.classes, args.task, args.repo, repeats, resume=not args.no_resume, ablation=args.ablation, out_dir_override=args.out_dir)


if __name__ == "__main__":
    main()
