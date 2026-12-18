#!/usr/bin/env bash
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

SKIP_RUST=0
SKIP_EXTENSION=0
SKIP_WEB=0
for arg in "$@"; do
  case "$arg" in
    --skip-rust) SKIP_RUST=1 ;;
    --skip-extension) SKIP_EXTENSION=1 ;;
    --skip-web) SKIP_WEB=1 ;;
  esac
done

if [ "$SKIP_RUST" = "0" ]; then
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
fi

if [ "$SKIP_EXTENSION" = "0" ]; then
  echo "[5/6] Typechecking & testing VS Code extension (live native engine)..."
  (
    cd "$ROOT/vscode-extension"
    if [ -x "$ROOT/cli/target/debug/ce" ]; then
      RUST_CE_BIN="$ROOT/cli/target/debug/ce" npm run typecheck
      RUST_CE_BIN="$ROOT/cli/target/debug/ce" npm run test
    else
      npm run typecheck
      npm run test
    fi
  )
fi

if [ "$SKIP_WEB" = "0" ]; then
  echo "[6/6] Typechecking & building website SPA..."
  (
    cd "$ROOT/site"
    npm run typecheck
    npm run build
  )
fi

echo "ALL CI CHECKS PASSED."
