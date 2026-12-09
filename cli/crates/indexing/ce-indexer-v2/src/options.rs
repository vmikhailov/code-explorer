//! Configuration options, storage detail profiles, and telemetry stats for `ce-indexer-v2`.

use std::collections::BTreeMap;
use std::fmt;
use std::path::PathBuf;
use std::sync::Arc;

use ce_ontology::OntologyLayer;
use serde::{Deserialize, Serialize};

/// Real-time progress notification callback.
pub type ProgressSink = Arc<dyn Fn(&str) + Send + Sync>;

/// Controls which fine-grained Layer 3 AST nodes are persisted into `graph.db`.
///
/// Never renames or strips properties inside `NodeData`; `Scope` and `CallLiteral` nodes remain
/// available in-memory during Layers 3–5 so architectural analysis is identical across profiles.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum ScanProfile {
    /// Full lossless graph (preserves all `CallLiteral`, `Scope`, and `CallArgument` nodes).
    #[default]
    Full,
    /// Compact graph (drops punctuation/formatting/test-only `CallLiteral` noise while keeping `Scope`).
    Compact,
    /// Lean architectural & symbol graph (omits `CallLiteral`, `Scope`, and `CallArgument`).
    Arch,
}

impl ScanProfile {
    #[inline]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Full => "full",
            Self::Compact => "compact",
            Self::Arch => "arch",
        }
    }
}

/// Default directory names excluded during workspace discovery.
pub const DEFAULT_IGNORE_DIRS: &[&str] = &[
    ".git",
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
    ".worktrees",
    "worktrees",
    "node_modules",
    "target",
    "obj",
    "bin",
    ".venv",
    "venv",
    "__pycache__",
    ".pytest_cache",
    ".mypy_cache",
    ".next",
    ".nuxt",
    "dist",
    "build",
    "out",
    ".gradle",
    ".idea",
    "vendor",
];

/// Returns `true` if `dir_name` matches a default ignored directory (case-insensitive).
#[inline]
pub fn is_default_ignored_dir(dir_name: &str) -> bool {
    DEFAULT_IGNORE_DIRS
        .iter()
        .any(|&d| d.eq_ignore_ascii_case(dir_name))
}

/// Formats an unsigned integer with comma thousands separators (`1234567` -> `"1,234,567"`).
pub fn format_thousands(n: u128) -> String {
    let digits = n.to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    for (idx, ch) in digits.chars().enumerate() {
        if idx > 0 && (digits.len() - idx).is_multiple_of(3) {
            out.push(',');
        }
        out.push(ch);
    }
    out
}

/// Configuration passed to [`crate::IndexerV2::scan`].
#[derive(Clone)]
pub struct IndexOptions {
    /// Root directory of the workspace/repository to index.
    pub workspace_root: PathBuf,
    /// Output path for the v7-compatible SQLite `graph.db`.
    pub output_db: PathBuf,
    /// Maximum file size in bytes eligible for parsing (default: 2 MiB).
    pub max_file_size_bytes: u64,
    /// Respect `.gitignore` / `.ignore` files via `ignore` (default: `true`).
    pub respect_gitignore: bool,
    /// Additional directory names to ignore (case-insensitive).
    pub extra_ignore_dirs: Vec<String>,
    /// Ignore existing snapshot cache and force a clean full re-parse (`--clear`).
    pub clear: bool,
    /// Persist per-file `FileSnapshot` / `ManifestSnapshot` cache in `file_registry` (default: `true`).
    pub cache_snapshots: bool,
    /// Preserve matching `intents` rows for unchanged `(file_path, content_hash)` files (default: `true`).
    pub preserve_intents: bool,
    /// Index standalone files outside any discovered project using shared/global parsers (default: `true`).
    pub index_unowned_files: bool,
    /// Storage detail profile (`Full`, `Compact`, or `Arch`).
    pub profile: ScanProfile,
    /// Highest ontology layer to execute (`L1..=L5`; default: `L5`).
    pub max_layer: OntologyLayer,
    /// Optional real-time progress listener.
    pub progress: Option<ProgressSink>,
}

impl IndexOptions {
    pub fn new(workspace_root: impl Into<PathBuf>, output_db: impl Into<PathBuf>) -> Self {
        Self {
            workspace_root: workspace_root.into(),
            output_db: output_db.into(),
            max_file_size_bytes: 2 * 1024 * 1024,
            respect_gitignore: true,
            extra_ignore_dirs: Vec::new(),
            clear: false,
            cache_snapshots: true,
            preserve_intents: true,
            index_unowned_files: true,
            profile: ScanProfile::Full,
            max_layer: OntologyLayer::L5,
            progress: None,
        }
    }

    #[inline]
    pub fn with_clear(mut self, clear: bool) -> Self {
        self.clear = clear;
        self
    }

    #[inline]
    pub fn with_max_layer(mut self, max_layer: OntologyLayer) -> Self {
        self.max_layer = max_layer;
        self
    }

    #[inline]
    pub fn with_profile(mut self, profile: ScanProfile) -> Self {
        self.profile = profile;
        self
    }

    #[inline]
    pub fn with_gitignore(mut self, respect: bool) -> Self {
        self.respect_gitignore = respect;
        self
    }

    #[inline]
    pub fn with_progress(mut self, sink: ProgressSink) -> Self {
        self.progress = Some(sink);
        self
    }

    #[inline]
    pub fn is_ignored_dir(&self, dir_name: &str) -> bool {
        DEFAULT_IGNORE_DIRS
            .iter()
            .any(|d| d.eq_ignore_ascii_case(dir_name))
            || self
                .extra_ignore_dirs
                .iter()
                .any(|d| d.eq_ignore_ascii_case(dir_name))
    }

    #[inline]
    pub(crate) fn emit(&self, msg: &str) {
        if let Some(cb) = &self.progress {
            cb(msg);
        }
    }
}

impl fmt::Debug for IndexOptions {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("IndexOptions")
            .field("workspace_root", &self.workspace_root)
            .field("output_db", &self.output_db)
            .field("max_file_size_bytes", &self.max_file_size_bytes)
            .field("respect_gitignore", &self.respect_gitignore)
            .field("clear", &self.clear)
            .field("cache_snapshots", &self.cache_snapshots)
            .field("profile", &self.profile)
            .field("max_layer", &self.max_layer)
            .finish()
    }
}

/// Summary telemetry for an executed Layer 5 `GraphPass`.
#[derive(Debug, Clone, Default, Serialize)]
pub struct PassTelemetry {
    pub name: &'static str,
    pub elapsed_ms: u64,
    pub nodes_added: usize,
    pub nodes_pruned: usize,
    pub edges_added: usize,
    pub edges_pruned: usize,
    pub refs_resolved: usize,
}

/// Aggregate summary returned by [`crate::IndexerV2::scan`].
#[derive(Debug, Clone, Default, Serialize)]
pub struct IndexStats {
    pub files_discovered: usize,
    pub manifests_parsed: usize,
    pub manifests_cached: usize,
    pub files_parsed: usize,
    pub files_cached_l3: usize,
    pub files_re_enriched_l4: usize,
    pub files_skipped: usize,
    pub projects_discovered: usize,
    pub was_noop_fast_path: bool,
    pub unresolved_refs_total: usize,
    pub unresolved_refs_resolved: usize,
    pub nodes_written: usize,
    pub edges_written: usize,
    pub nodes_by_kind: BTreeMap<String, usize>,
    pub pass_telemetry: Vec<PassTelemetry>,
    pub elapsed_ms: u64,
    pub write_nodes_ms: u64,
    pub write_edges_ms: u64,
    pub write_indices_ms: u64,
}
