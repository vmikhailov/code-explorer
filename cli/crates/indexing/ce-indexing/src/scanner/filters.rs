use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use ce_ontology::{NodeKind, RelationshipKind};
use ce_parsers_shared::{ids, ExtractedEdge, ExtractedNode};
use ignore::{WalkBuilder, WalkState};
use rustc_hash::{FxHashMap, FxHashSet};

use super::*;
use crate::error::IndexResult;
use crate::options::ScanOptions;

/// Loads `"exclude"` path prefixes or globs from `<workspace>/.codeexplorer/settings.json` (or `.ce/settings.json`),
/// normalized to lowercase forward-slash patterns without leading/trailing slashes.
fn load_settings_excludes(root: &Path) -> Vec<String> {
    let custom = crate::options::resolve_ce_data_dir(root).join("settings.json");
    let primary = root.join(".codeexplorer").join("settings.json");
    let fallback = root.join(".ce").join("settings.json");
    let settings_path = if custom.is_file() {
        custom
    } else if primary.is_file() {
        primary
    } else {
        fallback
    };
    let Ok(text) = std::fs::read_to_string(&settings_path) else {
        return Vec::new();
    };
    let Ok(val) = serde_json::from_str::<serde_json::Value>(&text) else {
        return Vec::new();
    };
    let Some(arr) = val.get("exclude").and_then(|v| v.as_array()) else {
        return Vec::new();
    };
    arr.iter()
        .filter_map(|v| v.as_str())
        .map(|s| {
            s.replace('\\', "/")
                .trim_matches('/')
                .to_ascii_lowercase()
        })
        .filter(|s| !s.is_empty())
        .collect()
}

fn matches_exclude_pattern(norm_path: &str, pat: &str) -> bool {
    if norm_path == pat
        || (norm_path.starts_with(pat) && norm_path.as_bytes().get(pat.len()) == Some(&b'/'))
    {
        return true;
    }
    if let Some(inner) = pat.strip_prefix("**/").and_then(|s| s.strip_suffix("/**")) {
        return norm_path == inner
            || norm_path.starts_with(&format!("{inner}/"))
            || norm_path.contains(&format!("/{inner}/"))
            || norm_path.ends_with(&format!("/{inner}"));
    }
    if let Some(suffix) = pat.strip_prefix("**/") {
        return norm_path == suffix || norm_path.ends_with(&format!("/{suffix}"));
    }
    if let Some(prefix) = pat.strip_suffix("/**") {
        return norm_path == prefix || norm_path.starts_with(&format!("{prefix}/"));
    }
    false
}

pub(super) fn walk_workspace(options: &ScanOptions) -> IndexResult<(Vec<String>, Vec<String>)> {
    let root = &options.workspace_root;
    let ignore_set: Arc<FxHashSet<String>> = Arc::new(
        options
            .extra_ignore_dirs
            .iter()
            .map(|d| d.to_ascii_lowercase())
            .collect(),
    );
    let settings_excludes: Arc<Vec<String>> = Arc::new(load_settings_excludes(root));
    let git_repo_dirs: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
    let root_for_filter = root.clone();
    let ignore_for_filter = Arc::clone(&ignore_set);
    let excludes_for_filter = Arc::clone(&settings_excludes);
    let git_dirs_for_filter = Arc::clone(&git_repo_dirs);

    let threads = std::thread::available_parallelism()
        .map(|n| n.get().clamp(2, 16))
        .unwrap_or(4);

    let mut builder = WalkBuilder::new(root);
    builder
        .threads(threads)
        .hidden(false)
        .git_ignore(options.respect_gitignore)
        .git_global(options.respect_gitignore)
        .git_exclude(options.respect_gitignore)
        .parents(options.respect_gitignore)
        .max_filesize(Some(options.max_file_size_bytes))
        .filter_entry(move |entry| {
            if entry.depth() == 0 {
                return true;
            }
            if entry.file_name() == OsStr::new(".git") {
                if let Some(parent) = entry.path().parent()
                    && let Ok(rel) = parent.strip_prefix(&root_for_filter)
                {
                    let norm = rel.to_string_lossy().replace('\\', "/");
                    if let Ok(mut guard) = git_dirs_for_filter.lock() {
                        guard.push(norm);
                    }
                }
                return false;
            }
            if entry.file_type().is_some_and(|ft| ft.is_dir())
                && let Some(name) = entry.file_name().to_str()
            {
                let ignored = if name.bytes().all(|b| !b.is_ascii_uppercase()) {
                    ignore_for_filter.contains(name)
                } else {
                    ignore_for_filter.contains(&name.to_ascii_lowercase())
                };
                if ignored {
                    return false;
                }
                // Skip .NET/Java build output `bin/` only when sibling `obj/` or a .NET project file exists
                // (preserving npm/CLI `bin/` script directories, matching C# `CSharpProjectParser`).
                if name.eq_ignore_ascii_case("bin")
                    && let Some(parent) = entry.path().parent()
                {
                    let is_dotnet_bin = parent.join("obj").is_dir()
                        || std::fs::read_dir(parent).ok().is_some_and(|mut rd| {
                            rd.any(|e| {
                                e.ok().is_some_and(|de| {
                                    let fn_l = de.file_name().to_string_lossy().to_ascii_lowercase();
                                    fn_l.ends_with(".csproj")
                                        || fn_l.ends_with(".fsproj")
                                        || fn_l.ends_with(".vbproj")
                                })
                            })
                        });
                    if is_dotnet_bin {
                        return false;
                    }
                }
            }
            if !excludes_for_filter.is_empty()
                && let Ok(rel) = entry.path().strip_prefix(&root_for_filter)
            {
                let norm = rel.to_string_lossy().replace('\\', "/").to_ascii_lowercase();
                for pat in excludes_for_filter.iter() {
                    if matches_exclude_pattern(&norm, pat) {
                        return false;
                    }
                }
            }
            true
        });

    struct LocalFileBatch<'a> {
        buf: Vec<String>,
        sink: &'a Mutex<Vec<String>>,
    }
    impl Drop for LocalFileBatch<'_> {
        fn drop(&mut self) {
            if !self.buf.is_empty()
                && let Ok(mut guard) = self.sink.lock()
            {
                guard.append(&mut self.buf);
            }
        }
    }

    let all_files: Mutex<Vec<String>> = Mutex::new(Vec::new());
    let raw_files_seen = AtomicUsize::new(0);
    let raw_folders_seen = AtomicUsize::new(0);
    let next_threshold = AtomicUsize::new(1000);

    builder.build_parallel().run(|| {
        let mut local = LocalFileBatch {
            buf: Vec::with_capacity(512),
            sink: &all_files,
        };
        let raw_files_seen = &raw_files_seen;
        let raw_folders_seen = &raw_folders_seen;
        let next_threshold = &next_threshold;

        Box::new(move |entry_res| {
            let Ok(entry) = entry_res else {
                return WalkState::Continue;
            };
            let Some(ft) = entry.file_type() else {
                return WalkState::Continue;
            };
            if ft.is_dir() {
                raw_folders_seen.fetch_add(1, Ordering::Relaxed);
                return WalkState::Continue;
            }
            if !ft.is_file() {
                return WalkState::Continue;
            }
            let seen = raw_files_seen.fetch_add(1, Ordering::Relaxed) + 1;
            let cur_thresh = next_threshold.load(Ordering::Relaxed);
            if seen >= cur_thresh {
                let new_thresh = ((seen / 1000) + 1) * 1000;
                if next_threshold
                    .compare_exchange(cur_thresh, new_thresh, Ordering::Relaxed, Ordering::Relaxed)
                    .is_ok()
                {
                    let folders = raw_folders_seen.load(Ordering::Relaxed);
                    options.emit_progress(&format!(
                        "[Layer 1    ] Discovering directory tree: {} files across {} folders...",
                        format_thousands(seen as u128),
                        format_thousands(folders as u128),
                    ));
                }
            }
            if let Ok(rel) = entry.path().strip_prefix(root) {
                let norm = normalize_rel_path(rel);
                if !norm.is_empty() {
                    local.buf.push(norm);
                    if local.buf.len() >= 512
                        && let Ok(mut guard) = local.sink.lock()
                    {
                        guard.append(&mut local.buf);
                    }
                }
            }
            WalkState::Continue
        })
    });

    let mut files = all_files.into_inner().unwrap_or_default();
    let mut git_repo_dirs = Arc::try_unwrap(git_repo_dirs)
        .map(|m| m.into_inner().unwrap_or_default())
        .unwrap_or_else(|arc| arc.lock().map(|g| g.clone()).unwrap_or_default());

    // Sort deterministically and deduplicate so nid assignment and outputs are reproducible.
    files.sort_unstable();
    files.dedup();
    git_repo_dirs.sort_unstable();
    git_repo_dirs.dedup();
    Ok((files, git_repo_dirs))
}

pub(super) fn normalize_rel_path(rel: &Path) -> String {
    let s = rel.to_string_lossy();
    ids::normalize_path(&s)
}

const GENERIC_SKIP_SUBSTRINGS: &[&str] = &[
    "mock",
    ".min.",
    ".scratch.",
    "_scratch.",
    "playground",
    "scratchpad",
];

const GENERIC_SKIP_PREFIXES: &[&str] = &["scratch", "temp_", "tmp_", "debug_"];

/// Language-agnostic file skip rules.
/// Language-specific generated/minified suffixes (`.d.ts`, `.pb.go`, `.min.js`, etc.)
/// live on each `LanguageParser::should_skip_file`.
pub(crate) fn should_skip_file_name(file_name: &str) -> bool {
    let lower = file_name.to_ascii_lowercase();
    if lower == ".terraform.lock.hcl" {
        return true;
    }
    GENERIC_SKIP_SUBSTRINGS.iter().any(|s| lower.contains(s))
        || GENERIC_SKIP_PREFIXES.iter().any(|p| lower.starts_with(p))
}

const SHELL_SCRIPT_EXTS: &[&str] = &["sh", "bash", "zsh", "ps1", "bat", "cmd"];

#[inline]
pub(super) fn is_shell_script_file(rel_path: &str) -> bool {
    rel_path
        .rsplit('.')
        .next()
        .is_some_and(|ext| SHELL_SCRIPT_EXTS.iter().any(|e| ext.eq_ignore_ascii_case(e)))
}

/// Ports C# `WorkspaceFileFilter.IsMinifiedBytes` (`maxLineLength = 5000`).
pub(crate) fn is_minified_bytes(bytes: &[u8]) -> bool {
    if bytes.is_empty() {
        return false;
    }
    let limit = bytes.len().min(8192);
    let mut line_len = 0usize;
    let mut newlines = 0usize;
    for &b in &bytes[..limit] {
        if b == b'\n' || b == b'\r' {
            newlines += 1;
            line_len = 0;
        } else {
            line_len += 1;
            if line_len > 5000 {
                return true;
            }
        }
    }
    if line_len > 5000 {
        return true;
    }
    if limit >= 4096 && newlines <= 3 {
        return true;
    }

    let head = &bytes[..limit];
    contains_subslice(head, BROWSERIFY_DEREQ_BYTES)
        || contains_subslice(head, WEBPACK_REQUIRE_BYTES)
        || contains_subslice(head, WEBPACK_UMD_BYTES)
        || contains_subslice(head, MINIFIED_UMD_BYTES_1)
        || contains_subslice(head, MINIFIED_UMD_BYTES_2)
}

#[inline]
pub(super) fn contains_subslice(haystack: &[u8], needle: &[u8]) -> bool {
    if needle.is_empty() || needle.len() > haystack.len() {
        return false;
    }
    haystack.windows(needle.len()).any(|w| w == needle)
}

const MINIFIED_CHECK_EXTS: &[&str] = &["js", "mjs", "cjs", "jsx", "ts", "tsx", "css"];

#[inline]
pub(super) fn is_minified_check_eligible(rel_path: &str) -> bool {
    rel_path
        .rsplit('.')
        .next()
        .is_some_and(|ext| MINIFIED_CHECK_EXTS.iter().any(|e| ext.eq_ignore_ascii_case(e)))
}

const OPENAPI_SPEC_FILENAMES: &[&str] = &[
    "swagger.yaml",
    "swagger.yml",
    "swagger.json",
    "openapi.yaml",
    "openapi.yml",
    "openapi.json",
];

const EXCLUDED_TOML_MANIFESTS: &[&str] = &[
    "cargo.toml",
    "pyproject.toml",
    "rustfmt.toml",
    "clippy.toml",
    "deny.toml",
    "release.toml",
    "cross.toml",
    "taplo.toml",
];

const EXCLUDED_YAML_STEMS: &[&str] = &[
    ".travis",
    ".gitlab-ci",
    "azure-pipelines",
    "dependabot",
    ".codecov",
    ".pre-commit-config",
    "pnpm-lock",
    "pnpm-workspace",
    "docker-compose",
    "compose",
    "mkdocs",
];

/// Returns `true` for supported config/contract files matching C# `SharedFileParserRegistry`
/// (`EnvFileParser`, `JsonConfigurationParser`, `PropertiesConfigurationParser`,
/// `YamlConfigurationParser`, `DotNetXmlConfigurationParser`) and standalone OpenAPI/Swagger specs.
pub(crate) fn is_supported_config_file(rel_path: &str) -> bool {
    let lower_path = rel_path.to_ascii_lowercase();
    let lower_fn = lower_path.rsplit('/').next().unwrap_or(lower_path.as_str());

    if is_env_or_json_config_filename(lower_fn) || OPENAPI_SPEC_FILENAMES.contains(&lower_fn) {
        return true;
    }
    is_toml_yaml_or_props_config_filename(lower_fn)
}

fn is_env_or_json_config_filename(lower_fn: &str) -> bool {
    lower_fn == ".env"
        || lower_fn.starts_with(".env.")
        || lower_fn.ends_with(".env")
        || (lower_fn.starts_with("appsettings") && lower_fn.ends_with(".json"))
        || lower_fn == "meta.json"
        || lower_fn == "web.config"
        || lower_fn == "app.config"
        || lower_fn == "cargo.lock"
}

fn is_toml_yaml_or_props_config_filename(lower_fn: &str) -> bool {
    if lower_fn.ends_with(".toml") {
        return !EXCLUDED_TOML_MANIFESTS.contains(&lower_fn);
    }
    if lower_fn.ends_with(".properties") {
        return !lower_fn.starts_with("gradle") && lower_fn != "maven-wrapper.properties";
    }
    if let Some(stem) = lower_fn
        .strip_suffix(".yaml")
        .or_else(|| lower_fn.strip_suffix(".yml"))
    {
        return !EXCLUDED_YAML_STEMS.contains(&stem) && stem != "buf" && stem != "buf.gen";
    }
    false
}

/// Ports C# per-project `IProjectParser.IsConfigurationFile(fileName)`.
pub(super) fn is_project_specific_config_file(project_type: &str, file_name: &str) -> bool {
    let lower = file_name.to_ascii_lowercase();
    match project_type {
        "php" => {
            lower == "composer.json"
                || lower == "composer.lock"
                || lower.ends_with(".yml")
                || lower.ends_with(".yaml")
                || lower.ends_with(".xml")
                || lower.ends_with(".ini")
        }
        "java" | "kotlin" => {
            (lower.ends_with(".properties") || lower.ends_with(".yml") || lower.ends_with(".yaml"))
                && !lower.starts_with("gradle")
                && !lower.starts_with(".travis")
        }
        "rust" | "cargo" => lower == "cargo.lock",
        _ => false,
    }
}

#[inline]
pub(super) fn is_excluded_docker_file_node(file_name: &str) -> bool {
    let lower = file_name.to_ascii_lowercase();
    lower == "dockerfile" || lower.starts_with("dockerfile.")
}

pub(super) fn config_file_language(rel_path: &str) -> &'static str {
    let lower = rel_path.to_ascii_lowercase();
    if lower.ends_with(".yaml") || lower.ends_with(".yml") {
        "yaml"
    } else if lower.ends_with(".json") || lower.ends_with(".jsonc") {
        "json"
    } else if lower.ends_with(".toml") {
        "toml"
    } else {
        "env"
    }
}

pub(super) fn record_ancestor_folders(rel_path: &str, folders: &mut FxHashSet<String>) {
    let Some(idx) = rel_path.rfind('/') else {
        return;
    };
    let dir = &rel_path[..idx];
    if dir.is_empty() || folders.contains(dir) {
        return;
    }
    let mut current = String::with_capacity(dir.len());
    for seg in dir.split('/') {
        if seg.is_empty() {
            continue;
        }
        if !current.is_empty() {
            current.push('/');
        }
        current.push_str(seg);
        folders.insert(current.clone());
    }
}

pub(super) fn format_scan_issue_log(rel_path: &str, node: &ExtractedNode) -> String {
    let category = node
        .prop("category")
        .and_then(|v| v.as_str())
        .unwrap_or("syntax_error");
    let line = node
        .prop("start_line")
        .or_else(|| node.prop("line"))
        .and_then(|v| v.as_u64())
        .unwrap_or(1);
    let col = node
        .prop("start_col")
        .or_else(|| node.prop("column"))
        .or_else(|| node.prop("col"))
        .and_then(|v| v.as_u64())
        .unwrap_or(1);
    let message = node
        .prop("message")
        .and_then(|v| v.as_str())
        .unwrap_or(node.name.as_str());
    format!("[Layer 3    ] [{category}] '{rel_path}:{line}:{col}': {message}")
}

#[derive(Debug, Clone, Default)]
pub(super) struct GitMetadata {
    pub(super) branch: Option<String>,
    pub(super) origin_url: Option<String>,
    pub(super) user_name: Option<String>,
    pub(super) user_email: Option<String>,
    pub(super) commit_hash: Option<String>,
}

pub(super) fn detect_git_metadata(
    start_dir: &Path,
    cache: &mut FxHashMap<PathBuf, Option<GitMetadata>>,
) -> Option<GitMetadata> {
    let repo_root = find_git_repo_root(start_dir)?;
    if let Some(cached) = cache.get(&repo_root) {
        return cached.clone();
    }
    let meta = read_git_metadata(&repo_root);
    cache.insert(repo_root, Some(meta.clone()));
    Some(meta)
}

pub(super) fn find_git_repo_root(start_dir: &Path) -> Option<PathBuf> {
    let mut cur = Some(start_dir);
    while let Some(dir) = cur {
        if dir.join(".git").exists() {
            return Some(dir.to_path_buf());
        }
        cur = dir.parent();
    }
    None
}

pub(super) fn read_git_metadata(repo_root: &Path) -> GitMetadata {
    let git_entry = repo_root.join(".git");
    let git_dir = if git_entry.is_dir() {
        git_entry
    } else if let Ok(text) = std::fs::read_to_string(&git_entry) {
        if let Some(rest) = text.trim().strip_prefix("gitdir:") {
            let p = PathBuf::from(rest.trim());
            if p.is_absolute() {
                p
            } else {
                repo_root.join(p)
            }
        } else {
            return GitMetadata::default();
        }
    } else {
        return GitMetadata::default();
    };

    let mut branch: Option<String> = None;
    let mut commit_hash: Option<String> = None;
    if let Ok(head_text) = std::fs::read_to_string(git_dir.join("HEAD")) {
        let trimmed = head_text.trim();
        if let Some(ref_path) = trimmed.strip_prefix("ref:") {
            let ref_path = ref_path.trim();
            let br = ref_path.strip_prefix("refs/heads/").unwrap_or(ref_path);
            if !br.is_empty() {
                branch = Some(br.to_owned());
            }
            let ref_file = git_dir.join(ref_path.replace('/', std::path::MAIN_SEPARATOR_STR));
            if let Ok(hash_text) = std::fs::read_to_string(&ref_file) {
                let h = hash_text.trim();
                if !h.is_empty() {
                    commit_hash = Some(h.to_owned());
                }
            } else if let Ok(packed) = std::fs::read_to_string(git_dir.join("packed-refs")) {
                for line in packed.lines() {
                    let t = line.trim();
                    if t.is_empty() || t.starts_with('#') || t.starts_with('^') {
                        continue;
                    }
                    if let Some((hash, r)) = t.split_once(' ')
                        && r.trim() == ref_path
                    {
                        commit_hash = Some(hash.trim().to_owned());
                        break;
                    }
                }
            }
        } else if trimmed.len() >= 40 {
            commit_hash = Some(trimmed.to_owned());
            branch = Some(format!("Detached HEAD ({})", &trimmed[..7]));
        } else if !trimmed.is_empty() {
            branch = Some(trimmed.to_owned());
        }
    }

    let mut origin_url: Option<String> = None;
    let mut fallback_remote_url: Option<String> = None;
    let mut user_name: Option<String> = None;
    let mut user_email: Option<String> = None;
    if let Ok(cfg) = std::fs::read_to_string(git_dir.join("config")) {
        let mut section = String::new();
        for raw_line in cfg.lines() {
            let line = raw_line.trim();
            if line.is_empty() || line.starts_with('#') || line.starts_with(';') {
                continue;
            }
            if line.starts_with('[') && line.ends_with(']') {
                section = line[1..line.len() - 1].trim().to_owned();
                continue;
            }
            if let Some((k, v)) = line.split_once('=') {
                let key = k.trim();
                let val = v.trim().trim_matches('"');
                if val.is_empty() {
                    continue;
                }
                if section.eq_ignore_ascii_case("remote \"origin\"")
                    && key.eq_ignore_ascii_case("url")
                {
                    origin_url = Some(val.to_owned());
                } else if section.to_ascii_lowercase().starts_with("remote \"")
                    && key.eq_ignore_ascii_case("url")
                    && fallback_remote_url.is_none()
                {
                    fallback_remote_url = Some(val.to_owned());
                } else if section.eq_ignore_ascii_case("user") {
                    if key.eq_ignore_ascii_case("name") {
                        user_name = Some(val.to_owned());
                    } else if key.eq_ignore_ascii_case("email") {
                        user_email = Some(val.to_owned());
                    }
                }
            }
        }
    }
    if origin_url.is_none() {
        origin_url = fallback_remote_url;
    }

    // Global ~/.gitconfig fallback for user name and email (matching C# GitSettingsParser).
    if user_name.is_none() || user_email.is_none() {
        let home = std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME"));
        if let Some(home_dir) = home {
            let global_cfg = PathBuf::from(home_dir).join(".gitconfig");
            if let Ok(cfg) = std::fs::read_to_string(global_cfg) {
                let mut section = String::new();
                for raw_line in cfg.lines() {
                    let line = raw_line.trim();
                    if line.is_empty() || line.starts_with('#') || line.starts_with(';') {
                        continue;
                    }
                    if line.starts_with('[') && line.ends_with(']') {
                        section = line[1..line.len() - 1].trim().to_owned();
                        continue;
                    }
                    if section.eq_ignore_ascii_case("user")
                        && let Some((k, v)) = line.split_once('=')
                    {
                        let key = k.trim();
                        let val = v.trim().trim_matches('"');
                        if val.is_empty() {
                            continue;
                        }
                        if key.eq_ignore_ascii_case("name") && user_name.is_none() {
                            user_name = Some(val.to_owned());
                        } else if key.eq_ignore_ascii_case("email") && user_email.is_none() {
                            user_email = Some(val.to_owned());
                        }
                    }
                }
            }
        }
    }

    GitMetadata {
        branch,
        origin_url,
        user_name,
        user_email,
        commit_hash,
    }
}

#[inline]
pub(super) fn is_semantic_node_kind(kind: NodeKind) -> bool {
    matches!(
        kind,
        NodeKind::Service
            | NodeKind::App
            | NodeKind::Worker
            | NodeKind::CliTool
            | NodeKind::Library
            | NodeKind::SharedLibrary
            | NodeKind::TestSuite
            | NodeKind::Database
            | NodeKind::Topic
            | NodeKind::ExternalService
            | NodeKind::Endpoint
            | NodeKind::EntryPoint
            | NodeKind::Table
            | NodeKind::Query
            | NodeKind::DataSet
            | NodeKind::CloudService
            | NodeKind::Cloud
            | NodeKind::CloudResource
            | NodeKind::Procedure
            | NodeKind::Message
            | NodeKind::Cache
            | NodeKind::Transaction
            | NodeKind::Policy
            | NodeKind::Job
    )
}

#[inline]
pub(super) fn is_semantic_rel_kind(kind: RelationshipKind) -> bool {
    matches!(
        kind,
        RelationshipKind::ServiceCall
            | RelationshipKind::UsesDb
            | RelationshipKind::Produces
            | RelationshipKind::Consumes
            | RelationshipKind::CallsEndpoint
            | RelationshipKind::WritesTo
            | RelationshipKind::ReadsFrom
            | RelationshipKind::Exposes
            | RelationshipKind::ExposesEndpoint
            | RelationshipKind::PublishesTo
            | RelationshipKind::SubscribesTo
            | RelationshipKind::HasEntrypoint
            | RelationshipKind::QueriesDb
            | RelationshipKind::UsesCloud
            | RelationshipKind::Handles
            | RelationshipKind::HandlesCommand
            | RelationshipKind::HandlesQuery
            | RelationshipKind::HandlesEvent
            | RelationshipKind::ReadsCache
            | RelationshipKind::WritesCache
            | RelationshipKind::InvalidatesCache
    )
}

/// Normalizes a workspace root path to forward slashes without a trailing slash
/// (matching C# `PathTools.NormalizeFullPath`).
pub(super) fn normalize_root_for_id(root: &Path) -> String {
    let raw = root.to_string_lossy().replace('\\', "/");
    let stripped = raw.strip_prefix("//?/").unwrap_or(&raw);
    stripped.trim_end_matches('/').to_owned()
}

/// Computes the canonical Folder node ID (`ws:dir:<abs_dir>`) matching C# `Layer1PhysicalParser`.
pub(super) fn folder_id_for_rel(root_norm: &str, rel_dir: &str) -> String {
    if root_norm.is_empty() {
        ids::folder_id(rel_dir)
    } else {
        ids::folder_id(&format!("{root_norm}/{rel_dir}"))
    }
}

/// Materializes `Folder` nodes for `rel_dir` and all its ancestor directories,
/// wiring `FilesStructure -[:CONTAINS]-> Folder(top)` and `Folder(parent) -[:CONTAINS]-> Folder(child)`.
pub(super) fn ensure_folder_chain(
    root_norm: &str,
    rel_dir: &str,
    seen_folders: &mut FxHashSet<String>,
    all_nodes: &mut Vec<ExtractedNode>,
    all_edges: &mut Vec<ExtractedEdge>,
) {
    if rel_dir.is_empty()
        || rel_dir == ".."
        || rel_dir.starts_with("../")
        || seen_folders.contains(rel_dir)
    {
        return;
    }

    // Walk from top-level segment down to `rel_dir`, attaching top-level folders under `FilesStructure`.
    let mut current = String::with_capacity(rel_dir.len());
    let mut parent_id: String = format!("{}:fs", ids::workspace_id());

    for seg in rel_dir.split('/') {
        if seg.is_empty() {
            continue;
        }
        if !current.is_empty() {
            current.push('/');
        }
        current.push_str(seg);

        let fid = folder_id_for_rel(root_norm, &current);
        if seen_folders.insert(current.clone()) {
            all_nodes.push(ExtractedNode::new(&fid, NodeKind::Folder, seg));
            all_edges.push(ExtractedEdge::new(
                &parent_id,
                &fid,
                RelationshipKind::Contains,
            ));
        }
        parent_id = fid;
    }
}

