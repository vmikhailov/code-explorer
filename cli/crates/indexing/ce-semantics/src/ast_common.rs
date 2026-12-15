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

const LOGGING_WORDS: &[&str] = &["log", "logger", "logging"];
const ASSERTION_WORDS: &[&str] = &["expect", "assert"];
const EXCEPTION_WORDS: &[&str] = &["error", "exception"];
const CONFIG_WORDS: &[&str] = &["config", "getenv", "env"];
const QUERY_BUILDER_WORDS: &[&str] = &["query", "select", "where", "execute", "prepare"];
const NON_SQL_WHERE_RECEIVERS: &[&str] = &[
    "np", "numpy", "pd", "pandas", "torch", "tf", "jax", "scipy", "pl", "polars", "xr", "xarray",
    "da", "dask", "cupy", "cp",
];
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
    let is_non_sql_where = short_callee == "where" && NON_SQL_WHERE_RECEIVERS.contains(&recv_head);
    if !is_non_sql_where
        && (QUERY_BUILDER_WORDS
            .iter()
            .any(|w| has_word_token(short_callee, w))
            || short_callee.starts_with("query")
            || short_callee.starts_with("execute"))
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

/// Ports C# `CallSemanticClassifier.Classify` for `CallLiteral.role`.
pub fn classify_call_literal_role_full(
    callee: &str,
    _value: &str,
    is_numeric: bool,
    is_decorator: bool,
) -> &'static str {
    let (receiver_raw, method_name) = match callee.rsplit_once('.') {
        Some((r, m)) => (r, m),
        None => ("", callee),
    };
    let receiver = receiver_raw.to_ascii_lowercase();
    let method_lower = method_name.to_ascii_lowercase();

    if is_decorator {
        if matches!(
            method_lower.as_str(),
            "get" | "post" | "put" | "delete" | "patch" | "head" | "options" | "all"
                | "route" | "basepath" | "httpget" | "httppost" | "httpput" | "httpdelete"
                | "httppatch" | "httphead" | "httpoptions" | "routeattribute"
                | "httpgetattribute" | "httppostattribute" | "httpputattribute"
                | "httpdeleteattribute" | "httppatchattribute" | "controller"
                | "apicontroller" | "restcontroller"
        ) {
            return "Routing";
        }
        if matches!(
            method_lower.as_str(),
            "param" | "query" | "body" | "headers" | "header" | "req" | "res" | "next"
                | "session" | "ip" | "hostparam" | "fromquery" | "fromroute" | "frombody"
                | "fromheader" | "fromform" | "fromqueryattribute" | "fromrouteattribute"
                | "frombodyattribute" | "fromheaderattribute" | "fromformattribute"
        ) {
            return "ParamBinding";
        }
        if matches!(
            method_lower.as_str(),
            "inject" | "injectable" | "optional" | "injectrepository" | "injectdatasource"
                | "fromservices" | "fromservicesattribute" | "fromkeyedservices"
                | "fromkeyedservicesattribute" | "autowired" | "resource" | "component"
                | "service" | "repository"
        ) {
            return "DI";
        }
        if matches!(
            method_lower.as_str(),
            "roles" | "useguards" | "permissions" | "authorize" | "authorizeattribute"
                | "allowanonymous" | "allowanonymousattribute"
        ) {
            return "Security";
        }
        if matches!(
            method_lower.as_str(),
            "entity" | "table" | "column" | "primarygeneratedcolumn" | "index" | "unique"
                | "joincolumn" | "manytoone" | "onetomany" | "tableattribute"
                | "columnattribute" | "keyattribute" | "foreignkeyattribute"
        ) {
            return "OrmMapping";
        }
        if matches!(
            method_lower.as_str(),
            "apiproperty" | "apitags" | "apioperation" | "apiresponse" | "apiparam"
                | "apiquery" | "apiheader" | "length" | "min" | "max" | "isnotempty"
                | "isstring" | "isnumber" | "isboolean" | "isoptional" | "maxlength"
                | "minlength" | "required" | "regularexpression"
        ) {
            return "Validation";
        }
        return "Decorator";
    }

    if callee.is_empty() {
        return if is_numeric { "Numeric" } else { "Business" };
    }

    // 2. Exception constructors and guards (never shadow `logger.exception` / `logging.exception`).
    let is_logger_exception = method_lower == "exception"
        && (receiver.contains("log") || receiver.contains("console"));
    if !is_logger_exception
        && (method_lower.ends_with("exception")
            || method_lower.starts_with("throw")
            || callee.to_ascii_lowercase().starts_with("throw new ")
            || callee.to_ascii_lowercase().starts_with("new argument"))
    {
        return "Exception";
    }

    // 3. Reflection / Type checking
    if matches!(method_name, "nameof" | "GetType" | "typeof") {
        return "Reflection";
    }

    // 4. Configuration calls
    if receiver.contains("config")
        || receiver.contains("env")
        || receiver.contains("environment")
        || callee.to_ascii_lowercase().starts_with("process.env")
        || matches!(
            method_lower.as_str(),
            "getorthrow" | "getrequiredsection" | "getconnectionstring"
        )
    {
        return "Config";
    }

    // 5. Logging calls
    let is_log_method = matches!(
        method_lower.as_str(),
        "clog" | "log" | "warn" | "error" | "debug" | "info" | "trace"
            | "loginformation" | "logwarning" | "logerror" | "logdebug" | "logtrace"
            | "logcritical" | "writeline" | "write" | "print" | "printf" | "println"
            | "verbose" | "markup" | "markupline"
    );
    if method_lower == "clog"
        || is_logger_exception
        || receiver.contains("logger")
        || receiver.contains("console")
        || receiver == "log"
        || (is_log_method
            && (receiver.contains("log") || receiver.contains("console") || receiver.is_empty()))
    {
        return "Logging";
    }

    // 6. Formatting & String/Path manipulation
    let is_fmt_method = matches!(
        method_lower.as_str(),
        "format" | "join" | "concat" | "split" | "replace" | "replaceall"
            | "startswith" | "endswith" | "contains" | "includes" | "indexof"
            | "lastindexof" | "trim" | "trimstart" | "trimend" | "tostring"
            | "padleft" | "padright" | "substring" | "slice" | "combine" | "match"
            | "matches" | "ismatch" | "regex" | "append" | "appendline" | "appendformat"
            | "appendjoin" | "tolower" | "toupper" | "tolowercase" | "touppercase"
            | "equals" | "compare" | "compareto" | "referenceequals"
    );
    if receiver.contains("stringbuilder")
        || matches!(receiver.as_str(), "sb" | "path" | "string" | "json")
        || is_fmt_method
        || callee.to_ascii_lowercase().starts_with("json.")
    {
        return "Formatting";
    }

    // 7. QueryBuilder calls
    let is_qb_method = matches!(
        method_lower.as_str(),
        "createquerybuilder" | "createselectquerybuilder" | "where" | "andwhere" | "orwhere"
            | "innerjoin" | "leftjoin" | "innerjoinandselect" | "leftjoinandselect"
            | "from" | "select" | "addselect" | "having" | "groupby" | "orderby" | "addorderby"
    );
    if matches!(
        method_lower.as_str(),
        "createquerybuilder" | "createselectquerybuilder"
    ) || receiver.contains("builder")
        || receiver.contains("querybuilder")
        || receiver == "qb"
        || ((receiver.contains("datasource")
            || receiver.contains("queryrunner")
            || receiver.contains("repo")
            || receiver == "qb")
            && is_qb_method)
    {
        return "QueryBuilder";
    }

    // 8. DI & Routing
    if matches!(
        method_lower.as_str(),
        "setglobalprefix" | "listen" | "enablecors" | "provide" | "inject" | "useclass"
            | "usevalue" | "usefactory"
    ) {
        return "DI";
    }
    if matches!(
        method_lower.as_str(),
        "mapget" | "mappost" | "mapput" | "mapdelete" | "mappatch" | "mapmethods"
            | "mapgroup" | "maphub" | "mapgrpcservice" | "maphealthchecks"
            | "mapcontrollers" | "mapfallback"
    ) {
        return "Routing";
    }

    // 9. Event calls
    if matches!(
        method_name,
        "emit" | "publish" | "sendEvent" | "dispatch" | "on" | "once"
            | "addListener" | "removeListener" | "addEventListener" | "removeEventListener"
    ) && (receiver.contains("event")
        || receiver.contains("bus")
        || receiver.contains("emitter")
        || receiver.contains("socket")
        || receiver.is_empty())
    {
        return "Event";
    }

    // 10. Assertion calls
    if receiver.starts_with("expect")
        || receiver.starts_with("assert")
        || method_name.starts_with("Assert")
    {
        return "Assertion";
    }

    // 14. Test automation identifiers
    if method_lower.ends_with("testid")
        || method_lower.starts_with("getbytestid")
        || method_lower.starts_with("findbytestid")
    {
        return "TestIdentifier";
    }

    // 15. Reactive state
    if matches!(method_name, "signal" | "computed")
        || (receiver.contains("signal") && matches!(method_name, "set" | "update" | "mutate"))
    {
        return "State";
    }

    if is_numeric { "Numeric" } else { "Business" }
}

/// Returns `true` when `callee` is a generic verb (`get`, `post`, `delete`, `create`, `open`, etc.)
/// that should only be treated as an HTTP client sink when qualified by an HTTP-like receiver
/// (e.g. `httpClient.get`, `axios.post`, `router.delete`), avoiding false positives on `map.get` / `fs.open`.
pub fn is_unqualified_ambiguous_http_call(callee: &str) -> bool {
    let short = callee.rsplit('.').next().unwrap_or(callee).trim();
    let short_low = short.to_ascii_lowercase();
    let ambiguous = matches!(
        short_low.as_str(),
        "get"
            | "post"
            | "put"
            | "delete"
            | "patch"
            | "head"
            | "options"
            | "request"
            | "send"
            | "create"
            | "open"
            | "call"
    );
    if !ambiguous {
        return false;
    }
    let Some((recv, _)) = callee.rsplit_once('.') else {
        return true;
    };
    let r = recv.to_ascii_lowercase();
    ![
        "http",
        "client",
        "axios",
        "requests",
        "fetch",
        "api",
        "router",
        "route",
        "app",
        "server",
        "web",
        "rest",
        "net",
        "url",
        "guzzle",
        "faraday",
        "got",
        "ky",
        "undici",
        "superagent",
        "reqwest",
        "surf",
        "hyper",
        "curl",
        "endpoint",
        "controller",
    ]
    .iter()
    .any(|kw| r.contains(kw))
}

/// Ports C# `PlatformParameterCatalog.ResolveParameterNature` + `ClassifyByName` for `CallLiteral.nature`.
pub fn classify_call_literal_nature(callee: &str, arg_index: usize, value: &str) -> &'static str {
    let short = callee.rsplit('.').next().unwrap_or(callee);
    let by_callee = match (short, arg_index) {
        ("PublishAsync" | "ProduceAsync" | "SendMessageAsync" | "SendToQueue" | "publish" | "sendToQueue", 0)
        | ("BasicPublish", 0 | 1) => Some("TopicOrQueue"),
        ("GetAsync" | "PostAsync" | "PutAsync" | "DeleteAsync" | "PatchAsync" | "fetch", 0) => {
            Some("UrlOrRoute")
        }
        ("ExecuteSqlRaw" | "ExecuteSqlRawAsync" | "QueryAsync" | "ExecuteAsync" | "execute" | "executemany", 0) => {
            Some("SqlQuery")
        }
        _ => None,
    };
    if let Some(n) = by_callee {
        return n;
    }
    let trimmed = value.trim();
    if trimmed.is_empty() {
        return "Unspecified";
    }
    let lower = trimmed.to_ascii_lowercase();
    if lower.contains("sql") || lower.contains("query") || lower.ends_with("stmt") {
        return "SqlQuery";
    }
    if lower.contains("connstr") || lower.contains("connectionstring") {
        return "ConnectionString";
    }
    if lower.contains("url") || lower.contains("uri") || lower.contains("endpoint") || lower.contains("route") {
        return "UrlOrRoute";
    }
    if lower.contains("filepath") || lower.ends_with("path") || lower.contains("filename") {
        return "FilePath";
    }
    if lower.contains("topic") || lower.contains("queue") || lower.contains("routingkey") {
        return "TopicOrQueue";
    }
    if lower.contains("secret") || lower.contains("apikey") || lower.contains("authheader") || lower.contains("bearer") {
        return "SecretOrHeader";
    }
    "Unspecified"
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
    let mut node = ExtractedNode::new(&sid, NodeKind::Scope, scope_name)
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
        .with_prop("statement_count", json!(statement_count))
        .with_prop("depth", json!(depth))
        .with_prop("loop_depth", json!(loop_depth))
        .with_prop("effective_loop_depth", json!(loop_depth))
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

/// Classifies a raw variable declaration matching C# `Layer3SyntacticParser.PopulateMemberNodesFromRawVariables`.
/// Returns `Some(comma_joined_variable_type)` if the variable qualifies for `Member` materialization.
pub fn classify_raw_variable(
    name: &str,
    initializer: &str,
    scope: &str,
    is_constant: bool,
) -> Option<String> {
    let lower_name = name.to_ascii_lowercase();
    let lower_init = initializer.to_ascii_lowercase();

    let is_config_name = name.len() >= 3
        && (lower_name.contains("config")
            || lower_name.contains("setting")
            || lower_name.contains("cfg")
            || lower_name.contains("db_conn")
            || lower_name.contains("dbconn")
            || lower_name.contains("user")
            || lower_name.contains("pass")
            || lower_name.contains("token")
            || lower_name.contains("secret")
            || lower_name.contains("auth")
            || lower_name.contains("api_key")
            || lower_name.contains("apikey")
            || lower_name.contains("connection_string")
            || lower_name.contains("connectionstring")
            || contains_word_ci(&lower_name, "env")
            || contains_word_ci(&lower_name, "url")
            || contains_word_ci(&lower_name, "uri")
            || contains_word_ci(&lower_name, "port")
            || contains_word_ci(&lower_name, "host")
            || contains_word_ci(&lower_name, "key"));

    let is_config_init = initializer.len() >= 6
        && (lower_init.contains("process.env")
            || lower_init.contains("configuration[")
            || lower_init.contains("environment.getenvironmentvariable")
            || lower_init.contains("system.environment")
            || lower_init.contains("import.meta.env")
            || lower_init.contains("dotenv"));
    let is_config = is_config_name || is_config_init;

    let is_etl_name = name.len() >= 3
        && (contains_word_ci(&lower_name, "etl")
            || contains_word_ci(&lower_name, "sql")
            || contains_word_ci(&lower_name, "query")
            || contains_word_ci(&lower_name, "select")
            || contains_word_ci(&lower_name, "insert")
            || contains_word_ci(&lower_name, "upsert")
            || contains_word_ci(&lower_name, "schema")
            || contains_word_ci(&lower_name, "table")
            || contains_word_ci(&lower_name, "column")
            || contains_word_ci(&lower_name, "database")
            || contains_word_ci(&lower_name, "migration")
            || contains_word_ci(&lower_name, "extract")
            || contains_word_ci(&lower_name, "transform")
            || contains_word_ci(&lower_name, "load"));

    let is_sql_init = initializer.len() >= 6 && {
        let trimmed = lower_init
            .trim_start_matches(|c: char| {
                c.is_ascii_whitespace() || matches!(c, '@' | '$' | '"' | '\'' | '`')
            });
        let starts_word = |kw: &str| {
            trimmed.starts_with(kw)
                && trimmed
                    .as_bytes()
                    .get(kw.len())
                    .is_none_or(|b| !(b.is_ascii_alphanumeric() || *b == b'_'))
        };
        starts_word("select")
            || starts_word("insert")
            || starts_word("update")
            || starts_word("delete")
            || starts_word("merge")
            || ((starts_word("create") || starts_word("drop") || starts_word("alter"))
                && trimmed
                    .split_ascii_whitespace()
                    .nth(1)
                    .is_some_and(|w| w == "table"))
    };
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
    let target_prop = if url.trim().is_empty() {
        target.display_name
    } else {
        url.trim()
    };
    let scheme_lower = target.scheme.to_ascii_lowercase();
    let mut node = ExtractedNode::new(&eid, NodeKind::ExternalService, target.display_name)
        .with_path(rel_path)
        .with_file_path(rel_path)
        .with_prop("target", json!(target_prop))
        .with_prop("scheme", json!(scheme_lower))
        .with_prop("host", json!(target.host));
    if matches!(scheme_lower.as_str(), "dubbo" | "tri" | "grpc" | "ws" | "wss") {
        node = node.with_prop("protocol", json!(scheme_lower));
    }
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
            classify_call_literal_role_generic("np.where", "cond", false),
            CallLiteralRole::Business
        );
        assert_eq!(
            classify_call_literal_role_generic("numpy.where", "cond", false),
            CallLiteralRole::Business
        );
        assert_eq!(
            classify_call_literal_role_generic("torch.where", "cond", false),
            CallLiteralRole::Business
        );
        assert_eq!(
            classify_call_literal_role_generic("np.where(cond, a, b).astype", "int", false),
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
}
