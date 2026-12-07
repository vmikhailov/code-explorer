---
trigger: always_on
---

# Versioning & Publishing Instructions (CLI & VS Code Extension)


Whenever fixes or features are made to CodeExplorer's shipped code (CLI, MCP server, SDK libraries, or VS Code Extension):

0. **No bump or `ce gate` scan for non-shipped changes**: Website (`site/`), benchmarks, case studies, docs, proposals, roadmap, agent rules/skills, and CI-only tweaks are committed **without** a version bump, changelog release section, release tag, or `ce scan` / `ce gate check` run (use `site` / `benchmarks` dedicated checks instead). They never justify a MINOR bump.

1. **Increment Version via SemVer (Skill: `versioning`)**:
   - Always follow the `versioning` skill ([.agents/skills/versioning/SKILL.md](../../.agents/skills/versioning/SKILL.md)):
     - **Bug Fixes, Refactors, Performance, Packaging (PATCH)**: Increment only the last digit (`MAJOR.MINOR.(PATCH + 1)`). Example: `1.44.0` -> `1.44.1`.
     - **New User-Facing Features ONLY (MINOR)**: Increment the second digit (`MAJOR.(MINOR + 1).0`), resetting PATCH to `0`, **only** when a new capability ships (new CLI command/flag, MCP tool/parameter, parser/extractor, queryable graph kind, gate capability, or extension view). If you cannot describe it as *"You can now ..."*, use PATCH. Example: `1.44.0` -> `1.45.0`.
     - **Fundamental Paradigm Shift (MAJOR)**: Increment the first digit (`(MAJOR + 1).0.0`), resetting MINOR and PATCH to `0`. **STRICT REQUIREMENT**: Bumping MAJOR is forbidden without explicit prior user consent/approval.
   - Synchronize across all version-bearing and changelog files:
     - `version` under `[workspace.package]` in [cli/Cargo.toml](../../cli/Cargo.toml) (and workspace entries in `cli/Cargo.lock`).
     - `"version"` in [vscode-extension/package.json](../../vscode-extension/package.json).
     - `"version"` in [vscode-extension/package-lock.json](../../vscode-extension/package-lock.json).
     - **Both Changelogs (Mandatory)**: Always add the new `[X.Y.Z] - YYYY-MM-DD` release section to **both** [CHANGELOG.md](../../CHANGELOG.md) and [vscode-extension/CHANGELOG.md](../../vscode-extension/CHANGELOG.md) (keep them identical so the VS Code Marketplace extension changelog never lags behind).
   - Alternatively, execute the helper script (which bumps versions and syncs `CHANGELOG.md` $\to$ `vscode-extension/CHANGELOG.md`):
     ```bash
     pwsh .agents/skills/versioning/scripts/bump-version.ps1 -Type patch # or -Type minor
     ```

2. **Verify Build, Test Suites, and Semantic Invariant Gates**:
   - **Semantic Invariant Gates (Mandatory Zero-Failed-Gates Policy)**:
     - Always run ce scan and ce gate check after making changes.
     - **All gates MUST pass (Failed: 0)**. Never finish a task or publish a release while any gate is in [FAIL] state — always fix all failed gates first.
   - **CLI (Rust)**:
     - Run `cargo clippy --manifest-path cli/Cargo.toml --workspace --lib --bins -- -D warnings` (`0` warnings, `0` errors).
     - Run `cargo build --release --manifest-path cli/Cargo.toml -p ce-cli`.
     - Run `./cli/target/release/ce scan . --clear` and `./cli/target/release/ce gate check` (`Failed: 0`).
     - Run `cargo test --manifest-path cli/Cargo.toml --workspace` and `cargo test --manifest-path cli/crates/cypher-sql/Cargo.toml`.
   - **VS Code Extension**:
     - In `vscode-extension/`, run `npm run typecheck` and `npm run test`.

3. **Build and Redeploy Local Native Binary (optional / for manual verification)**:
   - **One-step Local Redeployment (Recommended)**:
     Compiles `cli/Cargo.toml` in Release mode, handles background `ce` process locks, installs `ce.exe` into `%LOCALAPPDATA%\CodeExplorer\bin\ce.exe`, and stages `vscode-extension\bin\ce.exe`:
     ```bash
     .\update-local.cmd # or: pwsh scripts/update-local.ps1
     ```
   - Package bundled platform VSIX locally (optional):
     ```bash
     cd vscode-extension && npm run package
     ```

4. **Republish via Single Unified GitHub Tag**:
   - Both CLI and Extension are released together via a single unified release workflow triggered strictly by a tag:
     - Tag the release commit: `git tag v<NEW_VERSION>` (e.g. `git tag v2.0.0`).
     - Push commit and tag (`git push origin main --tags`).
   - The unified GitHub Actions workflow ([`release.yml`](../../.github/workflows/release.yml)) automatically:
     - Builds native standalone Rust binaries for all 6 targets (`win-x64`, `win-arm64`, `osx-arm64`, `osx-x64`, `linux-x64`, `linux-arm64`) and attaches archives + `checksums.txt` to GitHub Releases.
     - Updates `vmikhailov/homebrew-tap` formula (`ce.rb`) with the latest macOS & Linux `arm64`/`x64` checksums.
     - Typechecks, tests, and packages all 6 platform-bundled VS Code Extension `.vsix` artifacts (`win32-x64`, `win32-arm64`, `darwin-arm64`, `darwin-x64`, `linux-x64`, `linux-arm64`), attaches them to the GitHub Release, and publishes them to VS Code Marketplace & Open VSX Registry.
   - **Do NOT schedule any timer/hook or poll GitHub Actions** after pushing the release tag (the user checks CI/CD status manually).



