//! Cross-language AST helpers shared across all Tier-1 and Tier-2 parsers:
//! - Test file path detection (`is_test_file_path`)
//! - `CallLiteral` role classification (`classify_call_literal_role`)
//! - Strict SQL table/operation extraction (`extract_sql_table_ops`)
//! - HTTP route normalization (`normalize_http_route`)
//! - Unified builders for `Scope`, `Parameter`, `CallLiteral`, `CallArgument`, `ExternalService`, `Query`, `Table`.

use ce_ontology::{CallLiteralRole, NodeKind, RelationshipKind};
use serde_json::json;

use crate::ids;
use crate::ir::{ExtractedEdge, ExtractedNode, ParsedFile};

const GENERIC_TEST_DIRS: &[&str] = &[
    "test",
    "tests",
    "testing",
    "e2e",
    "fixtures",
    "fixture",
    "benchmark",
    "benchmarks",
];

const GENERIC_TEST_DIR_SUFFIXES: &[&str] = &[
    ".tests",
    ".test",
    ".unittests",
    ".integrationtests",
];

/// Returns `true` when `rel_path` sits inside a language-agnostic test directory segment.
pub fn is_generic_test_dir(rel_path: &str) -> bool {
    let lower = rel_path.replace('\\', "/").to_ascii_lowercase();
    for seg in lower.split('/') {
        if GENERIC_TEST_DIRS.contains(&seg)
            || GENERIC_TEST_DIR_SUFFIXES.iter().any(|s| seg.ends_with(s))
        {
            return true;
        }
    }
    false
}

/// Language-agnostic test-path check (delegates to `is_generic_test_dir`).
/// Language-specific filename conventions live on each `LanguageParser::is_test_file`.
#[inline]
pub fn is_test_file_path(rel_path: &str) -> bool {
    is_generic_test_dir(rel_path)
}

const LOGGING_SHORT_CALLEES: &[&str] = &[
    "log", "info", "warn", "error", "debug", "trace", "fatal", "verbose", "print",
];
const ROUTING_SHORT_CALLEES: &[&str] = &[
    "get", "post", "put", "delete", "patch", "head", "options", "route",
];
const FORMATTING_SHORT_CALLEES: &[&str] = &["format", "join", "split", "replace", "slice"];

/// Returns `true` if `haystack` contains `word` bounded by non-alphanumeric characters
/// (so `"login"`, `"catalog"`, `"dialog"` do NOT match `"log"`).
fn has_word_token(haystack: &str, word: &str) -> bool {
    let hb = haystack.as_bytes();
    let wb = word.as_bytes();
    if wb.is_empty() || wb.len() > hb.len() {
        return false;
    }
    let mut start = 0usize;
    while let Some(pos) = haystack[start..].find(word) {
        let abs = start + pos;
        let end = abs + wb.len();
        let left_ok = abs == 0 || !hb[abs - 1].is_ascii_alphanumeric();
        let right_ok = end == hb.len() || !hb[end].is_ascii_alphanumeric();
        if left_ok && right_ok {
            return true;
        }
        start = abs + 1;
    }
    false
}

const LOGGING_WORDS: &[&str] = &["log", "logger"];
const ASSERTION_WORDS: &[&str] = &["expect", "assert"];
const EXCEPTION_WORDS: &[&str] = &["error", "exception"];
const CONFIG_WORDS: &[&str] = &["config", "getenv", "env"];
const QUERY_BUILDER_WORDS: &[&str] = &["query", "select", "where", "execute", "prepare"];
const REFLECTION_WORDS: &[&str] = &["reflect", "metadata"];

/// Language-agnostic `CallLiteralRole` classifier.
/// Language/framework-specific callee rules belong on `LanguageParser::classify_call_literal_role`.
pub fn classify_call_literal_role_generic(
    callee: &str,
    value: &str,
    is_numeric: bool,
) -> CallLiteralRole {
    let lower_callee = callee.to_ascii_lowercase();
    let short_callee = lower_callee
        .rsplit(['.', ':', '/'])
        .next()
        .unwrap_or(&lower_callee);

    if LOGGING_WORDS.iter().any(|w| has_word_token(&lower_callee, w))
        || LOGGING_SHORT_CALLEES.contains(&short_callee)
    {
        return CallLiteralRole::Logging;
    }
    if ASSERTION_WORDS.iter().any(|w| has_word_token(&lower_callee, w)) || short_callee == "equal" {
        return CallLiteralRole::Assertion;
    }
    if EXCEPTION_WORDS.iter().any(|w| has_word_token(&lower_callee, w))
        || has_word_token(short_callee, "throw")
    {
        return CallLiteralRole::Exception;
    }
    if CONFIG_WORDS.iter().any(|w| has_word_token(&lower_callee, w)) {
        return CallLiteralRole::Config;
    }
    if ROUTING_SHORT_CALLEES.contains(&short_callee)
        && (value.starts_with('/') || value.starts_with("http"))
    {
        return CallLiteralRole::Routing;
    }
    if QUERY_BUILDER_WORDS
        .iter()
        .any(|w| has_word_token(&lower_callee, w))
    {
        return CallLiteralRole::QueryBuilder;
    }
    if FORMATTING_SHORT_CALLEES.contains(&short_callee) {
        return CallLiteralRole::Formatting;
    }
    if REFLECTION_WORDS
        .iter()
        .any(|w| has_word_token(&lower_callee, w))
    {
        return CallLiteralRole::Reflection;
    }
    if is_numeric {
        return CallLiteralRole::Numeric;
    }
    CallLiteralRole::Business
}

/// Backward-compatible string wrapper over `classify_call_literal_role_generic`.
#[inline]
pub fn classify_call_literal_role(callee: &str, value: &str, is_numeric: bool) -> &'static str {
    classify_call_literal_role_generic(callee, value, is_numeric).as_str()
}

/// Normalizes and joins an optional route prefix and path segment into a canonical HTTP route.
pub fn normalize_http_route(prefix: &str, route: &str) -> String {
    let p = prefix.trim().trim_matches('/');
    let r = route.trim().trim_matches('/');
    match (p.is_empty(), r.is_empty()) {
        (true, true) => "/".to_owned(),
        (true, false) => format!("/{r}"),
        (false, true) => format!("/{p}"),
        (false, false) => format!("/{p}/{r}"),
    }
}

/// Emits a standardized `Scope` node linked via `CONTAINS` (or `DECLARES` for top-level function scopes)
/// from `parent_id`.
#[allow(clippy::too_many_arguments)]
pub fn emit_scope_node(
    pf: &mut ParsedFile,
    rel_path: &str,
    parent_id: &str,
    scope_kind: ce_uast::ScopeKind,
    scope_name: &str,
    start_line: u32,
    end_line: u32,
    start_col: u32,
    is_empty: bool,
    has_comment: bool,
    statement_count: usize,
    depth: u32,
    loop_depth: u32,
    is_test: bool,
    exception_type: Option<&str>,
) -> String {
    emit_scope_node_with_edge(
        pf,
        rel_path,
        parent_id,
        RelationshipKind::Contains,
        scope_kind,
        scope_name,
        start_line,
        end_line,
        start_col,
        is_empty,
        has_comment,
        statement_count,
        depth,
        loop_depth,
        is_test,
        exception_type,
    )
}

const PROP_KIND: &str = "kind";
const PROP_SCOPE_KIND: &str = "scope_kind";
const PROP_LINE: &str = "line";
const PROP_COLUMN: &str = "column";
const PROP_START_LINE: &str = "start_line";
const PROP_IS_TEST: &str = "is_test";
const PROP_VALUE: &str = "value";
const PROP_CALLEE: &str = "callee";
const PROP_ARG_INDEX: &str = "arg_index";
const PROP_ROLE: &str = "role";
const PROP_LITERAL_KIND: &str = "literal_kind";
const PROP_IS_DECORATOR: &str = "is_decorator";
const PROP_AWAIT_COUNT: &str = "await_count";
const PROP_LOOP_AWAIT_COUNT: &str = "loop_await_count";

#[allow(clippy::too_many_arguments)]
fn emit_scope_node_with_edge(
    pf: &mut ParsedFile,
    rel_path: &str,
    parent_id: &str,
    edge_kind: RelationshipKind,
    scope_kind: ce_uast::ScopeKind,
    display_name: &str,
    start_line: u32,
    end_line: u32,
    start_col: u32,
    is_empty: bool,
    has_comment: bool,
    statement_count: usize,
    depth: u32,
    loop_depth: u32,
    is_test: bool,
    exception_type: Option<&str>,
) -> String {
    let kind_str = scope_kind.as_str();
    let sid = ids::scope_id(rel_path, kind_str, start_line, start_col);
    let scope_name = if scope_kind == ce_uast::ScopeKind::Catch {
        exception_type
            .filter(|s| !s.is_empty())
            .unwrap_or(display_name)
    } else {
        display_name
    };
    let mut node = ExtractedNode::new(&sid, NodeKind::Scope, scope_name)
        .with_path(rel_path)
        .with_file_path(rel_path)
        .with_line_range(start_line, end_line)
        .with_prop(PROP_KIND, json!(kind_str))
        .with_prop(PROP_SCOPE_KIND, json!(kind_str))
        .with_prop(PROP_LINE, json!(start_line))
        .with_prop(PROP_COLUMN, json!(start_col))
        .with_prop("is_empty", json!(is_empty))
        .with_prop("has_comment", json!(has_comment))
        .with_prop("statement_count", json!(statement_count))
        .with_prop("depth", json!(depth))
        .with_prop("loop_depth", json!(loop_depth))
        .with_prop(PROP_IS_TEST, json!(is_test));
    if let Some(ex) = exception_type {
        node = node
            .with_prop("exception_type", json!(ex))
            .with_prop("target_type", json!(ex));
    }
    pf.add_node(node);
    pf.add_edge(ExtractedEdge::new(parent_id, &sid, edge_kind));
    sid
}

/// Materializes all language-agnostic UAST [`ce_uast::enricher::ExtractedScope`] items into `pf`,
/// preserving the C# `Function -[:DECLARES]-> Scope` and `Scope -[:CONTAINS]-> Scope` hierarchy.
pub fn emit_uast_scopes(
    pf: &mut ParsedFile,
    rel_path: &str,
    fn_id: &str,
    scopes: &[ce_uast::enricher::ExtractedScope],
    is_test: bool,
    seen_scope_ids: &mut rustc_hash::FxHashSet<String>,
) {
    if is_test {
        return;
    }
    let mut parent_stack: Vec<(u32, String)> = Vec::new();
    for sc in scopes {
        let sid = ids::scope_id(rel_path, sc.scope_kind.as_str(), sc.start_line, sc.start_col);
        if !seen_scope_ids.insert(sid.clone()) {
            continue;
        }
        while let Some((d, _)) = parent_stack.last() {
            if *d >= sc.depth {
                parent_stack.pop();
            } else {
                break;
            }
        }
        let (parent_id, edge_kind) = match parent_stack.last() {
            Some((_, enclosing_sid)) => (enclosing_sid.as_str(), RelationshipKind::Contains),
            None => (fn_id, RelationshipKind::Declares),
        };
        let emitted_id = emit_scope_node_with_edge(
            pf,
            rel_path,
            parent_id,
            edge_kind,
            sc.scope_kind,
            sc.scope_name,
            sc.start_line,
            sc.end_line,
            sc.start_col,
            sc.is_empty,
            sc.has_comment,
            sc.statement_count as usize,
            sc.depth,
            sc.loop_depth,
            is_test,
            sc.exception_type.as_deref(),
        );
        if sc.await_count > 0
            && let Some(sn) = pf.nodes.last_mut()
            && sn.id == emitted_id
        {
            sn.properties.push((PROP_AWAIT_COUNT.to_owned(), json!(sc.await_count)));
        }
        parent_stack.push((sc.depth, emitted_id));
    }
    let total_loop_awaits: u32 = scopes
        .iter()
        .filter(|s| s.scope_kind == ce_uast::ScopeKind::Loop && s.loop_depth == 1)
        .map(|s| s.await_count)
        .sum();
    if total_loop_awaits > 0
        && let Some(fn_node) = pf.nodes.iter_mut().rfind(|n| n.id == fn_id)
    {
        fn_node
            .properties
            .push((PROP_LOOP_AWAIT_COUNT.to_owned(), json!(total_loop_awaits)));
    }
}

/// Emits a standardized `Parameter` node linked via `CONTAINS` + `HAS_PARAMETER` from `fn_id`.
#[allow(clippy::too_many_arguments)]
pub fn emit_parameter_node(
    pf: &mut ParsedFile,
    rel_path: &str,
    fn_id: &str,
    fn_name: &str,
    index: usize,
    name: &str,
    data_type: Option<&str>,
    line: u32,
    is_test: bool,
) -> String {
    let pid = ids::param_id(fn_id, index, name);
    let mut node = ExtractedNode::new(&pid, NodeKind::Parameter, name)
        .with_path(rel_path)
        .with_file_path(rel_path)
        .with_prop("function_symbol", json!(fn_name))
        .with_prop("index", json!(index))
        .with_prop("line", json!(line))
        .with_prop("start_line", json!(line))
        .with_prop("is_test", json!(is_test));
    if let Some(dt) = data_type {
        node = node.with_prop("data_type", json!(dt));
    }
    pf.add_node(node);
    pf.add_edge(ExtractedEdge::new(fn_id, &pid, RelationshipKind::Contains));
    pf.add_edge(ExtractedEdge::new(
        fn_id,
        &pid,
        RelationshipKind::HasParameter,
    ));
    pid
}

/// Emits a standardized `CallLiteral` node linked via `PASSES_LITERAL` from `enclosing_fn_id`.
#[allow(clippy::too_many_arguments)]
pub fn emit_call_literal_node(
    pf: &mut ParsedFile,
    rel_path: &str,
    enclosing_fn_id: &str,
    callee: &str,
    value: &str,
    is_numeric: bool,
    arg_index: usize,
    line: u32,
    col: u32,
    is_decorator: bool,
    is_test: bool,
) -> String {
    if is_test || value.trim().is_empty() {
        return String::new();
    }
    let lid = format!(
        "ws:lit:{}:{}:{}",
        ids::normalize_path(rel_path),
        line,
        col
    );
    let role = classify_call_literal_role(callee, value, is_numeric);
    let literal_kind = if is_numeric { "number" } else { "string" };
    let display_name: std::borrow::Cow<'_, str> = if value.chars().count() > 80 {
        let prefix: String = value.chars().take(77).collect();
        std::borrow::Cow::Owned(format!("{prefix}..."))
    } else {
        std::borrow::Cow::Borrowed(value)
    };
    let node = ExtractedNode::new(&lid, NodeKind::CallLiteral, display_name.as_ref())
        .with_path(rel_path)
        .with_file_path(rel_path)
        .with_prop(PROP_VALUE, json!(value))
        .with_prop(PROP_CALLEE, json!(callee))
        .with_prop(PROP_ARG_INDEX, json!(arg_index))
        .with_prop(PROP_LINE, json!(line))
        .with_prop(PROP_COLUMN, json!(col))
        .with_prop(PROP_START_LINE, json!(line))
        .with_prop(PROP_ROLE, json!(role))
        .with_prop(PROP_LITERAL_KIND, json!(literal_kind))
        .with_prop(PROP_IS_DECORATOR, json!(is_decorator))
        .with_prop(PROP_IS_TEST, json!(is_test));
    pf.add_node(node);
    pf.add_edge(ExtractedEdge::new(
        enclosing_fn_id,
        &lid,
        RelationshipKind::PassesLiteral,
    ));
    lid
}

/// Emits a standardized `CallArgument` node for non-literal symbolic arguments (used for dataflow/taint).
#[allow(clippy::too_many_arguments)]
pub fn emit_call_argument_node(
    pf: &mut ParsedFile,
    rel_path: &str,
    enclosing_fn_id: &str,
    callee: &str,
    expr_text: &str,
    arg_index: usize,
    line: u32,
    col: u32,
    is_test: bool,
) -> String {
    let aid = format!(
        "ws:arg:{}:{}:{}:{}",
        ids::normalize_path(rel_path),
        line,
        col,
        arg_index
    );
    let node = ExtractedNode::new(&aid, NodeKind::CallArgument, expr_text)
        .with_path(rel_path)
        .with_file_path(rel_path)
        .with_prop("callee", json!(callee))
        .with_prop("arg_index", json!(arg_index))
        .with_prop("line", json!(line))
        .with_prop("column", json!(col))
        .with_prop("start_line", json!(line))
        .with_prop("is_test", json!(is_test));
    pf.add_node(node);
    pf.add_edge(ExtractedEdge::new(
        enclosing_fn_id,
        &aid,
        RelationshipKind::PassesArgument,
    ));
    aid
}

/// Emits an `ExternalService` node + `ServiceCall` edge from `enclosing_fn_id`.
///
/// Returns `Some(external_service_id)` when `(service_name, url)` resolves to a valid
/// URI or logical service target, or `None` if the target is malformed/relative-only.
#[allow(clippy::too_many_arguments)]
pub fn emit_external_service_call(
    pf: &mut ParsedFile,
    rel_path: &str,
    enclosing_fn_id: &str,
    service_name: &str,
    method: &str,
    url: &str,
    line: u32,
) -> Option<String> {
    let target = crate::uri::parse_service_target(service_name, url)?;
    let eid = crate::ids::external_service_id(target.scheme, target.host);
    let mut node = ExtractedNode::new(&eid, NodeKind::ExternalService, target.display_name)
        .with_path(rel_path)
        .with_file_path(rel_path)
        .with_prop("scheme", json!(target.scheme.to_ascii_lowercase()))
        .with_prop("host", json!(target.host));
    if let Some(port) = target.port {
        node = node.with_prop("port", json!(port));
    }
    pf.add_node(node);
    pf.add_edge(
        ExtractedEdge::new(enclosing_fn_id, &eid, RelationshipKind::ServiceCall)
            .with_prop("http_method", json!(method.to_ascii_uppercase()))
            .with_prop("url", json!(url))
            .with_prop("line", json!(line)),
    );
    Some(eid)
}

/// Promotes top-level `File`-scoped call/query/literal edges and unresolved references
/// to the file's `<module_init>` `Function` node (creating it if needed), matching C#
/// `Layer3SyntacticParser.PopulateModuleInitReferences`.
pub fn promote_file_calls_to_module_init(
    pf: &mut ParsedFile,
    rel_path: &str,
    file_id: &str,
    language: &str,
    is_test: bool,
    force_create: bool,
) {
    let has_file_calls = force_create
        || pf.unresolved_refs.iter().any(|r| {
            r.from_id == file_id
                && matches!(
                    r.kind,
                    RelationshipKind::Calls
                        | RelationshipKind::Instantiates
                        | RelationshipKind::QueriesDb
                )
        });
    if !has_file_calls {
        return;
    }

    let init_id = ids::function_id(rel_path, "<module_init>");
    if !pf.nodes.iter().any(|n| n.id == init_id) {
        pf.add_node(
            ExtractedNode::new(&init_id, NodeKind::Function, "<module_init>")
                .with_path(rel_path)
                .with_file_path(rel_path)
                .with_language(language)
                .with_symbol("<module_init>")
                .with_prop(PROP_IS_TEST, json!(is_test))
                .with_prop("is_synthetic", json!(true)),
        );
        pf.add_edge(ExtractedEdge::new(file_id, &init_id, RelationshipKind::Contains));
    }

    for r in &mut pf.unresolved_refs {
        if r.from_id == file_id
            && matches!(
                r.kind,
                RelationshipKind::Calls
                    | RelationshipKind::Instantiates
                    | RelationshipKind::QueriesDb
            )
        {
            r.from_id = init_id.clone();
        }
    }
    for e in &mut pf.edges {
        if e.from_id == file_id
            && matches!(
                e.kind,
                RelationshipKind::PassesLiteral
                    | RelationshipKind::PassesArgument
                    | RelationshipKind::QueriesDb
                    | RelationshipKind::ServiceCall
            )
        {
            e.from_id = init_id.clone();
        }
    }
    for cs in &mut pf.call_slices {
        if cs.caller_id == file_id {
            cs.caller_id = init_id.clone();
        }
    }
}
