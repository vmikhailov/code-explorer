use ce_ontology::{EndpointVerb, NodeKind, RelationshipKind};
use ce_parsers_shared::{ExtractedEdge, ExtractedNode};
use rustc_hash::{FxHashMap, FxHashSet};

use crate::options::{NON_PROJECT_DIRS, is_default_ignored_dir};

fn is_structural_dir_slug(seg: &str) -> bool {
    let lower = seg.to_ascii_lowercase();
    is_default_ignored_dir(&lower)
        || NON_PROJECT_DIRS.contains(&lower.as_str())
        || matches!(
            lower.as_str(),
            "src" | "app" | "apps" | "services" | "workers" | "packages" | "libs"
        )
}

fn is_http_entrypoint(node: &ExtractedNode) -> bool {
    let name_lower = node.name.to_ascii_lowercase();
    name_lower.contains("fetch")
        || name_lower.contains("http")
        || node
            .prop("trigger")
            .and_then(|v| v.as_str())
            .is_some_and(|t| t.eq_ignore_ascii_case("http") || t.eq_ignore_ascii_case("fetch"))
}

struct RouteTarget<'a> {
    id: &'a str,
    project_path: &'a str,
    method: String,
    segments: Vec<String>,
    trailing_wildcards: usize,
}

/// Resolves `ExternalService` nodes whose host/domain or gRPC service name matches an internal
/// callable workspace `Project`, converting `(caller)-[:SERVICE_CALL]->(ext)` edges into
/// `(caller)-[:SERVICE_CALL]->(target_project)` edges and pruning the internal `ExternalService` nodes
/// (matching C# `PreparedServiceProjectCatalog` + `IdentifyPhantomExternalServicesToPurge`).
pub fn resolve_and_prune_internal_external_services(
    nodes: &mut Vec<ExtractedNode>,
    edges: &mut Vec<ExtractedEdge>,
) {
    let callable_map = build_callable_project_stem_map(nodes, edges);
    let purge_map = build_all_project_stem_map(nodes);
    if callable_map.is_empty() && purge_map.is_empty() {
        return;
    }

    let mut internal_ext_to_proj: FxHashMap<String, Option<String>> = FxHashMap::default();
    for n in nodes.iter() {
        if n.kind != NodeKind::ExternalService {
            continue;
        }
        if let Some(target_pid) = match_external_to_internal_project(n, &callable_map) {
            internal_ext_to_proj.insert(n.id.clone(), Some(target_pid.to_owned()));
        } else if match_external_to_internal_project(n, &purge_map).is_some() {
            internal_ext_to_proj.insert(n.id.clone(), None);
        }
    }
    if internal_ext_to_proj.is_empty() {
        return;
    }

    let mut new_service_calls: Vec<ExtractedEdge> = Vec::new();
    for e in edges.iter() {
        if e.kind == RelationshipKind::ServiceCall
            && let Some(Some(target_pid)) = internal_ext_to_proj.get(&e.to_id)
            && e.from_id != *target_pid
        {
            let ev = format!("{}|SERVICE_CALL|{}", e.from_id, e.to_id);
            new_service_calls.push(build_service_call_edge(
                &e.from_id,
                target_pid,
                None,
                None,
                None,
                &ev,
            ));
        }
    }
    edges.append(&mut new_service_calls);

    nodes.retain(|n| !internal_ext_to_proj.contains_key(&n.id));
    edges.retain(|e| {
        !internal_ext_to_proj.contains_key(&e.from_id)
            && !internal_ext_to_proj.contains_key(&e.to_id)
    });
}

fn build_callable_project_stem_map<'a>(
    nodes: &'a [ExtractedNode],
    edges: &[ExtractedEdge],
) -> FxHashMap<String, &'a str> {
    let mut non_callable_projs: FxHashSet<&str> = FxHashSet::default();
    let mut wl_kinds: FxHashMap<&str, NodeKind> = FxHashMap::default();
    for n in nodes {
        if matches!(
            n.kind,
            NodeKind::Service
                | NodeKind::Worker
                | NodeKind::App
                | NodeKind::CliTool
                | NodeKind::Library
                | NodeKind::TestSuite
        ) {
            wl_kinds.insert(n.id.as_str(), n.kind);
        }
    }
    for e in edges {
        if e.kind == RelationshipKind::ImplementedBy
            && let Some(&wk) = wl_kinds.get(e.from_id.as_str())
            && !matches!(wk, NodeKind::Service | NodeKind::Worker)
        {
            non_callable_projs.insert(e.to_id.as_str());
        }
    }

    let mut map: FxHashMap<String, &str> = FxHashMap::default();
    for n in nodes {
        if n.kind != NodeKind::Project {
            continue;
        }
        if non_callable_projs.contains(n.id.as_str())
            || n.prop("is_library").and_then(|v| v.as_bool()) == Some(true)
            || n.prop("is_test").and_then(|v| v.as_bool()) == Some(true)
        {
            continue;
        }
        let path = n.path.as_deref().unwrap_or("");
        if path.starts_with("../") {
            continue;
        }
        let pid = n.id.as_str();
        let folder = path.trim_end_matches('/').rsplit('/').next().unwrap_or(&n.name);
        for raw in [n.name.as_str(), folder] {
            let norm = canonical_service_slug(raw);
            register_project_stem(&mut map, &norm, pid);
            if let Some(stripped) = norm.strip_suffix("service")
                && stripped.len() >= 3
            {
                register_project_stem(&mut map, stripped, pid);
            }
            if let Some(cf_tail) = norm.strip_prefix("cf")
                && cf_tail.len() >= 8
            {
                register_project_stem(&mut map, cf_tail, pid);
            }
        }
    }
    map
}

const APP_UI_SUFFIXES: &[&str] = &["-fe", "-ui", "-app", "-web", "-frontend", "-cli"];

fn build_all_project_stem_map(nodes: &[ExtractedNode]) -> FxHashMap<String, &str> {
    let mut map: FxHashMap<String, &str> = FxHashMap::default();
    for n in nodes {
        if n.kind != NodeKind::Project {
            continue;
        }
        if n.prop("is_test").and_then(|v| v.as_bool()) == Some(true) {
            continue;
        }
        let path = n.path.as_deref().unwrap_or("");
        if path.starts_with("../") {
            continue;
        }
        let pid = n.id.as_str();
        let folder = path.trim_end_matches('/').rsplit('/').next().unwrap_or(&n.name);
        for raw in [n.name.as_str(), folder] {
            let norm = canonical_service_slug(raw);
            register_project_stem(&mut map, &norm, pid);
            let raw_low = raw.to_ascii_lowercase();
            for sfx in APP_UI_SUFFIXES {
                if let Some(base) = raw_low.strip_suffix(sfx) {
                    let base_norm = canonical_service_slug(base);
                    if base_norm.len() >= 4 {
                        register_project_stem(&mut map, &base_norm, pid);
                    }
                }
            }
        }
    }
    map
}

fn register_project_stem<'a>(map: &mut FxHashMap<String, &'a str>, stem: &str, pid: &'a str) {
    if stem.len() < 3 || crate::conventions::is_generic_service_host_prefix(stem) {
        return;
    }
    map.entry(stem.to_owned()).or_insert(pid);
    if let Some(singular) = stem.strip_suffix('s')
        && singular.len() >= 3
        && !crate::conventions::is_generic_service_host_prefix(singular)
    {
        map.entry(singular.to_owned()).or_insert(pid);
    } else if !stem.ends_with('s') && stem.len() >= 5 {
        map.entry(format!("{stem}s")).or_insert(pid);
    }
}

fn match_external_to_internal_project<'a>(
    ext: &ExtractedNode,
    callable_map: &FxHashMap<String, &'a str>,
) -> Option<&'a str> {
    if let Some(target_svc) = ext.prop("target_service").and_then(|v| v.as_str())
        && let Some(pid) = match_raw_host_or_service(target_svc, callable_map)
    {
        return Some(pid);
    }
    let mut has_explicit_host = false;
    for prop_key in ["host", "domain_or_service", "url", "base_url"] {
        if let Some(h) = ext.prop(prop_key).and_then(|v| v.as_str())
            && !h.is_empty()
        {
            has_explicit_host = true;
            if let Some(pid) = match_raw_host_or_service(h, callable_map) {
                return Some(pid);
            }
        }
    }
    if !has_explicit_host && !ext.name.is_empty() {
        return match_raw_host_or_service(ext.name.as_str(), callable_map);
    }
    None
}

fn strip_service_affixes(mut s: &str) -> &str {
    for pfx in ["internalservice", "integrationservice", "externalservice"] {
        if let Some(rest) = s.strip_prefix(pfx)
            && rest.len() >= 3
        {
            s = rest;
            break;
        }
    }
    for sfx in ["staging", "production", "prod", "dev", "service"] {
        if let Some(rest) = s.strip_suffix(sfx)
            && rest.len() >= 3
        {
            s = rest;
            break;
        }
    }
    s
}

fn match_raw_host_or_service<'a>(
    raw: &str,
    callable_map: &FxHashMap<String, &'a str>,
) -> Option<&'a str> {
    let mut clean = raw.trim().trim_matches(|c| matches!(c, '"' | '\'' | '`'));
    if let Some(idx) = clean.find("://") {
        clean = &clean[idx + 3..];
    }
    clean = clean.split(['/', '?', '#']).next().unwrap_or(clean);
    clean = clean.split(':').next().unwrap_or(clean);
    if clean.is_empty() {
        return None;
    }

    if let Some((first_label, rest)) = clean.split_once('.') {
        // Check root domain (last 2 labels) against public SaaS domains.
        let root_domain = extract_last_two_labels(rest).unwrap_or(rest);
        if crate::conventions::is_public_saas_root_domain(root_domain) {
            return None;
        }
        let sub_norm = canonical_service_slug(first_label);
        let sub_key = strip_service_affixes(&sub_norm);
        if sub_key.len() >= 3
            && let Some(&pid) = callable_map.get(sub_key)
        {
            return Some(pid);
        }
        return None;
    }

    let norm = canonical_service_slug(clean);
    let key = strip_service_affixes(&norm);
    if key.len() >= 3
        && !is_ambiguous_bare_host_stem(key)
        && let Some(&pid) = callable_map.get(key)
    {
        return Some(pid);
    }
    if key.len() >= 3
        && !is_ambiguous_bare_host_stem(key)
        && !crate::conventions::is_generic_service_host_prefix(key)
    {
        if let Some(cf_tail) = key.strip_prefix("tracker")
            && cf_tail.len() >= 8
            && let Some(&pid) = callable_map.get(cf_tail)
        {
            return Some(pid);
        }
        if key.len() >= 8 {
            for (cand_stem, &pid) in callable_map {
                if cand_stem.len() >= 8 && is_single_char_substitution(key, cand_stem) {
                    return Some(pid);
                }
            }
        }
        if key.len() >= 4 {
            let mut best_match: Option<(usize, &'a str)> = None;
            let mut best_count = 0usize;
            for (cand_stem, &pid) in callable_map {
                let min_len = key.len().min(cand_stem.len());
                let max_len = key.len().max(cand_stem.len());
                if min_len >= 4
                    && min_len * 2 >= max_len
                    && (cand_stem.starts_with(key)
                        || cand_stem.ends_with(key)
                        || key.starts_with(cand_stem.as_str())
                        || key.ends_with(cand_stem.as_str()))
                {
                    let ratio_bp = (min_len * 10_000) / max_len;
                    match best_match {
                        None => {
                            best_match = Some((ratio_bp, pid));
                            best_count = 1;
                        }
                        Some((prev_bp, prev_pid)) => {
                            if ratio_bp > prev_bp {
                                best_match = Some((ratio_bp, pid));
                                best_count = 1;
                            } else if ratio_bp == prev_bp && prev_pid != pid {
                                best_count += 1;
                            }
                        }
                    }
                }
            }
            if best_count == 1
                && let Some((_, pid)) = best_match
            {
                return Some(pid);
            }
        }
    }
    None
}

fn is_single_char_substitution(a: &str, b: &str) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diffs = 0usize;
    for (ba, bb) in a.bytes().zip(b.bytes()) {
        if ba != bb {
            diffs += 1;
            if diffs > 1 {
                return false;
            }
        }
    }
    diffs == 1
}

fn extract_gateway_route_prefix<'a>(
    url: &'a str,
    callable_map: &FxHashMap<String, &'a str>,
) -> (bool, Option<&'a str>) {
    let mut trimmed = url.trim().trim_matches(|c| matches!(c, '"' | '\'' | '`'));
    if let Some(after_scheme) = trimmed
        .strip_prefix("http://")
        .or_else(|| trimmed.strip_prefix("https://"))
    {
        let host_end = after_scheme.find('/').unwrap_or(after_scheme.len());
        let host_only = after_scheme[..host_end]
            .split(':')
            .next()
            .unwrap_or("")
            .trim();
        if host_only.eq_ignore_ascii_case("localhost") || host_only == "127.0.0.1" {
            trimmed = &after_scheme[host_end..];
        }
    }
    if !trimmed.starts_with('/') || trimmed.starts_with("//") {
        return (false, None);
    }
    let mut segs = trimmed[1..].split(['/', '?', '#']);
    let first_seg = segs.next().unwrap_or("");
    if first_seg.is_empty() || is_dynamic_route_segment(first_seg) {
        return (false, None);
    }
    let second_seg = segs.next().unwrap_or("");
    let low = first_seg.to_ascii_lowercase();
    let looks_like_gateway_prefix = low.ends_with("_service")
        || low.ends_with("-service")
        || low.ends_with("_gateway")
        || low.ends_with("-gateway");
    if looks_like_gateway_prefix {
        return (true, match_raw_host_or_service(first_seg, callable_map));
    }
    if matches!(second_seg, "api" | "v1" | "v2" | "v3")
        && let Some(pid) = match_raw_host_or_service(first_seg, callable_map)
    {
        return (true, Some(pid));
    }
    (false, None)
}

fn extract_last_two_labels(domain: &str) -> Option<&str> {
    let mut dots = 0usize;
    for (idx, b) in domain.bytes().enumerate().rev() {
        if b == b'.' {
            dots += 1;
            if dots == 2 {
                return Some(&domain[idx + 1..]);
            }
        }
    }
    Some(domain)
}

/// Layer 5 late-binding pass: resolves outbound `ServiceCall` edges (targeting `ExternalService`
/// nodes with `url` / `http_method`) against matching `Endpoint` and `EntryPoint` nodes in the
/// workspace, emitting `RelationshipKind::CallsEndpoint` edges.
pub fn late_bind_external_services(
    nodes: &[ExtractedNode],
    edges: &[ExtractedEdge],
) -> Vec<ExtractedEdge> {
    let (ext_services, route_targets, by_anchor, entrypoints_by_slug) =
        index_late_bind_targets(nodes);
    if route_targets.is_empty() && entrypoints_by_slug.is_empty() {
        return Vec::new();
    }
    let callable_map = build_callable_project_stem_map(nodes, edges);
    let mut proj_dir_by_id: FxHashMap<&str, &str> = FxHashMap::default();
    let mut proj_dirs_sorted: Vec<(&str, &str)> = Vec::new();
    for n in nodes {
        if n.kind == NodeKind::Project
            && let Some(p) = n.path.as_deref()
        {
            let trimmed = p.trim_end_matches('/');
            proj_dir_by_id.insert(n.id.as_str(), trimmed);
            if !trimmed.is_empty() && !trimmed.starts_with("../") {
                proj_dirs_sorted.push((trimmed, n.id.as_str()));
            }
        }
    }
    proj_dirs_sorted.sort_by_key(|(d, _)| std::cmp::Reverse(d.len()));

    let mut existing: FxHashSet<(&str, &str)> = FxHashSet::default();
    let mut existing_calls: FxHashSet<(&str, &str)> = FxHashSet::default();
    let mut ep_handlers: FxHashMap<&str, Vec<&str>> = FxHashMap::default();
    let mut fn_ids: FxHashSet<&str> = FxHashSet::default();
    for node in nodes {
        if node.kind == NodeKind::Function {
            fn_ids.insert(node.id.as_str());
        }
    }
    for edge in edges {
        let f = edge.from_id.as_str();
        let t = edge.to_id.as_str();
        match edge.kind {
            RelationshipKind::CallsEndpoint => {
                existing.insert((f, t));
            }
            RelationshipKind::Calls => {
                existing_calls.insert((f, t));
            }
            RelationshipKind::Triggers
            | RelationshipKind::ExposedBy
            | RelationshipKind::ImplementedBy
                if fn_ids.contains(t) =>
            {
                ep_handlers.entry(f).or_default().push(t);
            }
            RelationshipKind::Exposes | RelationshipKind::ExposesEndpoint
                if fn_ids.contains(f) =>
            {
                ep_handlers.entry(t).or_default().push(f);
            }
            _ => {}
        }
    }

    let mut bound_edges: Vec<ExtractedEdge> = Vec::new();
    for edge in edges {
        if edge.kind == RelationshipKind::ServiceCall {
            bind_single_service_call(
                edge,
                &ext_services,
                &callable_map,
                &proj_dir_by_id,
                &proj_dirs_sorted,
                &route_targets,
                &by_anchor,
                &entrypoints_by_slug,
                &ep_handlers,
                &mut existing,
                &mut existing_calls,
                &mut bound_edges,
            );
        }
    }
    bound_edges
}

type LateBindIndex<'a> = (
    FxHashMap<&'a str, &'a ExtractedNode>,
    Vec<RouteTarget<'a>>,
    FxHashMap<String, Vec<usize>>,
    FxHashMap<String, Vec<&'a str>>,
);

fn index_late_bind_targets(nodes: &[ExtractedNode]) -> LateBindIndex<'_> {
    let mut ext_services: FxHashMap<&str, &ExtractedNode> = FxHashMap::default();
    let mut route_targets: Vec<RouteTarget<'_>> = Vec::new();
    let mut by_anchor: FxHashMap<String, Vec<usize>> = FxHashMap::default();
    let mut entrypoints_by_slug: FxHashMap<String, Vec<&str>> = FxHashMap::default();

    for node in nodes {
        match node.kind {
            NodeKind::ExternalService => {
                ext_services.insert(node.id.as_str(), node);
            }
            NodeKind::Endpoint => {
                let (method, route) = extract_endpoint_method_and_route(node);
                let fp = node.file_path.as_deref().or(node.path.as_deref()).unwrap_or("");
                push_route_target(
                    node.id.as_str(),
                    fp,
                    method,
                    &route,
                    &mut route_targets,
                    &mut by_anchor,
                );
            }
            NodeKind::EntryPoint => {
                index_entrypoint_target(
                    node,
                    &mut route_targets,
                    &mut by_anchor,
                    &mut entrypoints_by_slug,
                );
            }
            _ => {}
        }
    }
    (ext_services, route_targets, by_anchor, entrypoints_by_slug)
}

fn push_route_target<'a>(
    id: &'a str,
    project_path: &'a str,
    method: String,
    route: &str,
    route_targets: &mut Vec<RouteTarget<'a>>,
    by_anchor: &mut FxHashMap<String, Vec<usize>>,
) {
    let segments = normalize_route_segments(route);
    if let Some(last_static_idx) = segments.iter().rposition(|s| s != "*") {
        let trailing_wildcards = segments.len() - 1 - last_static_idx;
        let anchor = segments[last_static_idx].clone();
        let idx = route_targets.len();
        route_targets.push(RouteTarget {
            id,
            project_path,
            method,
            segments,
            trailing_wildcards,
        });
        by_anchor.entry(anchor).or_default().push(idx);
    }
}

fn index_entrypoint_target<'a>(
    node: &'a ExtractedNode,
    route_targets: &mut Vec<RouteTarget<'a>>,
    by_anchor: &mut FxHashMap<String, Vec<usize>>,
    entrypoints_by_slug: &mut FxHashMap<String, Vec<&'a str>>,
) {
    if let Some(route) = node
        .prop("route")
        .or_else(|| node.prop("path"))
        .and_then(|v| v.as_str())
        .filter(|r| r.starts_with('/'))
    {
        let method = node
            .prop("http_method")
            .and_then(|v| v.as_str())
            .map(normalize_http_method)
            .unwrap_or_else(|| EndpointVerb::Any.as_str().to_owned());
        let fp = node.file_path.as_deref().or(node.path.as_deref()).unwrap_or("");
        push_route_target(
            node.id.as_str(),
            fp,
            method,
            route,
            route_targets,
            by_anchor,
        );
    }

    if is_http_entrypoint(node)
        && let Some(fp) = node.file_path.as_deref().or(node.path.as_deref())
    {
        let dir = fp.rsplit_once('/').map(|(d, _)| d).unwrap_or("");
        for seg in dir.split('/') {
            if seg.is_empty() || is_structural_dir_slug(seg) {
                continue;
            }
            let slug = canonical_service_slug(seg);
            if slug.len() >= 3 && slug != "worker" {
                entrypoints_by_slug
                    .entry(slug)
                    .or_default()
                    .push(node.id.as_str());
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn bind_single_service_call<'a>(
    edge: &'a ExtractedEdge,
    ext_services: &FxHashMap<&'a str, &'a ExtractedNode>,
    callable_map: &FxHashMap<String, &'a str>,
    proj_dir_by_id: &FxHashMap<&'a str, &'a str>,
    proj_dirs_sorted: &[(&'a str, &'a str)],
    route_targets: &[RouteTarget<'a>],
    by_anchor: &FxHashMap<String, Vec<usize>>,
    entrypoints_by_slug: &FxHashMap<String, Vec<&'a str>>,
    ep_handlers: &FxHashMap<&'a str, Vec<&'a str>>,
    existing: &mut FxHashSet<(&'a str, &'a str)>,
    existing_calls: &mut FxHashSet<(&'a str, &'a str)>,
    bound_edges: &mut Vec<ExtractedEdge>,
) {
    let from_id = edge.from_id.as_str();
    let ext_id = edge.to_id.as_str();
    let ext_node = ext_services.get(ext_id).copied();
    let (url, call_method, via_service) = extract_service_call_attrs(edge, ext_node);
    let line = edge_prop(edge, "line").cloned();
    let file_path = edge_prop(edge, "file_path")
        .and_then(|v| v.as_str())
        .or_else(|| {
            from_id
                .strip_prefix("ws:sym:")
                .and_then(|rest| rest.split_once(':').map(|(fp, _)| fp))
        })
        .or_else(|| {
            ext_node.and_then(|n| {
                n.file_path
                    .as_deref()
                    .or(n.path.as_deref())
            })
        })
        .unwrap_or_default();
    let caller_proj_dir = find_proj_dir_for_path(file_path, proj_dirs_sorted);

    let (has_gw_prefix, gw_proj_id) = extract_gateway_route_prefix(url, callable_map);
    let explicit_host_pid = ext_node.and_then(|n| match_external_to_internal_project(n, callable_map));
    let resolved_target_pid = explicit_host_pid.or(gw_proj_id);
    let mut host_edge_idx: Option<usize> = None;
    if let Some(tpid) = resolved_target_pid
        && from_id != tpid
        && existing.insert((from_id, tpid))
    {
        let ev = format!("{from_id}|SERVICE_CALL|{ext_id}");
        host_edge_idx = Some(bound_edges.len());
        bound_edges.push(build_service_call_edge(
            from_id,
            tpid,
            Some("runtime_host"),
            None,
            (!via_service.is_empty()).then_some(via_service),
            &ev,
        ));
    }
    let internal_proj_dir = resolved_target_pid
        .and_then(|pid| proj_dir_by_id.get(pid).copied())
        .filter(|d| !d.is_empty());

    let mut matched_any = false;
    let url_segs = normalize_url_to_segments(url);
    let require_exact_len = internal_proj_dir.is_none() && has_explicit_external_host(url);
    if !url_segs.is_empty() && !by_anchor.is_empty() {
        let match_segs: &[String] = if has_gw_prefix && url_segs.len() > 1 {
            &url_segs[1..]
        } else {
            &url_segs
        };
        let all_candidates = find_matching_route_targets(
            match_segs,
            &call_method,
            require_exact_len,
            route_targets,
            by_anchor,
        );
        let mut candidate_indices = all_candidates.clone();
        if let Some(pdir) = internal_proj_dir {
            candidate_indices.retain(|&i| {
                let tp = route_targets[i].project_path;
                tp == pdir
                    || (tp.len() > pdir.len()
                        && tp.as_bytes().get(pdir.len()) == Some(&b'/')
                        && tp.starts_with(pdir))
            });
            // Gateway prefix fallback (e.g. `/rates_service/...` -> `cpm-rates-service` when `rates` has 0 matching endpoints).
            if has_gw_prefix && candidate_indices.is_empty() {
                candidate_indices = all_candidates;
            }
        }
        // Filter cross-root low-specificity matches (`Layer5RuntimeCallBinder.HasSufficientRouteOrHostSpecificity`).
        candidate_indices.retain(|&i| {
            let target = &route_targets[i];
            let target_proj_dir =
                find_proj_dir_for_path(target.project_path, proj_dirs_sorted);
            let has_explicit_host = explicit_host_pid.is_some()
                && !is_ambiguous_bare_host_stem(via_service)
                && internal_proj_dir.is_some()
                && target_proj_dir.map(|(d, _)| d) == internal_proj_dir;
            if has_explicit_host {
                return true;
            }
            if share_top_level_root(
                caller_proj_dir.map(|(d, _)| d).unwrap_or_default(),
                target_proj_dir.map(|(d, _)| d).unwrap_or_default(),
            ) {
                return true;
            }
            count_meaningful_static_segments(&target.segments) >= 2
        });
        let best_score = candidate_indices
            .iter()
            .map(|&i| {
                let segs = &route_targets[i].segments;
                let literals = segs.iter().filter(|s| s.as_str() != "*").count();
                (literals, segs.len())
            })
            .max()
            .unwrap_or((0, 0));
        for idx in candidate_indices {
            let target = &route_targets[idx];
            let target_score = (
                target.segments.iter().filter(|s| s.as_str() != "*").count(),
                target.segments.len(),
            );
            if target_score >= best_score && from_id != target.id {
                let ep_route = extract_endpoint_route_from_id(target.id);
                let ev = format!("{ext_id}|CALLS_ENDPOINT|{}", target.id);
                if let Some((_, tpid)) = find_proj_dir_for_path(target.project_path, proj_dirs_sorted)
                    && callable_map.values().any(|&cpid| cpid == tpid)
                    && caller_proj_dir.map(|(_, cpid)| cpid) != Some(tpid)
                    && from_id != tpid
                {
                    if existing.insert((from_id, tpid)) {
                        bound_edges.push(build_service_call_edge(
                            from_id,
                            tpid,
                            Some(SC_REASON_HTTP),
                            ep_route,
                            (!via_service.is_empty()).then_some(via_service),
                            &ev,
                        ));
                    } else if let Some(hidx) = host_edge_idx
                        && bound_edges[hidx].to_id == tpid
                    {
                        upgrade_service_call_to_http(
                            &mut bound_edges[hidx],
                            ep_route,
                            (!via_service.is_empty()).then_some(via_service),
                            &ev,
                        );
                    }
                }
                if existing.insert((from_id, target.id)) {
                    bound_edges.push(build_calls_endpoint_edge(
                        from_id,
                        target.id,
                        &call_method,
                        file_path,
                        line.as_ref(),
                    ));
                }
                if ext_id != target.id
                    && !ext_id.starts_with("ws:es:http-route:")
                    && !ext_id.starts_with("ws:es:http-symbol:")
                    && existing.insert((ext_id, target.id))
                {
                    bound_edges.push(build_calls_endpoint_edge(
                        ext_id,
                        target.id,
                        &call_method,
                        file_path,
                        line.as_ref(),
                    ));
                }
                if let Some(handlers) = ep_handlers.get(target.id) {
                    for &h_id in handlers {
                        if from_id != h_id && existing_calls.insert((from_id, h_id)) {
                            let mut call_edge =
                                ExtractedEdge::new(from_id, h_id, RelationshipKind::Calls)
                                    .with_prop("http_method", call_method.as_str());
                            if let Some(ref l) = line {
                                call_edge = call_edge.with_prop("line", l.clone());
                            }
                            bound_edges.push(call_edge);
                        }
                    }
                }
                matched_any = true;
            }
        }
    }

    if !matched_any && !via_service.is_empty() && !entrypoints_by_slug.is_empty() {
        let slug = canonical_service_slug(via_service);
        if let Some(ep_ids) = entrypoints_by_slug.get(&slug) {
            for &ep_id in ep_ids {
                if from_id != ep_id && existing.insert((from_id, ep_id)) {
                    bound_edges.push(build_calls_endpoint_edge(
                        from_id,
                        ep_id,
                        &call_method,
                        file_path,
                        line.as_ref(),
                    ));
                }
            }
        }
    }
}

const SC_CAT: &str = "service_call";
const SC_REASON_HTTP: &str = "runtime_http";

fn extract_endpoint_route_from_id(ep_id: &str) -> Option<&str> {
    let rest = ep_id.strip_prefix("ws:ep:")?;
    let (_, after_proj) = rest.split_once(':')?;
    let (_, route) = after_proj.split_once(':')?;
    (!route.is_empty()).then_some(route)
}

fn build_service_call_edge(
    from_id: &str,
    to_id: &str,
    reason: Option<&str>,
    matched_endpoint: Option<&str>,
    source_dep: Option<&str>,
    evidence_id: &str,
) -> ExtractedEdge {
    let ev_json = serde_json::to_string(&[evidence_id]).unwrap_or_default();
    let mut e = ExtractedEdge::new(from_id, to_id, RelationshipKind::ServiceCall)
        .with_prop("category", SC_CAT)
        .with_prop("dependency_type", SC_CAT)
        .with_prop("is_semantic", "true")
        .with_prop("evidence_ids", ev_json)
        .with_prop("evidence_count", "1");
    if let Some(r) = reason {
        e = e.with_prop("reason", r);
    }
    if let Some(ep) = matched_endpoint {
        e = e.with_prop("matched_endpoint", ep);
    }
    if let Some(sd) = source_dep {
        e = e.with_prop("source_dep", sd);
    }
    e
}

fn upgrade_service_call_to_http(
    edge: &mut ExtractedEdge,
    matched_endpoint: Option<&str>,
    source_dep: Option<&str>,
    evidence_id: &str,
) {
    if let Some((_, v)) = edge.properties.iter_mut().find(|(k, _)| k == "reason") {
        *v = serde_json::Value::String(SC_REASON_HTTP.to_owned());
    } else {
        edge.properties.push(("reason".to_owned(), serde_json::Value::String(SC_REASON_HTTP.to_owned())));
    }
    if let Some(ep) = matched_endpoint
        && !edge.properties.iter().any(|(k, _)| k == "matched_endpoint")
    {
        edge.properties.push(("matched_endpoint".to_owned(), serde_json::Value::String(ep.to_owned())));
    }
    if let Some(sd) = source_dep
        && !edge.properties.iter().any(|(k, _)| k == "source_dep")
    {
        edge.properties.push(("source_dep".to_owned(), serde_json::Value::String(sd.to_owned())));
    }
    let ev_json = serde_json::to_string(&[evidence_id]).unwrap_or_default();
    if let Some((_, v)) = edge.properties.iter_mut().find(|(k, _)| k == "evidence_ids") {
        *v = serde_json::Value::String(ev_json);
    }
}

fn extract_service_call_attrs<'a>(
    edge: &'a ExtractedEdge,
    ext_node: Option<&'a ExtractedNode>,
) -> (&'a str, String, &'a str) {
    let url = edge_prop(edge, "url")
        .and_then(|v| v.as_str())
        .or_else(|| ext_node.and_then(|n| n.prop("url").and_then(|v| v.as_str())))
        .unwrap_or("");
    let call_method = edge_prop(edge, "http_method")
        .and_then(|v| v.as_str())
        .or_else(|| ext_node.and_then(|n| n.prop("http_method").and_then(|v| v.as_str())))
        .map(normalize_http_method)
        .unwrap_or_else(|| EndpointVerb::Any.as_str().to_owned());
    let via_service = ext_node.map(|n| n.name.as_str()).unwrap_or("");
    (url, call_method, via_service)
}

fn find_matching_route_targets(
    url_segs: &[String],
    call_method: &str,
    require_exact_len: bool,
    route_targets: &[RouteTarget<'_>],
    by_anchor: &FxHashMap<String, Vec<usize>>,
) -> Vec<usize> {
    let max_trailing = url_segs.len().min(3);
    let mut candidate_indices: Vec<usize> = Vec::new();
    for trailing in 0..max_trailing {
        let anchor = &url_segs[url_segs.len() - 1 - trailing];
        if anchor == "*" {
            continue;
        }
        let Some(indices) = by_anchor.get(anchor) else {
            continue;
        };
        for &idx in indices {
            let target = &route_targets[idx];
            let len_ok = if require_exact_len {
                target.segments.len() == url_segs.len()
            } else {
                target.segments.len() <= url_segs.len()
                    && (target.segments.len() != 1 || url_segs.len() == 1)
            };
            if target.trailing_wildcards == trailing
                && methods_compatible(call_method, &target.method)
                && len_ok
                && segments_match(&target.segments, &url_segs[url_segs.len() - target.segments.len()..])
                && !candidate_indices.contains(&idx)
            {
                candidate_indices.push(idx);
            }
        }
    }
    candidate_indices
}

fn build_calls_endpoint_edge(
    from_id: &str,
    to_id: &str,
    call_method: &str,
    file_path: &str,
    line: Option<&serde_json::Value>,
) -> ExtractedEdge {
    let op = if call_method.is_empty()
        || call_method.eq_ignore_ascii_case("ANY")
        || call_method.eq_ignore_ascii_case("ALL")
    {
        "CALL"
    } else {
        call_method
    };
    let mut new_edge = ExtractedEdge::new(from_id, to_id, RelationshipKind::CallsEndpoint)
        .with_prop("operation", op)
        .with_prop("evidence_kind", "http_call")
        .with_prop("category", SC_CAT)
        .with_prop("dependency_type", SC_CAT);
    if !file_path.is_empty() {
        new_edge = new_edge.with_prop("file_path", file_path);
    }
    if let Some(l) = line {
        new_edge = new_edge.with_prop("line", l.clone());
    }
    new_edge
}

#[inline]
fn edge_prop<'a>(edge: &'a ExtractedEdge, key: &str) -> Option<&'a serde_json::Value> {
    edge.properties
        .iter()
        .find(|(k, _)| k == key)
        .map(|(_, v)| v)
}

fn extract_endpoint_method_and_route(node: &ExtractedNode) -> (String, String) {
    let prop_method = node.prop("http_method").and_then(|v| v.as_str());
    let prop_route = node
        .prop("route")
        .or_else(|| node.prop("path"))
        .and_then(|v| v.as_str());

    if let (Some(m), Some(r)) = (prop_method, prop_route) {
        return (normalize_http_method(m), r.to_owned());
    }

    // Fallback: parse `"GET /api/orders"` or `"GET:/api/orders"` from `node.name`.
    if let Some((m, r)) = node
        .name
        .split_once(' ')
        .or_else(|| node.name.split_once(':'))
    {
        let method = prop_method
            .map(normalize_http_method)
            .unwrap_or_else(|| normalize_http_method(m));
        let route = prop_route.unwrap_or(r).to_owned();
        return (method, route);
    }

    (
        prop_method
            .map(normalize_http_method)
            .unwrap_or_else(|| "ANY".to_owned()),
        prop_route.unwrap_or(&node.name).to_owned(),
    )
}

fn normalize_http_method(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.eq_ignore_ascii_case("DEL") {
        return EndpointVerb::Delete.as_str().to_owned();
    }
    match EndpointVerb::from_token_ci(trimmed) {
        Some(
            v @ (EndpointVerb::Get
            | EndpointVerb::Post
            | EndpointVerb::Put
            | EndpointVerb::Delete
            | EndpointVerb::Patch
            | EndpointVerb::Head
            | EndpointVerb::Options),
        ) => v.as_str().to_owned(),
        _ => EndpointVerb::Any.as_str().to_owned(),
    }
}

fn methods_compatible(call_method: &str, endpoint_method: &str) -> bool {
    call_method == "ANY" || endpoint_method == "ANY" || call_method == endpoint_method
}

fn has_explicit_external_host(url: &str) -> bool {
    let trimmed = url.trim().trim_matches(|c| matches!(c, '"' | '\'' | '`'));
    let Some(scheme_pos) = trimmed.find("://") else {
        return false;
    };
    let after = &trimmed[scheme_pos + 3..];
    let authority = after.split(['/', '?', '#']).next().unwrap_or("");
    let host = authority.split(':').next().unwrap_or("");
    host.contains('.')
        && !host.contains("${")
        && !host.eq_ignore_ascii_case("localhost")
        && !host.starts_with("127.")
        && !host.starts_with("0.0.0.0")
}

fn normalize_url_to_segments(url: &str) -> Vec<String> {
    let trimmed = url.trim().trim_matches(|c| matches!(c, '"' | '\'' | '`'));
    if trimmed.is_empty() {
        return Vec::new();
    }
    // Strip query string and fragment.
    let without_query = trimmed.split(['?', '#']).next().unwrap_or(trimmed);

    // Extract path portion from full URLs (`https://host:port/path`) or template-prefixed URLs
    // (`${BASE_URL}/api/users`).
    let path_part = if let Some(scheme_pos) = without_query.find("://") {
        let after_scheme = &without_query[scheme_pos + 3..];
        match after_scheme.find('/') {
            Some(slash) => &after_scheme[slash..],
            None => return Vec::new(),
        }
    } else if let Some(rest) = without_query.strip_prefix("${") {
        let mut depth = 1usize;
        let mut end_idx = None;
        for (idx, b) in rest.bytes().enumerate() {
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
            &rest[close + 1..]
        } else {
            without_query
        }
    } else if without_query.contains('+') {
        let rhs = without_query
            .rsplit('+')
            .next()
            .unwrap_or(without_query)
            .trim()
            .trim_matches(|c| matches!(c, '"' | '\'' | '`'));
        if rhs.starts_with('/') { rhs } else { without_query }
    } else {
        without_query
    };

    normalize_route_segments(path_part)
}

fn normalize_route_segments(route: &str) -> Vec<String> {
    let without_query = route.trim().split(['?', '#']).next().unwrap_or(route);
    without_query
        .split('/')
        .filter(|s| !s.is_empty())
        .map(|seg| {
            let s = seg.trim();
            if is_dynamic_route_segment(s) {
                "*".to_owned()
            } else {
                s.to_ascii_lowercase()
            }
        })
        .collect()
}

fn is_dynamic_route_segment(seg: &str) -> bool {
    if seg.is_empty() {
        return false;
    }
    if seg.starts_with(':')
        || seg.starts_with('{')
        || seg.starts_with('<')
        || seg.starts_with('$')
        || seg.starts_with('*')
        || seg.contains("${")
    {
        return true;
    }
    // Purely numeric IDs (e.g. `/users/42`)
    if seg.bytes().all(|b| b.is_ascii_digit()) {
        return true;
    }
    // UUID-like segments (`xxxxxxxx-xxxx-xxxx-xxxx-xxxxxxxxxxxx`)
    if seg.len() == 36
        && seg.as_bytes()[8] == b'-'
        && seg.as_bytes()[13] == b'-'
        && seg.as_bytes()[18] == b'-'
        && seg.as_bytes()[23] == b'-'
        && seg
            .bytes()
            .all(|b| b.is_ascii_hexdigit() || b == b'-')
    {
        return true;
    }
    false
}

fn segments_match(ep_segs: &[String], url_segs: &[String]) -> bool {
    if ep_segs.len() != url_segs.len() {
        return false;
    }
    ep_segs
        .iter()
        .zip(url_segs.iter())
        .all(|(e, u)| e == "*" || e == u)
}

fn canonical_service_slug(raw: &str) -> String {
    raw.chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .map(|c| c.to_ascii_lowercase())
        .collect()
}

const AMBIGUOUS_BARE_HOST_STEMS: &[&str] = &[
    "realm", "realms", "auth", "admin", "portal", "agent", "agents", "registry", "common",
    "commons", "core", "audit", "setup", "dashboard", "gateway", "proxy", "ui", "web",
    "api", "service", "services", "client", "external", "internal", "prod", "dev", "stage",
    "staging", "qa", "uat", "roles", "role", "helm", "login", "logout", "key_vault", "keyvault",
    "config", "configs", "test", "tests", "actions", "github-actions", "workflows", "scripts",
    "branches", "infra", "terraform", "modules",
];

const GENERIC_SINGLE_ROUTE_SEGMENTS: &[&str] = &[
    "health", "healthz", "ready", "readyz", "live", "livez", "ping", "status", "metrics", "info",
    "version", "actuator", "token", "tokens", "login", "logout", "authorize", "userinfo",
    "realms", "realm", "users", "user", "roles", "groups", "permissions", "audit", "events",
    "jobs", "tasks", "config", "settings", "graphql", "webhook", "webhooks", "callback",
    "callbacks", "search", "query",
];

const SINGLE_REPO_TIER_FOLDERS: &[&str] = &[
    "api", "web", "frontend", "backend", "client", "server", "apps", "services", "packages",
];

fn is_ambiguous_bare_host_stem(raw: &str) -> bool {
    let clean = raw.trim().to_ascii_lowercase();
    clean.is_empty() || AMBIGUOUS_BARE_HOST_STEMS.contains(&clean.as_str())
}

fn find_proj_dir_for_path<'a>(
    file_path: &str,
    proj_dirs_sorted: &[(&'a str, &'a str)],
) -> Option<(&'a str, &'a str)> {
    if file_path.is_empty() {
        return None;
    }
    for &(dir, pid) in proj_dirs_sorted {
        if file_path == dir
            || (file_path.len() > dir.len()
                && file_path.as_bytes().get(dir.len()) == Some(&b'/')
                && file_path.starts_with(dir))
        {
            return Some((dir, pid));
        }
    }
    None
}

fn share_top_level_root(dir_a: &str, dir_b: &str) -> bool {
    let top_a = dir_a.trim_matches('/').split('/').next().unwrap_or("");
    let top_b = dir_b.trim_matches('/').split('/').next().unwrap_or("");
    if top_a.is_empty() || top_b.is_empty() {
        return true;
    }
    if SINGLE_REPO_TIER_FOLDERS
        .iter()
        .any(|t| t.eq_ignore_ascii_case(top_a))
        && SINGLE_REPO_TIER_FOLDERS
            .iter()
            .any(|t| t.eq_ignore_ascii_case(top_b))
    {
        return true;
    }
    top_a.eq_ignore_ascii_case(top_b)
}

fn count_meaningful_static_segments(segments: &[String]) -> usize {
    let mut count = 0usize;
    for seg in segments {
        let s = seg.trim();
        if s.is_empty() || s == "*" || s.starts_with(':') || (s.starts_with('{') && s.ends_with('}'))
        {
            continue;
        }
        let low = s.to_ascii_lowercase();
        if matches!(low.as_str(), "api" | "rest")
            || (low.starts_with('v')
                && low.len() <= 4
                && low[1..].bytes().all(|b| b.is_ascii_digit()))
        {
            continue;
        }
        if !GENERIC_SINGLE_ROUTE_SEGMENTS.contains(&low.as_str()) {
            count += 1;
        }
    }
    count
}

