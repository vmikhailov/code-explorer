---
name: versioning
description: Semantic Versioning (SemVer) and unified release lifecycle skill for CodeExplorer (CLI and VS Code Extension). Use whenever bumping versions, fixing bugs, releasing features, or preparing git release tags.
---

# Semantic Versioning (SemVer) & Release Lifecycle


This skill defines the strict versioning and release lifecycle for CodeExplorer (CLI and VS Code Extension).

Both the CLI and VS Code Extension share a **single, unified version number** and are released together via a unified GitHub Actions workflow.

---

## 1. SemVer Version Increment Rules

Versions strictly follow the format: `MAJOR.MINOR.PATCH` (e.g. `1.44.0`).

### 1.0. No Version Bump (No Release)
- **When to use**: the change does not touch shipped code (CLI, MCP server, SDK libraries, VS Code extension):
  - Website (`site/`), benchmarks (`benchmarks/`), case studies, and their sync scripts.
  - Docs, proposals, roadmap, READMEs, agent rules and skills.
  - CI workflow tweaks that do not change the produced artifacts.
- **Action**: commit to `main` without bumping versions, without changelog release sections, and without a release tag. Website changes are deployed separately via `site/deploy.sh`.
- **Rule**: website and benchmark work **never** justifies a MINOR bump, even when it is large or user-visible on `code-explorer.app`.

### 1.1. Patch Version (`MAJOR.MINOR.PATCH` -> `MAJOR.MINOR.(PATCH + 1)`) — Default for Shipped Changes
- **When to use** (default for all fixes, tweaks, and incremental improvements in shipped code):
  - Fixing bugs, crashes, regressions, or edge-case parsing anomalies.
  - UI/UX tweaks, visual polish, layout adjustments, limit/threshold tuning, and small quality-of-life improvements.
  - Minor CLI flags, options, output formatting improvements, error handling, diagnostics, or logging enhancements.
  - Incremental parser/extractor/detector improvements or small rule additions.
  - Internal refactoring, project/module extraction, or performance work (even if architecturally large).
  - Build, packaging, maintenance, dependency bumps without breaking changes, or test suite additions.
- **Action**: Increment ONLY the third digit (`PATCH`). `MAJOR` and `MINOR` remain unchanged.
- **Example**: `2.5.0` -> `2.5.1`.

### 1.2. Minor Version (`MAJOR.MINOR.PATCH` -> `MAJOR.(MINOR + 1).0`) — Big Headline Features Only
- **When to use**: **ONLY** when shipping a **major, headline user-facing feature** (something substantial enough to warrant a new minor release series):
  - Major new workflows or subsystems (e.g., `ce xray`, Business Domain Identification, `ce review` + GitHub Action, auto-installer `ce install`).
  - Major new MCP capabilities, query engine features, or gate paradigms (e.g., ratchet baselines, new ontology layers).
  - Entirely new language families / major ecosystem support packs.
  - Major new VS Code extension views, studios, or visualization paradigms.
- **Not a MINOR (use PATCH instead)**: tweaks, small enhancements, single helper flags/options, UI polish, refactors, performance improvements, bug fixes, or incremental parser tweaks.
- **Test before bumping**: ask *"Is this a big, standalone headline feature rather than a tweak or incremental improvement?"* If in doubt, always use **PATCH**.
- **Action**: Increment the middle digit (`MINOR`) and reset `PATCH` to `0`.
- **Example**: `2.5.3` -> `2.6.0`.

### 1.3. Major Version (`MAJOR.0.0` -> `(MAJOR + 1).0.0`)
- **When to use**:
  - Fundamental paradigm shift in architecture or execution model.
  - Breaking changes to public APIs, CLI flags/output schemas, or MCP tool contracts.
  - Complete overhaul of the graph ontology schema requiring migration.
- **CRITICAL CONSTRAINT**:
  > **MAJOR version increments are STRICTLY PROHIBITED without explicit prior user consent/approval.**
  > The agent must NEVER bump the MAJOR version autonomously. Always propose the major bump to the user, explain why the paradigm shift requires it, and wait for explicit confirmation before changing the major version.
- **Action** (upon user approval): Increment the first digit (`MAJOR`), reset `MINOR` to `0`, and reset `PATCH` to `0`.
- **Example**: `1.44.0` -> `2.0.0`.

---

## 2. Synchronized Version & Changelog Files

When updating the version, all of the following files **must** be updated simultaneously:

1. **`cli/Cargo.toml` & `cli/Cargo.lock`**:
   ```toml
   [workspace.package]
   version = "MAJOR.MINOR.PATCH"
   ```
   *(All workspace crates inherit `version.workspace = true`)*.

2. **`vscode-extension/package.json`**:
   ```json
   "version": "MAJOR.MINOR.PATCH"
   ```

3. **`vscode-extension/package-lock.json`**:
   - Update `"version"` at the top level.
   - Update `"version"` inside `packages[""]`.

4. **Agent Plugin Manifests & `Dockerfile`**:
   - `"version"` in `gemini-extension.json`
   - `"version"` in `plugins/code-explorer/plugin.json`
   - `"version"` in `plugins/code-explorer/.claude-plugin/plugin.json`
   - `"version"` in `plugins/code-explorer/.cursor-plugin/plugin.json`
   - `"version"` in `plugins/code-explorer/.codex-plugin/plugin.json`
   - `ARG CE_VERSION=MAJOR.MINOR.PATCH` in `Dockerfile` (ensures Glama / Docker BuildKit invalidates the binary download layer on every release).

5. **`CHANGELOG.md` AND `vscode-extension/CHANGELOG.md` (Mandatory Dual-Changelog Rule)**:
   - Every release **must** document its changes under `## [MAJOR.MINOR.PATCH] - YYYY-MM-DD` in **both** root [`CHANGELOG.md`](../../../CHANGELOG.md) and [`vscode-extension/CHANGELOG.md`](../../../vscode-extension/CHANGELOG.md).
   - Because `vsce package` bundles `vscode-extension/CHANGELOG.md` into the VS Code Marketplace & Open VSX extension page, `vscode-extension/CHANGELOG.md` must never lag behind root `CHANGELOG.md`.
   - When proposals in `docs/proposals/` or plans in `docs/roadmap/` are 100% completed as part of a release, fold their delivered summary into the changelog and remove the completed proposal file.

---

## 3. Automation Helper Script

Use the provided PowerShell script in this skill to safely bump all files in one step:

```powershell
# For bug fixes (bumps PATCH):
pwsh .agents/skills/versioning/scripts/bump-version.ps1 -Type patch

# For new user-facing features ONLY (bumps MINOR, resets PATCH to 0):
pwsh .agents/skills/versioning/scripts/bump-version.ps1 -Type minor

# For fundamental paradigm change (requires user consent, pass -Force):
pwsh .agents/skills/versioning/scripts/bump-version.ps1 -Type major -Force

# Or specify exact version:
pwsh .agents/skills/versioning/scripts/bump-version.ps1 -TargetVersion 1.44.1
```

---

## 4. Verification Checklist (Prior to Tagging & Release)

Before committing and tagging a new version, run the full verification suite:

### 4.1. CLI Verification
- **Build**:
  ```bash
  dotnet build cli/CodeExplorer.slnx -c Release
  ```
  *(Must compile with **0 warnings** and **0 errors**; `<TreatWarningsAsErrors>true</TreatWarningsAsErrors>` is enforced globally)*.
- **Core Tests**:
  ```bash
  dotnet test cli/tests/CodeExplorer.Tests/CodeExplorer.Tests.csproj
  ```
- **Cypher Engine Tests**:
  ```bash
  dotnet test cli/tests/CodeExplorer.Cypher.Tests/CodeExplorer.Cypher.Tests.csproj
  ```

### 4.2. VS Code Extension Verification
- **Typecheck & Tests**:
  ```bash
  cd vscode-extension
  npm run typecheck
  npm run test
  ```

---

## 5. Release & Tagging Protocol

Once verified:

1. **Commit Changes**:
   Use Conventional Commits:
   - For bug fixes: `fix: <description>` or `chore(release): vX.Y.Z`
   - For features: `feat: <description>` or `chore(release): vX.Y.Z`
   - Example:
     ```bash
     git commit -am "chore(release): v1.44.1"
     ```

2. **Create Git Tag**:
   The tag **must** have the format `v<MAJOR>.<MINOR>.<PATCH>`:
   ```bash
   git tag v1.44.1
   ```

3. **Push to Remote**:
   ```bash
   git push origin main --tags
   ```

4. **CI/CD Automation (Unified Tag Release)**:
   The unified GitHub Actions workflow ([`.github/workflows/release.yml`](../../../.github/workflows/release.yml)) is triggered strictly by the tag:
   - Builds native single-file binaries for **win-x64** and **osx-arm64** (reduced native matrix).
   - Packs and publishes universal `codeexplorer.cli` NuGet tool package to NuGet.org and GitHub Releases (serving non-native architectures: `linux-*`, `osx-x64`, `win-arm64`).
   - Updates `vmikhailov/homebrew-tap` formula (`ce.rb`) with the latest macOS Apple Silicon binary and sha256 checksum (when `HOMEBREW_TAP_TOKEN` secret is configured).
   - Packages lightweight universal `.vsix` extension and publishes to VS Code Marketplace & Open VSX Registry.
   - **Important**: Do **NOT** schedule any timer/hook or background check to monitor GitHub Actions after pushing the tag. The user monitors GitHub Actions manually.



