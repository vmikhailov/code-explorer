#!/usr/bin/env bash
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

echo "[1/6] Clippy (workspace, -D warnings)..."
cargo clippy --manifest-path cli/Cargo.toml --workspace --lib --bins -- -D warnings

echo "[2/6] Building native CLI (shared dev target)..."
cargo build --manifest-path cli/Cargo.toml -p ce-cli --bin ce

echo "[3/6] Dogfooding Semantic Invariant Gates (ce scan + ce gate check)..."
./cli/target/debug/ce scan . --clear --progress quiet
if ! ./cli/target/debug/ce gate check; then
  ./cli/target/debug/ce gate details
  exit 1
fi

echo "[4/6] Running full Rust workspace & cypher-sql tests..."
cargo test --manifest-path cli/Cargo.toml --workspace
cargo test --manifest-path cli/crates/core/cypher-sql/Cargo.toml

echo "[5/6] Typechecking & testing VS Code extension (live native engine)..."
(
  cd "$ROOT/vscode-extension"
  RUST_CE_BIN="$ROOT/cli/target/debug/ce" npm run typecheck
  RUST_CE_BIN="$ROOT/cli/target/debug/ce" npm run test
)

echo "[6/6] Typechecking & building website SPA..."
(
  cd "$ROOT/site"
  npm run typecheck
  npm run build
)

echo "ALL CI CHECKS PASSED."
