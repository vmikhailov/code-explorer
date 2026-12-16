# Proposal: Scoped, Plugin-Owned Ignore Providers (Replacing `DEFAULT_IGNORE_DIRS`)

**Status:** ✅ Completed (`v2.1`–`v2.2.1` — per-ecosystem `ProjectParser::ignore_dirs()` scoped traversal, `.ceignore` + `.gitignore` via parallel `WalkBuilder` in `ce-indexing/src/discovery.rs`, `.github` and `_generated` preserved).

## Problem

`crates/ce-indexing/src/options.rs` currently hardcodes a flat 50-entry `DEFAULT_IGNORE_DIRS` list and a 9-entry `NON_PROJECT_DIRS` list applied globally to every directory in every repository.

This causes three structural issues:
1. **Cross-ecosystem false positives**: rules from one ecosystem silently drop real source directories in another (e.g., `.NET`'s `bin`/`obj`, `Rust`'s `target`, or `Java`'s `build` hiding valid directories in Go/TS/Python repos; `_generated` dropping imported codegen modules; `demo`/`scratch`/`site` dropping real apps).
2. **Broken ownership**: `ce-indexing` core knows about `node_modules`, `.next`, `.gradle`, `__pycache__`, `.claude`, `.cursor`, etc., instead of delegating that knowledge to the component that owns each ecosystem or tool.
3. **No user override path**: users cannot un-ignore a directory or add repository-specific exclusions cleanly without editing code.

---

## Core Principle: Single Owner of Knowledge

Every ignore rule comes from the component that owns that domain, rather than a monolithic list in `ce-indexing`:

| Layer / Owner | Owned Rules | Source of Truth |
|---|---|---|
| **1. Core (`ce-indexing`)** | `.ce`, `.codeexplorer` | Unconditional tool invariant |
| **2. User / Workspace** | `.ceignore` (gitignore syntax, including `!negation`) + `ScanOptions` overrides | Repository owner |
| **3. VCS Providers** | Git: `.git` + `.gitignore` / `.git/info/exclude`; Hg: `.hg`; SVN: `.svn` | Dedicated VCS provider (e.g. `GitIgnoreProvider`) |
| **4. Project / Language Parsers** | Ecosystem build outputs & dependency folders (see table below) | `ProjectParser::ignore_rules()` / `LanguageParser` |
| **5. Tooling / IDE Preset (opt-in/configurable)** | IDE (`.vscode`, `.idea`, `.vs`), AI agent config (`.agents`, `.claude`, `.cursor`, `.gemini`, `.codex`, `.windsurf`, `.opencode`, `.superpowers`), worktrees (`.worktrees`, `worktrees`), vendored third-party (`3rdparty`, `third_party`, `third-party`, `thirdparty`) | Separate toggleable preset (`ScanOptions::ignore_tooling_dirs`, default `true`) |

### Removed from Global Default Ignores
- `.github` — CI/CD workflows are infrastructure config (like CircleCI), not junk.
- `_generated` — imported generated source code must remain visible to Layer 3/5 resolution (tag as `is_generated` instead of pruning in Layer 1).
- `demo`, `scratch` — repository-specific conventions belong in `.ceignore`.
- `NON_PROJECT_DIRS` (`benchmarks`, `site`, `fixtures`, `testdata`, `samples`, `examples`) — should not be globally hardcoded as non-project across arbitrary third-party repos.

### Ecosystem Ownership Mapping (`ProjectParser`)

| Ecosystem / Manifest Marker | Scoped Ignored Dirs |
|---|---|
| JS / TS (`package.json`) | `node_modules`, `bower_components`, `.next`, `.nuxt`, `.turbo`, `.output`, `.cache`, `dist`, `_dist`, `coverage` |
| .NET (`*.csproj`, `*.fsproj`, `*.sln`, `*.slnx`) | `bin`, `obj`, `.packages` |
| Rust (`Cargo.toml`) | `target` |
| Python (`pyproject.toml`, `setup.py`, `requirements.txt`) | `.venv`, `venv`, `__pycache__` |
| JVM (`build.gradle*`, `pom.xml`) | `.gradle`, `build`, `target` |
| Go (`go.mod`) | `vendor` |
| PHP (`composer.json`) | `vendor` |
| Swift (`Package.swift`) | `.build` |

---

## Scoped Traversal Design (Solving the Layer 1 vs Layer 2 Chicken-and-Egg)

Simply merging all parsers' ignore lists into one global `HashSet` at startup still suffers from cross-ecosystem name collisions (`bin/` in Go/Node, `target/` in TS).

Instead, Layer 1 directory traversal applies **scoped inheritance down the directory tree**:

1. Define a lightweight trait in `ce-parsers-shared` (or `ce-indexing`):
   ```rust
   pub struct ScopedIgnoreSpec {
       /// Filenames or extensions in a directory that activate this rule set
       /// (e.g. `package.json`, `Cargo.toml`, `.csproj`).
       pub marker_files: &'static [&'static str],
       /// Directory names to prune inside that subtree.
       pub ignored_dirs: &'static [&'static str],
   }
   ```
2. Maintain an immutable stack / inherited set of active `ignored_dirs` per directory during traversal:
   - Root starts with **Core** (`.ce`, `.codeexplorer`) + **VCS** (`.git`/`.hg`/`.svn` + `.gitignore`) + optional **Tooling Preset** + root `.ceignore`.
   - When entering directory `dir`, check the immediate entries of `dir` (`O(entries_in_dir)`, no extra syscalls beyond the directory listing already performed):
     - If any `marker_files` match, extend the child subtree's `ignored_dirs` with that parser's `ignored_dirs`.
     - If `.ceignore` is present, push its rules onto the matcher stack for that subtree.
   - Skip descending into any child directory matching the active scoped set (so `node_modules/`, `target/`, `bin/`, `obj/` are **never entered**).
3. `.ceignore` `!pattern` negations take highest precedence over parser and tooling defaults (never over `.ce`/`.codeexplorer`/`.git`).

---

## Rollout Plan

1. Add `ScopedIgnoreSpec` and declare ecosystem rules on each project detector in `ce-indexing/src/projects/` (or `ProjectParser` trait).
2. Extract VCS ignore handling (`.git` + `.gitignore` + `.hg`/`.svn`) into a dedicated `VcsIgnoreProvider`.
3. Extract IDE / AI-agent / vendored presets into `ToolingIgnorePreset` controlled by `ScanOptions`.
4. Add `.ceignore` support (gitignore syntax via the `ignore` crate already in dependencies).
5. Replace `DEFAULT_IGNORE_DIRS` in `scanner/mod.rs` traversal with scoped per-directory inheritance and remove `DEFAULT_IGNORE_DIRS` / `NON_PROJECT_DIRS` from `options.rs`.
6. Add unit tests covering:
   - `target/` is pruned under a `Cargo.toml` subtree, but **preserved** under a pure TypeScript project;
   - `bin/` is pruned under a `.csproj` subtree, but **preserved** in a Go/Node project;
   - `_generated/` and `.github/` are not pruned by default;
   - `.ceignore` adds custom ignores and `!negation` un-ignores parser/tooling defaults.
