//! Stage 5.4b: Demand-driven interprocedural Backward Provenance Slicer for unresolved
//! outbound HTTP targets and HTTP client `baseURL` receivers.
//!
//! Inspired by `CodePassport`'s `AstBackwardProvenanceSlicer`, this pass operates strictly
//! on demand starting from unresolved `ExternalService` call sites and slices backward
//! through the compact polyglot [`ValueExpr`] IR collected in Layer 3:
//! - local variable bindings, reassignments, and object destructuring (`const { a } = getEnv()`),
//! - nested object literal property projection (`versionCheck.url`),
//! - multi-value branching (`isProd ? urlA : urlB`) and nullish fallbacks (`env ?? default`),
//! - interprocedural helper return summaries with parameter/object binding (`buildUrl({ base, ... })`),
//! - class field writes and constructor/factory injection (`this.httpService = httpClient` ←
//!   `new Driver(..., getHttpClient({ baseURL: '...' }))`),
//! - WHATWG `new URL(path, base)` composition.

use ce_ontology::{
    EdgeData, EndpointProtocol, EndpointVerb, ExternalServiceProps, GraphNode, NodeData, NodeKind,
    RelationshipKind, ServiceCallEdgeProps, TargetRefKind,
};
use rustc_hash::{FxHashMap, FxHashSet};

use crate::graph::{NodeIdx, WorkGraph};
use crate::passes::{GraphPass, PassContext, PassStats};
use crate::provenance::{ProvenanceCall, ValueExpr};

const MAX_SLICE_DEPTH: usize = 24;
const MAX_SLICE_STEPS: usize = 256;
const MAX_MULTI_VALUES: usize = 8;

pub struct BackwardProvenancePass;

impl GraphPass for BackwardProvenancePass {
    fn name(&self) -> &'static str {
        "5.4b_backward_provenance"
    }

    fn run(&self, ctx: &mut PassContext<'_>) -> PassStats {
        let mut stats = PassStats::default();

        // Fast-path: collect unresolved HTTP ExternalService nodes that can benefit from slicing.
        let candidate_exts: Vec<NodeIdx> = ctx
            .graph
            .collect_kind(NodeKind::ExternalService)
            .into_iter()
            .filter(|&idx| match ctx.graph.data(idx) {
                NodeData::ExternalService(es) => {
                    !matches!(
                        es.protocol,
                        EndpointProtocol::Grpc | EndpointProtocol::GraphQl | EndpointProtocol::Rpc
                    ) && matches!(
                        es.target_kind,
                        TargetRefKind::SymbolExpr
                            | TargetRefKind::TemplateExpr
                            | TargetRefKind::RelativeRoute
                    )
                }
                _ => false,
            })
            .collect();

        if candidate_exts.is_empty() {
            return stats;
        }

        let slicer = BackwardSlicer::build(ctx.graph, ctx.scratch);

        // Collect all resolutions first so we never mutate WorkGraph while borrowing `slicer`.
        struct ResolvedCallerTarget {
            caller: NodeIdx,
            http_method: Option<String>,
            line: Option<u32>,
            urls: Vec<String>,
        }
        let mut resolved_sites: Vec<ResolvedCallerTarget> = Vec::new();
        let mut ext_caller_counts: FxHashMap<NodeIdx, usize> = FxHashMap::default();
        let mut ext_resolved_counts: FxHashMap<NodeIdx, usize> = FxHashMap::default();

        for ext_idx in candidate_exts {
            let (raw_target, target_kind, default_line, default_method) =
                match ctx.graph.data(ext_idx) {
                    NodeData::ExternalService(es) => (
                        es.target.clone(),
                        es.target_kind,
                        es.line,
                        es.http_method.map(|v| v.as_str().to_owned()),
                    ),
                    _ => continue,
                };

            let incoming_callers: Vec<(NodeIdx, Option<String>, Option<u32>)> = ctx
                .graph
                .in_edges(ext_idx)
                .filter(|e| e.kind == RelationshipKind::ServiceCall)
                .map(|e| {
                    let (m, l) = match &e.data {
                        EdgeData::ServiceCall(sc) => (sc.http_method.clone(), sc.line),
                        _ => (None, None),
                    };
                    (e.from, m.or_else(|| default_method.clone()), l.or((default_line > 0).then_some(default_line)))
                })
                .collect();

            if incoming_callers.is_empty() {
                continue;
            }
            ext_caller_counts.insert(ext_idx, incoming_callers.len());

            for (caller, http_method, line) in incoming_callers {
                let urls = slicer.resolve_http_site(
                    caller,
                    line,
                    &raw_target,
                    target_kind,
                );
                if !urls.is_empty() {
                    *ext_resolved_counts.entry(ext_idx).or_insert(0) += 1;
                    resolved_sites.push(ResolvedCallerTarget {
                        caller,
                        http_method,
                        line,
                        urls,
                    });
                }
            }
        }

        if resolved_sites.is_empty() {
            return stats;
        }

        // Materialize resolved URLs onto WorkGraph.
        let mut fully_resolved_old: FxHashSet<NodeIdx> = FxHashSet::default();
        for (&ext_idx, &total) in &ext_caller_counts {
            if ext_resolved_counts.get(&ext_idx).copied().unwrap_or(0) == total {
                fully_resolved_old.insert(ext_idx);
            }
        }

        for site in resolved_sites {
            let owner_file = ctx.graph.owner_file(site.caller);
            let owner_proj = ctx.graph.owner_project(site.caller);
            let owner_fam = ctx.graph.runtime_family(site.caller);
            let file_path = owner_file
                .and_then(|f| ctx.graph.node(f).path.clone())
                .unwrap_or_default();
            let parsed_verb = site
                .http_method
                .as_deref()
                .and_then(EndpointVerb::from_token_ci);

            for url in site.urls {
                let Some(parsed) = ce_semantics::uri::parse_uri(&url) else {
                    continue;
                };
                if parsed.host.is_empty()
                    || parsed.host.contains('{')
                    || parsed.host.contains('$')
                    || parsed.host.contains('+')
                {
                    continue;
                }
                let scheme_low = parsed.scheme.to_ascii_lowercase();
                let host_display = match parsed.port {
                    Some(p) => format!("{}:{p}", parsed.host),
                    None => parsed.host.to_owned(),
                };
                let eid = format!("ws:es:{scheme_low}:{host_display}:{}", parsed.path);
                let (new_ext, created) = ctx.graph.add_node_or_get(
                    GraphNode::new(
                        eid,
                        host_display,
                        NodeData::ExternalService(ExternalServiceProps {
                            protocol: EndpointProtocol::Rest,
                            http_method: parsed_verb,
                            target: url.clone(),
                            target_kind: TargetRefKind::Concrete,
                            service_name: None,
                            project_name: None,
                            line: site.line.unwrap_or(0),
                        }),
                    )
                    .with_path(file_path.clone())
                    .with_file_path(file_path.clone()),
                );
                if created {
                    ctx.graph.set_owner(new_ext, owner_file, owner_proj, owner_fam);
                    stats.nodes_added += 1;
                }
                let edge_data = EdgeData::ServiceCall(ServiceCallEdgeProps {
                    http_method: site.http_method.clone(),
                    url: Some(url),
                    line: site.line,
                    ..Default::default()
                });
                if ctx
                    .graph
                    .add_edge(site.caller, new_ext, RelationshipKind::ServiceCall, edge_data)
                    .is_some()
                {
                    stats.edges_added += 1;
                }
            }
        }

        for old_ext in fully_resolved_old {
            if ctx.graph.tombstone_node(old_ext) {
                stats.nodes_pruned += 1;
            }
        }

        stats
    }
}

/// Chained formal-parameter binding frame for interprocedural callee summary evaluation.
struct ParamEnv<'a> {
    caller_fn: NodeIdx,
    bindings: Vec<(String, &'a ValueExpr)>,
    parent: Option<&'a ParamEnv<'a>>,
}

#[derive(Clone, Hash, PartialEq, Eq)]
struct SliceState {
    fn_idx: NodeIdx,
    expr_key: String,
    prop_key: String,
}

struct BackwardSlicer<'a> {
    graph: &'a WorkGraph,
    fn_var_defs: FxHashMap<(NodeIdx, String), Vec<&'a ValueExpr>>,
    fn_returns: FxHashMap<NodeIdx, Vec<&'a ValueExpr>>,
    type_field_writes: FxHashMap<(NodeIdx, String), Vec<(NodeIdx, &'a ValueExpr)>>,
    fn_params: FxHashMap<NodeIdx, Vec<(u16, String)>>,
    calls_by_caller_line: FxHashMap<(NodeIdx, u32), Vec<&'a ProvenanceCall>>,
    incoming_calls: FxHashMap<NodeIdx, Vec<(NodeIdx, &'a ProvenanceCall)>>,
    free_fns_by_file_name: FxHashMap<(NodeIdx, String), Vec<NodeIdx>>,
    fn_owner_type: FxHashMap<NodeIdx, NodeIdx>,
    config_defaults: FxHashMap<String, Vec<String>>,
}

impl<'a> BackwardSlicer<'a> {
    fn build(graph: &'a WorkGraph, scratch: &'a crate::graph::scratch::AnalysisScratch) -> Self {
        let mut fn_owner_type: FxHashMap<NodeIdx, NodeIdx> = FxHashMap::default();
        let mut ctors_by_type: FxHashMap<NodeIdx, NodeIdx> = FxHashMap::default();
        let mut free_fns_by_file_name: FxHashMap<(NodeIdx, String), Vec<NodeIdx>> =
            FxHashMap::default();

        for tidx in graph.nodes_of_kind(NodeKind::Type) {
            for e in graph.out_edges(tidx) {
                if e.kind == RelationshipKind::HasMethod
                    && graph.node(e.to).kind() == NodeKind::Function
                {
                    fn_owner_type.insert(e.to, tidx);
                    if let NodeData::Function(fp) = graph.data(e.to)
                        && fp.kind == ce_ontology::FunctionKind::Constructor
                    {
                        ctors_by_type.insert(tidx, e.to);
                    }
                }
            }
        }

        for fidx in graph.nodes_of_kind(NodeKind::Function) {
            if !fn_owner_type.contains_key(&fidx)
                && let Some(file_idx) = graph.owner_file(fidx)
            {
                free_fns_by_file_name
                    .entry((file_idx, graph.node(fidx).name.clone()))
                    .or_default()
                    .push(fidx);
            }
        }

        let mut fn_var_defs: FxHashMap<(NodeIdx, String), Vec<&'a ValueExpr>> =
            FxHashMap::default();
        for (owner, name, expr) in &scratch.provenance.var_defs {
            fn_var_defs
                .entry((*owner, name.clone()))
                .or_default()
                .push(expr);
        }

        let mut fn_returns: FxHashMap<NodeIdx, Vec<&'a ValueExpr>> = FxHashMap::default();
        for (fn_idx, expr) in &scratch.provenance.return_exprs {
            fn_returns.entry(*fn_idx).or_default().push(expr);
        }

        let mut type_field_writes: FxHashMap<(NodeIdx, String), Vec<(NodeIdx, &'a ValueExpr)>> =
            FxHashMap::default();
        for (writer, field, expr) in &scratch.provenance.field_writes {
            let owner_ty = if graph.node(*writer).kind() == NodeKind::Type {
                Some(*writer)
            } else {
                fn_owner_type.get(writer).copied()
            };
            if let Some(ty) = owner_ty {
                type_field_writes
                    .entry((ty, field.clone()))
                    .or_default()
                    .push((*writer, expr));
            }
        }

        let mut fn_params: FxHashMap<NodeIdx, Vec<(u16, String)>> = FxHashMap::default();
        for fp in &scratch.fn_params {
            fn_params
                .entry(fp.function)
                .or_default()
                .push((fp.position, fp.name.clone()));
        }
        for params in fn_params.values_mut() {
            params.sort_by_key(|(pos, _)| *pos);
        }

        let mut calls_by_caller_line: FxHashMap<(NodeIdx, u32), Vec<&'a ProvenanceCall>> =
            FxHashMap::default();
        let mut incoming_calls: FxHashMap<NodeIdx, Vec<(NodeIdx, &'a ProvenanceCall)>> =
            FxHashMap::default();

        for pc in &scratch.provenance.call_sites {
            calls_by_caller_line
                .entry((pc.caller, pc.line))
                .or_default()
                .push(pc);

            let want_kind = if pc.is_ctor {
                RelationshipKind::Instantiates
            } else {
                RelationshipKind::Calls
            };
            let mut matched_any = false;
            for e in graph.out_edges(pc.caller) {
                if e.kind != want_kind {
                    continue;
                }
                let target_node = graph.node(e.to);
                if pc.is_ctor {
                    if target_node.kind() == NodeKind::Type && target_node.name == pc.callee {
                        incoming_calls.entry(e.to).or_default().push((pc.caller, pc));
                        if let Some(&ctor_fn) = ctors_by_type.get(&e.to) {
                            incoming_calls
                                .entry(ctor_fn)
                                .or_default()
                                .push((pc.caller, pc));
                        }
                        matched_any = true;
                    } else if target_node.kind() == NodeKind::Function
                        && fn_owner_type
                            .get(&e.to)
                            .is_some_and(|&ty| graph.node(ty).name == pc.callee)
                    {
                        incoming_calls.entry(e.to).or_default().push((pc.caller, pc));
                        matched_any = true;
                    }
                } else if target_node.kind() == NodeKind::Function && target_node.name == pc.callee
                {
                    incoming_calls.entry(e.to).or_default().push((pc.caller, pc));
                    matched_any = true;
                }
            }
            if !matched_any
                && !pc.is_ctor
                && pc.receiver.is_none()
                && let Some(file_idx) = graph.owner_file(pc.caller)
                && let Some(cands) = free_fns_by_file_name.get(&(file_idx, pc.callee.clone()))
            {
                for &callee_fn in cands {
                    incoming_calls
                        .entry(callee_fn)
                        .or_default()
                        .push((pc.caller, pc));
                }
            }
        }

        // Build config/env defaults map from const_tables, config_kv, and class field literal defaults.
        let mut config_defaults: FxHashMap<String, Vec<String>> = FxHashMap::default();
        let mut push_cfg = |k: &str, v: &str| {
            let kt = k.trim();
            let vt = v.trim().trim_matches(|c| matches!(c, '"' | '\'' | '`'));
            if kt.is_empty() || vt.is_empty() || vt.len() > 400 {
                return;
            }
            let slot = config_defaults.entry(kt.to_owned()).or_default();
            if slot.len() < MAX_MULTI_VALUES && !slot.iter().any(|x| x == vt) {
                slot.push(vt.to_owned());
            }
        };
        for entries in scratch.const_tables.values() {
            for ce in entries {
                if !ce.is_call_derived {
                    if is_upper_snake(&ce.name) {
                        push_cfg(&ce.name, &ce.value);
                    }
                    if let Some(tail) = ce.name.rsplit('.').next()
                        && tail != ce.name
                        && is_upper_snake(tail)
                    {
                        push_cfg(tail, &ce.value);
                    }
                }
            }
        }
        for entries in scratch.config_kv.values() {
            for kv in entries {
                push_cfg(&kv.key, &kv.value);
                if let Some(tail) = kv.key.rsplit('.').next()
                    && tail != kv.key
                    && is_upper_snake(tail)
                {
                    push_cfg(tail, &kv.value);
                }
            }
        }
        for (writer, field, expr) in &scratch.provenance.field_writes {
            if graph.node(*writer).kind() == NodeKind::Type
                && let ValueExpr::Literal(v) = expr
                && is_upper_snake(field)
            {
                push_cfg(field, v);
            }
        }

        Self {
            graph,
            fn_var_defs,
            fn_returns,
            type_field_writes,
            fn_params,
            calls_by_caller_line,
            incoming_calls,
            free_fns_by_file_name,
            fn_owner_type,
            config_defaults,
        }
    }

    /// Attempts to resolve an unresolved HTTP call site `(caller, line)` to one or more concrete
    /// `http(s)://...` URLs via demand-driven backward slicing on both the URL argument and
    /// (for empty/relative paths) the HTTP client receiver's `baseURL`.
    fn resolve_http_site(
        &self,
        caller: NodeIdx,
        line: Option<u32>,
        raw_target: &str,
        target_kind: TargetRefKind,
    ) -> Vec<String> {
        let matched_call = line.and_then(|ln| self.find_http_call(caller, ln));

        let mut concrete_urls: Vec<String> = Vec::new();
        let mut relative_paths: Vec<String> = Vec::new();

        // 1. Slice the URL argument (from matched ProvenanceCall, or parsed from `raw_target`).
        let fallback_expr = ValueExpr::parse_dotted(raw_target);
        let url_expr: Option<&ValueExpr> = matched_call
            .and_then(|pc| {
                // Handle `(verb, url)` signature like `request('POST', url)`
                if pc.args.len() >= 2
                    && matches!(&pc.args[0], ValueExpr::Literal(v) if EndpointVerb::from_token_ci(v).is_some_and(|ev| ev != EndpointVerb::Any))
                {
                    pc.args.get(1)
                } else {
                    pc.args.first()
                }
            })
            .filter(|e| !e.is_unknown())
            .or_else(|| {
                (target_kind == TargetRefKind::SymbolExpr && !fallback_expr.is_unknown())
                    .then_some(&fallback_expr)
            });

        if let Some(expr) = url_expr {
            let mut active = FxHashSet::default();
            let mut steps = 0usize;
            for val in self.eval_expr(caller, expr, &[], None, 0, &mut active, &mut steps) {
                let v = val.trim();
                if has_concrete_http_host(v) {
                    push_unique_bounded(&mut concrete_urls, v.to_owned());
                } else if v.is_empty() || v.starts_with('/') {
                    push_unique_bounded(&mut relative_paths, v.to_owned());
                }
            }
        }

        if !concrete_urls.is_empty() {
            return concrete_urls;
        }

        // 2. Receiver `baseURL` slicing (e.g. `this.httpService.post('', formData)` or
        //    `this.client.get('/v1/users')` where `baseURL` was passed into a factory/constructor).
        let recv_expr_opt: Option<&ValueExpr> = matched_call.and_then(|pc| pc.receiver.as_ref());
        if let Some(recv_expr) = recv_expr_opt {
            let mut base_urls: Vec<String> = Vec::new();
            for prop in ["baseURL", "baseUrl", "base_url", "prefixUrl"] {
                let mut active = FxHashSet::default();
                let mut steps = 0usize;
                for v in self.eval_expr(caller, recv_expr, &[prop], None, 0, &mut active, &mut steps)
                {
                    if has_concrete_http_host(&v) {
                        push_unique_bounded(&mut base_urls, v);
                    }
                }
                if !base_urls.is_empty() {
                    break;
                }
            }
            if !base_urls.is_empty() {
                if relative_paths.is_empty() {
                    if target_kind == TargetRefKind::RelativeRoute && raw_target.starts_with('/') {
                        relative_paths.push(raw_target.to_owned());
                    } else {
                        relative_paths.push(String::new());
                    }
                }
                for base in &base_urls {
                    for rel in &relative_paths {
                        let joined = join_base_and_rel(base, rel);
                        if has_concrete_http_host(&joined) {
                            push_unique_bounded(&mut concrete_urls, joined);
                        }
                    }
                }
            }
        }

        concrete_urls
    }

    fn find_http_call(&self, caller: NodeIdx, line: u32) -> Option<&'a ProvenanceCall> {
        for delta in [0i32, -1, 1, -2, 2] {
            let probe = (line as i32 + delta).max(0) as u32;
            if let Some(calls) = self.calls_by_caller_line.get(&(caller, probe))
                && let Some(&hit) = calls.iter().find(|c| is_http_like_callee(&c.callee))
            {
                return Some(hit);
            }
        }
        None
    }

    #[allow(clippy::too_many_arguments)]
    fn eval_expr(
        &self,
        cur_fn: NodeIdx,
        expr: &'a ValueExpr,
        prop_path: &[&str],
        param_env: Option<&ParamEnv<'a>>,
        depth: usize,
        active: &mut FxHashSet<SliceState>,
        steps: &mut usize,
    ) -> Vec<String> {
        if depth > MAX_SLICE_DEPTH || *steps >= MAX_SLICE_STEPS || expr.is_unknown() {
            return Vec::new();
        }
        *steps += 1;

        if let ValueExpr::Literal(s) = expr {
            return if prop_path.is_empty() {
                vec![s.clone()]
            } else {
                Vec::new()
            };
        }

        let state = SliceState {
            fn_idx: cur_fn,
            expr_key: expr_fingerprint(expr),
            prop_key: prop_path.join("."),
        };
        if !active.insert(state.clone()) {
            return Vec::new();
        }

        let result = self.eval_expr_inner(cur_fn, expr, prop_path, param_env, depth, active, steps);
        active.remove(&state);
        result
    }

    #[allow(clippy::too_many_arguments)]
    fn eval_expr_inner(
        &self,
        cur_fn: NodeIdx,
        expr: &'a ValueExpr,
        prop_path: &[&str],
        param_env: Option<&ParamEnv<'a>>,
        depth: usize,
        visited: &mut FxHashSet<SliceState>,
        steps: &mut usize,
    ) -> Vec<String> {
        match expr {
            ValueExpr::Literal(s) => {
                if prop_path.is_empty() {
                    vec![s.clone()]
                } else {
                    Vec::new()
                }
            }

            ValueExpr::Ident(name) => {
                // 1. Bound formal parameter from caller's argument environment.
                if let Some(env) = param_env
                    && let Some((_, arg_expr)) = env.bindings.iter().find(|(k, _)| k == name)
                {
                    return self.eval_expr(
                        env.caller_fn,
                        arg_expr,
                        prop_path,
                        env.parent,
                        depth + 1,
                        visited,
                        steps,
                    );
                }

                let mut out: Vec<String> = Vec::new();

                // 2. Local variable definitions / reassignments inside `cur_fn`.
                if let Some(defs) = self.fn_var_defs.get(&(cur_fn, name.clone())) {
                    for rhs in defs {
                        for v in self.eval_expr(
                            cur_fn,
                            rhs,
                            prop_path,
                            param_env,
                            depth + 1,
                            visited,
                            steps,
                        ) {
                            push_unique_bounded(&mut out, v);
                        }
                    }
                }
                if !out.is_empty() {
                    return out;
                }

                // 3. File-level variable/constant definitions.
                if let Some(file_idx) = self.graph.owner_file(cur_fn)
                    && let Some(defs) = self.fn_var_defs.get(&(file_idx, name.clone()))
                {
                    for rhs in defs {
                        for v in self.eval_expr(
                            file_idx,
                            rhs,
                            prop_path,
                            None,
                            depth + 1,
                            visited,
                            steps,
                        ) {
                            push_unique_bounded(&mut out, v);
                        }
                    }
                }
                if !out.is_empty() {
                    return out;
                }

                // 4. Upward parameter slicing into incoming callers / constructor instantiations.
                if param_env.is_none()
                    && let Some(params) = self.fn_params.get(&cur_fn)
                    && let Some((pos, _)) = params.iter().find(|(_, pn)| pn == name)
                    && let Some(callers) = self.incoming_calls.get(&cur_fn)
                {
                    for &(caller_fn, pc) in callers.iter().take(12) {
                        if let Some(arg) = pc.args.get(*pos as usize) {
                            for v in self.eval_expr(
                                caller_fn,
                                arg,
                                prop_path,
                                None,
                                depth + 1,
                                visited,
                                steps,
                            ) {
                                push_unique_bounded(&mut out, v);
                            }
                        }
                    }
                }
                if !out.is_empty() {
                    return out;
                }

                // 5. Global/exported UPPER_SNAKE config or constant fallback (never shadow locals/params).
                let is_local_or_param = self.fn_var_defs.contains_key(&(cur_fn, name.clone()))
                    || self
                        .fn_params
                        .get(&cur_fn)
                        .is_some_and(|ps| ps.iter().any(|(_, pn)| pn == name));
                if prop_path.is_empty()
                    && !is_local_or_param
                    && is_upper_snake(name)
                    && let Some(vals) = self.config_defaults.get(name)
                {
                    for v in vals {
                        push_unique_bounded(&mut out, v.clone());
                    }
                }
                out
            }

            ValueExpr::Member(base, field) => {
                // `this.field` / `self.field` -> class field writes & initializers.
                if matches!(base.as_ref(), ValueExpr::Ident(b) if b == "this" || b == "self") {
                    let owner_ty = if self.graph.node(cur_fn).kind() == NodeKind::Type {
                        Some(cur_fn)
                    } else {
                        self.fn_owner_type.get(&cur_fn).copied()
                    };
                    let mut out: Vec<String> = Vec::new();
                    if let Some(ty) = owner_ty
                        && let Some(writes) = self.type_field_writes.get(&(ty, field.clone()))
                    {
                        for &(writer_fn, rhs) in writes {
                            for v in self.eval_expr(
                                writer_fn,
                                rhs,
                                prop_path,
                                None,
                                depth + 1,
                                visited,
                                steps,
                            ) {
                                push_unique_bounded(&mut out, v);
                            }
                        }
                    }
                    if out.is_empty()
                        && prop_path.is_empty()
                        && let Some(vals) = self.config_defaults.get(field)
                    {
                        for v in vals {
                            push_unique_bounded(&mut out, v.clone());
                        }
                    }
                    return out;
                }

                // `process.env.KEY` / `import.meta.env.KEY` / `os.environ.KEY`
                if is_env_object_expr(base) && prop_path.is_empty() {
                    return self.config_defaults.get(field).cloned().unwrap_or_default();
                }

                // General property projection: push `field` onto front of `prop_path`.
                let mut next_path: Vec<&str> = Vec::with_capacity(prop_path.len() + 1);
                next_path.push(field.as_str());
                next_path.extend_from_slice(prop_path);
                self.eval_expr(cur_fn, base, &next_path, param_env, depth + 1, visited, steps)
            }

            ValueExpr::Object(entries) => {
                if let Some((&first, rest)) = prop_path.split_first() {
                    let mut out: Vec<String> = Vec::new();
                    for (k, v_expr) in entries {
                        if k == first || k.eq_ignore_ascii_case(first) {
                            for v in self.eval_expr(
                                cur_fn,
                                v_expr,
                                rest,
                                param_env,
                                depth + 1,
                                visited,
                                steps,
                            ) {
                                push_unique_bounded(&mut out, v);
                            }
                        }
                    }
                    out
                } else {
                    let mut out: Vec<String> = Vec::new();
                    for (k, v_expr) in entries {
                        if ce_semantics::lexicon::is_url_property_key(k) {
                            for v in self.eval_expr(
                                cur_fn,
                                v_expr,
                                &[],
                                param_env,
                                depth + 1,
                                visited,
                                steps,
                            ) {
                                push_unique_bounded(&mut out, v);
                            }
                        }
                    }
                    out
                }
            }

            ValueExpr::Branch(a, b) => {
                let mut out =
                    self.eval_expr(cur_fn, a, prop_path, param_env, depth + 1, visited, steps);
                for v in self.eval_expr(cur_fn, b, prop_path, param_env, depth + 1, visited, steps)
                {
                    push_unique_bounded(&mut out, v);
                }
                out
            }

            ValueExpr::Fallback(a, b) => {
                let primary =
                    self.eval_expr(cur_fn, a, prop_path, param_env, depth + 1, visited, steps);
                if !primary.is_empty() {
                    primary
                } else {
                    self.eval_expr(cur_fn, b, prop_path, param_env, depth + 1, visited, steps)
                }
            }

            ValueExpr::NewUrl { path, base } => {
                if !prop_path.is_empty()
                    && !(prop_path.len() == 1
                        && ce_semantics::lexicon::is_url_accessor_property(prop_path[0]))
                {
                    return Vec::new();
                }
                let paths = self.eval_expr(cur_fn, path, &[], param_env, depth + 1, visited, steps);
                let bases = base
                    .as_deref()
                    .map(|b| self.eval_expr(cur_fn, b, &[], param_env, depth + 1, visited, steps))
                    .unwrap_or_default();
                let mut out: Vec<String> = Vec::new();
                for p in &paths {
                    if has_concrete_http_host(p) {
                        push_unique_bounded(&mut out, p.clone());
                    } else if !bases.is_empty() {
                        for b in &bases {
                            if has_concrete_http_host(b) {
                                push_unique_bounded(&mut out, join_base_and_rel(b, p));
                            }
                        }
                    } else if !p.is_empty() && !p.starts_with('{') {
                        push_unique_bounded(&mut out, format!("/{}", p.trim_start_matches('/')));
                    }
                }
                out
            }

            ValueExpr::Template(parts) => {
                if !prop_path.is_empty() {
                    return Vec::new();
                }
                self.eval_sequence(cur_fn, parts, param_env, depth + 1, visited, steps)
            }

            ValueExpr::Concat(l, r) => {
                if !prop_path.is_empty() {
                    return Vec::new();
                }
                self.eval_concat(cur_fn, l, r, param_env, depth + 1, visited, steps)
            }

            ValueExpr::Call {
                receiver,
                callee,
                args,
                ..
            } => {
                // 1. Config / env getter (`configService.get('KEY')`, `os.getenv('KEY')`).
                if prop_path.is_empty()
                    && !args.is_empty()
                    && is_config_getter_call(receiver.as_deref(), callee)
                {
                    let keys = self.eval_expr(
                        cur_fn,
                        &args[0],
                        &[],
                        param_env,
                        depth + 1,
                        visited,
                        steps,
                    );
                    let mut out: Vec<String> = Vec::new();
                    for k in keys {
                        if let Some(vals) = self.config_defaults.get(&k) {
                            for v in vals {
                                push_unique_bounded(&mut out, v.clone());
                            }
                        }
                    }
                    if !out.is_empty() {
                        return out;
                    }
                }

                // 2. Options-object pass-through for client factories (`getHttpClient({ baseURL })`,
                //    `axios.create({ baseURL })`).
                if let Some((&first, _)) = prop_path.split_first()
                    && ce_semantics::lexicon::is_url_property_key(first)
                {
                    let mut out: Vec<String> = Vec::new();
                    for arg in args {
                        for v in self.eval_expr(
                            cur_fn,
                            arg,
                            prop_path,
                            param_env,
                            depth + 1,
                            visited,
                            steps,
                        ) {
                            push_unique_bounded(&mut out, v);
                        }
                    }
                    if !out.is_empty() {
                        return out;
                    }
                }

                // 3. Interprocedural callee return summary.
                let callees = self.resolve_callees(cur_fn, receiver.as_deref(), callee);
                let mut out: Vec<String> = Vec::new();
                for callee_fn in callees {
                    let Some(returns) = self.fn_returns.get(&callee_fn) else {
                        continue;
                    };
                    let bindings: Vec<(String, &'a ValueExpr)> = self
                        .fn_params
                        .get(&callee_fn)
                        .map(|ps| {
                            ps.iter()
                                .filter_map(|(pos, pname)| {
                                    args.get(*pos as usize).map(|a| (pname.clone(), a))
                                })
                                .collect()
                        })
                        .unwrap_or_default();
                    let child_env = ParamEnv {
                        caller_fn: cur_fn,
                        bindings,
                        parent: param_env,
                    };
                    for ret in returns {
                        for v in self.eval_expr(
                            callee_fn,
                            ret,
                            prop_path,
                            Some(&child_env),
                            depth + 1,
                            visited,
                            steps,
                        ) {
                            push_unique_bounded(&mut out, v);
                        }
                    }
                }
                out
            }

            ValueExpr::Unknown => Vec::new(),
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn eval_concat(
        &self,
        cur_fn: NodeIdx,
        l: &'a ValueExpr,
        r: &'a ValueExpr,
        param_env: Option<&ParamEnv<'a>>,
        depth: usize,
        visited: &mut FxHashSet<SliceState>,
        steps: &mut usize,
    ) -> Vec<String> {
        let mut lv = self.eval_expr(cur_fn, l, &[], param_env, depth, visited, steps);
        if lv.is_empty()
            && let Some(ph) = symbolic_placeholder(l)
        {
            lv.push(ph);
        }
        let mut rv = self.eval_expr(cur_fn, r, &[], param_env, depth, visited, steps);
        if rv.is_empty()
            && let Some(ph) = symbolic_placeholder(r)
        {
            rv.push(ph);
        }
        let mut out: Vec<String> = Vec::new();
        for a in &lv {
            for b in &rv {
                let mut combined = String::with_capacity(a.len() + b.len());
                combined.push_str(a);
                combined.push_str(b);
                if has_concrete_http_host(&combined) || combined.starts_with('/') {
                    push_unique_bounded(&mut out, combined);
                }
            }
        }
        out
    }

    fn eval_sequence(
        &self,
        cur_fn: NodeIdx,
        parts: &'a [ValueExpr],
        param_env: Option<&ParamEnv<'a>>,
        depth: usize,
        visited: &mut FxHashSet<SliceState>,
        steps: &mut usize,
    ) -> Vec<String> {
        let mut acc: Vec<String> = vec![String::new()];
        for part in parts {
            let mut vals = self.eval_expr(cur_fn, part, &[], param_env, depth, visited, steps);
            if vals.is_empty() {
                if let Some(ph) = symbolic_placeholder(part) {
                    vals.push(ph);
                } else {
                    return Vec::new();
                }
            }
            let mut next: Vec<String> = Vec::new();
            for prefix in &acc {
                for seg in &vals {
                    if next.len() >= MAX_MULTI_VALUES {
                        break;
                    }
                    let mut s = String::with_capacity(prefix.len() + seg.len());
                    s.push_str(prefix);
                    s.push_str(seg);
                    next.push(s);
                }
            }
            acc = next;
        }
        acc.retain(|s| has_concrete_http_host(s) || s.starts_with('/'));
        acc
    }

    fn resolve_callees(
        &self,
        cur_fn: NodeIdx,
        receiver: Option<&ValueExpr>,
        callee_name: &str,
    ) -> Vec<NodeIdx> {
        let mut out: Vec<NodeIdx> = Vec::new();
        if receiver.is_none() {
            // Bare call (`getEnv()`): prefer same-file free function != `cur_fn` first so a method
            // `ConfigRepository.getEnv()` calling bare `getEnv()` resolves cleanly without self-recursion.
            if let Some(file_idx) = self.graph.owner_file(cur_fn)
                && let Some(cands) =
                    self.free_fns_by_file_name
                        .get(&(file_idx, callee_name.to_owned()))
            {
                for &c in cands {
                    if c != cur_fn {
                        out.push(c);
                    }
                }
                if !out.is_empty() {
                    return out;
                }
            }
        }
        for e in self.graph.out_edges(cur_fn) {
            if e.kind == RelationshipKind::Calls
                && e.to != cur_fn
                && self.graph.node(e.to).kind() == NodeKind::Function
                && self.graph.node(e.to).name == callee_name
                && !out.contains(&e.to)
            {
                out.push(e.to);
                if out.len() >= 4 {
                    break;
                }
            }
        }
        out
    }
}

fn push_unique_bounded(out: &mut Vec<String>, val: String) {
    if out.len() < MAX_MULTI_VALUES && !out.iter().any(|x| x == &val) {
        out.push(val);
    }
}

fn has_concrete_http_host(s: &str) -> bool {
    let t = s.trim();
    if let Some(u) = ce_semantics::uri::parse_uri(t) {
        !u.host.is_empty()
            && !u.host.contains('{')
            && !u.host.contains('$')
            && !u.host.contains('+')
            && matches!(u.scheme.to_ascii_lowercase().as_str(), "http" | "https")
    } else {
        false
    }
}

fn join_base_and_rel(base: &str, rel: &str) -> String {
    let b = base.trim();
    let r = rel.trim();
    if r.is_empty() || r == "/" {
        return b.to_owned();
    }
    format!("{}/{}", b.trim_end_matches('/'), r.trim_start_matches('/'))
}

fn is_http_like_callee(callee: &str) -> bool {
    ce_semantics::lexicon::is_http_client_callee(callee)
}

fn is_config_getter_call(receiver: Option<&ValueExpr>, callee: &str) -> bool {
    if !ce_semantics::lexicon::is_config_getter_callee(callee) {
        return false;
    }
    let cl = callee.to_ascii_lowercase();
    cl.contains("env") || receiver.is_some_and(receiver_looks_like_config)
}

fn receiver_looks_like_config(expr: &ValueExpr) -> bool {
    match expr {
        ValueExpr::Ident(s) => {
            let low = s.to_ascii_lowercase();
            low.contains("config") || low.contains("env") || low == "os" || low == "process"
        }
        ValueExpr::Member(base, field) => {
            let low = field.to_ascii_lowercase();
            low.contains("config")
                || low.contains("env")
                || receiver_looks_like_config(base)
        }
        _ => false,
    }
}

fn is_env_object_expr(expr: &ValueExpr) -> bool {
    match expr {
        ValueExpr::Member(_, field) => {
            let low = field.to_ascii_lowercase();
            low == "env" || low == "environ"
        }
        ValueExpr::Ident(s) => s.eq_ignore_ascii_case("env"),
        _ => false,
    }
}

fn is_upper_snake(s: &str) -> bool {
    s.len() >= 3
        && s.bytes()
            .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_')
        && s.bytes().any(|b| b.is_ascii_uppercase())
}

fn symbolic_placeholder(expr: &ValueExpr) -> Option<String> {
    match expr {
        ValueExpr::Ident(n) => Some(format!("{{{n}}}")),
        ValueExpr::Member(_, f) => Some(format!("{{{f}}}")),
        _ => None,
    }
}

fn expr_fingerprint(expr: &ValueExpr) -> String {
    match expr {
        ValueExpr::Literal(s) => format!("L:{s}"),
        ValueExpr::Ident(s) => format!("I:{s}"),
        ValueExpr::Member(b, f) => format!("M:{}.{f}", expr_fingerprint(b)),
        ValueExpr::Call { callee, is_ctor, .. } => format!("C:{is_ctor}:{callee}"),
        ValueExpr::NewUrl { path, .. } => format!("U:{}", expr_fingerprint(path)),
        ValueExpr::Branch(a, b) => format!("B:{}|{}", expr_fingerprint(a), expr_fingerprint(b)),
        ValueExpr::Fallback(a, b) => format!("F:{}?{}", expr_fingerprint(a), expr_fingerprint(b)),
        ValueExpr::Object(e) => format!("O:{}", e.len()),
        ValueExpr::Template(p) => format!("T:{}", p.len()),
        ValueExpr::Concat(a, b) => format!("K:{}+{}", expr_fingerprint(a), expr_fingerprint(b)),
        ValueExpr::Unknown => "?".to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::graph::scratch::{AnalysisScratch, ConstEntry, FnParamSignal};
    use crate::options::IndexOptions;
    use crate::semantics::SemanticsRegistry;
    use ce_ontology::{FileProps, FunctionKind, FunctionProps, ProjectProps, TypeProps};
    use ce_parser_sdk::ParserRegistry;

    fn run_pass(graph: &mut WorkGraph, scratch: &mut AnalysisScratch) -> PassStats {
        let parsers = ParserRegistry::new();
        let semantics = SemanticsRegistry::new();
        let options = IndexOptions::new(".", "test.db");
        let mut ctx = PassContext {
            graph,
            scratch,
            parsers: &parsers,
            semantics: &semantics,
            options: &options,
        };
        BackwardProvenancePass.run(&mut ctx)
    }

    #[test]
    fn resolves_nested_env_object_destructuring_ternary_and_new_url() {
        let mut g = WorkGraph::new();
        let mut scratch = AnalysisScratch::default();

        let (pidx, _) = g.add_node_or_get(GraphNode::new("proj:srv", "srv", NodeData::Project(ProjectProps::default())));
        let (f_cfg, _) = g.add_node_or_get(GraphNode::new("file:config.ts", "config.ts", NodeData::File(FileProps::default())).with_path("src/config.ts"));
        let (f_info, _) = g.add_node_or_get(GraphNode::new("file:info.ts", "info.ts", NodeData::File(FileProps::default())).with_path("src/info.ts"));
        g.set_owner(f_cfg, None, Some(pidx), 2);
        g.set_owner(f_info, None, Some(pidx), 2);

        let (cfg_ty, _) = g.add_node_or_get(GraphNode::new("ty:ConfigRepo", "ConfigRepo", NodeData::Type(TypeProps::default())));
        let (cfg_method, _) = g.add_node_or_get(GraphNode::new("fn:ConfigRepo.getEnv", "getEnv", NodeData::Function(FunctionProps::default())));
        let (free_get_env, _) = g.add_node_or_get(GraphNode::new("fn:getEnv", "getEnv", NodeData::Function(FunctionProps::default())));
        let (caller, _) = g.add_node_or_get(GraphNode::new("fn:getLatestRelease", "getLatestRelease", NodeData::Function(FunctionProps::default())));
        g.set_owner(cfg_ty, Some(f_cfg), Some(pidx), 2);
        g.set_owner(cfg_method, Some(f_cfg), Some(pidx), 2);
        g.set_owner(free_get_env, Some(f_cfg), Some(pidx), 2);
        g.set_owner(caller, Some(f_info), Some(pidx), 2);
        g.add_edge(cfg_ty, cfg_method, RelationshipKind::HasMethod, EdgeData::None);
        g.add_edge(caller, cfg_method, RelationshipKind::Calls, EdgeData::None);

        // Free function `getEnv` returns `{ versionCheck: { url: isProd ? 'https://version.immich.cloud/version' : 'https://version.dev.immich.cloud/version' } }`.
        scratch.provenance.return_exprs.push((
            free_get_env,
            ValueExpr::Object(vec![(
                "versionCheck".into(),
                ValueExpr::Object(vec![(
                    "url".into(),
                    ValueExpr::Branch(
                        Box::new(ValueExpr::Literal("https://version.immich.cloud/version".into())),
                        Box::new(ValueExpr::Literal("https://version.dev.immich.cloud/version".into())),
                    ),
                )]),
            )]),
        ));
        // Method `ConfigRepo.getEnv()` assigns `cached = getEnv(); return cached;`
        scratch.provenance.var_defs.push((
            cfg_method,
            "cached".into(),
            ValueExpr::Call {
                receiver: None,
                callee: "getEnv".into(),
                args: vec![],
                is_ctor: false,
            },
        ));
        scratch.provenance.return_exprs.push((cfg_method, ValueExpr::Ident("cached".into())));

        // Caller: `const { versionCheck } = this.configRepo.getEnv(); const url = new URL(versionCheck.url); fetch(url);`
        scratch.provenance.var_defs.push((
            caller,
            "versionCheck".into(),
            ValueExpr::Member(
                Box::new(ValueExpr::Call {
                    receiver: Some(Box::new(ValueExpr::parse_dotted("this.configRepo"))),
                    callee: "getEnv".into(),
                    args: vec![],
                    is_ctor: false,
                }),
                "versionCheck".into(),
            ),
        ));
        scratch.provenance.var_defs.push((
            caller,
            "url".into(),
            ValueExpr::NewUrl {
                path: Box::new(ValueExpr::Member(Box::new(ValueExpr::Ident("versionCheck".into())), "url".into())),
                base: None,
            },
        ));
        scratch.provenance.call_sites.push(ProvenanceCall {
            caller,
            line: 72,
            receiver: None,
            callee: "fetch".into(),
            args: vec![ValueExpr::Ident("url".into())],
            is_ctor: false,
        });

        let (ext_raw, _) = g.add_node_or_get(GraphNode::new(
            "es:raw:url",
            "url",
            NodeData::ExternalService(ExternalServiceProps {
                protocol: EndpointProtocol::Rest,
                http_method: Some(EndpointVerb::Get),
                target: "url".into(),
                target_kind: TargetRefKind::SymbolExpr,
                line: 72,
                ..Default::default()
            }),
        ));
        g.add_edge(
            caller,
            ext_raw,
            RelationshipKind::ServiceCall,
            EdgeData::ServiceCall(ServiceCallEdgeProps {
                http_method: Some("GET".into()),
                url: Some("url".into()),
                line: Some(72),
                ..Default::default()
            }),
        );

        run_pass(&mut g, &mut scratch);

        assert!(!g.is_alive(ext_raw), "resolved placeholder ExternalService should be tombstoned");
        let hosts: Vec<String> = g
            .out_edges(caller)
            .filter(|e| e.kind == RelationshipKind::ServiceCall && g.is_alive(e.to))
            .map(|e| g.node(e.to).name.clone())
            .collect();
        assert!(hosts.iter().any(|h| h == "version.immich.cloud"), "missing prod host: {hosts:?}");
        assert!(hosts.iter().any(|h| h == "version.dev.immich.cloud"), "missing dev host: {hosts:?}");
    }

    #[test]
    fn resolves_helper_object_param_template_return_and_constructor_baseurl() {
        let mut g = WorkGraph::new();
        let mut scratch = AnalysisScratch::default();

        let (pidx, _) = g.add_node_or_get(GraphNode::new("proj:srv", "srv", NodeData::Project(ProjectProps::default())));
        let (f_util, _) = g.add_node_or_get(GraphNode::new("file:util.ts", "util.ts", NodeData::File(FileProps::default())).with_path("src/util.ts"));
        let (f_svc, _) = g.add_node_or_get(GraphNode::new("file:svc.ts", "svc.ts", NodeData::File(FileProps::default())).with_path("src/svc.ts"));
        g.set_owner(f_util, None, Some(pidx), 2);
        g.set_owner(f_svc, None, Some(pidx), 2);

        // --- A3: helper `buildCdnUrl({ cdnBaseUrl, packageName })` ---
        let (helper_fn, _) = g.add_node_or_get(GraphNode::new("fn:buildCdnUrl", "buildCdnUrl", NodeData::Function(FunctionProps::default())));
        let (svc_fn, _) = g.add_node_or_get(GraphNode::new("fn:fetchManifest", "fetchManifest", NodeData::Function(FunctionProps::default())));
        g.set_owner(helper_fn, Some(f_util), Some(pidx), 2);
        g.set_owner(svc_fn, Some(f_svc), Some(pidx), 2);
        g.add_edge(svc_fn, helper_fn, RelationshipKind::Calls, EdgeData::None);

        scratch.fn_params.push(FnParamSignal {
            function: helper_fn,
            position: 0,
            name: "params".into(),
            data_type: None,
            nature: None,
        });
        scratch.provenance.return_exprs.push((
            helper_fn,
            ValueExpr::Template(vec![
                ValueExpr::Member(Box::new(ValueExpr::Ident("params".into())), "cdnBaseUrl".into()),
                ValueExpr::Literal("/".into()),
                ValueExpr::Member(Box::new(ValueExpr::Ident("params".into())), "packageName".into()),
                ValueExpr::Literal("/manifest.json".into()),
            ]),
        ));
        scratch.const_tables.insert(
            f_util,
            vec![ConstEntry {
                name: "APP_REGISTRY_CDN_URL".into(),
                value: "https://unpkg.com".into(),
                is_exported: true,
                is_call_derived: false,
            }],
        );
        scratch.provenance.var_defs.push((
            svc_fn,
            "cdnBaseUrl".into(),
            ValueExpr::Call {
                receiver: Some(Box::new(ValueExpr::parse_dotted("this.twentyConfigService"))),
                callee: "get".into(),
                args: vec![ValueExpr::Literal("APP_REGISTRY_CDN_URL".into())],
                is_ctor: false,
            },
        ));
        scratch.provenance.var_defs.push((
            svc_fn,
            "url".into(),
            ValueExpr::Call {
                receiver: None,
                callee: "buildCdnUrl".into(),
                args: vec![ValueExpr::Object(vec![
                    ("cdnBaseUrl".into(), ValueExpr::Ident("cdnBaseUrl".into())),
                    ("packageName".into(), ValueExpr::Ident("packageName".into())),
                ])],
                is_ctor: false,
            },
        ));
        scratch.provenance.call_sites.push(ProvenanceCall {
            caller: svc_fn,
            line: 68,
            receiver: Some(ValueExpr::Ident("axios".into())),
            callee: "get".into(),
            args: vec![ValueExpr::Ident("url".into())],
            is_ctor: false,
        });
        let (ext_cdn, _) = g.add_node_or_get(GraphNode::new(
            "es:raw:cdn",
            "url",
            NodeData::ExternalService(ExternalServiceProps {
                protocol: EndpointProtocol::Rest,
                http_method: Some(EndpointVerb::Get),
                target: "url".into(),
                target_kind: TargetRefKind::SymbolExpr,
                line: 68,
                ..Default::default()
            }),
        ));
        g.add_edge(
            svc_fn,
            ext_cdn,
            RelationshipKind::ServiceCall,
            EdgeData::ServiceCall(ServiceCallEdgeProps {
                http_method: Some("GET".into()),
                url: Some("url".into()),
                line: Some(68),
                ..Default::default()
            }),
        );

        // --- A4: constructor-injected HTTP client with `baseURL` ---
        let (drv_ty, _) = g.add_node_or_get(GraphNode::new("ty:CaptchaDriver", "CaptchaDriver", NodeData::Type(TypeProps::default())));
        let (drv_ctor, _) = g.add_node_or_get(GraphNode::new(
            "fn:CaptchaDriver.ctor",
            "constructor",
            NodeData::Function(FunctionProps {
                kind: FunctionKind::Constructor,
                ..Default::default()
            }),
        ));
        let (drv_validate, _) = g.add_node_or_get(GraphNode::new("fn:CaptchaDriver.validate", "validate", NodeData::Function(FunctionProps::default())));
        let (factory_fn, _) = g.add_node_or_get(GraphNode::new("fn:createDriver", "createDriver", NodeData::Function(FunctionProps::default())));
        g.set_owner(drv_ty, Some(f_svc), Some(pidx), 2);
        g.set_owner(drv_ctor, Some(f_svc), Some(pidx), 2);
        g.set_owner(drv_validate, Some(f_svc), Some(pidx), 2);
        g.set_owner(factory_fn, Some(f_svc), Some(pidx), 2);
        g.add_edge(drv_ty, drv_ctor, RelationshipKind::HasMethod, EdgeData::None);
        g.add_edge(drv_ty, drv_validate, RelationshipKind::HasMethod, EdgeData::None);
        g.add_edge(factory_fn, drv_ty, RelationshipKind::Instantiates, EdgeData::None);

        scratch.fn_params.push(FnParamSignal {
            function: drv_ctor,
            position: 1,
            name: "httpClient".into(),
            data_type: None,
            nature: None,
        });
        scratch.provenance.field_writes.push((
            drv_ctor,
            "httpService".into(),
            ValueExpr::Ident("httpClient".into()),
        ));
        scratch.provenance.call_sites.push(ProvenanceCall {
            caller: factory_fn,
            line: 51,
            receiver: None,
            callee: "CaptchaDriver".into(),
            args: vec![
                ValueExpr::Unknown,
                ValueExpr::Call {
                    receiver: Some(Box::new(ValueExpr::parse_dotted("this.secureHttpClientService"))),
                    callee: "getHttpClient".into(),
                    args: vec![ValueExpr::Object(vec![(
                        "baseURL".into(),
                        ValueExpr::Literal("https://www.google.com/recaptcha/api/siteverify".into()),
                    )])],
                    is_ctor: false,
                },
            ],
            is_ctor: true,
        });
        scratch.provenance.call_sites.push(ProvenanceCall {
            caller: drv_validate,
            line: 33,
            receiver: Some(ValueExpr::parse_dotted("this.httpService")),
            callee: "post".into(),
            args: vec![ValueExpr::Literal(String::new())],
            is_ctor: false,
        });
        let (ext_cap, _) = g.add_node_or_get(GraphNode::new(
            "es:raw:cap",
            "this.httpservice",
            NodeData::ExternalService(ExternalServiceProps {
                protocol: EndpointProtocol::Rest,
                http_method: Some(EndpointVerb::Post),
                target: "this.httpservice".into(),
                target_kind: TargetRefKind::SymbolExpr,
                line: 33,
                ..Default::default()
            }),
        ));
        g.add_edge(
            drv_validate,
            ext_cap,
            RelationshipKind::ServiceCall,
            EdgeData::ServiceCall(ServiceCallEdgeProps {
                http_method: Some("POST".into()),
                url: Some("this.httpservice".into()),
                line: Some(33),
                ..Default::default()
            }),
        );

        run_pass(&mut g, &mut scratch);

        assert!(
            g.out_edges(svc_fn)
                .any(|e| e.kind == RelationshipKind::ServiceCall && g.is_alive(e.to) && g.node(e.to).name == "unpkg.com"),
            "helper object-param template must resolve to unpkg.com"
        );
        assert!(
            g.out_edges(drv_validate)
                .any(|e| e.kind == RelationshipKind::ServiceCall && g.is_alive(e.to) && g.node(e.to).name == "www.google.com"),
            "constructor-injected baseURL must resolve to www.google.com"
        );
    }
}
