//! In-place WAL incremental delta persistence and Evidence-driven Layer 5 reconciliation
//! for `graph.db` v8.
//!
//! Keeps all `rusqlite` SQLite access strictly inside `ce-storage` (`SIG-RS-B-001`), preserves
//! existing `nid`s (and therefore all inbound edges from untouched files) for surviving node IDs,
//! reconciles rolled-up `RolledUpEvidenceProps` from live symbol-level edges, prunes orphaned
//! shared Layer 4 resources, and maintains `identifier_fts` (`contentless_delete=1`) and
//! `taxonomy_v2_json` atomically inside a single `IMMEDIATE` WAL transaction.

use std::path::Path;
use std::time::Instant;

use ce_ontology::{
    decode_node_kind, decode_rel_kind, node_kinds_in_sql, rel_kinds_in_sql, EdgeData, NodeKind,
    RelationshipKind, RolledUpEvidenceProps, ServiceCallEdgeProps, UsesDbEdgeProps,
    DEFAULT_EVIDENCE_CAP, PROJECT_ROLE_KINDS,
};
use rusqlite::{params, Connection, OpenFlags, Transaction, TransactionBehavior};
use rustc_hash::{FxHashMap, FxHashSet};

use crate::error::Result;
use crate::schema::apply_read_write_pragmas;
use crate::types::{NodeKindStats, RelationshipKindStats, Taxonomy, TaxonomyTriple};
use crate::writer_v2::{FileRegistryEntry, IndexedGraphWriter, META_TAXONOMY_KEY};

/// Owned node record submitted for incremental upsert.
#[derive(Debug, Clone)]
pub struct DeltaNode {
    pub id: String,
    pub kind: NodeKind,
    pub name: String,
    pub path: Option<String>,
    pub file_path: Option<String>,
    pub properties_json: String,
    /// `true` when this node is exclusively owned by one of the dirty files (so if an old
    /// dirty-file node's `id` disappears, it is deleted). `false` for shared Layer 4 resources
    /// (`ExternalService`, `Table`, `Database`, `Topic`, etc.), `Folder`s, or structural nodes.
    pub owned_by_dirty_files: bool,
    /// `true` when an existing shared node (e.g. `Table` whose ORM `sensitivity` changed) should
    /// have its stored columns/properties refreshed in-place without clearing its untouched edges.
    pub update_properties_only: bool,
}

/// Owned directed edge record referencing canonical string node IDs.
#[derive(Debug, Clone)]
pub struct DeltaEdge {
    pub from_id: String,
    pub to_id: String,
    pub kind: RelationshipKind,
    pub properties_json: Option<String>,
}

/// Complete incremental graph update payload applied in one WAL transaction.
#[derive(Debug, Default)]
pub struct IncrementalGraphDelta {
    /// Relative paths of modified + added + deleted files being replaced.
    pub dirty_file_paths: Vec<String>,
    /// Relative paths of deleted files (removed from `file_registry` and `intents`).
    pub deleted_file_paths: Vec<String>,
    /// Updated/inserted `file_registry` entries (dirty + added + metadata-only touched files).
    pub updated_registry_entries: Vec<FileRegistryEntry>,
    /// Nodes created or updated while re-indexing the dirty files.
    pub upserted_nodes: Vec<DeltaNode>,
    /// Outgoing, containment, and mirror edges created while re-indexing the dirty files.
    pub upserted_edges: Vec<DeltaEdge>,
    /// Metadata key/value pairs to refresh (e.g. `config_fingerprint`, `semantics_version`).
    pub extra_metadata: Vec<(String, String)>,
    /// Affected project IDs whose `Service`/`Project` rolled-up edges should be reconciled.
    pub affected_project_ids: Vec<String>,
    /// Additional shared Layer 4 resource IDs touched by the new scan.
    pub affected_resource_ids: Vec<String>,
    /// Dirty `Type` IDs whose `Type -[:READS_FROM|WRITES_TO]-> Table` rolled-up edges should be reconciled.
    pub affected_type_ids: Vec<String>,
    /// Whether to preserve `intents` rows for unchanged files.
    pub preserve_intents: bool,
}

/// Summary statistics returned after applying an [`IncrementalGraphDelta`].
#[derive(Debug, Clone, Copy, Default)]
pub struct IncrementalWriteStats {
    pub nodes_inserted: usize,
    pub nodes_updated: usize,
    pub nodes_deleted: usize,
    pub edges_inserted: usize,
    pub orphan_resources_pruned: usize,
    pub total_nodes: usize,
    pub total_edges: usize,
    pub elapsed_ms: u64,
}

impl IndexedGraphWriter {
    /// Fast metadata-only update for `file_registry` (used when file `mtime` changed on disk
    /// without changing SHA-256 `content_hash`).
    pub fn update_file_registry_entries(
        db_path: &Path,
        updated_entries: &[FileRegistryEntry],
        deleted_paths: &[String],
    ) -> Result<()> {
        if updated_entries.is_empty() && deleted_paths.is_empty() {
            return Ok(());
        }
        let mut conn = open_rw(db_path)?;
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        {
            let mut stmt_del =
                tx.prepare_cached("DELETE FROM file_registry WHERE relative_path = ?1")?;
            for p in deleted_paths {
                stmt_del.execute(params![p])?;
            }
            let mut stmt_ins = tx.prepare_cached(
                "INSERT OR REPLACE INTO file_registry \
                 (relative_path, content_hash, last_modified_utc, size_bytes, project_path) \
                 VALUES (?1, ?2, ?3, ?4, ?5)",
            )?;
            for entry in updated_entries {
                stmt_ins.execute(params![
                    entry.relative_path,
                    entry.content_hash,
                    entry.last_modified_utc,
                    entry.size_bytes,
                    entry.project_path,
                ])?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    /// Applies an [`IncrementalGraphDelta`] atomically in-place using a single WAL transaction,
    /// preserving `nid`s (and inbound edges from untouched files) for surviving node IDs,
    /// reconciling Layer 5 rolled-up provenance from live symbol-level edges, and pruning
    /// orphaned shared Layer 4 resources.
    pub fn apply_incremental_delta(
        db_path: &Path,
        delta: &IncrementalGraphDelta,
    ) -> Result<IncrementalWriteStats> {
        let started = Instant::now();
        let mut conn = open_rw(db_path)?;
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let mut stats = IncrementalWriteStats::default();

        // 1. Identify all existing file-owned nodes belonging to `dirty_file_paths`.
        let old_dirty = collect_old_dirty_file_nodes(&tx, &delta.dirty_file_paths)?;
        let old_dirty_nids: FxHashSet<i64> = old_dirty.keys().copied().collect();

        // 2. Snapshot affected shared L4 resources & owning projects BEFORE mutating old edges.
        let (mut affected_resources, mut affected_projects, mut affected_ep_targets) =
            collect_pre_mutation_affected(&tx, &old_dirty_nids)?;

        for pid in &delta.affected_project_ids {
            if let Some(nid) = lookup_nid_by_id(&tx, pid)? {
                affected_projects.insert(nid);
            }
        }
        for rid in &delta.affected_resource_ids {
            if let Some(nid) = lookup_nid_by_id(&tx, rid)? {
                affected_resources.insert(nid);
            }
        }

        // 3. Upsert nodes preserving existing `nid`s by canonical `id`.
        let empty_jsonb: Vec<u8> = tx.query_row("SELECT jsonb('{}')", [], |r| r.get(0))?;
        let mut next_nid: i64 =
            tx.query_row("SELECT COALESCE(MAX(nid), 0) + 1 FROM nodes", [], |r| r.get(0))?;
        let mut id_to_nid: FxHashMap<String, i64> = FxHashMap::default();
        let mut surviving_dirty_nids: FxHashSet<i64> = FxHashSet::default();
        let mut new_dirty_nids: FxHashSet<i64> = FxHashSet::default();

        for node in &delta.upserted_nodes {
            if let Some((existing_nid, existing_kind_id, existing_name)) =
                lookup_node_meta_by_id(&tx, &node.id)?
            {
                id_to_nid.insert(node.id.clone(), existing_nid);
                if node.owned_by_dirty_files {
                    update_existing_node(
                        &tx,
                        existing_nid,
                        existing_kind_id,
                        &existing_name,
                        node,
                        &empty_jsonb,
                    )?;
                    surviving_dirty_nids.insert(existing_nid);
                    stats.nodes_updated += 1;
                } else if node.update_properties_only {
                    update_existing_node_properties(&tx, existing_nid, node, &empty_jsonb)?;
                    stats.nodes_updated += 1;
                    if is_shared_l4_resource_kind(node.kind) {
                        affected_resources.insert(existing_nid);
                    }
                } else if is_shared_l4_resource_kind(node.kind) {
                    affected_resources.insert(existing_nid);
                }
            } else {
                let nid = next_nid;
                next_nid += 1;
                insert_new_node(&tx, nid, node, &empty_jsonb)?;
                id_to_nid.insert(node.id.clone(), nid);
                if node.owned_by_dirty_files {
                    surviving_dirty_nids.insert(nid);
                    new_dirty_nids.insert(nid);
                } else if is_shared_l4_resource_kind(node.kind) {
                    affected_resources.insert(nid);
                }
                stats.nodes_inserted += 1;
            }
        }

        // 4. Delete vanished file-owned nodes (and all their incident edges + FTS entries).
        for &old_nid in &old_dirty_nids {
            if !surviving_dirty_nids.contains(&old_nid) {
                delete_node_and_edges(&tx, old_nid)?;
                stats.nodes_deleted += 1;
            }
        }

        // 5. Clear old outgoing edges (and mirror/derived inbound edges) of surviving dirty nodes
        //    while preserving ALL inbound `CALLS`/`USES_TYPE`/`IMPORTS`/`INHERITS_FROM`/`IMPLEMENTS`
        //    edges from untouched files!
        if !surviving_dirty_nids.is_empty() {
            let mirror_in_rels = rel_kinds_in_sql(&[
                RelationshipKind::CalledBy,
                RelationshipKind::AccessedBy,
                RelationshipKind::PublishedBy,
                RelationshipKind::SubscribedBy,
                RelationshipKind::TransitivelyCalls,
            ]);
            let mut stmt_del_out = tx.prepare_cached("DELETE FROM edges WHERE from_id = ?1")?;
            let mut stmt_del_mirror = tx.prepare_cached(&format!(
                "DELETE FROM edges WHERE to_id = ?1 AND kind IN ({mirror_in_rels})"
            ))?;
            for &nid in &surviving_dirty_nids {
                if !new_dirty_nids.contains(&nid) {
                    stmt_del_out.execute(params![nid])?;
                    stmt_del_mirror.execute(params![nid])?;
                }
            }
        }

        // 6. Insert new edges from `delta.upserted_edges` (deduplicating `(from, kind, to)`).
        let mut inserted_edge_keys: FxHashSet<(i64, i32, i64)> = FxHashSet::default();
        {
            let mut stmt_del_dup = tx.prepare_cached(
                "DELETE FROM edges WHERE from_id = ?1 AND to_id = ?2 AND kind = ?3",
            )?;
            let mut stmt_plain = tx.prepare_cached(
                "INSERT INTO edges (from_id, to_id, kind, properties) VALUES (?1, ?2, ?3, NULL)",
            )?;
            let mut stmt_props = tx.prepare_cached(
                "INSERT INTO edges (from_id, to_id, kind, properties) VALUES (?1, ?2, ?3, jsonb(?4))",
            )?;

            for edge in &delta.upserted_edges {
                let Some(from_nid) = resolve_or_lookup_nid(&tx, &mut id_to_nid, &edge.from_id)?
                else {
                    continue;
                };
                let Some(to_nid) = resolve_or_lookup_nid(&tx, &mut id_to_nid, &edge.to_id)? else {
                    continue;
                };
                let kind_id = edge.kind.id();
                if !inserted_edge_keys.insert((from_nid, kind_id, to_nid)) {
                    continue;
                }
                stmt_del_dup.execute(params![from_nid, to_nid, kind_id])?;
                if let Some(ref pjson) = edge.properties_json
                    && !pjson.is_empty()
                    && pjson != "{}"
                {
                    stmt_props.execute(params![from_nid, to_nid, kind_id, pjson.as_str()])?;
                } else {
                    stmt_plain.execute(params![from_nid, to_nid, kind_id])?;
                }
                stats.edges_inserted += 1;

                // Track newly touched target endpoints/resources for L5 reconciliation.
                if edge.kind == RelationshipKind::CallsEndpoint {
                    affected_ep_targets.insert(to_nid);
                }
                if is_semantic_evidence_rel(edge.kind) {
                    affected_resources.insert(to_nid);
                }
            }
        }

        // Also register projects owning newly added/modified files.
        for fp in &delta.dirty_file_paths {
            if let Some(proj_nid) = lookup_file_owner_project(&tx, fp)? {
                affected_projects.insert(proj_nid);
            }
        }

        // 6b. Reconcile cross-file `caller_loop_depth` / `effective_loop_depth` for dirty functions
        //     and any downstream `CALLS` callees whose propagated depth changes.
        reconcile_caller_loop_depths(&tx, &surviving_dirty_nids)?;

        // 7. Evidence-driven L5 reconciliation: recompute rolled-up edges from live symbol-level
        //    edges for every affected `(Project/Role, Resource)` and prune orphaned shared L4 nodes.
        reconcile_rolled_up_evidence(
            &tx,
            &affected_projects,
            &affected_resources,
            &affected_ep_targets,
            &delta.affected_type_ids,
        )?;
        reconcile_query_and_sink_derived_edges(&tx, &surviving_dirty_nids, &affected_resources)?;
        stats.orphan_resources_pruned = prune_orphaned_l4_resources(&tx, &affected_resources)?;

        // 8. Refresh `file_registry`, stale `intents`, and `metadata` (`taxonomy_v2_json`).
        {
            let mut stmt_del_reg =
                tx.prepare_cached("DELETE FROM file_registry WHERE relative_path = ?1")?;
            for p in &delta.deleted_file_paths {
                stmt_del_reg.execute(params![p])?;
            }
            let mut stmt_ins_reg = tx.prepare_cached(
                "INSERT OR REPLACE INTO file_registry \
                 (relative_path, content_hash, last_modified_utc, size_bytes, project_path) \
                 VALUES (?1, ?2, ?3, ?4, ?5)",
            )?;
            for entry in &delta.updated_registry_entries {
                stmt_ins_reg.execute(params![
                    entry.relative_path,
                    entry.content_hash,
                    entry.last_modified_utc,
                    entry.size_bytes,
                    entry.project_path,
                ])?;
            }
        }

        if delta.preserve_intents {
            let mut stmt_del_intent =
                tx.prepare_cached("DELETE FROM intents WHERE file_path = ?1")?;
            for p in &delta.deleted_file_paths {
                stmt_del_intent.execute(params![p])?;
            }
            let mut stmt_del_stale = tx.prepare_cached(
                "DELETE FROM intents WHERE file_path = ?1 AND content_hash != ?2",
            )?;
            for entry in &delta.updated_registry_entries {
                stmt_del_stale.execute(params![entry.relative_path, entry.content_hash])?;
            }
        } else {
            tx.execute("DELETE FROM intents", [])?;
        }

        let (total_nodes, total_edges, taxonomy) = rebuild_taxonomy_from_db(&tx)?;
        stats.total_nodes = total_nodes;
        stats.total_edges = total_edges;

        {
            let mut stmt_meta =
                tx.prepare_cached("INSERT OR REPLACE INTO metadata (key, value) VALUES (?1, ?2)")?;
            if let Ok(tax_json) = serde_json::to_string(&taxonomy) {
                stmt_meta.execute(params![META_TAXONOMY_KEY, tax_json.as_str()])?;
            }
            for (k, v) in &delta.extra_metadata {
                stmt_meta.execute(params![k.as_str(), v.as_str()])?;
            }
        }

        tx.commit()?;
        stats.elapsed_ms = started.elapsed().as_millis() as u64;
        Ok(stats)
    }
}

fn open_rw(db_path: &Path) -> Result<Connection> {
    let flags = OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX;
    let conn = Connection::open_with_flags(db_path, flags)?;
    apply_read_write_pragmas(&conn)?;
    Ok(conn)
}

fn is_shared_l4_resource_kind(kind: NodeKind) -> bool {
    matches!(
        kind,
        NodeKind::ExternalService
            | NodeKind::Table
            | NodeKind::Database
            | NodeKind::DbSchema
            | NodeKind::DataSet
            | NodeKind::Topic
            | NodeKind::Cache
            | NodeKind::Transaction
            | NodeKind::Policy
            | NodeKind::Job
            | NodeKind::Message
            | NodeKind::Procedure
            | NodeKind::Cloud
            | NodeKind::CloudService
    )
}

fn is_protected_from_file_deletion(kind: NodeKind) -> bool {
    is_shared_l4_resource_kind(kind)
        || matches!(
            kind,
            NodeKind::Workspace
                | NodeKind::FilesStructure
                | NodeKind::ProjectsStructure
                | NodeKind::SyntaxStructure
                | NodeKind::SemanticStructure
                | NodeKind::LogicalStructure
                | NodeKind::Folder
                | NodeKind::Project
                | NodeKind::ProjectSyntax
                | NodeKind::ProjectSemantic
                | NodeKind::Package
                | NodeKind::GitSettings
                | NodeKind::Service
                | NodeKind::App
                | NodeKind::Worker
                | NodeKind::CliTool
                | NodeKind::Library
                | NodeKind::SharedLibrary
                | NodeKind::Test
                | NodeKind::TestSuite
        )
}

fn is_semantic_evidence_rel(kind: RelationshipKind) -> bool {
    matches!(
        kind,
        RelationshipKind::ServiceCall
            | RelationshipKind::CallsEndpoint
            | RelationshipKind::PublishesTo
            | RelationshipKind::Publishes
            | RelationshipKind::Produces
            | RelationshipKind::SubscribesTo
            | RelationshipKind::Subscribes
            | RelationshipKind::Consumes
            | RelationshipKind::Handles
            | RelationshipKind::ReadsFrom
            | RelationshipKind::WritesTo
            | RelationshipKind::QueriesDb
            | RelationshipKind::PersistedIn
            | RelationshipKind::Configures
            | RelationshipKind::UsesDb
            | RelationshipKind::ReadsCache
            | RelationshipKind::WritesCache
            | RelationshipKind::InvalidatesCache
            | RelationshipKind::ExecutesInTx
            | RelationshipKind::GuardedBy
            | RelationshipKind::ExposedBy
            | RelationshipKind::Triggers
    )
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

fn collect_old_dirty_file_nodes(
    tx: &Transaction<'_>,
    dirty_paths: &[String],
) -> Result<FxHashMap<i64, (String, NodeKind)>> {
    let mut out: FxHashMap<i64, (String, NodeKind)> = FxHashMap::default();
    if dirty_paths.is_empty() {
        return Ok(out);
    }

    let mut file_nids: Vec<i64> = Vec::new();
    {
        let mut stmt_file = tx.prepare_cached(
            "SELECT nid, id, kind FROM nodes WHERE kind = ?1 AND (path = ?2 OR file_path = ?2)",
        )?;
        for path in dirty_paths {
            let rows = stmt_file.query_map(params![NodeKind::File.id(), path], |r| {
                Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?, r.get::<_, i32>(2)?))
            })?;
            for row in rows {
                let (nid, id, kid) = row?;
                if let Some(kind) = NodeKind::from_id(kid) {
                    out.insert(nid, (id, kind));
                    file_nids.push(nid);
                }
            }
        }
    }

    // Nodes explicitly storing `file_path = ?` (excluding shared L4/project/folder nodes).
    {
        let mut stmt_fp =
            tx.prepare_cached("SELECT nid, id, kind FROM nodes WHERE file_path = ?1")?;
        for path in dirty_paths {
            let rows = stmt_fp.query_map(params![path], |r| {
                Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?, r.get::<_, i32>(2)?))
            })?;
            for row in rows {
                let (nid, id, kid) = row?;
                if let Some(kind) = NodeKind::from_id(kid)
                    && !is_protected_from_file_deletion(kind)
                {
                    out.insert(nid, (id, kind));
                }
            }
        }
    }

    // Nodes linked via `(n)-[:DECLARED_IN]->(f:File)` or `(f:File)-[:CONTAINS]->(n)` whose
    // `file_path` column was deduplicated during compaction.
    if !file_nids.is_empty() {
        let mut stmt_decl = tx.prepare_cached(
            "SELECT n.nid, n.id, n.kind FROM edges e \
             JOIN nodes n ON n.nid = e.from_id \
             WHERE e.to_id = ?1 AND e.kind = ?2",
        )?;
        let mut stmt_cont = tx.prepare_cached(
            "SELECT n.nid, n.id, n.kind FROM edges e \
             JOIN nodes n ON n.nid = e.to_id \
             WHERE e.from_id = ?1 AND e.kind = ?2",
        )?;
        let mut frontier: Vec<i64> = Vec::new();
        for &fnid in &file_nids {
            for row in stmt_decl.query_map(params![fnid, RelationshipKind::DeclaredIn.id()], |r| {
                Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?, r.get::<_, i32>(2)?))
            })? {
                let (nid, id, kid) = row?;
                if let Some(kind) = NodeKind::from_id(kid)
                    && !is_protected_from_file_deletion(kind)
                    && out.insert(nid, (id, kind)).is_none()
                {
                    frontier.push(nid);
                }
            }
            for row in stmt_cont.query_map(params![fnid, RelationshipKind::Contains.id()], |r| {
                Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?, r.get::<_, i32>(2)?))
            })? {
                let (nid, id, kid) = row?;
                if let Some(kind) = NodeKind::from_id(kid)
                    && !is_protected_from_file_deletion(kind)
                    && out.insert(nid, (id, kind)).is_none()
                {
                    frontier.push(nid);
                }
            }
        }
        // Collect nested children (`Scope`, `Parameter`, `CallLiteral`, `CallArgument`, `Member`, `Function`)
        // contained under file-owned symbols whose `file_path` was omitted.
        let child_rels = rel_kinds_in_sql(&[
            RelationshipKind::Contains,
            RelationshipKind::HasMethod,
            RelationshipKind::HasMember,
            RelationshipKind::HasParameter,
            RelationshipKind::Declares,
            RelationshipKind::PassesLiteral,
            RelationshipKind::PassesArgument,
        ]);
        let child_sql = format!(
            "SELECT n.nid, n.id, n.kind FROM edges e \
             JOIN nodes n ON n.nid = e.to_id \
             WHERE e.from_id = ?1 AND e.kind IN ({child_rels})"
        );
        let mut stmt_child = tx.prepare_cached(&child_sql)?;
        let mut cur = 0usize;
        while cur < frontier.len() {
            let parent_nid = frontier[cur];
            cur += 1;
            for row in stmt_child.query_map(params![parent_nid], |r| {
                Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?, r.get::<_, i32>(2)?))
            })? {
                let (nid, id, kid) = row?;
                if let Some(kind) = NodeKind::from_id(kid)
                    && !is_protected_from_file_deletion(kind)
                    && out.insert(nid, (id, kind)).is_none()
                {
                    frontier.push(nid);
                }
            }
        }
    }

    Ok(out)
}

fn collect_pre_mutation_affected(
    tx: &Transaction<'_>,
    old_dirty_nids: &FxHashSet<i64>,
) -> Result<(FxHashSet<i64>, FxHashSet<i64>, FxHashSet<i64>)> {
    let mut resources: FxHashSet<i64> = FxHashSet::default();
    let mut projects: FxHashSet<i64> = FxHashSet::default();
    let mut ep_targets: FxHashSet<i64> = FxHashSet::default();
    if old_dirty_nids.is_empty() {
        return Ok((resources, projects, ep_targets));
    }

    let mut stmt_out = tx.prepare_cached(
        "SELECT e.to_id, e.kind, n.kind FROM edges e \
         JOIN nodes n ON n.nid = e.to_id \
         WHERE e.from_id = ?1",
    )?;
    let mut stmt_in = tx.prepare_cached(
        "SELECT e.from_id, e.kind, n.kind FROM edges e \
         JOIN nodes n ON n.nid = e.from_id \
         WHERE e.to_id = ?1",
    )?;
    let mut stmt_proj = tx.prepare_cached(
        "SELECT e.from_id FROM edges e \
         JOIN nodes p ON p.nid = e.from_id \
         WHERE e.to_id = ?1 AND e.kind = ?2 AND p.kind = ?3",
    )?;

    for &nid in old_dirty_nids {
        for row in stmt_out.query_map(params![nid], |r| {
            Ok((r.get::<_, i64>(0)?, r.get::<_, i32>(1)?, r.get::<_, i32>(2)?))
        })? {
            let (to_nid, rel_id, to_kind_id) = row?;
            if let Some(rel) = RelationshipKind::from_id(rel_id) {
                if rel == RelationshipKind::CallsEndpoint {
                    ep_targets.insert(to_nid);
                }
                if is_semantic_evidence_rel(rel)
                    && let Some(tk) = NodeKind::from_id(to_kind_id)
                    && (is_shared_l4_resource_kind(tk) || tk == NodeKind::Query)
                {
                    resources.insert(to_nid);
                }
            }
        }
        // Capture reverse-oriented shared L4 resources (e.g. `(Job)-[:TRIGGERS]->(Function)`,
        // `(Cache)-[:ACCESSED_BY]->(Function)`).
        for row in stmt_in.query_map(params![nid], |r| {
            Ok((r.get::<_, i64>(0)?, r.get::<_, i32>(1)?, r.get::<_, i32>(2)?))
        })? {
            let (from_nid, rel_id, from_kind_id) = row?;
            if let Some(rel) = RelationshipKind::from_id(rel_id)
                && matches!(
                    rel,
                    RelationshipKind::Triggers
                        | RelationshipKind::ExposedBy
                        | RelationshipKind::AccessedBy
                        | RelationshipKind::CalledBy
                        | RelationshipKind::PublishedBy
                        | RelationshipKind::SubscribedBy
                )
                && let Some(fk) = NodeKind::from_id(from_kind_id)
                && is_shared_l4_resource_kind(fk)
            {
                resources.insert(from_nid);
            }
        }
        for row in stmt_proj.query_map(
            params![nid, RelationshipKind::Contains.id(), NodeKind::Project.id()],
            |r| r.get::<_, i64>(0),
        )? {
            projects.insert(row?);
        }
    }

    Ok((resources, projects, ep_targets))
}

fn lookup_nid_by_id(tx: &Transaction<'_>, id: &str) -> Result<Option<i64>> {
    let mut stmt = tx.prepare_cached("SELECT nid FROM nodes WHERE id = ?1 LIMIT 1")?;
    let mut rows = stmt.query(params![id])?;
    if let Some(row) = rows.next()? {
        return Ok(Some(row.get(0)?));
    }
    Ok(None)
}

fn lookup_node_meta_by_id(tx: &Transaction<'_>, id: &str) -> Result<Option<(i64, i32, String)>> {
    let mut stmt =
        tx.prepare_cached("SELECT nid, kind, coalesce(name, '') FROM nodes WHERE id = ?1 LIMIT 1")?;
    let mut rows = stmt.query(params![id])?;
    if let Some(row) = rows.next()? {
        return Ok(Some((row.get(0)?, row.get(1)?, row.get(2)?)));
    }
    Ok(None)
}

fn lookup_file_owner_project(tx: &Transaction<'_>, rel_path: &str) -> Result<Option<i64>> {
    let mut stmt = tx.prepare_cached(
        "SELECT p.nid FROM nodes f \
         JOIN edges e ON e.to_id = f.nid AND e.kind = ?1 \
         JOIN nodes p ON p.nid = e.from_id AND p.kind = ?2 \
         WHERE f.kind = ?3 AND (f.path = ?4 OR f.file_path = ?4) LIMIT 1",
    )?;
    let mut rows = stmt.query(params![
        RelationshipKind::Contains.id(),
        NodeKind::Project.id(),
        NodeKind::File.id(),
        rel_path
    ])?;
    if let Some(row) = rows.next()? {
        return Ok(Some(row.get(0)?));
    }
    Ok(None)
}

fn resolve_or_lookup_nid(
    tx: &Transaction<'_>,
    cache: &mut FxHashMap<String, i64>,
    id: &str,
) -> Result<Option<i64>> {
    if let Some(&nid) = cache.get(id) {
        return Ok(Some(nid));
    }
    if let Some(nid) = lookup_nid_by_id(tx, id)? {
        cache.insert(id.to_owned(), nid);
        return Ok(Some(nid));
    }
    Ok(None)
}

fn update_existing_node_properties(
    tx: &Transaction<'_>,
    nid: i64,
    node: &DeltaNode,
    empty_jsonb: &[u8],
) -> Result<()> {
    if node.properties_json.is_empty() || node.properties_json == "{}" {
        let mut stmt = tx.prepare_cached("UPDATE nodes SET properties = ?2 WHERE nid = ?1")?;
        stmt.execute(params![nid, empty_jsonb])?;
    } else {
        let mut stmt =
            tx.prepare_cached("UPDATE nodes SET properties = jsonb(?2) WHERE nid = ?1")?;
        stmt.execute(params![nid, node.properties_json.as_str()])?;
    }
    Ok(())
}

fn update_existing_node(
    tx: &Transaction<'_>,
    nid: i64,
    old_kind_id: i32,
    old_name: &str,
    node: &DeltaNode,
    empty_jsonb: &[u8],
) -> Result<()> {
    if node.properties_json.is_empty() || node.properties_json == "{}" {
        let mut stmt = tx.prepare_cached(
            "UPDATE nodes SET kind = ?2, name = ?3, path = ?4, file_path = ?5, properties = ?6 \
             WHERE nid = ?1",
        )?;
        stmt.execute(params![
            nid,
            node.kind.id(),
            node.name.as_str(),
            node.path.as_deref(),
            node.file_path.as_deref(),
            empty_jsonb,
        ])?;
    } else {
        let mut stmt = tx.prepare_cached(
            "UPDATE nodes SET kind = ?2, name = ?3, path = ?4, file_path = ?5, properties = jsonb(?6) \
             WHERE nid = ?1",
        )?;
        stmt.execute(params![
            nid,
            node.kind.id(),
            node.name.as_str(),
            node.path.as_deref(),
            node.file_path.as_deref(),
            node.properties_json.as_str(),
        ])?;
    }

    let was_indexed = NodeKind::from_id(old_kind_id).is_some_and(is_fts_indexed_kind) && !old_name.is_empty();
    let now_indexed = is_fts_indexed_kind(node.kind) && !node.name.is_empty();
    if was_indexed != now_indexed || (now_indexed && old_name != node.name.as_str()) {
        if was_indexed {
            let mut stmt_del = tx.prepare_cached("DELETE FROM identifier_fts WHERE rowid = ?1")?;
            stmt_del.execute(params![nid])?;
        }
        if now_indexed {
            let mut stmt_ins = tx.prepare_cached(
                "INSERT INTO identifier_fts (rowid, full_name) VALUES (?1, ?2)",
            )?;
            stmt_ins.execute(params![nid, node.name.as_str()])?;
        }
    }
    Ok(())
}

fn insert_new_node(
    tx: &Transaction<'_>,
    nid: i64,
    node: &DeltaNode,
    empty_jsonb: &[u8],
) -> Result<()> {
    if node.properties_json.is_empty() || node.properties_json == "{}" {
        let mut stmt = tx.prepare_cached(
            "INSERT INTO nodes (nid, id, kind, name, path, file_path, properties) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
        )?;
        stmt.execute(params![
            nid,
            node.id.as_str(),
            node.kind.id(),
            node.name.as_str(),
            node.path.as_deref(),
            node.file_path.as_deref(),
            empty_jsonb,
        ])?;
    } else {
        let mut stmt = tx.prepare_cached(
            "INSERT INTO nodes (nid, id, kind, name, path, file_path, properties) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, jsonb(?7))",
        )?;
        stmt.execute(params![
            nid,
            node.id.as_str(),
            node.kind.id(),
            node.name.as_str(),
            node.path.as_deref(),
            node.file_path.as_deref(),
            node.properties_json.as_str(),
        ])?;
    }
    if is_fts_indexed_kind(node.kind) && !node.name.is_empty() {
        let mut stmt_fts = tx.prepare_cached(
            "INSERT INTO identifier_fts (rowid, full_name) VALUES (?1, ?2)",
        )?;
        stmt_fts.execute(params![nid, node.name.as_str()])?;
    }
    Ok(())
}

fn delete_node_and_edges(tx: &Transaction<'_>, nid: i64) -> Result<()> {
    let mut stmt_e = tx.prepare_cached("DELETE FROM edges WHERE from_id = ?1 OR to_id = ?1")?;
    stmt_e.execute(params![nid])?;
    let mut stmt_fts = tx.prepare_cached("DELETE FROM identifier_fts WHERE rowid = ?1")?;
    stmt_fts.execute(params![nid])?;
    let mut stmt_n = tx.prepare_cached("DELETE FROM nodes WHERE nid = ?1")?;
    stmt_n.execute(params![nid])?;
    Ok(())
}

/// Recomputes Layer 5 rolled-up edges (`RolledUpEvidenceProps`) from live symbol-level edges
/// for every affected project/role, resource, endpoint target, and dirty `Type`.
fn reconcile_rolled_up_evidence(
    tx: &Transaction<'_>,
    affected_projects: &FxHashSet<i64>,
    affected_resources: &FxHashSet<i64>,
    affected_ep_targets: &FxHashSet<i64>,
    affected_type_ids: &[String],
) -> Result<()> {
    let proj_to_role = load_project_to_role_map(tx)?;

    // 1. Reconcile `Service/Role -[:SERVICE_CALL]-> ExternalService`, `PUBLISHES_TO/SUBSCRIBES_TO -> Topic`,
    //    `Project/Role -[:OWNS]-> Table`, and `Project/Role -[:USES_DB]-> Database`.
    for &proj_nid in affected_projects {
        let role_nid = proj_to_role.get(&proj_nid).copied();

        for &res_nid in affected_resources {
            let Some((res_id, res_kind)) = lookup_id_and_kind(tx, res_nid)? else {
                continue;
            };
            match res_kind {
                NodeKind::ExternalService => {
                    let rolled = collect_project_symbol_evidence_to_target(
                        tx,
                        proj_nid,
                        res_nid,
                        &res_id,
                        &[RelationshipKind::ServiceCall],
                    )?;
                    if let Some(rnid) = role_nid {
                        apply_rolled_up_service_call(tx, rnid, res_nid, &rolled)?;
                    }
                    // Also remove stale project-level edge if any.
                    if rolled.is_empty() {
                        delete_edge(tx, proj_nid, res_nid, RelationshipKind::ServiceCall)?;
                    }
                }
                NodeKind::Topic => {
                    let pub_rolled = collect_project_symbol_evidence_to_target(
                        tx,
                        proj_nid,
                        res_nid,
                        &res_id,
                        &[
                            RelationshipKind::PublishesTo,
                            RelationshipKind::Publishes,
                            RelationshipKind::Produces,
                        ],
                    )?;
                    let sub_rolled = collect_project_symbol_evidence_to_target(
                        tx,
                        proj_nid,
                        res_nid,
                        &res_id,
                        &[
                            RelationshipKind::SubscribesTo,
                            RelationshipKind::Subscribes,
                            RelationshipKind::Consumes,
                        ],
                    )?;
                    if let Some(rnid) = role_nid {
                        apply_rolled_up_generic(tx, rnid, res_nid, RelationshipKind::PublishesTo, &pub_rolled)?;
                        apply_rolled_up_generic(tx, rnid, res_nid, RelationshipKind::SubscribesTo, &sub_rolled)?;
                    }
                }
                NodeKind::Table => {
                    let tbl_rolled = collect_project_symbol_evidence_to_target(
                        tx,
                        proj_nid,
                        res_nid,
                        &res_id,
                        &[
                            RelationshipKind::ReadsFrom,
                            RelationshipKind::WritesTo,
                            RelationshipKind::PersistedIn,
                            RelationshipKind::Configures,
                        ],
                    )?;
                    apply_rolled_up_generic(tx, proj_nid, res_nid, RelationshipKind::Owns, &tbl_rolled)?;
                    if let Some(rnid) = role_nid {
                        apply_rolled_up_generic(tx, rnid, res_nid, RelationshipKind::Owns, &tbl_rolled)?;
                    }
                    // Also reconcile parent Database(s) of this Table.
                    for db_nid in lookup_table_parent_databases(tx, res_nid)? {
                        reconcile_project_uses_db(tx, proj_nid, role_nid, db_nid)?;
                    }
                }
                NodeKind::Database => {
                    reconcile_project_uses_db(tx, proj_nid, role_nid, res_nid)?;
                }
                _ => {}
            }
        }

        // 2. Reconcile cross-service `Project/Role -[:SERVICE_CALL]-> Project/Role` via `CALLS_ENDPOINT`.
        let mut target_projs: FxHashSet<i64> = FxHashSet::default();
        for &ep_nid in affected_ep_targets {
            if let Some(tp) = lookup_node_owner_project(tx, ep_nid)?
                && tp != proj_nid
            {
                target_projs.insert(tp);
            }
        }
        for dst_proj in target_projs {
            let rolled = collect_project_calls_endpoint_evidence(tx, proj_nid, dst_proj)?;
            apply_rolled_up_service_call(tx, proj_nid, dst_proj, &rolled)?;
            if let (Some(src_role), Some(dst_role)) = (role_nid, proj_to_role.get(&dst_proj).copied())
                && src_role != dst_role
            {
                apply_rolled_up_service_call(tx, src_role, dst_role, &rolled)?;
            }
        }
    }

    // 3. Reconcile `Type -[:READS_FROM|WRITES_TO]-> Table` for dirty types.
    for tid in affected_type_ids {
        let Some(type_nid) = lookup_nid_by_id(tx, tid)? else {
            continue;
        };
        reconcile_type_table_edges(tx, type_nid)?;
    }

    Ok(())
}

fn load_project_to_role_map(tx: &Transaction<'_>) -> Result<FxHashMap<i64, i64>> {
    let role_kinds = node_kinds_in_sql(PROJECT_ROLE_KINDS);
    let sql = format!(
        "SELECT e.to_id, e.from_id FROM edges e \
         JOIN nodes r ON r.nid = e.from_id \
         JOIN nodes p ON p.nid = e.to_id \
         WHERE e.kind = {} AND r.kind IN ({role_kinds}) AND p.kind = {}",
        RelationshipKind::BelongsTo.id(),
        NodeKind::Project.id()
    );
    let mut stmt = tx.prepare(&sql)?;
    let mut map = FxHashMap::default();
    for row in stmt.query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?)))? {
        let (proj_nid, role_nid) = row?;
        map.insert(proj_nid, role_nid);
    }
    Ok(map)
}

fn lookup_id_and_kind(tx: &Transaction<'_>, nid: i64) -> Result<Option<(String, NodeKind)>> {
    let mut stmt = tx.prepare_cached("SELECT id, kind FROM nodes WHERE nid = ?1")?;
    let mut rows = stmt.query(params![nid])?;
    if let Some(row) = rows.next()? {
        let id: String = row.get(0)?;
        let kid: i32 = row.get(1)?;
        return Ok(NodeKind::from_id(kid).map(|k| (id, k)));
    }
    Ok(None)
}

fn lookup_node_owner_project(tx: &Transaction<'_>, nid: i64) -> Result<Option<i64>> {
    let mut stmt = tx.prepare_cached(
        "SELECT p.nid FROM edges e1 \
         JOIN edges e2 ON e2.to_id = e1.to_id AND e2.kind = ?2 \
         JOIN nodes p ON p.nid = e2.from_id AND p.kind = ?3 \
         WHERE e1.from_id = ?1 AND e1.kind = ?4 LIMIT 1",
    )?;
    let mut rows = stmt.query(params![
        nid,
        RelationshipKind::Contains.id(),
        NodeKind::Project.id(),
        RelationshipKind::DeclaredIn.id(),
    ])?;
    if let Some(row) = rows.next()? {
        return Ok(Some(row.get(0)?));
    }
    Ok(None)
}

fn lookup_table_parent_databases(tx: &Transaction<'_>, tbl_nid: i64) -> Result<Vec<i64>> {
    let mut stmt = tx.prepare_cached(
        "SELECT DISTINCT db.nid FROM edges e1 \
         JOIN nodes db ON db.nid = e1.from_id AND db.kind = ?2 \
         WHERE e1.to_id = ?1 AND e1.kind = ?3 \
         UNION \
         SELECT DISTINCT db.nid FROM edges e1 \
         JOIN nodes sc ON sc.nid = e1.from_id AND sc.kind = ?4 \
         JOIN edges e2 ON e2.to_id = sc.nid AND e2.kind = ?3 \
         JOIN nodes db ON db.nid = e2.from_id AND db.kind = ?2 \
         WHERE e1.to_id = ?1 AND e1.kind = ?3",
    )?;
    let mut out = Vec::new();
    for row in stmt.query_map(
        params![
            tbl_nid,
            NodeKind::Database.id(),
            RelationshipKind::Contains.id(),
            NodeKind::DbSchema.id(),
        ],
        |r| r.get::<_, i64>(0),
    )? {
        out.push(row?);
    }
    Ok(out)
}

/// Collects live symbol-level evidence `(Function|Type|Query|File in proj_nid) -[rels]-> target_nid`.
fn collect_project_symbol_evidence_to_target(
    tx: &Transaction<'_>,
    proj_nid: i64,
    target_nid: i64,
    target_id: &str,
    rels: &[RelationshipKind],
) -> Result<RolledUpEvidenceProps> {
    let rel_sql = rel_kinds_in_sql(rels);
    let sym_sql = node_kinds_in_sql(&[
        NodeKind::Function,
        NodeKind::Type,
        NodeKind::Query,
        NodeKind::File,
    ]);
    let sql = format!(
        "SELECT DISTINCT s.id, e.kind FROM edges e \
         JOIN nodes s ON s.nid = e.from_id AND s.kind IN ({sym_sql}) \
         WHERE e.to_id = ?1 AND e.kind IN ({rel_sql}) \
           AND ( \
             EXISTS (SELECT 1 FROM edges pf WHERE pf.from_id = ?2 AND pf.to_id = s.nid AND pf.kind = {contains}) \
             OR EXISTS ( \
               SELECT 1 FROM edges df \
               JOIN edges pf ON pf.from_id = ?2 AND pf.to_id = df.to_id AND pf.kind = {contains} \
               WHERE df.from_id = s.nid AND df.kind = {decl} \
             ) \
           ) \
         ORDER BY s.id, e.kind",
        contains = RelationshipKind::Contains.id(),
        decl = RelationshipKind::DeclaredIn.id(),
    );
    let mut stmt = tx.prepare(&sql)?;
    let mut rolled = RolledUpEvidenceProps::default();
    for row in stmt.query_map(params![target_nid, proj_nid], |r| {
        Ok((r.get::<_, String>(0)?, r.get::<_, i32>(1)?))
    })? {
        let (src_id, rel_id) = row?;
        if let Some(rel) = RelationshipKind::from_id(rel_id) {
            let ident = RolledUpEvidenceProps::format_edge_identity(&src_id, rel, target_id);
            rolled.record(ident, DEFAULT_EVIDENCE_CAP);
        }
    }
    Ok(rolled)
}

fn collect_project_calls_endpoint_evidence(
    tx: &Transaction<'_>,
    src_proj: i64,
    dst_proj: i64,
) -> Result<RolledUpEvidenceProps> {
    let sql = format!(
        "SELECT DISTINCT fn.id, ep.id FROM edges ce \
         JOIN nodes fn ON fn.nid = ce.from_id \
         JOIN nodes ep ON ep.nid = ce.to_id AND ep.kind = {ep_kind} \
         JOIN edges df1 ON df1.from_id = fn.nid AND df1.kind = {decl} \
         JOIN edges pf1 ON pf1.from_id = ?1 AND pf1.to_id = df1.to_id AND pf1.kind = {contains} \
         JOIN edges df2 ON df2.from_id = ep.nid AND df2.kind = {decl} \
         JOIN edges pf2 ON pf2.from_id = ?2 AND pf2.to_id = df2.to_id AND pf2.kind = {contains} \
         WHERE ce.kind = {calls_ep} \
         ORDER BY fn.id, ep.id",
        ep_kind = NodeKind::Endpoint.id(),
        decl = RelationshipKind::DeclaredIn.id(),
        contains = RelationshipKind::Contains.id(),
        calls_ep = RelationshipKind::CallsEndpoint.id(),
    );
    let mut stmt = tx.prepare(&sql)?;
    let mut rolled = RolledUpEvidenceProps::default();
    for row in stmt.query_map(params![src_proj, dst_proj], |r| {
        Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
    })? {
        let (fn_id, ep_id) = row?;
        let ident = RolledUpEvidenceProps::format_edge_identity(
            &fn_id,
            RelationshipKind::CallsEndpoint,
            &ep_id,
        );
        rolled.record(ident, DEFAULT_EVIDENCE_CAP);
    }
    Ok(rolled)
}

fn reconcile_project_uses_db(
    tx: &Transaction<'_>,
    proj_nid: i64,
    role_nid: Option<i64>,
    db_nid: i64,
) -> Result<()> {
    let Some((db_id, _)) = lookup_id_and_kind(tx, db_nid)? else {
        return Ok(());
    };
    let mut rolled = collect_project_symbol_evidence_to_target(
        tx,
        proj_nid,
        db_nid,
        &db_id,
        &[
            RelationshipKind::UsesDb,
            RelationshipKind::Configures,
            RelationshipKind::QueriesDb,
            RelationshipKind::ReadsFrom,
            RelationshipKind::WritesTo,
        ],
    )?;

    // Also include symbol-level edges targeting Tables owned by `db_nid`.
    let tbl_sql = format!(
        "SELECT t.nid, t.id FROM edges e1 \
         JOIN nodes t ON t.nid = e1.to_id AND t.kind = {tbl} \
         WHERE e1.from_id = ?1 AND e1.kind = {contains} \
         UNION \
         SELECT t.nid, t.id FROM edges e1 \
         JOIN nodes sc ON sc.nid = e1.to_id AND sc.kind = {schema} \
         JOIN edges e2 ON e2.from_id = sc.nid AND e2.kind = {contains} \
         JOIN nodes t ON t.nid = e2.to_id AND t.kind = {tbl} \
         WHERE e1.from_id = ?1 AND e1.kind = {contains}",
        tbl = NodeKind::Table.id(),
        schema = NodeKind::DbSchema.id(),
        contains = RelationshipKind::Contains.id(),
    );
    let mut tbl_list: Vec<(i64, String)> = Vec::new();
    {
        let mut stmt = tx.prepare(&tbl_sql)?;
        for row in stmt.query_map(params![db_nid], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)))? {
            tbl_list.push(row?);
        }
    }
    for (tbl_nid, tbl_id) in tbl_list {
        let sub = collect_project_symbol_evidence_to_target(
            tx,
            proj_nid,
            tbl_nid,
            &tbl_id,
            &[
                RelationshipKind::ReadsFrom,
                RelationshipKind::WritesTo,
                RelationshipKind::PersistedIn,
                RelationshipKind::Configures,
            ],
        )?;
        rolled.merge_from(&sub, DEFAULT_EVIDENCE_CAP);
    }

    // Read existing `via`/`provider` metadata so package-inferred DB links are preserved.
    let existing_props: Option<String> = {
        let mut stmt = tx.prepare_cached(
            "SELECT json(properties) FROM edges WHERE from_id = ?1 AND to_id = ?2 AND kind = ?3 LIMIT 1",
        )?;
        let mut rows = stmt.query(params![proj_nid, db_nid, RelationshipKind::UsesDb.id()])?;
        if let Some(r) = rows.next()? {
            r.get(0)?
        } else {
            None
        }
    };
    let parsed_existing: UsesDbEdgeProps = existing_props
        .as_deref()
        .and_then(|s| serde_json::from_str::<UsesDbEdgeProps>(s).ok())
        .unwrap_or_default();
    let keep_if_empty = parsed_existing
        .via
        .as_deref()
        .is_some_and(|v| v.eq_ignore_ascii_case("package"));

    if rolled.is_empty() && !keep_if_empty {
        delete_edge(tx, proj_nid, db_nid, RelationshipKind::UsesDb)?;
        if let Some(rnid) = role_nid {
            delete_edge(tx, rnid, db_nid, RelationshipKind::UsesDb)?;
        }
        return Ok(());
    }

    let updated = UsesDbEdgeProps {
        via: parsed_existing.via,
        provider: parsed_existing.provider,
        rolled_up: rolled,
    };
    let props_json = serde_json::to_string(&EdgeData::UsesDb(updated).as_flat_properties()).ok();
    upsert_edge(tx, proj_nid, db_nid, RelationshipKind::UsesDb, props_json.as_deref())?;
    if let Some(rnid) = role_nid {
        upsert_edge(tx, rnid, db_nid, RelationshipKind::UsesDb, props_json.as_deref())?;
    }
    Ok(())
}

fn reconcile_type_table_edges(tx: &Transaction<'_>, type_nid: i64) -> Result<()> {
    for rel in [RelationshipKind::ReadsFrom, RelationshipKind::WritesTo] {
        // Delete old rolled-up `Type -[READS_FROM|WRITES_TO]-> Table` and re-aggregate from live methods.
        let mut stmt_del = tx.prepare_cached(
            "DELETE FROM edges WHERE from_id = ?1 AND kind = ?2 \
             AND to_id IN (SELECT nid FROM nodes WHERE kind = ?3)",
        )?;
        stmt_del.execute(params![type_nid, rel.id(), NodeKind::Table.id()])?;

        let sql = format!(
            "SELECT DISTINCT fn.id, t.nid, t.id, coalesce(json_extract(acc.properties, '$.operation'), '') \
             FROM edges hm \
             JOIN nodes fn ON fn.nid = hm.to_id AND fn.kind = {fn_kind} \
             JOIN edges acc ON acc.from_id = fn.nid AND acc.kind = ?2 \
             JOIN nodes t ON t.nid = acc.to_id AND t.kind = {tbl_kind} \
             WHERE hm.from_id = ?1 AND hm.kind = {has_method} \
             ORDER BY t.nid, fn.id",
            fn_kind = NodeKind::Function.id(),
            tbl_kind = NodeKind::Table.id(),
            has_method = RelationshipKind::HasMethod.id(),
        );
        let mut by_table: FxHashMap<i64, (RolledUpEvidenceProps, Option<String>)> = FxHashMap::default();
        {
            let mut stmt = tx.prepare(&sql)?;
            for row in stmt.query_map(params![type_nid, rel.id()], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, i64>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, String>(3)?,
                ))
            })? {
                let (fn_id, tbl_nid, tbl_id, op) = row?;
                let ident = RolledUpEvidenceProps::format_edge_identity(&fn_id, rel, &tbl_id);
                let entry = by_table.entry(tbl_nid).or_default();
                entry.0.record(ident, DEFAULT_EVIDENCE_CAP);
                if entry.1.is_none() && !op.is_empty() {
                    entry.1 = Some(op);
                }
            }
        }
        for (tbl_nid, (rolled, operation)) in by_table {
            let props = ce_ontology::DataAccessEdgeProps {
                operation,
                rolled_up: rolled,
                ..Default::default()
            };
            let json_str = serde_json::to_string(&EdgeData::DataAccess(props).as_flat_properties()).ok();
            upsert_edge(tx, type_nid, tbl_nid, rel, json_str.as_deref())?;
        }
    }
    Ok(())
}

fn apply_rolled_up_service_call(
    tx: &Transaction<'_>,
    from_nid: i64,
    to_nid: i64,
    rolled: &RolledUpEvidenceProps,
) -> Result<()> {
    if rolled.is_empty() {
        delete_edge(tx, from_nid, to_nid, RelationshipKind::ServiceCall)?;
    } else {
        let props = ServiceCallEdgeProps {
            rolled_up: rolled.clone(),
            ..Default::default()
        };
        let json_str = serde_json::to_string(&EdgeData::ServiceCall(props).as_flat_properties()).ok();
        upsert_edge(tx, from_nid, to_nid, RelationshipKind::ServiceCall, json_str.as_deref())?;
    }
    Ok(())
}

fn apply_rolled_up_generic(
    tx: &Transaction<'_>,
    from_nid: i64,
    to_nid: i64,
    kind: RelationshipKind,
    rolled: &RolledUpEvidenceProps,
) -> Result<()> {
    if rolled.is_empty() {
        delete_edge(tx, from_nid, to_nid, kind)?;
    } else {
        let json_str =
            serde_json::to_string(&EdgeData::RolledUp(rolled.clone()).as_flat_properties()).ok();
        upsert_edge(tx, from_nid, to_nid, kind, json_str.as_deref())?;
    }
    Ok(())
}

fn delete_edge(
    tx: &Transaction<'_>,
    from_nid: i64,
    to_nid: i64,
    kind: RelationshipKind,
) -> Result<()> {
    let mut stmt =
        tx.prepare_cached("DELETE FROM edges WHERE from_id = ?1 AND to_id = ?2 AND kind = ?3")?;
    stmt.execute(params![from_nid, to_nid, kind.id()])?;
    Ok(())
}

fn upsert_edge(
    tx: &Transaction<'_>,
    from_nid: i64,
    to_nid: i64,
    kind: RelationshipKind,
    props_json: Option<&str>,
) -> Result<()> {
    delete_edge(tx, from_nid, to_nid, kind)?;
    if let Some(pj) = props_json
        && !pj.is_empty()
        && pj != "{}"
    {
        let mut stmt = tx.prepare_cached(
            "INSERT INTO edges (from_id, to_id, kind, properties) VALUES (?1, ?2, ?3, jsonb(?4))",
        )?;
        stmt.execute(params![from_nid, to_nid, kind.id(), pj])?;
    } else {
        let mut stmt = tx.prepare_cached(
            "INSERT INTO edges (from_id, to_id, kind, properties) VALUES (?1, ?2, ?3, NULL)",
        )?;
        stmt.execute(params![from_nid, to_nid, kind.id()])?;
    }
    Ok(())
}

/// Recomputes `caller_loop_depth` and `effective_loop_depth` for dirty functions (and any
/// downstream `CALLS` callees whose propagated depth changes), matching `ComplexityPass`
/// (`MAX_LOOP_DEPTH_CAP = 8`) across untouched cross-file callers.
fn reconcile_caller_loop_depths(
    tx: &Transaction<'_>,
    surviving_dirty_nids: &FxHashSet<i64>,
) -> Result<()> {
    if surviving_dirty_nids.is_empty() {
        return Ok(());
    }
    const MAX_LOOP_DEPTH_CAP: i64 = 8;
    let fn_kind = NodeKind::Function.id();
    let calls_rel = RelationshipKind::Calls.id();

    let mut stmt_fn = tx.prepare_cached(
        "SELECT CAST(COALESCE(json_extract(properties, '$.caller_loop_depth'), 0) AS INTEGER), \
                CAST(COALESCE(json_extract(properties, '$.effective_loop_depth'), 0) AS INTEGER) \
         FROM nodes WHERE nid = ?1 AND kind = ?2",
    )?;
    let mut stmt_max_caller = tx.prepare_cached(
        "SELECT COALESCE(MAX(CAST(COALESCE(json_extract(c.properties, '$.effective_loop_depth'), 0) AS INTEGER)), 0) \
         FROM edges e \
         JOIN nodes c ON c.nid = e.from_id AND c.kind = ?2 \
         WHERE e.to_id = ?1 AND e.kind = ?3 AND e.from_id != ?1",
    )?;
    let mut stmt_callees = tx.prepare_cached(
        "SELECT e.to_id FROM edges e \
         JOIN nodes dst ON dst.nid = e.to_id AND dst.kind = ?2 \
         WHERE e.from_id = ?1 AND e.kind = ?3 AND e.to_id != ?1",
    )?;
    let mut stmt_upd = tx.prepare_cached(
        "UPDATE nodes \
         SET properties = jsonb_set(properties, '$.caller_loop_depth', ?2, '$.effective_loop_depth', ?3) \
         WHERE nid = ?1",
    )?;

    let mut frontier: Vec<i64> = surviving_dirty_nids.iter().copied().collect();
    for _ in 0..MAX_LOOP_DEPTH_CAP {
        if frontier.is_empty() {
            break;
        }
        let mut next_frontier: FxHashSet<i64> = FxHashSet::default();
        for fn_nid in frontier {
            let mut rows = stmt_fn.query(params![fn_nid, fn_kind])?;
            let Some(row) = rows.next()? else {
                continue;
            };
            let cur_in: i64 = row.get(0)?;
            let cur_eff: i64 = row.get(1)?;
            drop(rows);

            let local_depth = (cur_eff - cur_in).max(0);
            let max_caller_eff: i64 =
                stmt_max_caller.query_row(params![fn_nid, fn_kind, calls_rel], |r| r.get(0))?;
            let new_in = max_caller_eff.clamp(0, MAX_LOOP_DEPTH_CAP);
            let new_eff = (local_depth + new_in).min(MAX_LOOP_DEPTH_CAP);
            if new_in != cur_in || new_eff != cur_eff {
                stmt_upd.execute(params![fn_nid, new_in, new_eff])?;
                for callee_row in
                    stmt_callees.query_map(params![fn_nid, fn_kind, calls_rel], |r| r.get::<_, i64>(0))?
                {
                    next_frontier.insert(callee_row?);
                }
            }
        }
        frontier = next_frontier.into_iter().collect();
    }
    Ok(())
}

/// Recomputes `(Database)-[:ACCESSED_BY]->(Query)` and `(Query|Database)-[:TRANSITIVELY_CALLS]->(Function)`
/// for dirty queries and affected databases, matching `DerivedEdgesPass`.
fn reconcile_query_and_sink_derived_edges(
    tx: &Transaction<'_>,
    surviving_dirty_nids: &FxHashSet<i64>,
    affected_resources: &FxHashSet<i64>,
) -> Result<()> {
    const MAX_SINK_CALLER_DEPTH: usize = 8;
    const MAX_CALLERS_PER_SINK: usize = 256;

    let mut dirty_queries: Vec<i64> = Vec::new();
    for &nid in surviving_dirty_nids {
        if let Some((_, NodeKind::Query)) = lookup_id_and_kind(tx, nid)? {
            dirty_queries.push(nid);
        }
    }

    let mut affected_dbs: FxHashSet<i64> = FxHashSet::default();
    for &rid in affected_resources {
        if let Some((_, kind)) = lookup_id_and_kind(tx, rid)? {
            match kind {
                NodeKind::Database => {
                    affected_dbs.insert(rid);
                }
                NodeKind::Table => {
                    for db_nid in lookup_table_parent_databases(tx, rid)? {
                        affected_dbs.insert(db_nid);
                    }
                }
                _ => {}
            }
        }
    }

    // 1. Link `(Database)-[:ACCESSED_BY]->(Query)` for dirty queries touching tables in that DB.
    if !dirty_queries.is_empty() {
        let mut stmt_qtbl = tx.prepare_cached(&format!(
            "SELECT DISTINCT e.to_id FROM edges e \
             JOIN nodes t ON t.nid = e.to_id AND t.kind = {} \
             WHERE e.from_id = ?1 AND e.kind IN ({})",
            NodeKind::Table.id(),
            rel_kinds_in_sql(&[RelationshipKind::ReadsFrom, RelationshipKind::WritesTo]),
        ))?;
        for &qnid in &dirty_queries {
            for row in stmt_qtbl.query_map(params![qnid], |r| r.get::<_, i64>(0))? {
                let tbl_nid = row?;
                for db_nid in lookup_table_parent_databases(tx, tbl_nid)? {
                    upsert_edge(tx, db_nid, qnid, RelationshipKind::AccessedBy, None)?;
                    affected_dbs.insert(db_nid);
                }
            }
        }
    }

    // 2. Recompute `(sink)-[:TRANSITIVELY_CALLS]->(Function)` for dirty queries and affected DBs.
    let fn_kind = NodeKind::Function.id();
    let calls_rel = RelationshipKind::Calls.id();
    let queries_db_rel = RelationshipKind::QueriesDb.id();
    let tc_rel = RelationshipKind::TransitivelyCalls.id();
    let accessed_by_rel = RelationshipKind::AccessedBy.id();
    let direct_db_rels = rel_kinds_in_sql(&[
        RelationshipKind::QueriesDb,
        RelationshipKind::ReadsFrom,
        RelationshipKind::WritesTo,
        RelationshipKind::UsesDb,
    ]);

    let mut stmt_del_tc = tx.prepare_cached(
        "DELETE FROM edges WHERE from_id = ?1 AND kind = ?2",
    )?;
    let mut stmt_q_direct = tx.prepare_cached(
        "SELECT DISTINCT e.from_id FROM edges e \
         JOIN nodes fn ON fn.nid = e.from_id AND fn.kind = ?2 \
         WHERE e.to_id = ?1 AND e.kind = ?3",
    )?;
    let mut stmt_db_direct = tx.prepare_cached(&format!(
        "SELECT DISTINCT e.from_id FROM edges e \
         JOIN nodes fn ON fn.nid = e.from_id AND fn.kind = ?2 \
         WHERE e.to_id = ?1 AND e.kind IN ({direct_db_rels}) \
         UNION \
         SELECT DISTINCT qe.from_id FROM edges acc \
         JOIN nodes q ON q.nid = acc.to_id AND q.kind = {q_kind} \
         JOIN edges qe ON qe.to_id = q.nid AND qe.kind = {queries_db_rel} \
         JOIN nodes fn ON fn.nid = qe.from_id AND fn.kind = ?2 \
         WHERE acc.from_id = ?1 AND acc.kind = {accessed_by_rel}",
        q_kind = NodeKind::Query.id(),
    ))?;
    let mut stmt_callers = tx.prepare_cached(
        "SELECT DISTINCT e.from_id FROM edges e \
         JOIN nodes fn ON fn.nid = e.from_id AND fn.kind = ?2 \
         WHERE e.to_id = ?1 AND e.kind = ?3",
    )?;

    let mut sinks: Vec<(i64, bool)> = Vec::new();
    for qnid in dirty_queries {
        sinks.push((qnid, false));
    }
    for db_nid in affected_dbs {
        sinks.push((db_nid, true));
    }

    for (sink_nid, is_db) in sinks {
        stmt_del_tc.execute(params![sink_nid, tc_rel])?;
        let mut visited: FxHashSet<i64> = FxHashSet::default();
        let mut frontier: Vec<(i64, usize)> = Vec::new();
        if is_db {
            for row in stmt_db_direct.query_map(params![sink_nid, fn_kind], |r| r.get::<_, i64>(0))? {
                let fn_nid = row?;
                if visited.insert(fn_nid) {
                    frontier.push((fn_nid, 1));
                }
            }
        } else {
            for row in stmt_q_direct
                .query_map(params![sink_nid, fn_kind, queries_db_rel], |r| r.get::<_, i64>(0))?
            {
                let fn_nid = row?;
                if visited.insert(fn_nid) {
                    frontier.push((fn_nid, 1));
                }
            }
        }
        let mut cursor = 0usize;
        while cursor < frontier.len() && visited.len() < MAX_CALLERS_PER_SINK {
            let (fn_nid, depth) = frontier[cursor];
            cursor += 1;
            if depth >= MAX_SINK_CALLER_DEPTH {
                continue;
            }
            for row in stmt_callers
                .query_map(params![fn_nid, fn_kind, calls_rel], |r| r.get::<_, i64>(0))?
            {
                let caller = row?;
                if visited.insert(caller) {
                    if visited.len() >= MAX_CALLERS_PER_SINK {
                        break;
                    }
                    frontier.push((caller, depth + 1));
                }
            }
        }
        for fn_nid in visited {
            upsert_edge(tx, sink_nid, fn_nid, RelationshipKind::TransitivelyCalls, None)?;
        }
    }
    Ok(())
}

/// Removes shared Layer 4 resources whose incoming symbol-level evidence count dropped to zero.
fn prune_orphaned_l4_resources(
    tx: &Transaction<'_>,
    affected_resources: &FxHashSet<i64>,
) -> Result<usize> {
    if affected_resources.is_empty() {
        return Ok(0);
    }
    let evidence_rels = rel_kinds_in_sql(&[
        RelationshipKind::ServiceCall,
        RelationshipKind::CallsEndpoint,
        RelationshipKind::PublishesTo,
        RelationshipKind::Publishes,
        RelationshipKind::Produces,
        RelationshipKind::SubscribesTo,
        RelationshipKind::Subscribes,
        RelationshipKind::Consumes,
        RelationshipKind::Handles,
        RelationshipKind::ReadsFrom,
        RelationshipKind::WritesTo,
        RelationshipKind::QueriesDb,
        RelationshipKind::PersistedIn,
        RelationshipKind::Configures,
        RelationshipKind::UsesDb,
        RelationshipKind::ReadsCache,
        RelationshipKind::WritesCache,
        RelationshipKind::InvalidatesCache,
        RelationshipKind::ExecutesInTx,
        RelationshipKind::GuardedBy,
        RelationshipKind::Calls,
        RelationshipKind::ExposedBy,
        RelationshipKind::Triggers,
    ]);
    let reverse_evidence_rels = rel_kinds_in_sql(&[
        RelationshipKind::Triggers,
        RelationshipKind::ExposedBy,
    ]);
    let sym_kinds = node_kinds_in_sql(&[
        NodeKind::Function,
        NodeKind::Type,
        NodeKind::File,
        NodeKind::Query,
        NodeKind::Endpoint,
        NodeKind::Procedure,
    ]);
    let check_sql = format!(
        "SELECT EXISTS ( \
           SELECT 1 FROM edges e \
           JOIN nodes src ON src.nid = e.from_id AND src.kind IN ({sym_kinds}) \
           WHERE e.to_id = ?1 AND e.kind IN ({evidence_rels}) \
         ) OR EXISTS ( \
           SELECT 1 FROM edges e \
           JOIN nodes dst ON dst.nid = e.to_id AND dst.kind IN ({sym_kinds}) \
           WHERE e.from_id = ?1 AND e.kind IN ({reverse_evidence_rels}) \
         )"
    );
    let mut stmt_check = tx.prepare(&check_sql)?;
    let mut pruned = 0usize;

    for &res_nid in affected_resources {
        let Some((_, kind)) = lookup_id_and_kind(tx, res_nid)? else {
            continue;
        };
        if !matches!(
            kind,
            NodeKind::ExternalService
                | NodeKind::Table
                | NodeKind::Topic
                | NodeKind::Query
                | NodeKind::Procedure
                | NodeKind::Cache
                | NodeKind::Transaction
                | NodeKind::Policy
                | NodeKind::Job
                | NodeKind::Message
        ) {
            continue;
        }
        let has_live_evidence: i64 = stmt_check.query_row(params![res_nid], |r| r.get(0))?;
        if has_live_evidence == 0 {
            delete_node_and_edges(tx, res_nid)?;
            pruned += 1;
        }
    }

    Ok(pruned)
}

fn rebuild_taxonomy_from_db(tx: &Transaction<'_>) -> Result<(usize, usize, Taxonomy)> {
    let mut total_nodes = 0usize;
    let mut nodes_stats: Vec<NodeKindStats> = Vec::new();
    {
        let mut stmt = tx.prepare("SELECT kind, COUNT(*) FROM nodes GROUP BY kind")?;
        let mut rows: Vec<(i32, String, u64)> = Vec::new();
        for row in stmt.query_map([], |r| Ok((r.get::<_, i32>(0)?, r.get::<_, i64>(1)?)))? {
            let (kid, cnt_i64) = row?;
            let cnt = cnt_i64.max(0) as u64;
            total_nodes += cnt as usize;
            if let Some(label) = decode_node_kind(kid) {
                rows.push((kid, label.to_owned(), cnt));
            }
        }
        rows.sort_by(|a, b| b.2.cmp(&a.2).then_with(|| a.1.cmp(&b.1)));
        for (kind_id, kind, count) in rows {
            nodes_stats.push(NodeKindStats {
                kind,
                kind_id,
                count,
                sample_properties: Vec::new(),
            });
        }
    }

    let mut total_edges = 0usize;
    let mut rel_stats: Vec<RelationshipKindStats> = Vec::new();
    {
        let mut stmt = tx.prepare("SELECT kind, COUNT(*) FROM edges GROUP BY kind")?;
        let mut rows: Vec<(i32, String, u64)> = Vec::new();
        for row in stmt.query_map([], |r| Ok((r.get::<_, i32>(0)?, r.get::<_, i64>(1)?)))? {
            let (kid, cnt_i64) = row?;
            let cnt = cnt_i64.max(0) as u64;
            total_edges += cnt as usize;
            if let Some(label) = decode_rel_kind(kid) {
                rows.push((kid, label.to_owned(), cnt));
            }
        }
        rows.sort_by(|a, b| b.2.cmp(&a.2).then_with(|| a.1.cmp(&b.1)));
        for (kind_id, kind, count) in rows {
            rel_stats.push(RelationshipKindStats {
                kind,
                kind_id,
                count,
            });
        }
    }

    let mut triples: Vec<TaxonomyTriple> = Vec::new();
    {
        let mut stmt = tx.prepare(
            "SELECT s.kind, e.kind, t.kind, COUNT(*) \
             FROM edges e \
             JOIN nodes s ON s.nid = e.from_id \
             JOIN nodes t ON t.nid = e.to_id \
             GROUP BY s.kind, e.kind, t.kind",
        )?;
        for row in stmt.query_map([], |r| {
            Ok((
                r.get::<_, i32>(0)?,
                r.get::<_, i32>(1)?,
                r.get::<_, i32>(2)?,
                r.get::<_, i64>(3)?,
            ))
        })? {
            let (sk, rk, tk, cnt_i64) = row?;
            let cnt = cnt_i64.max(0) as u64;
            if let (Some(sl), Some(rl), Some(tl)) =
                (decode_node_kind(sk), decode_rel_kind(rk), decode_node_kind(tk))
            {
                triples.push(TaxonomyTriple {
                    from_kind: sl.to_owned(),
                    relationship: rl.to_owned(),
                    to_kind: tl.to_owned(),
                    count: cnt,
                });
            }
        }
        triples.sort_by(|a, b| {
            b.count
                .cmp(&a.count)
                .then_with(|| a.from_kind.cmp(&b.from_kind))
                .then_with(|| a.relationship.cmp(&b.relationship))
                .then_with(|| a.to_kind.cmp(&b.to_kind))
        });
    }

    Ok((
        total_nodes,
        total_edges,
        Taxonomy {
            total_nodes: total_nodes as u64,
            total_edges: total_edges as u64,
            node_kinds: nodes_stats,
            relationship_kinds: rel_stats,
            triples,
            relationship_properties: Vec::new(),
        },
    ))
}
