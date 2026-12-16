use std::borrow::Cow;
use std::collections::BTreeMap;
use std::fmt;
use std::time::Duration;

use serde::{Deserialize, Serialize};

/// High-level categorization of a semantic gate:
/// Architectural (language- and runtime-agnostic structural invariants) vs
/// Platform (framework-, runtime-, or language-specific invariants).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub enum GateCategory {
    #[default]
    Architectural,
    Platform,
}

impl GateCategory {
    #[inline]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Architectural => "Architectural",
            Self::Platform => "Platform",
        }
    }

    pub fn from_lenient(s: &str) -> Self {
        let trimmed = s.trim();
        if trimmed.eq_ignore_ascii_case("platform")
            || trimmed.eq_ignore_ascii_case("rules")
            || trimmed.eq_ignore_ascii_case("framework")
            || trimmed.eq_ignore_ascii_case("runtime")
            || trimmed.eq_ignore_ascii_case("language")
        {
            Self::Platform
        } else {
            Self::Architectural
        }
    }
}

impl fmt::Display for GateCategory {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Granularity level (scope) of the architectural invariant according to the
/// Fractal Orthogonal Invariant Matrix (FOIM).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub enum InvariantScope {
    Method,
    Class,
    #[default]
    Module,
    Service,
    System,
}

impl InvariantScope {
    #[inline]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Method => "Method",
            Self::Class => "Class",
            Self::Module => "Module",
            Self::Service => "Service",
            Self::System => "System",
        }
    }

    #[inline]
    pub fn code_char(self) -> char {
        match self {
            Self::Method => 'M',
            Self::Class => 'C',
            Self::Module => 'M',
            Self::Service => 'S',
            Self::System => 'S',
        }
    }

    pub fn from_lenient(s: &str) -> Self {
        let t = s.trim();
        for &(alias, scope) in SYSTEM_MODULE_SCOPE_ALIASES.iter().chain(CLASS_METHOD_SCOPE_ALIASES) {
            if t.eq_ignore_ascii_case(alias) {
                return scope;
            }
        }
        Self::Module
    }
}

const SYSTEM_MODULE_SCOPE_ALIASES: &[(&str, InvariantScope)] = &[
    ("platform", InvariantScope::System),
    ("workspace", InvariantScope::System),
    ("system", InvariantScope::System),
    ("service", InvariantScope::Service),
    ("module", InvariantScope::Module),
    ("project", InvariantScope::Module),
];

const CLASS_METHOD_SCOPE_ALIASES: &[(&str, InvariantScope)] = &[
    ("class", InvariantScope::Class),
    ("type", InvariantScope::Class),
    ("file", InvariantScope::Class),
    ("method", InvariantScope::Method),
    ("function", InvariantScope::Method),
    ("member", InvariantScope::Method),
];

impl fmt::Display for InvariantScope {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Orthogonal invariant dimension according to the Fractal Orthogonal Invariant Matrix (FOIM).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub enum InvariantDimension {
    Contract,
    Rules,
    Resources,
    #[default]
    Boundaries,
}

impl InvariantDimension {
    #[inline]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Contract => "Contract",
            Self::Rules => "Rules",
            Self::Resources => "Resources",
            Self::Boundaries => "Boundaries",
        }
    }

    #[inline]
    pub fn code_char(self) -> char {
        match self {
            Self::Contract => 'C',
            Self::Rules => 'R',
            Self::Resources => 'R',
            Self::Boundaries => 'B',
        }
    }

    pub fn from_lenient(s: &str) -> Self {
        let t = s.trim();
        if t.eq_ignore_ascii_case("contract") || t.eq_ignore_ascii_case("contracts") {
            Self::Contract
        } else if t.eq_ignore_ascii_case("rules")
            || t.eq_ignore_ascii_case("rule")
            || t.eq_ignore_ascii_case("implementation")
        {
            Self::Rules
        } else if t.eq_ignore_ascii_case("resources") || t.eq_ignore_ascii_case("resource") {
            Self::Resources
        } else {
            Self::Boundaries
        }
    }
}

impl fmt::Display for InvariantDimension {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Severity level of a Semantic Invariant Gate.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub enum GateSeverity {
    Info,
    Warning,
    #[default]
    Error,
}

impl GateSeverity {
    #[inline]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Info => "Info",
            Self::Warning => "Warning",
            Self::Error => "Error",
        }
    }

    pub fn from_lenient(s: &str) -> Self {
        let t = s.trim();
        if t.eq_ignore_ascii_case("warning") || t.eq_ignore_ascii_case("warn") {
            Self::Warning
        } else if t.eq_ignore_ascii_case("info") || t.eq_ignore_ascii_case("information") {
            Self::Info
        } else {
            Self::Error
        }
    }
}

impl fmt::Display for GateSeverity {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Configuration for monotonic technical debt ratchet.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GateRatchetSettings {
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub baseline: Option<String>,
}

impl Default for GateRatchetSettings {
    fn default() -> Self {
        Self {
            enabled: true,
            baseline: None,
        }
    }
}

#[inline]
fn default_true() -> bool {
    true
}

/// Threshold configuration for warning and error classification.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct GateThresholdSettings {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub warning: Option<i32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<i32>,
}

/// Represents a Semantic Invariant Gate (SIG) specification.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SemanticGate {
    pub id: String,
    pub category: GateCategory,
    pub platform: String,
    pub scope: InvariantScope,
    pub dimension: InvariantDimension,
    pub name: String,
    pub severity: GateSeverity,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub remediation: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thresholds: Option<GateThresholdSettings>,
    pub query: String,
    #[serde(default)]
    pub ratchet: GateRatchetSettings,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub parameters: BTreeMap<String, String>,
    #[serde(default = "default_source")]
    pub source: String,
}

fn default_source() -> String {
    "BuiltIn".to_owned()
}

impl SemanticGate {
    /// FOIM coordinate representation, e.g. `[M, B]`.
    pub fn coordinate_code(&self) -> String {
        let mut s = String::with_capacity(6);
        s.push('[');
        s.push(self.scope.code_char());
        s.push_str(", ");
        s.push(self.dimension.code_char());
        s.push(']');
        s
    }
}

/// An individual violation produced by a Semantic Invariant Gate.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GateViolation {
    pub gate_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file: Option<String>,
    #[serde(default)]
    pub line: i32,
    #[serde(default)]
    pub column: i32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub symbol: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub node_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target_node_id: Option<String>,
    pub fingerprint: String,
}

impl GateViolation {
    /// Two-dimensional source location (`file:line:col` or `file:line` or `file`).
    pub fn location(&self) -> String {
        let clean = Self::clean_file_path(self.file.as_deref());
        if clean.is_empty() || clean == "-" {
            return "-".to_owned();
        }
        if self.line > 0 {
            let mut out = String::with_capacity(clean.len() + 16);
            out.push_str(&clean);
            out.push(':');
            push_i32(&mut out, self.line);
            if self.column > 0 {
                out.push(':');
                push_i32(&mut out, self.column);
            }
            out
        } else {
            clean.into_owned()
        }
    }

    /// Strips internal URN prefixes (`ws:sym:`, `ws:file:`, etc.) and AST qualifiers (`:Function:`, `:Type:`, etc.)
    /// to yield a clean relative file path.
    pub fn clean_file_path(raw: Option<&str>) -> Cow<'_, str> {
        let Some(raw) = raw else {
            return Cow::Borrowed("-");
        };
        let mut s = raw.trim();
        if s.is_empty() {
            return Cow::Borrowed("-");
        }

        if let Some(urn) = ce_ontology::Urn::try_parse(s)
            && let Some(fp) = urn.declaring_file_path()
        {
            return Cow::Owned(fp);
        }

        if let Some(colon_idx) = s.find(':')
            && colon_idx > 0
        {
            let rest = &s[colon_idx..];
            if starts_with_ast_qualifier(rest) {
                s = &s[..colon_idx];
            }
        }

        if s.contains('\\') {
            Cow::Owned(s.replace('\\', "/"))
        } else {
            Cow::Borrowed(s)
        }
    }
}

fn starts_with_ast_qualifier(rest: &str) -> bool {
    let Some(after_first) = rest.strip_prefix(':') else {
        return false;
    };
    let Some(end) = after_first.find(':') else {
        return false;
    };
    let seg = &after_first[..end];
    if ce_ontology::NodeKind::from_label(seg).is_some() {
        return true;
    }
    let low = serde_json::Value::String(seg.to_ascii_lowercase());
    serde_json::from_value::<ce_ontology::TypeKind>(low.clone()).is_ok()
        || serde_json::from_value::<ce_ontology::FunctionKind>(low.clone()).is_ok()
        || serde_json::from_value::<ce_ontology::MemberKind>(low).is_ok()
}

fn push_i32(buf: &mut String, val: i32) {
    use std::fmt::Write;
    let _ = write!(buf, "{val}");
}

/// Baseline entry representing an acknowledged legacy violation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GateBaselineEntry {
    pub fingerprint: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file: Option<String>,
    #[serde(default)]
    pub line: i32,
    #[serde(default)]
    pub column: i32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub symbol: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub acknowledged_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

/// Baseline snapshot storing tolerated legacy debt for a gate.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GateBaseline {
    pub gate_id: String,
    #[serde(default)]
    pub allowed_violations: usize,
    #[serde(default)]
    pub entries: Vec<GateBaselineEntry>,
}

/// Status of a Semantic Invariant Gate evaluation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum GateCheckStatus {
    /// Zero violations detected.
    Passed,
    /// Violations exist, but all are recognized within the tolerated baseline.
    PassedTolerated,
    /// New un-baselined violations detected.
    FailedNew,
    /// Gate failed execution due to query syntax or engine error.
    Error,
    /// New violations detected within configured warning threshold (non-blocking).
    Warning,
}

impl GateCheckStatus {
    #[inline]
    pub fn badge(self) -> &'static str {
        match self {
            Self::Passed | Self::PassedTolerated => "PASS",
            Self::Warning => "WARN",
            Self::FailedNew | Self::Error => "FAIL",
        }
    }

    #[inline]
    pub fn is_passed(self) -> bool {
        matches!(self, Self::Passed | Self::PassedTolerated)
    }

    #[inline]
    pub fn is_failed(self) -> bool {
        matches!(self, Self::FailedNew | Self::Error)
    }
}

/// Result of evaluating a single Semantic Invariant Gate.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GateCheckResult {
    pub gate: SemanticGate,
    pub status: GateCheckStatus,
    pub violations: Vec<GateViolation>,
    pub new_violations: Vec<GateViolation>,
    pub tolerated_violations: Vec<GateViolation>,
    pub baseline_count: usize,
    pub duration_ms: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error_message: Option<String>,
}

impl GateCheckResult {
    #[inline]
    pub fn can_ratchet_down(&self) -> bool {
        self.violations.len() < self.baseline_count
    }
}

/// Comprehensive summary of evaluating a suite of Semantic Invariant Gates.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GateCheckReport {
    pub results: Vec<GateCheckResult>,
    pub total_gates: usize,
    pub passed_count: usize,
    pub warning_count: usize,
    pub failed_count: usize,
    pub new_violations_count: usize,
    pub tolerated_violations_count: usize,
    pub ratchet_opportunities: usize,
    pub is_success: bool,
    pub total_duration_ms: u64,
}

impl GateCheckReport {
    pub fn from_results(results: Vec<GateCheckResult>, total_duration: Duration) -> Self {
        let total_gates = results.len();
        let mut passed_count = 0usize;
        let mut warning_count = 0usize;
        let mut failed_count = 0usize;
        let mut new_violations_count = 0usize;
        let mut tolerated_violations_count = 0usize;
        let mut ratchet_opportunities = 0usize;

        for r in &results {
            match r.status {
                GateCheckStatus::Passed | GateCheckStatus::PassedTolerated => passed_count += 1,
                GateCheckStatus::Warning => warning_count += 1,
                GateCheckStatus::FailedNew | GateCheckStatus::Error => failed_count += 1,
            }
            new_violations_count += r.new_violations.len();
            tolerated_violations_count += r.tolerated_violations.len();
            if r.can_ratchet_down() {
                ratchet_opportunities += 1;
            }
        }

        Self {
            results,
            total_gates,
            passed_count,
            warning_count,
            failed_count,
            new_violations_count,
            tolerated_violations_count,
            ratchet_opportunities,
            is_success: failed_count == 0,
            total_duration_ms: total_duration.as_millis() as u64,
        }
    }
}
