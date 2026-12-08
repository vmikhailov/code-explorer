use std::collections::BTreeMap;
use std::fmt;
use std::path::PathBuf;
use std::sync::Arc;

use serde::{Deserialize, Serialize};

/// Primary CodeExplorer workspace metadata directory (`.codeexplorer`).
pub const CE_DIR: &str = ".codeexplorer";
/// Legacy/alternate CodeExplorer workspace metadata directory (`.ce`).
pub const LEGACY_CE_DIR: &str = ".ce";
/// Default SQLite graph database filename inside the workspace metadata directory.
pub const GRAPH_DB_FILE: &str = "graph.db";
/// Environment variable overriding the workspace metadata directory name or path (`--data-dir`).
pub const CE_DATA_DIR_ENV: &str = "CE_DATA_DIR";

/// Returns the active custom `--data-dir` / `CE_DATA_DIR` override if configured.
pub fn custom_ce_data_dir_override() -> Option<PathBuf> {
    std::env::var(CE_DATA_DIR_ENV)
        .ok()
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty())
        .map(PathBuf::from)
}

/// Resolves the workspace metadata directory for `workspace_root`, honoring `CE_DATA_DIR`
/// (either a relative directory name like `.codeexplorer-v2` or an absolute path).
pub fn resolve_ce_data_dir(workspace_root: &std::path::Path) -> PathBuf {
    if let Some(ov) = custom_ce_data_dir_override() {
        if ov.is_absolute() {
            ov
        } else {
            workspace_root.join(ov)
        }
    } else {
        workspace_root.join(CE_DIR)
    }
}

/// Non-project documentation/fixture directories excluded from manifest and config discovery.
pub const NON_PROJECT_DIRS: &[&str] = &[
    "benchmarks",
    "site",
    "fixtures",
    "testdata",
    "test_data",
    "sampleprojects",
    "sample_projects",
    "samples",
    "examples",
];

/// Returns `true` if `dir_name` matches a default ignored directory (case-insensitive).
#[inline]
pub fn is_default_ignored_dir(dir_name: &str) -> bool {
    if dir_name.len() >= CE_DIR.len()
        && dir_name[..CE_DIR.len()].eq_ignore_ascii_case(CE_DIR)
    {
        return true;
    }
    if let Some(ov) = custom_ce_data_dir_override()
        && !ov.is_absolute()
        && let Some(ov_name) = ov.file_name().and_then(|n| n.to_str())
        && dir_name.eq_ignore_ascii_case(ov_name)
    {
        return true;
    }
    DEFAULT_IGNORE_DIRS
        .iter()
        .any(|d| d.eq_ignore_ascii_case(dir_name))
}

/// Default directory names excluded during workspace traversal.
pub const DEFAULT_IGNORE_DIRS: &[&str] = &[
    ".git",
    ".github",
    ".vscode",
    ".hg",
    ".svn",
    ".ce",
    ".codeexplorer",
    ".packages",
    ".agents",
    ".gemini",
    ".claude",
    ".cursor",
    ".codex",
    ".superpowers",
    ".opencode",
    ".windsurf",
    ".worktrees",
    "worktrees",
    "scratch",
    "demo",
    "node_modules",
    "target",
    "obj",
    ".venv",
    "venv",
    "__pycache__",
    "dist",
    "_dist",
    "_generated",
    "build",
    ".build",
    ".next",
    ".nuxt",
    ".turbo",
    ".cache",
    ".output",
    "out",
    "vendor",
    "vendors",
    "3rdparty",
    "thirdparty",
    "third_party",
    "third-party",
    "bower_components",
    ".idea",
    ".vs",
    ".gradle",
    "coverage",
];

/// Thread-safe progress callback invoked during workspace scanning.
pub type ProgressCallback = Arc<dyn Fn(&str) + Send + Sync>;

/// Controls how much fine-grained AST detail is persisted into `graph.db`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum ScanProfile {
    /// Full lossless graph matching C# `CodeExplorer` (preserves all `CallLiteral`, `Scope`, and `CallArgument` nodes).
    #[default]
    Full,
    /// Compact full graph (drops test/formatting/punctuation `CallLiteral` noise while keeping SIG-grade AST scopes).
    Compact,
    /// Lean architectural & symbol graph (omits `CallLiteral`, `Scope`, and `CallArgument`).
    Arch,
}

/// Configuration options for `WorkspaceScanner::scan`.
#[derive(Clone)]
pub struct ScanOptions {
    /// Root directory of the workspace/repository to scan.
    pub workspace_root: PathBuf,
    /// Destination path for `graph.db` v7.
    pub output_db: PathBuf,
    /// Skip files larger than this byte threshold (default: 2 MiB).
    pub max_file_size_bytes: u64,
    /// Respect `.gitignore` / `.ignore` rules via the `ignore` crate (default: `true`).
    pub respect_gitignore: bool,
    /// Directory names to always skip during traversal.
    pub extra_ignore_dirs: Vec<String>,
    /// Whether to populate the `file_registry` table (default: `true`).
    pub write_file_registry: bool,
    /// Whether previous database contents were cleared (`--clear`).
    pub clear: bool,
    /// Storage detail profile (`Full` for SIG gates, `Arch` for compact web/architecture graphs).
    pub profile: ScanProfile,
    /// Maximum analysis layer to execute (1-5; default `5`, use `3` for Layer 1-3 parity).
    pub max_layer: u8,
    /// Optional real-time progress callback for CLI/UI logging.
    pub progress: Option<ProgressCallback>,
}

impl fmt::Debug for ScanOptions {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ScanOptions")
            .field("workspace_root", &self.workspace_root)
            .field("output_db", &self.output_db)
            .field("max_file_size_bytes", &self.max_file_size_bytes)
            .field("respect_gitignore", &self.respect_gitignore)
            .field("extra_ignore_dirs", &self.extra_ignore_dirs)
            .field("write_file_registry", &self.write_file_registry)
            .field("progress", &self.progress.is_some())
            .finish()
    }
}

impl ScanOptions {
    /// Creates default scan options targeting `<workspace_root>/.ce/graph.db`.
    pub fn new(workspace_root: impl Into<PathBuf>) -> Self {
        let workspace_root = workspace_root.into();
        let output_db = resolve_ce_data_dir(&workspace_root).join(GRAPH_DB_FILE);
        Self {
            workspace_root,
            output_db,
            max_file_size_bytes: 2 * 1024 * 1024,
            respect_gitignore: true,
            extra_ignore_dirs: DEFAULT_IGNORE_DIRS.iter().map(|s| (*s).to_owned()).collect(),
            write_file_registry: true,
            clear: false,
            profile: ScanProfile::Full,
            max_layer: 5,
            progress: None,
        }
    }

    /// Selects the storage detail profile (`Full` or `Arch`).
    #[inline]
    pub fn with_profile(mut self, profile: ScanProfile) -> Self {
        self.profile = profile;
        self
    }

    /// Limits execution to layers `1..=max_layer` (e.g. `3` skips Layer 4 semantic and Layer 5 resolution).
    #[inline]
    pub fn with_max_layer(mut self, max_layer: u8) -> Self {
        self.max_layer = max_layer.clamp(1, 5);
        self
    }

    /// Marks this scan as a `--clear` full rebuild.
    #[inline]
    pub fn with_clear(mut self, clear: bool) -> Self {
        self.clear = clear;
        self
    }

    /// Overrides the output SQLite database path.
    #[inline]
    pub fn with_output_db(mut self, output_db: impl Into<PathBuf>) -> Self {
        self.output_db = output_db.into();
        self
    }

    /// Overrides the maximum file size threshold in bytes.
    #[inline]
    pub fn with_max_file_size(mut self, max_bytes: u64) -> Self {
        self.max_file_size_bytes = max_bytes;
        self
    }

    /// Configures whether `.gitignore` files are respected.
    #[inline]
    pub fn with_respect_gitignore(mut self, respect: bool) -> Self {
        self.respect_gitignore = respect;
        self
    }

    /// Attaches a real-time progress callback for logging scan stages.
    #[inline]
    pub fn with_progress<F>(mut self, callback: F) -> Self
    where
        F: Fn(&str) + Send + Sync + 'static,
    {
        self.progress = Some(Arc::new(callback));
        self
    }

    /// Emits a progress line if a callback is configured.
    #[inline]
    pub fn emit_progress(&self, message: &str) {
        if let Some(cb) = &self.progress {
            cb(message);
        }
    }

    /// Emits a warning progress line (`warn: ...`) if a callback is configured.
    #[inline]
    pub fn emit_warn(&self, message: &str) {
        if let Some(cb) = &self.progress {
            cb(&format!("warn: {message}"));
        }
    }
}

/// Formats a non-negative integer with ASCII comma thousands separators (e.g. `44245` -> `"44,245"`).
pub fn format_thousands(n: u128) -> String {
    let s = n.to_string();
    let len = s.len();
    if len <= 3 {
        return s;
    }
    let mut out = String::with_capacity(len + (len - 1) / 3);
    for (i, ch) in s.chars().enumerate() {
        if i > 0 && (len - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(ch);
    }
    out
}

/// Summary telemetry returned after a completed workspace scan.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ScanStats {
    pub files_discovered: usize,
    pub files_parsed: usize,
    pub projects_discovered: usize,
    pub nodes_written: usize,
    pub edges_written: usize,
    pub unresolved_refs_total: usize,
    pub unresolved_refs_resolved: usize,
    pub elapsed_ms: u64,
    #[serde(default)]
    pub nodes_by_kind: BTreeMap<String, usize>,
    pub warnings: Vec<String>,
}
