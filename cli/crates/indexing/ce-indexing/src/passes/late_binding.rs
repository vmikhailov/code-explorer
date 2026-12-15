//! Stage 5.5: Target grounding & late-binding of `ExternalService` calls to internal `Endpoint`s.

use ce_ontology::{
    EdgeData, EndpointProtocol, EndpointVerb, NodeData, NodeKind, RelationshipKind, TargetRefKind,
};
use rustc_hash::{FxHashMap, FxHashSet};

use crate::graph::NodeIdx;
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
    name_stem: String,
    dir_stem: String,
    pkg_stem: String,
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

        // Precompute project-level SPA/generated-client/frontend flags once in O(V)
        // instead of scanning all File/Type/Endpoint nodes per ExternalService (O(E * V)).
        let mut projs_with_fe_pkg: FxHashSet<NodeIdx> = FxHashSet::default();
        for pidx in ctx.graph.nodes_of_kind(NodeKind::Project) {
            if ctx.graph.out_edges(pidx).any(|e| {
                e.kind == RelationshipKind::DependsOn
                    && ctx.graph.node(e.to).kind() == NodeKind::Package
                    && ce_semantics::typed_bridge::is_frontend_app_package(&ctx.graph.node(e.to).name)
            }) {
                projs_with_fe_pkg.insert(pidx);
            }
        }
        let mut projs_with_gen_api_client: FxHashSet<NodeIdx> = FxHashSet::default();
        for fidx in ctx.graph.nodes_of_kind(NodeKind::File) {
            if let Some(pidx) = ctx.graph.owner_project(fidx)
                && !projs_with_gen_api_client.contains(&pidx)
                && ctx.graph.node(fidx).path.as_deref().is_some_and(|p| {
                    let b = p.as_bytes();
                    (b.len() >= 7 && b[b.len() - 7..].eq_ignore_ascii_case(b".gen.ts"))
                        || (b.len() >= 7 && b[b.len() - 7..].eq_ignore_ascii_case(b".gen.js"))
                })
            {
                projs_with_gen_api_client.insert(pidx);
            }
        }
        let mut projs_with_component_type: FxHashSet<NodeIdx> = FxHashSet::default();
        if !projs_with_fe_pkg.is_empty() {
            for tidx in ctx.graph.nodes_of_kind(NodeKind::Type) {
                if let Some(pidx) = ctx.graph.owner_project(tidx)
                    && projs_with_fe_pkg.contains(&pidx)
                    && !projs_with_component_type.contains(&pidx)
                    && matches!(
                        ctx.graph.data(tidx),
                        NodeData::Type(tp)
                            if tp.kind == ce_ontology::TypeKind::Component
                                || tp
                                    .attributes
                                    .iter()
                                    .any(|a| a.to_ascii_lowercase().contains("component"))
                    )
                {
                    projs_with_component_type.insert(pidx);
                }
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
                let raw_dir_low = node
                    .path
                    .as_deref()
                    .and_then(|s| s.replace('\\', "/").rsplit('/').next().map(str::to_owned))
                    .unwrap_or_default()
                    .to_ascii_lowercase();
                let dir_low = if ce_semantics::typed_bridge::is_generic_project_folder(&raw_dir_low) {
                    String::new()
                } else {
                    raw_dir_low
                };
                let name_stem = ce_semantics::typed_bridge::normalize_service_stem(&name_low);
                let dir_stem = if dir_low.is_empty() {
                    String::new()
                } else {
                    ce_semantics::typed_bridge::normalize_service_stem(&dir_low)
                };
                let pkg_stem = p
                    .package_name
                    .as_deref()
                    .map(|pkg| {
                        let bare = pkg.rsplit('/').next().unwrap_or(pkg);
                        ce_semantics::typed_bridge::normalize_service_stem(bare)
                    })
                    .unwrap_or_default();
                let has_eps = projs_with_eps.contains(&pidx);
                let callable = has_eps
                    || (!p.role.eq_ignore_ascii_case("Library")
                        && !p.role.eq_ignore_ascii_case("App")
                        && !p.role.eq_ignore_ascii_case("CliTool"))
                    || ce_semantics::typed_bridge::is_worker_project_type(&p.project_type);
                Some(ProjectMeta {
                    idx: pidx,
                    name_low,
                    dir_low,
                    name_stem,
                    dir_stem,
                    pkg_stem,
                    callable,
                })
            })
            .collect();

        let ext_nodes = ctx.graph.collect_kind(NodeKind::ExternalService);

        // Collect called method names ONLY for files that actually own an RPC ExternalService,
        // avoiding millions of string allocations over all workspace `unresolved_refs`.
        let rpc_owner_files: FxHashSet<NodeIdx> = ext_nodes
            .iter()
            .filter_map(|&ext_idx| match ctx.graph.data(ext_idx) {
                NodeData::ExternalService(es)
                    if is_rpc_protocol(es.protocol) || is_rpc_scheme(&es.target) =>
                {
                    ctx.graph.owner_file(ext_idx)
                }
                _ => None,
            })
            .collect();
        let mut called_methods_by_file: FxHashMap<NodeIdx, FxHashSet<String>> = FxHashMap::default();
        if !rpc_owner_files.is_empty() {
            for uref in &ctx.scratch.unresolved_refs {
                if let Some(fidx) = ctx.graph.owner_file(uref.source)
                    && rpc_owner_files.contains(&fidx)
                {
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
                if let Some(fidx) = ctx.graph.owner_file(cs.caller)
                    && rpc_owner_files.contains(&fidx)
                {
                    let m = cs.callee_name.to_ascii_lowercase();
                    if !m.is_empty() {
                        called_methods_by_file.entry(fidx).or_default().insert(m);
                    }
                }
            }
        }

        let mut host_proj_cache: FxHashMap<String, Option<NodeIdx>> = FxHashMap::default();
        let mut match_host_cached = |raw_host: &str| -> Option<NodeIdx> {
            if let Some(&cached) = host_proj_cache.get(raw_host) {
                return cached;
            }
            let res = match_host_to_project(raw_host, &projects);
            host_proj_cache.insert(raw_host.to_owned(), res);
            res
        };
        let rest_trie = RestRouteTrie::build(&endpoints);
        let mut rest_match_cache: FxHashMap<(Option<EndpointVerb>, String), Vec<usize>> =
            FxHashMap::default();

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

            if target_kind == TargetRefKind::SymbolExpr {
                if ctx.graph.tombstone_node(ext_idx) {
                    stats.nodes_pruned += 1;
                }
                continue;
            }

            let (extracted_host, extracted_route, leading_rel_seg, stripped_rel_route) =
                extract_target_host_and_route(&raw_target, target_kind);

            let url_host = extracted_host
                .or_else(|| svc_name.clone().filter(|s| !s.is_empty() && !s.contains('/')))
                .or_else(|| extract_host_from_url(&raw_name));

            let leading_rel_proj = leading_rel_seg
                .as_deref()
                .and_then(&mut match_host_cached);

            let explicit_proj = url_host
                .as_deref()
                .and_then(&mut match_host_cached)
                .or(leading_rel_proj);

            let target_path = extracted_route;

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
                let third_party_unmatched = url_host.as_deref().is_some_and(|h| {
                    explicit_proj.is_none() && is_public_third_party_domain(h)
                });
                if third_party_unmatched {
                    Vec::new()
                } else {
                    let mut route_variants: Vec<&str> = Vec::with_capacity(2);
                    if let Some(sub) = stripped_rel_route.as_deref()
                        && (leading_rel_proj.is_some()
                            || leading_rel_seg
                                .as_deref()
                                .is_some_and(ce_semantics::typed_bridge::has_explicit_service_affix))
                    {
                        route_variants.push(sub);
                    }
                    route_variants.push(tp);

                    let mut found: Vec<NodeIdx> = Vec::new();
                    for cand_route in route_variants {
                        if explicit_proj.is_none() && is_generic_probe_route(cand_route) {
                            continue;
                        }
                        let matched_indices = rest_match_cache
                            .entry((verb, cand_route.to_owned()))
                            .or_insert_with(|| rest_trie.match_endpoints(&endpoints, verb, cand_route));
                        let mut cands: Vec<&EndpointCand> =
                            matched_indices.iter().map(|&i| &endpoints[i]).collect();
                        if let Some(target_proj) = explicit_proj {
                            cands.retain(|ep| ep.proj == Some(target_proj));
                        } else {
                            let distinct_projs: FxHashSet<Option<NodeIdx>> =
                                cands.iter().map(|ep| ep.proj).collect();
                            if distinct_projs.len() > 1 {
                                cands.clear();
                            }
                        }
                        if !cands.is_empty() {
                            found = cands.into_iter().map(|ep| ep.idx).collect();
                            break;
                        }
                    }
                    found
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
                let mut bound_proj = false;
                if !bound_any_ep
                    && let Some(target_proj) = leading_rel_proj
                    && let Some(seg) = leading_rel_seg.as_deref()
                    && (stripped_rel_route.is_some()
                        || ce_semantics::typed_bridge::has_explicit_service_affix(seg)
                        || seg.contains('_'))
                {
                    for &caller in &callers {
                        if let Some(caller_proj) = ctx.graph.owner_project(caller)
                            && caller_proj != target_proj
                        {
                            bound_proj = true;
                            if ctx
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
                    }
                }
                let owner_proj = ctx.graph.owner_project(ext_idx);
                let keep_spa_relative = !bound_any_ep
                    && !bound_proj
                    && target_path.is_some()
                    && owner_proj.is_some_and(|p| {
                        (projs_with_fe_pkg.contains(&p) && projs_with_component_type.contains(&p))
                            || projs_with_gen_api_client.contains(&p)
                    });
                if !keep_spa_relative && ctx.graph.tombstone_node(ext_idx) {
                    stats.nodes_pruned += 1;
                }
                continue;
            }

            // Bind internal workspace service references & runtime HTTP/workers.dev hostnames
            // to the matching internal `Project` via `SERVICE_CALL` (never `DependsOn`).
            let matched_target_proj = explicit_proj.or_else(|| {
                let candidate_host = url_host.as_deref().unwrap_or(&raw_name);
                match_host_cached(candidate_host)
            });
            if let Some(target_proj) = matched_target_proj {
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
                if (is_non_url_binding || target_kind == TargetRefKind::TemplateExpr)
                    && ctx.graph.tombstone_node(ext_idx)
                {
                    stats.nodes_pruned += 1;
                    continue;
                }
            }

            // Prune `TemplateExpr` nodes once late-binding has run:
            // - Always tombstone if already bound to an internal endpoint (avoid duplicate external noise).
            // - Tombstone unresolved non-host templates unless it belongs to a pure client SPA health/probe.
            if target_kind == TargetRefKind::TemplateExpr {
                if bound_any_ep && extract_host_from_url(&raw_target).is_none() {
                    if ctx.graph.tombstone_node(ext_idx) {
                        stats.nodes_pruned += 1;
                    }
                    continue;
                }
                if extract_host_from_url(&raw_target).is_none() {
                    let spa_proj = ctx.graph.owner_project(ext_idx).or_else(|| {
                        callers.iter().find_map(|&c| ctx.graph.owner_project(c))
                    });
                    let keep_spa_template = !bound_any_ep
                        && raw_target.contains('/')
                        && (raw_name.eq_ignore_ascii_case("unknown-service")
                            || !is_generic_host_token(&raw_name.to_ascii_lowercase()))
                        && spa_proj.is_some_and(|p| {
                            projs_with_fe_pkg.contains(&p) && !projs_with_eps.contains(&p)
                        });
                    if !keep_spa_template && ctx.graph.tombstone_node(ext_idx) {
                        stats.nodes_pruned += 1;
                        continue;
                    }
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
        let mut slice_ep_edges: Vec<(NodeIdx, NodeIdx)> = Vec::new();
        let mut slice_route_cache: FxHashMap<String, Vec<usize>> = FxHashMap::default();
        if !endpoints.is_empty() {
            for cs in &ctx.scratch.call_slices {
                let Some(ref val) = cs.resolved_value else {
                    continue;
                };
                if cs.arg_index != 0 || !ctx.graph.is_alive(cs.caller) {
                    continue;
                }
                if !looks_like_http_call(&cs.callee_name) {
                    continue;
                }
                let (url_host, route_opt, leading_seg, stripped_route) =
                    extract_target_host_and_route(val, TargetRefKind::TemplateExpr);
                let Some(route_path) = route_opt else {
                    continue;
                };
                let leading_proj = leading_seg
                    .as_deref()
                    .and_then(&mut match_host_cached);
                let explicit_proj = url_host
                    .as_deref()
                    .and_then(&mut match_host_cached)
                    .or(leading_proj);
                let cand_route = if let Some(ref sub) = stripped_route
                    && (leading_proj.is_some()
                        || leading_seg
                            .as_deref()
                            .is_some_and(ce_semantics::typed_bridge::has_explicit_service_affix))
                {
                    sub.as_str()
                } else {
                    route_path.as_str()
                };
                if explicit_proj.is_none() && is_generic_probe_route(cand_route) {
                    continue;
                }
                let matched_idx = slice_route_cache
                    .entry(cand_route.to_owned())
                    .or_insert_with(|| rest_trie.match_exact_any_verb(cand_route));
                let cands: Vec<&EndpointCand> = matched_idx
                    .iter()
                    .map(|&i| &endpoints[i])
                    .filter(|ep| explicit_proj.is_none_or(|tp| ep.proj == Some(tp)))
                    .collect();
                let distinct: FxHashSet<Option<NodeIdx>> = cands.iter().map(|e| e.proj).collect();
                if cands.len() == 1 || (explicit_proj.is_some() && distinct.len() == 1) {
                    slice_ep_edges.push((cs.caller, cands[0].idx));
                }
            }
        }
        for (caller, ep_idx) in slice_ep_edges {
            if ctx
                .graph
                .add_edge(caller, ep_idx, RelationshipKind::CallsEndpoint, EdgeData::None)
                .is_some()
            {
                stats.edges_added += 1;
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

/// Segment Trie node with static lowercase segment branches and a `{param}` wildcard branch.
#[derive(Default)]
struct RouteTrieNode {
    children: FxHashMap<String, usize>,
    param_child: Option<usize>,
    /// Indices into `endpoints: &[EndpointCand]` terminating at this node.
    endpoints: Vec<usize>,
}

struct RouteTrie {
    nodes: Vec<RouteTrieNode>,
}

impl RouteTrie {
    fn new() -> Self {
        Self {
            nodes: vec![RouteTrieNode::default()],
        }
    }

    fn insert<'a>(&mut self, segs: impl Iterator<Item = &'a str>, ep_idx: usize) {
        let mut cur = 0usize;
        for seg in segs {
            if is_param_segment(seg) {
                let next = match self.nodes[cur].param_child {
                    Some(idx) => idx,
                    None => {
                        let idx = self.nodes.len();
                        self.nodes.push(RouteTrieNode::default());
                        self.nodes[cur].param_child = Some(idx);
                        idx
                    }
                };
                cur = next;
            } else {
                let key = seg.to_ascii_lowercase();
                let next = if let Some(&idx) = self.nodes[cur].children.get(&key) {
                    idx
                } else {
                    let idx = self.nodes.len();
                    self.nodes.push(RouteTrieNode::default());
                    self.nodes[cur].children.insert(key, idx);
                    idx
                };
                cur = next;
            }
        }
        self.nodes[cur].endpoints.push(ep_idx);
    }

    /// Walks `segs` collecting all matching endpoint indices.
    /// If `collect_prefix_min_depth` is `Some(min_d)`, also collects endpoints terminating at
    /// intermediate depths `d` where `min_d <= d < segs.len()` (used by the reversed trie for
    /// trailing-suffix route matches).
    fn query(
        &self,
        segs: &[&str],
        collect_prefix_min_depth: Option<usize>,
        out: &mut Vec<usize>,
    ) {
        let mut stack: Vec<(usize, usize)> = Vec::with_capacity(8);
        stack.push((0, 0));
        while let Some((node_idx, depth)) = stack.pop() {
            let node = &self.nodes[node_idx];
            if depth == segs.len() {
                out.extend_from_slice(&node.endpoints);
                continue;
            }
            if let Some(min_d) = collect_prefix_min_depth
                && depth >= min_d
                && !node.endpoints.is_empty()
            {
                out.extend_from_slice(&node.endpoints);
            }
            let seg = segs[depth];
            if let Some(p_child) = node.param_child
                && !seg.contains('*')
            {
                stack.push((p_child, depth + 1));
            }
            if !node.children.is_empty() {
                let low = seg.to_ascii_lowercase();
                if let Some(&s_child) = node.children.get(&low) {
                    stack.push((s_child, depth + 1));
                }
            }
        }
    }
}

/// Template-aware REST endpoint index supporting exact, `{param}`/`:param`/`<param>`,
/// `/api/vN`-stripped, trailing-suffix, and single-segment resource-prefix matching in O(depth).
struct RestRouteTrie {
    exact_raw: FxHashMap<String, Vec<usize>>,
    full_trie: RouteTrie,
    stripped_rev_trie: RouteTrie,
    resource_prefix: FxHashMap<String, Vec<usize>>,
}

impl RestRouteTrie {
    fn build(endpoints: &[EndpointCand]) -> Self {
        let mut exact_raw: FxHashMap<String, Vec<usize>> = FxHashMap::default();
        let mut full_trie = RouteTrie::new();
        let mut stripped_rev_trie = RouteTrie::new();
        let mut resource_prefix: FxHashMap<String, Vec<usize>> = FxHashMap::default();

        for (i, ep) in endpoints.iter().enumerate() {
            if !ep.protocol.is_rest() {
                continue;
            }
            exact_raw
                .entry(ep.route.to_ascii_lowercase())
                .or_default()
                .push(i);

            let t_segs: Vec<&str> = ep
                .route
                .trim_matches('/')
                .split('/')
                .filter(|s| !s.is_empty())
                .collect();
            if t_segs.is_empty() || is_api_prefix_only(&t_segs) {
                continue;
            }
            let t_stripped = strip_api_prefix(&t_segs);
            if t_stripped.len() == 2 && !is_param_segment(t_stripped[0]) {
                resource_prefix
                    .entry(t_stripped[0].to_ascii_lowercase())
                    .or_default()
                    .push(i);
            }
            if t_segs.iter().all(|s| is_param_segment(s))
                || t_stripped.is_empty()
                || t_stripped.iter().all(|s| is_param_segment(s))
            {
                continue;
            }
            full_trie.insert(t_segs.iter().copied(), i);
            stripped_rev_trie.insert(t_stripped.iter().rev().copied(), i);
        }

        Self {
            exact_raw,
            full_trie,
            stripped_rev_trie,
            resource_prefix,
        }
    }

    fn match_exact_any_verb(&self, candidate: &str) -> Vec<usize> {
        let mut out: Vec<usize> = Vec::new();
        let cand_low = candidate.to_ascii_lowercase();
        if let Some(hits) = self.exact_raw.get(&cand_low) {
            out.extend_from_slice(hits);
        }
        let c_segs: Vec<&str> = candidate
            .trim_matches('/')
            .split('/')
            .filter(|s| !s.is_empty())
            .collect();
        if !c_segs.is_empty()
            && !c_segs
                .iter()
                .all(|s| is_param_segment(s) || s.contains('$') || s.contains('{'))
            && !c_segs.iter().any(|s| s.contains('*'))
        {
            let c_stripped = strip_api_prefix(&c_segs);
            if !c_stripped.is_empty()
                && !c_stripped
                    .iter()
                    .all(|s| is_param_segment(s) || s.contains('$') || s.contains('{'))
            {
                self.full_trie.query(&c_segs, None, &mut out);
                let c_stripped_rev: Vec<&str> = c_stripped.iter().rev().copied().collect();
                self.stripped_rev_trie
                    .query(&c_stripped_rev, Some(2), &mut out);
            }
        }
        if out.len() > 1 {
            out.sort_unstable();
            out.dedup();
        }
        out
    }

    fn match_endpoints(
        &self,
        endpoints: &[EndpointCand],
        verb: Option<EndpointVerb>,
        cand_route: &str,
    ) -> Vec<usize> {
        let verb_ok = |i: usize| -> bool {
            let ep = &endpoints[i];
            verb.is_none_or(|v| {
                v == ep.verb || matches!(ep.verb, EndpointVerb::All | EndpointVerb::Any)
            })
        };
        let mut exact = self.match_exact_any_verb(cand_route);
        exact.retain(|&i| verb_ok(i));
        if !exact.is_empty() {
            return exact;
        }
        let c_segs: Vec<&str> = cand_route
            .trim_matches('/')
            .split('/')
            .filter(|s| !s.is_empty())
            .collect();
        if c_segs.is_empty() || is_api_prefix_only(&c_segs) {
            return Vec::new();
        }
        let c_stripped = strip_api_prefix(&c_segs);
        if c_stripped.len() != 1 || is_param_segment(c_stripped[0]) {
            return Vec::new();
        }
        let key = c_stripped[0].to_ascii_lowercase();
        match self.resource_prefix.get(&key) {
            Some(hits) => hits.iter().copied().filter(|&i| verb_ok(i)).collect(),
            None => Vec::new(),
        }
    }
}

fn normalize_template_route(raw_path: &str) -> String {
    let without_q = raw_path.split(['?', '#']).next().unwrap_or(raw_path);
    let mut out = String::with_capacity(without_q.len() + 2);
    for seg in without_q.split('/') {
        if seg.is_empty() {
            continue;
        }
        out.push('/');
        if seg.contains("${") || (seg.starts_with('{') && seg.ends_with('}')) {
            out.push_str("{param}");
        } else {
            out.push_str(seg);
        }
    }
    if out.is_empty() {
        "/".to_owned()
    } else {
        normalize_route("", &out)
    }
}

/// Extracts `(host_hint, normalized_route, leading_rel_seg, stripped_rel_route)` from a target
/// across absolute URLs, `${expr}/path` templates, `/svc/path` relative routes, and `slug/path`
/// folded service references.
fn extract_target_host_and_route(
    raw: &str,
    target_kind: TargetRefKind,
) -> (Option<String>, Option<String>, Option<String>, Option<String>) {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return (None, None, None, None);
    }
    if trimmed.starts_with('/') {
        let route = normalize_template_route(trimmed);
        let body = route.trim_start_matches('/');
        let (leading_seg, stripped_route) = match body.split_once('/') {
            Some((first, rest)) if !first.is_empty() && !first.starts_with('{') => {
                (Some(first.to_owned()), Some(normalize_template_route(rest)))
            }
            None if !body.is_empty() && !body.starts_with('{') => (Some(body.to_owned()), None),
            _ => (None, None),
        };
        return (None, Some(route), leading_seg, stripped_route);
    }
    if let Some((scheme, after_scheme)) = trimmed.split_once("://")
        && !scheme.is_empty()
        && scheme
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'-' | b'.'))
    {
        let host = extract_host_from_url(trimmed);
        let route = after_scheme
            .split(['?', '#'])
            .next()
            .unwrap_or(after_scheme)
            .split_once('/')
            .map(|(_, path)| normalize_template_route(path));
        return (host, route, None, None);
    }
    // Template expression with a leading interpolation prefix: `${environment.ad_hub}/api/v1/...`
    // or `{environment.rates_service}/api/...`.
    if let Some(after_open) = trimmed.strip_prefix("${").or_else(|| trimmed.strip_prefix('{'))
        && let Some((expr, rest)) = after_open.split_once('}')
    {
        let hint = expr
            .trim()
            .rsplit(['.', ':', '?'])
            .next()
            .unwrap_or(expr.trim())
            .trim();
        let host_hint = (!hint.is_empty() && !hint.contains(['(', ')', ' ', '/']))
            .then(|| hint.to_owned());
        let route = rest
            .split(['?', '#'])
            .next()
            .filter(|r| r.contains('/'))
            .map(normalize_template_route);
        return (host_hint, route, None, None);
    }
    // Folded service slug + route: `domain-v2/api/v1/network-domains`
    if target_kind != TargetRefKind::SymbolExpr
        && let Some((slug, rest)) = trimmed.split_once('/')
        && !slug.is_empty()
        && !slug.contains([' ', '{', '$', '?', '#'])
    {
        return (
            Some(slug.to_owned()),
            Some(normalize_template_route(rest)),
            None,
            None,
        );
    }
    (None, extract_route_path(trimmed), None, None)
}

fn extract_host_from_url(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.starts_with('/') {
        return None;
    }
    let (scheme, after_scheme) = trimmed.split_once("://")?;
    if scheme.is_empty()
        || !scheme
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'-' | b'.'))
    {
        return None;
    }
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
        return Some(normalize_template_route(trimmed));
    }
    if let Some((scheme, after_scheme)) = trimmed.split_once("://")
        && !scheme.is_empty()
        && scheme
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'-' | b'.'))
    {
        let before_q = after_scheme.split(['?', '#']).next().unwrap_or(after_scheme);
        let (_, path) = before_q.split_once('/')?;
        return Some(normalize_template_route(path));
    }
    if let Some((slug, rest)) = trimmed.split_once('/')
        && !slug.is_empty()
        && !slug.contains([' ', '{', '$', '?', '#'])
    {
        return Some(normalize_template_route(rest));
    }
    None
}

fn match_host_to_project(raw_host: &str, projects: &[ProjectMeta]) -> Option<NodeIdx> {
    let host_no_port = raw_host
        .trim()
        .split(':')
        .next()
        .unwrap_or("")
        .to_ascii_lowercase();
    if is_generic_host_token(&host_no_port) {
        return None;
    }

    // Kubernetes / internal cluster DNS (`<svc>.<ns>.svc.cluster.local`, `<svc>.<ns>.svc`, `<svc>.cluster.local`).
    if let Some(k8s_prefix) = host_no_port
        .strip_suffix(".svc.cluster.local")
        .or_else(|| host_no_port.strip_suffix(".cluster.local"))
        .or_else(|| host_no_port.strip_suffix(".svc"))
    {
        let mut k8s_candidates: Vec<String> = Vec::new();
        for seg in k8s_prefix.split('.') {
            let s = seg.trim();
            if s.len() < 3 || is_generic_host_token(s) || is_common_tld_or_env(s) {
                continue;
            }
            k8s_candidates.push(s.to_owned());
            for suffix in ["-sc", "-svc", "-srv", "-service"] {
                if let Some(stripped) = s.strip_suffix(suffix)
                    && stripped.len() >= 3
                {
                    k8s_candidates.push(stripped.to_owned());
                }
            }
        }
        let mut best_score = 0u32;
        let mut best_proj: Option<NodeIdx> = None;
        let mut ambiguous = false;
        for label in &k8s_candidates {
            let stem = ce_semantics::typed_bridge::normalize_service_stem(label);
            if stem.len() < 3 || ce_semantics::typed_bridge::is_generic_service_stem(&stem) {
                continue;
            }
            let stem_sing = stem.trim_end_matches('s');
            let allow_prefix = label.contains('-') || label.contains('_');
            for p in projects {
                if !p.callable {
                    continue;
                }
                let score = score_project_for_label(label, &stem, stem_sing, allow_prefix, p);
                if score > best_score {
                    best_score = score;
                    best_proj = Some(p.idx);
                    ambiguous = false;
                } else if score > 0 && score == best_score && best_proj != Some(p.idx) {
                    ambiguous = true;
                }
            }
        }
        if !ambiguous && best_proj.is_some() {
            return best_proj;
        }
    }

    // Subdomain prefix match for `*.workers.dev`.
    if let Some(sub) = host_no_port.strip_suffix(".workers.dev") {
        let sub_prefix = sub.split('.').next().unwrap_or("");
        if sub_prefix.len() >= 4 {
            let sub_stem = ce_semantics::typed_bridge::normalize_service_stem(sub_prefix);
            return pick_unique_best_project(projects, |p| {
                if p.name_low == sub_prefix || (!p.dir_low.is_empty() && p.dir_low == sub_prefix) {
                    100
                } else if p.name_stem == sub_stem || p.dir_stem == sub_stem || p.pkg_stem == sub_stem {
                    90
                } else {
                    0
                }
            });
        }
        return None;
    }

    // For multi-label domains (e.g. `bff.company.biz` or `api.telegram.org`), only match the
    // leftmost subdomain label — never match a registrable apex domain (`telegram` in `api.telegram.org`).
    let is_public_domain = is_public_third_party_domain(&host_no_port);
    let candidate_labels: Vec<&str> = if host_no_port.contains('.') {
        let parts: Vec<&str> = host_no_port.split('.').collect();
        if is_public_domain && parts.len() >= 3 {
            parts
                .into_iter()
                .take(1)
                .filter(|l| !is_generic_host_token(l) && !is_common_tld_or_env(l))
                .collect()
        } else if is_public_domain {
            // Bare 2-label public domain like `telegram.org` or `github.com` is an external third-party apex.
            Vec::new()
        } else {
            parts
                .into_iter()
                .filter(|l| !is_generic_host_token(l) && !is_common_tld_or_env(l))
                .collect()
        }
    } else {
        vec![host_no_port.as_str()]
    };

    let mut best_score = 0u32;
    let mut best_proj: Option<NodeIdx> = None;
    let mut ambiguous = false;

    for label in candidate_labels {
        let stem = ce_semantics::typed_bridge::normalize_service_stem(label);
        if stem.len() < 3 || ce_semantics::typed_bridge::is_generic_service_stem(&stem) {
            continue;
        }
        let stem_sing = stem.trim_end_matches('s');
        let allow_prefix = !is_public_domain && (label.contains('-') || label.contains('_'));
        for p in projects {
            if !p.callable {
                continue;
            }
            let score = score_project_for_label(label, &stem, stem_sing, allow_prefix, p);
            if score > best_score {
                best_score = score;
                best_proj = Some(p.idx);
                ambiguous = false;
            } else if score > 0 && score == best_score && best_proj != Some(p.idx) {
                ambiguous = true;
            }
        }
    }

    if ambiguous { None } else { best_proj }
}

fn pick_unique_best_project(
    projects: &[ProjectMeta],
    scorer: impl Fn(&ProjectMeta) -> u32,
) -> Option<NodeIdx> {
    let mut best_score = 0u32;
    let mut best_proj: Option<NodeIdx> = None;
    let mut ambiguous = false;
    for p in projects {
        if !p.callable {
            continue;
        }
        let score = scorer(p);
        if score > best_score {
            best_score = score;
            best_proj = Some(p.idx);
            ambiguous = false;
        } else if score > 0 && score == best_score && best_proj != Some(p.idx) {
            ambiguous = true;
        }
    }
    if ambiguous { None } else { best_proj }
}

fn score_project_for_label(
    label: &str,
    stem: &str,
    stem_sing: &str,
    allow_prefix: bool,
    p: &ProjectMeta,
) -> u32 {
    if p.name_low == label || (!p.dir_low.is_empty() && p.dir_low == label) {
        return 100;
    }
    let has_exact_stem =
        (!p.name_stem.is_empty() && p.name_stem == stem)
            || (!p.dir_stem.is_empty() && p.dir_stem == stem)
            || (!p.pkg_stem.is_empty() && p.pkg_stem == stem);
    if has_exact_stem {
        return 92;
    }
    if stem_sing.len() >= 4 {
        let sing_match = [&p.name_stem, &p.dir_stem, &p.pkg_stem].iter().any(|ps| {
            !ps.is_empty() && ps.trim_end_matches('s') == stem_sing
        });
        if sing_match {
            return 88;
        }
    }
    if allow_prefix && stem.len() >= 8 {
        let pref_match = [&p.name_stem, &p.dir_stem, &p.pkg_stem].iter().any(|ps| {
            ps.len() > stem.len() && ps.starts_with(stem)
        });
        if pref_match {
            return 75;
        }
    }
    0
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
    if h.starts_with("environment.") || h.starts_with("env.") || h.starts_with("config.") {
        return false;
    }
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

#[cfg(test)]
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
#[cfg(test)]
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
    let t_stripped = strip_api_prefix(&t_segs);
    let c_stripped = strip_api_prefix(&c_segs);
    // Reject templates or candidates that have NO concrete (non-parameter) path segment after `/api/vN`.
    // Prevents unresolved constant routes like `/api/v1/{GLOBAL_PREFIX}/{ENDPOINT}` from matching every endpoint in the workspace.
    if t_stripped.is_empty()
        || c_stripped.is_empty()
        || t_stripped.iter().all(|s| is_param_segment(s))
        || c_stripped
            .iter()
            .all(|s| is_param_segment(s) || s.contains('$') || s.contains('{'))
    {
        return false;
    }
    if segs_equal_params(&t_segs, &c_segs) {
        return true;
    }
    if segs_equal_params(t_stripped, c_stripped) {
        return true;
    }
    if t_stripped.len() >= 2 && c_stripped.len() > t_stripped.len() {
        let offset = c_stripped.len() - t_stripped.len();
        return segs_equal_params(t_stripped, &c_stripped[offset..]);
    }
    false
}

#[cfg(test)]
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
    fn routes_match_rejects_all_param_templates_after_api_prefix() {
        assert!(!routes_match(
            "/api/v1/{GLOBAL_PREFIX}",
            "/api/v1/users"
        ));
        assert!(!routes_match(
            "/api/v1/{GLOBAL_PREFIX}/{GET_CAMPAIGN_URL}",
            "/api/v1/config/scenarios/{id}"
        ));
        assert!(routes_match(
            "/api/v1/config/scenarios/{id}",
            "/api/v1/config/scenarios/42"
        ));
    }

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

    #[test]
    fn third_party_apex_domain_never_prefix_matches_internal_service() {
        let projects = vec![
            ProjectMeta {
                idx: NodeIdx(1),
                name_low: "telegram-bot".into(),
                dir_low: "telegram-bot".into(),
                name_stem: "telegrambot".into(),
                dir_stem: "telegrambot".into(),
                pkg_stem: "telegrambot".into(),
                callable: true,
            },
            ProjectMeta {
                idx: NodeIdx(2),
                name_low: "bff".into(),
                dir_low: "bff".into(),
                name_stem: "bff".into(),
                dir_stem: "bff".into(),
                pkg_stem: "bff".into(),
                callable: true,
            },
        ];
        assert_eq!(
            match_host_to_project("api.telegram.org", &projects),
            None,
            "public third-party apex `telegram.org` must never match internal `telegram-bot`"
        );
        assert_eq!(
            match_host_to_project("bff.company.biz", &projects),
            Some(NodeIdx(2)),
            "explicit subdomain `bff.company.biz` must match internal `bff`"
        );
        let (host, route, lead, stripped) = extract_target_host_and_route(
            "/bff_service/balances?tb=https://google.com/",
            TargetRefKind::RelativeRoute,
        );
        assert_eq!(host, None);
        assert_eq!(route.as_deref(), Some("/bff_service/balances"));
        assert_eq!(lead.as_deref(), Some("bff_service"));
        assert_eq!(stripped.as_deref(), Some("/balances"));
    }

    #[test]
    fn rest_route_trie_matches_linear_oracle_exactly() {
        let ep_routes = [
            "/api/v1/users/{id}",
            "/api/v2/orders/:orderId/items",
            "/v1/catalog/products/<sku>",
            "/payments/charge",
            "/api/v1/{GLOBAL_PREFIX}",
            "/api/v1/{GLOBAL_PREFIX}/{ENDPOINT}",
            "/api/v1",
            "/health",
            "/invoices/{id}",
        ];
        let endpoints: Vec<EndpointCand> = ep_routes
            .iter()
            .enumerate()
            .map(|(i, r)| EndpointCand {
                idx: NodeIdx(i as u32 + 1),
                protocol: EndpointProtocol::Rest,
                verb: if i % 2 == 0 { EndpointVerb::Get } else { EndpointVerb::Post },
                route: (*r).to_owned(),
                proj: Some(NodeIdx(100)),
            })
            .collect();
        let trie = RestRouteTrie::build(&endpoints);

        let queries = [
            "/api/v1/users/42",
            "/users/42",
            "/gateway/api/v1/users/42",
            "/api/v2/orders/99/items",
            "/svc/orders/99/items",
            "/catalog/products/ABC-1",
            "/payments/charge",
            "/api/v1/payments/charge",
            "/invoices",
            "/api/v1/invoices",
            "/api/v1/users",
            "/api/v1",
            "/api/v1/unknown",
            "/api/v1/users/*",
            "/health",
        ];

        for q in queries {
            let mut expected_any: Vec<usize> = endpoints
                .iter()
                .enumerate()
                .filter(|(_, ep)| routes_match(&ep.route, q))
                .map(|(i, _)| i)
                .collect();
            expected_any.sort_unstable();
            assert_eq!(
                trie.match_exact_any_verb(q),
                expected_any,
                "match_exact_any_verb mismatch for query '{q}'"
            );

            for verb in [None, Some(EndpointVerb::Get), Some(EndpointVerb::Post)] {
                let verb_ok = |ep: &EndpointCand| {
                    verb.is_none_or(|v| {
                        v == ep.verb || matches!(ep.verb, EndpointVerb::All | EndpointVerb::Any)
                    })
                };
                let mut exp: Vec<usize> = endpoints
                    .iter()
                    .enumerate()
                    .filter(|(_, ep)| verb_ok(ep) && routes_match(&ep.route, q))
                    .map(|(i, _)| i)
                    .collect();
                if exp.is_empty() {
                    exp = endpoints
                        .iter()
                        .enumerate()
                        .filter(|(_, ep)| verb_ok(ep) && routes_match_resource_prefix(&ep.route, q))
                        .map(|(i, _)| i)
                        .collect();
                }
                exp.sort_unstable();
                let mut got = trie.match_endpoints(&endpoints, verb, q);
                got.sort_unstable();
                assert_eq!(
                    got, exp,
                    "match_endpoints mismatch for query '{q}' verb={verb:?}"
                );
            }
        }
    }
}
