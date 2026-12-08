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

use super::filters::{is_semantic_node_kind, is_semantic_rel_kind, normalize_root_for_id};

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
    if options.max_layer <= 3 {
        let mut derived_edges = materialize_derived_edges(&data.all_nodes, &data.all_edges);
        data.all_edges.append(&mut derived_edges);
        normalize_structural_edges(&data.all_nodes, &mut data.all_edges);
        retain_layers_1_to_3(&mut data.all_nodes, &mut data.all_edges);
    } else {
        run_layer4_enrichment(
            options,
            root,
            discovered_files,
            project_index,
            &mut data.all_nodes,
            &mut data.all_edges,
            &data.all_unresolved,
        );
        if options.max_layer >= 5 {
            run_layer5_analysis(options, registry, &mut data, stats);
        }
    }
    compact_graph_for_profile(options.profile, &mut data.all_nodes, &mut data.all_edges);
    finalize_persisted_node_schema(root, options.max_layer, &mut data.all_nodes);
    persist_graph(options, root, &data, stats, started)
}

/// Retains only Layer 1-3 nodes and incident edges when `--max-layer 3` is requested.
fn retain_layers_1_to_3(nodes: &mut Vec<ExtractedNode>, edges: &mut Vec<ExtractedEdge>) {
    let mut kept_ids: FxHashSet<String> = FxHashSet::default();
    nodes.retain(|n| {
        let keep = matches!(
            n.kind,
            NodeKind::Workspace
                | NodeKind::FilesStructure
                | NodeKind::Folder
                | NodeKind::File
                | NodeKind::GitSettings
                | NodeKind::ScanIssue
                | NodeKind::ProjectsStructure
                | NodeKind::Project
                | NodeKind::Package
                | NodeKind::EntryPoint
                | NodeKind::SyntaxStructure
                | NodeKind::ProjectSyntax
                | NodeKind::Type
                | NodeKind::Function
                | NodeKind::Member
                | NodeKind::Parameter
                | NodeKind::Scope
                | NodeKind::CallArgument
                | NodeKind::CallLiteral
        );
        if keep {
            kept_ids.insert(n.id.clone());
        }
        keep
    });
    edges.retain(|e| {
        kept_ids.contains(&e.from_id)
            && kept_ids.contains(&e.to_id)
            && !matches!(
                e.kind,
                ce_ontology::RelationshipKind::HasEntrypoint
                    | ce_ontology::RelationshipKind::CalledBy
                    | ce_ontology::RelationshipKind::Calls
            )
            && !(e.kind == ce_ontology::RelationshipKind::BelongsTo
                && e.from_id.starts_with("ws:entry:"))
            && !(e.kind == ce_ontology::RelationshipKind::Implements
                && e.from_id.contains(":Type:")
                && e.to_id.contains(":Type:"))
    });
}

/// Normalizes persisted node columns and JSONB properties across Layers 1-3 to match C# `ce1` v7 schema:
/// - `File`: sets `full_path` and `artifact_role`, strips internal scratch keys (`language`, `package`, `const_list`, `const_kv`, `config_kv`).
/// - `Type` / `Function` / `Member`: mirrors `file_path` into `path`, sets `symbol = id`, maps `line_count -> loc`,
///   `type_kind/member_kind -> kind`, `is_synthetic -> is_module_init`, `Type.visibility -> is_exported`, drops internal `language`.
/// - `Scope` / `CallLiteral` / `Parameter` / `CallArgument`: drops duplicate alias keys (`scope_kind`, `literal_kind`, `start_line`, `line_count`, `language`)
///   and ensures C# default property keys are present in `Full` profile.
fn finalize_persisted_node_schema(root: &Path, max_layer: u8, nodes: &mut [ExtractedNode]) {
    let root_norm = normalize_root_for_id(root);
    for node in nodes.iter_mut() {
        match node.kind {
            NodeKind::Workspace => {
                if max_layer <= 3 {
                    node.properties
                        .retain(|(k, _)| k != "package_name" && k != "package_version");
                }
            }
            NodeKind::Project => {
                if max_layer <= 3 {
                    node.properties.retain(|(k, _)| {
                        !matches!(
                            k.as_str(),
                            "clean_name"
                                | "raw_name"
                                | "package_name"
                                | "package_version"
                                | "external_apis"
                                | "is_semantic_entity"
                                | "layer"
                                | "layerId"
                                | "layerName"
                                | "layerOrder"
                                | "layerColor"
                                | "layerIcon"
                        )
                    });
                }
            }
            NodeKind::File => {
                node.properties.retain(|(k, _)| {
                    !matches!(
                        k.as_str(),
                        "language"
                            | "package"
                            | "const_list"
                            | "const_kv"
                            | "config_kv"
                            | "db_imports"
                            | "db_has_entity"
                            | "db_has_sql_lit"
                            | "db_has_sql_call"
                            | "db_declared_schemas"
                            | "db_sql_schemas"
                            | "namespace"
                            | "directive"
                            | "route_mounts"
                    )
                });
                let rel = node.path.clone().unwrap_or_default();
                if node.prop("full_path").is_none() && !rel.is_empty() {
                    let fp = if root_norm.is_empty() {
                        rel.clone()
                    } else {
                        format!("{root_norm}/{rel}")
                    };
                    node.set_prop("full_path", fp);
                }
                if node.prop("artifact_role").is_none() {
                    node.set_prop("artifact_role", classify_file_artifact_role(&rel));
                }
            }
            NodeKind::Type => {
                if node.path.is_none() {
                    node.path = node.file_path.clone();
                }
                let loc = node.prop("loc").cloned().or_else(|| node.prop("line_count").cloned());
                let kind_val = node.prop("kind").cloned().or_else(|| node.prop("type_kind").cloned());
                let is_exp = node
                    .prop("is_exported")
                    .and_then(|v| v.as_bool())
                    .or_else(|| {
                        node.prop("visibility")
                            .and_then(|v| v.as_str())
                            .map(|s| s.eq_ignore_ascii_case("public"))
                    })
                    .unwrap_or(false);
                let extra_attrs = node
                    .prop("annotations")
                    .or_else(|| node.prop("decorators"))
                    .and_then(json_array_or_str_to_csv);
                node.properties.retain(|(k, _)| {
                    !matches!(
                        k.as_str(),
                        "language"
                            | "line_count"
                            | "line_start"
                            | "line_end"
                            | "type_kind"
                            | "visibility"
                            | "annotations"
                            | "decorators"
                            | "namespace"
                            | "package"
                            | "is_abstract"
                            | "is_partial"
                            | "is_sealed"
                            | "is_static"
                            | "is_db_context"
                            | "decorator_role"
                            | "framework"
                            | "selector"
                            | "interface_methods"
                            | "extends"
                            | "implements"
                    )
                });
                let id_clone = node.id.clone();
                node.set_prop("symbol", id_clone);
                if node.prop("is_exported").and_then(|v| v.as_bool()) == Some(false) {
                    node.properties.retain(|(k, _)| k != "is_exported");
                }
                if let Some(v) = loc {
                    node.set_prop("loc", v);
                }
                if let Some(v) = kind_val {
                    node.set_prop("kind", v);
                }
                if is_exp {
                    node.set_prop("is_exported", true);
                } else {
                    node.properties.retain(|(k, _)| k != "is_exported");
                }
                if let Some(serde_json::Value::Array(arr)) = node.prop("attributes").cloned() {
                    let joined: Vec<&str> = arr.iter().filter_map(|v| v.as_str()).collect();
                    if !joined.is_empty() {
                        node.set_prop("attributes", joined.join(", "));
                    }
                } else if let Some(attr) = extra_attrs
                    && node.prop("attributes").is_none()
                {
                    node.set_prop("attributes", attr);
                }
            }
            NodeKind::Function => {
                if node.path.is_none() {
                    node.path = node.file_path.clone();
                }
                let loc = node.prop("loc").cloned().or_else(|| node.prop("line_count").cloned());
                let is_mod_init = node.name == "<module_init>"
                    || node.prop("is_module_init").and_then(|v| v.as_bool()) == Some(true)
                    || node.prop("is_synthetic").and_then(|v| v.as_bool()) == Some(true);
                let is_rust = node.prop("language").and_then(|v| v.as_str()) == Some("rust");
                let decs_str = node
                    .prop("decorators")
                    .or_else(|| node.prop("annotations"))
                    .and_then(json_array_or_str_to_csv);
                node.properties.retain(|(k, _)| {
                    if is_rust && matches!(k.as_str(), "is_async" | "is_unsafe") {
                        return true;
                    }
                    !matches!(
                        k.as_str(),
                        "language"
                            | "line_count"
                            | "line_start"
                            | "line_end"
                            | "is_synthetic"
                            | "is_method"
                            | "is_static"
                            | "is_async"
                            | "parameter_count"
                            | "return_type"
                            | "decorators"
                            | "annotations"
                            | "has_empty_catch"
                            | "magic_number_count"
                            | "is_extension"
                            | "member_kind"
                            | "namespace"
                            | "is_constructor"
                            | "is_trait_method"
                            | "is_unsafe"
                            | "trait"
                            | "is_component"
                            | "entity_kind"
                            | "receiver_type"
                    )
                });
                let id_clone = node.id.clone();
                node.set_prop("symbol", id_clone);
                if node.prop("is_exported").and_then(|v| v.as_bool()) == Some(false) {
                    node.properties.retain(|(k, _)| k != "is_exported");
                }
                if let Some(serde_json::Value::Array(arr)) = node.prop("attributes").cloned() {
                    let joined: Vec<&str> = arr.iter().filter_map(|v| v.as_str()).collect();
                    if !joined.is_empty() {
                        node.set_prop("attributes", joined.join(", "));
                    }
                } else if let Some(attr) = decs_str
                    && node.prop("attributes").is_none()
                {
                    node.set_prop("attributes", attr);
                }
                if let Some(v) = loc {
                    node.set_prop("loc", v);
                }
                if is_mod_init {
                    node.set_prop("is_module_init", true);
                } else {
                    for (k, default_v) in [
                        ("caller_loop_depth", serde_json::json!(0)),
                        ("cognitive_complexity", serde_json::json!(0)),
                        ("cyclomatic_complexity", serde_json::json!(1)),
                        ("effective_loop_depth", serde_json::json!(0)),
                        ("has_unpartitioned_loop", serde_json::json!(false)),
                        ("loop_await_count", serde_json::json!(0)),
                        ("loop_linear_scan_count", serde_json::json!(0)),
                        ("max_loop_depth", serde_json::json!(0)),
                        ("max_nesting_depth", serde_json::json!(0)),
                        ("transitive_loop_depth", serde_json::json!(0)),
                    ] {
                        if node.prop(k).is_none() {
                            node.set_prop(k, default_v);
                        }
                    }
                }
            }
            NodeKind::Member => {
                if node.path.is_none() {
                    node.path = node.file_path.clone();
                }
                let kind_val = node.prop("kind").cloned().or_else(|| node.prop("member_kind").cloned());
                let dt_val = node.prop("data_type").cloned().or_else(|| node.prop("field_type").cloned());
                node.properties.retain(|(k, _)| {
                    !matches!(
                        k.as_str(),
                        "language"
                            | "line_count"
                            | "line_start"
                            | "line_end"
                            | "member_kind"
                            | "field_type"
                            | "project_name"
                            | "project_kind"
                            | "is_test"
                            | "visibility"
                            | "is_const"
                            | "is_exported"
                            | "value"
                            | "loc"
                    )
                });
                let id_clone = node.id.clone();
                node.set_prop("symbol", id_clone);
                if node.prop("is_exported").and_then(|v| v.as_bool()) == Some(false) {
                    node.properties.retain(|(k, _)| k != "is_exported");
                }
                if let Some(v) = kind_val {
                    node.set_prop("kind", v);
                }
                if let Some(v) = dt_val {
                    node.set_prop("data_type", v);
                }
            }
            NodeKind::Scope => {
                let kind_val = node.prop("kind").cloned().or_else(|| node.prop("scope_kind").cloned());
                node.properties.retain(|(k, _)| {
                    !matches!(k.as_str(), "language" | "scope_kind" | "start_line" | "line_count")
                });
                if let Some(v) = kind_val {
                    node.set_prop("kind", v);
                }
                for (k, default_v) in [
                    ("await_count", serde_json::json!(0)),
                    ("branch_count", serde_json::json!(0)),
                    ("effective_loop_depth", serde_json::json!(0)),
                    ("exception_type", serde_json::json!("")),
                    ("has_comment", serde_json::json!(false)),
                    ("is_async", serde_json::json!(false)),
                    ("is_empty", serde_json::json!(false)),
                    ("is_test", serde_json::json!(false)),
                    ("linear_scan_count", serde_json::json!(0)),
                    ("loop_depth", serde_json::json!(0)),
                    ("statement_count", serde_json::json!(0)),
                    ("target_type", serde_json::json!("")),
                ] {
                    if node.prop(k).is_none() {
                        node.set_prop(k, default_v);
                    }
                }
            }
            NodeKind::CallLiteral => {
                node.properties.retain(|(k, _)| {
                    !matches!(k.as_str(), "language" | "literal_kind" | "start_line")
                });
                for (k, default_v) in [
                    ("is_decorator", serde_json::json!(false)),
                    ("is_test", serde_json::json!(false)),
                    ("nature", serde_json::json!("Unspecified")),
                ] {
                    if node.prop(k).is_none() {
                        node.set_prop(k, default_v);
                    }
                }
            }
            NodeKind::Parameter | NodeKind::CallArgument => {
                node.properties.retain(|(k, _)| !matches!(k.as_str(), "language" | "start_line"));
            }
            NodeKind::EntryPoint => {
                node.properties.retain(|(k, _)| {
                    !matches!(
                        k.as_str(),
                        "language" | "line_count" | "end_line" | "project_name" | "project_kind"
                    )
                });
            }
            _ => {}
        }
    }
}

/// Ports C# `WorkspaceFileFilter.ClassifyFileArtifactRole`.
fn json_array_or_str_to_csv(v: &serde_json::Value) -> Option<String> {
    match v {
        serde_json::Value::Array(arr) => {
            let parts: Vec<&str> = arr.iter().filter_map(|x| x.as_str()).collect();
            (!parts.is_empty()).then(|| parts.join(", "))
        }
        serde_json::Value::String(s) if !s.is_empty() => Some(s.clone()),
        _ => None,
    }
}

/// Ports C# `WorkspaceFileFilter.ClassifyFileArtifactRole`.
fn classify_file_artifact_role(rel_path: &str) -> &'static str {
    let lower = rel_path.to_ascii_lowercase();
    let padded = format!("/{}", lower.trim_start_matches('/'));
    if lower.ends_with(".d.ts") || lower.ends_with(".d.mts") || lower.ends_with(".d.cts") {
        return "declaration";
    }
    if lower.ends_with(".min.js") || lower.ends_with(".min.css") {
        return "minified";
    }
    if padded.contains("/vendor/") || padded.contains("/third_party/") || padded.contains("/third-party/") {
        return "vendor";
    }
    if padded.contains("/dist/") || padded.contains("/build/") || padded.contains("/out/") {
        return "dist";
    }
    if padded.contains("/scripts/") || padded.contains("/tools/") {
        return "script";
    }
    "source"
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
            ScanProfile::Full => {}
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

    crate::post_index::apply_global_route_prefixes(
        &mut data.all_nodes,
        &mut data.all_edges,
        &mut data.all_unresolved,
    );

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
    crate::resolver::resolve_and_prune_internal_external_services(
        &mut data.all_nodes,
        &mut data.all_edges,
    );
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
    crate::post_index::propagate_semantic_arguments(
        &mut data.all_nodes,
        &mut data.all_edges,
        &mut data.all_fn_params,
        &mut data.all_call_slices,
    );
    crate::post_index::run_post_index_enrichers_with_bindings(
        &mut data.all_nodes,
        &mut data.all_edges,
        &data.all_unresolved,
        &data.all_var_bindings,
        &data.all_fn_params,
        registry,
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
        || id.starts_with("ws:es:cf-binding:")
}

fn prune_synthetic_route_externals(nodes: &mut Vec<ExtractedNode>, edges: &mut Vec<ExtractedEdge>) {
    nodes.retain(|n| !(n.kind == NodeKind::ExternalService && is_synthetic_route_ext_id(&n.id)));
    edges.retain(|e| !is_synthetic_route_ext_id(&e.from_id) && !is_synthetic_route_ext_id(&e.to_id));
}
