//! Automatic exclusive-locked in-place SQLite `graph.db` schema and data migrator (`v1..v8` -> `v9`).
//!
//! Whenever an existing `graph.db` with an older `PRAGMA user_version` (`< CURRENT_SCHEMA_VERSION`)
//! is opened via [`crate::GraphStore::open_read_only`], [`crate::GraphStore::open`], or
//! [`crate::IndexedGraphWriter::load_file_registry`], CodeExplorer transparently acquires an
//! exclusive SQLite lock (`BEGIN EXCLUSIVE`), double-checks `PRAGMA user_version` to avoid
//! multi-process races, upgrades physical tables and JSONB enum encodings in-place, and bumps
//! `PRAGMA user_version` to [`CURRENT_SCHEMA_VERSION`].

use std::path::Path;
use std::time::Duration;

use ce_ontology::{edge_kind_enum_props, node_kind_enum_props, NodeKind};
use rusqlite::{Connection, OpenFlags, Transaction, TransactionBehavior};

use crate::error::{Result, StorageError};
use crate::functions::register_cypher_functions;
use crate::schema::{
    apply_read_write_pragmas, create_compact_fts, create_v7_indices, create_v7_tables,
    CURRENT_SCHEMA_VERSION, META_FTS_MODE_CONTENTLESS_NID, META_FTS_MODE_KEY,
};

/// Busy timeout used while waiting to acquire or observe an exclusive schema migration lock.
pub const MIGRATION_BUSY_TIMEOUT: Duration = Duration::from_secs(60);

/// Inspects `conn` and returns:
/// - `Ok(None)` when the database is brand-new / empty (`user_version == 0` and no `nodes` table).
/// - `Ok(Some(ver))` when an initialized database exists (`ver == 1` for legacy pre-`user_version`
///   databases that already contain a `nodes` table, otherwise `PRAGMA user_version`).
pub fn detect_effective_schema_version(conn: &Connection) -> Result<Option<i32>> {
    let ver: i32 = conn.query_row("PRAGMA user_version;", [], |row| row.get(0))?;
    if ver == 0 {
        let has_nodes: i64 = conn.query_row(
            "SELECT COUNT(*) FROM sqlite_master WHERE type='table' AND name='nodes';",
            [],
            |row| row.get(0),
        )?;
        if has_nodes > 0 {
            return Ok(Some(1));
        }
        return Ok(None);
    }
    Ok(Some(ver))
}

/// Returns `Ok(Some(found_ver))` when `conn` points to an existing database that needs in-place
/// migration (`found_ver < CURRENT_SCHEMA_VERSION`), or `Ok(None)` otherwise.
pub fn check_needs_migration(conn: &Connection) -> Result<Option<i32>> {
    match detect_effective_schema_version(conn)? {
        Some(ver) if ver < CURRENT_SCHEMA_VERSION => Ok(Some(ver)),
        _ => Ok(None),
    }
}

/// Returns `Ok(Some(found_ver))` when `db_path` exists on disk and its SQLite `user_version`
/// requires in-place migration (`found_ver < CURRENT_SCHEMA_VERSION`), or `Ok(None)` otherwise.
pub fn peek_needs_migration(db_path: &Path) -> Result<Option<i32>> {
    if !db_path.exists() {
        return Ok(None);
    }
    let flags = OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX;
    let conn = match Connection::open_with_flags(db_path, flags) {
        Ok(c) => c,
        Err(_) => return Ok(None),
    };
    let _ = conn.busy_timeout(Duration::from_millis(500));
    check_needs_migration(&conn)
}

/// Opens `db_path` in read-write mode, acquires an exclusive SQLite lock (`BEGIN EXCLUSIVE`),
/// double-checks the live `PRAGMA user_version`, and migrates the database in-place to
/// [`CURRENT_SCHEMA_VERSION`].
pub fn migrate_database_file(db_path: &Path, found_hint: i32) -> Result<i32> {
    migrate_database_file_with_progress(db_path, found_hint, |_, _| {})
}

/// Like [`migrate_database_file`], reporting live `(percentage: 0..=100, message)` milestones
/// to `on_progress` as tables, indices, FTS5, and JSONB ontology enums are converted.
pub fn migrate_database_file_with_progress<F>(
    db_path: &Path,
    found_hint: i32,
    mut on_progress: F,
) -> Result<i32>
where
    F: FnMut(u32, &str),
{
    on_progress(
        2,
        &format!(
            "Opening graph database for schema migration (v{found_hint} -> v{CURRENT_SCHEMA_VERSION})..."
        ),
    );
    let flags = OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX;
    let mut rw_conn = match Connection::open_with_flags(db_path, flags) {
        Ok(c) => c,
        Err(rusqlite::Error::SqliteFailure(err, _))
            if err.code == rusqlite::ErrorCode::ReadOnly
                || err.code == rusqlite::ErrorCode::CannotOpen =>
        {
            return Err(StorageError::OutdatedSchema {
                found: found_hint,
                expected: CURRENT_SCHEMA_VERSION,
            });
        }
        Err(e) => return Err(StorageError::Sqlite(e)),
    };

    rw_conn.busy_timeout(MIGRATION_BUSY_TIMEOUT)?;
    apply_read_write_pragmas(&rw_conn)?;
    register_cypher_functions(&rw_conn)?;

    let upgraded_ver = migrate_open_connection_with_progress(&mut rw_conn, &mut on_progress)?;
    on_progress(98, "Checkpointing WAL journal...");
    let _ = rw_conn.execute_batch("PRAGMA wal_checkpoint(PASSIVE);");
    on_progress(
        100,
        &format!("Database schema migrated (v{found_hint} -> v{upgraded_ver})."),
    );
    Ok(upgraded_ver)
}

/// Acquires `BEGIN EXCLUSIVE` on an already-open read-write `Connection` (with Cypher functions
/// registered) and upgrades the schema and stored properties to [`CURRENT_SCHEMA_VERSION`].
pub fn migrate_open_connection(conn: &mut Connection) -> Result<i32> {
    migrate_open_connection_with_progress(conn, &mut |_, _| {})
}

/// Like [`migrate_open_connection`], reporting `(percentage, step_message)` milestones.
pub fn migrate_open_connection_with_progress<F>(
    conn: &mut Connection,
    on_progress: &mut F,
) -> Result<i32>
where
    F: FnMut(u32, &str),
{
    conn.busy_timeout(MIGRATION_BUSY_TIMEOUT)?;
    on_progress(5, "Acquiring exclusive SQLite lock...");
    let tx = conn.transaction_with_behavior(TransactionBehavior::Exclusive)?;

    let Some(from_ver) = detect_effective_schema_version(&tx)? else {
        // Brand-new empty DB: initialize fresh schema directly under the exclusive lock.
        create_v7_tables(&tx)?;
        create_v7_indices(&tx)?;
        create_compact_fts(&tx)?;
        tx.execute(
            "INSERT OR REPLACE INTO metadata (key, value) VALUES (?1, ?2);",
            rusqlite::params![META_FTS_MODE_KEY, META_FTS_MODE_CONTENTLESS_NID],
        )?;
        tx.execute_batch(&format!("PRAGMA user_version = {CURRENT_SCHEMA_VERSION};"))?;
        tx.commit()?;
        return Ok(CURRENT_SCHEMA_VERSION);
    };

    // Double-checked locking: another process/thread may have completed the migration while we waited.
    if from_ver >= CURRENT_SCHEMA_VERSION {
        tx.commit()?;
        return Ok(from_ver);
    }

    run_migration_steps(&tx, from_ver, on_progress)?;
    on_progress(
        96,
        &format!("Committing migrated schema v{CURRENT_SCHEMA_VERSION}..."),
    );
    tx.execute_batch(&format!("PRAGMA user_version = {CURRENT_SCHEMA_VERSION};"))?;
    tx.commit()?;
    Ok(CURRENT_SCHEMA_VERSION)
}

fn run_migration_steps<F>(
    tx: &Transaction<'_>,
    from_ver: i32,
    on_progress: &mut F,
) -> Result<()>
where
    F: FnMut(u32, &str),
{
    if from_ver < 7 {
        migrate_pre_v7_to_v7(tx, from_ver, on_progress)?;
    }
    if from_ver < 8 {
        let start_pct = if from_ver < 7 { 55 } else { 10 };
        migrate_v7_enums_to_v8(tx, start_pct, 95, on_progress)?;
    } else {
        on_progress(
            85,
            &format!("Updating schema version metadata (v{from_ver} -> v{CURRENT_SCHEMA_VERSION})..."),
        );
    }
    // v8 -> v9: physical SQLite tables, indices, FTS5, and v8 numeric enum codes are identical;
    // new optional properties (`TypeProps.is_external`) default gracefully via COALESCE(..., 0).
    Ok(())
}

/// Upgrades legacy `v1..v6` databases (or pre-v7 `user_version` DBs) to the canonical `v7+`
/// integer-`nid` table layout, secondary indices, and contentless FTS5 trigram index.
fn migrate_pre_v7_to_v7<F>(
    tx: &Transaction<'_>,
    from_ver: i32,
    on_progress: &mut F,
) -> Result<()>
where
    F: FnMut(u32, &str),
{
    on_progress(10, "Inspecting legacy table layout...");
    let mut has_nid = false;
    let mut has_name = false;
    let mut has_path = false;
    let mut has_file_path = false;
    {
        let mut stmt = tx.prepare("PRAGMA table_info('nodes');")?;
        let cols = stmt.query_map([], |r| r.get::<_, String>(1))?;
        for col in cols.flatten() {
            match col.as_str() {
                "nid" => has_nid = true,
                "name" => has_name = true,
                "path" => has_path = true,
                "file_path" => has_file_path = true,
                _ => {}
            }
        }
    }

    let has_edges_table: bool = tx.query_row(
        "SELECT COUNT(*) FROM sqlite_master WHERE type='table' AND name='edges';",
        [],
        |r| Ok(r.get::<_, i64>(0)? > 0),
    )?;

    if from_ver < 3 && has_edges_table && !has_nid {
        tx.execute_batch(
            "DELETE FROM edges WHERE from_id IN (
                SELECT p1.id FROM nodes p1
                WHERE p1.kind = 'Project' AND (p1.id LIKE '%:project:%' OR p1.id LIKE '%:project')
                AND EXISTS (
                    SELECT 1 FROM nodes p2
                    WHERE p2.kind = 'Project' AND p2.id LIKE '%:p:%'
                    AND json_extract(p2.properties, '$.path') = json_extract(p1.properties, '$.path')
                )
            );
            DELETE FROM edges WHERE to_id IN (
                SELECT p1.id FROM nodes p1
                WHERE p1.kind = 'Project' AND (p1.id LIKE '%:project:%' OR p1.id LIKE '%:project')
                AND EXISTS (
                    SELECT 1 FROM nodes p2
                    WHERE p2.kind = 'Project' AND p2.id LIKE '%:p:%'
                    AND json_extract(p2.properties, '$.path') = json_extract(p1.properties, '$.path')
                )
            );
            DELETE FROM nodes
            WHERE kind = 'Project' AND (id LIKE '%:project:%' OR id LIKE '%:project')
            AND EXISTS (
                SELECT 1 FROM nodes p2
                WHERE p2.kind = 'Project' AND p2.id LIKE '%:p:%'
                AND json_extract(p2.properties, '$.path') = json_extract(nodes.properties, '$.path')
            );",
        )?;
    }

    // Ensure JSONB binary storage on any legacy text JSON rows before jsonb_remove / jsonb_set.
    on_progress(14, "Normalizing JSONB node and edge properties...");
    tx.execute_batch(
        "UPDATE nodes SET properties = jsonb(properties) WHERE typeof(properties) = 'text';",
    )?;
    if has_edges_table {
        tx.execute_batch(
            "UPDATE edges SET properties = jsonb(properties) \
             WHERE properties IS NOT NULL AND typeof(properties) = 'text';",
        )?;
    }

    if !has_nid {
        on_progress(22, "Converting nodes table to compact integer nid layout...");
        tx.execute_batch(
            "DROP INDEX IF EXISTS idx_nodes_id;
             DROP INDEX IF EXISTS idx_nodes_kind;
             DROP INDEX IF EXISTS idx_nodes_kind_path;
             DROP INDEX IF EXISTS idx_nodes_kind_file_path;
             DROP INDEX IF EXISTS idx_nodes_kind_name;
             DROP INDEX IF EXISTS idx_nodes_name_kind;
             DROP INDEX IF EXISTS idx_nodes_kind_symbol;
             DROP INDEX IF EXISTS idx_nodes_kind_lower_path;
             DROP INDEX IF EXISTS idx_edges_from_kind_to;
             DROP INDEX IF EXISTS idx_edges_to_kind_from;
             DROP INDEX IF EXISTS idx_edges_kind_from_to;
             DROP INDEX IF EXISTS idx_edges_unique;",
        )?;

        let name_expr = if has_name {
            "COALESCE(name, json_extract(properties, '$.name'))"
        } else {
            "json_extract(properties, '$.name')"
        };
        let path_expr = if has_path {
            "COALESCE(path, json_extract(properties, '$.path'))"
        } else {
            "json_extract(properties, '$.path')"
        };
        let file_path_expr = if has_file_path {
            "COALESCE(file_path, json_extract(properties, '$.file_path'))"
        } else {
            "json_extract(properties, '$.file_path')"
        };

        tx.execute_batch(&format!(
            "CREATE TABLE nodes_v7 (
                nid INTEGER PRIMARY KEY,
                id TEXT NOT NULL,
                kind INTEGER NOT NULL,
                name TEXT,
                path TEXT,
                file_path TEXT,
                properties JSONB NOT NULL
            );
            INSERT INTO nodes_v7 (nid, id, kind, name, path, file_path, properties)
            SELECT
                rowid,
                id,
                CASE WHEN typeof(kind) = 'integer' THEN kind ELSE ce_node_kind_id(kind) END,
                {name_expr},
                {path_expr},
                {file_path_expr},
                jsonb_remove(properties, '$.id', '$.name', '$.path', '$.file_path')
            FROM nodes;"
        ))?;

        tx.execute_batch(
            "CREATE TABLE edges_v7 (
                from_id INTEGER NOT NULL,
                to_id INTEGER NOT NULL,
                kind INTEGER NOT NULL,
                properties JSONB
            );",
        )?;

        if has_edges_table {
            on_progress(36, "Remapping graph edges to integer nid endpoints...");
            tx.execute_batch(
                "CREATE INDEX idx_tmp_nodes_v7_id ON nodes_v7(id);
                 INSERT OR IGNORE INTO edges_v7 (from_id, to_id, kind, properties)
                 SELECT
                     CASE WHEN typeof(e.from_id) = 'integer' THEN e.from_id ELSE fn.nid END,
                     CASE WHEN typeof(e.to_id) = 'integer' THEN e.to_id ELSE tn.nid END,
                     CASE WHEN typeof(e.kind) = 'integer' THEN e.kind ELSE ce_rel_kind_id(e.kind) END,
                     e.properties
                 FROM edges e
                 LEFT JOIN nodes_v7 fn ON typeof(e.from_id) != 'integer' AND fn.id = e.from_id
                 LEFT JOIN nodes_v7 tn ON typeof(e.to_id) != 'integer' AND tn.id = e.to_id
                 WHERE (typeof(e.from_id) = 'integer' OR fn.nid IS NOT NULL)
                   AND (typeof(e.to_id) = 'integer' OR tn.nid IS NOT NULL);
                 DROP INDEX idx_tmp_nodes_v7_id;
                 DROP TABLE edges;",
            )?;
        }

        tx.execute_batch(
            "DROP TABLE nodes;
             ALTER TABLE nodes_v7 RENAME TO nodes;
             ALTER TABLE edges_v7 RENAME TO edges;",
        )?;
    }

    // Ensure all v7+ auxiliary tables (`edges`, `file_registry`, `metadata`, `intents`) exist.
    create_v7_tables(tx)?;

    let has_size_bytes: i64 = tx.query_row(
        "SELECT COUNT(*) FROM pragma_table_info('file_registry') WHERE name = 'size_bytes';",
        [],
        |r| r.get(0),
    )?;
    if has_size_bytes == 0 {
        tx.execute_batch(
            "ALTER TABLE file_registry ADD COLUMN size_bytes INTEGER NOT NULL DEFAULT -1;",
        )?;
    }

    on_progress(46, "Rebuilding B-tree graph indices...");
    create_v7_indices(tx)?;

    // Upgrade legacy FTS tables to compact contentless `identifier_fts` (`rowid = nodes.nid`).
    let fts_mode: Option<String> = tx
        .query_row(
            "SELECT value FROM metadata WHERE key = ?1 LIMIT 1;",
            rusqlite::params![META_FTS_MODE_KEY],
            |r| r.get(0),
        )
        .ok();
    if fts_mode.as_deref() != Some(META_FTS_MODE_CONTENTLESS_NID) {
        on_progress(50, "Rebuilding contentless trigram search index...");
        tx.execute_batch(
            "DROP TABLE IF EXISTS identifier_index;
             DROP TABLE IF EXISTS identifier_fts;",
        )?;
        create_compact_fts(tx)?;
        let excluded_kinds = [
            NodeKind::Scope.id(),
            NodeKind::CallLiteral.id(),
            NodeKind::CallArgument.id(),
            NodeKind::FilesStructure.id(),
            NodeKind::ProjectsStructure.id(),
            NodeKind::SyntaxStructure.id(),
            NodeKind::SemanticStructure.id(),
            NodeKind::LogicalStructure.id(),
        ];
        let excluded_sql = excluded_kinds
            .iter()
            .map(i32::to_string)
            .collect::<Vec<_>>()
            .join(", ");
        tx.execute_batch(&format!(
            "INSERT INTO identifier_fts (rowid, full_name) \
             SELECT nid, name FROM nodes \
             WHERE name IS NOT NULL AND name != '' AND kind NOT IN ({excluded_sql});"
        ))?;
        tx.execute(
            "INSERT OR REPLACE INTO metadata (key, value) VALUES (?1, ?2);",
            rusqlite::params![META_FTS_MODE_KEY, META_FTS_MODE_CONTENTLESS_NID],
        )?;
    }

    Ok(())
}

/// Converts `v7` string-encoded closed ontology enum properties inside `nodes.properties` and
/// `edges.properties` JSONB into `v8+` compact `u8` integer codes using indexed per-kind updates.
fn migrate_v7_enums_to_v8<F>(
    tx: &Transaction<'_>,
    start_pct: u32,
    end_pct: u32,
    on_progress: &mut F,
) -> Result<()>
where
    F: FnMut(u32, &str),
{
    let active_node_kinds: Vec<i32> = (0..=128)
        .filter(|&k| !node_kind_enum_props(k).is_empty())
        .collect();
    let active_edge_kinds: Vec<i32> = (0..=128)
        .filter(|&k| !edge_kind_enum_props(k).is_empty())
        .collect();
    let total_steps = (active_node_kinds.len() + active_edge_kinds.len()).max(1);
    let mut completed_steps = 0usize;
    let span = end_pct.saturating_sub(start_pct);

    for kind_id in active_node_kinds {
        let enum_props = node_kind_enum_props(kind_id);
        let pct = start_pct + ((completed_steps * span as usize) / total_steps) as u32;
        on_progress(
            pct,
            &format!(
                "Encoding node ontology enums ({}/{})...",
                completed_steps + 1,
                total_steps
            ),
        );
        tx.execute(
            "UPDATE nodes SET properties = jsonb(properties) WHERE kind = ?1 AND typeof(properties) = 'text';",
            rusqlite::params![kind_id],
        )?;
        for &(prop_name, enum_name) in enum_props {
            let json_path = format!("$.{prop_name}");
            tx.execute(
                "UPDATE nodes \
                 SET properties = jsonb_set( \
                     properties, \
                     ?1, \
                     COALESCE(ce_enum_encode(?2, json_extract(properties, ?1)), json_extract(properties, ?1)) \
                 ) \
                 WHERE kind = ?3 AND json_type(properties, ?1) = 'text';",
                rusqlite::params![json_path, enum_name, kind_id],
            )?;
        }
        completed_steps += 1;
    }

    for edge_kind_id in active_edge_kinds {
        let enum_props = edge_kind_enum_props(edge_kind_id);
        let pct = start_pct + ((completed_steps * span as usize) / total_steps) as u32;
        on_progress(
            pct,
            &format!(
                "Encoding edge ontology enums ({}/{})...",
                completed_steps + 1,
                total_steps
            ),
        );
        tx.execute(
            "UPDATE edges SET properties = jsonb(properties) \
             WHERE kind = ?1 AND properties IS NOT NULL AND typeof(properties) = 'text';",
            rusqlite::params![edge_kind_id],
        )?;
        for &(prop_name, enum_name) in enum_props {
            let json_path = format!("$.{prop_name}");
            tx.execute(
                "UPDATE edges \
                 SET properties = jsonb_set( \
                     properties, \
                     ?1, \
                     COALESCE(ce_enum_encode(?2, json_extract(properties, ?1)), json_extract(properties, ?1)) \
                 ) \
                 WHERE kind = ?3 AND properties IS NOT NULL AND json_type(properties, ?1) = 'text';",
                rusqlite::params![json_path, enum_name, edge_kind_id],
            )?;
        }
        completed_steps += 1;
    }

    Ok(())
}
