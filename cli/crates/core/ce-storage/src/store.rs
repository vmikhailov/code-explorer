use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use ce_ontology::{expand_concrete_node_kinds, graph_db_schema_config, NodeKind, RelationshipKind};
use rusqlite::{Connection, OpenFlags};
use serde_json::Value;

use crate::error::{Result, StorageError};
use crate::functions::register_cypher_functions;
use crate::migration::{
    check_needs_migration, migrate_database_file, migrate_open_connection, MIGRATION_BUSY_TIMEOUT,
};
use crate::schema::{
    apply_read_only_pragmas, apply_read_write_pragmas, verify_or_init_schema,
    CURRENT_SCHEMA_VERSION, META_FTS_MODE_CONTENTLESS_NID, META_FTS_MODE_KEY,
};
use crate::security::{validate_read_only_cypher, validate_read_only_sql};
use crate::sql_rewrite::rewrite_edge_kind_literals;
use crate::types::{
    NodeKindStats, QueryResult, RelationshipKindStats, SymbolMatch, Taxonomy, TaxonomyTriple,
};
use crate::value::{json_to_sql_value, sql_ref_to_json};
use crate::writer_v2::{collect_json_object_keys, META_TAXONOMY_KEY};

/// Thread-safe handle to a CodeExplorer SQLite `graph.db` v7 store.
pub struct GraphStore {
    pub(crate) conn: Mutex<Connection>,
    schema_version: i32,
    read_only: bool,
    pub(crate) has_nid_fts: bool,
    db_path: Option<PathBuf>,
}

fn detect_nid_fts(conn: &Connection) -> bool {
    conn.query_row(
        "SELECT value FROM metadata WHERE key = ?1",
        rusqlite::params![META_FTS_MODE_KEY],
        |r| r.get::<_, String>(0),
    )
    .ok()
    .as_deref()
        == Some(META_FTS_MODE_CONTENTLESS_NID)
}

/// Summary returned by [`GraphStore::get_node_kind_counts`]: `(total_nodes, Vec<(label, kind_id, count)>)`.
pub type NodeKindCounts = (u64, Vec<(String, i32, u64)>);

impl GraphStore {
    /// Opens an existing `graph.db` in strict read-only mode (`PRAGMA query_only = ON`).
    ///
    /// If the database uses an older schema version (`< CURRENT_SCHEMA_VERSION`), transparently
    /// acquires an exclusive write lock (`BEGIN EXCLUSIVE`), upgrades the schema and JSONB enum
    /// encodings in-place, and reopens the connection in strict read-only mode.
    pub fn open_read_only(path: impl AsRef<Path>) -> Result<Self> {
        let path = path.as_ref();
        let flags = OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX;
        let mut conn = Connection::open_with_flags(path, flags)?;
        conn.busy_timeout(MIGRATION_BUSY_TIMEOUT)?;

        if let Some(found_ver) = check_needs_migration(&conn)? {
            // Release read handle before acquiring BEGIN EXCLUSIVE on Windows / WAL.
            drop(conn);
            migrate_database_file(path, found_ver)?;
            conn = Connection::open_with_flags(path, flags)?;
            conn.busy_timeout(MIGRATION_BUSY_TIMEOUT)?;
        }

        apply_read_only_pragmas(&conn)?;
        register_cypher_functions(&conn)?;
        let schema_version = verify_or_init_schema(&conn, true)?;
        let has_nid_fts = detect_nid_fts(&conn);
        Ok(Self {
            conn: Mutex::new(conn),
            schema_version,
            read_only: true,
            has_nid_fts,
            db_path: Some(path.to_path_buf()),
        })
    }

    /// Opens or creates a `graph.db` in read-write WAL mode.
    ///
    /// Automatically initializes empty databases or upgrades older schema versions in-place
    /// under an exclusive SQLite lock (`BEGIN EXCLUSIVE`).
    pub fn open(path: impl AsRef<Path>) -> Result<Self> {
        let path = path.as_ref();
        if let Some(parent) = path.parent()
            && !parent.as_os_str().is_empty() && !parent.exists() {
                std::fs::create_dir_all(parent).map_err(|e| {
                    StorageError::InvalidQuery(format!(
                        "failed to create database directory '{}': {e}",
                        parent.display()
                    ))
                })?;
            }
        let flags = OpenFlags::SQLITE_OPEN_READ_WRITE
            | OpenFlags::SQLITE_OPEN_CREATE
            | OpenFlags::SQLITE_OPEN_NO_MUTEX;
        let mut conn = Connection::open_with_flags(path, flags)?;
        conn.busy_timeout(MIGRATION_BUSY_TIMEOUT)?;
        apply_read_write_pragmas(&conn)?;
        register_cypher_functions(&conn)?;
        let schema_version = if check_needs_migration(&conn)?.is_some() {
            migrate_open_connection(&mut conn)?
        } else {
            verify_or_init_schema(&conn, false)?
        };
        let has_nid_fts = detect_nid_fts(&conn);
        Ok(Self {
            conn: Mutex::new(conn),
            schema_version,
            read_only: false,
            has_nid_fts,
            db_path: Some(path.to_path_buf()),
        })
    }

    /// Opens an empty in-memory `graph.db` v7 store (useful for unit tests).
    pub fn open_in_memory() -> Result<Self> {
        let conn = Connection::open_in_memory()?;
        register_cypher_functions(&conn)?;
        let schema_version = verify_or_init_schema(&conn, false)?;
        let has_nid_fts = detect_nid_fts(&conn);
        Ok(Self {
            conn: Mutex::new(conn),
            schema_version,
            read_only: false,
            has_nid_fts,
            db_path: None,
        })
    }

    /// Executes a raw SQL batch on a writable store (intended for unit-test graph seeding without
    /// leaking `rusqlite` into downstream crates).
    pub fn seed_test_sql(&self, sql: &str) -> Result<()> {
        if self.read_only {
            return Err(StorageError::InvalidQuery(
                "cannot seed a read-only GraphStore".to_owned(),
            ));
        }
        let conn = self.conn.lock().map_err(|_| StorageError::LockPoisoned)?;
        conn.execute_batch(sql)?;
        Ok(())
    }

    /// Resets intent distillation error counters on a writable store.
    pub fn reset_intent_errors(&self) -> Result<()> {
        if self.read_only {
            return Err(StorageError::InvalidQuery(
                "cannot modify a read-only GraphStore".to_owned(),
            ));
        }
        let conn = self.conn.lock().map_err(|_| StorageError::LockPoisoned)?;
        conn.execute_batch("UPDATE intents SET error_count = 0, last_error = NULL;")?;
        Ok(())
    }

    /// Clears all cached intent records on a writable store.
    pub fn clear_intents(&self) -> Result<()> {
        if self.read_only {
            return Err(StorageError::InvalidQuery(
                "cannot modify a read-only GraphStore".to_owned(),
            ));
        }
        let conn = self.conn.lock().map_err(|_| StorageError::LockPoisoned)?;
        conn.execute_batch("DELETE FROM intents;")?;
        Ok(())
    }

    /// Returns the database's SQLite `PRAGMA user_version` (expected `7`).
    #[inline]
    pub fn schema_version(&self) -> i32 {
        self.schema_version
    }

    /// Returns `true` if opened in read-only mode.
    #[inline]
    pub fn is_read_only(&self) -> bool {
        self.read_only
    }

    /// Returns the database file path, or `None` for in-memory stores.
    #[inline]
    pub fn db_path(&self) -> Option<&Path> {
        self.db_path.as_deref()
    }

    /// Returns the expected v7 schema version constant.
    #[inline]
    pub const fn expected_schema_version() -> i32 {
        CURRENT_SCHEMA_VERSION
    }

    /// Compiles and executes a read-only OpenCypher query against `graph.db` v7.
    ///
    /// - Enforces read-only safety before compilation.
    /// - Compiles via `cypher_sql::compile_with_options` + `ce_ontology::graph_db_schema_config()`.
    /// - Rewrites `edges.kind` string literals to v7 integer IDs so SQLite uses covering indices.
    /// - Binds named `@param` parameters from both `params` and compiler-generated parameters.
    pub fn execute_cypher(
        &self,
        cypher: &str,
        params: &BTreeMap<String, Value>,
    ) -> Result<QueryResult> {
        validate_read_only_cypher(cypher)?;

        let compiled =
            cypher_sql::compile_with_options(cypher, params.clone(), graph_db_schema_config())?;
        let sql = rewrite_edge_kind_literals(&compiled.sql);

        let conn = self.conn.lock().map_err(|_| StorageError::LockPoisoned)?;
        execute_prepared_query(&conn, &sql, &compiled.params)
    }

    /// Executes a read-only raw SQL query (`SELECT` / `WITH`) with named `@param` binding.
    pub fn execute_sql(&self, sql: &str, params: &BTreeMap<String, Value>) -> Result<QueryResult> {
        validate_read_only_sql(sql)?;
        let conn = self.conn.lock().map_err(|_| StorageError::LockPoisoned)?;
        execute_prepared_query(&conn, sql, params)
    }

    /// Reads a key from the `metadata` table.
    pub fn get_metadata(&self, key: &str) -> Result<Option<String>> {
        let conn = self.conn.lock().map_err(|_| StorageError::LockPoisoned)?;
        let mut stmt = conn.prepare_cached("SELECT value FROM metadata WHERE key = ?1 LIMIT 1;")?;
        let mut rows = stmt.query([key])?;
        if let Some(row) = rows.next()? {
            Ok(Some(row.get(0)?))
        } else {
            Ok(None)
        }
    }

    /// Executes an exhaustive key-only search across indexed `file_cards` and `file_keys_fts`.
    pub fn graph_grep(
        &self,
        req: &crate::graph_grep::GraphGrepRequest,
    ) -> Result<crate::graph_grep::GraphGrepResponse> {
        let conn = self.conn.lock().map_err(|_| StorageError::LockPoisoned)?;
        crate::graph_grep::execute_graph_grep(&conn, req)
    }

    /// Returns `(total_nodes, total_edges)` counts from `nodes` and `edges`.
    /// Uses the atomically persisted `taxonomy_v2_json` metadata snapshot in O(1) when present,
    /// falling back to `COUNT(*)` scans for synthetic/legacy databases.
    pub fn get_graph_counts(&self) -> Result<(u64, u64)> {
        let conn = self.conn.lock().map_err(|_| StorageError::LockPoisoned)?;
        if let Ok(cached_json) = conn.query_row(
            "SELECT value FROM metadata WHERE key = ?1 LIMIT 1;",
            rusqlite::params![META_TAXONOMY_KEY],
            |r| r.get::<_, String>(0),
        ) && let Ok(cached) = serde_json::from_str::<Taxonomy>(&cached_json)
        {
            return Ok((cached.total_nodes, cached.total_edges));
        }
        let (nodes, edges): (i64, i64) = conn.query_row(
            "SELECT (SELECT count(*) FROM nodes), (SELECT count(*) FROM edges);",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        Ok((nodes.max(0) as u64, edges.max(0) as u64))
    }

    /// Returns the precomputed count of nodes with `kind` from `taxonomy_v2_json` in O(1),
    /// or `None` when the metadata snapshot is absent.
    pub fn get_cached_kind_count(&self, kind: NodeKind) -> Result<Option<u64>> {
        let conn = self.conn.lock().map_err(|_| StorageError::LockPoisoned)?;
        let Ok(cached_json) = conn.query_row(
            "SELECT value FROM metadata WHERE key = ?1 LIMIT 1;",
            rusqlite::params![META_TAXONOMY_KEY],
            |r| r.get::<_, String>(0),
        ) else {
            return Ok(None);
        };
        let Ok(cached) = serde_json::from_str::<Taxonomy>(&cached_json) else {
            return Ok(None);
        };
        let kind_id = kind.id();
        let count = cached
            .node_kinds
            .iter()
            .find(|nk| nk.kind_id == kind_id)
            .map_or(0, |nk| nk.count);
        Ok(Some(count))
    }

    /// Fast index-only node counts grouped by `NodeKind` (uses covering `idx_nodes_kind`).
    pub fn get_node_kind_counts(&self) -> Result<NodeKindCounts> {
        let conn = self.conn.lock().map_err(|_| StorageError::LockPoisoned)?;
        let mut stmt = conn.prepare_cached(
            "SELECT kind, count(*) FROM nodes GROUP BY kind ORDER BY count(*) DESC;",
        )?;
        let mut rows = stmt.query([])?;
        let mut total = 0u64;
        let mut out = Vec::new();
        while let Some(row) = rows.next()? {
            let kind_id: i32 = row.get(0)?;
            let count = row.get::<_, i64>(1)?.max(0) as u64;
            total += count;
            let label = NodeKind::from_id(kind_id)
                .map(|k| k.label().to_string())
                .unwrap_or_else(|| kind_id.to_string());
            out.push((label, kind_id, count));
        }
        Ok((total, out))
    }

    /// Returns the populated graph taxonomy without the expensive 3-way `triples` join.
    /// Ideal for MCP `get_taxonomy` and `ce doctor` where only node/relationship counts and
    /// sample properties are displayed.
    pub fn get_taxonomy_summary(&self) -> Result<Taxonomy> {
        self.get_taxonomy_inner(false)
    }

    /// Returns the populated graph taxonomy: node kinds with counts & sample property keys,
    /// relationship kinds with counts, and observed `(from_kind, rel, to_kind, count)` triples.
    pub fn get_taxonomy(&self) -> Result<Taxonomy> {
        self.get_taxonomy_inner(true)
    }

    fn get_taxonomy_inner(&self, include_triples: bool) -> Result<Taxonomy> {
        let conn = self.conn.lock().map_err(|_| StorageError::LockPoisoned)?;

        // Fast path: O(1) read of precomputed taxonomy snapshot persisted at write time.
        if let Ok(cached_json) = conn.query_row(
            "SELECT value FROM metadata WHERE key = ?1 LIMIT 1;",
            rusqlite::params![META_TAXONOMY_KEY],
            |r| r.get::<_, String>(0),
        ) && let Ok(mut cached) = serde_json::from_str::<Taxonomy>(&cached_json)
        {
            if !include_triples {
                cached.triples.clear();
            }
            return Ok(cached);
        }

        // 1. Index-only node kind counts (`idx_nodes_kind` covering scan — no full table scan).
        let mut node_counts: Vec<(i32, u64)> = Vec::new();
        let mut total_nodes = 0u64;
        {
            let mut stmt = conn.prepare_cached(
                "SELECT kind, count(*) FROM nodes GROUP BY kind ORDER BY count(*) DESC;",
            )?;
            let mut rows = stmt.query([])?;
            while let Some(row) = rows.next()? {
                let kind_id: i32 = row.get(0)?;
                let count = row.get::<_, i64>(1)?.max(0) as u64;
                total_nodes += count;
                node_counts.push((kind_id, count));
            }
        }

        // 2. Sample property keys per kind across up to 64 rows so optional fields are captured.
        let mut node_kinds = Vec::with_capacity(node_counts.len());
        {
            let mut sample_stmt = conn.prepare_cached(
                "SELECT name, path, file_path, json(properties) FROM nodes WHERE kind = ?1 LIMIT 64;",
            )?;
            let mut has_name_stmt = conn.prepare_cached(
                "SELECT 1 FROM nodes WHERE kind = ?1 AND name IS NOT NULL LIMIT 1;",
            )?;
            let mut has_path_stmt = conn.prepare_cached(
                "SELECT 1 FROM nodes WHERE kind = ?1 AND path IS NOT NULL LIMIT 1;",
            )?;
            let mut has_fp_stmt = conn.prepare_cached(
                "SELECT 1 FROM nodes WHERE kind = ?1 AND file_path IS NOT NULL LIMIT 1;",
            )?;
            let mut has_defined_in_stmt = conn.prepare_cached(&format!(
                "SELECT 1 FROM nodes n JOIN edges e ON e.from_id = n.nid \
                 WHERE n.kind = ?1 AND e.kind = {} LIMIT 1;",
                RelationshipKind::DeclaredIn.id()
            ))?;

            for (kind_id, count) in node_counts {
                let mut prop_set = BTreeSet::new();
                prop_set.insert("id".to_string());
                let mut has_name = false;
                let mut has_path = false;
                let mut has_file_path = false;

                let mut rows = sample_stmt.query([kind_id])?;
                while let Some(row) = rows.next()? {
                    if row.get::<_, Option<String>>(0)?.is_some() {
                        has_name = true;
                    }
                    if row.get::<_, Option<String>>(1)?.is_some() {
                        has_path = true;
                    }
                    if row.get::<_, Option<String>>(2)?.is_some() {
                        has_file_path = true;
                    }
                    if let Ok(Some(json_str)) = row.get::<_, Option<String>>(3) {
                        collect_json_object_keys(&json_str, &mut prop_set);
                    }
                }
                if !has_name && has_name_stmt.query([kind_id])?.next()?.is_some() {
                    has_name = true;
                }
                if !has_path && has_path_stmt.query([kind_id])?.next()?.is_some() {
                    has_path = true;
                }
                if !has_file_path
                    && (kind_id == NodeKind::File.id()
                        || has_fp_stmt.query([kind_id])?.next()?.is_some()
                        || has_defined_in_stmt.query([kind_id])?.next()?.is_some())
                {
                    has_file_path = true;
                }

                if has_name {
                    prop_set.insert("name".to_string());
                }
                if has_path {
                    prop_set.insert("path".to_string());
                }
                if has_file_path {
                    prop_set.insert("file_path".to_string());
                }
                let sample_properties: Vec<String> = prop_set.into_iter().collect();

                let kind = NodeKind::from_id(kind_id)
                    .map(|k| k.label().to_string())
                    .unwrap_or_else(|| kind_id.to_string());

                node_kinds.push(NodeKindStats {
                    kind,
                    kind_id,
                    count,
                    sample_properties,
                });
            }
        }

        // 3. Relationship kind counts (covering `idx_edges_kind_from_to` scan).
        let mut relationship_kinds = Vec::new();
        let mut total_edges = 0u64;
        {
            let mut stmt = conn.prepare_cached(
                "SELECT kind, count(*) FROM edges GROUP BY kind ORDER BY count(*) DESC;",
            )?;
            let mut rows = stmt.query([])?;
            while let Some(row) = rows.next()? {
                let kind_id: i32 = row.get(0)?;
                let count = row.get::<_, i64>(1)?.max(0) as u64;
                total_edges += count;
                let kind = RelationshipKind::from_id(kind_id)
                    .map(|k| k.label().to_string())
                    .unwrap_or_else(|| kind_id.to_string());
                relationship_kinds.push(RelationshipKindStats {
                    kind,
                    kind_id,
                    count,
                });
            }
        }

        // 4. Observed `(from_kind, rel, to_kind, count)` triples (optional).
        let mut triples = Vec::new();
        if include_triples {
            let mut stmt = conn.prepare_cached(
                "SELECT n1.kind, e.kind, n2.kind, count(*) \
                 FROM edges e \
                 JOIN nodes n1 ON n1.nid = e.from_id \
                 JOIN nodes n2 ON n2.nid = e.to_id \
                 GROUP BY n1.kind, e.kind, n2.kind \
                 ORDER BY count(*) DESC;",
            )?;
            let mut rows = stmt.query([])?;
            while let Some(row) = rows.next()? {
                let from_id: i32 = row.get(0)?;
                let rel_id: i32 = row.get(1)?;
                let to_id: i32 = row.get(2)?;
                let count = row.get::<_, i64>(3)?.max(0) as u64;
                let from_kind = NodeKind::from_id(from_id)
                    .map(|k| k.label().to_string())
                    .unwrap_or_else(|| from_id.to_string());
                let relationship = RelationshipKind::from_id(rel_id)
                    .map(|k| k.label().to_string())
                    .unwrap_or_else(|| rel_id.to_string());
                let to_kind = NodeKind::from_id(to_id)
                    .map(|k| k.label().to_string())
                    .unwrap_or_else(|| to_id.to_string());
                triples.push(TaxonomyTriple {
                    from_kind,
                    relationship,
                    to_kind,
                    count,
                });
            }
        }

        // 5. Observed edge property keys (bounded sample for fallback DBs without cached taxonomy).
        let mut rel_prop_set = BTreeSet::new();
        {
            let mut stmt = conn.prepare_cached(
                "SELECT json(properties) FROM edges WHERE properties IS NOT NULL LIMIT 256;",
            )?;
            let mut rows = stmt.query([])?;
            while let Some(row) = rows.next()? {
                if let Ok(Some(json_str)) = row.get::<_, Option<String>>(0) {
                    collect_json_object_keys(&json_str, &mut rel_prop_set);
                }
            }
        }

        Ok(Taxonomy {
            total_nodes,
            total_edges,
            node_kinds,
            relationship_kinds,
            triples,
            relationship_properties: rel_prop_set.into_iter().collect(),
        })
    }

    /// Fast ranked symbol/identifier lookup against `graph.db` v7 `nodes`.
    ///
    /// Works in strict read-only mode without requiring `identifier_index`/`identifier_fts`.
    /// Supports optional `kind_filter` (any `NodeKind` label, alias, or abstract kind like
    /// `Module` / `Workload`) and `project_filter` (substring match on project name or file path).
    pub fn find_symbols(
        &self,
        query: &str,
        kind_filter: Option<&str>,
        project_filter: Option<&str>,
        limit: usize,
    ) -> Result<Vec<SymbolMatch>> {
        let query_trim = query.trim();
        if query_trim.is_empty() || limit == 0 {
            return Ok(Vec::new());
        }

        // Resolve kind filter to integer kind IDs.
        let kind_ids: Vec<i32> = if let Some(kf) = kind_filter.map(str::trim).filter(|s| !s.is_empty()) {
            match NodeKind::from_label(kf) {
                Some(k) if k != NodeKind::Unspecified => {
                    expand_concrete_node_kinds(k).iter().map(|c| c.id()).collect()
                }
                _ => return Ok(Vec::new()),
            }
        } else {
            DEFAULT_SYMBOL_SEARCH_KINDS.iter().map(|k| k.id()).collect()
        };

        let mut kind_in = String::with_capacity(kind_ids.len() * 4);
        for (idx, id) in kind_ids.iter().enumerate() {
            if idx > 0 {
                kind_in.push_str(", ");
            }
            use std::fmt::Write as _;
            let _ = write!(kind_in, "{id}");
        }

        let type_kind_id = NodeKind::Type.id();
        let proj_kind_ids = [
            NodeKind::Project.id(),
            NodeKind::Service.id(),
            NodeKind::App.id(),
            NodeKind::Worker.id(),
            NodeKind::CliTool.id(),
            NodeKind::Library.id(),
            NodeKind::TestSuite.id(),
        ];
        let mut proj_in = String::with_capacity(32);
        for (idx, id) in proj_kind_ids.iter().enumerate() {
            if idx > 0 {
                proj_in.push_str(", ");
            }
            use std::fmt::Write as _;
            let _ = write!(proj_in, "{id}");
        }
        let has_method_id = RelationshipKind::HasMethod.id();
        let has_member_id = RelationshipKind::HasMember.id();
        let contains_id = RelationshipKind::Contains.id();
        let decl_in_id = RelationshipKind::DeclaredIn.id();
        let file_kind_id = NodeKind::File.id();
        let test_kind_id = NodeKind::Test.id();
        let test_suite_kind_id = NodeKind::TestSuite.id();

        let like_escaped = escape_like_pattern(query_trim);
        let prefix_pattern = format!("{like_escaped}%");
        let contains_pattern = format!("%{like_escaped}%");
        let fetch_limit = (limit.saturating_mul(8)).clamp(40, 400) as i64;

        let conn = self.conn.lock().map_err(|_| StorageError::LockPoisoned)?;

        // Fast path: when compact contentless `identifier_fts` (`rowid = nodes.nid`) is present
        // and query has >= 3 chars, resolve candidate `nid`s via sub-millisecond trigram FTS5
        // instead of scanning all symbol rows with `LIKE '%...%'`.
        let mut fts_candidate_nids: Vec<i64> = Vec::new();
        if self.has_nid_fts && query_trim.chars().count() >= 3 {
            let fts_match = format!("\"{}\"", query_trim.replace('"', "\"\""));
            let fts_lim = (fetch_limit * 2).clamp(100, 800);
            if let Ok(mut fts_stmt) = conn.prepare_cached(
                "SELECT rowid FROM identifier_fts WHERE identifier_fts MATCH ?1 LIMIT ?2",
            ) && let Ok(mut fts_rows) = fts_stmt.query(rusqlite::params![fts_match, fts_lim])
            {
                while let Ok(Some(r)) = fts_rows.next() {
                    if let Ok(nid) = r.get::<_, i64>(0) {
                        fts_candidate_nids.push(nid);
                    }
                }
            }
        }

        let sym_path_sql = ce_ontology::node_file_path_sql("n");
        let select_cols = format!(
            "SELECT n.id, n.kind, \
                    COALESCE(NULLIF(n.name, ''), json_extract(n.properties, '$.route_template'), json_extract(n.properties, '$.symbol'), n.id) AS sym_name, \
                    COALESCE(NULLIF({sym_path_sql}, ''), NULLIF(n.path, '')) AS sym_path, \
                    CAST(json_extract(n.properties, '$.start_line') AS INTEGER) AS start_line, \
                    (SELECT o.name FROM edges e JOIN nodes o ON o.nid = e.from_id \
                     WHERE e.to_id = n.nid AND e.kind IN ({has_method_id}, {has_member_id}) \
                       AND o.kind = {type_kind_id} LIMIT 1) AS owner_name, \
                    (SELECT p.name FROM edges ep JOIN nodes p ON p.nid = ep.from_id \
                     WHERE ep.to_id = n.nid AND ep.kind = {contains_id} \
                       AND p.kind IN ({proj_in}) LIMIT 1) AS direct_proj, \
                    (CASE WHEN n.kind IN ({test_kind_id}, {test_suite_kind_id}) \
                            OR COALESCE(CAST(json_extract(n.properties, '$.is_test') AS INTEGER), 0) != 0 \
                            OR EXISTS (SELECT 1 FROM edges ed JOIN nodes f ON f.nid = ed.to_id \
                                       WHERE ed.from_id = n.nid AND ed.kind = {decl_in_id} AND f.kind = {file_kind_id} \
                                         AND COALESCE(CAST(json_extract(f.properties, '$.is_test') AS INTEGER), 0) != 0) \
                          THEN 1 ELSE 0 END) AS is_test, \
                    COALESCE(CAST(json_extract(n.properties, '$.is_external') AS INTEGER), 0) AS is_external \
             FROM nodes n "
        );

        let sql = if !fts_candidate_nids.is_empty() {
            let mut nid_in = String::with_capacity(fts_candidate_nids.len() * 8);
            for (idx, nid) in fts_candidate_nids.iter().enumerate() {
                if idx > 0 {
                    nid_in.push(',');
                }
                use std::fmt::Write as _;
                let _ = write!(nid_in, "{nid}");
            }
            format!(
                "{select_cols}\
                 WHERE n.kind IN ({kind_in}) \
                   AND (n.nid IN ({nid_in}) OR n.name = @exact OR n.id = @exact) \
                 ORDER BY \
                   CASE \
                     WHEN n.name = @exact OR n.id = @exact THEN 0 \
                     WHEN lower(n.name) = lower(@exact) THEN 1 \
                     WHEN n.name LIKE @prefix ESCAPE '\\' THEN 2 \
                     ELSE 3 \
                   END, \
                   length(COALESCE(n.name, n.id)) ASC \
                 LIMIT @lim;"
            )
        } else {
            // Fallback for short queries (< 3 chars) or legacy v7 DBs without contentless FTS5.
            format!(
                "{select_cols}\
                 WHERE n.kind IN ({kind_in}) \
                   AND (n.name = @exact \
                        OR n.id = @exact \
                        OR n.name LIKE @prefix ESCAPE '\\' \
                        OR n.name LIKE @contains ESCAPE '\\' \
                        OR json_extract(n.properties, '$.symbol') LIKE @contains ESCAPE '\\') \
                 ORDER BY \
                   CASE \
                     WHEN n.name = @exact OR n.id = @exact THEN 0 \
                     WHEN lower(n.name) = lower(@exact) THEN 1 \
                     WHEN n.name LIKE @prefix ESCAPE '\\' THEN 2 \
                     ELSE 3 \
                   END, \
                   length(COALESCE(n.name, n.id)) ASC \
                 LIMIT @lim;"
            )
        };

        let mut stmt = conn.prepare(&sql)?;

        let mut rows = if !fts_candidate_nids.is_empty() {
            stmt.query(rusqlite::named_params! {
                "@exact": query_trim,
                "@prefix": prefix_pattern,
                "@lim": fetch_limit,
            })?
        } else {
            stmt.query(rusqlite::named_params! {
                "@exact": query_trim,
                "@prefix": prefix_pattern,
                "@contains": contains_pattern,
                "@lim": fetch_limit,
            })?
        };

        let proj_filter_lower = project_filter
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|s| s.to_ascii_lowercase());

        // Cache project paths lazily if project_filter is set or for attributing symbols via file_path.
        let project_prefixes = load_project_prefixes(&conn, &proj_in)?;

        let query_lower = query_trim.to_ascii_lowercase();
        let mut matches = Vec::new();

        while let Some(row) = rows.next()? {
            let node_id: String = row.get(0)?;
            let kind_id: i32 = row.get(1)?;
            let name: String = row.get(2)?;
            let raw_path: Option<String> = row.get(3)?;
            let start_line: Option<i64> = row.get(4)?;
            let owner_name: Option<String> = row.get(5)?;
            let direct_proj: Option<String> = row.get(6)?;
            let is_test = row.get::<_, i64>(7).unwrap_or(0) != 0;
            let is_external = row.get::<_, i64>(8).unwrap_or(0) != 0;

            let file_path = raw_path.map(|p| normalize_symbol_path(&p));
            let kind = NodeKind::from_id(kind_id)
                .map(|k| k.label().to_string())
                .unwrap_or_else(|| kind_id.to_string());

            let full_name = match owner_name.as_deref() {
                Some(owner) if !owner.is_empty() && !name.contains('.') => {
                    let mut s = String::with_capacity(owner.len() + 1 + name.len());
                    s.push_str(owner);
                    s.push('.');
                    s.push_str(&name);
                    s
                }
                _ => name.clone(),
            };

            let project = direct_proj.or_else(|| {
                file_path
                    .as_deref()
                    .and_then(|fp| infer_project_from_path(fp, &project_prefixes))
            });

            if let Some(ref pf) = proj_filter_lower {
                let proj_matches = project
                    .as_deref()
                    .is_some_and(|p| p.to_ascii_lowercase().contains(pf.as_str()));
                let path_matches = file_path
                    .as_deref()
                    .is_some_and(|fp| fp.to_ascii_lowercase().contains(pf.as_str()));
                if !proj_matches && !path_matches {
                    continue;
                }
            }

            let mut score = compute_symbol_score(query_trim, &query_lower, &name, &full_name, &node_id);
            if is_external {
                score *= 0.60;
            }

            matches.push(SymbolMatch {
                node_id,
                name,
                full_name,
                kind,
                file_path,
                start_line: start_line.filter(|&l| l > 0),
                project,
                is_test,
                score,
            });
        }

        matches.sort_by(|a, b| {
            b.score
                .total_cmp(&a.score)
                .then_with(|| a.name.len().cmp(&b.name.len()))
                .then_with(|| a.full_name.cmp(&b.full_name))
        });
        matches.truncate(limit);
        Ok(matches)
    }
}

pub(crate) const DEFAULT_SYMBOL_SEARCH_KINDS: &[NodeKind] = &[
    NodeKind::Type,
    NodeKind::Function,
    NodeKind::Member,
    NodeKind::Endpoint,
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

fn execute_prepared_query(
    conn: &Connection,
    sql: &str,
    params: &BTreeMap<String, Value>,
) -> Result<QueryResult> {
    let mut stmt = conn.prepare(sql)?;
    let col_count = stmt.column_count();
    let columns: Vec<String> = (0..col_count)
        .map(|idx| stmt.column_name(idx).unwrap_or("").to_string())
        .collect();

    // Bind only parameters that are actually referenced in the compiled SQL.
    for (k, v) in params {
        let prefixed = if k.starts_with('@') {
            std::borrow::Cow::Borrowed(k.as_str())
        } else {
            let mut s = String::with_capacity(k.len() + 1);
            s.push('@');
            s.push_str(k);
            std::borrow::Cow::Owned(s)
        };
        if let Some(param_idx) = stmt.parameter_index(&prefixed)? {
            let sql_val = json_to_sql_value(v);
            stmt.raw_bind_parameter(param_idx, sql_val)?;
        }
    }

    let mut rows_out = Vec::new();
    let mut raw_rows = stmt.raw_query();
    while let Some(row) = raw_rows.next()? {
        let mut row_vals = Vec::with_capacity(col_count);
        for idx in 0..col_count {
            row_vals.push(sql_ref_to_json(row.get_ref(idx)?));
        }
        rows_out.push(row_vals);
    }

    Ok(QueryResult {
        columns,
        rows: rows_out,
    })
}

pub(crate) fn load_project_prefixes(conn: &Connection, proj_in: &str) -> Result<Vec<(String, String)>> {
    let sql = format!(
        "SELECT COALESCE(NULLIF(name, ''), id), COALESCE(NULLIF(path, ''), NULLIF(file_path, '')) \
         FROM nodes WHERE kind IN ({proj_in});"
    );
    let mut stmt = conn.prepare(&sql)?;
    let mut rows = stmt.query([])?;
    let mut list = Vec::new();
    while let Some(row) = rows.next()? {
        let name: String = row.get(0)?;
        let path: Option<String> = row.get(1)?;
        if let Some(p) = path {
            let norm = normalize_symbol_path(&p);
            let dir = match norm.rfind('/') {
                Some(idx) if norm[idx + 1..].contains('.') => &norm[..=idx],
                _ => norm.as_str(),
            };
            if !dir.is_empty() {
                list.push((dir.to_ascii_lowercase(), name));
            }
        }
    }
    // Longest prefix first for most-specific project attribution.
    list.sort_by_key(|a| std::cmp::Reverse(a.0.len()));
    Ok(list)
}

pub(crate) fn infer_project_from_path(file_path: &str, prefixes: &[(String, String)]) -> Option<String> {
    let lower = file_path.to_ascii_lowercase();
    for (dir_prefix, proj_name) in prefixes {
        if lower.starts_with(dir_prefix.as_str()) {
            return Some(proj_name.clone());
        }
    }
    None
}

fn compute_symbol_score(
    query: &str,
    query_lower: &str,
    name: &str,
    full_name: &str,
    node_id: &str,
) -> f32 {
    if name == query || full_name == query || node_id == query {
        return 1.0;
    }
    if name.eq_ignore_ascii_case(query) || full_name.eq_ignore_ascii_case(query) {
        return 0.95;
    }
    let name_lower = name.to_ascii_lowercase();
    if name_lower.starts_with(query_lower) {
        return 0.88;
    }
    let full_lower = full_name.to_ascii_lowercase();
    if full_lower.starts_with(query_lower) {
        return 0.85;
    }
    if name_lower.contains(query_lower) {
        return 0.78;
    }
    if full_lower.contains(query_lower) {
        return 0.72;
    }
    0.60
}

fn escape_like_pattern(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        match ch {
            '\\' | '%' | '_' => {
                out.push('\\');
                out.push(ch);
            }
            _ => out.push(ch),
        }
    }
    out
}

/// Normalizes a raw symbol path from `graph.db` (`\` -> `/`, trims `:sym:` wrapper if present).
pub fn normalize_symbol_path(raw: &str) -> String {
    let mut trimmed = raw.trim();
    if let Some(idx) = trimmed.find(":sym:") {
        let start = idx + ":sym:".len();
        let rest = &trimmed[start..];
        let search_from = if rest.len() > 2
            && rest.as_bytes()[0].is_ascii_alphabetic()
            && rest.as_bytes()[1] == b':'
        {
            2
        } else {
            0
        };
        trimmed = match rest[search_from..].find(':') {
            Some(rel_end) => &rest[..search_from + rel_end],
            None => rest,
        };
    }
    let was_rooted = trimmed.starts_with('/');
    let normalized = if trimmed.contains('\\') {
        trimmed.replace('\\', "/")
    } else {
        trimmed.to_string()
    };
    if was_rooted {
        normalized
    } else {
        normalized.trim_start_matches('/').to_string()
    }
}
