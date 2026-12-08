//! Layer 5 post-indexing semantic enrichers.
//!
//! Ports C# `Layer5_Global` enrichers into pure in-memory graph passes:
//! - `DbSchema` materialization (`PostIndexAnalyzer.Databases.InMemory.Helpers.cs`)
//! - `Transaction` boundary detection (`TransactionBoundaryEnricher.cs`)
//! - `Cache` lineage detection (`CacheLineageEnricher.cs`)
//! - `Job` & `Policy` enrichment (`ScheduledJobEnricher.cs` & `PolicyAuthorizationEnricher.cs`)

mod arg_propagator;
mod attribution;
mod caches;
mod complexity;
pub(crate) mod constants;
mod cqrs;
mod db_resources;
mod db_schema;
mod jobs_policies;
mod orm_sensitivity;
mod target_grounder;
mod transactions;

pub(crate) use arg_propagator::propagate_semantic_arguments;
pub(crate) use constants::fold_workspace_constants;

use ce_ontology::{NodeKind, RelationshipKind};
use ce_parsers_shared::{ExtractedEdge, ExtractedNode, FnParamSignal, UnresolvedRef};
use rustc_hash::{FxHashMap, FxHashSet};

const NON_REST_ENDPOINT_METHODS: &[&str] = &[
    "WS",
    "RPC",
    "GRPC",
    "GRPC-GW",
    "MSG",
    "GRAPHQL",
    "QUERY",
    "MUTATION",
    "SUBSCRIPTION",
];

fn is_rest_endpoint(n: &ExtractedNode) -> bool {
    if prop(n, "spec_contract").and_then(|v| v.as_bool()) == Some(true) {
        return false;
    }
    if let Some(proto) = prop(n, "protocol").and_then(|v| v.as_str())
        && !proto.eq_ignore_ascii_case("REST")
        && !proto.is_empty()
    {
        return false;
    }
    let method = prop(n, "http_method")
        .and_then(|v| v.as_str())
        .unwrap_or("GET");
    !NON_REST_ENDPOINT_METHODS
        .iter()
        .any(|m| m.eq_ignore_ascii_case(method))
}

fn update_endpoint_node_id(n: &mut ExtractedNode, http_method: &str, old_route: &str, new_route: &str) {
    let old_suffix = format!(":{http_method}:{old_route}");
    if let Some(prefix_part) = n.id.strip_suffix(&old_suffix) {
        n.id = format!("{prefix_part}:{http_method}:{new_route}");
    }
}

/// Applies framework-agnostic cross-file `route_mounts` (router mount prefixes) and
/// `global_route_prefix` (captured on `File` nodes during parsing) to `Endpoint` nodes,
/// updating their IDs and redirecting intra-file edges and unresolved handler references.
pub fn apply_global_route_prefixes(
    nodes: &mut Vec<ExtractedNode>,
    edges: &mut [ExtractedEdge],
    unresolved: &mut [UnresolvedRef],
) {
    let mut file_proj_by_path: FxHashMap<String, String> = FxHashMap::default();
    let mut known_files: FxHashSet<String> = FxHashSet::default();
    let mut node_file_by_id: FxHashMap<String, String> = FxHashMap::default();
    for n in nodes.iter() {
        if let Some(fp) = n.file_path.as_deref().or(n.path.as_deref())
            && !fp.is_empty()
        {
            node_file_by_id.insert(n.id.clone(), fp.to_owned());
        }
        if n.kind == NodeKind::File
            && let Some(fp) = n.path.as_deref().or(n.file_path.as_deref())
        {
            known_files.insert(fp.to_owned());
            if let Some(pid) = prop(n, "project_id").and_then(|v| v.as_str()) {
                file_proj_by_path.insert(fp.to_owned(), pid.to_owned());
            }
        }
    }

    let file_mount_prefixes = collect_file_route_mounts(nodes, &known_files);
    let prefix_by_project = collect_global_route_prefixes(nodes, &file_proj_by_path);
    if file_mount_prefixes.is_empty() && prefix_by_project.is_empty() {
        return;
    }

    let mut by_file_and_old: FxHashMap<(String, String), String> = FxHashMap::default();
    let mut unique_old_to_new: FxHashMap<String, Option<String>> = FxHashMap::default();

    for n in nodes.iter_mut() {
        if n.kind == NodeKind::Endpoint && is_rest_endpoint(n) {
            let old_id = n.id.clone();
            if !file_mount_prefixes.is_empty() {
                rewrite_endpoint_with_file_mount(n, &file_mount_prefixes);
            }
            if !prefix_by_project.is_empty() {
                rewrite_endpoint_with_prefix(n, &prefix_by_project, &file_proj_by_path);
            }
            if n.id != old_id {
                if let Some(fp) = n.file_path.as_deref().or(n.path.as_deref()) {
                    by_file_and_old.insert((fp.to_owned(), old_id.clone()), n.id.clone());
                }
                match unique_old_to_new.get_mut(&old_id) {
                    None => {
                        unique_old_to_new.insert(old_id, Some(n.id.clone()));
                    }
                    Some(slot) => {
                        if slot.as_deref() != Some(n.id.as_str()) {
                            *slot = None;
                        }
                    }
                }
            }
        }
    }

    if by_file_and_old.is_empty() && unique_old_to_new.is_empty() {
        return;
    }

    let mut seen_ep_ids: FxHashSet<String> = FxHashSet::default();
    nodes.retain(|n| {
        if n.kind == NodeKind::Endpoint {
            seen_ep_ids.insert(n.id.clone())
        } else {
            true
        }
    });

    redirect_endpoint_edges_and_refs(edges, unresolved, &node_file_by_id, &by_file_and_old, &unique_old_to_new);
}

fn redirect_endpoint_edges_and_refs(
    edges: &mut [ExtractedEdge],
    unresolved: &mut [UnresolvedRef],
    node_file_by_id: &FxHashMap<String, String>,
    by_file_and_old: &FxHashMap<(String, String), String>,
    unique_old_to_new: &FxHashMap<String, Option<String>>,
) {
    for e in edges.iter_mut() {
        if e.from_id.starts_with("ws:ep:") {
            let other_fp = node_file_by_id.get(&e.to_id).map(String::as_str);
            if let Some(new_id) = resolve_ep_remap(&e.from_id, other_fp, by_file_and_old, unique_old_to_new) {
                e.from_id = new_id.to_owned();
            }
        }
        if e.to_id.starts_with("ws:ep:") {
            let other_fp = node_file_by_id.get(&e.from_id).map(String::as_str);
            if let Some(new_id) = resolve_ep_remap(&e.to_id, other_fp, by_file_and_old, unique_old_to_new) {
                e.to_id = new_id.to_owned();
            }
        }
    }

    for r in unresolved.iter_mut() {
        if r.from_id.starts_with("ws:ep:") {
            let fp = r
                .properties
                .iter()
                .find(|(k, _)| k == "file_path")
                .and_then(|(_, v)| v.as_str());
            if let Some(new_id) = resolve_ep_remap(&r.from_id, fp, by_file_and_old, unique_old_to_new) {
                r.from_id = new_id.to_owned();
            }
        }
    }
}

fn resolve_ep_remap<'a>(
    old_id: &str,
    fp: Option<&str>,
    by_file_and_old: &'a FxHashMap<(String, String), String>,
    unique_old_to_new: &'a FxHashMap<String, Option<String>>,
) -> Option<&'a str> {
    if let Some(f) = fp
        && let Some(hit) = by_file_and_old.get(&(f.to_owned(), old_id.to_owned()))
    {
        return Some(hit.as_str());
    }
    unique_old_to_new
        .get(old_id)
        .and_then(|opt| opt.as_deref())
}

fn build_stem_to_file_index(known_files: &FxHashSet<String>) -> FxHashMap<String, String> {
    let mut index: FxHashMap<String, String> =
        FxHashMap::with_capacity_and_hasher(known_files.len() * 2, Default::default());
    let mut sorted: Vec<&String> = known_files.iter().collect();
    sorted.sort_unstable();
    for fp in sorted {
        index.insert(fp.clone(), fp.clone());
        let fname = fp.rsplit('/').next().unwrap_or(fp);
        if let Some((base, _ext)) = fname.rsplit_once('.')
            && !base.is_empty()
        {
            let stem = &fp[..fp.len() - (fname.len() - base.len())];
            index.entry(stem.to_owned()).or_insert_with(|| fp.clone());
            if base.eq_ignore_ascii_case("index")
                && let Some((dir, _)) = stem.rsplit_once('/')
            {
                index.entry(dir.to_owned()).or_insert_with(|| fp.clone());
            }
        }
    }
    index
}

fn collect_file_route_mounts(
    nodes: &[ExtractedNode],
    known_files: &FxHashSet<String>,
) -> FxHashMap<String, String> {
    let mut raw_mounts: Vec<(&str, &str, &str)> = Vec::new();
    for n in nodes {
        if n.kind != NodeKind::File {
            continue;
        }
        let Some(from_fp) = n.path.as_deref().or(n.file_path.as_deref()) else {
            continue;
        };
        let Some(mounts) = prop(n, "route_mounts").and_then(|v| v.as_array()) else {
            continue;
        };
        for m in mounts {
            if let (Some(target_stem), Some(prefix)) = (
                m.get("target").and_then(|v| v.as_str()),
                m.get("prefix").and_then(|v| v.as_str()),
            ) {
                raw_mounts.push((from_fp, target_stem, prefix));
            }
        }
    }
    if raw_mounts.is_empty() {
        return FxHashMap::default();
    }

    let stem_index = build_stem_to_file_index(known_files);
    let mut edges: Vec<(String, String, String)> = Vec::new();
    let mut mounted_targets: FxHashSet<String> = FxHashSet::default();
    for (from_fp, target_stem, prefix) in raw_mounts {
        if let Some(target_fp) = stem_index.get(target_stem)
            && target_fp != from_fp
        {
            mounted_targets.insert(target_fp.clone());
            edges.push((from_fp.to_owned(), target_fp.clone(), prefix.to_owned()));
        }
    }

    if edges.is_empty() {
        return FxHashMap::default();
    }

    let mut resolved: FxHashMap<String, String> = FxHashMap::default();
    // Seed root mounts (files that mount routers and are not themselves mounted by a parent router).
    for (from_fp, target_fp, prefix) in &edges {
        if !mounted_targets.contains(from_fp) {
            resolved.entry(target_fp.clone()).or_insert_with(|| prefix.clone());
        }
    }
    // Propagate chained router mounts up to depth 4 (`app.use('/api', v1Router)` -> `v1Router.use('/users', usersRouter)`).
    for _ in 0..4 {
        let mut changed = false;
        for (from_fp, target_fp, prefix) in &edges {
            let composed = if let Some(parent_prefix) = resolved.get(from_fp) {
                ce_parsers_shared::normalize_http_route(parent_prefix, prefix)
            } else {
                prefix.clone()
            };
            if !resolved.contains_key(target_fp) {
                resolved.insert(target_fp.clone(), composed);
                changed = true;
            }
        }
        if !changed {
            break;
        }
    }
    resolved
}

fn rewrite_endpoint_with_file_mount(
    n: &mut ExtractedNode,
    file_mount_prefixes: &FxHashMap<String, String>,
) {
    let Some(fp) = n.file_path.as_deref().or(n.path.as_deref()) else {
        return;
    };
    let Some(mount_prefix) = file_mount_prefixes.get(fp) else {
        return;
    };
    let clean_mount = mount_prefix.trim_matches('/');
    if clean_mount.is_empty() {
        return;
    }
    let Some(route) = prop(n, "route").and_then(|v| v.as_str()).map(str::to_owned) else {
        return;
    };
    let expected_head = format!("/{clean_mount}");
    if route == expected_head || route.starts_with(&format!("{expected_head}/")) {
        return;
    }
    let new_route = ce_parsers_shared::normalize_http_route(&expected_head, &route);
    let http_method = prop(n, "http_method")
        .and_then(|v| v.as_str())
        .unwrap_or("GET")
        .to_owned();
    update_endpoint_node_id(n, &http_method, &route, &new_route);
    n.name = format!("{http_method}:{new_route}");
    n.set_prop("route", serde_json::json!(new_route));
}

const INFRA_ROUTE_BYPASSES: &[&str] = &["/ping", "/health", "/metrics"];

fn resolve_route_project_key<'a>(
    n: &'a ExtractedNode,
    file_proj_by_path: &'a FxHashMap<String, String>,
) -> Option<&'a str> {
    if let Some(pid) = prop(n, "project_id").and_then(|v| v.as_str()) {
        return Some(pid);
    }
    let fp = n.file_path.as_deref().or(n.path.as_deref())?;
    if let Some(pid) = file_proj_by_path.get(fp) {
        return Some(pid.as_str());
    }
    fp.rsplit_once("/src/").map(|(d, _)| d)
}

fn collect_global_route_prefixes(
    nodes: &[ExtractedNode],
    file_proj_by_path: &FxHashMap<String, String>,
) -> FxHashMap<String, (String, Vec<String>)> {
    let mut prefix_by_project: FxHashMap<String, (String, Vec<String>)> = FxHashMap::default();
    for n in nodes {
        if n.kind != NodeKind::File {
            continue;
        }
        let (Some(prefix), Some(proj_key)) = (
            prop(n, "global_route_prefix").and_then(|v| v.as_str()),
            resolve_route_project_key(n, file_proj_by_path),
        ) else {
            continue;
        };
        let excludes: Vec<String> = prop(n, "global_route_prefix_excludes")
            .and_then(|v| v.as_array())
            .map(|arr| arr.iter().filter_map(|v| v.as_str().map(str::to_owned)).collect())
            .unwrap_or_default();
        prefix_by_project
            .entry(proj_key.to_owned())
            .or_insert_with(|| (prefix.trim_matches('/').to_owned(), excludes));
    }
    prefix_by_project
}

fn rewrite_endpoint_with_prefix(
    n: &mut ExtractedNode,
    prefix_by_project: &FxHashMap<String, (String, Vec<String>)>,
    file_proj_by_path: &FxHashMap<String, String>,
) {
    let Some(proj_key) = resolve_route_project_key(n, file_proj_by_path) else {
        return;
    };
    let Some((prefix, excludes)) = prefix_by_project.get(proj_key) else {
        return;
    };
    let Some(route) = prop(n, "route").and_then(|v| v.as_str()).map(str::to_owned) else {
        return;
    };
    if INFRA_ROUTE_BYPASSES.contains(&route.as_str())
        || excludes.iter().any(|ex| ex.eq_ignore_ascii_case(&route))
    {
        return;
    }
    let expected_head = format!("/{prefix}");
    if route == expected_head || route.starts_with(&format!("{expected_head}/")) {
        return;
    }
    let new_route = if route == "/" {
        expected_head
    } else {
        format!("/{prefix}{route}")
    };
    let http_method = prop(n, "http_method")
        .and_then(|v| v.as_str())
        .unwrap_or("GET")
        .to_owned();
    update_endpoint_node_id(n, &http_method, &route, &new_route);
    n.name = format!("{http_method}:{new_route}");
    n.set_prop("route", serde_json::json!(new_route));
}

/// Runs all Layer 5 post-index enrichers in-place on `nodes` and `edges`.
pub fn run_post_index_enrichers(
    nodes: &mut Vec<ExtractedNode>,
    edges: &mut Vec<ExtractedEdge>,
    unresolved: &[UnresolvedRef],
    registry: &ce_parsers_shared::ParserRegistry,
) {
    run_post_index_enrichers_with_bindings(nodes, edges, unresolved, &[], &[], registry);
}

/// Runs all Layer 5 post-index enrichers in-place with file-scoped variable type bindings
/// and Layer 3 function parameter signals.
pub fn run_post_index_enrichers_with_bindings(
    nodes: &mut Vec<ExtractedNode>,
    edges: &mut Vec<ExtractedEdge>,
    unresolved: &[UnresolvedRef],
    var_bindings: &[(String, String, String)],
    fn_params: &[FnParamSignal],
    registry: &ce_parsers_shared::ParserRegistry,
) {
    let mut existing_ids: FxHashSet<String> = nodes.iter().map(|n| n.id.clone()).collect();
    let mut new_nodes: Vec<ExtractedNode> = Vec::new();
    let mut new_edges: Vec<ExtractedEdge> = Vec::new();

    // Precompute shared indices once across all enrichers.
    let fn_to_type = build_fn_to_type_map(nodes, edges);
    let owned_qual_refs = collect_qualified_ref_strings(unresolved);
    let refs_by_source = build_refs_by_source(unresolved, &owned_qual_refs);

    let mut cqrs_edges: Vec<ExtractedEdge> = Vec::new();
    cqrs::enrich_cqrs_messages(
        nodes,
        edges,
        unresolved,
        fn_params,
        registry,
        &mut existing_ids,
        &mut new_nodes,
        &mut cqrs_edges,
    );

    transactions::enrich_transactions(
        nodes,
        edges,
        &cqrs_edges,
        &fn_to_type,
        &refs_by_source,
        registry,
        &mut existing_ids,
        &mut new_nodes,
        &mut new_edges,
    );
    new_edges.append(&mut cqrs_edges);

    caches::enrich_caches(
        nodes,
        edges,
        unresolved,
        var_bindings,
        &fn_to_type,
        registry,
        &mut existing_ids,
        &mut new_nodes,
        &mut new_edges,
    );
    jobs_policies::enrich_jobs_and_policies(
        nodes,
        edges,
        unresolved,
        &fn_to_type,
        &refs_by_source,
        registry,
        &mut existing_ids,
        &mut new_nodes,
        &mut new_edges,
    );
    orm_sensitivity::enrich_orm_and_sensitivity(nodes, edges, registry, &mut new_edges);

    nodes.append(&mut new_nodes);
    edges.append(&mut new_edges);

    complexity::propagate_loop_complexity(nodes, edges, unresolved);
    attribution::normalize_and_attribute(nodes, edges, registry);

    let mut final_ids: FxHashSet<String> = nodes.iter().map(|n| n.id.clone()).collect();
    let mut schema_nodes: Vec<ExtractedNode> = Vec::new();
    let mut schema_edges: Vec<ExtractedEdge> = Vec::new();
    db_schema::enrich_db_schemas(nodes, &mut final_ids, &mut schema_nodes, &mut schema_edges);
    nodes.append(&mut schema_nodes);
    edges.append(&mut schema_edges);

    jobs_policies::enrich_cloud_hosting(nodes, edges);
}

pub(super) struct TypeSummary<'a> {
    pub(super) id: &'a str,
    pub(super) name: &'a str,
    pub(super) attrs: Vec<&'a str>,
    pub(super) is_test: bool,
}

fn build_fn_to_type_map<'a>(
    nodes: &'a [ExtractedNode],
    edges: &'a [ExtractedEdge],
) -> FxHashMap<&'a str, TypeSummary<'a>> {
    let mut types_by_id: FxHashMap<&'a str, TypeSummary<'a>> = FxHashMap::default();
    for n in nodes {
        if n.kind == NodeKind::Type {
            types_by_id.insert(
                n.id.as_str(),
                TypeSummary {
                    id: n.id.as_str(),
                    name: n.name.as_str(),
                    attrs: extract_attr_strings(n),
                    is_test: is_test_node(n),
                },
            );
        }
    }

    let mut fn_to_type: FxHashMap<&'a str, TypeSummary<'a>> = FxHashMap::default();
    for e in edges {
        if matches!(e.kind, RelationshipKind::HasMethod | RelationshipKind::Contains)
            && let Some(ts) = types_by_id.get(e.from_id.as_str())
        {
            fn_to_type.insert(
                e.to_id.as_str(),
                TypeSummary {
                    id: ts.id,
                    name: ts.name,
                    attrs: ts.attrs.clone(),
                    is_test: ts.is_test,
                },
            );
        }
    }
    fn_to_type
}

fn collect_qualified_ref_strings(unresolved: &[UnresolvedRef]) -> Vec<(&str, String)> {
    let mut out = Vec::new();
    for r in unresolved {
        if matches!(
            r.kind,
            RelationshipKind::Calls | RelationshipKind::Instantiates | RelationshipKind::UsesType
        ) && let Some(q) = r.qualifier.as_deref().filter(|s| !s.is_empty())
            && !r.target_name.contains('.')
            && !r.target_name.contains("::")
        {
            out.push((r.from_id.as_str(), format!("{q}.{}", r.target_name)));
        }
    }
    out
}

fn build_refs_by_source<'a>(
    unresolved: &'a [UnresolvedRef],
    owned_qual_refs: &'a [(&'a str, String)],
) -> FxHashMap<&'a str, Vec<&'a str>> {
    let mut map: FxHashMap<&'a str, Vec<&'a str>> = FxHashMap::default();
    for (from_id, full) in owned_qual_refs {
        map.entry(*from_id).or_default().push(full.as_str());
    }
    for r in unresolved {
        if matches!(
            r.kind,
            RelationshipKind::Calls | RelationshipKind::Instantiates | RelationshipKind::UsesType
        ) {
            map.entry(r.from_id.as_str())
                .or_default()
                .push(r.target_name.as_str());
        }
    }
    map
}

pub(super) fn prop<'a>(node: &'a ExtractedNode, key: &str) -> Option<&'a serde_json::Value> {
    node.properties
        .iter()
        .find(|(k, _)| k == key)
        .map(|(_, v)| v)
}

pub(super) fn is_test_node(node: &ExtractedNode) -> bool {
    if prop(node, "is_test")
        .and_then(|v| v.as_bool())
        .unwrap_or(false)
    {
        return true;
    }
    let fp = node
        .file_path
        .as_deref()
        .or(node.path.as_deref())
        .unwrap_or("");
    ce_parsers_shared::is_generic_test_dir(fp)
}

pub(super) fn extract_attr_strings(node: &ExtractedNode) -> Vec<&str> {
    let mut out = Vec::new();
    for key in ["attributes", "decorators"] {
        if let Some(arr) = prop(node, key).and_then(|v| v.as_array()) {
            for item in arr {
                if let Some(s) = item.as_str() {
                    out.push(s);
                }
            }
        }
    }
    out
}

pub(super) fn normalize_slug(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut prev_dash = false;
    for ch in raw.chars() {
        if ch.is_ascii_alphanumeric() || ch == '_' {
            out.push(ch.to_ascii_lowercase());
            prev_dash = false;
        } else if !prev_dash && !out.is_empty() {
            out.push('-');
            prev_dash = true;
        }
    }
    out.trim_matches('-').to_owned()
}

pub(super) fn split_receiver_and_method(target: &str) -> (Option<&str>, &str) {
    if let Some((recv, method)) = target.rsplit_once('.') {
        let leaf_recv = recv.rsplit('.').next().unwrap_or(recv);
        (Some(leaf_recv), method)
    } else if let Some((recv, method)) = target.rsplit_once("::") {
        (Some(recv), method)
    } else {
        (None, target)
    }
}

#[cfg(test)]
mod tests;
