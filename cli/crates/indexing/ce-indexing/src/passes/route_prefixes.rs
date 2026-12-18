//! Stage 5.1: Cross-file router mount & project global route prefix normalization.
//!
//! Thanks to opaque [`crate::graph::NodeIdx`] handles, renaming an `Endpoint`'s canonical ID
//! is **`O(1)`** with **zero** edge scanning or redirection loops.

use ce_ontology::{EndpointProtocol, NodeData, NodeKind, RelationshipKind};
use rustc_hash::FxHashMap;

use crate::graph::{NodeIdx, WorkGraph};
use crate::ids::{self, normalize_route};
use crate::passes::{GraphPass, PassContext, PassStats};

pub struct RoutePrefixesPass;

impl GraphPass for RoutePrefixesPass {
    fn name(&self) -> &'static str {
        "5.1_route_prefixes"
    }

    fn run(&self, ctx: &mut PassContext<'_>) -> PassStats {
        let mut stats = PassStats::default();
        prune_test_and_noise_endpoints(ctx, &mut stats);
        if ctx.scratch.route_mounts.is_empty() && ctx.scratch.global_route_prefixes.is_empty() {
            return stats;
        }

        // Map `(owner_project, normalized lowercase target file stem / hint)` -> mount prefix
        // so router mounts in one project never bleed onto endpoints in a different project.
        let mut mount_by_proj_hint: FxHashMap<(Option<crate::graph::NodeIdx>, String), String> =
            FxHashMap::default();
        for rm in &ctx.scratch.route_mounts {
            let rm_proj = ctx.graph.owner_project(rm.source_file);
            let raw_hint = rm.target_hint.trim();
            let no_args = raw_hint.split('(').next().unwrap_or(raw_hint).trim();
            let hint_low = no_args
                .trim_end_matches("Router")
                .trim_end_matches("Routes")
                .trim_end_matches("Controller")
                .to_ascii_lowercase();
            if !hint_low.is_empty() {
                mount_by_proj_hint
                    .entry((rm_proj, hint_low.clone()))
                    .or_insert_with(|| rm.prefix.clone());
                if let Some((head, _)) = hint_low.split_once('.') {
                    let head = head.trim();
                    if !head.is_empty() {
                        mount_by_proj_hint
                            .entry((rm_proj, head.to_owned()))
                            .or_insert_with(|| rm.prefix.clone());
                    }
                }
            }
        }

        let endpoints = ctx.graph.collect_kind(NodeKind::Endpoint);
        for ep_idx in endpoints {
            let owner_proj = ctx.graph.owner_project(ep_idx);
            let owner_file = ctx.graph.owner_file(ep_idx);
            let file_stem_low = owner_file
                .and_then(|f| ctx.graph.node(f).path.as_deref())
                .map(|p| {
                    let fname = p.rsplit('/').next().unwrap_or(p);
                    let stem = fname.rsplit_once('.').map(|(s, _)| s).unwrap_or(fname);
                    stem.trim_end_matches("Router")
                        .trim_end_matches("Routes")
                        .trim_end_matches("Controller")
                        .to_ascii_lowercase()
                });

            let mount_prefix = file_stem_low
                .as_deref()
                .and_then(|s| {
                    mount_by_proj_hint
                        .get(&(owner_proj, s.to_owned()))
                        .or_else(|| {
                            owner_proj
                                .is_none()
                                .then(|| mount_by_proj_hint.get(&(None, s.to_owned())))
                                .flatten()
                        })
                })
                .cloned();
            let global_prefix = owner_proj
                .and_then(|p| ctx.scratch.global_route_prefixes.get(&p))
                .cloned();

            if mount_prefix.is_none() && global_prefix.is_none() {
                continue;
            }

            let update = match ctx.graph.data(ep_idx) {
                NodeData::Endpoint(ep) if ep.protocol.is_rest() && !ep.is_spec_contract => {
                    let mut route = ep.route.clone();
                    let gp_norm = global_prefix.as_deref().map(|gp| {
                        let resolved_gp = resolve_prefix_placeholders(ctx, owner_file, gp);
                        normalize_route("", &resolved_gp)
                    });
                    let mp_norm = mount_prefix.as_deref().map(|mp| normalize_route("", mp));
                    let combined_norm = match (gp_norm.as_deref(), mp_norm.as_deref()) {
                        (Some(g), Some(m)) => Some(normalize_route(g, m)),
                        _ => None,
                    };
                    let already_has_combined = combined_norm
                        .as_deref()
                        .is_some_and(|c| route.starts_with(c));
                    if !already_has_combined {
                        if let Some(ref mp) = mp_norm
                            && !route.starts_with(mp.as_str())
                        {
                            route = normalize_route(mp, &route);
                        }
                        if let Some(ref gp) = gp_norm
                            && !route.starts_with(gp.as_str())
                        {
                            route = normalize_route(gp, &route);
                        }
                    }
                    if route != ep.route {
                        let proj_key = ep.project_name.as_deref().unwrap_or("default").to_owned();
                        let verb = ep.http_method.as_str();
                        let disambig = route.contains('{').then(|| {
                            ctx.graph
                                .node(ep_idx)
                                .id
                                .rsplit_once('@')
                                .map(|(_, s)| s.to_owned())
                        }).flatten();
                        let base_id = ids::endpoint_id(&proj_key, verb, &route);
                        let new_id = match disambig {
                            Some(s) if !s.is_empty() => format!("{base_id}@{s}"),
                            _ => base_id,
                        };
                        let new_name = format!("{verb}:{route}");
                        Some((route, new_id, new_name))
                    } else {
                        None
                    }
                }
                _ => None,
            };

            if let Some((new_route, new_id, new_name)) = update {
                if let NodeData::Endpoint(ep) = ctx.graph.data_mut(ep_idx) {
                    ep.route = new_route;
                }
                ctx.graph.node_mut(ep_idx).name = new_name;
                if !ctx.graph.rename_node_id(ep_idx, new_id.clone())
                    && let Some(canonical) = ctx.graph.get_by_id(&new_id)
                    && ctx.graph.merge_and_tombstone(ep_idx, canonical)
                {
                    stats.nodes_pruned += 1;
                }
            }
        }
        stats
    }
}

#[inline]
fn is_mime_type_route(route: &str) -> bool {
    ce_semantics::lexicon::is_mime_type_route(route)
}

#[inline]
fn is_android_intent_noise_route(route: &str, proto: EndpointProtocol) -> bool {
    proto == EndpointProtocol::Rest && ce_semantics::lexicon::is_android_intent_noise_route(route)
}

#[inline]
fn is_non_sample_docs_or_example_path(path: &str) -> bool {
    ce_semantics::lexicon::is_non_sample_docs_or_example_path(path)
}

fn node_is_test_endpoint_source(graph: &WorkGraph, idx: NodeIdx) -> bool {
    let own_test = match graph.data(idx) {
        NodeData::Function(fp) | NodeData::Test(fp) => fp.is_test,
        NodeData::Type(tp) => tp.is_test,
        NodeData::File(f) => f.is_test,
        NodeData::Project(p) => p.is_test,
        _ => false,
    };
    let path_non_prod = graph
        .owner_file(idx)
        .and_then(|f| graph.node(f).path.as_deref().or(graph.node(f).file_path.as_deref()))
        .or_else(|| graph.node(idx).file_path.as_deref())
        .or_else(|| graph.node(idx).path.as_deref())
        .is_some_and(is_non_sample_docs_or_example_path);
    own_test
        || path_non_prod
        || graph.owner_file(idx).is_some_and(|f| {
            matches!(graph.data(f), NodeData::File(fp) if fp.is_test)
        })
        || graph.owner_project(idx).is_some_and(|p| {
            matches!(graph.data(p), NodeData::Project(pp) if pp.is_test)
        })
}

pub(crate) fn prune_test_and_noise_endpoints(ctx: &mut PassContext<'_>, stats: &mut PassStats) {
    let endpoints = ctx.graph.collect_kind(NodeKind::Endpoint);
    for ep_idx in endpoints {
        let (route, proto) = match ctx.graph.data(ep_idx) {
            NodeData::Endpoint(ep) => (ep.route.clone(), ep.protocol),
            _ => continue,
        };
        let ep_name = ctx.graph.node(ep_idx).name.clone();
        if is_mime_type_route(&route)
            || is_mime_type_route(&ep_name)
            || is_android_intent_noise_route(&route, proto)
        {
            if ctx.graph.tombstone_node(ep_idx) {
                stats.nodes_pruned += 1;
            }
            continue;
        }
        let has_non_test_handler = ctx.graph.out_edges(ep_idx).any(|e| {
            e.kind == RelationshipKind::ExposedBy
                && ctx.graph.is_alive(e.to)
                && !node_is_test_endpoint_source(ctx.graph, e.to)
        }) || ctx.graph.in_edges(ep_idx).any(|e| {
            e.kind == RelationshipKind::Exposes
                && ctx.graph.is_alive(e.from)
                && !node_is_test_endpoint_source(ctx.graph, e.from)
        });
        if !has_non_test_handler
            && node_is_test_endpoint_source(ctx.graph, ep_idx)
            && ctx.graph.tombstone_node(ep_idx)
        {
            stats.nodes_pruned += 1;
        }
    }
}

fn resolve_prefix_placeholders(
    ctx: &PassContext<'_>,
    owner_file: Option<crate::graph::NodeIdx>,
    raw: &str,
) -> String {
    if !raw.contains('{') {
        return raw.to_owned();
    }
    let mut out = String::with_capacity(raw.len());
    let bytes = raw.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        let is_dollar = bytes[i] == b'$' && i + 1 < bytes.len() && bytes[i + 1] == b'{';
        if (is_dollar || bytes[i] == b'{')
            && let Some(rel_close) = raw[i + if is_dollar { 2 } else { 1 }..].find('}')
        {
            let start = i + if is_dollar { 2 } else { 1 };
            let close = start + rel_close;
            let key = raw[start..close].trim();
            if let Some(val) = lookup_prefix_var(ctx, owner_file, key) {
                out.push_str(&val);
                i = close + 1;
                continue;
            }
            if key.eq_ignore_ascii_case("apiversion") || key.eq_ignore_ascii_case("version") {
                out.push_str("v1");
                i = close + 1;
                continue;
            }
        }
        if let Some(ch) = raw[i..].chars().next() {
            out.push(ch);
            i += ch.len_utf8();
        } else {
            break;
        }
    }
    out
}

fn lookup_prefix_var(
    ctx: &PassContext<'_>,
    owner_file: Option<crate::graph::NodeIdx>,
    key: &str,
) -> Option<String> {
    if let Some(f) = owner_file
        && let Some(list) = ctx.scratch.const_tables.get(&f)
        && let Some(e) = list.iter().find(|c| c.name == key)
    {
        return Some(e.value.clone());
    }
    let mut ct_files: Vec<crate::graph::NodeIdx> = ctx.scratch.const_tables.keys().copied().collect();
    ct_files.sort_by_key(|n| n.0);
    for fidx in ct_files {
        if let Some(list) = ctx.scratch.const_tables.get(&fidx)
            && let Some(e) = list.iter().find(|c| c.is_exported && c.name == key)
        {
            return Some(e.value.clone());
        }
    }
    let key_low = key.to_ascii_lowercase();
    let mut cfg_files: Vec<crate::graph::NodeIdx> = ctx.scratch.config_kv.keys().copied().collect();
    cfg_files.sort_by_key(|n| n.0);
    for fidx in cfg_files {
        if let Some(list) = ctx.scratch.config_kv.get(&fidx)
            && let Some(e) = list.iter().find(|c| c.key.to_ascii_lowercase() == key_low)
        {
            return Some(e.value.clone());
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::graph::WorkGraph;
    use crate::graph::scratch::{AnalysisScratch, RouteMount};
    use crate::passes::GraphPass;
    use crate::semantics::SemanticsRegistry;
    use ce_ontology::{EndpointProps, FileProps, GraphNode, ProjectProps};
    use ce_parser_sdk::ParserRegistry;

    #[test]
    fn router_mount_prefix_is_isolated_per_project() {
        let mut g = WorkGraph::new();
        let mut scratch = AnalysisScratch::default();

        let (proj_a, _) = g.add_node_or_get(GraphNode::new(
            "proj:a",
            "ProjA",
            NodeData::Project(ProjectProps::default()),
        ));
        let (proj_b, _) = g.add_node_or_get(GraphNode::new(
            "proj:b",
            "ProjB",
            NodeData::Project(ProjectProps::default()),
        ));
        let (mount_a, _) = g.add_node_or_get(
            GraphNode::new("file:a/app.ts", "app.ts", NodeData::File(FileProps::default()))
                .with_path("a/app.ts")
                .with_file_path("a/app.ts"),
        );
        g.set_owner(mount_a, None, Some(proj_a), 1);

        let (file_a, _) = g.add_node_or_get(
            GraphNode::new(
                "file:a/users.ts",
                "users.ts",
                NodeData::File(FileProps::default()),
            )
            .with_path("a/users.ts")
            .with_file_path("a/users.ts"),
        );
        g.set_owner(file_a, None, Some(proj_a), 1);

        let (file_b, _) = g.add_node_or_get(
            GraphNode::new(
                "file:b/users.ts",
                "users.ts",
                NodeData::File(FileProps::default()),
            )
            .with_path("b/users.ts")
            .with_file_path("b/users.ts"),
        );
        g.set_owner(file_b, None, Some(proj_b), 1);

        let (ep_a, _) = g.add_node_or_get(
            GraphNode::new(
                "ep:ProjA:GET:/list",
                "GET /list",
                NodeData::Endpoint(EndpointProps {
                    http_method: ce_ontology::EndpointVerb::Get,
                    route: "/list".to_owned(),
                    ..Default::default()
                }),
            )
            .with_file_path("a/users.ts"),
        );
        g.set_owner(ep_a, Some(file_a), Some(proj_a), 1);

        let (ep_b, _) = g.add_node_or_get(
            GraphNode::new(
                "ep:ProjB:GET:/list",
                "GET /list",
                NodeData::Endpoint(EndpointProps {
                    http_method: ce_ontology::EndpointVerb::Get,
                    route: "/list".to_owned(),
                    ..Default::default()
                }),
            )
            .with_file_path("b/users.ts"),
        );
        g.set_owner(ep_b, Some(file_b), Some(proj_b), 1);

        scratch.route_mounts.push(RouteMount {
            source_file: mount_a,
            prefix: "/api/v1".to_owned(),
            target_hint: "usersRouter".to_owned(),
        });

        let parsers = ParserRegistry::new();
        let semantics = SemanticsRegistry::new();
        let opts = crate::IndexOptions::new(".", ".ce/graph.db");
        let mut ctx = PassContext {
            graph: &mut g,
            scratch: &mut scratch,
            parsers: &parsers,
            semantics: &semantics,
            options: &opts,
        };
        RoutePrefixesPass.run(&mut ctx);

        let route_a = match g.data(ep_a) {
            NodeData::Endpoint(ep) => ep.route.as_str(),
            _ => "",
        };
        let route_b = match g.data(ep_b) {
            NodeData::Endpoint(ep) => ep.route.as_str(),
            _ => "",
        };
        assert_eq!(route_a, "/api/v1/list", "ProjA endpoint must receive ProjA mount prefix");
        assert_eq!(route_b, "/list", "ProjA mount prefix must NOT bleed onto ProjB");
    }
}
