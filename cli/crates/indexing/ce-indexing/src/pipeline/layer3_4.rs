//! Phases 3 & 4 (Layers 3 & 4): Parallel streaming UAST file parsing, semantic enrichment,
//! and deterministic merge into `WorkGraph` + `AnalysisScratch`.

use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

use ce_ontology::{
    EdgeData, GraphNode, IssueSeverity, NodeData, NodeKind, OntologyLayer, ProjectSyntaxProps,
    RelationshipKind, ScanIssueProps,
};
use ce_parser_sdk::{ExtractionContext, ExtractionPolicy, ParseContext, ParserRegistry};
use ce_storage::FileRegistryEntry;
use rayon::prelude::*;

use crate::discovery::{read_file_and_hash, DiscoveredFile, DiscoveryResult};
use crate::extract::{extract_layer3_from_uast, Layer3ExtractInput};
use crate::graph::scratch::{
    AnalysisScratch, CallSliceSignal, DecoratorSiteSignal, FnParamSignal, ParamDecoratorSignal,
    RouteMount, ScratchUnresolvedRef, VarBinding,
};
use crate::graph::{NodeIdx, WorkGraph};
use crate::ids;
use crate::options::{IndexOptions, IndexStats};
use crate::ownership::OwnershipIndex;
use crate::progress::{ProgressPhase, ProgressTracker};
use crate::semantics::{enrich_file_layer4, SemanticFileContext, SemanticsRegistry};
use crate::snapshot::{FileSnapshot, LocalNodeIdx, SnapshotNodeRef};

pub(crate) enum FileWorkOutcome {
    Ready {
        rel_path: String,
        owner_idx: Option<usize>,
        snapshot: Box<FileSnapshot>,
        entry: FileRegistryEntry,
        syntax_errors: Vec<(u32, String)>,
    },
    UnparsedTracked {
        entry: FileRegistryEntry,
        tombstone_file: bool,
    },
    Issue {
        rel_path: String,
        language: &'static str,
        message: String,
    },
}

/// Runs streaming Layer 3 (and Layer 4 when `options.max_layer >= L4`) over all non-manifest files,
/// merges extractions into `graph` + `scratch` in strict sorted `rel_path` order, and returns
/// updated lightweight `file_registry` rows.
#[allow(clippy::too_many_arguments)]
pub fn run_layers_3_and_4(
    options: &IndexOptions,
    discovery: &DiscoveryResult,
    parsers: &ParserRegistry,
    semantics: &SemanticsRegistry,
    ownership: &mut OwnershipIndex,
    ws_idx: NodeIdx,
    graph: &mut WorkGraph,
    scratch: &mut AnalysisScratch,
    stats: &mut IndexStats,
    tracker: &ProgressTracker,
) -> Vec<FileRegistryEntry> {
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
    }

    let source_files: Vec<&DiscoveredFile> = discovery
        .files
        .iter()
        .filter(|f| {
            (!f.is_manifest || parsers.manifest_is_also_source(&f.rel_path))
                && graph
                    .get_file(&f.rel_path)
                    .is_some_and(|idx| graph.is_alive(idx))
        })
        .collect();

    let total_projects = ownership.projects().len();
    let mut files_by_project: Vec<Vec<&DiscoveredFile>> = vec![Vec::new(); total_projects];
    let mut unowned_files: Vec<&DiscoveredFile> = Vec::new();
    for df in source_files {
        if let Some((owner_idx, _)) = ownership.owner_of(&df.rel_path) {
            files_by_project[owner_idx].push(df);
        } else {
            unowned_files.push(df);
        }
    }

    let project_waves = topological_project_waves(ownership, graph);

    let total_files: usize = files_by_project.iter().map(Vec::len).sum::<usize>()
        + unowned_files.len();
    let parsed_counter = AtomicUsize::new(0);
    let completed_projects_hint = AtomicUsize::new(0);
    // Serialize `(completed_projects, completed_milestone_files)` assignment together with
    // `tracker.report_milestone(...)` so parallel wave workers never log `8/47` before `7/47`
    // and milestone percentages advance proportionally with completed projects.
    let milestone_state: Mutex<(usize, usize)> = Mutex::new((0, 0));
    let emit_project_milestone = |proj_name: &str, proj_file_count: usize| {
        let file_word = if proj_file_count == 1 { "file" } else { "files" };
        let Ok(mut state) = milestone_state.lock() else {
            return;
        };
        state.0 += 1;
        state.1 += proj_file_count;
        let proj_num = state.0;
        let milestone_files = state.1;
        completed_projects_hint.store(proj_num, Ordering::Relaxed);
        let frac = if total_files > 0 {
            milestone_files as f32 / total_files as f32
        } else if total_projects > 0 {
            proj_num as f32 / total_projects as f32
        } else {
            1.0
        };
        tracker.report_milestone(
            ProgressPhase::Layer3_4,
            frac,
            Some(proj_name),
            proj_num,
            total_projects,
            format!(
                "Scanning project {proj_num}/{total_projects}: {proj_name} ({proj_file_count} {file_word})..."
            ),
        );
    };
    let mut registry_entries: Vec<FileRegistryEntry> = Vec::with_capacity(total_files);
    let mut issue_seq: u32 = 0;

    // Schedule genuinely large files (>= 128 KiB) first by descending size (LPT) so generated
    // monoliths never become tail stragglers, while keeping normal source files in strict
    // `rel_path` order so Rayon splits contiguous directory ranges across workers (preserving
    // sequential filesystem/page-cache locality on both SSDs and rotational HDDs).
    const LPT_LARGE_FILE_THRESHOLD_BYTES: u64 = 128 * 1024;
    for proj_files in &mut files_by_project {
        proj_files.sort_by(|a, b| {
            let a_large = a.size_bytes >= LPT_LARGE_FILE_THRESHOLD_BYTES;
            let b_large = b.size_bytes >= LPT_LARGE_FILE_THRESHOLD_BYTES;
            b_large
                .cmp(&a_large)
                .then_with(|| {
                    if a_large {
                        b.size_bytes.cmp(&a.size_bytes)
                    } else {
                        std::cmp::Ordering::Equal
                    }
                })
                .then_with(|| a.rel_path.cmp(&b.rel_path))
        });
    }

    // Cap each parallel wave-chunk / sub-batch to 1,024 files so small and large projects
    // overlap Rayon parsing with incremental graph merging (bounded channel backpressure) while
    // keeping peak `FileSnapshot` RAM strictly bounded.
    const WAVE_CHUNK_FILE_BUDGET: usize = 1024;

    enum MergeWork {
        Owned(Vec<FileWorkOutcome>),
        Unowned(Vec<FileWorkOutcome>),
    }

    let ownership_ref: &OwnershipIndex = &*ownership;
    let (tx, rx) = std::sync::mpsc::sync_channel::<MergeWork>(3);
    std::thread::scope(|s| {
        s.spawn({
            let tx = tx;
            let ownership = ownership_ref;
            let files_by_project = &files_by_project;
            let project_waves = &project_waves;
            let tracker = tracker;
            let parsed_counter = &parsed_counter;
            let completed_projects_hint = &completed_projects_hint;
            let emit_project_milestone = &emit_project_milestone;
            let mut unowned_files = unowned_files;
            move || {
                for wave in project_waves {
                    let mut cursor = 0usize;
                    while cursor < wave.len() {
                        let chunk_start = cursor;
                        let mut chunk_files = 0usize;
                        while cursor < wave.len() {
                            let fcount = files_by_project[wave[cursor]].len();
                            if cursor > chunk_start && chunk_files + fcount > WAVE_CHUNK_FILE_BUDGET
                            {
                                break;
                            }
                            chunk_files += fcount;
                            cursor += 1;
                        }
                        let chunk = &wave[chunk_start..cursor];

                        if chunk.len() == 1 {
                            let proj_idx = chunk[0];
                            let proj_name = ownership.get(proj_idx).name.clone();
                            let proj_files = &files_by_project[proj_idx];
                            let proj_file_count = proj_files.len();
                            let file_word = if proj_file_count == 1 { "file" } else { "files" };
                            if proj_file_count == 0 {
                                emit_project_milestone(proj_name.as_str(), 0);
                                continue;
                            }
                            let proj_done = AtomicUsize::new(0);
                            let proj_name_ref = proj_name.as_str();
                            let proj_num_hint =
                                completed_projects_hint.load(Ordering::Relaxed) + 1;
                            let parse_one = |df: &&DiscoveredFile| -> FileWorkOutcome {
                                let outcome = process_one_file(
                                    options,
                                    discovery,
                                    df,
                                    parsers,
                                    semantics,
                                    ownership,
                                    has_projects,
                                    run_l4,
                                );
                                let done_files = parsed_counter.fetch_add(1, Ordering::Relaxed) + 1;
                                let done_in_proj = proj_done.fetch_add(1, Ordering::Relaxed) + 1;
                                if total_files > 0 {
                                    let frac = done_files as f32 / total_files as f32;
                                    tracker.report_subprogress(
                                        ProgressPhase::Layer3_4,
                                        frac,
                                        Some(proj_name_ref),
                                        proj_num_hint,
                                        total_projects,
                                        || {
                                            format!(
                                                "Scanning project {proj_num_hint}/{total_projects}: {proj_name_ref} ({done_in_proj}/{proj_file_count} {file_word})..."
                                            )
                                        },
                                    );
                                }
                                outcome
                            };

                            if proj_file_count <= WAVE_CHUNK_FILE_BUDGET {
                                let mut proj_outcomes: Vec<FileWorkOutcome> =
                                    if proj_file_count == 1 {
                                        vec![parse_one(&proj_files[0])]
                                    } else {
                                        proj_files.par_iter().map(parse_one).collect()
                                    };
                                proj_outcomes.sort_by(|a, b| outcome_path(a).cmp(outcome_path(b)));
                                emit_project_milestone(proj_name_ref, proj_file_count);
                                let _ = tx.send(MergeWork::Owned(proj_outcomes));
                            } else {
                                // Stream huge single projects in deterministic `rel_path` slices
                                // so merging overlaps Rayon parsing instead of blocking until EOF.
                                let mut rel_sorted = proj_files.clone();
                                rel_sorted.sort_by(|a, b| a.rel_path.cmp(&b.rel_path));
                                for slice in rel_sorted.chunks(WAVE_CHUNK_FILE_BUDGET) {
                                    let mut lpt_slice = slice.to_vec();
                                    lpt_slice.sort_by(|a, b| {
                                        let a_large = a.size_bytes >= LPT_LARGE_FILE_THRESHOLD_BYTES;
                                        let b_large = b.size_bytes >= LPT_LARGE_FILE_THRESHOLD_BYTES;
                                        b_large
                                            .cmp(&a_large)
                                            .then_with(|| {
                                                if a_large {
                                                    b.size_bytes.cmp(&a.size_bytes)
                                                } else {
                                                    std::cmp::Ordering::Equal
                                                }
                                            })
                                            .then_with(|| a.rel_path.cmp(&b.rel_path))
                                    });
                                    let mut sub_outcomes: Vec<FileWorkOutcome> =
                                        lpt_slice.par_iter().map(parse_one).collect();
                                    sub_outcomes
                                        .sort_by(|a, b| outcome_path(a).cmp(outcome_path(b)));
                                    let _ = tx.send(MergeWork::Owned(sub_outcomes));
                                }
                                emit_project_milestone(proj_name_ref, proj_file_count);
                            }
                        } else {
                            let chunk_results: Vec<Vec<FileWorkOutcome>> = chunk
                                .par_iter()
                                .map(|&proj_idx| {
                                    let proj_name = ownership.get(proj_idx).name.as_str();
                                    let proj_files = &files_by_project[proj_idx];
                                    let proj_file_count = proj_files.len();
                                    let file_word =
                                        if proj_file_count == 1 { "file" } else { "files" };

                                    let mut proj_outcomes: Vec<FileWorkOutcome> = if proj_file_count
                                        == 0
                                    {
                                        Vec::new()
                                    } else if proj_file_count == 1 {
                                        let out = process_one_file(
                                            options,
                                            discovery,
                                            proj_files[0],
                                            parsers,
                                            semantics,
                                            ownership,
                                            has_projects,
                                            run_l4,
                                        );
                                        let done_files =
                                            parsed_counter.fetch_add(1, Ordering::Relaxed) + 1;
                                        if total_files > 0 {
                                            let frac = done_files as f32 / total_files as f32;
                                            tracker.report_subprogress(
                                                ProgressPhase::Layer3_4,
                                                frac,
                                                Some(proj_name),
                                                completed_projects_hint.load(Ordering::Relaxed) + 1,
                                                total_projects,
                                                || {
                                                    format!(
                                                        "Scanning project {proj_name} (1/1 {file_word})..."
                                                    )
                                                },
                                            );
                                        }
                                        vec![out]
                                    } else {
                                        let proj_done = AtomicUsize::new(0);
                                        proj_files
                                            .par_iter()
                                            .map(|df| {
                                                let out = process_one_file(
                                                    options,
                                                    discovery,
                                                    df,
                                                    parsers,
                                                    semantics,
                                                    ownership,
                                                    has_projects,
                                                    run_l4,
                                                );
                                                let done_files = parsed_counter
                                                    .fetch_add(1, Ordering::Relaxed)
                                                    + 1;
                                                let done_in_proj =
                                                    proj_done.fetch_add(1, Ordering::Relaxed) + 1;
                                                if total_files > 0 {
                                                    let frac =
                                                        done_files as f32 / total_files as f32;
                                                    tracker.report_subprogress(
                                                        ProgressPhase::Layer3_4,
                                                        frac,
                                                        Some(proj_name),
                                                        completed_projects_hint
                                                            .load(Ordering::Relaxed)
                                                            + 1,
                                                        total_projects,
                                                        || {
                                                            format!(
                                                                "Scanning project {proj_name} ({done_in_proj}/{proj_file_count} {file_word})..."
                                                            )
                                                        },
                                                    );
                                                }
                                                out
                                            })
                                            .collect()
                                    };

                                    proj_outcomes
                                        .sort_by(|a, b| outcome_path(a).cmp(outcome_path(b)));
                                    emit_project_milestone(proj_name, proj_file_count);
                                    proj_outcomes
                                })
                                .collect();

                            for proj_outcomes in chunk_results {
                                if !proj_outcomes.is_empty() {
                                    let _ = tx.send(MergeWork::Owned(proj_outcomes));
                                }
                            }
                        }
                    }
                }

                if !unowned_files.is_empty() {
                    let unowned_count = unowned_files.len();
                    let file_word = if unowned_count == 1 { "file" } else { "files" };
                    if total_projects == 0 {
                        tracker.report_milestone(
                            ProgressPhase::Layer3_4,
                            0.0,
                            None,
                            0,
                            unowned_count,
                            format!("Scanning workspace ({unowned_count} {file_word})..."),
                        );
                    }
                    let unowned_done = AtomicUsize::new(0);
                    let parse_unowned = |df: &&DiscoveredFile| -> FileWorkOutcome {
                        let outcome = process_one_file(
                            options,
                            discovery,
                            df,
                            parsers,
                            semantics,
                            ownership,
                            has_projects,
                            run_l4,
                        );
                        let done_files = parsed_counter.fetch_add(1, Ordering::Relaxed) + 1;
                        let done_here = unowned_done.fetch_add(1, Ordering::Relaxed) + 1;
                        if total_files > 0 {
                            let frac = done_files as f32 / total_files as f32;
                            tracker.report_subprogress(
                                ProgressPhase::Layer3_4,
                                frac,
                                None,
                                done_here,
                                unowned_count,
                                || {
                                    format!(
                                        "Scanning workspace ({done_here}/{unowned_count} {file_word})..."
                                    )
                                },
                            );
                        }
                        outcome
                    };

                    if unowned_count <= WAVE_CHUNK_FILE_BUDGET {
                        unowned_files.sort_by(|a, b| {
                            b.size_bytes
                                .cmp(&a.size_bytes)
                                .then_with(|| a.rel_path.cmp(&b.rel_path))
                        });
                        let mut unowned_outcomes: Vec<FileWorkOutcome> = if unowned_count == 1 {
                            vec![parse_unowned(&unowned_files[0])]
                        } else {
                            unowned_files.par_iter().map(parse_unowned).collect()
                        };
                        unowned_outcomes.sort_by(|a, b| outcome_path(a).cmp(outcome_path(b)));
                        let _ = tx.send(MergeWork::Unowned(unowned_outcomes));
                    } else {
                        unowned_files.sort_by(|a, b| a.rel_path.cmp(&b.rel_path));
                        for slice in unowned_files.chunks(WAVE_CHUNK_FILE_BUDGET) {
                            let mut lpt_slice = slice.to_vec();
                            lpt_slice.sort_by(|a, b| {
                                let a_large = a.size_bytes >= LPT_LARGE_FILE_THRESHOLD_BYTES;
                                let b_large = b.size_bytes >= LPT_LARGE_FILE_THRESHOLD_BYTES;
                                b_large
                                    .cmp(&a_large)
                                    .then_with(|| {
                                        if a_large {
                                            b.size_bytes.cmp(&a.size_bytes)
                                        } else {
                                            std::cmp::Ordering::Equal
                                        }
                                    })
                                    .then_with(|| a.rel_path.cmp(&b.rel_path))
                            });
                            let mut sub_outcomes: Vec<FileWorkOutcome> =
                                lpt_slice.par_iter().map(parse_unowned).collect();
                            sub_outcomes.sort_by(|a, b| outcome_path(a).cmp(outcome_path(b)));
                            let _ = tx.send(MergeWork::Unowned(sub_outcomes));
                        }
                    }
                }
            }
        });

        while let Ok(work) = rx.recv() {
            match work {
                MergeWork::Owned(outcomes) => {
                    merge_outcomes_batch(
                        outcomes,
                        ownership_ref,
                        run_l4,
                        syntax_struct,
                        semantic_struct,
                        graph,
                        scratch,
                        stats,
                        &mut registry_entries,
                        &mut issue_seq,
                    );
                }
                MergeWork::Unowned(outcomes) => {
                    let parsed_before = stats.files_parsed;
                    merge_outcomes_batch(
                        outcomes,
                        ownership_ref,
                        run_l4,
                        syntax_struct,
                        semantic_struct,
                        graph,
                        scratch,
                        stats,
                        &mut registry_entries,
                        &mut issue_seq,
                    );
                    stats.unowned_files_parsed +=
                        stats.files_parsed.saturating_sub(parsed_before);
                }
            }
        }
    });

    // Promote large pure-library Rust crates (`src/lib.rs` >= 1500 LOC) to `architectural_subsystem`.
    let rust_lib_locs: Vec<(NodeIdx, u32)> = graph
        .collect_kind(NodeKind::File)
        .into_iter()
        .filter_map(|fidx| {
            let path = graph.node(fidx).path.as_deref()?;
            if (path == "src/lib.rs" || path.ends_with("/src/lib.rs"))
                && let NodeData::File(fp) = &graph.node(fidx).data
                && fp.loc >= 1500
                && let Some(pidx) = graph.owner_project(fidx)
            {
                return Some((pidx, fp.loc));
            }
            None
        })
        .collect();
    for (pidx, _) in rust_lib_locs {
        if let NodeData::Project(pp) = graph.data_mut(pidx)
            && pp.ecosystem.eq_ignore_ascii_case("rust")
            && !pp.is_test
            && pp.role.eq_ignore_ascii_case("Library")
        {
            pp.architectural_subsystem = Some("true".to_owned());
        }
    }

    registry_entries
}

pub(crate) fn outcome_path(o: &FileWorkOutcome) -> &str {
    match o {
        FileWorkOutcome::Ready { rel_path, .. } => rel_path,
        FileWorkOutcome::UnparsedTracked { entry, .. } => &entry.relative_path,
        FileWorkOutcome::Issue { rel_path, .. } => rel_path,
    }
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn process_one_file(
    options: &IndexOptions,
    discovery: &DiscoveryResult,
    df: &DiscoveredFile,
    parsers: &ParserRegistry,
    semantics: &SemanticsRegistry,
    ownership: &OwnershipIndex,
    has_projects: bool,
    run_l4: bool,
) -> FileWorkOutcome {
    let owner_pair = ownership.owner_of(&df.rel_path);
    let owner_idx = owner_pair.map(|(i, _)| i);
    let owner = owner_pair.map(|(_, p)| p);
    let project_path = owner.map(|p| p.rel_dir.clone()).unwrap_or_default();

    if df.is_oversized || is_non_semantic_artifact(&df.rel_path, &df.file_name) {
        return FileWorkOutcome::UnparsedTracked {
            entry: untracked_entry(df, project_path),
            tombstone_file: false,
        };
    }

    let Some(parser) = ownership.dispatch_file_parser(&df.rel_path, owner, parsers) else {
        return FileWorkOutcome::UnparsedTracked {
            entry: untracked_entry(df, project_path),
            tombstone_file: false,
        };
    };

    if parsers.should_skip_file(&df.rel_path, parser.as_ref()) {
        return FileWorkOutcome::UnparsedTracked {
            entry: untracked_entry(df, project_path),
            tombstone_file: true,
        };
    }

    let extract_ctx = ExtractionContext {
        rel_path: &df.rel_path,
        file_name: &df.file_name,
        is_test_project: owner.is_some_and(|p| p.is_test),
        is_test_file: parser.is_test_file(&df.rel_path)
            || ce_semantics::is_generic_test_dir(&df.rel_path),
        is_project_config: parsers.is_known_config_file(&df.file_name),
    };
    let policy = parser.extraction_policy(&extract_ctx);
    let may_sniff_k8s_yaml = parser.id().as_str() == "yaml"
        && !extract_ctx.is_test()
        && !ce_semantics::is_docs_or_example_dir(&df.rel_path);
    if policy.is_empty() && !may_sniff_k8s_yaml {
        return FileWorkOutcome::UnparsedTracked {
            entry: untracked_entry(df, project_path),
            tombstone_file: false,
        };
    }
    if owner.is_none() && has_projects && !options.index_unowned_files {
        let is_unowned_infra = policy == ExtractionPolicy::INFRA_DECLARATIVE
            || (parser.id().as_str() == "yaml"
                && !ce_semantics::is_generic_test_dir(&df.rel_path)
                && !ce_semantics::is_docs_or_example_dir(&df.rel_path));
        if !is_unowned_infra {
            return FileWorkOutcome::UnparsedTracked {
                entry: untracked_entry(df, project_path),
                tombstone_file: false,
            };
        }
    }
    let is_test = extract_ctx.is_test();

    let parser_id = parser.id();
    let lang_sem = semantics.get(parser_id);
    let project_key = owner.map(|p| p.name.as_str()).unwrap_or("default");
    let project_pkgs: &[String] = owner.map(|p| p.packages.as_slice()).unwrap_or(&[]);

    // Single disk read + SHA-256 content hash (used for `file_registry` and intent preservation).
    let (source, content_hash) = match read_file_and_hash(&options.workspace_root, &df.rel_path) {
        Ok(pair) => pair,
        Err(err) => {
            return FileWorkOutcome::Issue {
                rel_path: df.rel_path.clone(),
                language: parser_id.as_str(),
                message: err.to_string(),
            };
        }
    };

    if parsers.should_skip_content(&source, parser.as_ref()) {
        return FileWorkOutcome::UnparsedTracked {
            entry: FileRegistryEntry {
                relative_path: df.rel_path.clone(),
                content_hash,
                last_modified_utc: df.mtime_utc.clone(),
                size_bytes: df.size_bytes as i64,
                project_path,
            },
            tombstone_file: true,
        };
    }

    // Content-sniff generic `.yaml`/`.yml` files that are actually Kubernetes manifests
    // (top-level `apiVersion:` + `kind:`) outside conventional `k8s/` folders.
    let (eff_parser, eff_lang_sem, eff_policy) = if parser_id.as_str() == "yaml"
        && let Some(k8s_parser) = parsers.get_file_parser(ce_parser_sdk::ParserId("kubernetes"))
        && k8s_parser.matches_content(&df.rel_path, &source)
    {
        (
            k8s_parser.as_ref(),
            semantics.get(k8s_parser.id()),
            k8s_parser.extraction_policy(&extract_ctx),
        )
    } else {
        (parser.as_ref(), lang_sem, policy)
    };
    if eff_policy.is_empty() {
        return FileWorkOutcome::UnparsedTracked {
            entry: FileRegistryEntry {
                relative_path: df.rel_path.clone(),
                content_hash,
                last_modified_utc: df.mtime_utc.clone(),
                size_bytes: df.size_bytes as i64,
                project_path,
            },
            tombstone_file: false,
        };
    }

    // Full single-pass parse -> UastArena -> Layer 3 (+ Layer 4) -> drop UastArena immediately.
    let mut outcome = parse_fresh_file(
        df,
        discovery,
        &source,
        content_hash,
        eff_parser,
        parsers,
        eff_lang_sem,
        owner_idx,
        owner,
        has_projects,
        project_path,
        project_key,
        project_pkgs,
        is_test,
        eff_policy,
        run_l4,
    );
    if let FileWorkOutcome::Ready {
        ref mut snapshot, ..
    } = outcome
        && is_generated_source_header(&source)
    {
        snapshot.layer3.is_generated = true;
    }
    outcome
}

#[allow(clippy::too_many_arguments)]
fn parse_fresh_file(
    df: &DiscoveredFile,
    discovery: &DiscoveryResult,
    source: &str,
    content_hash: String,
    parser: &dyn ce_parser_sdk::FileParser,
    parsers: &ParserRegistry,
    lang_sem: &dyn crate::semantics::LanguageSemantics,
    owner_idx: Option<usize>,
    owner: Option<&crate::ownership::ResolvedProject>,
    has_projects: bool,
    project_path: String,
    project_key: &str,
    project_pkgs: &[String],
    is_test: bool,
    policy: ExtractionPolicy,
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
                language: parser.id().as_str(),
                message: err.to_string(),
            };
        }
    };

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
            policy,
        },
        lang_sem,
    );

    let mut l4 = if run_l4 {
        let produced_pkgs: &[String] = owner
            .map(|p| p.produced_packages.as_slice())
            .unwrap_or(&[]);
        let owner_is_example_proj =
            owner.is_some_and(|p| ce_semantics::is_docs_or_example_dir(&p.rel_dir));
        let is_nested_example_file = (owner.is_some() || has_projects)
            && !owner_is_example_proj
            && ce_semantics::is_docs_or_example_dir(&df.rel_path);
        let sem_ctx = SemanticFileContext {
            rel_path: &df.rel_path,
            file_name: &df.file_name,
            source: Some(source),
            project_key,
            project_packages: project_pkgs,
            produced_packages: produced_pkgs,
            is_test: is_test || is_nested_example_file,
        };
        let mut out = enrich_file_layer4(
            lang_sem,
            Some(&arena),
            Some(root),
            &sem_ctx,
            &l3,
        );
        if !discovery.custom_detectors.is_empty() {
            crate::semantics::apply_custom_detectors_layer4(
                &discovery.custom_detectors,
                parser_id.as_str(),
                &sem_ctx,
                &l3,
                &mut out,
            );
        }
        crate::semantics::filter_placeholder_topics(&discovery.placeholder_topics, &mut out);
        Some(out)
    } else {
        None
    };

    let _ = &mut l4;
    let mut syntax_errors: Vec<(u32, String)> = Vec::new();
    let mut seen_lines: rustc_hash::FxHashSet<u32> = rustc_hash::FxHashSet::default();
    for (line, _col, msg) in &arena.syntax_errors {
        // `UastArena::syntax_errors` already stores 1-based line numbers from
        // `collect_tree_syntax_errors` / `splice_from_window`.
        let line_1 = (*line).max(1);
        if seen_lines.insert(line_1) {
            syntax_errors.push((line_1, msg.clone()));
        }
    }

    // Streaming memory guarantee: drop `UastArena` immediately once extraction completes.
    drop(arena);

    let snap = FileSnapshot {
        parser_id: parser_id.as_str().to_owned(),
        rel_path: df.rel_path.clone(),
        content_hash: content_hash.clone(),
        layer3: l3,
        layer4: l4,
    };

    FileWorkOutcome::Ready {
        rel_path: df.rel_path.clone(),
        owner_idx,
        snapshot: Box::new(snap),
        entry: FileRegistryEntry {
            relative_path: df.rel_path.clone(),
            content_hash,
            last_modified_utc: df.mtime_utc.clone(),
            size_bytes: df.size_bytes as i64,
            project_path,
        },
        syntax_errors,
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
    let _ = syntax_struct;
    let project_syntax_node = owner_proj.and_then(|p| p.syntax_node);
    let semantic_parent = semantic_struct;

    let l3 = snap.layer3;
    let family = l3.runtime_family;

    // Enrich typed Layer 1 `FileProps` with language, loc, namespace, test, generated & owner project.
    if let NodeData::File(fp) = graph.data_mut(file_node_idx) {
        fp.language = l3.file_language.clone();
        fp.loc = l3.file_loc;
        fp.namespace = l3.file_namespace.clone();
        fp.is_test = l3.is_test;
        fp.is_generated = l3.is_generated;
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
            ce_ontology::NodeKind::Type
                | ce_ontology::NodeKind::Function
                | ce_ontology::NodeKind::Member
                | ce_ontology::NodeKind::Scope
                | ce_ontology::NodeKind::CallLiteral
                | ce_ontology::NodeKind::CallArgument
                | ce_ontology::NodeKind::Parameter
        ) {
            graph.add_edge(nidx, file_node_idx, RelationshipKind::DeclaredIn, EdgeData::None);
        }
        l3_map.push(nidx);
    }

    let resolve_local = |l: LocalNodeIdx| -> Option<NodeIdx> { l3_map.get(l.index()).copied() };

    for edge in l3.edges {
        if let (Some(from), Some(to)) = (resolve_local(edge.from), resolve_local(edge.to)) {
            if edge.from == LocalNodeIdx(0) {
                let to_kind = graph.node(to).kind();
                // Strict v1 ontology: `File` does not emit `CONTAINS`/`DECLARES_TYPE`/`HAS_MEMBER`
                // to syntax children or `PASSES_LITERAL`/`PASSES_ARGUMENT` directly; top-level
                // Type/Function/Member nodes attach under `ProjectSyntax -[:CONTAINS]-> ...` and
                // point back to `File` via `DECLARED_IN`.
                if matches!(
                    to_kind,
                    ce_ontology::NodeKind::Type
                        | ce_ontology::NodeKind::Function
                        | ce_ontology::NodeKind::Member
                ) && matches!(
                    edge.kind,
                    RelationshipKind::Contains
                        | RelationshipKind::DeclaresType
                        | RelationshipKind::HasMember
                ) {
                    if let Some(ps) = project_syntax_node {
                        graph.add_edge(ps, to, RelationshipKind::Contains, EdgeData::None);
                    }
                    continue;
                }
                if matches!(
                    edge.kind,
                    RelationshipKind::PassesLiteral | RelationshipKind::PassesArgument
                ) {
                    continue;
                }
            }
            graph.add_edge(from, to, edge.kind, edge.data);
        }
    }

    // Populate ephemeral `AnalysisScratch` (never stored on `NodeData`!).
    for uref in l3.unresolved_refs {
        if let Some(src) = resolve_local(uref.source) {
            if let Some(cp) = uref.call_props {
                scratch.call_site_props.insert(
                    (src, uref.line, uref.col, uref.target_name.clone()),
                    cp,
                );
            }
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
    if !l3.semantics.imported_symbol_sources.is_empty() {
        scratch
            .file_imported_symbols
            .insert(file_node_idx, l3.semantics.imported_symbol_sources);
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
    for dec in l3.semantics.decorators {
        if let Some(target) = resolve_local(dec.target) {
            let owner = resolve_local(dec.owner);
            let args = dec
                .args
                .into_iter()
                .map(|a| {
                    if let Some(sv) = a.string_value {
                        format!("\"{sv}\"")
                    } else {
                        a.raw
                    }
                })
                .collect();
            scratch.decorator_sites.push(DecoratorSiteSignal {
                target,
                owner,
                name: dec.name,
                args,
                is_type_level: dec.is_type_level,
                line: dec.line,
            });
        }
    }
    for pd in l3.param_decorators {
        if let Some(function) = resolve_local(pd.function) {
            scratch.param_decorators.push(ParamDecoratorSignal {
                function,
                param_pos: pd.param_pos,
                param_name: pd.param_name,
                param_type: pd.param_type,
                decorator_name: pd.decorator_name,
                arg0: pd.arg0,
                line: pd.line,
            });
        }
    }
    if !l3.provenance.is_empty() {
        for (owner_loc, var_name, expr) in l3.provenance.var_defs {
            if let Some(owner) = resolve_local(owner_loc) {
                scratch.provenance.var_defs.push((owner, var_name, expr));
            }
        }
        for (fn_loc, expr) in l3.provenance.return_exprs {
            if let Some(fn_idx) = resolve_local(fn_loc) {
                scratch.provenance.return_exprs.push((fn_idx, expr));
            }
        }
        for (writer_loc, field_name, expr) in l3.provenance.field_writes {
            if let Some(writer) = resolve_local(writer_loc) {
                scratch
                    .provenance
                    .field_writes
                    .push((writer, field_name, expr));
            }
        }
        for pc in l3.provenance.call_sites {
            if let Some(caller) = resolve_local(pc.caller) {
                scratch
                    .provenance
                    .call_sites
                    .push(crate::provenance::ProvenanceCall {
                        caller,
                        line: pc.line,
                        receiver: pc.receiver,
                        callee: pc.callee,
                        args: pc.args,
                        is_ctor: pc.is_ctor,
                    });
            }
        }
    }

    // Layer 4 merge (strictly skipped when `max_layer <= L3`).
    if run_l4 && let Some(l4) = snap.layer4 {
        let mut l4_map: Vec<NodeIdx> = Vec::with_capacity(l4.nodes.len());
        let fn_spans: Vec<(NodeIdx, u32, u32)> = l3_map
            .iter()
            .skip(1)
            .filter_map(|&nidx| match &graph.node(nidx).data {
                NodeData::Function(fp) if !fp.is_module_init && fp.start_line > 0 => {
                    Some((nidx, fp.start_line, fp.end_line.max(fp.start_line)))
                }
                _ => None,
            })
            .collect();
        let mut l4_fn_service_calls: rustc_hash::FxHashSet<(u32, String)> =
            rustc_hash::FxHashSet::default();
        let mut l4_fn_service_targets: rustc_hash::FxHashSet<NodeIdx> =
            rustc_hash::FxHashSet::default();
        let mut l4_fn_service_urls: rustc_hash::FxHashSet<String> =
            rustc_hash::FxHashSet::default();
        let mut l4_fn_service_hosts: rustc_hash::FxHashSet<String> =
            rustc_hash::FxHashSet::default();
        for mut node in l4.nodes {
            if let NodeData::File(ref fp_patch) = node.data {
                if fp_patch.directive.is_some()
                    && let NodeData::File(existing_fp) = graph.data_mut(file_node_idx)
                {
                    existing_fp.directive = fp_patch.directive.clone();
                }
                l4_map.push(file_node_idx);
                continue;
            }
            if let NodeData::Endpoint(ref ep) = node.data
                && !ep.is_spec_contract
                && ep.route.contains('{')
                && let Some(existing_idx) = graph.get_by_id(&node.id)
                && graph.node(existing_idx).file_path.as_deref() != Some(rel_path)
            {
                node.id = format!("{}@{rel_path}", node.id);
            }
            if let Some(existing_idx) = graph.get_by_id(&node.id) {
                merge_existing_l4_node(graph.data_mut(existing_idx), node.data);
                l4_map.push(existing_idx);
                continue;
            }
            let kind = node.kind();
            let (nidx, inserted) = graph.add_node_or_get(node);
            if inserted {
                graph.set_owner(nidx, Some(file_node_idx), owner_proj_node, family);
            }
            if let Some(sp) = semantic_parent
                && matches!(
                    kind,
                    ce_ontology::NodeKind::Endpoint
                        | ce_ontology::NodeKind::Ingress
                        | ce_ontology::NodeKind::ExternalService
                        | ce_ontology::NodeKind::ApiInUse
                        | ce_ontology::NodeKind::Capability
                        | ce_ontology::NodeKind::Database
                        | ce_ontology::NodeKind::Table
                        | ce_ontology::NodeKind::Procedure
                        | ce_ontology::NodeKind::Query
                        | ce_ontology::NodeKind::DataSet
                        | ce_ontology::NodeKind::Topic
                        | ce_ontology::NodeKind::Message
                        | ce_ontology::NodeKind::Cache
                        | ce_ontology::NodeKind::Transaction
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
            if matches!(
                kind,
                ce_ontology::NodeKind::Query
                    | ce_ontology::NodeKind::EntryPoint
                    | ce_ontology::NodeKind::Endpoint
                    | ce_ontology::NodeKind::Database
                    | ce_ontology::NodeKind::DbSchema
                    | ce_ontology::NodeKind::Table
                    | ce_ontology::NodeKind::Procedure
                    | ce_ontology::NodeKind::ExternalService
                    | ce_ontology::NodeKind::Cloud
                    | ce_ontology::NodeKind::CloudService
                    | ce_ontology::NodeKind::CloudResource
                    | ce_ontology::NodeKind::ApiInUse
                    | ce_ontology::NodeKind::Capability
                    | ce_ontology::NodeKind::Topic
                    | ce_ontology::NodeKind::Message
                    | ce_ontology::NodeKind::Cache
                    | ce_ontology::NodeKind::Transaction
                    | ce_ontology::NodeKind::Policy
                    | ce_ontology::NodeKind::Job
            ) {
                graph.add_edge(nidx, file_node_idx, RelationshipKind::DeclaredIn, EdgeData::None);
            }
            if matches!(
                kind,
                ce_ontology::NodeKind::Endpoint | ce_ontology::NodeKind::ExternalService
            ) && let Some(pnode) = owner_proj_node
            {
                graph.add_edge(nidx, pnode, RelationshipKind::DeclaredIn, EdgeData::None);
            }
            if matches!(kind, ce_ontology::NodeKind::Function | ce_ontology::NodeKind::Type)
                && let Some(ps) = project_syntax_node
            {
                graph.add_edge(ps, nidx, RelationshipKind::Contains, EdgeData::None);
                graph.add_edge(nidx, file_node_idx, RelationshipKind::DeclaredIn, EdgeData::None);
            } else if kind == ce_ontology::NodeKind::Type {
                graph.add_edge(nidx, file_node_idx, RelationshipKind::DeclaredIn, EdgeData::None);
            }
            if kind == ce_ontology::NodeKind::Member {
                if let Some(ps) = project_syntax_node {
                    graph.add_edge(ps, nidx, RelationshipKind::Contains, EdgeData::None);
                } else {
                    graph.add_edge(file_node_idx, nidx, RelationshipKind::Contains, EdgeData::None);
                }
                graph.add_edge(nidx, file_node_idx, RelationshipKind::DeclaredIn, EdgeData::None);
            }
            if kind == ce_ontology::NodeKind::EntryPoint
                && let Some(pnode) = owner_proj_node
            {
                graph.add_edge(pnode, nidx, RelationshipKind::HasEntrypoint, EdgeData::None);
                graph.add_edge(pnode, nidx, RelationshipKind::Contains, EdgeData::None);
                graph.add_edge(nidx, pnode, RelationshipKind::BelongsTo, EdgeData::None);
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

        for edge in &l4.edges {
            if edge.kind == RelationshipKind::ServiceCall
                && let (Some(from), Some(to)) =
                    (resolve_ref(&edge.from, graph), resolve_ref(&edge.to, graph))
                && graph.node(from).kind() == NodeKind::Function
                && let NodeData::ExternalService(es) = &graph.node(to).data
            {
                l4_fn_service_calls.insert((es.line, es.target.clone()));
                l4_fn_service_targets.insert(to);
                l4_fn_service_urls.insert(es.target.clone());
                if let Some(ref svc) = es.service_name {
                    l4_fn_service_hosts.insert(svc.to_ascii_lowercase());
                }
            }
        }

        for edge in l4.edges {
            if let (Some(mut from), Some(to)) =
                (resolve_ref(&edge.from, graph), resolve_ref(&edge.to, graph))
            {
                let from_kind = graph.node(from).kind();
                let to_kind = graph.node(to).kind();
                if edge.kind == RelationshipKind::ServiceCall
                    && from_kind == NodeKind::File
                    && let NodeData::ExternalService(es) = &graph.node(to).data
                {
                    let same_fn_host = es.line == 0
                        && es
                            .service_name
                            .as_deref()
                            .is_some_and(|s| l4_fn_service_hosts.contains(&s.to_ascii_lowercase()));
                    if same_fn_host
                        || l4_fn_service_targets.contains(&to)
                        || l4_fn_service_urls.contains(&es.target)
                        || l4_fn_service_calls.contains(&(es.line, es.target.clone()))
                    {
                        continue;
                    }
                    if let Some(&(fn_idx, _, _)) = fn_spans
                        .iter()
                        .filter(|(_, sl, el)| es.line >= *sl && es.line <= *el)
                        .min_by_key(|(_, sl, el)| el - sl)
                    {
                        from = fn_idx;
                    }
                }
                let from_kind = graph.node(from).kind();
                // Rewrite legacy L4 edges to strict canonical v1 ontology:
                if edge.kind == RelationshipKind::HasEntrypoint
                    && matches!(from_kind, NodeKind::File | NodeKind::Function)
                {
                    if let Some(pnode) = owner_proj_node {
                        graph.add_edge(pnode, to, RelationshipKind::HasEntrypoint, edge.data);
                    }
                    continue;
                }
                if edge.kind == RelationshipKind::Triggers
                    && from_kind == NodeKind::Function
                    && to_kind == NodeKind::EntryPoint
                {
                    graph.add_edge(to, from, RelationshipKind::Triggers, edge.data);
                    continue;
                }
                if edge.kind == RelationshipKind::PersistedIn && from_kind == NodeKind::File {
                    continue;
                }
                if edge.kind == RelationshipKind::Calls
                    && (to_kind == NodeKind::ApiInUse || to_kind == ce_ontology::NodeKind::Capability)
                {
                    graph.add_edge(to, from, RelationshipKind::AccessedBy, edge.data.clone());
                    graph.add_edge(from, to, edge.kind, edge.data);
                    continue;
                }
                if edge.kind == RelationshipKind::Contains
                    && from_kind == NodeKind::File
                    && matches!(
                        to_kind,
                        NodeKind::Function
                            | NodeKind::Type
                            | NodeKind::Member
                            | NodeKind::Pipeline
                            | NodeKind::Container
                            | NodeKind::CloudResource
                            | NodeKind::Policy
                    )
                {
                    if matches!(to_kind, NodeKind::Function | NodeKind::Type | NodeKind::Member)
                        && let Some(ps) = project_syntax_node
                    {
                        graph.add_edge(ps, to, RelationshipKind::Contains, EdgeData::None);
                    }
                    continue;
                }
                // Strict v1 ontology: `Endpoint` is `EXPOSED_BY` `Function`/`Type` (never `File`),
                // and `EXPOSES_ENDPOINT` normalizes to `(Endpoint)-[:EXPOSED_BY]->(Function|Type)`.
                if edge.kind == RelationshipKind::ExposedBy
                    && from_kind == NodeKind::Endpoint
                    && to_kind == NodeKind::File
                {
                    continue;
                }
                if edge.kind == RelationshipKind::ExposesEndpoint && to_kind == NodeKind::Endpoint {
                    if matches!(from_kind, NodeKind::Function | NodeKind::Type) {
                        graph.add_edge(to, from, RelationshipKind::ExposedBy, edge.data);
                    }
                    continue;
                }
                // Strict v1 ontology: `File` does not directly emit `QUERIES_DB` / `READS_FROM` /
                // `WRITES_TO` / `DEFINES` to `Query`/`Table` (SQL queries already connect via
                // `(Query)-[:DECLARED_IN]->(File)` and `(Query)-[:READS_FROM|WRITES_TO]->(Table)`).
                if from_kind == NodeKind::File
                    && ((edge.kind == RelationshipKind::QueriesDb && to_kind == NodeKind::Query)
                        || (matches!(
                            edge.kind,
                            RelationshipKind::ReadsFrom
                                | RelationshipKind::WritesTo
                                | RelationshipKind::Defines
                        ) && to_kind == NodeKind::Table))
                {
                    continue;
                }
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

fn merge_existing_l4_node(existing: &mut NodeData, incoming: NodeData) {
    match (existing, incoming) {
        (NodeData::Function(old), NodeData::Function(new)) => {
            if old.test_framework.is_none() {
                old.test_framework = new.test_framework;
            }
            if old.sub_kind.is_none() {
                old.sub_kind = new.sub_kind;
            }
            old.is_test = old.is_test || new.is_test;
        }
        (NodeData::Endpoint(old), NodeData::Endpoint(new)) => {
            if old.request_type.is_none() {
                old.request_type = new.request_type;
            }
            if old.response_type.is_none() {
                old.response_type = new.response_type;
            }
            if old.operation_type.is_none() {
                old.operation_type = new.operation_type;
            }
            if old.status_code.is_none() {
                old.status_code = new.status_code;
            }
            if old.summary.is_none() {
                old.summary = new.summary;
            }
            if old.required_roles.is_none() {
                old.required_roles = new.required_roles;
            }
            old.is_anonymous = old.is_anonymous || new.is_anonymous;
        }
        (NodeData::Type(old), NodeData::Type(new)) => {
            for imp in new.implements {
                if !old.implements.contains(&imp) {
                    old.implements.push(imp);
                }
            }
        }
        (NodeData::Table(old), NodeData::Table(new)) => {
            if new.sensitivity > old.sensitivity {
                old.sensitivity = new.sensitivity;
            }
            if old.schema.is_none() {
                old.schema = new.schema;
            }
        }
        _ => {}
    }
}

fn untracked_entry(df: &DiscoveredFile, project_path: String) -> FileRegistryEntry {
    FileRegistryEntry {
        relative_path: df.rel_path.clone(),
        content_hash: df.cached_hash.clone().unwrap_or_default(),
        last_modified_utc: df.mtime_utc.clone(),
        size_bytes: df.size_bytes as i64,
        project_path,
    }
}

/// Returns `true` for build-tool wrapper scripts (`mvnw`, `gradlew`) and EF Core
/// migration snapshot / designer files that should keep their Layer 1 `File` node
/// while skipping noisy AST and Layer 4 semantic extraction.
fn is_non_semantic_artifact(_rel_path: &str, file_name: &str) -> bool {
    let fname_low = file_name.to_ascii_lowercase();
    if matches!(
        fname_low.as_str(),
        "mvnw" | "mvnw.cmd" | "gradlew" | "gradlew.bat"
    ) {
        return true;
    }
    fname_low.ends_with(".designer.cs") || fname_low.ends_with("modelsnapshot.cs")
}

/// Detects standard auto-generated source file markers in the leading header (first 512 bytes).
#[inline]
fn is_generated_source_header(source: &str) -> bool {
    ce_semantics::typed_bridge::is_generated_source_header(source)
}

/// Groups projects into deterministic topological dependency waves (dependencies in earlier
/// waves, dependents in later waves) using level-by-level Kahn's algorithm over Layer 2
/// `Project -[:DEPENDS_ON]-> Project` edges.
///
/// Projects within the same wave have zero dependencies on each other and can be parsed
/// concurrently across Rayon workers. Within each wave, projects are ordered deterministically
/// by `(name_lowercase, name, rel_dir, idx)`. Cyclic components are appended as a final wave
/// ordered by `(remaining_in_degree, name_lowercase, name, rel_dir, idx)`.
fn topological_project_waves(ownership: &OwnershipIndex, graph: &WorkGraph) -> Vec<Vec<usize>> {
    let projects = ownership.projects();
    let n = projects.len();
    if n == 0 {
        return Vec::new();
    }
    if n == 1 {
        return vec![vec![0]];
    }

    let mut node_to_proj: rustc_hash::FxHashMap<NodeIdx, usize> =
        rustc_hash::FxHashMap::with_capacity_and_hasher(n, Default::default());
    for (idx, proj) in projects.iter().enumerate() {
        if let Some(nidx) = proj.graph_node {
            node_to_proj.insert(nidx, idx);
        }
    }

    // `A -[:DEPENDS_ON]-> B` means `B` must be scanned in an earlier wave than `A`.
    let mut in_degree: Vec<usize> = vec![0; n];
    let mut dependents: Vec<Vec<usize>> = vec![Vec::new(); n];
    for (a_idx, proj) in projects.iter().enumerate() {
        let Some(a_node) = proj.graph_node else {
            continue;
        };
        let mut seen_deps: rustc_hash::FxHashSet<usize> = rustc_hash::FxHashSet::default();
        for edge in graph.out_edges(a_node) {
            if edge.kind != RelationshipKind::DependsOn || !graph.is_alive(edge.to) {
                continue;
            }
            if let Some(&b_idx) = node_to_proj.get(&edge.to)
                && b_idx != a_idx
                && seen_deps.insert(b_idx)
            {
                in_degree[a_idx] += 1;
                dependents[b_idx].push(a_idx);
            }
        }
    }

    let sort_key = |idx: usize| -> (String, &str, &str, usize) {
        let p = &projects[idx];
        (
            p.name.to_ascii_lowercase(),
            p.name.as_str(),
            p.rel_dir.as_str(),
            idx,
        )
    };

    let mut current_wave: Vec<usize> = in_degree
        .iter()
        .enumerate()
        .filter_map(|(idx, &deg)| (deg == 0).then_some(idx))
        .collect();
    current_wave.sort_by(|&a, &b| sort_key(a).cmp(&sort_key(b)));

    let mut waves: Vec<Vec<usize>> = Vec::new();
    let mut visited: Vec<bool> = vec![false; n];
    let mut visited_count = 0usize;

    while !current_wave.is_empty() {
        let mut next_wave: Vec<usize> = Vec::new();
        for &u in &current_wave {
            visited[u] = true;
            visited_count += 1;
        }
        for &u in &current_wave {
            for &v in &dependents[u] {
                if !visited[v] && in_degree[v] > 0 {
                    in_degree[v] -= 1;
                    if in_degree[v] == 0 {
                        next_wave.push(v);
                    }
                }
            }
        }
        waves.push(current_wave);
        next_wave.sort_by(|&a, &b| sort_key(a).cmp(&sort_key(b)));
        current_wave = next_wave;
    }

    // Deterministic fallback wave for any remaining cyclic projects (lowest remaining in-degree first).
    if visited_count < n {
        let mut remaining: Vec<usize> = (0..n).filter(|&i| !visited[i]).collect();
        remaining.sort_by(|&a, &b| {
            in_degree[a]
                .cmp(&in_degree[b])
                .then_with(|| sort_key(a).cmp(&sort_key(b)))
        });
        waves.push(remaining);
    }

    waves
}

/// Merges a deterministically sorted batch of per-file outcomes into `graph` + `scratch`
/// and drops all `FileSnapshot`s immediately upon return to minimize peak memory usage.
#[allow(clippy::too_many_arguments)]
pub(crate) fn merge_outcomes_batch(
    outcomes: Vec<FileWorkOutcome>,
    ownership: &OwnershipIndex,
    run_l4: bool,
    syntax_struct: NodeIdx,
    semantic_struct: Option<NodeIdx>,
    graph: &mut WorkGraph,
    scratch: &mut AnalysisScratch,
    stats: &mut IndexStats,
    registry_entries: &mut Vec<FileRegistryEntry>,
    issue_seq: &mut u32,
) {
    for outcome in outcomes {
        match outcome {
            FileWorkOutcome::Ready {
                rel_path,
                owner_idx,
                snapshot,
                entry,
                syntax_errors,
            } => {
                stats.files_parsed += 1;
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
                if !syntax_errors.is_empty() {
                    let fidx = graph.get_file(&rel_path);
                    for (line_no, msg) in syntax_errors {
                        *issue_seq += 1;
                        let (issue_idx, _) = graph.add_node_or_get(
                            GraphNode::new(
                                ids::scan_issue_id(&rel_path, "parse_error", *issue_seq),
                                format!("Parse error: {rel_path}:{line_no}"),
                                NodeData::ScanIssue(ScanIssueProps {
                                    severity: IssueSeverity::Warning,
                                    code: "parse_error".to_owned(),
                                    message: msg,
                                    line: Some(line_no),
                                }),
                            )
                            .with_path(rel_path.clone())
                            .with_file_path(rel_path.clone()),
                        );
                        if let Some(fi) = fidx {
                            graph.add_edge(fi, issue_idx, RelationshipKind::Contains, EdgeData::None);
                        }
                    }
                }
                registry_entries.push(entry);
            }
            FileWorkOutcome::UnparsedTracked {
                entry,
                tombstone_file,
            } => {
                stats.files_skipped += 1;
                if tombstone_file
                    && let Some(fidx) = graph.get_file(&entry.relative_path)
                {
                    graph.tombstone_node(fidx);
                }
                registry_entries.push(entry);
            }
            FileWorkOutcome::Issue {
                rel_path,
                language,
                message,
            } => {
                stats.files_skipped += 1;
                *issue_seq += 1;
                let (issue_idx, _) = graph.add_node_or_get(
                    GraphNode::new(
                        ids::scan_issue_id(&rel_path, "parse_error", *issue_seq),
                        format!("Parse error: {rel_path}"),
                        NodeData::ScanIssue(ScanIssueProps {
                            severity: IssueSeverity::Warning,
                            code: "parse_error".to_owned(),
                            message,
                            line: None,
                        }),
                    )
                    .with_path(rel_path.clone())
                    .with_file_path(rel_path.clone()),
                );
                if let Some(fidx) = graph.get_file(&rel_path) {
                    if let NodeData::File(fp) = graph.data_mut(fidx)
                        && fp.language.is_none()
                        && !language.is_empty()
                    {
                        fp.language = Some(language.to_owned());
                    }
                    graph.add_edge(fidx, issue_idx, RelationshipKind::Contains, EdgeData::None);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ownership::ResolvedProject;
    use ce_ontology::ProjectProps;
    use ce_parser_sdk::ParserId;

    fn mk_proj(name: &str, dir: &str, graph: &mut WorkGraph) -> ResolvedProject {
        let (nidx, _) = graph.add_node_or_get(GraphNode::new(
            format!("proj:{dir}"),
            name,
            NodeData::Project(ProjectProps {
                project_type: "library".to_owned(),
                ecosystem: "rust".to_owned(),
                ..Default::default()
            }),
        ));
        ResolvedProject {
            id: format!("proj:{dir}"),
            name: name.to_owned(),
            rel_dir: dir.to_owned(),
            manifest_path: format!("{dir}/Cargo.toml"),
            ecosystem: "rust".to_owned(),
            project_type: "library".to_owned(),
            role: NodeKind::Library,
            is_test: false,
            is_aggregator: false,
            parser_id: ParserId("rust"),
            package_name: None,
            package_version: None,
            target_framework: None,
            packages: Vec::new(),
            produced_packages: Vec::new(),
            graph_node: Some(nidx),
            syntax_node: None,
            semantic_node: None,
        }
    }

    #[test]
    fn topological_project_waves_group_independent_levels_and_order_deps_first() {
        let mut graph = WorkGraph::new();
        // Alphabetically: App < Core < LibA < Zeta.
        // DAG: App -> Core -> Zeta, and App -> LibA (so Wave 0 = [LibA, Zeta], Wave 1 = [Core], Wave 2 = [App]).
        let p_app = mk_proj("App", "app", &mut graph);
        let p_core = mk_proj("Core", "core", &mut graph);
        let p_liba = mk_proj("LibA", "liba", &mut graph);
        let p_zeta = mk_proj("Zeta", "zeta", &mut graph);
        let n_app = p_app.graph_node.unwrap();
        let n_core = p_core.graph_node.unwrap();
        let n_liba = p_liba.graph_node.unwrap();
        let n_zeta = p_zeta.graph_node.unwrap();

        graph.add_edge(n_app, n_core, RelationshipKind::DependsOn, EdgeData::None);
        graph.add_edge(n_app, n_liba, RelationshipKind::DependsOn, EdgeData::None);
        graph.add_edge(n_core, n_zeta, RelationshipKind::DependsOn, EdgeData::None);

        let ownership = OwnershipIndex::build(vec![p_app, p_core, p_liba, p_zeta]);
        let waves = topological_project_waves(&ownership, &graph);
        let wave_names: Vec<Vec<&str>> = waves
            .into_iter()
            .map(|w| w.into_iter().map(|i| ownership.get(i).name.as_str()).collect())
            .collect();
        assert_eq!(wave_names, vec![vec!["LibA", "Zeta"], vec!["Core"], vec!["App"]]);
    }

    #[test]
    fn topological_project_waves_handle_cycles_deterministically() {
        let mut graph = WorkGraph::new();
        let p_a = mk_proj("Alpha", "a", &mut graph);
        let p_b = mk_proj("Beta", "b", &mut graph);
        let p_leaf = mk_proj("ZLeaf", "z", &mut graph);
        let n_a = p_a.graph_node.unwrap();
        let n_b = p_b.graph_node.unwrap();
        let n_leaf = p_leaf.graph_node.unwrap();

        graph.add_edge(n_a, n_b, RelationshipKind::DependsOn, EdgeData::None);
        graph.add_edge(n_b, n_a, RelationshipKind::DependsOn, EdgeData::None);
        graph.add_edge(n_a, n_leaf, RelationshipKind::DependsOn, EdgeData::None);

        let ownership = OwnershipIndex::build(vec![p_a, p_b, p_leaf]);
        let waves = topological_project_waves(&ownership, &graph);
        let wave_names: Vec<Vec<&str>> = waves
            .into_iter()
            .map(|w| w.into_iter().map(|i| ownership.get(i).name.as_str()).collect())
            .collect();
        assert_eq!(wave_names, vec![vec!["ZLeaf"], vec!["Alpha", "Beta"]]);
    }
}
