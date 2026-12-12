//! Stage 5.2: Workspace constant & UAST `config_kv` folding into `call_slices`,
//! `ExternalService`, `Endpoint`, and `Topic` targets.
//!
//! Supports direct identifier lookup, string concatenation (`BASE + "/path"`),
//! template interpolation (`${CONST}` / `{CONST}`), and route prefix resolution
//! while remaining strictly language-agnostic.

use ce_ontology::{MemberKind, NodeData, NodeKind, TargetRefKind};
use rustc_hash::FxHashMap;

use crate::graph::NodeIdx;
use crate::ids::{self, normalize_route};
use crate::passes::{GraphPass, PassContext, PassStats};

pub struct ConstantsPass;

impl GraphPass for ConstantsPass {
    fn name(&self) -> &'static str {
        "5.2_constants"
    }

    fn run(&self, ctx: &mut PassContext<'_>) -> PassStats {
        let mut stats = PassStats::default();
        let lookup = ConstLookup::build(ctx);
        if lookup.is_empty() {
            return stats;
        }

        // 1. Fold unresolved `call_slices` and interpolated literals in `call_slices`.
        let mut resolved_updates: Vec<(usize, String)> = Vec::new();
        for (i, cs) in ctx.scratch.call_slices.iter().enumerate() {
            let owner_file = ctx.graph.owner_file(cs.caller);
            let folded = match cs.resolved_value.as_deref() {
                None => lookup.fold_expr(owner_file, &cs.raw_expr),
                Some(existing) if existing.contains('{') => {
                    lookup
                        .fold_template(owner_file, existing, true, true)
                        .filter(|v| v != existing)
                }
                Some(_) => None,
            };
            if let Some(val) = folded {
                resolved_updates.push((i, val));
            }
        }

        for (i, val) in resolved_updates {
            ctx.scratch.call_slices[i].resolved_value = Some(val);
            stats.refs_resolved += 1;
        }

        // 2. Fold unresolved `SymbolExpr` / `TemplateExpr` targets on `ExternalService` nodes.
        //    `Concrete` targets (any scheme: http, https, grpc, ws, amqp, bindings) and
        //    `RelativeRoute` targets are never touched by constant folding.
        let ext_nodes = ctx.graph.collect_kind(NodeKind::ExternalService);
        for idx in ext_nodes {
            let owner_file = ctx.graph.owner_file(idx);
            let folded = match ctx.graph.data(idx) {
                NodeData::ExternalService(es) => match es.target_kind {
                    TargetRefKind::Concrete | TargetRefKind::RelativeRoute => None,
                    TargetRefKind::SymbolExpr => lookup
                        .resolve_ident(owner_file, es.target.trim(), true)
                        .filter(|v| is_plausible_folded_target(v, es.target.trim())),
                    TargetRefKind::TemplateExpr => {
                        let t = es.target.trim();
                        lookup
                            .fold_expr(owner_file, t)
                            .or_else(|| {
                                t.contains('{')
                                    .then(|| lookup.fold_template(owner_file, t, false, false))
                                    .flatten()
                            })
                            .filter(|v| is_plausible_folded_target(v, t))
                    }
                },
                _ => None,
            };
            if let Some(val) = folded {
                let host = extract_host(&val);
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
            let (raw_ch, target_kind) = match ctx.graph.data(idx) {
                NodeData::Topic(tp) => (
                    tp.channel
                        .as_deref()
                        .unwrap_or(&ctx.graph.node(idx).name)
                        .trim()
                        .to_owned(),
                    tp.target_kind,
                ),
                _ => continue,
            };
            let folded = match target_kind {
                TargetRefKind::RelativeRoute => continue,
                TargetRefKind::Concrete => {
                    if raw_ch.starts_with('{') && raw_ch.ends_with('}') {
                        lookup
                            .fold_template(owner_file, &raw_ch, true, true)
                            .filter(|v| is_plausible_folded_target(v, &raw_ch))
                    } else {
                        continue;
                    }
                }
                TargetRefKind::SymbolExpr => {
                    let val = if raw_ch.contains('{') {
                        lookup.fold_template(owner_file, &raw_ch, true, true)
                    } else {
                        lookup.resolve_ident(owner_file, &raw_ch, true).or_else(|| {
                            let tail = raw_ch.rsplit(['.', ':']).next().unwrap_or(&raw_ch);
                            let snake = camel_to_upper_snake(tail);
                            (snake != tail)
                                .then(|| lookup.resolve_ident(owner_file, &snake, true))
                                .flatten()
                        })
                    };
                    val.filter(|v| is_plausible_folded_target(v, &raw_ch))
                }
                TargetRefKind::TemplateExpr => {
                    let val = if raw_ch.contains('{') {
                        lookup.fold_template(owner_file, &raw_ch, true, true)
                    } else if raw_ch.contains('+') {
                        lookup.fold_concat(owner_file, &raw_ch)
                    } else {
                        None
                    };
                    val.filter(|v| is_plausible_folded_target(v, &raw_ch))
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
            } else if target_kind == TargetRefKind::SymbolExpr && ctx.graph.tombstone_node(idx) {
                // Prune unresolved symbolic topic placeholders (e.g. generic helper parameters).
                stats.nodes_pruned += 1;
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
            let new_name = lookup
                .fold_table_expr(owner_file, &cur_name)
                .filter(|v| is_plausible_folded_target(v, &cur_name));
            let new_schema = cur_schema.as_deref().and_then(|s| {
                lookup
                    .fold_table_expr(owner_file, s)
                    .filter(|v| is_plausible_folded_target(v, s))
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

        stats
    }
}

struct ConstLookup {
    local: FxHashMap<(NodeIdx, String), String>,
    file_dirs: FxHashMap<NodeIdx, String>,
    dir_local: FxHashMap<(String, String), Option<String>>,
    global: FxHashMap<String, Option<String>>,
    config_full: FxHashMap<String, String>,
    config_tail: FxHashMap<String, Option<String>>,
}

impl ConstLookup {
    fn is_empty(&self) -> bool {
        self.local.is_empty()
            && self.dir_local.is_empty()
            && self.global.is_empty()
            && self.config_full.is_empty()
    }

    fn record_global(global: &mut FxHashMap<String, Option<String>>, key: &str, val: &str) {
        if key.is_empty() {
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
        let mut global: FxHashMap<String, Option<String>> = FxHashMap::default();

        for (&fidx, entries) in &ctx.scratch.const_tables {
            let file_is_test = matches!(ctx.graph.data(fidx), NodeData::File(fp) if fp.is_test);
            for e in entries {
                let tv = e.value.trim();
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
                    let val = unquoted.unwrap_or_else(|| trimmed.to_owned());
                    local
                        .entry((fidx, vb.var_name.clone()))
                        .or_insert(val);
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
            let val = unquoted.unwrap_or_else(|| trimmed_init.to_owned());
            if val.is_empty() {
                continue;
            }
            if let Some(ref tname) = type_name {
                let qual = format!("{tname}.{m_name}");
                Self::record_with_dot_suffixes(
                    &mut local,
                    &mut global,
                    owner_file,
                    &qual,
                    &val,
                    export_global,
                );
            } else {
                Self::record_with_dot_suffixes(
                    &mut local,
                    &mut global,
                    owner_file,
                    &m_name,
                    &val,
                    export_global,
                );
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

        let mut file_dirs: FxHashMap<NodeIdx, String> = FxHashMap::default();
        for fidx in ctx.graph.collect_kind(NodeKind::File) {
            if let Some(p) = ctx
                .graph
                .node(fidx)
                .path
                .as_deref()
                .or(ctx.graph.node(fidx).file_path.as_deref())
            {
                let dir = p
                    .replace('\\', "/")
                    .rsplit_once('/')
                    .map(|(d, _)| d.to_ascii_lowercase())
                    .unwrap_or_default();
                file_dirs.insert(fidx, dir);
            }
        }

        let mut lookup = Self {
            local,
            file_dirs,
            dir_local: FxHashMap::default(),
            global,
            config_full,
            config_tail,
        };

        // Multi-hop fixed-point folding across local constants, same-directory package constants,
        // exported constants, and config keys.
        for _ in 0..6 {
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
                lookup.local.insert(k, v);
                changed = true;
            }

            let mut next_dir_local: FxHashMap<(String, String), Option<String>> =
                FxHashMap::default();
            for ((fidx, name), val) in &lookup.local {
                if let Some(dir) = lookup.file_dirs.get(fidx) {
                    let key = (dir.clone(), name.clone());
                    match next_dir_local.get_mut(&key) {
                        None => {
                            next_dir_local.insert(key, Some(val.clone()));
                        }
                        Some(slot) if slot.as_deref() != Some(val.as_str()) => {
                            *slot = None;
                        }
                        _ => {}
                    }
                }
            }
            if next_dir_local != lookup.dir_local {
                lookup.dir_local = next_dir_local;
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
            for (k, v) in global_updates {
                lookup.global.insert(k, Some(v));
                changed = true;
            }

            let cfg_updates: Vec<(String, String)> = lookup
                .config_full
                .iter()
                .filter_map(|(k, v)| {
                    v.contains('{')
                        .then(|| lookup.fold_template(None, v, true, true))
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

        lookup
    }

    fn fold_chained_value(&self, owner_file: Option<NodeIdx>, key: &str, val: &str) -> Option<String> {
        let trimmed = val.trim();
        if trimmed.is_empty() {
            return None;
        }
        if trimmed.contains('+')
            && let Some(c) = self.fold_concat(owner_file, trimmed)
        {
            return Some(c);
        }
        if trimmed.contains('{')
            && let Some(t) = self.fold_template(owner_file, trimmed, true, true)
        {
            return Some(t);
        }
        if is_ident_expr(trimmed) && trimmed != key {
            return self.resolve_ident(owner_file, trimmed, true).or_else(|| {
                let leaf = key.rsplit(['.', ':']).next().unwrap_or(key).trim();
                let nested = format!("{trimmed}.{leaf}");
                self.resolve_ident(owner_file, &nested, true)
            });
        }
        None
    }

    fn fold_table_expr(&self, owner_file: Option<NodeIdx>, raw: &str) -> Option<String> {
        let t = raw.trim();
        if t.contains('+') {
            self.fold_concat(owner_file, t)
        } else if t.contains('{') {
            self.fold_template(owner_file, t, false, false)
        } else {
            self.resolve_ident(owner_file, t, false)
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
            if is_ident_expr(seg)
                && let Some(resolved) = self.resolve_ident(owner_file, seg, false)
                && is_plausible_folded_target(&resolved, seg)
                && !is_non_constant_expr(&resolved)
                && !resolved.contains(['*', '&', '<', '>', '[', ']', ' ', '"', '\''])
                && !resolved.contains("://")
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

        let mut cur = trimmed;
        loop {
            if let Some(f) = owner_file
                && let Some(v) = self.local.get(&(f, cur.to_owned()))
            {
                return Some(v.clone());
            }
            if let Some(f) = owner_file
                && let Some(dir) = self.file_dirs.get(&f)
                && let Some(Some(v)) = self.dir_local.get(&(dir.clone(), cur.to_owned()))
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
        {
            return Some(v.clone());
        }
        if let Some(f) = owner_file
            && let Some(dir) = self.file_dirs.get(&f)
            && let Some(Some(v)) = self.dir_local.get(&(dir.clone(), ident.to_owned()))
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
        self.resolve_heuristic_getter(trimmed)
    }

    fn resolve_heuristic_getter(&self, trimmed: &str) -> Option<String> {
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
        for (k, v_opt) in &self.global {
            let Some(v) = v_opt.as_deref() else {
                continue;
            };
            if !(v.contains("://") || v.starts_with('/')) {
                continue;
            }
            let leaf = k.rsplit('.').next().unwrap_or(k).to_ascii_lowercase();
            let score = if singular_plural_eq(&leaf, first_word) {
                2
            } else if words
                .iter()
                .any(|w| w.len() >= 4 && singular_plural_eq(&leaf, w))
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
                best = Some((score, k.as_str(), v));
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

    fn fold_expr(&self, owner_file: Option<NodeIdx>, raw: &str) -> Option<String> {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return None;
        }
        if let Some(concat) = self.fold_concat(owner_file, trimmed) {
            return Some(concat);
        }
        if let Some(inner) = unquote_expr(trimmed) {
            return inner
                .contains('{')
                .then(|| self.fold_template(owner_file, &inner, true, true))
                .flatten();
        }
        if trimmed.contains('{') {
            return self.fold_template(owner_file, trimmed, true, true);
        }
        self.resolve_ident(owner_file, trimmed, true)
    }

    fn fold_concat(&self, owner_file: Option<NodeIdx>, raw: &str) -> Option<String> {
        let parts = split_top_level_plus(raw);
        if parts.len() < 2 {
            return None;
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
                    if let Some(folded) = self.fold_template(owner_file, &lit, false, false) {
                        out.push_str(&folded);
                        any_const = true;
                    } else {
                        out.push_str(&lit);
                    }
                } else {
                    out.push_str(&lit);
                }
            } else {
                let val = self.resolve_ident(owner_file, p, true)?;
                if split_top_level_plus(&val).len() >= 2 {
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
        let mut cur = text.to_owned();
        let mut any = false;
        for _ in 0..3 {
            if !cur.contains('{') {
                break;
            }
            let Some(next) =
                self.fold_template_once(owner_file, &cur, require_all, allow_bare_config)
            else {
                break;
            };
            if next == cur {
                break;
            }
            cur = next;
            any = true;
        }
        any.then_some(cur)
    }

    fn fold_template_once(
        &self,
        owner_file: Option<NodeIdx>,
        text: &str,
        require_all: bool,
        allow_bare_config: bool,
    ) -> Option<String> {
        if !text.contains('{') {
            return None;
        }
        let bytes = text.as_bytes();
        let len = bytes.len();
        let mut out = String::with_capacity(len);
        let mut i = 0;
        let mut resolved_any = false;

        while i < len {
            let is_dollar = bytes[i] == b'$' && i + 1 < len && bytes[i + 1] == b'{';
            let is_brace = bytes[i] == b'{';
            if is_brace && i + 1 < len && bytes[i + 1] == b'{' {
                out.push_str("{{");
                i += 2;
                continue;
            }
            if is_dollar || is_brace {
                let expr_start = if is_dollar { i + 2 } else { i + 1 };
                if let Some(rel_close) = text[expr_start..].find('}') {
                    let close = expr_start + rel_close;
                    let expr = text[expr_start..close].trim();
                    let val = self.resolve_ident(owner_file, expr, is_dollar || allow_bare_config);
                    if let Some(v) = val {
                        out.push_str(&v);
                        resolved_any = true;
                        i = close + 1;
                        continue;
                    }
                    if require_all {
                        return None;
                    }
                    out.push_str(&text[i..=close]);
                    i = close + 1;
                    continue;
                }
            }
            let ch = text[i..].chars().next()?;
            out.push(ch);
            i += ch.len_utf8();
        }

        resolved_any.then_some(out)
    }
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
    if base.is_empty() {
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
                },
                ConstEntry {
                    name: "API_VER".into(),
                    value: "v2".into(),
                    is_exported: false,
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
}
