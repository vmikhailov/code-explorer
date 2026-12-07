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
    method: String,
    segments: Vec<String>,
    trailing_wildcards: usize,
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
                push_route_target(node.id.as_str(), method, &route, &mut route_targets, &mut by_anchor);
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
        push_route_target(node.id.as_str(), method, route, route_targets, by_anchor);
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

    let mut matched_any = false;
    let url_segs = normalize_url_to_segments(url);
    let require_exact_len = has_explicit_external_host(url);
    if !url_segs.is_empty() && !by_anchor.is_empty() {
        let candidate_indices = find_matching_route_targets(
            &url_segs,
            &call_method,
            require_exact_len,
            route_targets,
            by_anchor,
        );
        let max_len = candidate_indices
            .iter()
            .map(|&i| route_targets[i].segments.len())
            .max()
            .unwrap_or(0);
        for idx in candidate_indices {
            let target = &route_targets[idx];
            if target.segments.len() >= max_len && from_id != target.id {
                if existing.insert((from_id, target.id)) {
                    bound_edges.push(build_calls_endpoint_edge(
                        from_id,
                        target.id,
                        &call_method,
                        url,
                        via_service,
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
                        url,
                        via_service,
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
                        url,
                        via_service,
                        line.as_ref(),
                    ));
                }
            }
        }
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
    url: &str,
    via_service: &str,
    line: Option<&serde_json::Value>,
) -> ExtractedEdge {
    let mut new_edge = ExtractedEdge::new(from_id, to_id, RelationshipKind::CallsEndpoint)
        .with_prop("http_method", call_method);
    if !url.is_empty() {
        new_edge = new_edge.with_prop("url", url);
    }
    if !via_service.is_empty() {
        new_edge = new_edge.with_prop("via_service", via_service);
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
        .all(|(e, u)| e == "*" || u == "*" || e == u)
}

fn canonical_service_slug(raw: &str) -> String {
    raw.chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .map(|c| c.to_ascii_lowercase())
        .collect()
}

