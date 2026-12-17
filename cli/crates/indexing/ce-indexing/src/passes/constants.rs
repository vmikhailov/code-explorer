//! Stage 5.2: Workspace constant & UAST `config_kv` folding into `call_slices`,
//! `ExternalService`, `Endpoint`, and `Topic` targets.
//!
//! Supports direct identifier lookup, string concatenation (`BASE + "/path"`),
//! template interpolation (`${CONST}` / `{CONST}`), and route prefix resolution
//! while remaining strictly language-agnostic.

use ce_ontology::{MemberKind, NodeData, NodeKind, RelationshipKind, TargetRefKind};
use rustc_hash::{FxHashMap, FxHashSet};

/// Upper bound (in bytes) for any folded constant/template/concat value.
/// Guards against exponential "billion laughs" DAG expansion in template strings.
const MAX_FOLDED_LEN: usize = 4096;

use crate::graph::scratch::DynamicTopicSink;
use crate::graph::{NodeIdx, WorkGraph};
use crate::ids::{self, normalize_route};
use crate::passes::{GraphPass, PassContext, PassProgress, PassStats};

pub struct ConstantsPass;

impl GraphPass for ConstantsPass {
    fn name(&self) -> &'static str {
        "5.2_constants"
    }

    fn run(&self, ctx: &mut PassContext<'_>) -> PassStats {
        self.run_with_progress(ctx, &PassProgress::noop())
    }

    fn run_with_progress(
        &self,
        ctx: &mut PassContext<'_>,
        progress: &PassProgress<'_>,
    ) -> PassStats {
        let mut stats = PassStats::default();
        let prof = ctx.profile_enabled();
        let t_build = std::time::Instant::now();
        progress.report(0.05, || "Indexing workspace constants...".to_owned());
        let lookup = ConstLookup::build(ctx);
        let build_ms = t_build.elapsed().as_millis();
        let declared_type_names: FxHashSet<String> = ctx
            .graph
            .nodes_of_kind(NodeKind::Type)
            .map(|tidx| ctx.graph.node(tidx).name.clone())
            .collect();

        // 1. Fold unresolved `call_slices` and interpolated literals in `call_slices`.
        let t_cs = std::time::Instant::now();
        let total_slices = ctx.scratch.call_slices.len();
        progress.report(0.15, || "Folding constants (0%)...".to_owned());
        let mut resolved_updates: Vec<(usize, String)> = Vec::new();
        for (i, cs) in ctx.scratch.call_slices.iter().enumerate() {
            if total_slices > 0 && i > 0 && (i & 0xFF) == 0 {
                let frac = 0.15 + (i as f32 / total_slices as f32) * 0.60;
                let pct = crate::passes::local_pct(i, total_slices);
                progress.report(frac, || format!("Folding constants ({pct}%)..."));
            }
            let owner_file = ctx.graph.owner_file(cs.caller);
            let owner_lang = file_language(ctx.graph, owner_file);
            let folded = match cs.resolved_value.as_deref() {
                None => {
                    let trimmed = cs.raw_expr.trim();
                    lookup
                        .resolve_exact_qualified(owner_file, trimmed)
                        .or_else(|| {
                            resolve_type_name_reflection(trimmed, owner_lang, &declared_type_names)
                                .map(str::to_owned)
                        })
                        .or_else(|| {
                            (!lookup.is_empty())
                                .then(|| lookup.fold_expr_opts(owner_file, &cs.raw_expr, true))
                                .flatten()
                        })
                }
                Some(existing) if existing.contains('{') => {
                    let single_ph = unwrap_single_placeholder(existing);
                    single_ph
                        .and_then(|inner| {
                            lookup
                                .resolve_exact_qualified(owner_file, inner)
                                .or_else(|| {
                                    resolve_type_name_reflection(
                                        inner,
                                        owner_lang,
                                        &declared_type_names,
                                    )
                                    .map(str::to_owned)
                                })
                        })
                        .or_else(|| {
                            (!lookup.is_empty())
                                .then(|| {
                                    lookup
                                        .fold_template_opts(owner_file, existing, true, true, true)
                                        .filter(|v| v != existing)
                                })
                                .flatten()
                        })
                }
                Some(_) => None,
            };
            if let Some(val) = folded {
                resolved_updates.push((i, val));
            }
        }

        let cs_resolved = resolved_updates.len();
        for (i, val) in resolved_updates {
            ctx.scratch.call_slices[i].resolved_value = Some(val);
            stats.refs_resolved += 1;
        }
        let cs_ms = t_cs.elapsed().as_millis();
        let t_nodes = std::time::Instant::now();

        // 2. Fold unresolved `SymbolExpr` / `TemplateExpr` targets on `ExternalService` nodes.
        //    `Concrete` targets (any scheme: http, https, grpc, ws, amqp, bindings) and
        //    `RelativeRoute` targets are never touched by constant folding.
        progress.report(0.78, || "Folding external service & endpoint constants...".to_owned());
        let ext_nodes = ctx.graph.collect_kind(NodeKind::ExternalService);
        for idx in ext_nodes {
            let owner_file = ctx.graph.owner_file(idx);
            let folded = match ctx.graph.data(idx) {
                NodeData::ExternalService(es) => match es.target_kind {
                    TargetRefKind::Concrete
                    | TargetRefKind::RelativeRoute
                    | TargetRefKind::Dynamic => None,
                    TargetRefKind::SymbolExpr => {
                        let raw_sym = es.target.trim();
                        let is_const_shaped =
                            raw_sym.contains('.') || is_upper_snake_ident(raw_sym);
                        let is_multi_file_shared = !is_const_shaped && {
                            let mut first_file: Option<Option<NodeIdx>> = None;
                            let mut multi = false;
                            for e in ctx.graph.in_edges(idx) {
                                if e.kind == RelationshipKind::ServiceCall {
                                    let cf = ctx.graph.owner_file(e.from);
                                    if let Some(prev) = first_file {
                                        if prev != cf {
                                            multi = true;
                                            break;
                                        }
                                    } else {
                                        first_file = Some(cf);
                                    }
                                }
                            }
                            multi
                        };
                        if is_multi_file_shared {
                            None
                        } else {
                            let allow_cfg = is_const_shaped || raw_sym.len() >= 5;
                            lookup
                                .resolve_ident_opts(owner_file, raw_sym, allow_cfg, true)
                                .map(|v| {
                                    if v.contains('{') || v.contains('+') {
                                        lookup
                                            .fold_expr_opts(owner_file, &v, true)
                                            .or_else(|| {
                                                v.contains('{')
                                                    .then(|| {
                                                        lookup.fold_template_opts(
                                                            owner_file, &v, false, false, true,
                                                        )
                                                    })
                                                    .flatten()
                                            })
                                            .unwrap_or(v)
                                    } else {
                                        v
                                    }
                                })
                                .filter(|v| {
                                    is_plausible_folded_target(v, raw_sym)
                                        && (v.starts_with('/')
                                            || crate::semantics::is_valid_external_service_target(
                                                v,
                                                None,
                                                es.protocol,
                                            ))
                                })
                        }
                    }
                    TargetRefKind::TemplateExpr => {
                        let t = es.target.trim();
                        lookup
                            .fold_expr_opts(owner_file, t, true)
                            .or_else(|| {
                                t.contains('{')
                                    .then(|| lookup.fold_template_opts(owner_file, t, false, false, true))
                                    .flatten()
                            })
                            .filter(|v| {
                                is_plausible_folded_target(v, t)
                                    && (v.starts_with('/')
                                        || crate::semantics::is_valid_external_service_target(
                                            v,
                                            None,
                                            es.protocol,
                                        ))
                            })
                    }
                },
                _ => None,
            };
            if let Some(val) = folded {
                let host = extract_host(&val).or_else(|| extract_slug_prefix(&val));
                let new_kind = if val.starts_with('/') {
                    TargetRefKind::RelativeRoute
                } else {
                    TargetRefKind::Concrete
                };
                let display_name = host.clone().unwrap_or_else(|| val.clone());
                if let NodeData::ExternalService(es) = ctx.graph.data_mut(idx) {
                    es.target = val;
                    es.target_kind = new_kind;
                    if host.is_some() {
                        es.service_name = host;
                    }
                }
                ctx.graph.node_mut(idx).name = display_name;
                stats.refs_resolved += 1;
            }
        }

        // 3. Fold constant/concat/template route prefixes on REST `Endpoint` nodes.
        let ep_nodes = ctx.graph.collect_kind(NodeKind::Endpoint);
        for idx in ep_nodes {
            let owner_file = ctx.graph.owner_file(idx);
            let owner_proj = ctx.graph.owner_project(idx);
            let global_prefix = owner_proj
                .and_then(|p| ctx.scratch.global_route_prefixes.get(&p))
                .cloned();
            let update = match ctx.graph.data(idx) {
                NodeData::Endpoint(ep) if ep.protocol.is_rest() && !ep.is_spec_contract => {
                    let r = ep.route.trim();
                    let folded = if r.contains('+') {
                        lookup.fold_concat(owner_file, r)
                    } else if r.contains('{') {
                        lookup.fold_template(owner_file, r, false, false)
                    } else if !r.starts_with('/') {
                        lookup.resolve_ident(owner_file, r, true)
                    } else {
                        lookup.fold_route_segments(owner_file, r)
                    };
                    folded.and_then(|raw_route| {
                        let mut route = normalize_route("", &raw_route);
                        if let Some(ref gp) = global_prefix {
                            let gp_norm = normalize_route("", gp);
                            if !route.starts_with(gp_norm.as_str()) {
                                route = normalize_route(&gp_norm, &route);
                            }
                        }
                        if route != ep.route {
                            let proj_key =
                                ep.project_name.as_deref().unwrap_or("default").to_owned();
                            let verb = ep.http_method.as_str();
                            let new_id = ids::endpoint_id(&proj_key, verb, &route);
                            let new_name = format!("{verb}:{route}");
                            Some((route, new_id, new_name))
                        } else {
                            None
                        }
                    })
                }
                _ => None,
            };
            if let Some((new_route, new_id, new_name)) = update {
                if let NodeData::Endpoint(ep) = ctx.graph.data_mut(idx) {
                    ep.route = new_route;
                }
                ctx.graph.node_mut(idx).name = new_name;
                if !ctx.graph.rename_node_id(idx, new_id.clone())
                    && let Some(canonical) = ctx.graph.get_by_id(&new_id)
                    && ctx.graph.merge_and_tombstone(idx, canonical)
                {
                    stats.nodes_pruned += 1;
                }
                stats.refs_resolved += 1;
            }
        }

        // 4. Fold unresolved `SymbolExpr` / `TemplateExpr` channels on `Topic` nodes.
        let topic_nodes = ctx.graph.collect_kind(NodeKind::Topic);
        for idx in topic_nodes {
            let owner_file = ctx.graph.owner_file(idx);
            let owner_lang = file_language(ctx.graph, owner_file);
            let (raw_ch, target_kind, broker) = match ctx.graph.data(idx) {
                NodeData::Topic(tp) => (
                    tp.channel
                        .as_deref()
                        .unwrap_or(&ctx.graph.node(idx).name)
                        .trim()
                        .to_owned(),
                    tp.target_kind,
                    tp.broker,
                ),
                _ => continue,
            };
            let is_valid_topic = |v: &String| {
                is_plausible_folded_target(v, &raw_ch)
                    && !ce_semantics::canonical::is_unresolved_template_topic(v)
            };
            let folded = match target_kind {
                TargetRefKind::RelativeRoute | TargetRefKind::Dynamic => continue,
                TargetRefKind::Concrete => {
                    if raw_ch.starts_with('{') && raw_ch.ends_with('}') {
                        lookup
                            .fold_template_opts(owner_file, &raw_ch, true, true, true)
                            .filter(is_valid_topic)
                    } else {
                        continue;
                    }
                }
                TargetRefKind::SymbolExpr => {
                    let val = if raw_ch.contains('{') {
                        lookup.fold_template_opts(owner_file, &raw_ch, true, true, true)
                    } else {
                        lookup
                            .resolve_exact_qualified(owner_file, &raw_ch)
                            .or_else(|| {
                                resolve_type_name_reflection(
                                    &raw_ch,
                                    owner_lang,
                                    &declared_type_names,
                                )
                                .map(str::to_owned)
                            })
                            .or_else(|| {
                                lookup
                                    .resolve_ident_opts(owner_file, &raw_ch, true, true)
                                    .or_else(|| {
                                        let tail =
                                            raw_ch.rsplit(['.', ':']).next().unwrap_or(&raw_ch);
                                        let snake = camel_to_upper_snake(tail);
                                        (snake != tail)
                                            .then(|| {
                                                lookup.resolve_ident_opts(
                                                    owner_file, &snake, true, true,
                                                )
                                            })
                                            .flatten()
                                    })
                            })
                    };
                    val.filter(is_valid_topic)
                }
                TargetRefKind::TemplateExpr => {
                    let val = if let Some(inner) = unwrap_single_placeholder(&raw_ch) {
                        lookup
                            .resolve_exact_qualified(owner_file, inner)
                            .or_else(|| {
                                resolve_type_name_reflection(
                                    inner,
                                    owner_lang,
                                    &declared_type_names,
                                )
                                .map(str::to_owned)
                            })
                            .or_else(|| {
                                lookup.fold_template_opts(owner_file, &raw_ch, true, true, true)
                            })
                    } else if raw_ch.contains('{') {
                        lookup.fold_template_opts(owner_file, &raw_ch, true, true, true)
                    } else if raw_ch.contains('+') {
                        lookup.fold_concat_opts(owner_file, &raw_ch, true)
                    } else {
                        None
                    };
                    val.filter(is_valid_topic)
                }
            };
            if let Some(val) = folded {
                let new_id = ids::topic_id(&val);
                if let NodeData::Topic(tp) = ctx.graph.data_mut(idx) {
                    tp.channel = Some(val.clone());
                    tp.target_kind = TargetRefKind::Concrete;
                }
                ctx.graph.node_mut(idx).name = val;
                if !ctx.graph.rename_node_id(idx, new_id.clone())
                    && let Some(canonical) = ctx.graph.get_by_id(&new_id)
                    && ctx.graph.merge_and_tombstone(idx, canonical)
                {
                    stats.nodes_pruned += 1;
                }
                stats.refs_resolved += 1;
            } else if target_kind == TargetRefKind::SymbolExpr
                || ce_semantics::canonical::is_unresolved_template_topic(&raw_ch)
            {
                // Preserve parameterized broker publish sinks for Stage 5.6a wrapper propagation
                // before tombstoning the unresolved placeholder `Topic` node.
                if !raw_ch.is_empty() {
                    let clean_ch = unwrap_single_placeholder(&raw_ch)
                        .unwrap_or(&raw_ch)
                        .to_owned();
                    let endpoints: Vec<(NodeIdx, bool)> = ctx
                        .graph
                        .in_edges(idx)
                        .filter_map(|e| {
                            if ctx.graph.node(e.from).kind() != NodeKind::Function {
                                return None;
                            }
                            match e.kind {
                                RelationshipKind::Publishes
                                | RelationshipKind::PublishesTo
                                | RelationshipKind::Produces => Some((e.from, false)),
                                RelationshipKind::SubscribesTo
                                | RelationshipKind::Consumes
                                | RelationshipKind::SubscribedBy => Some((e.from, true)),
                                _ => None,
                            }
                        })
                        .collect();
                    for (publisher, is_consumer) in endpoints {
                        ctx.scratch.dynamic_topic_sinks.push(DynamicTopicSink {
                            publisher,
                            broker,
                            raw_channel: clean_ch.clone(),
                            is_consumer,
                        });
                    }
                }
                if ctx.graph.tombstone_node(idx) {
                    stats.nodes_pruned += 1;
                }
            }
        }

        // 5. Fold constant/enum/template table & schema names on `Table` nodes.
        let table_nodes = ctx.graph.collect_kind(NodeKind::Table);
        for idx in table_nodes {
            let owner_file = ctx.graph.owner_file(idx);
            let cur_name = ctx.graph.node(idx).name.clone();
            let cur_schema = match ctx.graph.data(idx) {
                NodeData::Table(tp) => tp.schema.clone(),
                _ => None,
            };
            let is_valid_table_fold = |v: &String| -> bool {
                !v.contains('/') && !v.contains("://") && !v.chars().any(char::is_whitespace)
            };
            let new_name = lookup
                .fold_table_expr(owner_file, &cur_name)
                .filter(|v| is_plausible_folded_target(v, &cur_name) && is_valid_table_fold(v));
            let new_schema = cur_schema.as_deref().and_then(|s| {
                lookup
                    .fold_table_expr(owner_file, s)
                    .filter(|v| is_plausible_folded_target(v, s) && is_valid_table_fold(v))
            });
            if new_schema.is_some()
                && let NodeData::Table(tp) = ctx.graph.data_mut(idx)
            {
                tp.schema = new_schema;
                stats.refs_resolved += 1;
            }
            if let Some(val) = new_name {
                let final_schema = match ctx.graph.data(idx) {
                    NodeData::Table(tp) => tp.schema.as_deref(),
                    _ => None,
                };
                let new_id = ids::table_id(final_schema, &val);
                ctx.graph.node_mut(idx).name = val;
                if !ctx.graph.rename_node_id(idx, new_id.clone())
                    && let Some(canonical) = ctx.graph.get_by_id(&new_id)
                    && ctx.graph.merge_and_tombstone(idx, canonical)
                {
                    stats.nodes_pruned += 1;
                }
                stats.refs_resolved += 1;
            }
        }

        if prof {
            stats.push_sub_timing(
                "build_lookup",
                build_ms as u64,
                Some(format!(
                    "local={} dir={} proj={} global={} url_route={} config_full={} ({} rounds, {}ms)",
                    lookup.local.len(),
                    lookup.dir_local.len(),
                    lookup.proj_local.len(),
                    lookup.global.len(),
                    lookup.url_route_globals.len(),
                    lookup.config_full.len(),
                    lookup.build_rounds,
                    lookup.build_rounds_ms,
                )),
            );
            stats.push_sub_timing(
                "fold_call_slices",
                cs_ms as u64,
                Some(format!("{cs_resolved}/{total_slices} resolved")),
            );
            stats.push_sub_timing(
                "fold_nodes",
                t_nodes.elapsed().as_millis() as u64,
                None,
            );
        }
        stats.summary = Some(format!("Folded {} constants", stats.refs_resolved));
        stats
    }
}

struct ScopedSlot {
    value: Option<String>,
    dir: String,
    fname: String,
}

struct ConstLookup {
    local: FxHashMap<(NodeIdx, String), String>,
    non_literal_locals: rustc_hash::FxHashSet<(NodeIdx, String)>,
    file_dirs: FxHashMap<NodeIdx, String>,
    file_names: FxHashMap<NodeIdx, String>,
    file_projs: FxHashMap<NodeIdx, NodeIdx>,
    dir_local: FxHashMap<(String, String), Option<String>>,
    proj_local: FxHashMap<(NodeIdx, String), Option<String>>,
    global: FxHashMap<String, Option<String>>,
    /// Pre-filtered `(key, leaf_lower, val)` subset of `global` where `val` is a URL or route,
    /// avoiding O(|global|) full-table scans on every `resolve_heuristic_getter` miss.
    url_route_globals: Vec<(String, String, String)>,
    call_local: FxHashMap<(NodeIdx, String), String>,
    call_proj: FxHashMap<(NodeIdx, String), Option<String>>,
    config_full: FxHashMap<String, String>,
    config_tail: FxHashMap<String, Option<String>>,
    build_rounds_ms: u64,
    build_rounds: usize,
}

impl ConstLookup {
    fn is_empty(&self) -> bool {
        self.local.is_empty()
            && self.dir_local.is_empty()
            && self.proj_local.is_empty()
            && self.global.is_empty()
            && self.call_local.is_empty()
            && self.call_proj.is_empty()
            && self.config_full.is_empty()
    }

    fn record_global(global: &mut FxHashMap<String, Option<String>>, key: &str, val: &str) {
        if key.is_empty() || val.trim().is_empty() {
            return;
        }
        match global.get_mut(key) {
            None => {
                global.insert(key.to_owned(), Some(val.to_owned()));
            }
            Some(slot) if slot.as_deref() != Some(val) => {
                *slot = None;
            }
            _ => {}
        }
    }

    fn record_scoped_slot<K: Eq + std::hash::Hash>(
        map: &mut FxHashMap<K, ScopedSlot>,
        key: K,
        val: &str,
        dir: &str,
        fname: &str,
    ) {
        if val.trim().is_empty() {
            return;
        }
        match map.get_mut(&key) {
            None => {
                map.insert(
                    key,
                    ScopedSlot {
                        value: Some(val.to_owned()),
                        dir: dir.to_owned(),
                        fname: fname.to_owned(),
                    },
                );
            }
            Some(slot) => {
                let Some(existing) = slot.value.as_deref() else {
                    return;
                };
                if existing == val {
                    return;
                }
                if is_sibling_variant_file(&slot.dir, &slot.fname, dir, fname)
                    && is_url_or_route_value(existing)
                    && is_url_or_route_value(val)
                {
                    if prefer_variant_candidate(val, fname, existing, &slot.fname) {
                        slot.value = Some(val.to_owned());
                        slot.fname = fname.to_owned();
                    }
                } else {
                    slot.value = None;
                }
            }
        }
    }

    fn record_with_dot_suffixes(
        local: &mut FxHashMap<(NodeIdx, String), String>,
        global: &mut FxHashMap<String, Option<String>>,
        fidx: Option<NodeIdx>,
        key: &str,
        val: &str,
        is_exported: bool,
    ) {
        let mut cur = key;
        loop {
            if let Some(f) = fidx {
                local.entry((f, cur.to_owned())).or_insert_with(|| val.to_owned());
            }
            if is_exported {
                Self::record_global(global, cur, val);
            }
            match cur.split_once('.') {
                Some((_, rest)) if !rest.is_empty() => cur = rest,
                _ => break,
            }
        }
    }

    fn build(ctx: &PassContext<'_>) -> Self {
        let mut local: FxHashMap<(NodeIdx, String), String> = FxHashMap::default();
        let mut non_literal_locals: rustc_hash::FxHashSet<(NodeIdx, String)> =
            rustc_hash::FxHashSet::default();
        let mut global: FxHashMap<String, Option<String>> = FxHashMap::default();
        let mut call_local: FxHashMap<(NodeIdx, String), String> = FxHashMap::default();
        let mut call_proj_slots: FxHashMap<(NodeIdx, String), ScopedSlot> = FxHashMap::default();

        let mut file_dirs: FxHashMap<NodeIdx, String> = FxHashMap::default();
        let mut file_names: FxHashMap<NodeIdx, String> = FxHashMap::default();
        let mut file_projs: FxHashMap<NodeIdx, NodeIdx> = FxHashMap::default();
        for fidx in ctx.graph.collect_kind(NodeKind::File) {
            if let Some(pidx) = ctx.graph.owner_project(fidx) {
                file_projs.insert(fidx, pidx);
            }
            if let Some(p) = ctx
                .graph
                .node(fidx)
                .path
                .as_deref()
                .or(ctx.graph.node(fidx).file_path.as_deref())
            {
                let norm = p.replace('\\', "/");
                let (dir, fname) = norm
                    .rsplit_once('/')
                    .map(|(d, f)| (d.to_ascii_lowercase(), f.to_ascii_lowercase()))
                    .unwrap_or_else(|| (String::new(), norm.to_ascii_lowercase()));
                file_dirs.insert(fidx, dir);
                file_names.insert(fidx, fname);
            }
        }

        for (&fidx, entries) in &ctx.scratch.const_tables {
            let file_is_test = matches!(ctx.graph.data(fidx), NodeData::File(fp) if fp.is_test);
            let f_dir = file_dirs.get(&fidx).map(String::as_str).unwrap_or("");
            let f_name = file_names.get(&fidx).map(String::as_str).unwrap_or("");
            let f_proj = file_projs.get(&fidx).copied();
            for e in entries {
                let tv = e.value.trim();
                if tv.is_empty() {
                    continue;
                }
                if e.is_call_derived {
                    call_local.entry((fidx, e.name.clone())).or_insert_with(|| tv.to_owned());
                    if e.is_exported && !file_is_test && let Some(pidx) = f_proj {
                        Self::record_scoped_slot(
                            &mut call_proj_slots,
                            (pidx, e.name.clone()),
                            tv,
                            f_dir,
                            f_name,
                        );
                    }
                    continue;
                }
                let export_global = e.is_exported && !file_is_test;
                if ingest_destructured_binding(&mut local, fidx, &e.name, tv) {
                    continue;
                }
                if tv.starts_with('{')
                    && ingest_object_preview(
                        &mut local,
                        &mut global,
                        Some(fidx),
                        &e.name,
                        tv,
                        !file_is_test,
                    )
                {
                    continue;
                }
                local.insert((fidx, e.name.clone()), e.value.clone());
                if export_global {
                    Self::record_global(&mut global, &e.name, &e.value);
                }
                if let Some((_, rest)) = e.name.split_once('.') {
                    Self::record_with_dot_suffixes(
                        &mut local,
                        &mut global,
                        Some(fidx),
                        rest,
                        &e.value,
                        export_global,
                    );
                }
            }
        }

        for vb in &ctx.scratch.var_bindings {
            let trimmed = vb.type_name.trim();
            if trimmed.is_empty() || vb.var_name.trim().is_empty() {
                continue;
            }
            if matches!(ctx.graph.node(vb.scope).kind(), NodeKind::Type)
                || trimmed.starts_with('*')
                || trimmed.starts_with('&')
                || trimmed.contains(['<', '>', '[', ']'])
            {
                continue;
            }
            if let Some(fidx) = ctx.graph.owner_file(vb.scope).or_else(|| {
                (ctx.graph.node(vb.scope).kind() == NodeKind::File).then_some(vb.scope)
            }) {
                if ingest_destructured_binding(&mut local, fidx, &vb.var_name, trimmed) {
                    continue;
                }
                let unquoted = unquote_expr(trimmed);
                let is_value_expr = !is_non_constant_expr(trimmed)
                    && (trimmed.starts_with('{')
                        || trimmed.contains('.')
                        || trimmed.contains('+')
                        || trimmed.contains("://"));
                if unquoted.is_some()
                    || is_value_expr
                    || extract_config_key_arg(trimmed).is_some()
                {
                    let is_lit = unquoted.is_some()
                        || trimmed.starts_with('/')
                        || trimmed.contains("://");
                    let val = unquoted.unwrap_or_else(|| trimmed.to_owned());
                    let k = (fidx, vb.var_name.clone());
                    if !local.contains_key(&k) {
                        local.insert(k.clone(), val);
                        if !is_lit {
                            non_literal_locals.insert(k);
                        }
                    }
                }
            }
        }

        // Ingest enum members & constant/readonly fields from Member nodes (`initializer_preview`).
        for midx in ctx.graph.collect_kind(NodeKind::Member) {
            let (m_kind, is_const_like, is_test_member, preview) = match ctx.graph.data(midx) {
                NodeData::Member(mp) => (
                    mp.kind,
                    mp.is_constant
                        || mp.is_readonly
                        || mp.is_static
                        || matches!(mp.kind, MemberKind::Constant | MemberKind::EnumMember),
                    mp.is_test,
                    mp.initializer_preview.clone(),
                ),
                _ => continue,
            };
            if !is_const_like {
                continue;
            }
            let Some(raw_init) = preview else {
                continue;
            };
            let trimmed_init = raw_init
                .trim()
                .strip_prefix("=>")
                .map(str::trim)
                .unwrap_or(raw_init.trim());
            if trimmed_init.is_empty() {
                continue;
            }
            let owner_file = ctx.graph.owner_file(midx);
            let export_global = !is_test_member
                && !owner_file.is_some_and(|f| {
                    matches!(ctx.graph.data(f), NodeData::File(fp) if fp.is_test)
                });
            let m_name = ctx.graph.node(midx).name.clone();
            let type_name = ctx
                .graph
                .in_edges(midx)
                .find(|e| ctx.graph.node(e.from).kind() == NodeKind::Type)
                .map(|e| ctx.graph.node(e.from).name.clone());
            let _ = m_kind;
            let unquoted = unquote_expr(trimmed_init);
            if unquoted.is_none()
                && trimmed_init.starts_with('{')
                && ingest_object_preview(
                    &mut local,
                    &mut global,
                    owner_file,
                    &m_name,
                    trimmed_init,
                    export_global,
                )
            {
                continue;
            }
            if unquoted.is_none()
                && is_non_constant_expr(trimmed_init)
                && extract_config_key_arg(trimmed_init).is_none()
            {
                continue;
            }
            let is_literal_val = unquoted.is_some()
                || trimmed_init.starts_with('/')
                || trimmed_init.contains("://");
            let val = unquoted.unwrap_or_else(|| trimmed_init.to_owned());
            if val.is_empty() {
                continue;
            }
            let effective_export = export_global && is_literal_val;
            if let Some(ref tname) = type_name {
                let qual = format!("{tname}.{m_name}");
                let qual_existed = owner_file.is_some_and(|f| local.contains_key(&(f, qual.clone())));
                let name_existed = owner_file.is_some_and(|f| local.contains_key(&(f, m_name.clone())));
                Self::record_with_dot_suffixes(
                    &mut local,
                    &mut global,
                    owner_file,
                    &qual,
                    &val,
                    effective_export,
                );
                if !is_literal_val && let Some(f) = owner_file {
                    if !qual_existed {
                        non_literal_locals.insert((f, qual));
                    }
                    if !name_existed {
                        non_literal_locals.insert((f, m_name));
                    }
                }
            } else {
                let name_existed = owner_file.is_some_and(|f| local.contains_key(&(f, m_name.clone())));
                Self::record_with_dot_suffixes(
                    &mut local,
                    &mut global,
                    owner_file,
                    &m_name,
                    &val,
                    effective_export,
                );
                if !is_literal_val && !name_existed && let Some(f) = owner_file {
                    non_literal_locals.insert((f, m_name));
                }
            }
        }

        let mut config_full: FxHashMap<String, String> = FxHashMap::default();
        let mut config_tail: FxHashMap<String, Option<String>> = FxHashMap::default();
        let insert_tail = |map: &mut FxHashMap<String, Option<String>>, key: &str, val: &str| {
            if key.is_empty() {
                return;
            }
            match map.get_mut(key) {
                None => {
                    map.insert(key.to_owned(), Some(val.to_owned()));
                }
                Some(slot) if slot.as_deref() != Some(val) => {
                    *slot = None;
                }
                _ => {}
            }
        };
        let mut cfg_files: Vec<NodeIdx> = ctx.scratch.config_kv.keys().copied().collect();
        cfg_files.sort_by_key(|n| n.0);
        for fidx in cfg_files {
            let Some(entries) = ctx.scratch.config_kv.get(&fidx) else {
                continue;
            };
            for e in entries {
                let low = e.key.to_ascii_lowercase();
                config_full
                    .entry(low.clone())
                    .or_insert_with(|| e.value.clone());
                let dotted = low.replace("__", ".").replace(':', ".");
                config_full
                    .entry(dotted.clone())
                    .or_insert_with(|| e.value.clone());
                let dotted_compact = dotted.replace('_', "");
                if dotted_compact != dotted {
                    config_full
                        .entry(dotted_compact.clone())
                        .or_insert_with(|| e.value.clone());
                }
                let snake = dotted_compact.replace('.', "_");
                if snake != low && snake != dotted {
                    config_full
                        .entry(snake)
                        .or_insert_with(|| e.value.clone());
                }
                if let Some(tail) = dotted.rsplit('.').next() {
                    insert_tail(&mut config_tail, tail, &e.value);
                    let tail_compact = tail.replace('_', "");
                    if tail_compact != tail {
                        insert_tail(&mut config_tail, &tail_compact, &e.value);
                    }
                }
            }
        }

        let call_proj: FxHashMap<(NodeIdx, String), Option<String>> = call_proj_slots
            .into_iter()
            .map(|(k, slot)| (k, slot.value))
            .collect();

        let mut lookup = Self {
            local,
            non_literal_locals,
            file_dirs,
            file_names,
            file_projs,
            dir_local: FxHashMap::default(),
            proj_local: FxHashMap::default(),
            global,
            url_route_globals: Vec::new(),
            call_local,
            call_proj,
            config_full,
            config_tail,
            build_rounds_ms: 0,
            build_rounds: 0,
        };

        // Multi-hop fixed-point folding across local constants, same-directory package constants,
        // same-project constants, exported constants, and config keys.
        let test_files: rustc_hash::FxHashSet<NodeIdx> = ctx
            .graph
            .collect_kind(NodeKind::File)
            .into_iter()
            .filter(|&f| matches!(ctx.graph.data(f), NodeData::File(fp) if fp.is_test))
            .collect();

        lookup.rebuild_url_route_globals();

        let t_rounds = std::time::Instant::now();
        let mut rounds_run = 0usize;
        for _ in 0..6 {
            rounds_run += 1;
            let mut changed = false;

            let local_updates: Vec<((NodeIdx, String), String)> = lookup
                .local
                .iter()
                .filter_map(|((fidx, name), val)| {
                    lookup
                        .fold_chained_value(Some(*fidx), name, val)
                        .filter(|nv| nv != val)
                        .map(|nv| ((*fidx, name.clone()), nv))
                })
                .collect();
            for (k, v) in local_updates {
                lookup.non_literal_locals.remove(&k);
                lookup.local.insert(k, v);
                changed = true;
            }

            let mut dir_slots: FxHashMap<(String, String), ScopedSlot> = FxHashMap::default();
            let mut proj_slots: FxHashMap<(NodeIdx, String), ScopedSlot> = FxHashMap::default();
            let mut local_entries: Vec<(&(NodeIdx, String), &String)> = lookup.local.iter().collect();
            local_entries.sort_by(|((fa, ka), _), ((fb, kb), _)| fa.0.cmp(&fb.0).then_with(|| ka.cmp(kb)));
            for ((fidx, name), val) in local_entries {
                if lookup.non_literal_locals.contains(&(*fidx, name.clone())) {
                    continue;
                }
                let dir = lookup.file_dirs.get(fidx).map(String::as_str).unwrap_or("");
                let fname = lookup.file_names.get(fidx).map(String::as_str).unwrap_or("");
                if !dir.is_empty() {
                    Self::record_scoped_slot(
                        &mut dir_slots,
                        (dir.to_owned(), name.clone()),
                        val,
                        dir,
                        fname,
                    );
                }
                if !test_files.contains(fidx) && let Some(&pidx) = lookup.file_projs.get(fidx) {
                    Self::record_scoped_slot(
                        &mut proj_slots,
                        (pidx, name.clone()),
                        val,
                        dir,
                        fname,
                    );
                }
            }
            let next_dir_local: FxHashMap<(String, String), Option<String>> = dir_slots
                .into_iter()
                .map(|(k, slot)| (k, slot.value))
                .collect();
            if next_dir_local != lookup.dir_local {
                lookup.dir_local = next_dir_local;
                changed = true;
            }
            let next_proj_local: FxHashMap<(NodeIdx, String), Option<String>> = proj_slots
                .into_iter()
                .map(|(k, slot)| (k, slot.value))
                .collect();
            if next_proj_local != lookup.proj_local {
                lookup.proj_local = next_proj_local;
                changed = true;
            }

            let global_updates: Vec<(String, String)> = lookup
                .global
                .iter()
                .filter_map(|(name, opt_val)| {
                    let val = opt_val.as_deref()?;
                    lookup
                        .fold_chained_value(None, name, val)
                        .filter(|nv| nv != val)
                        .map(|nv| (name.clone(), nv))
                })
                .collect();
            if !global_updates.is_empty() {
                for (k, v) in global_updates {
                    lookup.global.insert(k, Some(v));
                }
                lookup.rebuild_url_route_globals();
                changed = true;
            }

            let cfg_updates: Vec<(String, String)> = lookup
                .config_full
                .iter()
                .filter_map(|(k, v)| {
                    v.contains('{')
                        .then(|| lookup.fold_template_guarded(None, v, true, true, false, Some(k)))
                        .flatten()
                        .filter(|nv| nv != v)
                        .map(|nv| (k.clone(), nv))
                })
                .collect();
            for (k, v) in cfg_updates {
                lookup.config_full.insert(k, v);
                changed = true;
            }

            if !changed {
                break;
            }
        }
        lookup.build_rounds_ms = t_rounds.elapsed().as_millis() as u64;
        lookup.build_rounds = rounds_run;

        lookup
    }

    fn fold_chained_value(&self, owner_file: Option<NodeIdx>, key: &str, val: &str) -> Option<String> {
        let trimmed = val.trim();
        if trimmed.is_empty() || trimmed.len() > MAX_FOLDED_LEN {
            return None;
        }
        if trimmed.contains('+')
            && let Some(c) = self.fold_concat_guarded(owner_file, trimmed, false, Some(key))
        {
            return Some(c);
        }
        if trimmed.contains('{')
            && let Some(t) =
                self.fold_template_guarded(owner_file, trimmed, true, true, false, Some(key))
        {
            return Some(t);
        }
        if is_ident_expr(trimmed) && trimmed != key {
            return self
                .resolve_ident(owner_file, trimmed, true)
                .or_else(|| {
                    let leaf = key.rsplit(['.', ':']).next().unwrap_or(key).trim();
                    let nested = format!("{trimmed}.{leaf}");
                    self.resolve_ident(owner_file, &nested, true)
                })
                .filter(|v| v.len() <= MAX_FOLDED_LEN);
        }
        None
    }

    fn fold_table_expr(&self, owner_file: Option<NodeIdx>, raw: &str) -> Option<String> {
        let t = raw.trim();
        if t.contains('+') {
            self.fold_concat(owner_file, t)
        } else if t.contains('{') {
            self.fold_template(owner_file, t, false, false)
        } else if t.contains('.') || is_upper_snake_ident(t) {
            self.resolve_ident(owner_file, t, false)
        } else if let Some(f) = owner_file
            && !self.non_literal_locals.contains(&(f, t.to_owned()))
        {
            // Lowercase single-word SQL table names (`sessions`, `users`) may only fold via an
            // explicit same-file local constant, never via unrelated project/global constants.
            self.local.get(&(f, t.to_owned())).cloned()
        } else {
            None
        }
    }

    fn fold_route_segments(&self, owner_file: Option<NodeIdx>, route: &str) -> Option<String> {
        let mut changed = false;
        let mut out_segs: Vec<String> = Vec::new();
        for seg in route.trim().split('/') {
            if seg.is_empty()
                || seg.starts_with('{')
                || seg.starts_with(':')
                || seg == "*"
            {
                out_segs.push(seg.to_owned());
                continue;
            }
            // Only substitute segments that syntactically denote constant identifiers
            // (`Routes.Users` or `API_PREFIX`) — never lowercase literal REST path words
            // like `api`, `users`, or `status`.
            let eligible = is_ident_expr(seg) && (seg.contains('.') || is_upper_snake_ident(seg));
            if eligible
                && let Some(resolved) = self.resolve_ident(owner_file, seg, false)
                && is_plausible_folded_target(&resolved, seg)
                && !is_non_constant_expr(&resolved)
                && !resolved.contains(['*', '&', '<', '>', '[', ']', ' ', '"', '\'', '#'])
                && !resolved.contains("://")
                && !looks_like_unresolved_member_expr(&resolved)
            {
                out_segs.push(resolved.trim_matches('/').to_owned());
                changed = true;
                continue;
            }
            out_segs.push(seg.to_owned());
        }
        changed.then(|| out_segs.join("/"))
    }

    fn resolve_ident(
        &self,
        owner_file: Option<NodeIdx>,
        raw: &str,
        allow_config: bool,
    ) -> Option<String> {
        self.resolve_ident_opts(owner_file, raw, allow_config, false)
    }

    fn resolve_exact_qualified(&self, owner_file: Option<NodeIdx>, raw: &str) -> Option<String> {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return None;
        }
        if let Some(f) = owner_file
            && let Some(v) = self.local.get(&(f, trimmed.to_owned()))
            && !self.non_literal_locals.contains(&(f, trimmed.to_owned()))
        {
            return Some(v.clone());
        }
        if let Some(dir) = owner_file.and_then(|f| self.file_dirs.get(&f))
            && let Some(Some(v)) = self.dir_local.get(&(dir.clone(), trimmed.to_owned()))
        {
            return Some(v.clone());
        }
        if let Some(pidx) = owner_file.and_then(|f| self.file_projs.get(&f)).copied()
            && let Some(Some(v)) = self.proj_local.get(&(pidx, trimmed.to_owned()))
        {
            return Some(v.clone());
        }
        self.global.get(trimmed).and_then(|o| o.clone())
    }

    fn resolve_ident_opts(
        &self,
        owner_file: Option<NodeIdx>,
        raw: &str,
        allow_config: bool,
        allow_call_derived: bool,
    ) -> Option<String> {
        let trimmed = raw.trim().trim_start_matches('&').trim();
        if allow_config
            && let Some(cfg_key) = extract_config_key_arg(trimmed)
            && let Some(val) = self.resolve_config_key(&cfg_key)
        {
            return Some(val);
        }
        if trimmed.is_empty()
            || trimmed.contains("://")
            || trimmed.starts_with('/')
            || trimmed.contains('/')
            || trimmed.contains('?')
            || trimmed.contains(' ')
        {
            return None;
        }
        let ident = trimmed.rsplit(['.', ':']).next().unwrap_or(trimmed).trim();
        let owner_dir = owner_file.and_then(|f| self.file_dirs.get(&f));
        let owner_proj = owner_file.and_then(|f| self.file_projs.get(&f)).copied();

        let mut cur = trimmed;
        loop {
            if let Some(f) = owner_file {
                if self.non_literal_locals.contains(&(f, cur.to_owned())) {
                    return None;
                }
                if let Some(v) = self.local.get(&(f, cur.to_owned())) {
                    return Some(v.clone());
                }
            }
            if let Some(dir) = owner_dir
                && let Some(Some(v)) = self.dir_local.get(&(dir.clone(), cur.to_owned()))
            {
                return Some(v.clone());
            }
            if let Some(pidx) = owner_proj
                && let Some(Some(v)) = self.proj_local.get(&(pidx, cur.to_owned()))
            {
                return Some(v.clone());
            }
            if let Some(Some(v)) = self.global.get(cur) {
                return Some(v.clone());
            }
            match cur.split_once('.') {
                Some((_, rest)) if !rest.is_empty() => cur = rest,
                _ => break,
            }
        }
        if let Some(f) = owner_file
            && let Some(v) = self.local.get(&(f, ident.to_owned()))
            && !self.non_literal_locals.contains(&(f, ident.to_owned()))
        {
            return Some(v.clone());
        }
        if let Some(dir) = owner_dir
            && let Some(Some(v)) = self.dir_local.get(&(dir.clone(), ident.to_owned()))
        {
            return Some(v.clone());
        }
        if let Some(pidx) = owner_proj
            && let Some(Some(v)) = self.proj_local.get(&(pidx, ident.to_owned()))
        {
            return Some(v.clone());
        }
        if let Some(Some(v)) = self.global.get(ident) {
            return Some(v.clone());
        }
        if allow_config
            && let Some(hit) = self
                .resolve_config_key(trimmed)
                .or_else(|| self.resolve_config_key(ident))
        {
            return Some(hit);
        }
        if allow_call_derived {
            let call_hit = owner_file
                .and_then(|f| {
                    self.call_local
                        .get(&(f, trimmed.to_owned()))
                        .or_else(|| self.call_local.get(&(f, ident.to_owned())))
                        .cloned()
                })
                .or_else(|| {
                    owner_proj.and_then(|pidx| {
                        self.call_proj
                            .get(&(pidx, trimmed.to_owned()))
                            .and_then(|o| o.clone())
                            .or_else(|| {
                                self.call_proj
                                    .get(&(pidx, ident.to_owned()))
                                    .and_then(|o| o.clone())
                            })
                    })
                });
            if let Some(v) = call_hit {
                if allow_config
                    && let Some(cfg_v) = self.resolve_config_key(&v)
                {
                    return Some(cfg_v);
                }
                if is_ident_expr(&v)
                    && v != trimmed
                    && let Some(val) = owner_proj
                        .and_then(|pidx| self.proj_local.get(&(pidx, v.clone())))
                        .and_then(|o| o.clone())
                        .or_else(|| self.global.get(&v).and_then(|o| o.clone()))
                {
                    return Some(val);
                }
                return Some(v);
            }
        }
        self.resolve_heuristic_getter(trimmed)
    }

    fn rebuild_url_route_globals(&mut self) {
        self.url_route_globals.clear();
        for (k, v_opt) in &self.global {
            let Some(v) = v_opt.as_deref() else {
                continue;
            };
            if !(v.contains("://") || v.starts_with('/')) {
                continue;
            }
            let leaf = k.rsplit('.').next().unwrap_or(k).to_ascii_lowercase();
            self.url_route_globals.push((k.clone(), leaf, v.to_owned()));
        }
    }

    fn resolve_heuristic_getter(&self, trimmed: &str) -> Option<String> {
        if self.url_route_globals.is_empty() {
            return None;
        }
        let bare = trimmed
            .strip_suffix("()")
            .unwrap_or(trimmed)
            .rsplit(['.', ':'])
            .next()
            .unwrap_or(trimmed)
            .trim();
        let stem = strip_getter_affixes(bare, trimmed.ends_with("()"))?;
        let words = split_camel_words(stem);
        let first_word = words.first()?;
        let mut best: Option<(u8, &str, &str)> = None;
        for (k, leaf, v) in &self.url_route_globals {
            let score = if singular_plural_eq(leaf, first_word) {
                2
            } else if words
                .iter()
                .any(|w| w.len() >= 4 && singular_plural_eq(leaf, w))
            {
                1
            } else {
                0
            };
            if score > 0
                && best
                    .as_ref()
                    .is_none_or(|(bs, bk, _)| score > *bs || (score == *bs && k.as_str() < *bk))
            {
                best = Some((score, k.as_str(), v.as_str()));
            }
        }
        best.map(|(_, _, v)| v.to_owned())
    }

    fn resolve_config_key(&self, key: &str) -> Option<String> {
        let low = key.trim().to_ascii_lowercase();
        if low.is_empty() {
            return None;
        }
        let dotted = low.replace("__", ".").replace(':', ".");
        let dotted_compact = dotted.replace('_', "");
        if let Some(v) = self
            .config_full
            .get(&low)
            .or_else(|| self.config_full.get(&dotted))
            .or_else(|| self.config_full.get(&dotted_compact))
        {
            return Some(v.clone());
        }
        let tail = dotted.rsplit('.').next().unwrap_or(&dotted);
        let tail_compact = tail.replace('_', "");
        if let Some(Some(v)) = self
            .config_tail
            .get(tail)
            .or_else(|| self.config_tail.get(&tail_compact))
        {
            return Some(v.clone());
        }
        None
    }

    fn fold_expr_opts(
        &self,
        owner_file: Option<NodeIdx>,
        raw: &str,
        allow_call_derived: bool,
    ) -> Option<String> {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return None;
        }
        if let Some(concat) = self.fold_concat_opts(owner_file, trimmed, allow_call_derived) {
            return Some(concat);
        }
        if let Some(inner) = unquote_expr(trimmed) {
            return inner
                .contains('{')
                .then(|| self.fold_template_opts(owner_file, &inner, true, true, allow_call_derived))
                .flatten();
        }
        if trimmed.contains('{') {
            return self.fold_template_opts(owner_file, trimmed, true, true, allow_call_derived);
        }
        self.resolve_ident_opts(owner_file, trimmed, true, allow_call_derived)
    }

    fn fold_concat(&self, owner_file: Option<NodeIdx>, raw: &str) -> Option<String> {
        self.fold_concat_opts(owner_file, raw, false)
    }

    fn fold_concat_opts(
        &self,
        owner_file: Option<NodeIdx>,
        raw: &str,
        allow_call_derived: bool,
    ) -> Option<String> {
        self.fold_concat_guarded(owner_file, raw, allow_call_derived, None)
    }

    fn fold_concat_guarded(
        &self,
        owner_file: Option<NodeIdx>,
        raw: &str,
        allow_call_derived: bool,
        self_key: Option<&str>,
    ) -> Option<String> {
        if raw.len() > MAX_FOLDED_LEN {
            return None;
        }
        let parts = split_top_level_plus(raw);
        if parts.len() < 2 {
            return None;
        }
        let mut forbidden: FxHashSet<String> = FxHashSet::default();
        if let Some(k) = self_key {
            insert_key_variants(&mut forbidden, k);
        }
        let mut out = String::new();
        let mut any_const = false;
        for part in parts {
            let p = part.trim();
            if p.is_empty() {
                return None;
            }
            if let Some(lit) = unquote_expr(p) {
                if lit.contains('{') {
                    if let Some(folded) = self.fold_template_guarded(
                        owner_file,
                        &lit,
                        false,
                        false,
                        allow_call_derived,
                        self_key,
                    ) {
                        if out.len() + folded.len() > MAX_FOLDED_LEN {
                            return None;
                        }
                        out.push_str(&folded);
                        any_const = true;
                    } else {
                        if out.len() + lit.len() > MAX_FOLDED_LEN {
                            return None;
                        }
                        out.push_str(&lit);
                    }
                } else {
                    if out.len() + lit.len() > MAX_FOLDED_LEN {
                        return None;
                    }
                    out.push_str(&lit);
                }
            } else {
                if is_forbidden_expr(p, &forbidden) {
                    return None;
                }
                let val = self.resolve_ident_opts(owner_file, p, true, allow_call_derived)?;
                if split_top_level_plus(&val).len() >= 2 {
                    return None;
                }
                if out.len() + val.len() > MAX_FOLDED_LEN {
                    return None;
                }
                out.push_str(&val);
                any_const = true;
            }
        }
        (any_const && !out.is_empty()).then_some(out)
    }

    fn fold_template(
        &self,
        owner_file: Option<NodeIdx>,
        text: &str,
        require_all: bool,
        allow_bare_config: bool,
    ) -> Option<String> {
        self.fold_template_opts(owner_file, text, require_all, allow_bare_config, false)
    }

    fn fold_template_opts(
        &self,
        owner_file: Option<NodeIdx>,
        text: &str,
        require_all: bool,
        allow_bare_config: bool,
        allow_call_derived: bool,
    ) -> Option<String> {
        self.fold_template_guarded(
            owner_file,
            text,
            require_all,
            allow_bare_config,
            allow_call_derived,
            None,
        )
    }

    fn fold_template_guarded(
        &self,
        owner_file: Option<NodeIdx>,
        text: &str,
        require_all: bool,
        allow_bare_config: bool,
        allow_call_derived: bool,
        self_key: Option<&str>,
    ) -> Option<String> {
        if text.len() > MAX_FOLDED_LEN {
            return None;
        }
        let mut forbidden: FxHashSet<String> = FxHashSet::default();
        if let Some(k) = self_key {
            insert_key_variants(&mut forbidden, k);
        }
        let mut cur = text.to_owned();
        let mut any = false;
        for _ in 0..3 {
            if !cur.contains('{') {
                break;
            }
            match self.fold_template_once_guarded(
                owner_file,
                &cur,
                require_all,
                allow_bare_config,
                allow_call_derived,
                &forbidden,
            ) {
                TemplateStep::NoChange => break,
                TemplateStep::CycleOrOverflow => return None,
                TemplateStep::Expanded {
                    text: next,
                    expanded_keys,
                } => {
                    if next == cur {
                        break;
                    }
                    forbidden.extend(expanded_keys);
                    cur = next;
                    any = true;
                }
            }
        }
        any.then_some(cur)
    }

    fn fold_template_once_guarded(
        &self,
        owner_file: Option<NodeIdx>,
        text: &str,
        require_all: bool,
        allow_bare_config: bool,
        allow_call_derived: bool,
        forbidden: &FxHashSet<String>,
    ) -> TemplateStep {
        if !text.contains('{') || text.len() > MAX_FOLDED_LEN {
            return TemplateStep::NoChange;
        }
        let bytes = text.as_bytes();
        let len = bytes.len();
        let mut out = String::with_capacity(len);
        let mut i = 0;
        let mut resolved_any = false;
        let mut expanded_keys: FxHashSet<String> = FxHashSet::default();

        while i < len {
            let is_dollar = bytes[i] == b'$' && i + 1 < len && bytes[i + 1] == b'{';
            let is_brace = bytes[i] == b'{';
            if is_brace && i + 1 < len && bytes[i + 1] == b'{' {
                if out.len() + 2 > MAX_FOLDED_LEN {
                    return TemplateStep::CycleOrOverflow;
                }
                out.push_str("{{");
                i += 2;
                continue;
            }
            if is_dollar || is_brace {
                let expr_start = if is_dollar { i + 2 } else { i + 1 };
                if let Some(rel_close) = text[expr_start..].find('}') {
                    let close = expr_start + rel_close;
                    let expr = text[expr_start..close].trim();
                    if is_forbidden_expr(expr, forbidden) {
                        return TemplateStep::CycleOrOverflow;
                    }
                    let val = self.resolve_ident_opts(
                        owner_file,
                        expr,
                        is_dollar || allow_bare_config,
                        allow_call_derived,
                    );
                    if let Some(v) = val {
                        if out.len() + v.len() > MAX_FOLDED_LEN {
                            return TemplateStep::CycleOrOverflow;
                        }
                        out.push_str(&v);
                        insert_key_variants(&mut expanded_keys, expr);
                        resolved_any = true;
                        i = close + 1;
                        continue;
                    }
                    if require_all {
                        return TemplateStep::NoChange;
                    }
                    let raw_span = &text[i..=close];
                    if out.len() + raw_span.len() > MAX_FOLDED_LEN {
                        return TemplateStep::CycleOrOverflow;
                    }
                    out.push_str(raw_span);
                    i = close + 1;
                    continue;
                }
            }
            let Some(ch) = text[i..].chars().next() else {
                break;
            };
            if out.len() + ch.len_utf8() > MAX_FOLDED_LEN {
                return TemplateStep::CycleOrOverflow;
            }
            out.push(ch);
            i += ch.len_utf8();
        }

        if resolved_any {
            TemplateStep::Expanded {
                text: out,
                expanded_keys,
            }
        } else {
            TemplateStep::NoChange
        }
    }
}

enum TemplateStep {
    NoChange,
    CycleOrOverflow,
    Expanded {
        text: String,
        expanded_keys: FxHashSet<String>,
    },
}

fn insert_key_variants(set: &mut FxHashSet<String>, key: &str) {
    let t = key.trim();
    if !t.is_empty() {
        set.insert(t.to_owned());
    }
}

fn is_forbidden_expr(expr: &str, forbidden: &FxHashSet<String>) -> bool {
    let t = expr.trim();
    !t.is_empty() && forbidden.contains(t)
}

fn strip_getter_affixes(bare: &str, is_call: bool) -> Option<&str> {
    let rest = bare
        .strip_prefix("get")
        .or_else(|| bare.strip_prefix("fetch"))
        .or_else(|| bare.strip_prefix("build"))?;
    let stem = rest
        .strip_suffix("BaseUrl")
        .or_else(|| rest.strip_suffix("ApiUrl"))
        .or_else(|| rest.strip_suffix("Endpoint"))
        .or_else(|| rest.strip_suffix("Url"))
        .or_else(|| rest.strip_suffix("Uri"))
        .unwrap_or(rest);
    (!stem.is_empty() && (is_call || stem != rest)).then_some(stem)
}

fn singular_plural_eq(a: &str, b: &str) -> bool {
    a == b || a.strip_suffix('s') == Some(b) || b.strip_suffix('s') == Some(a)
}

fn split_camel_words(s: &str) -> Vec<String> {
    let mut words = Vec::new();
    let mut cur = String::new();
    for ch in s.chars() {
        if ch.is_ascii_uppercase() && !cur.is_empty() {
            words.push(cur.to_ascii_lowercase());
            cur.clear();
        }
        if ch.is_ascii_alphanumeric() {
            cur.push(ch);
        } else if !cur.is_empty() {
            words.push(cur.to_ascii_lowercase());
            cur.clear();
        }
    }
    if !cur.is_empty() {
        words.push(cur.to_ascii_lowercase());
    }
    words
}

fn ingest_destructured_binding(
    local: &mut FxHashMap<(NodeIdx, String), String>,
    fidx: NodeIdx,
    raw_pattern: &str,
    raw_value: &str,
) -> bool {
    let pat = raw_pattern.trim();
    let Some(inner) = pat.strip_prefix('{').and_then(|s| s.strip_suffix('}')) else {
        return false;
    };
    let mut base = raw_value.trim();
    if let Some(unwrapped) = base.strip_prefix('{').and_then(|s| s.strip_suffix('}'))
        && !unwrapped.contains(':')
        && !unwrapped.contains(' ')
    {
        base = unwrapped.trim();
    }
    if base.is_empty() || !is_ident_expr(base) {
        return false;
    }
    let mut added = false;
    for part in inner.split(',') {
        let item = part.trim();
        if item.is_empty() {
            continue;
        }
        let (prop, local_name) = match item.split_once(':') {
            Some((k, v)) => (k.trim(), v.trim()),
            None => (item, item),
        };
        if !prop.is_empty() && !local_name.is_empty() {
            let prop_clean = prop.split('=').next().unwrap_or(prop).trim();
            let local_clean = local_name.split('=').next().unwrap_or(local_name).trim();
            if is_ident_expr(prop_clean) && is_ident_expr(local_clean) {
                local.insert(
                    (fidx, local_clean.to_owned()),
                    format!("{{{base}.{prop_clean}}}"),
                );
                added = true;
            }
        }
    }
    added
}

fn is_non_constant_expr(raw: &str) -> bool {
    raw.contains('(') || raw.contains(')') || raw.contains("=>") || raw.contains('\n')
}

fn ingest_object_preview(
    local: &mut FxHashMap<(NodeIdx, String), String>,
    global: &mut FxHashMap<String, Option<String>>,
    fidx: Option<NodeIdx>,
    root_name: &str,
    raw: &str,
    export_global: bool,
) -> bool {
    let trimmed = raw
        .trim()
        .strip_suffix("as const")
        .unwrap_or(raw.trim())
        .trim();
    let Some(inner) = trimmed.strip_prefix('{').and_then(|s| s.strip_suffix('}')) else {
        return false;
    };
    let mut stack: Vec<String> = vec![root_name.to_owned()];
    let mut added = false;
    let mut i = 0usize;
    let bytes = inner.as_bytes();
    while i < bytes.len() {
        while i < bytes.len() && (bytes[i].is_ascii_whitespace() || bytes[i] == b',') {
            i += 1;
        }
        if i >= bytes.len() {
            break;
        }
        if bytes[i] == b'}' {
            if stack.len() > 1 {
                stack.pop();
            }
            i += 1;
            continue;
        }
        let k_start = i;
        while i < bytes.len() && bytes[i] != b':' && bytes[i] != b'}' {
            i += 1;
        }
        if i >= bytes.len() || bytes[i] != b':' {
            break;
        }
        let key = inner[k_start..i]
            .trim()
            .trim_matches(|c| matches!(c, '"' | '\''));
        i += 1;
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= bytes.len() || key.is_empty() {
            break;
        }
        if bytes[i] == b'{' {
            stack.push(key.to_owned());
            i += 1;
        } else if matches!(bytes[i], b'"' | b'\'' | b'`') {
            let q = bytes[i];
            i += 1;
            let v_start = i;
            while i < bytes.len() && bytes[i] != q {
                if bytes[i] == b'\\' && i + 1 < bytes.len() {
                    i += 2;
                } else {
                    i += 1;
                }
            }
            let val = &inner[v_start..i];
            if i < bytes.len() {
                i += 1;
            }
            let full_key = format!("{}.{key}", stack.join("."));
            ConstLookup::record_with_dot_suffixes(local, global, fidx, &full_key, val, export_global);
            added = true;
        } else {
            let v_start = i;
            let mut in_quote: Option<u8> = None;
            while i < bytes.len() {
                let b = bytes[i];
                if let Some(q) = in_quote {
                    if b == b'\\' && i + 1 < bytes.len() {
                        i += 2;
                        continue;
                    }
                    if b == q {
                        in_quote = None;
                    }
                    i += 1;
                    continue;
                }
                if matches!(b, b'"' | b'\'' | b'`') {
                    in_quote = Some(b);
                    i += 1;
                    continue;
                }
                if b == b',' || b == b'}' {
                    break;
                }
                i += 1;
            }
            let raw_expr = inner[v_start..i].trim();
            if !raw_expr.is_empty()
                && !matches!(raw_expr, "true" | "false" | "null" | "undefined")
                && !raw_expr.contains("=>")
                && !raw_expr.contains('(')
                && (raw_expr.contains('+') || is_ident_expr(raw_expr))
            {
                let full_key = format!("{}.{key}", stack.join("."));
                ConstLookup::record_with_dot_suffixes(local, global, fidx, &full_key, raw_expr, export_global);
                added = true;
            }
        }
    }
    added
}

fn extract_config_key_arg(raw: &str) -> Option<String> {
    let open_close = if let Some(rest) = raw.strip_suffix(')') {
        rest.rsplit_once('(')
    } else if let Some(rest) = raw.strip_suffix(']') {
        rest.rsplit_once('[')
    } else {
        None
    };
    let (prefix, arg) = open_close?;
    let arg_trimmed = arg.trim();
    if arg_trimmed.contains(',') || prefix.contains('(') {
        return None;
    }
    unquote_expr(arg_trimmed).filter(|k| !k.is_empty() && !k.contains(' '))
}

fn is_ident_expr(s: &str) -> bool {
    let mut chars = s.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    (first.is_ascii_alphabetic() || first == '_' || first == '$')
        && chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '$' | '.'))
}

pub(crate) fn unwrap_single_placeholder(raw: &str) -> Option<&str> {
    let t = raw.trim();
    let inner = t.strip_prefix('{')?.strip_suffix('}')?.trim();
    if !inner.is_empty() && !inner.contains(['{', '}']) {
        Some(inner)
    } else {
        None
    }
}

fn file_language(graph: &WorkGraph, owner_file: Option<NodeIdx>) -> Option<&str> {
    let fidx = owner_file?;
    match graph.data(fidx) {
        NodeData::File(fp) => fp.language.as_deref(),
        _ => None,
    }
}

/// Evaluates standard language-spec type-name reflection expressions when the prefix
/// is an actual declared `Type` node in the workspace graph:
/// - ECMAScript / TypeScript `Function.prototype.name`: `MyJob.name` -> `"MyJob"`
/// - Python PEP 3155 `__name__`: `MyJob.__name__` -> `"MyJob"`
pub(crate) fn resolve_type_name_reflection<'a>(
    raw: &'a str,
    lang: Option<&str>,
    declared_types: &FxHashSet<String>,
) -> Option<&'a str> {
    let trimmed = raw.trim();
    let prefix = match lang {
        Some("python") => trimmed.strip_suffix(".__name__")?,
        Some("typescript" | "javascript" | "tsx" | "jsx") | None => trimmed
            .strip_suffix(".name")
            .or_else(|| trimmed.strip_suffix(".__name__"))?,
        _ => return None,
    };
    if !prefix.is_empty() && !prefix.contains('.') && declared_types.contains(prefix) {
        Some(prefix)
    } else {
        None
    }
}

fn is_plausible_folded_target(val: &str, original: &str) -> bool {
    let low = val.trim().to_ascii_lowercase();
    !low.is_empty()
        && val != original
        && !matches!(
            low.as_str(),
            "true" | "false" | "null" | "undefined" | "placeholder"
        )
        && !low.chars().all(|c| c.is_ascii_digit() || c == '.')
}

fn camel_to_upper_snake(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 4);
    for (idx, ch) in s.chars().enumerate() {
        if ch.is_ascii_uppercase() && idx > 0 {
            out.push('_');
        }
        out.push(ch.to_ascii_uppercase());
    }
    out
}

fn split_top_level_plus(raw: &str) -> Vec<&str> {
    let mut parts = Vec::new();
    let bytes = raw.as_bytes();
    let mut start = 0;
    let mut i = 0;
    let mut quote: Option<u8> = None;
    let mut depth: u32 = 0;

    while i < bytes.len() {
        let b = bytes[i];
        if let Some(q) = quote {
            if b == b'\\' && q != b'`' && i + 1 < bytes.len() {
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
            b'(' | b'[' | b'{' => depth += 1,
            b')' | b']' | b'}' => depth = depth.saturating_sub(1),
            b'+' if depth == 0 => {
                parts.push(&raw[start..i]);
                start = i + 1;
            }
            _ => {}
        }
        i += 1;
    }
    if start <= raw.len() {
        parts.push(&raw[start..]);
    }
    parts
}

fn unquote_expr(raw: &str) -> Option<String> {
    let t = raw.trim();
    let b = t.as_bytes();
    let n = b.len();
    if n < 2 {
        return None;
    }
    if n >= 6 && b[..3] == *b"\"\"\"" && b[n - 3..] == *b"\"\"\"" {
        return Some(t[3..n - 3].trim_matches(|c| c == '\r' || c == '\n').to_owned());
    }
    if n >= 5 && b[..3] == *b"r#\"" && b[n - 2..] == *b"\"#" {
        return Some(t[3..n - 2].to_owned());
    }
    if n >= 3 && b[0] == b'r' && b[1] == b'"' && b[n - 1] == b'"' {
        return Some(t[2..n - 1].to_owned());
    }
    let verbatim_start = if n >= 4
        && matches!((b[0], b[1]), (b'$', b'@') | (b'@', b'$'))
        && b[2] == b'"'
        && b[n - 1] == b'"'
    {
        Some(3)
    } else if n >= 3 && b[0] == b'@' && b[1] == b'"' && b[n - 1] == b'"' {
        Some(2)
    } else {
        None
    };
    if let Some(start) = verbatim_start {
        return Some(t[start..n - 1].replace("\"\"", "\""));
    }
    let body = if matches!(b[0], b'$' | b'f' | b'F') && matches!(b[1], b'"' | b'\'') {
        &t[1..]
    } else {
        t
    };
    let bytes = body.as_bytes();
    let first = bytes[0];
    let last = *bytes.last()?;
    if bytes.len() >= 2 && first == last {
        let inner = &body[1..body.len() - 1];
        return match first {
            b'`' => Some(inner.chars().filter(|&c| c != '\r').collect()),
            b'"' | b'\'' => Some(unescape_quoted(inner)),
            _ => None,
        };
    }
    None
}

fn unescape_quoted(inner: &str) -> String {
    if !inner.contains('\\') {
        return inner.to_owned();
    }
    let mut out = String::with_capacity(inner.len());
    let mut chars = inner.chars();
    while let Some(c) = chars.next() {
        if c == '\\' {
            match chars.next() {
                Some('n') => out.push('\n'),
                Some('r') => out.push('\r'),
                Some('t') => out.push('\t'),
                Some('"') => out.push('"'),
                Some('\'') => out.push('\''),
                Some('\\') => out.push('\\'),
                Some(other) => {
                    out.push('\\');
                    out.push(other);
                }
                None => out.push('\\'),
            }
        } else {
            out.push(c);
        }
    }
    out
}

fn extract_host(url: &str) -> Option<String> {
    let rest = url
        .strip_prefix("https://")
        .or_else(|| url.strip_prefix("http://"))?;
    let host = rest.split(['/', '?', '#']).next()?;
    (!host.is_empty()).then(|| host.to_owned())
}

fn extract_slug_prefix(val: &str) -> Option<String> {
    let trimmed = val.trim();
    if trimmed.starts_with('/') || trimmed.contains("://") {
        return None;
    }
    let (prefix, rest) = trimmed.split_once('/')?;
    if prefix.len() < 2
        || rest.is_empty()
        || !prefix
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b':'))
    {
        return None;
    }
    Some(prefix.to_owned())
}

fn is_upper_snake_ident(s: &str) -> bool {
    s.len() >= 2
        && s.bytes()
            .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_')
        && s.bytes().any(|b| b.is_ascii_uppercase())
}

fn looks_like_unresolved_member_expr(s: &str) -> bool {
    let t = s.trim();
    t.contains('.')
        && !t.contains('/')
        && t.split('.').all(|part| {
            !part.is_empty()
                && part
                    .bytes()
                    .next()
                    .is_some_and(|b| b.is_ascii_alphabetic() || b == b'_')
                && part
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'_')
        })
}

fn is_url_or_route_value(v: &str) -> bool {
    let t = v.trim();
    t.starts_with('/') || t.contains("://")
}

fn is_sibling_variant_file(dir_a: &str, fname_a: &str, dir_b: &str, fname_b: &str) -> bool {
    if dir_a != dir_b || fname_a.is_empty() || fname_b.is_empty() {
        return false;
    }
    let stem_a = fname_a.split('.').next().unwrap_or("");
    let stem_b = fname_b.split('.').next().unwrap_or("");
    !stem_a.is_empty() && stem_a == stem_b
}

fn prefer_variant_candidate(val: &str, fname: &str, existing: &str, existing_fname: &str) -> bool {
    let dots_new = fname.bytes().filter(|&b| b == b'.').count();
    let dots_old = existing_fname.bytes().filter(|&b| b == b'.').count();
    if dots_new != dots_old {
        return dots_new < dots_old;
    }
    let new_abs = val.contains("://");
    let old_abs = existing.contains("://");
    if new_abs != old_abs {
        return new_abs;
    }
    fname < existing_fname
}

#[cfg(test)]
mod tests {
    use ce_ontology::{
        CallLiteralRole, EndpointProps, EndpointProtocol, EndpointVerb, ExternalServiceProps,
        FileProps, FunctionProps, GraphNode, NodeData, ProjectProps, TopicProps,
    };
    use ce_parser_sdk::ParserRegistry;

    use super::*;
    use crate::graph::scratch::{AnalysisScratch, CallSliceSignal, ConfigEntry, ConstEntry};
    use crate::graph::WorkGraph;
    use crate::options::IndexOptions;
    use crate::semantics::SemanticsRegistry;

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
        ConstantsPass.run(&mut ctx)
    }

    #[test]
    fn folds_concatenation_and_template_call_slices() {
        let mut g = WorkGraph::new();
        let (fidx, _) = g.add_node_or_get(GraphNode::new(
            "file:src/api.ts",
            "api.ts",
            NodeData::File(FileProps::default()),
        ));
        let (fn_idx, _) = g.add_node_or_get(GraphNode::new(
            "fn:fetchOrders",
            "fetchOrders",
            NodeData::Function(FunctionProps::default()),
        ));
        g.set_owner(fn_idx, Some(fidx), None, 0);

        let mut scratch = AnalysisScratch::default();
        scratch.const_tables.insert(
            fidx,
            vec![
                ConstEntry {
                    name: "API_BASE".into(),
                    value: "https://api.example.com".into(),
                    is_exported: true,
                    is_call_derived: false,
                },
                ConstEntry {
                    name: "API_VER".into(),
                    value: "v2".into(),
                    is_exported: false,
                    is_call_derived: false,
                },
            ],
        );
        scratch.config_kv.insert(
            fidx,
            vec![ConfigEntry {
                key: "services.billing.path".into(),
                value: "/billing".into(),
                line: 1,
            }],
        );
        scratch.call_slices.push(CallSliceSignal {
            caller: fn_idx,
            callee_name: "fetch".into(),
            receiver: None,
            arg_index: 0,
            raw_expr: "API_BASE + \"/orders\"".into(),
            resolved_value: None,
            role: CallLiteralRole::Business,
            line: 10,
        });
        scratch.call_slices.push(CallSliceSignal {
            caller: fn_idx,
            callee_name: "fetch".into(),
            receiver: None,
            arg_index: 0,
            raw_expr: "`${API_BASE}/${API_VER}/items`".into(),
            resolved_value: Some("${API_BASE}/${API_VER}/items".into()),
            role: CallLiteralRole::Business,
            line: 11,
        });
        scratch.call_slices.push(CallSliceSignal {
            caller: fn_idx,
            callee_name: "fetch".into(),
            receiver: None,
            arg_index: 0,
            raw_expr: "`${API_BASE}/${UNKNOWN}`".into(),
            resolved_value: None,
            role: CallLiteralRole::Business,
            line: 12,
        });
        scratch.call_slices.push(CallSliceSignal {
            caller: fn_idx,
            callee_name: "get".into(),
            receiver: None,
            arg_index: 0,
            raw_expr: "$\"{API_BASE}{services.billing.path}\"".into(),
            resolved_value: None,
            role: CallLiteralRole::Business,
            line: 13,
        });

        let stats = run_pass(&mut g, &mut scratch);
        assert_eq!(stats.refs_resolved, 3);
        assert_eq!(
            scratch.call_slices[0].resolved_value.as_deref(),
            Some("https://api.example.com/orders")
        );
        assert_eq!(
            scratch.call_slices[1].resolved_value.as_deref(),
            Some("https://api.example.com/v2/items")
        );
        assert_eq!(scratch.call_slices[2].resolved_value, None);
        assert_eq!(
            scratch.call_slices[3].resolved_value.as_deref(),
            Some("https://api.example.com/billing")
        );
    }

    #[test]
    fn folds_endpoint_route_prefix_and_external_service_targets_preserving_params() {
        let mut g = WorkGraph::new();
        let (pidx, _) = g.add_node_or_get(GraphNode::new(
            "proj:app",
            "app",
            NodeData::Project(ProjectProps::default()),
        ));
        let (fidx, _) = g.add_node_or_get(GraphNode::new(
            "file:src/ctrl.cs",
            "ctrl.cs",
            NodeData::File(FileProps::default()),
        ));
        let (ep_idx, _) = g.add_node_or_get(GraphNode::new(
            "ep:app:GET:/{API_PREFIX}/orders/{id}",
            "GET:/{API_PREFIX}/orders/{id}",
            NodeData::Endpoint(EndpointProps {
                protocol: EndpointProtocol::Rest,
                http_method: EndpointVerb::Get,
                route: "/{API_PREFIX}/orders/{id}".into(),
                project_name: Some("app".into()),
                ..Default::default()
            }),
        ));
        g.set_owner(ep_idx, Some(fidx), Some(pidx), 0);

        let (ext_idx, _) = g.add_node_or_get(GraphNode::new(
            "ext:app:raw@5",
            "${BILLING_HOST}/invoices",
            NodeData::ExternalService(ExternalServiceProps {
                target: "${BILLING_HOST}/invoices".into(),
                target_kind: TargetRefKind::TemplateExpr,
                ..Default::default()
            }),
        ));
        g.set_owner(ext_idx, Some(fidx), Some(pidx), 0);

        // Concrete URL ending in `.dev` must never be folded even when `dev = "true"` exists in config.
        let (concrete_ext_idx, _) = g.add_node_or_get(GraphNode::new(
            "ext:app:workers-dev",
            "app.workers.dev",
            NodeData::ExternalService(ExternalServiceProps {
                target: "https://app.workers.dev".into(),
                target_kind: TargetRefKind::Concrete,
                service_name: Some("app.workers.dev".into()),
                ..Default::default()
            }),
        ));
        g.set_owner(concrete_ext_idx, Some(fidx), Some(pidx), 0);

        let (topic_idx, _) = g.add_node_or_get(GraphNode::new(
            "topic:${kafka.orders.topic}",
            "${kafka.orders.topic}",
            NodeData::Topic(TopicProps {
                channel: Some("${kafka.orders.topic}".into()),
                target_kind: TargetRefKind::TemplateExpr,
                ..Default::default()
            }),
        ));
        g.set_owner(topic_idx, Some(fidx), Some(pidx), 0);

        let mut scratch = AnalysisScratch::default();
        scratch.const_tables.insert(
            fidx,
            vec![ConstEntry {
                name: "API_PREFIX".into(),
                value: "v1".into(),
                is_exported: true,
                is_call_derived: false,
            }],
        );
        scratch.config_kv.insert(
            fidx,
            vec![
                ConfigEntry {
                    key: "BILLING_HOST".into(),
                    value: "https://billing.internal".into(),
                    line: 1,
                },
                ConfigEntry {
                    key: "kafka.orders.topic".into(),
                    value: "orders.created".into(),
                    line: 2,
                },
                ConfigEntry {
                    key: "flags.dev".into(),
                    value: "true".into(),
                    line: 3,
                },
            ],
        );

        let stats = run_pass(&mut g, &mut scratch);
        assert_eq!(stats.refs_resolved, 3);
        if let NodeData::Endpoint(ep) = g.data(ep_idx) {
            assert_eq!(ep.route, "/v1/orders/{id}");
        } else {
            panic!("expected Endpoint");
        }
        assert_eq!(g.get_by_id("ep:app:GET:/v1/orders/{id}"), Some(ep_idx));

        if let NodeData::ExternalService(es) = g.data(ext_idx) {
            assert_eq!(es.target, "https://billing.internal/invoices");
            assert_eq!(es.target_kind, TargetRefKind::Concrete);
            assert_eq!(es.service_name.as_deref(), Some("billing.internal"));
        } else {
            panic!("expected ExternalService");
        }
        if let NodeData::ExternalService(es) = g.data(concrete_ext_idx) {
            assert_eq!(es.target, "https://app.workers.dev");
            assert_eq!(g.node(concrete_ext_idx).name, "app.workers.dev");
        } else {
            panic!("expected concrete ExternalService");
        }

        if let NodeData::Topic(tp) = g.data(topic_idx) {
            assert_eq!(tp.channel.as_deref(), Some("orders.created"));
            assert_eq!(tp.target_kind, TargetRefKind::Concrete);
        } else {
            panic!("expected Topic");
        }
        assert_eq!(g.get_by_id("topic:orders.created"), Some(topic_idx));
    }

    #[test]
    fn constants_pass_guards_against_recursive_and_exponential_templates() {
        let mut g = WorkGraph::new();
        let (pidx, _) = g.add_node_or_get(GraphNode::new(
            "proj:app",
            "app",
            NodeData::Project(ProjectProps::default()),
        ));
        let (fidx, _) = g.add_node_or_get(GraphNode::new(
            "file:src/consts.ts",
            "consts.ts",
            NodeData::File(FileProps::default()),
        ));
        g.set_owner(fidx, None, Some(pidx), 0);

        let (ext_idx, _) = g.add_node_or_get(GraphNode::new(
            "ext:app:safe",
            "${SAFE_HOST}/v1",
            NodeData::ExternalService(ExternalServiceProps {
                target: "${SAFE_HOST}/v1".into(),
                target_kind: TargetRefKind::TemplateExpr,
                ..Default::default()
            }),
        ));
        g.set_owner(ext_idx, Some(fidx), Some(pidx), 0);

        let mut scratch = AnalysisScratch::default();
        let mut entries = vec![
            // Direct self-recursion
            ConstEntry {
                name: "SELF_LOOP".into(),
                value: "${SELF_LOOP}_${SELF_LOOP}".into(),
                is_exported: true,
                is_call_derived: false,
            },
            // Mutual recursion (2-cycle)
            ConstEntry {
                name: "PING".into(),
                value: "${PONG}_${PONG}".into(),
                is_exported: true,
                is_call_derived: false,
            },
            ConstEntry {
                name: "PONG".into(),
                value: "${PING}_${PING}".into(),
                is_exported: true,
                is_call_derived: false,
            },
            // Self-referential concat
            ConstEntry {
                name: "CAT_LOOP".into(),
                value: "CAT_LOOP + \"/\" + CAT_LOOP".into(),
                is_exported: true,
                is_call_derived: false,
            },
            // Legitimate repeated sibling placeholder must still fold
            ConstEntry {
                name: "HOST_PART".into(),
                value: "api".into(),
                is_exported: true,
                is_call_derived: false,
            },
            ConstEntry {
                name: "SAFE_HOST".into(),
                value: "https://${HOST_PART}.${HOST_PART}.example.com".into(),
                is_exported: true,
                is_call_derived: false,
            },
        ];
        // Non-cyclic exponential DAG ("billion laughs")
        entries.push(ConstEntry {
            name: "B0".into(),
            value: "0123456789abcdef".into(),
            is_exported: true,
            is_call_derived: false,
        });
        for i in 1..=16 {
            entries.push(ConstEntry {
                name: format!("B{i}"),
                value: format!("${{B{prev}}}${{B{prev}}}", prev = i - 1),
                is_exported: true,
                is_call_derived: false,
            });
        }
        scratch.const_tables.insert(fidx, entries);

        let stats = run_pass(&mut g, &mut scratch);
        assert_eq!(stats.refs_resolved, 1);
        if let NodeData::ExternalService(es) = g.data(ext_idx) {
            assert_eq!(es.target, "https://api.api.example.com/v1");
            assert_eq!(es.target_kind, TargetRefKind::Concrete);
        } else {
            panic!("expected ExternalService");
        }
    }

    #[test]
    fn prunes_unresolved_template_topic_placeholders_but_keeps_concrete_topics() {
        let mut g = WorkGraph::new();
        let mut scratch = AnalysisScratch::default();
        let (fidx, _) = g.add_node_or_get(GraphNode::new(
            "file:src/mq.ts",
            "mq.ts",
            NodeData::File(FileProps::default()),
        ));
        let (tpl_idx, _) = g.add_node_or_get(GraphNode::new(
            "ws:top:rabbitmq:{this.options.queue}",
            "{this.options.queue}",
            NodeData::Topic(TopicProps {
                channel: Some("{this.options.queue}".into()),
                target_kind: TargetRefKind::TemplateExpr,
                ..Default::default()
            }),
        ));
        g.set_owner(tpl_idx, Some(fidx), None, 0);

        let (dbl_idx, _) = g.add_node_or_get(GraphNode::new(
            "ws:top:pubsub:{{AllEventBusActionsEnum.CONFIG_UPDATE}}",
            "{{AllEventBusActionsEnum.CONFIG_UPDATE}}",
            NodeData::Topic(TopicProps {
                channel: Some("{{AllEventBusActionsEnum.CONFIG_UPDATE}}".into()),
                target_kind: TargetRefKind::Concrete,
                ..Default::default()
            }),
        ));
        g.set_owner(dbl_idx, Some(fidx), None, 0);

        let (ok_idx, _) = g.add_node_or_get(GraphNode::new(
            "ws:top:kafka:orders.created",
            "orders.created",
            NodeData::Topic(TopicProps {
                channel: Some("orders.created".into()),
                target_kind: TargetRefKind::Concrete,
                ..Default::default()
            }),
        ));
        g.set_owner(ok_idx, Some(fidx), None, 0);

        let stats = run_pass(&mut g, &mut scratch);
        assert!(stats.nodes_pruned >= 2);
        assert!(!g.is_alive(tpl_idx), "{{this.options.queue}} must be pruned");
        assert!(!g.is_alive(dbl_idx), "{{{{...}}}} template must be pruned");
        assert!(g.is_alive(ok_idx), "concrete topic must remain");
    }

    #[test]
    fn ecmascript_type_name_reflection_and_destructured_type_annotation_guard() {
        let mut g = WorkGraph::new();
        let mut scratch = AnalysisScratch::default();
        let (fidx, _) = g.add_node_or_get(GraphNode::new(
            "file:src/service.ts",
            "service.ts",
            NodeData::File(FileProps {
                language: Some("typescript".into()),
                ..Default::default()
            }),
        ));
        let (job_ty, _) = g.add_node_or_get(GraphNode::new(
            "type:CreateWebhookJob",
            "CreateWebhookJob",
            NodeData::Type(ce_ontology::TypeProps::default()),
        ));
        g.set_owner(job_ty, Some(fidx), None, 0);

        let (pub_fn, _) = g.add_node_or_get(GraphNode::new(
            "fn:Svc.enqueue",
            "enqueue",
            NodeData::Function(ce_ontology::FunctionProps::default()),
        ));
        g.set_owner(pub_fn, Some(fidx), None, 0);

        // Inline TS destructured type annotation garbage + real destructured binding `{ name } = member`
        scratch.var_bindings.push(crate::graph::scratch::VarBinding {
            scope: pub_fn,
            var_name: "{ isEnabled, name }".into(),
            type_name: "boolean;\n  }".into(),
        });
        scratch.var_bindings.push(crate::graph::scratch::VarBinding {
            scope: pub_fn,
            var_name: "{ name }".into(),
            type_name: "workspaceMember".into(),
        });

        // 1. Declared class reflection `CreateWebhookJob.name` -> `"CreateWebhookJob"`
        let (reflected_topic, _) = g.add_node_or_get(GraphNode::new(
            "ws:top:bullmq:CreateWebhookJob.name",
            "CreateWebhookJob.name",
            NodeData::Topic(TopicProps {
                broker: Some(ce_ontology::BrokerKind::BullMq),
                channel: Some("CreateWebhookJob.name".into()),
                target_kind: TargetRefKind::SymbolExpr,
            }),
        ));
        g.set_owner(reflected_topic, Some(fidx), None, 0);

        // 2. Non-type instance property `item.name` -> MUST NOT fold to `{workspaceMember.name}`;
        //    must be captured as DynamicTopicSink and tombstoned.
        let (param_topic, _) = g.add_node_or_get(GraphNode::new(
            "ws:top:bullmq:item.name",
            "item.name",
            NodeData::Topic(TopicProps {
                broker: Some(ce_ontology::BrokerKind::BullMq),
                channel: Some("item.name".into()),
                target_kind: TargetRefKind::SymbolExpr,
            }),
        ));
        g.set_owner(param_topic, Some(fidx), None, 0);
        g.add_edge(pub_fn, param_topic, RelationshipKind::Publishes, ce_ontology::EdgeData::None);

        run_pass(&mut g, &mut scratch);

        assert!(g.is_alive(reflected_topic));
        assert_eq!(g.node(reflected_topic).name, "CreateWebhookJob");
        assert!(!g.is_alive(param_topic), "unresolved param topic must be tombstoned");
        assert_eq!(scratch.dynamic_topic_sinks.len(), 1);
        assert_eq!(scratch.dynamic_topic_sinks[0].publisher, pub_fn);
        assert_eq!(scratch.dynamic_topic_sinks[0].raw_channel, "item.name");
    }

    #[test]
    fn config_getter_resolves_typed_class_default_into_external_service_template() {
        let mut g = WorkGraph::new();
        let mut scratch = AnalysisScratch::default();
        let (pidx, _) = g.add_node_or_get(GraphNode::new(
            "proj:server",
            "server",
            NodeData::Project(ce_ontology::ProjectProps::default()),
        ));
        let (f_cfg, _) = g.add_node_or_get(GraphNode::new(
            "file:config-variables.ts",
            "config-variables.ts",
            NodeData::File(FileProps {
                language: Some("typescript".into()),
                ..Default::default()
            }),
        ));
        let (f_svc, _) = g.add_node_or_get(GraphNode::new(
            "file:plan.service.ts",
            "plan.service.ts",
            NodeData::File(FileProps {
                language: Some("typescript".into()),
                ..Default::default()
            }),
        ));
        g.set_owner(f_cfg, None, Some(pidx), 2);
        g.set_owner(f_svc, None, Some(pidx), 2);

        scratch.const_tables.insert(
            f_cfg,
            vec![ConstEntry {
                name: "ENTERPRISE_API_URL".into(),
                value: "https://api.example.com/enterprise".into(),
                is_exported: true,
                is_call_derived: false,
            }],
        );
        scratch.const_tables.insert(
            f_svc,
            vec![
                ConstEntry {
                    name: "apiUrl".into(),
                    value: "ENTERPRISE_API_URL".into(),
                    is_exported: false,
                    is_call_derived: true,
                },
                ConstEntry {
                    name: "validateUrl".into(),
                    value: "{apiUrl}/validate".into(),
                    is_exported: false,
                    is_call_derived: false,
                },
            ],
        );

        let (ext_tpl, _) = g.add_node_or_get(GraphNode::new(
            "ws:es:template:{apiUrl}/validate",
            "{apiUrl}/validate",
            NodeData::ExternalService(ExternalServiceProps {
                protocol: EndpointProtocol::Rest,
                http_method: Some(EndpointVerb::Post),
                target: "{apiUrl}/validate".into(),
                target_kind: TargetRefKind::TemplateExpr,
                ..Default::default()
            }),
        ));
        let (ext_sym, _) = g.add_node_or_get(GraphNode::new(
            "ws:es:sym:validateUrl",
            "validateUrl",
            NodeData::ExternalService(ExternalServiceProps {
                protocol: EndpointProtocol::Rest,
                http_method: Some(EndpointVerb::Post),
                target: "validateUrl".into(),
                target_kind: TargetRefKind::SymbolExpr,
                ..Default::default()
            }),
        ));
        g.set_owner(ext_tpl, Some(f_svc), Some(pidx), 2);
        g.set_owner(ext_sym, Some(f_svc), Some(pidx), 2);

        run_pass(&mut g, &mut scratch);

        for ext in [ext_tpl, ext_sym] {
            match g.data(ext) {
                NodeData::ExternalService(es) => {
                    assert_eq!(es.target, "https://api.example.com/enterprise/validate");
                    assert_eq!(es.target_kind, TargetRefKind::Concrete);
                    assert_eq!(es.service_name.as_deref(), Some("api.example.com"));
                }
                _ => panic!("expected ExternalService"),
            }
        }
    }
}
