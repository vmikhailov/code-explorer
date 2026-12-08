//! Incremental workspace scan change detection and delta patching.
//!
//! Compares the discovered file set against the persisted `file_registry` in `graph.db` v7
//! using a two-tier check (`size_bytes + mtime` fast path -> SHA-256 fallback) and either:
//! - Returns immediately when 0 files changed (**No-Op fast path**),
//! - Applies a targeted SQLite delta patch when a localized set of source files changed, or
//! - Falls back to a full rescan when config/manifest files changed or `> 30%` of files changed.

use std::path::Path;
use std::time::Instant;

use ce_ontology::RelationshipKind;
use ce_parsers_shared::{
    ExtractedEdge, ExtractedNode, ParseContext, ParserRegistry, UnresolvedRef, ids,
};
use rayon::prelude::*;
use rustc_hash::FxHashSet;

use crate::error::IndexResult;
use crate::options::{format_thousands, ScanOptions, ScanStats};
use crate::projects::{discover_projects, ProjectIndex};
use crate::resolver::{
    deduplicate_query_nodes, materialize_derived_edges, normalize_structural_edges, SymbolTable,
};
use crate::writer::{
    file_mtime_secs, sha256_hex, FileRegistryEntry, SqliteGraphWriter, StoredGraphSummary,
};

use super::{ensure_folder_chain, folder_id_for_rel, normalize_root_for_id};

/// Maximum ratio of changed files before falling back to a full workspace rescan.
const MAX_INCREMENTAL_RATIO: f64 = 0.30;

/// Outcome of comparing the workspace file list against `file_registry`.
pub(super) enum IncrementalDecision {
    /// Zero files added, modified, or deleted — existing `graph.db` is completely up to date.
    UpToDate {
        total_files: usize,
        node_count: usize,
        edge_count: usize,
    },
    /// Localized source changes that can be applied via an incremental delta patch.
    Delta {
        added: Vec<String>,
        modified: Vec<String>,
        deleted: Vec<String>,
        unchanged_count: usize,
    },
    /// Structural/config/massive changes requiring a full rescan.
    FullRescan(String),
}

enum FileChangeKind {
    Unchanged,
    Added(String),
    Modified(String),
}

/// Classifies workspace files against `stored.file_registry` in parallel.
pub(super) fn classify_incremental_changes(
    root: &Path,
    parseable_files: &[&String],
    config_files: &[&String],
    stored: &StoredGraphSummary,
) -> IncrementalDecision {
    let config_set: FxHashSet<&str> = config_files.iter().map(|s| s.as_str()).collect();
    let mut all_current: Vec<&String> =
        Vec::with_capacity(parseable_files.len() + config_files.len());
    all_current.extend_from_slice(parseable_files);
    all_current.extend_from_slice(config_files);

    let current_set: FxHashSet<&str> = all_current.iter().map(|s| s.as_str()).collect();

    let changes: Vec<FileChangeKind> = all_current
        .par_iter()
        .map(|rel_path| {
            let abs = root.join(rel_path.as_str());
            let Ok(meta) = std::fs::metadata(&abs) else {
                return FileChangeKind::Unchanged;
            };
            let size_bytes = meta.len() as i64;
            let mtime = file_mtime_secs(&abs);

            let Some(prev) = stored.file_registry.get(rel_path.as_str()) else {
                return FileChangeKind::Added((*rel_path).clone());
            };

            // Fast path: identical size + mtime means content is unchanged without reading the file.
            if prev.size_bytes == size_bytes
                && !prev.last_modified_utc.is_empty()
                && prev.last_modified_utc == mtime
            {
                return FileChangeKind::Unchanged;
            }

            // Slow path: mtime or size differed — verify SHA-256 hash.
            let Ok(bytes) = std::fs::read(&abs) else {
                return FileChangeKind::Unchanged;
            };
            if sha256_hex(&bytes) == prev.content_hash {
                FileChangeKind::Unchanged
            } else {
                FileChangeKind::Modified((*rel_path).clone())
            }
        })
        .collect();

    let mut added = Vec::new();
    let mut modified = Vec::new();
    let mut unchanged_count = 0usize;
    for ch in changes {
        match ch {
            FileChangeKind::Unchanged => unchanged_count += 1,
            FileChangeKind::Added(p) => added.push(p),
            FileChangeKind::Modified(p) => modified.push(p),
        }
    }

    let deleted: Vec<String> = stored
        .file_registry
        .keys()
        .filter(|k| !current_set.contains(k.as_str()))
        .cloned()
        .collect();

    if added.is_empty() && modified.is_empty() && deleted.is_empty() {
        return IncrementalDecision::UpToDate {
            total_files: all_current.len(),
            node_count: stored.node_count,
            edge_count: stored.edge_count,
        };
    }

    // Fall back to full rescan if any config/environment file changed (affects Layer 4 global enrichment).
    if added.iter().any(|p| config_set.contains(p.as_str()))
        || modified.iter().any(|p| config_set.contains(p.as_str()))
        || deleted
            .iter()
            .any(|p| super::filters::is_supported_config_file(p))
    {
        return IncrementalDecision::FullRescan(
            "Configuration or environment file changed.".to_owned(),
        );
    }

    let total_changed = added.len() + modified.len() + deleted.len();
    let baseline = all_current.len().max(1);
    if total_changed > 25 && (total_changed as f64 / baseline as f64) > MAX_INCREMENTAL_RATIO {
        return IncrementalDecision::FullRescan(format!(
            "{total_changed}/{baseline} files changed (>30% threshold)."
        ));
    }

    IncrementalDecision::Delta {
        added,
        modified,
        deleted,
        unchanged_count,
    }
}

/// Parses only `added ∪ modified` files, resolves their cross-file references against unchanged
/// symbol stubs in `graph.db`, and applies an atomic incremental SQLite patch.
#[allow(clippy::too_many_arguments)]
pub(super) fn run_incremental_delta_scan(
    registry: &ParserRegistry,
    options: &ScanOptions,
    discovered_files: &[String],
    added: Vec<String>,
    modified: Vec<String>,
    deleted: Vec<String>,
    unchanged_count: usize,
    started: Instant,
) -> IndexResult<ScanStats> {
    let root = &options.workspace_root;
    let ws_id = ids::workspace_id();

    options.emit_progress(&format!(
        "[Incremental:Decision] Incremental scan triggered: {} added, {} modified, {} deleted ({} unchanged).",
        added.len(),
        modified.len(),
        deleted.len(),
        unchanged_count,
    ));

    let proj_discovery = discover_projects(root, discovered_files);
    let projects_discovered = proj_discovery.projects.len();
    let project_index = ProjectIndex::with_packages(
        proj_discovery.projects,
        proj_discovery.packages_by_project,
    );

    let mut to_parse: Vec<String> = Vec::with_capacity(added.len() + modified.len());
    to_parse.extend(added.iter().cloned());
    to_parse.extend(modified.iter().cloned());

    let mut removed_files: Vec<String> = Vec::with_capacity(modified.len() + deleted.len());
    removed_files.extend(modified.iter().cloned());
    removed_files.extend(deleted.iter().cloned());

    let parse_started = Instant::now();
    let parsed_results: Vec<_> = to_parse
        .par_iter()
        .filter_map(|rel_path| {
            let parser = registry.get_for_path(rel_path)?;
            let abs = root.join(rel_path);
            let meta = std::fs::metadata(&abs).ok()?;
            if meta.len() > options.max_file_size_bytes {
                return None;
            }
            let raw_bytes = std::fs::read(&abs).ok()?;
            let source = String::from_utf8(raw_bytes).ok()?;
            let owner = project_index.find_owner(rel_path);
            let mut ctx = ParseContext::new(rel_path, &source);
            if let Some(p) = owner {
                ctx = ctx
                    .with_project(&p.id, &p.name)
                    .with_test_project(p.role == ce_ontology::NodeKind::TestSuite)
                    .with_project_packages(project_index.packages_for(&p.id));
            }
            let content_hash = sha256_hex(source.as_bytes());
            let last_modified_utc = file_mtime_secs(&abs);
            let size_bytes = source.len() as i64;
            let project_path = owner.map(|p| p.rel_dir.clone()).unwrap_or_default();

            let mut parsed = parser.parse(&ctx).ok()?;
            if !parser.is_uast_native()
                && let Some((arena, uast_root)) = parser.parse_to_uast(&ctx)
            {
                ce_parsers_shared::enrich_parsed_file_with_uast(
                    &arena,
                    uast_root,
                    &ctx,
                    parser.as_ref(),
                    &mut parsed,
                );
            }
            if let Some(p) = owner {
                let p_kind = p.role.label();
                for node in &mut parsed.nodes {
                    if node.prop("project_name").is_none() {
                        node.set_prop("project_name", p.name.as_str());
                    }
                    if node.prop("project_kind").is_none() {
                        node.set_prop("project_kind", p_kind);
                    }
                }
            }
            Some((
                rel_path.to_owned(),
                owner.map(|p| p.id.clone()),
                parsed,
                FileRegistryEntry {
                    relative_path: rel_path.to_owned(),
                    content_hash,
                    last_modified_utc,
                    size_bytes,
                    project_path,
                },
            ))
        })
        .collect();

    let mut delta_nodes: Vec<ExtractedNode> = Vec::new();
    let mut delta_edges: Vec<ExtractedEdge> = Vec::new();
    let mut delta_unresolved: Vec<UnresolvedRef> = Vec::new();
    let mut delta_var_bindings: Vec<(String, String, String)> = Vec::new();
    let mut delta_registry: Vec<FileRegistryEntry> = Vec::with_capacity(parsed_results.len());
    let mut seen_folders: FxHashSet<String> = FxHashSet::default();
    let files_parsed = parsed_results.len();

    let root_norm = normalize_root_for_id(root);
    for (rel_path, owner_proj_id, mut parsed, reg_entry) in parsed_results {
        let fid = ids::file_id(&rel_path);
        if let Some(idx) = rel_path.rfind('/') {
            let dir = &rel_path[..idx];
            if !dir.is_empty() {
                ensure_folder_chain(
                    &root_norm,
                    dir,
                    &mut seen_folders,
                    &mut delta_nodes,
                    &mut delta_edges,
                );
                delta_edges.push(ExtractedEdge::new(
                    folder_id_for_rel(&root_norm, dir),
                    &fid,
                    RelationshipKind::Contains,
                ));
            } else {
                delta_edges.push(ExtractedEdge::new(
                    format!("{ws_id}:fs"),
                    &fid,
                    RelationshipKind::Contains,
                ));
            }
        } else {
            delta_edges.push(ExtractedEdge::new(
                format!("{ws_id}:fs"),
                &fid,
                RelationshipKind::Contains,
            ));
        }
        if let Some(proj_id) = owner_proj_id.as_deref() {
            delta_edges.push(ExtractedEdge::new(
                proj_id,
                &fid,
                RelationshipKind::Contains,
            ));
        }
        delta_nodes.append(&mut parsed.nodes);
        delta_edges.append(&mut parsed.edges);
        delta_unresolved.append(&mut parsed.unresolved_refs);
        for (var_name, raw_ty) in parsed.var_bindings.drain(..) {
            delta_var_bindings.push((rel_path.clone(), var_name, raw_ty));
        }
        if options.write_file_registry {
            delta_registry.push(reg_entry);
        }
    }

    options.emit_progress(&format!(
        "[Incremental] Parsed {} changed file(s) in {}ms.",
        files_parsed,
        format_thousands(parse_started.elapsed().as_millis()),
    ));

    // Resolve cross-file UnresolvedRefs from delta files against unchanged DB symbols + delta nodes.
    let unresolved_total = delta_unresolved.len();
    let mut unresolved_resolved = 0usize;
    if !delta_unresolved.is_empty() {
        let excluded: FxHashSet<String> = removed_files.iter().cloned().collect();
        let stubs = SqliteGraphWriter::load_symbol_stubs(&options.output_db, &excluded)?;
        let mut resolution_nodes: Vec<ExtractedNode> =
            Vec::with_capacity(stubs.len() + delta_nodes.len());
        for s in stubs {
            let mut n = ExtractedNode::new(s.id, s.kind, s.name);
            if let Some(p) = s.path {
                n = n.with_path(p);
            }
            if let Some(fp) = s.file_path {
                n = n.with_file_path(fp);
            }
            resolution_nodes.push(n);
        }
        resolution_nodes.extend(delta_nodes.iter().cloned());
        let sym_table = SymbolTable::build_with_bindings_and_registry(
            &resolution_nodes,
            &delta_var_bindings,
            Some(registry),
        );
        let (mut resolved_edges, resolved_count) = sym_table.resolve_all(&delta_unresolved);
        unresolved_resolved = resolved_count;
        delta_edges.append(&mut resolved_edges);
    }

    deduplicate_query_nodes(&mut delta_nodes, &mut delta_edges);
    let mut derived = materialize_derived_edges(&delta_nodes, &delta_edges);
    delta_edges.append(&mut derived);
    normalize_structural_edges(&delta_nodes, &mut delta_edges);
    super::pipeline::compact_graph_for_profile(options.profile, &mut delta_nodes, &mut delta_edges);

    let write_started = Instant::now();
    let write_stats = SqliteGraphWriter::apply_incremental_patch(
        &options.output_db,
        &removed_files,
        &delta_nodes,
        &delta_edges,
        &delta_registry,
    )?;

    options.emit_progress(&format!(
        "[Incremental] Patched graph.db in {}ms ({} removed, {} upserted; total {} nodes, {} edges).",
        format_thousands(write_started.elapsed().as_millis()),
        removed_files.len(),
        files_parsed,
        format_thousands(write_stats.nodes_written as u128),
        format_thousands(write_stats.edges_written as u128),
    ));

    Ok(ScanStats {
        files_discovered: discovered_files.len(),
        files_parsed,
        projects_discovered,
        nodes_written: write_stats.nodes_written,
        edges_written: write_stats.edges_written,
        unresolved_refs_total: unresolved_total,
        unresolved_refs_resolved: unresolved_resolved,
        elapsed_ms: started.elapsed().as_millis() as u64,
        warnings: proj_discovery.warnings,
        ..ScanStats::default()
    })
}
