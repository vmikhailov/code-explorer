//! Configuration options, storage detail profiles, and telemetry stats for `ce-indexing`.

use std::collections::BTreeMap;
use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use ce_ontology::OntologyLayer;
use ce_storage::GraphStore;
use serde::{Deserialize, Serialize};

use crate::persist::{
    META_KEY_INDEX_MODE_KEY, META_MAX_LAYER_KEY, META_PARSING_OPTIONS_KEY, META_SCAN_PROFILE_KEY,
};
use crate::progress::{ProgressDetail, ProgressEventSink};

/// Real-time progress notification callback.
pub type ProgressSink = Arc<dyn Fn(&str) + Send + Sync>;

/// Canonical 2-character bracketed log tags emitted during indexing and CLI execution.
pub mod log_tags {
    pub const L1: &str = "[L1]";
    pub const L2: &str = "[L2]";
    pub const L3: &str = "[L3]";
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
#[serde(rename_all = "lowercase")]
pub enum ScanProfile {
    /// Full lossless graph (preserves all `CallLiteral`, `Scope`, and `CallArgument` nodes).
    #[default]
    #[serde(alias = "Full")]
    Full,
    /// Lean architectural & symbol graph (omits `CallLiteral`, `Scope`, and `CallArgument`).
    #[serde(alias = "Arch")]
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

    pub fn parse(raw: &str) -> Result<Self, String> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "full" => Ok(Self::Full),
            "arch" => Ok(Self::Arch),
            other => Err(format!(
                "Unknown scan profile '{other}' (expected 'full' or 'arch')"
            )),
        }
    }
}

/// Controls the breadth of structural keys indexed into `file_keys_fts` for `graph_grep`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum KeyIndexMode {
    /// Declarations + resolved graph edges (`Calls`, `DependsOn`, `WritesTo`, `ReadsFrom`,
    /// `PersistedIn`, `PublishesTo`, `SubscribesTo`, `EmitsEvent`, endpoint routes).
    #[default]
    #[serde(alias = "Standard")]
    Standard,
    /// Superset of `Standard`: also indexes in-memory unresolved call targets and
    /// `CallLiteral`/`CallArgument` strings (Config/QueryBuilder/Routing/Reflection roles).
    #[serde(alias = "Extended")]
    Extended,
}

impl KeyIndexMode {
    #[inline]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Standard => "standard",
            Self::Extended => "extended",
        }
    }

    pub fn parse(raw: &str) -> Result<Self, String> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "standard" => Ok(Self::Standard),
            "extended" => Ok(Self::Extended),
            other => Err(format!(
                "Unknown key index mode '{other}' (expected 'standard' or 'extended')"
            )),
        }
    }
}

impl fmt::Display for KeyIndexMode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Default maximum file size eligible for AST parsing (2 MiB).
pub const DEFAULT_MAX_FILE_SIZE_BYTES: u64 = 2 * 1024 * 1024;

fn default_max_file_size_bytes() -> u64 {
    DEFAULT_MAX_FILE_SIZE_BYTES
}

fn default_true() -> bool {
    true
}

fn default_max_layer() -> OntologyLayer {
    OntologyLayer::L5
}

/// Unified serializable parsing and indexing policy carried inside [`IndexOptions`].
///
/// Persisted into SQLite `metadata` (`parsing_options_json` + `key_index_mode`) and
/// overridable via `.ce/settings.json` (`scan.*`) and CLI flags
/// (`CLI flags > .ce/settings.json > existing graph.db > defaults`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct ParsingOptions {
    /// Storage detail profile (`Full` or `Arch`).
    pub profile: ScanProfile,
    /// Highest ontology layer to execute (`L1..=L5`; default: `L5`).
    #[serde(default = "default_max_layer")]
    pub max_layer: OntologyLayer,
    /// Breadth of structural keys indexed into `file_keys_fts` (`Standard` or `Extended`).
    pub key_index: KeyIndexMode,
    /// Maximum file size in bytes eligible for parsing (default: 2 MiB).
    #[serde(default = "default_max_file_size_bytes")]
    pub max_file_size_bytes: u64,
    /// Respect `.gitignore` / `.ignore` / `.ceignore` files via `ignore` (default: `true`).
    #[serde(default = "default_true")]
    pub respect_gitignore: bool,
    /// Index standalone files outside any discovered project using shared/global parsers (default: `true`).
    #[serde(default = "default_true")]
    pub index_unowned_files: bool,
    /// Additional directory names to ignore (case-insensitive).
    pub extra_ignore_dirs: Vec<String>,
}

impl Default for ParsingOptions {
    fn default() -> Self {
        Self {
            profile: ScanProfile::Full,
            max_layer: OntologyLayer::L5,
            key_index: KeyIndexMode::Standard,
            max_file_size_bytes: DEFAULT_MAX_FILE_SIZE_BYTES,
            respect_gitignore: true,
            index_unowned_files: true,
            extra_ignore_dirs: Vec::new(),
        }
    }
}

impl ParsingOptions {
    /// Returns a canonicalized copy (sorted, case-insensitively deduplicated `extra_ignore_dirs`)
    /// so equality checks across scans and `incremental.rs` are deterministic.
    pub fn normalized(&self) -> Self {
        let mut out = self.clone();
        let mut seen: Vec<String> = Vec::with_capacity(out.extra_ignore_dirs.len());
        let mut cleaned: Vec<String> = Vec::with_capacity(out.extra_ignore_dirs.len());
        for dir in &out.extra_ignore_dirs {
            let trimmed = dir.trim();
            if trimmed.is_empty() {
                continue;
            }
            let lower = trimmed.to_ascii_lowercase();
            if !seen.contains(&lower) {
                seen.push(lower);
                cleaned.push(trimmed.to_owned());
            }
        }
        cleaned.sort_by_key(|s| s.to_ascii_lowercase());
        out.extra_ignore_dirs = cleaned;
        out
    }

    /// Serializes the canonicalized parsing policy as compact JSON for `metadata`.
    pub fn to_metadata_json(&self) -> String {
        serde_json::to_string(&self.normalized()).unwrap_or_else(|_| "{}".to_owned())
    }

    /// Reconstructs [`ParsingOptions`] from a key-value metadata lookup (`parsing_options_json`,
    /// falling back to legacy `scan_profile` / `max_layer` / `key_index_mode` keys for older DBs).
    pub fn from_metadata_get<'a>(mut get: impl FnMut(&str) -> Option<&'a str>) -> Option<Self> {
        if let Some(raw) = get(META_PARSING_OPTIONS_KEY)
            && let Ok(parsed) = serde_json::from_str::<Self>(raw)
        {
            return Some(parsed.normalized());
        }
        let p = get(META_SCAN_PROFILE_KEY);
        let l = get(META_MAX_LAYER_KEY);
        let k = get(META_KEY_INDEX_MODE_KEY);
        if p.is_none() && l.is_none() && k.is_none() {
            return None;
        }
        let mut opts = Self::default();
        if let Some(p) = p
            && let Ok(profile) = ScanProfile::parse(p)
        {
            opts.profile = profile;
        }
        if let Some(l) = l
            && let Ok(layer_num) = l.trim().parse::<u8>()
        {
            opts.max_layer = OntologyLayer::from_u8(layer_num);
        }
        if let Some(k) = k
            && let Ok(mode) = KeyIndexMode::parse(k)
        {
            opts.key_index = mode;
        }
        Some(opts.normalized())
    }

    /// Reconstructs [`ParsingOptions`] from any string-keyed metadata map.
    pub fn from_metadata<S: std::hash::BuildHasher>(
        meta: &std::collections::HashMap<String, String, S>,
    ) -> Option<Self> {
        Self::from_metadata_get(|k| meta.get(k).map(String::as_str))
    }

    /// Applies any explicitly present `scan.*` overrides from parsed `.ce/settings.json`.
    pub fn apply_settings_json(&mut self, root_val: &serde_json::Value) {
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct ScanSettingsPatch {
            profile: Option<String>,
            max_layer: Option<serde_json::Value>,
            #[serde(alias = "key_index")]
            key_index: Option<String>,
            #[serde(alias = "max_file_size_bytes")]
            max_file_size_bytes: Option<u64>,
            #[serde(alias = "respect_gitignore")]
            respect_gitignore: Option<bool>,
            #[serde(alias = "index_unowned_files")]
            index_unowned_files: Option<bool>,
            #[serde(alias = "extra_ignore_dirs")]
            extra_ignore_dirs: Option<Vec<String>>,
        }

        let Some(scan_val) = root_val.get("scan") else {
            return;
        };
        let Ok(patch) = serde_json::from_value::<ScanSettingsPatch>(scan_val.clone()) else {
            return;
        };
        if let Some(p) = patch.profile
            && let Ok(profile) = ScanProfile::parse(&p)
        {
            self.profile = profile;
        }
        if let Some(l) = patch.max_layer {
            if let Some(n) = l.as_u64() {
                self.max_layer = OntologyLayer::from_u8(n.min(5) as u8);
            } else if let Some(s) = l.as_str() {
                let digits = s.trim().trim_start_matches(['L', 'l']);
                if let Ok(n) = digits.parse::<u8>() {
                    self.max_layer = OntologyLayer::from_u8(n);
                }
            }
        }
        if let Some(k) = patch.key_index
            && let Ok(mode) = KeyIndexMode::parse(&k)
        {
            self.key_index = mode;
        }
        if let Some(sz) = patch.max_file_size_bytes
            && sz > 0
        {
            self.max_file_size_bytes = sz;
        }
        if let Some(b) = patch.respect_gitignore {
            self.respect_gitignore = b;
        }
        if let Some(b) = patch.index_unowned_files {
            self.index_unowned_files = b;
        }
        if let Some(dirs) = patch.extra_ignore_dirs {
            self.extra_ignore_dirs = dirs
                .into_iter()
                .map(|s| s.trim().to_owned())
                .filter(|s| !s.is_empty())
                .collect();
        }
    }

    /// Reads `.ce/settings.json` (respecting `CE_DATA_DIR`) and overlays `scan.*` settings onto `self`.
    pub fn overlay_workspace_settings(&mut self, workspace_root: &Path) {
        if let Some(val) = crate::discovery::read_workspace_settings_json(workspace_root) {
            self.apply_settings_json(&val);
        }
    }

    /// Loads persisted [`ParsingOptions`] from an existing SQLite `graph.db` if readable.
    pub fn load_from_db(db_path: &Path) -> Option<Self> {
        if !db_path.is_file() {
            return None;
        }
        let store = GraphStore::open_read_only(db_path).ok()?;
        let mut meta = std::collections::HashMap::new();
        for key in [
            META_PARSING_OPTIONS_KEY,
            META_SCAN_PROFILE_KEY,
            META_MAX_LAYER_KEY,
            META_KEY_INDEX_MODE_KEY,
        ] {
            if let Ok(Some(val)) = store.get_metadata(key) {
                meta.insert(key.to_owned(), val);
            }
        }
        Self::from_metadata(&meta)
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
    /// Output path for the SQLite `graph.db`.
    pub output_db: PathBuf,
    /// Serializable parsing and indexing policy (`profile`, `max_layer`, `key_index`, limits, ignores).
    pub parsing: ParsingOptions,
    /// Ignore existing `file_registry` metadata and force a clean full re-parse (`--clear`).
    pub clear: bool,
    /// Preserve matching `intents` rows for unchanged `(file_path, content_hash)` files (default: `true`).
    pub preserve_intents: bool,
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
            parsing: ParsingOptions::default(),
            clear: false,
            preserve_intents: true,
            progress_detail: ProgressDetail::Summary,
            diagnostics: DiagnosticsLevel::None,
            progress_events: None,
            progress: None,
        }
    }

    /// Builds [`IndexOptions`] starting from defaults overlaid with `.ce/settings.json` (`scan.*`).
    /// Used for fresh (`--clear`) scans before applying explicit CLI flags.
    pub fn from_workspace_settings(
        workspace_root: impl Into<PathBuf>,
        output_db: impl Into<PathBuf>,
    ) -> Self {
        let root = workspace_root.into();
        let mut opts = Self::new(root.clone(), output_db);
        opts.parsing.overlay_workspace_settings(&root);
        opts
    }

    /// Builds [`IndexOptions`] inheriting persisted [`ParsingOptions`] from `output_db`, then
    /// overlaying `.ce/settings.json` (`scan.*`). Precedence before caller CLI overrides:
    /// `.ce/settings.json > existing graph.db > defaults`.
    pub fn for_existing_db(
        workspace_root: impl Into<PathBuf>,
        output_db: impl Into<PathBuf>,
    ) -> Self {
        let root = workspace_root.into();
        let db = output_db.into();
        let mut parsing = ParsingOptions::load_from_db(&db).unwrap_or_default();
        parsing.overlay_workspace_settings(&root);
        let mut opts = Self::new(root, db);
        opts.parsing = parsing;
        opts
    }

    #[inline]
    pub fn with_parsing(mut self, parsing: ParsingOptions) -> Self {
        self.parsing = parsing;
        self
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
        self.parsing.max_layer = max_layer;
        self
    }

    #[inline]
    pub fn with_profile(mut self, profile: ScanProfile) -> Self {
        self.parsing.profile = profile;
        self
    }

    #[inline]
    pub fn with_key_index(mut self, key_index: KeyIndexMode) -> Self {
        self.parsing.key_index = key_index;
        self
    }

    #[inline]
    pub fn with_max_file_size_bytes(mut self, bytes: u64) -> Self {
        self.parsing.max_file_size_bytes = bytes;
        self
    }

    #[inline]
    pub fn with_extra_ignore_dirs(mut self, dirs: Vec<String>) -> Self {
        self.parsing.extra_ignore_dirs = dirs;
        self
    }

    #[inline]
    pub fn with_index_unowned_files(mut self, enabled: bool) -> Self {
        self.parsing.index_unowned_files = enabled;
        self
    }

    #[inline]
    pub fn with_gitignore(mut self, respect: bool) -> Self {
        self.parsing.respect_gitignore = respect;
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
                .parsing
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
            .field("parsing", &self.parsing)
            .field("clear", &self.clear)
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
    pub was_incremental: bool,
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

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn key_index_mode_parses_standard_and_extended_only() {
        assert_eq!(KeyIndexMode::parse("standard").unwrap(), KeyIndexMode::Standard);
        assert_eq!(KeyIndexMode::parse("EXTENDED").unwrap(), KeyIndexMode::Extended);
        assert!(KeyIndexMode::parse("structured").is_err());
        assert!(KeyIndexMode::parse("unstructured").is_err());
    }

    #[test]
    fn parsing_options_normalizes_and_roundtrips_metadata() {
        let opts = ParsingOptions {
            profile: ScanProfile::Arch,
            max_layer: OntologyLayer::L4,
            key_index: KeyIndexMode::Extended,
            max_file_size_bytes: 512 * 1024,
            respect_gitignore: false,
            index_unowned_files: false,
            extra_ignore_dirs: vec![
                " generated ".into(),
                "Tmp".into(),
                "tmp".into(),
                "".into(),
            ],
        };
        let norm = opts.normalized();
        assert_eq!(norm.extra_ignore_dirs, vec!["generated", "Tmp"]);

        let mut meta = std::collections::HashMap::new();
        meta.insert(META_PARSING_OPTIONS_KEY.to_owned(), opts.to_metadata_json());
        let restored = ParsingOptions::from_metadata(&meta).expect("restore from json");
        assert_eq!(restored, norm);
    }

    #[test]
    fn parsing_options_falls_back_to_legacy_metadata_keys() {
        let mut meta = std::collections::HashMap::new();
        meta.insert(META_SCAN_PROFILE_KEY.to_owned(), "arch".to_owned());
        meta.insert(META_MAX_LAYER_KEY.to_owned(), "3".to_owned());
        meta.insert(META_KEY_INDEX_MODE_KEY.to_owned(), "extended".to_owned());
        let restored = ParsingOptions::from_metadata(&meta).expect("legacy restore");
        assert_eq!(restored.profile, ScanProfile::Arch);
        assert_eq!(restored.max_layer, OntologyLayer::L3);
        assert_eq!(restored.key_index, KeyIndexMode::Extended);
        assert!(restored.respect_gitignore);
    }

    #[test]
    fn parsing_options_apply_settings_json_overlays_explicit_fields_only() {
        let mut opts = ParsingOptions {
            profile: ScanProfile::Arch,
            max_layer: OntologyLayer::L4,
            key_index: KeyIndexMode::Extended,
            ..ParsingOptions::default()
        };
        let settings = json!({
            "scan": {
                "profile": "full",
                "extraIgnoreDirs": ["vendor_gen"]
            }
        });
        opts.apply_settings_json(&settings);
        assert_eq!(opts.profile, ScanProfile::Full);
        assert_eq!(opts.key_index, KeyIndexMode::Extended);
        assert_eq!(opts.max_layer, OntologyLayer::L4);
        assert_eq!(opts.extra_ignore_dirs, vec!["vendor_gen"]);
    }
}
