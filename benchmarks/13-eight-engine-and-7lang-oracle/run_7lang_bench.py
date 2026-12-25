#!/usr/bin/env python3
"""
Portable 7-Language Compiler/Runtime Call-Graph Oracle Benchmark.

Evaluates Precision, Recall, and F1 across 7 queryable code-graph engines
against 7 independent compiler/runtime ground-truth oracles (4,390 direct
production calls across 539 production source files):
  - Go         (gin-gonic/gin @ fb80bbd)             — go/types
  - TypeScript (honojs/hono @ 4e045df)               — tsc TypeChecker API
  - Rust       (serde-rs/json @ fb0e084)             — rustc --emit=mir
  - C#         (FluentValidation @ 5903fa6)          — Roslyn SemanticModel
  - Java       (google/gson @ e44a74a)               — javac 21 bytecode
  - Kotlin     (square/kotlinpoet @ 8d0b453)         — kotlinc bytecode
  - Python     (pallets/flask @ 49943b5)             — pytest + sys.setprofile + AST

Usage:
  # 1. Clone all 7 pinned repositories and benchmark CodeExplorer Full & Lite:
  python run_7lang_bench.py --clone --engines ce,ce_lite

  # 2. Run any subset of installed engines (auto-discovered on PATH or via env vars):
  python run_7lang_bench.py --engines ce,ce_lite,cbm,spannercg,repowise,crg,graphify,gortex

  # 3. Score already-indexed DBs without re-indexing:
  python run_7lang_bench.py --score-only --dbs-dir ./.dbs
"""
from __future__ import annotations

import argparse
import json
import os
import shutil
import sqlite3
import subprocess
import sys
import time
from pathlib import Path

if hasattr(sys.stdout, "reconfigure"):
    sys.stdout.reconfigure(encoding="utf-8")

ROOT = Path(__file__).resolve().parent
GT_DIR = ROOT / "groundtruth"

REPOS_SPEC = [
    ("go", "gin", "https://github.com/gin-gonic/gin.git", "fb80bbd", "gin_go_oracle.json"),
    ("typescript", "hono", "https://github.com/honojs/hono.git", "4e045df", "hono_ts_oracle.json"),
    ("rust", "serde_json", "https://github.com/serde-rs/json.git", "fb0e084", "serde_json_rust_oracle.json"),
    ("csharp", "fluentvalidation", "https://github.com/FluentValidation/FluentValidation.git", "5903fa6", "fluentvalidation_csharp_oracle.json"),
    ("java", "gson", "https://github.com/google/gson.git", "e44a74a", "gson_java_oracle.json"),
    ("kotlin", "kotlinpoet", "https://github.com/square/kotlinpoet.git", "8d0b453", "kotlinpoet_kotlin_oracle.json"),
    ("python", "flask", "https://github.com/pallets/flask.git", "49943b5", "flask_python_oracle.json"),
]

DOT_DIRS = [".ce", ".repowise", ".spannercg", "graphify-out", ".code-review-graph", ".codebase-memory"]
SRC_EXTS = (".go", ".ts", ".tsx", ".rs", ".cs", ".java", ".kt", ".py")


def resolve_bin(env_var: str, *candidates: str) -> str | None:
    if os.environ.get(env_var):
        return os.environ[env_var]
    for c in candidates:
        found = shutil.which(c)
        if found:
            return found
    return None


def clean_repo(repo_dir: Path):
    for d in DOT_DIRS:
        p = repo_dir / d
        if p.exists():
            shutil.rmtree(p, ignore_errors=True)


def run_cmd(cmd, cwd=None, env=None, timeout=240):
    t0 = time.perf_counter()
    try:
        p = subprocess.run(
            cmd,
            cwd=str(cwd) if cwd else None,
            env=env,
            stdout=subprocess.PIPE,
            stderr=subprocess.STDOUT,
            text=True,
            encoding="utf-8",
            errors="replace",
            timeout=timeout,
        )
        return p.returncode, round(time.perf_counter() - t0, 2), (p.stdout or "")[-400:]
    except subprocess.TimeoutExpired:
        return -1, round(time.perf_counter() - t0, 2), "TIMEOUT"


def clone_pinned_repos(repos_dir: Path, selected_langs: set[str]):
    repos_dir.mkdir(parents=True, exist_ok=True)
    for lang, repo_name, url, commit, _ in REPOS_SPEC:
        if lang not in selected_langs:
            continue
        dest = repos_dir / repo_name
        if not dest.exists():
            print(f"[clone] {repo_name} ({url}) -> {dest}", flush=True)
            subprocess.run(["git", "clone", "--quiet", url, str(dest)], check=True)
        print(f"[checkout] {repo_name} @ {commit}", flush=True)
        subprocess.run(["git", "-C", str(dest), "checkout", "--quiet", commit], check=True)


def stop_gortex(gortex_bin: str):
    try:
        subprocess.run([gortex_bin, "daemon", "stop"], capture_output=True, timeout=20)
    except Exception:
        pass
    time.sleep(0.3)


def wait_gortex_ready(gortex_bin: str, max_s=45):
    t0 = time.perf_counter()
    while time.perf_counter() - t0 < max_s:
        p = subprocess.run([gortex_bin, "daemon", "status"], capture_output=True)
        if p.returncode == 0:
            return True
        time.sleep(0.4)
    return False


def index_engine(engine: str, lang: str, repo_name: str, repo_dir: Path, out_dir: Path):
    out_dir.mkdir(parents=True, exist_ok=True)
    clean_repo(repo_dir)

    if engine in ("ce", "ce_lite"):
        ce_bin = resolve_bin("CE_BIN", "ce", "ce.exe")
        if not ce_bin:
            return -127, 0.0, "ce binary not found (set CE_BIN or install ce on PATH)"
        if engine == "ce":
            cmd = [ce_bin, "scan", str(repo_dir), "--init", "--clear", "--progress", "quiet"]
            out_name = "ce-full.db"
        else:
            cmd = [ce_bin, "scan", str(repo_dir), "--init", "--clear", "--max-layer", "3", "--profile", "arch", "--progress", "quiet"]
            out_name = "ce-lite.db"
        rc, dt, out = run_cmd(cmd)
        db = repo_dir / ".ce" / "graph.db"
        if db.exists():
            shutil.copy2(db, out_dir / out_name)
        clean_repo(repo_dir)
        return rc, dt, out

    if engine == "cbm":
        cbm_bin = resolve_bin("CBM_BIN", "codebase-memory-mcp", "codebase-memory-mcp.exe")
        if not cbm_bin:
            return -127, 0.0, "codebase-memory-mcp not found (set CBM_BIN)"
        cbm_cache = Path.home() / ".cache" / "codebase-memory-mcp"
        cname = f"o7_{lang}_{repo_name}"
        for suf in ("", "-wal", "-shm"):
            p = cbm_cache / f"{cname}.db{suf}"
            if p.exists():
                p.unlink()
        env = os.environ.copy()
        env.pop("CBM_CACHE_DIR", None)
        rc, dt, out = run_cmd(
            [cbm_bin, "cli", "index_repository", "--repo-path", str(repo_dir), "--name", cname, "--mode", "full"],
            env=env,
        )
        db = cbm_cache / f"{cname}.db"
        if db.exists():
            shutil.copy2(db, out_dir / "cbm.db")
        clean_repo(repo_dir)
        return rc, dt, out

    if engine == "spannercg":
        scg_js = os.environ.get("SPANNERCG_JS")
        scg_bin = resolve_bin("SPANNERCG_BIN", "spannercg", "codegraph")
        if scg_js:
            cmd = ["node", "--liftoff-only", scg_js, "index", "--force", "--quiet", str(repo_dir)]
        elif scg_bin:
            cmd = [scg_bin, "index", "--force", "--quiet", str(repo_dir)]
        else:
            return -127, 0.0, "spannercg not found (set SPANNERCG_JS or SPANNERCG_BIN)"
        rc, dt, out = run_cmd(cmd, cwd=repo_dir)
        sdir = repo_dir / ".spannercg"
        dbs = list(sdir.glob("*.db")) + list(sdir.glob("*.sqlite")) if sdir.exists() else []
        if dbs:
            shutil.copy2(dbs[0], out_dir / "spannercg.db")
        clean_repo(repo_dir)
        return rc, dt, out

    if engine == "repowise":
        rw_bin = resolve_bin("REPOWISE_BIN", "repowise", "repowise.exe")
        if not rw_bin:
            return -127, 0.0, "repowise not found (set REPOWISE_BIN)"
        rc, dt, out = run_cmd(
            [
                rw_bin, "init", str(repo_dir),
                "--yes", "--no-prose", "--mode", "fast",
                "--no-editor-setup", "--no-workspace",
                "--no-cost-tracking", "--no-hook", "--no-distill-hook",
            ],
            cwd=repo_dir,
        )
        db = repo_dir / ".repowise" / "wiki.db"
        if db.exists():
            shutil.copy2(db, out_dir / "repowise.db")
        clean_repo(repo_dir)
        return rc, dt, out

    if engine == "crg":
        crg_bin = resolve_bin("CRG_BIN", "code-review-graph", "code-review-graph.exe")
        if not crg_bin:
            return -127, 0.0, "code-review-graph not found (set CRG_BIN)"
        rc, dt, out = run_cmd([crg_bin, "build", "--repo", str(repo_dir)], cwd=repo_dir)
        db = repo_dir / ".code-review-graph" / "graph.db"
        if db.exists():
            shutil.copy2(db, out_dir / "crg.db")
        clean_repo(repo_dir)
        return rc, dt, out

    if engine == "graphify":
        gfy_py = os.environ.get("GRAPHIFY_PY") or sys.executable
        env = os.environ.copy()
        env["GRAPHIFY_NO_TIPS"] = "1"
        env["GRAPHIFY_NO_CTA"] = "1"
        rc, dt, out = run_cmd(
            [gfy_py, "-m", "graphify", "extract", str(repo_dir), "--code-only", "--force"],
            cwd=repo_dir,
            env=env,
        )
        gjson = repo_dir / "graphify-out" / "graph.json"
        if gjson.exists():
            shutil.copy2(gjson, out_dir / "graphify.json")
        clean_repo(repo_dir)
        return rc, dt, out

    if engine == "gortex":
        gx_bin = resolve_bin("GORTEX_BIN", "gortex", "gortex.exe")
        if not gx_bin:
            return -127, 0.0, "gortex not found (set GORTEX_BIN)"
        stop_gortex(gx_bin)
        cfg = Path.home() / ".gortex" / "config.yaml"
        if cfg.exists():
            cfg.unlink()
        db_path = out_dir / "gortex.sqlite"
        for suf in ("", "-wal", "-shm"):
            p = Path(str(db_path) + suf)
            if p.exists():
                p.unlink()
        subprocess.run(
            [gx_bin, "daemon", "start", "--detach", "--backend-path", str(db_path), "--no-progress"],
            capture_output=True,
            timeout=30,
        )
        if not wait_gortex_ready(gx_bin, 45):
            stop_gortex(gx_bin)
            return -2, 0.0, "daemon_not_ready"
        rc, dt, out = run_cmd(
            [gx_bin, "track", str(repo_dir), "--wait", "--wait-timeout", "4m", "--loading-wait", "4m", "--no-progress"],
            cwd=repo_dir,
            timeout=260,
        )
        stop_gortex(gx_bin)
        clean_repo(repo_dir)
        return rc, dt, out

    return -1, 0.0, f"unknown engine: {engine}"


def make_normalizers(repo_name: str, repo_dir: Path, prod_files: set[str]):
    repo_prefix_l = repo_dir.as_posix().lower().rstrip("/") + "/"
    repo_name_l = repo_name.lower() + "/"
    prod_by_low = {p.lower(): p for p in prod_files}

    def norm_path(p: str) -> str:
        if not p:
            return ""
        s = p.replace("\\", "/").strip()
        sl = s.lower()
        if sl.startswith(repo_prefix_l):
            s = s[len(repo_prefix_l):]
            sl = s.lower()
        # Handle DBs moved across machines by matching any `/<repo_name>/<prod_file>` suffix
        marker = "/" + repo_name_l
        pos = sl.find(marker)
        while pos != -1:
            tail = s[pos + len(marker):]
            if tail.lower() in prod_by_low:
                return prod_by_low[tail.lower()]
            pos = sl.find(marker, pos + 1)
        if sl.startswith("./"):
            s = s[2:]
            sl = s.lower()
        if sl.startswith(repo_name_l) and sl[len(repo_name_l):] in prod_by_low:
            s = s[len(repo_name_l):]
            sl = s.lower()
        return prod_by_low.get(sl, s)

    def bare_name(n: str) -> str:
        if not n:
            return ""
        s = n.strip()
        if s.endswith("()"):
            s = s[:-2]
        if "<" in s and not s.startswith("<"):
            s = s.split("<", 1)[0]
        if "::" in s:
            s = s.rsplit("::", 1)[-1]
        if "." in s:
            s = s.rsplit(".", 1)[-1]
        if "/" in s:
            s = s.rsplit("/", 1)[-1]
        return s.strip()

    return norm_path, bare_name


def load_ce(db_path: Path, prod_files, norm_path, bare_name):
    if not db_path.exists():
        return set()
    con = sqlite3.connect(str(db_path))
    fn_file = {}
    for fn_nid, fpath in con.execute("""
        SELECT e.from_id, f.path FROM edges e JOIN nodes f ON f.nid = e.to_id
        WHERE e.kind = 42 AND f.path IS NOT NULL
    """):
        fn_file[fn_nid] = norm_path(fpath)
    fn_info = {}
    for nid, kind, name, path, fpath in con.execute("SELECT nid, kind, name, path, file_path FROM nodes"):
        fp = fn_file.get(nid) or norm_path(fpath or path or "")
        fn_info[nid] = (kind, fp, bare_name(name or ""))
    edges = set()
    for fid, tid in con.execute("SELECT from_id, to_id FROM edges WHERE kind = 1"):
        if fid in fn_info and tid in fn_info:
            fk, ffp, fn = fn_info[fid]
            tk, tfp, tn = fn_info[tid]
            if ffp in prod_files and tfp in prod_files and fn and tn and fk == 15 and tk == 15:
                edges.add((ffp, fn, tfp, tn))
    con.close()
    return edges


def load_spannercg(db_path: Path, prod_files, norm_path, bare_name):
    if not db_path.exists():
        return set()
    con = sqlite3.connect(str(db_path))
    edges = set()
    try:
        for ffp, fn, tfp, tn in con.execute("""
            SELECT n1.file_path, n1.name, n2.file_path, n2.name
            FROM edges e JOIN nodes n1 ON n1.id = e.source JOIN nodes n2 ON n2.id = e.target
            WHERE e.kind = 'calls'
        """):
            ffp, tfp = norm_path(ffp), norm_path(tfp)
            if ffp in prod_files and tfp in prod_files:
                fn, tn = bare_name(fn), bare_name(tn)
                if fn and tn:
                    edges.add((ffp, fn, tfp, tn))
    except Exception:
        pass
    con.close()
    return edges


def load_cbm(db_path: Path, prod_files, norm_path, bare_name):
    if not db_path.exists():
        return set()
    con = sqlite3.connect(str(db_path))
    edges = set()
    try:
        for ffp, flab, fn, tfp, tlab, tn in con.execute("""
            SELECT n1.file_path, n1.label, n1.name, n2.file_path, n2.label, n2.name
            FROM edges e JOIN nodes n1 ON n1.id = e.source_id JOIN nodes n2 ON n2.id = e.target_id
            WHERE e.type = 'CALLS'
        """):
            ffp, tfp = norm_path(ffp), norm_path(tfp)
            if ffp in prod_files and tfp in prod_files:
                if flab == "File" or (fn and fn.lower().endswith(SRC_EXTS)):
                    continue
                fn, tn = bare_name(fn), bare_name(tn)
                if fn and tn:
                    edges.add((ffp, fn, tfp, tn))
    except Exception:
        pass
    con.close()
    return edges


def load_repowise(db_path: Path, prod_files, norm_path, bare_name):
    if not db_path.exists():
        return set()
    con = sqlite3.connect(str(db_path))
    edges = set()
    try:
        for ffp, fn, tfp, tn in con.execute("""
            SELECT n1.file_path, n1.name, n2.file_path, n2.name
            FROM graph_edges e
            JOIN graph_nodes n1 ON n1.node_id = e.source_node_id
            JOIN graph_nodes n2 ON n2.node_id = e.target_node_id
            WHERE e.edge_type IN ('calls', 'dispatches_to')
        """):
            ffp, tfp = norm_path(ffp), norm_path(tfp)
            if ffp in prod_files and tfp in prod_files:
                fn, tn = bare_name(fn), bare_name(tn)
                if fn and tn:
                    edges.add((ffp, fn, tfp, tn))
    except Exception:
        pass
    con.close()
    return edges


def load_crg(db_path: Path, prod_files, norm_path, bare_name):
    if not db_path.exists():
        return set()
    con = sqlite3.connect(str(db_path))
    edges = set()
    try:
        for ffp, fn, tfp, tn in con.execute("""
            SELECT n1.file_path, n1.name, n2.file_path, n2.name
            FROM edges e
            JOIN nodes n1 ON n1.qualified_name = e.source_qualified
            JOIN nodes n2 ON n2.qualified_name = e.target_qualified
            WHERE e.kind = 'CALLS'
        """):
            ffp, tfp = norm_path(ffp), norm_path(tfp)
            if ffp in prod_files and tfp in prod_files:
                fn, tn = bare_name(fn), bare_name(tn)
                if fn and tn:
                    edges.add((ffp, fn, tfp, tn))
    except Exception:
        pass
    con.close()
    return edges


def load_graphify(json_path: Path, prod_files, norm_path, bare_name):
    if not json_path.exists():
        return set()
    try:
        g = json.loads(json_path.read_text(encoding="utf-8"))
    except Exception:
        return set()
    nodes = {}
    for n in g.get("nodes", []):
        nodes[n["id"]] = (norm_path(n.get("source_file", "")), bare_name(n.get("label", "")))
    edges = set()
    for l in g.get("links", g.get("edges", [])):
        if l.get("relation") in ("calls", "dispatches_to", "indirect_call"):
            s = nodes.get(l.get("source"))
            t = nodes.get(l.get("target"))
            if s and t and s[0] in prod_files and t[0] in prod_files and s[1] and t[1]:
                edges.add((s[0], s[1], t[0], t[1]))
    return edges


def load_gortex(db_path: Path, prod_files, norm_path, bare_name):
    if not db_path.exists():
        return set()
    con = sqlite3.connect(str(db_path))
    edges = set()
    try:
        for ffp, fn, tfp, tn in con.execute("""
            SELECT n1.file_path, n1.name, n2.file_path, n2.name
            FROM edges e JOIN nodes n1 ON n1.id = e.from_id JOIN nodes n2 ON n2.id = e.to_id
            WHERE lower(e.kind) LIKE '%call%'
        """):
            ffp, tfp = norm_path(ffp), norm_path(tfp)
            if ffp in prod_files and tfp in prod_files:
                fn, tn = bare_name(fn), bare_name(tn)
                if fn and tn:
                    edges.add((ffp, fn, tfp, tn))
    except Exception:
        pass
    con.close()
    return edges


ENGINE_ORDER = [
    ("ce", "CodeExplorer Full", "ce-full.db", load_ce),
    ("ce_lite", "CodeExplorer Lite", "ce-lite.db", load_ce),
    ("cbm", "CBM", "cbm.db", load_cbm),
    ("spannercg", "SpannerCG", "spannercg.db", load_spannercg),
    ("repowise", "repowise", "repowise.db", load_repowise),
    ("crg", "code-review-graph", "crg.db", load_crg),
    ("graphify", "Graphify", "graphify.json", load_graphify),
    ("gortex", "gortex", "gortex.sqlite", load_gortex),
]


def main():
    ap = argparse.ArgumentParser(description="7-Language Compiler Call-Graph Oracle Benchmark")
    ap.add_argument("--clone", action="store_true", help="Clone and checkout all selected pinned repositories into --repos-dir")
    ap.add_argument("--score-only", action="store_true", help="Skip indexing; score existing DBs in --dbs-dir")
    ap.add_argument("--engines", default="ce,ce_lite", help="Comma-separated engine keys or 'all'")
    ap.add_argument("--langs", default="all", help="Comma-separated language keys or 'all'")
    ap.add_argument("--repos-dir", default=str(ROOT / ".repos"), help="Directory containing cloned target repositories")
    ap.add_argument("--dbs-dir", default=str(ROOT / ".dbs"), help="Directory to store/read indexed engine databases")
    ap.add_argument("--out", default="", help="Optional path to save JSON scoring matrix")
    args = ap.parse_args()

    repos_dir = Path(args.repos_dir).resolve()
    dbs_dir = Path(args.dbs_dir).resolve()
    selected_engines = [e[0] for e in ENGINE_ORDER] if args.engines == "all" else [x.strip() for x in args.engines.split(",") if x.strip()]
    selected_langs = [l[0] for l in REPOS_SPEC] if args.langs == "all" else [x.strip() for x in args.langs.split(",") if x.strip()]

    if args.clone:
        clone_pinned_repos(repos_dir, set(selected_langs))

    timings: dict[str, dict] = {}
    if not args.score_only:
        for eng_key, eng_label, _, _ in ENGINE_ORDER:
            if eng_key not in selected_engines:
                continue
            print(f"\n=== Indexing with {eng_label} ===", flush=True)
            timings.setdefault(eng_key, {})
            for lang, repo_name, _, _, _ in REPOS_SPEC:
                if lang not in selected_langs:
                    continue
                repo_dir = repos_dir / repo_name
                if not repo_dir.exists():
                    print(f"  [SKIP] {repo_dir} not found (pass --clone to download pinned repos)", flush=True)
                    continue
                rc, dt, tail = index_engine(eng_key, lang, repo_name, repo_dir, dbs_dir / lang)
                timings[eng_key][lang] = {"rc": rc, "wall_s": dt}
                suffix = f" ({tail.splitlines()[-1][:60]})" if rc != 0 and tail else ""
                print(f"  {eng_label:18s} | {lang:10s} ({repo_name:16s}): {dt:6.2f}s | rc={rc}{suffix}", flush=True)

    # Score every engine with at least 1 DB present
    active_engines = [
        e for e in ENGINE_ORDER
        if any((dbs_dir / l[0] / e[2]).exists() for l in REPOS_SPEC if l[0] in selected_langs)
    ]
    if not active_engines:
        print(f"No indexed databases found under {dbs_dir}. Run without --score-only first.")
        return

    all_results = {}
    micro_totals = {e[0]: {"tp_dir": 0, "gt_dir": 0, "tp_all": 0, "emitted": 0, "f1_list": []} for e in active_engines}

    for lang, repo_name, _, _, oracle_fname in REPOS_SPEC:
        if lang not in selected_langs:
            continue
        oracle_path = GT_DIR / oracle_fname
        if not oracle_path.exists():
            continue
        oracle = json.loads(oracle_path.read_text(encoding="utf-8"))
        prod_files = set(oracle["prod_files"])
        norm_path, bare_name = make_normalizers(repo_name, repos_dir / repo_name, prod_files)

        def to_set(lst):
            return {
                (e["caller_file"], e["caller_name"], e["callee_file"], e["callee_name"])
                if isinstance(e, dict) else tuple(e)
                for e in lst
            }

        direct_gt = to_set(oracle.get("direct_calls", []))
        valid_prec = set(direct_gt)
        for k in ("interface_decls", "interface_impls", "func_value_refs"):
            valid_prec |= to_set(oracle.get(k, []))

        print(f"\n==================== {lang.upper()} ({repo_name}) | {len(prod_files)} files | {len(direct_gt)} direct GT | {len(valid_prec)} valid prec ====================")
        print(f"{'Engine':18s} | {'Time':>6s} | {'Emit':>5s} | {'TP(d)':>5s} | {'FP':>4s} | {'Recall':>7s} | {'Prec':>7s} | {'F1':>7s}")
        print("-" * 80)

        lang_rows = {}
        for eng_key, eng_label, fname, loader in active_engines:
            emitted = loader(dbs_dir / lang / fname, prod_files, norm_path, bare_name)
            tp_dir = emitted & direct_gt
            tp_all = emitted & valid_prec
            fp = emitted - valid_prec
            fn = direct_gt - emitted
            rec = (len(tp_dir) / len(direct_gt) * 100) if direct_gt else 0.0
            prec = (len(tp_all) / len(emitted) * 100) if emitted else 0.0
            f1 = (2 * prec * rec / (prec + rec)) if (prec + rec) > 0 else 0.0
            t_s = timings.get(eng_key, {}).get(lang, {}).get("wall_s", 0.0)
            print(f"{eng_label:18s} | {t_s:5.1f}s | {len(emitted):5d} | {len(tp_dir):5d} | {len(fp):4d} | {rec:6.1f}% | {prec:6.1f}% | {f1:6.1f}%")
            lang_rows[eng_key] = {
                "engine": eng_label,
                "wall_s": t_s,
                "emitted": len(emitted),
                "tp_direct": len(tp_dir),
                "tp_all": len(tp_all),
                "fp": len(fp),
                "fn": len(fn),
                "recall_pct": round(rec, 1),
                "precision_pct": round(prec, 1),
                "f1_pct": round(f1, 1),
            }
            micro_totals[eng_key]["tp_dir"] += len(tp_dir)
            micro_totals[eng_key]["gt_dir"] += len(direct_gt)
            micro_totals[eng_key]["tp_all"] += len(tp_all)
            micro_totals[eng_key]["emitted"] += len(emitted)
            micro_totals[eng_key]["f1_list"].append(f1)

        all_results[lang] = {
            "repo": repo_name,
            "oracle_kind": oracle.get("oracle_kind", "compiler"),
            "prod_files": len(prod_files),
            "direct_gt": len(direct_gt),
            "valid_prec": len(valid_prec),
            "engines": lang_rows,
        }

    print("\n" + "=" * 116)
    print("7-LANGUAGE CALL-GRAPH F1 MATRIX (Compiler / Runtime Oracles)")
    print("=" * 116)
    shown_langs = [l for l in REPOS_SPEC if l[0] in all_results]
    hdr = f"{'Engine':18s} | " + " | ".join(f"{l[0][:6]:>7s}" for l in shown_langs) + " | MacroF1 | MicroR | MicroP | MicroF1"
    print(hdr)
    print("-" * len(hdr))
    summary_matrix = {}
    for eng_key, eng_label, _, _ in active_engines:
        mt = micro_totals[eng_key]
        m_rec = (mt["tp_dir"] / mt["gt_dir"] * 100) if mt["gt_dir"] else 0.0
        m_prec = (mt["tp_all"] / mt["emitted"] * 100) if mt["emitted"] else 0.0
        m_f1 = (2 * m_rec * m_prec / (m_rec + m_prec)) if (m_rec + m_prec) else 0.0
        macro_f1 = sum(mt["f1_list"]) / len(mt["f1_list"]) if mt["f1_list"] else 0.0
        cells = [f"{all_results[l[0]]['engines'][eng_key]['f1_pct']:6.1f}%" for l in shown_langs]
        print(f"{eng_label:18s} | " + " | ".join(cells) + f" | {macro_f1:6.1f}% | {m_rec:5.1f}% | {m_prec:5.1f}% | {m_f1:6.1f}%")
        summary_matrix[eng_key] = {
            "engine": eng_label,
            "macro_f1_pct": round(macro_f1, 1),
            "micro_recall_pct": round(m_rec, 1),
            "micro_precision_pct": round(m_prec, 1),
            "micro_f1_pct": round(m_f1, 1),
            "total_emitted": mt["emitted"],
            "total_tp_direct": mt["tp_dir"],
            "total_gt_direct": mt["gt_dir"],
        }

    if args.out:
        out_path = Path(args.out).resolve()
        out_path.parent.mkdir(parents=True, exist_ok=True)
        out_path.write_text(json.dumps({"languages": all_results, "summary": summary_matrix}, indent=2), encoding="utf-8")
        print(f"\nSaved matrix -> {out_path}")


if __name__ == "__main__":
    main()
