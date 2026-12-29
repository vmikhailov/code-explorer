//! `ce-indexing` — Clean, UAST-only, typed-ontology, handle-based indexing pipeline.
//!
//! Companion implementation to `docs/architecture/indexer-v2-architecture.md`:
//! - Accepts only pure [`ce_parser_sdk::FileParser`] and [`ce_parser_sdk::ProjectParser`] frontends
//!   emitting canonical `ce_uast::UastArena`.
//! - Stores strictly typed `ce_ontology::NodeData` / `EdgeData` (zero `serde_json::Value` maps,
//!   zero `finalize_persisted_node_schema`, zero `retain_layers_1_to_3`).
//! - Isolates ephemeral inter-pass metadata in [`graph::scratch::AnalysisScratch`], dropped before
//!   persistence.
//! - Uses opaque [`graph::NodeIdx`] handles (`O(1)` ID rename, zero edge rewriting, direct SQLite
//!   `nid` compaction).
//! - Tracks lightweight per-file `(size_bytes, mtime_utc, content_hash)` metadata in `file_registry`
//!   for instant zero-change no-op detection, parsing freshly in parallel whenever files change.

mod ce_bridge;
pub mod discovery;
pub mod error;
pub mod extract;
pub mod graph;
pub mod ids;
pub mod options;
pub mod ownership;
pub mod passes;
pub mod persist;
pub mod pipeline;
pub mod progress;
pub mod project_resolver;
pub mod provenance;
pub mod semantics;
pub mod snapshot;

use ce_parser_sdk::ParserRegistry;

pub use discovery::scan_unindexed_extensions;
pub use error::{IndexError, IndexResult};
pub use graph::{EdgeIdx, GraphEdge, NodeIdx, WorkGraph};
pub use options::{
    DiagnosticsLevel, IndexOptions, IndexStats, KeyIndexMode, ParsingOptions, PassSubTiming,
    PassTelemetry, PhaseTimings, ProgressSink, ScanDiagnostics, ScanProfile, ScratchInputCounts,
    format_seconds_2dp, format_thousands, is_default_ignored_dir, log_tags,
};
pub use ownership::{OwnershipIndex, ResolvedProject};
pub use passes::{GraphPass, PassContext, PassStats};
pub use persist::init_empty_workspace_db;
pub use progress::{
    ProgressDetail, ProgressEvent, ProgressEventKind, ProgressEventSink, ProgressPhase,
    ProgressTracker,
};
pub use semantics::{
    CallSemanticAction, CallSemanticRule, DecoratorEndpointRule, DefaultLanguageSemantics,
    ExtensionRuleSet, LanguageSemanticProfile, LanguageSemantics, SemanticFileContext,
    SemanticsRegistry, SEMANTICS_VERSION,
};
pub use snapshot::{FileSnapshot, ManifestSnapshot};

/// High-level facade orchestrating the v2 UAST indexing pipeline.
pub struct IndexerV2<'a> {
    parsers: &'a ParserRegistry,
    semantics: &'a SemanticsRegistry,
}

impl<'a> IndexerV2<'a> {
    #[inline]
    pub const fn new(parsers: &'a ParserRegistry, semantics: &'a SemanticsRegistry) -> Self {
        Self { parsers, semantics }
    }

    /// Executes a full (`options.clear == true`) or incremental snapshot-backed indexing run.
    pub fn scan(&self, options: &IndexOptions) -> IndexResult<IndexStats> {
        pipeline::execute_pipeline(options, self.parsers, self.semantics)
    }
}
