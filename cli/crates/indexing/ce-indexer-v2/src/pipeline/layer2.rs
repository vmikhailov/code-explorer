//! Phase 2 (Layer 2): Parallel manifest UAST parsing, `ManifestSnapshot` cache reuse,
//! and cross-manifest inheritance resolution into `WorkGraph`.

use ce_ontology::{EdgeData, GraphNode, IssueSeverity, NodeData, RelationshipKind, ScanIssueProps};
use ce_parser_sdk::{ParseContext, ParserRegistry};
use ce_storage::{SnapshotRegistryEntry, StoredSnapshotCache};
use rayon::prelude::*;

use crate::discovery::{read_file_and_hash, DiscoveredFile, DiscoveryResult};
use crate::graph::{NodeIdx, WorkGraph};
use crate::ids;
use crate::options::{IndexOptions, IndexStats};
use crate::ownership::OwnershipIndex;
use crate::project_resolver::{
    extract_manifest_snapshot, resolve_projects_into_graph, ManifestExtractInput,
};
use crate::semantics::SEMANTICS_VERSION;
use crate::snapshot::{ManifestSnapshot, StoredSnapshot, SNAPSHOT_FORMAT_VERSION};

/// Output of Phase 2 manifest ingestion & Layer 2 resolution.
pub struct Layer2Output {
    pub ownership: OwnershipIndex,
    pub manifest_registry_entries: Vec<SnapshotRegistryEntry>,
    pub local_dep_edges: usize,
}

enum ManifestWorkResult {
    Cached {
        snapshot: ManifestSnapshot,
        entry: SnapshotRegistryEntry,
    },
    Parsed {
        snapshot: ManifestSnapshot,
        entry: SnapshotRegistryEntry,
    },
    Issue {
        rel_path: String,
        message: String,
    },
}

/// Parses dirty manifests in parallel via `ProjectParser::parse_manifest_to_uast`, hydrates
/// unchanged manifests from `cache`, and runs deterministic Layer 2 resolution.
pub fn run_layer2_projects(
    options: &IndexOptions,
    discovery: &DiscoveryResult,
    parsers: &ParserRegistry,
    cache: Option<&StoredSnapshotCache>,
    ws_idx: NodeIdx,
    graph: &mut WorkGraph,
    stats: &mut IndexStats,
) -> Layer2Output {
    let manifests: Vec<&DiscoveredFile> = discovery
        .files
        .iter()
        .filter(|f| f.is_manifest && !f.is_oversized)
        .collect();

    let results: Vec<ManifestWorkResult> = manifests
        .par_iter()
        .filter_map(|df| process_one_manifest(options, df, parsers, cache))
        .collect();

    let mut snapshots: Vec<ManifestSnapshot> = Vec::with_capacity(results.len());
    let mut entries: Vec<SnapshotRegistryEntry> = Vec::with_capacity(results.len());
    let mut issue_seq: u32 = 0;

    for res in results {
        match res {
            ManifestWorkResult::Cached { snapshot, entry } => {
                stats.manifests_cached += 1;
                snapshots.push(snapshot);
                entries.push(entry);
            }
            ManifestWorkResult::Parsed { snapshot, entry } => {
                stats.manifests_parsed += 1;
                snapshots.push(snapshot);
                entries.push(entry);
            }
            ManifestWorkResult::Issue { rel_path, message } => {
                issue_seq += 1;
                let (issue_idx, _) = graph.add_node_or_get(
                    GraphNode::new(
                        ids::scan_issue_id(&rel_path, "manifest_parse_error", issue_seq),
                        format!("Manifest parse error: {rel_path}"),
                        NodeData::ScanIssue(ScanIssueProps {
                            severity: IssueSeverity::Warning,
                            code: "manifest_parse_error".to_owned(),
                            message,
                            line: None,
                        }),
                    )
                    .with_file_path(rel_path.clone()),
                );
                if let Some(fidx) = graph.get_file(&rel_path) {
                    graph.add_edge(fidx, issue_idx, RelationshipKind::Contains, EdgeData::None);
                }
            }
        }
    }

    // Sort strictly by `rel_path` so Rayon thread scheduling never changes `WorkGraph` order.
    snapshots.sort_by(|a, b| a.rel_path.cmp(&b.rel_path));
    entries.sort_by(|a, b| a.relative_path.cmp(&b.relative_path));

    let (projects_struct_idx, _) = graph.add_node_or_get(GraphNode::new(
        ids::PROJECTS_STRUCT_ID,
        "Projects",
        NodeData::ProjectsStructure,
    ));
    graph.add_edge(
        ws_idx,
        projects_struct_idx,
        RelationshipKind::Contains,
        EdgeData::None,
    );

    let (ownership, local_dep_edges) = resolve_projects_into_graph(
        &snapshots,
        graph,
        projects_struct_idx,
        ws_idx,
        SEMANTICS_VERSION,
    );
    stats.projects_discovered = ownership.projects().len();

    Layer2Output {
        ownership,
        manifest_registry_entries: entries,
        local_dep_edges,
    }
}

fn process_one_manifest(
    options: &IndexOptions,
    df: &DiscoveredFile,
    parsers: &ParserRegistry,
    cache: Option<&StoredSnapshotCache>,
) -> Option<ManifestWorkResult> {
    let pp = parsers.match_manifest_parser(&df.rel_path)?;
    let parser_id = pp.id();

    // Fast path: metadata `(size, mtime)` matched cache row.
    if let Some(ref cached_hash) = df.cached_hash
        && let Some(row) = cache.and_then(|c| c.files.get(&df.rel_path))
        && let Some(snap) = try_load_manifest_snapshot(row, parser_id.as_str(), cached_hash)
    {
        return Some(ManifestWorkResult::Cached {
            snapshot: snap,
            entry: row.clone(),
        });
    }

    // Read single file once and check content hash against cache (handles `touch`/git checkout).
    let (source, content_hash) = match read_file_and_hash(&options.workspace_root, &df.rel_path) {
        Ok(pair) => pair,
        Err(err) => {
            return Some(ManifestWorkResult::Issue {
                rel_path: df.rel_path.clone(),
                message: err.to_string(),
            });
        }
    };

    if let Some(row) = cache.and_then(|c| c.files.get(&df.rel_path))
        && let Some(snap) = try_load_manifest_snapshot(row, parser_id.as_str(), &content_hash)
    {
        let mut updated_row = row.clone();
        updated_row.last_modified_utc = df.mtime_utc.clone();
        updated_row.size_bytes = df.size_bytes as i64;
        return Some(ManifestWorkResult::Cached {
            snapshot: snap,
            entry: updated_row,
        });
    }

    let ctx = ParseContext::new(&df.rel_path, &source).with_registry(parsers);
    match pp.parse_manifest_to_uast(&ctx) {
        Ok((arena, root)) => {
            let snap = extract_manifest_snapshot(
                &arena,
                root,
                ManifestExtractInput {
                    source: &source,
                    parser_id,
                    rel_path: &df.rel_path,
                    rel_dir: &df.rel_dir,
                    content_hash: content_hash.clone(),
                    default_ecosystem: pp.ecosystem(),
                    is_aggregator_file: pp.is_aggregator_manifest(&df.file_name),
                },
            );
            drop(arena);
            let snapshot_json = if options.cache_snapshots {
                serde_json::to_string(&StoredSnapshot::Manifest(Box::new(snap.clone()))).ok()
            } else {
                None
            };
            let entry = SnapshotRegistryEntry {
                relative_path: df.rel_path.clone(),
                content_hash,
                last_modified_utc: df.mtime_utc.clone(),
                size_bytes: df.size_bytes as i64,
                project_path: df.rel_dir.clone(),
                snapshot_json,
            };
            Some(ManifestWorkResult::Parsed {
                snapshot: snap,
                entry,
            })
        }
        Err(err) => Some(ManifestWorkResult::Issue {
            rel_path: df.rel_path.clone(),
            message: err.to_string(),
        }),
    }
}

fn try_load_manifest_snapshot(
    row: &SnapshotRegistryEntry,
    expected_parser_id: &str,
    expected_hash: &str,
) -> Option<ManifestSnapshot> {
    if row.content_hash != expected_hash {
        return None;
    }
    let raw = row.snapshot_json.as_deref()?;
    let StoredSnapshot::Manifest(snap) = serde_json::from_str::<StoredSnapshot>(raw).ok()? else {
        return None;
    };
    if snap.format_version != SNAPSHOT_FORMAT_VERSION || snap.parser_id != expected_parser_id {
        return None;
    }
    Some(*snap)
}
