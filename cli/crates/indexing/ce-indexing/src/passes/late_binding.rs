//! Stage 5.5: Target grounding & late-binding of `ExternalService` calls to internal `Endpoint`s.

use ce_ontology::{
    EdgeData, EndpointProtocol, EndpointVerb, EvidenceKind, NodeData, NodeKind, RelationshipKind,
    RolledUpEvidenceProps, ServiceCallEdgeProps, SymbolEvidenceProps, TargetRefKind,
};
use rustc_hash::{FxHashMap, FxHashSet};

use crate::graph::{NodeIdx, WorkGraph};
use crate::ids::normalize_route;
use crate::passes::{GraphPass, PassContext, PassStats};

/// Canonical node ID for unresolved runtime-only outbound HTTP calls (e.g. `fetch(url)`).
pub const ARBITRARY_INTERNET_RESOURCE_ID: &str = "ws:es:http:arbitrary-internet-resource";
/// Canonical display name for unresolved runtime-only outbound HTTP calls.
pub const ARBITRARY_INTERNET_RESOURCE_NAME: &str = "ArbitraryInternetResource";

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
        let mut endpoints: Vec<EndpointCand> = ctx
            .graph
            .nodes_of_kind(NodeKind::Endpoint)
            .filter_map(|idx| match ctx.graph.data(idx) {
                NodeData::Endpoint(ep)
                    if (ep.protocol.is_rest() || is_rpc_protocol(ep.protocol))
                        && !is_non_runtime_endpoint(ctx.graph, idx) =>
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

        // Contract-first server materialization: when a REST OpenAPI `ContractDeclaration`
        // declares an `operation_id` and its owning project contains a unique concrete non-test
        // implementing `Function` (e.g. OpenAPI Generator / Quarkus / Spring codegen interface
        // implementation) with no code-annotated `Endpoint` yet, materialize the server `Endpoint`
        // BEFORE client late-binding so outbound clients resolve directly onto it.
        materialize_contract_first_endpoints(ctx, &mut endpoints, &mut stats);

        let mut projs_with_eps: FxHashSet<NodeIdx> = FxHashSet::default();
        for ep in &endpoints {
            if let Some(p) = ep.proj {
                projs_with_eps.insert(p);
            }
        }

        let (projs_with_fe_pkg, projs_with_gen_api_client, projs_with_component_type) =
            collect_frontend_project_flags(ctx);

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
                    || matches!(
                        ce_ontology::ProjectRole::from_label(&p.role),
                        Some(
                            ce_ontology::ProjectRole::Docs
                                | ce_ontology::ProjectRole::Infra
                                | ce_ontology::ProjectRole::Script
                                | ce_ontology::ProjectRole::TestSuite
                        )
                    )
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
                    || ce_semantics::typed_bridge::is_callable_project_role(&p.role)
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

            if target_kind == TargetRefKind::Dynamic {
                continue;
            }

            if is_wildcard_garbage_target(&raw_target, &raw_name) {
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

            if is_placeholder_service_ext(&raw_target, &raw_name)
                || is_test_or_passive_only_external_service(ctx.graph, ext_idx)
            {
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
                    .filter(|ep| is_rpc_protocol(ep.protocol))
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

            let caller_edges: Vec<(NodeIdx, Option<EndpointVerb>, Option<String>)> = ctx
                .graph
                .in_edges(ext_idx)
                .filter(|e| e.kind == RelationshipKind::ServiceCall)
                .map(|e| {
                    let (ev, eu) = match &e.data {
                        EdgeData::ServiceCall(sc) => (
                            sc.http_method
                                .as_deref()
                                .and_then(EndpointVerb::from_token_ci)
                                .filter(|v| !matches!(v, EndpointVerb::Any | EndpointVerb::All)),
                            sc.url
                                .as_deref()
                                .map(str::trim)
                                .filter(|u| !u.is_empty())
                                .map(str::to_owned),
                        ),
                        _ => (None, None),
                    };
                    (e.from, ev, eu)
                })
                .collect();
            let callers: Vec<NodeIdx> = caller_edges.iter().map(|(c, _, _)| *c).collect();

            let mut bound_any_ep = false;
            if !is_rpc && !endpoints.is_empty() {
                for &(caller, edge_verb, ref edge_url) in &caller_edges {
                    let eff_verb = edge_verb.or(verb);
                    let eff_url = edge_url.as_deref().unwrap_or(&raw_target);
                    let (c_host_opt, c_route_opt, c_lead_seg, c_stripped_route) =
                        extract_target_host_and_route(eff_url, target_kind);
                    let c_host = c_host_opt.or_else(|| url_host.clone());
                    let c_lead_proj = c_lead_seg.as_deref().and_then(&mut match_host_cached);
                    let c_explicit_proj = c_host
                        .as_deref()
                        .and_then(&mut match_host_cached)
                        .or(c_lead_proj)
                        .or(explicit_proj);
                    let Some(tp) = c_route_opt.as_deref() else {
                        continue;
                    };
                    let third_party_unmatched = c_host.as_deref().is_some_and(|h| {
                        c_explicit_proj.is_none() && is_public_third_party_domain(h)
                    });
                    if third_party_unmatched {
                        continue;
                    }
                    let mut route_variants: Vec<&str> = Vec::with_capacity(2);
                    if let Some(sub) = c_stripped_route.as_deref()
                        && (c_lead_proj.is_some()
                            || c_lead_seg
                                .as_deref()
                                .is_some_and(ce_semantics::typed_bridge::has_explicit_service_affix))
                    {
                        route_variants.push(sub);
                    }
                    route_variants.push(tp);

                    let mut caller_eps: Vec<NodeIdx> = Vec::new();
                    for cand_route in route_variants {
                        let matched_indices = rest_match_cache
                            .entry((eff_verb, cand_route.to_owned()))
                            .or_insert_with(|| {
                                rest_trie.match_endpoints(&endpoints, eff_verb, cand_route)
                            });
                        let mut cands: Vec<&EndpointCand> =
                            matched_indices.iter().map(|&i| &endpoints[i]).collect();
                        if let Some(target_proj) = c_explicit_proj {
                            cands.retain(|ep| ep.proj == Some(target_proj));
                        } else {
                            let distinct_projs: FxHashSet<Option<NodeIdx>> =
                                cands.iter().map(|ep| ep.proj).collect();
                            if distinct_projs.len() > 1 {
                                cands.clear();
                            }
                        }
                        if !cands.is_empty() {
                            caller_eps = cands.into_iter().map(|ep| ep.idx).collect();
                            break;
                        }
                    }
                    for ep_idx in caller_eps {
                        bound_any_ep = true;
                        let call_ep_ev = build_calls_endpoint_evidence(
                            ctx.graph,
                            Some(ext_idx),
                            caller,
                            None,
                            eff_verb,
                        );
                        if ctx
                            .graph
                            .add_edge(
                                ext_idx,
                                ep_idx,
                                RelationshipKind::CallsEndpoint,
                                EdgeData::None,
                            )
                            .is_some()
                        {
                            stats.edges_added += 1;
                        }
                        if ctx
                            .graph
                            .add_edge(
                                caller,
                                ep_idx,
                                RelationshipKind::CallsEndpoint,
                                call_ep_ev,
                            )
                            .is_some()
                        {
                            stats.edges_added += 1;
                        }
                        if !is_passive_config_file_caller(ctx.graph, caller)
                            && let Some(caller_proj) = ctx.graph.owner_project(caller)
                            && let Some(ep_proj) = ctx.graph.owner_project(ep_idx)
                            && caller_proj != ep_proj
                        {
                            let identity = RolledUpEvidenceProps::format_edge_identity(
                                &ctx.graph.node(caller).id,
                                RelationshipKind::CallsEndpoint,
                                &ctx.graph.node(ep_idx).id,
                            );
                            if let Some((_, true)) = ctx.graph.add_or_merge_rolled_up_edge(
                                caller_proj,
                                ep_proj,
                                RelationshipKind::ServiceCall,
                                EdgeData::ServiceCall(ServiceCallEdgeProps::default()),
                                identity,
                            ) {
                                stats.edges_added += 1;
                            }
                        }
                    }
                }
            }
            if !matched_eps.is_empty() && (is_rpc || !bound_any_ep) {
                bound_any_ep = true;
                for ep_idx in matched_eps {
                    let ep_verb = match ctx.graph.data(ep_idx) {
                        NodeData::Endpoint(ep) => ep.http_method,
                        _ => EndpointVerb::Any,
                    };
                    if ctx
                        .graph
                        .add_edge(ext_idx, ep_idx, RelationshipKind::CallsEndpoint, EdgeData::None)
                        .is_some()
                    {
                        stats.edges_added += 1;
                    }
                    for &(caller, edge_verb, _) in &caller_edges {
                        if let Some(ev) = edge_verb
                            && !is_rpc
                            && ev != ep_verb
                            && !matches!(ep_verb, EndpointVerb::Any | EndpointVerb::All)
                        {
                            continue;
                        }
                        let call_ep_ev = build_calls_endpoint_evidence(
                            ctx.graph,
                            Some(ext_idx),
                            caller,
                            None,
                            edge_verb.or(Some(ep_verb)),
                        );
                        if ctx
                            .graph
                            .add_edge(
                                caller,
                                ep_idx,
                                RelationshipKind::CallsEndpoint,
                                call_ep_ev,
                            )
                            .is_some()
                        {
                            stats.edges_added += 1;
                        }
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
                let is_static_asset_path = target_path
                    .as_deref()
                    .is_some_and(ce_semantics::lexicon::is_static_asset_path);
                let is_root_or_trivial_rel = raw_name.trim() == "/"
                    || raw_target.trim() == "/"
                    || target_path
                        .as_deref()
                        .is_none_or(is_trivial_single_segment_path);
                let keep_spa_relative = !bound_any_ep
                    && !bound_proj
                    && !is_static_asset_path
                    && !is_root_or_trivial_rel
                    && !raw_target
                        .chars()
                        .any(|c| c.is_whitespace() || matches!(c, '(' | ')' | '`' | '{' | '}' | '?' | ';'))
                    && owner_proj.is_some_and(|p| {
                        (projs_with_fe_pkg.contains(&p) && projs_with_component_type.contains(&p))
                            || projs_with_gen_api_client.contains(&p)
                    });
                if !keep_spa_relative && ctx.graph.tombstone_node(ext_idx) {
                    stats.nodes_pruned += 1;
                }
                continue;
            }

            let matched_target_proj = explicit_proj.or_else(|| {
                let candidate_host = url_host.as_deref().unwrap_or(&raw_name);
                match_host_cached(candidate_host)
            });
            if finalize_or_prune_external_service(
                ctx,
                ext_idx,
                &raw_target,
                &raw_name,
                svc_name.as_deref(),
                es_protocol,
                target_kind,
                bound_any_ep,
                is_rpc,
                target_path.as_deref(),
                matched_target_proj,
                &callers,
                &projs_with_fe_pkg,
                &projs_with_eps,
                &mut canonical_ext_by_host,
                &mut stats,
            ) {
                continue;
            }
        }

        bind_resolved_call_slices(
            ctx,
            &endpoints,
            &rest_trie,
            &mut match_host_cached,
            &mut stats,
        );

        // Bind declarative `ContractDeclaration` nodes (.proto, OpenAPI, GraphQL) to server
        // `Endpoint` implementations (`IMPLEMENTS_CONTRACT`) and client `ExternalService` callers
        // (`USES_CONTRACT` + contract-mediated `CALLS_ENDPOINT` / `SERVICE_CALL`).
        bind_contract_declarations(ctx, &endpoints, &mut stats);

        // Prune noise endpoints (MIME types, test/docs/examples routes) after L3 constant folding.
        crate::passes::route_prefixes::prune_test_and_noise_endpoints(ctx, &mut stats);

        stats
    }
}

fn collect_frontend_project_flags(
    ctx: &PassContext<'_>,
) -> (FxHashSet<NodeIdx>, FxHashSet<NodeIdx>, FxHashSet<NodeIdx>) {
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
            && ctx
                .graph
                .node(fidx)
                .path
                .as_deref()
                .is_some_and(ce_semantics::typed_bridge::is_generated_api_client_path)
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
    (
        projs_with_fe_pkg,
        projs_with_gen_api_client,
        projs_with_component_type,
    )
}

pub(crate) fn is_passive_config_file_caller(graph: &WorkGraph, caller: NodeIdx) -> bool {
    let node = graph.node(caller);
    if node.kind() != NodeKind::File {
        return false;
    }
    let raw = node
        .file_path
        .as_deref()
        .or(node.path.as_deref())
        .unwrap_or(&node.name);
    let fname = raw
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or(raw)
        .to_ascii_lowercase();
    if fname == ".env" || fname.starts_with(".env.") {
        return true;
    }
    if fname.starts_with("ocelot.") || fname.starts_with("yarp.") {
        return false;
    }
    let Some((_, ext)) = fname.rsplit_once('.') else {
        return false;
    };
    ce_semantics::KnownUnparsedExtensions::is_config_ext(ext)
        || matches!(ext, "properties" | "env" | "conf")
}

#[allow(clippy::too_many_arguments)]
fn finalize_or_prune_external_service(
    ctx: &mut PassContext<'_>,
    ext_idx: NodeIdx,
    raw_target: &str,
    raw_name: &str,
    svc_name: Option<&str>,
    es_protocol: EndpointProtocol,
    target_kind: TargetRefKind,
    bound_any_ep: bool,
    is_rpc: bool,
    target_path: Option<&str>,
    matched_target_proj: Option<NodeIdx>,
    callers: &[NodeIdx],
    projs_with_fe_pkg: &FxHashSet<NodeIdx>,
    projs_with_eps: &FxHashSet<NodeIdx>,
    canonical_ext_by_host: &mut FxHashMap<String, NodeIdx>,
    stats: &mut PassStats,
) -> bool {
    if let Some(target_proj) = matched_target_proj {
        for &caller in callers {
            if is_passive_config_file_caller(ctx.graph, caller) {
                continue;
            }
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
        let is_non_url_binding = !raw_target.contains("://") && !is_rpc_protocol(es_protocol);
        if (is_non_url_binding || target_kind == TargetRefKind::TemplateExpr)
            && ctx.graph.tombstone_node(ext_idx)
        {
            stats.nodes_pruned += 1;
            return true;
        }
    }

    // ExternalService must represent an actual executable call (or explicit SaaS/RPC/broker
    // integration), not passive base URLs listed in configuration files (`appsettings*.json`,
    // `application*.yml`, `.env`). API Gateway manifests (`ocelot.*`, `yarp.*`) are excluded by
    // `is_passive_config_file_caller`.
    let passive_config_only = if !callers.is_empty() {
        callers
            .iter()
            .all(|&c| is_passive_config_file_caller(ctx.graph, c))
    } else {
        ctx.graph
            .owner_file(ext_idx)
            .is_some_and(|f| is_passive_config_file_caller(ctx.graph, f))
    };
    if passive_config_only
        && !is_rpc
        && es_protocol == EndpointProtocol::Rest
        && raw_target.contains("://")
        && (raw_name.contains('.') || raw_name.contains("://"))
        && ctx.graph.tombstone_node(ext_idx)
    {
        stats.nodes_pruned += 1;
        return true;
    }

    let mut kept_spa_template = false;
    if target_kind == TargetRefKind::TemplateExpr {
        if bound_any_ep && extract_host_from_url(raw_target).is_none() {
            if ctx.graph.tombstone_node(ext_idx) {
                stats.nodes_pruned += 1;
            }
            return true;
        }
        if extract_host_from_url(raw_target).is_none() {
            let spa_proj = ctx
                .graph
                .owner_project(ext_idx)
                .or_else(|| callers.iter().find_map(|&c| ctx.graph.owner_project(c)));
            let path_part = raw_target
                .split_once("://")
                .map_or(raw_target, |(_, after)| after);
            let has_concrete_segment = path_part
                .split('/')
                .any(|seg| !seg.is_empty() && !is_param_segment(seg));
            let keep_spa_template = !bound_any_ep
                && path_part.contains('/')
                && raw_name.trim() != "/"
                && !is_trivial_single_segment_path(path_part)
                && !raw_target
                    .chars()
                    .any(|c| c.is_whitespace() || matches!(c, '(' | ')' | '`' | ';'))
                && has_concrete_segment
                && (raw_name.eq_ignore_ascii_case("unknown-service")
                    || !is_generic_host_token(&raw_name.to_ascii_lowercase()))
                && spa_proj.is_some_and(|p| {
                    projs_with_fe_pkg.contains(&p) && !projs_with_eps.contains(&p)
                });
            if !keep_spa_template {
                if ctx.graph.tombstone_node(ext_idx) {
                    stats.nodes_pruned += 1;
                    return true;
                }
            }
            kept_spa_template = keep_spa_template;
        }
    }

    if !kept_spa_template
        && !bound_any_ep
        && raw_name.starts_with('/')
        && svc_name
            .map(str::trim)
            .is_none_or(|s| s.is_empty() || s.starts_with('/'))
        && extract_host_from_url(raw_target).is_none()
        && (raw_name.trim() == "/"
            || raw_target.trim() == "/"
            || !ctx
                .graph
                .owner_project(ext_idx)
                .is_some_and(|p| projs_with_fe_pkg.contains(&p)))
        && ctx.graph.tombstone_node(ext_idx)
    {
        stats.nodes_pruned += 1;
        return true;
    }

    if !kept_spa_template
        && !crate::semantics::is_valid_external_service_target(raw_target, svc_name, es_protocol)
        && !crate::semantics::is_valid_external_service_target(raw_name, svc_name, es_protocol)
        && ctx.graph.tombstone_node(ext_idx)
    {
        stats.nodes_pruned += 1;
        return true;
    }

    let is_opaque_sdk_name = !raw_name.contains("://")
        && raw_name.split_once(':').is_some_and(|(scheme, rest)| {
            !scheme.is_empty()
                && !rest.is_empty()
                && !rest.bytes().all(|b| b.is_ascii_digit())
                && !matches!(
                    scheme.to_ascii_lowercase().as_str(),
                    "http" | "https" | "ws" | "wss"
                )
        });
    let norm_host = if is_opaque_sdk_name {
        Some(raw_name.to_owned())
    } else {
        svc_name
            .filter(|s| !s.is_empty() && !s.contains("://"))
            .map(str::to_owned)
            .or_else(|| extract_host_from_url(raw_target))
            .or_else(|| extract_host_from_url(raw_name))
            .map(normalize_loopback_host)
    };
    if let Some(host) = norm_host {
        let host_key = if is_opaque_sdk_name {
            host.to_ascii_lowercase()
        } else {
            host.split(':')
                .next()
                .unwrap_or(&host)
                .to_ascii_lowercase()
        };
        if (is_disallowed_loopback_host(&host_key)
            || is_private_or_local_dev_host(&host_key)
            || (!is_rpc
                && es_protocol != EndpointProtocol::GraphQl
                && es_protocol != EndpointProtocol::Message
                && is_loopback_host(&host_key)
                && !bound_any_ep
                && target_path.is_none_or(is_trivial_single_segment_path)))
            && ctx.graph.tombstone_node(ext_idx)
        {
            stats.nodes_pruned += 1;
            return true;
        }
        if ctx.graph.node(ext_idx).name != host {
            ctx.graph.node_mut(ext_idx).name = host.clone();
        }
        let target_dedup = if is_rpc {
            raw_target.trim().to_ascii_lowercase()
        } else {
            target_path.unwrap_or("").to_ascii_lowercase()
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
        let raw_dedup_key = raw_ext_dedup_key(raw_name, raw_target);
        if let Some(&canonical) = canonical_ext_by_host.get(&raw_dedup_key) {
            if canonical != ext_idx && ctx.graph.merge_and_tombstone(ext_idx, canonical) {
                stats.nodes_pruned += 1;
            }
        } else {
            canonical_ext_by_host.insert(raw_dedup_key, ext_idx);
        }
    }
    false
}

fn bind_resolved_call_slices<F>(
    ctx: &mut PassContext<'_>,
    endpoints: &[EndpointCand],
    rest_trie: &RestRouteTrie,
    mut match_host_cached: F,
    stats: &mut PassStats,
) where
    F: FnMut(&str) -> Option<NodeIdx>,
{
    let mut slice_ep_edges: Vec<(NodeIdx, NodeIdx, u32, Option<EndpointVerb>)> = Vec::new();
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
            let leading_proj = leading_seg.as_deref().and_then(&mut match_host_cached);
            let explicit_proj = url_host
                .as_deref()
                .and_then(&mut match_host_cached)
                .or(leading_proj);
            if url_host.as_deref().is_some_and(|h| {
                explicit_proj.is_none() && is_public_third_party_domain(h)
            }) {
                continue;
            }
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
            let slice_verb = infer_slice_http_verb(&cs.callee_name);
            let matched_idx = slice_route_cache
                .entry(cand_route.to_owned())
                .or_insert_with(|| rest_trie.match_exact_any_verb(cand_route));
            let cands: Vec<&EndpointCand> = matched_idx
                .iter()
                .map(|&i| &endpoints[i])
                .filter(|ep| explicit_proj.is_none_or(|tp| ep.proj == Some(tp)))
                .filter(|ep| {
                    slice_verb.is_none_or(|v| {
                        v == ep.verb || matches!(ep.verb, EndpointVerb::All | EndpointVerb::Any)
                    })
                })
                .collect();
            let distinct: FxHashSet<Option<NodeIdx>> = cands.iter().map(|e| e.proj).collect();
            let distinct_verbs: FxHashSet<EndpointVerb> = cands.iter().map(|e| e.verb).collect();
            if cands.len() == 1
                || (explicit_proj.is_some()
                    && distinct.len() == 1
                    && (slice_verb.is_some() || distinct_verbs.len() == 1))
            {
                slice_ep_edges.push((cs.caller, cands[0].idx, cs.line, slice_verb));
            }
        }
    }
    for (caller, ep_idx, line, verb) in slice_ep_edges {
        let call_ep_ev =
            build_calls_endpoint_evidence(ctx.graph, None, caller, (line > 0).then_some(line), verb);
        if ctx
            .graph
            .add_edge(caller, ep_idx, RelationshipKind::CallsEndpoint, call_ep_ev)
            .is_some()
        {
            stats.edges_added += 1;
        }
    }
}

fn build_calls_endpoint_evidence(
    graph: &crate::graph::WorkGraph,
    ext_idx: Option<NodeIdx>,
    caller: NodeIdx,
    line_override: Option<u32>,
    verb_override: Option<EndpointVerb>,
) -> EdgeData {
    let mut ev_kind = EvidenceKind::HttpCall;
    let mut file_path = graph.node(caller).file_path.clone();
    let mut line = line_override;
    let mut operation = verb_override
        .filter(|v| !matches!(v, EndpointVerb::Any | EndpointVerb::All))
        .map(|v| v.as_str().to_owned());

    if let Some(ext) = ext_idx {
        let ext_node = graph.node(ext);
        if file_path.is_none() {
            file_path = ext_node.file_path.clone();
        }
        if let NodeData::ExternalService(es) = &ext_node.data {
            if matches!(es.protocol, EndpointProtocol::Grpc) {
                ev_kind = EvidenceKind::GrpcCall;
            }
            if line.is_none() && es.line > 0 {
                line = Some(es.line);
            }
            if operation.is_none()
                && let Some(v) = es.http_method
                && !matches!(v, EndpointVerb::Any | EndpointVerb::All)
            {
                operation = Some(v.as_str().to_owned());
            }
        }
    }

    let mut props = SymbolEvidenceProps::new(ev_kind);
    if let Some(fp) = file_path {
        props = props.with_file(fp);
    }
    if let Some(l) = line {
        props = props.with_line(l);
    }
    if let Some(op) = operation {
        props = props.with_operation(op);
    }
    EdgeData::Semantic(props)
}

fn materialize_contract_first_endpoints(
    ctx: &mut PassContext<'_>,
    endpoints: &mut Vec<EndpointCand>,
    stats: &mut PassStats,
) {
    struct PendingContract {
        cd_idx: NodeIdx,
        proj: NodeIdx,
        verb: EndpointVerb,
        route: String,
        op_id_low: String,
        request_type: Option<String>,
        response_type: Option<String>,
    }

    let mut existing_ep_keys: FxHashSet<(NodeIdx, EndpointVerb, String)> = FxHashSet::default();
    for ep in endpoints.iter() {
        if let Some(p) = ep.proj {
            existing_ep_keys.insert((p, ep.verb, ep.route.to_ascii_lowercase()));
        }
    }

    let pending: Vec<PendingContract> = ctx
        .graph
        .nodes_of_kind(NodeKind::ContractDeclaration)
        .filter_map(|cd_idx| {
            let NodeData::ContractDeclaration(cd) = ctx.graph.data(cd_idx) else {
                return None;
            };
            if !cd.protocol.is_rest()
                || matches!(cd.http_method, EndpointVerb::Any | EndpointVerb::All)
            {
                return None;
            }
            let op_id = cd.operation_id.as_deref()?.trim();
            if op_id.is_empty() || cd.route.trim().is_empty() {
                return None;
            }
            let proj = ctx.graph.owner_project(cd_idx)?;
            let route = normalize_route("", &cd.route);
            if existing_ep_keys.contains(&(proj, cd.http_method, route.to_ascii_lowercase())) {
                return None;
            }
            Some(PendingContract {
                cd_idx,
                proj,
                verb: cd.http_method,
                route,
                op_id_low: op_id.to_ascii_lowercase(),
                request_type: cd.request_type.clone(),
                response_type: cd.response_type.clone(),
            })
        })
        .collect();
    if pending.is_empty() {
        return;
    }

    // Index non-test concrete server methods by `(project, lowercase_name)`, excluding client stub
    // types (interfaces or types carrying `ServiceCall` edges).
    let mut client_types: FxHashSet<NodeIdx> = FxHashSet::default();
    for tidx in ctx.graph.nodes_of_kind(NodeKind::Type) {
        let is_iface = matches!(
            ctx.graph.data(tidx),
            NodeData::Type(tp)
                if tp.is_test
                    || matches!(
                        tp.kind,
                        ce_ontology::TypeKind::Interface
                            | ce_ontology::TypeKind::Enum
                            | ce_ontology::TypeKind::Annotation
                    )
        );
        let is_client = is_iface
            || ctx
                .graph
                .out_edges(tidx)
                .any(|e| e.kind == RelationshipKind::ServiceCall);
        if is_client {
            client_types.insert(tidx);
        }
    }

    let mut fns_by_proj_name: FxHashMap<(NodeIdx, String), Vec<NodeIdx>> = FxHashMap::default();
    for fidx in ctx.graph.nodes_of_kind(NodeKind::Function) {
        let is_test = matches!(
            ctx.graph.data(fidx),
            NodeData::Function(fp) | NodeData::Test(fp) if fp.is_test
        );
        if is_test {
            continue;
        }
        let Some(proj) = ctx.graph.owner_project(fidx) else {
            continue;
        };
        let is_source_file = ctx.graph.owner_file(fidx).is_none_or(|file_idx| {
            matches!(
                ctx.graph.data(file_idx),
                NodeData::File(fp)
                    if fp.artifact_role == ce_ontology::ArtifactRole::Source && !fp.is_test
            )
        });
        if !is_source_file {
            continue;
        }
        let owned_by_client = ctx.graph.in_edges(fidx).any(|e| {
            e.kind == RelationshipKind::HasMethod && client_types.contains(&e.from)
        });
        let direct_client = ctx
            .graph
            .out_edges(fidx)
            .any(|e| e.kind == RelationshipKind::ServiceCall);
        if owned_by_client || direct_client {
            continue;
        }
        let name_low = ctx.graph.node(fidx).name.to_ascii_lowercase();
        if !name_low.is_empty() {
            fns_by_proj_name.entry((proj, name_low)).or_default().push(fidx);
        }
    }

    let sem_struct = ctx.graph.get_by_id(crate::ids::SEMANTIC_STRUCT_ID);
    let mut materialized_owner_types: FxHashSet<NodeIdx> = FxHashSet::default();
    for item in pending {
        let Some(cands) = fns_by_proj_name.get(&(item.proj, item.op_id_low)) else {
            continue;
        };
        let fn_idx = if cands.len() == 1 {
            cands[0]
        } else {
            // In layered architectures (Resource -> Service -> Client/Repo), the outermost
            // entrypoint is not called by any other candidate with the same `operationId`.
            let cand_set: FxHashSet<NodeIdx> = cands.iter().copied().collect();
            let roots: Vec<NodeIdx> = cands
                .iter()
                .copied()
                .filter(|&c| {
                    !ctx.graph.in_edges(c).any(|e| {
                        e.kind == RelationshipKind::Calls && cand_set.contains(&e.from)
                    })
                })
                .collect();
            if roots.len() == 1 {
                roots[0]
            } else {
                let pool = if roots.is_empty() { cands.as_slice() } else { roots.as_slice() };
                let by_override_or_owner: Vec<NodeIdx> = pool
                    .iter()
                    .copied()
                    .filter(|&c| {
                        let has_override = matches!(
                            ctx.graph.data(c),
                            NodeData::Function(fp)
                                if fp.attributes.iter().any(|a| a.eq_ignore_ascii_case("Override") || a.eq_ignore_ascii_case("@Override"))
                        );
                        let owner_already_ep = ctx.graph.in_edges(c).any(|e| {
                            e.kind == RelationshipKind::HasMethod
                                && materialized_owner_types.contains(&e.from)
                        });
                        has_override || owner_already_ep
                    })
                    .collect();
                if by_override_or_owner.len() == 1 {
                    by_override_or_owner[0]
                } else {
                    continue;
                }
            }
        };
        for e in ctx.graph.in_edges(fn_idx) {
            if e.kind == RelationshipKind::HasMethod
                && ctx.graph.node(e.from).kind() == NodeKind::Type
            {
                materialized_owner_types.insert(e.from);
            }
        }
        let fn_file = ctx.graph.owner_file(fn_idx);
        let fn_fp = ctx.graph.node(fn_idx).file_path.clone();
        let fn_line = match ctx.graph.data(fn_idx) {
            NodeData::Function(fp) => fp.start_line,
            _ => 0,
        };
        let proj_name = ctx.graph.node(item.proj).name.clone();
        let verb_str = item.verb.as_str();
        let ep_id = crate::ids::endpoint_id(&proj_name, verb_str, &item.route);
        let ep_name = format!("{verb_str}:{}", item.route);
        let mut ep_node = ce_ontology::GraphNode::new(
            ep_id,
            ep_name,
            NodeData::Endpoint(ce_ontology::EndpointProps {
                http_method: item.verb,
                route: item.route.clone(),
                protocol: EndpointProtocol::Rest,
                framework: Some("openapi-contract".to_owned()),
                request_type: item.request_type,
                response_type: item.response_type,
                line: fn_line,
                ..Default::default()
            }),
        );
        ep_node.file_path = fn_fp;
        let (ep_idx, inserted) = ctx.graph.add_node_or_get(ep_node);
        if inserted {
            ctx.graph.set_owner(ep_idx, fn_file, Some(item.proj), 0);
            stats.nodes_added += 1;
            if let Some(ss) = sem_struct
                && ctx
                    .graph
                    .add_edge(ss, ep_idx, RelationshipKind::Contains, EdgeData::None)
                    .is_some()
            {
                stats.edges_added += 1;
            }
            if let Some(fidx) = fn_file {
                if ctx
                    .graph
                    .add_edge(fidx, ep_idx, RelationshipKind::Exposes, EdgeData::None)
                    .is_some()
                {
                    stats.edges_added += 1;
                }
                if ctx
                    .graph
                    .add_edge(ep_idx, fidx, RelationshipKind::DeclaredIn, EdgeData::None)
                    .is_some()
                {
                    stats.edges_added += 1;
                }
            }
            if ctx
                .graph
                .add_edge(ep_idx, fn_idx, RelationshipKind::Triggers, EdgeData::None)
                .is_some()
            {
                stats.edges_added += 1;
            }
            if ctx
                .graph
                .add_edge(
                    ep_idx,
                    item.cd_idx,
                    RelationshipKind::ImplementsContract,
                    EdgeData::None,
                )
                .is_some()
            {
                stats.edges_added += 1;
            }
            endpoints.push(EndpointCand {
                idx: ep_idx,
                protocol: EndpointProtocol::Rest,
                verb: item.verb,
                route: item.route,
                proj: Some(item.proj),
            });
        }
    }
}

fn infer_slice_http_verb(callee: &str) -> Option<EndpointVerb> {
    let lower = callee.to_ascii_lowercase();
    let stem = lower.strip_suffix("async").unwrap_or(&lower);
    if stem == "del" {
        return Some(EndpointVerb::Delete);
    }
    if let Some(
        v @ (EndpointVerb::Get
        | EndpointVerb::Post
        | EndpointVerb::Put
        | EndpointVerb::Delete
        | EndpointVerb::Patch
        | EndpointVerb::Head
        | EndpointVerb::Options),
    ) = EndpointVerb::from_token_ci(stem)
    {
        return Some(v);
    }
    EndpointVerb::from_method_prefix(callee)
}

fn bind_contract_declarations(
    ctx: &mut PassContext<'_>,
    endpoints: &[EndpointCand],
    stats: &mut PassStats,
) {
    struct ContractEntry {
        idx: NodeIdx,
        protocol: EndpointProtocol,
        verb: Option<EndpointVerb>,
        route: Option<String>,
        service: Option<String>,
        service_stem: Option<String>,
        operation: Option<String>,
        request_type: Option<String>,
        response_type: Option<String>,
        proj: Option<NodeIdx>,
    }

    let contracts: Vec<ContractEntry> = ctx
        .graph
        .nodes_of_kind(NodeKind::ContractDeclaration)
        .filter_map(|idx| {
            let NodeData::ContractDeclaration(cd) = ctx.graph.data(idx) else {
                return None;
            };
            let route = (!cd.route.trim().is_empty()).then(|| normalize_route("", &cd.route));
            let service = route
                .as_deref()
                .and_then(|r| r.trim_matches('/').split('/').next())
                .map(|s| s.rsplit('.').next().unwrap_or(s))
                .filter(|s| !s.is_empty())
                .map(str::to_owned);
            let service_stem = service
                .as_deref()
                .map(ce_semantics::typed_bridge::normalize_service_stem)
                .filter(|s| !s.is_empty());
            let verb = (!matches!(cd.http_method, EndpointVerb::Any | EndpointVerb::All))
                .then_some(cd.http_method);
            Some(ContractEntry {
                idx,
                protocol: cd.protocol,
                verb,
                route,
                service,
                service_stem,
                operation: cd.operation_id.clone(),
                request_type: cd.request_type.clone(),
                response_type: cd.response_type.clone(),
                proj: ctx.graph.owner_project(idx),
            })
        })
        .collect();
    if contracts.is_empty() {
        return;
    }

    let mut contract_implementors: FxHashMap<NodeIdx, Vec<NodeIdx>> = FxHashMap::default();
    let mut ep_contracts: FxHashMap<NodeIdx, Vec<NodeIdx>> = FxHashMap::default();

    // 1. Server `Endpoint -[:IMPLEMENTS_CONTRACT]-> ContractDeclaration`
    for ep in endpoints {
        let ep_segs: Vec<&str> = ep
            .route
            .trim_matches('/')
            .split('/')
            .filter(|s| !s.is_empty())
            .collect();
        for cd in &contracts {
            let proto_match = (ep.protocol == EndpointProtocol::Grpc
                && cd.protocol == EndpointProtocol::Grpc)
                || (ep.protocol.is_rest() && cd.protocol.is_rest())
                || (ep.protocol == EndpointProtocol::GraphQl
                    && cd.protocol == EndpointProtocol::GraphQl);
            if !proto_match {
                continue;
            }
            let matched = if ep.protocol == EndpointProtocol::Grpc {
                if let Some(ref cd_route) = cd.route {
                    if ep.route.eq_ignore_ascii_case(cd_route) {
                        true
                    } else {
                        let cd_segs: Vec<&str> = cd_route
                            .trim_matches('/')
                            .split('/')
                            .filter(|s| !s.is_empty())
                            .collect();
                        match (ep_segs.as_slice(), cd_segs.as_slice()) {
                            ([esvc], [csvc, _]) => {
                                let csvc_short = csvc.rsplit('.').next().unwrap_or(csvc);
                                esvc.eq_ignore_ascii_case(csvc_short)
                            }
                            ([esvc, em], [csvc, cm]) => {
                                let csvc_short = csvc.rsplit('.').next().unwrap_or(csvc);
                                esvc.eq_ignore_ascii_case(csvc_short) && em.eq_ignore_ascii_case(cm)
                            }
                            _ => false,
                        }
                    }
                } else {
                    false
                }
            } else if ep.protocol.is_rest() {
                let verb_ok = cd.verb.is_none_or(|v| {
                    v == ep.verb || matches!(ep.verb, EndpointVerb::Any | EndpointVerb::All)
                });
                verb_ok
                    && cd
                        .route
                        .as_deref()
                        .is_some_and(|r| ep.route.eq_ignore_ascii_case(r))
            } else {
                cd.operation
                    .as_deref()
                    .or(cd.route.as_deref())
                    .is_some_and(|op| {
                        ep.route
                            .trim_start_matches('/')
                            .eq_ignore_ascii_case(op.trim_start_matches('/'))
                    })
            };
            if !matched {
                continue;
            }
            // Prefer same-project contract if endpoint's project declares its own contract,
            // otherwise allow shared contract module (e.g. proto/openapi shared library).
            if ep.protocol.is_rest()
                && cd.proj.is_some()
                && ep.proj.is_some()
                && cd.proj != ep.proj
            {
                let same_proj_exists = contracts.iter().any(|other| {
                    other.proj == ep.proj
                        && other.protocol == cd.protocol
                        && other.verb == cd.verb
                        && other.route == cd.route
                });
                if same_proj_exists {
                    continue;
                }
            }
            if ctx
                .graph
                .add_edge(
                    ep.idx,
                    cd.idx,
                    RelationshipKind::ImplementsContract,
                    EdgeData::None,
                )
                .is_some()
            {
                stats.edges_added += 1;
            }
            if let NodeData::Endpoint(ep_props) = ctx.graph.data_mut(ep.idx) {
                if ep_props.request_type.is_none() && cd.request_type.is_some() {
                    ep_props.request_type = cd.request_type.clone();
                }
                if ep_props.response_type.is_none() && cd.response_type.is_some() {
                    ep_props.response_type = cd.response_type.clone();
                }
            }
            contract_implementors
                .entry(cd.idx)
                .or_default()
                .push(ep.idx);
            ep_contracts.entry(ep.idx).or_default().push(cd.idx);
        }
    }

    // 2. Client `ExternalService -[:USES_CONTRACT]-> ContractDeclaration` + contract-mediated
    //    `CALLS_ENDPOINT` & `SERVICE_CALL`.
    let ext_nodes = ctx.graph.collect_kind(NodeKind::ExternalService);
    for ext_idx in ext_nodes {
        let (ext_name, ext_svc, ext_target, ext_proto) = match ctx.graph.data(ext_idx) {
            NodeData::ExternalService(es) => (
                ctx.graph.node(ext_idx).name.clone(),
                es.service_name.clone(),
                es.target.clone(),
                es.protocol,
            ),
            _ => continue,
        };
        let ext_proj = ctx.graph.owner_project(ext_idx);
        let callers: Vec<NodeIdx> = ctx
            .graph
            .in_edges(ext_idx)
            .filter(|e| e.kind == RelationshipKind::ServiceCall)
            .map(|e| e.from)
            .collect();

        // 2a. REST ExternalServices already bound to an Endpoint inherit its ContractDeclaration.
        let already_bound_eps: Vec<NodeIdx> = ctx
            .graph
            .out_edges(ext_idx)
            .filter(|e| e.kind == RelationshipKind::CallsEndpoint)
            .map(|e| e.to)
            .collect();
        for ep_idx in &already_bound_eps {
            if let Some(cds) = ep_contracts.get(ep_idx) {
                for &cd_idx in cds {
                    if ctx
                        .graph
                        .add_edge(
                            ext_idx,
                            cd_idx,
                            RelationshipKind::UsesContract,
                            EdgeData::None,
                        )
                        .is_some()
                    {
                        stats.edges_added += 1;
                    }
                }
            }
        }

        // 2b. gRPC ExternalServices bind to matching gRPC ContractDeclarations and resolve
        //     directly to implementing server `Endpoint`s across projects.
        let is_grpc = ext_proto == EndpointProtocol::Grpc
            || ext_target
                .trim_start()
                .to_ascii_lowercase()
                .starts_with("grpc://");
        if !is_grpc {
            continue;
        }
        let host_tok = extract_host_from_url(&ext_target)
            .or(ext_svc)
            .unwrap_or(ext_name);
        let host_low = host_tok
            .split(':')
            .next()
            .unwrap_or(&host_tok)
            .to_ascii_lowercase();
        let host_stem = ce_semantics::typed_bridge::normalize_service_stem(&host_low);

        for cd in &contracts {
            if cd.protocol != EndpointProtocol::Grpc {
                continue;
            }
            let svc_matches = cd
                .service
                .as_deref()
                .is_some_and(|s| s.eq_ignore_ascii_case(&host_low))
                || (!host_stem.is_empty()
                    && cd
                        .service_stem
                        .as_deref()
                        .is_some_and(|st| st == host_stem));
            if !svc_matches {
                continue;
            }
            if ctx
                .graph
                .add_edge(
                    ext_idx,
                    cd.idx,
                    RelationshipKind::UsesContract,
                    EdgeData::None,
                )
                .is_some()
            {
                stats.edges_added += 1;
            }
            if let Some(impl_eps) = contract_implementors.get(&cd.idx) {
                for &ep_idx in impl_eps {
                    let ep_proj = ctx.graph.owner_project(ep_idx);
                    if ext_proj.is_some() && ep_proj == ext_proj {
                        continue;
                    }
                    if ctx
                        .graph
                        .add_edge(
                            ext_idx,
                            ep_idx,
                            RelationshipKind::CallsEndpoint,
                            EdgeData::None,
                        )
                        .is_some()
                    {
                        stats.edges_added += 1;
                    }
                    for &caller in &callers {
                        if ctx
                            .graph
                            .add_edge(
                                caller,
                                ep_idx,
                                RelationshipKind::CallsEndpoint,
                                EdgeData::None,
                            )
                            .is_some()
                        {
                            stats.edges_added += 1;
                        }
                        if let Some(caller_proj) = ctx.graph.owner_project(caller)
                            && let Some(target_proj) = ep_proj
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
                }
            }
        }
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
    EndpointVerb::from_method_prefix(callee_name).is_some()
        || callee_name.eq_ignore_ascii_case("fetch")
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

#[inline]
fn is_disallowed_loopback_host(host: &str) -> bool {
    ce_semantics::lexicon::is_disallowed_loopback_host(host)
}

#[inline]
fn is_loopback_host(host: &str) -> bool {
    ce_semantics::lexicon::is_loopback_host(host)
}

#[inline]
fn is_trivial_single_segment_path(path: &str) -> bool {
    path.split('/').filter(|s| !s.is_empty()).count() <= 1
}

fn is_placeholder_service_ext(raw_target: &str, raw_name: &str) -> bool {
    let host = extract_host_from_url(raw_target)
        .unwrap_or_else(|| raw_name.trim().to_owned())
        .split(':')
        .next()
        .unwrap_or("")
        .to_ascii_lowercase();
    if matches!(host.as_str(), "app" | "api" | "svc" | "service")
        || ce_semantics::lexicon::is_external_service_noise(&host)
    {
        return true;
    }
    let non_svc = ce_semantics::lexicon::is_non_service_domain(&host)
        || ce_semantics::lexicon::is_meta_url_host(&host)
        || ce_semantics::lexicon::is_non_service_domain(raw_target)
        || ce_semantics::lexicon::is_meta_url_host(raw_target);
    non_svc && !ce_semantics::lexicon::is_loopback_host(&host)
}

fn is_non_runtime_endpoint(graph: &WorkGraph, idx: NodeIdx) -> bool {
    let path = graph
        .owner_file(idx)
        .and_then(|f| graph.node(f).path.as_deref().or(graph.node(f).file_path.as_deref()))
        .or_else(|| graph.node(idx).file_path.as_deref())
        .or_else(|| graph.node(idx).path.as_deref());
    if path.is_some_and(|p| {
        is_passive_metadata_or_script_path(p)
            || ce_semantics::is_docs_or_example_dir(p)
            || ce_semantics::lexicon::is_generic_test_dir(p)
    }) {
        return true;
    }
    graph.owner_project(idx).is_some_and(|p| {
        let pnode = graph.node(p);
        let ppath = pnode.path.as_deref().unwrap_or("");
        let pname_low = pnode.name.to_ascii_lowercase();
        ce_semantics::lexicon::is_docs_script_or_config_project(ppath, &pname_low)
            || matches!(
                graph.data(p),
                NodeData::Project(pp)
                    if pp.is_test
                        || matches!(
                            ce_ontology::ProjectRole::from_label(&pp.role),
                            Some(
                                ce_ontology::ProjectRole::Docs
                                    | ce_ontology::ProjectRole::Infra
                                    | ce_ontology::ProjectRole::Script
                                    | ce_ontology::ProjectRole::TestSuite
                            )
                        )
            )
    })
}

fn node_is_test_for_dynamic_http(graph: &WorkGraph, idx: NodeIdx) -> bool {
    let own_test = match graph.data(idx) {
        NodeData::Function(fp) | NodeData::Test(fp) => fp.is_test,
        NodeData::Type(tp) => tp.is_test,
        NodeData::File(f) => f.is_test,
        NodeData::Project(p) => p.is_test,
        _ => false,
    };
    own_test
        || graph.owner_file(idx).is_some_and(|f| {
            matches!(graph.data(f), NodeData::File(fp) if fp.is_test)
                || graph
                    .node(f)
                    .path
                    .as_deref()
                    .is_some_and(ce_semantics::is_docs_or_example_dir)
        })
        || graph.owner_project(idx).is_some_and(|p| {
            matches!(graph.data(p), NodeData::Project(pp) if pp.is_test)
        })
}

#[inline]
fn is_passive_metadata_or_script_path(path: &str) -> bool {
    ce_semantics::lexicon::is_passive_metadata_or_script_path(path)
}

fn is_e2e_browser_test_node(graph: &WorkGraph, idx: NodeIdx) -> bool {
    let fn_e2e = match graph.data(idx) {
        NodeData::Function(fp) | NodeData::Test(fp) => fp
            .test_framework
            .as_deref()
            .is_some_and(|fw| matches!(fw.to_ascii_lowercase().as_str(), "cypress" | "playwright")),
        _ => false,
    };
    if fn_e2e {
        return true;
    }
    graph.owner_project(idx).is_some_and(|p| {
        matches!(graph.data(p), NodeData::Project(pp) if pp.is_test)
            && graph.out_edges(p).any(|e| {
                e.kind == RelationshipKind::DependsOn
                    && graph.node(e.to).kind() == NodeKind::Package
                    && matches!(
                        graph.node(e.to).name.to_ascii_lowercase().as_str(),
                        "cypress" | "@playwright/test" | "playwright"
                    )
            })
    })
}

fn is_test_or_passive_ext_caller(graph: &WorkGraph, idx: NodeIdx) -> bool {
    let path = graph
        .owner_file(idx)
        .and_then(|f| graph.node(f).path.as_deref().or(graph.node(f).file_path.as_deref()))
        .or_else(|| graph.node(idx).file_path.as_deref())
        .or_else(|| graph.node(idx).path.as_deref());
    if path.is_some_and(|p| {
        is_passive_metadata_or_script_path(p)
            || ce_semantics::is_docs_or_example_dir(p)
            || ce_semantics::lexicon::is_generic_test_dir(p)
    }) {
        return true;
    }
    if graph.owner_project(idx).is_some_and(|p| {
        let pnode = graph.node(p);
        let ppath = pnode.path.as_deref().unwrap_or("");
        let pname_low = pnode.name.to_ascii_lowercase();
        ce_semantics::lexicon::is_docs_script_or_config_project(ppath, &pname_low)
            || matches!(
                graph.data(p),
                NodeData::Project(pp)
                    if pp.is_test
                        || matches!(
                            ce_ontology::ProjectRole::from_label(&pp.role),
                            Some(
                                ce_ontology::ProjectRole::Docs
                                    | ce_ontology::ProjectRole::Infra
                                    | ce_ontology::ProjectRole::Script
                                    | ce_ontology::ProjectRole::TestSuite
                            )
                        )
            )
    }) {
        return true;
    }
    if is_e2e_browser_test_node(graph, idx) {
        return false;
    }
    node_is_test_for_dynamic_http(graph, idx)
}

fn is_test_or_passive_only_external_service(graph: &WorkGraph, ext_idx: NodeIdx) -> bool {
    let callers: Vec<NodeIdx> = graph
        .in_edges(ext_idx)
        .filter(|e| e.kind == RelationshipKind::ServiceCall && graph.is_alive(e.from))
        .map(|e| e.from)
        .collect();
    if !callers.is_empty() {
        return callers.iter().all(|&c| is_test_or_passive_ext_caller(graph, c));
    }
    is_test_or_passive_ext_caller(graph, ext_idx)
}

#[inline]
fn is_private_or_local_dev_host(host_key: &str) -> bool {
    ce_semantics::lexicon::is_private_or_local_dev_host(host_key)
}

fn is_wildcard_garbage_target(raw_target: &str, raw_name: &str) -> bool {
    let t = raw_target.trim();
    let n = raw_name.trim();
    t.contains('*') || n.contains('*')
}

#[inline]
fn is_generic_host_token(tok: &str) -> bool {
    ce_semantics::lexicon::is_generic_host_token(tok)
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
            // Standard HTTP router specificity: literal routes (e.g. `/api/heroes/random`)
            // always beat parameterized templates (e.g. `/api/heroes/{id}`) when both match.
            if exact.len() > 1 {
                let min_params = exact
                    .iter()
                    .map(|&i| count_param_segments(&endpoints[i].route))
                    .min()
                    .unwrap_or(0);
                exact.retain(|&i| count_param_segments(&endpoints[i].route) == min_params);
            }
            if verb.is_none() && exact.len() > 1 {
                let distinct_verbs: FxHashSet<EndpointVerb> =
                    exact.iter().map(|&i| endpoints[i].verb).collect();
                if distinct_verbs.len() > 1 {
                    return Vec::new();
                }
            }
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
            Some(hits) => {
                let filtered: Vec<usize> = hits.iter().copied().filter(|&i| verb_ok(i)).collect();
                if verb.is_none() && filtered.len() > 1 {
                    let distinct_verbs: FxHashSet<EndpointVerb> =
                        filtered.iter().map(|&i| endpoints[i].verb).collect();
                    if distinct_verbs.len() > 1 {
                        return Vec::new();
                    }
                }
                filtered
            }
            None => Vec::new(),
        }
    }
}

fn count_param_segments(route: &str) -> usize {
    route
        .trim_matches('/')
        .split('/')
        .filter(|s| !s.is_empty() && is_param_segment(s))
        .count()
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
            let stem_sing = stem
            .strip_suffix("es")
            .unwrap_or(&stem)
            .trim_end_matches('s');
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
        let stem_sing = stem
            .strip_suffix("es")
            .unwrap_or(&stem)
            .trim_end_matches('s');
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
            !ps.is_empty()
                && ps
                    .strip_suffix("es")
                    .unwrap_or(ps)
                    .trim_end_matches('s')
                    == stem_sing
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

#[inline]
fn is_common_tld_or_env(label: &str) -> bool {
    ce_semantics::lexicon::is_common_tld_or_env(label)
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
    if h.split('.')
        .next()
        .is_some_and(ce_semantics::lexicon::is_config_host_prefix)
    {
        return false;
    }
    h.contains('.')
        && !h
            .rsplit('.')
            .next()
            .is_some_and(ce_semantics::lexicon::is_internal_host_suffix)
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

    #[test]
    fn hostless_route_binding_uses_server_uniqueness_instead_of_probe_blocklist() {
        use ce_ontology::{
            EndpointProps, ExternalServiceProps, FunctionProps, GraphNode, ProjectProps,
            ServiceCallEdgeProps,
        };
        use crate::graph::WorkGraph;
        use crate::options::IndexOptions;
        use crate::passes::AnalysisScratch;
        use crate::semantics::SemanticsRegistry;
        use ce_parser_sdk::ParserRegistry;

        let mut g = WorkGraph::new();
        let mut scratch = AnalysisScratch::default();

        let (p_ml, _) = g.add_node_or_get(GraphNode::new(
            "proj:ml",
            "ml",
            NodeData::Project(ProjectProps::default()),
        ));
        let (p_srv, _) = g.add_node_or_get(GraphNode::new(
            "proj:server",
            "server",
            NodeData::Project(ProjectProps::default()),
        ));
        let (p_worker, _) = g.add_node_or_get(GraphNode::new(
            "proj:worker",
            "worker",
            NodeData::Project(ProjectProps::default()),
        ));

        // Unique GET /ping on `ml` (server exposes `/api/server/ping`, not `/ping`).
        let (ep_ml_ping, _) = g.add_node_or_get(GraphNode::new(
            "ep:ml:GET:/ping",
            "GET:/ping",
            NodeData::Endpoint(EndpointProps {
                protocol: EndpointProtocol::Rest,
                http_method: EndpointVerb::Get,
                route: "/ping".into(),
                ..Default::default()
            }),
        ));
        g.set_owner(ep_ml_ping, None, Some(p_ml), 1);

        let (ep_srv_ping, _) = g.add_node_or_get(GraphNode::new(
            "ep:srv:GET:/api/server/ping",
            "GET:/api/server/ping",
            NodeData::Endpoint(EndpointProps {
                protocol: EndpointProtocol::Rest,
                http_method: EndpointVerb::Get,
                route: "/api/server/ping".into(),
                ..Default::default()
            }),
        ));
        g.set_owner(ep_srv_ping, None, Some(p_srv), 2);

        // Ambiguous GET /health on BOTH `ml` and `worker`.
        let (ep_ml_health, _) = g.add_node_or_get(GraphNode::new(
            "ep:ml:GET:/health",
            "GET:/health",
            NodeData::Endpoint(EndpointProps {
                protocol: EndpointProtocol::Rest,
                http_method: EndpointVerb::Get,
                route: "/health".into(),
                ..Default::default()
            }),
        ));
        g.set_owner(ep_ml_health, None, Some(p_ml), 1);

        let (ep_wk_health, _) = g.add_node_or_get(GraphNode::new(
            "ep:wk:GET:/health",
            "GET:/health",
            NodeData::Endpoint(EndpointProps {
                protocol: EndpointProtocol::Rest,
                http_method: EndpointVerb::Get,
                route: "/health".into(),
                ..Default::default()
            }),
        ));
        g.set_owner(ep_wk_health, None, Some(p_worker), 2);

        let (caller_ping, _) = g.add_node_or_get(GraphNode::new(
            "fn:checkPing",
            "checkPing",
            NodeData::Function(FunctionProps::default()),
        ));
        g.set_owner(caller_ping, None, Some(p_srv), 2);
        let (ext_ping, _) = g.add_node_or_get(GraphNode::new(
            "es:ping",
            "/ping",
            NodeData::ExternalService(ExternalServiceProps {
                protocol: EndpointProtocol::Rest,
                http_method: Some(EndpointVerb::Get),
                target: "/ping".into(),
                target_kind: TargetRefKind::RelativeRoute,
                ..Default::default()
            }),
        ));
        g.set_owner(ext_ping, None, Some(p_srv), 2);
        g.add_edge(
            caller_ping,
            ext_ping,
            RelationshipKind::ServiceCall,
            EdgeData::ServiceCall(ServiceCallEdgeProps {
                http_method: Some("GET".into()),
                url: Some("/ping".into()),
                line: Some(10),
                ..Default::default()
            }),
        );

        let (caller_health, _) = g.add_node_or_get(GraphNode::new(
            "fn:checkHealth",
            "checkHealth",
            NodeData::Function(FunctionProps::default()),
        ));
        g.set_owner(caller_health, None, Some(p_srv), 2);
        let (ext_health, _) = g.add_node_or_get(GraphNode::new(
            "es:health",
            "/health",
            NodeData::ExternalService(ExternalServiceProps {
                protocol: EndpointProtocol::Rest,
                http_method: Some(EndpointVerb::Get),
                target: "/health".into(),
                target_kind: TargetRefKind::RelativeRoute,
                ..Default::default()
            }),
        ));
        g.set_owner(ext_health, None, Some(p_srv), 2);
        g.add_edge(
            caller_health,
            ext_health,
            RelationshipKind::ServiceCall,
            EdgeData::ServiceCall(ServiceCallEdgeProps {
                http_method: Some("GET".into()),
                url: Some("/health".into()),
                line: Some(20),
                ..Default::default()
            }),
        );

        let parsers = ParserRegistry::new();
        let semantics = SemanticsRegistry::new();
        let options = IndexOptions::new(".", "test.db");
        let mut ctx = PassContext {
            graph: &mut g,
            scratch: &mut scratch,
            parsers: &parsers,
            semantics: &semantics,
            options: &options,
        };
        LateBindingPass.run(&mut ctx);

        assert!(
            g.out_edges(caller_ping)
                .any(|e| e.to == ep_ml_ping && e.kind == RelationshipKind::CallsEndpoint),
            "unique GET /ping endpoint must bind without hardcoded probe blocklist"
        );
        assert!(
            g.out_edges(caller_health)
                .all(|e| e.kind != RelationshipKind::CallsEndpoint),
            "ambiguous GET /health exposed by 2 servers must NOT bind without explicit host"
        );
    }

    #[test]
    fn unresolved_dynamic_http_call_rebinds_to_arbitrary_internet_resource() {
        use crate::options::IndexOptions;
        use crate::passes::AnalysisScratch;
        use crate::semantics::SemanticsRegistry;
        use ce_ontology::{
            ExternalServiceProps, FunctionProps, GraphNode, ServiceCallEdgeProps,
        };
        use ce_parser_sdk::ParserRegistry;

        let mut g = WorkGraph::new();
        let mut scratch = AnalysisScratch::default();

        let (caller, _) = g.add_node_or_get(GraphNode::new(
            "fn:getProfilePicture",
            "getProfilePicture",
            NodeData::Function(FunctionProps::default()),
        ));
        let (ext_dyn, _) = g.add_node_or_get(GraphNode::new(
            "es:raw:url",
            "url",
            NodeData::ExternalService(ExternalServiceProps {
                protocol: EndpointProtocol::Rest,
                http_method: Some(EndpointVerb::Get),
                target: "url".into(),
                target_kind: TargetRefKind::SymbolExpr,
                line: 139,
                ..Default::default()
            }),
        ));
        g.add_edge(
            caller,
            ext_dyn,
            RelationshipKind::ServiceCall,
            EdgeData::ServiceCall(ServiceCallEdgeProps {
                http_method: Some("GET".into()),
                url: Some("url".into()),
                line: Some(139),
                ..Default::default()
            }),
        );

        let parsers = ParserRegistry::new();
        let semantics = SemanticsRegistry::new();
        let options = IndexOptions::new(".", "test.db");
        let mut ctx = PassContext {
            graph: &mut g,
            scratch: &mut scratch,
            parsers: &parsers,
            semantics: &semantics,
            options: &options,
        };
        LateBindingPass.run(&mut ctx);

        assert!(!g.is_alive(ext_dyn), "raw placeholder SymbolExpr must be tombstoned");
        let arb_targets: Vec<NodeIdx> = g
            .out_edges(caller)
            .filter(|e| e.kind == RelationshipKind::ServiceCall && g.is_alive(e.to))
            .map(|e| e.to)
            .collect();
        assert!(
            arb_targets.is_empty(),
            "unresolved dynamic HTTP call without concrete domain must be tombstoned, got {arb_targets:?}"
        );
        assert!(
            !g.nodes_of_kind(NodeKind::ExternalService)
                .any(|idx| g.is_alive(idx) && g.node(idx).name == ARBITRARY_INTERNET_RESOURCE_NAME),
            "must NOT materialize ArbitraryInternetResource phantom"
        );
    }

    #[test]
    fn passive_config_file_urls_do_not_emit_inter_service_calls() {
        use crate::options::IndexOptions;
        use crate::passes::AnalysisScratch;
        use crate::semantics::SemanticsRegistry;
        use ce_ontology::{
            ExternalServiceProps, FileProps, FunctionProps, GraphNode, ProjectProps,
        };
        use ce_parser_sdk::ParserRegistry;

        let mut g = WorkGraph::new();
        let mut scratch = AnalysisScratch::default();

        let (p_icons, _) = g.add_node_or_get(GraphNode::new(
            "proj:icons",
            "Icons",
            NodeData::Project(ProjectProps {
                role: "service".into(),
                ..Default::default()
            }),
        ));
        let (p_api, _) = g.add_node_or_get(GraphNode::new(
            "proj:api",
            "Api",
            NodeData::Project(ProjectProps {
                role: "service".into(),
                ..Default::default()
            }),
        ));
        let (p_identity, _) = g.add_node_or_get(GraphNode::new(
            "proj:identity",
            "Identity",
            NodeData::Project(ProjectProps {
                role: "service".into(),
                ..Default::default()
            }),
        ));

        let (cfg_file, _) = g.add_node_or_get(
            GraphNode::new(
                "file:src/Icons/appsettings.Development.json",
                "appsettings.Development.json",
                NodeData::File(FileProps::default()),
            )
            .with_file_path("src/Icons/appsettings.Development.json"),
        );
        g.set_owner(cfg_file, Some(cfg_file), Some(p_icons), 0);

        let (api_fn, _) = g.add_node_or_get(
            GraphNode::new(
                "fn:Api.TokenClient.Fetch",
                "Fetch",
                NodeData::Function(FunctionProps::default()),
            )
            .with_file_path("src/Api/TokenClient.cs"),
        );
        g.set_owner(api_fn, None, Some(p_api), 0);

        let (ext_id, _) = g.add_node_or_get(GraphNode::new(
            "es:identity",
            "identity.acme-api.io",
            NodeData::ExternalService(ExternalServiceProps {
                protocol: EndpointProtocol::Rest,
                target: "https://identity.acme-api.io".into(),
                target_kind: TargetRefKind::Concrete,
                service_name: Some("identity.acme-api.io".into()),
                ..Default::default()
            }),
        ));
        g.add_edge(cfg_file, ext_id, RelationshipKind::ServiceCall, EdgeData::None);
        g.add_edge(api_fn, ext_id, RelationshipKind::ServiceCall, EdgeData::None);

        let parsers = ParserRegistry::new();
        let semantics = SemanticsRegistry::new();
        let options = IndexOptions::new(".", "test.db");
        let mut ctx = PassContext {
            graph: &mut g,
            scratch: &mut scratch,
            parsers: &parsers,
            semantics: &semantics,
            options: &options,
        };
        LateBindingPass.run(&mut ctx);

        assert!(
            !g.out_edges(p_icons)
                .any(|e| e.kind == RelationshipKind::ServiceCall && e.to == p_identity),
            "passive appsettings.json URL must not create Icons -> Identity ServiceCall"
        );
        assert!(
            g.out_edges(p_api)
                .any(|e| e.kind == RelationshipKind::ServiceCall && e.to == p_identity),
            "real Function caller must still create Api -> Identity ServiceCall"
        );
    }

    #[test]
    fn unbound_root_slash_and_spa_relative_routes_are_tombstoned_while_bound_binds_endpoint() {
        use crate::options::IndexOptions;
        use crate::passes::AnalysisScratch;
        use crate::semantics::SemanticsRegistry;
        use ce_ontology::{
            EndpointProps, ExternalServiceProps, FileProps, FunctionProps, GraphNode, PackageProps,
            ProjectProps, ServiceCallEdgeProps, TypeKind, TypeProps,
        };
        use ce_parser_sdk::ParserRegistry;

        let mut g = WorkGraph::new();
        let mut scratch = AnalysisScratch::default();

        let (p_fe, _) = g.add_node_or_get(
            GraphNode::new(
                "proj:nuxt-web",
                "nuxt-web",
                NodeData::Project(ProjectProps {
                    ecosystem: "npm".into(),
                    role: "App".into(),
                    ..Default::default()
                }),
            )
            .with_path("apps/web"),
        );
        let (pkg_vue, _) = g.add_node_or_get(GraphNode::new(
            "pkg:vue",
            "vue",
            NodeData::Package(PackageProps::default()),
        ));
        g.add_edge(p_fe, pkg_vue, RelationshipKind::DependsOn, EdgeData::None);

        let (comp_ty, _) = g.add_node_or_get(GraphNode::new(
            "ty:AppShell",
            "AppShell",
            NodeData::Type(TypeProps {
                kind: TypeKind::Component,
                ..Default::default()
            }),
        ));
        g.set_owner(comp_ty, None, Some(p_fe), 1);

        let (f_fe, _) = g.add_node_or_get(
            GraphNode::new(
                "file:apps/web/composables/useApi.ts",
                "useApi.ts",
                NodeData::File(FileProps::default()),
            )
            .with_file_path("apps/web/composables/useApi.ts"),
        );
        g.set_owner(f_fe, Some(f_fe), Some(p_fe), 1);

        let (caller, _) = g.add_node_or_get(GraphNode::new(
            "fn:useApi:fetchRoot",
            "fetchRoot",
            NodeData::Function(FunctionProps::default()),
        ));
        g.set_owner(caller, Some(f_fe), Some(p_fe), 1);

        // Unbound `/` and `/dashboard` in a frontend SPA must be tombstoned.
        let (ext_root, _) = g.add_node_or_get(GraphNode::new(
            "es:rel:/",
            "/",
            NodeData::ExternalService(ExternalServiceProps {
                protocol: EndpointProtocol::Rest,
                http_method: Some(EndpointVerb::Get),
                target: "/".into(),
                target_kind: TargetRefKind::RelativeRoute,
                line: 10,
                ..Default::default()
            }),
        ));
        g.set_owner(ext_root, Some(f_fe), Some(p_fe), 1);
        g.add_edge(
            caller,
            ext_root,
            RelationshipKind::ServiceCall,
            EdgeData::ServiceCall(ServiceCallEdgeProps {
                http_method: Some("GET".into()),
                url: Some("/".into()),
                line: Some(10),
                ..Default::default()
            }),
        );

        let (ext_spa_unmatched, _) = g.add_node_or_get(GraphNode::new(
            "es:rel:/dashboard",
            "/dashboard",
            NodeData::ExternalService(ExternalServiceProps {
                protocol: EndpointProtocol::Rest,
                http_method: Some(EndpointVerb::Get),
                target: "/dashboard".into(),
                target_kind: TargetRefKind::RelativeRoute,
                line: 14,
                ..Default::default()
            }),
        ));
        g.set_owner(ext_spa_unmatched, Some(f_fe), Some(p_fe), 1);
        g.add_edge(
            caller,
            ext_spa_unmatched,
            RelationshipKind::ServiceCall,
            EdgeData::ServiceCall(ServiceCallEdgeProps {
                http_method: Some("GET".into()),
                url: Some("/dashboard".into()),
                line: Some(14),
                ..Default::default()
            }),
        );

        // Bound `/api/ping` -> resolves CALLS_ENDPOINT onto internal Endpoint and tombstones placeholder.
        let (p_srv, _) = g.add_node_or_get(
            GraphNode::new(
                "proj:api",
                "api",
                NodeData::Project(ProjectProps {
                    ecosystem: "npm".into(),
                    role: "Service".into(),
                    ..Default::default()
                }),
            )
            .with_path("apps/api"),
        );
        let (ep_ping, _) = g.add_node_or_get(GraphNode::new(
            "ep:api:GET:/api/ping",
            "GET:/api/ping",
            NodeData::Endpoint(EndpointProps {
                protocol: EndpointProtocol::Rest,
                http_method: EndpointVerb::Get,
                route: "/api/ping".into(),
                project_name: Some("api".into()),
                ..Default::default()
            }),
        ));
        g.set_owner(ep_ping, None, Some(p_srv), 1);

        let (ext_bound, _) = g.add_node_or_get(GraphNode::new(
            "es:rel:/api/ping",
            "/api/ping",
            NodeData::ExternalService(ExternalServiceProps {
                protocol: EndpointProtocol::Rest,
                http_method: Some(EndpointVerb::Get),
                target: "/api/ping".into(),
                target_kind: TargetRefKind::RelativeRoute,
                line: 20,
                ..Default::default()
            }),
        ));
        g.set_owner(ext_bound, Some(f_fe), Some(p_fe), 1);
        g.add_edge(
            caller,
            ext_bound,
            RelationshipKind::ServiceCall,
            EdgeData::ServiceCall(ServiceCallEdgeProps {
                http_method: Some("GET".into()),
                url: Some("/api/ping".into()),
                line: Some(20),
                ..Default::default()
            }),
        );

        let parsers = ParserRegistry::new();
        let semantics = SemanticsRegistry::new();
        let options = IndexOptions::new(".", "test.db");
        let mut ctx = PassContext {
            graph: &mut g,
            scratch: &mut scratch,
            parsers: &parsers,
            semantics: &semantics,
            options: &options,
        };
        LateBindingPass.run(&mut ctx);

        assert!(!g.is_alive(ext_root), "unbound '/' ExternalService must be tombstoned");
        assert!(
            !g.is_alive(ext_spa_unmatched),
            "unbound SPA relative '/dashboard' ExternalService must be tombstoned"
        );
        assert!(
            !g.is_alive(ext_bound),
            "bound relative '/api/ping' placeholder ExternalService must be tombstoned"
        );
        assert!(
            g.out_edges(caller)
                .any(|e| e.kind == RelationshipKind::CallsEndpoint && e.to == ep_ping),
            "bound relative '/api/ping' must emit CALLS_ENDPOINT to internal Endpoint"
        );
    }
}
