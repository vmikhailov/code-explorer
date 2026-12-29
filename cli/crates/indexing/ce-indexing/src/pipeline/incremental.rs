//! In-place Evidence-driven incremental indexing (`O(dirty files)` without sidecar caches).
//!
//! When a workspace already has a compatible `graph.db` v8 and only a small set of non-manifest
//! source files changed (added / modified / deleted):
//! 1. Verifies SHA-256 hashes for mtime-changed files (instant `MetadataOnly` fast path if unchanged).
//! 2. Hydrates only the lightweight project skeleton, existing L4 shared resources, and referenced
//!    target symbol candidates from `graph.db`.
//! 3. Re-parses ONLY dirty files (L3 + L4 with `SymbolEvidenceProps`) and runs local L5 passes
//!    (`Constants`, `SymbolResolution`, `ArgPropagation`, `LateBinding`, `CQRS`, `Transactions`,
//!    `Caches`, `JobsPolicies`, `OrmSensitivity`).
//! 4. Submits an [`IncrementalGraphDelta`] to `ce-storage`, which preserves `nid`s (and all
//!    inbound edges from untouched files) for surviving node IDs, recomputes affected Layer 5
//!    rolled-up `RolledUpEvidenceProps` from live symbol-level edges, and prunes orphaned shared
//!    Layer 4 resources inside a single WAL transaction.

use std::collections::BTreeMap;
use std::time::Instant;

use ce_ontology::{
    node_kinds_in_sql, rel_kinds_in_sql, DataSensitivity, EdgeData, FileProps, FolderProps,
    GraphNode, NodeData, NodeKind, OntologyLayer, ProjectSyntaxProps, RelationshipKind,
    PROJECT_ROLE_KINDS,
};
use ce_parser_sdk::{ParserId, ParserRegistry};
use ce_storage::{
    DeltaEdge, DeltaNode, FileExtendedKeys, FileRegistryEntry, GraphStore, IncrementalGraphDelta,
    IndexedGraphWriter, StoredFileRegistry,
};
use rayon::prelude::*;
use rustc_hash::{FxHashMap, FxHashSet};
use serde_json::json;

use crate::discovery::{read_file_and_hash, DiscoveredFile, DiscoveryResult};
use crate::error::IndexResult;
use crate::graph::profile::should_persist_node;
use crate::graph::scratch::{AnalysisScratch, BrokerWrapperSeed, FnParamSignal, VarBinding};
use crate::graph::{NodeIdx, WorkGraph};
use crate::ids;
use crate::options::{
    IndexOptions, IndexStats, KeyIndexMode, ParsingOptions, PhaseTimings, ScanDiagnostics,
};
use crate::ownership::{OwnershipIndex, ResolvedProject};
use crate::passes::{
    arg_propagation::ArgPropagationPass, backward_provenance::BackwardProvenancePass,
    caches::CachesPass, constants::ConstantsPass, cqrs::CqrsPass,
    databases::run_incremental_database_links, infra_isolation::prune_incremental_infra_leaks,
    jobs_policies::JobsPoliciesPass, late_binding::LateBindingPass, orm_sensitivity::OrmSensitivityPass,
    symbol_resolution::SymbolResolutionPass, transactions::TransactionsPass, GraphPass,
    PassContext,
};
use crate::persist::{
    collect_extended_file_keys, META_CONFIG_FINGERPRINT_KEY, META_CQRS_WRAPPERS_KEY,
    META_INDEXER_ENGINE_KEY, META_INDEXER_ENGINE_VALUE, META_KEY_INDEX_MODE_KEY,
    META_MAX_LAYER_KEY, META_ONTOLOGY_SCHEMA_KEY, META_ONTOLOGY_SCHEMA_VALUE,
    META_PARSING_OPTIONS_KEY, META_SCAN_PROFILE_KEY, META_SEMANTICS_VERSION_KEY,
};
use crate::pipeline::layer3_4::{
    merge_outcomes_batch, outcome_path, process_one_file, FileWorkOutcome,
};
use crate::pipeline::{deserialize_edge_data, deserialize_node_data};
use crate::progress::{ProgressPhase, ProgressTracker};
use crate::semantics::{SemanticsRegistry, SEMANTICS_VERSION};

/// Maximum number of dirty files eligible for in-place incremental update before falling back
/// to a full parallel rebuild (which also compacts `nid`s and rebuilds B-trees sequentially).
const MAX_INCREMENTAL_DIRTY_FILES: usize = 200;

/// Result of attempting an incremental update.
pub enum IncrementalOutcome {
    /// Incremental (or metadata-only no-op) update completed and committed to `graph.db`.
    Completed(Box<IndexStats>),
    /// Conditions require a clean full rebuild (e.g., manifest changed, >20% dirty, schema mismatch).
    FallbackFullScan,
}

/// Attempts an incremental update against an existing `graph.db`.
#[allow(clippy::too_many_arguments)]
pub fn try_incremental_update(
    options: &IndexOptions,
    discovery: &DiscoveryResult,
    prev: &StoredFileRegistry,
    parsers: &ParserRegistry,
    semantics: &SemanticsRegistry,
    started: Instant,
    discovery_ms: u64,
    tracker: &ProgressTracker,
) -> IndexResult<IncrementalOutcome> {
    // Only engage incremental mode on full-workspace L3+ scans with matching DB metadata.
    if options.clear
        || options.subtree_root.is_some()
        || options.parsing.max_layer < OntologyLayer::L3
        || !metadata_matches_incremental(options, discovery, prev)
    {
        return Ok(IncrementalOutcome::FallbackFullScan);
    }

    // 1. Classify discovered vs previous files and verify SHA-256 on mtime-changed files.
    let mut dirty_added: Vec<&DiscoveredFile> = Vec::new();
    let mut dirty_modified: Vec<&DiscoveredFile> = Vec::new();
    let mut metadata_only_entries: Vec<FileRegistryEntry> = Vec::new();
    let mut file_by_path: FxHashMap<&str, &DiscoveredFile> =
        FxHashMap::with_capacity_and_hasher(discovery.files.len(), Default::default());

    for df in &discovery.files {
        file_by_path.insert(df.rel_path.as_str(), df);
        match prev.files.get(&df.rel_path) {
            None => dirty_added.push(df),
            Some(prev_entry) => {
                if df.cached_hash.is_none() {
                    // Size or mtime changed: check real content hash to skip no-op touches.
                    if !df.is_oversized
                        && let Ok((_, actual_hash)) =
                            read_file_and_hash(&options.workspace_root, &df.rel_path)
                        && !prev_entry.content_hash.is_empty()
                        && actual_hash == prev_entry.content_hash
                    {
                        metadata_only_entries.push(FileRegistryEntry {
                            relative_path: df.rel_path.clone(),
                            content_hash: actual_hash,
                            last_modified_utc: df.mtime_utc.clone(),
                            size_bytes: df.size_bytes as i64,
                            project_path: prev_entry.project_path.clone(),
                        });
                        continue;
                    }
                    dirty_modified.push(df);
                }
            }
        }
    }

    let dirty_deleted: Vec<String> = discovery.deleted_paths.clone();

    // 2. Fast MetadataOnly path: content hashes identical, only timestamps shifted.
    if dirty_added.is_empty() && dirty_modified.is_empty() && dirty_deleted.is_empty() {
        if !metadata_only_entries.is_empty() {
            IndexedGraphWriter::update_file_registry_entries(
                &options.output_db,
                &metadata_only_entries,
                &[],
            )?;
        }
        let mut stats = IndexStats {
            files_discovered: discovery.files.len(),
            was_noop_fast_path: true,
            elapsed_ms: started.elapsed().as_millis() as u64,
            ..Default::default()
        };
        if options.diagnostics.is_enabled() {
            stats.diagnostics = Some(ScanDiagnostics {
                phases: PhaseTimings {
                    discovery_ms,
                    ..Default::default()
                },
                l5_inputs: None,
            });
        }
        tracker.complete("Workspace unchanged — updated file timestamps.", 0);
        return Ok(IncrementalOutcome::Completed(Box::new(stats)));
    }

    // 3. Manifest / detector / threshold guards -> full scan fallback.
    if dirty_added.iter().any(|f| f.is_manifest)
        || dirty_modified.iter().any(|f| f.is_manifest)
        || dirty_deleted
            .iter()
            .any(|p| parsers.match_manifest_parser(p).is_some())
    {
        return Ok(IncrementalOutcome::FallbackFullScan);
    }

    // Expand config file edits to their owning project's source files (or fallback if root-level).
    let mut dirty_set: FxHashSet<String> = FxHashSet::default();
    let mut config_projects_to_expand: FxHashSet<String> = FxHashSet::default();
    for df in dirty_added.iter().chain(dirty_modified.iter()) {
        dirty_set.insert(df.rel_path.clone());
        if parsers.is_known_config_file(&df.file_name) {
            let proj_dir = prev
                .files
                .get(&df.rel_path)
                .map(|e| e.project_path.as_str())
                .unwrap_or("");
            if proj_dir.is_empty() {
                return Ok(IncrementalOutcome::FallbackFullScan);
            }
            config_projects_to_expand.insert(proj_dir.to_owned());
        }
    }
    for del in &dirty_deleted {
        let fname = del.rsplit('/').next().unwrap_or(del);
        if parsers.is_known_config_file(fname) {
            let proj_dir = prev
                .files
                .get(del)
                .map(|e| e.project_path.as_str())
                .unwrap_or("");
            if proj_dir.is_empty() {
                return Ok(IncrementalOutcome::FallbackFullScan);
            }
            config_projects_to_expand.insert(proj_dir.to_owned());
        }
    }

    if !config_projects_to_expand.is_empty() {
        for df in &discovery.files {
            if df.is_manifest {
                continue;
            }
            if let Some(prev_e) = prev.files.get(&df.rel_path)
                && config_projects_to_expand.contains(&prev_e.project_path)
                && dirty_set.insert(df.rel_path.clone())
            {
                dirty_modified.push(df);
            }
        }
    }

    let total_dirty = dirty_added.len() + dirty_modified.len() + dirty_deleted.len();
    if total_dirty > MAX_INCREMENTAL_DIRTY_FILES
        || (discovery.files.len() >= 10 && total_dirty * 5 >= discovery.files.len())
    {
        return Ok(IncrementalOutcome::FallbackFullScan);
    }

    // 4. Open existing `graph.db` read-only and hydrate lightweight project/L4 skeleton.
    let Ok(store) = GraphStore::open_read_only(&options.output_db) else {
        return Ok(IncrementalOutcome::FallbackFullScan);
    };

    let mut graph = WorkGraph::new();
    let mut scratch = AnalysisScratch::default();
    let mut hydrated_nodes: FxHashSet<NodeIdx> = FxHashSet::default();

    // Collect all files to re-parse (`added ∪ modified`) sorted deterministically BEFORE
    // hydrating the skeleton so we never hydrate nodes owned by dirty files.
    let mut files_to_parse: Vec<&DiscoveredFile> =
        Vec::with_capacity(dirty_added.len() + dirty_modified.len());
    files_to_parse.extend(dirty_added.iter().copied());
    files_to_parse.extend(dirty_modified.iter().copied());
    files_to_parse.sort_by(|a, b| a.rel_path.cmp(&b.rel_path));
    files_to_parse.dedup_by(|a, b| a.rel_path == b.rel_path);

    let all_dirty_paths: Vec<String> = {
        let mut set: FxHashSet<String> = FxHashSet::default();
        for df in &files_to_parse {
            set.insert(df.rel_path.clone());
        }
        for p in &dirty_deleted {
            set.insert(p.clone());
        }
        let mut v: Vec<String> = set.into_iter().collect();
        v.sort();
        v
    };
    let dirty_path_set: FxHashSet<&str> = all_dirty_paths.iter().map(String::as_str).collect();

    let Some(skeleton) =
        hydrate_workspace_skeleton(
            &store,
            &dirty_path_set,
            parsers,
            &mut graph,
            &mut hydrated_nodes,
        )
    else {
        return Ok(IncrementalOutcome::FallbackFullScan);
    };
    let ownership = skeleton.ownership;
    let has_projects = !ownership.projects().is_empty();
    let run_l4 = options.parsing.max_layer >= OntologyLayer::L4;

    // Snapshot old Endpoints & Endpoint callers for dirty files BEFORE parsing, so we can detect
    // cross-service endpoint contract changes or project role shifts (`Service <-> Library`).
    let old_dirty_endpoints = load_old_file_endpoints(&store, &all_dirty_paths);

    // 5. Materialize `Folder` and `File` nodes for `files_to_parse` and link to `Project`/`Folder`.
    let l3_t = Instant::now();
    tracker.end_phase(
        ProgressPhase::Discovery,
        format!(
            "Incremental update: {} modified/added, {} deleted.",
            files_to_parse.len(),
            dirty_deleted.len()
        ),
        files_to_parse.len(),
        discovery.files.len(),
    );
    tracker.begin_phase(
        ProgressPhase::Layer3_4,
        format!("Re-indexing {} changed file(s)...", files_to_parse.len()),
    );

    let mut existing_folders = load_existing_folders(&store, &files_to_parse, &mut graph, &mut hydrated_nodes);
    let mut affected_project_ids: FxHashSet<String> = FxHashSet::default();
    let mut dirty_file_indices: FxHashSet<NodeIdx> = FxHashSet::default();
    let root_norm = options
        .workspace_root
        .to_string_lossy()
        .replace('\\', "/");
    let root_trimmed = root_norm.trim_end_matches('/');

    for df in &files_to_parse {
        let parent_idx = ensure_folder_chain(
            &df.rel_dir,
            skeleton.files_struct,
            &mut existing_folders,
            &mut graph,
        );
        let full_path = if root_trimmed.is_empty() {
            df.rel_path.clone()
        } else {
            format!("{root_trimmed}/{}", df.rel_path)
        };
        let file_id = ids::file_id(&df.rel_path);
        let (fidx, _) = graph.add_node_or_get(
            GraphNode::new(
                file_id,
                df.file_name.clone(),
                NodeData::File(FileProps {
                    full_path,
                    extension: df.extension.clone(),
                    size_bytes: df.size_bytes,
                    artifact_role: df.artifact_role,
                    is_test: ce_parser_sdk::is_test_file_path(&df.rel_path),
                    ..Default::default()
                }),
            )
            .with_path(df.rel_path.clone())
            .with_file_path(df.rel_path.clone()),
        );
        dirty_file_indices.insert(fidx);
        graph.add_edge(parent_idx, fidx, RelationshipKind::Contains, EdgeData::None);
        if let Some((_, proj)) = ownership.owner_of(&df.rel_path)
            && let Some(pidx) = proj.graph_node
        {
            graph.add_edge(pidx, fidx, RelationshipKind::Contains, EdgeData::None);
            graph.set_owner(fidx, Some(fidx), Some(pidx), 0);
            affected_project_ids.insert(proj.id.clone());
        } else {
            graph.set_owner(fidx, Some(fidx), None, 0);
        }
    }

    for del in &dirty_deleted {
        if let Some((_, proj)) = ownership.owner_of(del) {
            affected_project_ids.insert(proj.id.clone());
        }
    }

    // 6. Parse ONLY `files_to_parse` via existing Layer 3/4 workers.
    let mut stats = IndexStats {
        files_discovered: discovery.files.len(),
        projects_discovered: ownership.projects().len(),
        was_incremental: true,
        ..Default::default()
    };

    let mut outcomes: Vec<FileWorkOutcome> = if files_to_parse.len() <= 1 {
        files_to_parse
            .iter()
            .map(|df| {
                process_one_file(
                    options,
                    discovery,
                    df,
                    parsers,
                    semantics,
                    &ownership,
                    has_projects,
                    run_l4,
                )
            })
            .collect()
    } else {
        files_to_parse
            .par_iter()
            .map(|df| {
                process_one_file(
                    options,
                    discovery,
                    df,
                    parsers,
                    semantics,
                    &ownership,
                    has_projects,
                    run_l4,
                )
            })
            .collect()
    };
    outcomes.sort_by(|a, b| outcome_path(a).cmp(outcome_path(b)));

    // Pre-hydrate any existing shared `Query` nodes (`qry:<hash>`) declared in untouched files
    // whose IDs appear in the dirty batch's L4 output so `merge_outcomes_batch` reuses them
    // without attaching a duplicate `DECLARED_IN -> dirty_file` edge.
    {
        let mut l4_query_ids: FxHashSet<String> = FxHashSet::default();
        for o in &outcomes {
            if let FileWorkOutcome::Ready { snapshot, .. } = o
                && let Some(ref l4) = snapshot.layer4
            {
                for n in &l4.nodes {
                    if n.kind() == NodeKind::Query {
                        l4_query_ids.insert(n.id.clone());
                    }
                }
            }
        }
        if !l4_query_ids.is_empty() {
            let id_refs: Vec<&str> = l4_query_ids.iter().map(String::as_str).collect();
            hydrate_nodes_by_ids(
                &store,
                &id_refs,
                &dirty_path_set,
                &ownership,
                parsers,
                &mut graph,
                &mut hydrated_nodes,
            );
        }
    }

    let mut updated_registry_entries: Vec<FileRegistryEntry> = metadata_only_entries;
    let mut issue_seq: u32 = 0;
    merge_outcomes_batch(
        outcomes,
        &ownership,
        run_l4,
        skeleton.syntax_struct,
        skeleton.semantic_struct,
        &mut graph,
        &mut scratch,
        &mut stats,
        &mut updated_registry_entries,
        &mut issue_seq,
    );
    let layer3_4_ms = l3_t.elapsed().as_millis() as u64;

    // Router mount / global route prefix edits affect other controller files in the project -> full scan.
    if !scratch.route_mounts.is_empty() || !scratch.global_route_prefixes.is_empty() {
        return Ok(IncrementalOutcome::FallbackFullScan);
    }

    // Load persisted broker wrappers (`cqrs_wrappers_v1`). If a dirty file declares a known
    // broker wrapper or introduces a new dynamic broker sink, fall back to a full scan so all
    // cross-file callers of that wrapper are re-evaluated.
    let persisted_cqrs_wrappers: Vec<BrokerWrapperSeed> = prev
        .metadata
        .get(META_CQRS_WRAPPERS_KEY)
        .and_then(|raw| serde_json::from_str::<Vec<BrokerWrapperSeed>>(raw).ok())
        .unwrap_or_default();
    if !scratch.dynamic_topic_sinks.is_empty()
        || persisted_cqrs_wrappers.iter().any(|w| {
            graph
                .get_by_id(&w.fn_id)
                .is_some_and(|idx| !hydrated_nodes.contains(&idx))
        })
    {
        return Ok(IncrementalOutcome::FallbackFullScan);
    }

    // Check whether Endpoint set changed in a way that could shift Project role (`AttributionPass`)
    // or affect cross-service `CALLS_ENDPOINT` late-binding from untouched files.
    let new_dirty_endpoints: FxHashSet<String> = graph
        .nodes_of_kind(NodeKind::Endpoint)
        .filter(|n| !hydrated_nodes.contains(n))
        .map(|n| graph.node(n).id.clone())
        .collect();
    if new_dirty_endpoints != old_dirty_endpoints.endpoint_ids {
        let removed_had_external_callers = old_dirty_endpoints.had_external_callers;
        let project_ep_boundary_crossed = (!old_dirty_endpoints.endpoint_ids.is_empty()
            && new_dirty_endpoints.is_empty())
            || (old_dirty_endpoints.endpoint_ids.is_empty() && !new_dirty_endpoints.is_empty());
        if removed_had_external_callers || project_ep_boundary_crossed {
            return Ok(IncrementalOutcome::FallbackFullScan);
        }
    }

    // 7. Hydrate ONLY symbol candidates referenced by `scratch.unresolved_refs` and run local L5!
    let l5_t = Instant::now();
    let mut modified_shared_nodes: FxHashSet<NodeIdx> = FxHashSet::default();
    if options.parsing.max_layer >= OntologyLayer::L5 {
        if !persisted_cqrs_wrappers.is_empty() {
            hydrate_nodes_by_ids(
                &store,
                &persisted_cqrs_wrappers
                    .iter()
                    .map(|w| w.fn_id.as_str())
                    .collect::<Vec<_>>(),
                &dirty_path_set,
                &ownership,
                parsers,
                &mut graph,
                &mut hydrated_nodes,
            );
            scratch.seeded_broker_wrappers = persisted_cqrs_wrappers;
        }
        hydrate_referenced_symbol_targets(
            &store,
            options,
            discovery,
            parsers,
            semantics,
            &dirty_path_set,
            &mut scratch,
            &ownership,
            has_projects,
            &mut graph,
            &mut hydrated_nodes,
        );

        let old_table_sens: FxHashMap<NodeIdx, DataSensitivity> = graph
            .nodes_of_kind(NodeKind::Table)
            .filter(|n| hydrated_nodes.contains(n))
            .filter_map(|n| match graph.data(n) {
                NodeData::Table(tp) => Some((n, tp.sensitivity)),
                _ => None,
            })
            .collect();
        let sens_reset_tables = hydrate_table_sensitivity_peers(
            &store,
            &all_dirty_paths,
            &mut graph,
            &mut hydrated_nodes,
        );
        for &tbl_idx in &sens_reset_tables {
            if let NodeData::Table(tp) = graph.data_mut(tbl_idx) {
                tp.sensitivity = DataSensitivity::Unspecified;
            }
        }

        {
            let mut pctx = PassContext {
                graph: &mut graph,
                scratch: &mut scratch,
                parsers,
                semantics,
                options,
            };
            let _ = ConstantsPass.run(&mut pctx);
            let sym_stats = SymbolResolutionPass.run(&mut pctx);
            stats.unresolved_refs_resolved = sym_stats.refs_resolved;
            let _ = ArgPropagationPass.run(&mut pctx);
        }
        hydrate_backward_provenance_context(
            &store,
            options,
            discovery,
            parsers,
            semantics,
            &dirty_path_set,
            &ownership,
            has_projects,
            &mut graph,
            &mut hydrated_nodes,
            &mut scratch,
        );
        let mut pctx = PassContext {
            graph: &mut graph,
            scratch: &mut scratch,
            parsers,
            semantics,
            options,
        };
        let _ = BackwardProvenancePass.run(&mut pctx);
        let _ = LateBindingPass.run(&mut pctx);
        let _ = CqrsPass.run(&mut pctx);
        let _ = TransactionsPass.run(&mut pctx);
        let _ = CachesPass.run(&mut pctx);
        let _ = JobsPoliciesPass.run(&mut pctx);

        // If dirty files crossed a project `Job` boundary (`0 <-> >0`), `AttributionPass` may add
        // or remove the `Worker` primary/secondary role -> fall back to a full scan.
        let new_dirty_jobs: FxHashSet<String> = pctx
            .graph
            .nodes_of_kind(NodeKind::Job)
            .filter(|n| !hydrated_nodes.contains(n))
            .map(|n| pctx.graph.node(n).id.clone())
            .collect();
        let job_boundary_crossed = (!old_dirty_endpoints.job_ids.is_empty()
            && new_dirty_jobs.is_empty())
            || (old_dirty_endpoints.job_ids.is_empty() && !new_dirty_jobs.is_empty());
        if job_boundary_crossed {
            return Ok(IncrementalOutcome::FallbackFullScan);
        }

        let _ = OrmSensitivityPass.run(&mut pctx);
        let _ = run_incremental_database_links(&mut pctx);
        let _ = prune_incremental_infra_leaks(pctx.graph, &hydrated_nodes);
        for (tbl_idx, old_sens) in old_table_sens {
            if let NodeData::Table(tp) = graph.data(tbl_idx)
                && tp.sensitivity != old_sens
            {
                modified_shared_nodes.insert(tbl_idx);
            }
        }

        // Attach newly discovered Tables to owning Project's existing Database / DbSchema.
        link_new_tables_to_existing_databases(
            &mut graph,
            &hydrated_nodes,
            skeleton.semantic_struct,
        );
        // Emit canonical 1-to-1 inverse mirrors (`CALLED_BY`, `ACCESSED_BY`, `PUBLISHED_BY`,
        // `SUBSCRIBED_BY`, `EXPOSED_BY`, `IMPLEMENTED_BY`, `TRIGGERS`) for dirty nodes.
        emit_local_mirror_edges(&mut graph, &hydrated_nodes);
    } else if options.parsing.max_layer >= OntologyLayer::L3 {
        hydrate_referenced_symbol_targets(
            &store,
            options,
            discovery,
            parsers,
            semantics,
            &dirty_path_set,
            &mut scratch,
            &ownership,
            has_projects,
            &mut graph,
            &mut hydrated_nodes,
        );
        let mut pctx = PassContext {
            graph: &mut graph,
            scratch: &mut scratch,
            parsers,
            semantics,
            options,
        };
        let sym_stats = SymbolResolutionPass.run(&mut pctx);
        stats.unresolved_refs_resolved = sym_stats.refs_resolved;
    }
    let layer5_ms = l5_t.elapsed().as_millis() as u64;

    // 8. Build `IncrementalGraphDelta` and commit atomically in one WAL transaction.
    let extended_file_keys = if options.parsing.key_index == KeyIndexMode::Extended {
        collect_extended_file_keys(&graph, &scratch)
    } else {
        FxHashMap::default()
    };
    drop(scratch);
    drop(store);

    let persist_t = Instant::now();
    let delta = build_incremental_delta(
        options,
        &graph,
        &hydrated_nodes,
        &modified_shared_nodes,
        &all_dirty_paths,
        &dirty_deleted,
        updated_registry_entries,
        &affected_project_ids,
        &discovery.config_fingerprint,
        extended_file_keys,
    )?;

    let write_stats = IndexedGraphWriter::apply_incremental_delta(&options.output_db, &delta)?;
    let (final_nodes, final_edges) = if options.parsing.max_layer >= OntologyLayer::L5 {
        crate::passes::clusters::refresh_l5_clusters_in_db(
            &options.output_db,
            &options.workspace_root,
            parsers,
        )?
        .unwrap_or((write_stats.total_nodes, write_stats.total_edges))
    } else {
        (write_stats.total_nodes, write_stats.total_edges)
    };
    let persist_ms = persist_t.elapsed().as_millis() as u64;

    stats.nodes_written = final_nodes;
    stats.edges_written = final_edges;
    stats.elapsed_ms = started.elapsed().as_millis() as u64;
    if options.diagnostics.is_enabled() {
        stats.diagnostics = Some(ScanDiagnostics {
            phases: PhaseTimings {
                discovery_ms,
                layer1_ms: 0,
                layer2_ms: 0,
                layer3_4_ms,
                layer5_ms,
                persist_ms,
            },
            l5_inputs: None,
        });
    }

    tracker.complete(
        format!(
            "Incremental update: {} file(s) updated, {} deleted in {}ms ({} nodes, {} relationships).",
            files_to_parse.len(),
            dirty_deleted.len(),
            stats.elapsed_ms,
            stats.nodes_written,
            stats.edges_written,
        ),
        stats.nodes_written,
    );
    Ok(IncrementalOutcome::Completed(Box::new(stats)))
}

fn metadata_matches_incremental(
    options: &IndexOptions,
    discovery: &DiscoveryResult,
    prev: &StoredFileRegistry,
) -> bool {
    let meta = &prev.metadata;
    let max_layer_s = options.parsing.max_layer.as_u8().to_string();
    let parsing_matches = ParsingOptions::from_metadata(meta)
        .map(|stored| stored == options.parsing.normalized())
        .unwrap_or(false);
    meta.get(META_INDEXER_ENGINE_KEY).map(String::as_str) == Some(META_INDEXER_ENGINE_VALUE)
        && meta.get(META_ONTOLOGY_SCHEMA_KEY).map(String::as_str)
            == Some(META_ONTOLOGY_SCHEMA_VALUE)
        && meta.get(META_SEMANTICS_VERSION_KEY).map(String::as_str) == Some(SEMANTICS_VERSION)
        && meta.get(META_SCAN_PROFILE_KEY).map(String::as_str)
            == Some(options.parsing.profile.as_str())
        && meta.get(META_MAX_LAYER_KEY).map(String::as_str) == Some(max_layer_s.as_str())
        && parsing_matches
        && meta
            .get(ce_storage::schema::META_FILE_CARDS_VERSION_KEY)
            .map(String::as_str)
            == Some(ce_storage::schema::META_FILE_CARDS_VERSION_VALUE)
        && meta.get(META_CONFIG_FINGERPRINT_KEY).map(String::as_str)
            == Some(discovery.config_fingerprint.as_str())
}

struct WorkspaceSkeleton {
    files_struct: NodeIdx,
    syntax_struct: NodeIdx,
    semantic_struct: Option<NodeIdx>,
    ownership: OwnershipIndex,
}

fn hydrate_workspace_skeleton(
    store: &GraphStore,
    dirty_path_set: &FxHashSet<&str>,
    parsers: &ParserRegistry,
    graph: &mut WorkGraph,
    hydrated_nodes: &mut FxHashSet<NodeIdx>,
) -> Option<WorkspaceSkeleton> {
    let empty = BTreeMap::new();
    let skeleton_kinds = node_kinds_in_sql(&[
        NodeKind::Workspace,
        NodeKind::FilesStructure,
        NodeKind::ProjectsStructure,
        NodeKind::SyntaxStructure,
        NodeKind::SemanticStructure,
        NodeKind::Project,
        NodeKind::ProjectSyntax,
        NodeKind::Package,
        NodeKind::Service,
        NodeKind::App,
        NodeKind::Worker,
        NodeKind::CliTool,
        NodeKind::Library,
        NodeKind::SharedLibrary,
        NodeKind::Test,
        NodeKind::TestSuite,
        NodeKind::Endpoint,
        NodeKind::EntryPoint,
        NodeKind::Table,
        NodeKind::Database,
        NodeKind::DbSchema,
        NodeKind::DataSet,
        NodeKind::Topic,
        NodeKind::ExternalService,
        NodeKind::Cache,
        NodeKind::Transaction,
        NodeKind::Policy,
        NodeKind::Job,
        NodeKind::Message,
        NodeKind::Procedure,
    ]);
    let n_fp = ce_ontology::node_file_path_sql("n");
    let sql = format!(
        "SELECT n.nid, n.id, n.kind, coalesce(n.name, ''), coalesce(n.path, ''), coalesce({n_fp}, ''), json(n.properties) \
         FROM nodes n WHERE n.kind IN ({skeleton_kinds});"
    );
    let nres = store.execute_sql(&sql, &empty).ok()?;
    let mut nid_to_idx: FxHashMap<i64, NodeIdx> = FxHashMap::default();
    let mut proj_nids: FxHashMap<i64, usize> = FxHashMap::default();
    let mut resolved_projects: Vec<ResolvedProject> = Vec::new();
    let mut syntax_by_proj_id: FxHashMap<String, NodeIdx> = FxHashMap::default();

    for row in &nres.rows {
        let Some(nid) = row[0].as_i64() else { continue };
        let id = row[1].as_str().unwrap_or("");
        let kind_id = row[2].as_i64().unwrap_or(0) as i32;
        let name = row[3].as_str().unwrap_or("");
        let path = row[4].as_str().unwrap_or("");
        let fp = row[5].as_str().unwrap_or("");
        let Some(kind) = NodeKind::from_id(kind_id) else { continue };
        // Never hydrate stale `Endpoint` / `EntryPoint` owned strictly by a dirty file.
        if matches!(kind, NodeKind::Endpoint | NodeKind::EntryPoint)
            && !fp.is_empty()
            && dirty_path_set.contains(fp)
        {
            continue;
        }
        let Some(data) = deserialize_node_data(kind, &row[6]) else { continue };

        let mut gnode = GraphNode::new(id, name, data.clone());
        if !path.is_empty() {
            gnode = gnode.with_path(path);
        }
        if !fp.is_empty() {
            gnode = gnode.with_file_path(fp);
        }
        let (idx, _) = graph.add_node_or_get(gnode);
        hydrated_nodes.insert(idx);
        nid_to_idx.insert(nid, idx);

        if kind == NodeKind::Project
            && let NodeData::Project(pp) = data
        {
            let p_idx = resolved_projects.len();
            let role_kind = NodeKind::from_label(&pp.role).unwrap_or(NodeKind::Library);
            resolved_projects.push(ResolvedProject {
                id: id.to_owned(),
                name: name.to_owned(),
                rel_dir: path.trim_matches('/').to_owned(),
                manifest_path: fp.to_owned(),
                ecosystem: pp.ecosystem,
                project_type: pp.project_type,
                role: role_kind,
                is_test: pp.is_test,
                is_aggregator: pp.is_aggregator,
                parser_id: ParserId("project"),
                package_name: pp.package_name,
                package_version: pp.package_version,
                target_framework: pp.target_framework,
                packages: Vec::new(),
                produced_packages: Vec::new(),
                graph_node: Some(idx),
                syntax_node: None,
                semantic_node: None,
            });
            proj_nids.insert(nid, p_idx);
        } else if kind == NodeKind::ProjectSyntax {
            syntax_by_proj_id.insert(id.to_owned(), idx);
        }
    }

    let files_struct = graph.get_by_id(ids::FILES_STRUCT_ID)?;
    let syntax_struct = graph.get_by_id(ids::SYNTAX_STRUCT_ID).unwrap_or_else(|| {
        let (idx, _) = graph.add_node_or_get(GraphNode::new(
            ids::SYNTAX_STRUCT_ID,
            "Syntax",
            NodeData::SyntaxStructure,
        ));
        hydrated_nodes.insert(idx);
        idx
    });
    let semantic_struct = graph.get_by_id(ids::SEMANTIC_STRUCT_ID);

    // Load skeleton edges driven strictly from the already-loaded skeleton `nid`s via
    // `idx_edges_from_kind_to` (never scanning hundreds of thousands of file-level `CONTAINS` edges).
    let rels_sql = rel_kinds_in_sql(&[
        RelationshipKind::DependsOn,
        RelationshipKind::BelongsTo,
        RelationshipKind::Contains,
        RelationshipKind::UsesDb,
        RelationshipKind::ImplementedBy,
    ]);
    let skel_nids: Vec<i64> = nid_to_idx.keys().copied().collect();
    for chunk in skel_nids.chunks(400) {
        let in_list = chunk
            .iter()
            .map(i64::to_string)
            .collect::<Vec<_>>()
            .join(",");
        let edge_sql = format!(
            "SELECT e.from_id, e.to_id, e.kind, json(e.properties) FROM edges e \
             WHERE e.from_id IN ({in_list}) AND e.kind IN ({rels_sql});"
        );
        if let Ok(eres) = store.execute_sql(&edge_sql, &empty) {
            for row in &eres.rows {
                let Some(fnid) = row[0].as_i64() else { continue };
                let Some(tnid) = row[1].as_i64() else { continue };
                let kid = row[2].as_i64().unwrap_or(0) as i32;
                let Some(rkind) = RelationshipKind::from_id(kid) else { continue };
                let (Some(&fidx), Some(&tidx)) = (nid_to_idx.get(&fnid), nid_to_idx.get(&tnid)) else {
                    continue;
                };
                let edata = deserialize_edge_data(rkind, &row[3]);
                graph.add_edge(fidx, tidx, rkind, edata);

                if rkind == RelationshipKind::DependsOn
                    && let Some(&p_pos) = proj_nids.get(&fnid)
                    && graph.node(tidx).kind() == NodeKind::Package
                {
                    let pkg_name = graph.node(tidx).name.to_ascii_lowercase();
                    resolved_projects[p_pos].packages.push(pkg_name);
                }
            }
        }
    }

    // Attach `syntax_node` for each `ResolvedProject` (creating if missing).
    for proj in &mut resolved_projects {
        let ps_id = ids::project_syntax_id(&proj.id);
        if let Some(&ps_idx) = syntax_by_proj_id.get(&ps_id) {
            proj.syntax_node = Some(ps_idx);
        } else {
            let (ps_idx, _) = graph.add_node_or_get(GraphNode::new(
                ps_id,
                format!("{} syntax", proj.name),
                NodeData::ProjectSyntax(ProjectSyntaxProps {
                    project_name: proj.name.clone(),
                }),
            ));
            graph.add_edge(syntax_struct, ps_idx, RelationshipKind::Contains, EdgeData::None);
            if let Some(pnode) = proj.graph_node {
                graph.add_edge(ps_idx, pnode, RelationshipKind::BelongsTo, EdgeData::None);
            }
            proj.syntax_node = Some(ps_idx);
        }
    }

    let ownership = OwnershipIndex::build(resolved_projects);

    // Hydrate ORM entity `Type -[:PersistedIn]-> Table` links (typically ~10–300 rows) so
    // `run_incremental_database_links` resolves `Repository<Entity>` -> `Table` accurately.
    let table_nids: Vec<i64> = nid_to_idx
        .iter()
        .filter_map(|(&nid, &idx)| (graph.node(idx).kind() == NodeKind::Table).then_some(nid))
        .collect();
    if !table_nids.is_empty() {
        let t_fp = ce_ontology::node_file_path_sql("t");
        for chunk in table_nids.chunks(400) {
            let in_list = chunk
                .iter()
                .map(i64::to_string)
                .collect::<Vec<_>>()
                .join(",");
            let pers_sql = format!(
                "SELECT t.nid, t.id, t.kind, coalesce(t.name, ''), coalesce(t.path, ''), coalesce({t_fp}, ''), json(t.properties), e.to_id \
                 FROM edges e \
                 CROSS JOIN nodes t ON t.nid = e.from_id AND t.kind = {} \
                 WHERE e.to_id IN ({in_list}) AND e.kind = {};",
                NodeKind::Type.id(),
                RelationshipKind::PersistedIn.id(),
            );
            if let Ok(pres) = store.execute_sql(&pers_sql, &empty) {
                for row in &pres.rows {
                    let Some(tbl_nid) = row[7].as_i64() else { continue };
                    let Some(&tbl_idx) = nid_to_idx.get(&tbl_nid) else { continue };
                    if let Some((_, ty_idx)) = hydrate_row_into_graph(
                        &row[..7],
                        dirty_path_set,
                        &ownership,
                        parsers,
                        graph,
                        hydrated_nodes,
                    ) {
                        graph.add_edge(ty_idx, tbl_idx, RelationshipKind::PersistedIn, EdgeData::None);
                    }
                }
            }
        }
    }

    // Assign `owner_project` and `runtime_family` on hydrated `Endpoint`, `EntryPoint`, `Table`,
    // `Procedure` nodes so `LateBindingPass`, `OrmSensitivityPass`, and `SymbolResolutionPass`
    // respect project & language boundaries identically to full scan.
    for kind in [
        NodeKind::Endpoint,
        NodeKind::EntryPoint,
        NodeKind::Table,
        NodeKind::Procedure,
    ] {
        for nidx in graph.collect_kind(kind) {
            if let Some(fp) = graph.node(nidx).file_path.clone() {
                let proj_node = ownership.owner_of(&fp).and_then(|(_, p)| p.graph_node);
                let fam = runtime_family_for_path(parsers, &fp);
                if proj_node.is_some() || fam != 0 {
                    graph.set_owner(nidx, None, proj_node, fam);
                }
            }
        }
    }

    Some(WorkspaceSkeleton {
        files_struct,
        syntax_struct,
        semantic_struct,
        ownership,
    })
}

fn load_existing_folders(
    store: &GraphStore,
    files: &[&DiscoveredFile],
    graph: &mut WorkGraph,
    hydrated_nodes: &mut FxHashSet<NodeIdx>,
) -> FxHashMap<String, NodeIdx> {
    let mut wanted_dirs: FxHashSet<String> = FxHashSet::default();
    for df in files {
        let mut dir = df.rel_dir.as_str();
        while !dir.is_empty() {
            if !wanted_dirs.insert(dir.to_owned()) {
                break;
            }
            dir = match dir.rsplit_once('/') {
                Some((parent, _)) => parent,
                None => "",
            };
        }
    }
    let mut map: FxHashMap<String, NodeIdx> = FxHashMap::default();
    if wanted_dirs.is_empty() {
        return map;
    }
    let dirs_vec: Vec<String> = wanted_dirs.into_iter().collect();
    for chunk in dirs_vec.chunks(200) {
        let mut params = BTreeMap::new();
        let mut ph = Vec::with_capacity(chunk.len());
        for (i, d) in chunk.iter().enumerate() {
            let k = format!("d{i}");
            ph.push(format!("@{k}"));
            params.insert(k, json!(ids::folder_id(d)));
        }
        let sql = format!(
            "SELECT id, coalesce(name, ''), coalesce(path, '') FROM nodes WHERE kind = {} AND id IN ({});",
            NodeKind::Folder.id(),
            ph.join(", ")
        );
        if let Ok(res) = store.execute_sql(&sql, &params) {
            for row in &res.rows {
                let id = row[0].as_str().unwrap_or("");
                let name = row[1].as_str().unwrap_or("");
                let path = row[2].as_str().unwrap_or("");
                let (idx, _) = graph.add_node_or_get(
                    GraphNode::new(id, name, NodeData::Folder(FolderProps::default()))
                        .with_path(path),
                );
                hydrated_nodes.insert(idx);
                map.insert(path.to_owned(), idx);
            }
        }
    }
    map
}

fn ensure_folder_chain(
    rel_dir: &str,
    files_struct: NodeIdx,
    folders: &mut FxHashMap<String, NodeIdx>,
    graph: &mut WorkGraph,
) -> NodeIdx {
    if rel_dir.is_empty() {
        return files_struct;
    }
    if let Some(&existing) = folders.get(rel_dir) {
        return existing;
    }
    let parent_dir = match rel_dir.rsplit_once('/') {
        Some((p, _)) => p,
        None => "",
    };
    let parent_idx = ensure_folder_chain(parent_dir, files_struct, folders, graph);
    let name = rel_dir.rsplit('/').next().unwrap_or(rel_dir);
    let (idx, _) = graph.add_node_or_get(
        GraphNode::new(
            ids::folder_id(rel_dir),
            name,
            NodeData::Folder(FolderProps::default()),
        )
        .with_path(rel_dir),
    );
    graph.add_edge(parent_idx, idx, RelationshipKind::Contains, EdgeData::None);
    folders.insert(rel_dir.to_owned(), idx);
    idx
}

struct OldEndpointsSnapshot {
    endpoint_ids: FxHashSet<String>,
    job_ids: FxHashSet<String>,
    had_external_callers: bool,
}

fn load_old_file_endpoints(store: &GraphStore, dirty_paths: &[String]) -> OldEndpointsSnapshot {
    let mut out = OldEndpointsSnapshot {
        endpoint_ids: FxHashSet::default(),
        job_ids: FxHashSet::default(),
        had_external_callers: false,
    };
    if dirty_paths.is_empty() {
        return out;
    }
    for chunk in dirty_paths.chunks(150) {
        let mut params = BTreeMap::new();
        let mut ph = Vec::with_capacity(chunk.len());
        for (i, p) in chunk.iter().enumerate() {
            let k = format!("p{i}");
            ph.push(format!("@{k}"));
            params.insert(k, json!(p));
        }
        let ph_list = ph.join(", ");
        // Resolve dirty `File` `nid`s via `idx_nodes_kind_path` first (O(dirty_files)).
        let file_sql = format!(
            "SELECT nid FROM nodes WHERE kind = {} AND path IN ({ph_list});",
            NodeKind::File.id()
        );
        let mut file_nids: Vec<i64> = Vec::new();
        if let Ok(res) = store.execute_sql(&file_sql, &params) {
            for row in &res.rows {
                if let Some(nid) = row[0].as_i64() {
                    file_nids.push(nid);
                }
            }
        }

        let mut ep_nids: Vec<i64> = Vec::new();
        let mut seen_ep_nids: FxHashSet<i64> = FxHashSet::default();
        // 1a. Endpoints explicitly storing `file_path` (`idx_nodes_kind_file_path`).
        let ep_fp_sql = format!(
            "SELECT nid, id FROM nodes WHERE kind = {} AND file_path IN ({ph_list});",
            NodeKind::Endpoint.id()
        );
        if let Ok(res) = store.execute_sql(&ep_fp_sql, &params) {
            for row in &res.rows {
                if let (Some(nid), Some(id)) = (row[0].as_i64(), row[1].as_str()) {
                    out.endpoint_ids.insert(id.to_owned());
                    if seen_ep_nids.insert(nid) {
                        ep_nids.push(nid);
                    }
                }
            }
        }
        // 1b. Endpoints linked via `DECLARED_IN -> File` (`idx_edges_to_kind_from`).
        if !file_nids.is_empty() {
            let fnid_list = file_nids
                .iter()
                .map(i64::to_string)
                .collect::<Vec<_>>()
                .join(",");
            let ep_decl_sql = format!(
                "SELECT n.nid, n.id FROM edges e \
                 CROSS JOIN nodes n ON n.nid = e.from_id AND n.kind = {} \
                 WHERE e.to_id IN ({fnid_list}) AND e.kind = {};",
                NodeKind::Endpoint.id(),
                RelationshipKind::DeclaredIn.id(),
            );
            if let Ok(res) = store.execute_sql(&ep_decl_sql, &BTreeMap::new()) {
                for row in &res.rows {
                    if let (Some(nid), Some(id)) = (row[0].as_i64(), row[1].as_str()) {
                        out.endpoint_ids.insert(id.to_owned());
                        if seen_ep_nids.insert(nid) {
                            ep_nids.push(nid);
                        }
                    }
                }
            }
            // Snapshot `Job` nodes linked to functions declared in dirty files.
            let job_sql = format!(
                "SELECT DISTINCT j.id FROM edges df \
                 CROSS JOIN edges tr ON tr.to_id = df.from_id AND tr.kind = {} \
                 CROSS JOIN nodes j ON j.nid = tr.from_id AND j.kind = {} \
                 WHERE df.to_id IN ({fnid_list}) AND df.kind = {};",
                RelationshipKind::Triggers.id(),
                NodeKind::Job.id(),
                RelationshipKind::DeclaredIn.id(),
            );
            if let Ok(res) = store.execute_sql(&job_sql, &BTreeMap::new()) {
                for row in &res.rows {
                    if let Some(id) = row[0].as_str() {
                        out.job_ids.insert(id.to_owned());
                    }
                }
            }
        }
        if !ep_nids.is_empty() {
            let nid_list = ep_nids
                .iter()
                .map(i64::to_string)
                .collect::<Vec<_>>()
                .join(",");
            let c_fp = ce_ontology::node_file_path_sql("c");
            let caller_sql = format!(
                "SELECT DISTINCT coalesce({c_fp}, '') FROM edges e \
                 CROSS JOIN nodes c ON c.nid = e.from_id \
                 WHERE e.to_id IN ({nid_list}) AND e.kind = {};",
                RelationshipKind::CallsEndpoint.id()
            );
            if let Ok(res) = store.execute_sql(&caller_sql, &BTreeMap::new()) {
                for row in &res.rows {
                    let cfp = row[0].as_str().unwrap_or("");
                    if !cfp.is_empty() && !dirty_paths.iter().any(|d| d == cfp) {
                        out.had_external_callers = true;
                    }
                }
            }
        }
    }
    out
}

fn runtime_family_for_path(parsers: &ParserRegistry, rel_path: &str) -> u8 {
    if rel_path.is_empty() {
        return 0;
    }
    parsers
        .get_for_path(rel_path)
        .map(|p| p.runtime_family())
        .unwrap_or(0)
}

fn hydrate_nodes_by_ids(
    store: &GraphStore,
    node_ids: &[&str],
    dirty_path_set: &FxHashSet<&str>,
    ownership: &OwnershipIndex,
    parsers: &ParserRegistry,
    graph: &mut WorkGraph,
    hydrated_nodes: &mut FxHashSet<NodeIdx>,
) {
    if node_ids.is_empty() {
        return;
    }
    let n_fp = ce_ontology::node_file_path_sql("n");
    for chunk in node_ids.chunks(200) {
        let mut params = BTreeMap::new();
        let mut ph = Vec::with_capacity(chunk.len());
        for (i, id) in chunk.iter().enumerate() {
            if graph.get_by_id(id).is_some() {
                continue;
            }
            let k = format!("id{i}");
            ph.push(format!("@{k}"));
            params.insert(k, json!(id));
        }
        if ph.is_empty() {
            continue;
        }
        let sql = format!(
            "SELECT n.nid, n.id, n.kind, coalesce(n.name, ''), coalesce(n.path, ''), coalesce({n_fp}, ''), json(n.properties) \
             FROM nodes n WHERE n.id IN ({});",
            ph.join(", ")
        );
        let Ok(res) = store.execute_sql(&sql, &params) else {
            continue;
        };
        for row in &res.rows {
            let _ = hydrate_row_into_graph(
                row,
                dirty_path_set,
                ownership,
                parsers,
                graph,
                hydrated_nodes,
            );
        }
    }
}

fn hydrate_row_into_graph(
    row: &[serde_json::Value],
    dirty_path_set: &FxHashSet<&str>,
    ownership: &OwnershipIndex,
    parsers: &ParserRegistry,
    graph: &mut WorkGraph,
    hydrated_nodes: &mut FxHashSet<NodeIdx>,
) -> Option<(i64, NodeIdx)> {
    let nid = row[0].as_i64()?;
    let id = row[1].as_str().unwrap_or("");
    // Invariant: synthesized external `ImportedType` nodes (`ws:exttype:*`) do not exist
    // until the end of `SymbolResolutionPass` and must never be pre-hydrated into `SymbolIndex`.
    if id.starts_with("ws:exttype:") {
        return None;
    }
    if let Some(existing) = graph.get_by_id(id) {
        return Some((nid, existing));
    }
    let kid = row[2].as_i64().unwrap_or(0) as i32;
    let name = row[3].as_str().unwrap_or("");
    let path = row[4].as_str().unwrap_or("");
    let fp = row[5].as_str().unwrap_or("");
    // Invariant: never hydrate stale pre-edit symbols belonging to a dirty file.
    if (!fp.is_empty() && dirty_path_set.contains(fp))
        || (!path.is_empty() && dirty_path_set.contains(path))
    {
        return None;
    }
    let kind = NodeKind::from_id(kid)?;
    let data = deserialize_node_data(kind, &row[6])?;

    let mut gnode = GraphNode::new(id, name, data);
    if !path.is_empty() {
        gnode = gnode.with_path(path);
    }
    if !fp.is_empty() {
        gnode = gnode.with_file_path(fp);
    }
    let (idx, inserted) = graph.add_node_or_get(gnode);
    if inserted {
        hydrated_nodes.insert(idx);
        let eff_fp = if !fp.is_empty() { fp } else { path };
        let family = runtime_family_for_path(parsers, eff_fp);
        let proj_node = (!eff_fp.is_empty())
            .then(|| ownership.owner_of(eff_fp).and_then(|(_, p)| p.graph_node))
            .flatten();
        let owner_file = if kind != NodeKind::File && !fp.is_empty() {
            let fid = ids::file_id(fp);
            if let Some(existing_f) = graph.get_by_id(&fid) {
                Some(existing_f)
            } else {
                let fname = fp.rsplit('/').next().unwrap_or(fp);
                let fnode =
                    GraphNode::new(fid, fname, NodeData::File(FileProps::default())).with_path(fp);
                let (fidx, finserted) = graph.add_node_or_get(fnode);
                if finserted {
                    hydrated_nodes.insert(fidx);
                    graph.set_owner(fidx, Some(fidx), proj_node, family);
                }
                Some(fidx)
            }
        } else if kind == NodeKind::File {
            Some(idx)
        } else {
            None
        };
        if owner_file.is_some() || proj_node.is_some() || family != 0 {
            graph.set_owner(idx, owner_file, proj_node, family);
        }
    }
    Some((nid, idx))
}

fn strip_type_expr_to_ident(raw: &str) -> &str {
    let mut t = raw.trim();
    loop {
        let next = t
            .trim_start_matches(['&', '*', '.'])
            .trim_start_matches("readonly ")
            .trim_start_matches("const ")
            .trim_start_matches("mut ")
            .trim_start_matches("[]")
            .trim();
        if next.len() == t.len() {
            break;
        }
        t = next;
    }
    let t = t.split(['<', '[', '(', '|']).next().unwrap_or(t).trim();
    let t = t.rsplit(['.', ':', '/']).next().unwrap_or(t).trim();
    t.trim_end_matches(['?', '!', '[', ']']).trim()
}

fn normalize_rel_join(base_dir: &str, spec: &str) -> Option<String> {
    let mut parts: Vec<&str> = if base_dir.is_empty() {
        Vec::new()
    } else {
        base_dir.split('/').filter(|s| !s.is_empty()).collect()
    };
    let norm = spec.replace('\\', "/");
    for seg in norm.split('/') {
        match seg {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            other => parts.push(other),
        }
    }
    if parts.is_empty() {
        None
    } else {
        Some(parts.join("/"))
    }
}

/// Loads ONLY candidate `Type`, `Function`, `Member`, `Parameter`, and `File` nodes referenced
/// by dirty files — using indexed B-tree lookups (`idx_nodes_name_kind`, `idx_nodes_kind_path`)
/// plus bounded transitive base-class, member, method, parameter, and referenced-const hydration.
#[inline]
fn is_module_index_stem(stem_low: &str) -> bool {
    matches!(stem_low, "index" | "mod" | "__init__")
}

#[allow(clippy::too_many_arguments)]
fn hydrate_referenced_symbol_targets(
    store: &GraphStore,
    options: &IndexOptions,
    discovery: &DiscoveryResult,
    parsers: &ParserRegistry,
    semantics: &SemanticsRegistry,
    dirty_path_set: &FxHashSet<&str>,
    scratch: &mut AnalysisScratch,
    ownership: &OwnershipIndex,
    has_projects: bool,
    graph: &mut WorkGraph,
    hydrated_nodes: &mut FxHashSet<NodeIdx>,
) {
    let mut exact_names: FxHashSet<String> = FxHashSet::default();
    let mut import_file_paths: FxHashSet<String> = FxHashSet::default();
    let mut const_qualifier_types: FxHashSet<String> = FxHashSet::default();

    let push_name = |set: &mut FxHashSet<String>, raw: &str| {
        let t = raw.trim();
        if t.is_empty() {
            return;
        }
        set.insert(t.to_owned());
        let cleaned = strip_type_expr_to_ident(t);
        if !cleaned.is_empty() {
            set.insert(cleaned.to_owned());
        }
        if let Some((_, short)) = t.rsplit_once(['.', ':', '/'])
            && !short.is_empty()
        {
            set.insert(short.to_owned());
            let clean_short = strip_type_expr_to_ident(short);
            if !clean_short.is_empty() {
                set.insert(clean_short.to_owned());
            }
        }
        // Extract inner type args for generics / maps (`Option<Arc<Worker>>`, `map[string]*Cmd`).
        if let Some(s) = t.find(['<', '['])
            && let Some(e) = t.rfind(['>', ']'])
            && e > s + 1
        {
            for part in t[s + 1..e].split([',', '<', '>', '[', ']', ' ']) {
                let cp = strip_type_expr_to_ident(part);
                if !cp.is_empty() {
                    set.insert(cp.to_owned());
                }
            }
        }
    };

    // Build fast in-RAM file-path lookup indices over `discovery.files` so BOTH relative AND
    // non-relative/module/package/directory-package imports hydrate their exact target `File`
    // nodes in <1ms without hardcoded extension tables.
    let mut disc_by_path_low: FxHashMap<String, &str> = FxHashMap::default();
    let mut disc_by_no_ext_low: FxHashMap<String, Vec<&str>> = FxHashMap::default();
    let mut disc_by_fname_low: FxHashMap<String, Vec<&str>> = FxHashMap::default();
    let mut disc_by_stem_low: FxHashMap<String, Vec<&str>> = FxHashMap::default();
    let mut disc_by_dir_low: FxHashMap<String, Vec<&str>> = FxHashMap::default();
    let mut disc_by_dir_index_low: FxHashMap<String, Vec<&str>> = FxHashMap::default();
    let mut disc_by_dir_leaf_low: FxHashMap<String, Vec<&str>> = FxHashMap::default();
    let mut disc_dir_pkg_by_dir_low: FxHashMap<String, Vec<&str>> = FxHashMap::default();
    for df in &discovery.files {
        let rel = df.rel_path.as_str();
        let low = rel.to_ascii_lowercase();
        let dir_low = low.rsplit_once('/').map(|(d, _)| d).unwrap_or("");
        let fname_low = low.rsplit('/').next().unwrap_or(&low);
        let stem_low = fname_low.rsplit_once('.').map(|(s, _)| s).unwrap_or(fname_low);
        let no_ext_low = low.rsplit_once('.').map(|(s, _)| s).unwrap_or(&low);
        disc_by_path_low.insert(low.clone(), rel);
        disc_by_no_ext_low
            .entry(no_ext_low.to_owned())
            .or_default()
            .push(rel);
        disc_by_fname_low
            .entry(fname_low.to_owned())
            .or_default()
            .push(rel);
        disc_by_stem_low
            .entry(stem_low.to_owned())
            .or_default()
            .push(rel);
        if !dir_low.is_empty() {
            disc_by_dir_low.entry(dir_low.to_owned()).or_default().push(rel);
            if is_module_index_stem(stem_low) {
                disc_by_dir_index_low
                    .entry(dir_low.to_owned())
                    .or_default()
                    .push(rel);
            }
            let dir_leaf = dir_low.rsplit('/').next().unwrap_or(dir_low);
            if !dir_leaf.is_empty() {
                disc_by_dir_leaf_low
                    .entry(dir_leaf.to_owned())
                    .or_default()
                    .push(rel);
            }
        }
        if let Some(p) = df
            .extension
            .as_deref()
            .and_then(|e| parsers.get_by_extension(e))
            && p.shares_directory_package_scope()
            && !p.is_test_file(rel)
        {
            disc_dir_pkg_by_dir_low
                .entry(dir_low.to_owned())
                .or_default()
                .push(rel);
        }
    }
    // For dirty files in directory-scoped package languages (e.g. Go), hydrate all non-test
    // sibling files in the same package directory.
    for &dp in dirty_path_set {
        if parsers.dir_package_scope_parser(dp).is_some() {
            let low = dp.to_ascii_lowercase();
            let dir_low = low.rsplit_once('/').map(|(d, _)| d).unwrap_or("");
            if let Some(sibs) = disc_dir_pkg_by_dir_low.get(dir_low) {
                for &sib in sibs {
                    if !dirty_path_set.contains(sib) {
                        import_file_paths.insert(sib.to_owned());
                    }
                }
            }
        }
    }

    for uref in &scratch.unresolved_refs {
        push_name(&mut exact_names, &uref.target_name);
        if let Some(ref recv) = uref.receiver {
            push_name(&mut exact_names, recv);
        }
        // Resolve BOTH relative AND module/package/directory-package `DependsOn` import specifiers.
        if uref.kind == RelationshipKind::DependsOn {
            let spec = uref
                .target_name
                .trim()
                .trim_matches(|c| matches!(c, '"' | '\'' | '`'));
            if !spec.is_empty() {
                let src_dir = graph
                    .owner_file(uref.source)
                    .and_then(|f| graph.node(f).path.as_deref())
                    .and_then(|p| p.rsplit_once('/').map(|(d, _)| d))
                    .unwrap_or("");
                let cand_stem = if spec.starts_with('.') {
                    normalize_rel_join(src_dir, spec)
                } else if spec.contains('/') {
                    Some(spec.trim_start_matches('/').replace('\\', "/"))
                } else {
                    None
                };
                if let Some(ref stem) = cand_stem {
                    let stem_low = stem.to_ascii_lowercase();
                    if let Some(&rel) = disc_by_path_low.get(&stem_low) {
                        import_file_paths.insert(rel.to_owned());
                    }
                    if let Some(rels) = disc_by_no_ext_low.get(&stem_low) {
                        for &rel in rels.iter().take(16) {
                            import_file_paths.insert(rel.to_owned());
                        }
                    }
                    // Handle ESM-style extension remaps (e.g. `./foo.js` -> `foo.ts`).
                    if let Some((stem_base, _)) = stem_low.rsplit_once('.')
                        && let Some(rels) = disc_by_no_ext_low.get(stem_base)
                    {
                        for &rel in rels.iter().take(16) {
                            import_file_paths.insert(rel.to_owned());
                        }
                    }
                    if let Some(rels) = disc_by_dir_index_low.get(&stem_low) {
                        for &rel in rels.iter().take(16) {
                            import_file_paths.insert(rel.to_owned());
                        }
                    }
                    if let Some(leaf) = stem_low.rsplit('/').next()
                        && !leaf.is_empty()
                    {
                        if let Some(rels) = disc_by_fname_low.get(leaf) {
                            let suffix = format!("/{stem_low}");
                            let prefer_suffix = rels.len() > 16 && stem_low.contains('/');
                            let mut taken = 0usize;
                            for &rel in rels {
                                if taken >= 32 {
                                    break;
                                }
                                if prefer_suffix {
                                    let rlow = rel.to_ascii_lowercase();
                                    if rlow != stem_low && !rlow.ends_with(&suffix) {
                                        continue;
                                    }
                                }
                                import_file_paths.insert(rel.to_owned());
                                taken += 1;
                            }
                        }
                        let leaf_stem = leaf.rsplit_once('.').map(|(s, _)| s).unwrap_or(leaf);
                        if let Some(rels) = disc_by_stem_low.get(leaf_stem) {
                            let stem_no_ext =
                                stem_low.rsplit_once('.').map(|(s, _)| s).unwrap_or(&stem_low);
                            let prefer_suffix = rels.len() > 16 && stem_no_ext.contains('/');
                            let mut taken = 0usize;
                            for &rel in rels {
                                if taken >= 32 {
                                    break;
                                }
                                if prefer_suffix {
                                    let rlow = rel.to_ascii_lowercase();
                                    let r_no_ext =
                                        rlow.rsplit_once('.').map(|(s, _)| s).unwrap_or(&rlow);
                                    if !r_no_ext.ends_with(stem_no_ext) {
                                        continue;
                                    }
                                }
                                import_file_paths.insert(rel.to_owned());
                                taken += 1;
                            }
                        }
                    }
                }

                // Match non-relative / dotted / directory-package / module specifiers against
                // `discovery.files` in RAM (bounded per spec).
                let norm_slash = spec.replace('\\', "/").replace("::", "/");
                let norm_low = norm_slash.to_ascii_lowercase();
                let mut seg_candidates: Vec<String> = Vec::new();
                let leaf_part = norm_low
                    .rsplit(['/', '.'])
                    .next()
                    .unwrap_or("")
                    .trim_matches(|c: char| !c.is_ascii_alphanumeric() && c != '_' && c != '-');
                if !leaf_part.is_empty() {
                    seg_candidates.push(leaf_part.to_owned());
                }
                // Dotted module path (`kong.tools.sha256` -> `kong/tools/sha256`, `ShellCheck.Data` -> `shellcheck/data`)
                let dotted_as_slash = norm_low.replace('.', "/");
                let suffix_needle = dotted_as_slash.trim_matches('/');
                let mut matched_for_spec = 0usize;
                for key in &seg_candidates {
                    if let Some(files) = disc_by_stem_low.get(key.as_str()) {
                        // Prefer suffix-matching paths first if many files share the same stem
                        let prefer_suffix = files.len() > 16 && suffix_needle.contains('/');
                        for &rel in files {
                            if matched_for_spec >= 32 {
                                break;
                            }
                            if prefer_suffix {
                                let rlow = rel.to_ascii_lowercase();
                                let r_no_ext = rlow.rsplit_once('.').map(|(s, _)| s).unwrap_or(&rlow);
                                if !r_no_ext.ends_with(suffix_needle)
                                    && !rlow.contains(suffix_needle)
                                {
                                    continue;
                                }
                            }
                            import_file_paths.insert(rel.to_owned());
                            matched_for_spec += 1;
                        }
                    }
                    // Also match directory-scoped package / barrel directories ending with this segment!
                    if let Some(dir_pkg_files) = disc_by_dir_leaf_low.get(key.as_str()) {
                        let tail_dir = norm_low.trim_matches('/');
                        for &rel in dir_pkg_files {
                            if matched_for_spec >= 48 {
                                break;
                            }
                            let rlow = rel.to_ascii_lowercase();
                            let rdir = rlow.rsplit_once('/').map(|(d, _)| d).unwrap_or("");
                            let rfname = rlow.rsplit('/').next().unwrap_or(&rlow);
                            let rstem = rfname.rsplit_once('.').map(|(s, _)| s).unwrap_or(rfname);
                            let is_dir_pkg_or_barrel =
                                parsers.dir_package_scope_parser(rel).is_some()
                                    || is_module_index_stem(rstem);
                            if is_dir_pkg_or_barrel
                                && (tail_dir.ends_with(rdir)
                                    || rdir.ends_with(tail_dir)
                                    || rdir.rsplit('/').next() == Some(key.as_str()))
                            {
                                import_file_paths.insert(rel.to_owned());
                                matched_for_spec += 1;
                            }
                        }
                    }
                }
                if !suffix_needle.is_empty()
                    && let Some(dir_files) = disc_by_dir_low.get(suffix_needle)
                {
                    for &rel in dir_files.iter().take(24) {
                        import_file_paths.insert(rel.to_owned());
                    }
                }
            }
        }
    }
    for vb in &scratch.var_bindings {
        push_name(&mut exact_names, &vb.type_name);
        // Also extract generic inner type argument (e.g. `Repository<UserEntity>` -> `UserEntity`).
        if let Some(start) = vb.type_name.find('<')
            && let Some(end) = vb.type_name.rfind('>')
            && end > start + 1
        {
            for arg in vb.type_name[start + 1..end].split(',') {
                push_name(&mut exact_names, arg);
            }
        }
    }
    for hints in scratch.type_hints.values() {
        for base in &hints.base_types {
            push_name(&mut exact_names, base);
        }
    }
    for cs in &scratch.call_slices {
        push_name(&mut exact_names, &cs.callee_name);
        if let Some(ref recv) = cs.receiver {
            push_name(&mut exact_names, recv);
        }
        // Extract symbolic enum/const qualifiers (`JobName.FileDelete`, `{ApiPath.Rest}`) for
        // lightweight read-only const hydration.
        for candidate in [Some(cs.raw_expr.as_str()), cs.resolved_value.as_deref()]
            .into_iter()
            .flatten()
        {
            for token in candidate.split(|c: char| !c.is_ascii_alphanumeric() && c != '_' && c != '.')
            {
                if let Some((lhs, rhs)) = token.split_once('.')
                    && !lhs.is_empty()
                    && !rhs.is_empty()
                    && lhs.chars().next().is_some_and(|c| c.is_ascii_uppercase())
                {
                    exact_names.insert(lhs.to_owned());
                    const_qualifier_types.insert(lhs.to_owned());
                }
            }
        }
    }
    for imports in scratch.file_imported_symbols.values() {
        for (local_nm, orig_nm, _) in imports {
            push_name(&mut exact_names, local_nm);
            push_name(&mut exact_names, orig_nm);
        }
    }

    let target_kinds = node_kinds_in_sql(&[
        NodeKind::Type,
        NodeKind::Function,
        NodeKind::Member,
        NodeKind::File,
    ]);
    let n_fp = ce_ontology::node_file_path_sql("n");
    let mut hydrated_nid_to_idx: FxHashMap<i64, NodeIdx> = FxHashMap::default();
    let mut hydrated_idx_to_nid: FxHashMap<NodeIdx, i64> = FxHashMap::default();

    let register_pair = |nid: i64,
                         idx: NodeIdx,
                         n2i: &mut FxHashMap<i64, NodeIdx>,
                         i2n: &mut FxHashMap<NodeIdx, i64>| {
        n2i.insert(nid, idx);
        i2n.insert(idx, nid);
    };

    // Collect dirty project directories so mega-common names (`get`, `id`, `run`) prioritize
    // same-project candidates while preserving cross-project ambiguity without cross-name starvation.
    let mut dirty_proj_prefixes: Vec<String> = Vec::new();
    for &dp in dirty_path_set {
        if let Some((_, proj)) = ownership.owner_of(dp)
            && !proj.rel_dir.is_empty()
        {
            let pref = format!("{}/", proj.rel_dir.trim_matches('/'));
            if !dirty_proj_prefixes.contains(&pref) {
                dirty_proj_prefixes.push(pref);
            }
        }
    }
    let type_kind_id = NodeKind::Type.id();
    let decl_rel_id = RelationshipKind::DeclaredIn.id();
    let file_kind_id = NodeKind::File.id();

    // 1. Non-starving exact-case lookup via `idx_nodes_name_kind` (never hydrates external
    //    `ImportedType` nodes `ws:exttype:...` and never starves rare names behind a shared `LIMIT`).
    let query_names_exact = |names: &[String],
                             kinds_sql: &str,
                             graph: &mut WorkGraph,
                             hydrated_nodes: &mut FxHashSet<NodeIdx>,
                             n2i: &mut FxHashMap<i64, NodeIdx>,
                             i2n: &mut FxHashMap<NodeIdx, i64>|
     -> FxHashSet<String> {
        const HOT_NAME_THRESHOLD: i64 = 300;
        let mut matched_names: FxHashSet<String> = FxHashSet::default();
        let mut normal_names: Vec<&str> = Vec::new();
        let mut hot_names: Vec<&str> = Vec::new();

        for chunk in names.chunks(200) {
            let mut params = BTreeMap::new();
            let mut ph = Vec::with_capacity(chunk.len());
            for (i, nm) in chunk.iter().enumerate() {
                let k = format!("n{i}");
                ph.push(format!("@{k}"));
                params.insert(k, json!(nm));
            }
            let cnt_sql = format!(
                "SELECT n.name, COUNT(*) FROM nodes n \
                 WHERE n.name IN ({}) AND n.kind IN ({kinds_sql}) \
                 GROUP BY n.name;",
                ph.join(", ")
            );
            if let Ok(res) = store.execute_sql(&cnt_sql, &params) {
                for row in &res.rows {
                    let Some(nm) = row[0].as_str() else { continue };
                    let cnt = row[1].as_i64().unwrap_or(0);
                    if let Some(orig) = chunk.iter().find(|s| s.as_str() == nm) {
                        if cnt > HOT_NAME_THRESHOLD {
                            hot_names.push(orig.as_str());
                        } else if cnt > 0 {
                            normal_names.push(orig.as_str());
                        }
                    }
                }
            }
        }

        // Hydrate ALL rows for normal-frequency names (`cnt <= 300`, zero truncation).
        for chunk in normal_names.chunks(120) {
            let mut params = BTreeMap::new();
            let mut ph = Vec::with_capacity(chunk.len());
            for (i, nm) in chunk.iter().enumerate() {
                let k = format!("n{i}");
                ph.push(format!("@{k}"));
                params.insert(k, json!(nm));
            }
            let sql = format!(
                "SELECT n.nid, n.id, n.kind, coalesce(n.name, ''), coalesce(n.path, ''), coalesce({n_fp}, ''), json(n.properties) \
                 FROM nodes n \
                 WHERE n.name IN ({}) AND n.kind IN ({kinds_sql}) \
                   AND NOT (n.kind = {type_kind_id} AND COALESCE(json_extract(n.properties, '$.is_external'), 0) = 1);",
                ph.join(", ")
            );
            let Ok(res) = store.execute_sql(&sql, &params) else {
                continue;
            };
            for row in &res.rows {
                if let Some(nm) = row[3].as_str() {
                    matched_names.insert(nm.to_owned());
                }
                if let Some((nid, idx)) = hydrate_row_into_graph(
                    row,
                    dirty_path_set,
                    ownership,
                    parsers,
                    graph,
                    hydrated_nodes,
                ) {
                    register_pair(nid, idx, n2i, i2n);
                }
            }
        }

        // Hydrate mega-common names (`cnt > 300`) individually: same-project first + global tie-breakers.
        for nm in hot_names {
            let mut p_one = BTreeMap::new();
            p_one.insert("nm".to_owned(), json!(nm));
            if !dirty_proj_prefixes.is_empty() {
                for (pi, pref) in dirty_proj_prefixes.iter().enumerate() {
                    let mut p_proj = p_one.clone();
                    let pk = format!("pref{pi}");
                    p_proj.insert(pk.clone(), json!(format!("{pref}%")));
                    let proj_sql = format!(
                        "SELECT n.nid, n.id, n.kind, coalesce(n.name, ''), coalesce(n.path, ''), coalesce({n_fp}, ''), json(n.properties) \
                         FROM nodes n \
                         JOIN edges d ON d.from_id = n.nid AND d.kind = {decl_rel_id} \
                         JOIN nodes f ON f.nid = d.to_id AND f.kind = {file_kind_id} \
                         WHERE n.name = @nm AND n.kind IN ({kinds_sql}) AND f.path LIKE @{pk} \
                           AND NOT (n.kind = {type_kind_id} AND COALESCE(json_extract(n.properties, '$.is_external'), 0) = 1) \
                         LIMIT 300;"
                    );
                    if let Ok(res) = store.execute_sql(&proj_sql, &p_proj) {
                        for row in &res.rows {
                            if let Some(rn) = row[3].as_str() {
                                matched_names.insert(rn.to_owned());
                            }
                            if let Some((nid, idx)) = hydrate_row_into_graph(
                                row,
                                dirty_path_set,
                                ownership,
                                parsers,
                                graph,
                                hydrated_nodes,
                            ) {
                                register_pair(nid, idx, n2i, i2n);
                            }
                        }
                    }
                }
            }
            let global_limit = if dirty_proj_prefixes.is_empty() { 400 } else { 32 };
            let glob_sql = format!(
                "SELECT n.nid, n.id, n.kind, coalesce(n.name, ''), coalesce(n.path, ''), coalesce({n_fp}, ''), json(n.properties) \
                 FROM nodes n \
                 WHERE n.name = @nm AND n.kind IN ({kinds_sql}) \
                   AND NOT (n.kind = {type_kind_id} AND COALESCE(json_extract(n.properties, '$.is_external'), 0) = 1) \
                 LIMIT {global_limit};"
            );
            if let Ok(res) = store.execute_sql(&glob_sql, &p_one) {
                for row in &res.rows {
                    if let Some(rn) = row[3].as_str() {
                        matched_names.insert(rn.to_owned());
                    }
                    if let Some((nid, idx)) = hydrate_row_into_graph(
                        row,
                        dirty_path_set,
                        ownership,
                        parsers,
                        graph,
                        hydrated_nodes,
                    ) {
                        register_pair(nid, idx, n2i, i2n);
                    }
                }
            }
        }

        matched_names
    };

    let names_vec: Vec<String> = exact_names.iter().cloned().collect();
    if !names_vec.is_empty() {
        let _ = query_names_exact(
            &names_vec,
            &target_kinds,
            graph,
            hydrated_nodes,
            &mut hydrated_nid_to_idx,
            &mut hydrated_idx_to_nid,
        );
    }

    // 2. Hydrate imported target `File` nodes via `idx_nodes_kind_path` and `idx_nodes_name_kind`.
    if !import_file_paths.is_empty() {
        let paths_vec: Vec<String> = import_file_paths.into_iter().collect();
        for chunk in paths_vec.chunks(200) {
            let mut params = BTreeMap::new();
            let mut ph = Vec::with_capacity(chunk.len());
            for (i, p) in chunk.iter().enumerate() {
                let k = format!("fp{i}");
                ph.push(format!("@{k}"));
                params.insert(k, json!(p));
            }
            let sql = format!(
                "SELECT n.nid, n.id, n.kind, coalesce(n.name, ''), coalesce(n.path, ''), coalesce({n_fp}, ''), json(n.properties) \
                 FROM nodes n WHERE n.kind = {} AND n.path IN ({});",
                NodeKind::File.id(),
                ph.join(", ")
            );
            if let Ok(res) = store.execute_sql(&sql, &params) {
                for row in &res.rows {
                    if let Some((nid, idx)) = hydrate_row_into_graph(
                        row,
                        dirty_path_set,
                        ownership,
                        parsers,
                        graph,
                        hydrated_nodes,
                    ) {
                        register_pair(nid, idx, &mut hydrated_nid_to_idx, &mut hydrated_idx_to_nid);
                    }
                }
            }
        }
    }

    // 3. For every hydrated `Function`, walk enclosing `HasMethod` / `Declares` parents (up to 3
    //    hops) so BOTH direct class methods AND nested local functions/lambdas inside methods
    //    inherit exact `SymbolIndex::fn_owner_type` (preventing nested lambdas like `resolve`,
    //    `toString`, or `g` from leaking as top-level standalone functions) and emit accurate
    //    `Type -[:CALLS]-> Type` edges.
    let empty = BTreeMap::new();
    {
        let mut fn_frontier: Vec<i64> = hydrated_nid_to_idx
            .iter()
            .filter_map(|(&nid, &idx)| (graph.node(idx).kind() == NodeKind::Function).then_some(nid))
            .collect();
        let mut visited_fn_owner: FxHashSet<i64> = fn_frontier.iter().copied().collect();
        let parent_rels = rel_kinds_in_sql(&[RelationshipKind::HasMethod, RelationshipKind::Declares]);
        let parent_kinds = node_kinds_in_sql(&[NodeKind::Type, NodeKind::Function]);
        for _hop in 0..3 {
            if fn_frontier.is_empty() {
                break;
            }
            let mut next_frontier: Vec<i64> = Vec::new();
            for chunk in fn_frontier.chunks(400) {
                let in_list = chunk
                    .iter()
                    .map(i64::to_string)
                    .collect::<Vec<_>>()
                    .join(",");
                let owner_sql = format!(
                    "SELECT p.nid, p.id, p.kind, coalesce(p.name, ''), coalesce(p.path, ''), coalesce({p_fp}, ''), json(p.properties), e.to_id, e.kind \
                     FROM edges e \
                     CROSS JOIN nodes p ON p.nid = e.from_id AND p.kind IN ({parent_kinds}) \
                     WHERE e.to_id IN ({in_list}) AND e.kind IN ({parent_rels});",
                    p_fp = ce_ontology::node_file_path_sql("p"),
                );
                if let Ok(res) = store.execute_sql(&owner_sql, &empty) {
                    for row in &res.rows {
                        let Some(child_nid) = row[7].as_i64() else { continue };
                        let Some(rk_id) = row[8].as_i64() else { continue };
                        let Some(rkind) = RelationshipKind::from_id(rk_id as i32) else { continue };
                        let Some(&child_idx) = hydrated_nid_to_idx.get(&child_nid) else { continue };
                        if let Some((parent_nid, parent_idx)) = hydrate_row_into_graph(
                            &row[..7],
                            dirty_path_set,
                            ownership,
                            parsers,
                            graph,
                            hydrated_nodes,
                        ) {
                            register_pair(
                                parent_nid,
                                parent_idx,
                                &mut hydrated_nid_to_idx,
                                &mut hydrated_idx_to_nid,
                            );
                            graph.add_edge(parent_idx, child_idx, rkind, EdgeData::None);
                            if graph.node(parent_idx).kind() == NodeKind::Function
                                && visited_fn_owner.insert(parent_nid)
                            {
                                next_frontier.push(parent_nid);
                            }
                        }
                    }
                }
            }
            fn_frontier = next_frontier;
        }
    }

    // 3b. For every hydrated `Type`, hydrate its enclosing outer `Type` via incoming
    //     `Declares` / `Contains` so `SymbolIndex::type_owner_type` enforces exact
    //     `Private` / `Protected` inner-class visibility rules.
    {
        let ty_nids: Vec<i64> = hydrated_nid_to_idx
            .iter()
            .filter_map(|(&nid, &idx)| (graph.node(idx).kind() == NodeKind::Type).then_some(nid))
            .collect();
        let encl_rels = rel_kinds_in_sql(&[RelationshipKind::Declares, RelationshipKind::Contains]);
        for chunk in ty_nids.chunks(400) {
            let in_list = chunk
                .iter()
                .map(i64::to_string)
                .collect::<Vec<_>>()
                .join(",");
            let outer_sql = format!(
                "SELECT t.nid, t.id, t.kind, coalesce(t.name, ''), coalesce(t.path, ''), coalesce({t_fp}, ''), json(t.properties), e.to_id, e.kind \
                 FROM edges e \
                 CROSS JOIN nodes t ON t.nid = e.from_id AND t.kind = {} \
                 WHERE e.to_id IN ({in_list}) AND e.kind IN ({encl_rels});",
                NodeKind::Type.id(),
                t_fp = ce_ontology::node_file_path_sql("t"),
            );
            if let Ok(res) = store.execute_sql(&outer_sql, &empty) {
                for row in &res.rows {
                    let Some(inner_nid) = row[7].as_i64() else { continue };
                    let Some(rk_id) = row[8].as_i64() else { continue };
                    let Some(rkind) = RelationshipKind::from_id(rk_id as i32) else { continue };
                    let Some(&inner_idx) = hydrated_nid_to_idx.get(&inner_nid) else { continue };
                    if let Some((outer_nid, outer_idx)) = hydrate_row_into_graph(
                        &row[..7],
                        dirty_path_set,
                        ownership,
                        parsers,
                        graph,
                        hydrated_nodes,
                    ) {
                        register_pair(
                            outer_nid,
                            outer_idx,
                            &mut hydrated_nid_to_idx,
                            &mut hydrated_idx_to_nid,
                        );
                        graph.add_edge(outer_idx, inner_idx, rkind, EdgeData::None);
                    }
                }
            }
        }
    }

    // 4. Walk transitive base classes / interfaces (`InheritsFrom` / `Implements`, max depth 4)
    //    for all hydrated `Type`s (including bases of dirty classes like `BaseService`).
    let mut visited_type_nids: FxHashSet<i64> = FxHashSet::default();
    let mut type_frontier: Vec<i64> = hydrated_nid_to_idx
        .iter()
        .filter_map(|(&nid, &idx)| (graph.node(idx).kind() == NodeKind::Type).then_some(nid))
        .collect();
    for &nid in &type_frontier {
        visited_type_nids.insert(nid);
    }
    let inherit_rels = rel_kinds_in_sql(&[
        RelationshipKind::InheritsFrom,
        RelationshipKind::Implements,
    ]);
    for _depth in 0..4 {
        if type_frontier.is_empty() {
            break;
        }
        let mut next_frontier: Vec<i64> = Vec::new();
        for chunk in type_frontier.chunks(400) {
            let in_list = chunk
                .iter()
                .map(i64::to_string)
                .collect::<Vec<_>>()
                .join(",");
            let base_sql = format!(
                "SELECT t.nid, t.id, t.kind, coalesce(t.name, ''), coalesce(t.path, ''), coalesce({t_fp}, ''), json(t.properties), e.from_id, e.kind \
                 FROM edges e \
                 CROSS JOIN nodes t ON t.nid = e.to_id AND t.kind = {} \
                 WHERE e.from_id IN ({in_list}) AND e.kind IN ({inherit_rels});",
                NodeKind::Type.id(),
                t_fp = ce_ontology::node_file_path_sql("t"),
            );
            if let Ok(res) = store.execute_sql(&base_sql, &empty) {
                for row in &res.rows {
                    let (Some(from_nid), Some(rk_id)) = (row[7].as_i64(), row[8].as_i64()) else {
                        continue;
                    };
                    let Some(rkind) = RelationshipKind::from_id(rk_id as i32) else {
                        continue;
                    };
                    let Some(&from_idx) = hydrated_nid_to_idx.get(&from_nid) else {
                        continue;
                    };
                    if let Some((to_nid, to_idx)) =
                        hydrate_row_into_graph(
                            &row[..7],
                            dirty_path_set,
                            ownership,
                            parsers,
                            graph,
                            hydrated_nodes,
                        )
                    {
                        register_pair(
                            to_nid,
                            to_idx,
                            &mut hydrated_nid_to_idx,
                            &mut hydrated_idx_to_nid,
                        );
                        graph.add_edge(from_idx, to_idx, rkind, EdgeData::None);
                        if visited_type_nids.insert(to_nid) {
                            next_frontier.push(to_nid);
                        }
                    }
                }
            }
        }
        type_frontier = next_frontier;
    }

    // 5. Hydrate `HasMember` / `Declares` (`Member` fields) and `HasMethod` (`constructor` + methods)
    //    for all hydrated `Type`s, pushing inherited fields & constructor DI parameters into
    //    `scratch.var_bindings` so `lookup_inherited_var_type` resolves `this.userRepository.*`!
    let mut newly_discovered_field_types: FxHashSet<String> = FxHashSet::default();
    let hydrate_type_members_and_methods = |type_nids: &[i64],
                                            graph: &mut WorkGraph,
                                            hydrated_nodes: &mut FxHashSet<NodeIdx>,
                                            scratch: &mut AnalysisScratch,
                                            n2i: &mut FxHashMap<i64, NodeIdx>,
                                            i2n: &mut FxHashMap<NodeIdx, i64>,
                                            new_field_types: &mut FxHashSet<String>| {
        if type_nids.is_empty() {
            return;
        }
        let member_rels = rel_kinds_in_sql(&[
            RelationshipKind::HasMember,
            RelationshipKind::Declares,
        ]);
        let m_fp = ce_ontology::node_file_path_sql("m");
        for chunk in type_nids.chunks(300) {
            let in_list = chunk
                .iter()
                .map(i64::to_string)
                .collect::<Vec<_>>()
                .join(",");
            // 5a. Members -> VarBindings (field types)
            let mem_sql = format!(
                "SELECT m.nid, m.id, m.kind, coalesce(m.name, ''), coalesce(m.path, ''), coalesce({m_fp}, ''), json(m.properties), e.from_id, e.kind \
                 FROM edges e \
                 CROSS JOIN nodes m ON m.nid = e.to_id AND m.kind = {} \
                 WHERE e.from_id IN ({in_list}) AND e.kind IN ({member_rels});",
                NodeKind::Member.id(),
            );
            if let Ok(res) = store.execute_sql(&mem_sql, &empty) {
                for row in &res.rows {
                    let (Some(ty_nid), Some(rk_id)) = (row[7].as_i64(), row[8].as_i64()) else {
                        continue;
                    };
                    let Some(rkind) = RelationshipKind::from_id(rk_id as i32) else { continue };
                    let Some(&ty_idx) = n2i.get(&ty_nid) else { continue };
                    if let Some((m_nid, m_idx)) = hydrate_row_into_graph(
                        &row[..7],
                        dirty_path_set,
                        ownership,
                        parsers,
                        graph,
                        hydrated_nodes,
                    ) {
                        register_pair(m_nid, m_idx, n2i, i2n);
                        graph.add_edge(ty_idx, m_idx, rkind, EdgeData::None);
                        if let NodeData::Member(mp) = graph.data(m_idx)
                            && let Some(ref dt) = mp.data_type
                            && !dt.trim().is_empty()
                        {
                            let var_name = graph.node(m_idx).name.clone();
                            let dt_clean = dt.trim().to_owned();
                            let ident = strip_type_expr_to_ident(&dt_clean);
                            if !ident.is_empty() {
                                new_field_types.insert(ident.to_owned());
                            }
                            scratch.var_bindings.push(VarBinding {
                                scope: ty_idx,
                                var_name,
                                type_name: dt_clean,
                            });
                        }
                    }
                }
            }
            // 5b. Methods (including `constructor`!) -> hydrate Function + `HasMethod` edge
            let meth_sql = format!(
                "SELECT f.nid, f.id, f.kind, coalesce(f.name, ''), coalesce(f.path, ''), coalesce({f_fp}, ''), json(f.properties), e.from_id \
                 FROM edges e \
                 CROSS JOIN nodes f ON f.nid = e.to_id AND f.kind = {} \
                 WHERE e.from_id IN ({in_list}) AND e.kind = {};",
                NodeKind::Function.id(),
                RelationshipKind::HasMethod.id(),
                f_fp = ce_ontology::node_file_path_sql("f"),
            );
            if let Ok(res) = store.execute_sql(&meth_sql, &empty) {
                for row in &res.rows {
                    let Some(ty_nid) = row[7].as_i64() else { continue };
                    let Some(&ty_idx) = n2i.get(&ty_nid) else { continue };
                    if let Some((fn_nid, fn_idx)) = hydrate_row_into_graph(
                        &row[..7],
                        dirty_path_set,
                        ownership,
                        parsers,
                        graph,
                        hydrated_nodes,
                    ) {
                        register_pair(fn_nid, fn_idx, n2i, i2n);
                        graph.add_edge(ty_idx, fn_idx, RelationshipKind::HasMethod, EdgeData::None);
                    }
                }
            }
        }
    };

    let all_type_nids_pass1: Vec<i64> = visited_type_nids.iter().copied().collect();
    hydrate_type_members_and_methods(
        &all_type_nids_pass1,
        graph,
        hydrated_nodes,
        scratch,
        &mut hydrated_nid_to_idx,
        &mut hydrated_idx_to_nid,
        &mut newly_discovered_field_types,
    );

    // 6. Hydrate `HasParameter` (`Parameter`) for all hydrated `Function`s:
    //    - populates `scratch.fn_params` (so `ArgPropagationPass` emits `CallArgument` + `FLOWS_TO_PARAM`)
    //    - for `Constructor` parameters with `data_type`, pushes `VarBinding` onto both constructor
    //      and owning `Type` (recovering TypeScript/NestJS constructor DI fields on `BaseService`!).
    let hydrate_fn_parameters = |fn_nids: &[i64],
                                 graph: &mut WorkGraph,
                                 hydrated_nodes: &mut FxHashSet<NodeIdx>,
                                 scratch: &mut AnalysisScratch,
                                 n2i: &mut FxHashMap<i64, NodeIdx>,
                                 i2n: &mut FxHashMap<NodeIdx, i64>,
                                 new_field_types: &mut FxHashSet<String>| {
        if fn_nids.is_empty() {
            return;
        }
        let p_fp = ce_ontology::node_file_path_sql("p");
        for chunk in fn_nids.chunks(400) {
            let in_list = chunk
                .iter()
                .map(i64::to_string)
                .collect::<Vec<_>>()
                .join(",");
            let param_sql = format!(
                "SELECT p.nid, p.id, p.kind, coalesce(p.name, ''), coalesce(p.path, ''), coalesce({p_fp}, ''), json(p.properties), e.from_id \
                 FROM edges e \
                 CROSS JOIN nodes p ON p.nid = e.to_id AND p.kind = {} \
                 WHERE e.from_id IN ({in_list}) AND e.kind = {};",
                NodeKind::Parameter.id(),
                RelationshipKind::HasParameter.id(),
            );
            if let Ok(res) = store.execute_sql(&param_sql, &empty) {
                for row in &res.rows {
                    let Some(fn_nid) = row[7].as_i64() else { continue };
                    let Some(&fn_idx) = n2i.get(&fn_nid) else { continue };
                    if let Some((p_nid, p_idx)) = hydrate_row_into_graph(
                        &row[..7],
                        dirty_path_set,
                        ownership,
                        parsers,
                        graph,
                        hydrated_nodes,
                    ) {
                        register_pair(p_nid, p_idx, n2i, i2n);
                        graph.add_edge(fn_idx, p_idx, RelationshipKind::HasParameter, EdgeData::None);
                        if let NodeData::Parameter(pp) = graph.data(p_idx) {
                            let pname = graph.node(p_idx).name.clone();
                            let dt = pp.data_type.clone();
                            let nature = pp.nature;
                            let pos = pp.position;
                            scratch.fn_params.push(FnParamSignal {
                                function: fn_idx,
                                position: pos,
                                name: pname.clone(),
                                data_type: dt.clone(),
                                nature,
                            });
                            if matches!(
                                graph.data(fn_idx),
                                NodeData::Function(fp) if fp.kind == ce_ontology::FunctionKind::Constructor
                            ) && let Some(ref dt_str) = dt
                                && !dt_str.trim().is_empty()
                            {
                                let dt_clean = dt_str.trim().to_owned();
                                let ident = strip_type_expr_to_ident(&dt_clean);
                                if !ident.is_empty() {
                                    new_field_types.insert(ident.to_owned());
                                }
                                scratch.var_bindings.push(VarBinding {
                                    scope: fn_idx,
                                    var_name: pname,
                                    type_name: dt_clean,
                                });
                            }
                        }
                    }
                }
            }
        }
    };

    let hydrated_fns_pass1: Vec<i64> = hydrated_nid_to_idx
        .iter()
        .filter_map(|(&nid, &idx)| (graph.node(idx).kind() == NodeKind::Function).then_some(nid))
        .collect();
    let mut hydrated_param_fns: FxHashSet<i64> = hydrated_fns_pass1.iter().copied().collect();
    hydrate_fn_parameters(
        &hydrated_fns_pass1,
        graph,
        hydrated_nodes,
        scratch,
        &mut hydrated_nid_to_idx,
        &mut hydrated_idx_to_nid,
        &mut newly_discovered_field_types,
    );

    // 7. Follow-up 1-hop hydration for types discovered on inherited fields / constructor params
    //    (e.g., `BaseService` constructor injects `UserRepository`, `JobRepository`, `LoggingRepository`
    //    — hydrate those types + their methods + parameters so `this.userRepository.getByEmail(...)`
    //    resolves identically to a full scan!).
    let new_type_names: Vec<String> = newly_discovered_field_types
        .into_iter()
        .filter(|nm| !exact_names.contains(nm))
        .collect();
    if !new_type_names.is_empty() {
        let type_kind_sql = NodeKind::Type.id().to_string();
        let _ = query_names_exact(
            &new_type_names,
            &type_kind_sql,
            graph,
            hydrated_nodes,
            &mut hydrated_nid_to_idx,
            &mut hydrated_idx_to_nid,
        );
        let new_type_nids: Vec<i64> = hydrated_nid_to_idx
            .iter()
            .filter_map(|(&nid, &idx)| {
                (graph.node(idx).kind() == NodeKind::Type && visited_type_nids.insert(nid))
                    .then_some(nid)
            })
            .collect();
        let mut ignored_types = FxHashSet::default();
        hydrate_type_members_and_methods(
            &new_type_nids,
            graph,
            hydrated_nodes,
            scratch,
            &mut hydrated_nid_to_idx,
            &mut hydrated_idx_to_nid,
            &mut ignored_types,
        );
        let new_fn_nids: Vec<i64> = hydrated_nid_to_idx
            .iter()
            .filter_map(|(&nid, &idx)| {
                (graph.node(idx).kind() == NodeKind::Function && hydrated_param_fns.insert(nid))
                    .then_some(nid)
            })
            .collect();
        hydrate_fn_parameters(
            &new_fn_nids,
            graph,
            hydrated_nodes,
            scratch,
            &mut hydrated_nid_to_idx,
            &mut hydrated_idx_to_nid,
            &mut ignored_types,
        );
    }

    // 8. Hydrate remaining `HasMethod` / `InheritsFrom` / `Implements` edges between hydrated symbols.
    if !hydrated_nid_to_idx.is_empty() {
        let struct_rels = rel_kinds_in_sql(&[
            RelationshipKind::HasMethod,
            RelationshipKind::InheritsFrom,
            RelationshipKind::Implements,
        ]);
        let nids: Vec<i64> = hydrated_nid_to_idx.keys().copied().collect();
        for chunk in nids.chunks(400) {
            let in_list = chunk
                .iter()
                .map(i64::to_string)
                .collect::<Vec<_>>()
                .join(",");
            let edge_sql = format!(
                "SELECT e.from_id, e.to_id, e.kind FROM edges e \
                 WHERE e.from_id IN ({in_list}) AND e.kind IN ({struct_rels});"
            );
            if let Ok(eres) = store.execute_sql(&edge_sql, &empty) {
                for row in &eres.rows {
                    let (Some(fnid), Some(tnid), Some(kid)) =
                        (row[0].as_i64(), row[1].as_i64(), row[2].as_i64())
                    else {
                        continue;
                    };
                    let Some(rkind) = RelationshipKind::from_id(kid as i32) else {
                        continue;
                    };
                    if let (Some(&fidx), Some(&tidx)) = (
                        hydrated_nid_to_idx.get(&fnid),
                        hydrated_nid_to_idx.get(&tnid),
                    ) {
                        graph.add_edge(fidx, tidx, rkind, EdgeData::None);
                    }
                }
            }
        }

        // Also hydrate `Type -[:READS_FROM|WRITES_TO]-> Table` and `Type -[:USES_TYPE]-> EntityType`
        // for hydrated repository types targeting skeleton `Table` / `PersistedIn` entity nodes so
        // `link_orm_queries_to_tables` resolves injected repositories (`ArticleRepository`, `OwnerRepository`).
        let hydrated_ty_nids: Vec<i64> = hydrated_nid_to_idx
            .iter()
            .filter_map(|(&nid, &idx)| (graph.node(idx).kind() == NodeKind::Type).then_some(nid))
            .collect();
        if !hydrated_ty_nids.is_empty() {
            let repo_rels = rel_kinds_in_sql(&[
                RelationshipKind::ReadsFrom,
                RelationshipKind::WritesTo,
                RelationshipKind::UsesType,
            ]);
            let dst_kinds = node_kinds_in_sql(&[NodeKind::Table, NodeKind::Type]);
            for chunk in hydrated_ty_nids.chunks(400) {
                let in_list = chunk
                    .iter()
                    .map(i64::to_string)
                    .collect::<Vec<_>>()
                    .join(",");
                let repo_sql = format!(
                    "SELECT e.from_id, t.id, e.kind FROM edges e \
                     CROSS JOIN nodes t ON t.nid = e.to_id AND t.kind IN ({dst_kinds}) \
                     WHERE e.from_id IN ({in_list}) AND e.kind IN ({repo_rels});"
                );
                if let Ok(eres) = store.execute_sql(&repo_sql, &empty) {
                    for row in &eres.rows {
                        let (Some(fnid), Some(tid), Some(kid)) =
                            (row[0].as_i64(), row[1].as_str(), row[2].as_i64())
                        else {
                            continue;
                        };
                        let Some(rkind) = RelationshipKind::from_id(kid as i32) else {
                            continue;
                        };
                        if let (Some(&fidx), Some(tidx)) =
                            (hydrated_nid_to_idx.get(&fnid), graph.get_by_id(tid))
                        {
                            graph.add_edge(fidx, tidx, rkind, EdgeData::None);
                        }
                    }
                }
            }
        }
    }

    // 8b. Hydrate 1-hop `DependsOn` re-export edges for hydrated barrel files (`index.*`, `mod.rs`,
    //     `__init__.py`) so `SymbolResolutionPass` resolves transitive barrel re-exports identically.
    {
        let barrel_nids: Vec<i64> = hydrated_nid_to_idx
            .iter()
            .filter_map(|(&nid, &idx)| {
                if graph.node(idx).kind() != NodeKind::File {
                    return None;
                }
                let p = graph.node(idx).path.as_deref().unwrap_or("");
                let fname = p.rsplit('/').next().unwrap_or(p);
                let stem = fname.rsplit_once('.').map(|(s, _)| s).unwrap_or(fname);
                matches!(stem, "index" | "mod" | "__init__").then_some(nid)
            })
            .collect();
        for chunk in barrel_nids.chunks(100) {
            let in_list = chunk
                .iter()
                .map(i64::to_string)
                .collect::<Vec<_>>()
                .join(",");
            let barrel_sql = format!(
                "SELECT f.nid, f.id, f.kind, coalesce(f.name, ''), coalesce(f.path, ''), coalesce(f.file_path, ''), json(f.properties), e.from_id \
                 FROM edges e \
                 CROSS JOIN nodes f ON f.nid = e.to_id AND f.kind = {file_kind_id} \
                 WHERE e.from_id IN ({in_list}) AND e.kind = {};",
                RelationshipKind::DependsOn.id(),
            );
            if let Ok(res) = store.execute_sql(&barrel_sql, &empty) {
                for row in &res.rows {
                    let Some(src_nid) = row[7].as_i64() else { continue };
                    let Some(&src_idx) = hydrated_nid_to_idx.get(&src_nid) else { continue };
                    if let Some((dst_nid, dst_idx)) = hydrate_row_into_graph(
                        &row[..7],
                        dirty_path_set,
                        ownership,
                        parsers,
                        graph,
                        hydrated_nodes,
                    ) {
                        register_pair(
                            dst_nid,
                            dst_idx,
                            &mut hydrated_nid_to_idx,
                            &mut hydrated_idx_to_nid,
                        );
                        graph.add_edge(src_idx, dst_idx, RelationshipKind::DependsOn, EdgeData::None);
                    }
                }
            }
        }
    }

    // 8c. Backfill real `FileProps` (`is_test`, `language`, `namespace`, `project_name`) onto any
    //     hydrated `File` stub nodes created during symbol hydration so `SymbolResolutionPass`
    //     applies exact test-isolation, Go-package, and namespace scoring rules.
    {
        let stub_files: Vec<(NodeIdx, String)> = graph
            .nodes_of_kind(NodeKind::File)
            .filter(|idx| hydrated_nodes.contains(idx))
            .filter_map(|idx| match graph.data(idx) {
                NodeData::File(fp)
                    if fp.language.is_none() && !fp.is_test && fp.namespace.is_none() =>
                {
                    graph.node(idx).path.clone().map(|p| (idx, p))
                }
                _ => None,
            })
            .collect();
        if !stub_files.is_empty() {
            let idx_by_path: FxHashMap<&str, NodeIdx> = stub_files
                .iter()
                .map(|(idx, p)| (p.as_str(), *idx))
                .collect();
            for chunk in stub_files.chunks(200) {
                let mut params = BTreeMap::new();
                let mut ph = Vec::with_capacity(chunk.len());
                for (i, (_, p)) in chunk.iter().enumerate() {
                    let k = format!("fp{i}");
                    ph.push(format!("@{k}"));
                    params.insert(k, json!(p));
                }
                let fsql = format!(
                    "SELECT n.path, json(n.properties) FROM nodes n \
                     WHERE n.kind = {file_kind_id} AND n.path IN ({});",
                    ph.join(", ")
                );
                if let Ok(res) = store.execute_sql(&fsql, &params) {
                    for row in &res.rows {
                        let Some(p) = row[0].as_str() else { continue };
                        let Some(&fidx) = idx_by_path.get(p) else { continue };
                        if let Some(NodeData::File(real_fp)) =
                            deserialize_node_data(NodeKind::File, &row[1])
                        {
                            *graph.data_mut(fidx) = NodeData::File(real_fp);
                        }
                    }
                }
            }
        }
    }

    // 9. Lightweight read-only `const_tables` extraction for referenced enum/const source files
    //    (e.g. `JobName.FileDelete` in `enum.ts` -> `ConstantsPass` & `CqrsPass` resolve cross-file
    //    enum constants identically to full scan without persisting a constant sidecar cache).
    if !const_qualifier_types.is_empty() {
        let mut const_files_to_parse: Vec<(NodeIdx, String)> = Vec::new();
        let mut seen_paths: FxHashSet<String> = FxHashSet::default();
        for tidx in graph.nodes_of_kind(NodeKind::Type) {
            if !hydrated_nodes.contains(&tidx) {
                continue;
            }
            if !const_qualifier_types.contains(&graph.node(tidx).name) {
                continue;
            }
            if let Some(fidx) = graph.owner_file(tidx)
                && let Some(fp) = graph.node(fidx).path.as_deref()
                && seen_paths.insert(fp.to_owned())
            {
                const_files_to_parse.push((fidx, fp.to_owned()));
                if const_files_to_parse.len() >= 12 {
                    break;
                }
            }
        }
        if !const_files_to_parse.is_empty() {
            let file_by_rel: FxHashMap<&str, &DiscoveredFile> = discovery
                .files
                .iter()
                .map(|df| (df.rel_path.as_str(), df))
                .collect();
            for (fidx, rel_path) in const_files_to_parse {
                if let Some(df) = file_by_rel.get(rel_path.as_str())
                    && let FileWorkOutcome::Ready { snapshot, .. } = process_one_file(
                        options,
                        discovery,
                        df,
                        parsers,
                        semantics,
                        ownership,
                        has_projects,
                        false,
                    )
                    && !snapshot.layer3.consts.is_empty()
                {
                    scratch
                        .const_tables
                        .entry(fidx)
                        .or_default()
                        .extend(snapshot.layer3.consts);
                }
            }
        }
    }
}

fn link_new_tables_to_existing_databases(
    graph: &mut WorkGraph,
    hydrated_nodes: &FxHashSet<NodeIdx>,
    semantic_struct: Option<NodeIdx>,
) {
    let mut proj_to_db_container: FxHashMap<NodeIdx, NodeIdx> = FxHashMap::default();
    for pidx in graph.collect_kind(NodeKind::Project) {
        for e in graph.out_edges(pidx) {
            if e.kind == RelationshipKind::UsesDb && graph.node(e.to).kind() == NodeKind::Database {
                let db_idx = e.to;
                // Prefer existing `DbSchema` inside this Database if present.
                let schema_idx = graph
                    .out_edges(db_idx)
                    .find(|se| {
                        se.kind == RelationshipKind::Contains
                            && graph.node(se.to).kind() == NodeKind::DbSchema
                    })
                    .map(|se| se.to);
                proj_to_db_container
                    .entry(pidx)
                    .or_insert(schema_idx.unwrap_or(db_idx));
            }
        }
    }

    let mut to_add: Vec<(NodeIdx, NodeIdx, RelationshipKind)> = Vec::new();
    for tidx in graph.collect_kind(NodeKind::Table) {
        if hydrated_nodes.contains(&tidx) {
            continue;
        }
        if let Some(ss) = semantic_struct {
            to_add.push((ss, tidx, RelationshipKind::Contains));
        }
        if let Some(pidx) = graph.owner_project(tidx)
            && let Some(&container) = proj_to_db_container.get(&pidx)
        {
            to_add.push((container, tidx, RelationshipKind::Contains));
        }
    }
    for (from, to, kind) in to_add {
        graph.add_edge(from, to, kind, EdgeData::None);
    }
}

fn emit_local_mirror_edges(graph: &mut WorkGraph, hydrated_nodes: &FxHashSet<NodeIdx>) {
    let mut mirrors: Vec<(NodeIdx, NodeIdx, RelationshipKind)> = Vec::new();
    let mut fn_to_owner_type: FxHashMap<NodeIdx, NodeIdx> = FxHashMap::default();
    let mut member_to_owner_type: FxHashMap<NodeIdx, NodeIdx> = FxHashMap::default();
    let mut proj_to_role: FxHashMap<NodeIdx, NodeIdx> = FxHashMap::default();
    let mut proj_to_service: FxHashMap<NodeIdx, NodeIdx> = FxHashMap::default();
    for role_kind in [
        NodeKind::Service,
        NodeKind::App,
        NodeKind::Worker,
        NodeKind::CliTool,
        NodeKind::Library,
        NodeKind::SharedLibrary,
        NodeKind::Test,
        NodeKind::TestSuite,
    ] {
        for ridx in graph.nodes_of_kind(role_kind) {
            for e in graph.out_edges(ridx) {
                if e.kind == RelationshipKind::BelongsTo
                    && graph.node(e.to).kind() == NodeKind::Project
                {
                    proj_to_role.entry(e.to).or_insert(ridx);
                    if role_kind == NodeKind::Service {
                        proj_to_service.insert(e.to, ridx);
                    }
                }
            }
        }
    }
    // Build `fn_to_owner_type` across ALL `Type` nodes (including hydrated cross-file types!)
    // so `dirty_type -[:CALLS]-> hydrated_type` edges match full scan identically.
    // Also collect direct `InheritsFrom` / `Implements` maps for transitive `Implements` propagation.
    let mut direct_inherits: FxHashMap<NodeIdx, Vec<NodeIdx>> = FxHashMap::default();
    let mut direct_implements: FxHashMap<NodeIdx, Vec<NodeIdx>> = FxHashMap::default();
    for tidx in graph.nodes_of_kind(NodeKind::Type) {
        let is_hydrated = hydrated_nodes.contains(&tidx);
        for e in graph.out_edges(tidx) {
            if e.kind == RelationshipKind::HasMethod
                && graph.node(e.to).kind() == NodeKind::Function
            {
                fn_to_owner_type.insert(e.to, tidx);
            } else if !is_hydrated
                && matches!(e.kind, RelationshipKind::HasMember | RelationshipKind::Declares)
                && graph.node(e.to).kind() == NodeKind::Member
            {
                member_to_owner_type.insert(e.to, tidx);
            } else if e.kind == RelationshipKind::InheritsFrom
                && graph.node(e.to).kind() == NodeKind::Type
                && e.to != tidx
            {
                direct_inherits.entry(tidx).or_default().push(e.to);
            } else if e.kind == RelationshipKind::Implements
                && graph.node(e.to).kind() == NodeKind::Type
                && e.to != tidx
            {
                direct_implements.entry(tidx).or_default().push(e.to);
            }
        }
    }

    // Transitive `InheritsFrom` -> `Implements` for non-hydrated `Type`s (matching `DerivedEdgesPass`).
    if !direct_inherits.is_empty() && !direct_implements.is_empty() {
        const MAX_INHERIT_DEPTH: u8 = 8;
        let mut visited: FxHashSet<NodeIdx> = FxHashSet::default();
        let mut queue: Vec<(NodeIdx, u8)> = Vec::new();
        for (&derived_idx, immediate_bases) in &direct_inherits {
            if hydrated_nodes.contains(&derived_idx) {
                continue;
            }
            visited.clear();
            queue.clear();
            visited.insert(derived_idx);
            for &base in immediate_bases {
                if visited.insert(base) {
                    queue.push((base, 1));
                }
            }
            let mut cursor = 0usize;
            while cursor < queue.len() {
                let (curr_base, depth) = queue[cursor];
                cursor += 1;
                if let Some(ifaces) = direct_implements.get(&curr_base) {
                    for &iface in ifaces {
                        if iface != derived_idx {
                            mirrors.push((derived_idx, iface, RelationshipKind::Implements));
                        }
                    }
                }
                if depth < MAX_INHERIT_DEPTH
                    && let Some(parents) = direct_inherits.get(&curr_base)
                {
                    for &parent in parents {
                        if visited.insert(parent) {
                            queue.push((parent, depth + 1));
                        }
                    }
                }
            }
        }
    }

    // `Endpoint` handler projection and `EntryPoint` `Triggers` / `Implements` mirrors
    // (covers both newly-created dirty nodes AND hydrated `Endpoint`/`EntryPoint` nodes linked
    // to a dirty `Function`, matching `DerivedEdgesPass` lines 196–260).
    for ep_idx in graph.nodes_of_kind(NodeKind::Endpoint) {
        let ep_is_dirty = !hydrated_nodes.contains(&ep_idx);
        if ep_is_dirty
            && let Some(role_idx) = graph
                .owner_project(ep_idx)
                .and_then(|p| proj_to_role.get(&p).copied())
        {
            mirrors.push((role_idx, ep_idx, RelationshipKind::Exposes));
        }
        for e in graph.out_edges(ep_idx) {
            if matches!(
                e.kind,
                RelationshipKind::ExposedBy
                    | RelationshipKind::Triggers
                    | RelationshipKind::ImplementedBy
            ) && graph.node(e.to).kind() == NodeKind::Function
                && (ep_is_dirty || !hydrated_nodes.contains(&e.to))
            {
                if e.kind != RelationshipKind::Triggers {
                    mirrors.push((ep_idx, e.to, RelationshipKind::Triggers));
                }
                if e.kind == RelationshipKind::ImplementedBy {
                    mirrors.push((ep_idx, e.to, RelationshipKind::ExposedBy));
                }
                if let Some(&owner_ty) = fn_to_owner_type.get(&e.to) {
                    mirrors.push((ep_idx, owner_ty, RelationshipKind::ExposedBy));
                }
                for he in graph.out_edges(e.to) {
                    let htk = graph.node(he.to).kind();
                    if (he.kind == RelationshipKind::Calls && htk == NodeKind::Function)
                        || (he.kind == RelationshipKind::PassesLiteral
                            && htk == NodeKind::CallLiteral)
                        || (he.kind == RelationshipKind::Declares && htk == NodeKind::Scope)
                    {
                        mirrors.push((ep_idx, he.to, he.kind));
                    }
                }
            }
        }
    }
    for entry_idx in graph.nodes_of_kind(NodeKind::EntryPoint) {
        let entry_is_dirty = !hydrated_nodes.contains(&entry_idx);
        for e in graph.out_edges(entry_idx) {
            if matches!(
                e.kind,
                RelationshipKind::ImplementedBy
                    | RelationshipKind::Calls
                    | RelationshipKind::Triggers
            ) && graph.node(e.to).kind() == NodeKind::Function
                && (entry_is_dirty || !hydrated_nodes.contains(&e.to))
            {
                mirrors.push((entry_idx, e.to, RelationshipKind::Triggers));
                if e.kind == RelationshipKind::ImplementedBy {
                    mirrors.push((e.to, entry_idx, RelationshipKind::Implements));
                }
            }
        }
    }

    for nidx in graph.alive_nodes() {
        if hydrated_nodes.contains(&nidx) {
            continue;
        }
        let src_kind = graph.node(nidx).kind();
        if matches!(
            src_kind,
            NodeKind::Transaction
                | NodeKind::Cache
                | NodeKind::Message
                | NodeKind::Policy
                | NodeKind::Job
        ) && let Some(role_idx) = graph
            .owner_project(nidx)
            .and_then(|p| proj_to_role.get(&p).copied())
        {
            mirrors.push((role_idx, nidx, RelationshipKind::Contains));
            if src_kind == NodeKind::Job
                && matches!(
                    graph.node(role_idx).kind(),
                    NodeKind::Service | NodeKind::Worker | NodeKind::App | NodeKind::CliTool
                )
            {
                mirrors.push((role_idx, nidx, RelationshipKind::Exposes));
            }
        }
        for e in graph.out_edges(nidx) {
            let dst_kind = graph.node(e.to).kind();
            match e.kind {
                RelationshipKind::Implements
                    if !(src_kind == NodeKind::Type && dst_kind == NodeKind::Type) =>
                {
                    mirrors.push((e.to, e.from, RelationshipKind::ImplementedBy));
                }
                RelationshipKind::UsesType | RelationshipKind::Instantiates
                    if src_kind == NodeKind::Function && dst_kind == NodeKind::Type =>
                {
                    if let Some(&owner_ty) = fn_to_owner_type.get(&e.from)
                        && owner_ty != e.to
                    {
                        mirrors.push((owner_ty, e.to, RelationshipKind::UsesType));
                    }
                }
                RelationshipKind::OfType | RelationshipKind::UsesType
                    if src_kind == NodeKind::Member && dst_kind == NodeKind::Type =>
                {
                    if let Some(&owner_ty) = member_to_owner_type.get(&e.from)
                        && owner_ty != e.to
                    {
                        mirrors.push((owner_ty, e.to, RelationshipKind::UsesType));
                    }
                }
                RelationshipKind::Calls
                    if src_kind == NodeKind::Function && dst_kind == NodeKind::Function =>
                {
                    if let (Some(&src_ty), Some(&dst_ty)) = (
                        fn_to_owner_type.get(&e.from),
                        fn_to_owner_type.get(&e.to),
                    ) && src_ty != dst_ty
                    {
                        mirrors.push((src_ty, dst_ty, RelationshipKind::Calls));
                    }
                }
                RelationshipKind::Calls
                    if src_kind == NodeKind::Function && dst_kind == NodeKind::Procedure =>
                {
                    mirrors.push((e.to, e.from, RelationshipKind::AccessedBy));
                }
                RelationshipKind::ServiceCall if dst_kind == NodeKind::ExternalService => {
                    if src_kind == NodeKind::Function {
                        mirrors.push((e.to, e.from, RelationshipKind::CalledBy));
                    }
                }
                RelationshipKind::CallsEndpoint
                    if src_kind == NodeKind::Function && dst_kind == NodeKind::Endpoint =>
                {
                    if let Some(dp) = graph.owner_project(e.to)
                        && let Some(&dst_svc) = proj_to_service.get(&dp)
                    {
                        mirrors.push((dst_svc, e.from, RelationshipKind::CalledBy));
                    }
                }
                RelationshipKind::ReadsFrom | RelationshipKind::WritesTo
                    if dst_kind == NodeKind::Table
                        && matches!(
                            src_kind,
                            NodeKind::Query | NodeKind::Function | NodeKind::Type
                        ) =>
                {
                    mirrors.push((e.to, e.from, RelationshipKind::AccessedBy));
                    if src_kind == NodeKind::Query {
                        mirrors.push((e.from, e.to, RelationshipKind::DependsOn));
                    }
                    if src_kind == NodeKind::Function
                        && let Some(&owner_ty) = fn_to_owner_type.get(&e.from)
                    {
                        mirrors.push((e.to, owner_ty, RelationshipKind::AccessedBy));
                    }
                }
                RelationshipKind::QueriesDb
                    if src_kind == NodeKind::Function && dst_kind == NodeKind::Query =>
                {
                    mirrors.push((e.to, e.from, RelationshipKind::AccessedBy));
                    if let Some(&owner_ty) = fn_to_owner_type.get(&e.from) {
                        mirrors.push((e.to, owner_ty, RelationshipKind::AccessedBy));
                    }
                }
                RelationshipKind::PublishesTo if src_kind == NodeKind::Function => {
                    mirrors.push((e.to, e.from, RelationshipKind::PublishedBy));
                }
                RelationshipKind::SubscribesTo
                    if matches!(src_kind, NodeKind::Function | NodeKind::Type) =>
                {
                    mirrors.push((e.to, e.from, RelationshipKind::SubscribedBy));
                    if src_kind == NodeKind::Function
                        && let Some(&owner_ty) = fn_to_owner_type.get(&e.from)
                    {
                        mirrors.push((e.to, owner_ty, RelationshipKind::SubscribedBy));
                    }
                }
                RelationshipKind::PersistedIn
                    if src_kind == NodeKind::Type && dst_kind == NodeKind::Table =>
                {
                    mirrors.push((e.to, e.from, RelationshipKind::ImplementedBy));
                }
                _ => {}
            }
        }
    }

    for (from, to, kind) in mirrors {
        graph.add_edge(from, to, kind, EdgeData::None);
    }
}

/// Demand-driven cross-file provenance hydration for `BackwardProvenancePass`.
///
/// Only runs when at least one non-hydrated function in the dirty batch owns an unresolved HTTP
/// `ExternalService` (`SymbolExpr | TemplateExpr | RelativeRoute`). Parses up to 12 referenced
/// untouched helper/config files with `run_l4 = false` (read-only: any newly added `Function`/`Type`
/// nodes are marked in `hydrated_nodes` so they are never written to SQLite) and merges their
/// compact `ValueExpr` provenance IR, `const_tables`, and `config_kv` into `scratch`.
#[allow(clippy::too_many_arguments)]
fn hydrate_backward_provenance_context(
    store: &GraphStore,
    options: &IndexOptions,
    discovery: &DiscoveryResult,
    parsers: &ParserRegistry,
    semantics: &SemanticsRegistry,
    dirty_path_set: &FxHashSet<&str>,
    ownership: &OwnershipIndex,
    has_projects: bool,
    graph: &mut WorkGraph,
    hydrated_nodes: &mut FxHashSet<NodeIdx>,
    scratch: &mut AnalysisScratch,
) {
    const MAX_PROV_HYDRATE_FILES: usize = 12;

    let mut http_callers: FxHashSet<NodeIdx> = FxHashSet::default();
    for ext_idx in graph.nodes_of_kind(NodeKind::ExternalService) {
        let is_unresolved_http = match graph.data(ext_idx) {
            NodeData::ExternalService(es) => {
                !matches!(
                    es.protocol,
                    ce_ontology::EndpointProtocol::Grpc
                        | ce_ontology::EndpointProtocol::GraphQl
                        | ce_ontology::EndpointProtocol::Rpc
                ) && matches!(
                    es.target_kind,
                    ce_ontology::TargetRefKind::SymbolExpr
                        | ce_ontology::TargetRefKind::TemplateExpr
                        | ce_ontology::TargetRefKind::RelativeRoute
                )
            }
            _ => false,
        };
        if !is_unresolved_http {
            continue;
        }
        for e in graph.in_edges(ext_idx) {
            if e.kind == RelationshipKind::ServiceCall && !hydrated_nodes.contains(&e.from) {
                http_callers.insert(e.from);
            }
        }
    }
    if http_callers.is_empty() {
        return;
    }

    let mut target_files: Vec<String> = Vec::new();
    let mut seen_paths: FxHashSet<String> = FxHashSet::default();
    let mut push_path = |fp: &str| {
        if target_files.len() < MAX_PROV_HYDRATE_FILES
            && !fp.is_empty()
            && !dirty_path_set.contains(fp)
            && seen_paths.insert(fp.to_owned())
        {
            target_files.push(fp.to_owned());
        }
    };

    // 1. Collect untouched file paths of cross-file callees and instantiated types of HTTP callers.
    for &caller in &http_callers {
        for e in graph.out_edges(caller) {
            if matches!(e.kind, RelationshipKind::Calls | RelationshipKind::Instantiates)
                && hydrated_nodes.contains(&e.to)
                && let Some(fp) = graph.node(e.to).file_path.as_deref()
            {
                push_path(fp);
            }
        }
        if let Some(fidx) = graph.owner_file(caller) {
            for e in graph.out_edges(fidx) {
                if e.kind == RelationshipKind::DependsOn
                    && graph.node(e.to).kind() == NodeKind::File
                    && hydrated_nodes.contains(&e.to)
                    && let Some(fp) = graph.node(e.to).path.as_deref()
                {
                    push_path(fp);
                }
            }
        }
    }

    // 2. Collect `UPPER_SNAKE` config keys passed as literal args inside HTTP callers and look up
    //    their declaring `Member` files via `idx_nodes_name_kind` (covers NestJS/typed config classes).
    let mut upper_keys: FxHashSet<String> = FxHashSet::default();
    for pc in &scratch.provenance.call_sites {
        if !http_callers.contains(&pc.caller) {
            continue;
        }
        for arg in &pc.args {
            if let crate::provenance::ValueExpr::Literal(s) = arg {
                let t = s.trim();
                if t.len() >= 3
                    && t.contains('_')
                    && t.bytes()
                        .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_')
                {
                    upper_keys.insert(t.to_owned());
                }
            }
        }
    }
    if !upper_keys.is_empty() {
        let keys_vec: Vec<String> = upper_keys.into_iter().collect();
        let member_kind = NodeKind::Member.id();
        for chunk in keys_vec.chunks(100) {
            let mut params = BTreeMap::new();
            let mut ph = Vec::with_capacity(chunk.len());
            for (i, k) in chunk.iter().enumerate() {
                let pname = format!("k{i}");
                params.insert(pname.clone(), json!(k));
                ph.push(format!("@{pname}"));
            }
            let sql = format!(
                "SELECT DISTINCT COALESCE(n.file_path, f.path, '') \
                 FROM nodes n \
                 LEFT JOIN edges d ON d.from_id = n.nid AND d.kind = {} \
                 LEFT JOIN nodes f ON f.nid = d.to_id AND f.kind = {} \
                 WHERE n.name IN ({}) AND n.kind = {member_kind};",
                RelationshipKind::DeclaredIn.id(),
                NodeKind::File.id(),
                ph.join(", "),
            );
            if let Ok(res) = store.execute_sql(&sql, &params) {
                for row in &res.rows {
                    if let Some(fp) = row[0].as_str() {
                        push_path(fp);
                    }
                }
            }
        }
    }

    if target_files.is_empty() {
        return;
    }

    let file_by_rel: FxHashMap<&str, &DiscoveredFile> = discovery
        .files
        .iter()
        .map(|df| (df.rel_path.as_str(), df))
        .collect();

    for rel_path in target_files {
        let Some(&df) = file_by_rel.get(rel_path.as_str()) else {
            continue;
        };
        let FileWorkOutcome::Ready { snapshot, .. } = process_one_file(
            options,
            discovery,
            df,
            parsers,
            semantics,
            ownership,
            has_projects,
            false,
        ) else {
            continue;
        };
        let l3 = snapshot.layer3;
        let proj_node = ownership.owner_of(&rel_path).and_then(|(_, p)| p.graph_node);
        let fid = ids::file_id(&rel_path);
        let file_idx = if let Some(existing) = graph.get_by_id(&fid) {
            existing
        } else {
            let fname = rel_path.rsplit('/').next().unwrap_or(&rel_path);
            let fnode = GraphNode::new(fid, fname, NodeData::File(FileProps::default()))
                .with_path(&rel_path);
            let (idx, inserted) = graph.add_node_or_get(fnode);
            if inserted {
                hydrated_nodes.insert(idx);
                graph.set_owner(idx, Some(idx), proj_node, 0);
            }
            idx
        };

        // Rebase table: LocalNodeIdx(0) => file_idx; LocalNodeIdx(k+1) => l3.nodes[k].
        let mut local_map: Vec<Option<NodeIdx>> = Vec::with_capacity(l3.nodes.len() + 1);
        local_map.push(Some(file_idx));
        for node in l3.nodes {
            if let Some(existing) = graph.get_by_id(&node.id) {
                local_map.push(Some(existing));
            } else if matches!(node.kind(), NodeKind::Function | NodeKind::Type) {
                let (idx, inserted) = graph.add_node_or_get(node);
                if inserted {
                    hydrated_nodes.insert(idx);
                    graph.set_owner(idx, Some(file_idx), proj_node, 0);
                }
                local_map.push(Some(idx));
            } else {
                local_map.push(None);
            }
        }
        let resolve_local = |loc: crate::snapshot::LocalNodeIdx| -> Option<NodeIdx> {
            local_map.get(loc.index()).copied().flatten()
        };

        // Wire read-only hydrated structural/call edges between hydrated nodes of this file so
        // `BackwardSlicer` sees `fn_owner_type` and intra-file helper calls.
        for edge in l3.edges {
            if matches!(
                edge.kind,
                RelationshipKind::HasMethod
                    | RelationshipKind::Calls
                    | RelationshipKind::Instantiates
            ) && let (Some(f), Some(t)) = (resolve_local(edge.from), resolve_local(edge.to))
                && hydrated_nodes.contains(&f)
                && hydrated_nodes.contains(&t)
            {
                graph.add_edge(f, t, edge.kind, EdgeData::None);
            }
        }

        if !l3.provenance.is_empty() {
            for (owner_loc, var_name, expr) in l3.provenance.var_defs {
                if let Some(owner) = resolve_local(owner_loc) {
                    scratch.provenance.var_defs.push((owner, var_name, expr));
                }
            }
            for (fn_loc, expr) in l3.provenance.return_exprs {
                if let Some(fn_idx) = resolve_local(fn_loc) {
                    scratch.provenance.return_exprs.push((fn_idx, expr));
                }
            }
            for (writer_loc, field_name, expr) in l3.provenance.field_writes {
                if let Some(writer) = resolve_local(writer_loc) {
                    scratch
                        .provenance
                        .field_writes
                        .push((writer, field_name, expr));
                }
            }
            for pc in l3.provenance.call_sites {
                if let Some(caller) = resolve_local(pc.caller) {
                    scratch
                        .provenance
                        .call_sites
                        .push(crate::provenance::ProvenanceCall {
                            caller,
                            line: pc.line,
                            receiver: pc.receiver,
                            callee: pc.callee,
                            args: pc.args,
                            is_ctor: pc.is_ctor,
                        });
                }
            }
        }
        if !l3.consts.is_empty() {
            scratch
                .const_tables
                .entry(file_idx)
                .or_default()
                .extend(l3.consts);
        }
        if !l3.config_kv.is_empty() {
            scratch
                .config_kv
                .entry(file_idx)
                .or_default()
                .extend(l3.config_kv);
        }
    }
}

/// Hydrates sibling untouched `Type`s (and their `Member`s) for any `Table` that was linked via
/// `PersistedIn` to a `Type` in `dirty_paths`, returning the `NodeIdx` of affected `Table`s whose
/// `sensitivity` should be recomputed from scratch by `OrmSensitivityPass` (covering both upgrades
/// and downgrades).
fn hydrate_table_sensitivity_peers(
    store: &GraphStore,
    dirty_paths: &[String],
    graph: &mut WorkGraph,
    hydrated_nodes: &mut FxHashSet<NodeIdx>,
) -> Vec<NodeIdx> {
    let mut reset_tables: FxHashSet<NodeIdx> = FxHashSet::default();
    if dirty_paths.is_empty() {
        return Vec::new();
    }
    let t_fp = ce_ontology::node_file_path_sql("t");
    let mut affected_table_nids: FxHashSet<i64> = FxHashSet::default();
    for chunk in dirty_paths.chunks(150) {
        let mut params = BTreeMap::new();
        let mut ph = Vec::with_capacity(chunk.len());
        for (i, p) in chunk.iter().enumerate() {
            let k = format!("p{i}");
            ph.push(format!("@{k}"));
            params.insert(k, json!(p));
        }
        let sql = format!(
            "SELECT DISTINCT tbl.nid, tbl.id FROM edges e \
             JOIN nodes t ON t.nid = e.from_id AND t.kind = {} \
             JOIN nodes tbl ON tbl.nid = e.to_id AND tbl.kind = {} \
             WHERE e.kind = {} AND {t_fp} IN ({});",
            NodeKind::Type.id(),
            NodeKind::Table.id(),
            RelationshipKind::PersistedIn.id(),
            ph.join(", ")
        );
        if let Ok(res) = store.execute_sql(&sql, &params) {
            for row in &res.rows {
                if let (Some(tbl_nid), Some(tbl_id)) = (row[0].as_i64(), row[1].as_str())
                    && let Some(tbl_idx) = graph.get_by_id(tbl_id)
                {
                    affected_table_nids.insert(tbl_nid);
                    reset_tables.insert(tbl_idx);
                }
            }
        }
    }
    if affected_table_nids.is_empty() {
        return Vec::new();
    }

    // Hydrate untouched sibling `Type`s + their `Member`s on those tables so recomputation keeps
    // any sensitivity contributed by untouched files.
    let dirty_set: FxHashSet<&str> = dirty_paths.iter().map(String::as_str).collect();
    let tbl_list = affected_table_nids
        .iter()
        .map(i64::to_string)
        .collect::<Vec<_>>()
        .join(",");
    let peer_sql = format!(
        "SELECT DISTINCT t.nid, t.id, coalesce(t.name, ''), coalesce({t_fp}, ''), json(t.properties), tbl.id \
         FROM edges e \
         JOIN nodes t ON t.nid = e.from_id AND t.kind = {} \
         JOIN nodes tbl ON tbl.nid = e.to_id AND tbl.kind = {} \
         WHERE e.kind = {} AND tbl.nid IN ({tbl_list});",
        NodeKind::Type.id(),
        NodeKind::Table.id(),
        RelationshipKind::PersistedIn.id(),
    );
    let mut sibling_type_nids: FxHashMap<i64, NodeIdx> = FxHashMap::default();
    if let Ok(res) = store.execute_sql(&peer_sql, &BTreeMap::new()) {
        for row in &res.rows {
            let Some(tnid) = row[0].as_i64() else { continue };
            let tid = row[1].as_str().unwrap_or("");
            let tname = row[2].as_str().unwrap_or("");
            let tfp = row[3].as_str().unwrap_or("");
            let tbl_id = row[5].as_str().unwrap_or("");
            if dirty_set.contains(tfp) {
                continue;
            }
            let Some(tbl_idx) = graph.get_by_id(tbl_id) else {
                continue;
            };
            let Some(data) = deserialize_node_data(NodeKind::Type, &row[4]) else {
                continue;
            };
            let (tidx, inserted) = graph.add_node_or_get(GraphNode::new(tid, tname, data));
            if inserted {
                hydrated_nodes.insert(tidx);
            }
            graph.add_edge(tidx, tbl_idx, RelationshipKind::PersistedIn, EdgeData::None);
            sibling_type_nids.insert(tnid, tidx);
        }
    }
    if !sibling_type_nids.is_empty() {
        let type_list = sibling_type_nids
            .keys()
            .map(i64::to_string)
            .collect::<Vec<_>>()
            .join(",");
        let mem_sql = format!(
            "SELECT e.from_id, m.id, coalesce(m.name, ''), json(m.properties) \
             FROM edges e \
             JOIN nodes m ON m.nid = e.to_id AND m.kind = {} \
             WHERE e.from_id IN ({type_list}) AND e.kind IN ({});",
            NodeKind::Member.id(),
            rel_kinds_in_sql(&[RelationshipKind::HasMember, RelationshipKind::Declares]),
        );
        if let Ok(res) = store.execute_sql(&mem_sql, &BTreeMap::new()) {
            for row in &res.rows {
                let Some(tnid) = row[0].as_i64() else { continue };
                let Some(&tidx) = sibling_type_nids.get(&tnid) else {
                    continue;
                };
                let mid = row[1].as_str().unwrap_or("");
                let mname = row[2].as_str().unwrap_or("");
                let Some(data) = deserialize_node_data(NodeKind::Member, &row[3]) else {
                    continue;
                };
                let (midx, inserted) = graph.add_node_or_get(GraphNode::new(mid, mname, data));
                if inserted {
                    hydrated_nodes.insert(midx);
                }
                graph.add_edge(tidx, midx, RelationshipKind::HasMember, EdgeData::None);
            }
        }
    }
    reset_tables.into_iter().collect()
}

#[allow(clippy::too_many_arguments)]
fn build_incremental_delta(
    options: &IndexOptions,
    graph: &WorkGraph,
    hydrated_nodes: &FxHashSet<NodeIdx>,
    modified_shared_nodes: &FxHashSet<NodeIdx>,
    all_dirty_paths: &[String],
    deleted_paths: &[String],
    updated_registry_entries: Vec<FileRegistryEntry>,
    affected_project_ids: &FxHashSet<String>,
    config_fingerprint: &str,
    extended_file_keys: FxHashMap<String, FileExtendedKeys>,
) -> IndexResult<IncrementalGraphDelta> {
    let mut upserted_nodes: Vec<DeltaNode> = Vec::new();
    let mut persisted_indices: FxHashSet<NodeIdx> = FxHashSet::default();
    let mut affected_resource_ids: FxHashSet<String> = FxHashSet::default();
    let mut affected_type_ids: Vec<String> = Vec::new();

    // Match `compact_for_persistence` deduplication of `(path, file_path)` for `File` nodes and
    // nodes with a surviving `DECLARED_IN -> File` edge so incremental and full graphs stay identical.
    let total_nodes = graph.raw_node_count();
    let raw_nodes = graph.raw_nodes();
    let mut defined_in_file_path: Vec<Option<&str>> = vec![None; total_nodes];
    for edge in graph.raw_edges() {
        if !edge.alive || edge.kind != RelationshipKind::DeclaredIn {
            continue;
        }
        let from_idx = edge.from.index();
        let to_idx = edge.to.index();
        if defined_in_file_path[from_idx].is_some() || !graph.is_raw_node_alive(to_idx) {
            continue;
        }
        let target = &raw_nodes[to_idx];
        if target.kind() == NodeKind::File && should_persist_node(target, options.parsing.profile) {
            defined_in_file_path[from_idx] = target.path.as_deref();
        }
    }

    for nidx in graph.alive_nodes() {
        let node = graph.node(nidx);
        if !should_persist_node(node, options.parsing.profile) {
            continue;
        }
        persisted_indices.insert(nidx);
        let is_hydrated = hydrated_nodes.contains(&nidx);
        let is_modified_shared = modified_shared_nodes.contains(&nidx);
        if is_hydrated && !is_modified_shared {
            continue;
        }

        let kind = node.kind();
        let is_external_imported_type =
            matches!(node.data, NodeData::Type(ref tp) if tp.is_external);
        let is_shared = is_external_imported_type
            || matches!(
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
                    | NodeKind::Folder
                    | NodeKind::ProjectSyntax
                    | NodeKind::ProjectSemantic
            );
        if is_shared && kind != NodeKind::Folder {
            affected_resource_ids.insert(node.id.clone());
        }
        if kind == NodeKind::Type && !is_hydrated && !is_external_imported_type {
            affected_type_ids.push(node.id.clone());
        }

        let (dedup_path, dedup_fp) = if kind == NodeKind::File {
            let p = node.path.as_deref();
            let fp = if node.file_path.as_deref() == p {
                None
            } else {
                node.file_path.as_deref()
            };
            (p.map(str::to_owned), fp.map(str::to_owned))
        } else if let Some(target_fp) = defined_in_file_path[nidx.index()] {
            let fp = if node.file_path.as_deref() == Some(target_fp) {
                None
            } else {
                node.file_path.as_deref()
            };
            let p = if node.path.as_deref() == Some(target_fp) {
                None
            } else {
                node.path.as_deref()
            };
            (p.map(str::to_owned), fp.map(str::to_owned))
        } else {
            (node.path.clone(), node.file_path.clone())
        };

        let props_json = serde_json::to_string(&node.data.as_flat_properties())?;
        upserted_nodes.push(DeltaNode {
            id: node.id.clone(),
            kind,
            name: node.name.clone(),
            path: dedup_path,
            file_path: dedup_fp,
            properties_json: props_json,
            owned_by_dirty_files: !is_shared && !is_hydrated,
            update_properties_only: is_modified_shared || (!is_hydrated && kind == NodeKind::Query),
        });
    }

    let mut upserted_edges: Vec<DeltaEdge> = Vec::new();
    for edge in graph.raw_edges() {
        if !edge.alive {
            continue;
        }
        if !persisted_indices.contains(&edge.from) || !persisted_indices.contains(&edge.to) {
            continue;
        }
        let from_hydrated = hydrated_nodes.contains(&edge.from);
        let to_hydrated = hydrated_nodes.contains(&edge.to);
        if from_hydrated && to_hydrated {
            // Skip untouched hydrated-to-hydrated edges; `reconcile_rolled_up_evidence` owns
            // architectural rolled-up edges between Projects/Roles and shared resources.
            continue;
        }
        let from_node = graph.node(edge.from);
        let to_node = graph.node(edge.to);
        // Never overwrite architectural rolled-up edges directly — `ce-storage` reconciles them
        // accurately across ALL live files of the project.
        let is_arch_rolled_up = (from_node.kind() == NodeKind::Project
            || PROJECT_ROLE_KINDS.contains(&from_node.kind()))
            && matches!(
                edge.kind,
                RelationshipKind::ServiceCall
                    | RelationshipKind::UsesDb
                    | RelationshipKind::Owns
                    | RelationshipKind::PublishesTo
                    | RelationshipKind::SubscribesTo
            );
        if is_arch_rolled_up {
            continue;
        }
        let props_json = if edge.data.is_none() {
            None
        } else {
            Some(serde_json::to_string(&edge.data.as_flat_properties())?)
        };
        upserted_edges.push(DeltaEdge {
            from_id: from_node.id.clone(),
            to_id: to_node.id.clone(),
            kind: edge.kind,
            properties_json: props_json,
        });
    }

    let max_layer_str = options.parsing.max_layer.as_u8().to_string();
    let parsing_json = options.parsing.to_metadata_json();
    let extra_metadata = vec![
        (
            META_INDEXER_ENGINE_KEY.to_owned(),
            META_INDEXER_ENGINE_VALUE.to_owned(),
        ),
        (
            META_ONTOLOGY_SCHEMA_KEY.to_owned(),
            META_ONTOLOGY_SCHEMA_VALUE.to_owned(),
        ),
        (
            META_SEMANTICS_VERSION_KEY.to_owned(),
            SEMANTICS_VERSION.to_owned(),
        ),
        (
            META_SCAN_PROFILE_KEY.to_owned(),
            options.parsing.profile.as_str().to_owned(),
        ),
        (META_MAX_LAYER_KEY.to_owned(), max_layer_str),
        (
            META_KEY_INDEX_MODE_KEY.to_owned(),
            options.parsing.key_index.as_str().to_owned(),
        ),
        (META_PARSING_OPTIONS_KEY.to_owned(), parsing_json),
        (
            META_CONFIG_FINGERPRINT_KEY.to_owned(),
            config_fingerprint.to_owned(),
        ),
    ];

    Ok(IncrementalGraphDelta {
        dirty_file_paths: all_dirty_paths.to_vec(),
        deleted_file_paths: deleted_paths.to_vec(),
        updated_registry_entries,
        upserted_nodes,
        upserted_edges,
        extra_metadata,
        affected_project_ids: affected_project_ids.iter().cloned().collect(),
        affected_resource_ids: affected_resource_ids.into_iter().collect(),
        affected_type_ids,
        preserve_intents: options.preserve_intents,
        extended_file_keys,
    })
}
