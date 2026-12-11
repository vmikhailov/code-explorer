//! Allocation-conscious string, path, and classification helpers for `ce-analysis`.

use std::borrow::Cow;

/// Check whether `haystack` contains ASCII `needle` (assumed lowercase) case-insensitively
/// without allocating a lowercased copy.
#[inline]
pub fn contains_ascii_ignore_case(haystack: &str, needle_lower: &str) -> bool {
    let h = haystack.as_bytes();
    let n = needle_lower.as_bytes();
    if n.is_empty() {
        return true;
    }
    if n.len() > h.len() {
        return false;
    }
    h.windows(n.len()).any(|w| {
        w.iter()
            .zip(n.iter())
            .all(|(&a, &b)| a.to_ascii_lowercase() == b)
    })
}

/// Check whether `haystack` ends with ASCII `suffix` (assumed lowercase) case-insensitively.
#[inline]
pub fn ends_with_ascii_ignore_case(haystack: &str, suffix_lower: &str) -> bool {
    let h = haystack.as_bytes();
    let s = suffix_lower.as_bytes();
    if s.len() > h.len() {
        return false;
    }
    h[h.len() - s.len()..]
        .iter()
        .zip(s.iter())
        .all(|(&a, &b)| a.to_ascii_lowercase() == b)
}

/// Check whether `haystack` starts with ASCII `prefix` (assumed lowercase) case-insensitively.
#[inline]
pub fn starts_with_ascii_ignore_case(haystack: &str, prefix_lower: &str) -> bool {
    let h = haystack.as_bytes();
    let p = prefix_lower.as_bytes();
    if p.len() > h.len() {
        return false;
    }
    h[..p.len()]
        .iter()
        .zip(p.iter())
        .all(|(&a, &b)| a.to_ascii_lowercase() == b)
}

const LAYER_TESTS: &[&str] = &["test", "mock", "spec"];
const LAYER_UI: &[&str] = &["ui", "web", "api", "client", "frontend", "cli"];
const LAYER_CORE: &[&str] = &["core", "domain", "common", "shared", "model", "entity"];
const LAYER_SERVICES: &[&str] = &["service", "server", "backend", "worker", "job", "consumer"];
const LAYER_INFRA: &[&str] = &[
    "infra",
    "data",
    "db",
    "database",
    "persistence",
    "sql",
    "repository",
];

fn matches_any_layer_kw(name: &str, path: &str, kws: &[&str]) -> bool {
    kws.iter()
        .any(|&kw| contains_ascii_ignore_case(name, kw) || contains_ascii_ignore_case(path, kw))
}

/// Classify a project into a high-level architectural layer using zero heap allocations.
pub fn classify_project_layer(name: &str, path: &str) -> &'static str {
    use ce_ontology::ProjectLayer;
    let layer = if matches_any_layer_kw(name, path, LAYER_TESTS) {
        ProjectLayer::Tests
    } else if matches_any_layer_kw(name, path, LAYER_UI) {
        ProjectLayer::UiPresentation
    } else if matches_any_layer_kw(name, path, LAYER_CORE) {
        ProjectLayer::CoreDomain
    } else if matches_any_layer_kw(name, path, LAYER_SERVICES) {
        ProjectLayer::ServicesBackend
    } else if matches_any_layer_kw(name, path, LAYER_INFRA) {
        ProjectLayer::InfrastructureData
    } else {
        ProjectLayer::Other
    };
    layer.label()
}

const DEV_TEST_PACKAGES: &[&str] = &[
    "build",
    "test",
    "src",
    "jest",
    "vitest",
    "ts-jest",
    "supertest",
    "msw",
    "testcontainers",
];

const DEV_TOOL_PACKAGES: &[&str] = &[
    "ts-node",
    "typescript",
    "esbuild",
    "prettier",
    "eslint",
    "rimraf",
];

/// Determine whether a dependency edge belongs to the `build`/`dev`/`test` scope.
pub fn is_build_dependency(dep_name: &str, dep_kind: &str, scope: &str) -> bool {
    if scope.eq_ignore_ascii_case("dev")
        || scope.eq_ignore_ascii_case("build")
        || scope.eq_ignore_ascii_case("test")
        || starts_with_ascii_ignore_case(dep_name, "@types/")
    {
        return true;
    }
    if !dep_kind.eq_ignore_ascii_case("Project") {
        return DEV_TEST_PACKAGES
            .iter()
            .chain(DEV_TOOL_PACKAGES.iter())
            .any(|&pkg| dep_name.eq_ignore_ascii_case(pkg));
    }
    false
}

/// Normalize backslashes to forward slashes with a zero-alloc fast path.
pub fn normalize_slashes(path: &str) -> Cow<'_, str> {
    if path.contains('\\') {
        Cow::Owned(path.replace('\\', "/"))
    } else {
        Cow::Borrowed(path)
    }
}

/// Escape backslashes and single quotes for Cypher string literals with a zero-alloc fast path.
///
/// The `cypher-sql` lexer uses backslash escapes (`\\`, `\'`), not SQL quote doubling (`''`).
pub fn escape_cypher_literal(s: &str) -> Cow<'_, str> {
    if s.contains('\\') || s.contains('\'') || s.contains('\0') {
        let mut out = String::with_capacity(s.len() + 4);
        for ch in s.chars() {
            match ch {
                '\\' => out.push_str("\\\\"),
                '\'' => out.push_str("\\'"),
                '\0' => {}
                _ => out.push(ch),
            }
        }
        Cow::Owned(out)
    } else {
        Cow::Borrowed(s)
    }
}

/// Build a comma-separated Cypher `'id1', 'id2'` list literal into a pre-allocated `String`.
pub fn build_cypher_in_list<'a>(ids: impl IntoIterator<Item = &'a str>) -> String {
    let mut out = String::with_capacity(128);
    for (idx, id) in ids.into_iter().enumerate() {
        if idx > 0 {
            out.push_str(", ");
        }
        out.push('\'');
        let escaped = escape_cypher_literal(id);
        out.push_str(&escaped);
        out.push('\'');
    }
    out
}

const GENERIC_TEST_SEGMENTS: &[&str] = &["/tests/", "/test/", "/__tests__/", "/spec/"];

/// Check whether a file path or project name belongs to a test suite.
/// Language-specific filename heuristics live on `LanguageParser::is_test_file` and persist `is_test`.
pub fn is_test_location(file_path: &str, project_name: &str) -> bool {
    if contains_ascii_ignore_case(project_name, ".test")
        || contains_ascii_ignore_case(project_name, "tests")
    {
        return true;
    }
    let norm = normalize_slashes(file_path);
    let lower = norm.to_ascii_lowercase();
    GENERIC_TEST_SEGMENTS.iter().any(|seg| lower.contains(seg))
        || lower.starts_with("tests/")
        || lower.starts_with("test/")
}

const SETUP_LIFECYCLE_HOOKS: &[&str] = &[
    "setup",
    "onetimesetup",
    "beforeeach",
    "beforeall",
    "testinitialize",
    "classinitialize",
    "init",
    "runcliasync",
];

const TEARDOWN_LIFECYCLE_HOOKS: &[&str] = &[
    "teardown",
    "onetimeteardown",
    "aftereach",
    "afterall",
    "testcleanup",
    "classcleanup",
    "dispose",
];

/// Check if a function name is a test lifecycle hook or helper rather than a test case.
pub fn is_lifecycle_or_helper_name(name: &str) -> bool {
    let t = name.trim();
    t.is_empty()
        || SETUP_LIFECYCLE_HOOKS
            .iter()
            .chain(TEARDOWN_LIFECYCLE_HOOKS.iter())
            .any(|&h| t.eq_ignore_ascii_case(h))
}

const RUNNER_FW_HINTS: &[(&str, ce_ontology::TestRunnerKind)] = &[
    ("xunit", ce_ontology::TestRunnerKind::Dotnet),
    ("nunit", ce_ontology::TestRunnerKind::Dotnet),
    ("mstest", ce_ontology::TestRunnerKind::Dotnet),
    ("dotnet", ce_ontology::TestRunnerKind::Dotnet),
    ("cargo", ce_ontology::TestRunnerKind::CargoTest),
    ("vitest", ce_ontology::TestRunnerKind::Jest),
    ("mocha", ce_ontology::TestRunnerKind::Jest),
    ("unittest", ce_ontology::TestRunnerKind::Pytest),
    ("testng", ce_ontology::TestRunnerKind::Junit),
];

/// Resolve a test runner from an explicit framework/language label or a file path extension.
pub fn resolve_test_runner(hint: &str) -> ce_ontology::TestRunnerKind {
    use ce_ontology::TestRunnerKind;
    let exact = TestRunnerKind::from_label(hint);
    if exact != TestRunnerKind::Generic {
        return exact;
    }
    for &(kw, kind) in RUNNER_FW_HINTS {
        if contains_ascii_ignore_case(hint, kw) {
            return kind;
        }
    }
    TestRunnerKind::Generic
}

/// Detect the test framework from a file path extension.
pub fn detect_test_framework(file_path: &str) -> &'static str {
    let ext = file_path.rsplit('.').next().unwrap_or("");
    resolve_test_runner(ext).as_str()
}

/// Extract the enclosing class name from a qualified symbol string (e.g. `ws:...:Foo.Bar` -> `Foo`).
pub fn extract_class_name_from_symbol(symbol: &str) -> Option<String> {
    let trimmed = symbol.trim();
    if trimmed.is_empty() {
        return None;
    }
    let raw = if trimmed.starts_with("ws:") {
        trimmed.rsplit(':').next().unwrap_or(trimmed)
    } else {
        trimmed
    };
    let mut parts = raw.rsplit('.');
    let _method = parts.next()?;
    let candidate = parts.next()?;
    if candidate.is_empty() {
        return None;
    }
    if candidate.contains('/') || candidate.contains('\\') {
        let norm = normalize_slashes(candidate);
        let file = norm.rsplit('/').next().unwrap_or(norm.as_ref());
        let stem = file.split('.').next().unwrap_or(file);
        if stem.is_empty() {
            None
        } else {
            Some(stem.to_string())
        }
    } else {
        Some(candidate.to_string())
    }
}

/// Format a `file_path:line` location string without `format!`.
pub fn format_location(file_path: &str, line: i64) -> String {
    if file_path.is_empty() {
        return String::new();
    }
    let norm = normalize_slashes(file_path);
    if line > 0 {
        let mut s = String::with_capacity(norm.len() + 12);
        s.push_str(&norm);
        s.push(':');
        // Push integer digits without format!
        let mut buf = [0u8; 20];
        let mut n = line as u64;
        let mut i = buf.len();
        while n > 0 {
            i -= 1;
            buf[i] = b'0' + (n % 10) as u8;
            n /= 10;
        }
        if let Ok(digits) = std::str::from_utf8(&buf[i..]) {
            s.push_str(digits);
        }
        s
    } else {
        norm.into_owned()
    }
}

/// Classify refactoring blast-radius risk level from total dependent count.
pub fn classify_risk_level(total_dependents: usize, impacted_projects: usize) -> &'static str {
    if total_dependents >= 25 || impacted_projects >= 4 {
        "HIGH"
    } else if total_dependents >= 6 || impacted_projects >= 2 {
        "MEDIUM"
    } else if total_dependents > 0 {
        "LOW"
    } else {
        "NONE"
    }
}

/// Normalize a path for suffix/equality comparison (slashes -> `/`, strip leading `/`).
pub fn normalize_for_match(path: &str) -> String {
    let norm = normalize_slashes(path);
    norm.trim_start_matches('/').to_string()
}

/// Check if a node's file path matches a requested changed file path (exact or trailing path segment).
pub fn path_matches_changed(node_path: &str, changed_path: &str) -> bool {
    let np = normalize_for_match(node_path);
    let cp = normalize_for_match(changed_path);
    if np.is_empty() || cp.is_empty() {
        return false;
    }
    if np.eq_ignore_ascii_case(&cp) {
        return true;
    }
    if np.len() > cp.len()
        && np.as_bytes()[np.len() - cp.len() - 1] == b'/'
        && np[np.len() - cp.len()..].eq_ignore_ascii_case(&cp)
    {
        return true;
    }
    if cp.len() > np.len()
        && cp.as_bytes()[cp.len() - np.len() - 1] == b'/'
        && cp[cp.len() - np.len()..].eq_ignore_ascii_case(&np)
    {
        return true;
    }
    false
}
