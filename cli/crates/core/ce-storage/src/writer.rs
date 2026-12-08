//! Atomic SQLite `graph.db` v7 bulk writer.
//!
//! All direct `rusqlite` writes, PRAGMAs, and atomic file replacement live here in `ce-storage`
//! so higher-layer crates (`ce-indexing`, `ce-analysis`, `ce-server`, `ce-cli`) never touch
//! SQLite or `rusqlite` directly (`SIG-P-B-002` / `SIG-S-B-001`).

use std::fmt::Write as _;
use std::path::Path;
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use ce_ontology::{NodeKind, RelationshipKind};
use rusqlite::{params, Connection};
use rustc_hash::{FxHashMap, FxHashSet};

use crate::error::{Result, StorageError};
use crate::schema::{
    create_compact_fts, create_v7_indices, create_v7_tables, CURRENT_SCHEMA_VERSION,
    META_FTS_MODE_CONTENTLESS_NID, META_FTS_MODE_KEY,
};

const NODE_BATCH_SIZE: usize = 32;
const EDGE_BATCH_SIZE: usize = 128;

/// Lightweight node payload accepted by [`SqliteGraphWriter`].
#[derive(Debug, Clone)]
pub struct GraphNodeRecord<'a> {
    pub id: &'a str,
    pub kind: NodeKind,
    pub name: &'a str,
    pub path: Option<&'a str>,
    pub file_path: Option<&'a str>,
    pub properties_json: String,
}

/// Lightweight edge payload accepted by [`SqliteGraphWriter`].
#[derive(Debug, Clone)]
pub struct GraphEdgeRecord<'a> {
    pub from_id: &'a str,
    pub to_id: &'a str,
    pub kind: RelationshipKind,
    pub properties_json: String,
}

/// Lightweight file metadata persisted to the `file_registry` table.
#[derive(Debug, Clone)]
pub struct FileRegistryEntry {
    pub relative_path: String,
    pub content_hash: String,
    pub last_modified_utc: String,
    pub size_bytes: i64,
    pub project_path: String,
}

/// Summary of an existing `graph.db` v7 database loaded for incremental scan diffing.
#[derive(Debug, Clone)]
pub struct StoredGraphSummary {
    pub node_count: usize,
    pub edge_count: usize,
    pub file_registry: FxHashMap<String, FileRegistryEntry>,
}

/// Minimal symbol metadata loaded from unchanged files so incremental scans can resolve
/// cross-file `UnresolvedRef`s without reparsing the rest of the workspace.
#[derive(Debug, Clone)]
pub struct StoredSymbolStub {
    pub id: String,
    pub kind: NodeKind,
    pub name: String,
    pub path: Option<String>,
    pub file_path: Option<String>,
}

/// Counts and sub-phase timings returned after writing `graph.db`.
#[derive(Debug, Clone, Copy, Default)]
pub struct WriteStats {
    pub nodes_written: usize,
    pub edges_written: usize,
    pub nodes_ms: u64,
    pub edges_ms: u64,
    pub indices_ms: u64,
}

/// Atomic bulk writer producing `graph.db` v7 compatible with [`crate::GraphStore`] and C# CodeExplorer.
pub struct SqliteGraphWriter;

impl SqliteGraphWriter {
    /// Atomically writes `nodes`, `edges`, and optional `file_registry` entries to `output_db`.
    ///
    /// Builds the database in a sibling temp file first, commits in a single transaction,
    /// switches to WAL mode with `PRAGMA user_version = 7`, closes the handle, and swaps
    /// `output_db` safely via a `.bak` backup so the previous DB is preserved on rename failure.
    pub fn write_atomic(
        output_db: &Path,
        workspace_root: &Path,
        nodes: &[GraphNodeRecord<'_>],
        edges: &[GraphEdgeRecord<'_>],
        file_registry: &[FileRegistryEntry],
    ) -> Result<WriteStats> {
        if let Some(parent) = output_db.parent()
            && !parent.as_os_str().is_empty() && !parent.exists() {
                std::fs::create_dir_all(parent).map_err(|e| StorageError::InvalidQuery(e.to_string()))?;
            }

        let pid = std::process::id();
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let file_name = output_db
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("graph.db");
        let tmp_path = output_db.with_file_name(format!(".{file_name}.tmp.{pid}.{nanos}"));

        let write_result = (|| -> Result<WriteStats> {
            let mut conn = Connection::open(&tmp_path)?;
            let stats = Self::write_into_connection(
                &mut conn,
                workspace_root,
                nodes,
                edges,
                file_registry,
            )?;
            conn.execute_batch(
                "PRAGMA locking_mode = NORMAL;\n\
                 PRAGMA journal_mode = WAL;\n\
                 PRAGMA synchronous = NORMAL;\n\
                 PRAGMA wal_checkpoint(TRUNCATE);\n\
                 PRAGMA optimize;",
            )?;
            drop(conn);
            Ok(stats)
        })();

        match write_result {
            Ok(stats) => {
                let _ = std::fs::remove_file(format!("{}-wal", tmp_path.display()));
                let _ = std::fs::remove_file(format!("{}-shm", tmp_path.display()));

                // Safe swap: move existing DB to `.bak`, rename `tmp` -> `output_db`, delete `.bak`,
                // and restore `.bak` if promoting `tmp` fails (e.g. antivirus/reader lock on Windows).
                let bak_path = output_db.with_file_name(format!(".{file_name}.bak.{pid}.{nanos}"));
                let had_existing = output_db.exists();
                if had_existing {
                    let _ = std::fs::remove_file(format!("{}-wal", output_db.display()));
                    let _ = std::fs::remove_file(format!("{}-shm", output_db.display()));
                    std::fs::rename(output_db, &bak_path)
                        .map_err(|e| StorageError::InvalidQuery(format!("failed to stage backup DB: {e}")))?;
                }

                if let Err(e) = std::fs::rename(&tmp_path, output_db) {
                    if had_existing {
                        let _ = std::fs::rename(&bak_path, output_db);
                    }
                    let _ = std::fs::remove_file(&tmp_path);
                    return Err(StorageError::InvalidQuery(format!(
                        "failed to promote new graph DB: {e}"
                    )));
                }

                if had_existing {
                    let _ = std::fs::remove_file(&bak_path);
                }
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

    /// Writes the v7 schema and bulk data into an open SQLite `Connection`.
    ///
    /// Uses 16 KB pages, deferred secondary index creation (tables -> bulk inserts -> `CREATE INDEX`),
    /// exclusive zero-journal pragmas with a 512 MB page cache, NULL for empty edge properties,
    /// and 32-row node / 128-row edge batched inserts for maximum throughput on million-node graphs.
    pub fn write_into_connection(
        conn: &mut Connection,
        workspace_root: &Path,
        nodes: &[GraphNodeRecord<'_>],
        edges: &[GraphEdgeRecord<'_>],
        file_registry: &[FileRegistryEntry],
    ) -> Result<WriteStats> {
        conn.execute_batch(
            "PRAGMA page_size = 16384;\n\
             PRAGMA journal_mode = OFF;\n\
             PRAGMA synchronous = OFF;\n\
             PRAGMA locking_mode = EXCLUSIVE;\n\
             PRAGMA temp_store = MEMORY;\n\
             PRAGMA cache_size = -524288;\n\
             PRAGMA threads = 4;",
        )?;

        create_v7_tables(conn)?;
        conn.execute_batch(&format!("PRAGMA user_version = {CURRENT_SCHEMA_VERSION};"))?;

        let empty_jsonb: Vec<u8> = conn.query_row("SELECT jsonb('{}')", [], |r| r.get(0))?;

        let tx = conn.transaction()?;

        let t_nodes = Instant::now();
        let mut id_to_nid: FxHashMap<&str, i64> =
            FxHashMap::with_capacity_and_hasher(nodes.len(), Default::default());
        let mut next_nid: i64 = 1;
        let mut nodes_written = 0usize;

        {
            let node_batch_sql = build_node_batch_sql(NODE_BATCH_SIZE);
            let mut stmt_node_batch = tx.prepare(&node_batch_sql)?;
            let mut stmt_props = tx.prepare_cached(
                "INSERT INTO nodes (nid, id, kind, name, path, file_path, properties) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, jsonb(?7))",
            )?;
            let mut stmt_empty = tx.prepare_cached(
                "INSERT INTO nodes (nid, id, kind, name, path, file_path, properties) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            )?;

            let mut prop_batch: Vec<(i64, &GraphNodeRecord<'_>)> = Vec::with_capacity(NODE_BATCH_SIZE);

            for node in nodes {
                if id_to_nid.contains_key(node.id) {
                    continue;
                }
                let nid = next_nid;
                next_nid += 1;
                id_to_nid.insert(node.id, nid);

                if is_empty_json(&node.properties_json) {
                    let stored_path = dedup_node_path(node.kind, node.path, node.file_path);
                    stmt_empty.execute(params![
                        nid,
                        node.id,
                        node.kind.id(),
                        node.name,
                        stored_path,
                        node.file_path,
                        empty_jsonb.as_slice(),
                    ])?;
                } else {
                    prop_batch.push((nid, node));
                    if prop_batch.len() == NODE_BATCH_SIZE {
                        for (idx, &(row_nid, n)) in prop_batch.iter().enumerate() {
                            let base = 1 + idx * 7;
                            let stored_path = dedup_node_path(n.kind, n.path, n.file_path);
                            stmt_node_batch.raw_bind_parameter(base, row_nid)?;
                            stmt_node_batch.raw_bind_parameter(base + 1, n.id)?;
                            stmt_node_batch.raw_bind_parameter(base + 2, n.kind.id())?;
                            stmt_node_batch.raw_bind_parameter(base + 3, n.name)?;
                            stmt_node_batch.raw_bind_parameter(base + 4, stored_path)?;
                            stmt_node_batch.raw_bind_parameter(base + 5, n.file_path)?;
                            stmt_node_batch.raw_bind_parameter(base + 6, n.properties_json.as_str())?;
                        }
                        stmt_node_batch.raw_execute()?;
                        prop_batch.clear();
                    }
                }
                nodes_written += 1;
            }

            for &(row_nid, n) in &prop_batch {
                let stored_path = dedup_node_path(n.kind, n.path, n.file_path);
                stmt_props.execute(params![
                    row_nid,
                    n.id,
                    n.kind.id(),
                    n.name,
                    stored_path,
                    n.file_path,
                    n.properties_json,
                ])?;
            }
        }
        let nodes_ms = t_nodes.elapsed().as_millis() as u64;

        let t_edges = Instant::now();
        let mut seen_edges: FxHashSet<(i64, i32, i64)> =
            FxHashSet::with_capacity_and_hasher(edges.len(), Default::default());
        let mut edges_written = 0usize;

        {
            let batch_sql = build_edge_batch_sql(EDGE_BATCH_SIZE);
            let mut stmt_edge_batch = tx.prepare(&batch_sql)?;
            let mut stmt_edge_null = tx.prepare_cached(
                "INSERT INTO edges (from_id, to_id, kind) VALUES (?1, ?2, ?3)",
            )?;
            let mut stmt_edge_props = tx.prepare_cached(
                "INSERT INTO edges (from_id, to_id, kind, properties) VALUES (?1, ?2, ?3, jsonb(?4))",
            )?;

            let mut empty_batch: Vec<(i64, i64, i32)> = Vec::with_capacity(EDGE_BATCH_SIZE);

            for edge in edges {
                let Some(&from_nid) = id_to_nid.get(edge.from_id) else {
                    continue;
                };
                let Some(&to_nid) = id_to_nid.get(edge.to_id) else {
                    continue;
                };
                let kind_id = edge.kind.id();
                if !seen_edges.insert((from_nid, kind_id, to_nid)) {
                    continue;
                }

                if is_empty_json(&edge.properties_json) {
                    empty_batch.push((from_nid, to_nid, kind_id));
                    if empty_batch.len() == EDGE_BATCH_SIZE {
                        for (idx, &(f, t, k)) in empty_batch.iter().enumerate() {
                            let base = 1 + idx * 3;
                            stmt_edge_batch.raw_bind_parameter(base, f)?;
                            stmt_edge_batch.raw_bind_parameter(base + 1, t)?;
                            stmt_edge_batch.raw_bind_parameter(base + 2, k)?;
                        }
                        stmt_edge_batch.raw_execute()?;
                        empty_batch.clear();
                    }
                } else {
                    stmt_edge_props.execute(params![
                        from_nid,
                        to_nid,
                        kind_id,
                        edge.properties_json
                    ])?;
                }
                edges_written += 1;
            }

            for &(f, t, k) in &empty_batch {
                stmt_edge_null.execute(params![f, t, k])?;
            }
        }
        let edges_ms = t_edges.elapsed().as_millis() as u64;

        if !file_registry.is_empty() {
            let now_secs = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|d| d.as_secs())
                .unwrap_or(0);
            let ts = format!("{now_secs}");
            let mut stmt = tx.prepare_cached(
                "INSERT OR REPLACE INTO file_registry \
                 (relative_path, content_hash, last_modified_utc, size_bytes, project_path, snapshot_json) \
                 VALUES (?1, ?2, ?3, ?4, ?5, NULL)",
            )?;
            for entry in file_registry {
                let entry_ts = if entry.last_modified_utc.is_empty() {
                    ts.as_str()
                } else {
                    entry.last_modified_utc.as_str()
                };
                stmt.execute(params![
                    entry.relative_path,
                    entry.content_hash,
                    entry_ts,
                    entry.size_bytes,
                    entry.project_path,
                ])?;
            }
        }

        {
            let mut stmt = tx.prepare_cached(
                "INSERT OR REPLACE INTO metadata (key, value) VALUES (?1, ?2)",
            )?;
            let ws_str = workspace_root.to_string_lossy();
            stmt.execute(params!["schema_version", CURRENT_SCHEMA_VERSION.to_string()])?;
            stmt.execute(params!["workspace_root", ws_str.as_ref()])?;
            stmt.execute(params!["indexed_by", "code-explorer-rs"])?;
            stmt.execute(params![META_FTS_MODE_KEY, META_FTS_MODE_CONTENTLESS_NID])?;
        }

        tx.commit()?;

        // Build all secondary B-tree indices and compact contentless FTS5 trigram index
        // after bulk insertion via sequential merge-sort.
        let t_idx = Instant::now();
        create_v7_indices(conn)?;
        populate_compact_fts(conn)?;
        let indices_ms = t_idx.elapsed().as_millis() as u64;

        Ok(WriteStats {
            nodes_written,
            edges_written,
            nodes_ms,
            edges_ms,
            indices_ms,
        })
    }

    /// Reads the `file_registry` table and node/edge counts from an existing `graph.db` v7.
    ///
    /// Returns `Ok(None)` when the database does not exist, uses a different schema version,
    /// or has an empty `file_registry`.
    pub fn read_file_registry(db_path: &Path) -> Result<Option<StoredGraphSummary>> {
        if !db_path.exists() {
            return Ok(None);
        }
        let conn = Connection::open_with_flags(
            db_path,
            rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )?;
        let version: i64 = conn
            .query_row("PRAGMA user_version;", [], |row| row.get(0))
            .unwrap_or(0);
        if version != i64::from(CURRENT_SCHEMA_VERSION) {
            return Ok(None);
        }

        let mut stmt = match conn.prepare(
            "SELECT relative_path, content_hash, last_modified_utc, size_bytes, project_path \
             FROM file_registry",
        ) {
            Ok(s) => s,
            Err(_) => return Ok(None),
        };

        let mut file_registry: FxHashMap<String, FileRegistryEntry> = FxHashMap::default();
        let rows = stmt.query_map([], |row| {
            Ok(FileRegistryEntry {
                relative_path: row.get(0)?,
                content_hash: row.get(1)?,
                last_modified_utc: row.get(2)?,
                size_bytes: row.get(3)?,
                project_path: row.get(4)?,
            })
        })?;
        for row in rows {
            let entry = row?;
            file_registry.insert(entry.relative_path.clone(), entry);
        }

        if file_registry.is_empty() {
            return Ok(None);
        }

        let node_count: usize = conn
            .query_row("SELECT COUNT(*) FROM nodes", [], |r| r.get::<_, i64>(0))
            .unwrap_or(0)
            .max(0) as usize;
        let edge_count: usize = conn
            .query_row("SELECT COUNT(*) FROM edges", [], |r| r.get::<_, i64>(0))
            .unwrap_or(0)
            .max(0) as usize;

        Ok(Some(StoredGraphSummary {
            node_count,
            edge_count,
            file_registry,
        }))
    }

    /// Loads lightweight symbol stubs (`File`, `Type`, `Function`, `Member`, `Endpoint`, `EntryPoint`,
    /// `Project`, `Table`, `Procedure`) for all unchanged files so incremental scans can resolve
    /// cross-file references from added/modified files against the existing graph.
    pub fn load_symbol_stubs(
        db_path: &Path,
        excluded_files: &FxHashSet<String>,
    ) -> Result<Vec<StoredSymbolStub>> {
        let conn = Connection::open_with_flags(
            db_path,
            rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )?;
        let mut stmt = conn.prepare(
            "SELECT id, kind, name, path, file_path FROM nodes \
             WHERE kind IN (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
        )?;
        let rows = stmt.query_map(
            params![
                NodeKind::File.id(),
                NodeKind::Type.id(),
                NodeKind::Function.id(),
                NodeKind::Member.id(),
                NodeKind::Endpoint.id(),
                NodeKind::EntryPoint.id(),
                NodeKind::Project.id(),
                NodeKind::Table.id(),
                NodeKind::Procedure.id(),
            ],
            |row| {
                let kind_id: i64 = row.get(1)?;
                Ok((
                    row.get::<_, String>(0)?,
                    kind_id,
                    row.get::<_, String>(2)?,
                    row.get::<_, Option<String>>(3)?,
                    row.get::<_, Option<String>>(4)?,
                ))
            },
        )?;

        let mut out = Vec::new();
        for row in rows {
            let (id, kind_id, name, path, file_path) = row?;
            if let Some(fp) = file_path.as_deref().or(path.as_deref())
                && excluded_files.contains(fp)
            {
                continue;
            }
            if let Some(kind) = NodeKind::from_id(kind_id as i32) {
                out.push(StoredSymbolStub {
                    id,
                    kind,
                    name,
                    path,
                    file_path,
                });
            }
        }
        Ok(out)
    }

    /// Applies an incremental delta to an existing `graph.db` v7 inside a single atomic transaction:
    /// 1. Removes all nodes (and incident edges) belonging to `removed_files` (`modified ∪ deleted`).
    /// 2. Deletes `file_registry` entries for `removed_files`.
    /// 3. Inserts `upserted_nodes` and `upserted_edges`, linking cleanly to unchanged nodes in the DB.
    /// 4. Upserts `upserted_registry` entries.
    pub fn apply_incremental_patch(
        db_path: &Path,
        removed_files: &[String],
        upserted_nodes: &[GraphNodeRecord<'_>],
        upserted_edges: &[GraphEdgeRecord<'_>],
        upserted_registry: &[FileRegistryEntry],
    ) -> Result<WriteStats> {
        let mut conn = Connection::open(db_path)?;
        conn.execute_batch(
            "PRAGMA journal_mode = WAL;\n\
             PRAGMA synchronous = NORMAL;\n\
             PRAGMA foreign_keys = OFF;\n\
             PRAGMA busy_timeout = 5000;",
        )?;

        let tx = conn.transaction()?;

        let has_nid_fts: bool = tx
            .query_row(
                "SELECT value FROM metadata WHERE key = ?1",
                params![META_FTS_MODE_KEY],
                |r| r.get::<_, String>(0),
            )
            .ok()
            .as_deref()
            == Some(META_FTS_MODE_CONTENTLESS_NID);

        // 1. Delete stale nodes, incident edges, FTS entries, and file_registry rows for modified/deleted files.
        if !removed_files.is_empty() {
            let mut find_nids = tx.prepare_cached(
                "SELECT nid FROM nodes WHERE file_path = ?1 OR path = ?1",
            )?;
            let mut stale_nids: Vec<i64> = Vec::new();
            for fp in removed_files {
                let rows = find_nids.query_map(params![fp], |r| r.get::<_, i64>(0))?;
                for r in rows {
                    stale_nids.push(r?);
                }
            }
            drop(find_nids);

            if !stale_nids.is_empty() {
                let mut del_edges_from =
                    tx.prepare_cached("DELETE FROM edges WHERE from_id = ?1")?;
                let mut del_edges_to = tx.prepare_cached("DELETE FROM edges WHERE to_id = ?1")?;
                let mut del_node = tx.prepare_cached("DELETE FROM nodes WHERE nid = ?1")?;
                let mut del_fts = if has_nid_fts {
                    Some(tx.prepare_cached("DELETE FROM identifier_fts WHERE rowid = ?1")?)
                } else {
                    None
                };
                for nid in &stale_nids {
                    del_edges_from.execute(params![nid])?;
                    del_edges_to.execute(params![nid])?;
                    del_node.execute(params![nid])?;
                    if let Some(ref mut fts_stmt) = del_fts {
                        let _ = fts_stmt.execute(params![nid]);
                    }
                }
            }

            let mut del_reg =
                tx.prepare_cached("DELETE FROM file_registry WHERE relative_path = ?1")?;
            for fp in removed_files {
                del_reg.execute(params![fp])?;
            }
        }

        // 2. Load existing `id -> nid` map and `MAX(nid)` so new edges can attach to unchanged nodes.
        let mut id_to_nid: FxHashMap<String, i64> = FxHashMap::default();
        let mut next_nid: i64 = 1;
        {
            let mut stmt = tx.prepare("SELECT id, nid FROM nodes")?;
            let rows = stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)))?;
            for r in rows {
                let (id, nid) = r?;
                if nid >= next_nid {
                    next_nid = nid + 1;
                }
                id_to_nid.insert(id, nid);
            }
        }

        // 3. Insert new/updated nodes (skipping already-present shared nodes like Folder/Table/Project).
        let mut inserted_symbol_nids: Vec<i64> = Vec::new();
        {
            let mut insert_node = tx.prepare_cached(
                "INSERT INTO nodes (nid, id, kind, name, path, file_path, properties) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, jsonb(?7))",
            )?;
            for node in upserted_nodes {
                if id_to_nid.contains_key(node.id) {
                    continue;
                }
                let nid = next_nid;
                next_nid += 1;
                let stored_path = dedup_node_path(node.kind, node.path, node.file_path);
                insert_node.execute(params![
                    nid,
                    node.id,
                    node.kind.id(),
                    node.name,
                    stored_path,
                    node.file_path,
                    node.properties_json,
                ])?;
                id_to_nid.insert(node.id.to_owned(), nid);
                if has_nid_fts && is_fts_indexed_kind(node.kind) {
                    inserted_symbol_nids.push(nid);
                }
            }
        }

        // 4. Insert new/updated edges (deduplicated within this patch and against existing DB edges).
        {
            let mut seen_edges: FxHashSet<(i64, i32, i64)> =
                FxHashSet::with_capacity_and_hasher(upserted_edges.len(), Default::default());
            let mut check_edge = tx.prepare_cached(
                "SELECT 1 FROM edges WHERE from_id = ?1 AND to_id = ?2 AND kind = ?3 LIMIT 1",
            )?;
            let mut insert_edge = tx.prepare_cached(
                "INSERT INTO edges (from_id, to_id, kind, properties) \
                 VALUES (?1, ?2, ?3, jsonb(?4))",
            )?;
            for edge in upserted_edges {
                let Some(&from_nid) = id_to_nid.get(edge.from_id) else {
                    continue;
                };
                let Some(&to_nid) = id_to_nid.get(edge.to_id) else {
                    continue;
                };
                let kind_id = edge.kind.id();
                if !seen_edges.insert((from_nid, kind_id, to_nid)) {
                    continue;
                }
                let exists: bool = check_edge
                    .query_row(params![from_nid, to_nid, kind_id], |_| Ok(true))
                    .unwrap_or(false);
                if exists {
                    continue;
                }
                insert_edge.execute(params![from_nid, to_nid, kind_id, edge.properties_json])?;
            }
        }

        // 4b. Index newly inserted symbol nodes into compact `identifier_fts` (after edges are inserted
        // so `Owner.Member` qualified names resolve cleanly).
        if has_nid_fts && !inserted_symbol_nids.is_empty() {
            let type_kind_id = NodeKind::Type.id();
            let has_method_id = RelationshipKind::HasMethod.id();
            let has_member_id = RelationshipKind::HasMember.id();
            let insert_sql = format!(
                "INSERT INTO identifier_fts(rowid, full_name) \
                 SELECT n.nid, \
                        CASE \
                          WHEN o.name IS NOT NULL AND o.name != '' AND instr(COALESCE(NULLIF(n.name, ''), n.id), '.') = 0 \
                            THEN o.name || '.' || COALESCE(NULLIF(n.name, ''), n.id) \
                          ELSE COALESCE(NULLIF(n.name, ''), json_extract(n.properties, '$.route_template'), n.id) \
                        END \
                 FROM nodes n \
                 LEFT JOIN edges e ON e.to_id = n.nid AND e.kind IN ({has_method_id}, {has_member_id}) \
                 LEFT JOIN nodes o ON o.nid = e.from_id AND o.kind = {type_kind_id} \
                 WHERE n.nid = ?1 \
                 GROUP BY n.nid"
            );
            let mut fts_ins = tx.prepare_cached(&insert_sql)?;
            for nid in &inserted_symbol_nids {
                fts_ins.execute(params![nid])?;
            }
        }

        // 5. Upsert updated `file_registry` entries.
        if !upserted_registry.is_empty() {
            let now_secs = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|d| d.as_secs())
                .unwrap_or(0);
            let fallback_ts = format!("{now_secs}");
            let mut stmt = tx.prepare_cached(
                "INSERT OR REPLACE INTO file_registry \
                 (relative_path, content_hash, last_modified_utc, size_bytes, project_path, snapshot_json) \
                 VALUES (?1, ?2, ?3, ?4, ?5, NULL)",
            )?;
            for entry in upserted_registry {
                let entry_ts = if entry.last_modified_utc.is_empty() {
                    fallback_ts.as_str()
                } else {
                    entry.last_modified_utc.as_str()
                };
                stmt.execute(params![
                    entry.relative_path,
                    entry.content_hash,
                    entry_ts,
                    entry.size_bytes,
                    entry.project_path,
                ])?;
            }
        }

        let total_nodes: usize = tx
            .query_row("SELECT COUNT(*) FROM nodes", [], |r| r.get::<_, i64>(0))
            .unwrap_or(0)
            .max(0) as usize;
        let total_edges: usize = tx
            .query_row("SELECT COUNT(*) FROM edges", [], |r| r.get::<_, i64>(0))
            .unwrap_or(0)
            .max(0) as usize;

        tx.commit()?;

        Ok(WriteStats {
            nodes_written: total_nodes,
            edges_written: total_edges,
            nodes_ms: 0,
            edges_ms: 0,
            indices_ms: 0,
        })
    }
}

#[inline]
fn is_empty_json(s: &str) -> bool {
    let t = s.trim();
    t.is_empty() || t == "{}"
}

/// Drops redundant `nodes.path` when it is identical to `nodes.file_path` on non-container nodes.
/// Container/file/endpoint kinds keep `path` populated for prefix-based path queries.
#[inline]
fn dedup_node_path<'a>(
    kind: NodeKind,
    path: Option<&'a str>,
    file_path: Option<&'a str>,
) -> Option<&'a str> {
    if path.is_some() && path == file_path && !is_path_container_kind(kind) {
        None
    } else {
        path
    }
}

#[inline]
fn is_path_container_kind(kind: NodeKind) -> bool {
    matches!(
        kind,
        NodeKind::Workspace
            | NodeKind::Project
            | NodeKind::Service
            | NodeKind::App
            | NodeKind::Worker
            | NodeKind::CliTool
            | NodeKind::Library
            | NodeKind::TestSuite
            | NodeKind::Folder
            | NodeKind::File
            | NodeKind::Endpoint
            | NodeKind::EntryPoint
            | NodeKind::Type
            | NodeKind::Function
            | NodeKind::Member
    )
}

const FTS_INDEXED_KINDS: &[NodeKind] = &[
    NodeKind::Type,
    NodeKind::Function,
    NodeKind::Member,
    NodeKind::Endpoint,
    NodeKind::EntryPoint,
    NodeKind::Table,
    NodeKind::Topic,
    NodeKind::Message,
    NodeKind::Cache,
    NodeKind::Policy,
    NodeKind::Job,
    NodeKind::Project,
    NodeKind::Service,
    NodeKind::App,
    NodeKind::Worker,
    NodeKind::CliTool,
    NodeKind::Library,
    NodeKind::TestSuite,
    NodeKind::ExternalService,
];

#[inline]
fn is_fts_indexed_kind(kind: NodeKind) -> bool {
    FTS_INDEXED_KINDS.contains(&kind)
}

/// Builds and optimizes the compact contentless FTS5 trigram index (`rowid = nodes.nid`, `full_name` only).
fn populate_compact_fts(conn: &mut Connection) -> Result<()> {
    create_compact_fts(conn)?;
    let mut kind_in = String::with_capacity(FTS_INDEXED_KINDS.len() * 4);
    for (idx, k) in FTS_INDEXED_KINDS.iter().enumerate() {
        if idx > 0 {
            kind_in.push(',');
        }
        let _ = write!(kind_in, "{}", k.id());
    }
    let type_kind_id = NodeKind::Type.id();
    let has_method_id = RelationshipKind::HasMethod.id();
    let has_member_id = RelationshipKind::HasMember.id();

    let sql = format!(
        "INSERT INTO identifier_fts(rowid, full_name) \
         SELECT n.nid, \
                CASE \
                  WHEN o.name IS NOT NULL AND o.name != '' AND instr(COALESCE(NULLIF(n.name, ''), n.id), '.') = 0 \
                    THEN o.name || '.' || COALESCE(NULLIF(n.name, ''), n.id) \
                  ELSE COALESCE(NULLIF(n.name, ''), json_extract(n.properties, '$.route_template'), n.id) \
                END \
         FROM nodes n \
         LEFT JOIN edges e ON e.to_id = n.nid AND e.kind IN ({has_method_id}, {has_member_id}) \
         LEFT JOIN nodes o ON o.nid = e.from_id AND o.kind = {type_kind_id} \
         WHERE n.kind IN ({kind_in}) \
         GROUP BY n.nid;"
    );

    let tx = conn.transaction()?;
    tx.execute_batch(&sql)?;
    tx.execute_batch("INSERT INTO identifier_fts(identifier_fts) VALUES('optimize');")?;
    tx.commit()?;
    Ok(())
}

fn build_node_batch_sql(batch_size: usize) -> String {
    let mut sql = String::with_capacity(96 + batch_size * 34);
    sql.push_str(
        "INSERT INTO nodes (nid, id, kind, name, path, file_path, properties) VALUES ",
    );
    for i in 0..batch_size {
        if i > 0 {
            sql.push(',');
        }
        let b = 1 + i * 7;
        let _ = write!(
            sql,
            "(?{},?{},?{},?{},?{},?{},jsonb(?{}))",
            b,
            b + 1,
            b + 2,
            b + 3,
            b + 4,
            b + 5,
            b + 6
        );
    }
    sql
}

fn build_edge_batch_sql(batch_size: usize) -> String {
    let mut sql = String::with_capacity(64 + batch_size * 12);
    sql.push_str("INSERT INTO edges (from_id, to_id, kind) VALUES ");
    for i in 0..batch_size {
        if i > 0 {
            sql.push(',');
        }
        let base = 1 + i * 3;
        let _ = write!(sql, "(?{},?{},?{})", base, base + 1, base + 2);
    }
    sql
}
