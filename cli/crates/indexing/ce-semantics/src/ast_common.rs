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

/// Returns `true` when `rel_path` sits inside a language-agnostic test directory segment.
#[inline]
pub fn is_generic_test_dir(rel_path: &str) -> bool {
    crate::lexicon::is_generic_test_dir(rel_path)
}

/// Returns `true` when `rel_path` sits inside a sample, example, demo, or playground folder.
/// Avoids matching Java/Kotlin package paths such as `com/example/...` or `org/example/...`.
#[inline]
pub fn is_sample_or_example_dir(rel_path: &str) -> bool {
    crate::lexicon::is_sample_or_example_dir(rel_path)
}

/// Returns `true` when `rel_path` sits inside documentation, examples, samples, or playground dirs.
#[inline]
pub fn is_docs_or_example_dir(rel_path: &str) -> bool {
    crate::lexicon::is_docs_or_example_dir(rel_path)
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

const LOGGING_WORDS: &[&str] = &["log", "logger", "logging"];
const ASSERTION_WORDS: &[&str] = &["expect", "assert"];
const EXCEPTION_WORDS: &[&str] = &["error", "exception"];
const CONFIG_WORDS: &[&str] = &["config", "getenv", "env"];
const QUERY_BUILDER_WORDS: &[&str] = &["query", "select", "where", "execute", "prepare"];
const REFLECTION_WORDS: &[&str] = &["reflect", "metadata"];

#[inline]
fn is_query_builder_callee(
    short_callee: &str,
    recv_head: &str,
    profile: &crate::param_catalog::LanguageSemanticProfile,
) -> bool {
    let is_non_sql_where =
        short_callee == "where" && profile.non_sql_where_receivers.contains(&recv_head);
    if is_non_sql_where {
        return false;
    }
    if short_callee == "query" && matches!(recv_head, "request" | "req" | "url" | "uri") {
        return false;
    }
    QUERY_BUILDER_WORDS
        .iter()
        .any(|w| has_word_token(short_callee, w))
        || short_callee.starts_with("query")
        || short_callee.starts_with("execute")
}

/// Language-agnostic `CallLiteralRole` classifier.
/// Language/framework-specific callee rules belong on `LanguageSemantics` profiles.
#[inline]
pub fn classify_call_literal_role_generic(
    callee: &str,
    value: &str,
    is_numeric: bool,
) -> CallLiteralRole {
    classify_call_literal_role_with_profile(
        callee,
        value,
        is_numeric,
        &crate::param_catalog::LanguageSemanticProfile::EMPTY,
    )
}

/// Profile-aware generic `CallLiteralRole` classifier that honors language-specific exclusions
/// such as Python `non_sql_where_receivers` (`np.where`, `torch.where`).
pub fn classify_call_literal_role_with_profile(
    callee: &str,
    value: &str,
    is_numeric: bool,
    profile: &crate::param_catalog::LanguageSemanticProfile,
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
        || short_callee.ends_with("exception")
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
    let recv_head = lower_callee
        .rsplit_once(['.', ':', '/'])
        .map(|(r, _)| r.rsplit(['.', ':', '/']).next().unwrap_or(r))
        .unwrap_or("");
    if is_query_builder_callee(short_callee, recv_head, profile) {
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

#[inline]
fn has_any_substr(haystack: &str, needles: &[&str]) -> bool {
    needles.iter().any(|n| haystack.contains(n))
}

#[inline]
fn has_any_prefix(haystack: &str, prefixes: &[&str]) -> bool {
    prefixes.iter().any(|p| haystack.starts_with(p))
}

fn is_exception_call_full(
    callee_lower: &str,
    method_lower: &str,
    is_logger_exception: bool,
) -> bool {
    const EXCEPTION_CALLEE_PREFIXES: &[&str] = &["throw new ", "new argument"];
    !is_logger_exception
        && (method_lower.ends_with("exception")
            || method_lower.starts_with("throw")
            || has_any_prefix(callee_lower, EXCEPTION_CALLEE_PREFIXES))
}

fn is_logging_call_full(receiver: &str, method_lower: &str, is_logger_exception: bool, is_log_method: bool) -> bool {
    const LOG_RECVS: &[&str] = &["log", "console"];
    method_lower == "clog"
        || is_logger_exception
        || receiver.contains("logger")
        || receiver.contains("console")
        || receiver == "log"
        || (is_log_method && (receiver.is_empty() || has_any_substr(receiver, LOG_RECVS)))
}

fn is_formatting_call_full(callee_lower: &str, receiver: &str, is_fmt_method: bool) -> bool {
    const FMT_EXACT_RECVS: &[&str] = &["sb", "path", "string", "json"];
    is_fmt_method
        || receiver.contains("stringbuilder")
        || FMT_EXACT_RECVS.contains(&receiver)
        || callee_lower.starts_with("json.")
}

fn is_query_builder_call_full(receiver: &str, method_lower: &str, is_qb_method: bool) -> bool {
    const QB_RECVS: &[&str] = &["builder", "querybuilder"];
    const QB_METHOD_RECVS: &[&str] = &["datasource", "queryrunner", "repo"];
    method_lower == "createquerybuilder"
        || method_lower == "createselectquerybuilder"
        || receiver == "qb"
        || has_any_substr(receiver, QB_RECVS)
        || (is_qb_method && (receiver == "qb" || has_any_substr(receiver, QB_METHOD_RECVS)))
}

fn is_assertion_call_full(receiver: &str, method_name: &str) -> bool {
    const ASSERT_PREFIXES: &[&str] = &["expect", "assert"];
    has_any_prefix(receiver, ASSERT_PREFIXES) || method_name.starts_with("Assert")
}

fn is_state_call_full(receiver: &str, method_name: &str) -> bool {
    matches!(method_name, "signal" | "computed")
        || (receiver.contains("signal") && matches!(method_name, "set" | "update" | "mutate"))
}

fn is_event_assert_test_or_state_role(
    receiver: &str,
    method_name: &str,
    method_lower: &str,
    _lex_role: Option<&'static str>,
) -> Option<&'static str> {
    const EVENT_RECVS: &[&str] = &["event", "bus", "emitter", "socket"];
    let is_event_method = crate::lexicon::ast_call_literal()
        .event_methods
        .contains(method_name);
    if is_event_method && (receiver.is_empty() || has_any_substr(receiver, EVENT_RECVS)) {
        return Some("Event");
    }
    if is_assertion_call_full(receiver, method_name) {
        return Some(CallLiteralRole::Assertion.as_str());
    }
    const TEST_ID_PREFIXES: &[&str] = &["getbytestid", "findbytestid"];
    if method_lower.ends_with("testid") || has_any_prefix(method_lower, TEST_ID_PREFIXES) {
        return Some(CallLiteralRole::TestIdentifier.as_str());
    }
    if is_state_call_full(receiver, method_name) {
        return Some(CallLiteralRole::State.as_str());
    }
    None
}

#[inline]
fn is_config_call_full(callee_lower: &str, receiver: &str, lex_role: Option<&'static str>) -> bool {
    const CONFIG_RECVS: &[&str] = &["config", "env"];
    has_any_substr(receiver, CONFIG_RECVS)
        || callee_lower.starts_with("process.env")
        || lex_role == Some(CallLiteralRole::Config.as_str())
}

#[inline]
fn is_reflection_call_full(method_name: &str) -> bool {
    matches!(method_name, "nameof" | "GetType" | "typeof")
}

/// Ports `CallSemanticClassifier.Classify` for `CallLiteral.role`.
pub fn classify_call_literal_role_full(
    callee: &str,
    _value: &str,
    is_numeric: bool,
    is_decorator: bool,
) -> &'static str {
    let lex = crate::lexicon::ast_call_literal();
    let (receiver_raw, method_name) = match callee.rsplit_once('.') {
        Some((r, m)) => (r, m),
        None => ("", callee),
    };
    let receiver = receiver_raw.to_ascii_lowercase();
    let method_lower = method_name.to_ascii_lowercase();

    if is_decorator {
        return lex
            .decorator_roles
            .get(method_lower.as_str())
            .copied()
            .unwrap_or("Decorator");
    }

    let numeric_or_biz = if is_numeric {
        CallLiteralRole::Numeric.as_str()
    } else {
        CallLiteralRole::Business.as_str()
    };
    if callee.is_empty() {
        return numeric_or_biz;
    }

    let callee_lower = callee.to_ascii_lowercase();
    let is_logger_exception = method_lower == "exception"
        && (receiver.contains("log") || receiver.contains("console"));
    if is_exception_call_full(&callee_lower, &method_lower, is_logger_exception) {
        return CallLiteralRole::Exception.as_str();
    }

    let lex_role = lex.method_roles.get(method_lower.as_str()).copied();
    if is_reflection_call_full(method_name) {
        return CallLiteralRole::Reflection.as_str();
    }
    if is_config_call_full(&callee_lower, &receiver, lex_role) {
        return CallLiteralRole::Config.as_str();
    }
    if is_logging_call_full(
        &receiver,
        &method_lower,
        is_logger_exception,
        lex_role == Some(CallLiteralRole::Logging.as_str()),
    ) {
        return CallLiteralRole::Logging.as_str();
    }
    if is_formatting_call_full(
        &callee_lower,
        &receiver,
        lex_role == Some(CallLiteralRole::Formatting.as_str()),
    ) {
        return CallLiteralRole::Formatting.as_str();
    }
    if is_query_builder_call_full(
        &receiver,
        &method_lower,
        lex_role == Some(CallLiteralRole::QueryBuilder.as_str()),
    ) {
        return CallLiteralRole::QueryBuilder.as_str();
    }
    if matches!(lex_role, Some("DI" | "Routing")) {
        return lex_role.unwrap_or(numeric_or_biz);
    }
    if let Some(role) =
        is_event_assert_test_or_state_role(&receiver, method_name, &method_lower, lex_role)
    {
        return role;
    }

    numeric_or_biz
}

/// Returns `true` when `callee` is a generic verb (`get`, `post`, `delete`, `create`, `open`, etc.)
/// that should only be treated as an HTTP client sink when qualified by an HTTP-like receiver
/// (e.g. `httpClient.get`, `axios.post`, `router.delete`), avoiding false positives on `map.get` / `fs.open`.
pub fn is_unqualified_ambiguous_http_call(callee: &str) -> bool {
    let lex = crate::lexicon::ast_http();
    let short_low = callee
        .rsplit('.')
        .next()
        .unwrap_or(callee)
        .trim()
        .to_ascii_lowercase();
    if !lex.ambiguous_http_verbs.contains(short_low.as_str()) {
        return false;
    }
    let Some((recv, _)) = callee.rsplit_once('.') else {
        return true;
    };
    let r = recv.to_ascii_lowercase();
    !lex.http_receiver_hints.iter().any(|kw| r.contains(kw))
}

/// Ports `PlatformParameterCatalog.ResolveParameterNature` + `ClassifyByName` for `CallLiteral.nature`.
pub fn classify_call_literal_nature(callee: &str, arg_index: usize, value: &str) -> &'static str {
    let lex = crate::lexicon::ast_call_literal();
    let short = callee.rsplit('.').next().unwrap_or(callee);
    if let Some(&nature) = lex.nature_callees.get(&(short, arg_index)) {
        return nature;
    }
    let trimmed = value.trim();
    if trimmed.is_empty() {
        return "Unspecified";
    }
    let lower = trimmed.to_ascii_lowercase();
    crate::lexicon::first_rule_match(lex.nature_keywords, &lower).unwrap_or("Unspecified")
}

/// Backward-compatible string wrapper over `classify_call_literal_role_generic`.
#[inline]
pub fn classify_call_literal_role(callee: &str, value: &str, is_numeric: bool) -> &'static str {
    classify_call_literal_role_generic(callee, value, is_numeric).as_str()
}

/// Normalizes and joins an optional route prefix and path segment into a canonical HTTP route,
/// collapsing any duplicate internal slashes.
pub fn normalize_http_route(prefix: &str, route: &str) -> String {
    let p = prefix.trim().trim_matches('/');
    let r = route.trim().trim_matches('/');
    let combined = match (p.is_empty(), r.is_empty()) {
        (true, true) => return "/".to_owned(),
        (true, false) => format!("/{r}"),
        (false, true) => format!("/{p}"),
        (false, false) => format!("/{p}/{r}"),
    };
    if !combined.contains("//") {
        return combined;
    }
    let mut out = String::with_capacity(combined.len());
    let mut prev_slash = false;
    for ch in combined.chars() {
        if ch == '/' {
            if !prev_slash {
                out.push('/');
                prev_slash = true;
            }
        } else {
            out.push(ch);
            prev_slash = false;
        }
    }
    out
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

fn attach_scope_loop_and_exception_props(
    mut node: ExtractedNode,
    depth: u32,
    loop_depth: u32,
    is_test: bool,
    exception_type: Option<&str>,
) -> ExtractedNode {
    node = node
        .with_prop("depth", json!(depth))
        .with_prop("loop_depth", json!(loop_depth))
        .with_prop("effective_loop_depth", json!(loop_depth))
        .with_prop(PROP_IS_TEST, json!(is_test));
    if let Some(ex) = exception_type {
        node = node
            .with_prop("exception_type", json!(ex))
            .with_prop("target_type", json!(ex));
    }
    node
}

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
    let scope_name = match scope_kind {
        ce_uast::ScopeKind::Catch => exception_type
            .filter(|s| !s.is_empty())
            .unwrap_or("catch"),
        _ => display_name,
    };
    let branch_count: u32 = if matches!(
        scope_kind,
        ce_uast::ScopeKind::Branch | ce_uast::ScopeKind::Loop | ce_uast::ScopeKind::Catch
    ) {
        1
    } else {
        0
    };
    let node = ExtractedNode::new(&sid, NodeKind::Scope, scope_name)
        .with_path(rel_path)
        .with_file_path(rel_path)
        .with_line_range(start_line, end_line)
        .with_prop(PROP_KIND, json!(kind_str))
        .with_prop(PROP_SCOPE_KIND, json!(kind_str))
        .with_prop(PROP_LINE, json!(start_line))
        .with_prop(PROP_COLUMN, json!(start_col))
        .with_prop("branch_count", json!(branch_count))
        .with_prop("is_empty", json!(is_empty))
        .with_prop("has_comment", json!(has_comment))
        .with_prop("statement_count", json!(statement_count));
    let node =
        attach_scope_loop_and_exception_props(node, depth, loop_depth, is_test, exception_type);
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
    let mut parent_stack: Vec<(u32, ce_uast::ScopeKind, String)> = Vec::new();
    for sc in scopes {
        let sid = ids::scope_id(rel_path, sc.scope_kind.as_str(), sc.start_line, sc.start_col);
        if !seen_scope_ids.insert(sid.clone()) {
            continue;
        }
        while let Some((d, pk, _)) = parent_stack.last() {
            if sc.scope_kind == ce_uast::ScopeKind::Catch
                && *d == sc.depth
                && *pk == ce_uast::ScopeKind::Try
            {
                break;
            }
            if *d >= sc.depth {
                parent_stack.pop();
            } else {
                break;
            }
        }
        let (parent_id, edge_kind) = match parent_stack.last() {
            Some((_, _, enclosing_sid)) => (enclosing_sid.as_str(), RelationshipKind::Contains),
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
        if let Some(sn) = pf.nodes.last_mut()
            && sn.id == emitted_id
        {
            if sc.await_count > 0 {
                sn.set_prop(PROP_AWAIT_COUNT, json!(sc.await_count));
            }
            sn.set_prop("branch_count", json!(sc.branch_count));
            sn.set_prop("effective_loop_depth", json!(sc.effective_loop_depth));
            if sc.linear_scan_count > 0 {
                sn.set_prop("linear_scan_count", json!(sc.linear_scan_count));
            }
            if let Some(ls) = sc.loop_source {
                sn.set_prop("loop_source", json!(ls));
            }
            if sc.is_async {
                sn.set_prop("is_async", json!(true));
            }
        }
        parent_stack.push((sc.depth, sc.scope_kind, emitted_id));
    }
}

fn apply_uast_loop_and_literal_metrics(
    fn_node: &mut ExtractedNode,
    metrics: &ce_uast::enricher::FunctionScopeMetrics,
) {
    fn_node.set_prop("effective_loop_depth", metrics.effective_loop_depth);
    fn_node.set_prop("transitive_loop_depth", metrics.effective_loop_depth);
    fn_node.set_prop("caller_loop_depth", 0u32);
    fn_node.set_prop(PROP_LOOP_AWAIT_COUNT, metrics.loop_await_count);
    fn_node.set_prop("loop_linear_scan_count", metrics.loop_linear_scan_count);
    fn_node.set_prop("has_unpartitioned_loop", metrics.has_unpartitioned_loop);
    if metrics.string_literal_count > 0 {
        fn_node.set_prop("string_literal_count", metrics.string_literal_count);
    }
    if metrics.string_match_arms > 0 {
        fn_node.set_prop("string_match_arms", metrics.string_match_arms);
    }
}

/// Applies all function-level structural metrics from [`ce_uast::enricher::FunctionScopeMetrics`]
/// onto a `Function` node, matching C# `Layer3ScopeTreeEnricher`.
pub fn apply_uast_scope_metrics(
    fn_node: &mut ExtractedNode,
    metrics: &ce_uast::enricher::FunctionScopeMetrics,
) {
    fn_node.set_prop("cyclomatic_complexity", metrics.cyclomatic_complexity);
    fn_node.set_prop("cognitive_complexity", metrics.cognitive_complexity);
    fn_node.set_prop("max_nesting_depth", metrics.max_nesting_depth);
    fn_node.set_prop("max_loop_depth", metrics.max_loop_depth);
    apply_uast_loop_and_literal_metrics(fn_node, metrics);
}

/// Checks if `haystack` (already ASCII-lowercased) contains `word` with regex `\b` word boundaries
/// (where word characters are ASCII alphanumeric or `_`).
#[inline]
fn contains_word_ci(lower_haystack: &str, word: &str) -> bool {
    let hb = lower_haystack.as_bytes();
    let wb = word.as_bytes();
    if wb.is_empty() || hb.len() < wb.len() {
        return false;
    }
    let is_word = |b: u8| b.is_ascii_alphanumeric() || b == b'_';
    let mut start = 0;
    while let Some(pos) = lower_haystack[start..].find(word) {
        let abs = start + pos;
        let left_ok = abs == 0 || !is_word(hb[abs - 1]);
        let right_idx = abs + wb.len();
        let right_ok = right_idx == hb.len() || !is_word(hb[right_idx]);
        if left_ok && right_ok {
            return true;
        }
        start = abs + 1;
    }
    false
}

fn is_sql_initializer_prefix(lower_init: &str, sql_leads: &rustc_hash::FxHashSet<&'static str>) -> bool {
    if lower_init.len() < 6 {
        return false;
    }
    let trimmed = lower_init.trim_start_matches(|c: char| {
        c.is_ascii_whitespace() || matches!(c, '@' | '$' | '"' | '\'' | '`')
    });
    let starts_word = |kw: &str| {
        trimmed.starts_with(kw)
            && trimmed
                .as_bytes()
                .get(kw.len())
                .is_none_or(|b| !(b.is_ascii_alphanumeric() || *b == b'_'))
    };
    const DDL_LEADS: &[&str] = &["create", "drop", "alter"];
    sql_leads.iter().any(|kw| starts_word(kw))
        || (DDL_LEADS.iter().any(|kw| starts_word(kw))
            && trimmed
                .split_ascii_whitespace()
                .nth(1)
                .is_some_and(|w| w == "table"))
}

/// Classifies a raw variable declaration matching C# `Layer3SyntacticParser.PopulateMemberNodesFromRawVariables`.
/// Returns `Some(comma_joined_variable_type)` if the variable qualifies for `Member` materialization.
pub fn classify_raw_variable(
    name: &str,
    initializer: &str,
    scope: &str,
    is_constant: bool,
) -> Option<String> {
    let lex = crate::lexicon::ast_raw_var();
    let lower_name = name.to_ascii_lowercase();
    let lower_init = initializer.to_ascii_lowercase();

    let is_config_name = name.len() >= 3
        && (lex.config_substrings.iter().any(|s| lower_name.contains(s))
            || lex
                .config_words
                .iter()
                .any(|w| contains_word_ci(&lower_name, w)));

    let is_config_init = initializer.len() >= 6
        && lex.config_inits.iter().any(|s| lower_init.contains(s));
    let is_config = is_config_name || is_config_init;

    let is_etl_name = name.len() >= 3
        && lex
            .etl_words
            .iter()
            .any(|w| contains_word_ci(&lower_name, w));

    let is_sql_init = is_sql_initializer_prefix(&lower_init, &lex.sql_leads);
    let is_etl = is_etl_name || is_sql_init;
    let is_global = scope == "global";

    if !(is_config || is_etl || is_constant || is_global) {
        return None;
    }

    let mut tags: Vec<&'static str> = Vec::with_capacity(4);
    if is_config {
        tags.push("config");
    }
    if is_etl {
        tags.push("etl");
    }
    if is_constant {
        tags.push("constant");
    }
    if is_global {
        tags.push("global");
    }
    Some(tags.join(","))
}

/// Returns the trimmed initializer text if it fits within `max_chars`, or empty string otherwise,
/// matching C# `SyntaxNode.GetBoundedInitializerText(512)`.
pub fn bounded_initializer_text(raw: &str, max_chars: usize) -> String {
    let trimmed = raw.trim();
    if trimmed.len() <= max_chars {
        return trimmed.to_owned();
    }
    String::new()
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
    let role = classify_call_literal_role_full(callee, value, is_numeric, is_decorator);
    let nature = classify_call_literal_nature(callee, arg_index, value);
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
        .with_prop("nature", json!(nature))
        .with_prop(PROP_LITERAL_KIND, json!(literal_kind))
        .with_prop(PROP_IS_DECORATOR, json!(is_decorator))
        .with_prop(PROP_IS_TEST, json!(is_test));
    pf.add_node(node);
    if enclosing_fn_id.contains(":Function:") || enclosing_fn_id.contains(":Type:") {
        pf.add_edge(ExtractedEdge::new(
            enclosing_fn_id,
            &lid,
            RelationshipKind::PassesLiteral,
        ));
    }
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
/// Structural host validation for Layer 4 `ExternalService` emission.
/// Rejects HTTP headers (`content-type`, `x-*`, `sec-*`), primitive type names, whitespace,
/// single chars, leading/trailing `/` or `.`, unresolved templates (`{...}`, `${...}`), and loopback hosts.
pub fn is_valid_external_service_host(host: &str) -> bool {
    const WILDCARD_SUFFIXES: &[&str] = &[":*", "/*"];
    let trimmed = host.trim();
    if trimmed.len() < 2
        || trimmed.chars().any(char::is_whitespace)
        || trimmed.contains(['?', '!', '(', ')', '`', '{', '}', ';', ',', '"', '\''])
    {
        return false;
    }
    let check_token = if let Some(after_slash) = trimmed.strip_prefix('/') {
        if after_slash.is_empty() || after_slash.contains('/') {
            return false;
        }
        after_slash
    } else {
        trimmed
    };
    if trimmed.ends_with('/')
        || check_token.starts_with('.')
        || check_token.ends_with('.')
        || trimmed.contains("..")
        || WILDCARD_SUFFIXES.iter().any(|s| trimmed.ends_with(s))
        || crate::canonical::is_unresolved_template_topic(trimmed)
        || crate::lexicon::is_external_service_noise(check_token)
    {
        return false;
    }
    let lower = check_token.to_ascii_lowercase();
    let lex = crate::lexicon::ast_http();
    !lex.non_service_hosts.contains(lower.as_str())
        && !lex.non_service_host_prefixes.iter().any(|p| lower.starts_with(p))
        && !lex.non_service_host_suffixes.iter().any(|s| lower.ends_with(s))
}

fn add_service_call_edge(
    pf: &mut ParsedFile,
    enclosing_fn_id: &str,
    eid: &str,
    method: &str,
    url: &str,
    line: u32,
) {
    pf.add_edge(
        ExtractedEdge::new(enclosing_fn_id, eid, RelationshipKind::ServiceCall)
            .with_prop("http_method", json!(method.to_ascii_uppercase()))
            .with_prop("url", json!(url))
            .with_prop("line", json!(line)),
    );
}

fn attach_external_service_protocol_port(
    mut node: ExtractedNode,
    scheme_lower: &str,
    port: Option<u16>,
) -> ExtractedNode {
    if matches!(scheme_lower, "dubbo" | "tri" | "grpc" | "ws" | "wss") {
        node = node.with_prop("protocol", json!(scheme_lower));
    }
    if let Some(p) = port {
        node = node.with_prop("port", json!(p));
    }
    node
}

/// Returns `Some(external_service_id)` when `(service_name, url)` resolves to a valid
/// URI or logical service target, or `None` if the target is malformed/relative-only/non-host.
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
    let scheme_lower = target.scheme.to_ascii_lowercase();
    let is_declarative_opaque = crate::lexicon::ast_http()
        .declarative_sdk_schemes
        .contains(scheme_lower.as_str())
        && crate::uri::parse_opaque_uri(service_name.trim()).is_some();
    if !is_declarative_opaque && !is_valid_external_service_host(target.host) {
        return None;
    }
    let eid = crate::ids::external_service_id(target.scheme, target.host);
    let target_prop = if url.trim().is_empty() {
        target.display_name
    } else {
        url.trim()
    };
    let node = ExtractedNode::new(&eid, NodeKind::ExternalService, target.display_name)
        .with_path(rel_path)
        .with_file_path(rel_path)
        .with_prop("target", json!(target_prop))
        .with_prop("scheme", json!(scheme_lower))
        .with_prop("host", json!(target.host));
    let node = attach_external_service_protocol_port(node, &scheme_lower, target.port);
    pf.add_node(node);
    add_service_call_edge(pf, enclosing_fn_id, &eid, method, url, line);
    Some(eid)
}

/// Emits a typed unresolved `ExternalService` reference (`RelativeRoute`, `SymbolExpr`, or
/// `TemplateExpr`) awaiting Layer 5 constant folding / endpoint late-binding — zero sentinel
/// string prefixes.
#[allow(clippy::too_many_arguments)]
pub fn emit_unresolved_external_service_call(
    pf: &mut ParsedFile,
    rel_path: &str,
    enclosing_fn_id: &str,
    target: &str,
    target_kind: ce_ontology::TargetRefKind,
    method: &str,
    line: u32,
) -> Option<String> {
    let trimmed = target.trim();
    if trimmed.is_empty() {
        return None;
    }
    let eid = crate::ids::external_service_id(target_kind.as_str(), trimmed);
    let node = ExtractedNode::new(&eid, NodeKind::ExternalService, trimmed)
        .with_path(rel_path)
        .with_file_path(rel_path)
        .with_prop("target", json!(trimmed))
        .with_prop("target_kind", json!(target_kind.as_str()))
        .with_prop("http_method", json!(method.to_ascii_uppercase()))
        .with_prop("line", json!(line));
    pf.add_node(node);
    pf.add_edge(
        ExtractedEdge::new(enclosing_fn_id, &eid, RelationshipKind::ServiceCall)
            .with_prop("http_method", json!(method.to_ascii_uppercase()))
            .with_prop("url", json!(trimmed))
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
        })
        || pf.edges.iter().any(|e| {
            e.from_id == file_id
                && matches!(
                    e.kind,
                    RelationshipKind::ServiceCall | RelationshipKind::QueriesDb
                )
        });
    if !has_file_calls {
        return;
    }

    let init_id = ids::function_id(rel_path, "<module_init>");
    if !pf.nodes.iter().any(|n| n.id == init_id) {
        let file_loc = pf
            .nodes
            .iter()
            .find(|n| n.id == file_id && n.kind == NodeKind::File)
            .and_then(|f| f.prop("line_count").and_then(|v| v.as_u64()))
            .map(|n| (n as u32).max(1))
            .unwrap_or(1);
        pf.add_node(
            ExtractedNode::new(&init_id, NodeKind::Function, "<module_init>")
                .with_path(rel_path)
                .with_file_path(rel_path)
                .with_language(language)
                .with_symbol("<module_init>")
                .with_visibility("private")
                .with_line_range(1, file_loc)
                .with_prop("start_col", json!(1u32))
                .with_prop("end_col", json!(1u32))
                .with_prop(PROP_IS_TEST, json!(is_test))
                .with_prop("is_module_init", json!(true)),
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

#[inline]
fn is_printf_flag_byte(b: u8) -> bool {
    b.is_ascii_digit() || b"-+ #.".contains(&b)
}

#[inline]
fn is_printf_spec_byte(b: u8) -> bool {
    b"srvdiuoqfegxX".contains(&b)
}

/// Evaluates positional `printf` / `fmt.Sprintf` templates (`%s`, `%d`, `%v`, etc.) into a
/// concrete string with `*` placeholders for unknown arguments.
pub fn format_sprintf_template(fmt: &str, args: &[String]) -> String {
    format_sprintf_template_full(fmt, args, &[])
}

/// Evaluates `printf` / Python `%` format templates with positional (`%s`, `%.2f`) and named
/// (`%(key)s`) placeholders into a concrete string for SQL/URL semantic analysis.
pub fn format_sprintf_template_full(
    fmt: &str,
    args: &[String],
    named: &[(String, String)],
) -> String {
    let mut out = String::with_capacity(fmt.len() + 16);
    let bytes = fmt.as_bytes();
    let mut i = 0usize;
    let mut arg_idx = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 1 < bytes.len() {
            let next = bytes[i + 1];
            if next == b'%' {
                out.push('%');
                i += 2;
                continue;
            }
            if next == b'('
                && let Some(rel_end) = fmt[i + 2..].find(')')
            {
                let key = &fmt[i + 2..i + 2 + rel_end];
                let mut spec = i + 2 + rel_end + 1;
                while spec < bytes.len() && is_printf_flag_byte(bytes[spec]) {
                    spec += 1;
                }
                if spec < bytes.len() && is_printf_spec_byte(bytes[spec]) {
                    if let Some((_, val)) = named.iter().find(|(k, _)| k == key) {
                        out.push_str(val);
                    } else if !key.is_empty() {
                        out.push('{');
                        out.push_str(key);
                        out.push('}');
                    } else {
                        out.push('*');
                    }
                    i = spec + 1;
                    continue;
                }
            }
            let mut spec = i + 1;
            while spec < bytes.len() && is_printf_flag_byte(bytes[spec]) {
                spec += 1;
            }
            if spec < bytes.len() && is_printf_spec_byte(bytes[spec]) {
                if let Some(val) = args.get(arg_idx) {
                    out.push_str(val);
                } else {
                    out.push('*');
                }
                arg_idx += 1;
                i = spec + 1;
                continue;
            }
        }
        let ch = fmt[i..].chars().next().unwrap_or(' ');
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

/// Evaluates brace-formatted templates (`"{}".format(...)`, `"{0}"`, `"{key}"`) into a concrete
/// string with `*` / `{key}` placeholders for unknown arguments.
pub fn format_brace_template(fmt: &str, pos: &[String], kw: &[(String, String)]) -> String {
    let mut out = String::with_capacity(fmt.len() + 16);
    let bytes = fmt.as_bytes();
    let mut i = 0usize;
    let mut next_pos = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'{' {
            if i + 1 < bytes.len() && bytes[i + 1] == b'{' {
                out.push('{');
                i += 2;
                continue;
            }
            if let Some(rel_end) = fmt[i + 1..].find('}') {
                let inner = fmt[i + 1..i + 1 + rel_end].trim();
                let key = inner.split([':', '!']).next().unwrap_or("").trim();
                if key.is_empty() {
                    if let Some(val) = pos.get(next_pos) {
                        out.push_str(val);
                    } else {
                        out.push('*');
                    }
                    next_pos += 1;
                } else if let Ok(idx) = key.parse::<usize>() {
                    if let Some(val) = pos.get(idx) {
                        out.push_str(val);
                    } else {
                        out.push('*');
                    }
                } else if let Some((_, val)) = kw.iter().find(|(k, _)| k == key) {
                    out.push_str(val);
                } else {
                    out.push('{');
                    out.push_str(key);
                    out.push('}');
                }
                i = i + 1 + rel_end + 1;
                continue;
            }
        }
        let ch = fmt[i..].chars().next().unwrap_or(' ');
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn logger_exception_is_logging_and_numpy_where_is_not_query_builder() {
        assert_eq!(
            classify_call_literal_role_generic("logger.exception", "boom", false),
            CallLiteralRole::Logging
        );
        assert_eq!(
            classify_call_literal_role_generic("logging.exception", "boom", false),
            CallLiteralRole::Logging
        );
        assert_eq!(
            classify_call_literal_role_full("logger.exception", "boom", false, false),
            "Logging"
        );
        assert_eq!(
            classify_call_literal_role_full("logging.exception", "boom", false, false),
            "Logging"
        );
        assert_eq!(
            classify_call_literal_role_with_profile(
                "np.where",
                "cond",
                false,
                &crate::python::profiles::PYTHON_SEMANTIC_PROFILE
            ),
            CallLiteralRole::Business
        );
        assert_eq!(
            classify_call_literal_role_with_profile(
                "numpy.where",
                "cond",
                false,
                &crate::python::profiles::PYTHON_SEMANTIC_PROFILE
            ),
            CallLiteralRole::Business
        );
        assert_eq!(
            classify_call_literal_role_with_profile(
                "torch.where",
                "cond",
                false,
                &crate::python::profiles::PYTHON_SEMANTIC_PROFILE
            ),
            CallLiteralRole::Business
        );
        assert_eq!(
            classify_call_literal_role_with_profile(
                "np.where(cond, a, b).astype",
                "int",
                false,
                &crate::python::profiles::PYTHON_SEMANTIC_PROFILE
            ),
            CallLiteralRole::Business
        );
        assert_eq!(
            classify_call_literal_role_generic("qb.where", "id = 1", false),
            CallLiteralRole::QueryBuilder
        );
        assert_eq!(
            classify_call_literal_role_generic("ArgumentException", "bad arg", false),
            CallLiteralRole::Exception
        );
    }

    #[test]
    fn emit_external_service_call_rejects_garbage_and_loopback_hosts() {
        let mut pf = ParsedFile::default();
        for bad_target in [
            ("Content-Type", ""),
            ("x-api-key", ""),
            ("string", ""),
            ("a", ""),
            ("localhost:*", ""),
            ("127.0.0.1:*", ""),
            ("", "http://0.0.0.0:3000"),
            ("", "http://[::1]:8000"),
            ("", "https://{host}/v1/items"),
            (".badhost", ""),
        ] {
            assert!(
                emit_external_service_call(&mut pf, "svc.ts", "fn:1", bad_target.0, "GET", bad_target.1, 1)
                    .is_none(),
                "expected garbage target {:?} to be rejected",
                bad_target
            );
        }
        assert!(
            emit_external_service_call(
                &mut pf,
                "svc.ts",
                "fn:1",
                "",
                "GET",
                "https://localhost:5001/hub",
                10
            )
            .is_some()
        );
        assert!(
            emit_external_service_call(
                &mut pf,
                "svc.ts",
                "fn:1",
                "payments",
                "POST",
                "https://api.payments.io:8443/v1/charge",
                12
            )
            .is_some()
        );
        assert!(
            emit_external_service_call(&mut pf, "svc.ts", "fn:1", "OrdersClient", "GET", "/api/orders", 15)
                .is_some()
        );
    }
}
