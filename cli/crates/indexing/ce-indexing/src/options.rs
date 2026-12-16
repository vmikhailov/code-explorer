//! Configuration options, storage detail profiles, and telemetry stats for `ce-indexing`.

use std::collections::BTreeMap;
use std::fmt;
use std::path::PathBuf;
use std::sync::Arc;

use ce_ontology::OntologyLayer;
use serde::{Deserialize, Serialize};

use crate::progress::{ProgressDetail, ProgressEventSink};

/// Real-time progress notification callback.
pub type ProgressSink = Arc<dyn Fn(&str) + Send + Sync>;

/// Canonical 2-character bracketed log tags emitted during indexing and CLI execution.
pub mod log_tags {
    pub const L1: &str = "[L1]";
    pub const L2: &str = "[L2]";
    pub const L3: &str = "[L3]";
    pub const L3_4: &str = "[L3-4]";
    pub const L4: &str = "[L4]";
    pub const L5: &str = "[L5]";
    pub const DB: &str = "[DB]";
    pub const CE: &str = "[CE]";
}

/// Controls which fine-grained Layer 3 AST nodes are persisted into `graph.db`.
///
/// Never renames or strips properties inside `NodeData`; `Scope` and `CallLiteral` nodes remain
/// available in-memory during Layers 3–5 so architectural analysis is identical across profiles.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum ScanProfile {
    /// Full lossless graph (preserves all `CallLiteral`, `Scope`, and `CallArgument` nodes).
    #[default]
    Full,
    /// Lean architectural & symbol graph (omits `CallLiteral`, `Scope`, and `CallArgument`).
    Arch,
}

impl ScanProfile {
    #[inline]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Full => "full",
            Self::Arch => "arch",
        }
    }
}

/// Controls post-scan diagnostic telemetry emitted in [`IndexStats`] and CLI output.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DiagnosticsLevel {
    /// Standard scan summary only (default).
    #[default]
    None,
    /// Per-phase timings, Layer 5 pass timings/deltas, and SQLite write breakdown.
    Timings,
    /// Full profiling: timings plus Layer 5 scratch input counts and intra-pass sub-stage timings.
    Profile,
}

impl DiagnosticsLevel {
    #[inline]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Timings => "timings",
            Self::Profile => "profile",
        }
    }

    #[inline]
    pub const fn is_enabled(self) -> bool {
        !matches!(self, Self::None)
    }

    #[inline]
    pub const fn is_profile(self) -> bool {
        matches!(self, Self::Profile)
    }
}

/// Default directory names excluded during workspace discovery (owned by `ce-semantics`).
pub use ce_semantics::typed_bridge::default_vocab::DEFAULT_IGNORE_DIRS;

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

/// Formats a millisecond duration as seconds with 2 decimal places using exact
/// half-up integer rounding (`3835` -> `"3.84"`, avoiding IEEE-754 `3.835 -> 3.83`).
pub fn format_seconds_2dp(elapsed_ms: u64) -> String {
    let centis = elapsed_ms.saturating_add(5) / 10;
    format!("{}.{:02}", centis / 100, centis % 100)
}

/// Configuration passed to [`crate::IndexerV2::scan`].
#[derive(Clone)]
pub struct IndexOptions {
    /// Root directory of the workspace/repository to index.
    pub workspace_root: PathBuf,
    /// Optional subdirectory inside `workspace_root` to scope parsing during subtree scans.
    pub subtree_root: Option<PathBuf>,
    /// Output path for the v7-compatible SQLite `graph.db`.
    pub output_db: PathBuf,
    /// Maximum file size in bytes eligible for parsing (default: 2 MiB).
    pub max_file_size_bytes: u64,
    /// Respect `.gitignore` / `.ignore` files via `ignore` (default: `true`).
    pub respect_gitignore: bool,
    /// Additional directory names to ignore (case-insensitive).
    pub extra_ignore_dirs: Vec<String>,
    /// Ignore existing `file_registry` metadata and force a clean full re-parse (`--clear`).
    pub clear: bool,
    /// Preserve matching `intents` rows for unchanged `(file_path, content_hash)` files (default: `true`).
    pub preserve_intents: bool,
    /// Index standalone files outside any discovered project using shared/global parsers (default: `true`).
    pub index_unowned_files: bool,
    /// Storage detail profile (`Full` or `Arch`).
    pub profile: ScanProfile,
    /// Highest ontology layer to execute (`L1..=L5`; default: `L5`).
    pub max_layer: OntologyLayer,
    /// Verbosity / detail level for progress reporting (default: `Summary`).
    pub progress_detail: ProgressDetail,
    /// Diagnostic instrumentation / telemetry detail level (default: `None`).
    pub diagnostics: DiagnosticsLevel,
    /// Optional structured real-time progress listener.
    pub progress_events: Option<ProgressEventSink>,
    /// Optional legacy text-line real-time progress listener.
    pub progress: Option<ProgressSink>,
}

impl IndexOptions {
    pub fn new(workspace_root: impl Into<PathBuf>, output_db: impl Into<PathBuf>) -> Self {
        Self {
            workspace_root: workspace_root.into(),
            subtree_root: None,
            output_db: output_db.into(),
            max_file_size_bytes: 2 * 1024 * 1024,
            respect_gitignore: true,
            extra_ignore_dirs: Vec::new(),
            clear: false,
            preserve_intents: true,
            index_unowned_files: true,
            profile: ScanProfile::Full,
            max_layer: OntologyLayer::L5,
            progress_detail: ProgressDetail::Summary,
            diagnostics: DiagnosticsLevel::None,
            progress_events: None,
            progress: None,
        }
    }

    #[inline]
    pub fn with_subtree_root(mut self, subtree_root: impl Into<PathBuf>) -> Self {
        self.subtree_root = Some(subtree_root.into());
        self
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
    pub fn with_progress_events(mut self, sink: ProgressEventSink) -> Self {
        self.progress_events = Some(sink);
        self
    }

    #[inline]
    pub fn with_progress_detail(mut self, detail: ProgressDetail) -> Self {
        self.progress_detail = detail;
        self
    }

    #[inline]
    pub fn with_diagnostics(mut self, diagnostics: DiagnosticsLevel) -> Self {
        self.diagnostics = diagnostics;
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
}

impl fmt::Debug for IndexOptions {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("IndexOptions")
            .field("workspace_root", &self.workspace_root)
            .field("output_db", &self.output_db)
            .field("max_file_size_bytes", &self.max_file_size_bytes)
            .field("respect_gitignore", &self.respect_gitignore)
            .field("clear", &self.clear)
            .field("profile", &self.profile)
            .field("max_layer", &self.max_layer)
            .field("diagnostics", &self.diagnostics)
            .finish()
    }
}

/// Intra-pass sub-stage timing captured when [`DiagnosticsLevel::Profile`] is enabled.
#[derive(Debug, Clone, Default, Serialize)]
pub struct PassSubTiming {
    pub stage: &'static str,
    pub elapsed_ms: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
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
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sub_timings: Vec<PassSubTiming>,
}

/// Per-phase wall-clock breakdown for [`IndexStats::diagnostics`].
#[derive(Debug, Clone, Default, Serialize)]
pub struct PhaseTimings {
    pub discovery_ms: u64,
    pub layer1_ms: u64,
    pub layer2_ms: u64,
    pub layer3_4_ms: u64,
    pub layer5_ms: u64,
    pub persist_ms: u64,
}

/// Layer 5 scratch & graph input cardinalities captured under [`DiagnosticsLevel::Profile`].
#[derive(Debug, Clone, Default, Serialize)]
pub struct ScratchInputCounts {
    pub alive_nodes: usize,
    pub alive_edges: usize,
    pub unresolved_refs: usize,
    pub call_slices: usize,
    pub const_entries: usize,
    pub const_files: usize,
    pub var_bindings: usize,
    pub config_kv_entries: usize,
    pub config_kv_files: usize,
    pub fn_params: usize,
    pub type_hints: usize,
    pub fn_hints: usize,
    pub call_site_props: usize,
}

/// Structured post-scan diagnostics populated when [`IndexOptions::diagnostics`] is enabled.
#[derive(Debug, Clone, Default, Serialize)]
pub struct ScanDiagnostics {
    pub phases: PhaseTimings,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub l5_inputs: Option<ScratchInputCounts>,
}

/// Aggregate summary returned by [`crate::IndexerV2::scan`].
#[derive(Debug, Clone, Default, Serialize)]
pub struct IndexStats {
    pub files_discovered: usize,
    pub manifests_parsed: usize,
    pub files_parsed: usize,
    pub unowned_files_parsed: usize,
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
    #[serde(skip_serializing_if = "Option::is_none")]
    pub diagnostics: Option<ScanDiagnostics>,
}
