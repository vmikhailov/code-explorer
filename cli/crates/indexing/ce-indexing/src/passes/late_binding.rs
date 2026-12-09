//! Stage 5.5: Target grounding & late-binding of `ExternalService` calls to internal `Endpoint`s.

use ce_ontology::{EdgeData, EndpointVerb, NodeData, NodeKind, RelationshipKind, TargetRefKind};

use crate::graph::NodeIdx;
use crate::ids::normalize_route;
use crate::passes::{GraphPass, PassContext, PassStats};

pub struct LateBindingPass;

impl GraphPass for LateBindingPass {
    fn name(&self) -> &'static str {
        "5.5_late_binding"
    }

    fn run(&self, ctx: &mut PassContext<'_>) -> PassStats {
        let mut stats = PassStats::default();
        let endpoints: Vec<(NodeIdx, EndpointVerb, String, Option<NodeIdx>)> = ctx
            .graph
            .nodes_of_kind(NodeKind::Endpoint)
            .filter_map(|idx| match ctx.graph.data(idx) {
                NodeData::Endpoint(ep) if ep.protocol.is_rest() => Some((
                    idx,
                    ep.http_method,
                    normalize_route("", &ep.route),
                    ctx.graph.owner_project(idx),
                )),
                _ => None,
            })
            .collect();

        // Index workspace projects by lowercase name / slug for internal service-binding resolution.
        let project_by_name: rustc_hash::FxHashMap<String, NodeIdx> = ctx
            .graph
            .nodes_of_kind(NodeKind::Project)
            .map(|pidx| (ctx.graph.node(pidx).name.to_ascii_lowercase(), pidx))
            .collect();

        let ext_nodes = ctx.graph.collect_kind(NodeKind::ExternalService);
        let mut canonical_ext_by_host: rustc_hash::FxHashMap<String, NodeIdx> =
            rustc_hash::FxHashMap::default();
        for ext_idx in ext_nodes {
            let (raw_target, target_kind, raw_name, svc_name, verb) = match ctx.graph.data(ext_idx) {
                NodeData::ExternalService(es) => (
                    es.target.clone(),
                    es.target_kind,
                    ctx.graph.node(ext_idx).name.clone(),
                    es.service_name.clone(),
                    es.http_method,
                ),
                _ => continue,
            };

            // Still-unresolved symbolic/template expressions after Stage 5.2 cannot represent a
            // real external service — prune cleanly without string-prefix heuristics.
            if matches!(target_kind, TargetRefKind::SymbolExpr | TargetRefKind::TemplateExpr) {
                if ctx.graph.tombstone_node(ext_idx) {
                    stats.nodes_pruned += 1;
                }
                continue;
            }

            let target_path = match target_kind {
                TargetRefKind::RelativeRoute => extract_route_path(&raw_target),
                TargetRefKind::Concrete => extract_route_path(&raw_target),
                TargetRefKind::SymbolExpr | TargetRefKind::TemplateExpr => None,
            };

            let matched_ep = if endpoints.is_empty() {
                None
            } else {
                target_path.as_deref().and_then(|tp| {
                    endpoints.iter().find(|(_, ep_verb, ep_route, _)| {
                        let verb_ok = verb.is_none_or(|v| {
                            v == *ep_verb || matches!(ep_verb, EndpointVerb::All | EndpointVerb::Any)
                        });
                        verb_ok && routes_match(ep_route, tp)
                    })
                })
            };

            if let Some(&(ep_idx, _, _, _)) = matched_ep {
                if ctx
                    .graph
                    .add_edge(ext_idx, ep_idx, RelationshipKind::CallsEndpoint, EdgeData::None)
                    .is_some()
                {
                    stats.edges_added += 1;
                }
                // Connect direct callers of the external service straight to the bound internal Endpoint.
                let callers: Vec<NodeIdx> = ctx
                    .graph
                    .in_edges(ext_idx)
                    .filter(|e| e.kind == RelationshipKind::ServiceCall)
                    .map(|e| e.from)
                    .collect();
                for caller in callers {
                    if ctx
                        .graph
                        .add_edge(caller, ep_idx, RelationshipKind::CallsEndpoint, EdgeData::None)
                        .is_some()
                    {
                        stats.edges_added += 1;
                    }
                }
            }

            // Relative internal routes are never external services — prune whether bound or unbound.
            if target_kind == TargetRefKind::RelativeRoute {
                if ctx.graph.tombstone_node(ext_idx) {
                    stats.nodes_pruned += 1;
                }
                continue;
            }

            // Bind internal workspace service bindings (e.g. Cloudflare `services` binding to a workspace worker)
            // directly to the owning internal `Project` and prune the synthetic external wrapper.
            let candidate_key = svc_name
                .as_deref()
                .unwrap_or(&raw_name)
                .trim()
                .to_ascii_lowercase();
            let base_key = candidate_key
                .strip_suffix("-staging")
                .or_else(|| candidate_key.strip_suffix("-dev"))
                .or_else(|| candidate_key.strip_suffix("-prod"))
                .unwrap_or(&candidate_key);
            if let Some(&target_proj) = project_by_name
                .get(&candidate_key)
                .or_else(|| project_by_name.get(base_key))
            {
                let callers: Vec<NodeIdx> = ctx
                    .graph
                    .in_edges(ext_idx)
                    .filter(|e| e.kind == RelationshipKind::ServiceCall)
                    .map(|e| e.from)
                    .collect();
                for caller in callers {
                    if let Some(caller_proj) = ctx.graph.owner_project(caller)
                        && caller_proj != target_proj
                        && ctx
                            .graph
                            .add_edge(
                                caller_proj,
                                target_proj,
                                RelationshipKind::DependsOn,
                                EdgeData::None,
                            )
                            .is_some()
                    {
                        stats.edges_added += 1;
                    }
                }
                if ctx.graph.tombstone_node(ext_idx) {
                    stats.nodes_pruned += 1;
                }
                continue;
            }

            // Normalize display name to hostname and deduplicate identical external hosts.
            let norm_host = svc_name
                .as_deref()
                .filter(|s| !s.is_empty() && !s.contains("://"))
                .map(|s| s.to_owned())
                .or_else(|| extract_host_from_url(&raw_target))
                .or_else(|| extract_host_from_url(&raw_name));
            if let Some(host) = norm_host {
                let host_key = host.to_ascii_lowercase();
                if ctx.graph.node(ext_idx).name != host {
                    ctx.graph.node_mut(ext_idx).name = host.clone();
                }
                if let Some(&canonical) = canonical_ext_by_host.get(&host_key) {
                    if canonical != ext_idx && ctx.graph.merge_and_tombstone(ext_idx, canonical) {
                        stats.nodes_pruned += 1;
                    }
                } else {
                    canonical_ext_by_host.insert(host_key, ext_idx);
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
            let low_m = cs.callee_name.to_ascii_lowercase();
            let looks_http = low_m.starts_with("get")
                || low_m.starts_with("post")
                || low_m.starts_with("put")
                || low_m.starts_with("delete")
                || low_m.starts_with("patch")
                || low_m == "fetch";
            if !looks_http {
                continue;
            }
            if let Some(&(ep_idx, _, _, _)) = endpoints.iter().find(|(_, _, r, _)| routes_match(r, &route_path))
                && ctx
                    .graph
                    .add_edge(cs.caller, ep_idx, RelationshipKind::CallsEndpoint, EdgeData::None)
                    .is_some()
            {
                stats.edges_added += 1;
            }
        }

        stats
    }
}

fn extract_host_from_url(raw: &str) -> Option<String> {
    let after_scheme = raw
        .trim()
        .strip_prefix("https://")
        .or_else(|| raw.trim().strip_prefix("http://"))?;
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
    let after_scheme = trimmed
        .strip_prefix("https://")
        .or_else(|| trimmed.strip_prefix("http://"))?;
    let (_, path) = after_scheme.split_once('/')?;
    let without_q = path.split(['?', '#']).next().unwrap_or(path);
    Some(normalize_route("", without_q))
}

/// Segment-aware route matcher supporting `{param}`, `:param`, `<param>`, and `*` wildcards.
fn routes_match(template: &str, candidate: &str) -> bool {
    if template.eq_ignore_ascii_case(candidate) {
        return true;
    }
    let t_segs: Vec<&str> = template.trim_matches('/').split('/').collect();
    let c_segs: Vec<&str> = candidate.trim_matches('/').split('/').collect();
    if t_segs.len() != c_segs.len() {
        return false;
    }
    t_segs.iter().zip(c_segs.iter()).all(|(&ts, &cs)| {
        is_param_segment(ts) || is_param_segment(cs) || ts.eq_ignore_ascii_case(cs)
    })
}

fn is_param_segment(seg: &str) -> bool {
    (seg.starts_with('{') && seg.ends_with('}'))
        || (seg.starts_with('<') && seg.ends_with('>'))
        || seg.starts_with(':')
        || seg == "*"
}
