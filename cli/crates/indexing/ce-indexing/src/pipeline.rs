//! Top-level Phase 0 → Phase 6 pipeline orchestrator for `ce-indexing`.

pub mod incremental;
pub mod layer1;
pub mod layer2;
pub mod layer3_4;
mod terraform_tree;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::Instant;

use ce_ontology::{EdgeData, GraphNode, NodeData, NodeKind, OntologyLayer, RelationshipKind};
use ce_parser_sdk::ParserRegistry;
use ce_storage::{FileRegistryEntry, GraphStore, IndexedGraphWriter, StoredFileRegistry};

use crate::discovery::{
    common_workspace_ancestor, discover_workspace_with_progress, resolve_enclosing_workspace_dir,
    DiscoveryResult,
};
use crate::error::IndexResult;
use crate::graph::scratch::AnalysisScratch;
use crate::graph::{NodeIdx, WorkGraph};
use crate::ids::normalize_rel_path;
use crate::options::{IndexOptions, IndexStats, ParsingOptions};
use crate::passes::{
    run_l3_resolution_passes, run_l3_symbol_resolution_only, run_l4_architecture_passes,
};
use crate::persist::{
    persist_graph, META_CONFIG_FINGERPRINT_KEY, META_INDEXER_ENGINE_KEY,
    META_INDEXER_ENGINE_VALUE, META_MAX_LAYER_KEY, META_ONTOLOGY_SCHEMA_KEY,
    META_ONTOLOGY_SCHEMA_VALUE, META_SCAN_PROFILE_KEY, META_SEMANTICS_VERSION_KEY,
};
use crate::progress::{ProgressPhase, ProgressTracker};
use crate::semantics::{SemanticsRegistry, SEMANTICS_VERSION};

/// Executes a full indexing run (skipping immediately when zero workspace files changed).
pub fn execute_pipeline(
    options: &IndexOptions,
    parsers: &ParserRegistry,
    semantics: &SemanticsRegistry,
) -> IndexResult<IndexStats> {
    let started = Instant::now();
    let mut stats = IndexStats::default();
    let mut phases = crate::options::PhaseTimings::default();

    let tracker = ProgressTracker::new(
        options.parsing.max_layer,
        options.progress_detail,
        options.progress_events.clone(),
        options.progress.clone(),
    );
    tracker.begin_phase(ProgressPhase::Discovery, "Scanning workspace directories...");

    // Load previous lightweight file registry unless `--clear` was requested.
    let prev_registry = if options.clear {
        None
    } else {
        IndexedGraphWriter::load_file_registry(&options.output_db)?
    };

    let (effective_opts, prev_root_for_rebase, subtree_rel) =
        resolve_effective_scan_scope(options, prev_registry.as_ref(), parsers);

    // Phase 0: Single ignore-aware workspace walk + fast metadata diff.
    let discovery_t = Instant::now();
    let discovery = discover_workspace_with_progress(
        &effective_opts,
        parsers,
        prev_registry.as_ref(),
        Some(&tracker),
    )?;
    phases.discovery_ms = discovery_t.elapsed().as_millis() as u64;
    stats.files_discovered = discovery.files.len();

    // Zero-change fast path: return immediately without rewriting `graph.db`.
    if effective_opts.subtree_root.is_none()
        && let Some(ref reg) = prev_registry
        && can_skip_unchanged_workspace(&effective_opts, &discovery, reg)
    {
        stats.was_noop_fast_path = true;
        stats.elapsed_ms = started.elapsed().as_millis() as u64;
        if effective_opts.diagnostics.is_enabled() {
            stats.diagnostics = Some(crate::options::ScanDiagnostics {
                phases,
                l5_inputs: None,
            });
        }
        tracker.complete("Workspace unchanged — skipped rebuild.", 0);
        return Ok(stats);
    }

    // In-place Evidence-driven incremental path when only a subset of source files changed.
    if effective_opts.subtree_root.is_none()
        && let Some(ref reg) = prev_registry
        && let incremental::IncrementalOutcome::Completed(inc_stats) =
            incremental::try_incremental_update(
                &effective_opts,
                &discovery,
                reg,
                parsers,
                semantics,
                started,
                phases.discovery_ms,
                &tracker,
            )?
    {
        return Ok(*inc_stats);
    }
    tracker.end_phase(
        ProgressPhase::Discovery,
        format!(
            "Discovered {} files in {} folders.",
            discovery.files.len(),
            discovery.folders.len(),
        ),
        discovery.files.len(),
        discovery.files.len(),
    );

    let mut graph = WorkGraph::new();
    let mut scratch = AnalysisScratch::default();
    let mut all_registry_entries: Vec<FileRegistryEntry> =
        Vec::with_capacity(discovery.files.len());
    let mut hydrated_links: Option<HydratedSubtreeLinks> = None;

    if let (Some(sub_rel), Some(reg)) = (subtree_rel.as_deref(), prev_registry.as_ref()) {
        if let Ok(store) = GraphStore::open_read_only(&effective_opts.output_db) {
            hydrated_links = Some(hydrate_non_subtree_graph(
                &store,
                &effective_opts.workspace_root,
                prev_root_for_rebase.as_deref(),
                sub_rel,
                parsers,
                &mut graph,
            ));
        }
        let rebase_prefix = prev_root_for_rebase
            .as_deref()
            .and_then(|pr| pr.strip_prefix(&effective_opts.workspace_root).ok())
            .map(|p| normalize_rel_path(&p.to_string_lossy()))
            .unwrap_or_default();
        for entry in reg.files.values() {
            let rebased_rel = rebase_rel(&entry.relative_path, &rebase_prefix);
            if !path_in_subtree(&rebased_rel, sub_rel) {
                let mut kept = entry.clone();
                kept.relative_path = rebased_rel;
                kept.project_path = rebase_rel(&entry.project_path, &rebase_prefix);
                all_registry_entries.push(kept);
            }
        }
    }

    // Phase 1 (Layer 1): Physical filesystem topology.
    tracker.begin_phase(
        ProgressPhase::Layer1,
        "Building physical directory topology...",
    );
    let l1_t = Instant::now();
    let l1 = layer1::build_layer1_topology(&effective_opts, &discovery, &mut graph, &tracker);
    phases.layer1_ms = l1_t.elapsed().as_millis() as u64;
    tracker.end_phase(
        ProgressPhase::Layer1,
        format!("Physical topology complete in {}ms.", phases.layer1_ms),
        discovery.files.len(),
        discovery.files.len(),
    );

    // Early stop if `--max-layer 1` — zero higher-layer nodes ever created.
    if effective_opts.parsing.max_layer >= OntologyLayer::L2 {
        // Phase 2 (Layer 2): Manifest UAST parsing & cross-manifest inheritance resolution.
        tracker.begin_phase(
            ProgressPhase::Layer2,
            "Detecting project boundaries and dependencies...",
        );
        let l2_t = Instant::now();
        let mut l2 = layer2::run_layer2_projects(
            &effective_opts,
            &discovery,
            parsers,
            l1.workspace,
            &mut graph,
            &mut stats,
            &tracker,
        );
        all_registry_entries.extend(l2.manifest_registry_entries);
        scratch.unresolved_refs.extend(l2.manifest_unresolved_refs);

        // Emit canonical Layer 2 `Project -[:CONTAINS]-> File` edges for every owned file.
        let total_l2_files = discovery.files.len();
        for (i, df) in discovery.files.iter().enumerate() {
            if let Some(fidx) = graph.get_file(&df.rel_path)
                && graph.is_alive(fidx)
                && let Some((_, proj)) = l2.ownership.owner_of(&df.rel_path)
                && let Some(pidx) = proj.graph_node
            {
                graph.add_edge(
                    pidx,
                    fidx,
                    ce_ontology::RelationshipKind::Contains,
                    ce_ontology::EdgeData::None,
                );
            }
            if total_l2_files > 0 && ((i + 1) & 0x3FF) == 0 {
                let done = i + 1;
                let frac = 0.92 + (done as f32 / total_l2_files as f32) * 0.08;
                tracker.report_subprogress(
                    ProgressPhase::Layer2,
                    frac,
                    None,
                    done,
                    total_l2_files,
                    || format!("Linking files to projects ({done}/{total_l2_files})..."),
                );
            }
        }
        phases.layer2_ms = l2_t.elapsed().as_millis() as u64;
        tracker.end_phase(
            ProgressPhase::Layer2,
            format!(
                "Project detection complete in {}ms ({} projects).",
                phases.layer2_ms,
                l2.ownership.projects().len(),
            ),
            l2.ownership.projects().len(),
            l2.ownership.projects().len(),
        );

        // Phase 3: Streaming AST parsing & snapshot merge.
        if effective_opts.parsing.max_layer >= OntologyLayer::L3 {
            tracker.begin_phase(ProgressPhase::Layer3_4, "Parsing ASTs...");
            let l3_t = Instant::now();
            let file_entries = layer3_4::run_layers_3_and_4(
                &effective_opts,
                &discovery,
                parsers,
                semantics,
                &mut l2.ownership,
                l1.workspace,
                &mut graph,
                &mut scratch,
                &mut stats,
                &tracker,
            );
            phases.layer3_4_ms = l3_t.elapsed().as_millis() as u64;
            let l34_end_msg = if !l2.ownership.projects().is_empty() {
                if stats.unowned_files_parsed > 0 {
                    let proj_files = stats
                        .files_parsed
                        .saturating_sub(stats.unowned_files_parsed);
                    let standalone_word = if stats.unowned_files_parsed == 1 {
                        "file"
                    } else {
                        "files"
                    };
                    format!(
                        "Parsed {} projects ({} files) + {} standalone {} in {}ms.",
                        l2.ownership.projects().len(),
                        proj_files,
                        stats.unowned_files_parsed,
                        standalone_word,
                        phases.layer3_4_ms,
                    )
                } else {
                    format!(
                        "Parsed {} projects ({} files) in {}ms.",
                        l2.ownership.projects().len(),
                        stats.files_parsed,
                        phases.layer3_4_ms,
                    )
                }
            } else {
                format!(
                    "Parsed {} files in {}ms.",
                    stats.files_parsed,
                    phases.layer3_4_ms,
                )
            };
            tracker.end_phase(
                ProgressPhase::Layer3_4,
                l34_end_msg,
                stats.files_parsed,
                stats.files_discovered,
            );
            all_registry_entries.extend(file_entries);
        } else {
            // Still record non-manifest file metadata for fast change detection.
            for df in discovery.files.iter().filter(|f| !f.is_manifest) {
                all_registry_entries.push(FileRegistryEntry {
                    relative_path: df.rel_path.clone(),
                    content_hash: df.cached_hash.clone().unwrap_or_default(),
                    last_modified_utc: df.mtime_utc.clone(),
                    size_bytes: df.size_bytes as i64,
                    project_path: l2
                        .ownership
                        .owner_of(&df.rel_path)
                        .map(|(_, p)| p.rel_dir.clone())
                        .unwrap_or_default(),
                });
            }
        }

        if let Some(links) = hydrated_links {
            attach_hydrated_structural_edges(l1.workspace, &links, &mut graph);
        }

        // Cross-file resolution ([L3]) followed by service/resource & link identification ([L4]).
        if effective_opts.parsing.max_layer >= OntologyLayer::L5 {
            stats.unresolved_refs_total = scratch.unresolved_refs.len();
            tracker.begin_phase(
                ProgressPhase::SymbolResolution,
                format!(
                    "Resolving cross-references ({} refs, {} local project deps)...",
                    stats.unresolved_refs_total, l2.local_dep_edges
                ),
            );
            let resolve_t = Instant::now();
            run_l3_resolution_passes(
                &effective_opts,
                parsers,
                semantics,
                &mut graph,
                &mut scratch,
                &mut stats,
                &tracker,
            );
            let resolve_ms = resolve_t.elapsed().as_millis() as u64;
            tracker.end_phase(
                ProgressPhase::SymbolResolution,
                format!("Cross-reference analysis complete in {resolve_ms}ms."),
                stats.unresolved_refs_resolved,
                stats.unresolved_refs_total,
            );

            tracker.begin_phase(
                ProgressPhase::Layer4,
                "Identifying services, resources, and architectural links...",
            );
            let l4_t = Instant::now();
            let l4_edges = run_l4_architecture_passes(
                &effective_opts,
                parsers,
                semantics,
                &mut graph,
                &mut scratch,
                &mut stats,
                &tracker,
            );
            link_shared_sibling_imported_files(&mut graph);
            let l4_ms = l4_t.elapsed().as_millis() as u64;
            phases.layer5_ms = resolve_ms + l4_ms;
            tracker.end_phase(
                ProgressPhase::Layer4,
                format_l4_architecture_summary(&graph, l4_ms, l4_edges),
                l4_edges,
                l4_edges,
            );
        } else if effective_opts.parsing.max_layer >= OntologyLayer::L3 {
            stats.unresolved_refs_total = scratch.unresolved_refs.len();
            tracker.begin_phase(
                ProgressPhase::SymbolResolution,
                format!(
                    "Resolving cross-references ({} refs, {} local project deps)...",
                    stats.unresolved_refs_total, l2.local_dep_edges
                ),
            );
            let resolve_t = Instant::now();
            run_l3_symbol_resolution_only(
                &effective_opts,
                parsers,
                semantics,
                &mut graph,
                &mut scratch,
                &mut stats,
                &tracker,
            );
            let resolve_ms = resolve_t.elapsed().as_millis() as u64;
            phases.layer5_ms = resolve_ms;
            tracker.end_phase(
                ProgressPhase::SymbolResolution,
                format!("Cross-reference analysis complete in {resolve_ms}ms."),
                stats.unresolved_refs_resolved,
                stats.unresolved_refs_total,
            );
        }
    } else {
        for df in &discovery.files {
            all_registry_entries.push(FileRegistryEntry {
                relative_path: df.rel_path.clone(),
                content_hash: df.cached_hash.clone().unwrap_or_default(),
                last_modified_utc: df.mtime_utc.clone(),
                size_bytes: df.size_bytes as i64,
                project_path: String::new(),
            });
        }
    }

    // Record lightweight metadata for any discovered files pruned during Layer 2 (e.g. `outDir` /
    // `assets.directory`) so `file_registry` stays aligned with Phase 0 discovery for instant
    // no-op checks on subsequent scans.
    {
        let recorded: rustc_hash::FxHashSet<String> = all_registry_entries
            .iter()
            .map(|e| e.relative_path.clone())
            .collect();
        for df in &discovery.files {
            if !recorded.contains(&df.rel_path) {
                all_registry_entries.push(FileRegistryEntry {
                    relative_path: df.rel_path.clone(),
                    content_hash: df.cached_hash.clone().unwrap_or_default(),
                    last_modified_utc: df.mtime_utc.clone(),
                    size_bytes: df.size_bytes as i64,
                    project_path: String::new(),
                });
            }
        }
    }

    // Deduplicate (dual manifest+source files such as `*.tf` or `Application.cfc` run in both
    // Layer 2 and Layer 3) and sort `file_registry` entries deterministically by `relative_path`.
    all_registry_entries.sort_by(|a, b| a.relative_path.cmp(&b.relative_path));
    all_registry_entries.dedup_by(|a, b| a.relative_path == b.relative_path);

    // Phase 6: Drop `AnalysisScratch`, project `ScanProfile`, compact `NodeIdx -> nid`, atomic write.
    tracker.begin_phase(
        ProgressPhase::Persist,
        "Compacting graph and writing SQLite database...",
    );
    let db_t = Instant::now();
    persist_graph(
        &effective_opts,
        &graph,
        scratch,
        &all_registry_entries,
        &discovery.config_fingerprint,
        &mut stats,
        &tracker,
    )?;
    phases.persist_ms = db_t.elapsed().as_millis() as u64;
    tracker.end_phase(
        ProgressPhase::Persist,
        format!("SQLite database ready in {}ms.", phases.persist_ms),
        stats.nodes_written,
        stats.nodes_written,
    );
    stats.elapsed_ms = started.elapsed().as_millis() as u64;
    if effective_opts.diagnostics.is_enabled() {
        let diag = stats
            .diagnostics
            .get_or_insert_with(crate::options::ScanDiagnostics::default);
        diag.phases = phases;
    }
    tracker.complete(
        format!(
            "Indexed {} nodes and {} relationships in {}ms ({}s).",
            stats.nodes_written,
            stats.edges_written,
            stats.elapsed_ms,
            crate::options::format_seconds_2dp(stats.elapsed_ms),
        ),
        stats.nodes_written,
    );
    Ok(stats)
}

fn can_skip_unchanged_workspace(
    options: &IndexOptions,
    discovery: &DiscoveryResult,
    prev: &StoredFileRegistry,
) -> bool {
    if !discovery.deleted_paths.is_empty() {
        return false;
    }
    let meta = &prev.metadata;
    let max_layer_s = options.parsing.max_layer.as_u8().to_string();
    let parsing_matches = ParsingOptions::from_metadata(meta)
        .map(|stored| stored == options.parsing.normalized())
        .unwrap_or(false);
    let meta_matches = meta.get(META_INDEXER_ENGINE_KEY).map(String::as_str)
        == Some(META_INDEXER_ENGINE_VALUE)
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
            == Some(discovery.config_fingerprint.as_str());
    if !meta_matches {
        return false;
    }
    discovery.files.len() == prev.files.len()
        && discovery.files.iter().all(|f| f.cached_hash.is_some())
}

#[derive(Default)]
struct HydratedSubtreeLinks {
    root_folders: Vec<NodeIdx>,
    root_files: Vec<NodeIdx>,
    projects: Vec<NodeIdx>,
    project_syntaxes: Vec<NodeIdx>,
    semantic_children: Vec<NodeIdx>,
    /// Preserved Layer 2 `Project -[:DEPENDS_ON]-> Project` edges crossing the subtree boundary
    /// `(from_project_id, to_project_id, edge_data)` replayed after Phase 2 creates subtree projects.
    cross_proj_deps: Vec<(String, String, EdgeData)>,
}

fn resolve_effective_scan_scope(
    options: &IndexOptions,
    prev: Option<&StoredFileRegistry>,
    parsers: &ParserRegistry,
) -> (IndexOptions, Option<PathBuf>, Option<String>) {
    let mut eff = options.clone();
    if let Some(ref sub) = options.subtree_root {
        let sub_rel = sub
            .strip_prefix(&options.workspace_root)
            .ok()
            .map(|p| normalize_rel_path(&p.to_string_lossy()))
            .filter(|s| !s.is_empty());
        return (eff, None, sub_rel);
    }
    if let Some(reg) = prev
        && let Some(pr_str) = reg.metadata.get("workspace_root")
    {
        let pr = PathBuf::from(pr_str);
        if pr != options.workspace_root {
            if let Ok(rel) = options.workspace_root.strip_prefix(&pr) {
                let rel_s = normalize_rel_path(&rel.to_string_lossy());
                if !rel_s.is_empty() {
                    eff.workspace_root = pr;
                    eff.subtree_root = Some(options.workspace_root.clone());
                    return (eff, None, Some(rel_s));
                }
            } else if let Some(common) = common_workspace_ancestor(&pr, &options.workspace_root)
                && let Ok(rel) = options.workspace_root.strip_prefix(&common)
            {
                let rel_s = normalize_rel_path(&rel.to_string_lossy());
                if !rel_s.is_empty() {
                    eff.workspace_root = common;
                    eff.subtree_root = Some(options.workspace_root.clone());
                    return (eff, Some(pr), Some(rel_s));
                }
            }
        }
    }
    if let Some(enclosing) =
        resolve_enclosing_workspace_dir(&options.workspace_root, parsers, !options.clear)
        && let Ok(rel) = options.workspace_root.strip_prefix(&enclosing)
    {
        let rel_s = normalize_rel_path(&rel.to_string_lossy());
        if !rel_s.is_empty() {
            eff.workspace_root = enclosing;
            eff.subtree_root = Some(options.workspace_root.clone());
            return (eff, None, Some(rel_s));
        }
    }
    (eff, None, None)
}

fn link_shared_sibling_imported_files(graph: &mut WorkGraph) {
    let mut proj_parent: rustc_hash::FxHashMap<NodeIdx, NodeIdx> = rustc_hash::FxHashMap::default();
    let mut file_owners: rustc_hash::FxHashMap<NodeIdx, Vec<NodeIdx>> =
        rustc_hash::FxHashMap::default();
    let mut is_js_proj: rustc_hash::FxHashSet<NodeIdx> = rustc_hash::FxHashSet::default();
    for pidx in graph.nodes_of_kind(NodeKind::Project) {
        let eco_js = matches!(
            graph.data(pidx),
            NodeData::Project(pp) if pp.ecosystem.eq_ignore_ascii_case("js")
        );
        if eco_js {
            is_js_proj.insert(pidx);
        }
        for e in graph.out_edges(pidx) {
            if e.kind != RelationshipKind::Contains || !graph.is_alive(e.to) {
                continue;
            }
            match graph.node(e.to).kind() {
                NodeKind::Project => {
                    proj_parent.insert(e.to, pidx);
                }
                NodeKind::File => {
                    file_owners.entry(e.to).or_default().push(pidx);
                }
                _ => {}
            }
        }
    }
    let mut new_edges: Vec<(NodeIdx, NodeIdx)> = Vec::new();
    for fidx in graph.nodes_of_kind(NodeKind::File) {
        let Some(src_projs) = file_owners.get(&fidx) else {
            continue;
        };
        for e in graph.out_edges(fidx) {
            if e.kind != RelationshipKind::DependsOn
                || !graph.is_alive(e.to)
                || graph.node(e.to).kind() != NodeKind::File
            {
                continue;
            }
            let Some(dst_projs) = file_owners.get(&e.to) else {
                continue;
            };
            for &sp in src_projs {
                if !is_js_proj.contains(&sp) {
                    continue;
                }
                let Some(&par_s) = proj_parent.get(&sp) else {
                    continue;
                };
                for &dp in dst_projs {
                    if dp != sp
                        && is_js_proj.contains(&dp)
                        && proj_parent.get(&dp) == Some(&par_s)
                    {
                        new_edges.push((sp, e.to));
                    }
                }
            }
        }
    }
    for (pidx, fidx) in new_edges {
        graph.add_edge(pidx, fidx, RelationshipKind::Contains, EdgeData::None);
    }
}

#[inline]
fn path_in_subtree(rel: &str, subtree_rel: &str) -> bool {
    if subtree_rel.is_empty() {
        return true;
    }
    rel == subtree_rel
        || rel
            .strip_prefix(subtree_rel)
            .is_some_and(|rest| rest.starts_with('/'))
}

fn rebase_rel(raw: &str, prefix: &str) -> String {
    let norm = normalize_rel_path(raw);
    if prefix.is_empty() {
        return norm;
    }
    if norm.is_empty() {
        return prefix.to_owned();
    }
    format!("{prefix}/{norm}")
}

fn hydrate_non_subtree_graph(
    store: &GraphStore,
    effective_root: &Path,
    prev_root_for_rebase: Option<&Path>,
    subtree_rel: &str,
    parsers: &ParserRegistry,
    graph: &mut WorkGraph,
) -> HydratedSubtreeLinks {
    let mut links = HydratedSubtreeLinks::default();
    let rebase_prefix = prev_root_for_rebase
        .and_then(|pr| pr.strip_prefix(effective_root).ok())
        .map(|p| normalize_rel_path(&p.to_string_lossy()))
        .unwrap_or_default();

    let empty = BTreeMap::new();
    let n_fp = ce_ontology::node_file_path_sql("n");
    let hydrate_sql = format!(
        "SELECT n.nid, n.id, n.kind, coalesce(n.name, ''), coalesce(n.path, ''), coalesce({n_fp}, ''), json(n.properties) FROM nodes n"
    );
    let Ok(nres) = store.execute_sql(&hydrate_sql, &empty) else {
        return links;
    };

    let mut nid_to_idx: rustc_hash::FxHashMap<i64, NodeIdx> =
        rustc_hash::FxHashMap::default();
    let mut structural_nids: rustc_hash::FxHashMap<i64, NodeKind> =
        rustc_hash::FxHashMap::default();
    let mut subtree_proj_ids: rustc_hash::FxHashMap<i64, String> =
        rustc_hash::FxHashMap::default();

    for row in &nres.rows {
        let Some(nid) = row[0].as_i64() else { continue };
        let id = row[1].as_str().unwrap_or("");
        let kind_id = row[2].as_i64().unwrap_or(0) as i32;
        let name = row[3].as_str().unwrap_or("");
        let raw_path = row[4].as_str().unwrap_or("");
        let raw_fp = row[5].as_str().unwrap_or("");
        let props_val = &row[6];

        let Some(kind) = NodeKind::from_id(kind_id) else {
            continue;
        };
        if matches!(
            kind,
            NodeKind::Workspace
                | NodeKind::FilesStructure
                | NodeKind::ProjectsStructure
                | NodeKind::SyntaxStructure
                | NodeKind::SemanticStructure
                | NodeKind::LogicalStructure
        ) {
            structural_nids.insert(nid, kind);
            continue;
        }
        if kind == NodeKind::Cluster {
            continue;
        }

        let is_proj = kind == NodeKind::Project || is_project_role_kind(kind);
        let path_rebased = if raw_path.is_empty() && !is_proj && kind != NodeKind::Folder {
            String::new()
        } else {
            rebase_rel(raw_path, &rebase_prefix)
        };
        let fp_rebased = if raw_fp.is_empty() {
            String::new()
        } else {
            rebase_rel(raw_fp, &rebase_prefix)
        };

        if (!fp_rebased.is_empty() && path_in_subtree(&fp_rebased, subtree_rel))
            || (!path_rebased.is_empty() && path_in_subtree(&path_rebased, subtree_rel))
        {
            if kind == NodeKind::Project && !id.is_empty() {
                subtree_proj_ids.insert(nid, id.to_owned());
            }
            continue;
        }

        let Some(data) = deserialize_node_data(kind, props_val) else {
            continue;
        };
        let mut gnode = GraphNode::new(id, name, data);
        if !path_rebased.is_empty() {
            gnode = gnode.with_path(path_rebased.clone());
        } else if !rebase_prefix.is_empty() && is_proj {
            gnode = gnode.with_path(rebase_prefix.clone());
        }
        if !fp_rebased.is_empty() {
            gnode = gnode.with_file_path(fp_rebased);
        }
        let (idx, _) = graph.add_node_or_get(gnode);
        nid_to_idx.insert(nid, idx);
    }

    let Ok(eres) = store.execute_sql(
        "SELECT from_id, to_id, kind, json(properties) FROM edges",
        &empty,
    ) else {
        return links;
    };

    let mut file_to_proj: rustc_hash::FxHashMap<NodeIdx, NodeIdx> =
        rustc_hash::FxHashMap::default();
    for row in &eres.rows {
        let Some(from_nid) = row[0].as_i64() else { continue };
        let Some(to_nid) = row[1].as_i64() else { continue };
        let kind_id = row[2].as_i64().unwrap_or(0) as i32;
        let props_val = row.get(3);
        let Some(ekind) = RelationshipKind::from_id(kind_id) else {
            continue;
        };
        if ekind == RelationshipKind::TransitivelyCalls {
            continue;
        }
        if let Some(&struct_kind) = structural_nids.get(&from_nid)
            && ekind == RelationshipKind::Contains
            && let Some(&to_idx) = nid_to_idx.get(&to_nid)
        {
            let tk = graph.node(to_idx).kind();
            match struct_kind {
                NodeKind::FilesStructure if tk == NodeKind::Folder => links.root_folders.push(to_idx),
                NodeKind::FilesStructure if tk == NodeKind::File => links.root_files.push(to_idx),
                NodeKind::ProjectsStructure if tk == NodeKind::Project || is_project_role_kind(tk) => {
                    links.projects.push(to_idx)
                }
                NodeKind::SyntaxStructure if tk == NodeKind::ProjectSyntax => links.project_syntaxes.push(to_idx),
                NodeKind::SemanticStructure => links.semantic_children.push(to_idx),
                _ => {}
            }
            continue;
        }
        if let (Some(&from_idx), Some(&to_idx)) = (nid_to_idx.get(&from_nid), nid_to_idx.get(&to_nid)) {
            let fk = graph.node(from_idx).kind();
            if ekind == RelationshipKind::Contains
                && (fk == NodeKind::Project || is_project_role_kind(fk))
                && graph.node(to_idx).kind() == NodeKind::File
            {
                file_to_proj.insert(to_idx, from_idx);
            }
            let edata = props_val
                .map(|v| deserialize_edge_data(ekind, v))
                .unwrap_or(EdgeData::None);
            graph.add_edge(from_idx, to_idx, ekind, edata);
        } else if ekind == RelationshipKind::DependsOn {
            let from_proj_id = subtree_proj_ids.get(&from_nid).cloned().or_else(|| {
                nid_to_idx.get(&from_nid).and_then(|&idx| {
                    (graph.node(idx).kind() == NodeKind::Project)
                        .then(|| graph.node(idx).id.clone())
                })
            });
            let to_proj_id = subtree_proj_ids.get(&to_nid).cloned().or_else(|| {
                nid_to_idx.get(&to_nid).and_then(|&idx| {
                    (graph.node(idx).kind() == NodeKind::Project)
                        .then(|| graph.node(idx).id.clone())
                })
            });
            if let (Some(fid), Some(tid)) = (from_proj_id, to_proj_id) {
                let edata = props_val
                    .map(|v| deserialize_edge_data(ekind, v))
                    .unwrap_or(EdgeData::None);
                links.cross_proj_deps.push((fid, tid, edata));
            }
        }
    }

    for &idx in nid_to_idx.values() {
        let fp_opt = graph.node(idx).file_path.as_deref().map(str::to_owned);
        let fidx = fp_opt.as_deref().and_then(|fp| graph.get_file(fp));
        let pidx = fidx.and_then(|fi| file_to_proj.get(&fi).copied());
        let family = fp_opt
            .as_deref()
            .and_then(|fp| parsers.get_for_path(fp))
            .map(|p| p.runtime_family())
            .unwrap_or(0);
        if fidx.is_some() || pidx.is_some() || family != 0 {
            graph.set_owner(idx, fidx, pidx, family);
        }
    }
    links
}

fn attach_hydrated_structural_edges(
    ws_idx: NodeIdx,
    links: &HydratedSubtreeLinks,
    graph: &mut WorkGraph,
) {
    if let Some(fs_idx) = graph.get_by_id(crate::ids::FILES_STRUCT_ID) {
        for &f in &links.root_folders {
            graph.add_edge(fs_idx, f, RelationshipKind::Contains, EdgeData::None);
        }
        for &f in &links.root_files {
            graph.add_edge(fs_idx, f, RelationshipKind::Contains, EdgeData::None);
        }
    }
    if let Some(ps_struct) = graph.get_by_id(crate::ids::PROJECTS_STRUCT_ID) {
        for &p in &links.projects {
            graph.add_edge(ps_struct, p, RelationshipKind::Contains, EdgeData::None);
            graph.add_edge(p, ws_idx, RelationshipKind::LocatedIn, EdgeData::None);
        }
    }
    if let Some(syn_idx) = graph.get_by_id(crate::ids::SYNTAX_STRUCT_ID) {
        for &ps in &links.project_syntaxes {
            graph.add_edge(syn_idx, ps, RelationshipKind::Contains, EdgeData::None);
        }
    }
    if let Some(sem_idx) = graph.get_by_id(crate::ids::SEMANTIC_STRUCT_ID) {
        for &sc in &links.semantic_children {
            graph.add_edge(sem_idx, sc, RelationshipKind::Contains, EdgeData::None);
        }
    }
    for (fid, tid, edata) in &links.cross_proj_deps {
        if let (Some(from_idx), Some(to_idx)) = (graph.get_by_id(fid), graph.get_by_id(tid)) {
            graph.add_edge(from_idx, to_idx, RelationshipKind::DependsOn, edata.clone());
        }
    }
}

fn is_project_role_kind(kind: NodeKind) -> bool {
    matches!(
        kind,
        NodeKind::Service
            | NodeKind::App
            | NodeKind::Worker
            | NodeKind::CliTool
            | NodeKind::Library
            | NodeKind::SharedLibrary
            | NodeKind::TestSuite
    )
}

fn deserialize_props<T: serde::de::DeserializeOwned>(val: &serde_json::Value) -> Option<T> {
    if let Some(s) = val.as_str() {
        serde_json::from_str::<T>(s).ok()
    } else if val.is_object() {
        serde_json::from_value::<T>(val.clone()).ok()
    } else {
        serde_json::from_str::<T>("{}").ok()
    }
}

pub(crate) fn deserialize_edge_data(kind: RelationshipKind, val: &serde_json::Value) -> EdgeData {
    use ce_ontology::*;
    let is_empty = match val {
        serde_json::Value::Null => true,
        serde_json::Value::String(s) => s.trim().is_empty() || s.trim() == "{}",
        serde_json::Value::Object(m) => m.is_empty(),
        _ => true,
    };
    if is_empty {
        return EdgeData::None;
    }
    match kind {
        RelationshipKind::Calls | RelationshipKind::Instantiates => {
            deserialize_props::<CallEdgeProps>(val)
                .map(EdgeData::Call)
                .unwrap_or(EdgeData::None)
        }
        RelationshipKind::ServiceCall => deserialize_props::<ServiceCallEdgeProps>(val)
            .map(EdgeData::ServiceCall)
            .unwrap_or(EdgeData::None),
        RelationshipKind::UsesDb => deserialize_props::<UsesDbEdgeProps>(val)
            .map(EdgeData::UsesDb)
            .unwrap_or(EdgeData::None),
        RelationshipKind::DependsOn | RelationshipKind::Tests => {
            deserialize_props::<DependencyEdgeProps>(val)
                .map(EdgeData::Dependency)
                .unwrap_or(EdgeData::None)
        }
        RelationshipKind::ReadsFrom
        | RelationshipKind::WritesTo
        | RelationshipKind::QueriesDb
        | RelationshipKind::AccessedBy => deserialize_props::<DataAccessEdgeProps>(val)
            .map(EdgeData::DataAccess)
            .unwrap_or(EdgeData::None),
        RelationshipKind::PassesLiteral => deserialize_props::<LiteralArgEdgeProps>(val)
            .map(EdgeData::LiteralArg)
            .unwrap_or(EdgeData::None),
        _ => {
            if val.get("evidence_ids").is_some() || val.get("evidence_count").is_some() {
                deserialize_props::<RolledUpEvidenceProps>(val)
                    .map(EdgeData::RolledUp)
                    .unwrap_or(EdgeData::None)
            } else if val.get("evidence_kind").is_some()
                || val.get("file_path").is_some()
                || val.get("operation").is_some()
                || val.get("line").is_some()
            {
                deserialize_props::<SymbolEvidenceProps>(val)
                    .map(EdgeData::Semantic)
                    .unwrap_or(EdgeData::None)
            } else {
                EdgeData::None
            }
        }
    }
}

pub(crate) fn deserialize_node_data(kind: NodeKind, val: &serde_json::Value) -> Option<NodeData> {
    use ce_ontology::*;
    match kind {
        NodeKind::Workspace => deserialize_props::<WorkspaceProps>(val).map(NodeData::Workspace),
        NodeKind::FilesStructure => Some(NodeData::FilesStructure),
        NodeKind::ProjectsStructure => Some(NodeData::ProjectsStructure),
        NodeKind::SyntaxStructure => Some(NodeData::SyntaxStructure),
        NodeKind::SemanticStructure => Some(NodeData::SemanticStructure),
        NodeKind::LogicalStructure => Some(NodeData::LogicalStructure),
        NodeKind::Folder => deserialize_props::<FolderProps>(val).map(NodeData::Folder),
        NodeKind::File => deserialize_props::<FileProps>(val).map(NodeData::File),
        NodeKind::GitSettings => deserialize_props::<GitSettingsProps>(val).map(NodeData::GitSettings),
        NodeKind::ScanIssue => deserialize_props::<ScanIssueProps>(val).map(NodeData::ScanIssue),
        NodeKind::Project => deserialize_props::<ProjectProps>(val).map(NodeData::Project),
        NodeKind::Service
        | NodeKind::App
        | NodeKind::Worker
        | NodeKind::CliTool
        | NodeKind::Library
        | NodeKind::SharedLibrary
        | NodeKind::TestSuite => deserialize_props::<ProjectProps>(val)
            .map(|props| NodeData::ProjectRole { role_kind: kind, props }),
        NodeKind::Package => deserialize_props::<PackageProps>(val).map(NodeData::Package),
        NodeKind::ProjectSyntax => deserialize_props::<ProjectSyntaxProps>(val).map(NodeData::ProjectSyntax),
        NodeKind::ProjectSemantic => deserialize_props::<ProjectSyntaxProps>(val).map(NodeData::ProjectSemantic),
        NodeKind::Type => deserialize_props::<TypeProps>(val).map(NodeData::Type),
        NodeKind::Function => deserialize_props::<FunctionProps>(val).map(NodeData::Function),
        NodeKind::Test => deserialize_props::<FunctionProps>(val).map(NodeData::Test),
        NodeKind::Procedure => deserialize_props::<FunctionProps>(val).map(NodeData::Procedure),
        NodeKind::Member => deserialize_props::<MemberProps>(val).map(NodeData::Member),
        NodeKind::Parameter => deserialize_props::<ParameterProps>(val).map(NodeData::Parameter),
        NodeKind::Scope => deserialize_props::<ScopeProps>(val).map(NodeData::Scope),
        NodeKind::CallLiteral => deserialize_props::<CallLiteralProps>(val).map(NodeData::CallLiteral),
        NodeKind::CallArgument => deserialize_props::<CallArgumentProps>(val).map(NodeData::CallArgument),
        NodeKind::Endpoint => deserialize_props::<EndpointProps>(val).map(NodeData::Endpoint),
        NodeKind::EntryPoint => deserialize_props::<EntryPointProps>(val).map(NodeData::EntryPoint),
        NodeKind::Ingress => deserialize_props::<EndpointProps>(val).map(NodeData::Ingress),
        NodeKind::ExternalService => deserialize_props::<ExternalServiceProps>(val).map(NodeData::ExternalService),
        NodeKind::ApiInUse => deserialize_props::<ExternalServiceProps>(val).map(NodeData::ApiInUse),
        NodeKind::Capability => deserialize_props::<ExternalServiceProps>(val).map(NodeData::Capability),
        NodeKind::Database => deserialize_props::<DatabaseProps>(val).map(NodeData::Database),
        NodeKind::Table => deserialize_props::<TableProps>(val).map(NodeData::Table),
        NodeKind::DataSet => deserialize_props::<TableProps>(val).map(NodeData::DataSet),
        NodeKind::Query => deserialize_props::<QueryProps>(val).map(NodeData::Query),
        NodeKind::Topic => deserialize_props::<TopicProps>(val).map(NodeData::Topic),
        NodeKind::Cloud => deserialize_props::<CloudProps>(val).map(NodeData::Cloud),
        NodeKind::CloudService => deserialize_props::<CloudProps>(val).map(NodeData::CloudService),
        NodeKind::CloudResource => deserialize_props::<CloudProps>(val).map(NodeData::CloudResource),
        NodeKind::Container => deserialize_props::<ContainerProps>(val).map(NodeData::Container),
        NodeKind::Pipeline => deserialize_props::<PipelineProps>(val).map(NodeData::Pipeline),
        NodeKind::Document => deserialize_props::<DocumentProps>(val).map(NodeData::Document),
        NodeKind::ContractDeclaration => {
            deserialize_props::<ContractDeclarationProps>(val).map(NodeData::ContractDeclaration)
        }
        NodeKind::Telemetry => deserialize_props::<TelemetryProps>(val).map(NodeData::Telemetry),
        NodeKind::DbSchema => deserialize_props::<DbSchemaProps>(val).map(NodeData::DbSchema),
        NodeKind::Message => deserialize_props::<MessageProps>(val).map(NodeData::Message),
        NodeKind::Cache => deserialize_props::<CacheProps>(val).map(NodeData::Cache),
        NodeKind::Transaction => deserialize_props::<TransactionProps>(val).map(NodeData::Transaction),
        NodeKind::Policy => deserialize_props::<PolicyProps>(val).map(NodeData::Policy),
        NodeKind::Job => deserialize_props::<JobProps>(val).map(NodeData::Job),
        NodeKind::Cluster => deserialize_props::<ClusterProps>(val).map(NodeData::Cluster),
        _ => None,
    }
}

fn format_l4_architecture_summary(
    graph: &WorkGraph,
    elapsed_ms: u64,
    links_added: usize,
) -> String {
    let workloads = graph.nodes_of_kind(NodeKind::Service).count()
        + graph.nodes_of_kind(NodeKind::App).count()
        + graph.nodes_of_kind(NodeKind::Worker).count()
        + graph.nodes_of_kind(NodeKind::CliTool).count();
    let libraries = graph.nodes_of_kind(NodeKind::Library).count();
    let databases = graph.nodes_of_kind(NodeKind::Database).count();
    let endpoints = graph.nodes_of_kind(NodeKind::Endpoint).count();
    let w_lbl = if workloads == 1 { "workload" } else { "workloads" };
    let l_lbl = if libraries == 1 { "library" } else { "libraries" };
    let d_lbl = if databases == 1 { "database" } else { "databases" };
    let e_lbl = if endpoints == 1 { "endpoint" } else { "endpoints" };
    let k_lbl = if links_added == 1 { "link" } else { "links" };
    format!(
        "Identified {workloads} {w_lbl}, {libraries} {l_lbl}, {databases} {d_lbl}, {endpoints} {e_lbl}, {links_added} {k_lbl} in {elapsed_ms}ms."
    )
}
