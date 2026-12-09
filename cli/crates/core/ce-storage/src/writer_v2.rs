//! Direct integer-indexed (`nid`) atomic SQLite `graph.db` writer and `FileSnapshot` cache loader
//! for `ce-indexer-v2`.
//!
//! Keeps all `rusqlite` access inside `ce-storage` (`SIG-P-B-002` / `SIG-S-B-001`), preserves
//! `intents` rows for unchanged `(file_path, content_hash)` entries across rebuilds, and reuses
//! the v7 table DDL, secondary indices, and contentless FTS5 trigram index.

use std::path::Path;
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use ce_ontology::{NodeKind, RelationshipKind};
use rusqlite::{params, Connection, OpenFlags};
use rustc_hash::{FxHashMap, FxHashSet};

use crate::error::{Result, StorageError};
use crate::schema::{
    create_compact_fts, create_v7_indices, create_v7_tables, CURRENT_SCHEMA_VERSION,
    META_FTS_MODE_CONTENTLESS_NID, META_FTS_MODE_KEY,
};

/// Counts and sub-phase timings returned after writing `graph.db`.
#[derive(Debug, Clone, Copy, Default)]
pub struct WriteStats {
    pub nodes_written: usize,
    pub edges_written: usize,
    pub nodes_ms: u64,
    pub edges_ms: u64,
    pub indices_ms: u64,
}

/// Pre-compacted node record whose `nid` (`1..=N`) maps directly to `nodes.nid`.
#[derive(Debug, Clone)]
pub struct IndexedNodeRecord<'a> {
    pub nid: i64,
    pub id: &'a str,
    pub kind: NodeKind,
    pub name: &'a str,
    pub path: Option<&'a str>,
    pub file_path: Option<&'a str>,
    pub properties_json: String,
}

/// Pre-compacted edge record referencing integer `nodes.nid` handles directly (zero string lookup).
#[derive(Debug, Clone)]
pub struct IndexedEdgeRecord {
    pub from_nid: i64,
    pub to_nid: i64,
    pub kind: RelationshipKind,
    pub properties_json: Option<String>,
}

/// `file_registry` row carrying an optional serialized `FileSnapshot` / `ManifestSnapshot`.
#[derive(Debug, Clone)]
pub struct SnapshotRegistryEntry {
    pub relative_path: String,
    pub content_hash: String,
    pub last_modified_utc: String,
    pub size_bytes: i64,
    pub project_path: String,
    pub snapshot_json: Option<String>,
}

/// Metadata + per-file snapshot cache loaded from an existing `graph.db` for incremental scans.
#[derive(Debug, Default)]
pub struct StoredSnapshotCache {
    pub metadata: FxHashMap<String, String>,
    pub files: FxHashMap<String, SnapshotRegistryEntry>,
}

/// Preserved `intents` table row carried across atomic full/incremental DB swaps.
struct PreservedIntentRow {
    file_path: String,
    workspace_id: String,
    file_id: String,
    content_hash: String,
    last_modified_utc: String,
    domain: Option<String>,
    layer: Option<String>,
    pattern: Option<String>,
    operation_type: Option<String>,
    capability_tag: Option<String>,
    intent_summary: Option<String>,
    target_entities: Option<String>,
    emitted_events: Option<String>,
    is_pure_domain: Option<i64>,
    error_count: Option<i64>,
    last_error: Option<String>,
    analyzed_at_utc: Option<String>,
}

/// Atomic bulk writer and snapshot cache loader backed by v7-compatible SQLite tables.
pub struct IndexedGraphWriter;

impl IndexedGraphWriter {
    /// Loads `metadata` and `file_registry` (including `snapshot_json`) from `db_path`.
    /// Returns `Ok(None)` when `db_path` does not exist or cannot provide a v7+ snapshot table.
    pub fn load_snapshot_cache(db_path: &Path) -> Result<Option<StoredSnapshotCache>> {
        if !db_path.exists() {
            return Ok(None);
        }
        let flags = OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX;
        let conn = match Connection::open_with_flags(db_path, flags) {
            Ok(c) => c,
            Err(_) => return Ok(None),
        };
        let ver: i32 = conn
            .query_row("PRAGMA user_version;", [], |r| r.get(0))
            .unwrap_or(0);
        if ver < CURRENT_SCHEMA_VERSION {
            return Ok(None);
        }

        let mut cache = StoredSnapshotCache::default();
        if let Ok(mut stmt) = conn.prepare("SELECT key, value FROM metadata")
            && let Ok(rows) = stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))
        {
            for row in rows.flatten() {
                cache.metadata.insert(row.0, row.1);
            }
        }

        let mut stmt = conn.prepare(
            "SELECT relative_path, content_hash, last_modified_utc, size_bytes, project_path, snapshot_json \
             FROM file_registry",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok(SnapshotRegistryEntry {
                relative_path: r.get(0)?,
                content_hash: r.get(1)?,
                last_modified_utc: r.get(2)?,
                size_bytes: r.get(3)?,
                project_path: r.get(4)?,
                snapshot_json: r.get(5)?,
            })
        })?;
        for row in rows {
            let entry = row?;
            cache.files.insert(entry.relative_path.clone(), entry);
        }
        Ok(Some(cache))
    }

    /// Atomically writes compacted `nodes`, `edges`, `file_registry` (with snapshots), and
    /// `metadata` entries to `output_db` using a sibling temp database and safe `.bak` swap.
    pub fn write_atomic(
        output_db: &Path,
        workspace_root: &Path,
        nodes: &[IndexedNodeRecord<'_>],
        edges: &[IndexedEdgeRecord],
        file_registry: &[SnapshotRegistryEntry],
        extra_metadata: &[(&str, &str)],
        preserve_intents: bool,
    ) -> Result<WriteStats> {
        if let Some(parent) = output_db.parent()
            && !parent.as_os_str().is_empty()
            && !parent.exists()
        {
            std::fs::create_dir_all(parent).map_err(|e| {
                StorageError::InvalidQuery(format!(
                    "failed to create DB directory {}: {e}",
                    parent.display()
                ))
            })?;
        }

        let preserved = if preserve_intents && output_db.exists() {
            read_matching_intents(output_db, file_registry)
        } else {
            Vec::new()
        };

        let file_name = output_db
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("graph.db");
        let pid = std::process::id();
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let tmp_path = output_db.with_file_name(format!(".{file_name}.tmp.{pid}.{nanos}"));

        let write_res = (|| -> Result<WriteStats> {
            let mut conn = Connection::open(&tmp_path)?;
            let stats = write_into_connection(
                &mut conn,
                workspace_root,
                nodes,
                edges,
                file_registry,
                extra_metadata,
                &preserved,
            )?;
            conn.execute_batch(
                "PRAGMA locking_mode = NORMAL;\n\
                 PRAGMA journal_mode = WAL;\n\
                 PRAGMA synchronous = NORMAL;\n\
                 PRAGMA wal_checkpoint(TRUNCATE);",
            )?;
            drop(conn);
            let _ = std::fs::remove_file(format!("{}-wal", tmp_path.display()));
            let _ = std::fs::remove_file(format!("{}-shm", tmp_path.display()));
            Ok(stats)
        })();

        match write_res {
            Ok(stats) => {
                swap_temp_into_target(&tmp_path, output_db, file_name, pid, nanos)?;
                Ok(stats)
            }
            Err(e) => {
                let _ = std::fs::remove_file(&tmp_path);
                let _ = std::fs::remove_file(format!("{}-wal", tmp_path.display()));
                let _ = std::fs::remove_file(format!("{}-shm", tmp_path.display()));
                Err(e)
            }
        }
    }
}

fn write_into_connection(
    conn: &mut Connection,
    workspace_root: &Path,
    nodes: &[IndexedNodeRecord<'_>],
    edges: &[IndexedEdgeRecord],
    file_registry: &[SnapshotRegistryEntry],
    extra_metadata: &[(&str, &str)],
    preserved_intents: &[PreservedIntentRow],
) -> Result<WriteStats> {
    conn.execute_batch(
        "PRAGMA page_size = 16384;\n\
         PRAGMA journal_mode = OFF;\n\
         PRAGMA synchronous = OFF;\n\
         PRAGMA locking_mode = EXCLUSIVE;\n\
         PRAGMA temp_store = MEMORY;\n\
         PRAGMA cache_size = -262144;\n\
         PRAGMA threads = 4;",
    )?;

    create_v7_tables(conn)?;
    conn.execute_batch(&format!("PRAGMA user_version = {CURRENT_SCHEMA_VERSION};"))?;
    let empty_jsonb: Vec<u8> = conn.query_row("SELECT jsonb('{}')", [], |r| r.get(0))?;

    let tx = conn.transaction()?;

    let t_nodes = Instant::now();
    {
        let mut stmt_props = tx.prepare_cached(
            "INSERT INTO nodes (nid, id, kind, name, path, file_path, properties) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, jsonb(?7))",
        )?;
        let mut stmt_empty = tx.prepare_cached(
            "INSERT INTO nodes (nid, id, kind, name, path, file_path, properties) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
        )?;
        for node in nodes {
            if node.properties_json.is_empty() || node.properties_json == "{}" {
                stmt_empty.execute(params![
                    node.nid,
                    node.id,
                    node.kind.id(),
                    node.name,
                    node.path,
                    node.file_path,
                    empty_jsonb.as_slice(),
                ])?;
            } else {
                stmt_props.execute(params![
                    node.nid,
                    node.id,
                    node.kind.id(),
                    node.name,
                    node.path,
                    node.file_path,
                    node.properties_json.as_str(),
                ])?;
            }
        }
    }
    let nodes_ms = t_nodes.elapsed().as_millis() as u64;

    let t_edges = Instant::now();
    {
        let mut stmt_plain = tx.prepare_cached(
            "INSERT INTO edges (from_id, to_id, kind, properties) VALUES (?1, ?2, ?3, NULL)",
        )?;
        let mut stmt_props = tx.prepare_cached(
            "INSERT INTO edges (from_id, to_id, kind, properties) VALUES (?1, ?2, ?3, jsonb(?4))",
        )?;
        for edge in edges {
            match edge.properties_json.as_deref() {
                Some(json) if !json.is_empty() && json != "{}" => {
                    stmt_props.execute(params![
                        edge.from_nid,
                        edge.to_nid,
                        edge.kind.id(),
                        json
                    ])?;
                }
                _ => {
                    stmt_plain.execute(params![edge.from_nid, edge.to_nid, edge.kind.id()])?;
                }
            }
        }
    }
    let edges_ms = t_edges.elapsed().as_millis() as u64;

    if !file_registry.is_empty() {
        let mut stmt_reg = tx.prepare_cached(
            "INSERT OR REPLACE INTO file_registry \
             (relative_path, content_hash, last_modified_utc, size_bytes, project_path, snapshot_json) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        )?;
        for entry in file_registry {
            stmt_reg.execute(params![
                entry.relative_path.as_str(),
                entry.content_hash.as_str(),
                entry.last_modified_utc.as_str(),
                entry.size_bytes,
                entry.project_path.as_str(),
                entry.snapshot_json.as_deref(),
            ])?;
        }
    }

    if !preserved_intents.is_empty() {
        let mut stmt_int = tx.prepare_cached(
            "INSERT OR REPLACE INTO intents \
             (file_path, workspace_id, file_id, content_hash, last_modified_utc, \
              domain, layer, pattern, operation_type, capability_tag, intent_summary, \
              target_entities, emitted_events, is_pure_domain, error_count, last_error, analyzed_at_utc) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17)",
        )?;
        for row in preserved_intents {
            stmt_int.execute(params![
                row.file_path,
                row.workspace_id,
                row.file_id,
                row.content_hash,
                row.last_modified_utc,
                row.domain,
                row.layer,
                row.pattern,
                row.operation_type,
                row.capability_tag,
                row.intent_summary,
                row.target_entities,
                row.emitted_events,
                row.is_pure_domain,
                row.error_count,
                row.last_error,
                row.analyzed_at_utc,
            ])?;
        }
    }

    {
        let mut stmt_meta =
            tx.prepare_cached("INSERT OR REPLACE INTO metadata (key, value) VALUES (?1, ?2)")?;
        let root_str = workspace_root.to_string_lossy();
        stmt_meta.execute(params!["workspace_root", root_str.as_ref()])?;
        stmt_meta.execute(params![META_FTS_MODE_KEY, META_FTS_MODE_CONTENTLESS_NID])?;
        for &(k, v) in extra_metadata {
            stmt_meta.execute(params![k, v])?;
        }
    }

    tx.commit()?;

    let t_idx = Instant::now();
    create_v7_indices(conn)?;
    create_compact_fts(conn)?;
    {
        let fts_tx = conn.transaction()?;
        {
            let mut stmt_fts = fts_tx.prepare_cached(
                "INSERT INTO identifier_fts (rowid, full_name) VALUES (?1, ?2)",
            )?;
            for node in nodes {
                if !node.name.is_empty() && is_fts_indexed_kind(node.kind) {
                    stmt_fts.execute(params![node.nid, node.name])?;
                }
            }
        }
        fts_tx.commit()?;
    }
    let indices_ms = t_idx.elapsed().as_millis() as u64;

    Ok(WriteStats {
        nodes_written: nodes.len(),
        edges_written: edges.len(),
        nodes_ms,
        edges_ms,
        indices_ms,
    })
}

fn is_fts_indexed_kind(kind: NodeKind) -> bool {
    !matches!(
        kind,
        NodeKind::Scope
            | NodeKind::CallLiteral
            | NodeKind::CallArgument
            | NodeKind::FilesStructure
            | NodeKind::ProjectsStructure
            | NodeKind::SyntaxStructure
            | NodeKind::SemanticStructure
            | NodeKind::LogicalStructure
    )
}

fn read_matching_intents(
    db_path: &Path,
    file_registry: &[SnapshotRegistryEntry],
) -> Vec<PreservedIntentRow> {
    let valid: FxHashSet<(&str, &str)> = file_registry
        .iter()
        .map(|e| (e.relative_path.as_str(), e.content_hash.as_str()))
        .collect();
    if valid.is_empty() {
        return Vec::new();
    }
    let flags = OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX;
    let Ok(conn) = Connection::open_with_flags(db_path, flags) else {
        return Vec::new();
    };
    let Ok(mut stmt) = conn.prepare(
        "SELECT file_path, workspace_id, file_id, content_hash, last_modified_utc, \
         domain, layer, pattern, operation_type, capability_tag, intent_summary, \
         target_entities, emitted_events, is_pure_domain, error_count, last_error, analyzed_at_utc \
         FROM intents",
    ) else {
        return Vec::new();
    };
    let Ok(rows) = stmt.query_map([], |r| {
        Ok(PreservedIntentRow {
            file_path: r.get(0)?,
            workspace_id: r.get(1)?,
            file_id: r.get(2)?,
            content_hash: r.get(3)?,
            last_modified_utc: r.get(4)?,
            domain: r.get(5)?,
            layer: r.get(6)?,
            pattern: r.get(7)?,
            operation_type: r.get(8)?,
            capability_tag: r.get(9)?,
            intent_summary: r.get(10)?,
            target_entities: r.get(11)?,
            emitted_events: r.get(12)?,
            is_pure_domain: r.get(13)?,
            error_count: r.get(14)?,
            last_error: r.get(15)?,
            analyzed_at_utc: r.get(16)?,
        })
    }) else {
        return Vec::new();
    };
    rows.flatten()
        .filter(|row| valid.contains(&(row.file_path.as_str(), row.content_hash.as_str())))
        .collect()
}

fn swap_temp_into_target(
    tmp_path: &Path,
    output_db: &Path,
    file_name: &str,
    pid: u32,
    nanos: u128,
) -> Result<()> {
    let bak_path = output_db.with_file_name(format!(".{file_name}.bak.{pid}.{nanos}"));
    let had_existing = output_db.exists();
    if had_existing {
        let _ = std::fs::remove_file(format!("{}-wal", output_db.display()));
        let _ = std::fs::remove_file(format!("{}-shm", output_db.display()));
        if let Err(rename_err) = std::fs::rename(output_db, &bak_path) {
            // On Windows, another process (e.g. IDE MCP/HTTP server) may hold `graph.db` open
            // read-only (`os error 32` sharing violation). Fall back to SQLite's Online Backup
            // API to atomically overwrite pages in-place without unlinking the file handle.
            let backup_res = online_backup_replace(tmp_path, output_db);
            let _ = std::fs::remove_file(tmp_path);
            let _ = std::fs::remove_file(format!("{}-wal", tmp_path.display()));
            let _ = std::fs::remove_file(format!("{}-shm", tmp_path.display()));
            return backup_res.map_err(|bk_err| {
                StorageError::InvalidQuery(format!(
                    "failed to stage backup DB ({rename_err}); online backup fallback also failed ({bk_err})"
                ))
            });
        }
    }
    if let Err(e) = std::fs::rename(tmp_path, output_db) {
        if had_existing {
            let _ = std::fs::rename(&bak_path, output_db);
        }
        let _ = std::fs::remove_file(tmp_path);
        return Err(StorageError::InvalidQuery(format!(
            "failed to promote new graph DB: {e}"
        )));
    }
    if had_existing {
        let _ = std::fs::remove_file(&bak_path);
    }
    Ok(())
}

fn online_backup_replace(src_path: &Path, dst_path: &Path) -> Result<()> {
    let src = Connection::open_with_flags(
        src_path,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )?;
    let mut dst = Connection::open(dst_path)?;
    dst.busy_timeout(std::time::Duration::from_secs(5))?;
    {
        let backup = rusqlite::backup::Backup::new(&src, &mut dst)?;
        backup.run_to_completion(256, std::time::Duration::from_millis(10), None)?;
    }
    let _ = dst.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn swap_falls_back_to_online_backup_when_target_is_open_read_only() {
        let dir = std::env::temp_dir().join(format!(
            "ce_writer_v2_win_swap_{}",
            std::process::id()
        ));
        let _ = std::fs::create_dir_all(&dir);
        let db_path = dir.join("graph.db");
        let _ = std::fs::remove_file(&db_path);

        // 1. Write initial graph.db.
        let n1 = vec![IndexedNodeRecord {
            nid: 1,
            id: "ws:root",
            kind: NodeKind::Workspace,
            name: "v1",
            path: None,
            file_path: None,
            properties_json: "{}".to_owned(),
        }];
        IndexedGraphWriter::write_atomic(&db_path, &dir, &n1, &[], &[], &[], false)
            .expect("initial write");

        // 2. Keep a concurrent read-only handle open (simulating IDE ce.exe on Windows).
        let reader = Connection::open_with_flags(
            &db_path,
            OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )
        .expect("open read-only");
        let name_before: String = reader
            .query_row("SELECT name FROM nodes WHERE id = 'ws:root'", [], |r| r.get(0))
            .expect("read v1");
        assert_eq!(name_before, "v1");

        // 3. Rewrite graph.db while reader holds the handle open.
        let n2 = vec![IndexedNodeRecord {
            nid: 1,
            id: "ws:root",
            kind: NodeKind::Workspace,
            name: "v2",
            path: None,
            file_path: None,
            properties_json: "{}".to_owned(),
        }];
        IndexedGraphWriter::write_atomic(&db_path, &dir, &n2, &[], &[], &[], false)
            .expect("rewrite while locked read-only must succeed via online backup");

        drop(reader);
        let verify = Connection::open_with_flags(
            &db_path,
            OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )
        .expect("reopen");
        let name_after: String = verify
            .query_row("SELECT name FROM nodes WHERE id = 'ws:root'", [], |r| r.get(0))
            .expect("read v2");
        assert_eq!(name_after, "v2");
        drop(verify);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
