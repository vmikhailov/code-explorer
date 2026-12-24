//! Compact streaming graph snapshot loader for `ce-analysis::xray`.
//!
//! Encapsulates all SQLite `nodes`/`edges` queries and JSONB extraction inside `ce-storage`
//! (`SIG-RS-B-001`) while streaming directly into flat `u32`-indexed vectors so multi-million-edge
//! repositories load in a fraction of a second with minimal memory overhead.

use std::collections::HashMap;

use ce_ontology::{NodeKind, RelationshipKind, ScopeKind};

use crate::error::{Result, StorageError};
use crate::store::GraphStore;

/// Compact file record indexed by `u32` (`0..snapshot.files.len()`).
#[derive(Debug, Clone)]
pub struct XrayFileRow {
    pub nid: i64,
    pub path: String,
    pub project_name: String,
    pub language: String,
    pub loc: u32,
    pub is_test: bool,
    pub is_generated: bool,
}

/// Compact function record indexed by `u32` (`0..snapshot.functions.len()`).
#[derive(Debug, Clone)]
pub struct XrayFnRow {
    pub nid: i64,
    pub name: String,
    pub file_idx: Option<u32>,
    pub start_line: u32,
    pub end_line: u32,
    pub loc: u32,
    pub param_count: u16,
    pub cyclomatic: u16,
    pub cognitive: u16,
    pub max_loop_depth: u16,
    pub has_empty_catch: bool,
    pub is_test: bool,
}

/// Compact control-flow scope record mapped to its enclosing file and line span.
#[derive(Debug, Clone)]
pub struct XrayScopeRow {
    pub file_idx: u32,
    pub kind: ScopeKind,
    pub depth: u16,
    pub start_line: u32,
    pub end_line: u32,
    pub is_empty: bool,
}

/// Directed `Function -[:CALLS]-> Function` edge with call-site control-flow metadata.
#[derive(Debug, Clone, Copy)]
pub struct XrayCallEdge {
    pub from_fn: u32,
    pub to_fn: u32,
    pub line: u32,
    pub in_loop: bool,
    pub loop_depth: u8,
}

/// Named storage or external sink node (`Table` or `ExternalService`).
#[derive(Debug, Clone)]
pub struct XraySinkRow {
    pub nid: i64,
    pub name: String,
    pub kind: NodeKind,
}

/// Resolved `(fn_idx, table_idx, is_write)` database table access.
#[derive(Debug, Clone, Copy)]
pub struct XrayTableAccess {
    pub fn_idx: u32,
    pub table_idx: u32,
    pub is_write: bool,
}

/// Complete read-only graph snapshot for deep topological, dataflow, and structural X-Ray analysis.
#[derive(Debug, Clone, Default)]
pub struct XrayGraphSnapshot {
    pub workspace_name: String,
    pub total_nodes: usize,
    pub total_edges: usize,
    pub files: Vec<XrayFileRow>,
    pub functions: Vec<XrayFnRow>,
    pub scopes: Vec<XrayScopeRow>,
    pub tables: Vec<XraySinkRow>,
    pub external_services: Vec<XraySinkRow>,
    /// Deduplicated `(from_file_idx, to_file_idx)` pairs (`File -[:DEPENDS_ON]-> File`).
    pub file_deps: Vec<(u32, u32)>,
    /// Directed inter-procedural call edges (`Function -[:CALLS]-> Function`).
    pub fn_calls: Vec<XrayCallEdge>,
    /// Polymorphic implementation bridges (`(impl_fn_idx, contract_fn_idx)`).
    pub fn_implements: Vec<(u32, u32)>,
    /// Direct and `Query`-mediated table reads and writes.
    pub table_accesses: Vec<XrayTableAccess>,
    /// Functions that execute any DB query (`QUERIES_DB` / `USES_DB` / `READS_FROM` / `WRITES_TO`).
    pub db_query_fns: Vec<u32>,
    /// `(fn_idx, ext_service_idx)` external network/RPC calls.
    pub external_calls: Vec<(u32, u32)>,
    /// Functions that read/write cache layers (`READS_CACHE` / `WRITES_CACHE`).
    pub cache_fns: Vec<u32>,
}

fn normalize_rel_path(raw: &str) -> String {
    raw.replace('\\', "/").trim_start_matches("./").to_owned()
}

fn parse_scope_kind(code_opt: Option<i64>, str_opt: Option<&str>) -> ScopeKind {
    if let Some(c) = code_opt
        && let Ok(u) = u8::try_from(c)
        && let Some(k) = ScopeKind::from_code(u)
    {
        return k;
    }
    str_opt.map(ScopeKind::from_label).unwrap_or(ScopeKind::Block)
}

impl GraphStore {
    /// Streams a compact [`XrayGraphSnapshot`] from `graph.db` using indexed `kind` predicates.
    pub fn load_xray_snapshot(&self) -> Result<XrayGraphSnapshot> {
        let mut snap = XrayGraphSnapshot::default();
        if let Ok(meta) = self.query_workspace_meta()
            && let Some(row) = meta.rows.first()
            && let Some(name) = row.first().and_then(|v| v.as_str())
        {
            snap.workspace_name = name.to_owned();
        }

        let conn = self
            .conn
            .lock()
            .map_err(|_| StorageError::InvalidQuery("GraphStore mutex poisoned".to_owned()))?;

        snap.total_nodes = conn
            .query_row("SELECT COUNT(*) FROM nodes", [], |r| r.get::<_, i64>(0))
            .unwrap_or(0)
            .max(0) as usize;
        snap.total_edges = conn
            .query_row("SELECT COUNT(*) FROM edges", [], |r| r.get::<_, i64>(0))
            .unwrap_or(0)
            .max(0) as usize;

        // 1. Load File nodes
        let mut file_nid_to_idx: HashMap<i64, u32> = HashMap::new();
        let mut file_path_to_idx: HashMap<String, u32> = HashMap::new();
        {
            let sql = format!(
                "SELECT nid, COALESCE(path, file_path, ''), \
                        COALESCE(json_extract(properties, '$.project_name'), ''), \
                        COALESCE(json_extract(properties, '$.language'), ''), \
                        COALESCE(json_extract(properties, '$.loc'), 0), \
                        COALESCE(json_extract(properties, '$.is_test'), 0), \
                        COALESCE(json_extract(properties, '$.is_generated'), 0) \
                 FROM nodes WHERE kind = {} ORDER BY COALESCE(path, file_path, ''), nid",
                NodeKind::File.id()
            );
            let mut stmt = conn.prepare(&sql)?;
            let mut rows = stmt.query([])?;
            while let Some(row) = rows.next()? {
                let nid: i64 = row.get(0)?;
                let raw_path: String = row.get(1)?;
                let path = normalize_rel_path(&raw_path);
                if path.is_empty() {
                    continue;
                }
                let project_name: String = row.get(2)?;
                let language: String = row.get(3)?;
                let loc = row.get::<_, i64>(4).unwrap_or(0).max(0) as u32;
                let is_test = row.get::<_, i64>(5).unwrap_or(0) != 0;
                let is_generated = row.get::<_, i64>(6).unwrap_or(0) != 0;
                let idx = snap.files.len() as u32;
                file_nid_to_idx.insert(nid, idx);
                file_path_to_idx.insert(path.clone(), idx);
                snap.files.push(XrayFileRow {
                    nid,
                    path,
                    project_name,
                    language,
                    loc,
                    is_test,
                    is_generated,
                });
            }
        }

        // 1b. Stream `DECLARED_IN` edges (`symbol_or_scope -> parent_type_or_file`) so methods
        //     (`Function -> Type -> File`), nested closures, and `Scope` nodes resolve `file_idx`
        //     with 100% recall even when `nodes.file_path` is null.
        let mut declared_in_parent: HashMap<i64, i64> = HashMap::new();
        {
            let sql = format!(
                "SELECT from_id, to_id FROM edges WHERE kind = {}",
                RelationshipKind::DeclaredIn.id()
            );
            let mut stmt = conn.prepare(&sql)?;
            let mut rows = stmt.query([])?;
            while let Some(row) = rows.next()? {
                let child: i64 = row.get(0)?;
                let parent: i64 = row.get(1)?;
                if child != parent {
                    declared_in_parent.insert(child, parent);
                }
            }
        }
        let resolve_file_idx = |start_nid: i64, raw_fp: &str| -> Option<u32> {
            if !raw_fp.is_empty() {
                let norm = normalize_rel_path(raw_fp);
                if let Some(&fi) = file_path_to_idx.get(&norm) {
                    return Some(fi);
                }
            }
            let mut cur = start_nid;
            for _ in 0..4 {
                if let Some(&fi) = file_nid_to_idx.get(&cur) {
                    return Some(fi);
                }
                match declared_in_parent.get(&cur) {
                    Some(&p) if p != cur => cur = p,
                    _ => break,
                }
            }
            file_nid_to_idx.get(&cur).copied()
        };

        // 2. Load Function nodes
        let mut fn_nid_to_idx: HashMap<i64, u32> = HashMap::new();
        {
            let sql = format!(
                "SELECT nid, COALESCE(name, ''), \
                        COALESCE(file_path, path, json_extract(properties, '$.file_path'), json_extract(properties, '$.path'), ''), \
                        COALESCE(json_extract(properties, '$.start_line'), 0), \
                        COALESCE(json_extract(properties, '$.end_line'), 0), \
                        COALESCE(json_extract(properties, '$.loc'), 0), \
                        COALESCE(json_extract(properties, '$.parameter_count'), 0), \
                        COALESCE(json_extract(properties, '$.cyclomatic_complexity'), 0), \
                        COALESCE(json_extract(properties, '$.cognitive_complexity'), 0), \
                        COALESCE(json_extract(properties, '$.max_loop_depth'), 0), \
                        COALESCE(json_extract(properties, '$.has_empty_catch'), 0), \
                        COALESCE(json_extract(properties, '$.is_test'), 0) \
                 FROM nodes WHERE kind = {} ORDER BY nid",
                NodeKind::Function.id()
            );
            let mut stmt = conn.prepare(&sql)?;
            let mut rows = stmt.query([])?;
            while let Some(row) = rows.next()? {
                let nid: i64 = row.get(0)?;
                let name: String = row.get(1)?;
                let raw_fp: String = row.get(2)?;
                let file_idx = resolve_file_idx(nid, &raw_fp);
                let start_line = row.get::<_, i64>(3).unwrap_or(0).max(0) as u32;
                let end_line = row.get::<_, i64>(4).unwrap_or(0).max(0) as u32;
                let loc = row.get::<_, i64>(5).unwrap_or(0).max(0) as u32;
                let param_count = row.get::<_, i64>(6).unwrap_or(0).clamp(0, u16::MAX as i64) as u16;
                let cyclomatic = row.get::<_, i64>(7).unwrap_or(0).clamp(0, u16::MAX as i64) as u16;
                let cognitive = row.get::<_, i64>(8).unwrap_or(0).clamp(0, u16::MAX as i64) as u16;
                let max_loop_depth =
                    row.get::<_, i64>(9).unwrap_or(0).clamp(0, u16::MAX as i64) as u16;
                let has_empty_catch = row.get::<_, i64>(10).unwrap_or(0) != 0;
                let fn_is_test = row.get::<_, i64>(11).unwrap_or(0) != 0
                    || file_idx.is_some_and(|fi| snap.files[fi as usize].is_test);

                let idx = snap.functions.len() as u32;
                fn_nid_to_idx.insert(nid, idx);
                snap.functions.push(XrayFnRow {
                    nid,
                    name,
                    file_idx,
                    start_line,
                    end_line,
                    loc,
                    param_count,
                    cyclomatic,
                    cognitive,
                    max_loop_depth,
                    has_empty_catch,
                    is_test: fn_is_test,
                });
            }
        }

        // 3. Load Scope nodes (mapped to file_idx via path or `DECLARED_IN`)
        {
            let sql = format!(
                "SELECT nid, \
                        COALESCE(file_path, path, json_extract(properties, '$.file_path'), json_extract(properties, '$.path'), ''), \
                        json_extract(properties, '$.kind'), \
                        COALESCE(json_extract(properties, '$.depth'), 0), \
                        COALESCE(json_extract(properties, '$.start_line'), 0), \
                        COALESCE(json_extract(properties, '$.end_line'), 0), \
                        COALESCE(json_extract(properties, '$.is_empty'), 0) \
                 FROM nodes WHERE kind = {}",
                NodeKind::Scope.id()
            );
            let mut stmt = conn.prepare(&sql)?;
            let mut rows = stmt.query([])?;
            while let Some(row) = rows.next()? {
                let nid: i64 = row.get(0)?;
                let raw_fp: String = row.get(1)?;
                let Some(file_idx) = resolve_file_idx(nid, &raw_fp) else {
                    continue;
                };
                let kind_int = row.get::<_, i64>(2).ok();
                let kind_str = row.get::<_, String>(2).ok();
                let kind = parse_scope_kind(kind_int, kind_str.as_deref());
                let depth = row.get::<_, i64>(3).unwrap_or(0).clamp(0, u16::MAX as i64) as u16;
                let start_line = row.get::<_, i64>(4).unwrap_or(0).max(0) as u32;
                let end_line = row.get::<_, i64>(5).unwrap_or(0).max(0) as u32;
                let is_empty = row.get::<_, i64>(6).unwrap_or(0) != 0;
                snap.scopes.push(XrayScopeRow {
                    file_idx,
                    kind,
                    depth,
                    start_line,
                    end_line,
                    is_empty,
                });
            }
        }

        // 4. Load Table, ExternalService, Query, and Database nodes
        let mut table_nid_to_idx: HashMap<i64, u32> = HashMap::new();
        let mut ext_nid_to_idx: HashMap<i64, u32> = HashMap::new();
        let mut query_nids: HashMap<i64, usize> = HashMap::new();
        let mut query_count = 0usize;
        let mut db_nids: std::collections::HashSet<i64> = std::collections::HashSet::new();
        {
            let sql = format!(
                "SELECT nid, kind, COALESCE(name, '') FROM nodes WHERE kind IN ({}, {}, {}, {}) ORDER BY nid",
                NodeKind::Table.id(),
                NodeKind::ExternalService.id(),
                NodeKind::Query.id(),
                NodeKind::Database.id(),
            );
            let mut stmt = conn.prepare(&sql)?;
            let mut rows = stmt.query([])?;
            while let Some(row) = rows.next()? {
                let nid: i64 = row.get(0)?;
                let kind_id: i32 = row.get(1)?;
                let name: String = row.get(2)?;
                if kind_id == NodeKind::Table.id() {
                    if !name.is_empty() {
                        let idx = snap.tables.len() as u32;
                        table_nid_to_idx.insert(nid, idx);
                        snap.tables.push(XraySinkRow {
                            nid,
                            name,
                            kind: NodeKind::Table,
                        });
                    }
                } else if kind_id == NodeKind::ExternalService.id() {
                    if !name.is_empty() {
                        let idx = snap.external_services.len() as u32;
                        ext_nid_to_idx.insert(nid, idx);
                        snap.external_services.push(XraySinkRow {
                            nid,
                            name,
                            kind: NodeKind::ExternalService,
                        });
                    }
                } else if kind_id == NodeKind::Query.id() {
                    query_nids.insert(nid, query_count);
                    query_count += 1;
                } else if kind_id == NodeKind::Database.id() {
                    db_nids.insert(nid);
                }
            }
        }

        // 5. File -[:DEPENDS_ON]-> File edges
        {
            let sql = format!(
                "SELECT from_id, to_id FROM edges WHERE kind = {}",
                RelationshipKind::DependsOn.id()
            );
            let mut stmt = conn.prepare(&sql)?;
            let mut rows = stmt.query([])?;
            while let Some(row) = rows.next()? {
                let from_nid: i64 = row.get(0)?;
                let to_nid: i64 = row.get(1)?;
                if let (Some(&u), Some(&v)) =
                    (file_nid_to_idx.get(&from_nid), file_nid_to_idx.get(&to_nid))
                    && u != v
                {
                    snap.file_deps.push((u, v));
                }
            }
            snap.file_deps.sort_unstable();
            snap.file_deps.dedup();
        }

        // 6. Function -[:CALLS]-> Function edges (with line & loop metadata)
        {
            let sql = format!(
                "SELECT from_id, to_id, \
                        COALESCE(json_extract(properties, '$.line'), 0), \
                        COALESCE(json_extract(properties, '$.in_loop'), 0), \
                        COALESCE(json_extract(properties, '$.loop_depth'), 0) \
                 FROM edges WHERE kind = {}",
                RelationshipKind::Calls.id()
            );
            let mut stmt = conn.prepare(&sql)?;
            let mut rows = stmt.query([])?;
            while let Some(row) = rows.next()? {
                let from_nid: i64 = row.get(0)?;
                let to_nid: i64 = row.get(1)?;
                if let (Some(&u), Some(&v)) =
                    (fn_nid_to_idx.get(&from_nid), fn_nid_to_idx.get(&to_nid))
                {
                    let line = row.get::<_, i64>(2).unwrap_or(0).max(0) as u32;
                    let loop_depth = row.get::<_, i64>(4).unwrap_or(0).clamp(0, 255) as u8;
                    let in_loop = row.get::<_, i64>(3).unwrap_or(0) != 0 || loop_depth > 0;
                    snap.fn_calls.push(XrayCallEdge {
                        from_fn: u,
                        to_fn: v,
                        line,
                        in_loop,
                        loop_depth,
                    });
                }
            }
        }

        // 7. Data, external service, cache, and polymorphic implementation edges
        {
            let sql = format!(
                "SELECT from_id, to_id, kind FROM edges WHERE kind IN ({}, {}, {}, {}, {}, {}, {}, {})",
                RelationshipKind::QueriesDb.id(),
                RelationshipKind::ReadsFrom.id(),
                RelationshipKind::WritesTo.id(),
                RelationshipKind::UsesDb.id(),
                RelationshipKind::ServiceCall.id(),
                RelationshipKind::ReadsCache.id(),
                RelationshipKind::WritesCache.id(),
                RelationshipKind::Implements.id(),
            );
            let mut fn_to_queries: Vec<(u32, usize)> = Vec::new();
            let mut query_to_tables: Vec<Vec<(u32, bool)>> = vec![Vec::new(); query_count];
            let mut db_fn_set: Vec<u32> = Vec::new();
            let mut cache_fn_set: Vec<u32> = Vec::new();

            let mut stmt = conn.prepare(&sql)?;
            let mut rows = stmt.query([])?;
            while let Some(row) = rows.next()? {
                let from_nid: i64 = row.get(0)?;
                let to_nid: i64 = row.get(1)?;
                let kind_id: i32 = row.get(2)?;

                if kind_id == RelationshipKind::QueriesDb.id() {
                    if let Some(&fn_idx) = fn_nid_to_idx.get(&from_nid) {
                        db_fn_set.push(fn_idx);
                        if let Some(&q_idx) = query_nids.get(&to_nid) {
                            fn_to_queries.push((fn_idx, q_idx));
                        }
                    }
                } else if kind_id == RelationshipKind::ReadsFrom.id()
                    || kind_id == RelationshipKind::WritesTo.id()
                {
                    let is_write = kind_id == RelationshipKind::WritesTo.id();
                    if let Some(&tbl_idx) = table_nid_to_idx.get(&to_nid) {
                        if let Some(&fn_idx) = fn_nid_to_idx.get(&from_nid) {
                            db_fn_set.push(fn_idx);
                            snap.table_accesses.push(XrayTableAccess {
                                fn_idx,
                                table_idx: tbl_idx,
                                is_write,
                            });
                        } else if let Some(&q_idx) = query_nids.get(&from_nid) {
                            query_to_tables[q_idx].push((tbl_idx, is_write));
                        }
                    }
                } else if kind_id == RelationshipKind::UsesDb.id() {
                    if db_nids.contains(&to_nid)
                        && let Some(&fn_idx) = fn_nid_to_idx.get(&from_nid)
                    {
                        db_fn_set.push(fn_idx);
                    }
                } else if kind_id == RelationshipKind::ServiceCall.id() {
                    if let (Some(&fn_idx), Some(&ext_idx)) =
                        (fn_nid_to_idx.get(&from_nid), ext_nid_to_idx.get(&to_nid))
                    {
                        snap.external_calls.push((fn_idx, ext_idx));
                    }
                } else if kind_id == RelationshipKind::ReadsCache.id()
                    || kind_id == RelationshipKind::WritesCache.id()
                {
                    if let Some(&fn_idx) = fn_nid_to_idx.get(&from_nid) {
                        cache_fn_set.push(fn_idx);
                    }
                } else if kind_id == RelationshipKind::Implements.id()
                    && let (Some(&u), Some(&v)) =
                        (fn_nid_to_idx.get(&from_nid), fn_nid_to_idx.get(&to_nid))
                    && u != v
                {
                    snap.fn_implements.push((u, v));
                }
            }

            // Join `Function -[:QUERIES_DB]-> Query -[:READS_FROM|WRITES_TO]-> Table`
            for (fn_idx, q_idx) in fn_to_queries {
                for &(tbl_idx, is_write) in &query_to_tables[q_idx] {
                    snap.table_accesses.push(XrayTableAccess {
                        fn_idx,
                        table_idx: tbl_idx,
                        is_write,
                    });
                }
            }

            snap.table_accesses
                .sort_unstable_by_key(|a| (a.fn_idx, a.table_idx, a.is_write));
            snap.table_accesses
                .dedup_by_key(|a| (a.fn_idx, a.table_idx, a.is_write));

            db_fn_set.sort_unstable();
            db_fn_set.dedup();
            snap.db_query_fns = db_fn_set;

            cache_fn_set.sort_unstable();
            cache_fn_set.dedup();
            snap.cache_fns = cache_fn_set;

            snap.external_calls.sort_unstable();
            snap.external_calls.dedup();
        }

        Ok(snap)
    }
}
