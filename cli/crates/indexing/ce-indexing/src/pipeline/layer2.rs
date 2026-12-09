//! Phase 2 (Layer 2): Parallel manifest UAST parsing, `ManifestSnapshot` cache reuse,
//! and cross-manifest inheritance resolution into `WorkGraph`.

use ce_ontology::{
    EdgeData, GraphNode, IssueSeverity, NodeData, NodeKind, OntologyLayer, RelationshipKind,
    ScanIssueProps,
};
use ce_parser_sdk::{ParseContext, ParserRegistry};
use ce_storage::{SnapshotRegistryEntry, StoredSnapshotCache};
use ce_uast::{NodePayload, NodeRange, ProjectRoleHint, TextSpan, UastArena};
use rayon::prelude::*;
use rustc_hash::FxHashMap;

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

    // Prune Layer 1 files & empty folders declared as `FileEntryKind::Excluded` / `outDir`
    // in parsed project manifests (e.g. Wrangler `site.bucket: "./_dist"`, `tsconfig.json` `outDir`).
    prune_manifest_excluded_files(&snapshots, graph);

    if options.max_layer >= OntologyLayer::L4 {
        apply_manifest_config_semantics(&snapshots, &ownership, graph);
    }

    Layer2Output {
        ownership,
        manifest_registry_entries: entries,
        local_dep_edges,
    }
}

fn prune_manifest_excluded_files(snapshots: &[ManifestSnapshot], graph: &mut WorkGraph) {
    let mut excluded_prefixes: Vec<String> = Vec::new();
    for snap in snapshots {
        for decl in &snap.declarations {
            for raw in &decl.excluded_paths {
                let norm = raw
                    .replace('\\', "/")
                    .trim()
                    .trim_start_matches("./")
                    .trim_matches('/')
                    .to_owned();
                if norm.is_empty() || norm == "." || norm.starts_with("..") {
                    continue;
                }
                let full = if snap.rel_dir.is_empty() {
                    norm
                } else {
                    format!("{}/{}", snap.rel_dir.trim_matches('/'), norm)
                };
                if !excluded_prefixes.contains(&full) {
                    excluded_prefixes.push(full);
                }
            }
        }
    }
    if excluded_prefixes.is_empty() {
        return;
    }

    let file_indices = graph.collect_kind(NodeKind::File);
    let mut any_pruned = false;
    for fidx in file_indices {
        let Some(path) = graph.node(fidx).path.as_deref() else {
            continue;
        };
        let is_excluded = excluded_prefixes.iter().any(|pref| {
            path == pref.as_str()
                || path
                    .strip_prefix(pref.as_str())
                    .is_some_and(|rest| rest.starts_with('/'))
        });
        if is_excluded && graph.tombstone_node(fidx) {
            any_pruned = true;
        }
    }
    if !any_pruned {
        return;
    }

    // Prune folders bottom-up (deepest first) that have no remaining live children.
    let mut folders: Vec<(usize, NodeIdx)> = graph
        .collect_kind(NodeKind::Folder)
        .into_iter()
        .map(|idx| {
            let depth = graph
                .node(idx)
                .path
                .as_deref()
                .map(|p| p.matches('/').count())
                .unwrap_or(0);
            (depth, idx)
        })
        .collect();
    folders.sort_by(|a, b| b.0.cmp(&a.0));
    for (_, dir_idx) in folders {
        let has_live_child = graph
            .out_edges(dir_idx)
            .any(|e| e.kind == RelationshipKind::Contains && graph.is_alive(e.to));
        if !has_live_child {
            graph.tombstone_node(dir_idx);
        }
    }
}

/// Evaluates pure-UAST platform configuration extractors (`ce_semantics::typed_bridge::apply_config_uast_typed`)
/// over every resolved [`ManifestSnapshot`] so both cold and cached incremental scans emit identical
/// manifest-derived L4 nodes (e.g. `EntryPoint`, `Database`, `Topic`, `Job`, `CloudResource`)
/// without touching `SnapshotRegistry` keys or hardcoding manifest filenames in `ce-indexing`.
fn apply_manifest_config_semantics(
    snapshots: &[ManifestSnapshot],
    ownership: &OwnershipIndex,
    graph: &mut WorkGraph,
) {
    let mut proj_by_manifest: FxHashMap<&str, NodeIdx> = FxHashMap::default();
    for proj in ownership.projects() {
        if let Some(pidx) = proj.graph_node {
            proj_by_manifest.insert(proj.manifest_path.as_str(), pidx);
        }
    }

    for snap in snapshots {
        if snap.declarations.is_empty() {
            continue;
        }
        let mut arena = UastArena::with_capacity(16);
        let mut decl_ids = Vec::with_capacity(snap.declarations.len());
        let mut primary_eco = "default";

        for decl in &snap.declarations {
            if primary_eco == "default" && !decl.ecosystem.is_empty() {
                primary_eco = decl.ecosystem.as_str();
            }
            let mut prop_ids = Vec::with_capacity(decl.properties.len());
            for (k, v) in &decl.properties {
                let ks = arena.intern_str(k);
                let vs = arena.intern_str(v);
                prop_ids.push(arena.alloc(
                    TextSpan::EMPTY,
                    NodePayload::BuildProperty { key: ks, value: vs },
                ));
            }
            let props_range = arena.push_children(&prop_ids);
            let name_s = arena.intern_str(&decl.name);
            let pkg_s = arena.intern_str(decl.package_name.as_deref().unwrap_or(&decl.name));
            let eco_s = arena.intern_str(&decl.ecosystem);
            let ptype_s = arena.intern_str(&decl.project_type);
            decl_ids.push(arena.alloc(
                TextSpan::EMPTY,
                NodePayload::ProjectDeclaration {
                    name: name_s,
                    package_name: pkg_s,
                    ecosystem: eco_s,
                    project_type: ptype_s,
                    role_hint: ProjectRoleHint::Unknown,
                    is_test: decl.is_test,
                    dependencies: NodeRange::EMPTY,
                    project_refs: NodeRange::EMPTY,
                    properties: props_range,
                    entries: NodeRange::EMPTY,
                },
            ));
        }

        let children = arena.push_children(&decl_ids);
        let root = arena.alloc(TextSpan::EMPTY, NodePayload::Document { children });
        arena.set_parents(children, root);
        arena.root = Some(root);

        let delta = ce_semantics::typed_bridge::apply_config_uast_typed(
            &arena,
            root,
            "",
            &snap.rel_path,
            primary_eco,
        );
        if delta.nodes.is_empty() && delta.edges.is_empty() {
            continue;
        }

        let file_idx = graph.get_file(&snap.rel_path);
        let owner_proj_idx = proj_by_manifest.get(snap.rel_path.as_str()).copied();

        let mut id_map: FxHashMap<String, NodeIdx> = FxHashMap::default();
        if let Some(fidx) = file_idx {
            id_map.insert(ids::file_id(&snap.rel_path), fidx);
            id_map.insert(ce_semantics::ids::file_id(&snap.rel_path), fidx);
        }

        for node in delta.nodes {
            let orig_id = node.id.clone();
            let kind = node.kind();
            let (nidx, inserted) = graph.add_node_or_get(node);
            if inserted {
                graph.set_owner(nidx, file_idx, owner_proj_idx, 0);
            }
            if let Some(pidx) = owner_proj_idx
                && matches!(
                    kind,
                    NodeKind::Endpoint | NodeKind::EntryPoint | NodeKind::ExternalService
                )
            {
                graph.add_edge(pidx, nidx, RelationshipKind::Contains, EdgeData::None);
            }
            id_map.insert(orig_id, nidx);
        }

        for edge in delta.edges {
            let from = id_map
                .get(&edge.from_id)
                .copied()
                .or_else(|| graph.get_by_id(&edge.from_id));
            let to = id_map
                .get(&edge.to_id)
                .copied()
                .or_else(|| graph.get_by_id(&edge.to_id));
            if let (Some(f), Some(t)) = (from, to) {
                graph.add_edge(f, t, edge.kind, edge.data);
            }
        }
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
