mod filters;
mod incremental;
mod pipeline;
mod skeleton;
#[cfg(test)]
mod tests;

pub(crate) use filters::*;

use std::path::Path;
use std::time::Instant;

use ce_ontology::{NodeKind, RelationshipKind};
use ce_parsers_shared::ids;
use ce_parsers_shared::{
    ExtractedEdge, ExtractedNode, ParseContext, ParsedFile, ParserRegistry, UnresolvedRef,
};
use rayon::prelude::*;
use rustc_hash::{FxHashMap, FxHashSet};

use crate::error::{IndexError, IndexResult};
use crate::options::{format_thousands, ScanOptions, ScanStats};
use crate::projects::{discover_projects, ProjectIndex};
use crate::writer::{file_mtime_secs, sha256_hex, FileRegistryEntry, SqliteGraphWriter};

const BROWSERIFY_DEREQ_BYTES: &[u8] = b"function(_dereq_,module,exports)";
const WEBPACK_REQUIRE_BYTES: &[u8] = b"__webpack_require__";
const WEBPACK_UMD_BYTES: &[u8] = b"webpackUniversalModuleDefinition";
const MINIFIED_UMD_BYTES_1: &[u8] = b"typeof exports===\"object\"&&typeof module!==\"undefined\"";
const MINIFIED_UMD_BYTES_2: &[u8] = b"\"object\"===typeof exports&&\"object\"===typeof module";

/// Parallel workspace scanner: walks files with `ignore`, discovers projects/manifests,
/// parses files in parallel with `rayon`, resolves cross-file references, and writes `graph.db` v7.
pub struct WorkspaceScanner<'a> {
    registry: &'a ParserRegistry,
}

impl<'a> WorkspaceScanner<'a> {
    #[inline]
    pub const fn new(registry: &'a ParserRegistry) -> Self {
        Self { registry }
    }

    #[allow(clippy::too_many_arguments)]
    fn try_incremental_fast_path(
        &self,
        options: &ScanOptions,
        root: &Path,
        discovered_files: &[String],
        parseable_files: &[&String],
        config_files: &[&String],
        stats: &mut ScanStats,
        started: Instant,
    ) -> Option<IndexResult<ScanStats>> {
        if options.clear {
            return None;
        }
        match SqliteGraphWriter::read_file_registry(&options.output_db) {
            Ok(Some(stored)) => {
                match incremental::classify_incremental_changes(
                    root,
                    parseable_files,
                    config_files,
                    &stored,
                ) {
                    incremental::IncrementalDecision::UpToDate {
                        total_files,
                        node_count,
                        edge_count,
                    } => {
                        options.emit_progress(&format!(
                            "[Incremental:Decision] No changes detected (0 added, 0 modified, 0 deleted across {total_files} files). Index is up to date.",
                        ));
                        stats.nodes_written = node_count;
                        stats.edges_written = edge_count;
                        stats.elapsed_ms = started.elapsed().as_millis() as u64;
                        Some(Ok(stats.clone()))
                    }
                    incremental::IncrementalDecision::Delta {
                        added,
                        modified,
                        deleted,
                        unchanged_count,
                    } => Some(incremental::run_incremental_delta_scan(
                        self.registry,
                        options,
                        discovered_files,
                        added,
                        modified,
                        deleted,
                        unchanged_count,
                        started,
                    )),
                    incremental::IncrementalDecision::FullRescan(reason) => {
                        options.emit_progress(&format!(
                            "[Incremental:Decision] Full rescan triggered: {reason}",
                        ));
                        None
                    }
                }
            }
            Ok(None) => {
                options.emit_progress(
                    "[Incremental:Decision] Full rescan triggered: File registry in database is empty (workspace not indexed yet).",
                );
                None
            }
            Err(e) => {
                options.emit_progress(&format!(
                    "[Incremental:Decision] Full rescan triggered: Could not read existing file registry ({e}).",
                ));
                None
            }
        }
    }

    /// Scans the workspace specified by `options` and writes `graph.db` v7 atomically.
    pub fn scan(&self, options: &ScanOptions) -> IndexResult<ScanStats> {
        let started = Instant::now();
        let root = &options.workspace_root;
        if !root.exists() || !root.is_dir() {
            return Err(IndexError::InvalidWorkspace(format!(
                "'{}' does not exist or is not a directory",
                root.display()
            )));
        }

        let mut stats = ScanStats::default();

        if options.clear {
            let norm_root = root.to_string_lossy().replace('\\', "/");
            options.emit_progress(&format!(
                "[Database   ] Clearing previous data for '{norm_root}'...",
            ));
        }

        // 1. Layer 1: Walk workspace respecting `.gitignore` and `extra_ignore_dirs`.
        let layer1_started = Instant::now();
        let (discovered_files, git_repo_dirs) = walk_workspace(options)?;
        let (mut parseable_files, mut config_files, mut kept_folders) =
            self.classify_layer1_files(options, layer1_started, &discovered_files, &mut stats);

        // 2. Layer 2: Discover projects, packages, and inter-project dependencies.
        let (mut proj_discovery, project_index, proj_dep_count) =
            self.run_layer2_discovery(options, root, &discovered_files, &mut stats);
        let project_count = project_index.projects().len();

        // 3. Layer 3 + Layer 4: Parallel tree-sitter AST syntactic parsing pass.
        let layer3_started = Instant::now();
        self.log_layer3_and_4_start(options, project_count);
        self.refine_parseable_and_config_files(
            &discovered_files,
            &project_index,
            &mut parseable_files,
            &mut config_files,
            &mut kept_folders,
        );

        // Incremental decision: compare finalized `parseable_files ∪ config_files` against persisted `file_registry`.
        if let Some(early_res) = self.try_incremental_fast_path(
            options,
            root,
            &discovered_files,
            &parseable_files,
            &config_files,
            &mut stats,
            started,
        ) {
            return early_res;
        }

        // Precompute per-project file counts in project order for deterministic Layer 3 logging.
        let mut proj_id_to_idx: FxHashMap<&str, usize> =
            FxHashMap::with_capacity_and_hasher(project_count, Default::default());
        for (i, proj) in project_index.projects().iter().enumerate() {
            proj_id_to_idx.insert(proj.id.as_str(), i);
        }
        let mut project_file_counts = vec![0usize; project_count];
        for rel_path in parseable_files.iter().chain(config_files.iter()) {
            if let Some(owner) = project_index.find_owner(rel_path)
                && let Some(&idx) = proj_id_to_idx.get(owner.id.as_str()) {
                    project_file_counts[idx] += 1;
                }
        }

        let parse_outputs = self.parse_files_parallel(
            root,
            &parseable_files,
            &project_index,
            &proj_id_to_idx,
            &project_file_counts,
            options,
        );
        emit_layer3_issue_logs(
            options,
            &project_index,
            &proj_id_to_idx,
            &parse_outputs,
        );

        // 4. Assemble all nodes, edges, unresolved references, and file registry entries.
        let ws_name = root
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("workspace")
            .to_owned();
        let ws_path_str = root.to_string_lossy().into_owned();

        let mut all_nodes: Vec<ExtractedNode> = Vec::with_capacity(
            8 + proj_discovery.nodes.len()
                + project_count * 2
                + parse_outputs.len() * 8
                + config_files.len(),
        );
        let mut all_edges: Vec<ExtractedEdge> = Vec::with_capacity(
            8 + proj_discovery.edges.len()
                + project_count * 4
                + parse_outputs.len() * 8
                + config_files.len() * 2,
        );
        let mut all_unresolved: Vec<UnresolvedRef> = Vec::with_capacity(parse_outputs.len() * 4);
        let mut all_var_bindings: Vec<(String, String, String)> = Vec::new();
        let mut all_fn_params: Vec<ce_parsers_shared::FnParamSignal> = Vec::new();
        let mut all_call_slices: Vec<ce_parsers_shared::CallSliceSignal> = Vec::new();
        let mut registry_entries: Vec<FileRegistryEntry> = if options.write_file_registry {
            Vec::with_capacity(parse_outputs.len() + config_files.len())
        } else {
            Vec::new()
        };

        let ws_id = ids::workspace_id();
        let skeleton::SkeletonIds {
            files_struct_id,
            mut seen_folders,
        } = skeleton::materialize_workspace_skeleton(
            root,
            ws_id,
            &ws_name,
            &ws_path_str,
            &git_repo_dirs,
            &project_index,
            &mut proj_discovery.nodes,
            &mut proj_discovery.edges,
            &mut all_nodes,
            &mut all_edges,
        );

        let mut syntax_error_count = 0usize;
        let mut other_issue_count = 0usize;

        for output in parse_outputs {
            match output {
                FileParseOutput::Warning(w) => stats.warnings.push(w),
                FileParseOutput::ParseError {
                    rel_path,
                    parser_name,
                    message,
                    ..
                } => {
                    stats
                        .warnings
                        .push(format!("parser '{parser_name}' failed on '{rel_path}': {message}"));
                    other_issue_count += 1;
                    let issue_id = format!("{ws_id}:issue:parse:{rel_path}");
                    all_nodes.push(build_parse_exception_node(&issue_id, &rel_path, message));
                    all_edges.push(ExtractedEdge::new(
                        &files_struct_id,
                        &issue_id,
                        RelationshipKind::Contains,
                    ));
                }
                FileParseOutput::Parsed {
                    rel_path,
                    owner_proj_id,
                    mut parsed,
                    registry_entry,
                } => {
                    stats.files_parsed += 1;
                    stats.warnings.append(&mut parsed.warnings);

                    for node in &parsed.nodes {
                        if node.kind == NodeKind::ScanIssue {
                            let is_syntax = node
                                .prop("category")
                                .and_then(|v| v.as_str())
                                .is_none_or(|c| c.eq_ignore_ascii_case("syntax_error"));
                            if is_syntax {
                                syntax_error_count += 1;
                            } else {
                                other_issue_count += 1;
                            }
                        }
                    }

                    let fid = parsed
                        .nodes
                        .iter()
                        .find(|n| n.kind == NodeKind::File)
                        .map(|n| n.id.clone())
                        .unwrap_or_else(|| ids::file_id(&rel_path));
                    let has_file_node = parsed.nodes.iter().any(|n| n.id == fid);
                    if !has_file_node {
                        let fname = rel_path.rsplit('/').next().unwrap_or(&rel_path);
                        all_nodes.push(
                            ExtractedNode::new(&fid, NodeKind::File, fname)
                                .with_path(&rel_path)
                                .with_language(&parsed.language),
                        );
                    }

                    // Materialize enclosing `Folder` chain and link `Folder` (or `FilesStructure`) -> `File`.
                    let root_norm = normalize_root_for_id(root);
                    if let Some(idx) = rel_path.rfind('/') {
                        let dir = &rel_path[..idx];
                        if !dir.is_empty() {
                            ensure_folder_chain(
                                &root_norm,
                                dir,
                                &mut seen_folders,
                                &mut all_nodes,
                                &mut all_edges,
                            );
                            all_edges.push(ExtractedEdge::new(
                                folder_id_for_rel(&root_norm, dir),
                                &fid,
                                RelationshipKind::Contains,
                            ));
                        } else {
                            all_edges.push(ExtractedEdge::new(
                                &files_struct_id,
                                &fid,
                                RelationshipKind::Contains,
                            ));
                        }
                    } else {
                        all_edges.push(ExtractedEdge::new(
                            &files_struct_id,
                            &fid,
                            RelationshipKind::Contains,
                        ));
                    }

                    // Link owning project -> File (unowned files belong only to Folder / FilesStructure).
                    if let Some(proj_id) = owner_proj_id.as_deref() {
                        all_edges.push(ExtractedEdge::new(
                            proj_id,
                            &fid,
                            RelationshipKind::Contains,
                        ));
                    }

                    for r in &mut parsed.unresolved_refs {
                        if r.from_id.starts_with("ws:ep:") {
                            r.properties.push((
                                "file_path".to_owned(),
                                serde_json::Value::String(rel_path.clone()),
                            ));
                        }
                    }
                    all_nodes.append(&mut parsed.nodes);
                    all_edges.append(&mut parsed.edges);
                    all_unresolved.append(&mut parsed.unresolved_refs);
                    for (var_name, raw_ty) in parsed.var_bindings.drain(..) {
                        all_var_bindings.push((rel_path.clone(), var_name, raw_ty));
                    }
                    all_fn_params.append(&mut parsed.fn_params);
                    all_call_slices.append(&mut parsed.call_slices);

                    if options.write_file_registry {
                        registry_entries.push(registry_entry);
                    }
                }
            }
        }

        materialize_config_files(
            root,
            &config_files,
            &files_struct_id,
            &project_index,
            options.write_file_registry,
            &mut seen_folders,
            &mut all_nodes,
            &mut all_edges,
            &mut registry_entries,
        );

        let layer3_ms = layer3_started.elapsed().as_millis();
        options.emit_progress(&format!(
            "[Layer 3    ] Syntactic parsing pass complete in {}ms. Parsed {} files.",
            format_thousands(layer3_ms),
            stats.files_parsed,
        ));

        // Layer 4, Layer 5 & atomic SQLite persistence.
        pipeline::run_enrichment_and_persist(
            options,
            root,
            &discovered_files,
            &project_index,
            self.registry,
            pipeline::PipelineArtifacts {
                all_nodes,
                all_edges,
                all_unresolved,
                all_var_bindings,
                all_fn_params,
                all_call_slices,
                registry_entries,
                syntax_error_count,
                other_issue_count,
                proj_dep_count,
                project_count,
            },
            &mut stats,
            started,
        )?;

        Ok(stats)
    }

    fn classify_layer1_files<'f>(
        &self,
        options: &ScanOptions,
        layer1_started: Instant,
        discovered_files: &'f [String],
        stats: &mut ScanStats,
    ) -> (Vec<&'f String>, Vec<&'f String>, FxHashSet<String>) {
        options.emit_progress("[Layer 1    ] Starting physical scan of directory topology...");
        let mut kept_file_count = 0usize;
        let mut kept_folders: FxHashSet<String> = FxHashSet::default();
        let mut parseable_files: Vec<&'f String> = Vec::new();
        let mut config_files: Vec<&'f String> = Vec::new();

        for rel_path in discovered_files {
            let fname = rel_path.rsplit('/').next().unwrap_or(rel_path.as_str());
            if should_skip_file_name(fname) {
                continue;
            }
            if let Some(parser) = self.registry.get_for_path(rel_path) {
                if parser.should_skip_file(fname) {
                    continue;
                }
                parseable_files.push(rel_path);
                kept_file_count += 1;
                record_ancestor_folders(rel_path, &mut kept_folders);
            } else if is_supported_config_file(rel_path) {
                config_files.push(rel_path);
                kept_file_count += 1;
                record_ancestor_folders(rel_path, &mut kept_folders);
            }
        }
        stats.files_discovered = discovered_files.len();
        options.emit_progress(&format!(
            "[Layer 1    ] Physical topology scan complete in {}ms. Found {} files, {} folders.",
            format_thousands(layer1_started.elapsed().as_millis()),
            kept_file_count,
            kept_folders.len(),
        ));
        (parseable_files, config_files, kept_folders)
    }

    fn run_layer2_discovery(
        &self,
        options: &ScanOptions,
        root: &Path,
        discovered_files: &[String],
        stats: &mut ScanStats,
    ) -> (crate::projects::ProjectDiscoveryResult, ProjectIndex, usize) {
        let layer2_started = Instant::now();
        options.emit_progress(
            "[Layer 2    ] Starting project boundary detection and dependency scan...",
        );
        let mut proj_discovery = discover_projects(root, discovered_files);
        stats.projects_discovered = proj_discovery.projects.len();
        stats.warnings.append(&mut proj_discovery.warnings);

        let proj_dep_count = proj_discovery
            .edges
            .iter()
            .filter(|e| e.kind == RelationshipKind::DependsOn && e.from_id.starts_with("ws:p:"))
            .count();
        let package_node_count = proj_discovery
            .edges
            .iter()
            .filter(|e| {
                e.kind == RelationshipKind::DependsOn
                    && e.from_id.starts_with("ws:p:")
                    && e.to_id.starts_with("ws:pkg:")
            })
            .count();

        options.emit_progress(&format!(
            "[Layer 2    ] Resolved and enqueued {} project dependencies.",
            proj_dep_count,
        ));
        let project_index = ProjectIndex::with_packages(
            std::mem::take(&mut proj_discovery.projects),
            std::mem::take(&mut proj_discovery.packages_by_project),
        );
        let project_count = project_index.projects().len();
        options.emit_progress(&format!(
            "[Layer 2    ] Project detection scan complete in {}ms. Found {} projects, {} package nodes.",
            format_thousands(layer2_started.elapsed().as_millis()),
            project_count,
            package_node_count,
        ));
        (proj_discovery, project_index, proj_dep_count)
    }

    fn log_layer3_and_4_start(&self, options: &ScanOptions, project_count: usize) {
        options.emit_progress("[Layer 3    ] Starting tree-sitter AST syntactic parsing pass...");
        options.emit_progress("[Layer 4    ] Starting semantic enrichment pass...");
        options.emit_progress(&format!(
            "[Layer 4    ] Materializing semantic workload hierarchy ({} projects)...",
            project_count,
        ));
    }

    fn refine_parseable_and_config_files<'f>(
        &self,
        discovered_files: &'f [String],
        project_index: &ProjectIndex,
        parseable_files: &mut Vec<&'f String>,
        config_files: &mut Vec<&'f String>,
        kept_folders: &mut FxHashSet<String>,
    ) {
        parseable_files.retain(|rel_path| {
            if is_shell_script_file(rel_path) {
                false
            } else if self
                .registry
                .get_for_path(rel_path)
                .is_some_and(|p| p.name() == "typescript")
            {
                !project_index
                    .find_owner(rel_path)
                    .is_some_and(|p| p.language == "go" && p.project_type == "go")
            } else {
                true
            }
        });

        config_files.retain(|rel_path| {
            !rel_path.contains('/') || project_index.find_owner(rel_path).is_some()
        });

        let mut config_set: FxHashSet<&str> = config_files.iter().map(|s| s.as_str()).collect();
        let composer_dirs: FxHashSet<&str> = discovered_files
            .iter()
            .filter_map(|p| {
                let fname = p.rsplit('/').next().unwrap_or(p.as_str());
                fname
                    .eq_ignore_ascii_case("composer.json")
                    .then(|| p.rsplit_once('/').map_or("", |(d, _)| d))
            })
            .collect();

        for rel_path in discovered_files {
            if config_set.contains(rel_path.as_str()) {
                continue;
            }
            let fname = rel_path.rsplit('/').next().unwrap_or(rel_path.as_str());
            if should_skip_file_name(fname) || self.registry.get_for_path(rel_path).is_some() {
                continue;
            }
            if let Some(owner) = project_index.find_owner(rel_path) {
                let is_php_proj =
                    owner.project_type == "php" || composer_dirs.contains(owner.rel_dir.as_str());
                let matched_proj_cfg = (is_php_proj
                    && is_project_specific_config_file("php", fname))
                    || is_project_specific_config_file(owner.language.as_str(), fname)
                    || is_project_specific_config_file(owner.project_type.as_str(), fname);
                if matched_proj_cfg {
                    config_set.insert(rel_path.as_str());
                    config_files.push(rel_path);
                    record_ancestor_folders(rel_path, kept_folders);
                }
            }
        }
    }

    fn parse_files_parallel(
        &self,
        root: &Path,
        parseable_files: &[&String],
        project_index: &ProjectIndex,
        proj_id_to_idx: &FxHashMap<&str, usize>,
        project_file_counts: &[usize],
        options: &ScanOptions,
    ) -> Vec<FileParseOutput> {
        use std::sync::atomic::{AtomicUsize, Ordering};

        let projects = project_index.projects();
        let project_count = projects.len();
        let remaining: Vec<AtomicUsize> = (0..project_count).map(|_| AtomicUsize::new(0)).collect();
        for &rel_path in parseable_files {
            if let Some(owner) = project_index.find_owner(rel_path)
                && let Some(&idx) = proj_id_to_idx.get(owner.id.as_str())
            {
                remaining[idx].fetch_add(1, Ordering::Relaxed);
            }
        }

        let done_projects = AtomicUsize::new(0);
        for (idx, proj) in projects.iter().enumerate() {
            if remaining[idx].load(Ordering::Relaxed) == 0 {
                let done = done_projects.fetch_add(1, Ordering::AcqRel) + 1;
                options.emit_progress(&format!(
                    "[Layer 3    ] Scanning project {done}/{project_count}: {} ({} files)...",
                    proj.name, project_file_counts[idx],
                ));
            }
        }

        struct ProjectCompletionGuard<'a> {
            idx: Option<usize>,
            remaining: &'a [AtomicUsize],
            done_projects: &'a AtomicUsize,
            projects: &'a [crate::projects::DiscoveredProject],
            project_file_counts: &'a [usize],
            options: &'a ScanOptions,
        }
        impl Drop for ProjectCompletionGuard<'_> {
            fn drop(&mut self) {
                if let Some(idx) = self.idx
                    && self.remaining[idx].fetch_sub(1, Ordering::AcqRel) == 1
                {
                    let done = self.done_projects.fetch_add(1, Ordering::AcqRel) + 1;
                    self.options.emit_progress(&format!(
                        "[Layer 3    ] Scanning project {done}/{}: {} ({} files)...",
                        self.projects.len(),
                        self.projects[idx].name,
                        self.project_file_counts[idx],
                    ));
                }
            }
        }

        parseable_files
            .par_iter()
            .filter_map(|rel_path| {
                let rel_path = *rel_path;
                let owner = project_index.find_owner(rel_path);
                let owner_idx = owner.and_then(|p| proj_id_to_idx.get(p.id.as_str()).copied());
                let _guard = ProjectCompletionGuard {
                    idx: owner_idx,
                    remaining: &remaining,
                    done_projects: &done_projects,
                    projects,
                    project_file_counts,
                    options,
                };

                let parser = self.registry.get_for_path(rel_path)?;
                let abs_path = root.join(rel_path);
                let raw_bytes = match std::fs::read(&abs_path) {
                    Ok(b) => b,
                    Err(e) => {
                        return Some(FileParseOutput::Warning(format!(
                            "skipping unreadable file '{rel_path}': {e}"
                        )));
                    }
                };

                if is_minified_check_eligible(rel_path) && is_minified_bytes(&raw_bytes) {
                    return None;
                }

                let source = match String::from_utf8(raw_bytes) {
                    Ok(s) => s,
                    Err(e) => {
                        return Some(FileParseOutput::Warning(format!(
                            "skipping non-UTF8 file '{rel_path}': {e}"
                        )));
                    }
                };

                let mut ctx = ParseContext::new(rel_path, &source);
                if let Some(p) = owner {
                    ctx = ctx
                        .with_project(&p.id, &p.name)
                        .with_test_project(p.role == NodeKind::TestSuite)
                        .with_project_packages(project_index.packages_for(&p.id));
                }

                let size_bytes = source.len() as i64;
                let content_hash = sha256_hex(source.as_bytes());
                let last_modified_utc = file_mtime_secs(&abs_path);
                let project_path = owner.map(|p| p.rel_dir.clone()).unwrap_or_default();

                // Match C# `Layer3SyntacticParser`: files unowned by any project (`workspaceRootFiles`)
                // are Layer 1 physical `File` nodes only and are not parsed into Layer 3/4 AST symbols.
                if owner.is_none() && project_count > 0 {
                    let mut parsed = ParsedFile::new(rel_path, parser.name());
                    parsed.add_node(ce_parsers_shared::extract_file_node(&ctx, parser.name()));
                    return Some(FileParseOutput::Parsed {
                        rel_path: rel_path.clone(),
                        owner_proj_id: None,
                        parsed,
                        registry_entry: FileRegistryEntry {
                            relative_path: rel_path.clone(),
                            content_hash,
                            last_modified_utc,
                            size_bytes,
                            project_path,
                        },
                    });
                }

                match parser.parse(&ctx) {
                    Ok(mut parsed) => {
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
                        Some(FileParseOutput::Parsed {
                            rel_path: rel_path.clone(),
                            owner_proj_id: owner.map(|p| p.id.clone()),
                            parsed,
                            registry_entry: FileRegistryEntry {
                                relative_path: rel_path.clone(),
                                content_hash,
                                last_modified_utc,
                                size_bytes,
                                project_path,
                            },
                        })
                    }
                    Err(e) => Some(FileParseOutput::ParseError {
                        rel_path: rel_path.clone(),
                        owner_proj_id: owner.map(|p| p.id.clone()),
                        parser_name: parser.name(),
                        message: e.to_string(),
                    }),
                }
            })
            .collect()
    }
}

fn emit_layer3_issue_logs(
    options: &ScanOptions,
    project_index: &ProjectIndex,
    proj_id_to_idx: &FxHashMap<&str, usize>,
    parse_outputs: &[FileParseOutput],
) {
    let project_count = project_index.projects().len();
    let mut issues_by_proj: Vec<Vec<String>> = vec![Vec::new(); project_count];
    let mut unowned_issues: Vec<String> = Vec::new();
    for output in parse_outputs {
        match output {
            FileParseOutput::Parsed {
                rel_path,
                owner_proj_id,
                parsed,
                ..
            } => {
                for node in &parsed.nodes {
                    if node.kind == NodeKind::ScanIssue {
                        let line = format_scan_issue_log(rel_path, node);
                        if let Some(idx) = owner_proj_id
                            .as_deref()
                            .and_then(|id| proj_id_to_idx.get(id).copied())
                        {
                            issues_by_proj[idx].push(line);
                        } else {
                            unowned_issues.push(line);
                        }
                        break;
                    }
                }
            }
            FileParseOutput::ParseError {
                rel_path,
                owner_proj_id,
                message,
                ..
            } => {
                let line = format!("[Layer 3    ] [parse_exception] '{rel_path}:1:1': {message}");
                if let Some(idx) = owner_proj_id
                    .as_deref()
                    .and_then(|id| proj_id_to_idx.get(id).copied())
                {
                    issues_by_proj[idx].push(line);
                } else {
                    unowned_issues.push(line);
                }
            }
            FileParseOutput::Warning(_) => {}
        }
    }

    for issues in &issues_by_proj {
        for issue_line in issues {
            options.emit_warn(issue_line);
        }
    }
    for issue_line in &unowned_issues {
        options.emit_warn(issue_line);
    }
}

#[allow(clippy::too_many_arguments)]
fn materialize_config_files(
    root: &Path,
    config_files: &[&String],
    files_struct_id: &str,
    project_index: &ProjectIndex,
    write_registry: bool,
    seen_folders: &mut FxHashSet<String>,
    all_nodes: &mut Vec<ExtractedNode>,
    all_edges: &mut Vec<ExtractedEdge>,
    registry_entries: &mut Vec<FileRegistryEntry>,
) {
    for rel_path in config_files {
        let fid = ids::file_id(rel_path);
        let fname = rel_path.rsplit('/').next().unwrap_or(rel_path.as_str());
        let lang = config_file_language(rel_path);
        let owner = project_index.find_owner(rel_path);
        let mut fnode = ExtractedNode::new(&fid, NodeKind::File, fname)
            .with_path(rel_path.as_str())
            .with_language(lang);
        let is_test = owner
            .map(|p| matches!(p.role, NodeKind::Test | NodeKind::TestSuite))
            .unwrap_or(false)
            || ce_parsers_shared::ast_common::is_test_file_path(rel_path);
        fnode.set_prop("is_test", is_test);
        if let Some(p) = owner {
            fnode.set_prop("project_name", p.name.clone());
            fnode.set_prop("project_kind", p.role.label());
        }
        let abs_cfg = root.join(rel_path);
        if let Ok(bytes) = std::fs::read(&abs_cfg) {
            fnode.set_prop("size_bytes", bytes.len() as i64);
            if is_supported_config_file(rel_path) && !fname.eq_ignore_ascii_case("cargo.lock") {
                let lc = bytecount_newlines(&bytes);
                if lc > 0 {
                    fnode.set_prop("line_count", lc as i64);
                }
            }
            if write_registry {
                registry_entries.push(FileRegistryEntry {
                    relative_path: (*rel_path).clone(),
                    content_hash: sha256_hex(&bytes),
                    last_modified_utc: file_mtime_secs(&abs_cfg),
                    size_bytes: bytes.len() as i64,
                    project_path: owner.map(|p| p.rel_dir.clone()).unwrap_or_default(),
                });
            }
        }
        all_nodes.push(fnode);
        let root_norm = normalize_root_for_id(root);
        if let Some(idx) = rel_path.rfind('/') {
            let dir = &rel_path[..idx];
            if !dir.is_empty() {
                ensure_folder_chain(&root_norm, dir, seen_folders, all_nodes, all_edges);
                all_edges.push(ExtractedEdge::new(
                    folder_id_for_rel(&root_norm, dir),
                    &fid,
                    RelationshipKind::Contains,
                ));
            } else {
                all_edges.push(ExtractedEdge::new(
                    files_struct_id,
                    &fid,
                    RelationshipKind::Contains,
                ));
            }
        } else {
            all_edges.push(ExtractedEdge::new(
                files_struct_id,
                &fid,
                RelationshipKind::Contains,
            ));
        }
        if let Some(p) = owner {
            all_edges.push(ExtractedEdge::new(
                p.id.as_str(),
                &fid,
                RelationshipKind::Contains,
            ));
        }
    }
}

fn bytecount_newlines(bytes: &[u8]) -> usize {
    if bytes.is_empty() {
        return 0;
    }
    let nl = bytes.iter().filter(|&&b| b == b'\n').count();
    if bytes.ends_with(b"\n") {
        nl
    } else {
        nl + 1
    }
}

fn build_parse_exception_node(issue_id: &str, rel_path: &str, message: String) -> ExtractedNode {
    ExtractedNode::new(issue_id, NodeKind::ScanIssue, "ParseException")
        .with_path(rel_path)
        .with_file_path(rel_path)
        .with_prop("category", "parse_exception")
        .with_prop("severity", "error")
        .with_prop("message", message)
        .with_prop("start_line", 1u32)
        .with_prop("start_col", 1u32)
}

#[allow(clippy::large_enum_variant)]
enum FileParseOutput {
    Parsed {
        rel_path: String,
        owner_proj_id: Option<String>,
        parsed: ParsedFile,
        registry_entry: FileRegistryEntry,
    },
    ParseError {
        rel_path: String,
        owner_proj_id: Option<String>,
        parser_name: &'static str,
        message: String,
    },
    Warning(String),
}

