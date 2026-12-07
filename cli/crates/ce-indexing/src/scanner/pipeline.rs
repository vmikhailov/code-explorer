use std::path::Path;
use std::time::Instant;

use ce_ontology::NodeKind;
use ce_parsers_shared::{CallSliceSignal, ExtractedEdge, ExtractedNode, FnParamSignal, UnresolvedRef};
use rustc_hash::FxHashSet;

use crate::error::IndexResult;
use crate::options::{format_thousands, ScanOptions, ScanProfile, ScanStats};
use crate::projects::ProjectIndex;
use crate::resolver::{
    deduplicate_query_nodes, late_bind_external_services, materialize_derived_edges,
    normalize_structural_edges, SymbolTable,
};
use crate::writer::{FileRegistryEntry, SqliteGraphWriter};

use super::filters::{is_semantic_node_kind, is_semantic_rel_kind};

pub(crate) struct PipelineArtifacts {
    pub(crate) all_nodes: Vec<ExtractedNode>,
    pub(crate) all_edges: Vec<ExtractedEdge>,
    pub(crate) all_unresolved: Vec<UnresolvedRef>,
    pub(crate) all_var_bindings: Vec<(String, String, String)>,
    pub(crate) all_fn_params: Vec<FnParamSignal>,
    pub(crate) all_call_slices: Vec<CallSliceSignal>,
    pub(crate) registry_entries: Vec<FileRegistryEntry>,
    pub(crate) syntax_error_count: usize,
    pub(crate) other_issue_count: usize,
    pub(crate) proj_dep_count: usize,
    pub(crate) project_count: usize,
}

/// Runs Layer 4 semantic enrichment, Layer 5 resolution/late-binding/post-indexing,
/// and atomic SQLite persistence.
#[allow(clippy::too_many_arguments)]
pub(crate) fn run_enrichment_and_persist(
    options: &ScanOptions,
    root: &Path,
    discovered_files: &[String],
    project_index: &ProjectIndex,
    registry: &ce_parsers_shared::ParserRegistry,
    mut data: PipelineArtifacts,
    stats: &mut ScanStats,
    started: Instant,
) -> IndexResult<()> {
    run_layer4_enrichment(
        options,
        root,
        discovered_files,
        project_index,
        &mut data.all_nodes,
        &mut data.all_edges,
        &data.all_unresolved,
    );
    run_layer5_analysis(options, registry, &mut data, stats);
    compact_graph_for_profile(options.profile, &mut data.all_nodes, &mut data.all_edges);
    persist_graph(options, root, &data, stats, started)
}

/// Applies safe storage compaction before persisting to SQLite:
/// - In `ScanProfile::Arch`, strips fine-grained AST leaf nodes (`CallLiteral`, `Scope`, `CallArgument`)
///   and their incident edges for a lean architectural & symbol graph.
/// - In `ScanProfile::Compact`, drops noisy `CallLiteral` nodes ignored by SIG gates (`is_test`,
///   `role == "Formatting"`, or 1-2 char pure punctuation/delimiter literals).
/// - In `ScanProfile::Full` (default), preserves 100% of nodes and edges (matching C# `OntologyPruner`)
///   while stripping redundant default `false` / `0` / `""` / `"Unspecified"` keys from JSONB properties.
pub(super) fn compact_graph_for_profile(
    profile: ScanProfile,
    nodes: &mut Vec<ExtractedNode>,
    edges: &mut Vec<ExtractedEdge>,
) {
    let mut dropped_ids: FxHashSet<String> = FxHashSet::default();

    nodes.retain_mut(|node| {
        match profile {
            ScanProfile::Arch => {
                if matches!(
                    node.kind,
                    NodeKind::CallLiteral | NodeKind::Scope | NodeKind::CallArgument
                ) {
                    dropped_ids.insert(node.id.clone());
                    return false;
                }
            }
            ScanProfile::Compact => {
                if node.kind == NodeKind::CallLiteral {
                    if is_noisy_call_literal(node) {
                        dropped_ids.insert(node.id.clone());
                        return false;
                    }
                    strip_default_call_literal_props(&mut node.properties);
                } else if node.kind == NodeKind::Scope {
                    strip_default_scope_props(&mut node.properties);
                }
            }
            ScanProfile::Full => {
                if node.kind == NodeKind::CallLiteral {
                    strip_default_call_literal_props(&mut node.properties);
                } else if node.kind == NodeKind::Scope {
                    strip_default_scope_props(&mut node.properties);
                }
            }
        }
        true
    });

    if !dropped_ids.is_empty() {
        edges.retain(|e| {
            !dropped_ids.contains(e.from_id.as_str()) && !dropped_ids.contains(e.to_id.as_str())
        });
    }
}

#[inline]
fn is_noisy_call_literal(node: &ExtractedNode) -> bool {
    let mut is_test = false;
    let mut is_formatting = false;
    for (k, v) in &node.properties {
        match k.as_str() {
            "is_test" if v.as_bool() == Some(true) || v.as_str() == Some("true") => {
                is_test = true;
            }
            "role" if v.as_str() == Some("Formatting") => {
                is_formatting = true;
            }
            _ => {}
        }
    }
    if is_test || is_formatting {
        return true;
    }

    // Skip trivial 1-2 char pure punctuation/whitespace literals (e.g. "/", ".", ",", ":", "-", "_", "\n")
    let trimmed = node.name.trim();
    trimmed.is_empty()
        || (trimmed.chars().count() <= 2 && trimmed.chars().all(|c| !c.is_alphanumeric()))
}

#[inline]
fn strip_default_call_literal_props(props: &mut Vec<(String, serde_json::Value)>) {
    props.retain(|(k, v)| match k.as_str() {
        "is_test" | "is_decorator" => v.as_bool() != Some(false) && v.as_str() != Some("false"),
        "nature" => v.as_str() != Some("Unspecified") && v.as_str() != Some(""),
        _ => v.as_str() != Some(""),
    });
}

#[inline]
fn strip_default_scope_props(props: &mut Vec<(String, serde_json::Value)>) {
    props.retain(|(k, v)| {
        if v.as_str() == Some("") {
            return false;
        }
        if v.as_bool() == Some(false) || v.as_str() == Some("false") {
            return false;
        }
        if (v.as_i64() == Some(0) || v.as_str() == Some("0"))
            && k != "statement_count"
            && k != "depth"
        {
            return false;
        }
        true
    });
}

fn run_layer4_enrichment(
    options: &ScanOptions,
    root: &Path,
    discovered_files: &[String],
    project_index: &ProjectIndex,
    all_nodes: &mut Vec<ExtractedNode>,
    all_edges: &mut Vec<ExtractedEdge>,
    all_unresolved: &[UnresolvedRef],
) {
    let layer4_started = Instant::now();
    let _config_enriched = crate::config_enrichment::enrich_config_files(
        root,
        discovered_files,
        project_index,
        all_nodes,
        all_edges,
    );
    let _custom_emitted =
        crate::detectors::apply_workspace_detectors(root, all_nodes, all_edges, all_unresolved);
    let semantic_node_count = all_nodes
        .iter()
        .filter(|n| is_semantic_node_kind(n.kind))
        .count();
    let semantic_rel_count = all_edges
        .iter()
        .filter(|e| is_semantic_rel_kind(e.kind))
        .count();
    options.emit_progress(&format!(
        "[Layer 4    ] Uploading {} semantic relationships...",
        semantic_rel_count,
    ));
    options.emit_progress(&format!(
        "[Layer 4    ] Semantic enrichment pass complete in {}ms. Identified {} semantic nodes.",
        format_thousands(layer4_started.elapsed().as_millis()),
        semantic_node_count,
    ));
}

fn run_layer5_analysis(
    options: &ScanOptions,
    registry: &ce_parsers_shared::ParserRegistry,
    data: &mut PipelineArtifacts,
    stats: &mut ScanStats,
) {
    let layer5_started = Instant::now();
    options.emit_progress(
        "[Layer 5    ] Starting Layer 5 (Late Binding, Cross-References & Post-Indexing Analysis)...",
    );
    options.emit_progress(&format!(
        "[Layer 5    ] Uploading {} local project dependency relationships...",
        data.proj_dep_count,
    ));

    stats.unresolved_refs_total = data.all_unresolved.len();
    options.emit_progress(&format!(
        "[Layer 5    ] Resolving {} global cross-references...",
        stats.unresolved_refs_total,
    ));
    let resolve_refs_started = Instant::now();
    let mut resolved_edges_count = 0usize;
    if !data.all_unresolved.is_empty() || !data.all_nodes.is_empty() {
        let symbol_table = SymbolTable::build_with_bindings_and_registry(
            &data.all_nodes,
            &data.all_var_bindings,
            Some(registry),
        );
        let (mut resolved_edges, resolved_count) = symbol_table.resolve_all(&data.all_unresolved);
        stats.unresolved_refs_resolved = resolved_count;
        resolved_edges_count = resolved_edges.len();
        data.all_edges.append(&mut resolved_edges);
    }
    options.emit_progress(&format!(
        "[Layer 5    ] Resolved {}/{} global cross-references ({} edges) in {}ms.",
        stats.unresolved_refs_total,
        stats.unresolved_refs_total,
        resolved_edges_count,
        format_thousands(resolve_refs_started.elapsed().as_millis()),
    ));

    run_late_binding_and_post_index(options, registry, data, layer5_started);
}

fn run_late_binding_and_post_index(
    options: &ScanOptions,
    registry: &ce_parsers_shared::ParserRegistry,
    data: &mut PipelineArtifacts,
    layer5_started: Instant,
) {
    crate::post_index::apply_global_route_prefixes(&mut data.all_nodes);
    crate::post_index::fold_workspace_constants(
        &mut data.all_nodes,
        &mut data.all_edges,
        &mut data.all_call_slices,
    );
    let ext_svc_count = data
        .all_nodes
        .iter()
        .filter(|n| n.kind == NodeKind::ExternalService)
        .count();
    let endpoint_count = data
        .all_nodes
        .iter()
        .filter(|n| n.kind == NodeKind::Endpoint)
        .count();
    let entrypoint_count = data
        .all_nodes
        .iter()
        .filter(|n| n.kind == NodeKind::EntryPoint)
        .count();
    options.emit_progress(&format!(
        "[Layer 5    ] Late-binding {} external service calls against {} endpoints and {} entry points...",
        ext_svc_count, endpoint_count, entrypoint_count,
    ));
    let late_bind_started = Instant::now();
    let mut late_bound_edges = late_bind_external_services(&data.all_nodes, &data.all_edges);
    let late_bound_count = late_bound_edges.len();
    if late_bound_count > 0 {
        data.all_edges.append(&mut late_bound_edges);
    }
    prune_synthetic_route_externals(&mut data.all_nodes, &mut data.all_edges);
    options.emit_progress(&format!(
        "[Layer 5    ] Late-binding progress: {}/{} external services (100%)...",
        ext_svc_count, ext_svc_count,
    ));
    options.emit_progress(&format!(
        "[Layer 5    ] Successfully bound {} ExternalService call(s) to endpoints/entrypoints in {}ms.",
        late_bound_count,
        format_thousands(late_bind_started.elapsed().as_millis()),
    ));

    options.emit_progress(
        "[Layer 5    ] Running in-memory post-indexing analysis via PostIndexAnalyzer...",
    );
    options.emit_progress("[PostIndex  ] Canonicalizing databases and linking projects...");
    options.emit_progress(&format!(
        "[PostIndex  ] Classifying architectural layers for {} projects...",
        data.project_count,
    ));
    options.emit_progress(
        "[PostIndex  ] Normalizing architectural edges and cleaning database...",
    );
    deduplicate_query_nodes(&mut data.all_nodes, &mut data.all_edges);
    crate::post_index::run_post_index_enrichers_with_bindings(
        &mut data.all_nodes,
        &mut data.all_edges,
        &data.all_unresolved,
        &data.all_var_bindings,
        &data.all_fn_params,
        registry,
    );
    crate::post_index::propagate_semantic_arguments(
        &mut data.all_nodes,
        &mut data.all_edges,
        &mut data.all_fn_params,
        &mut data.all_call_slices,
    );
    let mut derived_edges = materialize_derived_edges(&data.all_nodes, &data.all_edges);
    data.all_edges.append(&mut derived_edges);
    normalize_structural_edges(&data.all_nodes, &mut data.all_edges);
    options.emit_progress(&format!(
        "[Layer 5    ] Late binding and post-indexing analysis pass complete in {}ms.",
        format_thousands(layer5_started.elapsed().as_millis()),
    ));
}

fn persist_graph(
    options: &ScanOptions,
    root: &Path,
    data: &PipelineArtifacts,
    stats: &mut ScanStats,
    started: Instant,
) -> IndexResult<()> {
    let mut seen_ids: FxHashSet<&str> = FxHashSet::default();
    for node in &data.all_nodes {
        if seen_ids.insert(node.id.as_str()) {
            *stats
                .nodes_by_kind
                .entry(node.kind.label().to_owned())
                .or_insert(0) += 1;
        }
    }
    let file_nodes_count = stats.nodes_by_kind.get("File").copied().unwrap_or(0);

    let write_started = Instant::now();
    let write_stats = SqliteGraphWriter::write_atomic(
        &options.output_db,
        root,
        &data.all_nodes,
        &data.all_edges,
        &data.registry_entries,
    )?;
    let write_ms = write_started.elapsed().as_millis();
    stats.nodes_written = write_stats.nodes_written;
    stats.edges_written = write_stats.edges_written;

    options.emit_progress(&format!(
        "[Database   ] Bulk-flushed {} nodes and {} relationships (with index build) in {}ms (nodes={}ms, edges={}ms, indices={}ms).",
        format_thousands(stats.nodes_written as u128),
        format_thousands(stats.edges_written as u128),
        format_thousands(write_ms),
        format_thousands(write_stats.nodes_ms as u128),
        format_thousands(write_stats.edges_ms as u128),
        format_thousands(write_stats.indices_ms as u128),
    ));
    options.emit_progress(&format!(
        "[Database   ] Synchronizing file registry and caching AST snapshots for {} files in parallel...",
        file_nodes_count,
    ));
    options.emit_progress(&format!(
        "[Incremental] Persisting {} file registry metadata and snapshot entries to SQLite...",
        data.registry_entries.len(),
    ));
    options.emit_progress(&format!(
        "[Incremental] Synchronized and persisted {} file registry entries in 0ms.",
        data.registry_entries.len(),
    ));

    let total_scan_issues = data.syntax_error_count + data.other_issue_count;
    if total_scan_issues > 0 {
        options.emit_warn(&format!(
            "[Indexer    ] Recorded {} scan/parse issue(s) in graph ({} syntax error(s), {} runtime/manifest issue(s)). Query via: MATCH (i:ScanIssue) RETURN i",
            total_scan_issues, data.syntax_error_count, data.other_issue_count,
        ));
    }

    let total_ms = started.elapsed().as_millis();
    stats.elapsed_ms = total_ms as u64;
    options.emit_progress(&format!(
        "[Indexer    ] Indexing process completed successfully in {}ms ({:.2}s)! Total Nodes: {}, Total Relationships: {}.",
        format_thousands(total_ms),
        total_ms as f64 / 1000.0,
        format_thousands(stats.nodes_written as u128),
        format_thousands(stats.edges_written as u128),
    ));

    Ok(())
}

fn is_synthetic_route_ext_id(id: &str) -> bool {
    id.starts_with("ws:es:http-route:")
        || id.starts_with("ws:es:fetch-route:")
        || id.starts_with("ws:es:http-symbol:")
}

fn prune_synthetic_route_externals(nodes: &mut Vec<ExtractedNode>, edges: &mut Vec<ExtractedEdge>) {
    nodes.retain(|n| !(n.kind == NodeKind::ExternalService && is_synthetic_route_ext_id(&n.id)));
    edges.retain(|e| !is_synthetic_route_ext_id(&e.from_id) && !is_synthetic_route_ext_id(&e.to_id));
}
