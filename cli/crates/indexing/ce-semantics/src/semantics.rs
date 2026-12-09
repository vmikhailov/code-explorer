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

use crate::ast_common::{
    emit_external_service_call, emit_unresolved_external_service_call, normalize_http_route,
};
use crate::sql::{extract_sql_called_procedures, looks_like_sql};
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
    pub project_packages: &'a [String],
    pub is_test: bool,
}

impl<'a> SemanticContext<'a> {
    /// Returns `true` if any file import matches one of `patterns`
    /// (supports `*inner*`, `prefix*`, `*suffix`, and segment matches, matching C# `SemanticExtensionRegistry`).
    pub fn matches_any_pattern(&self, patterns: &[&str]) -> bool {
        Self::slice_matches_patterns(self.imports, patterns)
    }

    pub fn matches_any_file_or_project_pattern(&self, patterns: &[&str]) -> bool {
        Self::slice_matches_patterns(self.imports, patterns)
            || Self::slice_matches_patterns(self.project_packages, patterns)
    }

    pub fn single_import_matches_patterns(imp: &str, patterns: &[&str]) -> bool {
        if patterns.is_empty() {
            return true;
        }
        let imp_lower = imp.to_ascii_lowercase().replace('\\', "/");
        for pat in patterns {
            let p = pat.to_ascii_lowercase();
            if p.starts_with('*') && p.ends_with('*') && p.len() > 2 {
                let inner = &p[1..p.len() - 1];
                if imp_lower.contains(inner) {
                    return true;
                }
            } else if let Some(prefix) = p.strip_suffix('*') {
                let prefix = prefix.trim_end_matches('/');
                if imp_lower.starts_with(prefix) || imp_lower.contains(&format!("/{prefix}")) {
                    return true;
                }
            } else if let Some(suffix) = p.strip_prefix('*') {
                if imp_lower.ends_with(suffix) {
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
        false
    }

    fn slice_matches_patterns(items: &[String], patterns: &[&str]) -> bool {
        if patterns.is_empty() {
            return true;
        }
        items
            .iter()
            .any(|imp| Self::single_import_matches_patterns(imp, patterns))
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

/// Declarative rule matching an external runtime/library capability call (`ApiInUse` + `CALLS`).
#[derive(Debug, Clone)]
pub struct ApiCapabilityRule {
    pub methods: &'static [&'static str],
    /// Exact receiver leaf names (case-insensitive, after `::` or `.`); empty allows any receiver.
    pub receiver_hints: &'static [&'static str],
    pub require_receiver: bool,
    pub require_empty_args: bool,
    pub qualify_with_receiver: bool,
    pub capability: &'static str,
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
    pub api_capability_rules: &'static [ApiCapabilityRule],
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
        api_capability_rules: &[],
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
            for r in ext.api_capability_rules {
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

    #[inline]
    pub fn extensions(&self) -> &[DeclarativeExtension] {
        &self.extensions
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
        let db_rank = self.compute_db_rank(ctx, &pf.language);
        self.apply_calls_with_active(&sem.calls, &active, &db_rank, ctx, pf);
    }

    /// Evaluates all matching extensions against `calls` in a single indexed pass.
    pub fn apply_calls(
        &self,
        calls: &[CallSite<'_>],
        ctx: &SemanticContext<'_>,
        pf: &mut ParsedFile,
    ) {
        if calls.is_empty() {
            return;
        }

        let file_active: Vec<bool> = self
            .extensions
            .iter()
            .map(|ext| ext.is_built_in || ctx.matches_any_pattern(ext.supported_patterns))
            .collect();
        let db_rank = self.compute_db_rank(ctx, &pf.language);

        self.apply_calls_with_active(calls, &file_active, &db_rank, ctx, pf);
    }

    fn compute_db_rank(&self, ctx: &SemanticContext<'_>, language: &str) -> Vec<usize> {
        let mut db_order: Vec<usize> = Vec::new();
        let mut db_seen = vec![false; self.extensions.len()];
        for (idx, ext) in self.extensions.iter().enumerate() {
            if ext.is_built_in {
                db_seen[idx] = true;
                db_order.push(idx);
            }
        }
        let is_ts_js = matches!(language, "typescript" | "javascript");
        let proj_slice: &[String] = if is_ts_js { ctx.project_packages } else { &[] };
        for pkg in proj_slice.iter().chain(ctx.imports.iter()) {
            for (idx, ext) in self.extensions.iter().enumerate() {
                if !db_seen[idx]
                    && !ext.supported_patterns.is_empty()
                    && SemanticContext::single_import_matches_patterns(pkg, ext.supported_patterns)
                {
                    db_seen[idx] = true;
                    db_order.push(idx);
                }
            }
        }
        let mut db_rank = vec![usize::MAX; self.extensions.len()];
        for (rank, &idx) in db_order.iter().enumerate() {
            db_rank[idx] = rank;
        }
        db_rank
    }

    fn apply_calls_with_active(
        &self,
        calls: &[CallSite<'_>],
        file_active: &[bool],
        db_rank: &[usize],
        ctx: &SemanticContext<'_>,
        pf: &mut ParsedFile,
    ) {
        if calls.is_empty() {
            return;
        }

        let mut query_seq: usize = 0;

        for call in calls {
            let method_lower = call.method.to_ascii_lowercase();
            let Some(ext_indices) = self.method_index.get(&method_lower) else {
                continue;
            };
            let recv_lower = call.receiver.to_ascii_lowercase();

            // 1. Evaluate DB/SQL/Query rules in exact C# `FusedDeclarativeSemanticExtension` order:
            //    `CustomAstRules` extensions (ORMs, Redis, BigQuery, ClickHouse) run before pure
            //    `SqlSinkRules` extensions (`postgres`, `mysql`, `sqlite`), ordered by injection rank.
            let mut ordered_db_exts: Vec<usize> = ext_indices
                .iter()
                .copied()
                .filter(|&i| db_rank[i] != usize::MAX)
                .collect();
            ordered_db_exts.sort_unstable_by_key(|&i| {
                let is_pure_sql_sink = self.extensions[i].data_store_rules.is_empty()
                    && !self.extensions[i].sql_sink_rules.is_empty();
                (u8::from(is_pure_sql_sink), db_rank[i])
            });

            let mut call_query_emitted = false;
            for ext_idx in ordered_db_exts {
                let ext = &self.extensions[ext_idx];
                let is_file_act = file_active[ext_idx];
                if !call_query_emitted {
                    let sql_emitted =
                        apply_sql_sink_rules(ext, call, &recv_lower, ctx, pf, &mut query_seq);
                    if sql_emitted {
                        call_query_emitted = true;
                    }
                    let ds_q = apply_data_store_rules(
                        ext,
                        call,
                        &recv_lower,
                        ctx,
                        pf,
                        &mut query_seq,
                        call_query_emitted,
                        is_file_act,
                    );
                    if ds_q {
                        call_query_emitted = true;
                    }
                }
            }

            if ctx.is_test {
                continue;
            }

            // 2. Non-DB semantic rules (messaging, outbound HTTP, HTTP routes) remain gated on file_active;
            //    API capability rules also activate when the crate/package is declared at project level.
            for &ext_idx in ext_indices {
                let ext = &self.extensions[ext_idx];
                if file_active[ext_idx] {
                    apply_messaging_rules(ext, call, &recv_lower, pf);
                    apply_outbound_http_rules(ext, call, &recv_lower, ctx, pf);
                    apply_http_route_rules(ext, call, &recv_lower, ctx, pf);
                }
                if !ext.api_capability_rules.is_empty()
                    && (file_active[ext_idx]
                        || ctx.matches_any_file_or_project_pattern(ext.supported_patterns))
                {
                    apply_api_capability_rules(ext, call, pf);
                }
            }
        }
    }
}

fn apply_api_capability_rules(
    ext: &DeclarativeExtension,
    call: &CallSite<'_>,
    pf: &mut ParsedFile,
) {
    let recv = call.receiver.trim();
    let recv_leaf = recv
        .rsplit("::")
        .next()
        .unwrap_or(recv)
        .rsplit('.')
        .next()
        .unwrap_or(recv)
        .trim();

    for rule in ext.api_capability_rules {
        if !rule.methods.contains(&call.method) {
            continue;
        }
        if rule.require_receiver && recv_leaf.is_empty() {
            continue;
        }
        if rule.require_empty_args && !call.args.is_empty() {
            continue;
        }
        if !rule.receiver_hints.is_empty()
            && !rule
                .receiver_hints
                .iter()
                .any(|h| recv_leaf.eq_ignore_ascii_case(h))
        {
            continue;
        }
        let api_name = if rule.qualify_with_receiver && !recv_leaf.is_empty() {
            format!("{recv_leaf}::{}", call.method)
        } else {
            call.method.to_owned()
        };
        let api_id = format!("api:{}:{api_name}", pf.language);
        pf.add_node(
            ExtractedNode::new(&api_id, NodeKind::ApiInUse, &api_name)
                .with_prop("target", api_name.as_str())
                .with_prop("protocol", rule.capability),
        );
        pf.add_edge(
            ExtractedEdge::new(&call.enclosing_id, &api_id, RelationshipKind::Calls)
                .with_prop("line", call.line),
        );
    }
}

fn datastore_requires_member_recv(ext_id: &str) -> bool {
    "redis|sequelize|bigquery|bigquery-go|clickhouse"
        .split('|')
        .any(|id| id == ext_id)
}

fn datastore_receiver_hint_ok(
    ext_id: &str,
    rule: &DataStoreRule,
    call: &CallSite<'_>,
    recv_lower: &str,
    ctx: &SemanticContext<'_>,
) -> bool {
    if rule.receiver_hints.is_empty() {
        return true;
    }
    if matches!(ext_id, "bigquery" | "clickhouse") {
        let exact_recv = call.receiver.trim();
        rule.receiver_hints.contains(&exact_recv)
    } else if ext_id == "redis" {
        receiver_matches(recv_lower, rule.receiver_hints)
            || (recv_lower.contains("client") && ctx.matches_any_pattern(&["redis", "ioredis"]))
    } else {
        receiver_matches(recv_lower, rule.receiver_hints)
    }
}

#[allow(clippy::too_many_arguments)]
fn apply_data_store_rules(
    ext: &DeclarativeExtension,
    call: &CallSite<'_>,
    recv_lower: &str,
    ctx: &SemanticContext<'_>,
    pf: &mut ParsedFile,
    query_seq: &mut usize,
    sql_emitted: bool,
    is_file_active: bool,
) -> bool {
    let mut emitted_ds_query = sql_emitted;
    let is_case_sensitive_ext = ext.id == "redis";
    if datastore_requires_member_recv(ext.id) && call.receiver.trim().is_empty() {
        return emitted_ds_query;
    }
    for rule in ext.data_store_rules {
        let method_ok = if is_case_sensitive_ext {
            rule.methods.contains(&call.method)
        } else {
            rule.methods.iter().any(|m| m.eq_ignore_ascii_case(call.method))
        };
        if !method_ok || !datastore_receiver_hint_ok(ext.id, rule, call, recv_lower, ctx) {
            continue;
        }

        if !ctx.is_test && is_file_active {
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
        }
        let is_write = rule
            .is_write_methods
            .iter()
            .any(|m| m.eq_ignore_ascii_case(call.method));
        if rule.emit_query && !emitted_ds_query {
            *query_seq += 1;
            emit_datastore_query_node(ext, call, rule.db_engine, is_write, ctx, *query_seq, pf);
            emitted_ds_query = true;
        }

        if !ctx.is_test {
            emit_inline_sql_procedures_and_tables(call, is_write, ctx.file_path, pf);
        }
    }
    emitted_ds_query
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
        .map(str::trim)
        .filter(|s| {
            !s.is_empty()
                && s.len() <= 80
                && !looks_like_sql(s)
                && !s.contains([' ', '\t', '\n', '\r', '(', ')', ';', ',', '\'', '"'])
        })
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

#[allow(clippy::too_many_arguments)]
fn emit_datastore_query_node(
    ext: &DeclarativeExtension,
    call: &CallSite<'_>,
    db_engine: &str,
    is_write: bool,
    ctx: &SemanticContext<'_>,
    seq: usize,
    pf: &mut ParsedFile,
) {
    let _ = seq;
    let file_path = ctx.file_path;
    let q_name = format_datastore_query_name(ext.id, ext.name, call, &pf.language);
    let q_id = ids::query_id(file_path, &q_name);
    let op = if is_write { "WRITE" } else { "READ" };
    let mut q_node = ExtractedNode::new(&q_id, NodeKind::Query, &q_name)
        .with_path(file_path)
        .with_file_path(file_path)
        .with_prop("engine", json!(db_engine))
        .with_prop("operation", json!(op))
        .with_prop("method", json!(call.method))
        .with_prop("start_line", json!(call.line));
    if ctx.is_test {
        q_node = q_node.with_prop("is_test", json!(true));
    }
    pf.add_node(q_node);
    pf.add_edge(ExtractedEdge::new(
        &call.enclosing_id,
        &q_id,
        RelationshipKind::QueriesDb,
    ));
}

fn format_clickhouse_query_name(call: &CallSite<'_>, is_go: bool) -> String {
    if is_go {
        if let Some(raw_s) = first_non_context_go_arg(call) {
            let clean = crate::sql::extractor::clean_nested_sql_query_text(raw_s);
            if looks_like_sql(raw_s) {
                return crate::format_sql_query_name(raw_s);
            }
            return format!("ClickHouse: {clean}");
        }
        format!("ClickHouse: {}", call.method)
    } else if call.method.eq_ignore_ascii_case("insert")
        && let Some(tbl) = extract_insert_table_arg(call)
    {
        format!("INSERT Query: INSERT INTO {tbl}")
    } else {
        "ClickHouse Query".to_owned()
    }
}

fn format_bigquery_query_name(call: &CallSite<'_>, recv_t: &str, is_go: bool) -> String {
    if is_go {
        if let Some(raw_s) = first_non_context_go_arg(call) {
            let clean = crate::sql::extractor::clean_nested_sql_query_text(raw_s);
            if looks_like_sql(raw_s) {
                return crate::format_sql_query_name(raw_s);
            }
            return format!("BigQuery: {clean}");
        }
        format!("BigQuery: {}", call.method)
    } else if matches!(call.method, "insert" | "load" | "extract")
        && let Some(tbl) = extract_bigquery_table_from_receiver(recv_t)
    {
        format!("INSERT Query: INSERT INTO {tbl}")
    } else {
        "BigQuery Query".to_owned()
    }
}

const DIRECT_SQL_EXT_IDS: &[&str] = &["pg", "postgres", "postgresql", "mysql"];
const ORM_OR_CACHE_EXT_IDS: &[&str] = &["sequelize", "redis"];
const BIGQUERY_EXT_IDS: &[&str] = &["bigquery", "bigquery-go"];
const EXT_ID_TYPEORM: &str = "typeorm";
const EXT_ID_CLICKHOUSE: &str = "clickhouse";
const LANG_GO: &str = "go";

fn format_datastore_query_name(
    ext_id: &str,
    ext_name: &str,
    call: &CallSite<'_>,
    language: &str,
) -> String {
    let recv_t = call.receiver.trim();
    let is_go = language == LANG_GO;
    if ORM_OR_CACHE_EXT_IDS.contains(&ext_id) {
        if recv_t.is_empty() {
            format!("{ext_name} Query")
        } else {
            format!("{ext_name}: {recv_t}.{}", call.method)
        }
    } else if ext_id == EXT_ID_TYPEORM {
        if recv_t.is_empty() {
            format!("TypeORM Query:{}", call.line)
        } else {
            format!("TypeORM: {recv_t}.{}:{}", call.method, call.line)
        }
    } else if ext_id == EXT_ID_CLICKHOUSE {
        format_clickhouse_query_name(call, is_go)
    } else if BIGQUERY_EXT_IDS.contains(&ext_id) {
        format_bigquery_query_name(call, recv_t, is_go)
    } else if DIRECT_SQL_EXT_IDS.contains(&ext_id) {
        format!("{ext_name} Query")
    } else {
        format!("{ext_name}: {}:{}", call.full_callee, call.line)
    }
}

fn first_non_context_go_arg<'a>(call: &'a CallSite<'a>) -> Option<&'a str> {
    call.args.iter().take(4).find_map(|a| {
        let s = a.string_value.as_deref()?.trim();
        (!s.is_empty()
            && !s.eq_ignore_ascii_case("ctx")
            && !s.to_ascii_lowercase().starts_with("context."))
        .then_some(s)
    })
}

fn extract_insert_table_arg(call: &CallSite<'_>) -> Option<String> {
    let a0 = call.args.first()?;
    let raw = a0.raw.trim();
    let tbl_raw = if raw.starts_with('{') {
        extract_named_prop_from_object_literal(raw, "table")?
    } else {
        a0.string_value.clone()?
    };
    let leaf = tbl_raw
        .rsplit('.')
        .next()
        .unwrap_or(&tbl_raw)
        .trim_matches(|c| matches!(c, '`' | '"' | '\'' | '[' | ']'))
        .trim();
    (!leaf.is_empty()).then(|| leaf.to_owned())
}

fn extract_bigquery_table_from_receiver(recv: &str) -> Option<String> {
    let idx = recv.find(".table(")?;
    let after = &recv[idx + 7..];
    let q = after.chars().next().filter(|c| matches!(c, '\'' | '"' | '`'))?;
    let end = after[1..].find(q)?;
    let tbl = after[1..1 + end].trim();
    (!tbl.is_empty()).then(|| tbl.to_owned())
}

fn extract_named_prop_from_object_literal(raw_obj: &str, key: &str) -> Option<String> {
    let mut rest = raw_obj;
    while let Some(idx) = rest.find(key) {
        let before_ok = idx == 0
            || !rest.as_bytes()[idx - 1].is_ascii_alphanumeric()
                && rest.as_bytes()[idx - 1] != b'_';
        let after = &rest[idx + key.len()..];
        let after_trim = after.trim_start();
        if before_ok && let Some(val) = after_trim.strip_prefix(':') {
            let val = val.trim_start();
            if let Some(q) = val.chars().next().filter(|c| matches!(c, '\'' | '"' | '`')) {
                let mut i = 1usize;
                let vb = val.as_bytes();
                while i < vb.len() {
                    if vb[i] == b'\\' && i + 1 < vb.len() {
                        i += 2;
                        continue;
                    }
                    if vb[i] == q as u8 {
                        return Some(val[1..i].trim().to_owned());
                    }
                    i += 1;
                }
            }
        }
        rest = after;
    }
    None
}

fn emit_inline_sql_procedures_and_tables(
    call: &CallSite<'_>,
    force_write: bool,
    file_path: &str,
    pf: &mut ParsedFile,
) {
    if let Some(first_arg) = call.args.first()
        && let Some(first_str) = first_arg.string_value.as_deref()
    {
        if !first_arg.raw.contains("${") {
            emit_called_procedures(first_str, &call.enclosing_id, pf);
        }
        if looks_like_sql(first_str) {
            emit_sql_table_edges(first_str, None, force_write, file_path, &call.enclosing_id, pf);
        }
    }
}

fn emit_sql_table_edges(
    sql: &str,
    engine_hint: Option<&str>,
    force_write: bool,
    file_path: &str,
    enclosing_id: &str,
    pf: &mut ParsedFile,
) {
    let valid_engine = engine_hint
        .and_then(ce_ontology::DatabaseEngineKind::from_label)
        .map(ce_ontology::DatabaseEngineKind::as_str);
    for op in crate::extract_sql_table_ops_nested(sql) {
        let tid = ids::table_id_with_schema(op.schema.as_deref(), &op.table_name);
        let mut tbl_node = ExtractedNode::new(&tid, NodeKind::Table, &op.table_name)
            .with_path(file_path)
            .with_file_path(file_path);
        if let Some(ref sch) = op.schema {
            tbl_node = tbl_node.with_prop("schema", json!(sch));
        }
        if let Some(eng) = valid_engine {
            tbl_node = tbl_node.with_prop("engine", json!(eng));
        }
        pf.add_node(tbl_node);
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

fn sql_sink_requires_member_recv(ext_id: &str) -> bool {
    "bigquery|bigquery-go|clickhouse|sequelize|typeorm"
        .split('|')
        .any(|id| id == ext_id)
}

fn extract_sql_sink_direct_arg<'a>(
    ext_id: &str,
    call: &'a CallSite<'a>,
    is_plain_sql_lit: &mut bool,
) -> Option<&'a str> {
    call.args.iter().take(3).find_map(|a| {
        let raw_t = a.raw.trim();
        if raw_t.eq_ignore_ascii_case("ctx")
            || raw_t.to_ascii_lowercase().starts_with("context.")
        {
            return None;
        }
        let is_inline_lit = raw_t.starts_with('\'')
            || raw_t.starts_with('"')
            || raw_t.starts_with('`')
            || raw_t.starts_with("r\"")
            || raw_t.starts_with("r#")
            || raw_t.starts_with("@\"");
        if is_inline_lit {
            if let Some(sv) = a.string_value.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
                *is_plain_sql_lit = true;
                return Some(sv);
            }
            return (raw_t.len() >= 2 && raw_t.starts_with('`') && raw_t.ends_with('`'))
                .then(|| raw_t[1..raw_t.len() - 1].trim())
                .filter(|s| !s.is_empty());
        }
        a.string_value
            .as_deref()
            .map(str::trim)
            .filter(|s| {
                !s.is_empty() && (looks_like_sql(s) || matches!(ext_id, "clickhouse" | "bigquery-go"))
            })
    })
}

fn apply_sql_sink_rules(
    ext: &DeclarativeExtension,
    call: &CallSite<'_>,
    recv_lower: &str,
    ctx: &SemanticContext<'_>,
    pf: &mut ParsedFile,
    query_seq: &mut usize,
) -> bool {
    let mut emitted = false;
    if sql_sink_requires_member_recv(ext.id) && call.receiver.trim().is_empty() {
        return false;
    }
    for rule in ext.sql_sink_rules {
        if !rule.methods.iter().any(|m| m.eq_ignore_ascii_case(call.method)) {
            continue;
        }
        let mut is_plain_sql_lit = false;
        let obj_query_prop = call
            .args
            .first()
            .map(|a| a.raw.trim())
            .filter(|r| r.starts_with('{'))
            .and_then(|r| extract_named_prop_from_object_literal(r, "query"));
        let direct_str = extract_sql_sink_direct_arg(ext.id, call, &mut is_plain_sql_lit);
        let first_raw_str: Option<&str> = direct_str.or(obj_query_prop.as_deref());
        let sql_text = first_raw_str.filter(|s| looks_like_sql(s));

        if !rule.receiver_hints.is_empty() {
            let recv_ok = if matches!(ext.id, "bigquery" | "clickhouse") {
                first_raw_str.is_some() || rule.receiver_hints.contains(&call.receiver.trim())
            } else {
                receiver_matches(recv_lower, rule.receiver_hints)
            };
            if !recv_ok {
                continue;
            }
        }
        if rule.require_sql_text && sql_text.is_none() {
            continue;
        }
        *query_seq += 1;
        emit_sql_sink_query_node(
            rule.db_engine,
            call,
            ctx,
            sql_text,
            first_raw_str,
            is_plain_sql_lit,
            pf,
        );
        emitted = true;
    }
    emitted
}

fn emit_sql_sink_query_node(
    db_engine: &str,
    call: &CallSite<'_>,
    ctx: &SemanticContext<'_>,
    sql_text: Option<&str>,
    first_raw_str: Option<&str>,
    is_plain_sql_lit: bool,
    pf: &mut ParsedFile,
) {
    let q_name = format_sink_query_name(db_engine, sql_text, first_raw_str);
    let q_id = ids::query_id(ctx.file_path, &q_name);
    let mut q_node = ExtractedNode::new(&q_id, NodeKind::Query, &q_name)
        .with_path(ctx.file_path)
        .with_file_path(ctx.file_path)
        .with_prop("start_line", json!(call.line));
    if sql_text.is_none() {
        q_node = q_node.with_prop("engine", json!(db_engine));
    }
    if ctx.is_test {
        q_node = q_node.with_prop("is_test", json!(true));
    }
    if let Some(sql) = sql_text {
        q_node = q_node
            .with_prop("line", json!(call.line))
            .with_prop("raw_sql", json!(sql));
        if !ctx.is_test {
            emit_sql_table_edges(sql, None, false, ctx.file_path, &call.enclosing_id, pf);
            if is_plain_sql_lit && !call.args.iter().take(2).any(|a| a.raw.contains("${")) {
                emit_called_procedures(sql, &call.enclosing_id, pf);
            }
        }
    }
    pf.add_node(q_node);
    pf.add_edge(ExtractedEdge::new(
        &call.enclosing_id,
        &q_id,
        RelationshipKind::QueriesDb,
    ));
}

fn format_sink_query_name(
    db_engine: &str,
    sql_text: Option<&str>,
    first_raw_str: Option<&str>,
) -> String {
    if let Some(sql) = sql_text {
        crate::format_sql_query_name(sql)
    } else if let Some(raw_str) = first_raw_str {
        let cleaned = crate::sql::extractor::clean_nested_sql_query_text(raw_str);
        format!("{db_engine} Query: {cleaned}")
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
        let topic_entry: Option<(String, ce_ontology::TargetRefKind)> = call
            .args
            .get(rule.topic_arg_index)
            .and_then(|a| a.string_value.as_deref())
            .filter(|s| !s.is_empty())
            .map(|s| {
                let kind = if s.contains('{') {
                    ce_ontology::TargetRefKind::TemplateExpr
                } else {
                    ce_ontology::TargetRefKind::Concrete
                };
                (s.to_owned(), kind)
            })
            .or_else(|| {
                // Object-literal config argument: `{ topicName: '...' }` / `{ topic: '...' }`
                call.args
                    .get(rule.topic_arg_index)
                    .map(|a| a.raw.trim())
                    .filter(|r| r.starts_with('{'))
                    .and_then(|r| {
                        extract_named_prop_from_object_literal(r, "topicName")
                            .or_else(|| extract_named_prop_from_object_literal(r, "topic"))
                            .or_else(|| extract_named_prop_from_object_literal(r, "queue"))
                            .or_else(|| extract_named_prop_from_object_literal(r, "channel"))
                    })
                    .map(|s| {
                        let kind = if s.contains('{') {
                            ce_ontology::TargetRefKind::TemplateExpr
                        } else {
                            ce_ontology::TargetRefKind::Concrete
                        };
                        (s, kind)
                    })
            })
            .or_else(|| {
                // Symbolic constant / config expression (e.g. `EVENT_KV_V2_TOPIC`, `this.config.topicName`, `process.env.PUBSUB_TOPIC`)
                // resolved later in Stage 5.2 `ConstantsPass` (and pruned if unresolved).
                let raw = call.args.get(rule.topic_arg_index)?.raw.trim();
                if is_symbolic_topic_expr(raw) {
                    Some((raw.to_owned(), ce_ontology::TargetRefKind::SymbolExpr))
                } else {
                    None
                }
            })
            .or_else(|| {
                rule.static_topic
                    .map(|s| (s.to_owned(), ce_ontology::TargetRefKind::Concrete))
            })
            .or_else(|| {
                if is_pub && matches!(rule.broker, "bullmq" | "bull") {
                    let leaf = call.receiver.rsplit('.').next().unwrap_or(call.receiver);
                    if leaf.eq_ignore_ascii_case("queue")
                        || (leaf.ends_with("Queue") && !leaf.ends_with("Service"))
                    {
                        return Some((leaf.to_owned(), ce_ontology::TargetRefKind::Concrete));
                    }
                }
                None
            });
        let Some((topic, target_kind)) = topic_entry else {
            continue;
        };
        let tid = ids::topic_id(rule.broker, &topic);
        let mut tnode =
            ExtractedNode::new(&tid, NodeKind::Topic, &topic).with_prop("broker", json!(rule.broker));
        if !target_kind.is_concrete() {
            tnode = tnode.with_prop("target_kind", json!(target_kind.as_str()));
        }
        pf.add_node(tnode);
        let rel = if is_pub {
            RelationshipKind::Publishes
        } else {
            RelationshipKind::Consumes
        };
        pf.add_edge(ExtractedEdge::new(&call.enclosing_id, &tid, rel));
    }
}

fn is_symbolic_topic_expr(raw: &str) -> bool {
    let t = raw.trim();
    if t.is_empty()
        || t.len() > 96
        || t.starts_with('{')
        || t.starts_with('[')
        || t.starts_with('(')
        || t.contains([' ', '\t', '\n', '\r', '(', ')', ';', ',', '"', '\'', '`'])
    {
        return false;
    }
    let low = t.to_ascii_lowercase();
    if matches!(
        low.as_str(),
        "null" | "undefined" | "true" | "false" | "this" | "self" | "msg" | "message" | "data" | "payload" | "event" | "body" | "ctx" | "context"
    ) {
        return false;
    }
    t.bytes()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b':' | b'-' | b'$'))
}

fn is_ignored_http_receiver(recv_lower: &str) -> bool {
    "map|set|headers|params|searchparams|cache|store"
        .split('|')
        .any(|r| r == recv_lower)
}

fn is_global_fetch_receiver(recv_lower: &str) -> bool {
    recv_lower.is_empty()
        || "window|globalthis|self|undici"
            .split('|')
            .any(|r| r == recv_lower)
}

fn apply_outbound_http_rules(
    ext: &DeclarativeExtension,
    call: &CallSite<'_>,
    recv_lower: &str,
    ctx: &SemanticContext<'_>,
    pf: &mut ParsedFile,
) {
    if ctx.is_test {
        return;
    }
    for rule in ext.outbound_http_rules {
        if !rule.methods.iter().any(|m| m.eq_ignore_ascii_case(call.method)) {
            continue;
        }
        if rule.receiver_hints.is_empty() {
            if call.method.eq_ignore_ascii_case("fetch") && !is_global_fetch_receiver(recv_lower) {
                continue;
            }
        } else if !receiver_matches(recv_lower, rule.receiver_hints) {
            continue;
        }
        if is_ignored_http_receiver(recv_lower) {
            continue;
        }
        let raw_arg0 = call
            .args
            .get(rule.url_arg_index)
            .map(|a| a.raw.trim())
            .unwrap_or("");
        let extracted_obj_url = if raw_arg0.starts_with('{') {
            extract_url_from_object_literal(raw_arg0)
        } else {
            None
        };
        let arg0_str = extracted_obj_url
            .as_deref()
            .or_else(|| {
                call.args
                    .get(rule.url_arg_index)
                    .and_then(|a| a.string_value.as_deref())
            })
            .or_else(|| {
                (!raw_arg0.starts_with('{')).then_some(raw_arg0)
            })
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

        if url.is_empty() || url == "/" || url.contains('\n') || url.len() > 500 {
            continue;
        }
        let force_http = rule.service_label == "axios-http";
        let normalized_url: std::borrow::Cow<'_, str> =
            if force_http && let Some(rest) = url.strip_prefix("https://") {
                std::borrow::Cow::Owned(format!("http://{rest}"))
            } else {
                std::borrow::Cow::Borrowed(url)
            };
        let effective_label = if force_http {
            "http"
        } else {
            rule.service_label
        };
        let emitted = match classify_outbound_target(&normalized_url, effective_label) {
            OutboundTarget::Concrete { service_name } => emit_external_service_call(
                pf,
                ctx.file_path,
                &call.enclosing_id,
                &service_name,
                http_method,
                &normalized_url,
                call.line,
            )
            .is_some(),
            OutboundTarget::Unresolved { target, kind } => emit_unresolved_external_service_call(
                pf,
                ctx.file_path,
                &call.enclosing_id,
                &target,
                kind,
                http_method,
                call.line,
            )
            .is_some(),
        };
        if emitted
            && force_http
            && let Some(edge) = pf.edges.last_mut()
        {
            edge.properties
                .push(("force_http_scheme".to_owned(), json!(true)));
        }
    }
}

fn extract_url_from_object_literal(raw_obj: &str) -> Option<String> {
    let idx = raw_obj.find("url")?;
    let after = raw_obj[idx + 3..].trim_start();
    let rest = after.strip_prefix(':')?.trim_start();
    if let Some(q) = rest.chars().next().filter(|c| matches!(c, '\'' | '"' | '`')) {
        let end = rest[1..].find(q)?;
        return Some(rest[1..1 + end].trim().to_owned());
    }
    let token = rest
        .split([',', '}', '\n'])
        .next()?
        .trim();
    (!token.is_empty()).then(|| token.to_owned())
}

fn is_express_skipped_for_nest(ext_id: &str, call: &CallSite<'_>, ctx: &SemanticContext<'_>) -> bool {
    if ext_id != "express" {
        return false;
    }
    if call.args.len() < 2 {
        return true;
    }
    let has_nest = ctx.matches_any_pattern(&["@nestjs/*"]);
    let has_express = ctx.matches_any_pattern(&["express", "@types/express"]);
    has_nest && !has_express
}

fn apply_http_route_rules(
    ext: &DeclarativeExtension,
    call: &CallSite<'_>,
    recv_lower: &str,
    ctx: &SemanticContext<'_>,
    pf: &mut ParsedFile,
) {
    for rule in ext.http_route_rules {
        if !rule.methods.iter().any(|m| m.eq_ignore_ascii_case(call.method)) {
            continue;
        }
        if !rule.receiver_hints.is_empty() && !receiver_matches(recv_lower, rule.receiver_hints) {
            continue;
        }
        if is_express_skipped_for_nest(ext.id, call, ctx) {
            continue;
        }
        let Some(route_raw) = call
            .args
            .get(rule.route_arg_index)
            .and_then(|a| a.string_value.as_deref())
            .filter(|s| {
                (s.starts_with('/') || s.starts_with('*'))
                    && !s.contains("http://")
                    && !s.contains("https://")
            })
        else {
            continue;
        };
        let inferred = infer_http_method(call.method);
        let route = normalize_http_route("", route_raw);
        let chained_verbs = if inferred == "REQUEST" {
            call.args
                .get(rule.route_arg_index + 1)
                .map(|a| extract_chained_route_verbs(a.raw))
                .unwrap_or_default()
        } else {
            Vec::new()
        };
        let methods: &[&str] = if chained_verbs.is_empty() {
            std::slice::from_ref(&inferred)
        } else {
            &chained_verbs
        };
        for &http_method in methods {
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
}

/// Extracts depth-0 chained HTTP method-router verbs from a route handler expression
/// (e.g. Axum `get(h1).put(h2).delete(h3)`, `axum::routing::post(h)`, Actix `web::post().to(h)`).
fn extract_chained_route_verbs(raw: &str) -> Vec<&'static str> {
    let mut verbs: Vec<&'static str> = Vec::new();
    let bytes = raw.as_bytes();
    let mut i = 0usize;
    let mut depth = 0usize;
    let mut in_str: Option<u8> = None;

    while i < bytes.len() {
        let b = bytes[i];
        if let Some(q) = in_str {
            if b == b'\\' && i + 1 < bytes.len() {
                i += 2;
                continue;
            }
            if b == q {
                in_str = None;
            }
            i += 1;
            continue;
        }
        match b {
            b'"' | b'\'' | b'`' => {
                in_str = Some(b);
                i += 1;
            }
            b'(' => {
                if depth == 0 {
                    let mut end = i;
                    while end > 0 && bytes[end - 1].is_ascii_whitespace() {
                        end -= 1;
                    }
                    let mut start = end;
                    while start > 0
                        && (bytes[start - 1].is_ascii_alphanumeric() || bytes[start - 1] == b'_')
                    {
                        start -= 1;
                    }
                    if start < end {
                        let ident = &raw[start..end];
                        if let Some(v) = ce_ontology::EndpointVerb::from_token_ci(ident)
                            && matches!(
                                v,
                                ce_ontology::EndpointVerb::Get
                                    | ce_ontology::EndpointVerb::Post
                                    | ce_ontology::EndpointVerb::Put
                                    | ce_ontology::EndpointVerb::Delete
                                    | ce_ontology::EndpointVerb::Patch
                                    | ce_ontology::EndpointVerb::Head
                                    | ce_ontology::EndpointVerb::Options
                            )
                        {
                            let s = v.as_str();
                            if !verbs.contains(&s) {
                                verbs.push(s);
                            }
                        }
                    }
                }
                depth += 1;
                i += 1;
            }
            b'[' | b'{' => {
                depth += 1;
                i += 1;
            }
            b')' | b']' | b'}' => {
                depth = depth.saturating_sub(1);
                i += 1;
            }
            _ => {
                i += 1;
            }
        }
    }
    verbs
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

enum OutboundTarget {
    Concrete {
        service_name: String,
    },
    Unresolved {
        target: String,
        kind: ce_ontology::TargetRefKind,
    },
}

fn classify_outbound_target(url: &str, fallback: &str) -> OutboundTarget {
    let trimmed = url.trim().trim_matches(|c| matches!(c, '"' | '\'' | '`'));
    if let Some(parsed) = crate::uri::parse_uri(trimmed)
        && !trimmed.contains('{')
        && !trimmed.contains('+')
    {
        let host = match parsed.port {
            Some(port) => format!("{}:{port}", parsed.host),
            None => parsed.host.to_owned(),
        };
        return OutboundTarget::Concrete { service_name: host };
    }
    let path_part = strip_leading_template_var(trimmed);
    if path_part.starts_with('/') {
        let sanitized = sanitize_template_route_path(path_part);
        if sanitized.len() <= 120 {
            return OutboundTarget::Unresolved {
                target: sanitized,
                kind: ce_ontology::TargetRefKind::RelativeRoute,
            };
        }
    } else if trimmed.starts_with("${") && path_part.starts_with("${") {
        return OutboundTarget::Unresolved {
            target: "/*".to_owned(),
            kind: ce_ontology::TargetRefKind::RelativeRoute,
        };
    }
    if let Some(concat_path) = extract_concat_route_suffix(trimmed) {
        return OutboundTarget::Unresolved {
            target: concat_path.to_owned(),
            kind: ce_ontology::TargetRefKind::RelativeRoute,
        };
    }
    if is_symbolic_url_expr(trimmed) {
        let compact: String = trimmed.chars().filter(|c| !c.is_whitespace()).collect();
        let kind = if compact.contains('+') {
            ce_ontology::TargetRefKind::TemplateExpr
        } else {
            ce_ontology::TargetRefKind::SymbolExpr
        };
        return OutboundTarget::Unresolved {
            target: compact,
            kind,
        };
    }
    if let Some(inner) = trimmed
        .strip_prefix("${")
        .and_then(|s| s.strip_suffix('}'))
        .map(str::trim)
        && is_symbolic_url_expr(inner)
    {
        let compact: String = inner.chars().filter(|c| !c.is_whitespace()).collect();
        return OutboundTarget::Unresolved {
            target: compact,
            kind: ce_ontology::TargetRefKind::SymbolExpr,
        };
    }
    if trimmed.contains('{') || trimmed.contains('+') {
        return OutboundTarget::Unresolved {
            target: trimmed.to_owned(),
            kind: ce_ontology::TargetRefKind::TemplateExpr,
        };
    }
    OutboundTarget::Concrete {
        service_name: fallback.to_owned(),
    }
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
        && s.len() <= 120
        && s.as_bytes()[0].is_ascii_alphabetic()
        && !s.contains('(')
        && !matches!(s, "true" | "false" | "null" | "undefined")
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b'+' | b' '))
}

fn sanitize_template_route_path(path: &str) -> String {
    let mut out = String::with_capacity(path.len());
    let mut rest = path;
    while let Some(open) = rest.find("${") {
        out.push_str(&rest[..open]);
        let after = &rest[open + 2..];
        let mut depth = 1usize;
        let mut end_idx = None;
        for (idx, b) in after.bytes().enumerate() {
            match b {
                b'{' => depth += 1,
                b'}' => {
                    depth -= 1;
                    if depth == 0 {
                        end_idx = Some(idx);
                        break;
                    }
                }
                _ => {}
            }
        }
        if let Some(close) = end_idx {
            out.push('*');
            rest = &after[close + 1..];
        } else {
            out.push_str(&rest[open..]);
            rest = "";
            break;
        }
    }
    out.push_str(rest);
    out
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_axum_and_actix_chained_route_verbs() {
        assert_eq!(
            extract_chained_route_verbs("get(get_article).put(update_article).delete(delete_article)"),
            vec!["GET", "PUT", "DELETE"]
        );
        assert_eq!(
            extract_chained_route_verbs("post(create_article).get(listing::list_articles)"),
            vec!["POST", "GET"]
        );
        assert_eq!(
            extract_chained_route_verbs("axum::routing::delete(delete_comment)"),
            vec!["DELETE"]
        );
        assert_eq!(
            extract_chained_route_verbs("web::post().to(handler)"),
            vec!["POST"]
        );
        assert!(extract_chained_route_verbs("plain_handler").is_empty());
    }

    #[test]
    fn outbound_http_rules_skip_test_files_and_bare_root_slash() {
        let ext = DeclarativeExtension {
            id: "axios",
            name: "Axios",
            supported_patterns: &["axios"],
            is_built_in: true,
            outbound_http_rules: &[OutboundHttpRule {
                methods: &["get", "post"],
                receiver_hints: &["axios", "http", "request"],
                url_arg_index: 0,
                service_label: "http",
            }],
            ..DeclarativeExtension::EMPTY
        };
        let call_root = CallSite {
            receiver: "request",
            method: "get",
            full_callee: "request.get",
            args: vec![CallArg {
                raw: "'/'",
                string_value: Some("/".to_owned()),
                is_numeric: false,
            }],
            line: 10,
            col: 1,
            enclosing_id: "fn:1".to_owned(),
        };
        let call_api = CallSite {
            receiver: "axios",
            method: "get",
            full_callee: "axios.get",
            args: vec![CallArg {
                raw: "'https://api.example.com/v1/orders'",
                string_value: Some("https://api.example.com/v1/orders".to_owned()),
                is_numeric: false,
            }],
            line: 12,
            col: 1,
            enclosing_id: "fn:1".to_owned(),
        };

        let test_ctx = SemanticContext {
            file_path: "test/cookies.js",
            project_name: "proj",
            imports: &[],
            project_packages: &[],
            is_test: true,
        };
        let mut pf_test = ParsedFile::new("test/cookies.js", "javascript");
        apply_outbound_http_rules(&ext, &call_api, "axios", &test_ctx, &mut pf_test);
        assert!(pf_test.nodes.is_empty(), "test file must not emit ExternalService");

        let prod_ctx = SemanticContext {
            file_path: "src/client.ts",
            project_name: "proj",
            imports: &[],
            project_packages: &[],
            is_test: false,
        };
        let mut pf_prod = ParsedFile::new("src/client.ts", "typescript");
        apply_outbound_http_rules(&ext, &call_root, "request", &prod_ctx, &mut pf_prod);
        assert!(pf_prod.nodes.is_empty(), "bare '/' must not emit ExternalService");

        apply_outbound_http_rules(&ext, &call_api, "axios", &prod_ctx, &mut pf_prod);
        assert_eq!(pf_prod.nodes.len(), 1);
        assert_eq!(pf_prod.nodes[0].kind, NodeKind::ExternalService);
    }
}
