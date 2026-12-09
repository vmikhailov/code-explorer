//! Phases 3 & 4 (Layers 3 & 4): Parallel streaming UAST file parsing, `FileSnapshot` caching
//! with decoupled L3 (`content_hash`) vs L4 (`layer4_context_hash`) invalidation, and
//! deterministic merge into `WorkGraph` + `AnalysisScratch`.

use ce_ontology::{
    EdgeData, GraphNode, IssueSeverity, NodeData, OntologyLayer, ProjectSyntaxProps,
    RelationshipKind, ScanIssueProps,
};
use ce_parser_sdk::{ParseContext, ParserRegistry};
use ce_storage::{SnapshotRegistryEntry, StoredSnapshotCache};
use rayon::prelude::*;

use crate::discovery::{read_file_and_hash, DiscoveredFile, DiscoveryResult};
use crate::extract::{extract_layer3_from_uast, Layer3ExtractInput};
use crate::graph::scratch::{
    AnalysisScratch, CallSliceSignal, FnParamSignal, RouteMount, ScratchUnresolvedRef, VarBinding,
};
use crate::graph::{NodeIdx, WorkGraph};
use crate::ids;
use crate::options::{IndexOptions, IndexStats};
use crate::ownership::OwnershipIndex;
use crate::semantics::{enrich_file_layer4, SemanticFileContext, SemanticsRegistry};
use crate::snapshot::{
    FileSnapshot, LocalNodeIdx, SnapshotNodeRef, StoredSnapshot, SNAPSHOT_FORMAT_VERSION,
};

enum FileWorkOutcome {
    Ready {
        rel_path: String,
        owner_idx: Option<usize>,
        snapshot: Box<FileSnapshot>,
        entry: SnapshotRegistryEntry,
        was_parsed: bool,
        was_re_enriched_l4: bool,
    },
    UnparsedTracked {
        entry: SnapshotRegistryEntry,
    },
    Issue {
        rel_path: String,
        message: String,
    },
}

/// Runs streaming Layer 3 (and Layer 4 when `options.max_layer >= L4`) over all non-manifest files,
/// merges snapshots into `graph` + `scratch` in strict sorted `rel_path` order, and returns
/// updated `file_registry` rows.
#[allow(clippy::too_many_arguments)]
pub fn run_layers_3_and_4(
    options: &IndexOptions,
    discovery: &DiscoveryResult,
    parsers: &ParserRegistry,
    semantics: &SemanticsRegistry,
    cache: Option<&StoredSnapshotCache>,
    ownership: &mut OwnershipIndex,
    ws_idx: NodeIdx,
    graph: &mut WorkGraph,
    scratch: &mut AnalysisScratch,
    stats: &mut IndexStats,
) -> Vec<SnapshotRegistryEntry> {
    let run_l4 = options.max_layer >= OntologyLayer::L4;
    let has_projects = !ownership.projects().is_empty();

    // Ensure `SyntaxStructure` and per-project `ProjectSyntax` nodes exist deterministically.
    let (syntax_struct, _) = graph.add_node_or_get(GraphNode::new(
        ids::SYNTAX_STRUCT_ID,
        "Syntax",
        NodeData::SyntaxStructure,
    ));
    graph.add_edge(ws_idx, syntax_struct, RelationshipKind::Contains, EdgeData::None);

    let semantic_struct = if run_l4 {
        let (ss, _) = graph.add_node_or_get(GraphNode::new(
            ids::SEMANTIC_STRUCT_ID,
            "Semantic",
            NodeData::SemanticStructure,
        ));
        graph.add_edge(ws_idx, ss, RelationshipKind::Contains, EdgeData::None);
        Some(ss)
    } else {
        None
    };

    for proj in ownership.projects_mut() {
        let ps_id = ids::project_syntax_id(&proj.id);
        let (ps_idx, _) = graph.add_node_or_get(GraphNode::new(
            ps_id,
            format!("{} syntax", proj.name),
            NodeData::ProjectSyntax(ProjectSyntaxProps {
                project_name: proj.name.clone(),
            }),
        ));
        graph.add_edge(syntax_struct, ps_idx, RelationshipKind::Contains, EdgeData::None);
        if let Some(pnode) = proj.graph_node {
            graph.add_edge(ps_idx, pnode, RelationshipKind::BelongsTo, EdgeData::None);
        }
        proj.syntax_node = Some(ps_idx);

        if let Some(ss) = semantic_struct {
            let psem_id = ids::project_semantic_id(&proj.id);
            let (psem_idx, _) = graph.add_node_or_get(GraphNode::new(
                psem_id,
                format!("{} semantic", proj.name),
                NodeData::ProjectSemantic(ProjectSyntaxProps {
                    project_name: proj.name.clone(),
                }),
            ));
            graph.add_edge(ss, psem_idx, RelationshipKind::Contains, EdgeData::None);
            if let Some(pnode) = proj.graph_node {
                graph.add_edge(psem_idx, pnode, RelationshipKind::BelongsTo, EdgeData::None);
            }
            proj.semantic_node = Some(psem_idx);
        }
    }

    let source_files: Vec<&DiscoveredFile> = discovery
        .files
        .iter()
        .filter(|f| {
            !f.is_manifest
                && graph
                    .get_file(&f.rel_path)
                    .is_some_and(|idx| graph.is_alive(idx))
        })
        .collect();

    let mut outcomes: Vec<FileWorkOutcome> = source_files
        .par_iter()
        .map(|df| {
            process_one_file(
                options,
                df,
                parsers,
                semantics,
                cache,
                ownership,
                has_projects,
                run_l4,
            )
        })
        .collect();

    // Sort deterministically by `rel_path` before merging into `WorkGraph` & `AnalysisScratch`.
    outcomes.sort_by(|a, b| outcome_path(a).cmp(outcome_path(b)));

    let mut registry_entries: Vec<SnapshotRegistryEntry> = Vec::with_capacity(outcomes.len());
    let mut issue_seq: u32 = 0;

    for outcome in outcomes {
        match outcome {
            FileWorkOutcome::Ready {
                rel_path,
                owner_idx,
                snapshot,
                entry,
                was_parsed,
                was_re_enriched_l4,
            } => {
                if was_parsed {
                    stats.files_parsed += 1;
                } else {
                    stats.files_cached_l3 += 1;
                }
                if was_re_enriched_l4 {
                    stats.files_re_enriched_l4 += 1;
                }
                merge_file_snapshot(
                    &rel_path,
                    owner_idx,
                    ownership,
                    *snapshot,
                    run_l4,
                    syntax_struct,
                    semantic_struct,
                    graph,
                    scratch,
                );
                registry_entries.push(entry);
            }
            FileWorkOutcome::UnparsedTracked { entry } => {
                stats.files_skipped += 1;
                registry_entries.push(entry);
            }
            FileWorkOutcome::Issue { rel_path, message } => {
                stats.files_skipped += 1;
                issue_seq += 1;
                let (issue_idx, _) = graph.add_node_or_get(
                    GraphNode::new(
                        ids::scan_issue_id(&rel_path, "parse_error", issue_seq),
                        format!("Parse error: {rel_path}"),
                        NodeData::ScanIssue(ScanIssueProps {
                            severity: IssueSeverity::Warning,
                            code: "parse_error".to_owned(),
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

    registry_entries
}

fn outcome_path(o: &FileWorkOutcome) -> &str {
    match o {
        FileWorkOutcome::Ready { rel_path, .. } => rel_path,
        FileWorkOutcome::UnparsedTracked { entry } => &entry.relative_path,
        FileWorkOutcome::Issue { rel_path, .. } => rel_path,
    }
}

#[allow(clippy::too_many_arguments)]
fn process_one_file(
    options: &IndexOptions,
    df: &DiscoveredFile,
    parsers: &ParserRegistry,
    semantics: &SemanticsRegistry,
    cache: Option<&StoredSnapshotCache>,
    ownership: &OwnershipIndex,
    has_projects: bool,
    run_l4: bool,
) -> FileWorkOutcome {
    let owner_pair = ownership.owner_of(&df.rel_path);
    let owner_idx = owner_pair.map(|(i, _)| i);
    let owner = owner_pair.map(|(_, p)| p);
    let project_path = owner.map(|p| p.rel_dir.clone()).unwrap_or_default();

    if df.is_oversized || (owner.is_none() && has_projects && !options.index_unowned_files) {
        return FileWorkOutcome::UnparsedTracked {
            entry: untracked_entry(df, project_path),
        };
    }

    let Some(parser) = ownership.dispatch_file_parser(&df.rel_path, owner, parsers) else {
        return FileWorkOutcome::UnparsedTracked {
            entry: untracked_entry(df, project_path),
        };
    };

    if parsers.should_skip_file(&df.rel_path, parser.as_ref()) {
        return FileWorkOutcome::UnparsedTracked {
            entry: untracked_entry(df, project_path),
        };
    }

    let parser_id = parser.id();
    let lang_sem = semantics.get(parser_id);
    let l4_ctx_hash = owner
        .map(|p| p.layer4_context_hash.as_str())
        .unwrap_or_else(|| ownership.unowned_l4_hash());
    let project_key = owner.map(|p| p.name.as_str()).unwrap_or("default");
    let project_pkgs: &[String] = owner.map(|p| p.packages.as_slice()).unwrap_or(&[]);

    // 1. Metadata fast-path cache check (`size_bytes` + `mtime_utc`).
    if let Some(ref cached_hash) = df.cached_hash
        && let Some(row) = cache.and_then(|c| c.files.get(&df.rel_path))
        && let Some(mut snap) = try_load_file_snapshot(row, parser_id.as_str(), cached_hash)
    {
        if !run_l4 || (snap.layer4.is_some() && snap.layer4_context_hash == l4_ctx_hash) {
            return FileWorkOutcome::Ready {
                rel_path: df.rel_path.clone(),
                owner_idx,
                snapshot: Box::new(snap),
                entry: row.clone(),
                was_parsed: false,
                was_re_enriched_l4: false,
            };
        }
        // Decoupled L4-only re-enrichment when only manifest dependencies changed!
        if !lang_sem.requires_live_uast_for_l4() {
            let sem_ctx = SemanticFileContext {
                rel_path: &df.rel_path,
                file_name: &df.file_name,
                source: None,
                project_key,
                project_packages: project_pkgs,
                is_test: snap.layer3.is_test,
            };
            let l4 = enrich_file_layer4(lang_sem, None, None, &sem_ctx, &snap.layer3);
            snap.layer4_context_hash = l4_ctx_hash.to_owned();
            snap.layer4 = Some(l4);
            let snapshot_json = serialize_file_snapshot(options, &snap);
            return FileWorkOutcome::Ready {
                rel_path: df.rel_path.clone(),
                owner_idx,
                snapshot: Box::new(snap),
                entry: SnapshotRegistryEntry {
                    relative_path: df.rel_path.clone(),
                    content_hash: cached_hash.clone(),
                    last_modified_utc: df.mtime_utc.clone(),
                    size_bytes: df.size_bytes as i64,
                    project_path,
                    snapshot_json,
                },
                was_parsed: false,
                was_re_enriched_l4: true,
            };
        }
    }

    // 2. Single disk read + SHA-256 verification.
    let (source, content_hash) = match read_file_and_hash(&options.workspace_root, &df.rel_path) {
        Ok(pair) => pair,
        Err(err) => {
            return FileWorkOutcome::Issue {
                rel_path: df.rel_path.clone(),
                message: err.to_string(),
            };
        }
    };

    // Content hash matched even though mtime changed (e.g. git branch switch / `touch`).
    if let Some(row) = cache.and_then(|c| c.files.get(&df.rel_path))
        && let Some(mut snap) = try_load_file_snapshot(row, parser_id.as_str(), &content_hash)
    {
        let mut re_enriched = false;
        if run_l4 && (snap.layer4.is_none() || snap.layer4_context_hash != l4_ctx_hash) {
            if !lang_sem.requires_live_uast_for_l4() {
                let sem_ctx = SemanticFileContext {
                    rel_path: &df.rel_path,
                    file_name: &df.file_name,
                    source: Some(&source),
                    project_key,
                    project_packages: project_pkgs,
                    is_test: snap.layer3.is_test,
                };
                snap.layer4 = Some(enrich_file_layer4(lang_sem, None, None, &sem_ctx, &snap.layer3));
                snap.layer4_context_hash = l4_ctx_hash.to_owned();
                re_enriched = true;
            } else {
                // Fall through to full re-parse so bounded hook gets a live `&UastArena`.
                return parse_fresh_file(
                    options,
                    df,
                    &source,
                    content_hash,
                    parser.as_ref(),
                    parsers,
                    lang_sem,
                    owner_idx,
                    owner,
                    project_path,
                    project_key,
                    project_pkgs,
                    l4_ctx_hash,
                    run_l4,
                );
            }
        }
        let snapshot_json = if re_enriched {
            serialize_file_snapshot(options, &snap)
        } else {
            row.snapshot_json.clone()
        };
        return FileWorkOutcome::Ready {
            rel_path: df.rel_path.clone(),
            owner_idx,
            snapshot: Box::new(snap),
            entry: SnapshotRegistryEntry {
                relative_path: df.rel_path.clone(),
                content_hash,
                last_modified_utc: df.mtime_utc.clone(),
                size_bytes: df.size_bytes as i64,
                project_path,
                snapshot_json,
            },
            was_parsed: false,
            was_re_enriched_l4: re_enriched,
        };
    }

    // 3. Full single-pass parse -> UastArena -> Layer 3 (+ Layer 4) -> drop UastArena immediately.
    parse_fresh_file(
        options,
        df,
        &source,
        content_hash,
        parser.as_ref(),
        parsers,
        lang_sem,
        owner_idx,
        owner,
        project_path,
        project_key,
        project_pkgs,
        l4_ctx_hash,
        run_l4,
    )
}

#[allow(clippy::too_many_arguments)]
fn parse_fresh_file(
    options: &IndexOptions,
    df: &DiscoveredFile,
    source: &str,
    content_hash: String,
    parser: &dyn ce_parser_sdk::FileParser,
    parsers: &ParserRegistry,
    lang_sem: &dyn crate::semantics::LanguageSemantics,
    owner_idx: Option<usize>,
    owner: Option<&crate::ownership::ResolvedProject>,
    project_path: String,
    project_key: &str,
    project_pkgs: &[String],
    l4_ctx_hash: &str,
    run_l4: bool,
) -> FileWorkOutcome {
    let mut ctx = ParseContext::new(&df.rel_path, source).with_registry(parsers);
    if let Some(p) = owner {
        ctx = ctx
            .with_project_name(&p.name)
            .with_test_project(p.is_test);
    }

    let (arena, root) = match parser.parse_to_uast(&ctx) {
        Ok(pair) => pair,
        Err(err) => {
            return FileWorkOutcome::Issue {
                rel_path: df.rel_path.clone(),
                message: err.to_string(),
            };
        }
    };

    let is_test = owner.is_some_and(|p| p.is_test) || parser.is_test_file(&df.rel_path);
    let parser_id = parser.id();
    let l3 = extract_layer3_from_uast(
        &arena,
        root,
        &Layer3ExtractInput {
            rel_path: &df.rel_path,
            source,
            language: parser_id.as_str(),
            project_name: owner.map(|p| p.name.as_str()),
            is_test,
            runtime_family: parser.runtime_family(),
        },
        lang_sem,
    );

    let l4 = if run_l4 {
        let sem_ctx = SemanticFileContext {
            rel_path: &df.rel_path,
            file_name: &df.file_name,
            source: Some(source),
            project_key,
            project_packages: project_pkgs,
            is_test,
        };
        Some(enrich_file_layer4(
            lang_sem,
            Some(&arena),
            Some(root),
            &sem_ctx,
            &l3,
        ))
    } else {
        None
    };

    // Streaming memory guarantee: drop `UastArena` immediately once extraction completes.
    drop(arena);

    let snap = FileSnapshot {
        format_version: SNAPSHOT_FORMAT_VERSION,
        parser_id: parser_id.as_str().to_owned(),
        rel_path: df.rel_path.clone(),
        content_hash: content_hash.clone(),
        layer3: l3,
        layer4_context_hash: l4_ctx_hash.to_owned(),
        layer4: l4,
    };
    let snapshot_json = serialize_file_snapshot(options, &snap);

    FileWorkOutcome::Ready {
        rel_path: df.rel_path.clone(),
        owner_idx,
        snapshot: Box::new(snap),
        entry: SnapshotRegistryEntry {
            relative_path: df.rel_path.clone(),
            content_hash,
            last_modified_utc: df.mtime_utc.clone(),
            size_bytes: df.size_bytes as i64,
            project_path,
            snapshot_json,
        },
        was_parsed: true,
        was_re_enriched_l4: false,
    }
}

#[allow(clippy::too_many_arguments)]
fn merge_file_snapshot(
    rel_path: &str,
    owner_idx: Option<usize>,
    ownership: &OwnershipIndex,
    snap: FileSnapshot,
    run_l4: bool,
    syntax_struct: NodeIdx,
    semantic_struct: Option<NodeIdx>,
    graph: &mut WorkGraph,
    scratch: &mut AnalysisScratch,
) {
    let Some(file_node_idx) = graph.get_file(rel_path) else {
        return;
    };
    let owner_proj = owner_idx.map(|i| ownership.get(i));
    let owner_proj_node = owner_proj.and_then(|p| p.graph_node);
    let syntax_parent = owner_proj
        .and_then(|p| p.syntax_node)
        .unwrap_or(syntax_struct);
    let semantic_parent = owner_proj
        .and_then(|p| p.semantic_node)
        .or(semantic_struct);

    let l3 = snap.layer3;
    let family = l3.runtime_family;

    // Enrich typed Layer 1 `FileProps` with language, loc, namespace, test & owner project.
    if let NodeData::File(fp) = graph.data_mut(file_node_idx) {
        fp.language = l3.file_language.clone();
        fp.loc = l3.file_loc;
        fp.namespace = l3.file_namespace.clone();
        fp.is_test = l3.is_test;
        fp.project_name = owner_proj.map(|p| p.name.clone());
    }
    graph.set_owner(file_node_idx, Some(file_node_idx), owner_proj_node, family);

    // Rebase table: LocalNodeIdx(0) => file_node_idx; LocalNodeIdx(k+1) => inserted l3 node k.
    let mut l3_map: Vec<NodeIdx> = Vec::with_capacity(l3.nodes.len() + 1);
    l3_map.push(file_node_idx);

    for node in l3.nodes {
        let kind = node.kind();
        let (nidx, _) = graph.add_node_or_get(node);
        graph.set_owner(nidx, Some(file_node_idx), owner_proj_node, family);
        if matches!(
            kind,
            ce_ontology::NodeKind::Type | ce_ontology::NodeKind::Function
        ) {
            graph.add_edge(nidx, file_node_idx, RelationshipKind::DeclaredIn, EdgeData::None);
        }
        l3_map.push(nidx);
    }

    let resolve_local = |l: LocalNodeIdx| -> Option<NodeIdx> { l3_map.get(l.index()).copied() };

    for edge in l3.edges {
        if let (Some(from), Some(to)) = (resolve_local(edge.from), resolve_local(edge.to)) {
            graph.add_edge(from, to, edge.kind, edge.data);
            // Attach top-level Type/Function declarations under `ProjectSyntax`.
            if edge.from == LocalNodeIdx(0)
                && matches!(
                    graph.node(to).kind(),
                    ce_ontology::NodeKind::Type | ce_ontology::NodeKind::Function
                )
            {
                graph.add_edge(syntax_parent, to, RelationshipKind::Contains, EdgeData::None);
            }
        }
    }

    // Populate ephemeral `AnalysisScratch` (never stored on `NodeData`!).
    for uref in l3.unresolved_refs {
        if let Some(src) = resolve_local(uref.source) {
            scratch.unresolved_refs.push(ScratchUnresolvedRef {
                source: src,
                target_name: uref.target_name,
                receiver: uref.receiver,
                kind: uref.kind,
                line: uref.line,
                col: uref.col,
                runtime_family: family,
            });
        }
    }
    for vb in l3.var_bindings {
        if let Some(scope) = resolve_local(vb.scope) {
            scratch.var_bindings.push(VarBinding {
                scope,
                var_name: vb.var_name,
                type_name: vb.type_name,
            });
        }
    }
    for fp in l3.fn_params {
        if let Some(function) = resolve_local(fp.function) {
            scratch.fn_params.push(FnParamSignal {
                function,
                position: fp.position,
                name: fp.name,
                data_type: fp.data_type,
                nature: fp.nature,
            });
        }
    }
    for cs in l3.call_slices {
        if let Some(caller) = resolve_local(cs.caller) {
            scratch.call_slices.push(CallSliceSignal {
                caller,
                callee_name: cs.callee_name,
                receiver: cs.receiver,
                arg_index: cs.arg_index,
                raw_expr: cs.raw_expr,
                resolved_value: cs.resolved_value,
                role: cs.role,
                line: cs.line,
            });
        }
    }
    if !l3.consts.is_empty() {
        scratch.const_tables.insert(file_node_idx, l3.consts);
    }
    if !l3.config_kv.is_empty() {
        scratch.config_kv.insert(file_node_idx, l3.config_kv);
    }
    for (loc, hint) in l3.type_hints {
        if let Some(nidx) = resolve_local(loc) {
            scratch.type_hints.insert(nidx, hint);
        }
    }
    for (loc, hint) in l3.fn_hints {
        if let Some(nidx) = resolve_local(loc) {
            scratch.fn_hints.insert(nidx, hint);
        }
    }

    // Layer 4 merge (strictly skipped when `max_layer <= L3`).
    if run_l4 && let Some(l4) = snap.layer4 {
        let mut l4_map: Vec<NodeIdx> = Vec::with_capacity(l4.nodes.len());
        for node in l4.nodes {
            let kind = node.kind();
            let (nidx, inserted) = graph.add_node_or_get(node);
            if inserted {
                graph.set_owner(nidx, Some(file_node_idx), owner_proj_node, family);
            }
            if let Some(sp) = semantic_parent
                && matches!(
                    kind,
                    ce_ontology::NodeKind::Endpoint
                        | ce_ontology::NodeKind::EntryPoint
                        | ce_ontology::NodeKind::Ingress
                        | ce_ontology::NodeKind::ExternalService
                        | ce_ontology::NodeKind::ApiInUse
                        | ce_ontology::NodeKind::Database
                        | ce_ontology::NodeKind::DbSchema
                        | ce_ontology::NodeKind::Table
                        | ce_ontology::NodeKind::DataSet
                        | ce_ontology::NodeKind::Topic
                        | ce_ontology::NodeKind::Message
                        | ce_ontology::NodeKind::Cache
                        | ce_ontology::NodeKind::Job
                        | ce_ontology::NodeKind::Policy
                        | ce_ontology::NodeKind::Cloud
                        | ce_ontology::NodeKind::CloudService
                        | ce_ontology::NodeKind::CloudResource
                        | ce_ontology::NodeKind::Container
                        | ce_ontology::NodeKind::Pipeline
                        | ce_ontology::NodeKind::Document
                        | ce_ontology::NodeKind::Workload
                )
            {
                graph.add_edge(sp, nidx, RelationshipKind::Contains, EdgeData::None);
            }
            if let Some(pnode) = owner_proj_node
                && matches!(
                    kind,
                    ce_ontology::NodeKind::Endpoint
                        | ce_ontology::NodeKind::EntryPoint
                        | ce_ontology::NodeKind::ExternalService
                )
            {
                graph.add_edge(pnode, nidx, RelationshipKind::Contains, EdgeData::None);
            }
            l4_map.push(nidx);
        }

        let resolve_ref = |r: &SnapshotNodeRef, g: &WorkGraph| -> Option<NodeIdx> {
            match r {
                SnapshotNodeRef::File => Some(file_node_idx),
                SnapshotNodeRef::Layer3(l) => l3_map.get(l.index()).copied(),
                SnapshotNodeRef::Layer4(i) => l4_map.get(*i as usize).copied(),
                SnapshotNodeRef::ById(id) => g.get_by_id(id),
            }
        };

        for edge in l4.edges {
            if let (Some(from), Some(to)) = (resolve_ref(&edge.from, graph), resolve_ref(&edge.to, graph)) {
                graph.add_edge(from, to, edge.kind, edge.data);
            }
        }
        for uref in l4.unresolved_refs {
            if let Some(source) = resolve_ref(&uref.source, graph) {
                scratch.unresolved_refs.push(ScratchUnresolvedRef {
                    source,
                    target_name: uref.target_name,
                    receiver: uref.receiver,
                    kind: uref.kind,
                    line: uref.line,
                    col: None,
                    runtime_family: family,
                });
            }
        }
        for rm in l4.route_mounts {
            scratch.route_mounts.push(RouteMount {
                source_file: file_node_idx,
                target_hint: rm.target_hint,
                prefix: rm.prefix,
            });
        }
        if let Some(prefix) = l4.global_route_prefix
            && let Some(pnode) = owner_proj_node
        {
            scratch.global_route_prefixes.insert(pnode, prefix);
        }
        if let Some(hints) = l4.db_hints {
            scratch.file_db_hints.insert(file_node_idx, hints);
        }
    }
}

fn try_load_file_snapshot(
    row: &SnapshotRegistryEntry,
    expected_parser_id: &str,
    expected_hash: &str,
) -> Option<FileSnapshot> {
    if row.content_hash != expected_hash {
        return None;
    }
    let raw = row.snapshot_json.as_deref()?;
    let StoredSnapshot::File(snap) = serde_json::from_str::<StoredSnapshot>(raw).ok()? else {
        return None;
    };
    if snap.format_version != SNAPSHOT_FORMAT_VERSION || snap.parser_id != expected_parser_id {
        return None;
    }
    Some(*snap)
}

fn serialize_file_snapshot(options: &IndexOptions, snap: &FileSnapshot) -> Option<String> {
    if options.cache_snapshots {
        serde_json::to_string(&StoredSnapshot::File(Box::new(snap.clone()))).ok()
    } else {
        None
    }
}

fn untracked_entry(df: &DiscoveredFile, project_path: String) -> SnapshotRegistryEntry {
    SnapshotRegistryEntry {
        relative_path: df.rel_path.clone(),
        content_hash: df.cached_hash.clone().unwrap_or_default(),
        last_modified_utc: df.mtime_utc.clone(),
        size_bytes: df.size_bytes as i64,
        project_path,
        snapshot_json: None,
    }
}
