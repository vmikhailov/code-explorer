//! Stage 5.5: Target grounding & late-binding of `ExternalService` calls to internal `Endpoint`s.

use ce_ontology::{EdgeData, EndpointVerb, NodeData, NodeKind, RelationshipKind};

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

        if endpoints.is_empty() {
            return stats;
        }

        let ext_nodes = ctx.graph.collect_kind(NodeKind::ExternalService);
        for ext_idx in ext_nodes {
            let Some((target_path, verb)) = (match ctx.graph.data(ext_idx) {
                NodeData::ExternalService(es) => {
                    extract_route_path(&es.target).map(|p| (p, es.http_method))
                }
                _ => None,
            }) else {
                continue;
            };

            let matched_ep = endpoints.iter().find(|(_, ep_verb, ep_route, _)| {
                let verb_ok = verb.is_none_or(|v| {
                    v == *ep_verb || matches!(ep_verb, EndpointVerb::All | EndpointVerb::Any)
                });
                verb_ok && routes_match(ep_route, &target_path)
            });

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
                // Prune synthetic relative-path internal `ExternalService` placeholders once bound.
                let is_relative_internal = matches!(
                    ctx.graph.data(ext_idx),
                    NodeData::ExternalService(es) if es.target.starts_with('/')
                );
                if is_relative_internal && ctx.graph.tombstone_node(ext_idx) {
                    stats.nodes_pruned += 1;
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
