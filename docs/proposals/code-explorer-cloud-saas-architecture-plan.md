# CodeExplorer Cloud (SaaS) — Architecture & Implementation Plan

**Status:** Draft / Approved Architecture Baseline  
**Target Repository:** `c:\Work\CodeExplorer\code-explorer-cloud` (private repo alongside MIT `code-explorer`)  
**Stack:** Rust (Axum + `ce-*` crates) + PostgreSQL 17 (`cypher-sql` `PostgresDialect` + Branch Delta Overlays) + React/Vite Web Explorer + Docker Compose / VPS

---

## 1. Goal & MVP Scope

Build a cloud SaaS platform (**CodeExplorer Cloud**) in a dedicated private repository `code-explorer-cloud`, reusing the open-source Rust core (`ce-indexing`, `ce-ontology`, `ce-parser-sdk`, `cypher-sql`, `ce-analysis`) without placing artificial paywalls in the MIT-licensed `code-explorer` CLI.

**Technical MVP Scope (Phases 0–5):**
1. **GitHub App & OAuth** — GitHub sign-in, connecting public & private repositories (personal and org), automated re-indexing on `push` / `pull_request` webhooks.
2. **Full PostgreSQL Graph Storage** — canonical base graph (`main`) + lightweight **Branch Delta Overlays** (`branch_tombstones`, `branch_nodes`, `branch_edges`) in PostgreSQL 17, executing OpenCypher queries via `cypher-sql`'s `PostgresDialect`.
3. **Isolated Rust Worker (`ce-cloud-worker`)** — PostgreSQL-backed durable queue (`FOR UPDATE SKIP LOCKED`), hook-disabled shallow clone, in-process `ce-indexing`, PostgreSQL `COPY` bulk ingestion, immediate source code deletion after scan.
4. **Web Architecture Explorer** — interactive browser graphs (System/Cluster Map on concentric orbits, Project Dependencies, Database Lineage, Search, Blast Radius Focus, Evidence Inspector with direct GitHub `#L` links, Read-only Cypher Console).
5. **Docker Compose / VPS Deployment** — `nginx` + `ce-cloud-api` + `ce-cloud-worker` + `postgres:17` + optional S3/R2/local volume snapshot cache.

---

## 2. System Architecture

```mermaid
flowchart TB
    subgraph Client["Browser (Web Architecture Explorer)"]
        WebUI["React + Vite + @xyflow/react\n(Console Dark Theme)"]
    end

    subgraph Edge["VPS / Docker Compose"]
        Nginx["Nginx Reverse Proxy\n(TLS, Static Web, SSE)"]
        Api["ce-cloud-api (Rust / Axum)\nAuth, GitHub Webhooks, Graph & View API"]
        Worker["ce-cloud-worker (Rust)\nGit Clone + ce-indexing + PG COPY"]
        PG[("PostgreSQL 17\nControl Plane + Graph + Branch Overlays\n+ scan_jobs queue")]
        Cache[("Snapshot Cache\nLocal Volume / S3 / R2")]
    end

    subgraph GitHub["GitHub"]
        GHAuth["GitHub OAuth + GitHub App"]
        GHWebhook["Webhooks (push, PR, installation)"]
        GHGit["Git HTTPS (short-lived App token)"]
    end

    WebUI -->|"HTTPS / SSE"| Nginx
    Nginx --> Api
    GHWebhook -->|"HMAC-SHA256"| Nginx
    Api <--> GHAuth
    Api <--> PG
    Api --> Cache
    Worker -->|"SKIP LOCKED poll"| PG
    Worker -->|"Shallow clone (hooks off)"| GHGit
    Worker -->|"COPY nodes/edges + delta"| PG
    Worker -->|"Precomputed view JSON"| Cache
```

---

## 3. Repository Layout (`code-explorer-cloud`)

```text
code-explorer-cloud/
├── Cargo.toml                      # Rust workspace (edition 2024), git dep + local [patch] to ../code-explorer
├── docker-compose.yml              # Postgres 17, API, Worker, Web/Nginx
├── .env.example                    # GitHub App ID, private key, DB URL, session secret
├── migrations/                     # sqlx SQL migrations
│   ├── 0001_control_plane.sql      # users, orgs, installations, repos, branches, scan_jobs
│   ├── 0002_graph_tables.sql       # graph_nodes, graph_edges, graph_file_registry, metadata
│   └── 0003_branch_overlays.sql    # branch_tombstones, branch_nodes, branch_edges
├── crates/
│   ├── ce-cloud-db/                # sqlx pool, models, PgGraphStore, PgBulkWriter (COPY), Cypher runner
│   ├── ce-cloud-github/            # GitHub OAuth, GitHub App JWT + installation tokens, HMAC webhooks
│   ├── ce-cloud-views/             # Graph projections on PgGraphStore (System/Clusters, Project Map, DB Lineage, Evidence)
│   ├── ce-cloud-api/               # Axum HTTP + SSE server (Auth, Repos, Branches, Explore API, Cypher Console)
│   └── ce-cloud-worker/            # Background worker: poll scan_jobs, sandboxed git clone, ce-indexing, PG COPY
├── web/                            # Vite + React + TypeScript SPA (Console dark theme)
└── deploy/
    ├── Dockerfile.api
    ├── Dockerfile.worker
    ├── Dockerfile.web
    └── nginx.conf
```

---

## 4. PostgreSQL Schema & Branch Delta Overlays

### 4.1 Control Plane (`0001_control_plane.sql`)
- `users (id, github_id, login, avatar_url, email, created_at)`
- `sessions (id, user_id, token_hash, expires_at)`
- `github_installations (id, github_installation_id, account_login, account_type, suspended_at)`
- `repositories (id, installation_id, github_repo_id, owner, name, full_name, is_private, default_branch, last_indexed_sha, last_indexed_at, stats_json)`
- `branches (id, repo_id, name, head_sha, base_sha, is_default, status, indexed_at)`
- `scan_jobs (id, repo_id, branch_id, commit_sha, trigger_kind, status, progress_phase, progress_pct, error_message, locked_by, locked_at, created_at, finished_at)`

### 4.2 Graph Data Plane (`0002_graph_tables.sql`)
Mirrors `ce-storage` v7 schema with `repo_id` scoping and PostgreSQL native `JSONB` + `pg_trgm`:

```sql
CREATE EXTENSION IF NOT EXISTS pg_trgm;

CREATE TABLE graph_nodes (
    repo_id    UUID     NOT NULL REFERENCES repositories(id) ON DELETE CASCADE,
    nid        BIGINT   NOT NULL,
    id         TEXT     NOT NULL,
    kind       SMALLINT NOT NULL,
    name       TEXT,
    path       TEXT,
    file_path  TEXT,
    properties JSONB    NOT NULL DEFAULT '{}'::jsonb,
    PRIMARY KEY (repo_id, nid)
);

CREATE INDEX idx_gn_repo_id_str    ON graph_nodes (repo_id, id);
CREATE INDEX idx_gn_repo_kind      ON graph_nodes (repo_id, kind);
CREATE INDEX idx_gn_repo_file_path ON graph_nodes (repo_id, file_path) WHERE file_path IS NOT NULL;
CREATE INDEX idx_gn_name_trgm      ON graph_nodes USING GIN (name gin_trgm_ops);

CREATE TABLE graph_edges (
    repo_id    UUID     NOT NULL REFERENCES repositories(id) ON DELETE CASCADE,
    from_id    BIGINT   NOT NULL,
    to_id      BIGINT   NOT NULL,
    kind       SMALLINT NOT NULL,
    properties JSONB
);

CREATE INDEX idx_ge_repo_from ON graph_edges (repo_id, from_id, kind);
CREATE INDEX idx_ge_repo_to   ON graph_edges (repo_id, to_id, kind);
CREATE INDEX idx_ge_repo_kind ON graph_edges (repo_id, kind);
```

### 4.3 Branch Delta Overlays (`0003_branch_overlays.sql`)
- `branch_tombstones (branch_id UUID, file_path TEXT, PRIMARY KEY (branch_id, file_path))`
- `branch_nodes (branch_id UUID, nid BIGINT, id TEXT, kind SMALLINT, name TEXT, path TEXT, file_path TEXT, properties JSONB, PRIMARY KEY (branch_id, nid))` (negative `nid` values `-1, -2, ...` avoid collisions with base `nid > 0`)
- `branch_edges (branch_id UUID, from_id BIGINT, to_id BIGINT, kind SMALLINT, properties JSONB)`

### 4.4 Scoped OpenCypher Execution (`cypher-sql` + `PostgresDialect`)
Compiled SQL targets logical tables `nodes` and `edges`. Wrapping the compiled query in `WITH nodes AS (...), edges AS (...)` transparently evaluates either `main` or `(base MINUS tombstones) UNION ALL branch_delta` under:
- `SET LOCAL statement_timeout = '5000ms'`
- `SET LOCAL default_transaction_read_only = on`
- Enforced row `LIMIT` (default `500`, max `2000`)

---

## 5. Security & Sandboxing
1. Short-lived GitHub App installation tokens (1h TTL), passed via `GIT_ASKPASS`, never persisted or logged.
2. Safe clone: `git -c core.hooksPath=/dev/null -c core.fsmonitor=false -c submodule.recurse=false clone --depth 1 --single-branch`.
3. Static UAST parsing only; temporary clone directory is deleted immediately on completion (`TempDir` drop).
4. Constant-time HMAC-SHA256 verification on `X-Hub-Signature-256` webhooks; per-request repository authorization check.

---

## 6. Phased Delivery Plan
- **Phase 0**: Repo scaffold, Postgres 17 Docker Compose, `sqlx` migrations, minimal in-memory record export hook in `ce-indexing`.
- **Phase 1**: `ce-cloud-db` — `PgBulkWriter` (`COPY`), `PgBranchOverlayWriter`, `PgCypherRunner` + integration tests.
- **Phase 2**: `ce-cloud-github` & `ce-cloud-worker` — GitHub OAuth/App, webhooks, `SKIP LOCKED` queue, sandboxed indexing worker.
- **Phase 3**: `ce-cloud-views` & `ce-cloud-api` — System/Cluster/Project/Database projections, Evidence API, SSE scan progress, Cypher endpoint.
- **Phase 4**: `web/` — Dashboard, Orbit Graph Canvas (`@xyflow/react` + concentric layout + transitive contraction + group collapse), Evidence Drawer with GitHub `#L` links, Cypher Console.
- **Phase 5**: Multi-stage Dockerfiles, Nginx config, healthchecks, structured logs, rate limiting.
