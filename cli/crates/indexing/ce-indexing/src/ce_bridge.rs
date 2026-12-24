//! Pure-UAST, strictly-typed bridge connecting all 26 `ce-semantics` platform bundles
//! into `ce-indexing`'s [`SemanticsRegistry`] with zero `serde_json::Value` properties.

use std::sync::{Arc, LazyLock};

use ce_ontology::{CallLiteralRole, GraphNode, NodeData};
use ce_parser_sdk::ParserId;
use ce_semantics::{
    abap::AbapSemantics, apple::AppleSemantics, beam::BeamSemantics, cobol::CobolSemantics,
    coldfusion::ColdfusionSemantics, cpp::CppSemantics, dart::DartSemantics,
    dotnet::DotnetSemantics, go::GoSemantics, haskell::HaskellSemantics, infra::InfraSemantics,
    js::JsSemantics, jvm::JvmSemantics, lua::LuaSemantics, ocaml::OcamlSemantics,
    perl::PerlSemantics, php::PhpSemantics,
    polyglot::{
        EnterpriseSemantics, HdlSemantics, ScientificSemantics, TemplateSemantics, Web3Semantics,
    },
    python::PythonSemantics, ruby::RubySemantics,
    rust::RustSemantics, typed_bridge, zig::ZigSemantics, BaseTypeSite, CallArg, CallSite,
    DecoratorSite, FileSemantics, LanguageSemantics as CeLanguageSemantics, MemberTypeSite,
    MethodSite, SemanticContext as CeSemanticContext,
    SemanticFileContext as CeSemanticFileContext, SemanticsRegistry as CeSemanticsRegistry,
};
use ce_uast::enricher::ScopeAnalysisProfile;
use ce_uast::{NodeId, UastArena};
use rustc_hash::{FxHashMap, FxHashSet};

use crate::ids;
use crate::semantics::{
    ExtensionRuleSet, LanguageSemanticProfile, LanguageSemantics, SemanticFileContext,
    SemanticsRegistry,
};
use crate::snapshot::{
    Layer3FilePayload, Layer4Edge, Layer4FilePayload, Layer4UnresolvedRef, LocalNodeIdx,
    SnapshotNodeRef,
};

/// Compiled once per process so repeated scans in long-running `ce mcp` / `ce serve`
/// processes never leak profile allocations or recompile all 26 platform bundles.
static ALL_PLATFORM_ADAPTERS: LazyLock<Vec<Arc<dyn LanguageSemantics>>> = LazyLock::new(|| {
    let mut ce_reg = CeSemanticsRegistry::new();
    ce_reg
        .register_platform(&AbapSemantics)
        .register_platform(&AppleSemantics)
        .register_platform(&BeamSemantics)
        .register_platform(&CobolSemantics)
        .register_platform(&ColdfusionSemantics)
        .register_platform(&CppSemantics)
        .register_platform(&DartSemantics)
        .register_platform(&DotnetSemantics)
        .register_platform(&EnterpriseSemantics)
        .register_platform(&GoSemantics)
        .register_platform(&HaskellSemantics)
        .register_platform(&HdlSemantics)
        .register_platform(&InfraSemantics)
        .register_platform(&JsSemantics)
        .register_platform(&JvmSemantics)
        .register_platform(&LuaSemantics)
        .register_platform(&OcamlSemantics)
        .register_platform(&PerlSemantics)
        .register_platform(&PhpSemantics)
        .register_platform(&PythonSemantics)
        .register_platform(&RubySemantics)
        .register_platform(&RustSemantics)
        .register_platform(&ScientificSemantics)
        .register_platform(&TemplateSemantics)
        .register_platform(&Web3Semantics)
        .register_platform(&ZigSemantics);

    let mut adapters: Vec<Arc<dyn LanguageSemantics>> = ce_reg
        .entries()
        .map(|(_id, sem)| Arc::new(CeSemanticsAdapter::new(Arc::clone(sem))) as Arc<dyn LanguageSemantics>)
        .collect();
    for cfg_id in [
        ParserId("json"),
        ParserId("xml"),
        ParserId("yaml"),
        ParserId("toml"),
        ParserId("dotenv"),
        ParserId("properties"),
    ] {
        adapters.push(Arc::new(ConfigFileSemantics(cfg_id)));
    }
    adapters
});

/// Registers all 21 `ce-semantics` platform bundles into a v2 [`SemanticsRegistry`].
pub fn register_all_platforms(target: &mut SemanticsRegistry) {
    for adapter in ALL_PLATFORM_ADAPTERS.iter() {
        target.register_shared(Arc::clone(adapter));
    }
}

struct CeSemanticsAdapter {
    inner: Arc<dyn CeLanguageSemantics>,
    profile: &'static LanguageSemanticProfile,
}

impl CeSemanticsAdapter {
    fn new(inner: Arc<dyn CeLanguageSemantics>) -> Self {
        let ce_prof = inner.semantic_profile();
        let ext_reg = inner.extension_registry();

        let mut sql_sink_methods: Vec<&'static str> =
            LanguageSemanticProfile::EMPTY.sql_sink_methods.to_vec();
        let mut http_client_methods: Vec<&'static str> =
            LanguageSemanticProfile::EMPTY.http_client_methods.to_vec();
        let mut entity_set_wrappers: Vec<&'static str> =
            LanguageSemanticProfile::EMPTY.entity_set_wrappers.to_vec();

        if let Some(reg) = ext_reg {
            for ext in reg.extensions() {
                for r in ext.sql_sink_rules {
                    // Skip receiver-scoped or SQL-text-gated methods (e.g. `sqlite.get/all/run`)
                    // and generic collection verbs (`any`/`one`/`none`) so receiver-agnostic
                    // argument propagation never misclassifies `config.get("port")` or `map.get(k)`
                    // as SQL query sinks.
                    if !r.receiver_hints.is_empty() || r.require_sql_text {
                        continue;
                    }
                    for &m in r.methods {
                        let low = m.to_ascii_lowercase();
                        let is_unambiguous_sql =
                            ce_semantics::ast_common::classify_call_literal_nature(m, 0, m)
                                == "SqlQuery"
                                || low.contains("exec")
                                || low.contains("prepare");
                        if is_unambiguous_sql && !sql_sink_methods.contains(&m) {
                            sql_sink_methods.push(m);
                        }
                    }
                }
                for r in ext.outbound_http_rules {
                    // For receiver-scoped rules (e.g. OkHttp `Request.Builder.url(...)`),
                    // only promote unambiguous HTTP client verbs/callees into the receiver-agnostic
                    // `http_client_methods` list so `URL("https://...")` / `.url()` / `.set()`
                    // never fire as HTTP requests.
                    for &m in r.methods {
                        if !r.receiver_hints.is_empty()
                            && !ce_semantics::lexicon::is_http_client_callee(m)
                        {
                            continue;
                        }
                        if !http_client_methods.contains(&m) {
                            http_client_methods.push(m);
                        }
                    }
                }
                for r in ext.entity_set_rules {
                    for &w in r.wrapper_types {
                        if !entity_set_wrappers.contains(&w) {
                            entity_set_wrappers.push(w);
                        }
                    }
                }
            }
        }

        let mut cache_read = Vec::new();
        cache_read.extend_from_slice(ce_prof.cache_read_through_methods);
        cache_read.extend_from_slice(ce_prof.cache_read_methods);
        if cache_read.is_empty() {
            cache_read.extend_from_slice(LanguageSemanticProfile::EMPTY.cache_read_methods);
        }

        let cache_write = if ce_prof.cache_write_methods.is_empty() {
            LanguageSemanticProfile::EMPTY.cache_write_methods
        } else {
            ce_prof.cache_write_methods
        };
        let cache_inv = if ce_prof.cache_invalidate_methods.is_empty() {
            LanguageSemanticProfile::EMPTY.cache_invalidate_methods
        } else {
            ce_prof.cache_invalidate_methods
        };
        let test_anns = if ce_prof.test_annotations.is_empty() {
            LanguageSemanticProfile::EMPTY.test_annotations
        } else {
            ce_prof.test_annotations
        };
        let tx_methods = if ce_prof.explicit_tx_methods.is_empty() {
            LanguageSemanticProfile::EMPTY.transaction_methods
        } else {
            ce_prof.explicit_tx_methods
        };
        let auth_anns = if ce_prof.auth_annotations.is_empty() {
            LanguageSemanticProfile::EMPTY.auth_annotations
        } else {
            ce_prof.auth_annotations
        };

        let cache_recv = if ce_prof.cache_receiver_engines.is_empty() {
            LanguageSemanticProfile::EMPTY.cache_receiver_engines
        } else {
            ce_prof.cache_receiver_engines
        };
        let leaked_profile: &'static LanguageSemanticProfile =
            Box::leak(Box::new(LanguageSemanticProfile {
                test_annotations: test_anns,
                transaction_methods: tx_methods,
                transaction_annotations: LanguageSemanticProfile::EMPTY.transaction_annotations,
                cache_read_methods: Box::leak(cache_read.into_boxed_slice()),
                cache_write_methods: cache_write,
                cache_invalidate_methods: cache_inv,
                cache_receiver_engines: cache_recv,
                auth_annotations: auth_anns,
                job_annotations: LanguageSemanticProfile::EMPTY.job_annotations,
                cqrs_publish_methods: LanguageSemanticProfile::EMPTY.cqrs_publish_methods,
                cqrs_handler_bases: LanguageSemanticProfile::EMPTY.cqrs_handler_bases,
                cqrs_marker_types: LanguageSemanticProfile::EMPTY.cqrs_marker_types,
                db_context_bases: LanguageSemanticProfile::EMPTY.db_context_bases,
                entity_set_wrappers: Box::leak(entity_set_wrappers.into_boxed_slice()),
                sql_sink_methods: Box::leak(sql_sink_methods.into_boxed_slice()),
                http_client_methods: Box::leak(http_client_methods.into_boxed_slice()),
                route_mount_methods: typed_bridge::default_vocab::ROUTE_MOUNT_METHODS,
                global_prefix_methods: typed_bridge::default_vocab::GLOBAL_PREFIX_METHODS,
                builtin_callables: ce_prof.builtin_callables,
            }));

        Self {
            inner,
            profile: leaked_profile,
        }
    }
}

impl LanguageSemantics for CeSemanticsAdapter {
    fn parser_id(&self) -> ParserId {
        self.inner.parser_id()
    }

    fn scope_profile(&self) -> ScopeAnalysisProfile<'static> {
        typed_bridge::enrich_scope_profile(self.inner.scope_profile())
    }

    fn semantic_profile(&self) -> &'static LanguageSemanticProfile {
        self.profile
    }

    fn ce_semantic_profile(&self) -> &'static ce_semantics::LanguageSemanticProfile {
        self.inner.semantic_profile()
    }

    fn extension_rules(&self) -> Option<&ExtensionRuleSet> {
        None
    }

    fn requires_live_uast_for_l4(&self) -> bool {
        self.inner.requires_live_uast()
    }

    fn classify_call_literal_role(
        &self,
        callee: &str,
        value: &str,
        is_numeric: bool,
    ) -> CallLiteralRole {
        self.inner
            .classify_call_literal_role(callee, value, is_numeric)
    }

    fn apply_uast_hook(
        &self,
        arena: Option<&UastArena>,
        root: Option<NodeId>,
        ctx: &SemanticFileContext<'_>,
        l3: &Layer3FilePayload,
        l4: &mut Layer4FilePayload,
    ) {
        let mut delta = typed_bridge::TypedLayer4Delta::default();
        let has_ext_reg = self.inner.extension_registry().is_some();
        let run_uast_hook = matches!((arena, root, ctx.source), (Some(_), Some(_), Some(_)))
            && self.inner.requires_live_uast();

        let mut full_callees_buf: Vec<String> = Vec::new();
        let mut enriched_recvs_buf: Vec<String> = Vec::new();
        let sem_ctx_opt = (has_ext_reg || run_uast_hook).then(|| CeSemanticContext {
            file_path: ctx.rel_path,
            project_name: ctx.project_key,
            imports: &l3.semantics.imports,
            project_packages: ctx.project_packages,
            produced_packages: ctx.produced_packages,
            is_test: ctx.is_test,
        });
        let file_sem = sem_ctx_opt.as_ref().map(|sem_ctx| {
            build_ce_file_semantics(
                ctx.rel_path,
                l3,
                self.inner.extension_registry(),
                Some(sem_ctx),
                &mut enriched_recvs_buf,
                &mut full_callees_buf,
            )
        });

        if let (Some(reg), Some(sem), Some(sem_ctx)) =
            (self.inner.extension_registry(), file_sem.as_ref(), sem_ctx_opt.as_ref())
        {
            delta.extend(typed_bridge::apply_extension_registry_typed(
                reg,
                sem,
                sem_ctx,
                self.inner.parser_id().as_str(),
            ));
        }

        if run_uast_hook
            && let (Some(arena), Some(root), Some(source)) = (arena, root, ctx.source)
        {
            let ce_ctx = CeSemanticFileContext {
                file_path: ctx.rel_path,
                source,
                project_id: None,
                project_name: Some(ctx.project_key),
                is_test_project: ctx.is_test,
                project_packages: ctx.project_packages,
                is_test_file: ctx.is_test,
            };
            let run_fw_patch = l3.nodes.iter().any(|n| {
                matches!(
                    &n.data,
                    NodeData::Function(fp) if fp.is_test && fp.test_framework.is_none()
                )
            });
            delta.extend(typed_bridge::apply_uast_hook_typed(
                self.inner.as_ref(),
                arena,
                root,
                &ce_ctx,
                file_sem.unwrap_or_default(),
                l3.semantics.imports.clone(),
            ));
            typed_bridge::enrich_delta_endpoint_payload_types(arena, root, source, &mut delta);
            if run_fw_patch {
                let mut fw_recvs = Vec::new();
                let mut fw_callees = Vec::new();
                let fw_file_sem = build_ce_file_semantics(
                    ctx.rel_path,
                    l3,
                    None,
                    None,
                    &mut fw_recvs,
                    &mut fw_callees,
                );
                append_function_framework_patches(
                    self.inner.as_ref(),
                    arena,
                    root,
                    &ce_ctx,
                    l3,
                    fw_file_sem,
                    &mut delta,
                );
            }
        }

        merge_typed_delta(ctx, self.profile, l3, delta, l4);
    }
}

/// Pure-UAST configuration file semantics adapter (`appsettings*.json`, `web.config`,
/// `wrangler.toml`/`.jsonc`/`.json`, `application*.yml`, `bootstrap*.yml`, `persistence.xml`, `web.xml`).
struct ConfigFileSemantics(ParserId);

impl LanguageSemantics for ConfigFileSemantics {
    fn parser_id(&self) -> ParserId {
        self.0
    }

    fn requires_live_uast_for_l4(&self) -> bool {
        true
    }

    fn apply_uast_hook(
        &self,
        arena: Option<&UastArena>,
        root: Option<NodeId>,
        ctx: &SemanticFileContext<'_>,
        l3: &Layer3FilePayload,
        l4: &mut Layer4FilePayload,
    ) {
        if let (Some(arena), Some(root), Some(source)) = (arena, root, ctx.source) {
            let delta = typed_bridge::apply_config_uast_typed(
                arena,
                root,
                source,
                ctx.rel_path,
                self.0.as_str(),
            );
            merge_typed_delta(ctx, &LanguageSemanticProfile::EMPTY, l3, delta, l4);
        }
    }
}

fn l3_node_id<'a>(l3: &'a Layer3FilePayload, local: LocalNodeIdx, file_id: &'a str) -> String {
    if local.0 == 0 {
        return file_id.to_owned();
    }
    l3.nodes
        .get(local.index().saturating_sub(1))
        .map(|n| n.id.clone())
        .unwrap_or_else(|| file_id.to_owned())
}

/// Pre-indexed `O(1)` lookup tables for per-file receiver type resolution,
/// preserving exact first-match order of linear `.iter().find(...)`.
struct ReceiverTypeIndex<'a> {
    param_types: FxHashMap<(LocalNodeIdx, &'a str), &'a str>,
    scoped_vars: FxHashMap<(LocalNodeIdx, &'a str), (usize, &'a str)>,
    global_vars: FxHashMap<&'a str, (usize, &'a str)>,
}

impl<'a> ReceiverTypeIndex<'a> {
    fn build(l3: &'a Layer3FilePayload) -> Self {
        let mut param_types: FxHashMap<(LocalNodeIdx, &'a str), &'a str> =
            FxHashMap::with_capacity_and_hasher(l3.fn_params.len(), Default::default());
        for p in &l3.fn_params {
            if let Some(ref dt) = p.data_type {
                let short = dt.split('<').next().unwrap_or(dt).trim();
                if !short.is_empty() {
                    param_types
                        .entry((p.function, p.name.as_str()))
                        .or_insert(short);
                }
            }
        }
        let mut scoped_vars: FxHashMap<(LocalNodeIdx, &'a str), (usize, &'a str)> =
            FxHashMap::with_capacity_and_hasher(l3.var_bindings.len(), Default::default());
        let mut global_vars: FxHashMap<&'a str, (usize, &'a str)> = FxHashMap::default();
        for (idx, v) in l3.var_bindings.iter().enumerate() {
            // Only real type names belong in `ReceiverTypeIndex` — skip call-return markers
            // (`client.Topic()`, `_factory.CreateClient()`), index markers (`arr[]`), and
            // dotted field aliases so Layer 4 receiver-name trackers stay intact.
            if v.type_name.contains('(') || v.type_name.contains('[') {
                continue;
            }
            let short = v
                .type_name
                .split('<')
                .next()
                .unwrap_or(&v.type_name)
                .trim();
            if short.is_empty() {
                continue;
            }
            if v.scope.0 == 0 {
                global_vars.entry(v.var_name.as_str()).or_insert((idx, short));
            } else {
                scoped_vars
                    .entry((v.scope, v.var_name.as_str()))
                    .or_insert((idx, short));
            }
        }
        Self {
            param_types,
            scoped_vars,
            global_vars,
        }
    }

    #[inline]
    fn resolve(&self, enclosing: LocalNodeIdx, recv: &str) -> Option<&'a str> {
        let trimmed = recv.trim();
        let key = if let Some(rest) = trimmed
            .strip_prefix("this.")
            .or_else(|| trimmed.strip_prefix("self."))
        {
            if rest.contains('.') {
                return None;
            }
            rest.trim()
        } else if trimmed.contains('.') {
            // Dotted field chain (e.g. `s.client`): attaching the outer struct type (`s`'s type)
            // onto `s.client` corrupts the leaf field name (`client`) needed by downstream hooks.
            return None;
        } else {
            trimmed
        };
        if key.is_empty() {
            return None;
        }
        if let Some(&ty) = self.param_types.get(&(enclosing, key)) {
            return Some(ty);
        }
        match (
            self.scoped_vars.get(&(enclosing, key)),
            self.global_vars.get(key),
        ) {
            (Some(&(i1, t1)), Some(&(i2, t2))) => Some(if i1 <= i2 { t1 } else { t2 }),
            (Some(&(_, t)), None) | (None, Some(&(_, t))) => Some(t),
            (None, None) => None,
        }
    }
}

#[inline]
fn contains_ascii_case_insensitive(haystack: &str, needle: &str) -> bool {
    let h = haystack.as_bytes();
    let n = needle.as_bytes();
    if n.is_empty() {
        return true;
    }
    if n.len() > h.len() {
        return false;
    }
    h.windows(n.len()).any(|w| w.eq_ignore_ascii_case(n))
}

fn messaging_object_hint(
    active_rules: &[&ce_semantics::MessagingRule],
    method: &str,
    recv: &str,
    args: &[crate::snapshot::CachedArg],
) -> Option<&'static str> {
    if active_rules.is_empty() || args.is_empty() {
        return None;
    }
    for rule in active_rules {
        let matches_m = rule
            .publish_methods
            .iter()
            .chain(rule.subscribe_methods.iter())
            .any(|m| m.eq_ignore_ascii_case(method));
        if !matches_m || rule.receiver_hints.is_empty() {
            continue;
        }
        if rule
            .receiver_hints
            .iter()
            .any(|h| contains_ascii_case_insensitive(recv, h))
        {
            continue;
        }
        if let Some(arg) = args.get(rule.topic_arg_index) {
            let raw = arg.raw.trim();
            if raw.starts_with('{') && raw.contains(':') {
                return Some(rule.receiver_hints[0]);
            }
        }
    }
    None
}

fn build_ce_file_semantics<'a>(
    rel_path: &str,
    l3: &'a Layer3FilePayload,
    ext_reg: Option<&ce_semantics::ExtensionRegistry>,
    sem_ctx: Option<&CeSemanticContext<'_>>,
    enriched_recvs: &'a mut Vec<String>,
    full_callees: &'a mut Vec<String>,
) -> FileSemantics<'a> {
    let file_id = ids::file_id(rel_path);
    let sem = &l3.semantics;

    enriched_recvs.clear();
    full_callees.clear();
    enriched_recvs.reserve(sem.calls.len());
    full_callees.reserve(sem.calls.len());

    let recv_index = (!sem.calls.is_empty()).then(|| ReceiverTypeIndex::build(l3));
    let active_msg_rules: Vec<&ce_semantics::MessagingRule> =
        if let (false, Some(reg), Some(ctx)) = (sem.calls.is_empty(), ext_reg, sem_ctx) {
            reg.extensions()
                .iter()
                .filter(|ext| {
                    !ext.messaging_rules.is_empty()
                        && (ext.is_built_in
                            || ctx.matches_any_file_or_project_pattern(ext.supported_patterns))
                })
                .flat_map(|ext| ext.messaging_rules.iter())
                .collect()
        } else {
            Vec::new()
        };

    for c in &sem.calls {
        let mut recv = c.receiver.clone();
        if !recv.is_empty() {
            if let Some(ref idx) = recv_index
                && let Some(ty) = idx.resolve(c.enclosing, &recv)
                && !contains_ascii_case_insensitive(&recv, ty)
            {
                recv.push(':');
                recv.push_str(ty);
            }
            if !active_msg_rules.is_empty()
                && let Some(hint) =
                    messaging_object_hint(&active_msg_rules, &c.method, &recv, &c.args)
            {
                recv.push(':');
                recv.push_str(hint);
            }
        }
        if c.receiver.is_empty() {
            full_callees.push(c.method.clone());
        } else {
            let mut full = String::with_capacity(c.receiver.len() + 1 + c.method.len());
            full.push_str(&c.receiver);
            full.push('.');
            full.push_str(&c.method);
            full_callees.push(full);
        }
        enriched_recvs.push(recv);
    }

    let l3_enclosing_is_test = |idx: LocalNodeIdx| -> bool {
        if idx.0 == 0 {
            return false;
        }
        l3.nodes
            .get((idx.0 - 1) as usize)
            .is_some_and(|n| matches!(&n.data, NodeData::Function(fp) if fp.is_test))
    };

    let calls = sem
        .calls
        .iter()
        .zip(enriched_recvs.iter().zip(full_callees.iter()))
        .filter(|(c, _)| sem_ctx.is_some_and(|sc| sc.is_test) || !l3_enclosing_is_test(c.enclosing))
        .map(|(c, (recv_s, full))| CallSite {
            receiver: recv_s.as_str(),
            method: c.method.as_str(),
            full_callee: full.as_str(),
            args: c
                .args
                .iter()
                .map(|a| {
                    let sv = a.string_value.clone().or_else(|| {
                        let raw_t = a.raw.trim();
                        let fn_name = raw_t.strip_suffix("()")?.trim();
                        (!fn_name.is_empty()
                            && fn_name
                                .chars()
                                .all(|ch| ch.is_ascii_alphanumeric() || ch == '_'))
                        .then(|| format!("{{{fn_name}}}"))
                    });
                    CallArg {
                        raw: a.raw.as_str(),
                        string_value: sv,
                        is_numeric: a.is_numeric,
                    }
                })
                .collect(),
            line: c.line,
            col: c.col,
            enclosing_id: l3_node_id(l3, c.enclosing, &file_id),
        })
        .collect();

    let decorators = sem
        .decorators
        .iter()
        .map(|d| DecoratorSite {
            name: d.name.as_str(),
            args: d
                .args
                .iter()
                .map(|a| CallArg {
                    raw: a.raw.as_str(),
                    string_value: a.string_value.clone(),
                    is_numeric: a.is_numeric,
                })
                .collect(),
            line: d.line,
            owner_id: l3_node_id(l3, d.owner, &file_id),
            target_id: l3_node_id(l3, d.target, &file_id),
            target_name: d.target_name.clone(),
            class_route_prefix: String::new(),
            is_type_level: d.is_type_level,
        })
        .collect();

    let member_types = sem
        .member_types
        .iter()
        .map(|m| MemberTypeSite {
            parent_id: l3_node_id(l3, m.owner, &file_id),
            member_id: l3_node_id(l3, m.member, &file_id),
            member_name: m.member_name.as_str(),
            type_raw: m.type_raw.as_str(),
            line: m.line,
        })
        .collect();

    let base_types = sem
        .base_types
        .iter()
        .map(|b| {
            let simple = b
                .base_raw
                .split('<')
                .next()
                .unwrap_or(b.base_raw.as_str())
                .rsplit(['.', ':'])
                .next()
                .unwrap_or(b.base_raw.as_str())
                .trim();
            BaseTypeSite {
                type_id: l3_node_id(l3, b.owner, &file_id),
                type_name: b.owner_name.as_str(),
                base_raw: b.base_raw.as_str(),
                base_simple: simple,
                line: b.line,
                is_test: l3.is_test,
                is_interface_decl: b.is_interface_decl,
            }
        })
        .collect();

    // Map methods to their owning type via `HasMethod` edges inside `l3.edges`.
    let mut fn_owner: FxHashMap<LocalNodeIdx, LocalNodeIdx> = FxHashMap::default();
    for e in &l3.edges {
        if e.kind == ce_ontology::RelationshipKind::HasMethod {
            fn_owner.insert(e.to, e.from);
        }
    }
    let mut methods = Vec::new();
    for (idx, node) in l3.nodes.iter().enumerate() {
        if let NodeData::Function(fp) = &node.data {
            let local = LocalNodeIdx((idx + 1) as u32);
            let owner_local = fn_owner.get(&local).copied().unwrap_or(LocalNodeIdx(0));
            let owner_type_name = if owner_local.0 > 0 {
                l3.nodes
                    .get(owner_local.index().saturating_sub(1))
                    .map(|n| n.name.clone())
                    .unwrap_or_default()
            } else {
                String::new()
            };
            methods.push(MethodSite {
                owner_id: l3_node_id(l3, owner_local, &file_id),
                owner_type_name,
                method_id: node.id.clone(),
                method_name: node.name.as_str(),
                visibility: fp.visibility.as_str(),
                line: fp.start_line,
                is_test: fp.is_test,
            });
        }
    }

    FileSemantics {
        calls,
        decorators,
        member_types,
        base_types,
        methods,
    }
}

fn canonicalize_l4_node(ctx: &SemanticFileContext<'_>, node: &mut GraphNode) {
    let new_id = match &node.data {
        NodeData::Database(_) => Some(ids::database_id(&node.name)),
        NodeData::DbSchema(p) => Some(ids::db_schema_id(&p.schema_name)),
        NodeData::Table(p) => Some(ids::table_id(p.schema.as_deref(), &node.name)),
        NodeData::Topic(p) => Some(ids::topic_id(
            p.channel.as_deref().unwrap_or(&node.name),
        )),
        NodeData::Cache(_) => Some(ids::cache_id(&node.name)),
        NodeData::Endpoint(p) => {
            let norm = ids::normalize_route("", &p.route);
            if p.protocol.is_rest() {
                node.name = format!("{}:{norm}", p.http_method.as_str());
            }
            Some(ids::endpoint_id(ctx.project_key, p.http_method.as_str(), &norm))
        }
        NodeData::EntryPoint(p) => Some(ids::entrypoint_id(ctx.project_key, &p.kind, &node.name)),
        NodeData::Procedure(_) => Some(ids::procedure_id(&node.name)),
        _ => None,
    };
    if let Some(cid) = new_id {
        node.id = cid;
    }
    if node.file_path.is_none()
        && !matches!(node.data, NodeData::ApiInUse(_) | NodeData::Capability(_))
    {
        node.file_path = Some(ctx.rel_path.to_owned());
    }
}

fn extract_decorator_schema_prop(raw: &str) -> Option<String> {
    let t = raw.trim();
    if !t.starts_with('{') {
        return None;
    }
    let bytes = t.as_bytes();
    let needle = b"schema";
    let mut i = 0;
    while i + needle.len() < bytes.len() {
        if bytes[i..].starts_with(needle) {
            let before_ok =
                i == 0 || (!bytes[i - 1].is_ascii_alphanumeric() && bytes[i - 1] != b'_');
            let mut j = i + needle.len();
            if before_ok {
                while j < bytes.len() && bytes[j].is_ascii_whitespace() {
                    j += 1;
                }
                if j < bytes.len() && bytes[j] == b':' {
                    j += 1;
                    while j < bytes.len() && bytes[j].is_ascii_whitespace() {
                        j += 1;
                    }
                    if j < bytes.len() && matches!(bytes[j], b'"' | b'\'' | b'`') {
                        let q = bytes[j];
                        j += 1;
                        let start = j;
                        while j < bytes.len() && bytes[j] != q {
                            if bytes[j] == b'\\' && j + 1 < bytes.len() {
                                j += 2;
                            } else {
                                j += 1;
                            }
                        }
                        if j > start && j < bytes.len() {
                            return Some(t[start..j].to_owned());
                        }
                    }
                }
            }
        }
        i += 1;
    }
    None
}

fn merge_typed_delta(
    ctx: &SemanticFileContext<'_>,
    profile: &LanguageSemanticProfile,
    l3: &Layer3FilePayload,
    delta: typed_bridge::TypedLayer4Delta,
    l4: &mut Layer4FilePayload,
) {
    if delta.nodes.is_empty()
        && delta.edges.is_empty()
        && delta.unresolved_refs.is_empty()
        && delta.file_directive.is_none()
    {
        return;
    }
    if let Some(dir) = delta.file_directive {
        l4.nodes.push(GraphNode::new(
            ids::file_id(ctx.rel_path),
            ctx.rel_path,
            NodeData::File(ce_ontology::FileProps {
                directive: Some(dir),
                ..Default::default()
            }),
        ));
    }

    let mut id_map: FxHashMap<String, SnapshotNodeRef> = FxHashMap::default();
    id_map.insert(ids::file_id(ctx.rel_path), SnapshotNodeRef::File);
    id_map.insert(ce_semantics::ids::file_id(ctx.rel_path), SnapshotNodeRef::File);

    for (idx, n) in l3.nodes.iter().enumerate() {
        id_map.insert(n.id.clone(), SnapshotNodeRef::Layer3(LocalNodeIdx((idx + 1) as u32)));
    }

    let mut existing_l4: FxHashMap<String, u32> = FxHashMap::default();
    for (idx, n) in l4.nodes.iter().enumerate() {
        existing_l4.insert(n.id.clone(), idx as u32);
        id_map.insert(n.id.clone(), SnapshotNodeRef::Layer4(idx as u32));
        if let NodeData::Endpoint(ref ep) = n.data {
            let sem_id = ce_semantics::ids::endpoint_id(
                ctx.project_key,
                ep.http_method.as_str(),
                &ep.route,
            );
            existing_l4.entry(sem_id.clone()).or_insert(idx as u32);
            id_map
                .entry(sem_id)
                .or_insert(SnapshotNodeRef::Layer4(idx as u32));
        }
    }

    let mut table_schema_overrides: FxHashMap<String, String> = FxHashMap::default();
    let mut target_schema_hints: FxHashMap<&str, String> = FxHashMap::default();
    for dec in &l3.semantics.decorators {
        if !dec.is_type_level {
            continue;
        }
        if let Some(arg0) = dec.args.first()
            && let Some(sch) = extract_decorator_schema_prop(&arg0.raw)
            && let Some(target_n) = l3.nodes.get(dec.target.index().saturating_sub(1))
        {
            target_schema_hints.insert(target_n.id.as_str(), sch);
        }
    }
    if !target_schema_hints.is_empty() {
        for edge in &delta.edges {
            if edge.kind == ce_ontology::RelationshipKind::PersistedIn
                && let Some(sch) = target_schema_hints.get(edge.from_id.as_str())
            {
                table_schema_overrides.insert(edge.to_id.clone(), sch.clone());
            }
        }
    }

    let mut skipped_table_ids: FxHashSet<String> = FxHashSet::default();
    for mut node in delta.nodes {
        if let NodeData::Table(ref mut tp) = node.data {
            if profile
                .entity_set_wrappers
                .iter()
                .any(|w| w.eq_ignore_ascii_case(&node.name))
                || crate::semantics::is_generic_type_param_name(&node.name)
            {
                skipped_table_ids.insert(node.id.clone());
                continue;
            }
            if tp.schema.is_none()
                && let Some(sch) = table_schema_overrides.get(&node.id)
            {
                tp.schema = Some(sch.clone());
            }
        }
        let orig_id = node.id.clone();
        if let NodeData::Endpoint(ref mut ep) = node.data {
            if ep.project_name.is_none() || ep.project_name.as_deref() == Some("default") {
                ep.project_name = Some(ctx.project_key.to_owned());
            }
            node.id = ids::endpoint_id(ctx.project_key, ep.http_method.as_str(), &ep.route);
        }
        if let NodeData::ExternalService(ref mut es) = node.data
            && es.target.is_empty()
        {
            es.target = node.name.clone();
        }
        canonicalize_l4_node(ctx, &mut node);
        let l4_idx = if let Some(&existing) = existing_l4.get(&node.id) {
            let ex = &mut l4.nodes[existing as usize];
            if let (NodeData::Table(_), NodeData::Table(_)) = (&ex.data, &node.data)
                && ex.name.chars().any(|c| c.is_ascii_uppercase())
                && !node.name.chars().any(|c| c.is_ascii_uppercase())
            {
                ex.name = node.name.clone();
            } else if let (NodeData::Endpoint(ep_old), NodeData::Endpoint(ep_new)) =
                (&mut ex.data, &node.data)
            {
                if ep_old.request_type.is_none() {
                    ep_old.request_type = ep_new.request_type.clone();
                }
                if ep_old.response_type.is_none() {
                    ep_old.response_type = ep_new.response_type.clone();
                }
                if ep_old.operation_type.is_none() {
                    ep_old.operation_type = ep_new.operation_type.clone();
                }
                if ep_old.status_code.is_none() {
                    ep_old.status_code = ep_new.status_code.clone();
                }
                if ep_old.summary.is_none() {
                    ep_old.summary = ep_new.summary.clone();
                }
                if ep_old.required_roles.is_none() {
                    ep_old.required_roles = ep_new.required_roles.clone();
                }
                ep_old.is_anonymous = ep_old.is_anonymous || ep_new.is_anonymous;
            }
            existing
        } else {
            let idx = l4.nodes.len() as u32;
            existing_l4.insert(node.id.clone(), idx);
            l4.nodes.push(node);
            idx
        };
        let target_ref = SnapshotNodeRef::Layer4(l4_idx);
        id_map.insert(orig_id, target_ref.clone());
        id_map.insert(l4.nodes[l4_idx as usize].id.clone(), target_ref);
    }

    let mut seen_edges: FxHashSet<(String, String, u16)> = FxHashSet::default();
    for edge in delta.edges {
        if skipped_table_ids.contains(&edge.from_id) || skipped_table_ids.contains(&edge.to_id) {
            continue;
        }
        if !seen_edges.insert((edge.from_id.clone(), edge.to_id.clone(), edge.kind.id() as u16)) {
            continue;
        }
        let from = id_map
            .get(&edge.from_id)
            .cloned()
            .unwrap_or(SnapshotNodeRef::ById(edge.from_id));
        let to = id_map
            .get(&edge.to_id)
            .cloned()
            .unwrap_or(SnapshotNodeRef::ById(edge.to_id));
        l4.edges.push(Layer4Edge {
            from,
            to,
            kind: edge.kind,
            data: edge.data,
        });
    }

    for uref in delta.unresolved_refs {
        let source = id_map
            .get(&uref.from_id)
            .cloned()
            .unwrap_or(SnapshotNodeRef::File);
        l4.unresolved_refs.push(Layer4UnresolvedRef {
            source,
            target_name: uref.target_name,
            receiver: uref.receiver,
            kind: uref.kind,
            line: uref.line,
        });
    }
}

fn append_function_framework_patches(
    sem: &dyn CeLanguageSemantics,
    arena: &UastArena,
    root: NodeId,
    ce_ctx: &CeSemanticFileContext<'_>,
    l3: &Layer3FilePayload,
    file_sem: FileSemantics<'_>,
    delta: &mut typed_bridge::TypedLayer4Delta,
) {
    let mut pf = ce_semantics::ParsedFile::new(ce_ctx.file_path, sem.parser_id().as_str());
    let mut l3_is_test_by_id: FxHashMap<&str, bool> = FxHashMap::default();
    for n in &l3.nodes {
        if let NodeData::Function(fp) = &n.data {
            l3_is_test_by_id.insert(n.id.as_str(), fp.is_test);
            pf.add_node(
                ce_semantics::ExtractedNode::new(&n.id, ce_ontology::NodeKind::Function, &n.name)
                    .with_path(ce_ctx.file_path)
                    .with_file_path(ce_ctx.file_path)
                    .with_line_range(fp.start_line, fp.end_line)
                    .with_prop("is_test", fp.is_test),
            );
        }
    }
    let mut out = ce_semantics::UastExtractOutput {
        parsed: pf,
        imports: Vec::new(),
        semantics: file_sem,
        is_test: ce_ctx.is_test_file,
        file_namespace: None,
        first_top_level_stmt_line: None,
    };
    sem.apply_uast_semantics(arena, root, ce_ctx, &mut out);
    for en in &out.parsed.nodes {
        if en.kind != ce_ontology::NodeKind::Function {
            continue;
        }
        let prop_str = |k: &str| {
            en.properties
                .iter()
                .find(|(pk, _)| pk == k)
                .and_then(|(_, v)| v.as_str())
                .map(str::to_owned)
        };
        let fw = prop_str("test_framework");
        let sk = prop_str("sub_kind");
        if fw.is_some() || sk.is_some() {
            let is_test = en
                .prop("is_test")
                .and_then(|v| v.as_bool())
                .unwrap_or_else(|| {
                    l3_is_test_by_id
                        .get(en.id.as_str())
                        .copied()
                        .unwrap_or(false)
                });
            delta.nodes.push(GraphNode::new(
                en.id.clone(),
                en.name.clone(),
                NodeData::Function(ce_ontology::FunctionProps {
                    test_framework: fw,
                    sub_kind: sk,
                    is_test,
                    ..Default::default()
                }),
            ));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_platforms_and_config_adapters_register() {
        let reg = SemanticsRegistry::with_all_platforms();
        assert!(reg.get(ParserId("terraform")).requires_live_uast_for_l4());
        assert!(reg.get(ParserId("razor")).requires_live_uast_for_l4());
        assert!(reg.get(ParserId("json")).requires_live_uast_for_l4());
        assert!(reg.get(ParserId("yaml")).requires_live_uast_for_l4());
        assert!(reg.get(ParserId("toml")).requires_live_uast_for_l4());
        assert!(reg.get(ParserId("xml")).requires_live_uast_for_l4());
    }
}
