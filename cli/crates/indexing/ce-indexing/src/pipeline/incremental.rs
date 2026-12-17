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
    DeltaEdge, DeltaNode, FileRegistryEntry, GraphStore, IncrementalGraphDelta,
    IndexedGraphWriter, StoredFileRegistry,
};
use rayon::prelude::*;
use rustc_hash::{FxHashMap, FxHashSet};
use serde_json::json;

use crate::discovery::{read_file_and_hash, DiscoveredFile, DiscoveryResult};
use crate::error::IndexResult;
use crate::graph::profile::should_persist_node;
use crate::graph::scratch::AnalysisScratch;
use crate::graph::{NodeIdx, WorkGraph};
use crate::ids;
use crate::options::{IndexOptions, IndexStats, PhaseTimings, ScanDiagnostics};
use crate::ownership::{OwnershipIndex, ResolvedProject};
use crate::passes::{
    arg_propagation::ArgPropagationPass, caches::CachesPass, constants::ConstantsPass,
    cqrs::CqrsPass, jobs_policies::JobsPoliciesPass, late_binding::LateBindingPass,
    orm_sensitivity::OrmSensitivityPass, symbol_resolution::SymbolResolutionPass,
    transactions::TransactionsPass, GraphPass, PassContext,
};
use crate::persist::{
    META_CONFIG_FINGERPRINT_KEY, META_INDEXER_ENGINE_KEY, META_INDEXER_ENGINE_VALUE,
    META_MAX_LAYER_KEY, META_ONTOLOGY_SCHEMA_KEY, META_ONTOLOGY_SCHEMA_VALUE,
    META_SCAN_PROFILE_KEY, META_SEMANTICS_VERSION_KEY,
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
        || options.max_layer < OntologyLayer::L3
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

    let Some(skeleton) = hydrate_workspace_skeleton(&store, &mut graph, &mut hydrated_nodes) else {
        return Ok(IncrementalOutcome::FallbackFullScan);
    };
    let ownership = skeleton.ownership;
    let has_projects = !ownership.projects().is_empty();
    let run_l4 = options.max_layer >= OntologyLayer::L4;

    // Collect all files to re-parse (`added ∪ modified`) sorted deterministically.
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
    if options.max_layer >= OntologyLayer::L5 {
        hydrate_referenced_symbol_targets(
            &store,
            &scratch,
            &ownership,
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
    }
    let layer5_ms = l5_t.elapsed().as_millis() as u64;

    // 8. Build `IncrementalGraphDelta` and commit atomically in one WAL transaction.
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
    )?;

    let write_stats = IndexedGraphWriter::apply_incremental_delta(&options.output_db, &delta)?;
    let persist_ms = persist_t.elapsed().as_millis() as u64;

    stats.nodes_written = write_stats.total_nodes;
    stats.edges_written = write_stats.total_edges;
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
    let max_layer_s = options.max_layer.as_u8().to_string();
    meta.get(META_INDEXER_ENGINE_KEY).map(String::as_str) == Some(META_INDEXER_ENGINE_VALUE)
        && meta.get(META_ONTOLOGY_SCHEMA_KEY).map(String::as_str)
            == Some(META_ONTOLOGY_SCHEMA_VALUE)
        && meta.get(META_SEMANTICS_VERSION_KEY).map(String::as_str) == Some(SEMANTICS_VERSION)
        && meta.get(META_SCAN_PROFILE_KEY).map(String::as_str) == Some(options.profile.as_str())
        && meta.get(META_MAX_LAYER_KEY).map(String::as_str) == Some(max_layer_s.as_str())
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

    // Load skeleton edges: `Project -[:DEPENDS_ON]-> Project|Package`, `Role -[:BELONGS_TO]-> Project`,
    // `Database/DbSchema -[:CONTAINS]-> Table|DbSchema`, `Project -[:USES_DB]-> Database`.
    let rels_sql = rel_kinds_in_sql(&[
        RelationshipKind::DependsOn,
        RelationshipKind::BelongsTo,
        RelationshipKind::Contains,
        RelationshipKind::UsesDb,
        RelationshipKind::ImplementedBy,
    ]);
    let edge_sql = format!(
        "SELECT e.from_id, e.to_id, e.kind, json(e.properties) FROM edges e \
         JOIN nodes s ON s.nid = e.from_id AND s.kind IN ({skeleton_kinds}) \
         JOIN nodes t ON t.nid = e.to_id AND t.kind IN ({skeleton_kinds}) \
         WHERE e.kind IN ({rels_sql});"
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

    // Assign `owner_project` on hydrated `Endpoint`, `Table`, `Database`, `ExternalService` nodes
    // so `LateBindingPass` and `OrmSensitivityPass` resolve project boundaries accurately.
    for ep_idx in graph.collect_kind(NodeKind::Endpoint) {
        if let Some(fp) = graph.node(ep_idx).file_path.clone()
            && let Some((_, proj)) = ownership.owner_of(&fp)
        {
            graph.set_owner(ep_idx, None, proj.graph_node, 0);
        }
    }
    for tbl_idx in graph.collect_kind(NodeKind::Table) {
        if let Some(fp) = graph.node(tbl_idx).file_path.clone()
            && let Some((_, proj)) = ownership.owner_of(&fp)
        {
            graph.set_owner(tbl_idx, None, proj.graph_node, 0);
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
    let n_fp = ce_ontology::node_file_path_sql("n");
    let fn_fp = ce_ontology::node_file_path_sql("fn");
    for chunk in dirty_paths.chunks(150) {
        let mut params = BTreeMap::new();
        let mut ph = Vec::with_capacity(chunk.len());
        for (i, p) in chunk.iter().enumerate() {
            let k = format!("p{i}");
            ph.push(format!("@{k}"));
            params.insert(k, json!(p));
        }
        let sql = format!(
            "SELECT n.nid, n.id FROM nodes n WHERE n.kind = {} AND {n_fp} IN ({});",
            NodeKind::Endpoint.id(),
            ph.join(", ")
        );
        let mut ep_nids = Vec::new();
        if let Ok(res) = store.execute_sql(&sql, &params) {
            for row in &res.rows {
                if let (Some(nid), Some(id)) = (row[0].as_i64(), row[1].as_str()) {
                    out.endpoint_ids.insert(id.to_owned());
                    ep_nids.push(nid);
                }
            }
        }
        // Snapshot `Job` nodes linked to functions in dirty files (`(Job)-[:TRIGGERS]->(Function)`).
        let job_sql = format!(
            "SELECT DISTINCT j.id FROM edges e \
             JOIN nodes j ON j.nid = e.from_id AND j.kind = {} \
             JOIN nodes fn ON fn.nid = e.to_id \
             WHERE e.kind = {} AND {fn_fp} IN ({});",
            NodeKind::Job.id(),
            RelationshipKind::Triggers.id(),
            ph.join(", ")
        );
        if let Ok(res) = store.execute_sql(&job_sql, &params) {
            for row in &res.rows {
                if let Some(id) = row[0].as_str() {
                    out.job_ids.insert(id.to_owned());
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
                 JOIN nodes c ON c.nid = e.from_id \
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

/// Loads ONLY candidate `Type`, `Function`, `Member`, and `File` nodes from `graph.db` whose
/// lowercased name matches an unresolved reference emitted by the dirty files.
fn hydrate_referenced_symbol_targets(
    store: &GraphStore,
    scratch: &AnalysisScratch,
    ownership: &OwnershipIndex,
    graph: &mut WorkGraph,
    hydrated_nodes: &mut FxHashSet<NodeIdx>,
) {
    let mut wanted_names: FxHashSet<String> = FxHashSet::default();
    for uref in &scratch.unresolved_refs {
        let t = uref.target_name.trim();
        if !t.is_empty() {
            wanted_names.insert(t.to_ascii_lowercase());
            if let Some((_, short)) = t.rsplit_once(['.', ':', '/'])
                && !short.is_empty()
            {
                wanted_names.insert(short.to_ascii_lowercase());
            }
        }
        if let Some(ref recv) = uref.receiver {
            let r = recv.trim();
            if !r.is_empty() {
                wanted_names.insert(r.to_ascii_lowercase());
            }
        }
    }
    for vb in &scratch.var_bindings {
        let t = vb.type_name.trim();
        if !t.is_empty() {
            wanted_names.insert(t.to_ascii_lowercase());
        }
    }
    if wanted_names.is_empty() {
        return;
    }

    let target_kinds = node_kinds_in_sql(&[
        NodeKind::Type,
        NodeKind::Function,
        NodeKind::Member,
        NodeKind::File,
    ]);
    let n_fp = ce_ontology::node_file_path_sql("n");
    let names_vec: Vec<String> = wanted_names.into_iter().collect();
    let mut hydrated_nid_to_idx: FxHashMap<i64, NodeIdx> = FxHashMap::default();

    for chunk in names_vec.chunks(200) {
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
             WHERE n.kind IN ({target_kinds}) AND lower(n.name) IN ({}) \
             LIMIT 2000;",
            ph.join(", ")
        );
        let Ok(res) = store.execute_sql(&sql, &params) else {
            continue;
        };
        for row in &res.rows {
            let Some(nid) = row[0].as_i64() else { continue };
            let id = row[1].as_str().unwrap_or("");
            if let Some(existing) = graph.get_by_id(id) {
                hydrated_nid_to_idx.entry(nid).or_insert(existing);
                continue;
            }
            let kid = row[2].as_i64().unwrap_or(0) as i32;
            let name = row[3].as_str().unwrap_or("");
            let path = row[4].as_str().unwrap_or("");
            let fp = row[5].as_str().unwrap_or("");
            let Some(kind) = NodeKind::from_id(kid) else { continue };
            let Some(data) = deserialize_node_data(kind, &row[6]) else { continue };

            let mut gnode = GraphNode::new(id, name, data);
            if !path.is_empty() {
                gnode = gnode.with_path(path);
            }
            if !fp.is_empty() {
                gnode = gnode.with_file_path(fp);
            }
            let (idx, inserted) = graph.add_node_or_get(gnode);
            hydrated_nid_to_idx.insert(nid, idx);
            if inserted {
                hydrated_nodes.insert(idx);
                let proj_node = if !fp.is_empty() {
                    ownership.owner_of(fp).and_then(|(_, p)| p.graph_node)
                } else if !path.is_empty() {
                    ownership.owner_of(path).and_then(|(_, p)| p.graph_node)
                } else {
                    None
                };
                let owner_file = if kind != NodeKind::File && !fp.is_empty() {
                    let fid = ids::file_id(fp);
                    if let Some(existing_f) = graph.get_by_id(&fid) {
                        Some(existing_f)
                    } else {
                        let fname = fp.rsplit('/').next().unwrap_or(fp);
                        let fnode = GraphNode::new(fid, fname, NodeData::File(FileProps::default()))
                            .with_path(fp);
                        let (fidx, finserted) = graph.add_node_or_get(fnode);
                        if finserted {
                            hydrated_nodes.insert(fidx);
                            graph.set_owner(fidx, Some(fidx), proj_node, 0);
                        }
                        Some(fidx)
                    }
                } else if kind == NodeKind::File {
                    Some(idx)
                } else {
                    None
                };
                if owner_file.is_some() || proj_node.is_some() {
                    graph.set_owner(idx, owner_file, proj_node, 0);
                }
            }
        }
    }

    // Hydrate `HasMethod` / `InheritsFrom` / `Implements` edges between hydrated symbols so
    // `SymbolIndex` preserves method-to-type ownership and class hierarchies during incremental L5.
    if !hydrated_nid_to_idx.is_empty() {
        let struct_rels = rel_kinds_in_sql(&[
            RelationshipKind::HasMethod,
            RelationshipKind::InheritsFrom,
            RelationshipKind::Implements,
        ]);
        let nids: Vec<i64> = hydrated_nid_to_idx.keys().copied().collect();
        let empty = BTreeMap::new();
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
    for tidx in graph.nodes_of_kind(NodeKind::Type) {
        if hydrated_nodes.contains(&tidx) {
            continue;
        }
        for e in graph.out_edges(tidx) {
            if e.kind == RelationshipKind::HasMethod
                && graph.node(e.to).kind() == NodeKind::Function
            {
                fn_to_owner_type.insert(e.to, tidx);
            } else if matches!(e.kind, RelationshipKind::HasMember | RelationshipKind::Declares)
                && graph.node(e.to).kind() == NodeKind::Member
            {
                member_to_owner_type.insert(e.to, tidx);
            }
        }
    }

    for nidx in graph.alive_nodes() {
        if hydrated_nodes.contains(&nidx) {
            continue;
        }
        let src_kind = graph.node(nidx).kind();
        for e in graph.out_edges(nidx) {
            let dst_kind = graph.node(e.to).kind();
            match e.kind {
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
                RelationshipKind::ServiceCall if dst_kind == NodeKind::ExternalService => {
                    if src_kind == NodeKind::Function {
                        mirrors.push((e.to, e.from, RelationshipKind::CalledBy));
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
                RelationshipKind::ExposedBy
                    if src_kind == NodeKind::Endpoint && dst_kind == NodeKind::Function =>
                {
                    mirrors.push((e.from, e.to, RelationshipKind::Triggers));
                    if let Some(&owner_ty) = fn_to_owner_type.get(&e.to) {
                        mirrors.push((e.from, owner_ty, RelationshipKind::ExposedBy));
                    }
                }
                _ => {}
            }
        }
    }

    for (from, to, kind) in mirrors {
        graph.add_edge(from, to, kind, EdgeData::None);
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
        if target.kind() == NodeKind::File && should_persist_node(target, options.profile) {
            defined_in_file_path[from_idx] = target.path.as_deref();
        }
    }

    for nidx in graph.alive_nodes() {
        let node = graph.node(nidx);
        if !should_persist_node(node, options.profile) {
            continue;
        }
        persisted_indices.insert(nidx);
        let is_hydrated = hydrated_nodes.contains(&nidx);
        let is_modified_shared = modified_shared_nodes.contains(&nidx);
        if is_hydrated && !is_modified_shared {
            continue;
        }

        let kind = node.kind();
        let is_shared = matches!(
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
                | NodeKind::Folder
                | NodeKind::ProjectSyntax
                | NodeKind::ProjectSemantic
        );
        if is_shared && kind != NodeKind::Folder {
            affected_resource_ids.insert(node.id.clone());
        }
        if kind == NodeKind::Type && !is_hydrated {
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
            update_properties_only: is_modified_shared,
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

    let max_layer_str = options.max_layer.as_u8().to_string();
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
            options.profile.as_str().to_owned(),
        ),
        (META_MAX_LAYER_KEY.to_owned(), max_layer_str),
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
    })
}
