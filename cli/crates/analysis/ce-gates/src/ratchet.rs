use std::time::{SystemTime, UNIX_EPOCH};

use rustc_hash::{FxHashMap, FxHashSet};

use crate::models::{
    GateBaseline, GateBaselineEntry, GateCheckStatus, GateViolation, SemanticGate,
};

/// Result of evaluating violations against a monotonic technical debt baseline.
#[derive(Debug, Clone)]
pub struct RatchetEvaluation {
    pub status: GateCheckStatus,
    pub new_violations: Vec<GateViolation>,
    pub tolerated_violations: Vec<GateViolation>,
    pub baseline_count: usize,
}

/// Service managing monotonic technical debt ratchets and baseline comparisons.
/// Enforces: `N_{t+1} <= N_t` (debt can strictly only decrease or stay equal).
pub struct RatchetService;

impl RatchetService {
    pub fn evaluate(
        gate: &SemanticGate,
        violations: &[GateViolation],
        baseline: Option<&GateBaseline>,
    ) -> RatchetEvaluation {
        let Some(baseline) = baseline.filter(|_| gate.ratchet.enabled) else {
            if violations.is_empty() {
                return RatchetEvaluation {
                    status: GateCheckStatus::Passed,
                    new_violations: Vec::new(),
                    tolerated_violations: Vec::new(),
                    baseline_count: 0,
                };
            }

            let status = Self::resolve_violation_status(gate, violations.len());
            return RatchetEvaluation {
                status,
                new_violations: violations.to_vec(),
                tolerated_violations: Vec::new(),
                baseline_count: 0,
            };
        };

        // Fingerprints are 64-char lowercase hex; normalize ASCII case only if needed.
        let mut baseline_fps: FxHashSet<String> =
            FxHashSet::with_capacity_and_hasher(baseline.entries.len(), Default::default());
        for entry in &baseline.entries {
            baseline_fps.insert(entry.fingerprint.to_ascii_lowercase());
        }

        let mut tolerated = Vec::new();
        let mut new_violations = Vec::new();

        for v in violations {
            let is_known = baseline_fps.contains(&v.fingerprint)
                || (v.fingerprint.bytes().any(|b| b.is_ascii_uppercase())
                    && baseline_fps.contains(&v.fingerprint.to_ascii_lowercase()));
            if is_known {
                tolerated.push(v.clone());
            } else {
                new_violations.push(v.clone());
            }
        }

        let status = if !new_violations.is_empty() {
            Self::resolve_violation_status(gate, new_violations.len())
        } else if violations.is_empty() {
            GateCheckStatus::Passed
        } else {
            GateCheckStatus::PassedTolerated
        };

        RatchetEvaluation {
            status,
            new_violations,
            tolerated_violations: tolerated,
            baseline_count: baseline.allowed_violations,
        }
    }

    pub fn resolve_violation_status(gate: &SemanticGate, violation_count: usize) -> GateCheckStatus {
        if violation_count == 0 {
            return GateCheckStatus::Passed;
        }

        if let Some(ref thresholds) = gate.thresholds
            && (thresholds.warning.is_some() || thresholds.error.is_some()) {
                let err_threshold = thresholds.error.unwrap_or(i32::MAX);
                let warn_threshold = thresholds.warning.unwrap_or(1);
                let count = violation_count.min(i32::MAX as usize) as i32;

                if count >= err_threshold {
                    return GateCheckStatus::FailedNew;
                }
                if count >= warn_threshold {
                    return GateCheckStatus::Warning;
                }
                return GateCheckStatus::Passed;
            }

        GateCheckStatus::FailedNew
    }

    pub fn create_updated_baseline(
        gate: &SemanticGate,
        current_violations: &[GateViolation],
        existing_baseline: Option<&GateBaseline>,
    ) -> GateBaseline {
        let mut existing_by_fp: FxHashMap<String, &GateBaselineEntry> = FxHashMap::default();
        if let Some(existing) = existing_baseline {
            existing_by_fp.reserve(existing.entries.len());
            for entry in &existing.entries {
                existing_by_fp
                    .entry(entry.fingerprint.to_ascii_lowercase())
                    .or_insert(entry);
            }
        }

        let (iso_now, human_now) = current_utc_timestamps();
        let mut entries = Vec::with_capacity(current_violations.len());
        let mut seen_fps: FxHashSet<String> =
            FxHashSet::with_capacity_and_hasher(current_violations.len(), Default::default());

        for v in current_violations {
            let fp_lower = v.fingerprint.to_ascii_lowercase();
            if !seen_fps.insert(fp_lower.clone()) {
                continue;
            }

            if let Some(prev) = existing_by_fp.get(&fp_lower) {
                entries.push((*prev).clone());
            } else {
                entries.push(GateBaselineEntry {
                    fingerprint: v.fingerprint.clone(),
                    file: v.file.clone(),
                    line: v.line,
                    column: v.column,
                    symbol: v.symbol.clone(),
                    target: v.target.clone(),
                    acknowledged_at: Some(iso_now.clone()),
                    reason: Some(format!("Baseline snapshot captured at {human_now}")),
                });
            }
        }

        GateBaseline {
            gate_id: gate.id.clone(),
            allowed_violations: current_violations.len(),
            entries,
        }
    }
}

/// Formats current UTC time as `(RFC3339, "YYYY-MM-DD HH:MM:SS")` without pulling in `chrono`.
fn current_utc_timestamps() -> (String, String) {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let days = (secs / 86_400) as i64;
    let sod = secs % 86_400;
    let hour = sod / 3_600;
    let min = (sod % 3_600) / 60;
    let sec = sod % 60;

    // Howard Hinnant's civil_from_days algorithm
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = if m <= 2 { y + 1 } else { y };

    let iso = format!("{year:04}-{m:02}-{d:02}T{hour:02}:{min:02}:{sec:02}+00:00");
    let human = format!("{year:04}-{m:02}-{d:02} {hour:02}:{min:02}:{sec:02}");
    (iso, human)
}
