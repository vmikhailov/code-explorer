//! Phase 6: Drop `AnalysisScratch`, project `ScanProfile`, compact `NodeIdx -> nid`,
//! and persist atomically via `ce_storage::IndexedGraphWriter`.
//!
//! Zero `rusqlite` imports — all SQLite calls remain encapsulated inside `ce-storage`.

use std::path::Path;

use ce_ontology::{CallLiteralRole, GraphNode, NodeData, WorkspaceProps};
use ce_storage::{FileExtendedKeys, FileRegistryEntry, IndexedGraphWriter, IndexedNodeRecord};
use rustc_hash::{FxHashMap, FxHashSet};

use crate::error::IndexResult;
use crate::graph::compact::compact_for_persistence;
use crate::graph::scratch::AnalysisScratch;
use crate::graph::WorkGraph;
use crate::options::{IndexOptions, IndexStats, KeyIndexMode};
use crate::progress::{ProgressPhase, ProgressTracker};
use crate::semantics::SEMANTICS_VERSION;

pub const META_INDEXER_ENGINE_KEY: &str = "indexer_engine";
pub const META_INDEXER_ENGINE_VALUE: &str = "v2";
pub const META_ONTOLOGY_SCHEMA_KEY: &str = "ontology_schema";
pub const META_ONTOLOGY_SCHEMA_VALUE: &str = "canonical-v2";
pub const META_SEMANTICS_VERSION_KEY: &str = "semantics_version";
pub const META_SCAN_PROFILE_KEY: &str = "scan_profile";
pub const META_MAX_LAYER_KEY: &str = "max_layer";
pub const META_KEY_INDEX_MODE_KEY: &str = "key_index_mode";
pub const META_PARSING_OPTIONS_KEY: &str = "parsing_options_json";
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
    let extended_keys = if options.parsing.key_index == KeyIndexMode::Extended {
        collect_extended_file_keys(graph, &scratch)
    } else {
        FxHashMap::default()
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
    let compacted = compact_for_persistence(graph, options.parsing.profile)?;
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

    let max_layer_str = options.parsing.max_layer.as_u8().to_string();
    let parsing_json = options.parsing.to_metadata_json();
    let mut extra_meta: Vec<(&str, &str)> = vec![
        (META_INDEXER_ENGINE_KEY, META_INDEXER_ENGINE_VALUE),
        (META_ONTOLOGY_SCHEMA_KEY, META_ONTOLOGY_SCHEMA_VALUE),
        (META_SEMANTICS_VERSION_KEY, SEMANTICS_VERSION),
        (META_SCAN_PROFILE_KEY, options.parsing.profile.as_str()),
        (META_MAX_LAYER_KEY, max_layer_str.as_str()),
        (META_KEY_INDEX_MODE_KEY, options.parsing.key_index.as_str()),
        (META_PARSING_OPTIONS_KEY, parsing_json.as_str()),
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

    let write_stats = IndexedGraphWriter::write_atomic_with_extended_keys(
        &options.output_db,
        &options.workspace_root,
        &compacted.nodes,
        &compacted.edges,
        file_registry,
        &extra_meta,
        &extended_keys,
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

/// Harvests per-file extended structural keys (`--key-index extended`) from in-memory L3–L5
/// scratch state BEFORE `AnalysisScratch` is dropped:
/// - unresolved call targets (`receiver.callee` + `callee`) from `scratch.unresolved_refs`
/// - `CallLiteral` / `CallArgument` strings (Config, QueryBuilder, Routing, Reflection, Storage, WebAPI)
///
/// Strictly excludes Logging, Assertion, Exception, Formatting, Numeric, and TestIdentifier literals
/// and caps unique tokens per file to prevent index bloat on generated/data files.
pub(crate) fn collect_extended_file_keys(
    graph: &WorkGraph,
    scratch: &AnalysisScratch,
) -> FxHashMap<String, FileExtendedKeys> {
    const MAX_KEYS_PER_CHANNEL: usize = 256;

    #[derive(Default)]
    struct Acc {
        refs: FxHashSet<String>,
        data: FxHashSet<String>,
        io: FxHashSet<String>,
    }

    let mut per_file: FxHashMap<&str, Acc> = FxHashMap::default();
    let resolve_file = |idx: crate::graph::NodeIdx| -> Option<&str> {
        if !graph.is_alive(idx) {
            return None;
        }
        let node = graph.node(idx);
        node.file_path.as_deref().or_else(|| {
            if node.kind() == ce_ontology::NodeKind::File {
                node.path.as_deref()
            } else {
                None
            }
        })
    };

    // 1. Unresolved call targets (`receiver.target_name`, `target_name`).
    for uref in &scratch.unresolved_refs {
        let Some(fp) = resolve_file(uref.source) else {
            continue;
        };
        let acc = per_file.entry(fp).or_default();
        if acc.refs.len() >= MAX_KEYS_PER_CHANNEL {
            continue;
        }
        let target = uref.target_name.trim();
        if target.len() >= 2 && target.len() <= 96 && !target.contains(char::is_whitespace) {
            acc.refs.insert(target.to_owned());
            if let Some(ref recv) = uref.receiver {
                let r = recv.trim();
                if !r.is_empty()
                    && r.len() <= 64
                    && !r.contains(char::is_whitespace)
                    && r.as_bytes().first() != Some(&b'$')
                {
                    let short_r = r.rsplit('.').next().unwrap_or(r);
                    if !short_r.is_empty() && acc.refs.len() < MAX_KEYS_PER_CHANNEL {
                        acc.refs.insert(format!("{short_r}.{target}"));
                    }
                }
            }
        }
    }

    // 2. CallSliceSignal (`CallLiteral` / `CallArgument` captured in-memory by `extract.rs`).
    for cs in &scratch.call_slices {
        let Some(fp) = resolve_file(cs.caller) else {
            continue;
        };
        let acc = per_file.entry(fp).or_default();

        // Always capture call method name + receiver.method for dynamic calls (`queue.add`, `manager.update`).
        let callee = cs.callee_name.trim();
        if acc.refs.len() < MAX_KEYS_PER_CHANNEL
            && callee.len() >= 2
            && callee.len() <= 80
            && !callee.contains(char::is_whitespace)
        {
            acc.refs.insert(callee.to_owned());
            if let Some(ref recv) = cs.receiver {
                let short_r = recv.trim().rsplit('.').next().unwrap_or("").trim();
                if !short_r.is_empty()
                    && short_r.len() <= 48
                    && !short_r.contains(char::is_whitespace)
                    && acc.refs.len() < MAX_KEYS_PER_CHANNEL
                {
                    acc.refs.insert(format!("{short_r}.{callee}"));
                }
            }
        }

        // Capture high-signal literal/identifier arguments while skipping noisy prose/logs/assertions.
        if matches!(
            cs.role,
            CallLiteralRole::Logging
                | CallLiteralRole::Assertion
                | CallLiteralRole::Exception
                | CallLiteralRole::Formatting
                | CallLiteralRole::Numeric
                | CallLiteralRole::TestIdentifier
        ) {
            continue;
        }
        let val = cs
            .resolved_value
            .as_deref()
            .unwrap_or(cs.raw_expr.as_str())
            .trim()
            .trim_matches(|c| c == '"' || c == '\'' || c == '`');
        if val.len() < 2
            || val.len() > 96
            || val.bytes().any(|b| matches!(b, b'\n' | b'\r' | b' '))
        {
            continue;
        }

        match cs.role {
            CallLiteralRole::QueryBuilder | CallLiteralRole::Storage => {
                if acc.data.len() < MAX_KEYS_PER_CHANNEL {
                    acc.data.insert(val.to_owned());
                }
                if acc.refs.len() < MAX_KEYS_PER_CHANNEL {
                    acc.refs.insert(val.to_owned());
                }
            }
            CallLiteralRole::Routing | CallLiteralRole::WebAPI => {
                if acc.io.len() < MAX_KEYS_PER_CHANNEL {
                    if val.as_bytes().first() == Some(&b'/') {
                        acc.io.insert(format!("route:{val}"));
                    }
                    acc.io.insert(val.to_owned());
                }
            }
            CallLiteralRole::Config => {
                if acc.io.len() < MAX_KEYS_PER_CHANNEL {
                    let is_env_var = val.len() >= 3
                        && val
                            .bytes()
                            .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_')
                        && val.bytes().any(|b| b.is_ascii_uppercase());
                    if is_env_var {
                        acc.io.insert(format!("env:{val}"));
                    }
                    acc.io.insert(val.to_owned());
                }
            }
            CallLiteralRole::Reflection
            | CallLiteralRole::Business
            | CallLiteralRole::ParamBinding
            | CallLiteralRole::FormAccess
            | CallLiteralRole::State => {
                if acc.refs.len() < MAX_KEYS_PER_CHANNEL {
                    acc.refs.insert(val.to_owned());
                }
            }
            CallLiteralRole::Logging
            | CallLiteralRole::Assertion
            | CallLiteralRole::Exception
            | CallLiteralRole::Formatting
            | CallLiteralRole::Numeric
            | CallLiteralRole::TestIdentifier => {}
        }
    }

    per_file
        .into_iter()
        .filter(|(_, acc)| !acc.refs.is_empty() || !acc.data.is_empty() || !acc.io.is_empty())
        .map(|(fp, acc)| {
            let mut extra_ref_keys: Vec<String> = acc.refs.into_iter().collect();
            let mut extra_data_keys: Vec<String> = acc.data.into_iter().collect();
            let mut extra_io_keys: Vec<String> = acc.io.into_iter().collect();
            extra_ref_keys.sort();
            extra_data_keys.sort();
            extra_io_keys.sort();
            (
                fp.to_owned(),
                FileExtendedKeys {
                    extra_ref_keys,
                    extra_data_keys,
                    extra_io_keys,
                },
            )
        })
        .collect()
}
