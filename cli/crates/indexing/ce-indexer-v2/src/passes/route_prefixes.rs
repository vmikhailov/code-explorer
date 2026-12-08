//! Stage 5.1: Cross-file router mount & project global route prefix normalization.
//!
//! Thanks to opaque [`crate::graph::NodeIdx`] handles, renaming an `Endpoint`'s canonical ID
//! is **`O(1)`** with **zero** edge scanning or redirection loops.

use ce_ontology::{NodeData, NodeKind};
use rustc_hash::FxHashMap;

use crate::ids::{self, normalize_route};
use crate::passes::{GraphPass, PassContext, PassStats};

pub struct RoutePrefixesPass;

impl GraphPass for RoutePrefixesPass {
    fn name(&self) -> &'static str {
        "5.1_route_prefixes"
    }

    fn run(&self, ctx: &mut PassContext<'_>) -> PassStats {
        let mut stats = PassStats::default();
        if ctx.scratch.route_mounts.is_empty() && ctx.scratch.global_route_prefixes.is_empty() {
            return stats;
        }

        // Map normalized lowercase target file stem / hint -> mount prefix.
        let mut mount_by_hint: FxHashMap<String, String> = FxHashMap::default();
        for rm in &ctx.scratch.route_mounts {
            let hint_low = rm
                .target_hint
                .trim()
                .trim_end_matches("Router")
                .trim_end_matches("Routes")
                .trim_end_matches("Controller")
                .to_ascii_lowercase();
            if !hint_low.is_empty() {
                mount_by_hint.entry(hint_low).or_insert_with(|| rm.prefix.clone());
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
                .and_then(|s| mount_by_hint.get(s))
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
                    if let Some(ref mp) = mount_prefix
                        && !route.starts_with(mp.as_str())
                    {
                        route = normalize_route(mp, &route);
                    }
                    if let Some(ref gp) = global_prefix {
                        let gp_norm = normalize_route("", gp);
                        if !route.starts_with(gp_norm.as_str()) {
                            route = normalize_route(&gp_norm, &route);
                        }
                    }
                    if route != ep.route {
                        let proj_key = ep.project_name.as_deref().unwrap_or("default").to_owned();
                        let verb = ep.http_method.as_str();
                        let new_id = ids::endpoint_id(&proj_key, verb, &route);
                        let new_name = format!("{verb} {route}");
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
