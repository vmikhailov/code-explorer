//! Direct integer-indexed (`nid`) atomic SQLite `graph.db` writer and lightweight `file_registry`
//! loader for `ce-indexing`.
//!
//! Keeps all `rusqlite` access inside `ce-storage` (`SIG-P-B-002` / `SIG-S-B-001`), preserves
//! `intents` rows for unchanged `(file_path, content_hash)` entries across rebuilds, and reuses
//! the v7 table DDL, secondary indices, and contentless FTS5 trigram index.

use std::collections::BTreeSet;
use std::path::Path;
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use ce_ontology::{NodeKind, RelationshipKind};
use rusqlite::{params, Connection, OpenFlags};
use rustc_hash::{FxHashMap, FxHashSet};

use crate::error::{Result, StorageError};
use crate::migration::{check_needs_migration, migrate_database_file, MIGRATION_BUSY_TIMEOUT};
use crate::schema::{
    create_compact_fts, create_v7_indices_with_progress, create_v7_tables, CURRENT_SCHEMA_VERSION,
    META_FTS_MODE_CONTENTLESS_NID, META_FTS_MODE_KEY, MMAP_SIZE,
};
use crate::types::{NodeKindStats, RelationshipKindStats, Taxonomy, TaxonomyTriple};

/// Metadata key storing the precomputed canonical `Taxonomy` snapshot JSON.
pub const META_TAXONOMY_KEY: &str = "taxonomy_v2_json";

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

/// Lightweight `file_registry` row used for zero-change fast-path checks and intent preservation.
#[derive(Debug, Clone)]
pub struct FileRegistryEntry {
    pub relative_path: String,
    pub content_hash: String,
    pub last_modified_utc: String,
    pub size_bytes: i64,
    pub project_path: String,
}

/// Metadata + per-file registry rows loaded from an existing `graph.db`.
#[derive(Debug, Default)]
pub struct StoredFileRegistry {
    pub metadata: FxHashMap<String, String>,
    pub files: FxHashMap<String, FileRegistryEntry>,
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

/// Callback invoked during atomic SQLite persistence with `(fraction_0_to_1, message, is_milestone)`.
/// `is_milestone == true` marks a completed sub-stage summary that should always be emitted.
pub type WriteProgressCallback<'a> = &'a dyn Fn(f32, &str, bool);

/// Atomic bulk writer and file-registry loader backed by v7-compatible SQLite tables.
pub struct IndexedGraphWriter;

impl IndexedGraphWriter {
    /// Loads `metadata` and `file_registry` metadata rows from `db_path`.
    /// Returns `Ok(None)` when `db_path` does not exist or cannot provide a v7+ table.
    pub fn load_file_registry(db_path: &Path) -> Result<Option<StoredFileRegistry>> {
        if !db_path.exists() {
            return Ok(None);
        }
        let flags = OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX;
        let mut conn = match Connection::open_with_flags(db_path, flags) {
            Ok(c) => c,
            Err(_) => return Ok(None),
        };
        let _ = conn.busy_timeout(MIGRATION_BUSY_TIMEOUT);
        if let Ok(Some(found_ver)) = check_needs_migration(&conn) {
            drop(conn);
            if migrate_database_file(db_path, found_ver).is_err() {
                return Ok(None);
            }
            conn = match Connection::open_with_flags(db_path, flags) {
                Ok(c) => c,
                Err(_) => return Ok(None),
            };
            let _ = conn.busy_timeout(MIGRATION_BUSY_TIMEOUT);
        }
        let ver: i32 = conn
            .query_row("PRAGMA user_version;", [], |r| r.get(0))
            .unwrap_or(0);
        if ver < CURRENT_SCHEMA_VERSION {
            return Ok(None);
        }

        let mut cache = StoredFileRegistry::default();
        if let Ok(mut stmt) = conn.prepare("SELECT key, value FROM metadata")
            && let Ok(rows) = stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))
        {
            for row in rows.flatten() {
                cache.metadata.insert(row.0, row.1);
            }
        }

        let mut stmt = conn.prepare(
            "SELECT relative_path, content_hash, last_modified_utc, size_bytes, project_path \
             FROM file_registry",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok(FileRegistryEntry {
                relative_path: r.get(0)?,
                content_hash: r.get(1)?,
                last_modified_utc: r.get(2)?,
                size_bytes: r.get(3)?,
                project_path: r.get(4)?,
            })
        })?;
        for row in rows {
            let entry = row?;
            cache.files.insert(entry.relative_path.clone(), entry);
        }
        Ok(Some(cache))
    }

    /// Atomically writes compacted `nodes`, `edges`, `file_registry`, and `metadata` entries
    /// to `output_db` using a sibling temp database and safe `.bak` swap.
    pub fn write_atomic(
        output_db: &Path,
        workspace_root: &Path,
        nodes: &[IndexedNodeRecord<'_>],
        edges: &[IndexedEdgeRecord],
        file_registry: &[FileRegistryEntry],
        extra_metadata: &[(&str, &str)],
        preserve_intents: bool,
    ) -> Result<WriteStats> {
        Self::write_atomic_with_progress(
            output_db,
            workspace_root,
            nodes,
            edges,
            file_registry,
            extra_metadata,
            preserve_intents,
            None,
        )
    }

    /// Atomically writes `graph.db` while streaming continuous `0.0..=1.0` sub-progress
    /// across node inserts, edge inserts, index creation, FTS5 indexing, `file_cards` building, and atomic swap.
    #[allow(clippy::too_many_arguments)]
    pub fn write_atomic_with_progress(
        output_db: &Path,
        workspace_root: &Path,
        nodes: &[IndexedNodeRecord<'_>],
        edges: &[IndexedEdgeRecord],
        file_registry: &[FileRegistryEntry],
        extra_metadata: &[(&str, &str)],
        preserve_intents: bool,
        on_progress: Option<WriteProgressCallback<'_>>,
    ) -> Result<WriteStats> {
        let empty = FxHashMap::default();
        Self::write_atomic_with_extended_keys(
            output_db,
            workspace_root,
            nodes,
            edges,
            file_registry,
            extra_metadata,
            &empty,
            preserve_intents,
            on_progress,
        )
    }

    /// Full atomic writer supporting optional per-file `--key-index extended` keys for `file_keys_fts`.
    #[allow(clippy::too_many_arguments)]
    pub fn write_atomic_with_extended_keys(
        output_db: &Path,
        workspace_root: &Path,
        nodes: &[IndexedNodeRecord<'_>],
        edges: &[IndexedEdgeRecord],
        file_registry: &[FileRegistryEntry],
        extra_metadata: &[(&str, &str)],
        extended_keys: &FxHashMap<String, crate::graph_grep::FileExtendedKeys>,
        preserve_intents: bool,
        on_progress: Option<WriteProgressCallback<'_>>,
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
                extended_keys,
                &preserved,
                on_progress,
            )?;
            if let Some(cb) = on_progress {
                cb(0.96, "Checkpointing WAL and finalizing database...", false);
            }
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
                if let Some(cb) = on_progress {
                    cb(0.99, "Swapping graph.db atomically...", false);
                }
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

#[allow(clippy::too_many_arguments)]
fn write_into_connection(
    conn: &mut Connection,
    workspace_root: &Path,
    nodes: &[IndexedNodeRecord<'_>],
    edges: &[IndexedEdgeRecord],
    file_registry: &[FileRegistryEntry],
    extra_metadata: &[(&str, &str)],
    extended_keys: &FxHashMap<String, crate::graph_grep::FileExtendedKeys>,
    preserved_intents: &[PreservedIntentRow],
    on_progress: Option<WriteProgressCallback<'_>>,
) -> Result<WriteStats> {
    conn.execute_batch(
        "PRAGMA page_size = 4096;\n\
         PRAGMA journal_mode = OFF;\n\
         PRAGMA synchronous = OFF;\n\
         PRAGMA locking_mode = EXCLUSIVE;\n\
         PRAGMA temp_store = FILE;\n\
         PRAGMA cache_size = -262144;\n\
         PRAGMA threads = 4;",
    )?;

    create_v7_tables(conn)?;
    conn.execute_batch(&format!("PRAGMA user_version = {CURRENT_SCHEMA_VERSION};"))?;
    let empty_jsonb: Vec<u8> = conn.query_row("SELECT jsonb('{}')", [], |r| r.get(0))?;

    let tx = conn.transaction()?;

    let t_nodes = Instant::now();
    {
        let total_nodes = nodes.len();
        let mut stmt_props = tx.prepare_cached(
            "INSERT INTO nodes (nid, id, kind, name, path, file_path, properties) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, jsonb(?7))",
        )?;
        let mut stmt_empty = tx.prepare_cached(
            "INSERT INTO nodes (nid, id, kind, name, path, file_path, properties) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
        )?;
        for (i, node) in nodes.iter().enumerate() {
            if let Some(cb) = on_progress
                && total_nodes > 0
                && i > 0
                && (i & 0x7FF) == 0
            {
                let local_frac = i as f32 / total_nodes as f32;
                let pct = (local_frac * 100.0).round() as u32;
                cb(local_frac * 0.14, &format!("Writing nodes to SQLite ({pct}%)..."), false);
            }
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
    if let Some(cb) = on_progress {
        cb(0.14, &format!("Wrote {} nodes in {nodes_ms}ms.", nodes.len()), true);
    }

    let t_edges = Instant::now();
    {
        let total_edges = edges.len();
        let mut stmt_plain = tx.prepare_cached(
            "INSERT INTO edges (from_id, to_id, kind, properties) VALUES (?1, ?2, ?3, NULL)",
        )?;
        let mut stmt_props = tx.prepare_cached(
            "INSERT INTO edges (from_id, to_id, kind, properties) VALUES (?1, ?2, ?3, jsonb(?4))",
        )?;
        for (i, edge) in edges.iter().enumerate() {
            if let Some(cb) = on_progress
                && total_edges > 0
                && i > 0
                && (i & 0xFFF) == 0
            {
                let local_frac = i as f32 / total_edges as f32;
                let pct = (local_frac * 100.0).round() as u32;
                cb(
                    0.14 + local_frac * 0.14,
                    &format!("Writing relationships to SQLite ({pct}%)..."),
                    false,
                );
            }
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
    if let Some(cb) = on_progress {
        cb(
            0.28,
            &format!("Wrote {} relationships in {edges_ms}ms.", edges.len()),
            true,
        );
    }

    if let Some(cb) = on_progress {
        cb(0.29, "Writing file registry and metadata...", false);
    }
    if !file_registry.is_empty() {
        let mut stmt_reg = tx.prepare_cached(
            "INSERT OR REPLACE INTO file_registry \
             (relative_path, content_hash, last_modified_utc, size_bytes, project_path) \
             VALUES (?1, ?2, ?3, ?4, ?5)",
        )?;
        for entry in file_registry {
            stmt_reg.execute(params![
                entry.relative_path.as_str(),
                entry.content_hash.as_str(),
                entry.last_modified_utc.as_str(),
                entry.size_bytes,
                entry.project_path.as_str(),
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
        let cached_taxonomy = build_cached_taxonomy(nodes, edges);
        if let Ok(tax_json) = serde_json::to_string(&cached_taxonomy) {
            stmt_meta.execute(params![META_TAXONOMY_KEY, tax_json.as_str()])?;
        }
        for &(k, v) in extra_metadata {
            stmt_meta.execute(params![k, v])?;
        }
    }

    tx.commit()?;

    // Keep index sort B-trees in memory and memory-map pages during index + FTS5 build,
    // then unconditionally restore `temp_store = FILE` and `mmap_size = 0` even on `?` error.
    let t_idx = Instant::now();
    conn.execute_batch(&format!(
        "PRAGMA temp_store = MEMORY;\nPRAGMA mmap_size = {MMAP_SIZE};"
    ))?;
    let idx_fts_res = (|| -> Result<(u64, usize)> {
        let t_sql_idx = Instant::now();
        if let Some(cb) = on_progress {
            let on_idx = |idx_frac: f32, _idx_name: &str| {
                let clamped = idx_frac.clamp(0.0, 1.0);
                let frac = 0.32 + clamped * 0.50;
                let pct = (clamped * 100.0).round() as u32;
                if pct < 100 {
                    cb(frac, &format!("Building SQLite indices ({pct}%)..."), false);
                }
            };
            create_v7_indices_with_progress(conn, Some(&on_idx))?;
            let sql_idx_ms = t_sql_idx.elapsed().as_millis() as u64;
            cb(
                0.82,
                &format!(
                    "Built {} SQLite indices in {sql_idx_ms}ms.",
                    crate::schema::V7_INDEX_COUNT
                ),
                true,
            );
        } else {
            create_v7_indices_with_progress(conn, None)?;
        }
        let t_fts = Instant::now();
        create_compact_fts(conn)?;
        let mut fts_indexed = 0usize;
        {
            const FTS_BATCH_ROWS: usize = 200;
            let mut batch_sql =
                String::from("INSERT INTO identifier_fts (rowid, full_name) VALUES ");
            for idx in 0..FTS_BATCH_ROWS {
                if idx > 0 {
                    batch_sql.push(',');
                }
                let p1 = idx * 2 + 1;
                let p2 = p1 + 1;
                batch_sql.push_str(&format!("(?{p1},?{p2})"));
            }

            let total_nodes = nodes.len();
            let fts_tx = conn.transaction()?;
            {
                let mut stmt_batch = fts_tx.prepare_cached(&batch_sql)?;
                let mut stmt_fts = fts_tx.prepare_cached(
                    "INSERT INTO identifier_fts (rowid, full_name) VALUES (?1, ?2)",
                )?;
                let mut batch: Vec<(i64, &str)> = Vec::with_capacity(FTS_BATCH_ROWS);
                for (i, node) in nodes.iter().enumerate() {
                    if let Some(cb) = on_progress
                        && total_nodes > 0
                        && i > 0
                        && (i & 0x7FF) == 0
                    {
                        let local_frac = i as f32 / total_nodes as f32;
                        let pct = (local_frac * 100.0).round() as u32;
                        cb(
                            0.83 + local_frac * 0.12,
                            &format!("Indexing searchable identifiers ({pct}%)..."),
                            false,
                        );
                    }
                    if !node.name.is_empty() && is_fts_indexed_kind(node.kind) {
                        batch.push((node.nid, node.name));
                        fts_indexed += 1;
                        if batch.len() == FTS_BATCH_ROWS {
                            stmt_batch.execute(rusqlite::params_from_iter(batch.iter().flat_map(
                                |(nid, name)| {
                                    [nid as &dyn rusqlite::ToSql, name as &dyn rusqlite::ToSql]
                                },
                            )))?;
                            batch.clear();
                        }
                    }
                }
                for &(nid, name) in &batch {
                    stmt_fts.execute(params![nid, name])?;
                }
            }
            fts_tx.commit()?;
        }
        let _ = crate::graph_grep::rebuild_all_file_cards(conn, extended_keys)?;
        let fts_ms = t_fts.elapsed().as_millis() as u64;
        Ok((fts_ms, fts_indexed))
    })();
    let restore_res = conn.execute_batch("PRAGMA temp_store = FILE;\nPRAGMA mmap_size = 0;");
    let (fts_ms, fts_indexed) = idx_fts_res?;
    restore_res?;
    if let Some(cb) = on_progress {
        cb(
            0.95,
            &format!("Indexed {fts_indexed} searchable identifiers in {fts_ms}ms."),
            true,
        );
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
    file_registry: &[FileRegistryEntry],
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

/// Extracts top-level JSON object keys into `out` without allocating a full `serde_json::Value`
/// tree (and allocating zero `String`s once a key has already been observed).
pub(crate) fn collect_json_object_keys(json: &str, out: &mut BTreeSet<String>) {
    let bytes = json.as_bytes();
    let len = bytes.len();
    let mut i = 0usize;

    while i < len && bytes[i].is_ascii_whitespace() {
        i += 1;
    }
    if i >= len || bytes[i] != b'{' {
        return;
    }
    i += 1;

    let mut depth: usize = 1;
    let mut expect_key = true;

    while i < len {
        let b = bytes[i];
        if b == b'"' {
            let start = i + 1;
            i += 1;
            let mut has_escape = false;
            while i < len {
                match bytes[i] {
                    b'\\' => {
                        has_escape = true;
                        i += 2;
                    }
                    b'"' => break,
                    _ => i += 1,
                }
            }
            if i >= len {
                return;
            }
            let end = i;
            i += 1;

            if depth == 1 && expect_key {
                while i < len && bytes[i].is_ascii_whitespace() {
                    i += 1;
                }
                if i < len && bytes[i] == b':' {
                    i += 1;
                    expect_key = false;
                    let key_raw = &json[start..end];
                    if !has_escape {
                        if !key_raw.is_empty() && !out.contains(key_raw) {
                            out.insert(key_raw.to_owned());
                        }
                    } else if let Ok(unescaped) =
                        serde_json::from_str::<String>(&json[start - 1..=end])
                        && !unescaped.is_empty()
                        && !out.contains(unescaped.as_str())
                    {
                        out.insert(unescaped);
                    }
                }
            }
            continue;
        }

        match b {
            b'{' | b'[' => depth += 1,
            b'}' | b']' => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    return;
                }
            }
            b',' if depth == 1 => expect_key = true,
            _ => {}
        }
        i += 1;
    }
}

fn build_cached_taxonomy(nodes: &[IndexedNodeRecord<'_>], edges: &[IndexedEdgeRecord]) -> Taxonomy {
    let mut node_counts = [0u64; NodeKind::SLOT_COUNT];
    let mut has_name = [false; NodeKind::SLOT_COUNT];
    let mut has_path = [false; NodeKind::SLOT_COUNT];
    let mut has_file_path = [false; NodeKind::SLOT_COUNT];
    let mut node_props: [BTreeSet<String>; NodeKind::SLOT_COUNT] =
        std::array::from_fn(|_| BTreeSet::new());
    let mut is_contiguous_1_based = true;

    for (idx, node) in nodes.iter().enumerate() {
        if node.nid != (idx as i64) + 1 {
            is_contiguous_1_based = false;
        }
        let slot = node.kind.slot_index();
        node_counts[slot] += 1;
        if !node.name.is_empty() {
            has_name[slot] = true;
        }
        if node.path.is_some() {
            has_path[slot] = true;
        }
        if node.file_path.is_some() || node.kind == NodeKind::File {
            has_file_path[slot] = true;
        }
        if !node.properties_json.is_empty() && node.properties_json != "{}" {
            collect_json_object_keys(&node.properties_json, &mut node_props[slot]);
        }
    }

    let mut node_kinds = Vec::new();
    for (slot, &count) in node_counts.iter().enumerate() {
        if count == 0 {
            continue;
        }
        let kind_id = slot as i32;
        let kind_label = NodeKind::from_id(kind_id)
            .map(|k| k.label().to_owned())
            .unwrap_or_else(|| kind_id.to_string());
        let props = &mut node_props[slot];
        props.insert("id".to_owned());
        if has_name[slot] {
            props.insert("name".to_owned());
        }
        if has_path[slot] {
            props.insert("path".to_owned());
        }
        if has_file_path[slot] {
            props.insert("file_path".to_owned());
        }
        let sample_properties: Vec<String> = std::mem::take(props).into_iter().collect();
        node_kinds.push(NodeKindStats {
            kind: kind_label,
            kind_id,
            count,
            sample_properties,
        });
    }
    node_kinds.sort_by(|a, b| b.count.cmp(&a.count).then_with(|| a.kind_id.cmp(&b.kind_id)));

    let sparse_nid_kind: Option<FxHashMap<i64, NodeKind>> = if is_contiguous_1_based {
        None
    } else {
        Some(nodes.iter().map(|n| (n.nid, n.kind)).collect())
    };
    let resolve_kind = |nid: i64| -> Option<NodeKind> {
        if let Some(ref map) = sparse_nid_kind {
            map.get(&nid).copied()
        } else if nid >= 1 {
            nodes.get((nid - 1) as usize).map(|n| n.kind)
        } else {
            None
        }
    };

    let mut rel_counts: FxHashMap<i32, u64> = FxHashMap::default();
    let mut triple_counts: FxHashMap<(i32, i32, i32), u64> = FxHashMap::default();
    let mut rel_props: BTreeSet<String> = BTreeSet::new();

    let mut defined_in_kinds = [false; NodeKind::SLOT_COUNT];
    for edge in edges {
        let rel_id = edge.kind.id();
        *rel_counts.entry(rel_id).or_insert(0) += 1;
        if let (Some(from_k), Some(to_k)) = (resolve_kind(edge.from_nid), resolve_kind(edge.to_nid))
        {
            if edge.kind == RelationshipKind::DeclaredIn && to_k == NodeKind::File {
                defined_in_kinds[from_k.slot_index()] = true;
            }
            *triple_counts
                .entry((from_k.id(), rel_id, to_k.id()))
                .or_insert(0) += 1;
        }
        if let Some(json) = edge.properties_json.as_deref()
            && !json.is_empty()
            && json != "{}"
        {
            collect_json_object_keys(json, &mut rel_props);
        }
    }

    for nk in &mut node_kinds {
        if let Some(kind) = NodeKind::from_id(nk.kind_id)
            && defined_in_kinds[kind.slot_index()]
            && !nk.sample_properties.iter().any(|p| p == "file_path")
        {
            nk.sample_properties.push("file_path".to_owned());
            nk.sample_properties.sort();
        }
    }

    let mut relationship_kinds: Vec<RelationshipKindStats> = rel_counts
        .into_iter()
        .map(|(kind_id, count)| {
            let kind = RelationshipKind::from_id(kind_id)
                .map(|k| k.label().to_owned())
                .unwrap_or_else(|| kind_id.to_string());
            RelationshipKindStats {
                kind,
                kind_id,
                count,
            }
        })
        .collect();
    relationship_kinds.sort_by(|a, b| b.count.cmp(&a.count).then_with(|| a.kind_id.cmp(&b.kind_id)));

    let mut triples: Vec<TaxonomyTriple> = triple_counts
        .into_iter()
        .map(|((from_id, rel_id, to_id), count)| TaxonomyTriple {
            from_kind: NodeKind::from_id(from_id)
                .map(|k| k.label().to_owned())
                .unwrap_or_else(|| from_id.to_string()),
            relationship: RelationshipKind::from_id(rel_id)
                .map(|k| k.label().to_owned())
                .unwrap_or_else(|| rel_id.to_string()),
            to_kind: NodeKind::from_id(to_id)
                .map(|k| k.label().to_owned())
                .unwrap_or_else(|| to_id.to_string()),
            count,
        })
        .collect();
    triples.sort_by(|a, b| {
        b.count
            .cmp(&a.count)
            .then_with(|| a.from_kind.cmp(&b.from_kind))
            .then_with(|| a.relationship.cmp(&b.relationship))
            .then_with(|| a.to_kind.cmp(&b.to_kind))
    });

    Taxonomy {
        total_nodes: nodes.len() as u64,
        total_edges: edges.len() as u64,
        node_kinds,
        relationship_kinds,
        triples,
        relationship_properties: rel_props.into_iter().collect(),
    }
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

    #[test]
    fn collect_json_object_keys_extracts_only_top_level_keys() {
        let mut keys = BTreeSet::new();
        collect_json_object_keys(
            r#"{"a": 1, "b": {"inner": "x:y", "deep": [1, {"z": 2}]}, "c": "hello, \"world\": \\", "d\"e": true}"#,
            &mut keys,
        );
        let list: Vec<&str> = keys.iter().map(String::as_str).collect();
        assert_eq!(list, vec!["a", "b", "c", "d\"e"]);
    }

    #[test]
    fn write_atomic_persists_complete_taxonomy_across_all_rows_and_edge_props() {
        let dir = std::env::temp_dir().join(format!(
            "ce_writer_v2_tax_cache_{}",
            std::process::id()
        ));
        let _ = std::fs::create_dir_all(&dir);
        let db_path = dir.join("graph.db");
        let _ = std::fs::remove_file(&db_path);

        let nodes = vec![
            IndexedNodeRecord {
                nid: 1,
                id: "fn:1",
                kind: NodeKind::Function,
                name: "a",
                path: Some("src/a.rs"),
                file_path: Some("src/a.rs"),
                properties_json: r#"{"loc":10,"start_line":1,"end_line":10}"#.to_owned(),
            },
            IndexedNodeRecord {
                nid: 2,
                id: "fn:2",
                kind: NodeKind::Function,
                name: "b",
                path: Some("src/a.rs"),
                file_path: Some("src/a.rs"),
                properties_json: r#"{"is_async":true,"attributes":"inline"}"#.to_owned(),
            },
        ];
        let edges = vec![IndexedEdgeRecord {
            from_nid: 1,
            to_nid: 2,
            kind: RelationshipKind::Calls,
            properties_json: Some(r#"{"line":4,"is_dynamic":false}"#.to_owned()),
        }];

        IndexedGraphWriter::write_atomic(&db_path, &dir, &nodes, &edges, &[], &[], false)
            .expect("write");

        let store = crate::GraphStore::open_read_only(&db_path).expect("open");
        let tax = store.get_taxonomy().expect("taxonomy");
        assert_eq!(tax.total_nodes, 2);
        assert_eq!(tax.total_edges, 1);
        let fn_stats = tax
            .node_kinds
            .iter()
            .find(|k| k.kind == "Function")
            .expect("Function kind");
        assert!(fn_stats.sample_properties.contains(&"is_async".to_owned()));
        assert!(fn_stats.sample_properties.contains(&"attributes".to_owned()));
        assert!(fn_stats.sample_properties.contains(&"loc".to_owned()));
        assert_eq!(tax.relationship_properties, vec!["is_dynamic", "line"]);
        assert_eq!(tax.triples.len(), 1);
        assert_eq!(tax.triples[0].relationship, "CALLS");

        drop(store);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
