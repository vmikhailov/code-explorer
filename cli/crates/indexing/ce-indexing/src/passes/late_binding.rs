//! Stage 5.5: Target grounding & late-binding of `ExternalService` calls to internal `Endpoint`s.

use ce_ontology::{
    EdgeData, EndpointProtocol, EndpointVerb, NodeData, NodeKind, RelationshipKind, TargetRefKind,
};
use rustc_hash::{FxHashMap, FxHashSet};

use crate::graph::{NodeIdx, WorkGraph};
use crate::ids::normalize_route;
use crate::passes::{GraphPass, PassContext, PassStats};

pub struct LateBindingPass;

struct EndpointCand {
    idx: NodeIdx,
    protocol: EndpointProtocol,
    verb: EndpointVerb,
    route: String,
    proj: Option<NodeIdx>,
}

struct ProjectMeta {
    idx: NodeIdx,
    name_low: String,
    dir_low: String,
    compact_stem: String,
    callable: bool,
}

impl GraphPass for LateBindingPass {
    fn name(&self) -> &'static str {
        "5.5_late_binding"
    }

    fn run(&self, ctx: &mut PassContext<'_>) -> PassStats {
        let mut stats = PassStats::default();
        let endpoints: Vec<EndpointCand> = ctx
            .graph
            .nodes_of_kind(NodeKind::Endpoint)
            .filter_map(|idx| match ctx.graph.data(idx) {
                NodeData::Endpoint(ep)
                    if ep.protocol.is_rest() || is_rpc_protocol(ep.protocol) =>
                {
                    Some(EndpointCand {
                        idx,
                        protocol: ep.protocol,
                        verb: ep.http_method,
                        route: normalize_route("", &ep.route),
                        proj: ctx.graph.owner_project(idx),
                    })
                }
                _ => None,
            })
            .collect();

        let mut projs_with_eps: FxHashSet<NodeIdx> = FxHashSet::default();
        for ep in &endpoints {
            if let Some(p) = ep.proj {
                projs_with_eps.insert(p);
            }
        }

        let projects: Vec<ProjectMeta> = ctx
            .graph
            .nodes_of_kind(NodeKind::Project)
            .filter_map(|pidx| {
                let NodeData::Project(p) = ctx.graph.data(pidx) else {
                    return None;
                };
                if p.is_test
                    || p.is_aggregator
                    || ce_semantics::typed_bridge::is_infra_service_ecosystem(&p.ecosystem)
                {
                    return None;
                }
                let node = ctx.graph.node(pidx);
                let name_low = node.name.to_ascii_lowercase();
                let dir_low = node
                    .path
                    .as_deref()
                    .and_then(|s| s.replace('\\', "/").rsplit('/').next().map(str::to_owned))
                    .unwrap_or_default()
                    .to_ascii_lowercase();
                let compact_stem = normalize_service_token(&name_low);
                let has_eps = projs_with_eps.contains(&pidx);
                let callable = has_eps
                    || !p.role.eq_ignore_ascii_case("Library")
                    || ce_semantics::typed_bridge::is_worker_project_type(&p.project_type);
                Some(ProjectMeta {
                    idx: pidx,
                    name_low,
                    dir_low,
                    compact_stem,
                    callable,
                })
            })
            .collect();

        // Collect called method names per file for bare RPC service bindings (e.g. @DubboReference).
        let mut called_methods_by_file: FxHashMap<NodeIdx, FxHashSet<String>> = FxHashMap::default();
        for uref in &ctx.scratch.unresolved_refs {
            if let Some(fidx) = ctx.graph.owner_file(uref.source) {
                let tail = uref
                    .target_name
                    .rsplit(['.', ':', '/'])
                    .next()
                    .unwrap_or(&uref.target_name)
                    .to_ascii_lowercase();
                if !tail.is_empty() {
                    called_methods_by_file.entry(fidx).or_default().insert(tail);
                }
            }
        }
        for cs in &ctx.scratch.call_slices {
            if let Some(fidx) = ctx.graph.owner_file(cs.caller) {
                let m = cs.callee_name.to_ascii_lowercase();
                if !m.is_empty() {
                    called_methods_by_file.entry(fidx).or_default().insert(m);
                }
            }
        }

        let ext_nodes = ctx.graph.collect_kind(NodeKind::ExternalService);
        let mut canonical_ext_by_host: FxHashMap<String, NodeIdx> = FxHashMap::default();
        for ext_idx in ext_nodes {
            let (raw_target, target_kind, raw_name, svc_name, verb, es_protocol) =
                match ctx.graph.data(ext_idx) {
                    NodeData::ExternalService(es) => (
                        es.target.clone(),
                        es.target_kind,
                        ctx.graph.node(ext_idx).name.clone(),
                        es.service_name.clone(),
                        es.http_method,
                        es.protocol,
                    ),
                    _ => continue,
                };

            if is_wildcard_garbage_target(&raw_target, &raw_name)
                || is_placeholder_service_ext(&raw_target, &raw_name)
            {
                if ctx.graph.tombstone_node(ext_idx) {
                    stats.nodes_pruned += 1;
                }
                continue;
            }

            // Still-unresolved symbolic/template expressions after Stage 5.2 are pruned unless
            // a TemplateExpr carries a concrete external host (e.g. `https://api.example.com/${id}/ping`)
            // or belongs to a pure client SPA health/probe template (`${serviceUrl}/ping`).
            let spa_proj = ctx.graph.owner_project(ext_idx).or_else(|| {
                ctx.graph
                    .in_edges(ext_idx)
                    .filter(|e| e.kind == RelationshipKind::ServiceCall)
                    .find_map(|e| ctx.graph.owner_project(e.from))
            });
            let keep_spa_template = target_kind == TargetRefKind::TemplateExpr
                && raw_target.contains('/')
                && (raw_name.eq_ignore_ascii_case("unknown-service")
                    || !is_generic_host_token(&raw_name.to_ascii_lowercase()))
                && has_frontend_pkg_without_server_endpoints(ctx.graph, spa_proj);
            if target_kind == TargetRefKind::SymbolExpr
                || (target_kind == TargetRefKind::TemplateExpr
                    && extract_host_from_url(&raw_target).is_none()
                    && !keep_spa_template)
            {
                if ctx.graph.tombstone_node(ext_idx) {
                    stats.nodes_pruned += 1;
                }
                continue;
            }

            let target_path = match target_kind {
                TargetRefKind::RelativeRoute | TargetRefKind::Concrete => {
                    extract_route_path(&raw_target)
                }
                TargetRefKind::TemplateExpr => extract_route_path(&raw_target),
                TargetRefKind::SymbolExpr => None,
            };

            let url_host = extract_host_from_url(&raw_target)
                .or_else(|| svc_name.clone().filter(|s| !s.is_empty() && !s.contains('/')))
                .or_else(|| extract_host_from_url(&raw_name));

            let is_rpc = is_rpc_protocol(es_protocol) || is_rpc_scheme(&raw_target);
            let matched_eps: Vec<NodeIdx> = if endpoints.is_empty() {
                Vec::new()
            } else if is_rpc {
                let host_tok = url_host.as_deref().unwrap_or(&raw_name);
                let file_methods = ctx
                    .graph
                    .owner_file(ext_idx)
                    .and_then(|f| called_methods_by_file.get(&f));
                endpoints
                    .iter()
                    .filter(|ep| is_rpc_protocol(ep.protocol) || ep.route.starts_with('/'))
                    .filter(|ep| {
                        rpc_routes_match(
                            &ep.route,
                            host_tok,
                            target_path.as_deref(),
                            file_methods,
                        )
                    })
                    .map(|ep| ep.idx)
                    .collect()
            } else if let Some(tp) = target_path.as_deref() {
                let explicit_proj = url_host
                    .as_deref()
                    .and_then(|h| match_host_to_project(h, &projects));
                let third_party_unmatched = url_host.as_deref().is_some_and(|h| {
                    explicit_proj.is_none() && is_public_third_party_domain(h)
                });
                if third_party_unmatched
                    || (explicit_proj.is_none() && is_generic_probe_route(tp))
                {
                    Vec::new()
                } else {
                    let mut cands: Vec<&EndpointCand> = if target_kind == TargetRefKind::TemplateExpr
                        && (tp.contains('$') || tp.contains('{'))
                    {
                        Vec::new()
                    } else {
                        let exact: Vec<&EndpointCand> = endpoints
                            .iter()
                            .filter(|ep| ep.protocol.is_rest())
                            .filter(|ep| {
                                verb.is_none_or(|v| {
                                    v == ep.verb
                                        || matches!(ep.verb, EndpointVerb::All | EndpointVerb::Any)
                                }) && routes_match(&ep.route, tp)
                            })
                            .collect();
                        if !exact.is_empty() {
                            exact
                        } else {
                            endpoints
                                .iter()
                                .filter(|ep| ep.protocol.is_rest())
                                .filter(|ep| {
                                    verb.is_none_or(|v| {
                                        v == ep.verb
                                            || matches!(
                                                ep.verb,
                                                EndpointVerb::All | EndpointVerb::Any
                                            )
                                    }) && routes_match_resource_prefix(&ep.route, tp)
                                })
                                .collect()
                        }
                    };
                    if let Some(target_proj) = explicit_proj {
                        cands.retain(|ep| ep.proj == Some(target_proj));
                    } else {
                        let distinct_projs: FxHashSet<Option<NodeIdx>> =
                            cands.iter().map(|ep| ep.proj).collect();
                        if distinct_projs.len() > 1 {
                            cands.clear();
                        }
                    }
                    cands.into_iter().map(|ep| ep.idx).collect()
                }
            } else {
                Vec::new()
            };

            let bound_any_ep = !matched_eps.is_empty();
            let callers: Vec<NodeIdx> = ctx
                .graph
                .in_edges(ext_idx)
                .filter(|e| e.kind == RelationshipKind::ServiceCall)
                .map(|e| e.from)
                .collect();
            for ep_idx in matched_eps {
                if ctx
                    .graph
                    .add_edge(ext_idx, ep_idx, RelationshipKind::CallsEndpoint, EdgeData::None)
                    .is_some()
                {
                    stats.edges_added += 1;
                }
                for &caller in &callers {
                    if ctx
                        .graph
                        .add_edge(caller, ep_idx, RelationshipKind::CallsEndpoint, EdgeData::None)
                        .is_some()
                    {
                        stats.edges_added += 1;
                    }
                }
            }

            if target_kind == TargetRefKind::RelativeRoute {
                let owner_proj = ctx.graph.owner_project(ext_idx);
                let keep_spa_relative = !bound_any_ep
                    && target_path.is_some()
                    && (is_pure_client_spa_caller(ctx.graph, owner_proj)
                        || has_generated_api_client(ctx.graph, owner_proj));
                if !keep_spa_relative && ctx.graph.tombstone_node(ext_idx) {
                    stats.nodes_pruned += 1;
                }
                continue;
            }

            // Bind internal workspace service references & runtime HTTP/workers.dev hostnames
            // to the matching internal `Project` via `SERVICE_CALL` (never `DependsOn`).
            let candidate_host = url_host.as_deref().unwrap_or(&raw_name);
            if let Some(target_proj) = match_host_to_project(candidate_host, &projects) {
                for &caller in &callers {
                    if let Some(caller_proj) = ctx.graph.owner_project(caller)
                        && caller_proj != target_proj
                        && ctx
                            .graph
                            .add_edge(
                                caller_proj,
                                target_proj,
                                RelationshipKind::ServiceCall,
                                EdgeData::None,
                            )
                            .is_some()
                    {
                        stats.edges_added += 1;
                    }
                }
                let is_non_url_binding =
                    !raw_target.contains("://") && !is_rpc_protocol(es_protocol);
                if is_non_url_binding && ctx.graph.tombstone_node(ext_idx) {
                    stats.nodes_pruned += 1;
                    continue;
                }
            }

            // Normalize display name to hostname and deduplicate identical external hosts.
            let norm_host = svc_name
                .as_deref()
                .filter(|s| !s.is_empty() && !s.contains("://"))
                .map(|s| s.to_owned())
                .or_else(|| extract_host_from_url(&raw_target))
                .or_else(|| extract_host_from_url(&raw_name))
                .map(normalize_loopback_host);
            if let Some(host) = norm_host {
                let host_key = host
                    .split(':')
                    .next()
                    .unwrap_or(&host)
                    .to_ascii_lowercase();
                if is_loopback_host(&host_key)
                    && !bound_any_ep
                    && target_path
                        .as_deref()
                        .is_none_or(is_generic_probe_route)
                    && ctx.graph.tombstone_node(ext_idx)
                {
                    stats.nodes_pruned += 1;
                    continue;
                }
                if ctx.graph.node(ext_idx).name != host {
                    ctx.graph.node_mut(ext_idx).name = host.clone();
                }
                let target_dedup = if is_rpc {
                    raw_target.trim().to_ascii_lowercase()
                } else {
                    target_path.as_deref().unwrap_or("").to_ascii_lowercase()
                };
                let dedup_key = format!("{host_key}|{target_dedup}");
                if let Some(&canonical) = canonical_ext_by_host.get(&dedup_key) {
                    if canonical != ext_idx && ctx.graph.merge_and_tombstone(ext_idx, canonical) {
                        stats.nodes_pruned += 1;
                    }
                } else {
                    canonical_ext_by_host.insert(dedup_key, ext_idx);
                }
            } else {
                let raw_dedup_key = raw_ext_dedup_key(&raw_name, &raw_target);
                if let Some(&canonical) = canonical_ext_by_host.get(&raw_dedup_key) {
                    if canonical != ext_idx && ctx.graph.merge_and_tombstone(ext_idx, canonical) {
                        stats.nodes_pruned += 1;
                    }
                } else {
                    canonical_ext_by_host.insert(raw_dedup_key, ext_idx);
                }
            }
        }

        // Also late-bind newly folded/propagated HTTP client call slices that lacked a literal in L4.
        let slices = ctx.scratch.call_slices.clone();
        for cs in &slices {
            let Some(ref val) = cs.resolved_value else {
                continue;
            };
            if cs.arg_index != 0 || !ctx.graph.is_alive(cs.caller) {
                continue;
            }
            let Some(route_path) = extract_route_path(val) else {
                continue;
            };
            if !looks_like_http_call(&cs.callee_name) {
                continue;
            }
            let url_host = extract_host_from_url(val);
            let explicit_proj = url_host
                .as_deref()
                .and_then(|h| match_host_to_project(h, &projects));
            if explicit_proj.is_none() && is_generic_probe_route(&route_path) {
                continue;
            }
            let cands: Vec<&EndpointCand> = endpoints
                .iter()
                .filter(|ep| ep.protocol.is_rest() && routes_match(&ep.route, &route_path))
                .filter(|ep| explicit_proj.is_none_or(|tp| ep.proj == Some(tp)))
                .collect();
            let distinct: FxHashSet<Option<NodeIdx>> = cands.iter().map(|e| e.proj).collect();
            if cands.len() == 1 || (explicit_proj.is_some() && distinct.len() == 1) {
                let ep_idx = cands[0].idx;
                if ctx
                    .graph
                    .add_edge(cs.caller, ep_idx, RelationshipKind::CallsEndpoint, EdgeData::None)
                    .is_some()
                {
                    stats.edges_added += 1;
                }
            }
        }

        stats
    }
}

fn normalize_loopback_host(h: String) -> String {
    let base = h.split(':').next().unwrap_or(&h);
    if is_loopback_host(&base.to_ascii_lowercase()) {
        base.to_owned()
    } else {
        h
    }
}

fn raw_ext_dedup_key(raw_name: &str, raw_target: &str) -> String {
    format!(
        "raw|{}|{}",
        raw_name.trim().to_ascii_lowercase(),
        raw_target.trim().to_ascii_lowercase()
    )
}

fn looks_like_http_call(callee_name: &str) -> bool {
    let low_m = callee_name.to_ascii_lowercase();
    low_m.starts_with("get")
        || low_m.starts_with("post")
        || low_m.starts_with("put")
        || low_m.starts_with("delete")
        || low_m.starts_with("patch")
        || low_m == "fetch"
}

fn is_rpc_protocol(proto: EndpointProtocol) -> bool {
    matches!(
        proto,
        EndpointProtocol::Grpc | EndpointProtocol::Rpc | EndpointProtocol::Dubbo | EndpointProtocol::Tri
    )
}

fn is_rpc_scheme(raw_target: &str) -> bool {
    let t = raw_target.trim().to_ascii_lowercase();
    t.starts_with("grpc://") || t.starts_with("dubbo://") || t.starts_with("tri://")
}

fn is_loopback_host(host: &str) -> bool {
    matches!(host, "localhost" | "127.0.0.1" | "0.0.0.0" | "::1")
}

fn is_placeholder_service_ext(raw_target: &str, raw_name: &str) -> bool {
    let host = extract_host_from_url(raw_target)
        .unwrap_or_else(|| raw_name.trim().to_owned())
        .split(':')
        .next()
        .unwrap_or("")
        .to_ascii_lowercase();
    matches!(host.as_str(), "app" | "api" | "svc" | "service")
}

fn is_generic_probe_route(route: &str) -> bool {
    let r = route.trim().trim_end_matches('/').to_ascii_lowercase();
    matches!(
        r.as_str(),
        "/health" | "/healthz" | "/ready" | "/readyz" | "/live" | "/metrics" | "/status" | "/ping"
    ) || r.starts_with("/realms/")
}

fn is_wildcard_garbage_target(raw_target: &str, raw_name: &str) -> bool {
    let t = raw_target.trim();
    let n = raw_name.trim();
    t.contains('*') || n.contains('*')
}

fn is_generic_host_token(tok: &str) -> bool {
    matches!(
        tok,
        "" | "*" | "app" | "api" | "svc" | "service" | "localhost" | "unknown-service"
    ) || matches!(tok, "127.0.0.1" | "0.0.0.0" | "::1")
}

fn has_generated_api_client(graph: &WorkGraph, proj_opt: Option<NodeIdx>) -> bool {
    let Some(pidx) = proj_opt else {
        return false;
    };
    graph.nodes_of_kind(NodeKind::File).any(|fidx| {
        graph.owner_project(fidx) == Some(pidx)
            && graph.node(fidx).path.as_deref().is_some_and(|p| {
                let low = p.to_ascii_lowercase();
                low.ends_with(".gen.ts") || low.ends_with(".gen.js")
            })
    })
}

fn has_frontend_pkg_without_server_endpoints(
    graph: &WorkGraph,
    proj_opt: Option<NodeIdx>,
) -> bool {
    let Some(pidx) = proj_opt else {
        return false;
    };
    let has_fe_pkg = graph.out_edges(pidx).any(|e| {
        e.kind == RelationshipKind::DependsOn
            && graph.node(e.to).kind() == NodeKind::Package
            && ce_semantics::typed_bridge::is_frontend_app_package(&graph.node(e.to).name)
    });
    if !has_fe_pkg {
        return false;
    }
    !graph
        .nodes_of_kind(NodeKind::Endpoint)
        .any(|ep_idx| graph.owner_project(ep_idx) == Some(pidx))
}

fn is_pure_client_spa_caller(graph: &WorkGraph, proj_opt: Option<NodeIdx>) -> bool {
    let Some(pidx) = proj_opt else {
        return false;
    };
    let has_fe_pkg = graph.out_edges(pidx).any(|e| {
        e.kind == RelationshipKind::DependsOn
            && graph.node(e.to).kind() == NodeKind::Package
            && ce_semantics::typed_bridge::is_frontend_app_package(&graph.node(e.to).name)
    });
    if !has_fe_pkg {
        return false;
    }
    graph.nodes_of_kind(NodeKind::Type).any(|tidx| {
        graph.owner_project(tidx) == Some(pidx)
            && matches!(
                graph.data(tidx),
                NodeData::Type(tp)
                    if tp.kind == ce_ontology::TypeKind::Component
                        || tp
                            .attributes
                            .iter()
                            .any(|a| a.to_ascii_lowercase().contains("component"))
            )
    })
}

fn extract_host_from_url(raw: &str) -> Option<String> {
    let (_, after_scheme) = raw.trim().split_once("://")?;
    let host = after_scheme
        .split(['/', '?', '#'])
        .next()
        .unwrap_or("")
        .trim();
    if host.is_empty() || host.contains('{') || host.contains('$') {
        None
    } else {
        Some(host.to_owned())
    }
}

fn extract_route_path(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.starts_with('/') {
        let without_q = trimmed.split(['?', '#']).next().unwrap_or(trimmed);
        return Some(normalize_route("", without_q));
    }
    let (_, after_scheme) = trimmed.split_once("://")?;
    let (_, path) = after_scheme.split_once('/')?;
    let without_q = path.split(['?', '#']).next().unwrap_or(path);
    Some(normalize_route("", without_q))
}

fn normalize_service_token(raw: &str) -> String {
    let low = raw.trim().to_ascii_lowercase();
    let stripped = low
        .strip_suffix("-staging")
        .or_else(|| low.strip_suffix("-dev"))
        .or_else(|| low.strip_suffix("-prod"))
        .unwrap_or(&low);
    stripped.replace(['-', '_'], "")
}

fn match_host_to_project(raw_host: &str, projects: &[ProjectMeta]) -> Option<NodeIdx> {
    let host_no_port = raw_host.trim().split(':').next().unwrap_or("").to_ascii_lowercase();
    if is_generic_host_token(&host_no_port) {
        return None;
    }

    // Subdomain prefix match for `*.workers.dev`.
    if let Some(sub) = host_no_port.strip_suffix(".workers.dev") {
        let sub_prefix = sub.split('.').next().unwrap_or("");
        if sub_prefix.len() >= 4 {
            let sub_norm = normalize_service_token(sub_prefix);
            let mut best: Option<(u32, NodeIdx)> = None;
            for p in projects {
                if !p.callable {
                    continue;
                }
                let score = if p.name_low == sub_prefix || p.dir_low == sub_prefix {
                    100
                } else if p.compact_stem == sub_norm {
                    90
                } else {
                    0
                };
                if score > 0 && best.is_none_or(|(bs, _)| score > bs) {
                    best = Some((score, p.idx));
                }
            }
            if let Some((_, pidx)) = best {
                return Some(pidx);
            }
        }
        return None;
    }

    let candidate_labels: Vec<&str> = if host_no_port.contains('.') {
        host_no_port
            .split('.')
            .filter(|l| !is_generic_host_token(l) && !is_common_tld_or_env(l))
            .collect()
    } else {
        vec![host_no_port.as_str()]
    };

    let mut best: Option<(u32, NodeIdx)> = None;
    for label in candidate_labels {
        let norm = normalize_service_token(label);
        if norm.len() < 3 {
            continue;
        }
        for p in projects {
            if !p.callable {
                continue;
            }
            let score = if p.name_low == label || p.dir_low == label {
                100
            } else if p.compact_stem == norm && norm.len() >= 4 {
                90
            } else if label.len() >= 3 && p.dir_low == label {
                85
            } else {
                0
            };
            if score > 0 && best.is_none_or(|(bs, _)| score > bs) {
                best = Some((score, p.idx));
            }
        }
    }
    best.map(|(_, pidx)| pidx)
}

fn is_common_tld_or_env(label: &str) -> bool {
    matches!(
        label,
        "com" | "org" | "net" | "io" | "dev" | "biz" | "pro" | "internal" | "local"
    ) || matches!(label, "environment" | "www")
}

fn is_public_third_party_domain(raw_host: &str) -> bool {
    let host_no_port = raw_host.trim().split(':').next().unwrap_or("");
    if let Some(tld) = host_no_port.rsplit('.').next()
        && tld.len() >= 2
        && tld.chars().all(|c| c.is_ascii_uppercase() || c == '_')
    {
        return false;
    }
    let h = host_no_port.to_ascii_lowercase();
    h.contains('.') && !h.ends_with(".internal") && !h.ends_with(".local") && !h.ends_with(".svc")
}

fn rpc_routes_match(
    ep_route: &str,
    host: &str,
    target_path: Option<&str>,
    file_methods: Option<&FxHashSet<String>>,
) -> bool {
    if let Some(tp) = target_path {
        if ep_route.eq_ignore_ascii_case(tp) {
            return true;
        }
        let ep_segs: Vec<&str> = ep_route.trim_matches('/').split('/').collect();
        let cand_segs: Vec<&str> = tp.trim_matches('/').split('/').collect();
        if ep_segs.len() == 2 && cand_segs.len() == 1 {
            let svc_stem = ep_segs[0]
                .to_ascii_lowercase()
                .trim_end_matches("impl")
                .trim_end_matches("service")
                .to_owned();
            let host_stem = host
                .trim()
                .split(':')
                .next()
                .unwrap_or("")
                .to_ascii_lowercase();
            let ep_m = ep_segs[1].to_ascii_lowercase();
            let cand_m = cand_segs[0]
                .to_ascii_lowercase()
                .trim_end_matches("async")
                .to_owned();
            if svc_stem == host_stem && ep_m == cand_m {
                return true;
            }
        }
        return false;
    }
    // Bare RPC reference (e.g. `dubbo://DemoService`): match `/DemoService/{method}`.
    let ep_segs: Vec<&str> = ep_route.trim_matches('/').split('/').collect();
    if ep_segs.len() != 2 {
        return false;
    }
    let host_clean = host.trim().split(':').next().unwrap_or("");
    if !ep_segs[0].eq_ignore_ascii_case(host_clean) {
        return false;
    }
    file_methods.is_none_or(|ms| ms.contains(&ep_segs[1].to_ascii_lowercase()))
}

fn strip_api_prefix<'a>(segs: &'a [&'a str]) -> &'a [&'a str] {
    if let Some(api_idx) = segs.iter().position(|s| s.eq_ignore_ascii_case("api")) {
        let after_api = &segs[api_idx + 1..];
        if after_api.len() >= 2 && is_version_seg(after_api[0]) {
            return &after_api[1..];
        }
        if api_idx == 0 && !after_api.is_empty() {
            return after_api;
        }
    }
    if segs.len() >= 2 && is_version_seg(segs[0]) {
        &segs[1..]
    } else {
        segs
    }
}

fn routes_match_resource_prefix(template: &str, candidate: &str) -> bool {
    let t_segs: Vec<&str> = template
        .trim_matches('/')
        .split('/')
        .filter(|s| !s.is_empty())
        .collect();
    let c_segs: Vec<&str> = candidate
        .trim_matches('/')
        .split('/')
        .filter(|s| !s.is_empty())
        .collect();
    if t_segs.is_empty() || c_segs.is_empty() || is_api_prefix_only(&t_segs) || is_api_prefix_only(&c_segs) {
        return false;
    }
    let t_stripped = strip_api_prefix(&t_segs);
    let c_stripped = strip_api_prefix(&c_segs);
    t_stripped.len() == 2
        && c_stripped.len() == 1
        && !is_param_segment(t_stripped[0])
        && !is_param_segment(c_stripped[0])
        && t_stripped[0].eq_ignore_ascii_case(c_stripped[0])
}

fn is_version_seg(seg: &str) -> bool {
    let b = seg.as_bytes();
    b.len() >= 2
        && (b[0] == b'v' || b[0] == b'V')
        && b[1..].iter().all(|c| c.is_ascii_digit())
}

fn is_api_prefix_only(segs: &[&str]) -> bool {
    match segs {
        [a] => a.eq_ignore_ascii_case("api"),
        [a, b] => a.eq_ignore_ascii_case("api") && is_version_seg(b),
        _ => false,
    }
}

/// Segment-aware route matcher supporting `/api`/`/api/v1` stripping, `{param}`, `:param`, `<param>`,
/// and trailing-suffix matching (never wildcard `*` or prefix-only `/api`/`/api/v1` endpoints).
fn routes_match(template: &str, candidate: &str) -> bool {
    if template.eq_ignore_ascii_case(candidate) {
        return true;
    }
    let t_segs: Vec<&str> = template
        .trim_matches('/')
        .split('/')
        .filter(|s| !s.is_empty())
        .collect();
    let c_segs: Vec<&str> = candidate
        .trim_matches('/')
        .split('/')
        .filter(|s| !s.is_empty())
        .collect();
    if t_segs.is_empty()
        || c_segs.is_empty()
        || is_api_prefix_only(&t_segs)
        || t_segs.iter().all(|s| is_param_segment(s))
        || c_segs
            .iter()
            .all(|s| is_param_segment(s) || s.contains('$') || s.contains('{'))
        || c_segs.iter().any(|s| s.contains('*'))
    {
        return false;
    }
    if segs_equal_params(&t_segs, &c_segs) {
        return true;
    }
    let t_stripped = strip_api_prefix(&t_segs);
    let c_stripped = strip_api_prefix(&c_segs);
    if segs_equal_params(t_stripped, c_stripped) {
        return true;
    }
    if t_stripped.len() >= 2 && c_stripped.len() > t_stripped.len() {
        let offset = c_stripped.len() - t_stripped.len();
        return segs_equal_params(t_stripped, &c_stripped[offset..]);
    }
    false
}

fn segs_equal_params(t_segs: &[&str], c_segs: &[&str]) -> bool {
    t_segs.len() == c_segs.len()
        && t_segs.iter().zip(c_segs.iter()).all(|(&ts, &cs)| {
            ts.eq_ignore_ascii_case(cs)
                || (is_param_segment(ts) && !cs.contains('*'))
        })
}

fn is_param_segment(seg: &str) -> bool {
    (seg.starts_with('{') && seg.ends_with('}'))
        || (seg.starts_with('<') && seg.ends_with('>'))
        || seg.starts_with(':')
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rpc_routes_match_strips_impl_before_service() {
        assert!(
            rpc_routes_match("/OrdersServiceImpl/Create", "orders", Some("Create"), None),
            "OrdersServiceImpl must strip `impl` before `service` to match host `orders`"
        );
        assert!(
            rpc_routes_match("/OrdersService/Create", "orders", Some("CreateAsync"), None),
            "OrdersService must still match host `orders` with Async suffix stripped"
        );
    }
}
