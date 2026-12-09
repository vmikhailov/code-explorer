//! Stage 5.2: Workspace constant & UAST `config_kv` folding into `call_slices`,
//! `ExternalService`, `Endpoint`, and `Topic` targets.
//!
//! Supports direct identifier lookup, string concatenation (`BASE + "/path"`),
//! template interpolation (`${CONST}` / `{CONST}`), and route prefix resolution
//! while remaining strictly language-agnostic.

use ce_ontology::{NodeData, NodeKind, TargetRefKind};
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
        if ctx.scratch.const_tables.is_empty() && ctx.scratch.config_kv.is_empty() {
            return stats;
        }

        let lookup = ConstLookup::build(ctx);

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
                        None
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
                TargetRefKind::Concrete | TargetRefKind::RelativeRoute => continue,
                TargetRefKind::SymbolExpr => lookup
                    .resolve_ident(owner_file, &raw_ch, true)
                    .or_else(|| {
                        let tail = raw_ch.rsplit(['.', ':']).next().unwrap_or(&raw_ch);
                        let snake = camel_to_upper_snake(tail);
                        if snake != tail {
                            lookup.resolve_ident(owner_file, &snake, true)
                        } else {
                            None
                        }
                    })
                    .filter(|v| is_plausible_folded_target(v, &raw_ch)),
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

        stats
    }
}

struct ConstLookup {
    local: FxHashMap<(NodeIdx, String), String>,
    global: FxHashMap<String, Option<String>>,
    config_full: FxHashMap<String, String>,
    config_tail: FxHashMap<String, Option<String>>,
}

impl ConstLookup {
    fn build(ctx: &PassContext<'_>) -> Self {
        let mut local: FxHashMap<(NodeIdx, String), String> = FxHashMap::default();
        let mut global: FxHashMap<String, Option<String>> = FxHashMap::default();

        for (&fidx, entries) in &ctx.scratch.const_tables {
            for e in entries {
                local.insert((fidx, e.name.clone()), e.value.clone());
                if !e.is_exported {
                    continue;
                }
                match global.get_mut(&e.name) {
                    None => {
                        global.insert(e.name.clone(), Some(e.value.clone()));
                    }
                    Some(slot) if slot.as_deref() != Some(e.value.as_str()) => {
                        *slot = None;
                    }
                    _ => {}
                }
            }
        }

        let mut config_full: FxHashMap<String, String> = FxHashMap::default();
        let mut config_tail: FxHashMap<String, Option<String>> = FxHashMap::default();
        for entries in ctx.scratch.config_kv.values() {
            for e in entries {
                let low = e.key.to_ascii_lowercase();
                config_full
                    .entry(low.clone())
                    .or_insert_with(|| e.value.clone());
                let dotted = low.replace(':', ".");
                config_full
                    .entry(dotted)
                    .or_insert_with(|| e.value.clone());
                if let Some(tail) = low.rsplit(['.', ':']).next()
                    && !tail.is_empty()
                {
                    match config_tail.get_mut(tail) {
                        None => {
                            config_tail.insert(tail.to_owned(), Some(e.value.clone()));
                        }
                        Some(slot) if slot.as_deref() != Some(e.value.as_str()) => {
                            *slot = None;
                        }
                        _ => {}
                    }
                }
            }
        }

        let mut lookup = Self {
            local,
            global,
            config_full,
            config_tail,
        };

        // One-pass self-folding for config entries that reference other config/global keys.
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
        }

        lookup
    }

    fn resolve_ident(
        &self,
        owner_file: Option<NodeIdx>,
        raw: &str,
        allow_config: bool,
    ) -> Option<String> {
        let trimmed = raw.trim().trim_start_matches('&').trim();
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

        if let Some(f) = owner_file
            && let Some(v) = self
                .local
                .get(&(f, trimmed.to_owned()))
                .or_else(|| self.local.get(&(f, ident.to_owned())))
        {
            return Some(v.clone());
        }
        if let Some(v) = self
            .global
            .get(trimmed)
            .and_then(Clone::clone)
            .or_else(|| self.global.get(ident).and_then(Clone::clone))
        {
            return Some(v);
        }
        if allow_config {
            let low = trimmed.to_ascii_lowercase();
            let dotted = low.replace(':', ".");
            if let Some(v) = self
                .config_full
                .get(&low)
                .or_else(|| self.config_full.get(&dotted))
            {
                return Some(v.clone());
            }
            if let Some(Some(v)) = self.config_tail.get(&ident.to_ascii_lowercase()) {
                return Some(v.clone());
            }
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
            } else if let Some(val) = self.resolve_ident(owner_file, p, true) {
                out.push_str(&val);
                any_const = true;
            } else {
                return None;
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

fn is_plausible_folded_target(val: &str, original: &str) -> bool {
    let low = val.trim().to_ascii_lowercase();
    !low.is_empty()
        && val != original
        && !matches!(low.as_str(), "true" | "false" | "null" | "undefined")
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
    if n >= 6 && b[..3] == [b'"', b'"', b'"'] && b[n - 3..] == [b'"', b'"', b'"'] {
        return Some(t[3..n - 3].trim_matches(|c| c == '\r' || c == '\n').to_owned());
    }
    if n >= 5 && b[..3] == [b'r', b'#', b'"'] && b[n - 2..] == [b'"', b'#'] {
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
