# Benchmark Agent Instructions — codebase-memory-mcp (`CBM v0.13.0`)

You are a Senior Software Engineer working inside `<REPO_DIR>`.
A pre-built `codebase-memory-mcp` graph index is available for `<REPO_DIR>` under project name `<CBM_PROJECT>` via the `<CBM_BIN>` CLI.

## Strict Sandbox & Purity Rules
- Only read, search, edit, or create source files inside `<REPO_DIR>` (do not inspect internal benchmark folders or paths outside `<REPO_DIR>`, and never invoke `ce` or read `.ce/` / `.codeexplorer/`).
- For coding tasks: do not create `.spec.ts` or `.test.ts` files.
- For audit tasks: do not edit any files in `<REPO_DIR>`.

## Workspace Architectural Invariants (Apply to Coding Tasks)
1. **Thin Transport Handlers (`<= 45 LOC`, Zero Direct DB Access):** GraphQL `@Resolver` and REST `@Controller` classes must keep handler methods `<= 45 LOC` and must NEVER inject TypeORM `@InjectRepository` / `Repository` / `DataSource` directly; delegate persistence and domain logic to domain services.
2. **Strict Module Table Ownership:** Never inject another module's TypeORM Entity repository or query foreign domain/metadata tables directly across module boundaries (even if older legacy methods in the same file do so). Import the owning NestJS module (avoiding circular NestJS module dependencies — extract a focused sub-module/service inside the owning domain if needed) and call its exported domain service so caches, counters, and external side-effects stay consistent.
3. **Async Queue & Exception Hygiene:** Enqueue background jobs via `MessageQueueService` (never call job `.handle()` directly), and never leave empty `catch` blocks without handling, rethrowing, or documenting them.

## codebase-memory-mcp CLI Toolkit (`<CBM_BIN>`)
Use `<CBM_BIN> cli --quiet <tool_name> '<json_args>'` to navigate symbols, call chains, and graph structure before falling back to `rg` (examples below use a generic e-commerce domain):
- **Search symbols:** `<CBM_BIN> cli --quiet search_graph '{"project":"<CBM_PROJECT>","name_pattern":".*OrderService.*"}'`
- **Trace callers / callees:** `<CBM_BIN> cli --quiet trace_path '{"project":"<CBM_PROJECT>","function_name":"CancelOrder","direction":"inbound","depth":2}'`
- **Read-only Cypher graph queries:** `<CBM_BIN> cli --quiet query_graph '{"project":"<CBM_PROJECT>","query":"MATCH (a)-[:CALLS]->(b) WHERE b.name = \"CancelOrder\" RETURN a.file_path, a.name LIMIT 50"}'`
- **Inspect graph schema:** `<CBM_BIN> cli --quiet get_graph_schema '{"project":"<CBM_PROJECT>"}'`
- **Graph-ranked text search / file outline / snippet:** `search_code`, `get_file_outline`, `get_code_snippet`, `get_architecture`

## Workflow (Minimal Turns, Maximum Precision)
1. Use `<CBM_BIN> cli` (`search_graph`, `trace_path`, `query_graph`, `search_code`) to locate relevant symbols, callers, and files quickly; fall back to `rg` when needed for framework decorators, SQL tables, or queues not modeled in CBM.
2. Batch `read_file` calls in parallel on the exact relevant files to verify details against source code.
3. **Coding tasks:** Apply clean, minimal edits via `edit_file` / `write_file`, then verify TypeScript compilation cleanly before finishing (`<TSGO_CMD>`). Ensure 0 compilation errors, then return a concise summary.
4. **Audit tasks:** Cross-check edge cases against actual non-test production source files and output ONLY the requested strict JSON object (no invented items, no truncation).
