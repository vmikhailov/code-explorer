#!/usr/bin/env python3
"""
Setup script for Case Study 14 (End-to-End Coding & Polyglot Audit Benchmark).

Prepares clean CodeExplorer (v2.5.10) indexes + ratcheted SIG-TWENTY-001..004 gates
and codebase-memory-mcp (CBM v0.13.0) indexes for:
  - twenty  (Track A coding tasks 1-3)
  - immich  (Track B polyglot audit task 4)
  - argo-cd (Track B Go blast-radius audit task 5)

Usage:
  python scripts/setup_workspace.py \
    --twenty /path/to/twenty \
    --immich /path/to/immich \
    --argocd /path/to/argo-cd \
    --ce-bin ce \
    --cbm-bin codebase-memory-mcp
"""
from __future__ import annotations

import argparse
import os
import shutil
import subprocess
import sys
import time
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
GATES_SRC = ROOT / "gates" / "architectural"


def run(cmd: list[str], cwd: Path | None = None, check: bool = True) -> tuple[int, float]:
    print(f"$ {' '.join(cmd)}", flush=True)
    t0 = time.perf_counter()
    p = subprocess.run(cmd, cwd=str(cwd) if cwd else None)
    dt = round(time.perf_counter() - t0, 2)
    print(f"  -> rc={p.returncode} ({dt}s)", flush=True)
    if check and p.returncode != 0:
        sys.exit(p.returncode)
    return p.returncode, dt


def setup_ce_repo(ce_bin: str, repo_dir: Path, install_twenty_gates: bool = False):
    print(f"\n=== CodeExplorer index: {repo_dir.name} ({repo_dir}) ===", flush=True)
    run([ce_bin, "scan", str(repo_dir), "--init", "--clear", "--progress", "quiet"])
    if install_twenty_gates:
        # Install the 4 SIG-TWENTY gates under .ce/gates/architectural and freeze baseline ratchet
        arch_dst = repo_dir / ".ce" / "gates" / "architectural"
        arch_dst.mkdir(parents=True, exist_ok=True)
        for yml in sorted(GATES_SRC.glob("*.yaml")):
            shutil.copy2(yml, arch_dst / yml.name)
        print("  Ratcheting SIG-TWENTY-001..004 baselines on unmodified twenty...", flush=True)
        run([ce_bin, "gate", "ratchet", "--update", "-d", str(repo_dir)])
        rc, _ = run([ce_bin, "gate", "check", "-d", str(repo_dir)], check=False)
        if rc != 0:
            print("WARNING: baseline ce gate check returned non-zero!", file=sys.stderr)


def setup_cbm_repo(cbm_bin: str, repo_dir: Path, project_name: str):
    print(f"\n=== CBM index: {project_name} ({repo_dir}) ===", flush=True)
    cbm_cache = Path.home() / ".cache" / "codebase-memory-mcp"
    for suf in ("", "-wal", "-shm"):
        p = cbm_cache / f"{project_name}.db{suf}"
        if p.exists():
            p.unlink()
    env = os.environ.copy()
    env.pop("CBM_CACHE_DIR", None)
    t0 = time.perf_counter()
    p = subprocess.run(
        [cbm_bin, "cli", "index_repository", "--repo-path", str(repo_dir), "--name", project_name, "--mode", "full"],
        env=env,
    )
    dt = round(time.perf_counter() - t0, 2)
    print(f"  -> rc={p.returncode} ({dt}s)", flush=True)
    if p.returncode != 0:
        sys.exit(p.returncode)


def main():
    ap = argparse.ArgumentParser(description="Prepare CE and CBM indexes for Case Study 14")
    ap.add_argument("--twenty", default="", help="Path to twentyhq/twenty @ 12e8fae4")
    ap.add_argument("--immich", default="", help="Path to immich-app/immich @ 2153d22")
    ap.add_argument("--argocd", default="", help="Path to argoproj/argo-cd @ 58eefc9")
    ap.add_argument("--ce-bin", default=os.environ.get("CE_BIN", "ce"), help="Path to CodeExplorer binary")
    ap.add_argument("--cbm-bin", default=os.environ.get("CBM_BIN", "codebase-memory-mcp"), help="Path to CBM binary")
    ap.add_argument("--skip-ce", action="store_true")
    ap.add_argument("--skip-cbm", action="store_true")
    args = ap.parse_args()

    targets = []
    if args.twenty:
        targets.append(("twenty", Path(args.twenty).resolve(), "bench14_twenty", True))
    if args.immich:
        targets.append(("immich", Path(args.immich).resolve(), "bench14_immich", False))
    if args.argocd:
        targets.append(("argocd", Path(args.argocd).resolve(), "bench14_argocd", False))

    if not targets:
        ap.error("Provide at least one of --twenty, --immich, --argocd")

    for _, rdir, cname, is_twenty in targets:
        if not rdir.exists():
            sys.exit(f"Repository path not found: {rdir}")
        if not args.skip_ce:
            setup_ce_repo(args.ce_bin, rdir, install_twenty_gates=is_twenty)
        if not args.skip_cbm:
            setup_cbm_repo(args.cbm_bin, rdir, cname)

    print("\nWorkspace setup complete.")


if __name__ == "__main__":
    main()
