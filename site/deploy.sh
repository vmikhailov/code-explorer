#!/usr/bin/env bash
set -euo pipefail

TARGET_HOST="${TARGET_HOST:-146.190.24.85}"
TARGET_USER="${TARGET_USER:-root}"
TARGET_DIR="${TARGET_DIR:-/var/www/code-explorer}"
SSH_KEY="${SSH_KEY:-$HOME/.ssh/hermes_mikhailov}"

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
cd "$SCRIPT_DIR"

echo "🔨 Building CodeExplorer SPA (syncing ontology + Vite build)..."
npm run build

echo "🚀 Deploying CodeExplorer site to ${TARGET_USER}@${TARGET_HOST}:${TARGET_DIR}..."

tar -czf - \
  assets \
  blog \
  og \
  vendor \
  index.html \
  rss.xml \
  fonts \
  new \
  presentation.html \
  llms.txt \
  install.sh \
  install.ps1 \
  favicon.svg \
  logo.svg \
  icon-512.png \
  all_services.png \
  all_services.webp \
  selected_services.png \
  project_flow.png \
  robots.txt \
  sitemap.xml \
  CNAME | \
  ssh -i "$SSH_KEY" -o BatchMode=yes -o StrictHostKeyChecking=accept-new "${TARGET_USER}@${TARGET_HOST}" \
    "rm -rf '${TARGET_DIR}/assets' '${TARGET_DIR}/blog' '${TARGET_DIR}/og' '${TARGET_DIR}/vendor' '${TARGET_DIR}/new' '${TARGET_DIR}/architectures' '${TARGET_DIR}/ontology' '${TARGET_DIR}/benchmarks' '${TARGET_DIR}/architectures.html' '${TARGET_DIR}/ontology.html' '${TARGET_DIR}/benchmarks.html' '${TARGET_DIR}/privacy.html' '${TARGET_DIR}/01-agent-audit-ce-vs-cbm-on-twenty.html' && tar -xzf - -C '${TARGET_DIR}' && chown -R root:root '${TARGET_DIR}' && chmod -R u=rwX,go=rX '${TARGET_DIR}'"

echo "✅ Live deployment successful: https://code-explorer.app (mirror: https://code-explorer.mikhailov.cc)"
