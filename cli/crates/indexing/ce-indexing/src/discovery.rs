//! Phase 0: Single `ignore`-aware workspace walk with fast `(size, mtime)` metadata diffing.
//!
//! SHA-256 hashing is skipped for files whose `(size_bytes, mtime_utc)` matches `file_registry`
//! when incremental caching is active (`!options.clear`).

use std::collections::BTreeSet;
use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Mutex;
use std::time::UNIX_EPOCH;

use ce_ontology::{ArtifactRole, GitSettingsProps};
use ce_parser_sdk::ParserRegistry;
use ce_storage::StoredFileRegistry;
use ignore::WalkBuilder;
use rustc_hash::FxHashMap;

use crate::error::{IndexError, IndexResult};
use crate::ids::normalize_rel_path;
use crate::options::IndexOptions;
use crate::progress::{ProgressPhase, ProgressTracker};

/// Single discovered file classified during Phase 0.
#[derive(Debug, Clone)]
pub struct DiscoveredFile {
    pub rel_path: String,
    pub rel_dir: String,
    pub file_name: String,
    pub extension: Option<String>,
    pub size_bytes: u64,
    pub mtime_utc: String,
    pub is_manifest: bool,
    pub is_oversized: bool,
    pub artifact_role: ArtifactRole,
    /// `Some(hash)` when `(size_bytes, mtime_utc)` matched the cached row; otherwise computed on read.
    pub cached_hash: Option<String>,
}

/// Custom YAML detector specification parsed from `.ce/detectors/*.yaml`.
#[derive(Debug, Clone, Default)]
pub struct CustomAnnotationEndpointRule {
    pub annotation_to_http_method: Vec<(String, String)>,
    pub route_prefix_annotation_names: Vec<String>,
    pub protocol: Option<String>,
    pub framework: Option<String>,
}

#[derive(Debug, Clone, Default)]
pub struct CustomOrmTableRule {
    pub table_annotation_names: Vec<String>,
    pub table_name_arg_names: Vec<String>,
    pub entity_base_types: Vec<String>,
}

#[derive(Debug, Clone, Default)]
pub struct CustomMessagingBrokerRule {
    pub protocol: String,
    pub listener_annotation_names: Vec<String>,
    pub publish_method_names: Vec<String>,
    pub publish_receiver_substrings: Vec<String>,
    pub subscribe_method_names: Vec<String>,
    pub topic_arg_index: Option<usize>,
}

#[derive(Debug, Clone, Default)]
pub struct CustomClassHierarchySinkRule {
    pub base_type_names: Vec<String>,
    pub method_names: Vec<String>,
    pub target_node_kind: String,
    pub target_relation: String,
    pub target_name: Option<String>,
}

#[derive(Debug, Clone, Default)]
pub struct CustomAnnotationSinkRule {
    pub annotation_names: Vec<String>,
    pub target_node_kind: String,
    pub target_relation: String,
    pub target_name: Option<String>,
}

#[derive(Debug, Clone, Default)]
pub struct CustomDetectorSpec {
    pub id: String,
    pub name: String,
    pub languages: Vec<String>,
    pub supported_patterns: Vec<String>,
    pub match_callees: Vec<String>,
    pub match_decorators: Vec<String>,
    pub emit_node_kind: String,
    pub emit_rel_kind: String,
    pub annotation_endpoints: Vec<CustomAnnotationEndpointRule>,
    pub orm_tables: Vec<CustomOrmTableRule>,
    pub messaging_brokers: Vec<CustomMessagingBrokerRule>,
    pub class_hierarchy_sinks: Vec<CustomClassHierarchySinkRule>,
    pub annotation_sinks: Vec<CustomAnnotationSinkRule>,
}

/// Complete sorted output of Phase 0 workspace discovery.
#[derive(Debug, Default)]
pub struct DiscoveryResult {
    /// Normalized relative folder paths sorted lexicographically (excluding workspace root `""`).
    pub folders: Vec<String>,
    /// Normalized relative files sorted lexicographically by `rel_path`.
    pub files: Vec<DiscoveredFile>,
    /// Enclosing ancestor manifests discovered when `options.subtree_root` scopes discovery.
    pub enclosing_manifests: Vec<DiscoveredFile>,
    /// Manifest paths present in cache previously that no longer exist on disk.
    pub deleted_paths: Vec<String>,
    /// Optional `.git` metadata discovered at workspace root.
    pub git_settings: Option<GitSettingsProps>,
    /// All `.git` repositories discovered at workspace root and nested subdirectories `(rel_dir, props)`.
    pub git_repos: Vec<(String, GitSettingsProps)>,
    /// Workspace custom YAML detectors loaded from `.ce/detectors/*.yaml`.
    pub custom_detectors: Vec<CustomDetectorSpec>,
    /// Combined SHA-256 fingerprint of `.ce/settings.json` and `.ce/detectors/*.yaml`.
    pub config_fingerprint: String,
    /// Placeholder topics configured via `.ce/settings.json` (`messaging.placeholderTopics`).
    pub placeholder_topics: Vec<String>,
}

/// Reads optional manual cluster overrides from `.ce/clusters.json`.
pub(crate) fn read_ce_clusters_config(root: &Path) -> Option<String> {
    std::fs::read_to_string(ce_storage::resolve_ce_data_dir(root).join("clusters.json")).ok()
}

/// Walks `options.workspace_root` once respecting `.gitignore` and ignore directories.
pub fn discover_workspace(
    options: &IndexOptions,
    parsers: &ParserRegistry,
    cache: Option<&StoredFileRegistry>,
) -> IndexResult<DiscoveryResult> {
    discover_workspace_with_progress(options, parsers, cache, None)
}

/// Walks `options.workspace_root` once while streaming live directory/file discovery progress
/// to `tracker` when supplied.
pub fn discover_workspace_with_progress(
    options: &IndexOptions,
    parsers: &ParserRegistry,
    cache: Option<&StoredFileRegistry>,
    tracker: Option<&ProgressTracker>,
) -> IndexResult<DiscoveryResult> {
    let root = &options.workspace_root;
    if !root.is_dir() {
        return Err(IndexError::InvalidWorkspaceRoot(root.clone()));
    }
    let walk_root = options.subtree_root.as_deref().unwrap_or(root);
    if !walk_root.is_dir() {
        return Err(IndexError::InvalidWorkspaceRoot(walk_root.to_path_buf()));
    }

    let (settings_excludes, placeholder_topics, settings_hash) = read_ce_settings(root);
    let (custom_detectors, detectors_hash) = load_workspace_custom_detectors(root);
    let clusters_cfg_hash = std::fs::read(ce_storage::resolve_ce_data_dir(root).join("clusters.json"))
        .map(|bytes| crate::ids::sha256_hex(&bytes))
        .unwrap_or_default();
    let config_fingerprint = crate::ids::sha256_hex(
        format!("{settings_hash}:{detectors_hash}:{clusters_cfg_hash}").as_bytes(),
    );

    let mut builder = WalkBuilder::new(walk_root);
    builder
        .hidden(false)
        .follow_links(false)
        .git_ignore(options.parsing.respect_gitignore)
        .git_global(options.parsing.respect_gitignore)
        .git_exclude(options.parsing.respect_gitignore)
        .require_git(false)
        .ignore(options.parsing.respect_gitignore)
        .parents(options.parsing.respect_gitignore);
    if options.parsing.respect_gitignore {
        builder.add_custom_ignore_filename(".ceignore");
    }

    // Map non-default ecosystem ignore_dirs -> manifest filename patterns that own them so we prune
    // matching project-local directories during `WalkBuilder::filter_entry` without descending.
    let (scoped_rules, scoped_rules_map, bin_source_manifests, bin_ignore_manifests) =
        build_ignore_dir_rules(parsers);
    let parent_entries_cache: std::sync::Arc<Mutex<FxHashMap<PathBuf, Vec<String>>>> =
        std::sync::Arc::new(Mutex::new(FxHashMap::default()));
    let mut initial_libman_dirs: BTreeSet<PathBuf> = BTreeSet::new();
    collect_libman_destinations(root, &mut initial_libman_dirs);
    let has_libman_exclusions = std::sync::Arc::new(AtomicBool::new(!initial_libman_dirs.is_empty()));
    let found_nested_libman = std::sync::Arc::new(AtomicBool::new(false));
    let libman_excluded_dirs: std::sync::Arc<Mutex<BTreeSet<PathBuf>>> =
        std::sync::Arc::new(Mutex::new(initial_libman_dirs));
    let has_worktrees = std::sync::Arc::new(AtomicBool::new(false));
    let worktree_dirs: std::sync::Arc<Mutex<BTreeSet<PathBuf>>> =
        std::sync::Arc::new(Mutex::new(BTreeSet::new()));
    let scoped_rules = std::sync::Arc::new(scoped_rules);
    let scoped_rules_map = std::sync::Arc::new(scoped_rules_map);
    let bin_source_manifests = std::sync::Arc::new(bin_source_manifests);
    let bin_ignore_manifests = std::sync::Arc::new(bin_ignore_manifests);

    let extra_ignores = options.parsing.extra_ignore_dirs.clone();
    let exclude_patterns = std::sync::Arc::new(settings_excludes);
    let exclude_for_filter = std::sync::Arc::clone(&exclude_patterns);
    let root_for_filter = root.to_path_buf();
    let discovered_git_roots: std::sync::Arc<Mutex<BTreeSet<PathBuf>>> =
        std::sync::Arc::new(Mutex::new(BTreeSet::new()));
    let git_roots_for_filter = std::sync::Arc::clone(&discovered_git_roots);
    let parent_cache_for_filter = std::sync::Arc::clone(&parent_entries_cache);
    let has_libman_for_filter = std::sync::Arc::clone(&has_libman_exclusions);
    let found_nested_libman_for_filter = std::sync::Arc::clone(&found_nested_libman);
    let libman_for_filter = std::sync::Arc::clone(&libman_excluded_dirs);
    let has_worktrees_for_filter = std::sync::Arc::clone(&has_worktrees);
    let worktrees_for_filter = std::sync::Arc::clone(&worktree_dirs);
    let scoped_map_for_filter = std::sync::Arc::clone(&scoped_rules_map);
    let bin_source_for_filter = std::sync::Arc::clone(&bin_source_manifests);
    let bin_ignore_for_filter = std::sync::Arc::clone(&bin_ignore_manifests);
    builder.threads(bounded_walk_threads());
    builder.filter_entry(move |entry| {
        if entry.depth() == 0 {
            return true;
        }
        let is_dir = entry.file_type().is_some_and(|ft| ft.is_dir());
        let Some(name) = entry.file_name().to_str() else {
            return true;
        };
        if name.eq_ignore_ascii_case(".git") {
            if is_dir {
                if let Some(parent) = entry.path().parent()
                    && let Ok(mut guard) = git_roots_for_filter.lock()
                {
                    guard.insert(parent.to_path_buf());
                }
            } else if is_linked_git_worktree_file(entry.path())
                && let Some(parent) = entry.path().parent()
                && let Ok(mut guard) = worktrees_for_filter.lock()
            {
                guard.insert(parent.to_path_buf());
                has_worktrees_for_filter.store(true, Ordering::Release);
            }
            return false;
        }
        if !is_dir {
            if name.eq_ignore_ascii_case("libman.json")
                && let Some(parent) = entry.path().parent()
                && let Ok(mut libman_guard) = libman_for_filter.lock()
            {
                let before = libman_guard.len();
                collect_libman_destinations(parent, &mut libman_guard);
                if libman_guard.len() > before {
                    has_libman_for_filter.store(true, Ordering::Release);
                    found_nested_libman_for_filter.store(true, Ordering::Release);
                }
            }
            return true;
        }
        if has_worktrees_for_filter.load(Ordering::Relaxed)
            && let Ok(wt_guard) = worktrees_for_filter.lock()
            && wt_guard.contains(entry.path())
        {
            return false;
        }
        if crate::options::DEFAULT_IGNORE_DIRS
            .iter()
            .any(|d| d.eq_ignore_ascii_case(name))
            && !should_keep_source_bin_dir(
                name,
                entry.path(),
                &bin_source_for_filter,
                &bin_ignore_for_filter,
                &parent_cache_for_filter,
            )
        {
            return false;
        }
        if extra_ignores.iter().any(|d| d.eq_ignore_ascii_case(name)) {
            return false;
        }
        if !exclude_for_filter.is_empty()
            && let Ok(stripped) = entry.path().strip_prefix(&root_for_filter)
        {
            let rel = normalize_rel_path(&stripped.to_string_lossy());
            if !rel.is_empty() && matches_exclude_pattern(&rel, &exclude_for_filter) {
                return false;
            }
        }
        if has_libman_for_filter.load(Ordering::Relaxed)
            && let Ok(libman_guard) = libman_for_filter.lock()
            && libman_guard.contains(entry.path())
        {
            return false;
        }
        if !scoped_map_for_filter.is_empty()
            && let Some(patterns) = lookup_scoped_rule(&scoped_map_for_filter, name)
            && let Some(parent) = entry.path().parent()
            && dir_contains_any_manifest(parent, patterns, &parent_cache_for_filter)
        {
            return false;
        }
        true
    });

    struct MergedDiscovery {
        folder_set: BTreeSet<String>,
        files: Vec<DiscoveredFile>,
        seen_files: BTreeSet<String>,
        ignore_files: Vec<PathBuf>,
    }

    let merged = Mutex::new(MergedDiscovery {
        folder_set: BTreeSet::new(),
        files: Vec::new(),
        seen_files: BTreeSet::new(),
        ignore_files: Vec::new(),
    });
    let entries_seen = AtomicUsize::new(0);
    let dirs_seen = AtomicUsize::new(0);
    let manifests_seen = AtomicUsize::new(0);
    let files_kept = AtomicUsize::new(0);
    let expected_files: Option<usize> = cache.map(|c| c.files.len()).filter(|&n| n >= 20);

    builder.build_parallel().run(|| {
        let exclude_ref = std::sync::Arc::clone(&exclude_patterns);
        let merged_ref = &merged;
        let entries_ref = &entries_seen;
        let dirs_ref = &dirs_seen;
        let manifests_ref = &manifests_seen;
        let files_kept_ref = &files_kept;

        struct LocalFlush<'a> {
            folders: BTreeSet<String>,
            files: Vec<DiscoveredFile>,
            ignore_files: Vec<PathBuf>,
            merged: &'a Mutex<MergedDiscovery>,
        }
        impl Drop for LocalFlush<'_> {
            fn drop(&mut self) {
                if self.files.is_empty() && self.folders.is_empty() && self.ignore_files.is_empty() {
                    return;
                }
                if let Ok(mut guard) = self.merged.lock() {
                    guard.folder_set.extend(std::mem::take(&mut self.folders));
                    guard.ignore_files.extend(std::mem::take(&mut self.ignore_files));
                    for f in self.files.drain(..) {
                        if guard.seen_files.insert(f.rel_path.clone()) {
                            guard.files.push(f);
                        }
                    }
                }
            }
        }

        let mut flusher = LocalFlush {
            folders: BTreeSet::new(),
            files: Vec::new(),
            ignore_files: Vec::new(),
            merged: merged_ref,
        };
        let mut config_cache: FxHashMap<String, bool> = FxHashMap::default();
        let check_known_config = |cache: &mut FxHashMap<String, bool>, name: &str| -> bool {
            if let Some(&res) = cache.get(name) {
                return res;
            }
            let res = parsers.is_known_config_file(name);
            if cache.len() < 4096 {
                cache.insert(name.to_owned(), res);
            }
            res
        };

        Box::new(move |entry_res| {
            let Ok(entry) = entry_res else {
                return ignore::WalkState::Continue;
            };
            if entry.depth() == 0 {
                return ignore::WalkState::Continue;
            }
            let Some(ft) = entry.file_type() else {
                return ignore::WalkState::Continue;
            };
            let cur_entries = entries_ref.fetch_add(1, Ordering::Relaxed) + 1;
            let is_dir = ft.is_dir();
            if is_dir {
                dirs_ref.fetch_add(1, Ordering::Relaxed);
            }
            if let Some(t) = tracker
                && (cur_entries == 1 || (cur_entries & 0x3F) == 0)
            {
                let cur_files = files_kept_ref.load(Ordering::Relaxed);
                let cur_dirs = dirs_ref.load(Ordering::Relaxed);
                let cur_manifests = manifests_ref.load(Ordering::Relaxed);
                let frac = discovery_progress_fraction(cur_entries, cur_files, expected_files);
                t.report_open_ended(
                    ProgressPhase::Discovery,
                    frac,
                    None,
                    cur_files,
                    || {
                        if cur_manifests > 0 {
                            format!(
                                "Scanning workspace ({cur_manifests} projects, {cur_files} files)..."
                            )
                        } else {
                            format!(
                                "Scanning workspace ({cur_files} files, {cur_dirs} folders)..."
                            )
                        }
                    },
                );
            }
            if is_dir {
                // Only materialize folders that contain at least one kept file (matches ce1 `FinalizeNonEmptyFolders`).
                return ignore::WalkState::Continue;
            }
            if !ft.is_file() {
                return ignore::WalkState::Continue;
            }
            let Some(raw_name) = entry.file_name().to_str() else {
                return ignore::WalkState::Continue;
            };
            if options.parsing.respect_gitignore && is_vcs_ignore_file(raw_name) {
                flusher.ignore_files.push(entry.path().to_path_buf());
            }

            let is_manifest = parsers.match_manifest_parser(raw_name).is_some();
            if !is_manifest && KnownUnparsedExtensions::is_lockfile(raw_name) {
                return ignore::WalkState::Continue;
            }

            let raw_ext = raw_name.rsplit_once('.').map(|(_, ext)| ext);
            if !is_manifest
                && let Some(ext) = raw_ext
                && is_skippable_asset_or_tail_ext(ext)
                && !check_known_config(&mut config_cache, raw_name)
            {
                return ignore::WalkState::Continue;
            }

            let Ok(stripped) = entry.path().strip_prefix(root) else {
                return ignore::WalkState::Continue;
            };
            let rel_path = normalize_rel_path(&stripped.to_string_lossy());
            if rel_path.is_empty() {
                return ignore::WalkState::Continue;
            }
            if !exclude_ref.is_empty() && matches_exclude_pattern(&rel_path, &exclude_ref) {
                return ignore::WalkState::Continue;
            }

            let extension = raw_ext.map(|ext| ext.to_ascii_lowercase());
            if is_manifest {
                manifests_ref.fetch_add(1, Ordering::Relaxed);
            } else {
                if let Some(ref ext) = extension
                    && KnownUnparsedExtensions::is_documentation(ext)
                {
                    if let Some(p) = parsers
                        .get_by_extension(ext)
                        .filter(|p| p.id().as_str() == "markdown")
                    {
                        if parsers.should_skip_file(&rel_path, p.as_ref()) {
                            return ignore::WalkState::Continue;
                        }
                        let is_project_config = check_known_config(&mut config_cache, raw_name);
                        if !should_index_discovered_file(
                            &rel_path,
                            raw_name,
                            Some(ext.as_str()),
                            Some("markdown"),
                            false,
                            is_project_config,
                        ) {
                            return ignore::WalkState::Continue;
                        }
                    } else {
                        let is_project_config = check_known_config(&mut config_cache, raw_name);
                        if !should_index_discovered_file(
                            &rel_path,
                            raw_name,
                            Some(ext.as_str()),
                            None,
                            false,
                            is_project_config,
                        ) {
                            return ignore::WalkState::Continue;
                        }
                    }
                } else {
                    let matched_parser = parsers.resolve_file_parser(&rel_path, None);
                    if matched_parser
                        .as_ref()
                        .is_some_and(|p| parsers.should_skip_file(&rel_path, p.as_ref()))
                    {
                        return ignore::WalkState::Continue;
                    }
                    let matched_parser_id = matched_parser.map(|p| p.id().as_str());
                    let needs_config_check = !matched_parser_id.is_some_and(|pid| {
                        pid != "json"
                            && pid != "markdown"
                            && !extension.as_deref().is_some_and(|e| {
                                e == "lock" || e == "map" || KnownUnparsedExtensions::is_asset(e)
                            })
                    });
                    let is_project_config = needs_config_check
                        && (check_known_config(&mut config_cache, raw_name)
                            || extension.as_deref().is_some_and(|e| e == "ini"));
                    if !should_index_discovered_file(
                        &rel_path,
                        raw_name,
                        extension.as_deref(),
                        matched_parser_id,
                        false,
                        is_project_config,
                    ) {
                        return ignore::WalkState::Continue;
                    }
                }
            }

            let file_name = raw_name.to_owned();
            let Ok(meta) = entry.metadata() else {
                return ignore::WalkState::Continue;
            };
            let size_bytes = meta.len();
            let mtime_utc = format_mtime_secs(&meta);
            let rel_dir = parent_rel_dir(&rel_path);
            insert_ancestor_folders(&mut flusher.folders, &rel_dir);

            let is_oversized = size_bytes > options.parsing.max_file_size_bytes;
            let artifact_role =
                classify_artifact_role(&rel_path, &file_name, extension.as_deref(), is_manifest);

            let cached_hash = cache.and_then(|c| {
                let row = c.files.get(&rel_path)?;
                if row.size_bytes != size_bytes as i64 {
                    return None;
                }
                if row.last_modified_utc == mtime_utc {
                    return Some(row.content_hash.clone());
                }
                if file_matches_normalized_sha256_streaming(entry.path(), &row.content_hash) {
                    Some(row.content_hash.clone())
                } else {
                    None
                }
            });

            files_kept_ref.fetch_add(1, Ordering::Relaxed);
            flusher.files.push(DiscoveredFile {
                rel_path,
                rel_dir,
                file_name,
                extension,
                size_bytes,
                mtime_utc,
                is_manifest,
                is_oversized,
                artifact_role,
                cached_hash,
            });
            ignore::WalkState::Continue
        })
    });

    let MergedDiscovery {
        mut folder_set,
        mut files,
        mut seen_files,
        mut ignore_files,
    } = merged.into_inner().unwrap_or(MergedDiscovery {
        folder_set: BTreeSet::new(),
        files: Vec::new(),
        seen_files: BTreeSet::new(),
        ignore_files: Vec::new(),
    });
    if has_worktrees.load(Ordering::Relaxed) || found_nested_libman.load(Ordering::Relaxed) {
        let mut excluded_rel_prefixes: Vec<String> = Vec::new();
        if has_worktrees.load(Ordering::Relaxed)
            && let Ok(wt_guard) = worktree_dirs.lock()
        {
            for p in wt_guard.iter() {
                if let Ok(stripped) = p.strip_prefix(root) {
                    let rel = normalize_rel_path(&stripped.to_string_lossy());
                    if !rel.is_empty() {
                        excluded_rel_prefixes.push(rel);
                    }
                }
            }
        }
        if found_nested_libman.load(Ordering::Relaxed)
            && let Ok(lm_guard) = libman_excluded_dirs.lock()
        {
            for p in lm_guard.iter() {
                if let Ok(stripped) = p.strip_prefix(root) {
                    let rel = normalize_rel_path(&stripped.to_string_lossy());
                    if !rel.is_empty() {
                        excluded_rel_prefixes.push(rel);
                    }
                }
            }
        }
        if !excluded_rel_prefixes.is_empty() {
            let before_len = files.len();
            files.retain(|f| {
                let keep = !excluded_rel_prefixes.iter().any(|pref| {
                    f.rel_path == *pref
                        || f.rel_path
                            .strip_prefix(pref.as_str())
                            .is_some_and(|rest| rest.starts_with('/'))
                });
                if !keep {
                    seen_files.remove(&f.rel_path);
                }
                keep
            });
            if files.len() != before_len {
                folder_set.clear();
                for f in &files {
                    insert_ancestor_folders(&mut folder_set, &f.rel_dir);
                }
            }
        }
    }
    ignore_files.sort();
    let dirs_seen = dirs_seen.load(Ordering::Relaxed);

    if options.parsing.respect_gitignore && !ignore_files.is_empty() {
        if let Some(t) = tracker {
            t.report_open_ended(
                ProgressPhase::Discovery,
                0.96,
                None,
                files.len(),
                || {
                    format!(
                        "Checking negated ignore rules ({} files, {} folders)...",
                        files.len(),
                        dirs_seen
                    )
                },
            );
        }
        let libman_snapshot = libman_excluded_dirs
            .lock()
            .map(|g| g.clone())
            .unwrap_or_default();
        collect_descendant_negated_entries(
            root,
            options,
            parsers,
            cache,
            &ignore_files,
            &options.parsing.extra_ignore_dirs,
            &exclude_patterns,
            &libman_snapshot,
            &scoped_rules,
            &parent_entries_cache,
            &mut folder_set,
            &mut files,
            &mut seen_files,
        );
    }

    files.sort_by(|a, b| a.rel_path.cmp(&b.rel_path));

    let mut enclosing_manifests = Vec::new();
    if walk_root != root {
        collect_enclosing_manifests(
            root,
            walk_root,
            parsers,
            options,
            &seen_files,
            &mut folder_set,
            &mut enclosing_manifests,
        );
    }

    let mut deleted_paths: Vec<String> = Vec::new();
    if let Some(c) = cache {
        let subtree_prefix = if walk_root != root {
            walk_root
                .strip_prefix(root)
                .ok()
                .map(|p| normalize_rel_path(&p.to_string_lossy()))
        } else {
            None
        };
        for cached_path in c.files.keys() {
            if let Some(ref pref) = subtree_prefix
                && !pref.is_empty()
                && cached_path != pref.as_str()
                && !cached_path
                    .strip_prefix(pref.as_str())
                    .is_some_and(|r| r.starts_with('/'))
            {
                continue;
            }
            if !seen_files.contains(cached_path) {
                deleted_paths.push(cached_path.clone());
            }
        }
        deleted_paths.sort();
    }

    let mut git_repos: Vec<(String, GitSettingsProps)> = Vec::new();
    let mut seen_git_dirs: BTreeSet<String> = BTreeSet::new();
    let root_git = read_git_settings(root);
    if let Some(props) = root_git.clone() {
        seen_git_dirs.insert(String::new());
        git_repos.push((String::new(), props));
    }
    if let Ok(guard) = discovered_git_roots.lock() {
        for repo_root in guard.iter() {
            let rel_dir = repo_root
                .strip_prefix(root)
                .ok()
                .map(|p| normalize_rel_path(&p.to_string_lossy()))
                .unwrap_or_default();
            if !seen_git_dirs.insert(rel_dir.clone()) {
                continue;
            }
            if let Some(props) = read_git_settings(repo_root) {
                git_repos.push((rel_dir, props));
            }
        }
    }
    git_repos.sort_by(|a, b| a.0.cmp(&b.0));

    Ok(DiscoveryResult {
        folders: folder_set.into_iter().collect(),
        files,
        enclosing_manifests,
        deleted_paths,
        git_settings: root_git,
        git_repos,
        custom_detectors,
        config_fingerprint,
        placeholder_topics,
    })
}

fn read_git_settings(root: &Path) -> Option<GitSettingsProps> {
    let git_dir = root.join(".git");
    if !git_dir.is_dir() {
        return None;
    }
    let mut branch = None;
    let mut commit_sha = None;
    if let Ok(head) = std::fs::read_to_string(git_dir.join("HEAD")) {
        let trimmed = head.trim();
        if let Some(b) = trimmed.strip_prefix("ref: refs/heads/") {
            if !b.is_empty() {
                branch = Some(b.to_owned());
            }
        } else if trimmed.len() >= 7 && trimmed.chars().all(|c| c.is_ascii_hexdigit()) {
            commit_sha = Some(trimmed.to_owned());
        }
    }
    let mut remote_url = None;
    if let Ok(cfg) = std::fs::read_to_string(git_dir.join("config")) {
        let mut in_origin = false;
        for line in cfg.lines() {
            let t = line.trim();
            if t.starts_with('[') {
                in_origin = t.eq_ignore_ascii_case("[remote \"origin\"]");
            } else if let Some(url) = t.strip_prefix("url =").or_else(|| t.strip_prefix("url=")) {
                let u = url.trim();
                if !u.is_empty() && (in_origin || remote_url.is_none()) {
                    remote_url = Some(u.to_owned());
                    if in_origin {
                        break;
                    }
                }
            }
        }
    }
    Some(GitSettingsProps {
        branch,
        remote_url,
        commit_sha,
    })
}

/// Computes lowercase hex SHA-256 while normalizing `\r\n` line endings to `\n`.
pub fn sha256_normalized_hex(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    use std::fmt::Write as _;

    let mut hasher = Sha256::new();
    let mut pending_cr = false;
    feed_normalized_crlf(&mut hasher, bytes, &mut pending_cr);
    if pending_cr {
        hasher.update(*b"\r");
    }
    let digest = hasher.finalize();
    let mut out = String::with_capacity(64);
    for b in digest {
        let _ = write!(&mut out, "{b:02x}");
    }
    out
}

#[inline]
fn bounded_walk_threads() -> usize {
    if let Ok(raw) = std::env::var("CE_DISCOVERY_THREADS")
        && let Ok(n) = raw.trim().parse::<usize>()
        && n >= 1
    {
        return n.min(16);
    }
    rayon::current_num_threads().clamp(1, 8)
}

#[inline]
fn is_skippable_asset_or_tail_ext(ext: &str) -> bool {
    ext.eq_ignore_ascii_case("lock")
        || ext.eq_ignore_ascii_case("map")
        || KnownUnparsedExtensions::is_asset(ext)
}

#[inline]
fn lookup_scoped_rule<'a>(
    map: &'a FxHashMap<String, Vec<&'static str>>,
    name: &str,
) -> Option<&'a Vec<&'static str>> {
    if !name.bytes().any(|b| b.is_ascii_uppercase()) {
        return map.get(name);
    }
    if name.len() <= 64 {
        let mut buf = [0u8; 64];
        for (dst, &src) in buf.iter_mut().zip(name.as_bytes()) {
            *dst = src.to_ascii_lowercase();
        }
        if let Ok(low) = std::str::from_utf8(&buf[..name.len()]) {
            return map.get(low);
        }
    }
    let low = name.to_ascii_lowercase();
    map.get(&low)
}

#[allow(clippy::type_complexity)]
fn build_ignore_dir_rules(
    parsers: &ParserRegistry,
) -> (
    Vec<(&'static str, Vec<&'static str>)>,
    FxHashMap<String, Vec<&'static str>>,
    Vec<&'static str>,
    Vec<&'static str>,
) {
    let mut scoped_rules: Vec<(&'static str, Vec<&'static str>)> = Vec::new();
    let mut bin_source_manifests: Vec<&'static str> = Vec::new();
    let mut bin_ignore_manifests: Vec<&'static str> = Vec::new();
    for pp in parsers.all_project_parsers() {
        let ignores_bin = pp
            .ignore_dirs()
            .iter()
            .any(|d| d.eq_ignore_ascii_case("bin"));
        let target_list = if ignores_bin {
            &mut bin_ignore_manifests
        } else {
            &mut bin_source_manifests
        };
        for &pat in pp.manifest_patterns() {
            if !target_list.contains(&pat) {
                target_list.push(pat);
            }
        }
        for &ig in pp.ignore_dirs() {
            if crate::options::DEFAULT_IGNORE_DIRS
                .iter()
                .any(|d| d.eq_ignore_ascii_case(ig))
            {
                continue;
            }
            if let Some((_, pats)) = scoped_rules
                .iter_mut()
                .find(|(d, _)| d.eq_ignore_ascii_case(ig))
            {
                for &pat in pp.manifest_patterns() {
                    if !pats.contains(&pat) {
                        pats.push(pat);
                    }
                }
            } else {
                scoped_rules.push((ig, pp.manifest_patterns().to_vec()));
            }
        }
    }
    let mut scoped_map: FxHashMap<String, Vec<&'static str>> =
        FxHashMap::with_capacity_and_hasher(scoped_rules.len(), Default::default());
    for (ig, pats) in &scoped_rules {
        scoped_map.insert(ig.to_ascii_lowercase(), pats.clone());
    }
    (scoped_rules, scoped_map, bin_source_manifests, bin_ignore_manifests)
}

fn should_keep_source_bin_dir(
    name: &str,
    entry_path: &Path,
    bin_source_manifests: &[&'static str],
    bin_ignore_manifests: &[&'static str],
    parent_cache: &Mutex<FxHashMap<PathBuf, Vec<String>>>,
) -> bool {
    name.eq_ignore_ascii_case("bin")
        && entry_path.parent().is_some_and(|parent| {
            let check_dir = |dir: &Path| {
                dir_contains_any_manifest(dir, bin_source_manifests, parent_cache)
                    && !dir_contains_any_manifest(dir, bin_ignore_manifests, parent_cache)
            };
            check_dir(parent)
                || (parent
                    .file_name()
                    .and_then(|s| s.to_str())
                    .is_some_and(|s| s.eq_ignore_ascii_case("src"))
                    && parent.parent().is_some_and(check_dir))
        })
}

fn is_vcs_ignore_file(file_name: &str) -> bool {
    file_name.eq_ignore_ascii_case(".gitignore") || file_name.eq_ignore_ascii_case(".ceignore")
}

fn feed_normalized_crlf(hasher: &mut sha2::Sha256, chunk: &[u8], pending_cr: &mut bool) {
    use sha2::Digest as _;

    if chunk.is_empty() {
        return;
    }
    let mut slice = chunk;
    if *pending_cr {
        if slice[0] != b'\n' {
            hasher.update(*b"\r");
        }
        *pending_cr = false;
    }
    if slice.ends_with(b"\r") {
        *pending_cr = true;
        slice = &slice[..slice.len() - 1];
    }
    let mut start = 0usize;
    let mut i = 0usize;
    while i < slice.len() {
        if slice[i] == b'\r' && slice.get(i + 1) == Some(&b'\n') {
            if i > start {
                hasher.update(&slice[start..i]);
            }
            start = i + 1;
        }
        i += 1;
    }
    if start < slice.len() {
        hasher.update(&slice[start..]);
    }
}

fn file_matches_normalized_sha256_streaming(path: &Path, expected_hex: &str) -> bool {
    use sha2::{Digest, Sha256};
    use std::fmt::Write as _;

    let Ok(file) = std::fs::File::open(path) else {
        return false;
    };
    let mut reader = std::io::BufReader::new(file);
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 8192];
    let mut pending_cr = false;
    loop {
        match reader.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => feed_normalized_crlf(&mut hasher, &buf[..n], &mut pending_cr),
            Err(_) => return false,
        }
    }
    if pending_cr {
        hasher.update(*b"\r");
    }
    let digest = hasher.finalize();
    let mut actual = String::with_capacity(64);
    for b in digest {
        let _ = write!(&mut actual, "{b:02x}");
    }
    actual.eq_ignore_ascii_case(expected_hex)
}

fn is_linked_git_worktree_file(dot_git: &Path) -> bool {
    let Ok(raw) = std::fs::read_to_string(dot_git) else {
        return false;
    };
    if let Some(rest) = raw.trim().strip_prefix("gitdir:") {
        let target = rest.trim().replace('\\', "/").to_ascii_lowercase();
        return target.contains("/worktrees/");
    }
    false
}

fn is_linked_git_worktree(dir: &Path) -> bool {
    let dot_git = dir.join(".git");
    dot_git.is_file() && is_linked_git_worktree_file(&dot_git)
}

fn collect_libman_destinations(base_dir: &Path, out: &mut BTreeSet<PathBuf>) {
    let manifest = base_dir.join("libman.json");
    let Ok(raw) = std::fs::read_to_string(&manifest) else {
        return;
    };
    let Ok(val) = serde_json::from_str::<serde_json::Value>(&raw) else {
        return;
    };
    let Some(libs) = val.get("libraries").and_then(|v| v.as_array()) else {
        return;
    };
    for lib in libs {
        if let Some(dest) = lib.get("destination").and_then(|v| v.as_str()) {
            let norm = normalize_rel_path(dest);
            if !norm.is_empty() && norm != "." {
                let mut full = base_dir.to_path_buf();
                for seg in norm.split('/') {
                    if !seg.is_empty() && seg != "." && seg != ".." {
                        full.push(seg);
                    }
                }
                out.insert(full);
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn collect_descendant_negated_entries(
    root: &Path,
    options: &IndexOptions,
    parsers: &ParserRegistry,
    cache: Option<&StoredFileRegistry>,
    ignore_files: &[PathBuf],
    extra_ignores: &[String],
    exclude_patterns: &[String],
    libman_excluded: &BTreeSet<PathBuf>,
    scoped_rules: &[(&'static str, Vec<&'static str>)],
    parent_entries_cache: &Mutex<FxHashMap<PathBuf, Vec<String>>>,
    folder_set: &mut BTreeSet<String>,
    files: &mut Vec<DiscoveredFile>,
    seen_files: &mut BTreeSet<String>,
) {
    use ignore::gitignore::{Gitignore, GitignoreBuilder};

    let mut parsed_scopes: Vec<(PathBuf, Gitignore, Vec<String>)> = Vec::new();
    for ig_path in ignore_files {
        let Ok(raw) = std::fs::read_to_string(ig_path) else {
            continue;
        };
        if !raw.contains('!') {
            continue;
        }
        let Some(ig_dir) = ig_path.parent() else {
            continue;
        };
        let mut neg_targets = Vec::new();
        for line in raw.lines() {
            let trimmed = line.trim();
            if let Some(rest) = trimmed.strip_prefix('!') {
                let clean = rest.trim().trim_start_matches('/').trim_end_matches('/');
                if !clean.is_empty()
                    && clean.contains('/')
                    && !clean.contains(['*', '?', '['])
                {
                    neg_targets.push(clean.to_owned());
                }
            }
        }
        if neg_targets.is_empty() {
            continue;
        }
        let mut gb = GitignoreBuilder::new(ig_dir);
        if gb.add(ig_path).is_some() {
            continue;
        }
        if let Ok(gi) = gb.build() {
            parsed_scopes.push((ig_dir.to_path_buf(), gi, neg_targets));
        }
    }
    if parsed_scopes.is_empty() {
        return;
    }

    for (ig_dir, gi, neg_targets) in &parsed_scopes {
        for rel_target in neg_targets {
            let mut target = ig_dir.clone();
            for seg in rel_target.split('/') {
                if !seg.is_empty() && seg != "." && seg != ".." {
                    target.push(seg);
                }
            }
            if !target.exists() {
                continue;
            }
            let mut stack = vec![target];
            while let Some(cur) = stack.pop() {
                let Ok(meta) = std::fs::symlink_metadata(&cur) else {
                    continue;
                };
                if meta.file_type().is_symlink() {
                    continue;
                }
                if meta.is_dir() {
                    let Some(name) = cur.file_name().and_then(|n| n.to_str()) else {
                        continue;
                    };
                    if name.eq_ignore_ascii_case(".git")
                        || is_linked_git_worktree(&cur)
                        || crate::options::DEFAULT_IGNORE_DIRS
                            .iter()
                            .any(|d| d.eq_ignore_ascii_case(name))
                        || extra_ignores.iter().any(|d| d.eq_ignore_ascii_case(name))
                        || libman_excluded.contains(&cur)
                    {
                        continue;
                    }
                    if !exclude_patterns.is_empty()
                        && let Ok(stripped) = cur.strip_prefix(root)
                    {
                        let rel_dir = normalize_rel_path(&stripped.to_string_lossy());
                        if !rel_dir.is_empty()
                            && matches_exclude_pattern(&rel_dir, exclude_patterns)
                        {
                            continue;
                        }
                    }
                    if let Some((_, patterns)) = scoped_rules
                        .iter()
                        .find(|(ig, _)| ig.eq_ignore_ascii_case(name))
                        && let Some(parent) = cur.parent()
                        && dir_contains_any_manifest(parent, patterns, parent_entries_cache)
                    {
                        continue;
                    }
                    if is_ignored_deepest_prefix(ig_dir, gi, &cur, true) {
                        continue;
                    }
                    if let Ok(rd) = std::fs::read_dir(&cur) {
                        for entry in rd.flatten() {
                            stack.push(entry.path());
                        }
                    }
                } else if meta.is_file() {
                    if is_ignored_deepest_prefix(ig_dir, gi, &cur, false) {
                        continue;
                    }
                    let Ok(stripped) = cur.strip_prefix(root) else {
                        continue;
                    };
                    let rel_path = normalize_rel_path(&stripped.to_string_lossy());
                    if rel_path.is_empty() || seen_files.contains(&rel_path) {
                        continue;
                    }
                    if !exclude_patterns.is_empty()
                        && matches_exclude_pattern(&rel_path, exclude_patterns)
                    {
                        continue;
                    }
                    let file_name = rel_path
                        .rsplit('/')
                        .next()
                        .unwrap_or(&rel_path)
                        .to_owned();
                    let extension = file_name
                        .rsplit_once('.')
                        .map(|(_, ext)| ext.to_ascii_lowercase());
                    let is_manifest = parsers.match_manifest_parser(&rel_path).is_some();
                    let matched_parser = parsers.resolve_file_parser(&rel_path, None);
                    if !is_manifest
                        && matched_parser
                            .as_ref()
                            .is_some_and(|p| parsers.should_skip_file(&rel_path, p.as_ref()))
                    {
                        continue;
                    }
                    let matched_parser_id = matched_parser.map(|p| p.id().as_str());
                    let is_project_config = parsers.is_known_config_file(&file_name);
                    if !should_index_discovered_file(
                        &rel_path,
                        &file_name,
                        extension.as_deref(),
                        matched_parser_id,
                        is_manifest,
                        is_project_config,
                    ) {
                        continue;
                    }
                    let size_bytes = meta.len();
                    let mtime_utc = format_mtime_secs(&meta);
                    let rel_dir = parent_rel_dir(&rel_path);
                    insert_ancestor_folders(folder_set, &rel_dir);
                    let is_oversized = size_bytes > options.parsing.max_file_size_bytes;
                    let artifact_role = classify_artifact_role(
                        &rel_path,
                        &file_name,
                        extension.as_deref(),
                        is_manifest,
                    );
                    let cached_hash = cache.and_then(|c| {
                        let row = c.files.get(&rel_path)?;
                        if row.size_bytes != size_bytes as i64 {
                            return None;
                        }
                        if row.last_modified_utc == mtime_utc {
                            return Some(row.content_hash.clone());
                        }
                        if file_matches_normalized_sha256_streaming(&cur, &row.content_hash) {
                            Some(row.content_hash.clone())
                        } else {
                            None
                        }
                    });
                    seen_files.insert(rel_path.clone());
                    files.push(DiscoveredFile {
                        rel_path,
                        rel_dir,
                        file_name,
                        extension,
                        size_bytes,
                        mtime_utc,
                        is_manifest,
                        is_oversized,
                        artifact_role,
                        cached_hash,
                    });
                }
            }
        }
    }
}

fn is_ignored_deepest_prefix(
    scope_dir: &Path,
    gi: &ignore::gitignore::Gitignore,
    abs_path: &Path,
    is_dir: bool,
) -> bool {
    let mut cur: Option<&Path> = Some(abs_path);
    let mut cur_is_dir = is_dir;
    while let Some(p) = cur {
        if p == scope_dir {
            break;
        }
        let m = gi.matched(p, cur_is_dir);
        if m.is_ignore() {
            return true;
        }
        if m.is_whitelist() {
            return false;
        }
        cur = p.parent();
        cur_is_dir = true;
    }
    false
}

/// Reads a single UTF-8 (lossy fallback on invalid bytes) file and returns `(text, sha256_hex)`.
pub fn read_file_and_hash(root: &Path, rel_path: &str) -> IndexResult<(String, String)> {
    let abs = root.join(rel_path);
    let bytes = std::fs::read(&abs).map_err(|source| IndexError::Io { path: abs, source })?;
    let hash = sha256_normalized_hex(&bytes);
    let mut text = match String::from_utf8(bytes) {
        Ok(s) => s,
        Err(err) => String::from_utf8_lossy(err.as_bytes()).into_owned(),
    };
    if text.starts_with('\u{FEFF}') {
        text.drain(..'\u{FEFF}'.len_utf8());
    }
    if text.contains('\r') && !text.contains('\n') {
        text = text.replace('\r', "\n");
    }
    Ok((text, hash))
}

#[inline]
pub fn parent_rel_dir(rel_path: &str) -> String {
    parent_rel_dir_slice(rel_path).to_owned()
}

#[inline]
fn parent_rel_dir_slice(rel_path: &str) -> &str {
    match rel_path.rsplit_once('/') {
        Some((dir, _)) => dir,
        None => "",
    }
}

/// Computes a smooth, bounded `[0.0, 0.92]` progress fraction during Phase 0 directory
/// discovery where the final file count is not yet known.
///
/// Uses a square-root multi-scale curve when no cached file count exists so progress rises
/// steadily across 1k → 1M entries instead of jumping early and plateauing on large monorepos.
#[inline]
fn discovery_progress_fraction(
    entries_seen: usize,
    files_kept: usize,
    expected_files: Option<usize>,
) -> f32 {
    let r = (entries_seen as f32).sqrt();
    let sqrt_curve = (r / (r + 180.0)) * 0.92;
    let est = match expected_files {
        Some(exp) if exp > 0 => ((files_kept as f32) / (exp as f32) * 0.92).min(0.92),
        _ => sqrt_curve,
    };
    est.clamp(0.0, 0.92)
}

fn insert_ancestor_folders(set: &mut BTreeSet<String>, rel_dir: &str) {
    if rel_dir.is_empty() {
        return;
    }
    let mut cur = rel_dir;
    while !cur.is_empty() {
        if !set.insert(cur.to_owned()) {
            break;
        }
        cur = match cur.rsplit_once('/') {
            Some((parent, _)) => parent,
            None => "",
        };
    }
}

use ce_semantics::KnownUnparsedExtensions;
use ce_semantics::typed_bridge::{classify_artifact_role, should_index_discovered_file};

/// Scans `root` respecting `.gitignore`, `.ceignore`, `.ce/settings.json` excludes, and
/// `DEFAULT_IGNORE_DIRS`, returning counts of unindexed **textual** file extensions that have
/// neither a `FileParser` nor a `ProjectParser` manifest/config handler and are not binary/media
/// assets or documentation.
pub fn scan_unindexed_extensions(
    root: &Path,
    parsers: &ParserRegistry,
) -> std::collections::BTreeMap<String, usize> {
    use std::sync::atomic::{AtomicUsize, Ordering};

    const MAX_VISITED: usize = 50_000;
    const MAX_BINARY_SAMPLES_PER_EXT: usize = 4;

    let mut counts: std::collections::BTreeMap<String, usize> = std::collections::BTreeMap::new();
    if !root.is_dir() {
        return counts;
    }

    let (settings_excludes, _, _) = read_ce_settings(root);
    let exclude_patterns = std::sync::Arc::new(settings_excludes);
    let exclude_for_filter = std::sync::Arc::clone(&exclude_patterns);
    let root_for_filter = root.to_path_buf();

    let threads = bounded_walk_threads();
    let mut builder = WalkBuilder::new(root);
    builder
        .threads(threads)
        .hidden(true)
        .follow_links(false)
        .git_ignore(true)
        .git_global(true)
        .git_exclude(true)
        .require_git(false)
        .ignore(true)
        .parents(true)
        .add_custom_ignore_filename(".ceignore");

    builder.filter_entry(move |entry| {
        if entry.depth() == 0 {
            return true;
        }
        let is_dir = entry.file_type().is_some_and(|ft| ft.is_dir());
        let Some(name) = entry.file_name().to_str() else {
            return true;
        };
        if !is_dir {
            return true;
        }
        if is_linked_git_worktree(entry.path()) {
            return false;
        }
        if crate::options::DEFAULT_IGNORE_DIRS
            .iter()
            .any(|d| d.eq_ignore_ascii_case(name))
        {
            return false;
        }
        if !exclude_for_filter.is_empty()
            && let Ok(stripped) = entry.path().strip_prefix(&root_for_filter)
        {
            let rel = normalize_rel_path(&stripped.to_string_lossy());
            if !rel.is_empty() && matches_exclude_pattern(&rel, &exclude_for_filter) {
                return false;
            }
        }
        true
    });

    type ExtBucket = (usize, Vec<PathBuf>);
    let visited = AtomicUsize::new(0);
    let merged: Mutex<FxHashMap<String, ExtBucket>> = Mutex::new(FxHashMap::default());

    builder.build_parallel().run(|| {
        let exclude_ref = std::sync::Arc::clone(&exclude_patterns);
        let visited_ref = &visited;
        let merged_ref = &merged;

        struct LocalFlush<'a> {
            local: FxHashMap<String, ExtBucket>,
            merged: &'a Mutex<FxHashMap<String, ExtBucket>>,
        }
        impl Drop for LocalFlush<'_> {
            fn drop(&mut self) {
                if self.local.is_empty() {
                    return;
                }
                if let Ok(mut guard) = self.merged.lock() {
                    for (ext, (cnt, samples)) in self.local.drain() {
                        let entry = guard.entry(ext).or_insert_with(|| (0, Vec::new()));
                        entry.0 += cnt;
                        for p in samples {
                            if entry.1.len() < MAX_BINARY_SAMPLES_PER_EXT {
                                entry.1.push(p);
                            } else {
                                break;
                            }
                        }
                    }
                }
            }
        }

        let mut flusher = LocalFlush {
            local: FxHashMap::default(),
            merged: merged_ref,
        };

        Box::new(move |entry_res| {
            if visited_ref.fetch_add(1, Ordering::Relaxed) >= MAX_VISITED {
                return ignore::WalkState::Quit;
            }
            let Ok(entry) = entry_res else {
                return ignore::WalkState::Continue;
            };
            if !entry.file_type().is_some_and(|ft| ft.is_file()) {
                return ignore::WalkState::Continue;
            }
            let path = entry.path();
            let Some(ext) = path.extension().and_then(|e| e.to_str()) else {
                return ignore::WalkState::Continue;
            };
            let lower = ext.to_ascii_lowercase();

            // O(1) skip for known intentionally-unparsed extensions before path normalization
            // or parser registry lookups.
            if KnownUnparsedExtensions::is_known(&lower) {
                return ignore::WalkState::Continue;
            }

            let Ok(stripped) = path.strip_prefix(root) else {
                return ignore::WalkState::Continue;
            };
            let rel = normalize_rel_path(&stripped.to_string_lossy());
            if !exclude_ref.is_empty() && matches_exclude_pattern(&rel, &exclude_ref) {
                return ignore::WalkState::Continue;
            }
            let Some(fname) = path.file_name().and_then(|n| n.to_str()) else {
                return ignore::WalkState::Continue;
            };

            // Already handled by a Layer 2 manifest parser, project config hook, or Layer 3 file parser.
            if parsers.match_manifest_parser(&rel).is_some()
                || parsers.is_known_config_file(fname)
                || parsers.get_for_path(&rel).is_some()
            {
                return ignore::WalkState::Continue;
            }

            let bucket = flusher.local.entry(lower).or_insert_with(|| (0, Vec::new()));
            bucket.0 += 1;
            if bucket.1.len() < MAX_BINARY_SAMPLES_PER_EXT {
                bucket.1.push(path.to_path_buf());
            }
            ignore::WalkState::Continue
        })
    });

    // Probe at most `MAX_BINARY_SAMPLES_PER_EXT` files per distinct unknown extension instead of
    // opening every file on disk (avoids thousands of redundant `File::open` syscalls on repos
    // with thousands of `.test`/`.benchmark`/`.parquet` files).
    if let Ok(mut map) = merged.into_inner() {
        for (lower, (cnt, samples)) in map.drain() {
            let mut saw_text = false;
            let mut saw_binary = false;
            for sample in &samples {
                match probe_file_content_kind(sample) {
                    FileContentProbe::Text => {
                        saw_text = true;
                        break;
                    }
                    FileContentProbe::Binary => {
                        saw_binary = true;
                    }
                    FileContentProbe::Empty => {}
                }
            }
            if saw_text || !saw_binary {
                counts.insert(format!(".{lower}"), cnt);
            }
        }
    }

    counts
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FileContentProbe {
    Empty,
    Text,
    Binary,
}

fn probe_file_content_kind(path: &Path) -> FileContentProbe {
    use std::io::Read;
    let Ok(mut file) = std::fs::File::open(path) else {
        return FileContentProbe::Empty;
    };
    let mut buf = [0u8; 512];
    let Ok(n) = file.read(&mut buf) else {
        return FileContentProbe::Empty;
    };
    if n == 0 {
        return FileContentProbe::Empty;
    }
    let slice = &buf[..n];
    // UTF-16 BOM is text, not binary.
    if slice.starts_with(&[0xFF, 0xFE]) || slice.starts_with(&[0xFE, 0xFF]) {
        return FileContentProbe::Text;
    }
    if slice.contains(&0) {
        return FileContentProbe::Binary;
    }
    // Reject non-UTF8 binary blobs (e.g. Java `.class` / compressed streams without NUL bytes),
    // tolerating a single truncated multi-byte UTF-8 sequence at the 512-byte buffer boundary.
    if let Err(err) = std::str::from_utf8(slice)
        && (err.error_len().is_some() || n - err.valid_up_to() > 4)
    {
        return FileContentProbe::Binary;
    }
    let non_text = slice
        .iter()
        .filter(|&&b| b < 0x09 || (b > 0x0D && b < 0x20 && b != 0x1B))
        .count();
    if non_text * 10 > n * 3 {
        FileContentProbe::Binary
    } else {
        FileContentProbe::Text
    }
}

fn format_mtime_secs(meta: &std::fs::Metadata) -> String {
    match meta.modified().and_then(|t| {
        t.duration_since(UNIX_EPOCH)
            .map_err(std::io::Error::other)
    }) {
        Ok(d) => format!("{}.{:09}", d.as_secs(), d.subsec_nanos()),
        Err(_) => "0.000000000".to_owned(),
    }
}

fn dir_contains_any_manifest(
    dir: &Path,
    patterns: &[&'static str],
    cache: &Mutex<FxHashMap<PathBuf, Vec<String>>>,
) -> bool {
    let Ok(mut guard) = cache.lock() else {
        return false;
    };
    let entries = guard.entry(dir.to_path_buf()).or_insert_with(|| {
        std::fs::read_dir(dir)
            .ok()
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|e| {
                let is_file = e.file_type().ok().is_some_and(|ft| ft.is_file());
                is_file.then(|| e.file_name().to_string_lossy().to_ascii_lowercase())
            })
            .collect()
    });
    entries
        .iter()
        .any(|fname| patterns.iter().any(|pat| matches_manifest_pattern(fname, pat)))
}

#[inline]
fn matches_manifest_pattern(fname_lower: &str, pattern: &str) -> bool {
    if let Some(suffix) = pattern.strip_prefix('*') {
        if let Some(mid) = suffix.strip_suffix('*') {
            if !mid.bytes().any(|b| b.is_ascii_uppercase()) {
                fname_lower.contains(mid)
            } else {
                fname_lower.contains(&mid.to_ascii_lowercase())
            }
        } else {
            let s = suffix.as_bytes();
            let f = fname_lower.as_bytes();
            f.len() >= s.len() && f[f.len() - s.len()..].eq_ignore_ascii_case(s)
        }
    } else if let Some(prefix) = pattern.strip_suffix('*') {
        let p = prefix.as_bytes();
        let f = fname_lower.as_bytes();
        f.len() >= p.len() && f[..p.len()].eq_ignore_ascii_case(p)
    } else {
        fname_lower.eq_ignore_ascii_case(pattern)
    }
}

/// Checks if `target` sits inside an enclosing ancestor directory containing a project manifest
/// when `target` itself does not declare a project manifest or repository/workspace root (`.git` / `.ce`).
///
/// Never climbs past a `.git` or `.ce` workspace boundary so scanning a repository whose manifests
/// live in subdirectories (e.g. `cli/Cargo.toml`) never escapes into an unrelated parent folder.
pub fn resolve_enclosing_workspace_dir(
    target: &Path,
    parsers: &ParserRegistry,
    allow_git_root: bool,
) -> Option<PathBuf> {
    if !target.is_dir()
        || target.join(".git").exists()
        || target.join(".ce").is_dir()
        || dir_has_any_manifest(target, parsers)
    {
        return None;
    }
    let temp_dir = std::env::temp_dir();
    let temp_canon = std::fs::canonicalize(&temp_dir).ok();
    let mut cur = target.parent()?;
    for _ in 0..6 {
        // Never promote the OS temp directory (`/tmp`, `%TEMP%`) into an enclosing workspace
        // even if unrelated tools (e.g. MSBuild/ReSharper temp `.proj` files) drop files there.
        if cur == temp_dir
            || temp_canon
                .as_ref()
                .is_some_and(|tc| std::fs::canonicalize(cur).ok().as_ref() == Some(tc))
        {
            break;
        }
        if dir_has_any_manifest(cur, parsers) {
            return Some(cur.to_path_buf());
        }
        let is_repo_boundary = cur.join(".git").exists() || cur.join(".ce").is_dir();
        if is_repo_boundary {
            return allow_git_root.then(|| cur.to_path_buf());
        }
        cur = cur.parent()?;
    }
    None
}

/// Checks if two paths share an immediate or nearby common workspace ancestor (at least 2 path
/// components deep so we never promote filesystem root or `/` or `C:\`).
pub fn common_workspace_ancestor(a: &Path, b: &Path) -> Option<PathBuf> {
    let comps_a: Vec<_> = a.components().collect();
    let comps_b: Vec<_> = b.components().collect();
    let mut shared = PathBuf::new();
    let mut depth = 0usize;
    for (ca, cb) in comps_a.iter().zip(comps_b.iter()) {
        if ca != cb {
            break;
        }
        shared.push(ca.as_os_str());
        if matches!(ca, std::path::Component::Normal(_)) {
            depth += 1;
        }
    }
    (depth >= 2 && shared.is_dir()).then_some(shared)
}

fn dir_has_any_manifest(dir: &Path, parsers: &ParserRegistry) -> bool {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return false;
    };
    rd.flatten().any(|entry| {
        entry.file_type().ok().is_some_and(|ft| ft.is_file())
            && parsers
                .match_manifest_parser(&entry.file_name().to_string_lossy())
                .is_some()
    })
}

fn collect_enclosing_manifests(
    root: &Path,
    walk_root: &Path,
    parsers: &ParserRegistry,
    options: &IndexOptions,
    seen_files: &BTreeSet<String>,
    folder_set: &mut BTreeSet<String>,
    out: &mut Vec<DiscoveredFile>,
) {
    let mut cur = walk_root.parent();
    while let Some(dir) = cur {
        if !dir.starts_with(root) {
            break;
        }
        if let Ok(rd) = std::fs::read_dir(dir) {
            for entry in rd.flatten() {
                if !entry.file_type().ok().is_some_and(|ft| ft.is_file()) {
                    continue;
                }
                let entry_path = entry.path();
                let Ok(stripped) = entry_path.strip_prefix(root) else {
                    continue;
                };
                let rel_path = normalize_rel_path(&stripped.to_string_lossy());
                if rel_path.is_empty()
                    || seen_files.contains(&rel_path)
                    || parsers.match_manifest_parser(&rel_path).is_none()
                {
                    continue;
                }
                let Ok(meta) = entry.metadata() else {
                    continue;
                };
                let file_name = rel_path.rsplit('/').next().unwrap_or(&rel_path).to_owned();
                let extension = file_name
                    .rsplit_once('.')
                    .map(|(_, ext)| ext.to_ascii_lowercase());
                let rel_dir = parent_rel_dir(&rel_path);
                insert_ancestor_folders(folder_set, &rel_dir);
                out.push(DiscoveredFile {
                    rel_path,
                    rel_dir,
                    file_name,
                    extension,
                    size_bytes: meta.len(),
                    mtime_utc: format_mtime_secs(&meta),
                    is_manifest: true,
                    is_oversized: meta.len() > options.parsing.max_file_size_bytes,
                    artifact_role: ArtifactRole::Manifest,
                    cached_hash: None,
                });
            }
        }
        if dir == root {
            break;
        }
        cur = dir.parent();
    }
    out.sort_by(|a, b| a.rel_path.cmp(&b.rel_path));
}

/// Reads and parses `.ce/settings.json` (respecting `CE_DATA_DIR`) as raw JSON.
/// Lives in `discovery.rs` so all filesystem I/O in `ce-indexing` stays strictly confined here.
pub(crate) fn read_workspace_settings_json(root: &Path) -> Option<serde_json::Value> {
    let candidate = ce_storage::resolve_ce_data_dir(root).join("settings.json");
    let path = if candidate.is_file() {
        candidate
    } else {
        root.join(".ce").join("settings.json")
    };
    let raw = std::fs::read_to_string(&path).ok()?;
    serde_json::from_str::<serde_json::Value>(&raw).ok()
}

fn read_ce_settings(root: &Path) -> (Vec<String>, Vec<String>, String) {
    let candidate = ce_storage::resolve_ce_data_dir(root).join("settings.json");
    let path = if candidate.is_file() {
        candidate
    } else {
        root.join(".ce").join("settings.json")
    };
    let Ok(raw) = std::fs::read_to_string(&path) else {
        return (Vec::new(), Vec::new(), String::new());
    };
    let hash = crate::ids::sha256_hex(raw.as_bytes());
    let Ok(val) = serde_json::from_str::<serde_json::Value>(&raw) else {
        return (Vec::new(), Vec::new(), hash);
    };
    let mut excludes = Vec::new();
    if let Some(arr) = val.get("exclude").and_then(|v| v.as_array()) {
        for item in arr {
            if let Some(s) = item.as_str() {
                let norm = normalize_rel_path(s.trim());
                if !norm.is_empty() && !excludes.contains(&norm) {
                    excludes.push(norm);
                }
            }
        }
    }
    let mut placeholders = Vec::new();
    if let Some(arr) = val
        .get("messaging")
        .and_then(|m| m.get("placeholderTopics"))
        .and_then(|v| v.as_array())
    {
        for item in arr {
            if let Some(s) = item.as_str() {
                let t = s.trim().to_owned();
                if !t.is_empty() && !placeholders.contains(&t) {
                    placeholders.push(t);
                }
            }
        }
    }
    (excludes, placeholders, hash)
}

fn matches_exclude_pattern(rel: &str, patterns: &[String]) -> bool {
    let rel_low = rel.to_ascii_lowercase();
    for pat in patterns {
        let p = pat.to_ascii_lowercase();
        let clean = p.trim_start_matches("**/").trim_end_matches("/**");
        if clean.is_empty() {
            continue;
        }
        if let Some(ext) = clean.strip_prefix("*.") {
            if rel_low.ends_with(&format!(".{ext}")) {
                return true;
            }
            continue;
        }
        if rel_low == clean
            || rel_low
                .strip_prefix(clean)
                .is_some_and(|rest| rest.starts_with('/'))
            || rel_low.split('/').any(|seg| seg == clean)
        {
            return true;
        }
    }
    false
}

fn load_workspace_custom_detectors(root: &Path) -> (Vec<CustomDetectorSpec>, String) {
    let mut dir = ce_storage::resolve_ce_data_dir(root).join("detectors");
    if !dir.is_dir() {
        let fallback = root.join(".ce").join("detectors");
        if !fallback.is_dir() {
            return (Vec::new(), String::new());
        }
        dir = fallback;
    }
    let mut files = Vec::new();
    collect_yaml_detector_files(&dir, &mut files);
    files.sort();

    let mut specs = Vec::new();
    let mut hash_buf = String::new();
    for path in files {
        let Ok(raw) = std::fs::read_to_string(&path) else {
            continue;
        };
        hash_buf.push_str(&path.to_string_lossy());
        hash_buf.push(':');
        hash_buf.push_str(&raw);
        hash_buf.push('\n');
        specs.extend(parse_detector_yaml_docs(&raw));
    }
    let hash = if hash_buf.is_empty() {
        String::new()
    } else {
        crate::ids::sha256_hex(hash_buf.as_bytes())
    };
    (specs, hash)
}

fn collect_yaml_detector_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let p = entry.path();
        if p.is_dir() {
            collect_yaml_detector_files(&p, out);
        } else if let Some(ext) = p.extension().and_then(|e| e.to_str())
            && (ext.eq_ignore_ascii_case("yaml") || ext.eq_ignore_ascii_case("yml"))
        {
            out.push(p);
        }
    }
}

fn strip_yaml_quotes(s: &str) -> String {
    let t = s.trim();
    if let Some(inner) = t.strip_prefix('"').and_then(|x| x.strip_suffix('"')) {
        return inner.to_owned();
    }
    if let Some(inner) = t.strip_prefix('\'').and_then(|x| x.strip_suffix('\'')) {
        return inner.to_owned();
    }
    t.to_owned()
}

fn parse_inline_yaml_list(val: &str) -> Vec<String> {
    let t = val.trim();
    if let Some(inner) = t.strip_prefix('[').and_then(|x| x.strip_suffix(']')) {
        return inner
            .split(',')
            .map(strip_yaml_quotes)
            .filter(|s| !s.is_empty())
            .collect();
    }
    let single = strip_yaml_quotes(t);
    if single.is_empty() {
        Vec::new()
    } else {
        vec![single]
    }
}

fn parse_detector_yaml_docs(raw: &str) -> Vec<CustomDetectorSpec> {
    let mut out = Vec::new();
    let mut chunk = String::new();
    for line in raw.lines() {
        if line.trim() == "---" {
            if !chunk.trim().is_empty()
                && let Some(spec) = parse_single_detector_yaml(&chunk)
            {
                out.push(spec);
            }
            chunk.clear();
        } else {
            chunk.push_str(line);
            chunk.push('\n');
        }
    }
    if !chunk.trim().is_empty()
        && let Some(spec) = parse_single_detector_yaml(&chunk)
    {
        out.push(spec);
    }
    out
}

fn parse_single_detector_yaml(doc: &str) -> Option<CustomDetectorSpec> {
    let mut spec = CustomDetectorSpec::default();
    let mut top_section = String::new();
    let mut sub_section = String::new();
    let mut sub_map_indent: Option<usize> = None;

    for raw_line in doc.lines() {
        let no_comment = raw_line.split(" #").next().unwrap_or(raw_line);
        let trimmed = no_comment.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let indent = no_comment.len() - no_comment.trim_start().len();

        if indent == 0 && !trimmed.starts_with('-') {
            sub_section.clear();
            sub_map_indent = None;
            if let Some((k, v)) = trimmed.split_once(':') {
                let key = k.trim();
                let val = v.trim();
                top_section = key.to_owned();
                if !val.is_empty() {
                    assign_top_scalar_or_inline(&mut spec, key, val);
                }
            }
            continue;
        }

        if let Some(item_rest) = trimmed.strip_prefix('-') {
            let item = item_rest.trim();
            if is_simple_top_list(&top_section) {
                if !item.is_empty() {
                    push_top_list_item(&mut spec, &top_section, &strip_yaml_quotes(item));
                }
                continue;
            }
            if sub_map_indent.is_none_or(|mi| indent < mi) {
                sub_section.clear();
                sub_map_indent = None;
                push_section_item(&mut spec, &top_section);
                if let Some((k, v)) = item.split_once(':') {
                    apply_section_kv(&mut spec, &top_section, k.trim(), v.trim(), indent + 2, &mut sub_section, &mut sub_map_indent);
                }
                continue;
            }
            if !sub_section.is_empty() && !item.is_empty() {
                apply_section_list_item(&mut spec, &top_section, &sub_section, &strip_yaml_quotes(item));
            }
            continue;
        }

        if let Some(mi) = sub_map_indent
            && indent >= mi
            && sub_section == "annotation_to_http_method"
            && let Some((k, v)) = trimmed.split_once(':')
            && let Some(rule) = spec.annotation_endpoints.last_mut()
        {
            rule.annotation_to_http_method
                .push((strip_yaml_quotes(k.trim()), strip_yaml_quotes(v.trim())));
            continue;
        }

        sub_map_indent = None;
        if let Some((k, v)) = trimmed.split_once(':') {
            apply_section_kv(
                &mut spec,
                &top_section,
                k.trim(),
                v.trim(),
                indent,
                &mut sub_section,
                &mut sub_map_indent,
            );
        }
    }

    if spec.id.is_empty() {
        return None;
    }
    if spec.emit_node_kind.is_empty() {
        spec.emit_node_kind = "ExternalService".to_owned();
    }
    if spec.emit_rel_kind.is_empty() {
        spec.emit_rel_kind = "SERVICE_CALL".to_owned();
    }
    Some(spec)
}

fn is_simple_top_list(key: &str) -> bool {
    key == "languages"
        || key == "supported_patterns"
        || key == "match_callees"
        || key == "match_decorators"
}

fn assign_top_scalar_or_inline(spec: &mut CustomDetectorSpec, key: &str, val: &str) {
    if key == "id" {
        spec.id = strip_yaml_quotes(val);
    } else if key == "name" {
        spec.name = strip_yaml_quotes(val);
    } else if key == "emit_node_kind" {
        spec.emit_node_kind = strip_yaml_quotes(val);
    } else if key == "emit_rel_kind" {
        spec.emit_rel_kind = strip_yaml_quotes(val);
    } else if key == "languages" {
        spec.languages = parse_inline_yaml_list(val);
    } else if key == "supported_patterns" {
        spec.supported_patterns = parse_inline_yaml_list(val);
    } else if key == "match_callees" {
        spec.match_callees = parse_inline_yaml_list(val);
    } else if key == "match_decorators" {
        spec.match_decorators = parse_inline_yaml_list(val);
    }
}

fn push_top_list_item(spec: &mut CustomDetectorSpec, key: &str, val: &str) {
    if val.is_empty() {
        return;
    }
    if key == "languages" {
        spec.languages.push(val.to_owned());
    } else if key == "supported_patterns" {
        spec.supported_patterns.push(val.to_owned());
    } else if key == "match_callees" {
        spec.match_callees.push(val.to_owned());
    } else if key == "match_decorators" {
        spec.match_decorators.push(val.to_owned());
    }
}

fn push_section_item(spec: &mut CustomDetectorSpec, section: &str) {
    if section == "annotation_endpoints" {
        spec.annotation_endpoints.push(CustomAnnotationEndpointRule::default());
    } else if section == "orm_tables" {
        spec.orm_tables.push(CustomOrmTableRule::default());
    } else if section == "messaging_brokers" {
        spec.messaging_brokers.push(CustomMessagingBrokerRule::default());
    } else if section == "class_hierarchy_sinks" {
        spec.class_hierarchy_sinks
            .push(CustomClassHierarchySinkRule::default());
    } else if section == "annotation_sinks" {
        spec.annotation_sinks.push(CustomAnnotationSinkRule::default());
    }
}

fn apply_section_kv(
    spec: &mut CustomDetectorSpec,
    section: &str,
    key: &str,
    val: &str,
    indent: usize,
    sub_section: &mut String,
    sub_map_indent: &mut Option<usize>,
) {
    if val.is_empty() {
        *sub_section = key.to_owned();
        if key == "annotation_to_http_method" {
            *sub_map_indent = Some(indent + 1);
        }
        return;
    }
    if section == "annotation_endpoints"
        && let Some(rule) = spec.annotation_endpoints.last_mut()
    {
        if key == "route_prefix_annotation_names" {
            rule.route_prefix_annotation_names = parse_inline_yaml_list(val);
        } else if key == "protocol" {
            rule.protocol = Some(strip_yaml_quotes(val));
        } else if key == "framework" {
            rule.framework = Some(strip_yaml_quotes(val));
        }
    } else if section == "orm_tables"
        && let Some(rule) = spec.orm_tables.last_mut()
    {
        if key == "table_annotation_names" {
            rule.table_annotation_names = parse_inline_yaml_list(val);
        } else if key == "table_name_arg_names" {
            rule.table_name_arg_names = parse_inline_yaml_list(val);
        } else if key == "entity_base_types" {
            rule.entity_base_types = parse_inline_yaml_list(val);
        }
    } else if section == "messaging_brokers"
        && let Some(rule) = spec.messaging_brokers.last_mut()
    {
        if key == "protocol" {
            rule.protocol = strip_yaml_quotes(val);
        } else if key == "listener_annotation_names" {
            rule.listener_annotation_names = parse_inline_yaml_list(val);
        } else if key == "publish_method_names" {
            rule.publish_method_names = parse_inline_yaml_list(val);
        } else if key == "publish_receiver_substrings" {
            rule.publish_receiver_substrings = parse_inline_yaml_list(val);
        } else if key == "subscribe_method_names" {
            rule.subscribe_method_names = parse_inline_yaml_list(val);
        } else if key == "topic_arg_index" {
            rule.topic_arg_index = val.parse::<usize>().ok();
        }
    } else if section == "class_hierarchy_sinks"
        && let Some(rule) = spec.class_hierarchy_sinks.last_mut()
    {
        if key == "base_type_names" || key == "base_types" {
            rule.base_type_names = parse_inline_yaml_list(val);
        } else if key == "method_names" {
            rule.method_names = parse_inline_yaml_list(val);
        } else if key == "target_node_kind" {
            rule.target_node_kind = strip_yaml_quotes(val);
        } else if key == "target_relation" {
            rule.target_relation = strip_yaml_quotes(val);
        } else if key == "target_name" {
            rule.target_name = Some(strip_yaml_quotes(val));
        }
    } else if section == "annotation_sinks"
        && let Some(rule) = spec.annotation_sinks.last_mut()
    {
        if key == "annotation_names" {
            rule.annotation_names = parse_inline_yaml_list(val);
        } else if key == "target_node_kind" {
            rule.target_node_kind = strip_yaml_quotes(val);
        } else if key == "target_relation" {
            rule.target_relation = strip_yaml_quotes(val);
        } else if key == "target_name" {
            rule.target_name = Some(strip_yaml_quotes(val));
        }
    }
}

fn apply_section_list_item(
    spec: &mut CustomDetectorSpec,
    section: &str,
    sub_section: &str,
    val: &str,
) {
    if val.is_empty() {
        return;
    }
    if section == "annotation_endpoints"
        && let Some(rule) = spec.annotation_endpoints.last_mut()
        && sub_section == "route_prefix_annotation_names"
    {
        rule.route_prefix_annotation_names.push(val.to_owned());
    } else if section == "orm_tables"
        && let Some(rule) = spec.orm_tables.last_mut()
    {
        if sub_section == "table_annotation_names" {
            rule.table_annotation_names.push(val.to_owned());
        } else if sub_section == "table_name_arg_names" {
            rule.table_name_arg_names.push(val.to_owned());
        } else if sub_section == "entity_base_types" {
            rule.entity_base_types.push(val.to_owned());
        }
    } else if section == "messaging_brokers"
        && let Some(rule) = spec.messaging_brokers.last_mut()
    {
        if sub_section == "listener_annotation_names" {
            rule.listener_annotation_names.push(val.to_owned());
        } else if sub_section == "publish_method_names" {
            rule.publish_method_names.push(val.to_owned());
        } else if sub_section == "publish_receiver_substrings" {
            rule.publish_receiver_substrings.push(val.to_owned());
        } else if sub_section == "subscribe_method_names" {
            rule.subscribe_method_names.push(val.to_owned());
        }
    } else if section == "class_hierarchy_sinks"
        && let Some(rule) = spec.class_hierarchy_sinks.last_mut()
    {
        if sub_section == "base_type_names" || sub_section == "base_types" {
            rule.base_type_names.push(val.to_owned());
        } else if sub_section == "method_names" {
            rule.method_names.push(val.to_owned());
        }
    } else if section == "annotation_sinks"
        && let Some(rule) = spec.annotation_sinks.last_mut()
        && sub_section == "annotation_names"
    {
        rule.annotation_names.push(val.to_owned());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ce_parser_sdk::{ParseContext, ParseResult, ParserId, ProjectParser};
    use ce_uast::{NodeId, NodePayload, NodeRange, TextSpan, UastArena};

    struct DummyManifestParser;
    impl ProjectParser for DummyManifestParser {
        fn id(&self) -> ParserId {
            ParserId("dummy.manifest")
        }
        fn ecosystem(&self) -> &'static str {
            "dummy"
        }
        fn manifest_patterns(&self) -> &'static [&'static str] {
            &["dummy.mod", "*.dproj"]
        }
        fn ignore_dirs(&self) -> &'static [&'static str] {
            &["scoped_cache"]
        }
        fn preferred_parsers(&self) -> &'static [ParserId] {
            &[]
        }
        fn parse_manifest_to_uast(
            &self,
            _ctx: &ParseContext<'_>,
        ) -> ParseResult<(UastArena, NodeId)> {
            let mut arena = UastArena::with_capacity(4);
            let root = arena.alloc(
                TextSpan::default(),
                NodePayload::Document {
                    children: NodeRange::EMPTY,
                },
            );
            Ok((arena, root))
        }
    }

    #[test]
    fn scoped_ignore_prunes_only_matching_project_dir() {
        let tmp = std::env::temp_dir().join(format!("ce_disc_test_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(tmp.join("owned/scoped_cache")).expect("create dir");
        std::fs::create_dir_all(tmp.join("glob_owned/scoped_cache")).expect("create dir");
        std::fs::create_dir_all(tmp.join("unowned/scoped_cache")).expect("create dir");
        std::fs::write(tmp.join("owned/dummy.mod"), "").expect("write file");
        std::fs::write(tmp.join("owned/scoped_cache/skip.env"), "").expect("write file");
        std::fs::write(tmp.join("glob_owned/app.dproj"), "").expect("write file");
        std::fs::write(tmp.join("glob_owned/scoped_cache/skip2.env"), "").expect("write file");
        std::fs::write(tmp.join("unowned/scoped_cache/keep.env"), "").expect("write file");
        std::fs::write(tmp.join("unowned/scoped_cache/logo.webp"), "").expect("write file");

        let mut reg = ParserRegistry::new();
        reg.register_project_parser(DummyManifestParser);
        let opts = IndexOptions::new(&tmp, tmp.join("out.db")).with_clear(true);
        let res = discover_workspace(&opts, &reg, None).expect("discover");
        let paths: Vec<&str> = res.files.iter().map(|f| f.rel_path.as_str()).collect();

        assert!(paths.contains(&"unowned/scoped_cache/keep.env"), "paths={paths:?}");
        assert!(!paths.contains(&"unowned/scoped_cache/logo.webp"), "binary/image asset must be filtered out: paths={paths:?}");
        assert!(!paths.contains(&"owned/scoped_cache/skip.env"), "paths={paths:?}");
        assert!(!paths.contains(&"glob_owned/scoped_cache/skip2.env"), "paths={paths:?}");
        assert!(!res.folders.iter().any(|d| d == "owned/scoped_cache" || d == "glob_owned/scoped_cache"));

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn enclosing_workspace_stops_at_git_or_ce_boundary() {
        let tmp = std::env::temp_dir().join(format!("ce_enclosing_test_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        let repo_git = tmp.join("repo_git");
        let repo_ce = tmp.join("repo_ce");
        std::fs::create_dir_all(repo_git.join(".git")).expect("create .git");
        std::fs::create_dir_all(repo_git.join("cli")).expect("create cli");
        std::fs::create_dir_all(repo_ce.join(".ce")).expect("create .ce");
        std::fs::create_dir_all(repo_ce.join("cli")).expect("create cli");
        // Put an unrelated parent manifest above both repos.
        std::fs::write(tmp.join("dummy.mod"), "").expect("write parent manifest");
        std::fs::write(repo_git.join("cli/app.dproj"), "").expect("write repo_git sub manifest");
        std::fs::write(repo_ce.join("cli/app.dproj"), "").expect("write repo_ce sub manifest");

        let mut reg = ParserRegistry::new();
        reg.register_project_parser(DummyManifestParser);

        assert_eq!(
            resolve_enclosing_workspace_dir(&repo_git, &reg, true),
            None,
            "scanning a .git repo root must never escape into a parent directory"
        );
        assert_eq!(
            resolve_enclosing_workspace_dir(&repo_ce, &reg, true),
            None,
            "scanning a .ce workspace root must never escape into a parent directory"
        );
        assert_eq!(
            resolve_enclosing_workspace_dir(&repo_git.join("cli"), &reg, true),
            None,
            "climbing from a subdir must stop at the .git boundary instead of escaping to parent"
        );

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn negated_ceignore_respects_exclude_patterns() {
        let tmp = std::env::temp_dir().join(format!("ce_neg_excl_test_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(tmp.join("ignored")).expect("create dir");
        std::fs::create_dir_all(tmp.join(".ce")).expect("create .ce");
        std::fs::write(
            tmp.join(".ce/settings.json"),
            r#"{ "exclude": ["ignored/secret.env"] }"#,
        )
        .expect("write settings.json");
        std::fs::write(tmp.join(".ceignore"), "ignored/*\n!ignored/secret.env\n!ignored/keep.env\n")
            .expect("write .ceignore");
        std::fs::write(tmp.join("ignored/secret.env"), "A=1").expect("write secret");
        std::fs::write(tmp.join("ignored/keep.env"), "B=2").expect("write keep");

        let reg = ParserRegistry::new();
        let opts = IndexOptions::new(&tmp, tmp.join("out.db")).with_clear(true);
        let res = discover_workspace(&opts, &reg, None).expect("discover");
        let paths: Vec<&str> = res.files.iter().map(|f| f.rel_path.as_str()).collect();

        assert!(paths.contains(&"ignored/keep.env"), "negated file should be kept: {paths:?}");
        assert!(
            !paths.contains(&"ignored/secret.env"),
            "explicit exclude_patterns must still override .ceignore negation: {paths:?}"
        );

        let _ = std::fs::remove_dir_all(&tmp);
    }
}
