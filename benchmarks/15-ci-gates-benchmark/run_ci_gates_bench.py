#!/usr/bin/env python3
"""
Single CI Run Benchmark: Cold Index + 20 Architectural Gates on twentyhq/twenty (2.49M LOC).

Measures a complete, realistic ephemeral pull-request CI run across 8 open-source
code-graph engines (+ CodeExplorer Lite as an L1-L3 parity reference):
  Phase 1: Cold indexing from scratch on a clean workspace (30-minute timeout cap)
  Phase 2: Evaluating 20 architectural boundary rules (10 common L1-L3 + 10 L4)
           against a real 1-line PR violation patch in billing-plan.service.ts

Output: structured JSON metrics per engine + human-readable summary.
"""
from __future__ import annotations

import argparse
import json
import os
import re
import shutil
import sqlite3
import subprocess
import sys
import time
from pathlib import Path

if hasattr(sys.stdout, "reconfigure"):
    sys.stdout.reconfigure(encoding="utf-8", errors="replace")

BENCH_ROOT = Path(__file__).resolve().parent
GATES_DIR = BENCH_ROOT / "gates"
BASELINES_DIR = BENCH_ROOT / "baselines"

TARGET_REL_FILE = "packages/twenty-server/src/engine/core-modules/billing/services/billing-plan.service.ts"
PR_IMPORT_LINE = "import { assertIssuerIsPublishedOrThrow } from 'src/engine/core-modules/auth/utils/assert-issuer-is-published.util';"
PR_CALL_LINE = "    assertIssuerIsPublishedOrThrow({ issuer: 'billing', requestBaseUrl: 'https://app.twenty.com' });"
PR_ANCHOR_IMPORT = "import { TwentyConfigService } from 'src/engine/core-modules/twenty-config/twenty-config.service';"
PR_ANCHOR_CALL = "    const plansConfig = this.twentyConfigService.get('BILLING_PLANS');"

DOT_DIRS = [".ce", ".repowise", ".spannercg", "graphify-out", ".code-review-graph", ".codebase-memory"]
COLD_TIMEOUT_SEC = 1800  # 30-minute cap


def resolve_bin(env_var: str, *candidates: str) -> str | None:
    if os.environ.get(env_var):
        return os.environ[env_var]
    for c in candidates:
        found = shutil.which(c)
        if found:
            return found
    return None


def dir_size_bytes(path: Path) -> int:
    if not path.exists():
        return 0
    if path.is_file():
        return path.stat().st_size
    total = 0
    for root, _, files in os.walk(path):
        for f in files:
            try:
                total += (Path(root) / f).stat().st_size
            except OSError:
                pass
    return total


def clean_repo_artifacts(repo_dir: Path) -> None:
    for d in DOT_DIRS:
        p = repo_dir / d
        if p.exists():
            shutil.rmtree(p, ignore_errors=True)


def apply_pr_patch(repo_dir: Path) -> bool:
    target = repo_dir / TARGET_REL_FILE
    src = target.read_text(encoding="utf-8")
    if PR_IMPORT_LINE in src:
        return True
    if PR_ANCHOR_IMPORT not in src or PR_ANCHOR_CALL not in src:
        raise RuntimeError(f"Expected anchor lines not found in {target}")
    patched = src.replace(PR_ANCHOR_IMPORT, PR_ANCHOR_IMPORT + "\n" + PR_IMPORT_LINE, 1)
    patched = patched.replace(PR_ANCHOR_CALL, PR_ANCHOR_CALL + "\n" + PR_CALL_LINE, 1)
    target.write_text(patched, encoding="utf-8", newline="\n")
    return True


def revert_pr_patch(repo_dir: Path) -> None:
    subprocess.run(
        ["git", "-C", str(repo_dir), "checkout", "--", TARGET_REL_FILE],
        capture_output=True,
        check=False,
    )


def run_timed(cmd: list[str], cwd: Path | None = None, env: dict | None = None, timeout: int = COLD_TIMEOUT_SEC) -> dict:
    """Run command, capturing exact wall time and Linux /usr/bin/time -v peak RSS when available."""
    use_gnu_time = os.name == "posix" and Path("/usr/bin/time").exists()
    time_file = Path("/tmp") / f"bench_time_{os.getpid()}_{time.time_ns()}.txt" if use_gnu_time else None
    actual_cmd = ["/usr/bin/time", "-v", "-o", str(time_file), *cmd] if use_gnu_time else cmd

    t0 = time.perf_counter()
    timed_out = False
    try:
        proc = subprocess.run(
            actual_cmd,
            cwd=str(cwd) if cwd else None,
            env=env,
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
            text=True,
            encoding="utf-8",
            errors="replace",
            timeout=timeout,
        )
        rc = proc.returncode
        stdout = proc.stdout or ""
        stderr = proc.stderr or ""
    except subprocess.TimeoutExpired as exc:
        timed_out = True
        rc = -1
        stdout = (exc.stdout or "") if isinstance(exc.stdout, str) else ""
        stderr = (exc.stderr or "") if isinstance(exc.stderr, str) else "TIMEOUT"

    wall_s = round(time.perf_counter() - t0, 3)
    peak_ram_mb = None
    if time_file and time_file.exists():
        txt = time_file.read_text(encoding="utf-8", errors="replace")
        m = re.search(r"Maximum resident set size \(kbytes\):\s*(\d+)", txt)
        if m:
            peak_ram_mb = round(int(m.group(1)) / 1024.0, 1)
        try:
            time_file.unlink()
        except OSError:
            pass

    return {
        "rc": rc,
        "wall_s": wall_s,
        "peak_ram_mb": peak_ram_mb,
        "timed_out": timed_out,
        "stdout": stdout,
        "stderr": stderr,
    }


def norm_twenty_path(raw: str | None) -> str:
    if not raw:
        return ""
    s = raw.replace("\\", "/").strip()
    idx = s.find("packages/")
    if idx != -1:
        return s[idx:]
    if s.startswith("./"):
        return s[2:]
    return s


def is_test_path(p: str) -> bool:
    pl = p.lower()
    return (
        ".spec." in pl
        or ".test." in pl
        or "/__tests__/" in pl
        or "/__test__/" in pl
        or "/test/" in pl
        or "/tests/" in pl
    )


# ---------------------------------------------------------------------------
# 10 Common L1-L3 Boundary Rules (evaluated identically on competitor DBs)
# ---------------------------------------------------------------------------
def eval_10_l1l3_rules(call_edges: list[tuple[str, str, str, str]]) -> dict:
    """
    Evaluate all 10 common L1-L3 call-graph boundary rules in a single pass.
    Each item in call_edges is (caller_path, caller_name, callee_path, callee_name).
    """
    counts = {f"SIG-CI-L3-{i:02d}": 0 for i in range(1, 11)}
    pr_patch_caught = False

    for cp, cn, tp, tn in call_edges:
        if not cp or not tp or is_test_path(cp):
            continue
        if cp.startswith("packages/twenty-server/src/engine/core-modules/") and tp.startswith("packages/twenty-server/src/modules/"):
            counts["SIG-CI-L3-01"] += 1
        if cp.startswith("packages/twenty-server/src/") and "/jobs/" in tp and tn == "handle":
            counts["SIG-CI-L3-02"] += 1
        if cp.startswith("packages/twenty-shared/") and (tp.startswith("packages/twenty-server/") or tp.startswith("packages/twenty-front/")):
            counts["SIG-CI-L3-03"] += 1
        if cp.startswith("packages/twenty-ui/") and (tp.startswith("packages/twenty-server/") or tp.startswith("packages/twenty-front/")):
            counts["SIG-CI-L3-04"] += 1
        if cp.startswith("packages/twenty-front/") and tp.startswith("packages/twenty-server/"):
            counts["SIG-CI-L3-05"] += 1
        if cp.startswith("packages/twenty-server/src/engine/metadata-modules/") and tp.startswith("packages/twenty-server/src/modules/"):
            counts["SIG-CI-L3-06"] += 1
        if cp.startswith("packages/twenty-server/src/database/") and (tp.endswith(".resolver.ts") or tp.endswith(".controller.ts")):
            counts["SIG-CI-L3-07"] += 1
        if cp.startswith("packages/twenty-server/src/engine/core-modules/billing/") and tp.startswith("packages/twenty-server/src/engine/core-modules/auth/"):
            counts["SIG-CI-L3-08"] += 1
            if cp == TARGET_REL_FILE and "assert-issuer-is-published" in tp:
                pr_patch_caught = True
        if cp.startswith("packages/twenty-server/src/") and cp.endswith(".resolver.ts") and tp.endswith(".resolver.ts") and cp != tp:
            counts["SIG-CI-L3-09"] += 1
        if cp.startswith("packages/twenty-server/src/engine/core-modules/") and "/utils/" in cp and (tp.endswith(".service.ts") or tp.endswith(".resolver.ts")):
            counts["SIG-CI-L3-10"] += 1

    return {
        "rules_evaluated": 10,
        "per_rule_counts": counts,
        "raw_violations_total": sum(counts.values()),
        "pr_patch_caught": pr_patch_caught,
    }


def load_competitor_calls(engine: str, db_path: Path) -> list[tuple[str, str, str, str]]:
    edges: list[tuple[str, str, str, str]] = []
    if not db_path.exists():
        return edges

    if engine == "graphify":
        g = json.loads(db_path.read_text(encoding="utf-8"))
        nodes = {
            n["id"]: (norm_twenty_path(n.get("source_file")), str(n.get("label") or ""))
            for n in g.get("nodes", [])
        }
        for l in g.get("links", g.get("edges", [])):
            if l.get("relation") in ("calls", "dispatches_to", "indirect_call"):
                s = nodes.get(l.get("source"))
                t = nodes.get(l.get("target"))
                if s and t:
                    edges.append((s[0], s[1], t[0], t[1]))
        return edges

    con = sqlite3.connect(str(db_path))
    try:
        if engine == "cbm":
            sql = """
                SELECT n1.file_path, n1.name, n2.file_path, n2.name
                FROM edges e
                JOIN nodes n1 ON n1.id = e.source_id
                JOIN nodes n2 ON n2.id = e.target_id
                WHERE e.type = 'CALLS'
            """
        elif engine == "spannercg":
            sql = """
                SELECT n1.file_path, n1.name, n2.file_path, n2.name
                FROM edges e
                JOIN nodes n1 ON n1.id = e.source
                JOIN nodes n2 ON n2.id = e.target
                WHERE e.kind = 'calls'
            """
        elif engine == "crg":
            sql = """
                SELECT n1.file_path, n1.name, n2.file_path, n2.name
                FROM edges e
                JOIN nodes n1 ON n1.qualified_name = e.source_qualified
                JOIN nodes n2 ON n2.qualified_name = e.target_qualified
                WHERE e.kind = 'CALLS'
            """
        elif engine == "repowise":
            sql = """
                SELECT n1.file_path, n1.name, n2.file_path, n2.name
                FROM graph_edges e
                JOIN graph_nodes n1 ON n1.node_id = e.source_node_id
                JOIN graph_nodes n2 ON n2.node_id = e.target_node_id
                WHERE e.edge_type IN ('calls', 'dispatches_to')
            """
        elif engine == "gortex":
            edge_cols = {r[1] for r in con.execute("PRAGMA table_info(edges)")}
            node_cols = {r[1] for r in con.execute("PRAGMA table_info(nodes)")}
            if "from_key" in edge_cols:
                vg_join = (
                    " AND n1.view_gen = e.view_gen AND n2.view_gen = e.view_gen"
                    if ("view_gen" in edge_cols and "view_gen" in node_cols)
                    else ""
                )
                sql = f"""
                    SELECT n1.file_path, n1.name, n2.file_path, n2.name
                    FROM edges e
                    JOIN symbol_ids s1 ON s1.key = e.from_key
                    JOIN symbol_ids s2 ON s2.key = e.to_key
                    JOIN nodes n1 ON n1.id = s1.text{vg_join.replace(' AND n2.view_gen = e.view_gen', '')}
                    JOIN nodes n2 ON n2.id = s2.text{vg_join.replace(' AND n1.view_gen = e.view_gen', '')}
                    WHERE lower(e.kind) LIKE '%call%'
                """
            else:
                sql = """
                    SELECT n1.file_path, n1.name, n2.file_path, n2.name
                    FROM edges e
                    JOIN nodes n1 ON n1.id = e.from_id
                    JOIN nodes n2 ON n2.id = e.to_id
                    WHERE lower(e.kind) LIKE '%call%'
                """
        else:
            return edges

        for cp, cn, tp, tn in con.execute(sql):
            edges.append((norm_twenty_path(cp), str(cn or ""), norm_twenty_path(tp), str(tn or "")))
    finally:
        con.close()
    return edges


def install_ce_gates_and_baselines(repo_dir: Path, lite_only: bool) -> int:
    ce_gates = repo_dir / ".ce" / "gates" / "ci"
    ce_baselines = repo_dir / ".ce" / "baselines"
    if ce_gates.exists():
        shutil.rmtree(ce_gates, ignore_errors=True)
    ce_gates.mkdir(parents=True, exist_ok=True)
    ce_baselines.mkdir(parents=True, exist_ok=True)

    pattern = "sig-ci-l3-*.yaml" if lite_only else "sig-ci-*.yaml"
    copied = 0
    for gf in sorted(GATES_DIR.glob(pattern)):
        shutil.copy2(gf, ce_gates / gf.name)
        copied += 1

    if BASELINES_DIR.exists():
        for bf in BASELINES_DIR.glob("SIG-CI-*.json"):
            if lite_only and not bf.name.startswith("SIG-CI-L3-"):
                continue
            shutil.copy2(bf, ce_baselines / bf.name)
    return copied


def parse_ce_sarif(sarif_text: str) -> dict:
    try:
        doc = json.loads(sarif_text)
    except Exception:
        return {"new_violations": -1, "rule_ids": [], "pr_patch_caught": False}
    results = []
    for run in doc.get("runs", []):
        results.extend(run.get("results", []))
    rule_ids = sorted({r.get("ruleId", "") for r in results})
    pr_caught = False
    for r in results:
        if r.get("ruleId") == "SIG-CI-L3-08":
            blob = json.dumps(r)
            if "billing-plan.service.ts" in blob or "assertIssuerIsPublishedOrThrow" in blob:
                pr_caught = True
    return {
        "new_violations": len(results),
        "rule_ids": rule_ids,
        "pr_patch_caught": pr_caught,
    }


def run_benchmark(engine: str, repo_dir: Path, keep_db: bool = False) -> dict:
    clean_repo_artifacts(repo_dir)
    revert_pr_patch(repo_dir)

    result: dict = {
        "engine": engine,
        "repo_commit": subprocess.run(
            ["git", "-C", str(repo_dir), "rev-parse", "--short", "HEAD"],
            capture_output=True, text=True
        ).stdout.strip(),
        "status": "ok",
        "cold_index_s": None,
        "gates_s": None,
        "total_ci_s": None,
        "peak_ram_mb": None,
        "disk_mb": None,
        "l1l3_expressible": 0,
        "l4_expressible": 0,
        "total_expressible": 0,
        "gate_mode": "none",
        "native_ratchet": False,
        "native_sarif": False,
        "diy_glue_loc": 0,
        "pr_patch_caught": False,
        "violations_reported": None,
        "notes": "",
    }

    apply_pr_patch(repo_dir)
    try:
        if engine in ("ce_full", "ce_lite"):
            ce_bin = resolve_bin("CE_BIN", "ce", "ce.exe")
            if not ce_bin:
                result["status"] = "missing_binary"
                return result
            lite_only = engine == "ce_lite"

            # Phase 1: Cold scan
            scan_cmd = [ce_bin, "scan", ".", "--init", "--clear", "--progress", "quiet"]
            if lite_only:
                scan_cmd = [ce_bin, "scan", ".", "--init", "--clear", "--max-layer", "3", "--profile", "arch", "--progress", "quiet"]
            scan_res = run_timed(scan_cmd, cwd=repo_dir)
            result["cold_index_s"] = scan_res["wall_s"]
            result["peak_ram_mb"] = scan_res["peak_ram_mb"]
            result["disk_mb"] = round(dir_size_bytes(repo_dir / ".ce" / "graph.db") / (1024 * 1024), 1)
            if scan_res["rc"] != 0:
                result["status"] = "timeout" if scan_res["timed_out"] else f"scan_error_{scan_res['rc']}"
                result["notes"] = (scan_res["stderr"] or scan_res["stdout"])[-300:]
                return result

            # Copy committed 20 gates + ratchet baselines into .ce/
            n_gates = install_ce_gates_and_baselines(repo_dir, lite_only=lite_only)

            # Phase 2: Native CI gate check with SARIF output
            gate_res = run_timed([ce_bin, "gate", "check", "--format", "sarif"], cwd=repo_dir, timeout=300)
            result["gates_s"] = gate_res["wall_s"]
            result["total_ci_s"] = round(result["cold_index_s"] + result["gates_s"], 3)
            sarif = parse_ce_sarif(gate_res["stdout"])
            result["l1l3_expressible"] = 10
            result["l4_expressible"] = 0 if lite_only else 10
            result["total_expressible"] = n_gates
            result["gate_mode"] = "native_yaml_cypher"
            result["native_ratchet"] = True
            result["native_sarif"] = True
            result["diy_glue_loc"] = 0
            result["pr_patch_caught"] = sarif["pr_patch_caught"]
            result["violations_reported"] = sarif["new_violations"]
            result["gate_exit_code"] = gate_res["rc"]
            result["triggered_rules"] = sarif["rule_ids"]
            return result

        if engine == "ripwire":
            rw_bin = resolve_bin("RIPWIRE_BIN", "ripwire", "ripwire.exe")
            if not rw_bin:
                result["status"] = "missing_binary"
                return result
            cache_file = Path("/tmp/bench_ripwire_twenty.bin") if os.name == "posix" else (repo_dir / ".ripwire.bin")
            if cache_file.exists():
                cache_file.unlink()
            scan_res = run_timed([rw_bin, ".", f"--cache={cache_file}", "--json"], cwd=repo_dir)
            result["cold_index_s"] = scan_res["wall_s"]
            result["peak_ram_mb"] = scan_res["peak_ram_mb"]
            result["disk_mb"] = round(dir_size_bytes(cache_file) / (1024 * 1024), 1)
            if scan_res["rc"] != 0:
                result["status"] = "timeout" if scan_res["timed_out"] else f"scan_error_{scan_res['rc']}"
                result["notes"] = (scan_res["stderr"] or scan_res["stdout"])[-300:]
                return result
            # Run ripwire's native edit-check on the modified file (no custom boundary rules exist)
            chk_res = run_timed([rw_bin, "--edit-check", TARGET_REL_FILE, f"--cache={cache_file}", "--json"], cwd=repo_dir, timeout=120)
            result["gates_s"] = chk_res["wall_s"]
            result["total_ci_s"] = round(result["cold_index_s"] + result["gates_s"], 3)
            result["gate_mode"] = "edit_quality_only"
            result["l1l3_expressible"] = 0
            result["l4_expressible"] = 0
            result["total_expressible"] = 0
            result["pr_patch_caught"] = False
            result["notes"] = "Flat binary cache; supports --edit-check / --quality-delta only, no custom architectural boundary gates or queryable DB."
            if cache_file.exists() and not keep_db:
                cache_file.unlink()
            return result

        # Queryable competitors (SQLite or JSON DB + DIY Python L1-L3 gate script)
        db_path: Path | None = None
        if engine == "cbm":
            cbm_bin = resolve_bin("CBM_BIN", "codebase-memory-mcp", "codebase-memory-mcp.exe")
            if not cbm_bin:
                result["status"] = "missing_binary"
                return result
            cbm_cache = Path.home() / ".cache" / "codebase-memory-mcp"
            cname = "ci_bench_twenty"
            for suf in ("", "-wal", "-shm"):
                p = cbm_cache / f"{cname}.db{suf}"
                if p.exists():
                    p.unlink()
            scan_res = run_timed(
                [cbm_bin, "cli", "index_repository", "--repo-path", str(repo_dir), "--name", cname, "--mode", "full"],
                cwd=repo_dir,
            )
            db_path = cbm_cache / f"{cname}.db"
            disk_bytes = sum(dir_size_bytes(cbm_cache / f"{cname}.db{s}") for s in ("", "-wal", "-shm"))
        elif engine == "spannercg":
            scg_js = os.environ.get("SPANNERCG_JS")
            scg_bin = resolve_bin("SPANNERCG_BIN", "spannercg", "codegraph")
            if scg_js:
                cmd = ["node", "--liftoff-only", scg_js, "index", "--force", "--quiet", "."]
            elif scg_bin:
                cmd = [scg_bin, "index", "--force", "--quiet", "."]
            else:
                result["status"] = "missing_binary"
                return result
            scan_res = run_timed(cmd, cwd=repo_dir)
            sdir = repo_dir / ".spannercg"
            dbs = (list(sdir.glob("*.db")) + list(sdir.glob("*.sqlite"))) if sdir.exists() else []
            db_path = dbs[0] if dbs else None
            disk_bytes = dir_size_bytes(sdir)
        elif engine == "crg":
            crg_bin = resolve_bin("CRG_BIN", "code-review-graph", "code-review-graph.exe")
            if not crg_bin:
                result["status"] = "missing_binary"
                return result
            scan_res = run_timed([crg_bin, "build", "--repo", "."], cwd=repo_dir)
            db_path = repo_dir / ".code-review-graph" / "graph.db"
            disk_bytes = dir_size_bytes(repo_dir / ".code-review-graph")
        elif engine == "repowise":
            rw_bin = resolve_bin("REPOWISE_BIN", "repowise", "repowise.exe")
            if not rw_bin:
                result["status"] = "missing_binary"
                return result
            scan_res = run_timed(
                [
                    rw_bin, "init", ".", "--yes", "--no-prose", "--mode", "fast",
                    "--no-editor-setup", "--no-workspace", "--no-cost-tracking", "--no-hook", "--no-distill-hook",
                ],
                cwd=repo_dir,
            )
            db_path = repo_dir / ".repowise" / "wiki.db"
            disk_bytes = dir_size_bytes(repo_dir / ".repowise")
        elif engine == "graphify":
            gfy_py = os.environ.get("GRAPHIFY_PY") or sys.executable
            env = os.environ.copy()
            env["GRAPHIFY_NO_TIPS"] = "1"
            env["GRAPHIFY_NO_CTA"] = "1"
            scan_res = run_timed([gfy_py, "-m", "graphify", "extract", ".", "--code-only", "--force"], cwd=repo_dir, env=env)
            db_path = repo_dir / "graphify-out" / "graph.json"
            disk_bytes = dir_size_bytes(repo_dir / "graphify-out")
        elif engine == "gortex":
            gx_bin = resolve_bin("GORTEX_BIN", "gortex", "gortex.exe")
            if not gx_bin:
                result["status"] = "missing_binary"
                return result
            subprocess.run([gx_bin, "daemon", "stop"], capture_output=True, timeout=20)
            db_path = Path("/tmp/bench_gortex_twenty.sqlite") if os.name == "posix" else (repo_dir / ".gortex.sqlite")
            for suf in ("", "-wal", "-shm"):
                p = Path(str(db_path) + suf)
                if p.exists():
                    p.unlink()
            subprocess.run(
                [gx_bin, "daemon", "start", "--detach", "--backend-path", str(db_path), "--no-progress"],
                capture_output=True, timeout=30,
            )
            time.sleep(1.5)
            scan_res = run_timed(
                [gx_bin, "track", ".", "--wait", "--wait-timeout", "30m", "--loading-wait", "30m", "--no-progress"],
                cwd=repo_dir,
                timeout=COLD_TIMEOUT_SEC,
            )
            if os.name == "posix":
                daemon_hwm_mb = None
                for proc_dir in Path("/proc").iterdir():
                    if not proc_dir.name.isdigit():
                        continue
                    try:
                        cmd_txt = (proc_dir / "cmdline").read_bytes().decode("utf-8", errors="ignore")
                        if "gortex" in cmd_txt and "daemon" in cmd_txt:
                            st = (proc_dir / "status").read_text(encoding="utf-8", errors="ignore")
                            m = re.search(r"VmHWM:\s*(\d+)\s*kB", st)
                            if m:
                                val = round(int(m.group(1)) / 1024.0, 1)
                                daemon_hwm_mb = max(daemon_hwm_mb or 0.0, val)
                    except OSError:
                        pass
                if daemon_hwm_mb is not None:
                    scan_res["peak_ram_mb"] = daemon_hwm_mb
            subprocess.run([gx_bin, "daemon", "stop"], capture_output=True, timeout=20)
            disk_bytes = sum(dir_size_bytes(Path(str(db_path) + s)) for s in ("", "-wal", "-shm"))
        else:
            result["status"] = f"unknown_engine_{engine}"
            return result

        result["cold_index_s"] = scan_res["wall_s"]
        result["peak_ram_mb"] = scan_res["peak_ram_mb"]
        result["disk_mb"] = round(disk_bytes / (1024 * 1024), 1)
        if scan_res["rc"] != 0 or db_path is None or not db_path.exists():
            result["status"] = "timeout" if scan_res["timed_out"] else f"scan_error_{scan_res['rc']}"
            result["notes"] = (scan_res["stderr"] or scan_res["stdout"])[-300:]
            return result

        # Phase 2: DIY Python script evaluating all 10 common L1-L3 boundary gates directly on DB/JSON
        t_g0 = time.perf_counter()
        call_edges = load_competitor_calls(engine, db_path)
        ev = eval_10_l1l3_rules(call_edges)
        gates_s = round(time.perf_counter() - t_g0, 3)

        result["gates_s"] = gates_s
        result["total_ci_s"] = round(result["cold_index_s"] + gates_s, 3)
        result["gate_mode"] = "diy_json_script" if engine == "graphify" else "diy_sqlite_script"
        result["l1l3_expressible"] = 10
        result["l4_expressible"] = 0
        result["total_expressible"] = 10
        result["diy_glue_loc"] = 85
        result["pr_patch_caught"] = ev["pr_patch_caught"]
        result["violations_reported"] = ev["raw_violations_total"]
        result["per_rule_counts"] = ev["per_rule_counts"]
        result["call_edges_loaded"] = len(call_edges)
        return result
    finally:
        revert_pr_patch(repo_dir)
        if not keep_db:
            clean_repo_artifacts(repo_dir)


def generate_clean_baselines(repo_dir: Path) -> int:
    """One-time helper to generate clean ratchet baselines on unmodified twenty @ 12e8fae4."""
    ce_bin = resolve_bin("CE_BIN", "ce", "ce.exe")
    if not ce_bin:
        raise RuntimeError("ce binary not found")
    revert_pr_patch(repo_dir)
    install_ce_gates_and_baselines(repo_dir, lite_only=False)
    scan_args = [ce_bin, "scan", ".", "--progress", "quiet"]
    if not (repo_dir / ".ce" / "graph.db").exists():
        scan_args = [ce_bin, "scan", ".", "--init", "--clear", "--progress", "quiet"]
    res = run_timed(scan_args, cwd=repo_dir)
    if res["rc"] != 0:
        raise RuntimeError(f"ce scan failed: {res['stderr']}")
    res = run_timed([ce_bin, "gate", "ratchet", "--update"], cwd=repo_dir, timeout=300)
    print(res["stdout"])
    if res["stderr"]:
        print(res["stderr"], file=sys.stderr)
    BASELINES_DIR.mkdir(parents=True, exist_ok=True)
    count = 0
    for bf in (repo_dir / ".ce" / "baselines").glob("SIG-CI-*.json"):
        shutil.copy2(bf, BASELINES_DIR / bf.name)
        count += 1
    return count


def main() -> int:
    ap = argparse.ArgumentParser(description="Single CI Run Benchmark (Cold Index + 20 Architectural Gates)")
    ap.add_argument("--engine", default="ce_full", help="Engine: ce_full, ce_lite, ripwire, cbm, spannercg, crg, repowise, graphify, gortex")
    ap.add_argument("--repo", required=True, help="Path to twentyhq/twenty checkout (pinned at 12e8fae4)")
    ap.add_argument("--out", default="", help="Optional JSON output file path")
    ap.add_argument("--generate-baselines", action="store_true", help="Generate clean CE ratchet baselines on unmodified repo")
    ap.add_argument("--keep-db", action="store_true", help="Keep generated index artifacts after run")
    args = ap.parse_args()

    repo_dir = Path(args.repo).resolve()
    if args.generate_baselines:
        n = generate_clean_baselines(repo_dir)
        print(f"Generated {n} clean ratchet baseline files -> {BASELINES_DIR}")
        return 0

    res = run_benchmark(args.engine, repo_dir, keep_db=args.keep_db)
    print(json.dumps(res, indent=2))
    if args.out:
        out_p = Path(args.out).resolve()
        out_p.parent.mkdir(parents=True, exist_ok=True)
        out_p.write_text(json.dumps(res, indent=2) + "\n", encoding="utf-8")
    return 0


if __name__ == "__main__":
    sys.exit(main())
