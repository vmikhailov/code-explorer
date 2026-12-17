//! Bounded UAST-only Terraform / OpenTofu / Terragrunt semantics hook (`ce-semantics/src/infra/terraform.rs`).
//!
//! Operates exclusively on `&UastArena` and `&mut UastExtractOutput` — zero `tree-sitter`.

pub mod catalog;

use ce_ontology::{NodeKind, RelationshipKind};
use ce_uast::{NodeId, NodePayload, UastArena};
use rustc_hash::{FxHashMap, FxHashSet};
use serde_json::json;

use super::common_hooks::{add_edge_once, ann_args};
use super::infra_hooks::collect_kv_map;
use crate::{ExtractedEdge, ExtractedNode, SemanticFileContext, UastExtractOutput, UnresolvedRef, ids};
use catalog::{
    InfraCategory, classify_resource, infer_database_engine, is_local_module_source,
    is_utility_provider, resolve_cloud_provider,
};

const DATABASE_NAME_ATTRS: &[&str] = &[
    "db_name",
    "database_name",
    "identifier",
    "cluster_identifier",
    "name",
    "cluster_id",
    "cluster_name",
    "title",
];
const TOPIC_NAME_ATTRS: &[&str] = &["name", "queue_name", "topic_name", "cluster_id", "cluster_name"];
const DATASET_NAME_ATTRS: &[&str] = &["dataset_id", "friendly_name", "name"];
const TABLE_NAME_ATTRS: &[&str] = &["table_id", "name"];
const ENDPOINT_NAME_ATTRS: &[&str] = &[
    "pattern",
    "route_key",
    "hostname",
    "domain",
    "path_part",
    "name",
];

struct PendingRef {
    from_id: String,
    target: String,
    via: String,
    line: u32,
}

pub fn apply_terraform_uast_semantics<'a>(
    arena: &UastArena,
    root: NodeId,
    ctx: &SemanticFileContext<'a>,
    out: &mut UastExtractOutput<'a>,
) {
    let src = ctx.source;
    let file_id = ctx.file_id();
    let mut seen_nodes: FxHashSet<String> = out.parsed.nodes.iter().map(|n| n.id.clone()).collect();
    let mut member_ids_by_name: FxHashMap<String, String> = FxHashMap::default();
    let mut type_ids_by_name: FxHashMap<String, String> = FxHashMap::default();
    for n in &out.parsed.nodes {
        if n.kind == NodeKind::Member {
            member_ids_by_name.entry(n.name.clone()).or_insert_with(|| n.id.clone());
        } else if n.kind == NodeKind::Type {
            type_ids_by_name.entry(n.name.clone()).or_insert_with(|| n.id.clone());
        }
    }
    let mut seen_edges: FxHashSet<(String, String, RelationshipKind)> = out
        .parsed
        .edges
        .iter()
        .map(|e| (e.from_id.clone(), e.to_id.clone(), e.kind))
        .collect();
    let mut symbols_by_canonical: FxHashMap<String, String> = FxHashMap::default();
    let mut pending_refs: Vec<PendingRef> = Vec::new();

    let ensure_cloud =
        |pf: &mut crate::ParsedFile,
         seen_nodes: &mut FxHashSet<String>,
         raw_provider: &str,
         region: Option<&str>,
         alias: Option<&str>|
         -> String {
            let info = resolve_cloud_provider(raw_provider);
            let cloud_id = format!("ws:cloud:{}", info.provider_id);
            if seen_nodes.insert(cloud_id.clone()) {
                let mut node = ExtractedNode::new(&cloud_id, NodeKind::Cloud, &info.display_name)
                    .with_path(ctx.file_path)
                    .with_file_path(ctx.file_path)
                    .with_language("terraform")
                    .with_prop("provider", json!(info.provider_id))
                    .with_prop("category", json!(info.category));
                if let Some(r) = region.filter(|s| !s.is_empty()) {
                    node = node.with_prop("region", json!(r));
                }
                if let Some(a) = alias.filter(|s| !s.is_empty()) {
                    node = node.with_prop("alias", json!(a));
                }
                pf.add_node(node);
            }
            cloud_id
        };

    arena.walk_preorder_pruning(root, |id| {
        let Some(node) = arena.get(id) else {
            return false;
        };
        let (sl, el) = node.span.line_range_1based();

        match &node.payload {
            NodePayload::TypeDeclaration {
                annotations,
                members,
                ..
            } => {
                // resource / data
                if let Some((is_data, rargs)) = ann_args(arena, *annotations, src, "tf:resource")
                    .into_iter()
                    .next()
                    .map(|a| (false, a))
                    .or_else(|| {
                        ann_args(arena, *annotations, src, "tf:data")
                            .into_iter()
                            .next()
                            .map(|a| (true, a))
                    })
                {
                    let res_type = rargs.first().copied().unwrap_or("");
                    let res_name = rargs.get(1).copied().unwrap_or("");
                    if res_type.is_empty() || res_name.is_empty() {
                        return true;
                    }
                    let canonical = if is_data {
                        format!("data.{res_type}.{res_name}")
                    } else {
                        format!("{res_type}.{res_name}")
                    };
                    let node_id =
                        ids::symbol_id(ctx.file_path, NodeKind::CloudResource, &canonical);
                    let classification = classify_resource(res_type);

                    if seen_nodes.insert(node_id.clone()) {
                        out.parsed.add_node(
                            ExtractedNode::new(&node_id, NodeKind::CloudResource, &canonical)
                                .with_path(ctx.file_path)
                                .with_file_path(ctx.file_path)
                                .with_language("terraform")
                                .with_symbol(&canonical)
                                .with_line_range(sl, el)
                                .with_prop("hcl_block", json!(if is_data { "data" } else { "resource" }))
                                .with_prop("resource_type", json!(res_type))
                                .with_prop("provider", json!(classification.provider))
                                .with_prop("resource_role", json!(classification.resource_role))
                                .with_prop("mode", json!(if is_data { "data" } else { "managed" })),
                        );
                    }
                    add_edge_once(
                        &mut out.parsed,
                        &mut seen_edges,
                        &file_id,
                        &node_id,
                        RelationshipKind::Contains,
                    );
                    symbols_by_canonical.insert(canonical.clone(), node_id.clone());

                    let is_util = is_utility_provider(&classification.provider);
                    let cloud_id = if !is_util {
                        let cid = ensure_cloud(
                            &mut out.parsed,
                            &mut seen_nodes,
                            &classification.provider,
                            None,
                            None,
                        );
                        add_edge_once(
                            &mut out.parsed,
                            &mut seen_edges,
                            &node_id,
                            &cid,
                            RelationshipKind::HostedIn,
                        );
                        cid
                    } else {
                        String::new()
                    };

                    if !is_data && !is_util {
                        let kv = collect_kv_map(arena, *members, src);
                        emit_specialized_resource(
                            ctx.file_path,
                            res_type,
                            res_name,
                            &node_id,
                            &cloud_id,
                            sl,
                            el,
                            &classification,
                            &kv,
                            &mut out.parsed,
                            &mut seen_nodes,
                            &mut seen_edges,
                        );
                    }

                    // Nested env vars
                    for &mid in arena.children_of(*members) {
                        if let Some(mn) = arena.get(mid)
                            && let NodePayload::MemberDeclaration {
                                annotations: manns, ..
                            } = &mn.payload
                            && let Some(eargs) =
                                ann_args(arena, *manns, src, "tf:env_var").first()
                        {
                            let env_key = eargs.first().copied().unwrap_or("");
                            let init = eargs.get(1).copied().unwrap_or("");
                            if !env_key.is_empty() {
                                let (eline, _) = mn.span.start_pos_1based();
                                let short_name = format!("env.{env_key}");
                                let full_canonical = format!("{canonical}.{short_name}");
                                let member_id = ids::symbol_id(
                                    ctx.file_path,
                                    NodeKind::Member,
                                    &full_canonical,
                                );
                                if seen_nodes.insert(member_id.clone()) {
                                    let mut n = ExtractedNode::new(
                                        &member_id,
                                        NodeKind::Member,
                                        &short_name,
                                    )
                                    .with_path(ctx.file_path)
                                    .with_file_path(ctx.file_path)
                                    .with_language("terraform")
                                    .with_symbol(&full_canonical)
                                    .with_line_range(eline, eline)
                                    .with_prop("hcl_block", json!("environment"))
                                    .with_prop("member_kind", json!("env_var"));
                                    if !init.is_empty() {
                                        n = n
                                            .with_prop("initializer", json!(init))
                                            .with_prop("initializer_expression", json!(init));
                                    }
                                    out.parsed.add_node(n);
                                }
                                add_edge_once(
                                    &mut out.parsed,
                                    &mut seen_edges,
                                    &file_id,
                                    &member_id,
                                    RelationshipKind::Contains,
                                );
                                add_edge_once(
                                    &mut out.parsed,
                                    &mut seen_edges,
                                    &node_id,
                                    &member_id,
                                    RelationshipKind::DependsOn,
                                );
                                collect_tf_refs(arena, *manns, src, &member_id, &mut pending_refs);
                            }
                        }
                    }

                    collect_tf_refs(arena, *annotations, src, &node_id, &mut pending_refs);
                } else if let Some(margs) =
                    ann_args(arena, *annotations, src, "tf:module").first()
                {
                    let mod_name = margs.first().copied().unwrap_or("");
                    let source = margs.get(1).copied().unwrap_or("");
                    let version = margs.get(2).copied().unwrap_or("");
                    if !mod_name.is_empty() {
                        let canonical = format!("module.{mod_name}");
                        let node_id = ids::symbol_id(ctx.file_path, NodeKind::Module, mod_name);
                        if seen_nodes.insert(node_id.clone()) {
                            let mut n = ExtractedNode::new(&node_id, NodeKind::Module, mod_name)
                                .with_path(ctx.file_path)
                                .with_file_path(ctx.file_path)
                                .with_language("terraform")
                                .with_symbol(&canonical)
                                .with_line_range(sl, el)
                                .with_prop("hcl_block", json!("module"));
                            if !source.is_empty() {
                                n = n
                                    .with_prop("source", json!(source))
                                    .with_prop("is_local_source", json!(is_local_module_source(source)));
                                out.parsed.add_unresolved(
                                    UnresolvedRef::new(&node_id, source, RelationshipKind::DependsOn)
                                        .with_line(sl),
                                );
                            }
                            if !version.is_empty() {
                                n = n.with_prop("version", json!(version));
                            }
                            out.parsed.add_node(n);
                        }
                        add_edge_once(
                            &mut out.parsed,
                            &mut seen_edges,
                            &file_id,
                            &node_id,
                            RelationshipKind::Contains,
                        );
                        symbols_by_canonical.insert(canonical, node_id.clone());
                        collect_tf_refs(arena, *annotations, src, &node_id, &mut pending_refs);
                    }
                } else if let Some(pargs) =
                    ann_args(arena, *annotations, src, "tf:provider").first()
                {
                    let provider_name = pargs.first().copied().unwrap_or("");
                    let region = pargs.get(1).copied();
                    let alias = pargs.get(2).copied();
                    if !provider_name.is_empty() && !is_utility_provider(provider_name) {
                        let cloud_id = ensure_cloud(
                            &mut out.parsed,
                            &mut seen_nodes,
                            provider_name,
                            region,
                            alias,
                        );
                        add_edge_once(
                            &mut out.parsed,
                            &mut seen_edges,
                            &file_id,
                            &cloud_id,
                            RelationshipKind::UsesCloud,
                        );
                        collect_tf_refs(arena, *annotations, src, &cloud_id, &mut pending_refs);
                    }
                } else if let Some(dargs) =
                    ann_args(arena, *annotations, src, "tf:dependency").first()
                {
                    let dep_name = dargs.first().copied().unwrap_or("");
                    let config_path = dargs.get(1).copied().unwrap_or("");
                    if !dep_name.is_empty() {
                        let canonical = format!("dependency.{dep_name}");
                        let node_id = type_ids_by_name
                            .get(&canonical)
                            .cloned()
                            .unwrap_or_else(|| ids::type_id(ctx.file_path, &canonical));
                        if seen_nodes.insert(node_id.clone()) {
                            let mut n = ExtractedNode::new(&node_id, NodeKind::Type, &canonical)
                                .with_path(ctx.file_path)
                                .with_file_path(ctx.file_path)
                                .with_language("terraform")
                                .with_symbol(&canonical)
                                .with_line_range(sl, el)
                                .with_prop("hcl_block", json!("dependency"));
                            if !config_path.is_empty() {
                                n = n.with_prop("config_path", json!(config_path));
                            }
                            out.parsed.add_node(n);
                        }
                        add_edge_once(
                            &mut out.parsed,
                            &mut seen_edges,
                            &file_id,
                            &node_id,
                            RelationshipKind::Contains,
                        );
                        symbols_by_canonical.insert(canonical, node_id.clone());
                        if !config_path.is_empty() {
                            out.parsed.add_unresolved(
                                UnresolvedRef::new(&node_id, config_path, RelationshipKind::DependsOn)
                                    .with_line(sl),
                            );
                        }
                        collect_tf_refs(arena, *annotations, src, &node_id, &mut pending_refs);
                    }
                } else if let Some(iargs) =
                    ann_args(arena, *annotations, src, "tf:include").first()
                {
                    let inc_name = iargs.first().copied().unwrap_or("root");
                    let inc_path = iargs.get(1).copied().unwrap_or("");
                    let canonical = format!("include.{inc_name}");
                    let node_id = type_ids_by_name
                        .get(&canonical)
                        .cloned()
                        .unwrap_or_else(|| ids::type_id(ctx.file_path, &canonical));
                    if seen_nodes.insert(node_id.clone()) {
                        let mut n = ExtractedNode::new(&node_id, NodeKind::Type, &canonical)
                            .with_path(ctx.file_path)
                            .with_file_path(ctx.file_path)
                            .with_language("terraform")
                            .with_symbol(&canonical)
                            .with_line_range(sl, el)
                            .with_prop("hcl_block", json!("include"));
                        if !inc_path.is_empty() {
                            n = n.with_prop("include_path", json!(inc_path));
                        }
                        out.parsed.add_node(n);
                    }
                    add_edge_once(
                        &mut out.parsed,
                        &mut seen_edges,
                        &file_id,
                        &node_id,
                        RelationshipKind::Contains,
                    );
                    symbols_by_canonical.insert(canonical, node_id.clone());
                    if !inc_path.is_empty() {
                        out.parsed.add_unresolved(
                            UnresolvedRef::new(&node_id, inc_path, RelationshipKind::DependsOn)
                                .with_line(sl),
                        );
                    }
                    collect_tf_refs(arena, *annotations, src, &node_id, &mut pending_refs);
                }
            }
            NodePayload::MemberDeclaration { annotations, .. } => {
                if let Some(rpargs) =
                    ann_args(arena, *annotations, src, "tf:required_provider").first()
                {
                    let local_name = rpargs.first().copied().unwrap_or("");
                    let source = rpargs.get(1).copied().unwrap_or(local_name);
                    let version = rpargs.get(2).copied().unwrap_or("");
                    if !source.is_empty() {
                        let pkg_id = ids::package_id("terraform", source);
                        if seen_nodes.insert(pkg_id.clone()) {
                            let mut pkg = ExtractedNode::new(&pkg_id, NodeKind::Package, source)
                                .with_path(ctx.file_path)
                                .with_file_path(ctx.file_path)
                                .with_language("terraform")
                                .with_prop("ecosystem", json!("terraform"))
                                .with_prop("provider_local_name", json!(local_name));
                            if !version.is_empty() {
                                pkg = pkg.with_prop("version", json!(version));
                            }
                            out.parsed.add_node(pkg);
                        }
                        add_edge_once(
                            &mut out.parsed,
                            &mut seen_edges,
                            &file_id,
                            &pkg_id,
                            RelationshipKind::DependsOn,
                        );
                        if !local_name.is_empty() && !is_utility_provider(local_name) {
                            let cloud_id = ensure_cloud(
                                &mut out.parsed,
                                &mut seen_nodes,
                                local_name,
                                None,
                                None,
                            );
                            add_edge_once(
                                &mut out.parsed,
                                &mut seen_edges,
                                &file_id,
                                &cloud_id,
                                RelationshipKind::UsesCloud,
                            );
                        }
                    }
                } else if let Some(vargs) =
                    ann_args(arena, *annotations, src, "tf:variable").first()
                {
                    let vname = vargs.first().copied().unwrap_or("");
                    let vtype = vargs.get(1).copied().unwrap_or("");
                    let vdefault = vargs.get(2).copied().unwrap_or("");
                    if !vname.is_empty() {
                        let canonical = format!("var.{vname}");
                        let node_id = member_ids_by_name
                            .get(&canonical)
                            .cloned()
                            .unwrap_or_else(|| ids::member_id(ctx.file_path, &canonical));
                        if seen_nodes.insert(node_id.clone()) {
                            let mut n =
                                ExtractedNode::new(&node_id, NodeKind::Member, &canonical)
                                    .with_path(ctx.file_path)
                                    .with_file_path(ctx.file_path)
                                    .with_language("terraform")
                                    .with_symbol(&canonical)
                                    .with_line_range(sl, el)
                                    .with_prop("hcl_block", json!("variable"))
                                    .with_prop("member_kind", json!("variable"));
                            if !vtype.is_empty() {
                                n = n.with_prop("variable_type", json!(vtype));
                            }
                            if !vdefault.is_empty() {
                                n = n
                                    .with_prop("default_value", json!(vdefault))
                                    .with_prop("initializer", json!(vdefault));
                            }
                            out.parsed.add_node(n);
                        }
                        add_edge_once(
                            &mut out.parsed,
                            &mut seen_edges,
                            &file_id,
                            &node_id,
                            RelationshipKind::Contains,
                        );
                        symbols_by_canonical.insert(canonical, node_id.clone());
                        collect_tf_refs(arena, *annotations, src, &node_id, &mut pending_refs);
                    }
                } else if let Some(oargs) = ann_args(arena, *annotations, src, "tf:output").first()
                {
                    let oname = oargs.first().copied().unwrap_or("");
                    let oval = oargs.get(1).copied().unwrap_or("");
                    if !oname.is_empty() {
                        let canonical = format!("output.{oname}");
                        let node_id = member_ids_by_name
                            .get(&canonical)
                            .cloned()
                            .unwrap_or_else(|| ids::member_id(ctx.file_path, &canonical));
                        if seen_nodes.insert(node_id.clone()) {
                            let mut n =
                                ExtractedNode::new(&node_id, NodeKind::Member, &canonical)
                                    .with_path(ctx.file_path)
                                    .with_file_path(ctx.file_path)
                                    .with_language("terraform")
                                    .with_symbol(&canonical)
                                    .with_line_range(sl, el)
                                    .with_prop("hcl_block", json!("output"))
                                    .with_prop("member_kind", json!("output"));
                            if !oval.is_empty() {
                                n = n
                                    .with_prop("value", json!(oval))
                                    .with_prop("initializer", json!(oval));
                            }
                            out.parsed.add_node(n);
                        }
                        add_edge_once(
                            &mut out.parsed,
                            &mut seen_edges,
                            &file_id,
                            &node_id,
                            RelationshipKind::Contains,
                        );
                        symbols_by_canonical.insert(canonical, node_id.clone());
                        collect_tf_refs(arena, *annotations, src, &node_id, &mut pending_refs);
                    }
                } else if let Some(largs) = ann_args(arena, *annotations, src, "tf:local").first() {
                    let lname = largs.first().copied().unwrap_or("");
                    let lval = largs.get(1).copied().unwrap_or("");
                    if !lname.is_empty() {
                        let canonical = format!("local.{lname}");
                        let node_id = member_ids_by_name
                            .get(&canonical)
                            .cloned()
                            .unwrap_or_else(|| ids::member_id(ctx.file_path, &canonical));
                        if seen_nodes.insert(node_id.clone()) {
                            let mut n =
                                ExtractedNode::new(&node_id, NodeKind::Member, &canonical)
                                    .with_path(ctx.file_path)
                                    .with_file_path(ctx.file_path)
                                    .with_language("terraform")
                                    .with_symbol(&canonical)
                                    .with_line_range(sl, el)
                                    .with_prop("hcl_block", json!("locals"))
                                    .with_prop("member_kind", json!("local"));
                            if !lval.is_empty() {
                                n = n
                                    .with_prop("initializer", json!(lval))
                                    .with_prop("initializer_expression", json!(lval));
                            }
                            out.parsed.add_node(n);
                        }
                        add_edge_once(
                            &mut out.parsed,
                            &mut seen_edges,
                            &file_id,
                            &node_id,
                            RelationshipKind::Contains,
                        );
                        symbols_by_canonical.insert(canonical, node_id.clone());
                        collect_tf_refs(arena, *annotations, src, &node_id, &mut pending_refs);
                    }
                } else if let Some(aargs) = ann_args(arena, *annotations, src, "tf:attr").first() {
                    let aname = aargs.first().copied().unwrap_or("");
                    let aval = aargs
                        .get(1)
                        .copied()
                        .filter(|s| !s.is_empty())
                        .or_else(|| {
                            ann_args(arena, *annotations, src, "tf:val")
                                .first()
                                .and_then(|v| v.first().copied())
                        })
                        .unwrap_or("");
                    if !aname.is_empty() {
                        let node_id = member_ids_by_name
                            .get(aname)
                            .cloned()
                            .unwrap_or_else(|| ids::member_id(ctx.file_path, aname));
                        if seen_nodes.insert(node_id.clone()) {
                            let mut n = ExtractedNode::new(&node_id, NodeKind::Member, aname)
                                .with_path(ctx.file_path)
                                .with_file_path(ctx.file_path)
                                .with_language("terraform")
                                .with_symbol(aname)
                                .with_line_range(sl, el)
                                .with_prop("member_kind", json!("attr"));
                            if !aval.is_empty() {
                                n = n
                                    .with_prop("initializer", json!(aval))
                                    .with_prop("initializer_expression", json!(aval));
                            }
                            out.parsed.add_node(n);
                        }
                        add_edge_once(
                            &mut out.parsed,
                            &mut seen_edges,
                            &file_id,
                            &node_id,
                            RelationshipKind::Contains,
                        );
                        symbols_by_canonical.insert(aname.to_owned(), node_id.clone());
                        if let Some(var_name) = aname
                            .strip_prefix("inputs.")
                            .or_else(|| aname.strip_prefix("tfvars."))
                            .filter(|s| !s.is_empty())
                        {
                            out.parsed.add_unresolved(
                                UnresolvedRef::new(
                                    &node_id,
                                    format!("var.{var_name}"),
                                    RelationshipKind::Configures,
                                )
                                .with_line(sl),
                            );
                        }
                        collect_tf_refs(arena, *annotations, src, &node_id, &mut pending_refs);
                    }
                }
            }
            _ => {}
        }
        true
    });

    // Wire intra-file and cross-file Terraform symbol references
    let mut seen_unresolved: FxHashSet<(String, String)> = FxHashSet::default();
    for pref in pending_refs {
        if let Some(target_id) = symbols_by_canonical.get(&pref.target) {
            if *target_id != pref.from_id {
                let key = (
                    pref.from_id.clone(),
                    target_id.clone(),
                    RelationshipKind::DependsOn,
                );
                if seen_edges.insert(key) {
                    out.parsed.add_edge(
                        ExtractedEdge::new(&pref.from_id, target_id, RelationshipKind::DependsOn)
                            .with_prop("via", json!(pref.via))
                            .with_prop("line", json!(pref.line)),
                    );
                }
            }
        } else if seen_unresolved.insert((pref.from_id.clone(), pref.target.clone())) {
            out.parsed.add_unresolved(
                UnresolvedRef::new(&pref.from_id, pref.target, RelationshipKind::DependsOn)
                    .with_line(pref.line)
                    .with_prop("via", json!(pref.via)),
            );
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn emit_specialized_resource(
    file_path: &str,
    res_type: &str,
    res_name: &str,
    resource_node_id: &str,
    cloud_id: &str,
    sl: u32,
    el: u32,
    classification: &catalog::InfraClassification,
    kv: &FxHashMap<&str, &str>,
    pf: &mut crate::ParsedFile,
    seen_nodes: &mut FxHashSet<String>,
    seen_edges: &mut FxHashSet<(String, String, RelationshipKind)>,
) {
    let find_first = |keys: &[&str]| -> Option<&str> {
        keys.iter()
            .find_map(|&k| kv.get(k).copied().filter(|v| !v.is_empty()))
    };

    let link = |pf: &mut crate::ParsedFile,
                    seen_edges: &mut FxHashSet<(String, String, RelationshipKind)>,
                    sem_id: &str| {
        add_edge_once(pf, seen_edges, resource_node_id, sem_id, RelationshipKind::Deploys);
        add_edge_once(
            pf,
            seen_edges,
            sem_id,
            resource_node_id,
            RelationshipKind::ImplementedBy,
        );
        add_edge_once(pf, seen_edges, sem_id, cloud_id, RelationshipKind::HostedIn);
    };

    match classification.category {
        InfraCategory::CloudResource => {}
        InfraCategory::Database => {
            let db_system = classification.db_system.unwrap_or("relational");
            let explicit_engine = find_first(&["engine", "database_version"]);
            let engine = infer_database_engine(res_type, explicit_engine)
                .map(|c| c.into_owned())
                .unwrap_or_else(|| db_system.to_owned());
            let db_name = find_first(DATABASE_NAME_ATTRS).unwrap_or(res_name);
            let db_id = ids::database_id(&engine, db_name);
            if seen_nodes.insert(db_id.clone()) {
                pf.add_node(
                    ExtractedNode::new(&db_id, NodeKind::Database, db_name)
                        .with_path(file_path)
                        .with_file_path(file_path)
                        .with_language("terraform")
                        .with_line_range(sl, el)
                        .with_prop("db_system", json!(db_system))
                        .with_prop("engine", json!(engine))
                        .with_prop("provider", json!(classification.provider))
                        .with_prop("resource_type", json!(res_type))
                        .with_prop("provisioned_by", json!("terraform")),
                );
            }
            link(pf, seen_edges, &db_id);
        }
        InfraCategory::Topic => {
            let broker = classification.broker_engine.unwrap_or("messaging");
            let topic_name = find_first(TOPIC_NAME_ATTRS).unwrap_or(res_name);
            let topic_id = ids::topic_id(broker, topic_name);
            if seen_nodes.insert(topic_id.clone()) {
                pf.add_node(
                    ExtractedNode::new(&topic_id, NodeKind::Topic, topic_name)
                        .with_path(file_path)
                        .with_file_path(file_path)
                        .with_language("terraform")
                        .with_line_range(sl, el)
                        .with_prop("broker_engine", json!(broker))
                        .with_prop("provider", json!(classification.provider))
                        .with_prop("resource_type", json!(res_type))
                        .with_prop("provisioned_by", json!("terraform")),
                );
            }
            link(pf, seen_edges, &topic_id);
        }
        InfraCategory::DataSet => {
            let ds_name = find_first(DATASET_NAME_ATTRS).unwrap_or(res_name);
            let ds_id = ids::symbol_id(file_path, NodeKind::DataSet, ds_name);
            if seen_nodes.insert(ds_id.clone()) {
                pf.add_node(
                    ExtractedNode::new(&ds_id, NodeKind::DataSet, ds_name)
                        .with_path(file_path)
                        .with_file_path(file_path)
                        .with_language("terraform")
                        .with_line_range(sl, el)
                        .with_prop("provider", json!(classification.provider))
                        .with_prop("resource_type", json!(res_type))
                        .with_prop("provisioned_by", json!("terraform")),
                );
            }
            link(pf, seen_edges, &ds_id);
        }
        InfraCategory::Table => {
            let tbl_name = find_first(TABLE_NAME_ATTRS).unwrap_or(res_name);
            let tbl_id = ids::table_id(tbl_name);
            if seen_nodes.insert(tbl_id.clone()) {
                pf.add_node(
                    ExtractedNode::new(&tbl_id, NodeKind::Table, tbl_name)
                        .with_path(file_path)
                        .with_file_path(file_path)
                        .with_language("terraform")
                        .with_line_range(sl, el)
                        .with_prop("provider", json!(classification.provider))
                        .with_prop("resource_type", json!(res_type))
                        .with_prop("provisioned_by", json!("terraform")),
                );
            }
            link(pf, seen_edges, &tbl_id);
        }
        InfraCategory::Endpoint => {
            let ep_name = find_first(ENDPOINT_NAME_ATTRS).unwrap_or(res_name);
            let ep_id = ids::symbol_id(file_path, NodeKind::Endpoint, ep_name);
            if seen_nodes.insert(ep_id.clone()) {
                pf.add_node(
                    ExtractedNode::new(&ep_id, NodeKind::Endpoint, ep_name)
                        .with_path(file_path)
                        .with_file_path(file_path)
                        .with_language("terraform")
                        .with_line_range(sl, el)
                        .with_prop("provider", json!(classification.provider))
                        .with_prop("resource_type", json!(res_type))
                        .with_prop("provisioned_by", json!("terraform")),
                );
            }
            link(pf, seen_edges, &ep_id);
        }
        InfraCategory::Job => {
            let job_name = find_first(&["name", "script_name", "schedule"]).unwrap_or(res_name);
            let job_id = ids::symbol_id(file_path, NodeKind::Job, job_name);
            if seen_nodes.insert(job_id.clone()) {
                pf.add_node(
                    ExtractedNode::new(&job_id, NodeKind::Job, job_name)
                        .with_path(file_path)
                        .with_file_path(file_path)
                        .with_language("terraform")
                        .with_line_range(sl, el)
                        .with_prop("provider", json!(classification.provider))
                        .with_prop("resource_type", json!(res_type))
                        .with_prop("provisioned_by", json!("terraform")),
                );
            }
            link(pf, seen_edges, &job_id);
        }
        InfraCategory::Policy => {
            let pol_name = find_first(&["name", "role", "decision"]).unwrap_or(res_name);
            let pol_id = ids::symbol_id(file_path, NodeKind::Policy, pol_name);
            if seen_nodes.insert(pol_id.clone()) {
                pf.add_node(
                    ExtractedNode::new(&pol_id, NodeKind::Policy, pol_name)
                        .with_path(file_path)
                        .with_file_path(file_path)
                        .with_language("terraform")
                        .with_line_range(sl, el)
                        .with_prop("provider", json!(classification.provider))
                        .with_prop("resource_type", json!(res_type))
                        .with_prop("provisioned_by", json!("terraform")),
                );
            }
            link(pf, seen_edges, &pol_id);
        }
    }
}

fn collect_tf_refs(
    arena: &UastArena,
    annotations: ce_uast::NodeRange,
    src: &str,
    from_id: &str,
    out: &mut Vec<PendingRef>,
) {
    for rargs in ann_args(arena, annotations, src, "tf:ref") {
        let target = rargs.first().copied().unwrap_or("");
        let via = rargs.get(1).copied().unwrap_or("attr");
        let line: u32 = rargs
            .get(2)
            .and_then(|s| s.parse().ok())
            .unwrap_or(1);
        if !target.is_empty() {
            out.push(PendingRef {
                from_id: from_id.to_owned(),
                target: target.to_owned(),
                via: via.to_owned(),
                line,
            });
        }
    }
}
