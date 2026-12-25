# Task 4 (immich): Polyglot Storage, Cross-Language ML HTTP & Background Queue Impact Audit

Perform a read-only architectural impact audit on the `immich-app/immich` repository located at `<REPO_DIR>`. Do not edit any files.

We are planning a schema and deletion-pipeline refactor affecting asset storage, background file cleanup, and the Python machine-learning microservice. Identify all exact **non-test, non-migration** production files and handlers across the following three boundaries (use repository-relative POSIX paths like `server/src/...`):

1. **SQL Table Writers (`sql_writers`):**
   - `asset`: all non-test, non-migration production `.ts` files under `server/src/` that execute write mutations (`insertInto`, `updateTable`, or `deleteFrom`) against the `asset` table.
   - `asset_file`: all non-test, non-migration production `.ts` files under `server/src/` that execute write mutations (`insertInto`, `updateTable`, or `deleteFrom`) against the `asset_file` table.
2. **Cross-Language TypeScript -> Python ML Outbound HTTP Calls (`ml_outbound_http`):**
   - Every non-test production TypeScript caller (`file`, `method`, and target FastAPI route path such as `/ping` or `/predict`) under `server/src/` that makes an outbound HTTP request to the Python FastAPI machine-learning service (`machine-learning/immich_ml/`).
3. **Background Job Producers & Consumers (`async_jobs`):**
   - For the exact jobs `JobName.FileDelete` and `JobName.AssetDelete` (do NOT include `JobName.AssetDeleteCheck`, type definitions, or enum declarations):
     - `producers`: all non-test production `.ts` files under `server/src/` that enqueue that job.
     - `consumers`: all non-test production consumer handlers (`{ "file": "...", "method": "..." }`) decorated with `@OnJob` for that exact job.

## Required Output Format
Return ONLY a single valid JSON object matching this exact schema (no prose outside the JSON block):

```json
{
  "sql_writers": {
    "asset": ["server/src/..."],
    "asset_file": ["server/src/..."]
  },
  "ml_outbound_http": [
    { "file": "server/src/...", "method": "...", "route": "/..." }
  ],
  "async_jobs": {
    "FileDelete": {
      "producers": ["server/src/..."],
      "consumers": [{ "file": "server/src/...", "method": "..." }]
    },
    "AssetDelete": {
      "producers": ["server/src/..."],
      "consumers": [{ "file": "server/src/...", "method": "..." }]
    }
  }
}
```
