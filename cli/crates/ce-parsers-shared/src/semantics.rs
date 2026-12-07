//! Declarative `SemanticExtension` engine shared across all language parsers.
//!
//! Mirrors C# `ISemanticExtension` and `DeclarativeSemanticExtension`:
//! language parsers collect lightweight zero-copy `CallSite` and `DecoratorSite` events
//! during their single Tree-sitter walk, and `ExtensionRegistry` evaluates all matching
//! framework/library extensions (DBs, ORMs, HTTP clients, queues, cloud SDKs, web frameworks)
//! in O(1) indexed lookup time.

use ce_ontology::{NodeKind, RelationshipKind};
use rustc_hash::{FxHashMap, FxHashSet};
use serde_json::json;

use crate::ast_common::{emit_external_service_call, normalize_http_route};
use crate::sql::{extract_sql_called_procedures, extract_sql_table_ops, looks_like_sql};
use crate::ids;
use crate::ir::{ExtractedEdge, ExtractedNode, ParsedFile};
pub use crate::semantics_structural::{
    BaseTypeRule, BaseTypeSite, BaseTypeTarget, DecoratorAction, DecoratorRule, EntitySetRule,
    FileSemantics, MemberTypeSite, MethodConventionRule, MethodSite,
};

/// Extracted argument value at a call or decorator site.
#[derive(Debug, Clone)]
pub struct CallArg<'a> {
    pub raw: &'a str,
    pub string_value: Option<String>,
    pub is_numeric: bool,
}

/// Lightweight call-site record emitted by any language parser during its single AST pass.
#[derive(Debug, Clone)]
pub struct CallSite<'a> {
    /// Receiver expression before `.` / `::` (e.g. `"this.redis"`, `"axios"`, `"env.DB"`).
    pub receiver: &'a str,
    /// Method or function name (e.g. `"hget"`, `"get"`, `"query"`, `"send"`).
    pub method: &'a str,
    /// Full callee text (e.g. `"this.redis.hget"`).
    pub full_callee: &'a str,
    /// Extracted positional arguments (first few).
    pub args: Vec<CallArg<'a>>,
    /// 1-based line number.
    pub line: u32,
    /// 1-based column number.
    pub col: u32,
    /// Enclosing function/method/file node ID.
    pub enclosing_id: String,
}

/// Lightweight decorator / attribute record emitted during the AST pass.
#[derive(Debug, Clone, Default)]
pub struct DecoratorSite<'a> {
    pub name: &'a str,
    pub args: Vec<CallArg<'a>>,
    pub line: u32,
    pub owner_id: String,
    pub target_id: String,
    pub target_name: String,
    pub class_route_prefix: String,
    pub is_type_level: bool,
}

/// File-level context passed to semantic extensions.
pub struct SemanticContext<'a> {
    pub file_path: &'a str,
    pub project_name: &'a str,
    pub imports: &'a [String],
    pub is_test: bool,
}

impl<'a> SemanticContext<'a> {
    /// Returns `true` if any file import matches one of `patterns` (supports trailing `*` wildcard).
    pub fn matches_any_pattern(&self, patterns: &[&str]) -> bool {
        if patterns.is_empty() {
            return true;
        }
        for imp in self.imports {
            let imp_lower = imp.to_ascii_lowercase();
            for pat in patterns {
                let p = pat.to_ascii_lowercase();
                if let Some(prefix) = p.strip_suffix('*') {
                    if imp_lower.starts_with(prefix) || imp_lower.contains(prefix) {
                        return true;
                    }
                } else if imp_lower == p
                    || imp_lower.starts_with(&format!("{p}/"))
                    || imp_lower.starts_with(&format!("{p}."))
                    || imp_lower.ends_with(&format!("/{p}"))
                {
                    return true;
                }
            }
        }
        false
    }
}

/// Declarative rule matching a database / key-value / cache / analytics store call.
#[derive(Debug, Clone)]
pub struct DataStoreRule {
    pub methods: &'static [&'static str],
    pub receiver_hints: &'static [&'static str],
    pub db_engine: &'static str,
    pub static_target: Option<&'static str>,
    pub is_write_methods: &'static [&'static str],
    pub emit_query: bool,
    pub emit_dataset: bool,
}

/// Declarative rule matching a message broker publish or subscribe call.
#[derive(Debug, Clone)]
pub struct MessagingRule {
    pub broker: &'static str,
    pub publish_methods: &'static [&'static str],
    pub subscribe_methods: &'static [&'static str],
    pub receiver_hints: &'static [&'static str],
    pub topic_arg_index: usize,
    pub static_topic: Option<&'static str>,
}

/// Declarative rule matching an outbound HTTP / RPC / external service call.
#[derive(Debug, Clone)]
pub struct OutboundHttpRule {
    pub methods: &'static [&'static str],
    pub receiver_hints: &'static [&'static str],
    pub url_arg_index: usize,
    pub service_label: &'static str,
}

/// Declarative rule matching a SQL sink call (e.g. `query`, `execute`, `raw`).
#[derive(Debug, Clone)]
pub struct SqlSinkRule {
    pub methods: &'static [&'static str],
    pub receiver_hints: &'static [&'static str],
    pub db_engine: &'static str,
    pub require_sql_text: bool,
}

/// Declarative rule matching an HTTP server route registration call.
#[derive(Debug, Clone)]
pub struct HttpRouteRule {
    pub methods: &'static [&'static str],
    pub receiver_hints: &'static [&'static str],
    pub route_arg_index: usize,
}

/// Declarative semantic extension definition (1-to-1 with C# `DeclarativeSemanticExtension`).
#[derive(Debug, Clone)]
pub struct DeclarativeExtension {
    pub id: &'static str,
    pub name: &'static str,
    pub supported_patterns: &'static [&'static str],
    pub is_built_in: bool,
    pub data_store_rules: &'static [DataStoreRule],
    pub messaging_rules: &'static [MessagingRule],
    pub outbound_http_rules: &'static [OutboundHttpRule],
    pub sql_sink_rules: &'static [SqlSinkRule],
    pub http_route_rules: &'static [HttpRouteRule],
    pub entity_set_rules: &'static [EntitySetRule],
    pub base_type_rules: &'static [BaseTypeRule],
    pub decorator_rules: &'static [DecoratorRule],
    pub method_convention_rules: &'static [MethodConventionRule],
}

impl DeclarativeExtension {
    pub const EMPTY: Self = Self {
        id: "",
        name: "",
        supported_patterns: &[],
        is_built_in: false,
        data_store_rules: &[],
        messaging_rules: &[],
        outbound_http_rules: &[],
        sql_sink_rules: &[],
        http_route_rules: &[],
        entity_set_rules: &[],
        base_type_rules: &[],
        decorator_rules: &[],
        method_convention_rules: &[],
    };
}

/// Indexed registry of `DeclarativeExtension`s for fast O(1) method-name dispatch.
pub struct ExtensionRegistry {
    extensions: Vec<DeclarativeExtension>,
    /// method_lower -> indices into `extensions`
    method_index: FxHashMap<String, Vec<usize>>,
}

impl ExtensionRegistry {
    pub fn new(extensions: Vec<DeclarativeExtension>) -> Self {
        let mut method_index: FxHashMap<String, Vec<usize>> = FxHashMap::default();
        for (idx, ext) in extensions.iter().enumerate() {
            let mut seen: FxHashSet<String> = FxHashSet::default();
            let mut register = |m: &str| {
                let lower = m.to_ascii_lowercase();
                if seen.insert(lower.clone()) {
                    method_index.entry(lower).or_default().push(idx);
                }
            };
            for r in ext.data_store_rules {
                for m in r.methods {
                    register(m);
                }
            }
            for r in ext.messaging_rules {
                for m in r.publish_methods {
                    register(m);
                }
                for m in r.subscribe_methods {
                    register(m);
                }
            }
            for r in ext.outbound_http_rules {
                for m in r.methods {
                    register(m);
                }
            }
            for r in ext.sql_sink_rules {
                for m in r.methods {
                    register(m);
                }
            }
            for r in ext.http_route_rules {
                for m in r.methods {
                    register(m);
                }
            }
        }
        Self {
            extensions,
            method_index,
        }
    }

    pub fn len(&self) -> usize {
        self.extensions.len()
    }

    pub fn is_empty(&self) -> bool {
        self.extensions.is_empty()
    }

    /// Evaluates all matching extensions against full file semantic sites
    /// (member types, base types, decorators, method conventions, and calls).
    pub fn apply(
        &self,
        sem: &FileSemantics<'_>,
        ctx: &SemanticContext<'_>,
        pf: &mut ParsedFile,
    ) {
        let active: Vec<bool> = self
            .extensions
            .iter()
            .map(|ext| ext.is_built_in || ctx.matches_any_pattern(ext.supported_patterns))
            .collect();

        let mut seen_tables: FxHashSet<String> = FxHashSet::default();
        let mut seen_endpoints: FxHashSet<String> = FxHashSet::default();

        let known_entity_sets = crate::semantics_structural::apply_entity_set_members(
            &self.extensions,
            &active,
            &sem.member_types,
            ctx,
            pf,
            &mut seen_tables,
        );
        let rpc_services = crate::semantics_structural::apply_base_type_rules(
            &self.extensions,
            &active,
            &sem.base_types,
            ctx,
            pf,
            &mut seen_tables,
            &mut seen_endpoints,
        );
        crate::semantics_structural::apply_decorator_rules(
            &self.extensions,
            &active,
            &sem.decorators,
            ctx,
            pf,
            &mut seen_tables,
            &mut seen_endpoints,
        );
        crate::semantics_structural::apply_method_convention_rules(
            &self.extensions,
            &active,
            &sem.methods,
            &rpc_services,
            ctx,
            pf,
            &mut seen_endpoints,
        );
        crate::semantics_structural::apply_entity_set_calls(
            &self.extensions,
            &active,
            &sem.calls,
            &known_entity_sets,
            ctx,
            pf,
            &mut seen_tables,
        );
        self.apply_calls_with_active(&sem.calls, &active, ctx, pf);
    }

    /// Evaluates all matching extensions against `calls` in a single indexed pass.
    pub fn apply_calls(
        &self,
        calls: &[CallSite<'_>],
        ctx: &SemanticContext<'_>,
        pf: &mut ParsedFile,
    ) {
        if ctx.is_test || calls.is_empty() {
            return;
        }

        // Precompute which extensions are active for this file's imports.
        let active: Vec<bool> = self
            .extensions
            .iter()
            .map(|ext| ext.is_built_in || ctx.matches_any_pattern(ext.supported_patterns))
            .collect();

        self.apply_calls_with_active(calls, &active, ctx, pf);
    }

    fn apply_calls_with_active(
        &self,
        calls: &[CallSite<'_>],
        active: &[bool],
        ctx: &SemanticContext<'_>,
        pf: &mut ParsedFile,
    ) {
        if ctx.is_test || calls.is_empty() {
            return;
        }

        let mut query_seq: usize = 0;

        for call in calls {
            let method_lower = call.method.to_ascii_lowercase();
            let Some(ext_indices) = self.method_index.get(&method_lower) else {
                continue;
            };
            let recv_lower = call.receiver.to_ascii_lowercase();

            for &ext_idx in ext_indices {
                if !active[ext_idx] {
                    continue;
                }
                let ext = &self.extensions[ext_idx];
                apply_data_store_rules(ext, call, &recv_lower, ctx, pf, &mut query_seq);
                apply_sql_sink_rules(ext, call, &recv_lower, ctx, pf, &mut query_seq);
                apply_messaging_rules(ext, call, &recv_lower, pf);
                apply_outbound_http_rules(ext, call, &recv_lower, ctx, pf);
                apply_http_route_rules(ext, call, ctx, pf);
            }
        }
    }
}

fn apply_data_store_rules(
    ext: &DeclarativeExtension,
    call: &CallSite<'_>,
    recv_lower: &str,
    ctx: &SemanticContext<'_>,
    pf: &mut ParsedFile,
    query_seq: &mut usize,
) {
    for rule in ext.data_store_rules {
        if !rule.methods.iter().any(|m| m.eq_ignore_ascii_case(call.method)) {
            continue;
        }
        if !rule.receiver_hints.is_empty() && !receiver_matches(recv_lower, rule.receiver_hints) {
            continue;
        }

        let db_name = rule.static_target.unwrap_or(rule.db_engine);
        let db_id = ids::database_id(rule.db_engine, db_name);
        pf.add_node(
            ExtractedNode::new(&db_id, NodeKind::Database, db_name)
                .with_prop("engine", json!(rule.db_engine))
                .with_prop("extension", json!(ext.id)),
        );
        pf.add_edge(ExtractedEdge::new(
            &call.enclosing_id,
            &db_id,
            RelationshipKind::UsesDb,
        ));

        if rule.emit_dataset {
            maybe_emit_dataset_node(call, rule.db_engine, &db_id, pf);
        }
        if rule.emit_query {
            *query_seq += 1;
            emit_datastore_query_node(ext, call, rule.db_engine, ctx.file_path, *query_seq, pf);
        }

        let is_write = rule
            .is_write_methods
            .iter()
            .any(|m| m.eq_ignore_ascii_case(call.method));
        emit_inline_sql_procedures_and_tables(call, is_write, ctx.file_path, pf);
    }
}

fn maybe_emit_dataset_node(
    call: &CallSite<'_>,
    db_engine: &str,
    db_id: &str,
    pf: &mut ParsedFile,
) {
    let Some(ds_name) = call
        .args
        .first()
        .and_then(|a| a.string_value.as_deref())
        .filter(|s| !s.is_empty() && s.len() <= 80)
    else {
        return;
    };
    let ds_id = format!(
        "ws:ds:{}:{}",
        db_engine.to_ascii_lowercase(),
        ds_name.to_ascii_lowercase()
    );
    pf.add_node(
        ExtractedNode::new(&ds_id, NodeKind::DataSet, ds_name).with_prop("engine", json!(db_engine)),
    );
    pf.add_edge(ExtractedEdge::new(db_id, &ds_id, RelationshipKind::Contains));
}

fn emit_datastore_query_node(
    ext: &DeclarativeExtension,
    call: &CallSite<'_>,
    db_engine: &str,
    file_path: &str,
    seq: usize,
    pf: &mut ParsedFile,
) {
    let q_name = format!("{}: {}", ext.name, call.full_callee);
    let q_id = ids::query_id(file_path, &format!("{}_{}_{}", ext.id, call.line, seq));
    pf.add_node(
        ExtractedNode::new(&q_id, NodeKind::Query, &q_name)
            .with_path(file_path)
            .with_file_path(file_path)
            .with_prop("engine", json!(db_engine))
            .with_prop("method", json!(call.method))
            .with_prop("start_line", json!(call.line)),
    );
    pf.add_edge(ExtractedEdge::new(
        &call.enclosing_id,
        &q_id,
        RelationshipKind::QueriesDb,
    ));
}

fn emit_inline_sql_procedures_and_tables(
    call: &CallSite<'_>,
    force_write: bool,
    file_path: &str,
    pf: &mut ParsedFile,
) {
    if let Some(first_arg) = call.args.first() {
        let candidate = first_arg.string_value.as_deref().unwrap_or(first_arg.raw);
        emit_called_procedures(candidate, &call.enclosing_id, pf);
    }
    if let Some(first_str) = call
        .args
        .first()
        .and_then(|a| a.string_value.as_deref())
        .filter(|s| looks_like_sql(s))
    {
        emit_sql_table_edges(first_str, force_write, file_path, &call.enclosing_id, pf);
    }
}

fn emit_sql_table_edges(
    sql: &str,
    force_write: bool,
    file_path: &str,
    enclosing_id: &str,
    pf: &mut ParsedFile,
) {
    for op in extract_sql_table_ops(sql) {
        let tid = ids::table_id(&op.table_name);
        pf.add_node(
            ExtractedNode::new(&tid, NodeKind::Table, &op.table_name)
                .with_path(file_path)
                .with_file_path(file_path),
        );
        let rel = if op.is_write || force_write {
            RelationshipKind::WritesTo
        } else {
            RelationshipKind::ReadsFrom
        };
        pf.add_edge(ExtractedEdge::new(enclosing_id, &tid, rel));
    }
}

fn emit_called_procedures(sql: &str, enclosing_id: &str, pf: &mut ParsedFile) {
    for proc_name in extract_sql_called_procedures(sql) {
        let pid = format!("ws:proc:{}", proc_name.to_ascii_lowercase());
        pf.add_node(ExtractedNode::new(&pid, NodeKind::Procedure, &proc_name));
        pf.add_edge(ExtractedEdge::new(
            enclosing_id,
            &pid,
            RelationshipKind::Calls,
        ));
    }
}

fn apply_sql_sink_rules(
    ext: &DeclarativeExtension,
    call: &CallSite<'_>,
    recv_lower: &str,
    ctx: &SemanticContext<'_>,
    pf: &mut ParsedFile,
    query_seq: &mut usize,
) {
    for rule in ext.sql_sink_rules {
        if !rule.methods.iter().any(|m| m.eq_ignore_ascii_case(call.method)) {
            continue;
        }
        if !rule.receiver_hints.is_empty() && !receiver_matches(recv_lower, rule.receiver_hints) {
            continue;
        }
        let first_raw_str = call
            .args
            .iter()
            .take(2)
            .find_map(|a| a.string_value.as_deref().map(str::trim).filter(|s| !s.is_empty()));
        let sql_text = first_raw_str.filter(|s| looks_like_sql(s));
        if rule.require_sql_text && sql_text.is_none() {
            continue;
        }
        *query_seq += 1;
        let q_id = ids::query_id(ctx.file_path, &format!("sql_{}_{}", call.line, *query_seq));
        let q_name = format_sink_query_name(rule.db_engine, sql_text, first_raw_str);
        let mut q_node = ExtractedNode::new(&q_id, NodeKind::Query, &q_name)
            .with_path(ctx.file_path)
            .with_file_path(ctx.file_path)
            .with_prop("engine", json!(rule.db_engine))
            .with_prop("start_line", json!(call.line));
        if let Some(sql) = sql_text {
            q_node = q_node
                .with_prop("line", json!(call.line))
                .with_prop("raw_sql", json!(sql));
            emit_sql_table_edges(sql, false, ctx.file_path, &call.enclosing_id, pf);
            emit_called_procedures(sql, &call.enclosing_id, pf);
        }
        pf.add_node(q_node);
        pf.add_edge(ExtractedEdge::new(
            &call.enclosing_id,
            &q_id,
            RelationshipKind::QueriesDb,
        ));
    }
}

fn format_sink_query_name(
    db_engine: &str,
    sql_text: Option<&str>,
    first_raw_str: Option<&str>,
) -> String {
    if let Some(sql) = sql_text {
        crate::format_sql_query_name(sql)
    } else if let Some(raw_str) = first_raw_str {
        format!("{db_engine} Query: {raw_str}")
    } else {
        format!("{db_engine} Query")
    }
}

fn apply_messaging_rules(
    ext: &DeclarativeExtension,
    call: &CallSite<'_>,
    recv_lower: &str,
    pf: &mut ParsedFile,
) {
    for rule in ext.messaging_rules {
        let is_pub = rule
            .publish_methods
            .iter()
            .any(|m| m.eq_ignore_ascii_case(call.method));
        let is_sub = rule
            .subscribe_methods
            .iter()
            .any(|m| m.eq_ignore_ascii_case(call.method));
        if (!is_pub && !is_sub)
            || (!rule.receiver_hints.is_empty() && !receiver_matches(recv_lower, rule.receiver_hints))
        {
            continue;
        }
        let Some(topic) = call
            .args
            .get(rule.topic_arg_index)
            .and_then(|a| a.string_value.as_deref())
            .filter(|s| !s.is_empty())
            .or(rule.static_topic)
        else {
            continue;
        };
        let tid = ids::topic_id(rule.broker, topic);
        pf.add_node(
            ExtractedNode::new(&tid, NodeKind::Topic, topic).with_prop("broker", json!(rule.broker)),
        );
        let rel = if is_pub {
            RelationshipKind::Publishes
        } else {
            RelationshipKind::Consumes
        };
        pf.add_edge(ExtractedEdge::new(&call.enclosing_id, &tid, rel));
    }
}

fn apply_outbound_http_rules(
    ext: &DeclarativeExtension,
    call: &CallSite<'_>,
    recv_lower: &str,
    ctx: &SemanticContext<'_>,
    pf: &mut ParsedFile,
) {
    for rule in ext.outbound_http_rules {
        if !rule.methods.iter().any(|m| m.eq_ignore_ascii_case(call.method)) {
            continue;
        }
        if rule.receiver_hints.is_empty() {
            if call.method.eq_ignore_ascii_case("fetch")
                && !recv_lower.is_empty()
                && !matches!(recv_lower, "window" | "globalthis" | "self" | "undici")
            {
                continue;
            }
        } else if !receiver_matches(recv_lower, rule.receiver_hints) {
            continue;
        }
        let arg0_str = call
            .args
            .get(rule.url_arg_index)
            .and_then(|a| a.string_value.as_deref())
            .or_else(|| call.args.get(rule.url_arg_index).map(|a| a.raw))
            .unwrap_or("")
            .trim()
            .trim_matches(|c| matches!(c, '"' | '\'' | '`'));

        // Support `(verb, url, ...)` signatures such as `request('PATCH', url)` or `requestWithRetry('DELETE', routeKey)`
        let (http_method, url) = if call.args.len() > rule.url_arg_index + 1
            && let Some(v) = ce_ontology::EndpointVerb::from_token_ci(arg0_str)
            && v != ce_ontology::EndpointVerb::Any
        {
            let second = call
                .args
                .get(rule.url_arg_index + 1)
                .and_then(|a| a.string_value.as_deref())
                .or_else(|| call.args.get(rule.url_arg_index + 1).map(|a| a.raw))
                .unwrap_or("")
                .trim()
                .trim_matches(|c| matches!(c, '"' | '\'' | '`'));
            (v.as_str(), second)
        } else {
            (infer_http_method(call.method), arg0_str)
        };

        if url.is_empty() {
            continue;
        }
        let svc_name = extract_service_name_from_url(url, rule.service_label);
        emit_external_service_call(
            pf,
            ctx.file_path,
            &call.enclosing_id,
            &svc_name,
            http_method,
            url,
            call.line,
        );
    }
}

fn apply_http_route_rules(
    ext: &DeclarativeExtension,
    call: &CallSite<'_>,
    ctx: &SemanticContext<'_>,
    pf: &mut ParsedFile,
) {
    for rule in ext.http_route_rules {
        if !rule.methods.iter().any(|m| m.eq_ignore_ascii_case(call.method)) {
            continue;
        }
        let Some(route_raw) = call
            .args
            .get(rule.route_arg_index)
            .and_then(|a| a.string_value.as_deref())
            .filter(|s| s.starts_with('/') || s.contains(':'))
        else {
            continue;
        };
        let http_method = infer_http_method(call.method);
        let route = normalize_http_route("", route_raw);
        let ep_id = ids::endpoint_id(ctx.project_name, http_method, &route);
        pf.add_node(
            ExtractedNode::new(&ep_id, NodeKind::Endpoint, format!("{http_method}:{route}"))
                .with_path(ctx.file_path)
                .with_file_path(ctx.file_path)
                .with_prop("http_method", json!(http_method))
                .with_prop("route", json!(route))
                .with_prop("framework", json!(ext.id))
                .with_prop("line", json!(call.line)),
        );
        pf.add_edge(ExtractedEdge::new(
            &call.enclosing_id,
            &ep_id,
            RelationshipKind::Exposes,
        ));
    }
}

fn receiver_matches(recv_lower: &str, hints: &[&str]) -> bool {
    if hints.is_empty() {
        return true;
    }
    hints
        .iter()
        .any(|h| recv_lower.contains(&h.to_ascii_lowercase()))
}

fn infer_http_method(method: &str) -> &'static str {
    let lower = method.to_ascii_lowercase();
    let stem = lower
        .strip_suffix("async")
        .or_else(|| lower.strip_prefix("map"))
        .unwrap_or(lower.as_str());
    if stem == "del" {
        return ce_ontology::EndpointVerb::Delete.as_str();
    }
    match ce_ontology::EndpointVerb::from_token_ci(stem) {
        Some(
            v @ (ce_ontology::EndpointVerb::Get
            | ce_ontology::EndpointVerb::Post
            | ce_ontology::EndpointVerb::Put
            | ce_ontology::EndpointVerb::Delete
            | ce_ontology::EndpointVerb::Patch
            | ce_ontology::EndpointVerb::Head
            | ce_ontology::EndpointVerb::Options),
        ) => v.as_str(),
        _ => "REQUEST",
    }
}

fn extract_service_name_from_url(url: &str, fallback: &str) -> String {
    let trimmed = url.trim().trim_matches(|c| matches!(c, '"' | '\'' | '`'));
    if let Some(parsed) = crate::uri::parse_uri(trimmed) {
        return match parsed.port {
            Some(port) => format!("{}:{port}", parsed.host),
            None => parsed.host.to_owned(),
        };
    }
    let path_part = strip_leading_template_var(trimmed);
    if path_part.starts_with('/') && path_part.len() <= 120 {
        let candidate = format!("{fallback}:{path_part}");
        if crate::uri::parse_service_target(&candidate, "").is_some() {
            return candidate;
        }
        return format!("http-route:{path_part}");
    }
    if let Some(concat_path) = extract_concat_route_suffix(trimmed) {
        return format!("http-route:{concat_path}");
    }
    if is_symbolic_url_expr(trimmed) {
        return format!("http-symbol:{trimmed}");
    }
    fallback.to_owned()
}

fn extract_concat_route_suffix(s: &str) -> Option<&str> {
    if !s.contains('+') {
        return None;
    }
    let rhs = s.rsplit('+').next()?.trim();
    let unquoted = rhs.trim_matches(|c| matches!(c, '"' | '\'' | '`'));
    if unquoted.starts_with('/') && unquoted.len() <= 120 && !unquoted.contains(' ') {
        Some(unquoted)
    } else {
        None
    }
}

fn is_symbolic_url_expr(s: &str) -> bool {
    s.len() >= 3
        && s.len() <= 96
        && s.as_bytes()[0].is_ascii_alphabetic()
        && !matches!(s, "true" | "false" | "null" | "undefined")
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.'))
}

fn strip_leading_template_var(s: &str) -> &str {
    if let Some(rest) = s.strip_prefix("${") {
        let mut depth = 1usize;
        for (idx, b) in rest.bytes().enumerate() {
            match b {
                b'{' => depth += 1,
                b'}' => {
                    depth -= 1;
                    if depth == 0 {
                        return &rest[idx + 1..];
                    }
                }
                _ => {}
            }
        }
        s
    } else if let Some(rest) = s.strip_prefix('{') {
        match rest.find('}') {
            Some(i) => &rest[i + 1..],
            None => s,
        }
    } else {
        s
    }
}
