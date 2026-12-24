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
    /// Packages produced by the owning library project itself (empty for apps/services/tests).
    /// Non-built-in extensions matching a produced package without an external dependency are
    /// suppressed because the library is implementing that API rather than consuming it.
    pub produced_packages: &'a [String],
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

    /// Returns `true` when the owning project itself produces the library matched by `patterns`
    /// and does NOT declare an external dependency on another package matching `patterns`.
    pub fn is_self_implemented(&self, patterns: &[&str]) -> bool {
        !patterns.is_empty()
            && !self.produced_packages.is_empty()
            && Self::slice_matches_patterns(self.produced_packages, patterns)
            && !Self::slice_matches_patterns(self.project_packages, patterns)
    }

    pub fn single_import_matches_patterns(imp: &str, patterns: &[&str]) -> bool {
        if patterns.is_empty() {
            return true;
        }
        #[inline]
        fn norm_byte(b: u8) -> u8 {
            match b {
                b'\\' => b'/',
                b'-' => b'_',
                b'A'..=b'Z' => b + 32,
                _ => b,
            }
        }
        #[inline]
        fn eq_norm(a: &[u8], b: &[u8]) -> bool {
            a.len() == b.len() && a.iter().zip(b).all(|(&x, &y)| norm_byte(x) == norm_byte(y))
        }
        #[inline]
        fn starts_with_norm(hay: &[u8], pat: &[u8]) -> bool {
            hay.len() >= pat.len() && eq_norm(&hay[..pat.len()], pat)
        }
        #[inline]
        fn ends_with_norm(hay: &[u8], pat: &[u8]) -> bool {
            hay.len() >= pat.len() && eq_norm(&hay[hay.len() - pat.len()..], pat)
        }
        fn contains_norm(hay: &[u8], pat: &[u8]) -> bool {
            if pat.is_empty() {
                return true;
            }
            if hay.len() < pat.len() {
                return false;
            }
            hay.windows(pat.len()).any(|w| eq_norm(w, pat))
        }

        let imp_b = imp.as_bytes();
        for &pat in patterns {
            let pat_b = pat.as_bytes();
            if pat_b.len() > 2 && pat_b[0] == b'*' && pat_b[pat_b.len() - 1] == b'*' {
                if contains_norm(imp_b, &pat_b[1..pat_b.len() - 1]) {
                    return true;
                }
            } else if let Some(prefix) = pat.strip_suffix('*') {
                let prefix_b = prefix.trim_end_matches('/').as_bytes();
                if starts_with_norm(imp_b, prefix_b) {
                    return true;
                }
                for (idx, &ch) in imp_b.iter().enumerate() {
                    if (ch == b'/' || ch == b'\\')
                        && starts_with_norm(&imp_b[idx + 1..], prefix_b)
                    {
                        return true;
                    }
                }
            } else if let Some(suffix) = pat.strip_prefix('*') {
                if ends_with_norm(imp_b, suffix.as_bytes()) {
                    return true;
                }
            } else {
                let pat_trimmed = pat.trim_end_matches(['.', '/']).as_bytes();
                if eq_norm(imp_b, pat_b) || eq_norm(imp_b, pat_trimmed) {
                    return true;
                }
                if starts_with_norm(imp_b, pat_trimmed)
                    && imp_b
                        .get(pat_trimmed.len())
                        .is_some_and(|&sep| sep == b'/' || sep == b'\\' || sep == b'.')
                {
                    return true;
                }
                if ends_with_norm(imp_b, pat_trimmed)
                    && imp_b.len() > pat_trimmed.len()
                    && matches!(imp_b[imp_b.len() - pat_trimmed.len() - 1], b'/' | b'\\')
                {
                    return true;
                }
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

/// Declarative rule matching an external runtime/library capability call (`ApiInUse` or `Capability` + `CALLS`).
#[derive(Debug, Clone)]
pub struct ApiCapabilityRule {
    pub methods: &'static [&'static str],
    /// Exact receiver leaf names (case-insensitive, after `::` or `.`); empty allows any receiver.
    pub receiver_hints: &'static [&'static str],
    pub require_receiver: bool,
    pub require_empty_args: bool,
    pub qualify_with_receiver: bool,
    pub capability: &'static str,
    /// When `true`, emit internal `NodeKind::Capability` rather than `NodeKind::ApiInUse`.
    pub is_internal_capability: bool,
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
    /// Query-builder methods whose first string literal argument names a SQL table
    /// (e.g. Kysely `selectFrom`/`insertInto`/`updateTable`/`deleteFrom`/`innerJoin`, Knex `from`/`into`/`table`).
    pub table_arg_methods: &'static [&'static str],
    /// Known receiver type/interface simple names (case-insensitive) for this extension
    /// (e.g. `IAmazonDynamoDB`, `AmazonDynamoDBClient`, `TableClient`, `ServiceBusSender`).
    /// When non-empty and a call's receiver has a resolved local/field/parameter type:
    /// - a match positively activates the extension even under project-level DI / `global using`,
    ///   and satisfies receiver matching regardless of local variable naming;
    /// - a mismatch hard-rejects the call instead of falling back to substring `receiver_hints`.
    pub receiver_types: &'static [&'static str],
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
        table_arg_methods: &[],
        receiver_types: &[],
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
    fn self_implemented_domains(
        &self,
        ctx: &SemanticContext<'_>,
    ) -> (FxHashSet<&'static str>, FxHashSet<&'static str>) {
        let mut engines: FxHashSet<&'static str> = FxHashSet::default();
        let mut brokers: FxHashSet<&'static str> = FxHashSet::default();
        if ctx.produced_packages.is_empty() {
            return (engines, brokers);
        }
        for ext in &self.extensions {
            if !ext.is_built_in && ctx.is_self_implemented(ext.supported_patterns) {
                for r in ext.data_store_rules {
                    engines.insert(r.db_engine);
                }
                for r in ext.messaging_rules {
                    brokers.insert(r.broker);
                }
            }
        }
        (engines, brokers)
    }

    fn is_suppressed_by_self_impl(
        ext: &DeclarativeExtension,
        ctx: &SemanticContext<'_>,
        self_engines: &FxHashSet<&'static str>,
        self_brokers: &FxHashSet<&'static str>,
    ) -> bool {
        if ext.is_built_in {
            return false;
        }
        if ctx.is_self_implemented(ext.supported_patterns) {
            return true;
        }
        if self_engines.is_empty() && self_brokers.is_empty() {
            return false;
        }
        let has_ds_or_msg = !ext.data_store_rules.is_empty() || !ext.messaging_rules.is_empty();
        has_ds_or_msg
            && ext
                .data_store_rules
                .iter()
                .all(|r| self_engines.contains(r.db_engine))
            && ext
                .messaging_rules
                .iter()
                .all(|r| self_brokers.contains(r.broker))
            && ext.outbound_http_rules.is_empty()
            && ext.http_route_rules.is_empty()
    }

    pub fn apply(
        &self,
        sem: &FileSemantics<'_>,
        ctx: &SemanticContext<'_>,
        pf: &mut ParsedFile,
    ) {
        let (self_engines, self_brokers) = self.self_implemented_domains(ctx);
        let project_active: Vec<bool> = self
            .extensions
            .iter()
            .map(|ext| {
                ext.is_built_in
                    || (!Self::is_suppressed_by_self_impl(ext, ctx, &self_engines, &self_brokers)
                        && ctx.matches_any_file_or_project_pattern(ext.supported_patterns))
            })
            .collect();
        let file_active: Vec<bool> = self
            .extensions
            .iter()
            .map(|ext| {
                ext.is_built_in
                    || (!Self::is_suppressed_by_self_impl(ext, ctx, &self_engines, &self_brokers)
                        && ctx.matches_any_pattern(ext.supported_patterns))
            })
            .collect();

        let mut seen_tables: FxHashSet<String> = FxHashSet::default();
        let mut seen_endpoints: FxHashSet<String> = FxHashSet::default();

        let known_entity_sets = crate::semantics_structural::apply_entity_set_members(
            &self.extensions,
            &project_active,
            &sem.member_types,
            ctx,
            pf,
            &mut seen_tables,
        );
        let rpc_services = crate::semantics_structural::apply_base_type_rules(
            &self.extensions,
            &project_active,
            &sem.base_types,
            ctx,
            pf,
            &mut seen_tables,
            &mut seen_endpoints,
        );
        crate::semantics_structural::apply_decorator_rules(
            &self.extensions,
            &project_active,
            &sem.decorators,
            ctx,
            pf,
            &mut seen_tables,
            &mut seen_endpoints,
        );
        crate::semantics_structural::apply_method_convention_rules(
            &self.extensions,
            &project_active,
            &sem.methods,
            &rpc_services,
            ctx,
            pf,
            &mut seen_endpoints,
        );
        crate::semantics_structural::apply_entity_set_calls(
            &self.extensions,
            &project_active,
            &sem.calls,
            &known_entity_sets,
            ctx,
            pf,
            &mut seen_tables,
        );
        let db_rank = self.compute_db_rank(ctx, &pf.language, &self_engines, &self_brokers);
        self.apply_calls_with_active(&sem.calls, &file_active, &project_active, &db_rank, ctx, pf);
        apply_fluent_call_chains(
            &sem.calls,
            ctx,
            pf,
            &mut seen_tables,
            &mut seen_endpoints,
        );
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

        let (self_engines, self_brokers) = self.self_implemented_domains(ctx);
        let file_active: Vec<bool> = self
            .extensions
            .iter()
            .map(|ext| {
                ext.is_built_in
                    || (!Self::is_suppressed_by_self_impl(ext, ctx, &self_engines, &self_brokers)
                        && ctx.matches_any_pattern(ext.supported_patterns))
            })
            .collect();
        let project_active: Vec<bool> = self
            .extensions
            .iter()
            .map(|ext| {
                ext.is_built_in
                    || (!Self::is_suppressed_by_self_impl(ext, ctx, &self_engines, &self_brokers)
                        && ctx.matches_any_file_or_project_pattern(ext.supported_patterns))
            })
            .collect();
        let db_rank = self.compute_db_rank(ctx, &pf.language, &self_engines, &self_brokers);

        self.apply_calls_with_active(calls, &file_active, &project_active, &db_rank, ctx, pf);
    }

    fn compute_db_rank(
        &self,
        ctx: &SemanticContext<'_>,
        language: &str,
        self_engines: &FxHashSet<&'static str>,
        self_brokers: &FxHashSet<&'static str>,
    ) -> Vec<usize> {
        let mut db_order: Vec<usize> = Vec::new();
        let mut db_seen = vec![false; self.extensions.len()];
        let _ = language;
        // 1. Explicit file imports first so a file importing driver A (e.g. `import pg`)
        //    always takes priority over a project-wide dependency B (e.g. `clickhouse-connect`).
        for imp in ctx.imports.iter().map(String::as_str) {
            for (idx, ext) in self.extensions.iter().enumerate() {
                if !db_seen[idx]
                    && !ext.supported_patterns.is_empty()
                    && !Self::is_suppressed_by_self_impl(ext, ctx, self_engines, self_brokers)
                    && SemanticContext::single_import_matches_patterns(imp, ext.supported_patterns)
                {
                    db_seen[idx] = true;
                    db_order.push(idx);
                }
            }
        }
        // 2. Built-in extensions next (preserving baseline registration order).
        for (idx, ext) in self.extensions.iter().enumerate() {
            if !db_seen[idx] && ext.is_built_in {
                db_seen[idx] = true;
                db_order.push(idx);
            }
        }
        // 3. Project-wide external dependencies last.
        for pkg in ctx.project_packages.iter().map(String::as_str) {
            for (idx, ext) in self.extensions.iter().enumerate() {
                if !db_seen[idx]
                    && !ext.supported_patterns.is_empty()
                    && !Self::is_suppressed_by_self_impl(ext, ctx, self_engines, self_brokers)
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
        project_active: &[bool],
        db_rank: &[usize],
        ctx: &SemanticContext<'_>,
        pf: &mut ParsedFile,
    ) {
        if calls.is_empty() {
            return;
        }

        let var_types = build_var_type_map(pf);

        // Precompute per-extension activation tier once per file:
        // 0 = explicitly imported in this file, 1 = built-in fallback, 2 = project-only dependency.
        let ext_active_tier: Vec<u8> = self
            .extensions
            .iter()
            .enumerate()
            .map(|(i, ext)| {
                if !file_active[i] {
                    2
                } else if ext.is_built_in && !ctx.matches_any_pattern(ext.supported_patterns) {
                    1
                } else {
                    0
                }
            })
            .collect();

        let mut query_seq: usize = 0;

        for call in calls {
            let method_lower = call.method.to_ascii_lowercase();
            let Some(ext_indices) = self.method_index.get(&method_lower) else {
                continue;
            };
            let recv_lower = call.receiver.to_ascii_lowercase();
            let resolved_recv_type = resolve_receiver_type(&recv_lower, &var_types);

            // 1. Evaluate DB/SQL/Query rules prioritizing positive receiver-type matches first,
            //    then explicitly imported file drivers, then built-ins, then project-wide dependencies;
            //    within each tier, `DataStoreRule` extensions run before pure `SqlSinkRule` extensions.
            let mut ordered_db_exts: Vec<usize> = ext_indices
                .iter()
                .copied()
                .filter(|&i| db_rank[i] != usize::MAX)
                .collect();
            ordered_db_exts.sort_unstable_by_key(|&i| {
                let ext = &self.extensions[i];
                let type_priority = u8::from(
                    evaluate_receiver_type_verdict(resolved_recv_type, ext)
                        != ReceiverTypeVerdict::PositiveMatch,
                );
                let is_pure_sql_sink =
                    ext.data_store_rules.is_empty() && !ext.sql_sink_rules.is_empty();
                (type_priority, ext_active_tier[i], u8::from(is_pure_sql_sink), db_rank[i])
            });

            let mut call_query_emitted = false;
            for ext_idx in ordered_db_exts {
                let ext = &self.extensions[ext_idx];
                let verdict = evaluate_receiver_type_verdict(resolved_recv_type, ext);
                if verdict == ReceiverTypeVerdict::HardReject {
                    continue;
                }
                let positive_type_match = verdict == ReceiverTypeVerdict::PositiveMatch;
                let is_effective_active =
                    file_active[ext_idx] || (project_active[ext_idx] && positive_type_match);
                if !call_query_emitted {
                    let sql_emitted = apply_sql_sink_rules(
                        ext,
                        call,
                        &recv_lower,
                        ctx,
                        pf,
                        &mut query_seq,
                        is_effective_active,
                    );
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
                        is_effective_active,
                        positive_type_match,
                    );
                    if ds_q {
                        call_query_emitted = true;
                    }
                }
            }

            if ctx.is_test {
                continue;
            }

            // 2. Non-DB semantic rules (messaging, outbound HTTP, HTTP routes) are gated on
            //    `file_active` OR (`project_active` + positive `receiver_types` match), and hard-rejected
            //    when the call's resolved receiver type conflicts with the extension's `receiver_types`.
            for &ext_idx in ext_indices {
                let ext = &self.extensions[ext_idx];
                let verdict = evaluate_receiver_type_verdict(resolved_recv_type, ext);
                let positive_type_match = verdict == ReceiverTypeVerdict::PositiveMatch;
                if verdict != ReceiverTypeVerdict::HardReject
                    && (file_active[ext_idx] || (project_active[ext_idx] && positive_type_match))
                {
                    apply_messaging_rules(
                        ext,
                        call,
                        &recv_lower,
                        ctx.file_path,
                        pf,
                        positive_type_match,
                        resolved_recv_type,
                    );
                    apply_outbound_http_rules(
                        ext,
                        call,
                        &recv_lower,
                        ctx,
                        pf,
                        positive_type_match,
                    );
                    apply_http_route_rules(ext, call, &recv_lower, ctx, pf);
                }
                if !ext.api_capability_rules.is_empty()
                    && (file_active[ext_idx] || project_active[ext_idx])
                {
                    apply_api_capability_rules(ext, call, pf);
                }
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ReceiverTypeVerdict {
    PositiveMatch,
    HardReject,
    Neutral,
}

fn normalize_simple_type_name(raw: &str) -> Option<String> {
    let mut s = raw.trim();
    if s.is_empty() {
        return None;
    }
    // Strip leading/trailing ref, pointer, nullable, slice, and array markers.
    s = s
        .trim_start_matches(['*', '&', '?'])
        .trim_end_matches(['?', '*', '&', '[', ']'])
        .trim();
    if let Some(rest) = s.strip_prefix("mut ") {
        s = rest.trim();
    }
    // Unwrap common transparent wrapper generics (`Task<T>`, `ValueTask<T>`, `Lazy<T>`, `Option<T>`, `Arc<T>`, `Box<T>`).
    if let Some((outer, inner_rest)) = s.split_once('<')
        && let Some(inner) = inner_rest.rsplit_once('>').map(|(a, _)| a.trim())
    {
        let outer_leaf = outer.rsplit(['.', ':']).next().unwrap_or(outer).trim();
        if crate::lexicon::is_transparent_type_wrapper(outer_leaf) && !inner.is_empty() {
            let first_arg = inner.split(',').next().unwrap_or(inner).trim();
            return normalize_simple_type_name(first_arg);
        }
        s = outer.trim();
    }
    if let Some((before_bracket, _)) = s.split_once('[') {
        s = before_bracket.trim();
    }
    let leaf = s
        .rsplit("::")
        .next()
        .unwrap_or(s)
        .rsplit('.')
        .next()
        .unwrap_or(s)
        .trim();
    if leaf.is_empty() {
        None
    } else {
        Some(leaf.to_ascii_lowercase())
    }
}

fn build_var_type_map(pf: &ParsedFile) -> FxHashMap<String, String> {
    let mut map: FxHashMap<String, String> = FxHashMap::default();
    for (var_name, raw_ty) in &pf.var_bindings {
        let key = var_name.trim().to_ascii_lowercase();
        if key.is_empty() {
            continue;
        }
        if let Some(norm_ty) = normalize_simple_type_name(raw_ty) {
            map.entry(key).or_insert(norm_ty);
        }
    }
    map
}

fn resolve_receiver_type<'a>(
    recv_lower: &str,
    var_types: &'a FxHashMap<String, String>,
) -> Option<&'a str> {
    let cleaned = recv_lower
        .trim()
        .trim_start_matches("await ")
        .trim_start_matches("this.")
        .trim_start_matches("self.")
        .trim_start_matches(['*', '&', '('])
        .trim_end_matches([')', '?', '!'])
        .trim();
    if cleaned.is_empty() {
        return None;
    }
    if let Some(ty) = var_types.get(cleaned) {
        return Some(ty.as_str());
    }
    let leaf = cleaned
        .rsplit("::")
        .next()
        .unwrap_or(cleaned)
        .rsplit('.')
        .next()
        .unwrap_or(cleaned)
        .trim();
    var_types.get(leaf).map(String::as_str)
}

fn evaluate_receiver_type_verdict(
    resolved_recv_type: Option<&str>,
    ext: &DeclarativeExtension,
) -> ReceiverTypeVerdict {
    let Some(ty) = resolved_recv_type else {
        return ReceiverTypeVerdict::Neutral;
    };
    if !ext.receiver_types.is_empty() {
        if ext
            .receiver_types
            .iter()
            .any(|expected| ty.eq_ignore_ascii_case(expected))
        {
            return ReceiverTypeVerdict::PositiveMatch;
        }
        return ReceiverTypeVerdict::HardReject;
    }
    // Cross-domain protection even for extensions that do not yet list `receiver_types`:
    // an HTTP/DNS client receiver (`HttpClient`, `IHttpClientFactory`, `ILookupClient`) must never
    // fire messaging or data-store rules.
    if ext.outbound_http_rules.is_empty() && crate::lexicon::is_non_datastore_receiver_type(ty) {
        return ReceiverTypeVerdict::HardReject;
    }
    ReceiverTypeVerdict::Neutral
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
        let (kind, prefix) = if rule.is_internal_capability {
            (NodeKind::Capability, "cap")
        } else {
            (NodeKind::ApiInUse, "api")
        };
        let api_id = format!("{prefix}:{}:{api_name}", pf.language);
        pf.add_node(
            ExtractedNode::new(&api_id, kind, &api_name)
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
    positive_type_match: bool,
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
        if !method_ok
            || (!positive_type_match
                && !datastore_receiver_hint_ok(ext.id, rule, call, recv_lower, ctx))
        {
            continue;
        }

        let mut emitted_db_id: Option<String> = None;
        let db_name = rule.static_target.unwrap_or(rule.db_engine);
        let cloud_provider = crate::lexicon::cloud_resource_provider(rule.db_engine);
        let is_cache_engine = cloud_provider.is_none()
            && ce_ontology::DatabaseCategoryKind::from_label(rule.db_engine)
                == Some(ce_ontology::DatabaseCategoryKind::Cache);
        let is_sql_engine = cloud_provider.is_none()
            && !is_cache_engine
            && ce_ontology::DatabaseEngineKind::from_label(rule.db_engine)
                .is_some_and(ce_ontology::DatabaseEngineKind::is_sql_compatible);
        let is_write = rule
            .is_write_methods
            .iter()
            .any(|m| m.eq_ignore_ascii_case(call.method));
        if !ctx.is_test && is_file_active {
            if let Some(provider) = cloud_provider {
                let cr_id = format!("ws:cloud:{provider}:{}", db_name.to_ascii_lowercase());
                pf.add_node(
                    ExtractedNode::new(&cr_id, NodeKind::CloudResource, db_name)
                        .with_prop("provider", json!(provider))
                        .with_prop("resource_type", json!(rule.db_engine))
                        .with_prop("extension", json!(ext.id)),
                );
                pf.add_edge(
                    ExtractedEdge::new(&call.enclosing_id, &cr_id, RelationshipKind::DependsOn)
                        .with_prop("via", json!(ext.id))
                        .with_prop("provider", json!(provider)),
                );
                if rule.emit_dataset {
                    maybe_emit_dataset_node(call, rule.db_engine, &cr_id, pf);
                }
            } else if is_cache_engine {
                let cache_id = format!("cache:{}", db_name.to_ascii_lowercase());
                let cache_rel = if is_write {
                    let mlow = call.method.to_ascii_lowercase();
                    if crate::lexicon::bridge_db()
                        .cache_invalidate_method_tokens
                        .iter()
                        .any(|tok| mlow.contains(tok))
                    {
                        RelationshipKind::InvalidatesCache
                    } else {
                        RelationshipKind::WritesCache
                    }
                } else {
                    RelationshipKind::ReadsCache
                };
                let cache_eng = if db_name.eq_ignore_ascii_case("redis") {
                    ce_ontology::CacheEngineKind::Redis
                } else if db_name.eq_ignore_ascii_case("memcached") {
                    ce_ontology::CacheEngineKind::Memcached
                } else {
                    ce_ontology::CacheEngineKind::Memory
                };
                pf.add_node(
                    ExtractedNode::new(&cache_id, NodeKind::Cache, db_name)
                        .with_prop("engine", json!(cache_eng.as_str()))
                        .with_prop("extension", json!(ext.id)),
                );
                pf.add_edge(
                    ExtractedEdge::new(&call.enclosing_id, &cache_id, cache_rel)
                        .with_prop("via", json!(ext.id)),
                );
            } else {
                let db_id = ids::database_id(rule.db_engine, db_name);
                pf.add_node(
                    ExtractedNode::new(&db_id, NodeKind::Database, db_name)
                        .with_prop("engine", json!(rule.db_engine))
                        .with_prop("extension", json!(ext.id)),
                );
                pf.add_edge(
                    ExtractedEdge::new(&call.enclosing_id, &db_id, RelationshipKind::UsesDb)
                        .with_prop("via", json!(ext.id))
                        .with_prop("provider", json!(rule.db_engine)),
                );

                if rule.emit_dataset {
                    maybe_emit_dataset_node(call, rule.db_engine, &db_id, pf);
                }
                emitted_db_id = Some(db_id);
            }
        }
        let mut ds_query_id: Option<String> = None;
        if rule.emit_query && cloud_provider.is_none() && !is_cache_engine && !emitted_ds_query {
            *query_seq += 1;
            let qid = emit_datastore_query_node(
                ext,
                call,
                rule.db_engine,
                is_write,
                ctx,
                *query_seq,
                pf,
            );
            if is_sql_engine && let Some(ref db_id) = emitted_db_id {
                pf.add_edge(
                    ExtractedEdge::new(&qid, db_id, RelationshipKind::UsesDb)
                        .with_prop("via", json!(ext.id))
                        .with_prop("provider", json!(rule.db_engine)),
                );
            }
            ds_query_id = Some(qid);
            emitted_ds_query = true;
        }

        if !ctx.is_test {
            let sql_engine = is_sql_engine.then_some(rule.db_engine);
            let sql_db_name = is_sql_engine.then_some(db_name);
            emit_inline_sql_procedures_and_tables(
                call,
                sql_engine,
                sql_db_name,
                is_write,
                ctx.file_path,
                ds_query_id.as_deref(),
                pf,
            );
            if !ext.table_arg_methods.is_empty()
                && ext
                    .table_arg_methods
                    .iter()
                    .any(|m| m.eq_ignore_ascii_case(call.method))
            {
                maybe_emit_query_builder_table(
                    call,
                    is_write,
                    ctx.file_path,
                    ds_query_id.as_deref(),
                    pf,
                );
            }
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

fn maybe_emit_query_builder_table(
    call: &CallSite<'_>,
    is_write: bool,
    file_path: &str,
    query_id: Option<&str>,
    pf: &mut ParsedFile,
) {
    let Some(raw) = call
        .args
        .first()
        .and_then(|a| a.string_value.as_deref())
        .map(str::trim)
        .filter(|s| !s.is_empty() && s.len() <= 128 && !looks_like_sql(s))
    else {
        return;
    };
    // Strip optional SQL alias such as `"activity as a"` -> `"activity"`.
    let base = raw
        .split_whitespace()
        .next()
        .unwrap_or("")
        .trim_matches(|c| matches!(c, '"' | '`' | '[' | ']'));
    if base.is_empty()
        || !base
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '-'))
    {
        return;
    }
    let tid = ids::table_id(base);
    pf.add_node(
        ExtractedNode::new(&tid, NodeKind::Table, base)
            .with_path(file_path)
            .with_file_path(file_path)
            .with_line_range(call.line, call.line),
    );
    let rel = if is_write {
        RelationshipKind::WritesTo
    } else {
        RelationshipKind::ReadsFrom
    };
    if let Some(qid) = query_id {
        pf.add_edge(ExtractedEdge::new(qid, &tid, rel).with_prop("line", json!(call.line)));
    }
    if !call.enclosing_id.is_empty() {
        pf.add_edge(
            ExtractedEdge::new(&call.enclosing_id, &tid, rel).with_prop("line", json!(call.line)),
        );
    }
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
) -> String {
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
    q_id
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
    extract_named_prop_value_from_object_literal(raw_obj, key, false).map(|(v, _)| v)
}

fn extract_named_prop_value_from_object_literal(
    raw_obj: &str,
    key: &str,
    allow_symbolic_ident: bool,
) -> Option<(String, bool)> {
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
                        let s = val[1..i].trim();
                        if !s.is_empty() {
                            return Some((s.to_owned(), false));
                        }
                        break;
                    }
                    i += 1;
                }
            } else if allow_symbolic_ident {
                let end = val
                    .find(|c: char| !(c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '$')))
                    .unwrap_or(val.len());
                let sym = val[..end].trim();
                let next_ch = val[end..].trim_start().chars().next();
                if !sym.is_empty()
                    && next_ch != Some('(')
                    && is_symbolic_topic_expr(sym)
                {
                    return Some((sym.to_owned(), true));
                }
            }
        }
        rest = after;
    }
    None
}

fn emit_inline_sql_procedures_and_tables(
    call: &CallSite<'_>,
    engine_hint: Option<&str>,
    database_name_hint: Option<&str>,
    force_write: bool,
    file_path: &str,
    query_id: Option<&str>,
    pf: &mut ParsedFile,
) {
    if let Some(first_arg) = call.args.first()
        && let Some(first_str) = first_arg.string_value.as_deref()
    {
        if !first_arg.raw.contains("${") {
            emit_called_procedures(first_str, &call.enclosing_id, pf);
        }
        if looks_like_sql(first_str) {
            emit_sql_table_edges(
                first_str,
                engine_hint,
                database_name_hint,
                force_write,
                file_path,
                &call.enclosing_id,
                query_id,
                pf,
            );
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn emit_sql_table_edges(
    sql: &str,
    engine_hint: Option<&str>,
    database_name_hint: Option<&str>,
    force_write: bool,
    file_path: &str,
    enclosing_id: &str,
    query_id: Option<&str>,
    pf: &mut ParsedFile,
) {
    let valid_engine = engine_hint
        .and_then(ce_ontology::DatabaseEngineKind::from_label)
        .filter(|e| e.is_sql_compatible())
        .map(ce_ontology::DatabaseEngineKind::as_str);
    let valid_db_name = database_name_hint
        .map(str::trim)
        .filter(|s| !s.is_empty() && valid_engine.is_some());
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
        if let Some(db_n) = valid_db_name {
            tbl_node = tbl_node.with_prop("database_name", json!(db_n));
        }
        pf.add_node(tbl_node);
        let rel = if op.is_write || force_write {
            RelationshipKind::WritesTo
        } else {
            RelationshipKind::ReadsFrom
        };
        pf.add_edge(ExtractedEdge::new(enclosing_id, &tid, rel));
        if let Some(qid) = query_id {
            pf.add_edge(ExtractedEdge::new(qid, &tid, rel));
        }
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
        const RAW_LIT_PREFIXES: &[&str] = &["r\"", "r#", "@\""];
        let is_inline_lit = raw_t.starts_with('\'')
            || raw_t.starts_with('"')
            || raw_t.starts_with('`')
            || RAW_LIT_PREFIXES.iter().any(|p| raw_t.starts_with(p));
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
    is_file_active: bool,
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
        // Never allow a non-imported (project-only) driver rule with no receiver hints to
        // hijack arbitrary `.query()` / `.execute()` calls (e.g. TypeORM QueryBuilder.execute())
        // when there is not even a SQL literal in the arguments.
        if !is_file_active && rule.receiver_hints.is_empty() && sql_text.is_none() {
            continue;
        }
        *query_seq += 1;
        let target_db_name = ext
            .data_store_rules
            .first()
            .and_then(|r| r.static_target)
            .unwrap_or(rule.db_engine);
        emit_sql_sink_query_node(
            ext.id,
            rule.db_engine,
            target_db_name,
            call,
            ctx,
            sql_text,
            first_raw_str,
            is_plain_sql_lit,
            is_file_active,
            pf,
        );
        emitted = true;
    }
    emitted
}

#[allow(clippy::too_many_arguments)]
fn emit_sql_sink_query_node(
    ext_id: &str,
    db_engine: &str,
    db_target_name: &str,
    call: &CallSite<'_>,
    ctx: &SemanticContext<'_>,
    sql_text: Option<&str>,
    first_raw_str: Option<&str>,
    is_plain_sql_lit: bool,
    is_file_active: bool,
    pf: &mut ParsedFile,
) {
    let q_name = format_sink_query_name(db_engine, sql_text, first_raw_str);
    let q_id = ids::query_id(ctx.file_path, &q_name);
    let is_sql_engine = ce_ontology::DatabaseEngineKind::from_label(db_engine)
        .is_some_and(ce_ontology::DatabaseEngineKind::is_sql_compatible);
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
            let eng_hint = (is_file_active && is_sql_engine).then_some(db_engine);
            let db_hint = (is_file_active && is_sql_engine).then_some(db_target_name);
            emit_sql_table_edges(
                sql,
                eng_hint,
                db_hint,
                false,
                ctx.file_path,
                &call.enclosing_id,
                Some(&q_id),
                pf,
            );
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
    if !ctx.is_test && is_file_active && is_sql_engine {
        let db_id = ids::database_id(db_engine, db_target_name);
        pf.add_node(
            ExtractedNode::new(&db_id, NodeKind::Database, db_target_name)
                .with_prop("engine", json!(db_engine))
                .with_prop("extension", json!(ext_id)),
        );
        pf.add_edge(
            ExtractedEdge::new(&q_id, &db_id, RelationshipKind::UsesDb)
                .with_prop("via", json!(ext_id))
                .with_prop("provider", json!(db_engine)),
        );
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
        let cleaned = crate::sql::extractor::clean_nested_sql_query_text(raw_str);
        format!("{db_engine} Query: {cleaned}")
    } else {
        format!("{db_engine} Query")
    }
}

fn extract_topic_from_object_or_builder(raw: &str) -> Option<(String, bool)> {
    const OBJ_KEYS: &[&str] = &[
        "topicName",
        "TopicArn",
        "topicArn",
        "QueueUrl",
        "queueUrl",
        "topic",
        "queue",
        "channel",
        "jobName",
        "name",
    ];
    const BUILDER_KEYS: &[&str] = &["topicArn", "queueUrl", "topic"];
    if raw.starts_with('{')
        && let Some(found) = OBJ_KEYS
            .iter()
            .find_map(|k| extract_named_prop_value_from_object_literal(raw, k, true))
    {
        return Some(found);
    }
    BUILDER_KEYS
        .iter()
        .find_map(|k| extract_builder_method_str_arg(raw, k))
        .map(|s| (s, false))
}

#[inline]
fn topic_ref_kind(topic: &str) -> ce_ontology::TargetRefKind {
    if crate::canonical::is_unresolved_template_topic(topic) {
        ce_ontology::TargetRefKind::TemplateExpr
    } else {
        ce_ontology::TargetRefKind::Concrete
    }
}

fn resolve_bull_queue_fallback(
    broker: &str,
    is_pub: bool,
    receiver: &str,
) -> Option<(String, ce_ontology::TargetRefKind)> {
    if !is_pub || (broker != "bullmq" && broker != "bull") {
        return None;
    }
    let leaf = receiver.rsplit('.').next().unwrap_or(receiver);
    if leaf.eq_ignore_ascii_case("queue") || (leaf.ends_with("Queue") && !leaf.ends_with("Service"))
    {
        Some((leaf.to_owned(), ce_ontology::TargetRefKind::Concrete))
    } else {
        None
    }
}

fn resolve_rule_topic_entry(
    rule: &MessagingRule,
    call: &CallSite<'_>,
    is_pub: bool,
) -> Option<(String, ce_ontology::TargetRefKind)> {
    let target_arg = call
        .args
        .get(rule.topic_arg_index)
        .or_else(|| (rule.topic_arg_index > 0).then(|| call.args.first()).flatten());
    if let Some(s) = target_arg
        .and_then(|a| a.string_value.as_deref())
        .filter(|s| !s.is_empty())
    {
        return Some((s.to_owned(), topic_ref_kind(s)));
    }
    if let Some((s, is_sym)) = target_arg
        .map(|a| a.raw.trim())
        .and_then(extract_topic_from_object_or_builder)
    {
        let kind = if is_sym {
            ce_ontology::TargetRefKind::SymbolExpr
        } else {
            topic_ref_kind(&s)
        };
        return Some((s, kind));
    }
    if let Some(raw) = target_arg.map(|a| a.raw.trim()) {
        if is_symbolic_topic_expr(raw) {
            return Some((raw.to_owned(), ce_ontology::TargetRefKind::SymbolExpr));
        }
        let non_topic = crate::lexicon::canonical()
            .non_topic_expr_tokens
            .contains(raw.to_ascii_lowercase().as_str());
        if rule.static_topic.is_some()
            && raw.len() >= 2
            && raw.len() <= 48
            && raw.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
            && !non_topic
        {
            return Some((format!("{}:{raw}", rule.broker), ce_ontology::TargetRefKind::Concrete));
        }
    }
    if ce_ontology::BrokerKind::is_in_process_label(rule.broker) {
        return None;
    }
    rule.static_topic
        .map(|s| (s.to_owned(), ce_ontology::TargetRefKind::Concrete))
        .or_else(|| resolve_bull_queue_fallback(rule.broker, is_pub, call.receiver))
}

fn apply_messaging_rules(
    ext: &DeclarativeExtension,
    call: &CallSite<'_>,
    recv_lower: &str,
    file_path: &str,
    pf: &mut ParsedFile,
    positive_type_match: bool,
    _resolved_recv_type: Option<&str>,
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
            || (!positive_type_match
                && !rule.receiver_hints.is_empty()
                && !receiver_matches(recv_lower, rule.receiver_hints))
        {
            continue;
        }
        let Some((topic, target_kind)) = resolve_rule_topic_entry(rule, call, is_pub) else {
            continue;
        };
        crate::semantics_structural::emit_messaging_node(
            pf,
            &call.enclosing_id,
            rule.broker,
            &topic,
            is_pub,
            Some(file_path),
            None,
            Some(target_kind),
        );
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
    if crate::lexicon::canonical()
        .non_topic_expr_tokens
        .contains(low.as_str())
    {
        return false;
    }
    t.bytes()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b':' | b'-' | b'$'))
}

fn is_ignored_http_receiver(recv_lower: &str) -> bool {
    let leaf = recv_lower.rsplit(['.', ':']).next().unwrap_or(recv_lower);
    "map|set|headers|params|searchparams|cache|store"
        .split('|')
        .any(|r| r == recv_lower || r == leaf)
}

fn is_global_fetch_receiver(recv_lower: &str) -> bool {
    if recv_lower.is_empty()
        || "window|globalthis|self|undici"
            .split('|')
            .any(|r| r == recv_lower)
    {
        return true;
    }
    let leaf = recv_lower.rsplit('.').next().unwrap_or(recv_lower);
    let looks_http_wrapper =
        leaf.ends_with("fetch") || leaf.ends_with("client") || recv_lower.contains("http");
    if !looks_http_wrapper {
        return false;
    }
    !"db|sql|redis|mongo|prisma|pg|mysql|query|cache|store|s3|minio|kafka|rabbit|amqp|grpc|graphql|apollo|ws|socket|imap|smtp|git"
        .split('|')
        .any(|bad| leaf.contains(bad))
}

fn apply_outbound_http_rules(
    ext: &DeclarativeExtension,
    call: &CallSite<'_>,
    recv_lower: &str,
    ctx: &SemanticContext<'_>,
    pf: &mut ParsedFile,
    positive_type_match: bool,
) {
    if ctx.is_test
        || crate::lexicon::is_generic_test_dir(ctx.file_path)
        || crate::lexicon::is_docs_or_example_dir(ctx.file_path)
    {
        return;
    }
    if ext.id == "axios"
        && ctx.matches_any_file_or_project_pattern(&["@angular/*"])
        && !ctx.matches_any_file_or_project_pattern(&["axios"])
    {
        return;
    }
    for rule in ext.outbound_http_rules {
        if !rule.methods.iter().any(|m| m.eq_ignore_ascii_case(call.method)) {
            continue;
        }
        if !positive_type_match {
            if rule.receiver_hints.is_empty() {
                if call.method.eq_ignore_ascii_case("fetch") && !is_global_fetch_receiver(recv_lower)
                {
                    continue;
                }
            } else if !receiver_matches(recv_lower, rule.receiver_hints) {
                continue;
            }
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
            extract_url_from_new_url_ctor(raw_arg0)
        };
        let arg0_str = extracted_obj_url
            .as_deref()
            .or_else(|| {
                call.args
                    .get(rule.url_arg_index)
                    .and_then(|a| a.string_value.as_deref())
            })
            .or_else(|| {
                (!raw_arg0.starts_with('{') && !raw_arg0.starts_with('[')).then_some(raw_arg0)
            })
            .unwrap_or("")
            .trim()
            .trim_matches(|c| matches!(c, '"' | '\'' | '`'));

        // Support `(verb, url, ...)` signatures such as `request('PATCH', url)` or `requestWithRetry('DELETE', routeKey)`
        let (mut http_method, url) = if call.args.len() > rule.url_arg_index + 1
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
        // Standard Fetch / HTTP RequestInit options object: `fetch(url, { method: 'POST', ... })`
        // or `request({ url, method: 'PUT' })`.
        if matches!(http_method, "GET" | "ANY" | "REQUEST") {
            let opts_raw = if raw_arg0.starts_with('{') {
                Some(raw_arg0)
            } else {
                call.args
                    .get(rule.url_arg_index + 1)
                    .map(|a| a.raw.trim())
                    .filter(|s| s.starts_with('{'))
            };
            if let Some(opts) = opts_raw
                && let Some(m) = extract_named_prop_from_object_literal(opts, "method")
                && let Some(v) = ce_ontology::EndpointVerb::from_token_ci(&m)
                && v != ce_ontology::EndpointVerb::Any
            {
                http_method = v.as_str();
            }
        }

        let effective_label = if rule.service_label == "axios-http" {
            "http"
        } else {
            rule.service_label
        };
        // Dedicated SaaS / Cloud / LLM SDK rules (`stripe:api`, `aws:lambda`, `gcp:kms`,
        // `llm:openai`, etc.) target a statically known service where `arg0` is a domain
        // identifier/request payload rather than an HTTP URL. Emit the concrete service
        // directly unless the call explicitly passes a full URI.
        if is_static_sdk_service_label(effective_label) && crate::uri::parse_uri(url).is_none() {
            let _ = emit_external_service_call(
                pf,
                ctx.file_path,
                &call.enclosing_id,
                effective_label,
                http_method,
                "",
                call.line,
            );
            continue;
        }
        if url.contains('\n') || url.len() > 500 {
            continue;
        }
        if url.is_empty() || url == "/" {
            let explicit_str_lit = call
                .args
                .get(rule.url_arg_index)
                .is_some_and(|a| a.string_value.is_some());
            if explicit_str_lit && crate::lexicon::is_http_client_receiver(recv_lower) {
                let target_tok = if url.is_empty() { recv_lower } else { url };
                let _ = emit_unresolved_external_service_call(
                    pf,
                    ctx.file_path,
                    &call.enclosing_id,
                    target_tok,
                    ce_ontology::TargetRefKind::SymbolExpr,
                    http_method,
                    call.line,
                );
            }
            continue;
        }
        let emitted = match classify_outbound_target(url, effective_label) {
            OutboundTarget::Concrete { service_name } => emit_external_service_call(
                pf,
                ctx.file_path,
                &call.enclosing_id,
                &service_name,
                http_method,
                url,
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
            OutboundTarget::Ignored => false,
        };
        let _ = emitted;
    }
}

/// Returns `true` when `service_label` is an opaque SaaS/Cloud/LLM SDK identifier
/// (`stripe:api`, `aws:lambda`, `gcp:kms`, `llm:openai`, `stripe`, etc.) whose call arguments
/// are domain payloads rather than HTTP URLs, excluding generic HTTP/RPC proxy wrappers.
fn is_static_sdk_service_label(label: &str) -> bool {
    if let Some((scheme, _)) = crate::uri::parse_opaque_uri(label) {
        let lower = scheme.to_ascii_lowercase();
        return !crate::lexicon::ast_http()
            .declarative_sdk_schemes
            .contains(lower.as_str())
            && !matches!(lower.as_str(), "yarp" | "ocelot" | "wcf" | "dapr");
    }
    crate::lexicon::is_static_sdk_service_label_lex(label)
}

fn extract_url_from_new_url_ctor(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    let after_new = trimmed.strip_prefix("new ").map(str::trim_start).unwrap_or(trimmed);
    let inner = after_new
        .strip_prefix("URL(")
        .and_then(|s| s.strip_suffix(')'))?
        .trim();
    let q = inner.as_bytes().first().copied()?;
    if !matches!(q, b'\'' | b'"' | b'`') {
        return None;
    }
    let bytes = inner.as_bytes();
    let mut i = 1usize;
    while i < bytes.len() {
        if bytes[i] == b'\\' && q != b'`' && i + 1 < bytes.len() {
            i += 2;
            continue;
        }
        if bytes[i] == q {
            let lit = inner[1..i].trim();
            if lit.is_empty() || lit.contains('\n') || lit.contains(' ') {
                return None;
            }
            if lit.starts_with("http://") || lit.starts_with("https://") {
                return Some(lit.to_owned());
            }
            let rest = inner[i + 1..].trim_start();
            if rest.starts_with(',') {
                return Some(format!("/{}", lit.trim_start_matches('/')));
            }
            return None;
        }
        i += 1;
    }
    None
}

fn extract_url_from_object_literal(raw_obj: &str) -> Option<String> {
    if let Some(quoted) = extract_named_prop_from_object_literal(raw_obj, "url") {
        return Some(quoted);
    }
    let mut rest = raw_obj;
    while let Some(idx) = rest.find("url") {
        let before_ok = idx == 0
            || (!rest.as_bytes()[idx - 1].is_ascii_alphanumeric()
                && rest.as_bytes()[idx - 1] != b'_');
        let after = &rest[idx + 3..];
        if before_ok && let Some(val) = after.trim_start().strip_prefix(':') {
            let token = val
                .trim_start()
                .split([',', '}', '\n'])
                .next()?
                .trim();
            if !token.is_empty() {
                return Some(token.to_owned());
            }
        }
        rest = after;
    }
    None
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
    if ctx.is_test
        || crate::lexicon::is_generic_test_dir(ctx.file_path)
        || crate::lexicon::is_docs_or_example_dir(ctx.file_path)
    {
        return;
    }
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
                let t = s.trim();
                (t.starts_with('/') || t.starts_with('*'))
                    && !t.starts_with('-')
                    && !t.contains("http://")
                    && !t.contains("https://")
                    && !crate::lexicon::is_mime_type_route(t)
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

pub(crate) fn infer_http_method(method: &str) -> &'static str {
    let lower = method.to_ascii_lowercase();
    let stem = lower
        .strip_suffix("async")
        .or_else(|| lower.strip_prefix("map"))
        .unwrap_or(lower.as_str());
    if stem == "del" {
        return ce_ontology::EndpointVerb::Delete.as_str();
    }
    if let Some(verb) = ce_ontology::EndpointVerb::from_token_ci(stem)
        && verb.is_http_verb()
    {
        return verb.as_str();
    }
    if let Some(verb) = ce_ontology::EndpointVerb::from_method_prefix(method)
        && verb.is_http_verb()
    {
        return verb.as_str();
    }
    "REQUEST"
}

enum OutboundTarget {
    Concrete {
        service_name: String,
    },
    Unresolved {
        target: String,
        kind: ce_ontology::TargetRefKind,
    },
    Ignored,
}

fn classify_outbound_target(url: &str, fallback: &str) -> OutboundTarget {
    let trimmed = url.trim().trim_matches(|c| matches!(c, '"' | '\'' | '`'));
    if let Some(parsed) = crate::uri::parse_uri(trimmed)
        && !parsed.host.contains('{')
        && !parsed.host.contains('+')
        && !parsed.host.contains('$')
    {
        if (crate::lexicon::is_non_service_domain(parsed.host)
            || crate::lexicon::is_meta_url_host(parsed.host))
            && !crate::lexicon::is_loopback_host(parsed.host)
        {
            return OutboundTarget::Ignored;
        }
        let host = match parsed.port {
            Some(port) => format!("{}:{port}", parsed.host),
            None => parsed.host.to_owned(),
        };
        return OutboundTarget::Concrete { service_name: host };
    }
    // Preserve leading template-variable expressions (`${apiBase}/validate`, `{baseUrl}/items`)
    // as `TemplateExpr` so L5 `ConstantsPass` can fold `{apiBase}` to a concrete external host,
    // while `LateBindingPass` still extracts `host_hint + route` if it stays symbolic.
    if trimmed.starts_with('/') {
        let sanitized = sanitize_template_route_path(trimmed);
        if sanitized.len() <= 120 {
            return OutboundTarget::Unresolved {
                target: sanitized,
                kind: ce_ontology::TargetRefKind::RelativeRoute,
            };
        }
    } else if trimmed.starts_with("${") || trimmed.starts_with('{') {
        let path_part = strip_leading_template_var(trimmed);
        if path_part.starts_with('/') {
            return OutboundTarget::Unresolved {
                target: trimmed.to_owned(),
                kind: ce_ontology::TargetRefKind::TemplateExpr,
            };
        } else if trimmed.starts_with("${") && path_part.starts_with("${") {
            return OutboundTarget::Unresolved {
                target: "/*".to_owned(),
                kind: ce_ontology::TargetRefKind::RelativeRoute,
            };
        }
    }
    if let Some(concat_path) = extract_concat_route_suffix(trimmed) {
        return OutboundTarget::Unresolved {
            target: concat_path.to_owned(),
            kind: ce_ontology::TargetRefKind::RelativeRoute,
        };
    }
    if is_symbolic_url_expr(trimmed)
        || trimmed
            .strip_prefix("...")
            .is_some_and(is_symbolic_url_expr)
    {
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
    let has_plus = s.contains('+');
    s.len() >= 3
        && s.len() <= 120
        && s.as_bytes()[0].is_ascii_alphabetic()
        && !s.contains('(')
        && !matches!(s, "true" | "false" | "null" | "undefined")
        && (!s.contains(' ') || has_plus)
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

#[derive(Debug, Clone)]
struct FluentChainHop<'a> {
    method: &'a str,
    generic_arg: Option<&'a str>,
    first_str_arg: Option<String>,
}

#[derive(Debug, Clone)]
struct CallbackRouteScope {
    enclosing_id: String,
    param: String,
    line_start: u32,
    line_end: u32,
    prefix: String,
}

fn split_fluent_chain<'a>(expr: &'a str) -> (&'a str, Vec<FluentChainHop<'a>>) {
    let trimmed = expr.trim();
    if trimmed.is_empty() {
        return ("", Vec::new());
    }
    let bytes = trimmed.as_bytes();
    let mut segments: Vec<&'a str> = Vec::new();
    let mut start = 0usize;
    let mut paren = 0i32;
    let mut bracket = 0i32;
    let mut brace = 0i32;
    let mut angle = 0i32;
    let mut quote: Option<u8> = None;
    let mut i = 0usize;
    while i < bytes.len() {
        let b = bytes[i];
        if let Some(q) = quote {
            if b == b'\\' && i + 1 < bytes.len() {
                i += 2;
                continue;
            }
            if b == q {
                quote = None;
            }
            i += 1;
            continue;
        }
        match b {
            b'"' | b'\'' | b'`' => quote = Some(b),
            b'(' => paren += 1,
            b')' => paren = (paren - 1).max(0),
            b'[' => bracket += 1,
            b']' => bracket = (bracket - 1).max(0),
            b'{' => brace += 1,
            b'}' => brace = (brace - 1).max(0),
            b'<' if paren == 0 && bracket == 0 && brace == 0 => angle += 1,
            b'>' if paren == 0 && bracket == 0 && brace == 0 => {
                if i == 0 || bytes[i - 1] != b'=' {
                    angle = (angle - 1).max(0);
                }
            }
            b'.' if paren == 0 && bracket == 0 && brace == 0 && angle == 0 => {
                let seg = trimmed[start..i].trim();
                if !seg.is_empty() {
                    segments.push(seg);
                }
                start = i + 1;
            }
            _ => {}
        }
        i += 1;
    }
    let tail = trimmed[start..].trim();
    if !tail.is_empty() {
        segments.push(tail);
    }

    let root = segments
        .first()
        .map(|s| {
            s.split(['(', '<'])
                .next()
                .unwrap_or(s)
                .trim()
        })
        .unwrap_or("");

    let mut hops = Vec::with_capacity(segments.len());
    for seg in segments {
        let (head, args_slice) = match seg.find('(') {
            Some(lp) => (&seg[..lp], seg.get(lp + 1..).unwrap_or("")),
            None => (seg, ""),
        };
        let (method, generic_arg) = match head.find('<') {
            Some(lt) => {
                let rest = &head[lt + 1..];
                let end = rest.find(['>', '<', ',']);
                let gen_arg = end
                    .map(|e| rest[..e].trim())
                    .filter(|s| !s.is_empty());
                (head[..lt].trim(), gen_arg)
            }
            None => (head.trim(), None),
        };
        let first_str_arg = extract_first_quoted_arg(args_slice);
        if !method.is_empty() {
            hops.push(FluentChainHop {
                method,
                generic_arg,
                first_str_arg,
            });
        }
    }
    (root, hops)
}

fn extract_first_quoted_arg(args: &str) -> Option<String> {
    let trimmed = args.trim_start();
    let q = trimmed
        .chars()
        .next()
        .filter(|c| matches!(c, '"' | '\'' | '`'))?;
    let mut i = 1usize;
    let bytes = trimmed.as_bytes();
    while i < bytes.len() {
        if bytes[i] == b'\\' && i + 1 < bytes.len() {
            i += 2;
            continue;
        }
        if bytes[i] == q as u8 {
            let val = trimmed[1..i].trim();
            return (!val.is_empty()).then(|| val.to_owned());
        }
        i += 1;
    }
    None
}

fn extract_builder_method_str_arg(raw: &str, method_name: &str) -> Option<String> {
    let needle = format!(".{method_name}(");
    let idx = raw.find(&needle)?;
    extract_first_quoted_arg(&raw[idx + needle.len()..])
}

fn extract_callback_param(cb_raw: &str) -> Option<String> {
    let t = cb_raw.trim();
    if let Some(arrow) = t.find("=>") {
        let lhs = t[..arrow].trim();
        let inner = lhs
            .strip_prefix('(')
            .and_then(|s| s.strip_suffix(')'))
            .unwrap_or(lhs)
            .split(',')
            .next()
            .unwrap_or("")
            .split(':')
            .next()
            .unwrap_or("")
            .trim();
        if !inner.is_empty() && inner.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_') {
            return Some(inner.to_owned());
        }
    }
    if let Some(lp) = t.find('(')
        && let Some(rp) = t[lp + 1..].find(')')
    {
        let params = t[lp + 1..lp + 1 + rp].trim();
        let first = params.split(',').next().unwrap_or("").trim();
        let ident = first
            .split([':', ' '])
            .next()
            .unwrap_or("")
            .trim();
        if !ident.is_empty() && ident.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_') {
            return Some(ident.to_owned());
        }
    }
    None
}

fn collect_callback_route_scopes(calls: &[CallSite<'_>]) -> Vec<CallbackRouteScope> {
    struct RawCbScope<'a> {
        call: &'a CallSite<'a>,
        seg_prefix: &'a str,
        param: String,
        line_start: u32,
        line_end: u32,
    }

    let lex = crate::lexicon::uast();
    let mut raw_scopes: Vec<RawCbScope<'_>> = Vec::new();
    for call in calls {
        if !lex
            .callback_scope_methods
            .contains(call.method.to_ascii_lowercase().as_str())
            || call.args.len() < 2
        {
            continue;
        }
        let Some(seg_prefix) = call
            .args
            .first()
            .and_then(|a| a.string_value.as_deref())
            .map(str::trim)
            .filter(|s| s.starts_with('/'))
        else {
            continue;
        };
        const CB_MARKERS: &[&str] = &["=>", "function", "func"];
        let Some(cb_arg) = call
            .args
            .iter()
            .skip(1)
            .find(|a| CB_MARKERS.iter().any(|m| a.raw.contains(m)))
        else {
            continue;
        };
        let Some(param) = extract_callback_param(cb_arg.raw) else {
            continue;
        };
        let raw_trim = cb_arg.raw.trim_end();
        let line_count = if raw_trim.ends_with("...") || raw_trim.ends_with('…') {
            64
        } else {
            cb_arg.raw.bytes().filter(|&b| b == b'\n').count() as u32
        };
        raw_scopes.push(RawCbScope {
            call,
            seg_prefix,
            param,
            line_start: call.line,
            line_end: call.line.saturating_add(line_count).saturating_add(1),
        });
    }

    // Sort outermost scopes before inner scopes (source order; wider span first on same line)
    // so post-order AST extraction never visits a child `.group(...)` before its parent.
    raw_scopes.sort_by_key(|s| (s.line_start, std::cmp::Reverse(s.line_end), s.call.col));

    let mut scopes: Vec<CallbackRouteScope> = Vec::with_capacity(raw_scopes.len());
    for raw in raw_scopes {
        let (root_ident, hops) = split_fluent_chain(raw.call.receiver);
        let mut prefix = String::new();
        for sc in scopes.iter().rev() {
            if sc.enclosing_id == raw.call.enclosing_id
                && sc.param == root_ident
                && raw.call.line >= sc.line_start
                && raw.call.line <= sc.line_end
            {
                prefix = sc.prefix.clone();
                break;
            }
        }
        for hop in &hops {
            if lex
                .callback_hop_methods
                .contains(hop.method.to_ascii_lowercase().as_str())
                && let Some(ref p) = hop.first_str_arg
                && p.starts_with('/')
            {
                prefix = crate::semantics_structural::join_route_segments(
                    (!prefix.is_empty()).then_some(prefix.as_str()),
                    p,
                );
            }
        }
        let full_prefix = crate::semantics_structural::join_route_segments(
            (!prefix.is_empty()).then_some(prefix.as_str()),
            raw.seg_prefix,
        );
        scopes.push(CallbackRouteScope {
            enclosing_id: raw.call.enclosing_id.clone(),
            param: raw.param,
            line_start: raw.line_start,
            line_end: raw.line_end,
            prefix: full_prefix,
        });
    }
    scopes
}

fn normalize_chi_braces_route(route: &str) -> String {
    if !route.contains('{') {
        return route.to_owned();
    }
    let mut out = String::with_capacity(route.len());
    let mut in_brace = false;
    for ch in route.chars() {
        if ch == '{' {
            in_brace = true;
            out.push('*');
        } else if ch == '}' {
            in_brace = false;
        } else if !in_brace {
            out.push(ch);
        }
    }
    out
}

fn is_valid_fluent_table_name(name: &str) -> bool {
    let t = name.trim();
    !t.is_empty()
        && t.len() <= 80
        && !t.starts_with('/')
        && !t.contains("://")
        && !t.contains([
            ' ', '\t', '\n', '\r', '(', ')', ';', ',', '<', '>', '[', ']', '{', '}', '?', '!',
        ])
        && t.len() > 1
        && !crate::lexicon::fluent().non_table_types.contains(t)
}

#[inline]
fn is_fluent_write_terminal(method_lower: &str) -> bool {
    crate::lexicon::fluent()
        .write_terminals
        .contains(method_lower)
}

#[inline]
fn is_fluent_read_terminal(method_lower: &str) -> bool {
    crate::lexicon::fluent()
        .read_terminals
        .contains(method_lower)
}

struct FluentOutputs<'a> {
    pf: &'a mut ParsedFile,
    seen_tables: &'a mut FxHashSet<String>,
    seen_endpoints: &'a mut FxHashSet<String>,
    seen_http_targets: &'a mut FxHashSet<(String, String)>,
    seen_topics: &'a mut FxHashSet<(String, String)>,
    seen_table_edges: &'a mut FxHashSet<(String, String, u16)>,
}

fn process_fluent_datastore_chain(
    call: &CallSite<'_>,
    meth_lower: &str,
    hops: &[FluentChainHop<'_>],
    has_ds_pkg: bool,
    ctx: &SemanticContext<'_>,
    out: &mut FluentOutputs<'_>,
) {
    let is_write = is_fluent_write_terminal(meth_lower);
    let is_read = !is_write && is_fluent_read_terminal(meth_lower);
    if (!is_write && !is_read) || hops.is_empty() {
        return;
    }
    let mut target_table: Option<String> = None;
    let mut matched_selector = false;
    for hop in hops {
        let hm = hop.method.to_ascii_lowercase();
        let is_selector = match hm.as_str() {
            "table" | "collection" => true,
            "from" | "into" | "query" => has_ds_pkg,
            _ => false,
        };
        if !is_selector {
            continue;
        }
        if let Some(ref s) = hop.first_str_arg
            && is_valid_fluent_table_name(s)
        {
            target_table = Some(s.clone());
            matched_selector = true;
            break;
        }
        if let Some(g) = hop.generic_arg
            && is_valid_fluent_table_name(g)
        {
            target_table = Some(g.to_owned());
            matched_selector = true;
            break;
        }
    }
    if matched_selector && let Some(tbl_name) = target_table {
        let tbl_id = crate::semantics_structural::ensure_table_node(
            out.pf,
            out.seen_tables,
            ctx.file_path,
            &tbl_name,
        );
        let rel = if is_write {
            RelationshipKind::WritesTo
        } else {
            RelationshipKind::ReadsFrom
        };
        if out
            .seen_table_edges
            .insert((call.enclosing_id.clone(), tbl_id.clone(), rel.id() as u16))
        {
            out.pf
                .add_edge(ExtractedEdge::new(&call.enclosing_id, &tbl_id, rel));
        }
    }
}

fn process_fluent_route_chain(
    call: &CallSite<'_>,
    meth_lower: &str,
    root_ident: &str,
    hops: &[FluentChainHop<'_>],
    cb_scopes: &[CallbackRouteScope],
    ctx: &SemanticContext<'_>,
    out: &mut FluentOutputs<'_>,
) {
    let inferred_verb = infer_http_method(call.method);
    if inferred_verb == "REQUEST" && meth_lower != "del" {
        return;
    }
    let Some(route_raw) = call
        .args
        .first()
        .and_then(|a| a.string_value.as_deref())
        .map(str::trim)
        .filter(|s| (s.starts_with('/') || s.starts_with('*')) && !s.contains("://"))
    else {
        return;
    };
    let mut prefix = String::new();
    for sc in cb_scopes.iter().rev() {
        if sc.enclosing_id == call.enclosing_id
            && sc.param == root_ident
            && call.line >= sc.line_start
            && call.line <= sc.line_end
        {
            prefix = sc.prefix.clone();
            break;
        }
    }
    for hop in hops {
        if matches!(
            hop.method.to_ascii_lowercase().as_str(),
            "group" | "route" | "prefix" | "scope" | "namespace"
        ) && let Some(ref seg) = hop.first_str_arg
            && seg.starts_with('/')
        {
            prefix = crate::semantics_structural::join_route_segments(
                (!prefix.is_empty()).then_some(prefix.as_str()),
                seg,
            );
        }
    }
    if prefix.is_empty() {
        return;
    }
    let raw_full = normalize_http_route(&prefix, route_raw);
    let full_route = if ctx.matches_any_file_or_project_pattern(&["github.com/go-chi/chi*"]) {
        normalize_chi_braces_route(&raw_full)
    } else {
        raw_full
    };
    let ep_id = ids::endpoint_id(ctx.project_name, inferred_verb, &full_route);
    if !out.seen_endpoints.insert(ep_id.clone()) {
        return;
    }
    let framework = if ctx.matches_any_file_or_project_pattern(&["hono"]) {
        "hono"
    } else if ctx.matches_any_file_or_project_pattern(&["*gin*"]) {
        "gin"
    } else {
        "router"
    };
    out.pf.add_node(
        ExtractedNode::new(&ep_id, NodeKind::Endpoint, format!("{inferred_verb}:{full_route}"))
            .with_path(ctx.file_path)
            .with_file_path(ctx.file_path)
            .with_prop("http_method", json!(inferred_verb))
            .with_prop("route", json!(full_route))
            .with_prop("framework", json!(framework))
            .with_prop("line", json!(call.line)),
    );
    out.pf.add_edge(ExtractedEdge::new(
        &call.enclosing_id,
        &ep_id,
        RelationshipKind::Exposes,
    ));
}

fn process_fluent_http_builder_chain(
    call: &CallSite<'_>,
    meth_lower: &str,
    root_ident: &str,
    hops: &[FluentChainHop<'_>],
    ctx: &SemanticContext<'_>,
    pf: &mut ParsedFile,
    seen_http_targets: &mut FxHashSet<(String, String)>,
) {
    const TERMINAL_VERBS: &[&str] = &[
        "retrieve",
        "exchange",
        "toentity",
        "tobodilessentity",
        "block",
        "send",
        "execute",
        "uri",
        "url",
    ];
    const WEBCLIENT_PKGS: &[&str] = &["*webflux*", "*webclient*", "*restclient*", "axios"];
    if ctx.is_test
        || crate::lexicon::is_generic_test_dir(ctx.file_path)
        || crate::lexicon::is_docs_or_example_dir(ctx.file_path)
        || !TERMINAL_VERBS.contains(&meth_lower)
    {
        return;
    }
    let hop_url = if matches!(meth_lower, "uri" | "url") {
        call.args
            .first()
            .and_then(|a| a.string_value.as_deref())
            .map(str::to_owned)
    } else {
        hops.iter().find_map(|h| {
            matches!(h.method.to_ascii_lowercase().as_str(), "uri" | "url")
                .then(|| h.first_str_arg.clone())
                .flatten()
        })
    };
    let Some(url) = hop_url.filter(|u| u.contains("://") || u.starts_with('/')) else {
        return;
    };
    let has_http_signal = hops.iter().any(|h| {
        h.method.eq_ignore_ascii_case("method")
            || ce_ontology::EndpointVerb::from_token_ci(h.method)
                .is_some_and(|v| v.is_http_verb())
    }) || root_ident.to_ascii_lowercase().contains("client")
        || ctx.matches_any_file_or_project_pattern(WEBCLIENT_PKGS);
    if !has_http_signal || !seen_http_targets.insert((call.enclosing_id.clone(), url.clone())) {
        return;
    }
    let verb = hops
        .iter()
        .find_map(|h| {
            let v = infer_http_method(h.method);
            (v != "REQUEST").then_some(v)
        })
        .unwrap_or("GET");
    match classify_outbound_target(&url, "http") {
        OutboundTarget::Concrete { service_name } => {
            emit_external_service_call(
                pf,
                ctx.file_path,
                &call.enclosing_id,
                &service_name,
                verb,
                &url,
                call.line,
            );
        }
        OutboundTarget::Unresolved { target, kind } => {
            emit_unresolved_external_service_call(
                pf,
                ctx.file_path,
                &call.enclosing_id,
                &target,
                kind,
                verb,
                call.line,
            );
        }
        OutboundTarget::Ignored => {}
    }
}

fn emit_fluent_topic_pub(
    pf: &mut ParsedFile,
    ctx: &SemanticContext<'_>,
    seen_topics: &mut FxHashSet<(String, String)>,
    enclosing_id: &str,
    broker: &str,
    topic: &str,
) {
    if seen_topics.insert((enclosing_id.to_owned(), topic.to_owned())) {
        let tid = ids::topic_id(broker, topic);
        pf.add_node(
            ExtractedNode::new(&tid, NodeKind::Topic, topic)
                .with_path(ctx.file_path)
                .with_file_path(ctx.file_path)
                .with_prop("broker", json!(broker)),
        );
        pf.add_edge(ExtractedEdge::new(
            enclosing_id,
            &tid,
            RelationshipKind::Publishes,
        ));
    }
}

fn emit_fluent_builder_topic(
    hops: &[FluentChainHop<'_>],
    call: &CallSite<'_>,
    ctx: &SemanticContext<'_>,
    pf: &mut ParsedFile,
    seen_topics: &mut FxHashSet<(String, String)>,
) {
    let topic_methods = &crate::lexicon::fluent_msg().topic_methods;
    let fluent_topic = hops.iter().find_map(|h| {
        topic_methods
            .contains(h.method.to_ascii_lowercase().as_str())
            .then(|| h.first_str_arg.clone())
            .flatten()
    });
    if let Some(topic) = fluent_topic {
        let broker = if hops.iter().any(|h| h.method.eq_ignore_ascii_case("newMessage"))
            || ctx.matches_any_file_or_project_pattern(&["*pulsar*"])
        {
            "pulsar"
        } else {
            "generic"
        };
        emit_fluent_topic_pub(pf, ctx, seen_topics, &call.enclosing_id, broker, &topic);
    }
}

fn emit_sns_sqs_builder_topics(
    raw: &str,
    enclosing_id: &str,
    ctx: &SemanticContext<'_>,
    pf: &mut ParsedFile,
    seen_topics: &mut FxHashSet<(String, String)>,
) {
    let sns_topic = extract_named_prop_from_object_literal(raw, "TopicArn")
        .or_else(|| extract_named_prop_from_object_literal(raw, "topicArn"))
        .or_else(|| extract_builder_method_str_arg(raw, "topicArn"));
    if let Some(topic) = sns_topic {
        emit_fluent_topic_pub(pf, ctx, seen_topics, enclosing_id, "sns", &topic);
    }
    let sqs_queue = extract_named_prop_from_object_literal(raw, "QueueUrl")
        .or_else(|| extract_named_prop_from_object_literal(raw, "queueUrl"))
        .or_else(|| extract_builder_method_str_arg(raw, "queueUrl"));
    if let Some(queue) = sqs_queue {
        emit_fluent_topic_pub(pf, ctx, seen_topics, enclosing_id, "sqs", &queue);
    }
}

fn emit_generic_publish_topic(
    call: &CallSite<'_>,
    root_ident: &str,
    ctx: &SemanticContext<'_>,
    pf: &mut ParsedFile,
    seen_topics: &mut FxHashSet<(String, String)>,
) {
    let Some(lt) = call.full_callee.find('<') else {
        return;
    };
    let Some(gt) = call.full_callee[lt + 1..].find('>') else {
        return;
    };
    let gen_ty = call.full_callee[lt + 1..lt + 1 + gt].trim();
    let simple_ty = gen_ty.rsplit(['.', ':']).next().unwrap_or(gen_ty).trim();
    let recv_low = root_ident.to_ascii_lowercase();
    let msg_pkg = ctx.matches_any_file_or_project_pattern(crate::lexicon::fluent().msg_packages);
    let recv_hint = crate::lexicon::fluent_msg()
        .recv_hints
        .iter()
        .any(|h| recv_low.contains(h));
    if !is_valid_fluent_table_name(simple_ty) || !(msg_pkg || recv_hint) {
        return;
    }
    let broker = if ctx.matches_any_file_or_project_pattern(&["*mediatr*"]) {
        "mediatr"
    } else if ctx.matches_any_file_or_project_pattern(&["*masstransit*"]) {
        "masstransit"
    } else {
        "generic"
    };
    emit_fluent_topic_pub(pf, ctx, seen_topics, &call.enclosing_id, broker, simple_ty);
}

fn process_fluent_messaging_chain(
    call: &CallSite<'_>,
    meth_lower: &str,
    root_ident: &str,
    hops: &[FluentChainHop<'_>],
    ctx: &SemanticContext<'_>,
    pf: &mut ParsedFile,
    seen_topics: &mut FxHashSet<(String, String)>,
) {
    if !crate::lexicon::fluent_msg()
        .send_methods
        .contains(meth_lower)
    {
        return;
    }
    emit_fluent_builder_topic(hops, call, ctx, pf, seen_topics);
    if let Some(arg0) = call.args.first() {
        emit_sns_sqs_builder_topics(arg0.raw.trim(), &call.enclosing_id, ctx, pf, seen_topics);
    }
    emit_generic_publish_topic(call, root_ident, ctx, pf, seen_topics);
}

pub(crate) fn apply_fluent_call_chains(
    calls: &[CallSite<'_>],
    ctx: &SemanticContext<'_>,
    pf: &mut ParsedFile,
    seen_tables: &mut FxHashSet<String>,
    seen_endpoints: &mut FxHashSet<String>,
) {
    if calls.is_empty() || ctx.is_test {
        return;
    }

    let cb_scopes = collect_callback_route_scopes(calls);
    let has_ds_pkg = ctx.matches_any_file_or_project_pattern(crate::lexicon::fluent().ds_packages);
    let mut seen_http_targets: FxHashSet<(String, String)> = FxHashSet::default();
    let mut seen_topics: FxHashSet<(String, String)> = FxHashSet::default();
    let mut seen_table_edges: FxHashSet<(String, String, u16)> = FxHashSet::default();
    let mut out = FluentOutputs {
        pf,
        seen_tables,
        seen_endpoints,
        seen_http_targets: &mut seen_http_targets,
        seen_topics: &mut seen_topics,
        seen_table_edges: &mut seen_table_edges,
    };

    for call in calls {
        let (root_ident, hops) = split_fluent_chain(call.receiver);
        let meth_lower = call.method.to_ascii_lowercase();
        process_fluent_datastore_chain(call, &meth_lower, &hops, has_ds_pkg, ctx, &mut out);
        process_fluent_route_chain(
            call,
            &meth_lower,
            root_ident,
            &hops,
            &cb_scopes,
            ctx,
            &mut out,
        );
        process_fluent_http_builder_chain(
            call,
            &meth_lower,
            root_ident,
            &hops,
            ctx,
            out.pf,
            out.seen_http_targets,
        );
        process_fluent_messaging_chain(
            call,
            &meth_lower,
            root_ident,
            &hops,
            ctx,
            out.pf,
            out.seen_topics,
        );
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
                raw: "'https://api.acme-api.io/v1/orders'",
                string_value: Some("https://api.acme-api.io/v1/orders".to_owned()),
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
            produced_packages: &[],
            is_test: true,
        };
        let mut pf_test = ParsedFile::new("test/cookies.js", "javascript");
        apply_outbound_http_rules(&ext, &call_api, "axios", &test_ctx, &mut pf_test, false);
        assert!(pf_test.nodes.is_empty(), "test file must not emit ExternalService");

        let prod_ctx = SemanticContext {
            file_path: "src/client.ts",
            project_name: "proj",
            imports: &[],
            project_packages: &[],
            produced_packages: &[],
            is_test: false,
        };
        let mut pf_prod = ParsedFile::new("src/client.ts", "typescript");
        apply_outbound_http_rules(&ext, &call_root, "request", &prod_ctx, &mut pf_prod, false);
        assert!(pf_prod.nodes.is_empty(), "bare '/' must not emit ExternalService");

        apply_outbound_http_rules(&ext, &call_api, "axios", &prod_ctx, &mut pf_prod, false);
        assert_eq!(pf_prod.nodes.len(), 1);
        assert_eq!(pf_prod.nodes[0].kind, NodeKind::ExternalService);
        assert_eq!(pf_prod.nodes[0].name, "api.acme-api.io");

        // Non-service placeholder / meta / code-host domains must be filtered.
        for non_svc_url in [
            "https://github.com/org/repo",
            "https://schema.org/Person",
            "https://example.com/v1/orders",
        ] {
            let call_non_svc = CallSite {
                receiver: "axios",
                method: "get",
                full_callee: "axios.get",
                args: vec![CallArg {
                    raw: non_svc_url,
                    string_value: Some(non_svc_url.to_owned()),
                    is_numeric: false,
                }],
                line: 14,
                col: 1,
                enclosing_id: "fn:1".to_owned(),
            };
            let mut pf_non_svc = ParsedFile::new("src/client.ts", "typescript");
            apply_outbound_http_rules(&ext, &call_non_svc, "axios", &prod_ctx, &mut pf_non_svc, false);
            assert!(
                pf_non_svc.nodes.is_empty(),
                "non-service domain {non_svc_url} must not emit ExternalService"
            );
        }

        // Static SaaS SDK label without colon (`stripe`) emits ExternalService even on payload args.
        let stripe_ext = DeclarativeExtension {
            id: "stripe",
            name: "Stripe",
            supported_patterns: &["stripe"],
            outbound_http_rules: &[OutboundHttpRule {
                methods: &["create"],
                receiver_hints: &["stripe"],
                url_arg_index: 0,
                service_label: "stripe",
            }],
            ..DeclarativeExtension::EMPTY
        };
        let call_stripe = CallSite {
            receiver: "stripe.charges",
            method: "create",
            full_callee: "stripe.charges.create",
            args: vec![CallArg {
                raw: "{ amount: 2000 }",
                string_value: None,
                is_numeric: false,
            }],
            line: 20,
            col: 1,
            enclosing_id: "fn:1".to_owned(),
        };
        let mut pf_stripe = ParsedFile::new("src/pay.ts", "typescript");
        apply_outbound_http_rules(&stripe_ext, &call_stripe, "stripe.charges", &prod_ctx, &mut pf_stripe, false);
        assert_eq!(pf_stripe.nodes.len(), 1);
        assert_eq!(pf_stripe.nodes[0].kind, NodeKind::ExternalService);
        assert_eq!(pf_stripe.nodes[0].name, "stripe");

        // Internal capability rule emits NodeKind::Capability, not ApiInUse.
        let cap_ext = DeclarativeExtension {
            id: "std-io",
            name: "Std IO",
            is_built_in: true,
            api_capability_rules: &[ApiCapabilityRule {
                methods: &["open"],
                receiver_hints: &["File"],
                require_receiver: true,
                require_empty_args: false,
                qualify_with_receiver: true,
                capability: "fs:io",
                is_internal_capability: true,
            }],
            ..DeclarativeExtension::EMPTY
        };
        let call_io = CallSite {
            receiver: "File",
            method: "open",
            full_callee: "File::open",
            args: vec![],
            line: 30,
            col: 1,
            enclosing_id: "fn:1".to_owned(),
        };
        let mut pf_cap = ParsedFile::new("src/main.rs", "rust");
        apply_api_capability_rules(&cap_ext, &call_io, &mut pf_cap);
        assert_eq!(pf_cap.nodes.len(), 1);
        assert_eq!(pf_cap.nodes[0].kind, NodeKind::Capability);

        // WHATWG `new URL('predict', url)` + Fetch `RequestInit { method: 'POST' }`
        let fetch_ext = DeclarativeExtension {
            id: "fetch",
            name: "Fetch API",
            is_built_in: true,
            outbound_http_rules: &[OutboundHttpRule {
                methods: &["fetch"],
                receiver_hints: &[],
                url_arg_index: 0,
                service_label: "http",
            }],
            ..DeclarativeExtension::EMPTY
        };
        let call_new_url = CallSite {
            receiver: "",
            method: "fetch",
            full_callee: "fetch",
            args: vec![
                CallArg {
                    raw: "new URL('predict', url)",
                    string_value: None,
                    is_numeric: false,
                },
                CallArg {
                    raw: "{ method: 'POST', body: formData }",
                    string_value: None,
                    is_numeric: false,
                },
            ],
            line: 171,
            col: 1,
            enclosing_id: "fn:predict".to_owned(),
        };
        let mut pf_fetch = ParsedFile::new("src/ml.repository.ts", "typescript");
        apply_outbound_http_rules(&fetch_ext, &call_new_url, "", &prod_ctx, &mut pf_fetch, false);
        assert_eq!(pf_fetch.nodes.len(), 1);
        assert_eq!(pf_fetch.nodes[0].name, "/predict");
        let prop = |k: &str| {
            pf_fetch.nodes[0]
                .properties
                .iter()
                .find(|(pk, _)| pk == k)
                .and_then(|(_, v)| v.as_str())
        };
        assert_eq!(prop("http_method"), Some("POST"));
        assert_eq!(prop("target_kind"), Some("relative_route"));

        // Leading template variable `{apiUrl}/validate` must remain `TemplateExpr` for L5 folding.
        assert!(matches!(
            classify_outbound_target("{apiUrl}/validate", "http"),
            OutboundTarget::Unresolved {
                ref target,
                kind: ce_ontology::TargetRefKind::TemplateExpr,
            } if target == "{apiUrl}/validate"
        ));

        // Spread argument `fetch(...args)` -> SymbolExpr; HTTP client wrapper `digestClient.fetch(input)` accepted,
        // while `redisClient.fetch(key)` stays rejected; empty-path `this.httpService.post('', formData)` emits SymbolExpr.
        assert!(matches!(
            classify_outbound_target("...args", "http"),
            OutboundTarget::Unresolved {
                ref target,
                kind: ce_ontology::TargetRefKind::SymbolExpr,
            } if target == "...args"
        ));
        assert!(is_global_fetch_receiver("digestclient"));
        assert!(!is_global_fetch_receiver("redisclient"));
        let call_empty = CallSite {
            receiver: "this.httpService",
            method: "post",
            full_callee: "this.httpService.post",
            args: vec![
                CallArg {
                    raw: "''",
                    string_value: Some(String::new()),
                    is_numeric: false,
                },
                CallArg {
                    raw: "formData",
                    string_value: None,
                    is_numeric: false,
                },
            ],
            line: 33,
            col: 1,
            enclosing_id: "fn:validate".to_owned(),
        };
        let mut pf_empty = ParsedFile::new("src/captcha.driver.ts", "typescript");
        apply_outbound_http_rules(&ext, &call_empty, "this.httpservice", &prod_ctx, &mut pf_empty, false);
        assert_eq!(pf_empty.nodes.len(), 1);
        assert_eq!(pf_empty.nodes[0].kind, NodeKind::ExternalService);
    }

    #[test]
    fn phase0_receiver_type_and_file_active_prevent_cross_library_false_positives() {
        let dynamo_ext = DeclarativeExtension {
            id: "aws-dynamodb-dotnet",
            name: "AWS DynamoDB",
            supported_patterns: &["AWSSDK.DynamoDBv2*", "Amazon.DynamoDBv2*"],
            receiver_types: &["IAmazonDynamoDB", "AmazonDynamoDBClient", "DynamoDBContext"],
            data_store_rules: &[DataStoreRule {
                methods: &["QueryAsync", "GetItemAsync"],
                receiver_hints: &["dynamo", "dynamodb"],
                db_engine: "DynamoDB",
                static_target: Some("aws:dynamodb"),
                is_write_methods: &[],
                emit_query: true,
                emit_dataset: false,
            }],
            ..DeclarativeExtension::EMPTY
        };
        let reg = ExtensionRegistry::new(vec![dynamo_ext]);

        // Case 1: Project depends on DynamoDB, but file only imports Azure.Data.Tables with `_tableClient: TableClient`.
        // Must hard-reject `aws:dynamodb`.
        let mut pf_azure = ParsedFile::new("src/EventRepository.cs", "csharp");
        pf_azure.add_var_binding("_tableClient", "TableClient");
        let sem_azure = FileSemantics {
            calls: vec![CallSite {
                receiver: "_tableClient",
                method: "QueryAsync",
                full_callee: "_tableClient.QueryAsync",
                args: vec![],
                line: 20,
                col: 1,
                enclosing_id: "fn:get".to_owned(),
            }],
            ..Default::default()
        };
        let ctx_azure = SemanticContext {
            file_path: "src/EventRepository.cs",
            project_name: "Core",
            imports: &["Azure".to_owned(), "Azure.Data.Tables".to_owned()],
            project_packages: &["AWSSDK.DynamoDBv2".to_owned(), "Azure.Data.Tables".to_owned()],
            produced_packages: &[],
            is_test: false,
        };
        reg.apply(&sem_azure, &ctx_azure, &mut pf_azure);
        assert!(
            !pf_azure.nodes.iter().any(|n| n.kind == NodeKind::Database),
            "TableClient must NEVER trigger aws:dynamodb: {:?}",
            pf_azure.nodes
        );

        // Case 2: Project depends on DynamoDB (DI / global using, no per-file `using`), and variable
        // is named `_store` (not in receiver_hints) with declared type `IAmazonDynamoDB`.
        // Positive receiver_types match MUST emit `aws:dynamodb`!
        let mut pf_di = ParsedFile::new("src/OrderStore.cs", "csharp");
        pf_di.add_var_binding("_store", "IAmazonDynamoDB");
        let sem_di = FileSemantics {
            calls: vec![CallSite {
                receiver: "_store",
                method: "QueryAsync",
                full_callee: "_store.QueryAsync",
                args: vec![],
                line: 30,
                col: 1,
                enclosing_id: "fn:load".to_owned(),
            }],
            ..Default::default()
        };
        let ctx_di = SemanticContext {
            file_path: "src/OrderStore.cs",
            project_name: "Core",
            imports: &[],
            project_packages: &["AWSSDK.DynamoDBv2".to_owned()],
            produced_packages: &[],
            is_test: false,
        };
        reg.apply(&sem_di, &ctx_di, &mut pf_di);
        assert!(
            pf_di
                .nodes
                .iter()
                .any(|n| n.kind == NodeKind::Database && n.name == "aws:dynamodb"),
            "IAmazonDynamoDB positive receiver_types match must emit aws:dynamodb even under DI: {:?}",
            pf_di.nodes
        );
    }

    #[test]
    fn import_pattern_handles_trailing_dot_and_symbolic_url_rejects_plain_spaces() {
        assert!(SemanticContext::single_import_matches_patterns(
            "Google.Cloud.PubSub.V1",
            &["Google.Cloud."]
        ));
        assert!(!SemanticContext::single_import_matches_patterns(
            "Google.Clouds.Foo",
            &["Google.Cloud."]
        ));
        assert!(!is_symbolic_url_expr("Summarize order"));
        assert!(is_symbolic_url_expr("apiBaseUrl"));
        assert!(is_symbolic_url_expr("baseUrl + path"));
    }

    #[test]
    fn fluent_call_chain_combinators_extract_db_routes_http_and_messaging() {
        let imports = vec!["knex".to_owned(), "hono".to_owned(), "pulsar-client".to_owned()];
        let pkgs = vec!["knex".to_owned(), "NHibernate".to_owned(), "MassTransit".to_owned()];
        let ctx = SemanticContext {
            file_path: "src/gateway.ts",
            project_name: "gateway",
            imports: &imports,
            project_packages: &pkgs,
            produced_packages: &[],
            is_test: false,
        };
        let calls = vec![
            CallSite {
                receiver: r#"db.table("orders").where("id", orderId).timeout(500)"#,
                method: "update",
                full_callee: "update",
                args: vec![],
                line: 10,
                col: 1,
                enclosing_id: "fn:run".to_owned(),
            },
            CallSite {
                receiver: r#"db.from("customers").where("active", true)"#,
                method: "select",
                full_callee: "select",
                args: vec![],
                line: 11,
                col: 1,
                enclosing_id: "fn:run".to_owned(),
            },
            CallSite {
                receiver: "session.Query<LedgerEntry>().Where(x => x != null)",
                method: "ToListAsync",
                full_callee: "ToListAsync",
                args: vec![],
                line: 12,
                col: 1,
                enclosing_id: "fn:run".to_owned(),
            },
            CallSite {
                receiver: r#"app.route("/api/v1").route("/orders")"#,
                method: "post",
                full_callee: "post",
                args: vec![CallArg {
                    raw: "\"/cancel\"",
                    string_value: Some("/cancel".to_owned()),
                    is_numeric: false,
                }],
                line: 13,
                col: 1,
                enclosing_id: "fn:run".to_owned(),
            },
            CallSite {
                receiver: "app",
                method: "group",
                full_callee: "app.group",
                args: vec![
                    CallArg {
                        raw: "\"/api/v2\"",
                        string_value: Some("/api/v2".to_owned()),
                        is_numeric: false,
                    },
                    CallArg {
                        raw: "(r: any) => {\n r.delete(\"/purge\", fn);\n}",
                        string_value: None,
                        is_numeric: false,
                    },
                ],
                line: 20,
                col: 1,
                enclosing_id: "fn:run".to_owned(),
            },
            CallSite {
                receiver: "r",
                method: "delete",
                full_callee: "r.delete",
                args: vec![CallArg {
                    raw: "\"/purge\"",
                    string_value: Some("/purge".to_owned()),
                    is_numeric: false,
                }],
                line: 21,
                col: 2,
                enclosing_id: "fn:run".to_owned(),
            },
            CallSite {
                receiver: r#"webClient.post().uri("https://payments.internal/v1/charge").header("X", "1")"#,
                method: "retrieve",
                full_callee: "retrieve",
                args: vec![],
                line: 25,
                col: 1,
                enclosing_id: "fn:run".to_owned(),
            },
            CallSite {
                receiver: r#"pulsar.newMessage().topic("billing.invoice.paid").key("1")"#,
                method: "sendAsync",
                full_callee: "sendAsync",
                args: vec![],
                line: 26,
                col: 1,
                enclosing_id: "fn:run".to_owned(),
            },
            CallSite {
                receiver: "snsClient",
                method: "publish",
                full_callee: "snsClient.publish",
                args: vec![CallArg {
                    raw: r#"PublishRequest.builder().topicArn("orders-dispatched").build()"#,
                    string_value: None,
                    is_numeric: false,
                }],
                line: 27,
                col: 1,
                enclosing_id: "fn:run".to_owned(),
            },
            CallSite {
                receiver: "bus",
                method: "Publish",
                full_callee: "bus.Publish<InvoicePaidEvent>",
                args: vec![],
                line: 28,
                col: 1,
                enclosing_id: "fn:run".to_owned(),
            },
        ];

        let mut pf = ParsedFile::new("src/gateway.ts", "typescript");
        let mut seen_tables = FxHashSet::default();
        let mut seen_eps = FxHashSet::default();
        apply_fluent_call_chains(&calls, &ctx, &mut pf, &mut seen_tables, &mut seen_eps);

        assert!(pf.edges.iter().any(|e| e.kind == RelationshipKind::WritesTo && e.to_id.contains("orders")));
        assert!(pf.edges.iter().any(|e| e.kind == RelationshipKind::ReadsFrom && e.to_id.contains("customers")));
        assert!(pf.edges.iter().any(|e| e.kind == RelationshipKind::ReadsFrom && e.to_id.contains("ledgerentry")));
        assert!(pf.nodes.iter().any(|n| n.kind == NodeKind::Endpoint && n.name == "POST:/api/v1/orders/cancel"));
        assert!(pf.nodes.iter().any(|n| n.kind == NodeKind::Endpoint && n.name == "DELETE:/api/v2/purge"));
        assert!(pf.nodes.iter().any(|n| n.kind == NodeKind::ExternalService && n.properties.iter().any(|(k, v)| k == "target" && v == "https://payments.internal/v1/charge")));
        assert!(pf.nodes.iter().any(|n| n.kind == NodeKind::Topic && n.name == "billing.invoice.paid"));
        assert!(pf.nodes.iter().any(|n| n.kind == NodeKind::Topic && n.name == "orders-dispatched"));
        assert!(pf.nodes.iter().any(|n| n.kind == NodeKind::Topic && n.name == "InvoicePaidEvent"));
    }
}
