//! Unified, smooth, verbosity-aware progress reporting for `ce-indexing`.
//!
//! Provides a single structured notification pipeline shared by the CLI,
//! `ce-http-server` WebSocket streaming, and the VS Code extension:
//! - Configurable [`ProgressDetail`] (`Quiet`, `Summary`, `Standard`, `Verbose`)
//! - Dynamic phase-weight normalization based on `max_layer` (`L1..=L5`) so progress
//!   always spans `0% -> 100%` evenly regardless of scan depth
//! - Strictly monotonic percentage guarantees and low-overhead throttling for
//!   parallel `rayon` loops (zero string allocation on skipped ticks)

use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use ce_ontology::OntologyLayer;
use serde::{Deserialize, Serialize};

use crate::options::{ProgressSink, log_tags};

/// Structured real-time progress event callback.
pub type ProgressEventSink = Arc<dyn Fn(&ProgressEvent) + Send + Sync>;

/// Controls the granularity of progress notifications emitted during indexing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ProgressDetail {
    /// Suppress intermediate progress logs; only terminal `Completed`/`Failed` structured events fire.
    Quiet,
    /// Console-friendly default: phase boundaries plus coarse checkpoints on long phases.
    #[default]
    Summary,
    /// UI / WebSocket default: smooth real-time updates throttled by ~1% or ~80ms, plus per-pass L5 updates.
    Standard,
    /// Maximum granularity: emits every phase, pass, and fine-grained file update.
    Verbose,
}

impl ProgressDetail {
    #[inline]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Quiet => "quiet",
            Self::Summary => "summary",
            Self::Standard => "standard",
            Self::Verbose => "verbose",
        }
    }

    pub fn parse_str(value: &str) -> Option<Self> {
        let low = value.trim().to_ascii_lowercase();
        if let Ok(level) = low.parse::<u8>() {
            return match level {
                0 => Some(Self::Quiet),
                1 => Some(Self::Summary),
                2 => Some(Self::Standard),
                3 => Some(Self::Verbose),
                _ => None,
            };
        }
        const ALIASES: &[(&str, ProgressDetail)] = &[
            ("none", ProgressDetail::Quiet),
            ("minimal", ProgressDetail::Summary),
            ("cli", ProgressDetail::Summary),
            ("normal", ProgressDetail::Standard),
            ("ui", ProgressDetail::Standard),
            ("debug", ProgressDetail::Verbose),
            ("full", ProgressDetail::Verbose),
        ];
        [Self::Quiet, Self::Summary, Self::Standard, Self::Verbose]
            .into_iter()
            .find(|v| v.as_str() == low)
            .or_else(|| ALIASES.iter().find(|&&(k, _)| k == low).map(|&(_, v)| v))
    }
}

/// Logical execution stage of the indexing pipeline.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProgressPhase {
    Starting,
    Discovery,
    Layer1,
    Layer2,
    Layer3_4,
    SymbolResolution,
    Layer4,
    Layer5,
    Persist,
    Completed,
    Failed,
}

impl ProgressPhase {
    #[inline]
    pub const fn tag(self) -> &'static str {
        match self {
            Self::Starting | Self::Discovery | Self::Completed | Self::Failed => log_tags::CE,
            Self::Layer1 => log_tags::L1,
            Self::Layer2 => log_tags::L2,
            Self::Layer3_4 | Self::SymbolResolution => log_tags::L3,
            Self::Layer4 => log_tags::L4,
            Self::Layer5 => log_tags::L5,
            Self::Persist => log_tags::DB,
        }
    }

    /// Maps internal pipeline phases to the VS Code WebSocket `SCAN_PROGRESS_EVENT.phase` contract.
    #[inline]
    pub const fn ws_phase(self) -> &'static str {
        match self {
            Self::Starting => "Starting",
            Self::Discovery
            | Self::Layer1
            | Self::Layer2
            | Self::Layer3_4
            | Self::SymbolResolution
            | Self::Layer4
            | Self::Layer5
            | Self::Persist => "Indexing",
            Self::Completed => "Completed",
            Self::Failed => "Failed",
        }
    }
}

/// Canonical progress event emitted by [`ProgressTracker`].
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProgressEvent {
    pub phase: ProgressPhase,
    pub tag: &'static str,
    /// Monotonically non-decreasing completion percentage in `0.0..=100.0`.
    pub percentage: f32,
    /// Human-readable status description.
    pub message: String,
    /// Optional active item (relative file path, manifest path, or Layer 5 pass name).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub current_item: Option<String>,
    /// Number of items processed within the current phase (or total nodes on completion).
    pub processed: usize,
    /// Total items in the current phase (or total nodes on completion).
    pub total: usize,
    /// `true` for phase start/end/terminal milestones; `false` for intra-phase ticks.
    pub is_phase_boundary: bool,
}

impl ProgressEvent {
    /// Formats the event as a single CLI log line with aligned percentage prefix:
    /// `[L3] [ 42%] Parsing ASTs (420/1000 files) — src/lib.rs`
    pub fn format_cli_line(&self) -> String {
        let pct = self.percentage.round().clamp(0.0, 100.0) as u32;
        format!("{} [{pct:>3}%] {}", self.tag, self.message)
    }

    /// Concise display label suitable for VS Code WebSocket `currentFile` / progress subtitle.
    pub fn display_detail(&self) -> String {
        match &self.current_item {
            Some(item) if !item.is_empty() && !self.message.contains(item.as_str()) => {
                format!("{} — {}", self.message, item)
            }
            _ => self.message.clone(),
        }
    }
}

/// Normalized `[start, end]` percentage window allocated to a single pipeline phase.
#[derive(Debug, Clone, Copy)]
struct PhaseRange {
    start: f32,
    end: f32,
}

impl PhaseRange {
    #[inline]
    fn interpolate(self, fraction: f32) -> f32 {
        let f = fraction.clamp(0.0, 1.0);
        self.start + (self.end - self.start) * f
    }
}

/// Precomputed normalized phase windows covering `0.0..=99.0` for a given `max_layer`.
#[derive(Debug, Clone, Copy)]
struct PhaseWeights {
    discovery: PhaseRange,
    layer1: PhaseRange,
    layer2: PhaseRange,
    layer3_4: PhaseRange,
    symbol_resolution: PhaseRange,
    layer4: PhaseRange,
    layer5: PhaseRange,
    persist: PhaseRange,
}

impl PhaseWeights {
    fn for_max_layer(max_layer: OntologyLayer) -> Self {
        // Empirically calibrated across 19 diverse repos + large multi-hundred-project enterprise monorepos:
        //   Discovery ~9%, Layer 1 ~0.5%, Layer 2 ~1.5%,
        //   Layer 3 parse ~36%, Layer 3 symbol/arg resolution ~19%,
        //   Layer 4 services & links ~6%, Persist (SQLite + indices + FTS) ~28%.
        let w_disc = 9.0_f32;
        let w_l1 = 0.5_f32;
        let w_l2 = if max_layer >= OntologyLayer::L2 { 1.5 } else { 0.0 };
        let w_l34 = if max_layer >= OntologyLayer::L3 { 36.0 } else { 0.0 };
        let w_sym = if max_layer >= OntologyLayer::L5 { 19.0 } else { 0.0 };
        let w_l4 = if max_layer >= OntologyLayer::L5 { 6.0 } else { 0.0 };
        let w_db = 28.0_f32;

        let total = w_disc + w_l1 + w_l2 + w_l34 + w_sym + w_l4 + w_db;
        let scale = 98.0_f32 / total;

        let mut cursor = 1.0_f32;
        let mut alloc = |w: f32| -> PhaseRange {
            let start = cursor;
            cursor += w * scale;
            PhaseRange { start, end: cursor }
        };

        let discovery = alloc(w_disc);
        let layer1 = alloc(w_l1);
        let layer2 = alloc(w_l2);
        let layer3_4 = alloc(w_l34);
        let symbol_resolution = alloc(w_sym);
        let layer4 = alloc(w_l4);
        let layer5 = PhaseRange {
            start: symbol_resolution.start,
            end: layer4.end,
        };
        let persist = alloc(w_db);

        Self {
            discovery,
            layer1,
            layer2,
            layer3_4,
            symbol_resolution,
            layer4,
            layer5,
            persist,
        }
    }

    #[inline]
    fn range(&self, phase: ProgressPhase) -> PhaseRange {
        match phase {
            ProgressPhase::Starting => PhaseRange { start: 0.0, end: 0.0 },
            ProgressPhase::Discovery => self.discovery,
            ProgressPhase::Layer1 => self.layer1,
            ProgressPhase::Layer2 => self.layer2,
            ProgressPhase::Layer3_4 => self.layer3_4,
            ProgressPhase::SymbolResolution => self.symbol_resolution,
            ProgressPhase::Layer4 => self.layer4,
            ProgressPhase::Layer5 => self.layer5,
            ProgressPhase::Persist => self.persist,
            ProgressPhase::Completed => PhaseRange {
                start: 100.0,
                end: 100.0,
            },
            ProgressPhase::Failed => PhaseRange { start: 0.0, end: 0.0 },
        }
    }
}

struct EmitGate {
    last_emit_at: Instant,
    last_emit_pct: f32,
}

/// Thread-safe unified progress coordinator for a single [`crate::IndexerV2::scan`] run.
pub struct ProgressTracker {
    detail: ProgressDetail,
    weights: PhaseWeights,
    event_sink: Option<ProgressEventSink>,
    legacy_sink: Option<ProgressSink>,
    /// Strictly monotonic percentage stored as `tenths` (`0..=1000`).
    last_tenths: AtomicU32,
    gate: Mutex<EmitGate>,
}

impl ProgressTracker {
    pub fn new(
        max_layer: OntologyLayer,
        detail: ProgressDetail,
        event_sink: Option<ProgressEventSink>,
        legacy_sink: Option<ProgressSink>,
    ) -> Self {
        // Initialize `last_emit_at` slightly in the past so the first tick is never throttled.
        let past = Instant::now()
            .checked_sub(Duration::from_secs(1))
            .unwrap_or_else(Instant::now);
        Self {
            detail,
            weights: PhaseWeights::for_max_layer(max_layer),
            event_sink,
            legacy_sink,
            last_tenths: AtomicU32::new(0),
            gate: Mutex::new(EmitGate {
                last_emit_at: past,
                last_emit_pct: -10.0,
            }),
        }
    }

    #[inline]
    fn tag_for(&self, phase: ProgressPhase) -> &'static str {
        phase.tag()
    }

    #[inline]
    pub fn detail(&self) -> ProgressDetail {
        self.detail
    }

    #[inline]
    pub fn has_listeners(&self) -> bool {
        self.event_sink.is_some() || self.legacy_sink.is_some()
    }

    /// Emits a phase start milestone (suppressed in `Quiet` mode).
    pub fn begin_phase(&self, phase: ProgressPhase, message: impl Into<String>) {
        if self.detail == ProgressDetail::Quiet || !self.has_listeners() {
            return;
        }
        let pct = self.advance_monotonic(self.weights.range(phase).start);
        self.dispatch(ProgressEvent {
            phase,
            tag: self.tag_for(phase),
            percentage: pct,
            message: message.into(),
            current_item: None,
            processed: 0,
            total: 0,
            is_phase_boundary: true,
        });
    }

    /// Emits a phase completion milestone (suppressed in `Quiet` mode).
    pub fn end_phase(
        &self,
        phase: ProgressPhase,
        message: impl Into<String>,
        processed: usize,
        total: usize,
    ) {
        if self.detail == ProgressDetail::Quiet || !self.has_listeners() {
            return;
        }
        let pct = self.advance_monotonic(self.weights.range(phase).end);
        self.dispatch(ProgressEvent {
            phase,
            tag: self.tag_for(phase),
            percentage: pct,
            message: message.into(),
            current_item: None,
            processed,
            total,
            is_phase_boundary: true,
        });
    }

    /// Emits an intra-phase sub-progress update (`fraction` in `0.0..=1.0`).
    ///
    /// Uses a lazy `message_fn` so throttled ticks in parallel `rayon` loops
    /// incur zero heap allocations.
    pub fn report_subprogress(
        &self,
        phase: ProgressPhase,
        fraction: f32,
        current_item: Option<&str>,
        processed: usize,
        total: usize,
        message_fn: impl FnOnce() -> String,
    ) {
        if self.detail == ProgressDetail::Quiet || !self.has_listeners() {
            return;
        }

        let target_pct = self.weights.range(phase).interpolate(fraction);

        // Fast throttling check before allocating `message_fn()`.
        if !self.should_emit_subprogress(target_pct) {
            return;
        }

        let pct = self.advance_monotonic(target_pct);
        self.dispatch(ProgressEvent {
            phase,
            tag: self.tag_for(phase),
            percentage: pct,
            message: message_fn(),
            current_item: current_item.map(str::to_owned),
            processed,
            total,
            is_phase_boundary: false,
        });
    }

    /// Emits an intra-phase heartbeat only if at least `min_silence` has elapsed since the
    /// last emitted event. Used as a stall-prevention fallback inside multi-second projects
    /// without fragmenting project-level console logs.
    #[allow(clippy::too_many_arguments)]
    pub fn report_subprogress_heartbeat(
        &self,
        phase: ProgressPhase,
        fraction: f32,
        current_item: Option<&str>,
        processed: usize,
        total: usize,
        min_silence: Duration,
        message_fn: impl FnOnce() -> String,
    ) {
        if self.detail == ProgressDetail::Quiet || !self.has_listeners() {
            return;
        }

        let target_pct = self.weights.range(phase).interpolate(fraction);
        {
            let Ok(mut gate) = self.gate.lock() else {
                return;
            };
            let now = Instant::now();
            if now.duration_since(gate.last_emit_at) < min_silence {
                return;
            }
            gate.last_emit_at = now;
            gate.last_emit_pct = target_pct;
        }

        let pct = self.advance_monotonic(target_pct);
        self.dispatch(ProgressEvent {
            phase,
            tag: self.tag_for(phase),
            percentage: pct,
            message: message_fn(),
            current_item: current_item.map(str::to_owned),
            processed,
            total,
            is_phase_boundary: false,
        });
    }

    /// Emits a time-throttled progress heartbeat for open-ended phases whose total
    /// item count is not yet known (e.g. Phase 0 filesystem directory walk).
    ///
    /// In `Standard`/`Verbose` modes, emits live folder/file counter updates once
    /// the time threshold elapses even if the asymptotic percentage barely moves,
    /// keeping UI progress smooth on very large repositories.
    pub fn report_open_ended(
        &self,
        phase: ProgressPhase,
        fraction: f32,
        current_item: Option<&str>,
        processed: usize,
        message_fn: impl FnOnce() -> String,
    ) {
        if self.detail == ProgressDetail::Quiet || !self.has_listeners() {
            return;
        }

        let target_pct = self.weights.range(phase).interpolate(fraction);
        if !self.should_emit_open_ended(target_pct) {
            return;
        }

        let pct = self.advance_monotonic(target_pct);
        self.dispatch(ProgressEvent {
            phase,
            tag: self.tag_for(phase),
            percentage: pct,
            message: message_fn(),
            current_item: current_item.map(str::to_owned),
            processed,
            total: 0,
            is_phase_boundary: false,
        });
    }

    /// Emits an unthrottled logical milestone (e.g. a completed project during L3/L4 parsing).
    /// Emitted in `Summary`, `Standard`, and `Verbose`; suppressed only in `Quiet`.
    pub fn report_milestone(
        &self,
        phase: ProgressPhase,
        fraction: f32,
        current_item: Option<&str>,
        processed: usize,
        total: usize,
        message: impl Into<String>,
    ) {
        if self.detail == ProgressDetail::Quiet || !self.has_listeners() {
            return;
        }
        let pct = self.advance_monotonic(self.weights.range(phase).interpolate(fraction));
        if let Ok(mut gate) = self.gate.lock() {
            gate.last_emit_at = Instant::now();
            gate.last_emit_pct = pct;
        }
        self.dispatch(ProgressEvent {
            phase,
            tag: self.tag_for(phase),
            percentage: pct,
            message: message.into(),
            current_item: current_item.map(str::to_owned),
            processed,
            total,
            is_phase_boundary: false,
        });
    }

    /// Emits a sub-step update (e.g. a Layer 5 `GraphPass` or DB persistence sub-stage).
    /// Always emitted in `Standard` and `Verbose`; skipped in `Summary` and `Quiet`.
    pub fn report_step(
        &self,
        phase: ProgressPhase,
        fraction: f32,
        current_item: Option<&str>,
        processed: usize,
        total: usize,
        message: impl Into<String>,
    ) {
        if self.detail < ProgressDetail::Standard || !self.has_listeners() {
            return;
        }
        let pct = self.advance_monotonic(self.weights.range(phase).interpolate(fraction));
        if let Ok(mut gate) = self.gate.lock() {
            gate.last_emit_at = Instant::now();
            gate.last_emit_pct = pct;
        }
        self.dispatch(ProgressEvent {
            phase,
            tag: self.tag_for(phase),
            percentage: pct,
            message: message.into(),
            current_item: current_item.map(str::to_owned),
            processed,
            total,
            is_phase_boundary: false,
        });
    }

    /// Emits the terminal `Completed` event (`100.0%`).
    /// Structured `event_sink` always receives it (even in `Quiet`); legacy text sink skips `Quiet`.
    pub fn complete(&self, message: impl Into<String>, nodes_written: usize) {
        if !self.has_listeners() {
            return;
        }
        self.last_tenths.store(1000, Ordering::Relaxed);
        let ev = ProgressEvent {
            phase: ProgressPhase::Completed,
            tag: log_tags::CE,
            percentage: 100.0,
            message: message.into(),
            current_item: None,
            processed: nodes_written,
            total: nodes_written,
            is_phase_boundary: true,
        };
        if let Some(sink) = &self.event_sink {
            sink(&ev);
        }
        if self.detail != ProgressDetail::Quiet
            && let Some(legacy) = &self.legacy_sink
        {
            legacy(&ev.format_cli_line());
        }
    }

    /// Emits the terminal `Failed` event (`0.0%`).
    pub fn fail(&self, message: impl Into<String>) {
        if !self.has_listeners() {
            return;
        }
        let ev = ProgressEvent {
            phase: ProgressPhase::Failed,
            tag: log_tags::CE,
            percentage: 0.0,
            message: message.into(),
            current_item: None,
            processed: 0,
            total: 0,
            is_phase_boundary: true,
        };
        if let Some(sink) = &self.event_sink {
            sink(&ev);
        }
        if self.detail != ProgressDetail::Quiet
            && let Some(legacy) = &self.legacy_sink
        {
            legacy(&ev.format_cli_line());
        }
    }

    fn should_emit_subprogress(&self, target_pct: f32) -> bool {
        let Ok(mut gate) = self.gate.lock() else {
            return false;
        };
        let now = Instant::now();
        let elapsed = now.duration_since(gate.last_emit_at);
        let delta = target_pct - gate.last_emit_pct;

        let allow = match self.detail {
            ProgressDetail::Quiet => false,
            ProgressDetail::Summary => {
                // Append-only CLI console mode: avoid printing misleading single mid-loop
                // partial counters (e.g. `4096/270319` or `round 1/4`) on sub-3s stages;
                // emit a sub-progress heartbeat only when a long stage has been silent >= 3s.
                elapsed >= Duration::from_secs(3) && delta >= 0.5
            }
            ProgressDetail::Standard => {
                // Smooth UI progress: every >= 0.5% jump or >= 80ms with visible movement.
                delta >= 0.5 || (elapsed >= Duration::from_millis(80) && delta >= 0.1)
            }
            ProgressDetail::Verbose => true,
        };

        if allow {
            gate.last_emit_at = now;
            gate.last_emit_pct = target_pct;
        }
        allow
    }

    fn should_emit_open_ended(&self, target_pct: f32) -> bool {
        let Ok(mut gate) = self.gate.lock() else {
            return false;
        };
        let now = Instant::now();
        let elapsed = now.duration_since(gate.last_emit_at);
        let delta = target_pct - gate.last_emit_pct;

        let allow = match self.detail {
            ProgressDetail::Quiet => false,
            ProgressDetail::Summary => {
                // Keep small repos quiet on CLI and avoid printing duplicate integer percentages:
                // emit when percentage visibly advances (>= 0.8% after 400ms) or as a 3s liveness heartbeat.
                (delta >= 0.8 && elapsed >= Duration::from_millis(400))
                    || elapsed >= Duration::from_secs(3)
            }
            ProgressDetail::Standard => {
                // Smooth live folder/file ticks in VS Code UI (~10 Hz) even when asymptotic delta is tiny.
                elapsed >= Duration::from_millis(100) || delta >= 0.5
            }
            ProgressDetail::Verbose => elapsed >= Duration::from_millis(40) || delta >= 0.2,
        };

        if allow {
            gate.last_emit_at = now;
            gate.last_emit_pct = target_pct;
        }
        allow
    }

    fn advance_monotonic(&self, pct: f32) -> f32 {
        let clamped = (pct.clamp(0.0, 99.9) * 10.0).round() as u32;
        let prev = self.last_tenths.fetch_max(clamped, Ordering::Relaxed);
        let actual = prev.max(clamped);
        actual as f32 / 10.0
    }

    fn dispatch(&self, ev: ProgressEvent) {
        if let Ok(mut gate) = self.gate.lock()
            && ev.is_phase_boundary
        {
            gate.last_emit_at = Instant::now();
            gate.last_emit_pct = ev.percentage;
        }
        if let Some(sink) = &self.event_sink {
            sink(&ev);
        }
        if let Some(legacy) = &self.legacy_sink {
            legacy(&ev.format_cli_line());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn phase_weights_normalize_to_99_for_every_max_layer() {
        for layer in [
            OntologyLayer::L1,
            OntologyLayer::L2,
            OntologyLayer::L3,
            OntologyLayer::L4,
            OntologyLayer::L5,
        ] {
            let w = PhaseWeights::for_max_layer(layer);
            assert!(
                (w.persist.end - 99.0).abs() < 0.05,
                "layer={layer:?} persist.end={}",
                w.persist.end
            );
            assert!((w.discovery.start - 1.0).abs() < 0.01);
            assert!(w.layer1.start >= w.discovery.end - 0.001);
            assert!(w.persist.start <= w.persist.end);
        }
    }

    #[test]
    fn tracker_is_strictly_monotonic_and_respects_detail_levels() {
        let collect = |detail: ProgressDetail| -> Vec<ProgressEvent> {
            let events = Arc::new(Mutex::new(Vec::new()));
            let sink_events = Arc::clone(&events);
            let tracker = ProgressTracker::new(
                OntologyLayer::L5,
                detail,
                Some(Arc::new(move |ev| {
                    if let Ok(mut g) = sink_events.lock() {
                        g.push(ev.clone());
                    }
                })),
                None,
            );
            tracker.begin_phase(ProgressPhase::Discovery, "Discovering");
            tracker.end_phase(ProgressPhase::Discovery, "Discovered", 100, 100);
            tracker.begin_phase(ProgressPhase::Layer3_4, "Parsing");
            for i in 1..=100 {
                tracker.report_subprogress(
                    ProgressPhase::Layer3_4,
                    i as f32 / 100.0,
                    Some("src/file.rs"),
                    i,
                    100,
                    || format!("Parsed {i}/100"),
                );
            }
            tracker.end_phase(ProgressPhase::Layer3_4, "Parsed all", 100, 100);
            tracker.report_step(ProgressPhase::Layer5, 0.5, Some("5.3_symbol_resolution"), 3, 14, "Resolving");
            tracker.complete("Done", 500);
            let out = events.lock().map(|g| g.clone()).unwrap_or_default();
            out
        };

        let quiet = collect(ProgressDetail::Quiet);
        let summary = collect(ProgressDetail::Summary);
        let standard = collect(ProgressDetail::Standard);
        let verbose = collect(ProgressDetail::Verbose);

        assert_eq!(quiet.len(), 1);
        assert_eq!(quiet[0].phase, ProgressPhase::Completed);
        assert!(summary.len() < standard.len());
        assert!(standard.len() < verbose.len());

        for series in [&summary, &standard, &verbose] {
            let mut prev = -1.0_f32;
            for ev in series {
                assert!(
                    ev.percentage >= prev,
                    "percentage went backwards: {} -> {}",
                    prev,
                    ev.percentage
                );
                prev = ev.percentage;
            }
            assert_eq!(series.last().map(|e| e.percentage), Some(100.0));
        }
    }

    #[test]
    fn open_ended_discovery_progress_streams_monotonically_in_standard_mode() {
        let events = Arc::new(Mutex::new(Vec::new()));
        let sink_events = Arc::clone(&events);
        let tracker = ProgressTracker::new(
            OntologyLayer::L5,
            ProgressDetail::Standard,
            Some(Arc::new(move |ev| {
                if let Ok(mut g) = sink_events.lock() {
                    g.push(ev.clone());
                }
            })),
            None,
        );
        tracker.begin_phase(ProgressPhase::Discovery, "Scanning workspace directories...");
        for step in 1..=20 {
            let frac = (step as f32 / 20.0) * 0.95;
            tracker.report_open_ended(
                ProgressPhase::Discovery,
                frac,
                Some("services/billing"),
                step * 50,
                || format!("Scanning directories ({} files, {} folders)...", step * 50, step * 5),
            );
        }
        tracker.end_phase(ProgressPhase::Discovery, "Discovered 1000 files", 1000, 1000);

        let out = events.lock().map(|g| g.clone()).unwrap_or_default();
        let intra: Vec<_> = out
            .iter()
            .filter(|e| e.phase == ProgressPhase::Discovery && !e.is_phase_boundary)
            .collect();
        assert!(
            intra.len() >= 5,
            "expected multiple intermediate Discovery ticks in Standard mode, got {}",
            intra.len()
        );
        assert!(intra.iter().all(|e| e.current_item.as_deref() == Some("services/billing")));
        let mut prev = -1.0_f32;
        for ev in &out {
            assert!(ev.percentage >= prev);
            prev = ev.percentage;
        }
    }

    #[test]
    fn heartbeat_respects_silence_window_without_flooding_console_logs() {
        let events = Arc::new(Mutex::new(Vec::new()));
        let sink_events = Arc::clone(&events);
        let tracker = ProgressTracker::new(
            OntologyLayer::L5,
            ProgressDetail::Summary,
            Some(Arc::new(move |ev| {
                if let Ok(mut g) = sink_events.lock() {
                    g.push(ev.clone());
                }
            })),
            None,
        );
        tracker.begin_phase(ProgressPhase::Layer3_4, "Parsing ASTs...");
        for i in 1..=50 {
            tracker.report_subprogress_heartbeat(
                ProgressPhase::Layer3_4,
                i as f32 / 100.0,
                Some("orders-api"),
                0,
                3,
                Duration::from_secs(60),
                || format!("Parsing orders-api ({i}/50 files)"),
            );
        }
        let out = events.lock().map(|g| g.clone()).unwrap_or_default();
        assert_eq!(
            out.len(),
            1,
            "60s silence window must suppress intermediate heartbeat ticks right after phase start"
        );

        tracker.report_subprogress_heartbeat(
            ProgressPhase::Layer3_4,
            0.5,
            Some("orders-api"),
            0,
            3,
            Duration::ZERO,
            || "Parsing orders-api (25/50 files)".to_owned(),
        );
        let out = events.lock().map(|g| g.clone()).unwrap_or_default();
        assert_eq!(out.len(), 2);
        assert_eq!(out[1].current_item.as_deref(), Some("orders-api"));
    }

    #[test]
    fn report_milestone_emits_every_project_in_summary_and_stays_silent_in_quiet() {
        let run = |detail: ProgressDetail| -> Vec<ProgressEvent> {
            let events = Arc::new(Mutex::new(Vec::new()));
            let sink_events = Arc::clone(&events);
            let tracker = ProgressTracker::new(
                OntologyLayer::L5,
                detail,
                Some(Arc::new(move |ev| {
                    if let Ok(mut g) = sink_events.lock() {
                        g.push(ev.clone());
                    }
                })),
                None,
            );
            tracker.begin_phase(ProgressPhase::Layer3_4, "Parsing...");
            for p in 1..=5 {
                tracker.report_milestone(
                    ProgressPhase::Layer3_4,
                    (p as f32 / 5.0) * 0.80,
                    Some(&format!("proj-{p}")),
                    p,
                    5,
                    format!("Scanning project {p}/5: proj-{p} (10 files)..."),
                );
            }
            tracker.end_phase(ProgressPhase::Layer3_4, "Done", 50, 50);
            events.lock().map(|g| g.clone()).unwrap_or_default()
        };

        let summary = run(ProgressDetail::Summary);
        let project_lines: Vec<_> = summary
            .iter()
            .filter(|e| e.phase == ProgressPhase::Layer3_4 && !e.is_phase_boundary)
            .collect();
        assert_eq!(project_lines.len(), 5, "Summary must report every project milestone");
        assert_eq!(project_lines[0].processed, 1);
        assert_eq!(project_lines[4].processed, 5);

        let quiet = run(ProgressDetail::Quiet);
        assert!(quiet.is_empty(), "Quiet must suppress milestones and phase boundaries");
    }

    #[test]
    fn layer34_tag_reflects_max_layer_and_seconds_round_half_up() {
        let capture_l34_tag = |max_layer: OntologyLayer| -> &'static str {
            let events = Arc::new(Mutex::new(Vec::new()));
            let sink = Arc::clone(&events);
            let tracker = ProgressTracker::new(
                max_layer,
                ProgressDetail::Summary,
                Some(Arc::new(move |ev| {
                    if let Ok(mut g) = sink.lock() {
                        g.push(ev.clone());
                    }
                })),
                None,
            );
            tracker.begin_phase(ProgressPhase::Layer3_4, "Parsing...");
            events.lock().expect("lock").first().expect("event").tag
        };

        assert_eq!(capture_l34_tag(OntologyLayer::L5), log_tags::L3);
        assert_eq!(capture_l34_tag(OntologyLayer::L4), log_tags::L3);
        assert_eq!(capture_l34_tag(OntologyLayer::L3), log_tags::L3);
        assert_eq!(ProgressPhase::SymbolResolution.tag(), log_tags::L3);
        assert_eq!(ProgressPhase::Layer4.tag(), log_tags::L4);
        assert_eq!(crate::options::format_seconds_2dp(3835), "3.84");
        assert_eq!(crate::options::format_seconds_2dp(3834), "3.83");
        assert_eq!(crate::options::format_seconds_2dp(0), "0.00");
    }
}
