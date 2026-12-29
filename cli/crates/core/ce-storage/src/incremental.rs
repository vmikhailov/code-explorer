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
    /// Optional `--key-index extended` per-file keys for dirty files.
    pub extended_file_keys: FxHashMap<String, crate::graph_grep::FileExtendedKeys>,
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
        let mut tax = TaxonomyDelta::load(&tx)?;

        // 1. Identify all existing file-owned nodes belonging to `dirty_file_paths`.
        let old_dirty = collect_old_dirty_file_nodes(&tx, &delta.dirty_file_paths)?;
        for (&nid, (_, kind)) in &old_dirty {
            tax.register_nid_kind(nid, kind.id());
        }
        let old_dirty_nids: FxHashSet<i64> = old_dirty.keys().copied().collect();

        // 2. Snapshot affected shared L4 resources, owning projects, endpoint targets, and
        //    pre-existing `(Query|Database)-[:TRANSITIVELY_CALLS]->(dirty_fn)` sinks BEFORE mutating edges.
        let PreMutationAffected {
            resources: mut affected_resources,
            projects: mut affected_projects,
            ep_targets: mut affected_ep_targets,
            tc_sinks: affected_tc_sinks,
        } = collect_pre_mutation_affected(&tx, &old_dirty_nids)?;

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
        let mut new_member_by_stem: FxHashMap<&str, Option<i64>> = FxHashMap::default();

        for node in &delta.upserted_nodes {
            if let Some((existing_nid, existing_kind_id, existing_name)) =
                lookup_node_meta_by_id(&tx, &node.id)?
            {
                id_to_nid.insert(node.id.clone(), existing_nid);
                tax.register_nid_kind(existing_nid, existing_kind_id);
                if node.owned_by_dirty_files {
                    update_existing_node(
                        &tx,
                        existing_nid,
                        existing_kind_id,
                        &existing_name,
                        node,
                        &empty_jsonb,
                        &mut tax,
                    )?;
                    surviving_dirty_nids.insert(existing_nid);
                    stats.nodes_updated += 1;
                } else if node.update_properties_only {
                    update_existing_node_properties(&tx, existing_nid, node, &empty_jsonb)?;
                    stats.nodes_updated += 1;
                    if is_shared_l4_resource_kind(node.kind) || node.kind == NodeKind::Type {
                        affected_resources.insert(existing_nid);
                    }
                } else if is_shared_l4_resource_kind(node.kind) || node.kind == NodeKind::Type {
                    affected_resources.insert(existing_nid);
                }
            } else {
                let nid = next_nid;
                next_nid += 1;
                insert_new_node(&tx, nid, node, &empty_jsonb, &mut tax)?;
                id_to_nid.insert(node.id.clone(), nid);
                if node.owned_by_dirty_files {
                    surviving_dirty_nids.insert(nid);
                    new_dirty_nids.insert(nid);
                    if node.kind == NodeKind::Member
                        && let Some((stem, _)) = node.id.rsplit_once('@')
                    {
                        new_member_by_stem
                            .entry(stem)
                            .and_modify(|slot| *slot = None)
                            .or_insert(Some(nid));
                    }
                } else if is_shared_l4_resource_kind(node.kind) || node.kind == NodeKind::Type {
                    affected_resources.insert(nid);
                }
                stats.nodes_inserted += 1;
            }
        }

        let dirty_file_nids: Vec<i64> = surviving_dirty_nids
            .iter()
            .copied()
            .filter(|nid| {
                old_dirty
                    .get(nid)
                    .is_some_and(|(_, k)| *k == NodeKind::File)
            })
            .collect();
        let dirty_file_in = if dirty_file_nids.is_empty() {
            "-1".to_owned()
        } else {
            dirty_file_nids
                .iter()
                .map(i64::to_string)
                .collect::<Vec<_>>()
                .join(",")
        };

        // 4. Delete vanished file-owned nodes (and all their incident edges + FTS entries).
        //    When a dirty `Member` simply shifted line numbers (`mb:<hash>:Type.field@43` ->
        //    `mb:<hash>:Type.field@46`), migrate any untouched cross-file `ACCESSED_BY` edges
        //    (e.g. sibling Go package files / C# partial classes) to the relocated `Member` NID
        //    before deleting the old NID.
        {
            let sql_xfile_member_acc = format!(
                "SELECT e.to_id, e.properties FROM edges e \
                 WHERE e.from_id = ?1 AND e.kind = {acc} \
                   AND EXISTS ( \
                     SELECT 1 FROM edges d \
                     WHERE d.from_id = e.to_id AND d.kind = {decl} \
                       AND d.to_id NOT IN ({dirty_file_in}) \
                   )",
                acc = RelationshipKind::AccessedBy.id(),
                decl = RelationshipKind::DeclaredIn.id(),
            );
            let sql_ep_has_untouched_handler = format!(
                "SELECT 1 FROM edges e \
                 WHERE e.from_id = ?1 AND e.kind IN ({ep_h_rels}) \
                   AND EXISTS ( \
                     SELECT 1 FROM edges d \
                     WHERE d.from_id = e.to_id AND d.kind = {decl} \
                       AND d.to_id NOT IN ({dirty_file_in}) \
                   ) LIMIT 1",
                ep_h_rels = rel_kinds_in_sql(&[
                    RelationshipKind::Triggers,
                    RelationshipKind::ExposedBy,
                    RelationshipKind::ImplementedBy,
                ]),
                decl = RelationshipKind::DeclaredIn.id(),
            );
            let mut stmt_ep_shared = tx.prepare(&sql_ep_has_untouched_handler)?;
            let mut stmt_xacc = tx.prepare(&sql_xfile_member_acc)?;
            let mut stmt_ins_raw = tx.prepare_cached(
                "INSERT INTO edges (from_id, to_id, kind, properties) VALUES (?1, ?2, ?3, ?4)",
            )?;
            let acc_kind = RelationshipKind::AccessedBy.id();
            for &old_nid in &old_dirty_nids {
                if !surviving_dirty_nids.contains(&old_nid) {
                    // Never delete a multi-file shared `Endpoint` that still has live handlers
                    // in untouched files; instead treat it as surviving so Step 5 strips only its
                    // dirty-file edges.
                    if matches!(old_dirty.get(&old_nid), Some((_, NodeKind::Endpoint)))
                        && stmt_ep_shared.exists(params![old_nid])?
                    {
                        surviving_dirty_nids.insert(old_nid);
                        continue;
                    }
                    if let Some((old_id, NodeKind::Member)) = old_dirty.get(&old_nid)
                        && let Some((stem, _)) = old_id.rsplit_once('@')
                        && let Some(Some(new_mb_nid)) = new_member_by_stem.get(stem).copied()
                    {
                        let migrated: Vec<(i64, Option<Vec<u8>>)> = stmt_xacc
                            .query_map(params![old_nid], |r| Ok((r.get(0)?, r.get(1)?)))?
                            .filter_map(std::result::Result::ok)
                            .collect();
                        for (to_nid, props_blob) in migrated {
                            stmt_ins_raw.execute(params![new_mb_nid, to_nid, acc_kind, props_blob])?;
                            tax.on_edge_inserted(&tx, new_mb_nid, acc_kind, to_nid)?;
                        }
                    }
                    delete_node_and_edges(&tx, old_nid, &mut tax)?;
                    stats.nodes_deleted += 1;
                }
            }
        }

        // 5. Clear old outgoing edges (and mirror/derived inbound edges) of surviving dirty nodes
        //    while preserving ALL inbound `CALLS`/`USES_TYPE`/`IMPORTS`/`INHERITS_FROM`/`IMPLEMENTS`
        //    edges from untouched files, AND preserving cross-file `HAS_METHOD`/`HAS_MEMBER`,
        //    `Member -[:ACCESSED_BY]-> untouched Function`, and multi-file shared `Endpoint`
        //    handler edges (`TRIGGERS`/`EXPOSED_BY`/`IMPLEMENTED_BY`/`DECLARED_IN`).
        if !surviving_dirty_nids.is_empty() {
            let mirror_in_rels = rel_kinds_in_sql(&[
                RelationshipKind::CalledBy,
                RelationshipKind::AccessedBy,
                RelationshipKind::PublishedBy,
                RelationshipKind::SubscribedBy,
                RelationshipKind::TransitivelyCalls,
                RelationshipKind::TargetedBy,
            ]);
            let cross_file_member_rels =
                rel_kinds_in_sql(&[RelationshipKind::HasMethod, RelationshipKind::HasMember]);
            let ep_preserve_rels = rel_kinds_in_sql(&[
                RelationshipKind::Triggers,
                RelationshipKind::ExposedBy,
                RelationshipKind::ImplementedBy,
            ]);
            let sql_del_out_plain =
                "DELETE FROM edges WHERE from_id = ?1 RETURNING from_id, kind, to_id";
            let sql_del_out_type = format!(
                "DELETE FROM edges WHERE from_id = ?1 AND ( \
                   kind NOT IN ({cross_file_member_rels}) \
                   OR NOT EXISTS ( \
                     SELECT 1 FROM edges d \
                     WHERE d.from_id = edges.to_id AND d.kind = {decl} \
                       AND d.to_id NOT IN ({dirty_file_in}) \
                   ) \
                 ) RETURNING from_id, kind, to_id",
                decl = RelationshipKind::DeclaredIn.id(),
            );
            let sql_del_out_member = format!(
                "DELETE FROM edges WHERE from_id = ?1 AND ( \
                   kind != {acc} \
                   OR NOT EXISTS ( \
                     SELECT 1 FROM edges d \
                     WHERE d.from_id = edges.to_id AND d.kind = {decl} \
                       AND d.to_id NOT IN ({dirty_file_in}) \
                   ) \
                 ) RETURNING from_id, kind, to_id",
                acc = RelationshipKind::AccessedBy.id(),
                decl = RelationshipKind::DeclaredIn.id(),
            );
            let sql_del_out_endpoint = format!(
                "DELETE FROM edges WHERE from_id = ?1 AND NOT ( \
                   (kind = {decl} AND edges.to_id NOT IN ({dirty_file_in})) \
                   OR (kind IN ({ep_preserve_rels}) \
                       AND EXISTS ( \
                         SELECT 1 FROM edges d \
                         WHERE d.from_id = edges.to_id AND d.kind = {decl} \
                           AND d.to_id NOT IN ({dirty_file_in}) \
                       )) \
                 ) RETURNING from_id, kind, to_id",
                decl = RelationshipKind::DeclaredIn.id(),
            );
            let sql_del_mirror = format!(
                "DELETE FROM edges WHERE to_id = ?1 AND kind IN ({mirror_in_rels}) RETURNING from_id, kind, to_id"
            );
            let sql_del_shared_decl = format!(
                "DELETE FROM edges WHERE to_id = ?1 AND kind = {decl} \
                 AND EXISTS (SELECT 1 FROM nodes s WHERE s.nid = edges.from_id AND s.kind IN ({q_kind}, {ep_kind})) \
                 RETURNING from_id, kind, to_id",
                decl = RelationshipKind::DeclaredIn.id(),
                q_kind = NodeKind::Query.id(),
                ep_kind = NodeKind::EntryPoint.id(),
            );
            let sql_del_ep_in = format!(
                "DELETE FROM edges WHERE to_id = ?1 AND kind IN ({ep_rels}) \
                 AND EXISTS (SELECT 1 FROM nodes s WHERE s.nid = edges.from_id AND s.kind = {ep_kind}) \
                 RETURNING from_id, kind, to_id",
                ep_rels = rel_kinds_in_sql(&[
                    RelationshipKind::Triggers,
                    RelationshipKind::ImplementedBy,
                ]),
                ep_kind = NodeKind::EntryPoint.id(),
            );
            for &nid in &surviving_dirty_nids {
                if !new_dirty_nids.contains(&nid) {
                    let old_kind = old_dirty.get(&nid).map(|(_, k)| *k);
                    let del_sql = match old_kind {
                        Some(NodeKind::Type) => sql_del_out_type.as_str(),
                        Some(NodeKind::Member) => sql_del_out_member.as_str(),
                        Some(NodeKind::Endpoint) => sql_del_out_endpoint.as_str(),
                        _ => sql_del_out_plain,
                    };
                    tax.delete_edges_returning(&tx, del_sql, params![nid])?;
                    tax.delete_edges_returning(&tx, &sql_del_mirror, params![nid])?;
                    if old_kind == Some(NodeKind::File) {
                        tax.delete_edges_returning(&tx, &sql_del_shared_decl, params![nid])?;
                    } else if old_kind == Some(NodeKind::Function) {
                        tax.delete_edges_returning(&tx, &sql_del_ep_in, params![nid])?;
                    }
                }
            }
        }

        // 6. Insert new edges from `delta.upserted_edges` (deduplicating `(from, kind, to)`).
        let mut inserted_edge_keys: FxHashSet<(i64, i32, i64)> = FxHashSet::default();
        {
            let sql_del_dup =
                "DELETE FROM edges WHERE from_id = ?1 AND to_id = ?2 AND kind = ?3 RETURNING from_id, kind, to_id";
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
                tax.delete_edges_returning(&tx, sql_del_dup, params![from_nid, to_nid, kind_id])?;
                if let Some(ref pjson) = edge.properties_json
                    && !pjson.is_empty()
                    && pjson != "{}"
                {
                    stmt_props.execute(params![from_nid, to_nid, kind_id, pjson.as_str()])?;
                    tax.record_edge_props(Some(pjson.as_str()));
                } else {
                    stmt_plain.execute(params![from_nid, to_nid, kind_id])?;
                }
                tax.on_edge_inserted(&tx, from_nid, kind_id, to_nid)?;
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

        // 6c. Re-project handler `CALLS`/`PASSES_LITERAL`/`DECLARES` edges onto any surviving
        //     multi-file shared `Endpoint` that still links to untouched handlers.
        let surviving_ep_nids: Vec<i64> = surviving_dirty_nids
            .iter()
            .copied()
            .filter(|nid| {
                old_dirty
                    .get(nid)
                    .is_some_and(|(_, k)| *k == NodeKind::Endpoint)
            })
            .collect();
        reconcile_shared_endpoint_projections(&tx, &surviving_ep_nids, &mut tax)?;

        // 7. Evidence-driven L5 reconciliation:
        //    7a. Prune orphaned Tier-2 shared `Query` & `EntryPoint` nodes FIRST (expanding
        //        `affected_resources` with any `Table`/`Database` targets they touched) so
        //        rolled-up evidence (`OWNS`/`USES_DB`) and Tier-3 resource pruning never see
        //        stale edges from a dead `Query`.
        let pruned_tier2 =
            prune_orphaned_queries_and_entrypoints(&tx, &mut affected_resources, &mut tax)?;
        //    7b. Recompute rolled-up edges from live symbol-level edges for every affected
        //        `(Project/Role, Resource)`, reconcile transitive sinks, and prune Tier-3 orphans.
        reconcile_rolled_up_evidence(
            &tx,
            &affected_projects,
            &affected_resources,
            &affected_ep_targets,
            &delta.affected_type_ids,
            &dirty_file_in,
            &mut tax,
        )?;
        reconcile_query_and_sink_derived_edges(
            &tx,
            &surviving_dirty_nids,
            &affected_resources,
            &affected_tc_sinks,
            &mut tax,
        )?;
        stats.orphan_resources_pruned =
            pruned_tier2 + prune_orphaned_l4_resources(&tx, &affected_resources, &mut tax)?;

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

        let (total_nodes, total_edges, taxonomy) = tax.finish(&tx)?;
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

        crate::graph_grep::refresh_file_cards_for_paths(
            &tx,
            &delta.dirty_file_paths,
            &delta.deleted_file_paths,
            &delta.extended_file_keys,
        )?;

        tx.commit()?;
        stats.elapsed_ms = started.elapsed().as_millis() as u64;
        Ok(stats)
    }

    /// Atomically replaces all Layer 5 `:Cluster` nodes and their outgoing edges in `graph.db`
    /// while maintaining `LogicalStructure`, `identifier_fts`, and `taxonomy_v2_json` in a single
    /// WAL transaction. Used by incremental scans to guarantee 0-diff parity with full scans.
    pub fn replace_l5_clusters(
        db_path: &Path,
        nodes: &[DeltaNode],
        edges: &[DeltaEdge],
    ) -> Result<(usize, usize)> {
        let mut conn = open_rw(db_path)?;
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let mut tax = TaxonomyDelta::load(&tx)?;

        // 1. Delete all existing `:Cluster` nodes and their incident edges.
        let old_cluster_nids: Vec<i64> = {
            let mut stmt = tx.prepare("SELECT nid FROM nodes WHERE kind = ?1")?;
            let rows = stmt.query_map(params![NodeKind::Cluster.id()], |r| r.get::<_, i64>(0))?;
            let mut out = Vec::new();
            for row in rows {
                out.push(row?);
            }
            out
        };
        for nid in old_cluster_nids {
            tax.register_nid_kind(nid, NodeKind::Cluster.id());
            delete_node_and_edges(&tx, nid, &mut tax)?;
        }

        // 2. If no clusters remain, prune `LogicalStructure` if it has no other children (Domain/BoundedContext).
        if nodes.is_empty() {
            let logical_nids: Vec<i64> = {
                let mut stmt = tx.prepare("SELECT nid FROM nodes WHERE kind = ?1")?;
                let rows =
                    stmt.query_map(params![NodeKind::LogicalStructure.id()], |r| r.get::<_, i64>(0))?;
                let mut out = Vec::new();
                for row in rows {
                    out.push(row?);
                }
                out
            };
            for lnid in logical_nids {
                let child_count: i64 = tx.query_row(
                    "SELECT COUNT(*) FROM edges WHERE from_id = ?1",
                    params![lnid],
                    |r| r.get(0),
                )?;
                if child_count == 0 {
                    tax.register_nid_kind(lnid, NodeKind::LogicalStructure.id());
                    delete_node_and_edges(&tx, lnid, &mut tax)?;
                }
            }
        } else {
            let empty_jsonb: Vec<u8> = tx.query_row("SELECT jsonb('{}')", [], |r| r.get(0))?;
            let mut next_nid: i64 =
                tx.query_row("SELECT COALESCE(MAX(nid), 0) + 1 FROM nodes", [], |r| r.get(0))?;
            let mut id_to_nid: FxHashMap<String, i64> = FxHashMap::default();

            for node in nodes {
                if let Some((existing_nid, existing_kind_id, _)) =
                    lookup_node_meta_by_id(&tx, &node.id)?
                {
                    id_to_nid.insert(node.id.clone(), existing_nid);
                    tax.register_nid_kind(existing_nid, existing_kind_id);
                    if node.kind == NodeKind::Cluster {
                        update_existing_node_properties(&tx, existing_nid, node, &empty_jsonb)?;
                    }
                } else {
                    let nid = next_nid;
                    next_nid += 1;
                    insert_new_node(&tx, nid, node, &empty_jsonb, &mut tax)?;
                    id_to_nid.insert(node.id.clone(), nid);
                }
            }

            for edge in edges {
                let Some(from_nid) = resolve_or_lookup_nid(&tx, &mut id_to_nid, &edge.from_id)?
                else {
                    continue;
                };
                let Some(to_nid) = resolve_or_lookup_nid(&tx, &mut id_to_nid, &edge.to_id)? else {
                    continue;
                };
                if from_nid == to_nid {
                    continue;
                }
                upsert_edge(
                    &tx,
                    from_nid,
                    to_nid,
                    edge.kind,
                    edge.properties_json.as_deref(),
                    &mut tax,
                )?;
            }
        }

        let (total_nodes, total_edges, taxonomy) = tax.finish(&tx)?;
        if let Ok(tax_json) = serde_json::to_string(&taxonomy) {
            let mut stmt_meta =
                tx.prepare_cached("INSERT OR REPLACE INTO metadata (key, value) VALUES (?1, ?2)")?;
            stmt_meta.execute(params![META_TAXONOMY_KEY, tax_json.as_str()])?;
        }
        tx.commit()?;
        Ok((total_nodes, total_edges))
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
            | NodeKind::Query
            | NodeKind::EntryPoint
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
                | NodeKind::Cluster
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
        // Split into indexed `UNION` branches so SQLite uses `idx_nodes_kind_path` + `idx_nodes_kind_file_path`
        // instead of scanning all `File` nodes.
        let mut stmt_file = tx.prepare_cached(
            "SELECT nid, id, kind FROM nodes WHERE kind = ?1 AND path = ?2 \
             UNION \
             SELECT nid, id, kind FROM nodes WHERE kind = ?1 AND file_path = ?2",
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

    // Nodes explicitly storing `file_path = ?` (indexed via `idx_nodes_kind_file_path`).
    {
        let file_owned_kinds = node_kinds_in_sql(&[
            NodeKind::Type,
            NodeKind::Function,
            NodeKind::Member,
            NodeKind::Parameter,
            NodeKind::Scope,
            NodeKind::CallLiteral,
            NodeKind::CallArgument,
            NodeKind::Endpoint,
            NodeKind::EntryPoint,
            NodeKind::Ingress,
            NodeKind::Query,
            NodeKind::Document,
            NodeKind::Container,
            NodeKind::Pipeline,
            NodeKind::ScanIssue,
            NodeKind::ContractDeclaration,
            NodeKind::Telemetry,
            NodeKind::CloudResource,
            NodeKind::ApiInUse,
            NodeKind::Capability,
        ]);
        let fp_sql = format!(
            "SELECT nid, id, kind FROM nodes \
             WHERE kind IN ({file_owned_kinds}) AND file_path = ?1 \
               AND NOT (kind = {} AND COALESCE(json_extract(properties, '$.is_external'), 0) = 1)",
            NodeKind::Type.id()
        );
        let mut stmt_fp = tx.prepare_cached(&fp_sql)?;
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
        // contained under file-owned symbols whose `file_path` was omitted — strictly skipping any child
        // declared in an untouched file (e.g. Go receiver methods in sibling package files, C# partial
        // classes, Swift extensions, or Rust split `impl` blocks).
        let dirty_file_in = file_nids
            .iter()
            .map(i64::to_string)
            .collect::<Vec<_>>()
            .join(",");
        let dirty_path_set: FxHashSet<&str> = dirty_paths.iter().map(String::as_str).collect();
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
            "SELECT n.nid, n.id, n.kind, coalesce(n.file_path, ''), \
                    EXISTS ( \
                      SELECT 1 FROM edges d \
                      WHERE d.from_id = n.nid AND d.kind = {decl} \
                        AND d.to_id NOT IN ({dirty_file_in}) \
                    ) \
             FROM edges e \
             JOIN nodes n ON n.nid = e.to_id \
             WHERE e.from_id = ?1 AND e.kind IN ({child_rels})",
            decl = RelationshipKind::DeclaredIn.id(),
        );
        let mut stmt_child = tx.prepare_cached(&child_sql)?;
        let mut cur = 0usize;
        while cur < frontier.len() {
            let parent_nid = frontier[cur];
            cur += 1;
            for row in stmt_child.query_map(params![parent_nid], |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, i32>(2)?,
                    r.get::<_, String>(3)?,
                    r.get::<_, i64>(4)?,
                ))
            })? {
                let (nid, id, kid, nfp, has_other_file_decl) = row?;
                if has_other_file_decl != 0
                    || (!nfp.is_empty() && !dirty_path_set.contains(nfp.as_str()))
                {
                    continue;
                }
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

#[derive(Default)]
struct PreMutationAffected {
    resources: FxHashSet<i64>,
    projects: FxHashSet<i64>,
    ep_targets: FxHashSet<i64>,
    tc_sinks: FxHashSet<(i64, i32)>,
}

fn collect_pre_mutation_affected(
    tx: &Transaction<'_>,
    old_dirty_nids: &FxHashSet<i64>,
) -> Result<PreMutationAffected> {
    let mut out = PreMutationAffected::default();
    if old_dirty_nids.is_empty() {
        return Ok(out);
    }

    let mut stmt_out = tx.prepare_cached(
        "SELECT e.to_id, e.kind, n.kind, \
                CASE WHEN n.kind = ?2 THEN COALESCE(json_extract(n.properties, '$.is_external'), 0) ELSE 0 END \
         FROM edges e \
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

    let type_kind_id = NodeKind::Type.id();
    for &nid in old_dirty_nids {
        for row in stmt_out.query_map(params![nid, type_kind_id], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, i32>(1)?,
                r.get::<_, i32>(2)?,
                r.get::<_, i64>(3)?,
            ))
        })? {
            let (to_nid, rel_id, to_kind_id, is_ext_type) = row?;
            if let Some(rel) = RelationshipKind::from_id(rel_id) {
                if rel == RelationshipKind::CallsEndpoint {
                    out.ep_targets.insert(to_nid);
                }
                if is_semantic_evidence_rel(rel)
                    && let Some(tk) = NodeKind::from_id(to_kind_id)
                    && (is_shared_l4_resource_kind(tk) || tk == NodeKind::Query)
                {
                    out.resources.insert(to_nid);
                }
                if is_ext_type == 1
                    && matches!(
                        rel,
                        RelationshipKind::InheritsFrom | RelationshipKind::Implements
                    )
                {
                    out.resources.insert(to_nid);
                }
            }
        }
        // Capture reverse-oriented shared L4 resources AND pre-existing untouched `Query`/`Database`
        // sinks pointing into `nid` via `TRANSITIVELY_CALLS`.
        for row in stmt_in.query_map(params![nid], |r| {
            Ok((r.get::<_, i64>(0)?, r.get::<_, i32>(1)?, r.get::<_, i32>(2)?))
        })? {
            let (from_nid, rel_id, from_kind_id) = row?;
            if let Some(rel) = RelationshipKind::from_id(rel_id) {
                if rel == RelationshipKind::TransitivelyCalls
                    && let Some(fk) = NodeKind::from_id(from_kind_id)
                    && matches!(
                        fk,
                        NodeKind::Query
                            | NodeKind::Database
                            | NodeKind::ExternalService
                            | NodeKind::CloudService
                    )
                {
                    out.tc_sinks.insert((from_nid, from_kind_id));
                } else if matches!(
                    rel,
                    RelationshipKind::Triggers
                        | RelationshipKind::ExposedBy
                        | RelationshipKind::AccessedBy
                        | RelationshipKind::CalledBy
                        | RelationshipKind::PublishedBy
                        | RelationshipKind::SubscribedBy
                        | RelationshipKind::ImplementedBy
                ) && let Some(fk) = NodeKind::from_id(from_kind_id)
                    && is_shared_l4_resource_kind(fk)
                {
                    out.resources.insert(from_nid);
                } else if rel == RelationshipKind::DeclaredIn
                    && let Some(fk) = NodeKind::from_id(from_kind_id)
                    && matches!(fk, NodeKind::Query | NodeKind::EntryPoint)
                {
                    out.resources.insert(from_nid);
                }
            }
        }
        for row in stmt_proj.query_map(
            params![nid, RelationshipKind::Contains.id(), NodeKind::Project.id()],
            |r| r.get::<_, i64>(0),
        )? {
            out.projects.insert(row?);
        }
    }

    Ok(out)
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
    tax: &mut TaxonomyDelta,
) -> Result<()> {
    if old_kind_id != node.kind.id() {
        tax.on_node_kind_changed(nid, old_kind_id, node.kind.id());
    }
    tax.record_node_props(node);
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
    tax: &mut TaxonomyDelta,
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
    tax.on_node_inserted(nid, node.kind.id());
    tax.record_node_props(node);
    if is_fts_indexed_kind(node.kind) && !node.name.is_empty() {
        let mut stmt_fts = tx.prepare_cached(
            "INSERT INTO identifier_fts (rowid, full_name) VALUES (?1, ?2)",
        )?;
        stmt_fts.execute(params![nid, node.name.as_str()])?;
    }
    Ok(())
}

fn delete_node_and_edges(
    tx: &Transaction<'_>,
    nid: i64,
    tax: &mut TaxonomyDelta,
) -> Result<()> {
    let kind_opt = tax.resolve_nid_kind(tx, nid)?;
    tax.delete_edges_returning(
        tx,
        "DELETE FROM edges WHERE from_id = ?1 OR to_id = ?1 RETURNING from_id, kind, to_id",
        params![nid],
    )?;
    let mut stmt_fts = tx.prepare_cached("DELETE FROM identifier_fts WHERE rowid = ?1")?;
    stmt_fts.execute(params![nid])?;
    let mut stmt_n = tx.prepare_cached("DELETE FROM nodes WHERE nid = ?1")?;
    let deleted = stmt_n.execute(params![nid])?;
    if deleted > 0
        && let Some(kid) = kind_opt
    {
        tax.on_node_deleted(nid, kid);
    }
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
    dirty_file_in: &str,
    tax: &mut TaxonomyDelta,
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
                        apply_rolled_up_service_call(tx, rnid, res_nid, &rolled, tax)?;
                    }
                    // Also remove stale project-level edge if any.
                    if rolled.is_empty() {
                        delete_edge(tx, proj_nid, res_nid, RelationshipKind::ServiceCall, tax)?;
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
                        apply_rolled_up_generic(
                            tx,
                            rnid,
                            res_nid,
                            RelationshipKind::PublishesTo,
                            &pub_rolled,
                            tax,
                        )?;
                        apply_rolled_up_generic(
                            tx,
                            rnid,
                            res_nid,
                            RelationshipKind::SubscribesTo,
                            &sub_rolled,
                            tax,
                        )?;
                    }
                }
                NodeKind::Table => {
                    // Match `DatabasesPass::link_tables_to_databases` exact ownership semantics:
                    // a `Project` OWNS a `Table` iff it has a `Type -[:PERSISTED_IN]-> Table`, OR
                    // no `PersistedIn` exists anywhere for this `Table` and the `Table` itself is
                    // declared in `proj_nid`. Querying another project's table never transfers `OWNS`.
                    let proj_owns_table = project_owns_table(tx, proj_nid, res_nid)?;
                    if proj_owns_table {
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
                        let props_json = if tbl_rolled.is_empty() {
                            None
                        } else {
                            serde_json::to_string(
                                &EdgeData::RolledUp(tbl_rolled).as_flat_properties(),
                            )
                            .ok()
                        };
                        upsert_edge(
                            tx,
                            proj_nid,
                            res_nid,
                            RelationshipKind::Owns,
                            props_json.as_deref(),
                            tax,
                        )?;
                        if let Some(rnid) = role_nid {
                            upsert_edge(
                                tx,
                                rnid,
                                res_nid,
                                RelationshipKind::Owns,
                                props_json.as_deref(),
                                tax,
                            )?;
                        }
                    } else {
                        delete_edge(tx, proj_nid, res_nid, RelationshipKind::Owns, tax)?;
                        if let Some(rnid) = role_nid {
                            delete_edge(tx, rnid, res_nid, RelationshipKind::Owns, tax)?;
                        }
                    }
                    // Also reconcile parent Database(s) of this Table.
                    for db_nid in lookup_table_parent_databases(tx, res_nid)? {
                        reconcile_project_uses_db(tx, proj_nid, role_nid, db_nid, tax)?;
                    }
                }
                NodeKind::Database => {
                    reconcile_project_uses_db(tx, proj_nid, role_nid, res_nid, tax)?;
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
            apply_rolled_up_service_call(tx, proj_nid, dst_proj, &rolled, tax)?;
            if let (Some(src_role), Some(dst_role)) = (role_nid, proj_to_role.get(&dst_proj).copied())
                && src_role != dst_role
            {
                apply_rolled_up_service_call(tx, src_role, dst_role, &rolled, tax)?;
            }
        }
    }

    // 3. Reconcile `Type` rolled-up data-access, cross-file method projections, and transitive
    //    `InheritsFrom -> Implements` interfaces for dirty types.
    for tid in affected_type_ids {
        let Some(type_nid) = lookup_nid_by_id(tx, tid)? else {
            continue;
        };
        reconcile_type_table_edges(tx, type_nid, dirty_file_in, tax)?;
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
    // Drive strictly from `ce.kind = CallsEndpoint` via explicit `CROSS JOIN` so SQLite never
    // builds a Cartesian product across `df1 (DeclaredIn) x df2 (DeclaredIn)`.
    let sql = format!(
        "SELECT DISTINCT fn.id, ep.id FROM edges ce \
         CROSS JOIN nodes fn ON fn.nid = ce.from_id \
         CROSS JOIN nodes ep ON ep.nid = ce.to_id AND ep.kind = {ep_kind} \
         CROSS JOIN edges df1 ON df1.from_id = fn.nid AND df1.kind = {decl} \
         CROSS JOIN edges pf1 ON pf1.from_id = ?1 AND pf1.to_id = df1.to_id AND pf1.kind = {contains} \
         CROSS JOIN edges df2 ON df2.from_id = ep.nid AND df2.kind = {decl} \
         CROSS JOIN edges pf2 ON pf2.from_id = ?2 AND pf2.to_id = df2.to_id AND pf2.kind = {contains} \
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
    tax: &mut TaxonomyDelta,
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
    let direct_is_empty = rolled.is_empty();
    let mut proj_owns_db_table = false;
    let mut stmt_owns_tbl = tx.prepare_cached(
        "SELECT 1 FROM edges WHERE from_id = ?1 AND to_id = ?2 AND kind = ?3 LIMIT 1",
    )?;
    for (tbl_nid, tbl_id) in tbl_list {
        if !proj_owns_db_table
            && stmt_owns_tbl.exists(params![proj_nid, tbl_nid, RelationshipKind::Owns.id()])?
        {
            proj_owns_db_table = true;
        }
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
    let existing_props: Option<Option<String>> = {
        let mut stmt = tx.prepare_cached(
            "SELECT json(properties) FROM edges WHERE from_id = ?1 AND to_id = ?2 AND kind = ?3 LIMIT 1",
        )?;
        let mut rows = stmt.query(params![proj_nid, db_nid, RelationshipKind::UsesDb.id()])?;
        if let Some(r) = rows.next()? {
            Some(r.get(0)?)
        } else {
            None
        }
    };
    let existed_before = existing_props.is_some();
    let parsed_existing: UsesDbEdgeProps = existing_props
        .flatten()
        .as_deref()
        .and_then(|s| serde_json::from_str::<UsesDbEdgeProps>(s).ok())
        .unwrap_or_default();
    let keep_if_empty = parsed_existing
        .via
        .as_deref()
        .is_some_and(|v| v.eq_ignore_ascii_case("package"));

    // Do not synthesize a brand-new `(Project)-[:USES_DB]->(Database)` edge merely because
    // a function ran a query touching a Table owned by another Project's Database; full
    // `DatabasesPass` only attaches table-evidence roll-ups to existing `USES_DB` edges or
    // databases whose tables this Project actually owns.
    if !existed_before && direct_is_empty && !proj_owns_db_table {
        return Ok(());
    }

    if rolled.is_empty() && !keep_if_empty {
        delete_edge(tx, proj_nid, db_nid, RelationshipKind::UsesDb, tax)?;
        if let Some(rnid) = role_nid {
            delete_edge(tx, rnid, db_nid, RelationshipKind::UsesDb, tax)?;
        }
        return Ok(());
    }

    let updated = UsesDbEdgeProps {
        via: parsed_existing.via,
        provider: parsed_existing.provider,
        rolled_up: rolled,
    };
    let props_json = serde_json::to_string(&EdgeData::UsesDb(updated).as_flat_properties()).ok();
    upsert_edge(
        tx,
        proj_nid,
        db_nid,
        RelationshipKind::UsesDb,
        props_json.as_deref(),
        tax,
    )?;
    if let Some(rnid) = role_nid {
        upsert_edge(
            tx,
            rnid,
            db_nid,
            RelationshipKind::UsesDb,
            props_json.as_deref(),
            tax,
        )?;
    }
    Ok(())
}

fn reconcile_type_table_edges(
    tx: &Transaction<'_>,
    type_nid: i64,
    dirty_file_in: &str,
    tax: &mut TaxonomyDelta,
) -> Result<()> {
    let fn_kind = NodeKind::Function.id();
    let tbl_kind = NodeKind::Table.id();
    let ty_kind = NodeKind::Type.id();
    let q_kind = NodeKind::Query.id();
    let hm = RelationshipKind::HasMethod.id();
    let calls = RelationshipKind::Calls.id();
    let uses_ty = RelationshipKind::UsesType.id();
    let inst = RelationshipKind::Instantiates.id();
    let qdb = RelationshipKind::QueriesDb.id();
    let inh = RelationshipKind::InheritsFrom.id();
    let impls = RelationshipKind::Implements.id();
    let decl = RelationshipKind::DeclaredIn.id();

    let mut stmt_has_edge = tx.prepare_cached(
        "SELECT 1 FROM edges WHERE from_id = ?1 AND to_id = ?2 AND kind = ?3 LIMIT 1",
    )?;

    // 1. Transitive `InheritsFrom` -> `Implements` closure via SQLite (depth 8) so dirty types
    //    inheriting from a base class that implements an external `ws:exttype:*` interface
    //    (which is never hydrated into `SymbolIndex`) receive identical `IMPLEMENTS` edges.
    {
        let mut stmt_bases = tx.prepare_cached(&format!(
            "SELECT e.to_id FROM edges e \
             CROSS JOIN nodes t ON t.nid = e.to_id AND t.kind = {ty_kind} \
             WHERE e.from_id = ?1 AND e.kind = {inh}"
        ))?;
        let mut stmt_ifaces = tx.prepare_cached(&format!(
            "SELECT e.to_id FROM edges e \
             CROSS JOIN nodes t ON t.nid = e.to_id AND t.kind = {ty_kind} \
             WHERE e.from_id = ?1 AND e.kind = {impls}"
        ))?;
        let immediate: Vec<i64> = stmt_bases
            .query_map(params![type_nid], |r| r.get(0))?
            .filter_map(std::result::Result::ok)
            .collect();
        if !immediate.is_empty() {
            const MAX_INHERIT_DEPTH: u8 = 8;
            let mut visited: FxHashSet<i64> = FxHashSet::default();
            let mut queue: Vec<(i64, u8)> = Vec::new();
            visited.insert(type_nid);
            for b in immediate {
                if visited.insert(b) {
                    queue.push((b, 1));
                }
            }
            let mut cursor = 0usize;
            while cursor < queue.len() {
                let (curr_base, depth) = queue[cursor];
                cursor += 1;
                let ifaces: Vec<i64> = stmt_ifaces
                    .query_map(params![curr_base], |r| r.get(0))?
                    .filter_map(std::result::Result::ok)
                    .collect();
                for iface in ifaces {
                    if iface != type_nid
                        && !stmt_has_edge.exists(params![type_nid, iface, impls])?
                    {
                        upsert_edge(tx, type_nid, iface, RelationshipKind::Implements, None, tax)?;
                    }
                }
                if depth < MAX_INHERIT_DEPTH {
                    let parents: Vec<i64> = stmt_bases
                        .query_map(params![curr_base], |r| r.get(0))?
                        .filter_map(std::result::Result::ok)
                        .collect();
                    for p in parents {
                        if visited.insert(p) {
                            queue.push((p, depth + 1));
                        }
                    }
                }
            }
        }
    }

    // 2. Rolled-up `Type -[:READS_FROM|WRITES_TO]-> Table` driven strictly from `hm.from_id = ?1`
    //    via `CROSS JOIN` (`idx_edges_from_kind_to`) so types with no methods execute in <10us.
    let del_type_tbl_sql = "DELETE FROM edges WHERE from_id = ?1 AND kind = ?2 \
         AND EXISTS (SELECT 1 FROM nodes t WHERE t.nid = edges.to_id AND t.kind = ?3) \
         RETURNING from_id, kind, to_id";
    let agg_sql = format!(
        "SELECT DISTINCT fn.id, t.nid, t.id, coalesce(json_extract(acc.properties, '$.operation'), '') \
         FROM edges hm \
         CROSS JOIN nodes fn ON fn.nid = hm.to_id AND fn.kind = {fn_kind} \
         CROSS JOIN edges acc ON acc.from_id = fn.nid AND acc.kind = ?2 \
         CROSS JOIN nodes t ON t.nid = acc.to_id AND t.kind = {tbl_kind} \
         WHERE hm.from_id = ?1 AND hm.kind = {hm} \
         ORDER BY t.nid, fn.id"
    );
    for rel in [RelationshipKind::ReadsFrom, RelationshipKind::WritesTo] {
        tax.delete_edges_returning(tx, del_type_tbl_sql, params![type_nid, rel.id(), tbl_kind])?;

        let mut by_table: FxHashMap<i64, (RolledUpEvidenceProps, Option<String>)> = FxHashMap::default();
        {
            let mut stmt = tx.prepare_cached(&agg_sql)?;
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
            upsert_edge(tx, type_nid, tbl_nid, rel, json_str.as_deref(), tax)?;
            if !stmt_has_edge.exists(params![tbl_nid, type_nid, RelationshipKind::AccessedBy.id()])? {
                upsert_edge(tx, tbl_nid, type_nid, RelationshipKind::AccessedBy, None, tax)?;
            }
        }
    }

    // 3. Reconcile cross-file `Type -[:CALLS]-> Type`, `Type -[:USES_TYPE]-> Type`, and
    //    `Query -[:ACCESSED_BY]-> Type` ONLY when `type_nid` actually has `HAS_METHOD` methods
    //    declared in untouched sibling files (Go packages, C# partial classes, Rust split `impl`s).
    let has_xfile_sql = format!(
        "SELECT 1 FROM edges hm \
         CROSS JOIN edges d ON d.from_id = hm.to_id AND d.kind = {decl} \
         WHERE hm.from_id = ?1 AND hm.kind = {hm} AND d.to_id NOT IN ({dirty_file_in}) \
         LIMIT 1"
    );
    let has_xfile_methods = {
        let mut stmt = tx.prepare(&has_xfile_sql)?;
        stmt.exists(params![type_nid])?
    };
    if !has_xfile_methods {
        return Ok(());
    }

    let calls_sql = format!(
        "SELECT DISTINCT dst_hm.from_id \
         FROM edges src_hm \
         CROSS JOIN edges c ON c.from_id = src_hm.to_id AND c.kind = {calls} \
         CROSS JOIN edges dst_hm ON dst_hm.to_id = c.to_id AND dst_hm.kind = {hm} \
         CROSS JOIN nodes dt ON dt.nid = dst_hm.from_id AND dt.kind = {ty_kind} \
         WHERE src_hm.from_id = ?1 AND src_hm.kind = {hm} AND dst_hm.from_id != ?1"
    );
    let dst_call_types: Vec<i64> = {
        let mut stmt = tx.prepare_cached(&calls_sql)?;
        stmt.query_map(params![type_nid], |r| r.get(0))?
            .filter_map(std::result::Result::ok)
            .collect()
    };
    for dst_ty in dst_call_types {
        if !stmt_has_edge.exists(params![type_nid, dst_ty, calls])? {
            upsert_edge(tx, type_nid, dst_ty, RelationshipKind::Calls, None, tax)?;
        }
    }

    let uses_sql = format!(
        "SELECT DISTINCT u.to_id \
         FROM edges src_hm \
         CROSS JOIN edges u ON u.from_id = src_hm.to_id AND u.kind IN ({uses_ty}, {inst}) \
         CROSS JOIN nodes dt ON dt.nid = u.to_id AND dt.kind = {ty_kind} \
         WHERE src_hm.from_id = ?1 AND src_hm.kind = {hm} AND u.to_id != ?1"
    );
    let dst_use_types: Vec<i64> = {
        let mut stmt = tx.prepare_cached(&uses_sql)?;
        stmt.query_map(params![type_nid], |r| r.get(0))?
            .filter_map(std::result::Result::ok)
            .collect()
    };
    for dst_ty in dst_use_types {
        if !stmt_has_edge.exists(params![type_nid, dst_ty, uses_ty])? {
            upsert_edge(tx, type_nid, dst_ty, RelationshipKind::UsesType, None, tax)?;
        }
    }

    let q_acc_sql = format!(
        "SELECT DISTINCT q_e.to_id \
         FROM edges src_hm \
         CROSS JOIN edges q_e ON q_e.from_id = src_hm.to_id AND q_e.kind = {qdb} \
         CROSS JOIN nodes q ON q.nid = q_e.to_id AND q.kind = {q_kind} \
         WHERE src_hm.from_id = ?1 AND src_hm.kind = {hm}"
    );
    let acc_queries: Vec<i64> = {
        let mut stmt = tx.prepare_cached(&q_acc_sql)?;
        stmt.query_map(params![type_nid], |r| r.get(0))?
            .filter_map(std::result::Result::ok)
            .collect()
    };
    for q_nid in acc_queries {
        if !stmt_has_edge.exists(params![q_nid, type_nid, RelationshipKind::AccessedBy.id()])? {
            upsert_edge(tx, q_nid, type_nid, RelationshipKind::AccessedBy, None, tax)?;
        }
    }
    Ok(())
}

fn project_owns_table(tx: &Transaction<'_>, proj_nid: i64, tbl_nid: i64) -> Result<bool> {
    let pers = RelationshipKind::PersistedIn.id();
    let decl = RelationshipKind::DeclaredIn.id();
    let contains = RelationshipKind::Contains.id();
    let mut stmt_proj_pers = tx.prepare_cached(&format!(
        "SELECT 1 FROM edges pe \
         JOIN edges df ON df.from_id = pe.from_id AND df.kind = {decl} \
         JOIN edges pf ON pf.from_id = ?1 AND pf.to_id = df.to_id AND pf.kind = {contains} \
         WHERE pe.to_id = ?2 AND pe.kind = {pers} LIMIT 1"
    ))?;
    if stmt_proj_pers.exists(params![proj_nid, tbl_nid])? {
        return Ok(true);
    }
    let mut stmt_any_pers = tx.prepare_cached(&format!(
        "SELECT 1 FROM edges WHERE to_id = ?1 AND kind = {pers} LIMIT 1"
    ))?;
    if stmt_any_pers.exists(params![tbl_nid])? {
        return Ok(false);
    }
    Ok(lookup_node_owner_project(tx, tbl_nid)? == Some(proj_nid))
}

/// For surviving multi-file shared `Endpoint`s, ensures handler-projected
/// `CALLS`/`PASSES_LITERAL`/`DECLARES` edges from untouched sibling handlers are restored
/// identically to `DerivedEdgesPass`.
fn reconcile_shared_endpoint_projections(
    tx: &Transaction<'_>,
    surviving_ep_nids: &[i64],
    tax: &mut TaxonomyDelta,
) -> Result<()> {
    if surviving_ep_nids.is_empty() {
        return Ok(());
    }
    let fn_kind = NodeKind::Function.id();
    let lit_kind = NodeKind::CallLiteral.id();
    let sc_kind = NodeKind::Scope.id();
    let h_rels = rel_kinds_in_sql(&[
        RelationshipKind::ExposedBy,
        RelationshipKind::Triggers,
        RelationshipKind::ImplementedBy,
    ]);
    let calls_rel = RelationshipKind::Calls.id();
    let lit_rel = RelationshipKind::PassesLiteral.id();
    let decl_rel = RelationshipKind::Declares.id();

    let mut stmt_proj = tx.prepare_cached(&format!(
        "SELECT DISTINCT he.to_id, he.kind \
         FROM edges eh \
         CROSS JOIN nodes fn ON fn.nid = eh.to_id AND fn.kind = {fn_kind} \
         CROSS JOIN edges he ON he.from_id = fn.nid \
         CROSS JOIN nodes dst ON dst.nid = he.to_id \
         WHERE eh.from_id = ?1 AND eh.kind IN ({h_rels}) \
           AND ((he.kind = {calls_rel} AND dst.kind = {fn_kind}) \
             OR (he.kind = {lit_rel} AND dst.kind = {lit_kind}) \
             OR (he.kind = {decl_rel} AND dst.kind = {sc_kind}))"
    ))?;
    let mut stmt_exists = tx.prepare_cached(
        "SELECT 1 FROM edges WHERE from_id = ?1 AND to_id = ?2 AND kind = ?3 LIMIT 1",
    )?;
    for &nid in surviving_ep_nids {
        let rows: Vec<(i64, i32)> = stmt_proj
            .query_map(params![nid], |r| Ok((r.get(0)?, r.get(1)?)))?
            .filter_map(std::result::Result::ok)
            .collect();
        for (dst_nid, rkid) in rows {
            if !stmt_exists.exists(params![nid, dst_nid, rkid])?
                && let Some(rkind) = RelationshipKind::from_id(rkid)
            {
                upsert_edge(tx, nid, dst_nid, rkind, None, tax)?;
            }
        }
    }
    Ok(())
}

fn apply_rolled_up_service_call(
    tx: &Transaction<'_>,
    from_nid: i64,
    to_nid: i64,
    rolled: &RolledUpEvidenceProps,
    tax: &mut TaxonomyDelta,
) -> Result<()> {
    if rolled.is_empty() {
        delete_edge(tx, from_nid, to_nid, RelationshipKind::ServiceCall, tax)?;
    } else {
        let props = ServiceCallEdgeProps {
            rolled_up: rolled.clone(),
            ..Default::default()
        };
        let json_str = serde_json::to_string(&EdgeData::ServiceCall(props).as_flat_properties()).ok();
        upsert_edge(
            tx,
            from_nid,
            to_nid,
            RelationshipKind::ServiceCall,
            json_str.as_deref(),
            tax,
        )?;
    }
    Ok(())
}

fn apply_rolled_up_generic(
    tx: &Transaction<'_>,
    from_nid: i64,
    to_nid: i64,
    kind: RelationshipKind,
    rolled: &RolledUpEvidenceProps,
    tax: &mut TaxonomyDelta,
) -> Result<()> {
    if rolled.is_empty() {
        delete_edge(tx, from_nid, to_nid, kind, tax)?;
    } else {
        let json_str =
            serde_json::to_string(&EdgeData::RolledUp(rolled.clone()).as_flat_properties()).ok();
        upsert_edge(tx, from_nid, to_nid, kind, json_str.as_deref(), tax)?;
    }
    Ok(())
}

fn delete_edge(
    tx: &Transaction<'_>,
    from_nid: i64,
    to_nid: i64,
    kind: RelationshipKind,
    tax: &mut TaxonomyDelta,
) -> Result<()> {
    tax.delete_edges_returning(
        tx,
        "DELETE FROM edges WHERE from_id = ?1 AND to_id = ?2 AND kind = ?3 RETURNING from_id, kind, to_id",
        params![from_nid, to_nid, kind.id()],
    )?;
    Ok(())
}

fn upsert_edge(
    tx: &Transaction<'_>,
    from_nid: i64,
    to_nid: i64,
    kind: RelationshipKind,
    props_json: Option<&str>,
    tax: &mut TaxonomyDelta,
) -> Result<()> {
    delete_edge(tx, from_nid, to_nid, kind, tax)?;
    if let Some(pj) = props_json
        && !pj.is_empty()
        && pj != "{}"
    {
        let mut stmt = tx.prepare_cached(
            "INSERT INTO edges (from_id, to_id, kind, properties) VALUES (?1, ?2, ?3, jsonb(?4))",
        )?;
        stmt.execute(params![from_nid, to_nid, kind.id(), pj])?;
        tax.record_edge_props(Some(pj));
    } else {
        let mut stmt = tx.prepare_cached(
            "INSERT INTO edges (from_id, to_id, kind, properties) VALUES (?1, ?2, ?3, NULL)",
        )?;
        stmt.execute(params![from_nid, to_nid, kind.id()])?;
    }
    tax.on_edge_inserted(tx, from_nid, kind.id(), to_nid)?;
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

/// Recomputes `(Database)-[:ACCESSED_BY]->(Query)`,
/// `(Query|Database|ExternalService|CloudService)-[:TRANSITIVELY_CALLS]->(Function)`,
/// and `(Endpoint|EntryPoint)-[:ATTRIBUTED_TO]->(Sink)` for dirty queries, affected sinks,
/// and any untouched sinks whose transitive caller graph touches a dirty function —
/// matching `DerivedEdgesPass` (`MAX_SINK_CALLER_DEPTH = 15`, `MAX_CALLERS_PER_SINK = 512`,
/// deterministic `fn.id` BFS ordering).
fn reconcile_query_and_sink_derived_edges(
    tx: &Transaction<'_>,
    surviving_dirty_nids: &FxHashSet<i64>,
    affected_resources: &FxHashSet<i64>,
    pre_tc_sinks: &FxHashSet<(i64, i32)>,
    tax: &mut TaxonomyDelta,
) -> Result<()> {
    const MAX_SINK_CALLER_DEPTH: usize = 15;
    const MAX_CALLERS_PER_SINK: usize = 512;

    let q_kind = NodeKind::Query.id();
    let db_kind = NodeKind::Database.id();
    let ext_kind = NodeKind::ExternalService.id();
    let cloud_kind = NodeKind::CloudService.id();
    let fn_kind = NodeKind::Function.id();

    let mut dirty_queries: Vec<i64> = Vec::new();
    let mut dirty_fns: Vec<i64> = Vec::new();
    for &nid in surviving_dirty_nids {
        if let Some((_, kind)) = lookup_id_and_kind(tx, nid)? {
            match kind {
                NodeKind::Query => dirty_queries.push(nid),
                NodeKind::Function => dirty_fns.push(nid),
                _ => {}
            }
        }
    }

    let mut sink_set: FxHashSet<(i64, i32)> = FxHashSet::default();
    for &qnid in &dirty_queries {
        sink_set.insert((qnid, q_kind));
    }
    for &rid in affected_resources {
        if let Some((_, kind)) = lookup_id_and_kind(tx, rid)? {
            match kind {
                NodeKind::Database => {
                    sink_set.insert((rid, db_kind));
                }
                NodeKind::Table => {
                    for db_nid in lookup_table_parent_databases(tx, rid)? {
                        sink_set.insert((db_nid, db_kind));
                    }
                }
                NodeKind::ExternalService => {
                    sink_set.insert((rid, ext_kind));
                }
                NodeKind::CloudService => {
                    sink_set.insert((rid, cloud_kind));
                }
                NodeKind::Query => {
                    dirty_queries.push(rid);
                    sink_set.insert((rid, q_kind));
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
                    upsert_edge(tx, db_nid, qnid, RelationshipKind::AccessedBy, None, tax)?;
                    sink_set.insert((db_nid, db_kind));
                }
            }
        }
    }

    // 2. Collect ALL sinks needing `TRANSITIVELY_CALLS` + `ATTRIBUTED_TO` recomputation:
    //    - dirty queries & affected DBs / ExternalServices / CloudServices
    //    - pre-mutation untouched sinks that previously reached any dirty node
    //    - post-mutation untouched sinks reached by dirty functions via direct sink edges or
    //      1-hop `CALLS -> callee <-[:TRANSITIVELY_CALLS]- sink`.
    let calls_rel = RelationshipKind::Calls.id();
    let queries_db_rel = RelationshipKind::QueriesDb.id();
    let uses_db_rel = RelationshipKind::UsesDb.id();
    let tc_rel = RelationshipKind::TransitivelyCalls.id();
    let attr_rel = RelationshipKind::AttributedTo.id();
    let accessed_by_rel = RelationshipKind::AccessedBy.id();
    let ext_direct_rels = rel_kinds_in_sql(&[
        RelationshipKind::UsesApi,
        RelationshipKind::ServiceCall,
        RelationshipKind::Calls,
    ]);
    let cloud_direct_rels = rel_kinds_in_sql(&[
        RelationshipKind::UsesCloud,
        RelationshipKind::UsesApi,
        RelationshipKind::Calls,
    ]);
    let all_direct_sink_rels = rel_kinds_in_sql(&[
        RelationshipKind::QueriesDb,
        RelationshipKind::UsesDb,
        RelationshipKind::UsesApi,
        RelationshipKind::ServiceCall,
        RelationshipKind::UsesCloud,
        RelationshipKind::Calls,
    ]);

    for &(snid, skid) in pre_tc_sinks {
        if lookup_id_and_kind(tx, snid)?.is_some() {
            sink_set.insert((snid, skid));
        }
    }
    if !dirty_fns.is_empty() {
        let mut stmt_direct_sink = tx.prepare_cached(&format!(
            "SELECT e.to_id, n.kind FROM edges e \
             JOIN nodes n ON n.nid = e.to_id \
             WHERE e.from_id = ?1 AND e.kind IN ({all_direct_sink_rels}) \
               AND n.kind IN ({q_kind}, {db_kind}, {ext_kind}, {cloud_kind})"
        ))?;
        let mut stmt_callee_sinks = tx.prepare_cached(&format!(
            "SELECT DISTINCT s.nid, s.kind \
             FROM edges c \
             JOIN edges tc ON tc.to_id = c.to_id AND tc.kind = {tc_rel} \
             JOIN nodes s ON s.nid = tc.from_id \
               AND s.kind IN ({q_kind}, {db_kind}, {ext_kind}, {cloud_kind}) \
             WHERE c.from_id = ?1 AND c.kind = {calls_rel}"
        ))?;
        for &fn_nid in &dirty_fns {
            for row in stmt_direct_sink.query_map(params![fn_nid], |r| {
                Ok((r.get::<_, i64>(0)?, r.get::<_, i32>(1)?))
            })? {
                let (snid, skid) = row?;
                sink_set.insert((snid, skid));
            }
            for row in stmt_callee_sinks.query_map(params![fn_nid], |r| {
                Ok((r.get::<_, i64>(0)?, r.get::<_, i32>(1)?))
            })? {
                let (snid, skid) = row?;
                sink_set.insert((snid, skid));
            }
        }
    }

    if sink_set.is_empty() {
        return Ok(());
    }

    // Load `Function -> [Endpoint | EntryPoint]` map once up front (small table, <2ms).
    let mut fn_to_endpoints: FxHashMap<i64, Vec<i64>> = FxHashMap::default();
    {
        let ep_rels = rel_kinds_in_sql(&[
            RelationshipKind::ExposedBy,
            RelationshipKind::Triggers,
            RelationshipKind::ImplementedBy,
        ]);
        let entry_rels = rel_kinds_in_sql(&[
            RelationshipKind::Triggers,
            RelationshipKind::ImplementedBy,
        ]);
        let sql_ep = format!(
            "SELECT e.to_id, e.from_id FROM nodes ep \
             CROSS JOIN edges e ON e.from_id = ep.nid AND e.kind IN ({ep_rels}) \
             CROSS JOIN nodes fn ON fn.nid = e.to_id AND fn.kind = {fn_kind} \
             WHERE ep.kind = {ep_kind} \
             UNION ALL \
             SELECT e.to_id, e.from_id FROM nodes ep \
             CROSS JOIN edges e ON e.from_id = ep.nid AND e.kind IN ({entry_rels}) \
             CROSS JOIN nodes fn ON fn.nid = e.to_id AND fn.kind = {fn_kind} \
             WHERE ep.kind = {entry_kind}",
            ep_kind = NodeKind::Endpoint.id(),
            entry_kind = NodeKind::EntryPoint.id(),
        );
        let mut stmt_ep = tx.prepare(&sql_ep)?;
        for row in stmt_ep.query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?)))? {
            let (fn_nid, ep_nid) = row?;
            fn_to_endpoints.entry(fn_nid).or_default().push(ep_nid);
        }
        for eps in fn_to_endpoints.values_mut() {
            eps.sort_unstable();
            eps.dedup();
        }
    }

    let sql_del_tc =
        "DELETE FROM edges WHERE from_id = ?1 AND kind = ?2 RETURNING from_id, kind, to_id";
    let sql_del_attr =
        "DELETE FROM edges WHERE to_id = ?1 AND kind = ?2 RETURNING from_id, kind, to_id";
    let mut stmt_ins_plain = tx.prepare_cached(
        "INSERT INTO edges (from_id, to_id, kind, properties) VALUES (?1, ?2, ?3, NULL)",
    )?;

    let mut stmt_q_direct = tx.prepare_cached(
        "SELECT e.from_id, fn.id FROM edges e \
         JOIN nodes fn ON fn.nid = e.from_id AND fn.kind = ?2 \
         WHERE e.to_id = ?1 AND e.kind = ?3",
    )?;
    let mut stmt_db_direct = tx.prepare_cached(&format!(
        "SELECT e.from_id, fn.id FROM edges e \
         JOIN nodes fn ON fn.nid = e.from_id AND fn.kind = ?2 \
         WHERE e.to_id = ?1 AND e.kind = {uses_db_rel} \
         UNION ALL \
         SELECT qe.from_id, fn.id FROM edges acc \
         JOIN nodes q ON q.nid = acc.to_id AND q.kind = {q_kind} \
         JOIN edges qe ON qe.to_id = q.nid AND qe.kind = {queries_db_rel} \
         JOIN nodes fn ON fn.nid = qe.from_id AND fn.kind = ?2 \
         WHERE acc.from_id = ?1 AND acc.kind = {accessed_by_rel}"
    ))?;
    let mut stmt_ext_direct = tx.prepare_cached(&format!(
        "SELECT e.from_id, fn.id FROM edges e \
         JOIN nodes fn ON fn.nid = e.from_id AND fn.kind = ?2 \
         WHERE e.to_id = ?1 AND e.kind IN ({ext_direct_rels})"
    ))?;
    let mut stmt_cloud_direct = tx.prepare_cached(&format!(
        "SELECT e.from_id, fn.id FROM edges e \
         JOIN nodes fn ON fn.nid = e.from_id AND fn.kind = ?2 \
         WHERE e.to_id = ?1 AND e.kind IN ({cloud_direct_rels})"
    ))?;
    let mut stmt_callers = tx.prepare_cached(
        "SELECT e.from_id, fn.id FROM edges e \
         JOIN nodes fn ON fn.nid = e.from_id AND fn.kind = ?2 \
         WHERE e.to_id = ?1 AND e.kind = ?3",
    )?;

    // Cache reverse `Function -[:CALLS]-> Function` adjacency (sorted by `fn.id`) across all sinks
    // so shared call-graph hubs are queried from SQLite at most once per incremental update.
    let mut callers_cache: FxHashMap<i64, Vec<i64>> = FxHashMap::default();

    let mut sinks: Vec<(i64, i32)> = sink_set.into_iter().collect();
    sinks.sort_unstable();

    for (sink_nid, sink_kind_id) in sinks {
        tax.delete_edges_returning(tx, sql_del_tc, params![sink_nid, tc_rel])?;
        tax.delete_edges_returning(tx, sql_del_attr, params![sink_nid, attr_rel])?;

        let mut direct_rows: Vec<(i64, String)> = Vec::new();
        if sink_kind_id == db_kind {
            for row in stmt_db_direct.query_map(params![sink_nid, fn_kind], |r| {
                Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?))
            })? {
                direct_rows.push(row?);
            }
        } else if sink_kind_id == q_kind {
            for row in stmt_q_direct.query_map(params![sink_nid, fn_kind, queries_db_rel], |r| {
                Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?))
            })? {
                direct_rows.push(row?);
            }
        } else if sink_kind_id == ext_kind {
            for row in stmt_ext_direct.query_map(params![sink_nid, fn_kind], |r| {
                Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?))
            })? {
                direct_rows.push(row?);
            }
        } else if sink_kind_id == cloud_kind {
            for row in stmt_cloud_direct.query_map(params![sink_nid, fn_kind], |r| {
                Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?))
            })? {
                direct_rows.push(row?);
            }
        }
        direct_rows.sort_unstable_by(|a, b| a.1.cmp(&b.1));
        direct_rows.dedup_by_key(|r| r.0);

        let mut visited: FxHashSet<i64> = FxHashSet::default();
        let mut frontier: Vec<(i64, usize)> = Vec::new();
        let mut attributed_eps: FxHashSet<i64> = FxHashSet::default();
        for (fn_nid, _) in direct_rows {
            if visited.insert(fn_nid) {
                frontier.push((fn_nid, 1));
                if let Some(eps) = fn_to_endpoints.get(&fn_nid) {
                    attributed_eps.extend(eps.iter().copied());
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
            if let std::collections::hash_map::Entry::Vacant(entry) = callers_cache.entry(fn_nid) {
                let mut rows: Vec<(i64, String)> = Vec::new();
                for row in stmt_callers.query_map(params![fn_nid, fn_kind, calls_rel], |r| {
                    Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?))
                })? {
                    rows.push(row?);
                }
                rows.sort_unstable_by(|a, b| a.1.cmp(&b.1));
                rows.dedup_by_key(|r| r.0);
                entry.insert(rows.into_iter().map(|(n, _)| n).collect());
            }
            if let Some(callers) = callers_cache.get(&fn_nid) {
                for &caller in callers {
                    if visited.insert(caller) {
                        if let Some(eps) = fn_to_endpoints.get(&caller) {
                            attributed_eps.extend(eps.iter().copied());
                        }
                        if visited.len() >= MAX_CALLERS_PER_SINK {
                            break;
                        }
                        frontier.push((caller, depth + 1));
                    }
                }
            }
        }
        for fn_nid in visited {
            stmt_ins_plain.execute(params![sink_nid, fn_nid, tc_rel])?;
            tax.on_edge_inserted(tx, sink_nid, tc_rel, fn_nid)?;
        }
        for ep_nid in attributed_eps {
            stmt_ins_plain.execute(params![ep_nid, sink_nid, attr_rel])?;
            tax.on_edge_inserted(tx, ep_nid, attr_rel, sink_nid)?;
        }
    }
    Ok(())
}

/// Prunes orphaned `Query` and `EntryPoint` nodes prior to rolled-up evidence reconciliation,
/// recording any `Table`/`Database` nodes touched by pruned `Query` nodes in `affected_resources`
/// so downstream `OWNS`/`USES_DB` reconciliation and Tier-3 orphan pruning stay exact.
fn prune_orphaned_queries_and_entrypoints(
    tx: &Transaction<'_>,
    affected_resources: &mut FxHashSet<i64>,
    tax: &mut TaxonomyDelta,
) -> Result<usize> {
    if affected_resources.is_empty() {
        return Ok(0);
    }
    let mut stmt_query_check = tx.prepare(&format!(
        "SELECT EXISTS ( \
           SELECT 1 FROM edges e WHERE e.to_id = ?1 AND e.kind = {qdb} \
         ) OR EXISTS ( \
           SELECT 1 FROM edges e \
           JOIN nodes f ON f.nid = e.to_id AND f.kind = {file_k} \
           WHERE e.from_id = ?1 AND e.kind = {decl} \
         )",
        qdb = RelationshipKind::QueriesDb.id(),
        file_k = NodeKind::File.id(),
        decl = RelationshipKind::DeclaredIn.id(),
    ))?;
    let mut stmt_query_targets = tx.prepare(&format!(
        "SELECT DISTINCT e.to_id FROM edges e \
         WHERE e.from_id = ?1 AND e.kind IN ({})",
        rel_kinds_in_sql(&[
            RelationshipKind::ReadsFrom,
            RelationshipKind::WritesTo,
            RelationshipKind::UsesDb,
        ]),
    ))?;
    let mut stmt_ep_check = tx.prepare(&format!(
        "SELECT EXISTS ( \
           SELECT 1 FROM edges e WHERE e.to_id = ?1 AND e.kind = {impls} \
         ) OR EXISTS ( \
           SELECT 1 FROM edges e WHERE e.from_id = ?1 AND e.kind IN ({ep_out}) \
         )",
        impls = RelationshipKind::Implements.id(),
        ep_out = rel_kinds_in_sql(&[
            RelationshipKind::ImplementedBy,
            RelationshipKind::Triggers,
            RelationshipKind::ExposedBy,
            RelationshipKind::DeclaredIn,
        ]),
    ))?;

    let snapshot: Vec<i64> = affected_resources.iter().copied().collect();
    let mut newly_affected: Vec<i64> = Vec::new();
    let mut pruned = 0usize;
    for res_nid in snapshot {
        let Some((_, kind)) = lookup_id_and_kind(tx, res_nid)? else {
            continue;
        };
        if kind == NodeKind::Query {
            let alive: i64 = stmt_query_check.query_row(params![res_nid], |r| r.get(0))?;
            if alive == 0 {
                for row in stmt_query_targets.query_map(params![res_nid], |r| r.get::<_, i64>(0))? {
                    newly_affected.push(row?);
                }
                delete_node_and_edges(tx, res_nid, tax)?;
                pruned += 1;
            }
        } else if kind == NodeKind::EntryPoint {
            let alive: i64 = stmt_ep_check.query_row(params![res_nid], |r| r.get(0))?;
            if alive == 0 {
                delete_node_and_edges(tx, res_nid, tax)?;
                pruned += 1;
            }
        }
    }
    affected_resources.extend(newly_affected);
    Ok(pruned)
}

/// Removes shared Layer 4 resources (and external `ImportedType` nodes) whose incoming live
/// evidence count dropped to zero.
fn prune_orphaned_l4_resources(
    tx: &Transaction<'_>,
    affected_resources: &FxHashSet<i64>,
    tax: &mut TaxonomyDelta,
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
    let mut stmt_ext_type_check = tx.prepare(&format!(
        "SELECT COALESCE(json_extract(properties, '$.is_external'), 0), \
                EXISTS ( \
                  SELECT 1 FROM edges e \
                  WHERE e.to_id = ?1 AND e.kind IN ({}) \
                ) \
         FROM nodes WHERE nid = ?1",
        rel_kinds_in_sql(&[RelationshipKind::InheritsFrom, RelationshipKind::Implements]),
    ))?;
    let mut pruned = 0usize;

    for &res_nid in affected_resources {
        let Some((_, kind)) = lookup_id_and_kind(tx, res_nid)? else {
            continue;
        };
        if kind == NodeKind::Type {
            let (is_ext, has_ref): (i64, i64) =
                stmt_ext_type_check.query_row(params![res_nid], |r| Ok((r.get(0)?, r.get(1)?)))?;
            if is_ext == 1 && has_ref == 0 {
                delete_node_and_edges(tx, res_nid, tax)?;
                pruned += 1;
            }
            continue;
        }
        if !matches!(
            kind,
            NodeKind::ExternalService
                | NodeKind::Table
                | NodeKind::Topic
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
            delete_node_and_edges(tx, res_nid, tax)?;
            pruned += 1;
        }
    }

    Ok(pruned)
}

/// O(Δ) incremental taxonomy maintainer that updates `node_kinds`, `relationship_kinds`,
/// `triples`, `total_nodes`, and `total_edges` directly from `INSERT`/`DELETE ... RETURNING`
/// mutations inside the WAL transaction while preserving `sample_properties` and
/// `relationship_properties` from the prior persisted `taxonomy_v2_json`.
struct TaxonomyDelta {
    enabled: bool,
    node_counts: FxHashMap<i32, i64>,
    sample_props: FxHashMap<i32, std::collections::BTreeSet<String>>,
    rel_counts: FxHashMap<i32, i64>,
    triple_counts: FxHashMap<(i32, i32, i32), i64>,
    rel_props: std::collections::BTreeSet<String>,
    nid_kind_cache: FxHashMap<i64, i32>,
}

impl TaxonomyDelta {
    fn load(tx: &Transaction<'_>) -> Result<Self> {
        let mut me = Self {
            enabled: false,
            node_counts: FxHashMap::default(),
            sample_props: FxHashMap::default(),
            rel_counts: FxHashMap::default(),
            triple_counts: FxHashMap::default(),
            rel_props: std::collections::BTreeSet::new(),
            nid_kind_cache: FxHashMap::default(),
        };
        let raw_opt: Option<String> = {
            let mut stmt =
                tx.prepare_cached("SELECT value FROM metadata WHERE key = ?1 LIMIT 1")?;
            let mut rows = stmt.query(params![META_TAXONOMY_KEY])?;
            if let Some(row) = rows.next()? {
                Some(row.get(0)?)
            } else {
                None
            }
        };
        let Some(raw) = raw_opt else {
            return Ok(me);
        };
        let Ok(prev) = serde_json::from_str::<Taxonomy>(&raw) else {
            return Ok(me);
        };
        for nk in prev.node_kinds {
            me.node_counts.insert(nk.kind_id, nk.count as i64);
            if !nk.sample_properties.is_empty() {
                me.sample_props
                    .insert(nk.kind_id, nk.sample_properties.into_iter().collect());
            }
        }
        for rk in prev.relationship_kinds {
            me.rel_counts.insert(rk.kind_id, rk.count as i64);
        }
        for tr in prev.triples {
            let (Some(fk), Some(rk), Some(tk)) = (
                NodeKind::from_label(&tr.from_kind),
                RelationshipKind::from_label(&tr.relationship),
                NodeKind::from_label(&tr.to_kind),
            ) else {
                // Unknown label in legacy taxonomy -> fall back to full SQL rebuild.
                return Ok(me);
            };
            me.triple_counts
                .insert((fk.id(), rk.id(), tk.id()), tr.count as i64);
        }
        me.rel_props = prev.relationship_properties.into_iter().collect();
        me.enabled = true;
        Ok(me)
    }

    fn record_node_props(&mut self, node: &DeltaNode) {
        if !self.enabled {
            return;
        }
        let set = self.sample_props.entry(node.kind.id()).or_default();
        if !set.contains("id") {
            set.insert("id".to_owned());
        }
        if !node.name.is_empty() && !set.contains("name") {
            set.insert("name".to_owned());
        }
        if node.path.is_some() && !set.contains("path") {
            set.insert("path".to_owned());
        }
        if (node.file_path.is_some() || node.kind == NodeKind::File) && !set.contains("file_path") {
            set.insert("file_path".to_owned());
        }
        if !node.properties_json.is_empty() && node.properties_json != "{}" {
            crate::writer_v2::collect_json_object_keys(&node.properties_json, set);
        }
    }

    fn record_edge_props(&mut self, props_json: Option<&str>) {
        if !self.enabled {
            return;
        }
        if let Some(pj) = props_json
            && !pj.is_empty()
            && pj != "{}"
        {
            crate::writer_v2::collect_json_object_keys(pj, &mut self.rel_props);
        }
    }

    #[inline]
    fn register_nid_kind(&mut self, nid: i64, kind_id: i32) {
        self.nid_kind_cache.insert(nid, kind_id);
    }

    fn resolve_nid_kind(&mut self, tx: &Transaction<'_>, nid: i64) -> Result<Option<i32>> {
        if let Some(&kid) = self.nid_kind_cache.get(&nid) {
            return Ok(Some(kid));
        }
        let mut stmt = tx.prepare_cached("SELECT kind FROM nodes WHERE nid = ?1 LIMIT 1")?;
        let mut rows = stmt.query(params![nid])?;
        if let Some(row) = rows.next()? {
            let kid: i32 = row.get(0)?;
            self.nid_kind_cache.insert(nid, kid);
            return Ok(Some(kid));
        }
        Ok(None)
    }

    #[inline]
    fn on_node_inserted(&mut self, nid: i64, kind_id: i32) {
        self.nid_kind_cache.insert(nid, kind_id);
        if !self.enabled {
            return;
        }
        *self.node_counts.entry(kind_id).or_insert(0) += 1;
    }

    #[inline]
    fn on_node_kind_changed(&mut self, nid: i64, old_kind_id: i32, new_kind_id: i32) {
        self.nid_kind_cache.insert(nid, new_kind_id);
        if !self.enabled || old_kind_id == new_kind_id {
            return;
        }
        *self.node_counts.entry(old_kind_id).or_insert(0) -= 1;
        *self.node_counts.entry(new_kind_id).or_insert(0) += 1;
    }

    #[inline]
    fn on_node_deleted(&mut self, nid: i64, kind_id: i32) {
        self.nid_kind_cache.remove(&nid);
        if !self.enabled {
            return;
        }
        *self.node_counts.entry(kind_id).or_insert(0) -= 1;
    }

    fn on_edge_inserted(
        &mut self,
        tx: &Transaction<'_>,
        from_nid: i64,
        rel_id: i32,
        to_nid: i64,
    ) -> Result<()> {
        if !self.enabled {
            return Ok(());
        }
        *self.rel_counts.entry(rel_id).or_insert(0) += 1;
        if let (Some(fk), Some(tk)) = (
            self.resolve_nid_kind(tx, from_nid)?,
            self.resolve_nid_kind(tx, to_nid)?,
        ) {
            if rel_id == RelationshipKind::DeclaredIn.id() && tk == NodeKind::File.id() {
                let set = self.sample_props.entry(fk).or_default();
                if !set.contains("file_path") {
                    set.insert("file_path".to_owned());
                }
            }
            *self.triple_counts.entry((fk, rel_id, tk)).or_insert(0) += 1;
        }
        Ok(())
    }

    fn on_edge_deleted(
        &mut self,
        tx: &Transaction<'_>,
        from_nid: i64,
        rel_id: i32,
        to_nid: i64,
    ) -> Result<()> {
        if !self.enabled {
            return Ok(());
        }
        *self.rel_counts.entry(rel_id).or_insert(0) -= 1;
        if let (Some(fk), Some(tk)) = (
            self.resolve_nid_kind(tx, from_nid)?,
            self.resolve_nid_kind(tx, to_nid)?,
        ) {
            *self.triple_counts.entry((fk, rel_id, tk)).or_insert(0) -= 1;
        }
        Ok(())
    }

    fn delete_edges_returning(
        &mut self,
        tx: &Transaction<'_>,
        sql_returning: &str,
        p: impl rusqlite::Params,
    ) -> Result<usize> {
        let mut deleted: Vec<(i64, i32, i64)> = Vec::new();
        {
            let mut stmt = tx.prepare_cached(sql_returning)?;
            for row in stmt.query_map(p, |r| {
                Ok((r.get::<_, i64>(0)?, r.get::<_, i32>(1)?, r.get::<_, i64>(2)?))
            })? {
                deleted.push(row?);
            }
        }
        let cnt = deleted.len();
        if self.enabled {
            for (from_nid, rel_id, to_nid) in deleted {
                self.on_edge_deleted(tx, from_nid, rel_id, to_nid)?;
            }
        }
        Ok(cnt)
    }

    fn finish(self, tx: &Transaction<'_>) -> Result<(usize, usize, Taxonomy)> {
        if !self.enabled {
            return rebuild_taxonomy_from_db(tx);
        }
        // Safety guard: if any bucket dipped negative (corrupted prior metadata), rebuild cleanly.
        if self.node_counts.values().any(|&c| c < 0)
            || self.rel_counts.values().any(|&c| c < 0)
            || self.triple_counts.values().any(|&c| c < 0)
        {
            return rebuild_taxonomy_from_db(tx);
        }

        let mut total_nodes = 0usize;
        let mut node_rows: Vec<(i32, String, u64)> = Vec::with_capacity(self.node_counts.len());
        for (kid, cnt_i64) in self.node_counts {
            if cnt_i64 <= 0 {
                continue;
            }
            let cnt = cnt_i64 as u64;
            total_nodes += cnt as usize;
            if let Some(label) = decode_node_kind(kid) {
                node_rows.push((kid, label.to_owned(), cnt));
            }
        }
        node_rows.sort_by(|a, b| b.2.cmp(&a.2).then_with(|| a.1.cmp(&b.1)));
        let node_kinds = node_rows
            .into_iter()
            .map(|(kind_id, kind, count)| NodeKindStats {
                kind,
                kind_id,
                count,
                sample_properties: self
                    .sample_props
                    .get(&kind_id)
                    .map(|s| s.iter().cloned().collect())
                    .unwrap_or_default(),
            })
            .collect();

        let mut total_edges = 0usize;
        let mut rel_rows: Vec<(i32, String, u64)> = Vec::with_capacity(self.rel_counts.len());
        for (kid, cnt_i64) in self.rel_counts {
            if cnt_i64 <= 0 {
                continue;
            }
            let cnt = cnt_i64 as u64;
            total_edges += cnt as usize;
            if let Some(label) = decode_rel_kind(kid) {
                rel_rows.push((kid, label.to_owned(), cnt));
            }
        }
        rel_rows.sort_by(|a, b| b.2.cmp(&a.2).then_with(|| a.1.cmp(&b.1)));
        let relationship_kinds = rel_rows
            .into_iter()
            .map(|(kind_id, kind, count)| RelationshipKindStats {
                kind,
                kind_id,
                count,
            })
            .collect();

        let mut triples: Vec<TaxonomyTriple> = Vec::with_capacity(self.triple_counts.len());
        for ((fk, rk, tk), cnt_i64) in self.triple_counts {
            if cnt_i64 <= 0 {
                continue;
            }
            if let (Some(fl), Some(rl), Some(tl)) =
                (decode_node_kind(fk), decode_rel_kind(rk), decode_node_kind(tk))
            {
                triples.push(TaxonomyTriple {
                    from_kind: fl.to_owned(),
                    relationship: rl.to_owned(),
                    to_kind: tl.to_owned(),
                    count: cnt_i64 as u64,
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

        Ok((
            total_nodes,
            total_edges,
            Taxonomy {
                total_nodes: total_nodes as u64,
                total_edges: total_edges as u64,
                node_kinds,
                relationship_kinds,
                triples,
                relationship_properties: self.rel_props.into_iter().collect(),
            },
        ))
    }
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
