//! Phase 0: Single `ignore`-aware workspace walk with fast `(size, mtime)` metadata diffing.
//!
//! SHA-256 hashing is skipped for files whose `(size_bytes, mtime_utc)` matches `file_registry`
//! when incremental caching is active (`!options.clear`).

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::UNIX_EPOCH;

use ce_ontology::{ArtifactRole, GitSettingsProps};
use ce_parser_sdk::ParserRegistry;
use ce_storage::StoredSnapshotCache;
use ignore::WalkBuilder;
use rustc_hash::FxHashMap;

use crate::error::{IndexError, IndexResult};
use crate::ids::{normalize_rel_path, sha256_hex};
use crate::options::IndexOptions;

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

/// Complete sorted output of Phase 0 workspace discovery.
#[derive(Debug, Default)]
pub struct DiscoveryResult {
    /// Normalized relative folder paths sorted lexicographically (excluding workspace root `""`).
    pub folders: Vec<String>,
    /// Normalized relative files sorted lexicographically by `rel_path`.
    pub files: Vec<DiscoveredFile>,
    /// Manifest paths present in cache previously that no longer exist on disk.
    pub deleted_paths: Vec<String>,
    /// Optional `.git` metadata discovered at workspace root.
    pub git_settings: Option<GitSettingsProps>,
    /// All `.git` repositories discovered at workspace root and nested subdirectories `(rel_dir, props)`.
    pub git_repos: Vec<(String, GitSettingsProps)>,
}

/// Walks `options.workspace_root` once respecting `.gitignore` and ignore directories.
pub fn discover_workspace(
    options: &IndexOptions,
    parsers: &ParserRegistry,
    cache: Option<&StoredSnapshotCache>,
) -> IndexResult<DiscoveryResult> {
    let root = &options.workspace_root;
    if !root.is_dir() {
        return Err(IndexError::InvalidWorkspaceRoot(root.clone()));
    }

    let mut builder = WalkBuilder::new(root);
    builder
        .hidden(false)
        .follow_links(false)
        .git_ignore(options.respect_gitignore)
        .git_global(options.respect_gitignore)
        .git_exclude(options.respect_gitignore)
        .ignore(options.respect_gitignore)
        .parents(options.respect_gitignore);

    // Map non-default ecosystem ignore_dirs -> manifest filename patterns that own them so we prune
    // matching project-local directories during `WalkBuilder::filter_entry` without descending.
    let mut scoped_rules: Vec<(&'static str, Vec<&'static str>)> = Vec::new();
    for pp in parsers.all_project_parsers() {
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
    let parent_entries_cache: Mutex<FxHashMap<PathBuf, Vec<String>>> =
        Mutex::new(FxHashMap::default());

    let extra_ignores = options.extra_ignore_dirs.clone();
    let discovered_git_roots: std::sync::Arc<Mutex<BTreeSet<PathBuf>>> =
        std::sync::Arc::new(Mutex::new(BTreeSet::new()));
    let git_roots_for_filter = std::sync::Arc::clone(&discovered_git_roots);
    builder.filter_entry(move |entry| {
        if entry.depth() == 0 {
            return true;
        }
        let is_dir = entry.file_type().is_some_and(|ft| ft.is_dir());
        let Some(name) = entry.file_name().to_str() else {
            return true;
        };
        if name.eq_ignore_ascii_case(".git") {
            if let Some(parent) = entry.path().parent()
                && let Ok(mut guard) = git_roots_for_filter.lock()
            {
                guard.insert(parent.to_path_buf());
            }
            return false;
        }
        if !is_dir {
            return true;
        }
        if crate::options::DEFAULT_IGNORE_DIRS
            .iter()
            .any(|d| d.eq_ignore_ascii_case(name))
        {
            return false;
        }
        if extra_ignores.iter().any(|d| d.eq_ignore_ascii_case(name)) {
            return false;
        }
        if let Some((_, patterns)) = scoped_rules
            .iter()
            .find(|(ig, _)| ig.eq_ignore_ascii_case(name))
            && let Some(parent) = entry.path().parent()
            && dir_contains_any_manifest(parent, patterns, &parent_entries_cache)
        {
            return false;
        }
        true
    });

    let mut folder_set: BTreeSet<String> = BTreeSet::new();
    let mut files: Vec<DiscoveredFile> = Vec::new();
    let mut seen_files: BTreeSet<String> = BTreeSet::new();

    for entry_res in builder.build() {
        let Ok(entry) = entry_res else {
            continue;
        };
        if entry.depth() == 0 {
            continue;
        }
        let Some(ft) = entry.file_type() else {
            continue;
        };
        let Ok(stripped) = entry.path().strip_prefix(root) else {
            continue;
        };
        let rel_path = normalize_rel_path(&stripped.to_string_lossy());
        if rel_path.is_empty() {
            continue;
        }
        if ft.is_dir() {
            // Only materialize folders that contain at least one kept file (matches ce1 `FinalizeNonEmptyFolders`).
            continue;
        }
        if !ft.is_file() {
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

        let Ok(meta) = entry.metadata() else {
            continue;
        };
        let size_bytes = meta.len();
        let mtime_utc = format_mtime_secs(&meta);
        let rel_dir = parent_rel_dir(&rel_path);
        insert_ancestor_folders(&mut folder_set, &rel_dir);

        let is_oversized = size_bytes > options.max_file_size_bytes;
        let artifact_role = classify_artifact_role(&rel_path, &file_name, extension.as_deref(), is_manifest);

        let cached_hash = cache.and_then(|c| {
            let row = c.files.get(&rel_path)?;
            if row.size_bytes == size_bytes as i64 && row.last_modified_utc == mtime_utc {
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

    files.sort_by(|a, b| a.rel_path.cmp(&b.rel_path));

    let mut deleted_paths: Vec<String> = Vec::new();
    if let Some(c) = cache {
        for cached_path in c.files.keys() {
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
        deleted_paths,
        git_settings: root_git,
        git_repos,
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

/// Reads a single UTF-8 (lossy fallback on invalid bytes) file and returns `(text, sha256_hex)`.
pub fn read_file_and_hash(root: &Path, rel_path: &str) -> IndexResult<(String, String)> {
    let abs = root.join(rel_path);
    let bytes = std::fs::read(&abs).map_err(|source| IndexError::Io { path: abs, source })?;
    let hash = sha256_hex(&bytes);
    let text = match String::from_utf8(bytes) {
        Ok(s) => s,
        Err(err) => String::from_utf8_lossy(err.as_bytes()).into_owned(),
    };
    Ok((text, hash))
}

#[inline]
pub fn parent_rel_dir(rel_path: &str) -> String {
    match rel_path.rsplit_once('/') {
        Some((dir, _)) => dir.to_owned(),
        None => String::new(),
    }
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

use ce_semantics::typed_bridge::{classify_artifact_role, should_index_discovered_file};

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
    let pat = pattern.to_ascii_lowercase();
    if let Some(suffix) = pat.strip_prefix('*') {
        if let Some(mid) = suffix.strip_suffix('*') {
            fname_lower.contains(mid)
        } else {
            fname_lower.ends_with(suffix)
        }
    } else if let Some(prefix) = pat.strip_suffix('*') {
        fname_lower.starts_with(prefix)
    } else {
        fname_lower == pat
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
        std::fs::create_dir_all(tmp.join("owned/scoped_cache")).unwrap();
        std::fs::create_dir_all(tmp.join("glob_owned/scoped_cache")).unwrap();
        std::fs::create_dir_all(tmp.join("unowned/scoped_cache")).unwrap();
        std::fs::write(tmp.join("owned/dummy.mod"), "").unwrap();
        std::fs::write(tmp.join("owned/scoped_cache/skip.env"), "").unwrap();
        std::fs::write(tmp.join("glob_owned/app.dproj"), "").unwrap();
        std::fs::write(tmp.join("glob_owned/scoped_cache/skip2.env"), "").unwrap();
        std::fs::write(tmp.join("unowned/scoped_cache/keep.env"), "").unwrap();
        std::fs::write(tmp.join("unowned/scoped_cache/logo.webp"), "").unwrap();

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
}
