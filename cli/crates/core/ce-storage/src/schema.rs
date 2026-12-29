use rusqlite::Connection;

use crate::error::{Result, StorageError};

/// Expected SQLite `PRAGMA user_version` for CodeExplorer `graph.db` v8.
pub const CURRENT_SCHEMA_VERSION: i32 = ce_ontology::GRAPH_DB_SCHEMA_VERSION;

#[cfg(target_pointer_width = "64")]
pub(crate) const MMAP_SIZE: i64 = 2_147_483_648;
#[cfg(not(target_pointer_width = "64"))]
pub(crate) const MMAP_SIZE: i64 = 268_435_456;

/// Default SQLite hard heap limit (2 GiB) to prevent runaway queries or giant temp B-trees
/// from exhausting host OS virtual memory. Overridable via `CE_SQLITE_MAX_HEAP_MB` (`0` disables).
const DEFAULT_SQLITE_MAX_HEAP_MB: u64 = 2048;

/// Resolves the configured SQLite `PRAGMA hard_heap_limit` in bytes (`0` = unlimited).
pub fn sqlite_hard_heap_limit_bytes() -> u64 {
    match std::env::var("CE_SQLITE_MAX_HEAP_MB") {
        Ok(raw) => raw
            .trim()
            .parse::<u64>()
            .unwrap_or(DEFAULT_SQLITE_MAX_HEAP_MB)
            .saturating_mul(1024 * 1024),
        Err(_) => DEFAULT_SQLITE_MAX_HEAP_MB * 1024 * 1024,
    }
}

/// Applies read-only performance and safety pragmas.
///
/// Uses `temp_store = FILE` and `hard_heap_limit` so large sorts, aggregations, or
/// materialized subqueries spill to OS temp files or fail gracefully instead of exhausting RAM.
pub fn apply_read_only_pragmas(conn: &Connection) -> Result<()> {
    let heap_limit = sqlite_hard_heap_limit_bytes();
    let sql = format!(
        "PRAGMA query_only = ON;\n\
         PRAGMA busy_timeout = 5000;\n\
         PRAGMA cache_size = -64000;\n\
         PRAGMA temp_store = FILE;\n\
         PRAGMA mmap_size = {MMAP_SIZE};\n\
         PRAGMA hard_heap_limit = {heap_limit};"
    );
    conn.execute_batch(&sql)?;
    Ok(())
}

/// Applies read-write WAL, mmap, and cache pragmas.
///
/// Uses `temp_store = FILE` and `hard_heap_limit` to bound SQLite memory growth.
pub fn apply_read_write_pragmas(conn: &Connection) -> Result<()> {
    let heap_limit = sqlite_hard_heap_limit_bytes();
    let sql = format!(
        "PRAGMA journal_mode = WAL;\n\
         PRAGMA synchronous = NORMAL;\n\
         PRAGMA busy_timeout = 5000;\n\
         PRAGMA cache_size = -131072;\n\
         PRAGMA temp_store = FILE;\n\
         PRAGMA mmap_size = {MMAP_SIZE};\n\
         PRAGMA auto_vacuum = INCREMENTAL;\n\
         PRAGMA hard_heap_limit = {heap_limit};"
    );
    conn.execute_batch(&sql)?;
    Ok(())
}

/// Reads `PRAGMA user_version` and validates it against v7.
///
/// For writable empty databases (`user_version == 0` and no `nodes` table), initializes the v7 schema.
pub fn verify_or_init_schema(conn: &Connection, read_only: bool) -> Result<i32> {
    let ver: i32 = conn.query_row("PRAGMA user_version;", [], |row| row.get(0))?;

    if ver == 0 {
        let has_nodes: i64 = conn.query_row(
            "SELECT COUNT(*) FROM sqlite_master WHERE type='table' AND name='nodes';",
            [],
            |row| row.get(0),
        )?;

        if has_nodes > 0 {
            return Err(StorageError::OutdatedSchema {
                found: 1,
                expected: CURRENT_SCHEMA_VERSION,
            });
        }

        if read_only {
            return Err(StorageError::OutdatedSchema {
                found: 0,
                expected: CURRENT_SCHEMA_VERSION,
            });
        }

        create_v7_schema(conn)?;
        conn.execute_batch(&format!("PRAGMA user_version = {CURRENT_SCHEMA_VERSION};"))?;
        return Ok(CURRENT_SCHEMA_VERSION);
    }

    if ver < CURRENT_SCHEMA_VERSION {
        return Err(StorageError::OutdatedSchema {
            found: ver,
            expected: CURRENT_SCHEMA_VERSION,
        });
    }

    Ok(ver)
}

/// Creates the exact `graph.db` v7 tables and secondary indices from `SqliteGraphClient.Schema.cs`.
pub fn create_v7_schema(conn: &Connection) -> Result<()> {
    create_v7_tables(conn)?;
    create_v7_indices(conn)?;
    Ok(())
}

/// Creates only the `graph.db` v7 tables (no secondary indices) for fast bulk loading.
/// Call [`create_v7_indices`] after all rows are inserted so SQLite builds every B-tree
/// via sequential merge-sort instead of random per-row page splits.
pub fn create_v7_tables(conn: &Connection) -> Result<()> {
    conn.execute_batch(V7_TABLES_DDL)?;
    Ok(())
}

/// Number of secondary SQLite indices created by [`create_v7_indices_with_progress`].
pub const V7_INDEX_COUNT: usize = V7_INDICES.len();

/// Creates all `graph.db` v7 secondary indices (idempotent via `IF NOT EXISTS`).
pub fn create_v7_indices(conn: &Connection) -> Result<()> {
    create_v7_indices_with_progress(conn, None)
}

/// Callback invoked during SQLite index creation with `(fraction_0_to_1, index_name)`.
pub type IndexProgressCallback<'a> = &'a dyn Fn(f32, &str);

/// Creates all `graph.db` v7 secondary indices one by one, invoking `on_progress` with
/// `(fraction_0_to_1, index_name)` after each index so large databases never appear frozen.
pub fn create_v7_indices_with_progress(
    conn: &Connection,
    on_progress: Option<IndexProgressCallback<'_>>,
) -> Result<()> {
    let total_weight: f32 = V7_INDICES.iter().map(|&(_, w, _)| w).sum();
    let mut done_weight = 0.0_f32;
    for &(name, weight, ddl) in V7_INDICES {
        if let Some(cb) = on_progress {
            let frac = if total_weight > 0.0 {
                done_weight / total_weight
            } else {
                0.0
            };
            cb(frac, name);
        }
        conn.execute_batch(ddl)?;
        done_weight += weight;
    }
    if let Some(cb) = on_progress {
        cb(1.0, "complete");
    }
    Ok(())
}

/// Creates the compact contentless FTS5 trigram index (`rowid = nodes.nid`, `full_name` only).
///
/// Uses `content='', contentless_delete=1` so no duplicate content table or `identifier_index`
/// embedding BLOBs are stored (~8.9× smaller than legacy `identifier_index` + `identifier_fts`),
/// while supporting incremental `DELETE FROM identifier_fts WHERE rowid = ?`.
pub fn create_compact_fts(conn: &Connection) -> Result<()> {
    conn.execute_batch(COMPACT_FTS_DDL)?;
    Ok(())
}

/// Metadata key/value identifying databases whose `identifier_fts` uses `rowid = nodes.nid`.
pub const META_FTS_MODE_KEY: &str = "fts_mode";
pub const META_FTS_MODE_CONTENTLESS_NID: &str = "contentless_nid";

/// Metadata key/value identifying databases whose `file_cards` + `file_keys_fts` projection is built.
pub const META_FILE_CARDS_VERSION_KEY: &str = "file_cards_version";
pub const META_FILE_CARDS_VERSION_VALUE: &str = "2";

/// Creates the `file_cards` metadata projection table and contentless `file_keys_fts` token index
/// powering single-shot key-only `graph_grep` queries (`rowid = file_cards.file_nid`).
pub fn create_file_cards_schema(conn: &Connection) -> Result<()> {
    conn.execute_batch(FILE_CARDS_DDL)?;
    Ok(())
}

const FILE_CARDS_DDL: &str = r#"
CREATE TABLE IF NOT EXISTS file_cards (
    file_nid     INTEGER PRIMARY KEY,
    file_path    TEXT NOT NULL UNIQUE,
    project      TEXT,
    is_test      INTEGER NOT NULL DEFAULT 0,
    is_generated INTEGER NOT NULL DEFAULT 0,
    layer        TEXT,
    domain       TEXT,
    writes_csv   TEXT,
    reads_csv    TEXT,
    queues_csv   TEXT,
    routes_csv   TEXT
);

CREATE INDEX IF NOT EXISTS idx_file_cards_prod ON file_cards(is_test, is_generated, project);

CREATE VIRTUAL TABLE IF NOT EXISTS file_keys_fts USING fts5(
    decl_keys,
    ref_keys,
    data_keys,
    io_keys,
    path_keys,
    content='',
    contentless_delete=1,
    tokenize="unicode61 tokenchars ':_-/'"
);
"#;

const COMPACT_FTS_DDL: &str = r#"
CREATE VIRTUAL TABLE IF NOT EXISTS identifier_fts USING fts5(
    full_name,
    content='',
    contentless_delete=1,
    tokenize='trigram'
);
"#;

const V7_TABLES_DDL: &str = r#"
CREATE TABLE IF NOT EXISTS nodes (
    nid INTEGER PRIMARY KEY,
    id TEXT NOT NULL,
    kind INTEGER NOT NULL,
    name TEXT,
    path TEXT,
    file_path TEXT,
    properties JSONB NOT NULL
);

CREATE TABLE IF NOT EXISTS edges (
    from_id INTEGER NOT NULL,
    to_id INTEGER NOT NULL,
    kind INTEGER NOT NULL,
    properties JSONB
);

CREATE TABLE IF NOT EXISTS file_registry (
    relative_path TEXT PRIMARY KEY,
    content_hash TEXT NOT NULL,
    last_modified_utc TEXT NOT NULL,
    size_bytes INTEGER NOT NULL DEFAULT -1,
    project_path TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS metadata (
    key TEXT PRIMARY KEY,
    value TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS intents (
    file_path TEXT PRIMARY KEY,
    workspace_id TEXT NOT NULL,
    file_id TEXT NOT NULL,
    content_hash TEXT NOT NULL,
    last_modified_utc TEXT NOT NULL,
    domain TEXT,
    layer TEXT,
    pattern TEXT,
    operation_type TEXT,
    capability_tag TEXT,
    intent_summary TEXT,
    target_entities TEXT,
    emitted_events TEXT,
    is_pure_domain INTEGER,
    error_count INTEGER DEFAULT 0,
    last_error TEXT,
    analyzed_at_utc TEXT
);
"#;

/// Individual v7 secondary indices `(name, relative_build_weight, ddl)`.
/// Weights reflect measured SQLite build times on multi-million row graphs (`edges` indices
/// take ~3x each `nodes` index, while `file_registry`/`intents` indices are near-instant).
const V7_INDICES: &[(&str, f32, &str)] = &[
    (
        "idx_file_registry_hash",
        0.1,
        "CREATE INDEX IF NOT EXISTS idx_file_registry_hash ON file_registry(content_hash);",
    ),
    (
        "idx_intents_ws",
        0.1,
        "CREATE INDEX IF NOT EXISTS idx_intents_ws ON intents(workspace_id);",
    ),
    (
        "idx_intents_file_id",
        0.1,
        "CREATE INDEX IF NOT EXISTS idx_intents_file_id ON intents(file_id);",
    ),
    (
        "idx_intents_file_path",
        0.1,
        "CREATE INDEX IF NOT EXISTS idx_intents_file_path ON intents(file_path);",
    ),
    (
        "idx_intents_domain",
        0.1,
        "CREATE INDEX IF NOT EXISTS idx_intents_domain ON intents(domain);",
    ),
    (
        "idx_intents_hash",
        0.1,
        "CREATE INDEX IF NOT EXISTS idx_intents_hash ON intents(content_hash);",
    ),
    (
        "idx_intents_errors",
        0.1,
        "CREATE INDEX IF NOT EXISTS idx_intents_errors ON intents(error_count);",
    ),
    (
        "idx_nodes_id",
        1.5,
        "CREATE UNIQUE INDEX IF NOT EXISTS idx_nodes_id ON nodes(id);",
    ),
    (
        "idx_nodes_kind",
        1.0,
        "CREATE INDEX IF NOT EXISTS idx_nodes_kind ON nodes(kind);",
    ),
    (
        "idx_nodes_kind_path",
        1.2,
        "CREATE INDEX IF NOT EXISTS idx_nodes_kind_path ON nodes(kind, path) WHERE path IS NOT NULL;",
    ),
    (
        "idx_nodes_kind_file_path",
        1.2,
        "CREATE INDEX IF NOT EXISTS idx_nodes_kind_file_path ON nodes(kind, file_path) WHERE file_path IS NOT NULL;",
    ),
    (
        "idx_nodes_kind_name",
        1.5,
        "CREATE INDEX IF NOT EXISTS idx_nodes_kind_name ON nodes(kind, name) WHERE name IS NOT NULL;",
    ),
    (
        "idx_nodes_name_kind",
        1.5,
        "CREATE INDEX IF NOT EXISTS idx_nodes_name_kind ON nodes(name, kind) WHERE name IS NOT NULL;",
    ),
    (
        "idx_nodes_kind_symbol",
        1.2,
        "CREATE INDEX IF NOT EXISTS idx_nodes_kind_symbol ON nodes(kind, json_extract(properties, '$.symbol')) WHERE json_extract(properties, '$.symbol') IS NOT NULL;",
    ),
    (
        "idx_edges_from_kind_to",
        3.5,
        "CREATE UNIQUE INDEX IF NOT EXISTS idx_edges_from_kind_to ON edges(from_id, kind, to_id);",
    ),
    (
        "idx_edges_to_kind_from",
        3.5,
        "CREATE INDEX IF NOT EXISTS idx_edges_to_kind_from ON edges(to_id, kind, from_id);",
    ),
    (
        "idx_edges_kind_from_to",
        3.5,
        "CREATE INDEX IF NOT EXISTS idx_edges_kind_from_to ON edges(kind, from_id, to_id);",
    ),
];
