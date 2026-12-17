//! Phase 6: Drop `AnalysisScratch`, project `ScanProfile`, compact `NodeIdx -> nid`,
//! and persist atomically via `ce_storage::IndexedGraphWriter`.
//!
//! Zero `rusqlite` imports — all SQLite calls remain encapsulated inside `ce-storage`.

use std::path::Path;

use ce_ontology::{GraphNode, NodeData, WorkspaceProps};
use ce_storage::{FileRegistryEntry, IndexedGraphWriter, IndexedNodeRecord};

use crate::error::IndexResult;
use crate::graph::compact::compact_for_persistence;
use crate::graph::scratch::AnalysisScratch;
use crate::graph::WorkGraph;
use crate::options::{IndexOptions, IndexStats};
use crate::progress::{ProgressPhase, ProgressTracker};
use crate::semantics::SEMANTICS_VERSION;

pub const META_INDEXER_ENGINE_KEY: &str = "indexer_engine";
pub const META_INDEXER_ENGINE_VALUE: &str = "v2";
pub const META_ONTOLOGY_SCHEMA_KEY: &str = "ontology_schema";
pub const META_ONTOLOGY_SCHEMA_VALUE: &str = "canonical-v2";
pub const META_SEMANTICS_VERSION_KEY: &str = "semantics_version";
pub const META_SCAN_PROFILE_KEY: &str = "scan_profile";
pub const META_MAX_LAYER_KEY: &str = "max_layer";
pub const META_CONFIG_FINGERPRINT_KEY: &str = "config_fingerprint";
pub const META_CQRS_WRAPPERS_KEY: &str = "cqrs_wrappers_v1";

/// Consumes (drops) `scratch`, compacts `graph`, writes `graph.db` atomically, and updates `stats`.
pub fn persist_graph(
    options: &IndexOptions,
    graph: &WorkGraph,
    scratch: AnalysisScratch,
    file_registry: &[FileRegistryEntry],
    config_fingerprint: &str,
    stats: &mut IndexStats,
    tracker: &ProgressTracker,
) -> IndexResult<()> {
    let cqrs_wrappers_json = if scratch.resolved_broker_wrappers.is_empty() {
        None
    } else {
        serde_json::to_string(&scratch.resolved_broker_wrappers).ok()
    };
    // Law 2: Explicitly drop all ephemeral inter-pass scratch state before persistence.
    drop(scratch);

    tracker.report_subprogress(
        ProgressPhase::Persist,
        0.02,
        None,
        0,
        0,
        || "Compacting graph nodes and edges...".to_owned(),
    );
    let compacted = compact_for_persistence(graph, options.profile)?;
    stats.nodes_by_kind.clear();
    for node in &compacted.nodes {
        *stats
            .nodes_by_kind
            .entry(node.kind.label().to_owned())
            .or_insert(0) += 1;
    }

    tracker.report_subprogress(
        ProgressPhase::Persist,
        0.08,
        None,
        0,
        compacted.nodes.len(),
        || {
            format!(
                "Writing {} nodes and {} edges to SQLite...",
                compacted.nodes.len(),
                compacted.edges.len()
            )
        },
    );

    let max_layer_str = options.max_layer.as_u8().to_string();
    let mut extra_meta: Vec<(&str, &str)> = vec![
        (META_INDEXER_ENGINE_KEY, META_INDEXER_ENGINE_VALUE),
        (META_ONTOLOGY_SCHEMA_KEY, META_ONTOLOGY_SCHEMA_VALUE),
        (META_SEMANTICS_VERSION_KEY, SEMANTICS_VERSION),
        (META_SCAN_PROFILE_KEY, options.profile.as_str()),
        (META_MAX_LAYER_KEY, max_layer_str.as_str()),
        (META_CONFIG_FINGERPRINT_KEY, config_fingerprint),
    ];
    if let Some(ref wjson) = cqrs_wrappers_json {
        extra_meta.push((META_CQRS_WRAPPERS_KEY, wjson.as_str()));
    }

    let total_nodes = compacted.nodes.len();
    let on_db_progress = |writer_frac: f32, msg: &str, is_milestone: bool| {
        let clamped = writer_frac.clamp(0.0, 1.0);
        let phase_frac = 0.08 + clamped * 0.91;
        let processed = (clamped * total_nodes as f32) as usize;
        if is_milestone {
            tracker.report_milestone(
                ProgressPhase::Persist,
                phase_frac,
                None,
                processed,
                total_nodes,
                msg,
            );
        } else {
            tracker.report_subprogress(
                ProgressPhase::Persist,
                phase_frac,
                None,
                processed,
                total_nodes,
                || msg.to_owned(),
            );
        }
    };

    let write_stats = IndexedGraphWriter::write_atomic_with_progress(
        &options.output_db,
        &options.workspace_root,
        &compacted.nodes,
        &compacted.edges,
        file_registry,
        &extra_meta,
        options.preserve_intents,
        Some(&on_db_progress),
    )?;

    stats.nodes_written = write_stats.nodes_written;
    stats.edges_written = write_stats.edges_written;
    stats.write_nodes_ms = write_stats.nodes_ms;
    stats.write_edges_ms = write_stats.edges_ms;
    stats.write_indices_ms = write_stats.indices_ms;
    Ok(())
}

/// Initializes a minimal v2-compatible `graph.db` containing only the root `Workspace` node.
pub fn init_empty_workspace_db(
    db_path: &Path,
    workspace_root: &Path,
    name: &str,
) -> IndexResult<()> {
    let root_str = workspace_root.to_string_lossy().into_owned();
    let ws = GraphNode {
        id: crate::ids::WORKSPACE_ID.to_owned(),
        name: name.to_owned(),
        path: Some(root_str.clone()),
        file_path: None,
        data: NodeData::Workspace(WorkspaceProps {
            root_path: root_str,
            repository_url: None,
        }),
    };
    let props_json = serde_json::to_string(&ws.data)?;
    let rec = IndexedNodeRecord {
        nid: 1,
        id: &ws.id,
        kind: ws.kind(),
        name: &ws.name,
        path: ws.path.as_deref(),
        file_path: None,
        properties_json: props_json,
    };
    let extra_meta = [
        (META_INDEXER_ENGINE_KEY, META_INDEXER_ENGINE_VALUE),
        (META_ONTOLOGY_SCHEMA_KEY, META_ONTOLOGY_SCHEMA_VALUE),
    ];
    IndexedGraphWriter::write_atomic(db_path, workspace_root, &[rec], &[], &[], &extra_meta, false)?;
    Ok(())
}
