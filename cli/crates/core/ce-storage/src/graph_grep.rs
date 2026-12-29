//! Key-only graph ripgrep (`graph_grep`) backed by `file_cards` and contentless `file_keys_fts`.
//!
//! Answers single-shot discovery queries (`w:<table>`, `r:<table>`, `pub:<topic>`, `sub:<topic>`,
//! `route:<path>`, `decl:<sym>`, `ref:<callee>`, or multi-term `AND`/`OR` combinations) directly
//! from SQLite without reading source files from disk, with an exact completeness contract
//! (`total_matches`, `shown`, `omitted`, `exhaustive`) and architectural file metadata.

use std::collections::BTreeSet;
use std::time::Instant;

use ce_ontology::{NodeKind, RelationshipKind};
use rusqlite::{params, Connection, Transaction};
use rustc_hash::{FxHashMap, FxHashSet};
use serde::{Deserialize, Serialize};

use crate::error::Result;
use crate::schema::{
    create_file_cards_schema, META_FILE_CARDS_VERSION_KEY, META_FILE_CARDS_VERSION_VALUE,
};

/// Extra per-file structural keys supplied by `ce-indexing` when `--key-index extended` is active.
#[derive(Debug, Clone, Default)]
pub struct FileExtendedKeys {
    /// Unresolved call targets and `CallLiteral`/`CallArgument` strings (Config/QueryBuilder/Routing/Reflection).
    pub extra_ref_keys: Vec<String>,
    /// Query-builder / table string literals.
    pub extra_data_keys: Vec<String>,
    /// Environment variable keys (`env:<VAR>`), queue/topic/route string literals.
    pub extra_io_keys: Vec<String>,
}

/// Output granularity for [`GraphGrepRequest`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum GraphGrepView {
    /// Deduplicated matching files with matched keys and architectural badges (default).
    #[default]
    Files,
    /// Matching symbol declarations with line numbers.
    Symbols,
}

impl GraphGrepView {
    pub fn parse(raw: &str) -> std::result::Result<Self, String> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "files" | "file" => Ok(Self::Files),
            "symbols" | "symbol" => Ok(Self::Symbols),
            other => Err(format!(
                "Unknown graph_grep view '{other}' (expected 'files' or 'symbols')"
            )),
        }
    }

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Files => "files",
            Self::Symbols => "symbols",
        }
    }
}

/// Key channel filter for [`GraphGrepRequest`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GraphGrepKind {
    #[default]
    Any,
    Decl,
    Ref,
    DataWrite,
    DataRead,
    Queue,
    Route,
}

impl GraphGrepKind {
    pub fn parse(raw: &str) -> std::result::Result<Self, String> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "any" | "all" => Ok(Self::Any),
            "decl" | "declaration" | "declarations" => Ok(Self::Decl),
            "ref" | "refs" | "reference" | "references" => Ok(Self::Ref),
            "data_write" | "write" | "writes" => Ok(Self::DataWrite),
            "data_read" | "read" | "reads" => Ok(Self::DataRead),
            "queue" | "queues" | "topic" | "event" => Ok(Self::Queue),
            "route" | "routes" | "endpoint" => Ok(Self::Route),
            other => Err(format!(
                "Unknown graph_grep kind '{other}' (expected any|decl|ref|data_write|data_read|queue|route)"
            )),
        }
    }
}

/// File scope filter for [`GraphGrepRequest`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum GraphGrepScope {
    /// Non-test, non-generated production source files (default).
    #[default]
    Production,
    /// Test files only.
    Tests,
    /// All indexed files (production + tests + generated).
    All,
}

impl GraphGrepScope {
    pub fn parse(raw: &str) -> std::result::Result<Self, String> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "production" | "prod" => Ok(Self::Production),
            "tests" | "test" => Ok(Self::Tests),
            "all" => Ok(Self::All),
            other => Err(format!(
                "Unknown graph_grep scope '{other}' (expected production|tests|all)"
            )),
        }
    }

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Production => "production",
            Self::Tests => "tests",
            Self::All => "all",
        }
    }
}

/// Request parameters for [`crate::GraphStore::graph_grep`].
#[derive(Debug, Clone)]
pub struct GraphGrepRequest {
    pub query: String,
    pub view: GraphGrepView,
    pub kind: GraphGrepKind,
    pub scope: GraphGrepScope,
    pub path_prefix: Option<String>,
    pub limit: usize,
}

impl Default for GraphGrepRequest {
    fn default() -> Self {
        Self {
            query: String::new(),
            view: GraphGrepView::Files,
            kind: GraphGrepKind::Any,
            scope: GraphGrepScope::Production,
            path_prefix: None,
            limit: 100,
        }
    }
}

/// One matched file row returned by `graph_grep` (`view = Files`).
#[derive(Debug, Clone, Serialize)]
pub struct GraphGrepFileHit {
    pub file_nid: i64,
    pub file_path: String,
    pub project: Option<String>,
    pub is_test: bool,
    pub layer: Option<String>,
    pub domain: Option<String>,
    pub writes: Vec<String>,
    pub reads: Vec<String>,
    pub queues: Vec<String>,
    pub routes: Vec<String>,
    pub matched_keys: Vec<String>,
}

/// One matched symbol row returned by `graph_grep` (`view = Symbols`).
#[derive(Debug, Clone, Serialize)]
pub struct GraphGrepSymbolHit {
    pub file_path: String,
    pub line: u32,
    pub symbol_name: String,
    pub symbol_kind: String,
    pub project: Option<String>,
    pub layer: Option<String>,
    pub writes: Vec<String>,
    pub queues: Vec<String>,
    pub matched_keys: Vec<String>,
}

/// Exhaustive key-only grep response with formal completeness metrics.
#[derive(Debug, Clone, Serialize)]
pub struct GraphGrepResponse {
    pub query: String,
    pub view: GraphGrepView,
    pub scope: GraphGrepScope,
    pub key_index_mode: String,
    pub total_matches: usize,
    pub shown: usize,
    pub omitted: usize,
    pub exhaustive: bool,
    pub elapsed_ms: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub files: Vec<GraphGrepFileHit>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub symbols: Vec<GraphGrepSymbolHit>,
}

#[derive(Debug, Clone)]
struct FileCardRecord {
    file_nid: i64,
    file_path: String,
    project: Option<String>,
    is_test: bool,
    is_generated: bool,
    layer: Option<String>,
    domain: Option<String>,
    writes: BTreeSet<String>,
    reads: BTreeSet<String>,
    queues: BTreeSet<String>,
    routes: BTreeSet<String>,
    decl_keys: BTreeSet<String>,
    ref_keys: BTreeSet<String>,
    data_keys: BTreeSet<String>,
    io_keys: BTreeSet<String>,
    has_endpoint: bool,
    has_entity_table: bool,
}

impl FileCardRecord {
    fn inferred_layer(&self) -> Option<String> {
        if let Some(ref l) = self.layer
            && !l.is_empty()
        {
            return Some(l.clone());
        }
        if self.has_endpoint {
            return Some("controller".to_owned());
        }
        if self.has_entity_table {
            return Some("entity".to_owned());
        }
        if !self.queues.is_empty() {
            return Some("worker".to_owned());
        }
        if !self.writes.is_empty() || !self.reads.is_empty() {
            return Some("service".to_owned());
        }
        None
    }

    fn path_keys(&self) -> String {
        let mut tokens: BTreeSet<String> = BTreeSet::new();
        for seg in self.file_path.split(['/', '\\', '.', '-', '_']) {
            let t = seg.trim();
            if t.len() >= 2 {
                tokens.insert(t.to_owned());
            }
        }
        if let Some(ref p) = self.project
            && !p.is_empty()
        {
            tokens.insert(p.clone());
        }
        join_space(&tokens)
    }
}

/// Rebuilds `file_cards` and `file_keys_fts` from scratch for all `File` nodes in `conn`.
pub fn rebuild_all_file_cards(
    conn: &mut Connection,
    extended_keys: &FxHashMap<String, FileExtendedKeys>,
) -> Result<usize> {
    conn.execute("DROP TABLE IF EXISTS file_keys_fts", [])?;
    create_file_cards_schema(conn)?;
    let tx = conn.transaction()?;
    tx.execute("DELETE FROM file_cards", [])?;
    let count = build_and_insert_file_cards(&tx, None, extended_keys)?;
    tx.execute(
        "INSERT OR REPLACE INTO metadata (key, value) VALUES (?1, ?2)",
        params![META_FILE_CARDS_VERSION_KEY, META_FILE_CARDS_VERSION_VALUE],
    )?;
    tx.commit()?;
    Ok(count)
}

/// Incrementally updates `file_cards` and `file_keys_fts` inside an existing WAL transaction.
///
/// If `file_cards` has not yet been built (e.g. upgrading a pre-v2.6 v9 database), populates
/// all files once cleanly; otherwise updates only `dirty_paths` and removes `deleted_paths`.
pub fn refresh_file_cards_for_paths(
    tx: &Transaction<'_>,
    dirty_paths: &[String],
    deleted_paths: &[String],
    extended_keys: &FxHashMap<String, FileExtendedKeys>,
) -> Result<()> {
    create_file_cards_schema(tx)?;

    let existing_cards: i64 =
        tx.query_row("SELECT COUNT(*) FROM file_cards", [], |r| r.get(0))?;
    let total_files: i64 = tx.query_row(
        "SELECT COUNT(*) FROM nodes WHERE kind = ?1",
        params![NodeKind::File.id()],
        |r| r.get(0),
    )?;
    if existing_cards == 0 && total_files > 0 {
        tx.execute("DELETE FROM file_keys_fts", [])?;
        let _ = build_and_insert_file_cards(tx, None, extended_keys)?;
        tx.execute(
            "INSERT OR REPLACE INTO metadata (key, value) VALUES (?1, ?2)",
            params![META_FILE_CARDS_VERSION_KEY, META_FILE_CARDS_VERSION_VALUE],
        )?;
        return Ok(());
    }

    let mut remove_paths: FxHashSet<&str> = FxHashSet::default();
    for p in dirty_paths {
        remove_paths.insert(p.as_str());
    }
    for p in deleted_paths {
        remove_paths.insert(p.as_str());
    }
    if remove_paths.is_empty() {
        return Ok(());
    }

    {
        let mut stmt_find =
            tx.prepare_cached("SELECT file_nid FROM file_cards WHERE file_path = ?1")?;
        let mut stmt_del_fts =
            tx.prepare_cached("DELETE FROM file_keys_fts WHERE rowid = ?1")?;
        let mut stmt_del_card =
            tx.prepare_cached("DELETE FROM file_cards WHERE file_nid = ?1")?;
        for path in &remove_paths {
            if let Ok(nid) = stmt_find.query_row(params![*path], |r| r.get::<_, i64>(0)) {
                stmt_del_fts.execute(params![nid])?;
                stmt_del_card.execute(params![nid])?;
            }
        }
    }

    let deleted_set: FxHashSet<&str> = deleted_paths.iter().map(String::as_str).collect();
    let live_dirty: Vec<String> = dirty_paths
        .iter()
        .filter(|p| !deleted_set.contains(p.as_str()))
        .cloned()
        .collect();
    if !live_dirty.is_empty() {
        let _ = build_and_insert_file_cards(tx, Some(&live_dirty), extended_keys)?;
    }
    tx.execute(
        "INSERT OR REPLACE INTO metadata (key, value) VALUES (?1, ?2)",
        params![META_FILE_CARDS_VERSION_KEY, META_FILE_CARDS_VERSION_VALUE],
    )?;
    Ok(())
}

fn build_and_insert_file_cards(
    tx: &Transaction<'_>,
    only_paths: Option<&[String]>,
    extended_keys: &FxHashMap<String, FileExtendedKeys>,
) -> Result<usize> {
    // 1. Load project ownership (`(Project)-[:Contains]->(File)`), test-project flags, and domains.
    let mut proj_is_test: FxHashMap<i64, bool> = FxHashMap::default();
    let mut proj_name_by_nid: FxHashMap<i64, String> = FxHashMap::default();
    {
        let mut stmt = tx.prepare(
            "SELECT nid, name, coalesce(json_extract(properties, '$.is_test'), 0) \
             FROM nodes WHERE kind = ?1",
        )?;
        let rows = stmt.query_map(params![NodeKind::Project.id()], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, Option<String>>(1)?.unwrap_or_default(),
                sql_val_is_truthy(&r.get::<_, rusqlite::types::Value>(2)?),
            ))
        })?;
        for row in rows {
            let (nid, name, is_t) = row?;
            proj_name_by_nid.insert(nid, name);
            proj_is_test.insert(nid, is_t);
        }
    }

    let mut proj_domain: FxHashMap<String, String> = FxHashMap::default();
    {
        let mut stmt = tx.prepare(
            "SELECT p.name, d.name \
             FROM edges e \
             JOIN nodes p ON p.nid = e.from_id AND p.kind = ?1 \
             JOIN nodes d ON d.nid = e.to_id AND d.kind = ?2 \
             WHERE e.kind = ?3",
        )?;
        let rows = stmt.query_map(
            params![
                NodeKind::Project.id(),
                NodeKind::Domain.id(),
                RelationshipKind::BelongsToDomain.id()
            ],
            |r| {
                Ok((
                    r.get::<_, Option<String>>(0)?.unwrap_or_default(),
                    r.get::<_, Option<String>>(1)?.unwrap_or_default(),
                ))
            },
        )?;
        for row in rows {
            let (pname, dname) = row?;
            if !pname.is_empty() && !dname.is_empty() {
                proj_domain.entry(pname).or_insert(dname);
            }
        }
    }

    let mut file_owner_proj: FxHashMap<i64, (String, bool)> = FxHashMap::default();
    {
        let mut stmt = tx.prepare(
            "SELECT e.to_id, e.from_id \
             FROM edges e \
             JOIN nodes p ON p.nid = e.from_id AND p.kind = ?1 \
             WHERE e.kind = ?2",
        )?;
        let rows = stmt.query_map(
            params![NodeKind::Project.id(), RelationshipKind::Contains.id()],
            |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?)),
        )?;
        for row in rows {
            let (file_nid, proj_nid) = row?;
            if let Some(pname) = proj_name_by_nid.get(&proj_nid) {
                let is_t = proj_is_test.get(&proj_nid).copied().unwrap_or(false);
                file_owner_proj.insert(file_nid, (pname.clone(), is_t));
            }
        }
    }

    // Load optional `intents` metadata (`layer`, `domain`).
    let mut intents_by_path: FxHashMap<String, (Option<String>, Option<String>)> =
        FxHashMap::default();
    {
        if let Ok(mut stmt) = tx.prepare("SELECT file_path, layer, domain FROM intents")
            && let Ok(rows) = stmt.query_map([], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, Option<String>>(1)?,
                    r.get::<_, Option<String>>(2)?,
                ))
            })
        {
            for row in rows.flatten() {
                intents_by_path.insert(row.0, (row.1, row.2));
            }
        }
    }

    // 2. Collect target `File` nodes.
    let mut cards: FxHashMap<i64, FileCardRecord> = FxHashMap::default();
    let mut path_to_nid: FxHashMap<String, i64> = FxHashMap::default();

    let push_file_row = |nid: i64,
                         path_opt: Option<String>,
                         is_test_prop: bool,
                         is_gen_prop: bool,
                         proj_prop: Option<String>,
                         cards: &mut FxHashMap<i64, FileCardRecord>,
                         path_to_nid: &mut FxHashMap<String, i64>| {
        let Some(raw_path) = path_opt else {
            return;
        };
        if raw_path.is_empty() {
            return;
        }
        let (owner_proj, owner_is_test) = file_owner_proj
            .get(&nid)
            .cloned()
            .unwrap_or_else(|| (String::new(), false));
        let project = proj_prop
            .filter(|s| !s.is_empty())
            .or_else(|| (!owner_proj.is_empty()).then_some(owner_proj));
        let is_test = is_test_prop || owner_is_test;
        let is_generated = is_gen_prop;
        let (intent_layer, intent_domain) = intents_by_path
            .get(&raw_path)
            .cloned()
            .unwrap_or((None, None));
        let domain = intent_domain
            .filter(|s| !s.is_empty())
            .or_else(|| project.as_ref().and_then(|p| proj_domain.get(p).cloned()));

        path_to_nid.insert(raw_path.clone(), nid);
        cards.insert(
            nid,
            FileCardRecord {
                file_nid: nid,
                file_path: raw_path,
                project,
                is_test,
                is_generated,
                layer: intent_layer.filter(|s| !s.is_empty()),
                domain,
                writes: BTreeSet::new(),
                reads: BTreeSet::new(),
                queues: BTreeSet::new(),
                routes: BTreeSet::new(),
                decl_keys: BTreeSet::new(),
                ref_keys: BTreeSet::new(),
                data_keys: BTreeSet::new(),
                io_keys: BTreeSet::new(),
                has_endpoint: false,
                has_entity_table: false,
            },
        );
    };

    if let Some(paths) = only_paths {
        let mut stmt = tx.prepare(
            "SELECT nid, path, \
             coalesce(json_extract(properties, '$.is_test'), 0), \
             coalesce(json_extract(properties, '$.is_generated'), 0), \
             json_extract(properties, '$.project_name') \
             FROM nodes WHERE kind = ?1 AND path = ?2",
        )?;
        for p in paths {
            let rows = stmt.query_map(params![NodeKind::File.id(), p.as_str()], |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, Option<String>>(1)?,
                    sql_val_is_truthy(&r.get::<_, rusqlite::types::Value>(2)?),
                    sql_val_is_truthy(&r.get::<_, rusqlite::types::Value>(3)?),
                    r.get::<_, Option<String>>(4)?,
                ))
            })?;
            for row in rows {
                let (nid, path_opt, is_t, is_g, proj) = row?;
                push_file_row(nid, path_opt, is_t, is_g, proj, &mut cards, &mut path_to_nid);
            }
        }
    } else {
        let mut stmt = tx.prepare(
            "SELECT nid, path, \
             coalesce(json_extract(properties, '$.is_test'), 0), \
             coalesce(json_extract(properties, '$.is_generated'), 0), \
             json_extract(properties, '$.project_name') \
             FROM nodes WHERE kind = ?1 AND path IS NOT NULL",
        )?;
        let rows = stmt.query_map(params![NodeKind::File.id()], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, Option<String>>(1)?,
                sql_val_is_truthy(&r.get::<_, rusqlite::types::Value>(2)?),
                sql_val_is_truthy(&r.get::<_, rusqlite::types::Value>(3)?),
                r.get::<_, Option<String>>(4)?,
            ))
        })?;
        for row in rows {
            let (nid, path_opt, is_t, is_g, proj) = row?;
            push_file_row(nid, path_opt, is_t, is_g, proj, &mut cards, &mut path_to_nid);
        }
    }

    if cards.is_empty() {
        return Ok(0);
    }

    // 3. Collect declarations (`decl_keys`) & Endpoint routes (`io_keys`/`routes`).
    //    `compact_for_persistence` strips redundant `nodes.file_path` whenever a `DeclaredIn -> File`
    //    edge exists, so we resolve symbols via BOTH `(n)-[:DeclaredIn]->(file_nid)` AND `n.file_path`.
    let mut node_to_file_nid: FxHashMap<i64, i64> = FxHashMap::default();
    let record_decl_node_by_nid = |nid: i64,
                                   file_nid: i64,
                                   kind_id: i32,
                                   name: String,
                                   route_opt: Option<String>,
                                   cards: &mut FxHashMap<i64, FileCardRecord>,
                                   node_to_file_nid: &mut FxHashMap<i64, i64>| {
        let Some(card) = cards.get_mut(&file_nid) else {
            return;
        };
        node_to_file_nid.insert(nid, file_nid);
        let Some(kind) = NodeKind::from_id(kind_id) else {
            return;
        };
        match kind {
            NodeKind::Test => {
                card.is_test = true;
                push_symbol_tokens(&mut card.decl_keys, &name);
            }
            NodeKind::Endpoint => {
                card.has_endpoint = true;
                push_symbol_tokens(&mut card.decl_keys, &name);
                if let Some(route) = route_opt.filter(|r| !r.is_empty()) {
                    card.routes.insert(route.clone());
                    card.io_keys.insert(format!("route:{route}"));
                    card.io_keys.insert(route);
                }
            }
            NodeKind::Type
            | NodeKind::Function
            | NodeKind::Procedure
            | NodeKind::Table
            | NodeKind::Topic
            | NodeKind::Job
            | NodeKind::Policy => {
                push_symbol_tokens(&mut card.decl_keys, &name);
            }
            _ => {}
        }
    };

    if let Some(paths) = only_paths {
        // 3a. Direct `DeclaredIn -> file_nid` edges for dirty files.
        let file_nids: Vec<i64> = cards.keys().copied().collect();
        for chunk in file_nids.chunks(400) {
            let ph = (0..chunk.len())
                .map(|i| format!("?{}", i + 3))
                .collect::<Vec<_>>()
                .join(",");
            let sql = format!(
                "SELECT n.nid, e.to_id, n.kind, coalesce(n.name, ''), \
                 CASE WHEN n.kind = ?1 THEN json_extract(n.properties, '$.route') ELSE NULL END \
                 FROM edges e \
                 JOIN nodes n ON n.nid = e.from_id \
                 WHERE e.kind = ?2 AND e.to_id IN ({ph})"
            );
            let mut stmt = tx.prepare(&sql)?;
            let mut bind: Vec<i64> = Vec::with_capacity(chunk.len() + 2);
            bind.push(i64::from(NodeKind::Endpoint.id()));
            bind.push(i64::from(RelationshipKind::DeclaredIn.id()));
            bind.extend_from_slice(chunk);
            let rows = stmt.query_map(rusqlite::params_from_iter(bind.iter()), |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, i64>(1)?,
                    r.get::<_, i32>(2)?,
                    r.get::<_, String>(3)?,
                    r.get::<_, Option<String>>(4)?,
                ))
            })?;
            for row in rows {
                let (nid, fnid, kind_id, name, route_opt) = row?;
                record_decl_node_by_nid(
                    nid,
                    fnid,
                    kind_id,
                    name,
                    route_opt,
                    &mut cards,
                    &mut node_to_file_nid,
                );
            }
        }
        // 3b. Fallback for nodes storing explicit `file_path` without `DeclaredIn`.
        let mut stmt = tx.prepare(
            "SELECT nid, kind, coalesce(name, ''), file_path, \
             CASE WHEN kind = ?1 THEN json_extract(properties, '$.route') ELSE NULL END \
             FROM nodes WHERE file_path = ?2",
        )?;
        for p in paths {
            let rows = stmt.query_map(params![NodeKind::Endpoint.id(), p.as_str()], |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, i32>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, String>(3)?,
                    r.get::<_, Option<String>>(4)?,
                ))
            })?;
            for row in rows {
                let (nid, kind_id, name, fp, route_opt) = row?;
                if let Some(&fnid) = path_to_nid.get(&fp) {
                    record_decl_node_by_nid(
                        nid,
                        fnid,
                        kind_id,
                        name,
                        route_opt,
                        &mut cards,
                        &mut node_to_file_nid,
                    );
                }
            }
        }
    } else {
        // 3a. Single scan of all `DeclaredIn -> File` edges.
        {
            let mut stmt = tx.prepare(
                "SELECT n.nid, e.to_id, n.kind, coalesce(n.name, ''), \
                 CASE WHEN n.kind = ?1 THEN json_extract(n.properties, '$.route') ELSE NULL END \
                 FROM edges e \
                 JOIN nodes n ON n.nid = e.from_id \
                 WHERE e.kind = ?2",
            )?;
            let rows = stmt.query_map(
                params![NodeKind::Endpoint.id(), RelationshipKind::DeclaredIn.id()],
                |r| {
                    Ok((
                        r.get::<_, i64>(0)?,
                        r.get::<_, i64>(1)?,
                        r.get::<_, i32>(2)?,
                        r.get::<_, String>(3)?,
                        r.get::<_, Option<String>>(4)?,
                    ))
                },
            )?;
            for row in rows {
                let (nid, fnid, kind_id, name, route_opt) = row?;
                record_decl_node_by_nid(
                    nid,
                    fnid,
                    kind_id,
                    name,
                    route_opt,
                    &mut cards,
                    &mut node_to_file_nid,
                );
            }
        }
        // 3b. Fallback scan of nodes carrying non-null `file_path`.
        {
            let mut stmt = tx.prepare(
                "SELECT nid, kind, coalesce(name, ''), file_path, \
                 CASE WHEN kind = ?1 THEN json_extract(properties, '$.route') ELSE NULL END \
                 FROM nodes WHERE file_path IS NOT NULL",
            )?;
            let rows = stmt.query_map(params![NodeKind::Endpoint.id()], |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, i32>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, String>(3)?,
                    r.get::<_, Option<String>>(4)?,
                ))
            })?;
            for row in rows {
                let (nid, kind_id, name, fp, route_opt) = row?;
                if let Some(&fnid) = path_to_nid.get(&fp) {
                    record_decl_node_by_nid(
                        nid,
                        fnid,
                        kind_id,
                        name,
                        route_opt,
                        &mut cards,
                        &mut node_to_file_nid,
                    );
                }
            }
        }
    }
    // Also map `file_nid -> file_nid` so edges directly originating from a `File` node are captured.
    for &file_nid in cards.keys() {
        node_to_file_nid.insert(file_nid, file_nid);
    }

    // 4. Collect structural outbound edges (`ref_keys`, `data_keys`, `io_keys`) in one pass.
    //    Omits ubiquitous type-annotation edges (`UsesType`, `References`) to keep contentless
    //    trigram FTS compact (`<= +25 MB` on 2.5M LOC monorepos) without losing call/DI/data/queue recall.
    let edge_kinds_sql = ce_ontology::rel_kinds_in_sql(&[
        RelationshipKind::Calls,
        RelationshipKind::DependsOn,
        RelationshipKind::Implements,
        RelationshipKind::InheritsFrom,
        RelationshipKind::Inherits,
        RelationshipKind::Instantiates,
        RelationshipKind::Triggers,
        RelationshipKind::AnnotatedWith,
        RelationshipKind::Handles,
        RelationshipKind::HandlesCommand,
        RelationshipKind::HandlesQuery,
        RelationshipKind::HandlesEvent,
        RelationshipKind::WritesTo,
        RelationshipKind::ReadsFrom,
        RelationshipKind::PersistedIn,
        RelationshipKind::AccessesTable,
        RelationshipKind::PublishesTo,
        RelationshipKind::Publishes,
        RelationshipKind::Produces,
        RelationshipKind::SubscribesTo,
        RelationshipKind::Subscribes,
        RelationshipKind::Consumes,
    ]);

    let record_edge = |from_id: i64,
                       ekind_id: i32,
                       to_name: String,
                       to_kind_id: i32,
                       cards: &mut FxHashMap<i64, FileCardRecord>| {
        if to_name.is_empty() {
            return;
        }
        let Some(&file_nid) = node_to_file_nid.get(&from_id) else {
            return;
        };
        let Some(card) = cards.get_mut(&file_nid) else {
            return;
        };
        let Some(ekind) = RelationshipKind::from_id(ekind_id) else {
            return;
        };
        let to_kind = NodeKind::from_id(to_kind_id);
        match ekind {
            RelationshipKind::WritesTo => {
                if matches!(to_kind, Some(NodeKind::Table | NodeKind::DataSet)) {
                    card.writes.insert(to_name.clone());
                    card.data_keys.insert(format!("w:{to_name}"));
                    push_symbol_tokens(&mut card.data_keys, &to_name);
                } else {
                    push_symbol_tokens(&mut card.ref_keys, &to_name);
                }
            }
            RelationshipKind::PersistedIn => {
                if matches!(to_kind, Some(NodeKind::Table | NodeKind::DataSet)) {
                    card.has_entity_table = true;
                    card.data_keys.insert(format!("entity:{to_name}"));
                    push_symbol_tokens(&mut card.data_keys, &to_name);
                }
            }
            RelationshipKind::ReadsFrom | RelationshipKind::AccessesTable => {
                if matches!(to_kind, Some(NodeKind::Table | NodeKind::DataSet)) {
                    card.reads.insert(to_name.clone());
                    card.data_keys.insert(format!("r:{to_name}"));
                    push_symbol_tokens(&mut card.data_keys, &to_name);
                } else {
                    push_symbol_tokens(&mut card.ref_keys, &to_name);
                }
            }
            RelationshipKind::PublishesTo
            | RelationshipKind::Publishes
            | RelationshipKind::Produces => {
                card.queues.insert(format!("pub:{to_name}"));
                card.io_keys.insert(format!("pub:{to_name}"));
                push_symbol_tokens(&mut card.io_keys, &to_name);
            }
            RelationshipKind::SubscribesTo
            | RelationshipKind::Subscribes
            | RelationshipKind::Consumes => {
                card.queues.insert(format!("sub:{to_name}"));
                card.io_keys.insert(format!("sub:{to_name}"));
                push_symbol_tokens(&mut card.io_keys, &to_name);
            }
            _ => {
                push_symbol_tokens(&mut card.ref_keys, &to_name);
            }
        }
    };

    if only_paths.is_some() {
        // Incremental path: query outbound edges only for the dirty files' `from_id`s in chunks.
        let from_nids: Vec<i64> = node_to_file_nid.keys().copied().collect();
        for chunk in from_nids.chunks(400) {
            let placeholders = (0..chunk.len())
                .map(|i| format!("?{}", i + 1))
                .collect::<Vec<_>>()
                .join(",");
            let sql = format!(
                "SELECT e.from_id, e.kind, coalesce(t.name, ''), t.kind \
                 FROM edges e \
                 JOIN nodes t ON t.nid = e.to_id \
                 WHERE e.from_id IN ({placeholders}) AND e.kind IN ({edge_kinds_sql})"
            );
            let mut stmt = tx.prepare(&sql)?;
            let rows = stmt.query_map(rusqlite::params_from_iter(chunk.iter()), |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, i32>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, i32>(3)?,
                ))
            })?;
            for row in rows {
                let (fid, ek, tname, tk) = row?;
                record_edge(fid, ek, tname, tk, &mut cards);
            }
        }
    } else {
        // Full rebuild path: single sequential join over edges matching relevant edge kinds.
        let sql = format!(
            "SELECT e.from_id, e.kind, coalesce(t.name, ''), t.kind \
             FROM edges e \
             JOIN nodes t ON t.nid = e.to_id \
             WHERE e.kind IN ({edge_kinds_sql})"
        );
        let mut stmt = tx.prepare(&sql)?;
        let rows = stmt.query_map([], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, i32>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, i32>(3)?,
            ))
        })?;
        for row in rows {
            let (fid, ek, tname, tk) = row?;
            record_edge(fid, ek, tname, tk, &mut cards);
        }
    }

    // 5. Merge optional `--key-index extended` keys supplied by `ce-indexing`.
    if !extended_keys.is_empty() {
        for (path, ext) in extended_keys {
            if let Some(&file_nid) = path_to_nid.get(path)
                && let Some(card) = cards.get_mut(&file_nid)
            {
                for k in &ext.extra_ref_keys {
                    push_symbol_tokens(&mut card.ref_keys, k);
                }
                for k in &ext.extra_data_keys {
                    push_symbol_tokens(&mut card.data_keys, k);
                }
                for k in &ext.extra_io_keys {
                    push_symbol_tokens(&mut card.io_keys, k);
                }
            }
        }
    }

    // 6. Persist `file_cards` and `file_keys_fts` in deterministic `file_nid` order.
    let mut ordered: Vec<&FileCardRecord> = cards.values().collect();
    ordered.sort_by_key(|c| c.file_nid);

    let mut stmt_card = tx.prepare_cached(
        "INSERT OR REPLACE INTO file_cards \
         (file_nid, file_path, project, is_test, is_generated, layer, domain, \
          writes_csv, reads_csv, queues_csv, routes_csv) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
    )?;
    let mut stmt_fts = tx.prepare_cached(
        "INSERT INTO file_keys_fts (rowid, decl_keys, ref_keys, data_keys, io_keys, path_keys) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
    )?;

    for card in &ordered {
        let layer = card.inferred_layer();
        let writes_csv = join_csv(&card.writes);
        let reads_csv = join_csv(&card.reads);
        let queues_csv = join_csv(&card.queues);
        let routes_csv = join_csv(&card.routes);

        stmt_card.execute(params![
            card.file_nid,
            card.file_path.as_str(),
            card.project.as_deref(),
            i64::from(card.is_test),
            i64::from(card.is_generated),
            layer.as_deref(),
            card.domain.as_deref(),
            writes_csv.as_deref(),
            reads_csv.as_deref(),
            queues_csv.as_deref(),
            routes_csv.as_deref(),
        ])?;

        let decl_s = join_space(&card.decl_keys);
        let ref_s = join_space(&card.ref_keys);
        let data_s = join_space(&card.data_keys);
        let io_s = join_space(&card.io_keys);
        let path_s = card.path_keys();

        stmt_fts.execute(params![
            card.file_nid,
            decl_s.as_str(),
            ref_s.as_str(),
            data_s.as_str(),
            io_s.as_str(),
            path_s.as_str(),
        ])?;
    }

    Ok(ordered.len())
}

// ---------------------------------------------------------------------------
// Query parsing & execution (`GraphStore::graph_grep`)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TermChannel {
    Any,
    Decl,
    Ref,
    DataWrite,
    DataRead,
    QueuePub,
    QueueSub,
    QueueAny,
    Route,
    Path,
}

#[derive(Debug, Clone)]
struct QueryTerm {
    channel: TermChannel,
    value: String,
}

impl QueryTerm {
    fn fts_column_and_token(&self) -> (Option<&'static str>, String) {
        let clean = self.value.trim_matches('*');
        match self.channel {
            TermChannel::Any => (None, clean.to_owned()),
            TermChannel::Decl => (Some("decl_keys"), clean.to_owned()),
            TermChannel::Ref => (Some("ref_keys"), clean.to_owned()),
            // `data_keys` and `io_keys` index both prefixed tokens (`w:core.workspace`, `pub:webhookQueue`)
            // and `push_symbol_tokens` subtokens (`workspace`, `webhook`); matching the bare token in the
            // column + exact `card_matches_strict_term` post-filter is O(1) and handles schema/camelCase names.
            TermChannel::DataWrite | TermChannel::DataRead => (Some("data_keys"), clean.to_owned()),
            TermChannel::QueuePub | TermChannel::QueueSub | TermChannel::QueueAny => {
                (Some("io_keys"), clean.to_owned())
            }
            TermChannel::Route => (Some("io_keys"), clean.to_owned()),
            TermChannel::Path => (Some("path_keys"), clean.to_owned()),
        }
    }
}

fn morph_token_variants(tok: &str) -> Vec<String> {
    let mut out = vec![tok.to_owned()];
    let lower = tok.to_ascii_lowercase();
    let len = lower.len();
    if len >= 4 && lower.ends_with("ies") {
        let alt = format!("{}y", &tok[..tok.len() - 3]);
        if !out.iter().any(|x| x.eq_ignore_ascii_case(&alt)) {
            out.push(alt);
        }
    } else if len >= 3 && lower.ends_with('y') {
        let alt = format!("{}ies", &tok[..tok.len() - 1]);
        if !out.iter().any(|x| x.eq_ignore_ascii_case(&alt)) {
            out.push(alt);
        }
    } else if len >= 4 && lower.ends_with('s') && !lower.ends_with("ss") {
        let alt = tok[..tok.len() - 1].to_owned();
        if !out.iter().any(|x| x.eq_ignore_ascii_case(&alt)) {
            out.push(alt);
        }
    } else if len >= 3 {
        let alt = format!("{tok}s");
        if !out.iter().any(|x| x.eq_ignore_ascii_case(&alt)) {
            out.push(alt);
        }
    }
    out
}

fn build_fts_term_clause(
    col_opt: Option<&'static str>,
    raw_value: &str,
    fts_tok: &str,
    allow_prefix: bool,
) -> String {
    let explicit_wild = raw_value.trim().ends_with('*');
    if explicit_wild || allow_prefix {
        let escaped = fts_tok.replace('"', "\"\"");
        return match col_opt {
            Some(col) => format!("{col} : \"{escaped}\"*"),
            None => format!("\"{escaped}\"*"),
        };
    }
    // Exact O(1) B-tree posting-list lookup (+ singular/plural morphological variants).
    // Avoids SQLite FTS5 multi-cursor explosion when `"workspace"*` expands across 40k+ compound terms.
    let variants = morph_token_variants(fts_tok);
    let expr = if variants.len() == 1 {
        format!("\"{}\"", variants[0].replace('"', "\"\""))
    } else {
        let joined = variants
            .iter()
            .map(|v| format!("\"{}\"", v.replace('"', "\"\"")))
            .collect::<Vec<_>>()
            .join(" OR ");
        format!("({joined})")
    };
    match col_opt {
        Some(col) => format!("{col} : {expr}"),
        None => expr,
    }
}

fn escape_like_prefix(prefix: &str) -> String {
    let mut out = String::with_capacity(prefix.len() + 4);
    for ch in prefix.chars() {
        match ch {
            '\\' | '%' | '_' => {
                out.push('\\');
                out.push(ch);
            }
            c => out.push(c),
        }
    }
    out.push('%');
    out
}

struct ParsedQuery {
    branches: Vec<Vec<QueryTerm>>,
    looks_like_regex_or_prose: bool,
}

fn parse_graph_grep_query(raw: &str, default_kind: GraphGrepKind) -> ParsedQuery {
    let trimmed = raw.trim();
    let looks_like_regex_or_prose = detect_regex_or_prose(trimmed);
    let default_channel = match default_kind {
        GraphGrepKind::Any => TermChannel::Any,
        GraphGrepKind::Decl => TermChannel::Decl,
        GraphGrepKind::Ref => TermChannel::Ref,
        GraphGrepKind::DataWrite => TermChannel::DataWrite,
        GraphGrepKind::DataRead => TermChannel::DataRead,
        GraphGrepKind::Queue => TermChannel::QueueAny,
        GraphGrepKind::Route => TermChannel::Route,
    };

    let mut branches: Vec<Vec<QueryTerm>> = vec![Vec::new()];
    for raw_tok in trimmed.split_whitespace() {
        if raw_tok == "OR" || raw_tok == "|" || raw_tok == "||" {
            if !branches.last().is_none_or(Vec::is_empty) {
                branches.push(Vec::new());
            }
            continue;
        }
        if raw_tok == "AND" || raw_tok == "&&" {
            continue;
        }
        let cleaned = raw_tok.trim_matches(|c| c == '"' || c == '\'' || c == ',');
        if cleaned.is_empty() {
            continue;
        }
        let (channel, val) = if let Some(rest) = cleaned.strip_prefix("w:") {
            (TermChannel::DataWrite, rest)
        } else if let Some(rest) = cleaned.strip_prefix("r:") {
            (TermChannel::DataRead, rest)
        } else if let Some(rest) = cleaned.strip_prefix("pub:") {
            (TermChannel::QueuePub, rest)
        } else if let Some(rest) = cleaned.strip_prefix("sub:") {
            (TermChannel::QueueSub, rest)
        } else if let Some(rest) = cleaned.strip_prefix("route:") {
            (TermChannel::Route, rest)
        } else if let Some(rest) = cleaned.strip_prefix("decl:") {
            (TermChannel::Decl, rest)
        } else if let Some(rest) = cleaned.strip_prefix("ref:") {
            (TermChannel::Ref, rest)
        } else if let Some(rest) = cleaned.strip_prefix("path:") {
            (TermChannel::Path, rest)
        } else {
            (default_channel, cleaned)
        };
        let val = val.trim();
        if !val.is_empty()
            && let Some(cur) = branches.last_mut()
        {
            cur.push(QueryTerm {
                channel,
                value: val.to_owned(),
            });
        }
    }
    branches.retain(|b| !b.is_empty());
    ParsedQuery {
        branches,
        looks_like_regex_or_prose,
    }
}

fn detect_regex_or_prose(q: &str) -> bool {
    // Quoted multi-word phrase (e.g. `"Invalid workspace token"`)
    if (q.starts_with('"') && q.ends_with('"') && q.contains(' '))
        || (q.starts_with('\'') && q.ends_with('\'') && q.contains(' '))
    {
        return true;
    }
    // Common regex metacharacters that are never part of symbol/table/route keys
    q.contains(".*")
        || q.contains(".+")
        || q.contains("\\d")
        || q.contains("\\w")
        || q.contains("\\s")
        || q.contains("(?:")
        || q.contains('[')
        || q.starts_with('^')
        || q.ends_with('$')
}

#[derive(Debug, Clone)]
struct LoadedFileCard {
    file_nid: i64,
    file_path: String,
    project: Option<String>,
    is_test: bool,
    layer: Option<String>,
    domain: Option<String>,
    writes: Vec<String>,
    reads: Vec<String>,
    queues: Vec<String>,
    routes: Vec<String>,
}

/// Executes a key-only `graph_grep` query on a read-only SQLite connection.
pub(crate) fn execute_graph_grep(
    conn: &Connection,
    req: &GraphGrepRequest,
) -> Result<GraphGrepResponse> {
    let started = Instant::now();
    let limit = req.limit.clamp(1, 500);
    let key_index_mode = conn
        .query_row(
            "SELECT value FROM metadata WHERE key = 'key_index_mode' LIMIT 1",
            [],
            |r| r.get::<_, String>(0),
        )
        .unwrap_or_else(|_| "standard".to_owned());

    let parsed = parse_graph_grep_query(&req.query, req.kind);
    let mut note = if parsed.looks_like_regex_or_prose {
        Some("key-index only; for arbitrary string literals/comments use rg".to_owned())
    } else {
        None
    };

    let has_file_cards: bool = conn
        .query_row(
            "SELECT COUNT(*) FROM sqlite_master WHERE type='table' AND name='file_cards'",
            [],
            |r| r.get::<_, i64>(0),
        )
        .unwrap_or(0)
        > 0;

    if !has_file_cards {
        return Ok(GraphGrepResponse {
            query: req.query.clone(),
            view: req.view,
            scope: req.scope,
            key_index_mode,
            total_matches: 0,
            shown: 0,
            omitted: 0,
            exhaustive: false,
            elapsed_ms: started.elapsed().as_millis() as u64,
            note: Some(
                "file_cards index not yet built for this database; run `ce scan` to populate it."
                    .to_owned(),
            ),
            files: Vec::new(),
            symbols: Vec::new(),
        });
    }

    if parsed.branches.is_empty() {
        return Ok(GraphGrepResponse {
            query: req.query.clone(),
            view: req.view,
            scope: req.scope,
            key_index_mode,
            total_matches: 0,
            shown: 0,
            omitted: 0,
            exhaustive: true,
            elapsed_ms: started.elapsed().as_millis() as u64,
            note,
            files: Vec::new(),
            symbols: Vec::new(),
        });
    }

    let norm_prefix = req.path_prefix.as_deref().map(|p| {
        p.trim()
            .replace('\\', "/")
            .trim_start_matches("./")
            .to_ascii_lowercase()
    });

    // Evaluate each OR branch independently and union matching `file_nid`s.
    let mut matched_nids: FxHashSet<i64> = FxHashSet::default();
    let mut loaded_cache: FxHashMap<i64, LoadedFileCard> = FxHashMap::default();

    for branch in &parsed.branches {
        let branch_cards = evaluate_branch(conn, branch, req.scope, norm_prefix.as_deref())?;
        for card in branch_cards {
            matched_nids.insert(card.file_nid);
            loaded_cache.entry(card.file_nid).or_insert(card);
        }
    }

    let mut all_cards: Vec<LoadedFileCard> = matched_nids
        .into_iter()
        .filter_map(|nid| loaded_cache.remove(&nid))
        .collect();
    all_cards.sort_by(|a, b| a.file_path.cmp(&b.file_path));

    if all_cards.is_empty() && note.is_none() && key_index_mode == "standard" {
        // Gentle hint when zero hits in standard mode on an unprefixed query.
        if req.query.contains('"') || req.query.contains('\'') {
            note = Some("key-index only; for arbitrary string literals/comments use rg".to_owned());
        }
    }

    match req.view {
        GraphGrepView::Files => {
            let total_matches = all_cards.len();
            let shown_cards: Vec<LoadedFileCard> = all_cards.into_iter().take(limit).collect();
            let shown = shown_cards.len();
            let omitted = total_matches.saturating_sub(shown);
            let exhaustive = omitted == 0;

            let all_terms: Vec<&QueryTerm> =
                parsed.branches.iter().flat_map(|b| b.iter()).collect();
            let matched_keys_by_file =
                assemble_matched_keys_for_files(conn, &shown_cards, &all_terms)?;

            let files = shown_cards
                .into_iter()
                .map(|c| {
                    let mk = matched_keys_by_file
                        .get(&c.file_nid)
                        .cloned()
                        .unwrap_or_default();
                    GraphGrepFileHit {
                        file_nid: c.file_nid,
                        file_path: c.file_path,
                        project: c.project,
                        is_test: c.is_test,
                        layer: c.layer,
                        domain: c.domain,
                        writes: c.writes,
                        reads: c.reads,
                        queues: c.queues,
                        routes: c.routes,
                        matched_keys: mk,
                    }
                })
                .collect();

            Ok(GraphGrepResponse {
                query: req.query.clone(),
                view: req.view,
                scope: req.scope,
                key_index_mode,
                total_matches,
                shown,
                omitted,
                exhaustive,
                elapsed_ms: started.elapsed().as_millis() as u64,
                note,
                files,
                symbols: Vec::new(),
            })
        }
        GraphGrepView::Symbols => {
            let all_terms: Vec<&QueryTerm> =
                parsed.branches.iter().flat_map(|b| b.iter()).collect();
            let all_symbols = collect_symbol_hits(conn, &all_cards, &all_terms)?;
            let total_matches = all_symbols.len();
            let symbols: Vec<GraphGrepSymbolHit> = all_symbols.into_iter().take(limit).collect();
            let shown = symbols.len();
            let omitted = total_matches.saturating_sub(shown);
            let exhaustive = omitted == 0;

            Ok(GraphGrepResponse {
                query: req.query.clone(),
                view: req.view,
                scope: req.scope,
                key_index_mode,
                total_matches,
                shown,
                omitted,
                exhaustive,
                elapsed_ms: started.elapsed().as_millis() as u64,
                note,
                files: Vec::new(),
                symbols,
            })
        }
    }
}

fn evaluate_branch(
    conn: &Connection,
    terms: &[QueryTerm],
    scope: GraphGrepScope,
    norm_prefix: Option<&str>,
) -> Result<Vec<LoadedFileCard>> {
    let mut fts_specs: Vec<(Option<&'static str>, &str, String)> = Vec::new();
    let mut strict_card_terms: Vec<&QueryTerm> = Vec::new();

    // Fast path: when every term in the branch targets `file_cards` columns directly
    // (`w:`, `r:`, `pub:`, `sub:`, `route:`, `path:`), scanning `file_cards` takes < 10 ms
    // even on 2.5M LOC monorepos and handles singular/plural table names cleanly without FTS.
    let all_card_only = terms.iter().all(|t| {
        matches!(
            t.channel,
            TermChannel::DataWrite
                | TermChannel::DataRead
                | TermChannel::QueuePub
                | TermChannel::QueueSub
                | TermChannel::QueueAny
                | TermChannel::Route
                | TermChannel::Path
        )
    });

    for t in terms {
        if matches!(
            t.channel,
            TermChannel::DataWrite
                | TermChannel::DataRead
                | TermChannel::QueuePub
                | TermChannel::QueueSub
                | TermChannel::QueueAny
                | TermChannel::Route
                | TermChannel::Path
        ) {
            strict_card_terms.push(t);
            if all_card_only {
                continue;
            }
        }
        let (col_opt, fts_tok) = t.fts_column_and_token();
        if !fts_tok.is_empty() {
            fts_specs.push((col_opt, t.value.as_str(), fts_tok));
        }
    }

    let scope_sql = match scope {
        GraphGrepScope::Production => "fc.is_test = 0 AND fc.is_generated = 0",
        GraphGrepScope::Tests => "fc.is_test = 1",
        GraphGrepScope::All => "1 = 1",
    };

    let prefix_like = norm_prefix
        .filter(|p| !p.is_empty())
        .map(escape_like_prefix);

    let run_fts_query = |allow_prefix: bool| -> Result<Vec<LoadedFileCard>> {
        let fts_query = fts_specs
            .iter()
            .map(|(col, raw, tok)| build_fts_term_clause(*col, raw, tok, allow_prefix))
            .collect::<Vec<_>>()
            .join(" AND ");
        if let Some(ref like_pat) = prefix_like {
            let sql = format!(
                "WITH hits AS (SELECT rowid AS nid FROM file_keys_fts WHERE file_keys_fts MATCH ?1) \
                 SELECT fc.file_nid, fc.file_path, fc.project, fc.is_test, fc.is_generated, \
                 fc.layer, fc.domain, fc.writes_csv, fc.reads_csv, fc.queues_csv, fc.routes_csv \
                 FROM hits \
                 JOIN file_cards fc ON fc.file_nid = hits.nid \
                 WHERE {scope_sql} AND lower(fc.file_path) LIKE ?2 ESCAPE '\\'"
            );
            let mut stmt = conn.prepare(&sql)?;
            let rows = stmt.query_map(params![fts_query, like_pat], map_loaded_file_card)?;
            Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
        } else {
            let sql = format!(
                "WITH hits AS (SELECT rowid AS nid FROM file_keys_fts WHERE file_keys_fts MATCH ?1) \
                 SELECT fc.file_nid, fc.file_path, fc.project, fc.is_test, fc.is_generated, \
                 fc.layer, fc.domain, fc.writes_csv, fc.reads_csv, fc.queues_csv, fc.routes_csv \
                 FROM hits \
                 JOIN file_cards fc ON fc.file_nid = hits.nid \
                 WHERE {scope_sql}"
            );
            let mut stmt = conn.prepare(&sql)?;
            let rows = stmt.query_map(params![fts_query], map_loaded_file_card)?;
            Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
        }
    };

    let mut candidates: Vec<LoadedFileCard> = if !fts_specs.is_empty() {
        let mut exact = run_fts_query(false)?;
        // Bounded zero-hit prefix fallback: ONLY if exact+morphological lookup matched 0 files
        // and every token is >= 4 chars (partial stems like `worksp`), never on high-frequency words.
        let any_explicit_wild = fts_specs.iter().any(|(_, raw, _)| raw.trim().ends_with('*'));
        let safe_for_prefix_fallback = !any_explicit_wild
            && fts_specs.iter().all(|(_, _, tok)| tok.chars().count() >= 4);
        if exact.is_empty() && safe_for_prefix_fallback {
            exact = run_fts_query(true)?;
        }
        exact
    } else {
        // Direct `file_cards` scan with narrow SQL pre-filter on non-null CSV columns & pathPrefix.
        let mut extra_where = String::new();
        for t in &strict_card_terms {
            match t.channel {
                TermChannel::DataWrite => extra_where.push_str(" AND fc.writes_csv IS NOT NULL"),
                TermChannel::DataRead => extra_where.push_str(" AND fc.reads_csv IS NOT NULL"),
                TermChannel::QueuePub | TermChannel::QueueSub | TermChannel::QueueAny => {
                    extra_where.push_str(" AND fc.queues_csv IS NOT NULL")
                }
                TermChannel::Route => extra_where.push_str(" AND fc.routes_csv IS NOT NULL"),
                _ => {}
            }
        }
        if let Some(ref like_pat) = prefix_like {
            let sql = format!(
                "SELECT fc.file_nid, fc.file_path, fc.project, fc.is_test, fc.is_generated, \
                 fc.layer, fc.domain, fc.writes_csv, fc.reads_csv, fc.queues_csv, fc.routes_csv \
                 FROM file_cards fc WHERE {scope_sql}{extra_where} AND lower(fc.file_path) LIKE ?1 ESCAPE '\\'"
            );
            let mut stmt = conn.prepare(&sql)?;
            let rows = stmt.query_map(params![like_pat], map_loaded_file_card)?;
            rows.collect::<rusqlite::Result<Vec<_>>>()?
        } else {
            let sql = format!(
                "SELECT fc.file_nid, fc.file_path, fc.project, fc.is_test, fc.is_generated, \
                 fc.layer, fc.domain, fc.writes_csv, fc.reads_csv, fc.queues_csv, fc.routes_csv \
                 FROM file_cards fc WHERE {scope_sql}{extra_where}"
            );
            let mut stmt = conn.prepare(&sql)?;
            let rows = stmt.query_map([], map_loaded_file_card)?;
            rows.collect::<rusqlite::Result<Vec<_>>>()?
        }
    };

    if !strict_card_terms.is_empty() {
        candidates.retain(|c| strict_card_terms.iter().all(|t| card_matches_strict_term(c, t)));
    }

    Ok(candidates)
}

fn map_loaded_file_card(r: &rusqlite::Row<'_>) -> rusqlite::Result<LoadedFileCard> {
    Ok(LoadedFileCard {
        file_nid: r.get(0)?,
        file_path: r.get(1)?,
        project: r.get(2)?,
        is_test: r.get::<_, i64>(3)? != 0,
        layer: r.get(5)?,
        domain: r.get(6)?,
        writes: split_csv(r.get::<_, Option<String>>(7)?),
        reads: split_csv(r.get::<_, Option<String>>(8)?),
        queues: split_csv(r.get::<_, Option<String>>(9)?),
        routes: split_csv(r.get::<_, Option<String>>(10)?),
    })
}

fn matches_table_target(candidate: &str, raw_needle: &str) -> bool {
    let trimmed = raw_needle.trim();
    if trimmed.contains('*') {
        let sub = trimmed.trim_matches('*').to_ascii_lowercase();
        return sub.is_empty() || candidate.to_ascii_lowercase().contains(&sub);
    }
    let needle = trimmed.trim_matches('"').to_ascii_lowercase();
    let cand_low = candidate.trim().trim_matches('"').to_ascii_lowercase();
    let cand_tail = cand_low
        .rsplit_once('.')
        .map(|(_, t)| t.trim_matches('"'))
        .unwrap_or(cand_low.as_str());
    if cand_tail == needle {
        return true;
    }
    // Match canonical SQL/ORM singular <-> plural table names (`asset` <-> `assets`, `entity` <-> `entities`)
    // without matching compound tables like `asset_exif` or `workspace_member`.
    if cand_tail.len() == needle.len() + 1 && cand_tail.starts_with(&needle) && cand_tail.ends_with('s') {
        return true;
    }
    if needle.len() == cand_tail.len() + 1 && needle.starts_with(cand_tail) && needle.ends_with('s') {
        return true;
    }
    if let Some(stem) = needle.strip_suffix('y')
        && cand_tail.len() == stem.len() + 3
        && cand_tail.starts_with(stem)
        && cand_tail.ends_with("ies")
    {
        return true;
    }
    if let Some(stem) = cand_tail.strip_suffix('y')
        && needle.len() == stem.len() + 3
        && needle.starts_with(stem)
        && needle.ends_with("ies")
    {
        return true;
    }
    false
}

fn card_matches_strict_term(card: &LoadedFileCard, term: &QueryTerm) -> bool {
    let needle = term.value.trim().trim_matches('*').to_ascii_lowercase();
    match term.channel {
        TermChannel::DataWrite => card
            .writes
            .iter()
            .any(|w| matches_table_target(w, &term.value)),
        TermChannel::DataRead => card
            .reads
            .iter()
            .any(|r| matches_table_target(r, &term.value)),
        TermChannel::QueuePub => card.queues.iter().any(|q| {
            q.strip_prefix("pub:")
                .is_some_and(|rest| rest.to_ascii_lowercase().contains(&needle))
        }),
        TermChannel::QueueSub => card.queues.iter().any(|q| {
            q.strip_prefix("sub:")
                .is_some_and(|rest| rest.to_ascii_lowercase().contains(&needle))
        }),
        TermChannel::QueueAny => card
            .queues
            .iter()
            .any(|q| q.to_ascii_lowercase().contains(&needle)),
        TermChannel::Route => card
            .routes
            .iter()
            .any(|rt| rt.to_ascii_lowercase().contains(&needle)),
        TermChannel::Path => {
            card.file_path.to_ascii_lowercase().contains(&needle)
                || card
                    .project
                    .as_deref()
                    .is_some_and(|p| p.to_ascii_lowercase().contains(&needle))
        }
        _ => true,
    }
}

fn load_file_decl_names(
    conn: &Connection,
    cards: &[&LoadedFileCard],
) -> Result<FxHashMap<String, Vec<String>>> {
    let mut out: FxHashMap<String, Vec<String>> = FxHashMap::default();
    let nid_to_path: FxHashMap<i64, &str> = cards
        .iter()
        .map(|c| (c.file_nid, c.file_path.as_str()))
        .collect();
    let sym_kinds_sql = ce_ontology::node_kinds_in_sql(&[
        NodeKind::Type,
        NodeKind::Function,
        NodeKind::Endpoint,
        NodeKind::Table,
        NodeKind::Topic,
        NodeKind::Procedure,
        NodeKind::Job,
        NodeKind::Policy,
    ]);
    for chunk in cards.chunks(400) {
        // 1. Fast indexed lookup via `DeclaredIn -> file_nid` (`idx_edges_to_kind_from`, <1ms).
        let ph_nids = (0..chunk.len())
            .map(|i| format!("?{}", i + 2))
            .collect::<Vec<_>>()
            .join(",");
        let sql_edges = format!(
            "SELECT e.to_id, n.name \
             FROM edges e \
             JOIN nodes n ON n.nid = e.from_id \
             WHERE e.kind = ?1 AND e.to_id IN ({ph_nids}) AND n.name IS NOT NULL AND n.name != ''"
        );
        let mut stmt_e = conn.prepare(&sql_edges)?;
        let mut bind: Vec<i64> = Vec::with_capacity(chunk.len() + 1);
        bind.push(i64::from(RelationshipKind::DeclaredIn.id()));
        bind.extend(chunk.iter().map(|c| c.file_nid));
        let rows_e = stmt_e.query_map(rusqlite::params_from_iter(bind.iter()), |r| {
            Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?))
        })?;
        for row in rows_e {
            let (fnid, name) = row?;
            if let Some(&fp) = nid_to_path.get(&fnid) {
                out.entry(fp.to_owned()).or_default().push(name);
            }
        }

        // 2. Indexed fallback ONLY for files with zero `DeclaredIn` hits (synthetic test DBs),
        //    always constrained by `kind IN (...)` so SQLite uses `idx_nodes_kind_file_path`.
        let missing: Vec<&str> = chunk
            .iter()
            .filter(|c| !out.contains_key(&c.file_path))
            .map(|c| c.file_path.as_str())
            .collect();
        if !missing.is_empty() {
            let ph = (0..missing.len())
                .map(|i| format!("?{}", i + 1))
                .collect::<Vec<_>>()
                .join(",");
            let sql = format!(
                "SELECT file_path, coalesce(name, '') FROM nodes \
                 WHERE kind IN ({sym_kinds_sql}) AND file_path IS NOT NULL AND file_path IN ({ph})"
            );
            let mut stmt = conn.prepare(&sql)?;
            let rows = stmt.query_map(rusqlite::params_from_iter(missing.iter()), |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
            })?;
            for row in rows {
                let (fp, name) = row?;
                if !name.is_empty() {
                    out.entry(fp).or_default().push(name);
                }
            }
        }
    }
    Ok(out)
}

fn load_file_ref_names(
    conn: &Connection,
    cards: &[&LoadedFileCard],
) -> Result<FxHashMap<String, Vec<String>>> {
    let mut out: FxHashMap<String, Vec<String>> = FxHashMap::default();
    let nid_to_path: FxHashMap<i64, &str> = cards
        .iter()
        .map(|c| (c.file_nid, c.file_path.as_str()))
        .collect();
    let ref_kinds_sql = ce_ontology::rel_kinds_in_sql(&[
        RelationshipKind::Calls,
        RelationshipKind::DependsOn,
        RelationshipKind::Implements,
        RelationshipKind::InheritsFrom,
        RelationshipKind::Instantiates,
        RelationshipKind::Triggers,
        RelationshipKind::AnnotatedWith,
        RelationshipKind::Handles,
    ]);
    let sym_kinds_sql = ce_ontology::node_kinds_in_sql(&[
        NodeKind::Type,
        NodeKind::Function,
        NodeKind::Endpoint,
        NodeKind::Procedure,
        NodeKind::Job,
    ]);
    for chunk in cards.chunks(400) {
        // 1. Fast indexed lookup via `DeclaredIn -> file_nid` (`idx_edges_to_kind_from`, <1ms).
        //    `CROSS JOIN` forces SQLite to drive from `d` (<= 100 file_nids) instead of scanning
        //    all `Calls`/`DependsOn` edges first (~4,000ms -> <2ms on 2.5M LOC repos).
        let ph_nids = (0..chunk.len())
            .map(|i| format!("?{}", i + 2))
            .collect::<Vec<_>>()
            .join(",");
        let sql_edges = format!(
            "SELECT d.to_id, coalesce(t.name, '') \
             FROM edges d \
             CROSS JOIN edges e ON e.from_id = d.from_id AND e.kind IN ({ref_kinds_sql}) \
             CROSS JOIN nodes t ON t.nid = e.to_id \
             WHERE d.kind = ?1 AND d.to_id IN ({ph_nids})"
        );
        let mut stmt_e = conn.prepare(&sql_edges)?;
        let mut bind: Vec<i64> = Vec::with_capacity(chunk.len() + 1);
        bind.push(i64::from(RelationshipKind::DeclaredIn.id()));
        bind.extend(chunk.iter().map(|c| c.file_nid));
        let rows_e = stmt_e.query_map(rusqlite::params_from_iter(bind.iter()), |r| {
            Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?))
        })?;
        for row in rows_e {
            let (fnid, name) = row?;
            if !name.is_empty()
                && let Some(&fp) = nid_to_path.get(&fnid)
            {
                out.entry(fp.to_owned()).or_default().push(name);
            }
        }

        // 2. Indexed fallback ONLY for files with zero `DeclaredIn` hits (synthetic test DBs).
        let missing: Vec<&str> = chunk
            .iter()
            .filter(|c| !out.contains_key(&c.file_path))
            .map(|c| c.file_path.as_str())
            .collect();
        if !missing.is_empty() {
            let ph = (0..missing.len())
                .map(|i| format!("?{}", i + 1))
                .collect::<Vec<_>>()
                .join(",");
            let sql = format!(
                "SELECT f.file_path, coalesce(t.name, '') \
                 FROM nodes f \
                 CROSS JOIN edges e ON e.from_id = f.nid AND e.kind IN ({ref_kinds_sql}) \
                 CROSS JOIN nodes t ON t.nid = e.to_id \
                 WHERE f.kind IN ({sym_kinds_sql}) AND f.file_path IS NOT NULL AND f.file_path IN ({ph})"
            );
            let mut stmt = conn.prepare(&sql)?;
            let rows = stmt.query_map(rusqlite::params_from_iter(missing.iter()), |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
            })?;
            for row in rows {
                let (fp, name) = row?;
                if !name.is_empty() {
                    out.entry(fp).or_default().push(name);
                }
            }
        }
    }
    Ok(out)
}

/// Assembles concise `MATCHED_KEYS` (up to 6 per file) ONLY for the `shown <= limit` returned files.
fn assemble_matched_keys_for_files(
    conn: &Connection,
    shown_cards: &[LoadedFileCard],
    terms: &[&QueryTerm],
) -> Result<FxHashMap<i64, Vec<String>>> {
    let mut out: FxHashMap<i64, Vec<String>> = FxHashMap::default();
    if shown_cards.is_empty() {
        return Ok(out);
    }

    let card_refs: Vec<&LoadedFileCard> = shown_cards.iter().collect();
    let needs_decls = terms
        .iter()
        .any(|t| matches!(t.channel, TermChannel::Any | TermChannel::Decl));
    let needs_refs = terms
        .iter()
        .any(|t| matches!(t.channel, TermChannel::Any | TermChannel::Ref));
    let decl_by_file = if needs_decls {
        load_file_decl_names(conn, &card_refs)?
    } else {
        FxHashMap::default()
    };
    let ref_by_file = if needs_refs {
        load_file_ref_names(conn, &card_refs)?
    } else {
        FxHashMap::default()
    };

    for card in shown_cards {
        let mut keys: Vec<String> = Vec::new();
        let mut push_uniq = |k: String| {
            if keys.len() < 6 && !keys.iter().any(|x| x.eq_ignore_ascii_case(&k)) {
                keys.push(k);
            }
        };

        for term in terms {
            let needle = term.value.trim().trim_matches('*').to_ascii_lowercase();
            match term.channel {
                TermChannel::DataWrite => {
                    for w in &card.writes {
                        if matches_table_target(w, &term.value) {
                            push_uniq(format!("w:{w}"));
                        }
                    }
                }
                TermChannel::DataRead => {
                    for r in &card.reads {
                        if matches_table_target(r, &term.value) {
                            push_uniq(format!("r:{r}"));
                        }
                    }
                }
                TermChannel::QueuePub => {
                    for q in &card.queues {
                        if q.starts_with("pub:") && q.to_ascii_lowercase().contains(&needle) {
                            push_uniq(q.clone());
                        }
                    }
                }
                TermChannel::QueueSub => {
                    for q in &card.queues {
                        if q.starts_with("sub:") && q.to_ascii_lowercase().contains(&needle) {
                            push_uniq(q.clone());
                        }
                    }
                }
                TermChannel::QueueAny => {
                    for q in &card.queues {
                        if q.to_ascii_lowercase().contains(&needle) {
                            push_uniq(q.clone());
                        }
                    }
                }
                TermChannel::Route => {
                    for rt in &card.routes {
                        if rt.to_ascii_lowercase().contains(&needle) {
                            push_uniq(format!("route:{rt}"));
                        }
                    }
                }
                TermChannel::Decl => {
                    if let Some(decls) = decl_by_file.get(&card.file_path) {
                        for d in decls {
                            if d.to_ascii_lowercase().contains(&needle) {
                                push_uniq(format!("decl:{d}"));
                            }
                        }
                    }
                }
                TermChannel::Ref => {
                    if let Some(refs) = ref_by_file.get(&card.file_path) {
                        for rf in refs {
                            if rf.to_ascii_lowercase().contains(&needle) {
                                push_uniq(format!("ref:{rf}"));
                            }
                        }
                    }
                }
                TermChannel::Path => {
                    push_uniq(format!("path:{}", card.file_path));
                }
                TermChannel::Any => {
                    for w in &card.writes {
                        if w.to_ascii_lowercase().contains(&needle) {
                            push_uniq(format!("w:{w}"));
                        }
                    }
                    for r in &card.reads {
                        if r.to_ascii_lowercase().contains(&needle) {
                            push_uniq(format!("r:{r}"));
                        }
                    }
                    for q in &card.queues {
                        if q.to_ascii_lowercase().contains(&needle) {
                            push_uniq(q.clone());
                        }
                    }
                    for rt in &card.routes {
                        if rt.to_ascii_lowercase().contains(&needle) {
                            push_uniq(format!("route:{rt}"));
                        }
                    }
                    if let Some(decls) = decl_by_file.get(&card.file_path) {
                        for d in decls {
                            if d.to_ascii_lowercase().contains(&needle) {
                                push_uniq(format!("decl:{d}"));
                            }
                        }
                    }
                    if let Some(refs) = ref_by_file.get(&card.file_path) {
                        for rf in refs {
                            if rf.to_ascii_lowercase().contains(&needle) {
                                push_uniq(format!("ref:{rf}"));
                            }
                        }
                    }
                }
            }
        }

        // If the match came from an extended key (e.g. CallLiteral/unresolved call not persisted as edge),
        // fall back cleanly to the file's primary write/queue/declaration key so MATCHED_KEYS is never empty.
        drop(push_uniq);
        if keys.is_empty() {
            if let Some(w) = card.writes.first() {
                keys.push(format!("w:{w}"));
            } else if let Some(q) = card.queues.first() {
                keys.push(q.clone());
            } else if let Some(d) = decl_by_file.get(&card.file_path).and_then(|v| v.first()) {
                keys.push(format!("decl:{d}"));
            } else {
                keys.push(format!(
                    "key:{}",
                    terms.first().map(|t| t.value.as_str()).unwrap_or("")
                ));
            }
        }

        out.insert(card.file_nid, keys);
    }
    Ok(out)
}

fn collect_symbol_hits(
    conn: &Connection,
    cards: &[LoadedFileCard],
    terms: &[&QueryTerm],
) -> Result<Vec<GraphGrepSymbolHit>> {
    if cards.is_empty() {
        return Ok(Vec::new());
    }
    let card_by_path: FxHashMap<&str, &LoadedFileCard> =
        cards.iter().map(|c| (c.file_path.as_str(), c)).collect();
    let sym_kinds_sql = ce_ontology::node_kinds_in_sql(&[
        NodeKind::Type,
        NodeKind::Function,
        NodeKind::Member,
        NodeKind::Endpoint,
        NodeKind::Table,
        NodeKind::Topic,
        NodeKind::Procedure,
        NodeKind::Job,
    ]);
    let name_terms: Vec<String> = terms
        .iter()
        .filter(|t| matches!(t.channel, TermChannel::Any | TermChannel::Decl))
        .map(|t| t.value.to_ascii_lowercase())
        .collect();

    let mut hits: Vec<GraphGrepSymbolHit> = Vec::new();
    let mut seen_sym_nids: FxHashSet<i64> = FxHashSet::default();
    let nid_to_path: FxHashMap<i64, &str> = cards
        .iter()
        .map(|c| (c.file_nid, c.file_path.as_str()))
        .collect();
    for chunk in cards.chunks(400) {
        let mut file_hits: FxHashMap<String, Vec<GraphGrepSymbolHit>> = FxHashMap::default();

        // 1. Symbols linked via `DeclaredIn -> file_nid` (compacted v2 DBs).
        let ph_nids = (0..chunk.len())
            .map(|i| format!("?{}", i + 2))
            .collect::<Vec<_>>()
            .join(",");
        let sql_edges = format!(
            "SELECT n.nid, e.to_id, n.name, n.kind, \
             coalesce(json_extract(n.properties, '$.start_line'), json_extract(n.properties, '$.line'), 0) \
             FROM edges e \
             JOIN nodes n ON n.nid = e.from_id \
             WHERE e.kind = ?1 AND e.to_id IN ({ph_nids}) AND n.kind IN ({sym_kinds_sql}) \
             AND n.name IS NOT NULL AND n.name != ''"
        );
        let mut stmt_e = conn.prepare(&sql_edges)?;
        let mut bind: Vec<i64> = Vec::with_capacity(chunk.len() + 1);
        bind.push(i64::from(RelationshipKind::DeclaredIn.id()));
        bind.extend(chunk.iter().map(|c| c.file_nid));
        let rows_e = stmt_e.query_map(rusqlite::params_from_iter(bind.iter()), |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, i64>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, i32>(3)?,
                sql_val_to_u32(&r.get::<_, rusqlite::types::Value>(4)?),
            ))
        })?;
        for row in rows_e {
            let (snid, fnid, sym_name, kind_id, line) = row?;
            if !seen_sym_nids.insert(snid) {
                continue;
            }
            let Some(&fp) = nid_to_path.get(&fnid) else {
                continue;
            };
            let Some(card) = card_by_path.get(fp) else {
                continue;
            };
            let sym_kind = NodeKind::from_id(kind_id)
                .map(|k| k.label().to_owned())
                .unwrap_or_else(|| "Symbol".to_owned());
            let low = sym_name.to_ascii_lowercase();
            let direct_match = name_terms.is_empty() || name_terms.iter().any(|n| low.contains(n));
            if direct_match {
                file_hits
                    .entry(fp.to_owned())
                    .or_default()
                    .push(GraphGrepSymbolHit {
                        file_path: fp.to_owned(),
                        line,
                        symbol_name: sym_name,
                        symbol_kind: sym_kind,
                        project: card.project.clone(),
                        layer: card.layer.clone(),
                        writes: card.writes.clone(),
                        queues: card.queues.clone(),
                        matched_keys: Vec::new(),
                    });
            }
        }

        // 2. Fallback ONLY for files with zero `DeclaredIn` symbol hits (synthetic test DBs).
        let missing_sym_files: Vec<&str> = chunk
            .iter()
            .filter(|c| !file_hits.contains_key(&c.file_path))
            .map(|c| c.file_path.as_str())
            .collect();
        if !missing_sym_files.is_empty() {
            let ph = (0..missing_sym_files.len())
                .map(|i| format!("?{}", i + 1))
                .collect::<Vec<_>>()
                .join(",");
            let sql = format!(
                "SELECT nid, file_path, name, kind, \
                 coalesce(json_extract(properties, '$.start_line'), json_extract(properties, '$.line'), 0) \
                 FROM nodes \
                 WHERE kind IN ({sym_kinds_sql}) AND file_path IN ({ph}) AND name IS NOT NULL AND name != ''"
            );
            let mut stmt = conn.prepare(&sql)?;
            let rows = stmt.query_map(rusqlite::params_from_iter(missing_sym_files.iter()), |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, i32>(3)?,
                    sql_val_to_u32(&r.get::<_, rusqlite::types::Value>(4)?),
                ))
            })?;
            for row in rows {
                let (snid, fp, sym_name, kind_id, line) = row?;
                if !seen_sym_nids.insert(snid) {
                    continue;
                }
                let Some(card) = card_by_path.get(fp.as_str()) else {
                    continue;
                };
                let sym_kind = NodeKind::from_id(kind_id)
                    .map(|k| k.label().to_owned())
                    .unwrap_or_else(|| "Symbol".to_owned());
                let low = sym_name.to_ascii_lowercase();
                let direct_match = name_terms.is_empty() || name_terms.iter().any(|n| low.contains(n));
                if direct_match {
                    file_hits
                        .entry(fp.clone())
                        .or_default()
                        .push(GraphGrepSymbolHit {
                            file_path: fp,
                            line,
                            symbol_name: sym_name,
                            symbol_kind: sym_kind,
                            project: card.project.clone(),
                            layer: card.layer.clone(),
                            writes: card.writes.clone(),
                            queues: card.queues.clone(),
                            matched_keys: Vec::new(),
                        });
                }
            }
        }
        for c in chunk {
            if let Some(mut v) = file_hits.remove(&c.file_path) {
                v.sort_by(|a, b| a.line.cmp(&b.line).then_with(|| a.symbol_name.cmp(&b.symbol_name)));
                hits.extend(v);
            }
        }
    }
    Ok(hits)
}

fn sql_val_is_truthy(v: &rusqlite::types::Value) -> bool {
    match v {
        rusqlite::types::Value::Integer(n) => *n != 0,
        rusqlite::types::Value::Real(f) => *f != 0.0,
        rusqlite::types::Value::Text(s) => {
            let t = s.trim();
            t.eq_ignore_ascii_case("true") || t == "1"
        }
        _ => false,
    }
}

fn sql_val_to_u32(v: &rusqlite::types::Value) -> u32 {
    match v {
        rusqlite::types::Value::Integer(n) => (*n).max(0) as u32,
        rusqlite::types::Value::Real(f) => (*f).max(0.0) as u32,
        rusqlite::types::Value::Text(s) => s.trim().parse::<u32>().unwrap_or(0),
        _ => 0,
    }
}

fn push_symbol_tokens(set: &mut BTreeSet<String>, raw: &str) {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.len() > 160 {
        return;
    }
    set.insert(trimmed.to_owned());
    // Insert trailing short identifier for dotted/qualified names (`Foo.bar` -> `bar`).
    if let Some((_, tail)) = trimmed.rsplit_once(['.', ':', '/']) {
        let t = tail.trim();
        if t.len() >= 2 && t != trimmed {
            set.insert(t.to_owned());
        }
    }
    // Insert CamelCase / snake_case / kebab-case subtokens (`FileDelete` -> `File`, `Delete`,
    // `webhookQueue` -> `webhook`, `Queue`) so `unicode61` FTS5 answers subtoken searches in <2ms.
    let mut start = 0usize;
    let bytes = trimmed.as_bytes();
    for i in 1..bytes.len() {
        let prev = bytes[i - 1];
        let cur = bytes[i];
        let is_sep = matches!(cur, b'_' | b'-' | b'.' | b':' | b'/');
        let is_camel = prev.is_ascii_lowercase() && cur.is_ascii_uppercase();
        if is_sep || is_camel {
            let part = trimmed[start..i].trim_matches(|c: char| !c.is_ascii_alphanumeric());
            if part.len() >= 3 && part != trimmed {
                set.insert(part.to_owned());
            }
            start = if is_sep { i + 1 } else { i };
        }
    }
    if start > 0 && start < trimmed.len() {
        let part = trimmed[start..].trim_matches(|c: char| !c.is_ascii_alphanumeric());
        if part.len() >= 3 && part != trimmed {
            set.insert(part.to_owned());
        }
    }
}

fn join_csv(set: &BTreeSet<String>) -> Option<String> {
    if set.is_empty() {
        None
    } else {
        Some(set.iter().cloned().collect::<Vec<_>>().join(","))
    }
}

fn join_space(set: &BTreeSet<String>) -> String {
    set.iter().cloned().collect::<Vec<_>>().join(" ")
}

fn split_csv(raw: Option<String>) -> Vec<String> {
    match raw {
        Some(s) if !s.is_empty() => s
            .split(',')
            .map(str::trim)
            .filter(|v| !v.is_empty())
            .map(ToOwned::to_owned)
            .collect(),
        _ => Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        DeltaEdge, DeltaNode, GraphStore, IncrementalGraphDelta, IndexedEdgeRecord,
        IndexedGraphWriter, IndexedNodeRecord,
    };

    fn seed_test_db(path: &std::path::Path) {
        let nodes = vec![
            IndexedNodeRecord {
                nid: 1,
                id: "proj:api",
                kind: NodeKind::Project,
                name: "twenty-server",
                path: Some("packages/twenty-server"),
                file_path: None,
                properties_json: r#"{"ecosystem":"npm","project_type":"app","role":"Service"}"#
                    .into(),
            },
            IndexedNodeRecord {
                nid: 2,
                id: "file:src/services/sign-in-up.service.ts",
                kind: NodeKind::File,
                name: "sign-in-up.service.ts",
                path: Some("packages/twenty-server/src/services/sign-in-up.service.ts"),
                file_path: None,
                properties_json: r#"{"full_path":"sign-in-up.service.ts","size_bytes":100,"loc":10}"#
                    .into(),
            },
            IndexedNodeRecord {
                nid: 3,
                id: "file:src/services/sign-in-up.service.spec.ts",
                kind: NodeKind::File,
                name: "sign-in-up.service.spec.ts",
                path: Some("packages/twenty-server/src/services/sign-in-up.service.spec.ts"),
                file_path: None,
                properties_json: r#"{"full_path":"sign-in-up.service.spec.ts","size_bytes":100,"loc":10,"is_test":true}"#
                    .into(),
            },
            IndexedNodeRecord {
                nid: 4,
                id: "file:src/workers/webhook.worker.ts",
                kind: NodeKind::File,
                name: "webhook.worker.ts",
                path: Some("packages/twenty-server/src/workers/webhook.worker.ts"),
                file_path: None,
                properties_json: r#"{"full_path":"webhook.worker.ts","size_bytes":100,"loc":10}"#
                    .into(),
            },
            IndexedNodeRecord {
                nid: 5,
                id: "fn:signInUp",
                kind: NodeKind::Function,
                name: "signInUp",
                path: None,
                file_path: Some("packages/twenty-server/src/services/sign-in-up.service.ts"),
                properties_json: r#"{"kind":2,"symbol":"SignInUpService.signInUp","start_line":42,"end_line":60,"start_col":1,"end_col":1,"loc":18,"parameter_count":1,"cyclomatic_complexity":1,"cognitive_complexity":1,"caller_loop_depth":0,"effective_loop_depth":0}"#
                    .into(),
            },
            IndexedNodeRecord {
                nid: 6,
                id: "fn:testSignInUp",
                kind: NodeKind::Test,
                name: "testSignInUp",
                path: None,
                file_path: Some("packages/twenty-server/src/services/sign-in-up.service.spec.ts"),
                properties_json: r#"{"kind":2,"symbol":"testSignInUp","is_test":true,"start_line":10,"end_line":20,"start_col":1,"end_col":1,"loc":10,"parameter_count":0,"cyclomatic_complexity":1,"cognitive_complexity":1,"caller_loop_depth":0,"effective_loop_depth":0}"#
                    .into(),
            },
            IndexedNodeRecord {
                nid: 7,
                id: "fn:emitWebhook",
                kind: NodeKind::Function,
                name: "emitWebhook",
                path: None,
                file_path: Some("packages/twenty-server/src/workers/webhook.worker.ts"),
                properties_json: r#"{"kind":2,"symbol":"WebhookWorker.emitWebhook","start_line":15,"end_line":30,"start_col":1,"end_col":1,"loc":15,"parameter_count":1,"cyclomatic_complexity":1,"cognitive_complexity":1,"caller_loop_depth":0,"effective_loop_depth":0}"#
                    .into(),
            },
            IndexedNodeRecord {
                nid: 8,
                id: "tbl:workspace",
                kind: NodeKind::Table,
                name: "workspace",
                path: None,
                file_path: None,
                properties_json: r#"{"schema":"core"}"#.into(),
            },
            IndexedNodeRecord {
                nid: 9,
                id: "tbl:tx",
                kind: NodeKind::Table,
                name: "tx",
                path: None,
                file_path: None,
                properties_json: r#"{"schema":"core"}"#.into(),
            },
            IndexedNodeRecord {
                nid: 10,
                id: "topic:webhookQueue",
                kind: NodeKind::Topic,
                name: "webhookQueue",
                path: None,
                file_path: None,
                properties_json: r#"{}"#.into(),
            },
        ];
        let edges = vec![
            IndexedEdgeRecord {
                from_nid: 1,
                to_nid: 2,
                kind: RelationshipKind::Contains,
                properties_json: None,
            },
            IndexedEdgeRecord {
                from_nid: 1,
                to_nid: 3,
                kind: RelationshipKind::Contains,
                properties_json: None,
            },
            IndexedEdgeRecord {
                from_nid: 1,
                to_nid: 4,
                kind: RelationshipKind::Contains,
                properties_json: None,
            },
            IndexedEdgeRecord {
                from_nid: 5,
                to_nid: 8,
                kind: RelationshipKind::WritesTo,
                properties_json: None,
            },
            IndexedEdgeRecord {
                from_nid: 6,
                to_nid: 8,
                kind: RelationshipKind::WritesTo,
                properties_json: None,
            },
            IndexedEdgeRecord {
                from_nid: 7,
                to_nid: 9,
                kind: RelationshipKind::WritesTo,
                properties_json: None,
            },
            IndexedEdgeRecord {
                from_nid: 7,
                to_nid: 10,
                kind: RelationshipKind::PublishesTo,
                properties_json: None,
            },
            IndexedEdgeRecord {
                from_nid: 5,
                to_nid: 7,
                kind: RelationshipKind::Calls,
                properties_json: None,
            },
        ];

        let mut ext = FxHashMap::default();
        ext.insert(
            "packages/twenty-server/src/workers/webhook.worker.ts".to_owned(),
            FileExtendedKeys {
                extra_ref_keys: vec!["webhookQueue.add".to_owned()],
                extra_data_keys: Vec::new(),
                extra_io_keys: vec!["env:WEBHOOK_SECRET".to_owned()],
            },
        );

        IndexedGraphWriter::write_atomic_with_extended_keys(
            path,
            std::path::Path::new("."),
            &nodes,
            &edges,
            &[],
            &[("key_index_mode", "extended")],
            &ext,
            false,
            None,
        )
        .expect("write seeded db");
    }

    #[test]
    fn graph_grep_prefixes_scopes_and_or_short_tokens_and_exhaustive() {
        let tmp = std::env::temp_dir().join(format!(
            "ce_graph_grep_unit_{}.db",
            std::process::id()
        ));
        let _ = std::fs::remove_file(&tmp);
        seed_test_db(&tmp);

        let store = GraphStore::open_read_only(&tmp).expect("open store");

        // 1. Default production scope filters out .spec.ts
        let res = store
            .graph_grep(&GraphGrepRequest {
                query: "w:workspace".into(),
                ..Default::default()
            })
            .expect("grep w:workspace");
        assert_eq!(res.total_matches, 1);
        assert_eq!(res.shown, 1);
        assert!(res.exhaustive);
        assert_eq!(res.key_index_mode, "extended");
        assert_eq!(
            res.files[0].file_path,
            "packages/twenty-server/src/services/sign-in-up.service.ts"
        );
        assert_eq!(res.files[0].layer.as_deref(), Some("service"));
        assert!(res.files[0].matched_keys.iter().any(|k| k == "w:workspace"));

        // 2. Scope=all includes test file
        let res_all = store
            .graph_grep(&GraphGrepRequest {
                query: "w:workspace".into(),
                scope: GraphGrepScope::All,
                ..Default::default()
            })
            .expect("grep scope=all");
        assert_eq!(res_all.total_matches, 2);
        assert!(res_all.exhaustive);

        // 3. AND across channels (`w:workspace ref:emitWebhook`)
        let res_and = store
            .graph_grep(&GraphGrepRequest {
                query: "w:workspace ref:emitWebhook".into(),
                ..Default::default()
            })
            .expect("grep AND");
        assert_eq!(res_and.total_matches, 1);

        // 4. OR across channels (`w:workspace OR pub:webhookQueue`) + limit truncation contract
        let res_or = store
            .graph_grep(&GraphGrepRequest {
                query: "w:workspace OR pub:webhookQueue".into(),
                limit: 1,
                ..Default::default()
            })
            .expect("grep OR limit=1");
        assert_eq!(res_or.total_matches, 2);
        assert_eq!(res_or.shown, 1);
        assert_eq!(res_or.omitted, 1);
        assert!(!res_or.exhaustive);

        // 5. Short token (<3 chars): `w:tx`
        let res_short = store
            .graph_grep(&GraphGrepRequest {
                query: "w:tx".into(),
                ..Default::default()
            })
            .expect("grep w:tx");
        assert_eq!(res_short.total_matches, 1);
        assert_eq!(
            res_short.files[0].file_path,
            "packages/twenty-server/src/workers/webhook.worker.ts"
        );

        // 6. Extended key lookup (`WEBHOOK_SECRET`)
        let res_ext = store
            .graph_grep(&GraphGrepRequest {
                query: "WEBHOOK_SECRET".into(),
                ..Default::default()
            })
            .expect("grep extended env key");
        assert_eq!(res_ext.total_matches, 1);

        // 7. Symbols view returns line numbers
        let res_sym = store
            .graph_grep(&GraphGrepRequest {
                query: "signInUp".into(),
                view: GraphGrepView::Symbols,
                ..Default::default()
            })
            .expect("grep symbols");
        assert_eq!(res_sym.total_matches, 1);
        assert_eq!(res_sym.symbols[0].symbol_name, "signInUp");
        assert_eq!(res_sym.symbols[0].line, 42);

        // 8. Quoted prose / regex emits honest hint note
        let res_note = store
            .graph_grep(&GraphGrepRequest {
                query: "\"Invalid workspace token\"".into(),
                ..Default::default()
            })
            .expect("grep prose");
        assert!(res_note.note.is_some());

        drop(store);

        // 9. Incremental delta updates file_cards + file_keys_fts for newly added file
        let delta = IncrementalGraphDelta {
            dirty_file_paths: vec!["packages/twenty-server/src/services/billing.service.ts".into()],
            deleted_file_paths: Vec::new(),
            updated_registry_entries: Vec::new(),
            upserted_nodes: vec![
                DeltaNode {
                    id: "file:src/services/billing.service.ts".into(),
                    kind: NodeKind::File,
                    name: "billing.service.ts".into(),
                    path: Some("packages/twenty-server/src/services/billing.service.ts".into()),
                    file_path: None,
                    properties_json: r#"{"full_path":"billing.service.ts","size_bytes":50,"loc":5}"#
                        .into(),
                    owned_by_dirty_files: true,
                    update_properties_only: false,
                },
                DeltaNode {
                    id: "fn:chargeWorkspace".into(),
                    kind: NodeKind::Function,
                    name: "chargeWorkspace".into(),
                    path: None,
                    file_path: Some("packages/twenty-server/src/services/billing.service.ts".into()),
                    properties_json: r#"{"kind":2,"symbol":"BillingService.chargeWorkspace","start_line":8,"end_line":20,"start_col":1,"end_col":1,"loc":12,"parameter_count":1,"cyclomatic_complexity":1,"cognitive_complexity":1,"caller_loop_depth":0,"effective_loop_depth":0}"#
                        .into(),
                    owned_by_dirty_files: true,
                    update_properties_only: false,
                },
            ],
            upserted_edges: vec![DeltaEdge {
                from_id: "fn:chargeWorkspace".into(),
                to_id: "tbl:workspace".into(),
                kind: RelationshipKind::WritesTo,
                properties_json: None,
            }],
            extra_metadata: Vec::new(),
            affected_project_ids: Vec::new(),
            affected_resource_ids: Vec::new(),
            affected_type_ids: Vec::new(),
            preserve_intents: true,
            extended_file_keys: FxHashMap::default(),
        };
        IndexedGraphWriter::apply_incremental_delta(&tmp, &delta).expect("apply incremental delta");

        let store2 = GraphStore::open_read_only(&tmp).expect("reopen store");
        let res_inc = store2
            .graph_grep(&GraphGrepRequest {
                query: "w:workspace".into(),
                ..Default::default()
            })
            .expect("grep after incremental");
        assert_eq!(res_inc.total_matches, 2);
        assert!(
            res_inc
                .files
                .iter()
                .any(|f| f.file_path.ends_with("billing.service.ts"))
        );

        drop(store2);
        let _ = std::fs::remove_file(&tmp);
    }
}
