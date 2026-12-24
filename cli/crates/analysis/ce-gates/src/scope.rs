//! Project and attribute scoping for evaluated Semantic Invariant Gate results.
//!
//! Scoping filters violations cleanly and recomputes per-gate statuses and aggregate
//! report counters. Display pagination (`offset` / `limit`) is intentionally NOT applied
//! here so paging never alters gate pass/fail outcomes.

use std::collections::{BTreeMap, HashSet};
use std::time::Duration;

use ce_storage::GraphStore;
use serde_json::Value;

use crate::models::{GateCheckReport, GateCheckResult, GateCheckStatus, GateViolation};
use crate::ratchet::RatchetService;

/// Resolves a project name or substring against `graph.db` so gate violations can be
/// accurately attributed to that project via either indexed `File.project_name` paths
/// or project directory prefixes.
#[derive(Debug, Clone)]
pub struct ProjectViolationScope {
    file_paths: HashSet<String>,
    dir_prefixes: Vec<String>,
    needle_lower: String,
}

impl ProjectViolationScope {
    pub fn resolve(store: &GraphStore, project: &str) -> Self {
        let needle_lower = project.trim().to_ascii_lowercase();
        let mut file_paths = HashSet::new();
        let mut dir_prefixes = Vec::new();
        let empty = BTreeMap::new();

        let mut matched_project_names = HashSet::new();
        if let Ok(res) = store.execute_cypher(
            "MATCH (p:Project) RETURN coalesce(p.name, ''), coalesce(p.path, p.file_path, '')",
            &empty,
        ) {
            let has_exact = res.rows.iter().any(|r| {
                r.first()
                    .and_then(Value::as_str)
                    .is_some_and(|n| n.eq_ignore_ascii_case(&needle_lower))
            });
            for row in &res.rows {
                let pname = row.first().and_then(Value::as_str).unwrap_or("");
                let ppath = row.get(1).and_then(Value::as_str).unwrap_or("");
                if pname.is_empty() {
                    continue;
                }
                let hit = if has_exact {
                    pname.eq_ignore_ascii_case(&needle_lower)
                } else {
                    pname.to_ascii_lowercase().contains(&needle_lower)
                };
                if hit {
                    matched_project_names.insert(pname.to_ascii_lowercase());
                    let norm = ppath.replace('\\', "/");
                    let dir = norm
                        .rsplit_once('/')
                        .map(|(d, _)| d)
                        .unwrap_or(&norm)
                        .trim_matches('/');
                    if !dir.is_empty() {
                        dir_prefixes.push(format!("{}/", dir.to_ascii_lowercase()));
                    }
                }
            }
        }

        if let Ok(res) = store.execute_cypher(
            "MATCH (f:File) RETURN coalesce(f.path, f.file_path, ''), coalesce(f.project_name, '')",
            &empty,
        ) {
            for row in &res.rows {
                let fp = row.first().and_then(Value::as_str).unwrap_or("");
                let fproj = row.get(1).and_then(Value::as_str).unwrap_or("");
                if fp.is_empty() {
                    continue;
                }
                let fproj_low = fproj.to_ascii_lowercase();
                if (!matched_project_names.is_empty() && matched_project_names.contains(&fproj_low))
                    || (matched_project_names.is_empty()
                        && !fproj_low.is_empty()
                        && fproj_low.contains(&needle_lower))
                {
                    file_paths.insert(fp.replace('\\', "/").to_ascii_lowercase());
                }
            }
        }

        Self {
            file_paths,
            dir_prefixes,
            needle_lower,
        }
    }

    pub fn matches(&self, file_opt: Option<&str>) -> bool {
        let Some(raw) = file_opt else {
            return false;
        };
        let norm = raw
            .replace('\\', "/")
            .trim_start_matches("./")
            .to_ascii_lowercase();
        if norm.is_empty() {
            return false;
        }
        if !self.file_paths.is_empty() && self.file_paths.contains(&norm) {
            return true;
        }
        if self.dir_prefixes.iter().any(|pref| norm.starts_with(pref)) {
            return true;
        }
        if self.file_paths.is_empty() && self.dir_prefixes.is_empty() {
            return norm.contains(&self.needle_lower);
        }
        false
    }
}

/// Filter criteria for scoping gate violations without paginating them.
#[derive(Debug, Default, Clone)]
pub struct ViolationScopeFilter<'a> {
    pub project: Option<&'a ProjectViolationScope>,
    pub file: Option<&'a str>,
    pub symbol: Option<&'a str>,
    pub target: Option<&'a str>,
}

impl ViolationScopeFilter<'_> {
    pub fn is_empty(&self) -> bool {
        self.project.is_none()
            && self.file.is_none()
            && self.symbol.is_none()
            && self.target.is_none()
    }

    pub fn matches(&self, v: &GateViolation) -> bool {
        if let Some(ps) = self.project
            && !ps.matches(v.file.as_deref())
        {
            return false;
        }
        if let Some(ff) = self.file {
            let ff_low = ff.to_ascii_lowercase();
            let file_hit = v
                .file
                .as_deref()
                .unwrap_or("")
                .to_ascii_lowercase()
                .contains(&ff_low);
            let loc_hit = v.location().to_ascii_lowercase().contains(&ff_low);
            if !file_hit && !loc_hit {
                return false;
            }
        }
        if let Some(sf) = self.symbol
            && !v
                .symbol
                .as_deref()
                .unwrap_or("")
                .to_ascii_lowercase()
                .contains(&sf.to_ascii_lowercase())
        {
            return false;
        }
        if let Some(tf) = self.target
            && !v
                .target
                .as_deref()
                .unwrap_or("")
                .to_ascii_lowercase()
                .contains(&tf.to_ascii_lowercase())
        {
            return false;
        }
        true
    }
}

/// Filters a single [`GateCheckResult`] by `filter` and recomputes its [`GateCheckStatus`].
pub fn filter_gate_result(res: &mut GateCheckResult, filter: &ViolationScopeFilter<'_>) {
    if filter.is_empty() {
        return;
    }
    res.violations.retain(|v| filter.matches(v));
    res.new_violations.retain(|v| filter.matches(v));
    res.tolerated_violations.retain(|v| filter.matches(v));
    if res.status != GateCheckStatus::Error {
        res.status = if !res.new_violations.is_empty() {
            RatchetService::resolve_violation_status(&res.gate, res.new_violations.len())
        } else if !res.tolerated_violations.is_empty() {
            GateCheckStatus::PassedTolerated
        } else {
            GateCheckStatus::Passed
        };
    }
}

/// Filters every gate result in a [`GateCheckReport`] and recalculates all aggregate counters.
pub fn filter_gate_report(
    report: GateCheckReport,
    filter: &ViolationScopeFilter<'_>,
) -> GateCheckReport {
    if filter.is_empty() {
        return report;
    }
    let total_dur = Duration::from_millis(report.total_duration_ms);
    let mut results = report.results;
    for res in &mut results {
        filter_gate_result(res, filter);
    }
    GateCheckReport::from_results(results, total_dur)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::{
        GateCategory, GateRatchetSettings, GateSeverity, InvariantDimension, InvariantScope,
        SemanticGate,
    };

    fn sample_gate() -> SemanticGate {
        SemanticGate {
            id: "SIG-TEST-001".to_owned(),
            category: GateCategory::Architectural,
            platform: "agnostic".to_owned(),
            scope: InvariantScope::Method,
            dimension: InvariantDimension::Rules,
            name: "Test Gate".to_owned(),
            severity: GateSeverity::Error,
            description: None,
            remediation: None,
            message: None,
            target: None,
            thresholds: None,
            query: "MATCH (n) RETURN n".to_owned(),
            ratchet: GateRatchetSettings::default(),
            parameters: BTreeMap::new(),
            source: "Test".to_owned(),
        }
    }

    fn violation(file: &str, sym: &str, fp: &str) -> GateViolation {
        GateViolation {
            gate_id: "SIG-TEST-001".to_owned(),
            file: Some(file.to_owned()),
            line: 10,
            column: 1,
            symbol: Some(sym.to_owned()),
            target: None,
            message: Some("msg".to_owned()),
            node_id: None,
            target_node_id: None,
            fingerprint: fp.to_owned(),
        }
    }

    #[test]
    fn filter_gate_report_recomputes_status_and_counts() {
        let v_a = violation("proj-a/src/a.ts", "fnA", "fp1");
        let v_b = violation("proj-b/src/b.ts", "fnB", "fp2");
        let res = GateCheckResult {
            gate: sample_gate(),
            status: GateCheckStatus::FailedNew,
            violations: vec![v_a.clone(), v_b.clone()],
            new_violations: vec![v_a, v_b],
            tolerated_violations: Vec::new(),
            baseline_count: 0,
            duration_ms: 4,
            error_message: None,
        };
        let raw = GateCheckReport::from_results(vec![res], Duration::from_millis(4));

        // Scope excluding both violations must pass cleanly.
        let none_filter = ViolationScopeFilter {
            file: Some("proj-c/"),
            ..Default::default()
        };
        let scoped_empty = filter_gate_report(raw.clone(), &none_filter);
        assert!(scoped_empty.is_success);
        assert_eq!(scoped_empty.failed_count, 0);
        assert_eq!(scoped_empty.new_violations_count, 0);
        assert_eq!(scoped_empty.results[0].status, GateCheckStatus::Passed);

        // Scope matching proj-a must retain only proj-a and stay FailedNew.
        let a_filter = ViolationScopeFilter {
            file: Some("proj-a/"),
            ..Default::default()
        };
        let scoped_a = filter_gate_report(raw, &a_filter);
        assert!(!scoped_a.is_success);
        assert_eq!(scoped_a.failed_count, 1);
        assert_eq!(scoped_a.new_violations_count, 1);
        assert_eq!(scoped_a.results[0].status, GateCheckStatus::FailedNew);
    }
}
