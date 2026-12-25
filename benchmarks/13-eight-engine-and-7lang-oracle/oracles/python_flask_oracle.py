"""
Python dynamic runtime + static precision call-graph oracle on `pallets/flask`.
Runs flask's real pytest suite under `sys.setprofile` to collect 100% ground-truth executed
internal `(caller_file, caller_name, callee_file, callee_name)` calls inside `src/flask/**/*.py`,
and adds AST-verified internal call sites for Precision so valid unexecuted branches are not penalized.
"""
import ast
import json
import sys
from collections import defaultdict
from pathlib import Path

import pytest


def main():
    if len(sys.argv) < 3:
        print("usage: python_flask_oracle.py <flask_repo_dir> <out_json>")
        sys.exit(2)
    repo_dir = Path(sys.argv[1]).resolve()
    out_json = Path(sys.argv[2]).resolve()
    src_root = (repo_dir / "src" / "flask").resolve()
    sys.path.insert(0, str(repo_dir / "src"))

    prod_files = sorted(
        f.relative_to(repo_dir).as_posix()
        for f in src_root.rglob("*.py")
    )
    prod_files_set = set(prod_files)

    # Collect declared prod functions & methods via Python AST, tagging @property / decorator wrappers
    prod_funcs = []
    seen_funcs = set()
    funcs_by_name = defaultdict(set)
    property_funcs = set()   # (file, name) decorated with @property / @cached_property / @*.setter
    nested_wrappers = set()  # (file, name) inner functions inside decorators (e.g. wrapper_func)
    IMPLICIT_DUNDERS = {
        "__enter__", "__exit__", "__get__", "__set__", "__delete__",
        "__getattr__", "__getattribute__", "__setattr__", "__delattr__",
        "__getitem__", "__setitem__", "__delitem__", "__contains__",
        "__iter__", "__next__", "__len__", "__bool__", "__repr__", "__str__",
        "__eq__", "__ne__", "__lt__", "__le__", "__gt__", "__ge__", "__hash__",
        "__call__", "__aenter__", "__aexit__",
    }
    for rel in prod_files:
        tree = ast.parse((repo_dir / rel).read_text(encoding="utf-8", errors="replace"), filename=rel)

        class DeclScan(ast.NodeVisitor):
            def __init__(self):
                self.fn_depth = 0

            def visit_FunctionDef(self, node):
                if (rel, node.name) not in seen_funcs:
                    seen_funcs.add((rel, node.name))
                    prod_funcs.append({"file": rel, "name": node.name, "line": node.lineno})
                funcs_by_name[node.name].add(rel)
                for dec in node.decorator_list:
                    dname = ""
                    if isinstance(dec, ast.Name):
                        dname = dec.id
                    elif isinstance(dec, ast.Attribute):
                        dname = dec.attr
                    if dname in ("property", "cached_property", "setter", "deleter"):
                        property_funcs.add((rel, node.name))
                if self.fn_depth > 0:
                    nested_wrappers.add((rel, node.name))
                self.fn_depth += 1
                self.generic_visit(node)
                self.fn_depth -= 1

            visit_AsyncFunctionDef = visit_FunctionDef

        DeclScan().visit(tree)

    # Dynamic profiler: record every real call edge where BOTH caller and callee live in `src/flask`
    runtime_edges = {}
    implicit_runtime_edges = {}
    path_cache = {}

    def norm_code_file(filename: str):
        if filename in path_cache:
            return path_cache[filename]
        try:
            p = Path(filename).resolve()
            rel = p.relative_to(repo_dir).as_posix()
            res = rel if rel in prod_files_set else None
        except Exception:
            res = None
        path_cache[filename] = res
        return res

    def profiler(frame, event, arg):
        if event != "call":
            return
        callee_f = norm_code_file(frame.f_code.co_filename)
        if callee_f is None:
            return
        callee_n = frame.f_code.co_name
        if callee_n.startswith("<"):
            return
        caller = frame.f_back
        if caller is None:
            return
        caller_f = norm_code_file(caller.f_code.co_filename)
        if caller_f is None:
            return
        caller_n = caller.f_code.co_name
        if caller_n.startswith("<"):
            return
        key = (caller_f, caller_n, callee_f, callee_n)
        is_implicit = (
            (callee_f, callee_n) in property_funcs
            or (caller_f, caller_n) in nested_wrappers
            or (callee_f, callee_n) in nested_wrappers
            or callee_n in IMPLICIT_DUNDERS
            or caller_n in IMPLICIT_DUNDERS
        )
        bucket = implicit_runtime_edges if is_implicit else runtime_edges
        if key not in bucket:
            bucket[key] = {
                "caller_file": caller_f,
                "caller_name": caller_n,
                "callee_file": callee_f,
                "callee_name": callee_n,
                "line": caller.f_lineno,
                "kind": "implicit_runtime" if is_implicit else "direct",
            }

    sys.setprofile(profiler)
    try:
        rc = pytest.main(["-q", "--tb=no", str(repo_dir / "tests")])
    finally:
        sys.setprofile(None)
    print(f"pytest exit={rc}, dynamic internal edges={len(runtime_edges)}")

    # Static AST call-name validation set (for Precision on unexecuted branches / decorators / overrides)
    static_valid = {}
    for rel in prod_files:
        tree = ast.parse((repo_dir / rel).read_text(encoding="utf-8", errors="replace"), filename=rel)

        class Visitor(ast.NodeVisitor):
            def __init__(self):
                self.stack = []

            def visit_FunctionDef(self, node):
                self.stack.append(node.name)
                self.generic_visit(node)
                self.stack.pop()

            visit_AsyncFunctionDef = visit_FunctionDef

            def visit_Call(self, node):
                if self.stack:
                    caller_n = self.stack[-1]
                    callee_n = None
                    if isinstance(node.func, ast.Name):
                        callee_n = node.func.id
                    elif isinstance(node.func, ast.Attribute):
                        callee_n = node.func.attr
                    if callee_n and callee_n in funcs_by_name:
                        for tf in funcs_by_name[callee_n]:
                            k = (rel, caller_n, tf, callee_n)
                            if k not in runtime_edges and k not in static_valid:
                                static_valid[k] = {
                                    "caller_file": rel,
                                    "caller_name": caller_n,
                                    "callee_file": tf,
                                    "callee_name": callee_n,
                                    "line": node.lineno,
                                    "kind": "static_ast",
                                }
                self.generic_visit(node)

        Visitor().visit(tree)

    out = {
        "repo": repo_dir.name,
        "language": "python",
        "oracle_kind": "pytest-setprofile+ast",
        "prod_files": prod_files,
        "prod_funcs": sorted(prod_funcs, key=lambda x: (x["file"], x["line"])),
        "direct_calls": list(runtime_edges.values()),
        "interface_decls": list(implicit_runtime_edges.values()),
        "interface_impls": list(static_valid.values()),
        "func_value_refs": [],
    }
    out_json.parent.mkdir(parents=True, exist_ok=True)
    out_json.write_text(json.dumps(out, indent=2), encoding="utf-8")
    print(f"Python Oracle ({out['repo']}): {len(out['prod_files'])} prod files | {len(out['prod_funcs'])} funcs | {len(out['direct_calls'])} explicit executed calls | {len(out['interface_decls'])} implicit/prop runtime | {len(out['interface_impls'])} static-branch valid")


if __name__ == "__main__":
    main()
