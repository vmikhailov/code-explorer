#!/usr/bin/env python3
"""
Stdio JSON-RPC MCP Cold-Start & First-Query Harness (Track 4).

Spawns any MCP server as a fresh subprocess, measures wall-clock latency for:
  1. JSON-RPC `initialize` + `notifications/initialized` (Cold Init)
  2. First `tools/call` symbol lookup (1st Query)
  3. Total Time-to-First-Answer and steady-state RSS memory (if psutil is installed)

Example:
  python bench_mcp_cold_start.py --cwd /path/to/twenty --tool find_symbol --args '{"name":"AuthService"}' -- ce mcp --workspace /path/to/twenty --quiet
"""
from __future__ import annotations

import argparse
import json
import subprocess
import sys
import time

try:
    import psutil
except ImportError:
    psutil = None


def rss_mb(pid: int) -> float | None:
    if psutil is None:
        return None
    try:
        p = psutil.Process(pid)
        total = p.memory_info().rss
        for c in p.children(recursive=True):
            try:
                total += c.memory_info().rss
            except psutil.Error:
                pass
        return round(total / (1024 * 1024), 1)
    except psutil.Error:
        return None


def rpc(proc, msg_id: int, method: str, params=None):
    req = {"jsonrpc": "2.0", "id": msg_id, "method": method}
    if params is not None:
        req["params"] = params
    t0 = time.perf_counter()
    proc.stdin.write(json.dumps(req) + "\n")
    proc.stdin.flush()
    while True:
        line = proc.stdout.readline()
        if not line:
            raise RuntimeError(f"EOF while waiting for {method}")
        line = line.strip()
        if not line:
            continue
        try:
            data = json.loads(line)
            if data.get("id") == msg_id:
                return data, (time.perf_counter() - t0) * 1000.0
        except json.JSONDecodeError:
            continue


def main():
    ap = argparse.ArgumentParser(description="Measure MCP stdio cold init + first query latency")
    ap.add_argument("--cwd", default=".", help="Working directory for the MCP server")
    ap.add_argument("--tool", default="", help="Optional MCP tool name for 1st query")
    ap.add_argument("--args", default="{}", help="JSON arguments object for --tool")
    ap.add_argument("cmd", nargs=argparse.REMAINDER, help="Command after `--` to launch MCP server")
    args = ap.parse_args()

    cmd = args.cmd[1:] if args.cmd and args.cmd[0] == "--" else args.cmd
    if not cmd:
        ap.error("Provide MCP server command after `--`, e.g.: -- ce mcp --workspace . --quiet")

    t_spawn = time.perf_counter()
    proc = subprocess.Popen(
        cmd,
        cwd=args.cwd,
        stdin=subprocess.PIPE,
        stdout=subprocess.PIPE,
        stderr=subprocess.DEVNULL,
        text=True,
        encoding="utf-8",
        bufsize=1,
    )
    try:
        rpc(proc, 1, "initialize", {
            "protocolVersion": "2024-11-05",
            "capabilities": {},
            "clientInfo": {"name": "ce-bench-client", "version": "1.0.0"},
        })
        proc.stdin.write(json.dumps({"jsonrpc": "2.0", "method": "notifications/initialized"}) + "\n")
        proc.stdin.flush()
        cold_init_ms = (time.perf_counter() - t_spawn) * 1000.0

        first_query_ms = None
        if args.tool:
            _, first_query_ms = rpc(proc, 2, "tools/call", {
                "name": args.tool,
                "arguments": json.loads(args.args),
            })
        ttfa_ms = (time.perf_counter() - t_spawn) * 1000.0
        mem = rss_mb(proc.pid)
        out = {
            "cmd": cmd,
            "cold_init_ms": round(cold_init_ms, 1),
            "first_query_ms": round(first_query_ms, 1) if first_query_ms is not None else None,
            "time_to_first_answer_ms": round(ttfa_ms, 1),
            "rss_mb": mem,
        }
        print(json.dumps(out, indent=2))
    finally:
        try:
            proc.terminate()
            proc.wait(timeout=3)
        except Exception:
            proc.kill()


if __name__ == "__main__":
    main()
