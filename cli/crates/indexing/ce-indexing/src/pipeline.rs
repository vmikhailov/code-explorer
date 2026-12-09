//! Top-level Phase 0 → Phase 6 pipeline orchestrator for `ce-indexing`.

pub mod layer1;
pub mod layer2;
pub mod layer3_4;

use std::time::Instant;

use ce_ontology::OntologyLayer;
use ce_parser_sdk::ParserRegistry;
use ce_storage::{FileRegistryEntry, IndexedGraphWriter, StoredFileRegistry};

use crate::discovery::{discover_workspace, DiscoveryResult};
use crate::error::IndexResult;
use crate::graph::scratch::AnalysisScratch;
use crate::graph::WorkGraph;
use crate::options::{IndexOptions, IndexStats};
use crate::passes::run_layer5_passes;
use crate::persist::{
    persist_graph, META_INDEXER_ENGINE_KEY, META_INDEXER_ENGINE_VALUE, META_MAX_LAYER_KEY,
    META_ONTOLOGY_SCHEMA_KEY, META_ONTOLOGY_SCHEMA_VALUE, META_SCAN_PROFILE_KEY,
    META_SEMANTICS_VERSION_KEY,
};
use crate::semantics::{SemanticsRegistry, SEMANTICS_VERSION};

/// Executes a full indexing run (skipping immediately when zero workspace files changed).
pub fn execute_pipeline(
    options: &IndexOptions,
    parsers: &ParserRegistry,
    semantics: &SemanticsRegistry,
) -> IndexResult<IndexStats> {
    let started = Instant::now();
    let mut stats = IndexStats::default();

    // Load previous lightweight file registry unless `--clear` was requested.
    let prev_registry = if options.clear {
        None
    } else {
        IndexedGraphWriter::load_file_registry(&options.output_db)?
    };

    // Phase 0: Single ignore-aware workspace walk + fast metadata diff.
    let discovery = discover_workspace(options, parsers, prev_registry.as_ref())?;
    stats.files_discovered = discovery.files.len();

    // Zero-change fast path: return immediately without rewriting `graph.db`.
    if let Some(ref reg) = prev_registry
        && can_skip_unchanged_workspace(options, &discovery, reg)
    {
        stats.was_noop_fast_path = true;
        stats.elapsed_ms = started.elapsed().as_millis() as u64;
        options.emit(
            crate::options::log_tags::CE,
            format_args!("Workspace unchanged — skipped rebuild."),
        );
        return Ok(stats);
    }

    let mut graph = WorkGraph::new();
    let mut scratch = AnalysisScratch::default();
    let mut all_registry_entries: Vec<FileRegistryEntry> =
        Vec::with_capacity(discovery.files.len());

    // Phase 1 (Layer 1): Physical filesystem topology.
    options.emit(
        crate::options::log_tags::L1,
        format_args!("Starting physical scan of directory topology..."),
    );
    let l1_t = Instant::now();
    let l1 = layer1::build_layer1_topology(options, &discovery, &mut graph);
    options.emit(
        crate::options::log_tags::L1,
        format_args!(
            "Physical topology scan complete in {}ms. Found {} files, {} folders.",
            l1_t.elapsed().as_millis(),
            discovery.files.len(),
            discovery.folders.len(),
        ),
    );

    // Early stop if `--max-layer 1` — zero higher-layer nodes ever created.
    if options.max_layer >= OntologyLayer::L2 {
        // Phase 2 (Layer 2): Manifest UAST parsing & cross-manifest inheritance resolution.
        options.emit(
            crate::options::log_tags::L2,
            format_args!("Starting project boundary detection and dependency scan..."),
        );
        let l2_t = Instant::now();
        let mut l2 = layer2::run_layer2_projects(
            options,
            &discovery,
            parsers,
            l1.workspace,
            &mut graph,
            &mut stats,
        );
        options.emit(
            crate::options::log_tags::L2,
            format_args!(
                "Project detection scan complete in {}ms. Found {} projects.",
                l2_t.elapsed().as_millis(),
                l2.ownership.projects().len(),
            ),
        );
        all_registry_entries.extend(l2.manifest_registry_entries);

        // Phase 3 (+ Phase 4 when `max_layer >= L4`): Streaming file extraction & snapshot merge.
        if options.max_layer >= OntologyLayer::L3 {
            options.emit(
                crate::options::log_tags::L3,
                format_args!("Starting tree-sitter AST syntactic parsing pass..."),
            );
            if options.max_layer >= OntologyLayer::L4 {
                options.emit(
                    crate::options::log_tags::L4,
                    format_args!("Starting semantic enrichment pass..."),
                );
            }
            let l3_t = Instant::now();
            let file_entries = layer3_4::run_layers_3_and_4(
                options,
                &discovery,
                parsers,
                semantics,
                &mut l2.ownership,
                l1.workspace,
                &mut graph,
                &mut scratch,
                &mut stats,
            );
            options.emit(
                crate::options::log_tags::L3,
                format_args!(
                    "Syntactic parsing pass complete in {}ms. Parsed {} files.",
                    l3_t.elapsed().as_millis(),
                    stats.files_parsed,
                ),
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

        // Phase 5 (Layer 5): Explicit `GraphPass` DAG over indexed `WorkGraph` + `AnalysisScratch`.
        if options.max_layer >= OntologyLayer::L5 {
            stats.unresolved_refs_total = scratch.unresolved_refs.len();
            options.emit(
                crate::options::log_tags::L5,
                format_args!(
                    "Starting Layer 5 (Late Binding, Cross-References & Post-Indexing Analysis)..."
                ),
            );
            options.emit(
                crate::options::log_tags::L5,
                format_args!(
                    "Uploading {} local project dependency relationships...",
                    l2.local_dep_edges
                ),
            );
            options.emit(
                crate::options::log_tags::L5,
                format_args!(
                    "Resolving {} global cross-references...",
                    stats.unresolved_refs_total
                ),
            );
            let l5_t = Instant::now();
            run_layer5_passes(options, parsers, semantics, &mut graph, &mut scratch, &mut stats);
            options.emit(
                crate::options::log_tags::L5,
                format_args!(
                    "Late binding and post-indexing analysis pass complete in {}ms.",
                    l5_t.elapsed().as_millis()
                ),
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
    if all_registry_entries.len() < discovery.files.len() {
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
    let db_t = Instant::now();
    persist_graph(options, &graph, scratch, &all_registry_entries, &mut stats)?;
    options.emit(
        crate::options::log_tags::DB,
        format_args!(
            "Bulk-flushed {} nodes and {} relationships in {}ms.",
            stats.nodes_written,
            stats.edges_written,
            db_t.elapsed().as_millis()
        ),
    );
    stats.elapsed_ms = started.elapsed().as_millis() as u64;
    options.emit(
        crate::options::log_tags::CE,
        format_args!(
            "Indexing process completed successfully in {}ms ({:.2}s)! Total Nodes: {}, Total Relationships: {}.",
            stats.elapsed_ms,
            stats.elapsed_ms as f64 / 1000.0,
            stats.nodes_written,
            stats.edges_written
        ),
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
    let max_layer_s = options.max_layer.as_u8().to_string();
    let meta_matches = meta.get(META_INDEXER_ENGINE_KEY).map(String::as_str)
        == Some(META_INDEXER_ENGINE_VALUE)
        && meta.get(META_ONTOLOGY_SCHEMA_KEY).map(String::as_str)
            == Some(META_ONTOLOGY_SCHEMA_VALUE)
        && meta.get(META_SEMANTICS_VERSION_KEY).map(String::as_str) == Some(SEMANTICS_VERSION)
        && meta.get(META_SCAN_PROFILE_KEY).map(String::as_str) == Some(options.profile.as_str())
        && meta.get(META_MAX_LAYER_KEY).map(String::as_str) == Some(max_layer_s.as_str());
    if !meta_matches {
        return false;
    }
    discovery.files.len() == prev.files.len()
        && discovery.files.iter().all(|f| f.cached_hash.is_some())
}
