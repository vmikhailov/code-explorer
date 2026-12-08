//! Phase 0: Single `ignore`-aware workspace walk with fast `(size, mtime)` metadata diffing.
//!
//! SHA-256 hashing is skipped for files whose `(size_bytes, mtime_utc)` matches `file_registry`
//! when incremental caching is active (`!options.clear`).

use std::collections::BTreeSet;
use std::path::Path;
use std::time::UNIX_EPOCH;

use ce_ontology::ArtifactRole;
use ce_parser_sdk::ParserRegistry;
use ce_storage::StoredSnapshotCache;
use ignore::WalkBuilder;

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

    let mut ecosystem_ignores: Vec<&'static str> = Vec::new();
    for pp in parsers.all_project_parsers() {
        for &d in pp.ignore_dirs() {
            if !ecosystem_ignores.iter().any(|x| x.eq_ignore_ascii_case(d)) {
                ecosystem_ignores.push(d);
            }
        }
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

    let extra_ignores = options.extra_ignore_dirs.clone();
    builder.filter_entry(move |entry| {
        if entry.depth() == 0 {
            return true;
        }
        let is_dir = entry.file_type().is_some_and(|ft| ft.is_dir());
        if !is_dir {
            return true;
        }
        let Some(name) = entry.file_name().to_str() else {
            return true;
        };
        if crate::options::DEFAULT_IGNORE_DIRS
            .iter()
            .any(|d| d.eq_ignore_ascii_case(name))
        {
            return false;
        }
        if extra_ignores.iter().any(|d| d.eq_ignore_ascii_case(name)) {
            return false;
        }
        !ecosystem_ignores.iter().any(|d| d.eq_ignore_ascii_case(name))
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
            folder_set.insert(rel_path);
            continue;
        }
        if !ft.is_file() {
            continue;
        }
        let Ok(meta) = entry.metadata() else {
            continue;
        };
        let size_bytes = meta.len();
        let mtime_utc = format_mtime_secs(&meta);
        let rel_dir = parent_rel_dir(&rel_path);
        insert_ancestor_folders(&mut folder_set, &rel_dir);

        let file_name = rel_path
            .rsplit('/')
            .next()
            .unwrap_or(&rel_path)
            .to_owned();
        let extension = file_name
            .rsplit_once('.')
            .map(|(_, ext)| ext.to_ascii_lowercase());
        let is_manifest = parsers.match_manifest_parser(&rel_path).is_some();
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

    Ok(DiscoveryResult {
        folders: folder_set.into_iter().collect(),
        files,
        deleted_paths,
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

fn format_mtime_secs(meta: &std::fs::Metadata) -> String {
    match meta.modified().and_then(|t| {
        t.duration_since(UNIX_EPOCH)
            .map_err(std::io::Error::other)
    }) {
        Ok(d) => format!("{}.{:09}", d.as_secs(), d.subsec_nanos()),
        Err(_) => "0.000000000".to_owned(),
    }
}

fn classify_artifact_role(
    rel_path: &str,
    file_name: &str,
    ext: Option<&str>,
    is_manifest: bool,
) -> ArtifactRole {
    if is_manifest {
        return ArtifactRole::Manifest;
    }
    if ce_parser_sdk::is_test_file_path(rel_path) {
        return ArtifactRole::Test;
    }
    let low_name = file_name.to_ascii_lowercase();
    if low_name == "dockerfile"
        || low_name.starts_with("dockerfile.")
        || low_name.starts_with("docker-compose")
        || matches!(ext, Some("tf" | "tfvars" | "hcl" | "bicep" | "nix"))
    {
        return ArtifactRole::Infra;
    }
    if matches!(ext, Some("proto" | "graphql" | "gql" | "thrift" | "prisma")) {
        return ArtifactRole::Contract;
    }
    if matches!(ext, Some("md" | "mdx" | "rst" | "txt" | "adoc")) {
        return ArtifactRole::Documentation;
    }
    if low_name.starts_with(".env")
        || matches!(ext, Some("json" | "jsonc" | "yaml" | "yml" | "toml" | "ini" | "cfg" | "xml" | "config"))
    {
        return ArtifactRole::Config;
    }
    if matches!(
        ext,
        Some("png" | "jpg" | "jpeg" | "gif" | "svg" | "ico" | "woff" | "woff2" | "ttf" | "pdf" | "zip" | "lock")
    ) {
        return ArtifactRole::Asset;
    }
    ArtifactRole::Source
}
