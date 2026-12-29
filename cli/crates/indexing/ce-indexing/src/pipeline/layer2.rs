//! Phase 2 (Layer 2): Parallel manifest UAST parsing and cross-manifest inheritance
//! resolution into `WorkGraph`.

use std::sync::atomic::{AtomicUsize, Ordering};

use ce_ontology::{
    EdgeData, GraphNode, IssueSeverity, NodeData, NodeKind, OntologyLayer, RelationshipKind,
    ScanIssueProps,
};
use ce_parser_sdk::{ParseContext, ParserRegistry};
use ce_storage::FileRegistryEntry;
use ce_uast::{NodePayload, NodeRange, ProjectRoleHint, TextSpan, UastArena};
use rayon::prelude::*;
use rustc_hash::FxHashMap;

use crate::discovery::{read_file_and_hash, DiscoveredFile, DiscoveryResult};
use crate::graph::scratch::ScratchUnresolvedRef;
use crate::graph::{NodeIdx, WorkGraph};
use crate::ids;
use crate::options::{IndexOptions, IndexStats};
use crate::ownership::OwnershipIndex;
use crate::progress::{ProgressPhase, ProgressTracker};
use crate::project_resolver::{
    extract_manifest_snapshot, resolve_projects_into_graph, resolve_projects_into_graph_with_repos,
    ManifestExtractInput,
};
use crate::snapshot::ManifestSnapshot;

/// Output of Phase 2 manifest ingestion & Layer 2 resolution.
pub struct Layer2Output {
    pub ownership: OwnershipIndex,
    pub manifest_registry_entries: Vec<FileRegistryEntry>,
    pub local_dep_edges: usize,
    pub manifest_unresolved_refs: Vec<ScratchUnresolvedRef>,
}

enum ManifestWorkResult {
    Parsed {
        snapshot: ManifestSnapshot,
        entry: FileRegistryEntry,
    },
    Issue {
        rel_path: String,
        message: String,
    },
}

/// Parses manifests in parallel via `ProjectParser::parse_manifest_to_uast` and runs
/// deterministic Layer 2 resolution.
#[allow(clippy::too_many_arguments)]
pub fn run_layer2_projects(
    options: &IndexOptions,
    discovery: &DiscoveryResult,
    parsers: &ParserRegistry,
    ws_idx: NodeIdx,
    graph: &mut WorkGraph,
    stats: &mut IndexStats,
    tracker: &ProgressTracker,
) -> Layer2Output {
    let manifests: Vec<&DiscoveredFile> = discovery
        .files
        .iter()
        .chain(discovery.enclosing_manifests.iter())
        .filter(|f| f.is_manifest && !f.is_oversized)
        .collect();

    let total_manifests = manifests.len();
    let processed_manifests = AtomicUsize::new(0);

    let results: Vec<ManifestWorkResult> = manifests
        .par_iter()
        .filter_map(|df| {
            let res = process_one_manifest(options, df, parsers);
            let done = processed_manifests.fetch_add(1, Ordering::Relaxed) + 1;
            if total_manifests > 0 {
                let frac = (done as f32 / total_manifests as f32) * 0.65;
                let proj_label = if df.rel_dir.is_empty() {
                    df.file_name.as_str()
                } else {
                    df.rel_dir.as_str()
                };
                tracker.report_subprogress(
                    ProgressPhase::Layer2,
                    frac,
                    Some(proj_label),
                    done,
                    total_manifests,
                    || format!("Detecting projects ({done}/{total_manifests}) — {proj_label}"),
                );
            }
            res
        })
        .collect();

    let mut snapshots: Vec<ManifestSnapshot> = Vec::with_capacity(results.len());
    let mut entries: Vec<FileRegistryEntry> = Vec::with_capacity(results.len());
    let mut issue_seq: u32 = 0;
    let is_enclosing: rustc_hash::FxHashSet<&str> = discovery
        .enclosing_manifests
        .iter()
        .map(|f| f.rel_path.as_str())
        .collect();

    for res in results {
        match res {
            ManifestWorkResult::Parsed { snapshot, entry } => {
                stats.manifests_parsed += 1;
                if !is_enclosing.contains(entry.relative_path.as_str()) {
                    entries.push(entry);
                }
                snapshots.push(snapshot);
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

    // Synthesize subprojects/projects discovered structurally from file layout:
    // - Multi-binary Go `cmd/<bin>/main.go` layouts (>= 2 cmd binaries)
    // - Standalone `AndroidManifest.xml` without `build.gradle`
    // - JS -> TypeScript upgrade when TypeScript source files exist; Razor UI `App` classification
    tracker.report_subprogress(
        ProgressPhase::Layer2,
        0.70,
        None,
        snapshots.len(),
        snapshots.len(),
        || "Classifying project languages and roles...".to_owned(),
    );
    synthesize_hierarchical_parent_roots(options, discovery, parsers, &mut snapshots);
    super::terraform_tree::aggregate_plain_terraform_trees(discovery, &mut snapshots);
    synthesize_structural_projects(discovery, &mut snapshots);
    enrich_manifest_languages_and_roles(discovery, parsers, &mut snapshots);
    promote_manifestless_and_clean_vendor_subdirs(discovery, parsers, &mut snapshots);

    // Manifest-less nested `.git` sub-repos (e.g. PHP/Perl sibling repos alongside JS/TS repos)
    // get scoped fallback `Project` nodes without collapsing multi-repo workspaces.
    let extra_repo_snaps = collect_manifestless_git_repo_snapshots_from_snaps(
        discovery,
        parsers,
        &snapshots,
    );
    snapshots.extend(extra_repo_snaps);

    // Sort strictly by `(rel_path, rel_dir, parser_id)` so Rayon thread scheduling never changes `WorkGraph` order.
    snapshots.sort_by(|a, b| {
        a.rel_path
            .cmp(&b.rel_path)
            .then_with(|| a.rel_dir.cmp(&b.rel_dir))
            .then_with(|| a.parser_id.cmp(&b.parser_id))
    });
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

    tracker.report_subprogress(
        ProgressPhase::Layer2,
        0.82,
        None,
        snapshots.len(),
        snapshots.len(),
        || format!("Resolving {} project dependency graphs...", snapshots.len()),
    );
    let git_repo_dirs: Vec<String> = discovery
        .git_repos
        .iter()
        .map(|(dir, _)| dir.clone())
        .collect();
    let (mut ownership, local_dep_edges) = resolve_projects_into_graph_with_repos(
        &snapshots,
        &git_repo_dirs,
        graph,
        projects_struct_idx,
        ws_idx,
    );

    // Manifest-less workspace fallback (e.g. legacy PHP/ZF1, Perl, ColdFusion `.cfc`, scripts):
    // when zero manifests were found but recognized code files exist, synthesize a `Project`
    // (or `ScriptProject` named after the shared folder like `scripts/`) so L2-L5 topology stays intact.
    if ownership.projects().is_empty() {
        let mut lang_counts: FxHashMap<&'static str, usize> = FxHashMap::default();
        let mut top_dirs: rustc_hash::FxHashSet<String> = rustc_hash::FxHashSet::default();
        for df in &discovery.files {
            if !df.is_oversized
                && let Some(p) = parsers.get_for_path(&df.rel_path)
                && !is_non_code_doc_or_config_file(
                    &df.rel_path,
                    &df.file_name,
                    df.extension.as_deref(),
                    p.as_ref(),
                )
            {
                *lang_counts.entry(p.id().as_str()).or_insert(0) += 1;
                let first_seg = df.rel_path.split('/').next().unwrap_or("");
                if df.rel_path.contains('/') && !first_seg.is_empty() {
                    top_dirs.insert(first_seg.to_owned());
                } else {
                    top_dirs.insert(String::new());
                }
            }
        }
        if let Some((&dom_lang, _)) = lang_counts
            .iter()
            .max_by(|(la, ca), (lb, cb)| ca.cmp(cb).then_with(|| lb.cmp(la)))
        {
            let shared_dir = if top_dirs.len() == 1 {
                top_dirs.into_iter().next().unwrap_or_default()
            } else {
                String::new()
            };
            let proj_name = if !shared_dir.is_empty() {
                shared_dir.clone()
            } else {
                graph.node(ws_idx).name.clone()
            };
            let proj_type = if !shared_dir.is_empty() {
                "ScriptProject".to_owned()
            } else {
                dom_lang.to_owned()
            };
            let synth_snap = ManifestSnapshot {
                parser_id: dom_lang.to_owned(),
                rel_path: String::new(),
                rel_dir: shared_dir,
                content_hash: String::new(),
                declarations: vec![crate::snapshot::ParsedManifestData {
                    kind: crate::snapshot::ManifestKind::Project,
                    name: proj_name,
                    package_name: None,
                    ecosystem: dom_lang.to_owned(),
                    project_type: proj_type,
                    role: NodeKind::Project,
                    is_test: false,
                    is_aggregator: false,
                    extends: None,
                    dependencies: Vec::new(),
                    project_refs: Vec::new(),
                    properties: Vec::new(),
                    excluded_paths: Vec::new(),
                }],
            };
            let (synth_own, _) = resolve_projects_into_graph(
                &[synth_snap],
                graph,
                projects_struct_idx,
                ws_idx,
            );
            ownership = synth_own;
        }
    }
    stats.projects_discovered = ownership.projects().len();

    // Prune Layer 1 files & empty folders declared as `FileEntryKind::Excluded` / `outDir`
    // in parsed project manifests (e.g. Wrangler `site.bucket: "./_dist"`, `tsconfig.json` `outDir`).
    prune_manifest_excluded_files(&snapshots, graph);

    let manifest_unresolved_refs = if options.parsing.max_layer >= OntologyLayer::L4 {
        apply_manifest_config_semantics(&snapshots, &ownership, graph)
    } else {
        Vec::new()
    };

    Layer2Output {
        ownership,
        manifest_registry_entries: entries,
        local_dep_edges,
        manifest_unresolved_refs,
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
    folders.sort_by_key(|a| std::cmp::Reverse(a.0));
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
) -> Vec<ScratchUnresolvedRef> {
    let mut unresolved_refs = Vec::new();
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
            if kind == NodeKind::EntryPoint {
                if let Some(pidx) = owner_proj_idx {
                    graph.add_edge(pidx, nidx, RelationshipKind::HasEntrypoint, EdgeData::None);
                    graph.add_edge(pidx, nidx, RelationshipKind::Contains, EdgeData::None);
                    graph.add_edge(nidx, pidx, RelationshipKind::BelongsTo, EdgeData::None);
                }
                if let Some(fidx) = file_idx {
                    graph.add_edge(nidx, fidx, RelationshipKind::DeclaredIn, EdgeData::None);
                }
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
                if edge.kind == RelationshipKind::HasEntrypoint
                    && graph.node(f).kind() == NodeKind::File
                {
                    if let Some(pidx) = owner_proj_idx {
                        graph.add_edge(pidx, t, RelationshipKind::HasEntrypoint, edge.data);
                    }
                    continue;
                }
                graph.add_edge(f, t, edge.kind, edge.data);
            }
        }
        for uref in delta.unresolved_refs {
            if let Some(source) = id_map
                .get(&uref.from_id)
                .copied()
                .or_else(|| graph.get_by_id(&uref.from_id))
            {
                unresolved_refs.push(ScratchUnresolvedRef {
                    source,
                    target_name: uref.target_name,
                    receiver: uref.receiver,
                    kind: uref.kind,
                    line: uref.line,
                    col: None,
                    runtime_family: 0,
                });
            }
        }
    }
    unresolved_refs
}

fn process_one_manifest(
    options: &IndexOptions,
    df: &DiscoveredFile,
    parsers: &ParserRegistry,
) -> Option<ManifestWorkResult> {
    let pp = parsers.match_manifest_parser(&df.rel_path)?;
    let parser_id = pp.id();

    let (source, content_hash) = match read_file_and_hash(&options.workspace_root, &df.rel_path) {
        Ok(pair) => pair,
        Err(err) => {
            return Some(ManifestWorkResult::Issue {
                rel_path: df.rel_path.clone(),
                message: err.to_string(),
            });
        }
    };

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
            let entry = FileRegistryEntry {
                relative_path: df.rel_path.clone(),
                content_hash,
                last_modified_utc: df.mtime_utc.clone(),
                size_bytes: df.size_bytes as i64,
                project_path: df.rel_dir.clone(),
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

fn synthesize_hierarchical_parent_roots(
    options: &IndexOptions,
    discovery: &DiscoveryResult,
    parsers: &ParserRegistry,
    snapshots: &mut Vec<ManifestSnapshot>,
) {
    let mut existing_hier_dirs: rustc_hash::FxHashSet<(String, String)> =
        rustc_hash::FxHashSet::default();
    let mut concrete_non_hier_dirs: rustc_hash::FxHashSet<(String, String)> =
        rustc_hash::FxHashSet::default();
    let mut existing_paths_low: rustc_hash::FxHashSet<String> = rustc_hash::FxHashSet::default();
    for snap in snapshots.iter() {
        existing_paths_low.insert(snap.rel_path.to_ascii_lowercase());
        let dir_low = snap.rel_dir.trim_matches('/').to_ascii_lowercase();
        for decl in &snap.declarations {
            let eco_low = decl.ecosystem.to_ascii_lowercase();
            let role = decl
                .properties
                .iter()
                .find(|(k, _)| k.eq_ignore_ascii_case("hierarchy_role"))
                .map(|(_, v)| v.as_str());
            if matches!(role, Some("root" | "aggregatable")) {
                existing_hier_dirs.insert((eco_low, dir_low.clone()));
            } else if decl.kind == crate::snapshot::ManifestKind::Project && !decl.is_aggregator {
                concrete_non_hier_dirs.insert((eco_low, dir_low.clone()));
            }
        }
    }

    let mut has_parent_refs = false;
    for snap in snapshots.iter() {
        if snap.declarations.iter().any(|d| {
            d.properties
                .iter()
                .any(|(k, _)| k.eq_ignore_ascii_case("parent_manifest_ref"))
        }) {
            has_parent_refs = true;
            break;
        }
    }
    if !has_parent_refs {
        return;
    }

    let git_roots_low: Vec<String> = discovery
        .git_repos
        .iter()
        .map(|(d, _)| d.trim_matches('/').to_ascii_lowercase())
        .collect();
    let enclosing_git_root = |dir_low: &str| -> &str {
        let mut best: &str = "";
        for r in &git_roots_low {
            if r.is_empty() {
                continue;
            }
            let m = dir_low == r.as_str()
                || (dir_low.len() > r.len()
                    && dir_low.starts_with(r.as_str())
                    && dir_low.as_bytes().get(r.len()) == Some(&b'/'));
            if m && r.len() > best.len() {
                best = r.as_str();
            }
        }
        best
    };

    let disc_by_low: FxHashMap<String, &DiscoveredFile> = discovery
        .files
        .iter()
        .map(|df| (df.rel_path.to_ascii_lowercase(), df))
        .collect();

    // Queue `(parent_df, parser_id, project_type)` for outermost referenced parent config files
    // not already represented as a hierarchical root manifest in `snapshots`.
    let mut to_add: FxHashMap<String, (&DiscoveredFile, String, String)> = FxHashMap::default();

    for snap in snapshots.iter() {
        let dir_low = snap.rel_dir.trim_matches('/').to_ascii_lowercase();
        if dir_low.is_empty() {
            continue;
        }
        let min_root = enclosing_git_root(&dir_low);
        for decl in &snap.declarations {
            let is_aggregatable = decl.properties.iter().any(|(k, v)| {
                k.eq_ignore_ascii_case("hierarchy_role") && v == "aggregatable"
            });
            if !is_aggregatable {
                continue;
            }
            let parent_refs: Vec<&str> = decl
                .properties
                .iter()
                .filter(|(k, _)| k.eq_ignore_ascii_case("parent_manifest_ref"))
                .map(|(_, v)| v.as_str())
                .collect();
            if parent_refs.is_empty() {
                continue;
            }
            let eco_low = decl.ecosystem.to_ascii_lowercase();
            // Mixed directories (co-located concrete manifests like `*.tf` + `terragrunt.hcl`)
            // remain standalone projects and must not synthesize a spurious parent root project.
            if concrete_non_hier_dirs.contains(&(eco_low.clone(), dir_low.clone())) {
                continue;
            }
            // Skip if an existing ancestor hierarchical root already owns this directory.
            let mut has_existing_anc = false;
            let mut cur = dir_low.as_str();
            loop {
                match cur.rsplit_once('/') {
                    Some((parent, _)) => {
                        if !min_root.is_empty() && parent.len() < min_root.len() {
                            break;
                        }
                        if existing_hier_dirs.contains(&(eco_low.clone(), parent.to_owned())) {
                            has_existing_anc = true;
                            break;
                        }
                        if parent == min_root {
                            break;
                        }
                        cur = parent;
                    }
                    None => {
                        if min_root.is_empty()
                            && existing_hier_dirs.contains(&(eco_low.clone(), String::new()))
                        {
                            has_existing_anc = true;
                        }
                        break;
                    }
                }
            }
            if has_existing_anc {
                continue;
            }

            // Find the outermost ancestor file referenced by `parent_manifest_ref` within the repo.
            let mut outermost: Option<&DiscoveredFile> = None;
            for pf in parent_refs {
                let pf_low = pf.trim().trim_start_matches('/').to_ascii_lowercase();
                if pf_low.is_empty() {
                    continue;
                }
                let mut walk = dir_low.as_str();
                loop {
                    match walk.rsplit_once('/') {
                        Some((parent, _)) => {
                            if !min_root.is_empty() && parent.len() < min_root.len() {
                                break;
                            }
                            let cand = if parent.is_empty() {
                                pf_low.clone()
                            } else {
                                format!("{parent}/{pf_low}")
                            };
                            if let Some(&df) = disc_by_low.get(&cand) {
                                if outermost.is_none_or(|best| df.rel_dir.len() < best.rel_dir.len())
                                {
                                    outermost = Some(df);
                                }
                                break;
                            }
                            if parent == min_root {
                                break;
                            }
                            walk = parent;
                        }
                        None => {
                            if min_root.is_empty()
                                && let Some(&df) = disc_by_low.get(&pf_low)
                                && outermost.is_none_or(|best| df.rel_dir.len() < best.rel_dir.len())
                            {
                                outermost = Some(df);
                            }
                            break;
                        }
                    }
                }
            }
            if let Some(df) = outermost {
                let key = df.rel_path.to_ascii_lowercase();
                if !existing_paths_low.contains(&key) {
                    to_add
                        .entry(key)
                        .or_insert_with(|| (df, snap.parser_id.clone(), decl.project_type.clone()));
                }
            }
        }
    }

    if to_add.is_empty() {
        return;
    }

    let mut ordered: Vec<(&DiscoveredFile, String, String)> = to_add.into_values().collect();
    ordered.sort_by(|a, b| a.0.rel_path.cmp(&b.0.rel_path));
    for (df, parser_id_str, ptype) in ordered {
        let Some(pp) = parsers
            .all_project_parsers()
            .iter()
            .find(|p| p.id().as_str() == parser_id_str)
        else {
            continue;
        };
        let Ok((source, content_hash)) = read_file_and_hash(&options.workspace_root, &df.rel_path)
        else {
            continue;
        };
        let ctx = ParseContext::new(&df.rel_path, &source).with_registry(parsers);
        if let Ok((arena, root)) = pp.parse_manifest_to_uast(&ctx) {
            let mut snap = extract_manifest_snapshot(
                &arena,
                root,
                ManifestExtractInput {
                    source: &source,
                    parser_id: pp.id(),
                    rel_path: &df.rel_path,
                    rel_dir: &df.rel_dir,
                    content_hash,
                    default_ecosystem: pp.ecosystem(),
                    is_aggregator_file: false,
                },
            );
            for decl in &mut snap.declarations {
                decl.project_type = ptype.clone();
                if let Some((_, val)) = decl
                    .properties
                    .iter_mut()
                    .find(|(k, _)| k.eq_ignore_ascii_case("hierarchy_role"))
                {
                    *val = "root".to_owned();
                } else {
                    decl.properties
                        .push(("hierarchy_role".to_owned(), "root".to_owned()));
                }
            }
            snapshots.push(snap);
        }
    }
}

fn synthesize_structural_projects(
    discovery: &DiscoveryResult,
    snapshots: &mut Vec<ManifestSnapshot>,
) {
    // 1. Go multi-binary `cmd/<bin>/main.go` subproject splitting (>= 2 targets inside module, skipping dirs with their own go.mod).
    let mut go_modules: Vec<(String, String)> = Vec::new();
    let existing_go_dirs: rustc_hash::FxHashSet<String> = snapshots
        .iter()
        .filter(|s| {
            s.declarations
                .iter()
                .any(|d| d.ecosystem.eq_ignore_ascii_case("go"))
        })
        .map(|s| s.rel_dir.trim_matches('/').to_ascii_lowercase())
        .collect();
    for snap in snapshots.iter() {
        for decl in &snap.declarations {
            if decl.ecosystem.eq_ignore_ascii_case("go")
                && decl.kind == crate::snapshot::ManifestKind::Project
                && !decl.is_aggregator
            {
                go_modules.push((snap.rel_dir.clone(), decl.name.clone()));
            }
        }
    }
    for (mod_dir, mod_name) in go_modules {
        let cmd_prefix = if mod_dir.is_empty() {
            "cmd/".to_owned()
        } else {
            format!("{}/cmd/", mod_dir.trim_matches('/'))
        };
        let mut cmd_bins: Vec<(String, String)> = Vec::new();
        for df in &discovery.files {
            if let Some(rest) = df.rel_path.strip_prefix(&cmd_prefix)
                && let Some((bin_name, file_part)) = rest.split_once('/')
                && file_part == "main.go"
                && !bin_name.is_empty()
            {
                let bin_dir = format!("{cmd_prefix}{bin_name}");
                if !existing_go_dirs.contains(&bin_dir.trim_matches('/').to_ascii_lowercase()) {
                    cmd_bins.push((bin_name.to_owned(), bin_dir));
                }
            }
        }
        if cmd_bins.len() >= 2 {
            for (bin_name, bin_dir) in cmd_bins {
                snapshots.push(ManifestSnapshot {
                    parser_id: "go.gomod".to_owned(),
                    rel_path: format!("{bin_dir}/main.go"),
                    rel_dir: bin_dir,
                    content_hash: String::new(),
                    declarations: vec![crate::snapshot::ParsedManifestData {
                        kind: crate::snapshot::ManifestKind::Project,
                        name: bin_name,
                        package_name: None,
                        ecosystem: "go".to_owned(),
                        project_type: "go".to_owned(),
                        role: NodeKind::Project,
                        is_test: false,
                        is_aggregator: false,
                        extends: None,
                        dependencies: Vec::new(),
                        project_refs: vec![crate::snapshot::ManifestProjectRef {
                            target_path: mod_name.clone(),
                            alias: None,
                            is_workspace_member: false,
                        }],
                        properties: Vec::new(),
                        excluded_paths: Vec::new(),
                    }],
                });
            }
        }
    }

    // 2. Standalone `AndroidManifest.xml` without an owning Gradle/Maven/MAUI manifest.
    let owned_dirs: rustc_hash::FxHashSet<String> = snapshots
        .iter()
        .filter(|s| s.declarations.iter().any(|d| !d.is_aggregator))
        .map(|s| s.rel_dir.trim_matches('/').to_ascii_lowercase())
        .collect();
    let has_enclosing_owner = |norm_dir: &str| -> bool {
        let mut cur = norm_dir.to_ascii_lowercase();
        loop {
            if owned_dirs.contains(&cur) {
                return true;
            }
            match cur.rsplit_once('/') {
                Some((parent, _)) => cur = parent.to_owned(),
                None => {
                    return !cur.is_empty() && owned_dirs.contains("");
                }
            }
        }
    };
    for df in &discovery.files {
        if df.file_name.eq_ignore_ascii_case("AndroidManifest.xml") {
            let app_dir = df
                .rel_dir
                .strip_suffix("/src/main")
                .or_else(|| (df.rel_dir == "src/main").then_some(""))
                .unwrap_or(&df.rel_dir);
            let norm_dir = app_dir.trim_matches('/');
            if has_enclosing_owner(norm_dir) {
                continue;
            }
            let app_name = norm_dir
                .rsplit('/')
                .next()
                .filter(|s| !s.is_empty())
                .unwrap_or("app")
                .to_owned();
            snapshots.push(ManifestSnapshot {
                parser_id: "jvm.gradle".to_owned(),
                rel_path: df.rel_path.clone(),
                rel_dir: norm_dir.to_owned(),
                content_hash: df.cached_hash.clone().unwrap_or_default(),
                declarations: vec![crate::snapshot::ParsedManifestData {
                    kind: crate::snapshot::ManifestKind::Project,
                    name: app_name,
                    package_name: None,
                    ecosystem: "jvm".to_owned(),
                    project_type: "android".to_owned(),
                    role: NodeKind::App,
                    is_test: false,
                    is_aggregator: false,
                    extends: None,
                    dependencies: Vec::new(),
                    project_refs: Vec::new(),
                    properties: Vec::new(),
                    excluded_paths: Vec::new(),
                }],
            });
        }
    }
}

fn enrich_manifest_languages_and_roles(
    discovery: &DiscoveryResult,
    parsers: &ParserRegistry,
    snapshots: &mut [ManifestSnapshot],
) {
    // Pre-collect directories containing active TypeScript or Razor UI files once (O(F))
    // instead of scanning all files per manifest (O(M * F)).
    let mut ts_dirs: Vec<&str> = Vec::new();
    let mut blazor_dirs: Vec<&str> = Vec::new();
    for df in &discovery.files {
        if let Some(p) = parsers.get_for_path(&df.rel_path) {
            let pid = p.id().as_str();
            if pid == "typescript" && !parsers.should_skip_file(&df.rel_path, p.as_ref()) {
                ts_dirs.push(df.rel_dir.as_str());
            }
        }
        if is_blazor_root_file(&df.file_name) {
            blazor_dirs.push(df.rel_dir.as_str());
        }
    }
    ts_dirs.sort_unstable();
    ts_dirs.dedup();
    blazor_dirs.sort_unstable();
    blazor_dirs.dedup();

    let dir_contains_any = |dirs: &[&str], snap_dir: &str| -> bool {
        if snap_dir.is_empty() {
            return !dirs.is_empty();
        }
        let prefix = format!("{snap_dir}/");
        dirs.iter()
            .any(|&d| d == snap_dir || d.starts_with(prefix.as_str()))
    };

    for snap in snapshots.iter_mut() {
        let snap_dir = snap.rel_dir.trim_matches('/');
        let has_ts = dir_contains_any(&ts_dirs, snap_dir);
        let has_blazor_app = dir_contains_any(&blazor_dirs, snap_dir);
        for decl in &mut snap.declarations {
            apply_manifest_lang_and_role_hints(decl, has_ts, has_blazor_app);
        }
    }
}

fn is_non_code_doc_or_config_file(
    rel_path: &str,
    file_name: &str,
    ext: Option<&str>,
    parser: &dyn ce_parser_sdk::FileParser,
) -> bool {
    let policy = parser.extraction_policy(&ce_parser_sdk::ExtractionContext {
        rel_path,
        file_name,
        is_test_project: false,
        is_test_file: false,
        is_project_config: false,
    });
    if policy == ce_parser_sdk::ExtractionPolicy::CONFIG_KV_ONLY || policy.is_empty() {
        return true;
    }
    let pid = parser.id().as_str();
    if pid == "markdown" || pid == "env" {
        return true;
    }
    ext.is_some_and(|e| {
        ce_semantics::KnownUnparsedExtensions::is_config_ext(e)
            || ce_semantics::KnownUnparsedExtensions::is_documentation(e)
    })
}

fn is_blazor_root_file(file_name: &str) -> bool {
    file_name.eq_ignore_ascii_case("App.razor")
        || file_name.eq_ignore_ascii_case("_Imports.razor")
}

fn apply_manifest_lang_and_role_hints(
    decl: &mut crate::snapshot::ParsedManifestData,
    has_ts: bool,
    has_blazor_app: bool,
) {
    if decl.ecosystem.eq_ignore_ascii_case("js")
        && !decl.is_aggregator
        && has_ts
        && decl.project_type.eq_ignore_ascii_case("javascript")
    {
        decl.project_type = "typescript".to_owned();
    }
    if decl.ecosystem.eq_ignore_ascii_case("dotnet")
        && !decl.is_aggregator
        && !decl.is_test
        && has_blazor_app
        && decl.role == NodeKind::Service
    {
        decl.role = NodeKind::App;
    }
}

fn collect_manifestless_git_repo_snapshots_from_snaps(
    discovery: &DiscoveryResult,
    parsers: &ParserRegistry,
    existing_snaps: &[ManifestSnapshot],
) -> Vec<ManifestSnapshot> {
    let mut out = Vec::new();
    for (repo_dir, _) in &discovery.git_repos {
        let rdir = repo_dir.trim_matches('/');
        if rdir.is_empty() {
            continue;
        }
        let has_proj = existing_snaps.iter().any(|s| {
            s.declarations.iter().any(|d| !d.is_aggregator)
                && (s.rel_dir.eq_ignore_ascii_case(rdir)
                    || s.rel_dir
                        .to_ascii_lowercase()
                        .starts_with(&format!("{}/", rdir.to_ascii_lowercase())))
        });
        if has_proj {
            continue;
        }
        let mut lang_counts: FxHashMap<&'static str, usize> = FxHashMap::default();
        for df in &discovery.files {
            let in_repo = df.rel_path == rdir
                || df
                    .rel_path
                    .strip_prefix(rdir)
                    .is_some_and(|rest| rest.starts_with('/'));
            if !in_repo || df.is_oversized {
                continue;
            }
            if let Some(p) = parsers.get_for_path(&df.rel_path)
                && !is_non_code_doc_or_config_file(
                    &df.rel_path,
                    &df.file_name,
                    df.extension.as_deref(),
                    p.as_ref(),
                )
            {
                *lang_counts.entry(p.id().as_str()).or_insert(0) += 1;
            }
        }
        if let Some((&dom_lang, _)) = lang_counts
            .iter()
            .max_by(|(la, ca), (lb, cb)| ca.cmp(cb).then_with(|| lb.cmp(la)))
        {
            let name = rdir.rsplit('/').next().unwrap_or(rdir).to_owned();
            out.push(ManifestSnapshot {
                parser_id: dom_lang.to_owned(),
                rel_path: String::new(),
                rel_dir: rdir.to_owned(),
                content_hash: String::new(),
                declarations: vec![crate::snapshot::ParsedManifestData {
                    kind: crate::snapshot::ManifestKind::Project,
                    name,
                    package_name: None,
                    ecosystem: dom_lang.to_owned(),
                    project_type: dom_lang.to_owned(),
                    role: NodeKind::Project,
                    is_test: false,
                    is_aggregator: false,
                    extends: None,
                    dependencies: Vec::new(),
                    project_refs: Vec::new(),
                    properties: Vec::new(),
                    excluded_paths: Vec::new(),
                }],
            });
        }
    }
    out
}

fn has_dotted_version_suffix_segment(rel_dir: &str) -> bool {
    let leaf = rel_dir.rsplit('/').next().unwrap_or(rel_dir);
    leaf.split(['-', '_']).skip(1).any(|seg| {
        seg.bytes().next().is_some_and(|b| b.is_ascii_digit()) && seg.contains('.')
    })
}

fn is_verified_vendor_or_build_dir(rel_dir: &str) -> bool {
    rel_dir
        .split('/')
        .any(|seg| !seg.is_empty() && crate::options::is_default_ignored_dir(seg))
}

fn promote_manifestless_and_clean_vendor_subdirs(
    discovery: &DiscoveryResult,
    parsers: &ParserRegistry,
    snapshots: &mut Vec<ManifestSnapshot>,
) {
    let has_root_concrete = snapshots.iter().any(|s| {
        s.rel_dir.is_empty()
            && s.declarations
                .iter()
                .any(|d| d.kind == crate::snapshot::ManifestKind::Project && !d.is_aggregator)
    });
    if has_root_concrete {
        return;
    }

    let mut code_by_top: std::collections::BTreeMap<String, Vec<(&str, &'static str)>> =
        std::collections::BTreeMap::new();
    for df in &discovery.files {
        if df.is_oversized || (df.is_manifest && !parsers.manifest_is_also_source(&df.rel_path)) {
            continue;
        }
        let Some((top, _)) = df.rel_path.split_once('/') else {
            continue;
        };
        if let Some(p) = parsers.get_for_path(&df.rel_path)
            && !is_non_code_doc_or_config_file(
                &df.rel_path,
                &df.file_name,
                df.extension.as_deref(),
                p.as_ref(),
            )
        {
            code_by_top
                .entry(top.to_owned())
                .or_default()
                .push((df.rel_path.as_str(), p.id().as_str()));
        }
    }
    if code_by_top.len() < 2 {
        return;
    }

    let mut suppress_vendor_dirs: rustc_hash::FxHashSet<String> =
        rustc_hash::FxHashSet::default();
    let mut new_snaps: Vec<ManifestSnapshot> = Vec::new();

    for (top, files) in &code_by_top {
        if ce_semantics::lexicon::is_container_or_support_top_dir(top) || files.is_empty() {
            continue;
        }
        let has_top_manifest = snapshots.iter().any(|s| {
            s.rel_dir.eq_ignore_ascii_case(top)
                && s.declarations
                    .iter()
                    .any(|d| d.kind == crate::snapshot::ManifestKind::Project && !d.is_aggregator)
        });
        if has_top_manifest {
            continue;
        }
        let top_prefix = format!("{}/", top.to_ascii_lowercase());
        let nested_dirs: Vec<String> = snapshots
            .iter()
            .filter(|s| {
                s.rel_dir.to_ascii_lowercase().starts_with(&top_prefix)
                    && s.declarations
                        .iter()
                        .any(|d| d.kind == crate::snapshot::ManifestKind::Project && !d.is_aggregator)
            })
            .map(|s| s.rel_dir.clone())
            .collect();

        let path_under_dir = |rp: &str, nd: &str| -> bool {
            rp.as_bytes()
                .get(..nd.len())
                .is_some_and(|pref| pref.eq_ignore_ascii_case(nd.as_bytes()))
                && rp.as_bytes().get(nd.len()) == Some(&b'/')
        };
        let is_vendor_nested = |nd: &str| -> bool {
            let is_source_manifest = snapshots
                .iter()
                .any(|s| s.rel_dir == *nd && parsers.manifest_is_also_source(&s.rel_path));
            if is_source_manifest {
                return false;
            }
            let inner = nd.get(top.len() + 1..).unwrap_or("");
            let nd_has_code = files.iter().any(|(rp, _)| path_under_dir(rp, nd));
            is_verified_vendor_or_build_dir(nd)
                || !nd_has_code
                || has_dotted_version_suffix_segment(inner)
        };
        for nd in &nested_dirs {
            if is_vendor_nested(nd) {
                suppress_vendor_dirs.insert(nd.to_ascii_lowercase());
            }
        }

        let should_promote = if nested_dirs.is_empty() {
            true
        } else {
            let has_unowned_code = files
                .iter()
                .any(|(rp, _)| !nested_dirs.iter().any(|nd| path_under_dir(rp, nd)));
            let all_nested_are_vendor = nested_dirs.iter().all(|nd| is_vendor_nested(nd));
            has_unowned_code && all_nested_are_vendor
        };

        if !should_promote {
            continue;
        }

        let mut lang_counts: FxHashMap<&'static str, usize> = FxHashMap::default();
        for &(_, pid) in files {
            *lang_counts.entry(pid).or_insert(0) += 1;
        }
        if let Some((&dom_lang, _)) = lang_counts
            .iter()
            .max_by(|(la, ca), (lb, cb)| ca.cmp(cb).then_with(|| lb.cmp(la)))
        {
            new_snaps.push(ManifestSnapshot {
                parser_id: dom_lang.to_owned(),
                rel_path: String::new(),
                rel_dir: top.clone(),
                content_hash: String::new(),
                declarations: vec![crate::snapshot::ParsedManifestData {
                    kind: crate::snapshot::ManifestKind::Project,
                    name: top.clone(),
                    package_name: None,
                    ecosystem: dom_lang.to_owned(),
                    project_type: dom_lang.to_owned(),
                    role: NodeKind::Project,
                    is_test: false,
                    is_aggregator: false,
                    extends: None,
                    dependencies: Vec::new(),
                    project_refs: Vec::new(),
                    properties: Vec::new(),
                    excluded_paths: Vec::new(),
                }],
            });
        }
    }

    if !suppress_vendor_dirs.is_empty() {
        snapshots.retain(|s| !suppress_vendor_dirs.contains(&s.rel_dir.to_ascii_lowercase()));
    }
    snapshots.extend(new_snaps);
}

#[cfg(test)]
mod tests {
    use super::*;
    use ce_ontology::ArtifactRole;
    use crate::snapshot::{ManifestKind, ParsedManifestData};

    fn stub_snap(rel_path: &str, rel_dir: &str, name: &str) -> ManifestSnapshot {
        ManifestSnapshot {
            parser_id: "js.npm".to_owned(),
            rel_path: rel_path.to_owned(),
            rel_dir: rel_dir.to_owned(),
            content_hash: String::new(),
            declarations: vec![ParsedManifestData {
                kind: ManifestKind::Project,
                name: name.to_owned(),
                package_name: None,
                ecosystem: "js".to_owned(),
                project_type: "npm".to_owned(),
                role: NodeKind::Project,
                is_test: false,
                is_aggregator: false,
                extends: None,
                dependencies: Vec::new(),
                project_refs: Vec::new(),
                properties: Vec::new(),
                excluded_paths: Vec::new(),
            }],
        }
    }

    fn stub_file(rel_path: &str, is_manifest: bool) -> DiscoveredFile {
        let rel_dir = rel_path
            .rsplit_once('/')
            .map(|(d, _)| d.to_owned())
            .unwrap_or_default();
        let file_name = rel_path
            .rsplit('/')
            .next()
            .unwrap_or(rel_path)
            .to_owned();
        let extension = file_name.rsplit_once('.').map(|(_, e)| e.to_owned());
        DiscoveredFile {
            rel_path: rel_path.to_owned(),
            rel_dir,
            file_name,
            extension,
            size_bytes: 128,
            mtime_utc: String::new(),
            is_manifest,
            is_oversized: false,
            artifact_role: ArtifactRole::Source,
            cached_hash: None,
        }
    }

    struct DummyTsFileParser;
    impl ce_parser_sdk::FileParser for DummyTsFileParser {
        fn id(&self) -> ce_parser_sdk::ParserId {
            ce_parser_sdk::ParserId("typescript")
        }
        fn extensions(&self) -> &'static [&'static str] {
            &["ts", "js"]
        }
        fn parse_to_uast(
            &self,
            _ctx: &ParseContext<'_>,
        ) -> ce_parser_sdk::ParseResult<(UastArena, ce_uast::NodeId)> {
            let mut arena = UastArena::new();
            let root = arena.alloc(TextSpan::default(), NodePayload::Document { children: NodeRange::EMPTY });
            Ok((arena, root))
        }
    }

    #[test]
    fn promote_manifestless_preserves_nested_concrete_manifests_and_only_prunes_verified_vendor_dirs() {
        let mut discovery = DiscoveryResult::default();
        discovery.files = vec![
            stub_file("backend/root_helper.ts", false),
            stub_file("backend/services/billing/package.json", true),
            stub_file("backend/services/billing/index.ts", false),
            stub_file("backend/node_modules/left-pad/package.json", true),
            stub_file("backend/node_modules/left-pad/index.js", false),
            stub_file("frontend/web/main.ts", false),
        ];
        let mut parsers = ParserRegistry::new();
        parsers.register_file_parser(DummyTsFileParser);
        let mut snapshots = vec![
            stub_snap("backend/services/billing/package.json", "backend/services/billing", "billing"),
            stub_snap("backend/node_modules/left-pad/package.json", "backend/node_modules/left-pad", "left-pad"),
        ];

        promote_manifestless_and_clean_vendor_subdirs(&discovery, &parsers, &mut snapshots);

        let dirs: Vec<&str> = snapshots.iter().map(|s| s.rel_dir.as_str()).collect();
        assert!(
            dirs.contains(&"backend/services/billing"),
            "concrete nested manifest at inner_depth >= 2 must NOT be demoted/removed: {dirs:?}"
        );
        assert!(
            !dirs.contains(&"backend/node_modules/left-pad"),
            "verified vendor dir manifest must be pruned: {dirs:?}"
        );
        assert!(
            dirs.contains(&"frontend"),
            "manifestless top dir without nested manifests should still promote: {dirs:?}"
        );
    }
}
