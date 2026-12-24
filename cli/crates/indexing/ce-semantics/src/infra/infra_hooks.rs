//! Bounded UAST-only semantic hooks for `ce-parser-infra` languages:
//! `docker`, `kubernetes`, `cloudformation`, `ansible`, `ci_pipeline`, `openapi`,
//! `nix`, `rego`, and `starlark`.
//!
//! Operates exclusively on `&UastArena` and `&mut UastExtractOutput` — zero `tree-sitter`.

use ce_ontology::{NodeKind, RelationshipKind};
use ce_uast::{NodeId, NodePayload, NodeRange, UastArena};
use rustc_hash::{FxHashMap, FxHashSet};
use serde_json::json;

use super::common_hooks::{add_edge_once, ann_args, has_ann};
use crate::{
    ExtractedNode, SemanticFileContext, UastExtractOutput, UnresolvedRef, ids, normalize_http_route,
};

// ---------------------------------------------------------------------------
// 1. Docker (`docker` — Dockerfile + Compose)
// ---------------------------------------------------------------------------

pub fn apply_docker_uast_semantics<'a>(
    arena: &UastArena,
    root: NodeId,
    ctx: &SemanticFileContext<'a>,
    out: &mut UastExtractOutput<'a>,
) {
    let src = ctx.source;
    let file_id = ctx.file_id();
    let mut seen_nodes: FxHashSet<String> = out.parsed.nodes.iter().map(|n| n.id.clone()).collect();
    let mut seen_edges: FxHashSet<(String, String, RelationshipKind)> = out
        .parsed
        .edges
        .iter()
        .map(|e| (e.from_id.clone(), e.to_id.clone(), e.kind))
        .collect();

    let mut stage_ids: FxHashMap<String, String> = FxHashMap::default();
    let mut pending_stage_deps: Vec<(String, String, u32)> = Vec::new();
    let mut pending_compose_deps: Vec<(String, String)> = Vec::new();

    arena.walk_preorder_pruning(root, |id| {
        let Some(node) = arena.get(id) else {
            return false;
        };
        if let NodePayload::TypeDeclaration {
            name,
            annotations,
            members,
            ..
        } = &node.payload
        {
            let cname = arena.slice_trimmed(*name, src);
            if cname.is_empty() {
                return true;
            }
            let (sl, _) = node.span.line_range_1based();

            if let Some(args) = ann_args(arena, *annotations, src, "docker:stage").first() {
                let base_img = args.first().copied().unwrap_or("");
                let res_id = ids::symbol_id(ctx.file_path, NodeKind::Container, cname);

                let mut exposed_ports = Vec::new();
                for &mid in arena.children_of(*members) {
                    let Some(mn) = arena.get(mid) else { continue };
                    match &mn.payload {
                        NodePayload::MemberDeclaration {
                            annotations: manns, ..
                        } => {
                            for pargs in ann_args(arena, *manns, src, "docker:expose") {
                                if let Some(&p) = pargs.first() {
                                    exposed_ports.push(p.to_owned());
                                }
                            }
                        }
                        NodePayload::FunctionDeclaration {
                            annotations: manns, ..
                        } => {
                            for eargs in ann_args(arena, *manns, src, "docker:entrypoint") {
                                let instr = eargs.first().copied().unwrap_or("ENTRYPOINT");
                                let cmd_text = eargs.get(1).copied().unwrap_or("");
                                let (eline, _) = mn.span.start_pos_1based();
                                let ep_id = format!(
                                    "{file_id}:ep:{}:{eline}",
                                    instr.to_ascii_lowercase()
                                );
                                if seen_nodes.insert(ep_id.clone()) {
                                    out.parsed.add_node(
                                        ExtractedNode::new(&ep_id, NodeKind::EntryPoint, cmd_text)
                                            .with_file_path(ctx.file_path)
                                            .with_language("docker")
                                            .with_prop("instruction", instr)
                                            .with_prop("start_line", eline),
                                    );
                                }
                                add_edge_once(
                                    &mut out.parsed,
                                    &mut seen_edges,
                                    &res_id,
                                    &ep_id,
                                    RelationshipKind::HasEntrypoint,
                                );
                            }
                        }
                        _ => {}
                    }
                }

                if seen_nodes.insert(res_id.clone()) {
                    let mut n = ExtractedNode::new(&res_id, NodeKind::Container, cname)
                        .with_file_path(ctx.file_path)
                        .with_language("docker")
                        .with_prop("resource_type", "docker_stage")
                        .with_prop("base_image", base_img)
                        .with_prop("start_line", sl);
                    if !exposed_ports.is_empty() {
                        n = n.with_prop("exposed_ports", json!(exposed_ports));
                    }
                    out.parsed.add_node(n);
                }
                add_edge_once(
                    &mut out.parsed,
                    &mut seen_edges,
                    &file_id,
                    &res_id,
                    RelationshipKind::Contains,
                );
                if !base_img.is_empty() {
                    pending_stage_deps.push((res_id.clone(), base_img.to_owned(), sl));
                }
                for cargs in ann_args(arena, *annotations, src, "docker:copy_from") {
                    if let Some(&from_stage) = cargs.first() {
                        pending_stage_deps.push((res_id.clone(), from_stage.to_owned(), sl));
                    }
                }
                stage_ids.insert(cname.to_owned(), res_id);
            } else if let Some(args) =
                ann_args(arena, *annotations, src, "docker:compose_service").first()
            {
                let img = args.first().copied().unwrap_or("");
                let res_id = ids::symbol_id(ctx.file_path, NodeKind::Container, cname);
                let mut ports = Vec::new();
                for &mid in arena.children_of(*members) {
                    if let Some(mn) = arena.get(mid)
                        && let NodePayload::MemberDeclaration {
                            annotations: manns, ..
                        } = &mn.payload
                    {
                        for pargs in ann_args(arena, *manns, src, "docker:port") {
                            if let Some(&p) = pargs.first() {
                                ports.push(p.to_owned());
                            }
                        }
                    }
                }
                if seen_nodes.insert(res_id.clone()) {
                    let mut n = ExtractedNode::new(&res_id, NodeKind::Container, cname)
                        .with_file_path(ctx.file_path)
                        .with_language("docker")
                        .with_prop("resource_type", "compose_service");
                    if !img.is_empty() {
                        n = n.with_prop("image", img);
                    }
                    if let Some(bargs) =
                        ann_args(arena, *annotations, src, "docker:build").first()
                    {
                        let bctx = bargs.first().copied().unwrap_or("");
                        let df = bargs.get(1).copied().unwrap_or("");
                        if !bctx.is_empty() {
                            n = n.with_prop("build_context", bctx);
                        }
                        if !df.is_empty() {
                            n = n.with_prop("dockerfile", df);
                        }
                    }
                    let env_hosts: Vec<&str> = ann_args(arena, *annotations, src, "docker:env_host")
                        .into_iter()
                        .filter_map(|args| args.first().copied())
                        .filter(|h| !h.is_empty())
                        .collect();
                    if !env_hosts.is_empty() {
                        n = n.with_prop("env_service_hosts", json!(env_hosts));
                    }
                    if !ports.is_empty() {
                        n = n.with_prop("ports", json!(ports));
                    }
                    out.parsed.add_node(n);
                }
                add_edge_once(
                    &mut out.parsed,
                    &mut seen_edges,
                    &file_id,
                    &res_id,
                    RelationshipKind::Contains,
                );
                for dargs in ann_args(arena, *annotations, src, "docker:depends_on") {
                    if let Some(&dep) = dargs.first() {
                        pending_compose_deps.push((res_id.clone(), dep.to_owned()));
                    }
                }
                stage_ids.insert(cname.to_owned(), res_id);
            }
        }
        true
    });

    for (from_id, target, line) in pending_stage_deps {
        if let Some(to_id) = stage_ids.get(&target) {
            add_edge_once(
                &mut out.parsed,
                &mut seen_edges,
                &from_id,
                to_id,
                RelationshipKind::DependsOn,
            );
        } else {
            out.parsed.add_unresolved(
                UnresolvedRef::new(&from_id, target, RelationshipKind::DependsOn).with_line(line),
            );
        }
    }
    for (from_id, dep) in pending_compose_deps {
        if let Some(to_id) = stage_ids.get(&dep) {
            add_edge_once(
                &mut out.parsed,
                &mut seen_edges,
                &from_id,
                to_id,
                RelationshipKind::DependsOn,
            );
        }
    }
}

fn emit_container_image_infra(
    pf: &mut crate::ParsedFile,
    seen_nodes: &mut FxHashSet<String>,
    seen_edges: &mut FxHashSet<(String, String, RelationshipKind)>,
    file_path: &str,
    owner_id: &str,
    svc_name: &str,
    image: &str,
) {
    let Some((cat, eng)) = crate::lexicon::classify_container_image_infra(image) else {
        return;
    };
    let label = if svc_name.trim().is_empty() {
        eng
    } else {
        svc_name.trim()
    };
    match cat {
        "db" => {
            let db_id = ids::database_id(eng, label);
            if seen_nodes.insert(db_id.clone()) {
                pf.add_node(
                    ExtractedNode::new(&db_id, NodeKind::Database, label)
                        .with_path(file_path)
                        .with_file_path(file_path)
                        .with_prop("engine", json!(eng)),
                );
            }
            add_edge_once(pf, seen_edges, owner_id, &db_id, RelationshipKind::Contains);
        }
        "cache" => {
            let cache_id = format!("cache:{}", label.to_ascii_lowercase());
            if seen_nodes.insert(cache_id.clone()) {
                pf.add_node(
                    ExtractedNode::new(&cache_id, NodeKind::Cache, label)
                        .with_path(file_path)
                        .with_file_path(file_path)
                        .with_prop("engine", json!(eng.to_ascii_lowercase())),
                );
            }
            add_edge_once(pf, seen_edges, owner_id, &cache_id, RelationshipKind::Contains);
        }
        "broker" => {
            let topic_id = ids::topic_id(eng, label);
            if seen_nodes.insert(topic_id.clone()) {
                pf.add_node(
                    ExtractedNode::new(&topic_id, NodeKind::Topic, label)
                        .with_path(file_path)
                        .with_file_path(file_path)
                        .with_prop("broker", json!(eng)),
                );
            }
            add_edge_once(pf, seen_edges, owner_id, &topic_id, RelationshipKind::Contains);
        }
        _ => {}
    }
}

// ---------------------------------------------------------------------------
// 2. Kubernetes (`kubernetes`)
// ---------------------------------------------------------------------------

pub fn apply_kubernetes_uast_semantics<'a>(
    arena: &UastArena,
    root: NodeId,
    ctx: &SemanticFileContext<'a>,
    out: &mut UastExtractOutput<'a>,
) {
    let src = ctx.source;
    let file_id = ctx.file_id();
    let mut seen_nodes: FxHashSet<String> = out.parsed.nodes.iter().map(|n| n.id.clone()).collect();
    let mut seen_edges: FxHashSet<(String, String, RelationshipKind)> = out
        .parsed
        .edges
        .iter()
        .map(|e| (e.from_id.clone(), e.to_id.clone(), e.kind))
        .collect();

    arena.walk_preorder_pruning(root, |id| {
        let Some(node) = arena.get(id) else {
            return false;
        };
        if let NodePayload::TypeDeclaration {
            name, annotations, ..
        } = &node.payload
        {
            let rname = arena.slice_trimmed(*name, src);
            if rname.is_empty() {
                return true;
            }
            if has_ann(arena, *annotations, src, "k8s:helm_chart") {
                let cid = ids::symbol_id(ctx.file_path, NodeKind::CloudResource, rname);
                if seen_nodes.insert(cid.clone()) {
                    out.parsed.add_node(
                        ExtractedNode::new(&cid, NodeKind::CloudResource, rname)
                            .with_file_path(ctx.file_path)
                            .with_language("kubernetes")
                            .with_prop("resource_type", "helm_chart"),
                    );
                }
                add_edge_once(
                    &mut out.parsed,
                    &mut seen_edges,
                    &file_id,
                    &cid,
                    RelationshipKind::Contains,
                );
                for dargs in ann_args(arena, *annotations, src, "k8s:chart_dep") {
                    if let Some(&dep) = dargs.first() {
                        out.parsed.add_unresolved(UnresolvedRef::new(
                            &cid,
                            dep,
                            RelationshipKind::DependsOn,
                        ));
                    }
                }
            } else if let Some(args) = ann_args(arena, *annotations, src, "k8s:argo_app").first() {
                let kind = args.first().copied().unwrap_or("Application");
                let dest_ns = args.get(1).copied().unwrap_or("");
                let pid = ids::symbol_id(ctx.file_path, NodeKind::Pipeline, &format!("{kind}:{rname}"));
                if seen_nodes.insert(pid.clone()) {
                    let mut n = ExtractedNode::new(&pid, NodeKind::Pipeline, rname)
                        .with_file_path(ctx.file_path)
                        .with_language("kubernetes")
                        .with_prop("provider", "argocd")
                        .with_prop("k8s_kind", kind);
                    if !dest_ns.is_empty() {
                        n = n.with_prop("trigger", dest_ns);
                    }
                    out.parsed.add_node(n);
                }
                add_edge_once(
                    &mut out.parsed,
                    &mut seen_edges,
                    &file_id,
                    &pid,
                    RelationshipKind::Contains,
                );
                for sargs in ann_args(arena, *annotations, src, "k8s:argo_source") {
                    let repo = sargs.first().copied().unwrap_or("");
                    let path = sargs.get(1).copied().unwrap_or("");
                    let target = if !path.is_empty() { path } else { repo };
                    if !target.is_empty() {
                        out.parsed.add_unresolved(UnresolvedRef::new(
                            &pid,
                            target,
                            RelationshipKind::Deploys,
                        ));
                    }
                }
            } else if let Some(args) = ann_args(arena, *annotations, src, "k8s:resource").first() {
                let kind = args.first().copied().unwrap_or("Resource");
                let ns = args.get(1).copied().unwrap_or("");
                let node_kind = match kind {
                    "Ingress" | "HTTPRoute" | "VirtualService" => NodeKind::Ingress,
                    "CronJob" | "Job" => NodeKind::Job,
                    _ => NodeKind::CloudResource,
                };
                let res_id =
                    ids::symbol_id(ctx.file_path, node_kind, &format!("{kind}:{rname}"));
                let images: Vec<&str> = ann_args(arena, *annotations, src, "k8s:image")
                    .into_iter()
                    .filter_map(|v| v.into_iter().next())
                    .collect();
                let hosts: Vec<&str> = ann_args(arena, *annotations, src, "k8s:host")
                    .into_iter()
                    .filter_map(|v| v.into_iter().next())
                    .collect();
                let backends: Vec<&str> = ann_args(arena, *annotations, src, "k8s:backend")
                    .into_iter()
                    .filter_map(|v| v.into_iter().next())
                    .collect();

                if seen_nodes.insert(res_id.clone()) {
                    let mut n = ExtractedNode::new(&res_id, node_kind, rname)
                        .with_file_path(ctx.file_path)
                        .with_language("kubernetes")
                        .with_prop("k8s_kind", kind);
                    if !ns.is_empty() {
                        n = n.with_prop("namespace", ns);
                    }
                    if !images.is_empty() {
                        n = n.with_prop("images", json!(images));
                    }
                    if !hosts.is_empty() {
                        n = n.with_prop("hosts", json!(hosts));
                    }
                    out.parsed.add_node(n);
                }
                add_edge_once(
                    &mut out.parsed,
                    &mut seen_edges,
                    &file_id,
                    &res_id,
                    RelationshipKind::Contains,
                );
                for img in images {
                    out.parsed.add_unresolved(UnresolvedRef::new(
                        &res_id,
                        img,
                        RelationshipKind::Deploys,
                    ));
                    if !ctx.is_test_project && !crate::is_generic_test_dir(ctx.file_path) {
                        emit_container_image_infra(
                            &mut out.parsed,
                            &mut seen_nodes,
                            &mut seen_edges,
                            ctx.file_path,
                            &res_id,
                            rname,
                            img,
                        );
                    }
                }
                for svc in backends {
                    out.parsed.add_unresolved(UnresolvedRef::new(
                        &res_id,
                        svc,
                        RelationshipKind::Exposes,
                    ));
                }
            }
        }
        true
    });

    // Also collect any Argo Workflows `ci:job` tasks embedded in K8s/Argo directories.
    collect_ci_jobs_into_parsed(arena, root, ctx, out, &mut seen_nodes, &mut seen_edges);
}

// ---------------------------------------------------------------------------
// 3. CloudFormation / SAM (`cloudformation`)
// ---------------------------------------------------------------------------

pub fn apply_cloudformation_uast_semantics<'a>(
    arena: &UastArena,
    root: NodeId,
    ctx: &SemanticFileContext<'a>,
    out: &mut UastExtractOutput<'a>,
) {
    if ctx.is_test_project
        || crate::is_generic_test_dir(ctx.file_path)
        || crate::is_docs_or_example_dir(ctx.file_path)
    {
        return;
    }
    let src = ctx.source;
    let file_id = ctx.file_id();
    let project_name = ctx.project_name.unwrap_or(ctx.file_path);
    let mut seen_nodes: FxHashSet<String> = out.parsed.nodes.iter().map(|n| n.id.clone()).collect();
    let mut seen_edges: FxHashSet<(String, String, RelationshipKind)> = out
        .parsed
        .edges
        .iter()
        .map(|e| (e.from_id.clone(), e.to_id.clone(), e.kind))
        .collect();

    arena.walk_preorder_pruning(root, |id| {
        let Some(node) = arena.get(id) else {
            return false;
        };
        if let NodePayload::TypeDeclaration {
            name,
            annotations,
            members,
            ..
        } = &node.payload
            && let Some(args) = ann_args(arena, *annotations, src, "cfn:resource").first()
        {
            let logical_id = arena.slice_trimmed(*name, src);
            let res_type = args.first().copied().unwrap_or("");
            if logical_id.is_empty() || res_type.is_empty() {
                return true;
            }
            let props = collect_kv_map(arena, *members, src);
            let classif = super::terraform::catalog::classify_aws_cfn_resource(res_type);
            let cr_id = ids::symbol_id(ctx.file_path, NodeKind::CloudResource, logical_id);
            if seen_nodes.insert(cr_id.clone()) {
                out.parsed.add_node(
                    ExtractedNode::new(&cr_id, NodeKind::CloudResource, logical_id)
                        .with_path(ctx.file_path)
                        .with_file_path(ctx.file_path)
                        .with_language("cloudformation")
                        .with_prop("provider", json!("aws"))
                        .with_prop("resource_role", json!(classif.resource_role))
                        .with_prop("resource_type", json!(res_type)),
                );
            }
            add_edge_once(
                &mut out.parsed,
                &mut seen_edges,
                &file_id,
                &cr_id,
                RelationshipKind::Contains,
            );

            emit_cfn_classified_child(
                &mut out.parsed,
                &mut seen_nodes,
                &mut seen_edges,
                ctx.file_path,
                &cr_id,
                logical_id,
                res_type,
                &classif,
                |k| props.get(k).copied(),
            );

            if res_type == "AWS::Serverless::Function" {
                for ev_args in ann_args(arena, *annotations, src, "cfn:sam_event") {
                    let verb = ev_args.first().copied().unwrap_or("ANY");
                    let path = ev_args.get(1).copied().unwrap_or("");
                    if path.is_empty() {
                        continue;
                    }
                    let norm = normalize_http_route("", path);
                    let ep_id = ids::endpoint_id(project_name, verb, &norm);
                    if seen_nodes.insert(ep_id.clone()) {
                        out.parsed.add_node(
                            ExtractedNode::new(
                                &ep_id,
                                NodeKind::Endpoint,
                                format!("{verb} {norm}"),
                            )
                            .with_path(ctx.file_path)
                            .with_file_path(ctx.file_path)
                            .with_language("cloudformation")
                            .with_prop("http_method", json!(verb))
                            .with_prop("route", json!(norm)),
                        );
                    }
                    add_edge_once(
                        &mut out.parsed,
                        &mut seen_edges,
                        &cr_id,
                        &ep_id,
                        RelationshipKind::Exposes,
                    );
                }
            }
        }
        true
    });
}

// ---------------------------------------------------------------------------
// 4. Ansible (`ansible`)
// ---------------------------------------------------------------------------

pub fn apply_ansible_uast_semantics<'a>(
    arena: &UastArena,
    root: NodeId,
    ctx: &SemanticFileContext<'a>,
    out: &mut UastExtractOutput<'a>,
) {
    let src = ctx.source;
    let file_id = ctx.file_id();
    let mut seen_nodes: FxHashSet<String> = out.parsed.nodes.iter().map(|n| n.id.clone()).collect();
    let mut seen_edges: FxHashSet<(String, String, RelationshipKind)> = out
        .parsed
        .edges
        .iter()
        .map(|e| (e.from_id.clone(), e.to_id.clone(), e.kind))
        .collect();
    let mut play_idx = 0usize;

    arena.walk_preorder_pruning(root, |id| {
        let Some(node) = arena.get(id) else {
            return false;
        };
        match &node.payload {
            NodePayload::TypeDeclaration {
                name,
                annotations,
                members,
                ..
            } if has_ann(arena, *annotations, src, "ansible:play") => {
                let play_name = arena.slice_trimmed(*name, src);
                let hosts = ann_args(arena, *annotations, src, "ansible:play")
                    .first()
                    .and_then(|v| v.first().copied())
                    .unwrap_or("");
                let job_id = ids::symbol_id(
                    ctx.file_path,
                    NodeKind::Job,
                    &format!("play:{play_idx}:{play_name}"),
                );
                play_idx += 1;
                if seen_nodes.insert(job_id.clone()) {
                    out.parsed.add_node(
                        ExtractedNode::new(&job_id, NodeKind::Job, play_name)
                            .with_path(ctx.file_path)
                            .with_file_path(ctx.file_path)
                            .with_language("ansible")
                            .with_prop("hosts", json!(hosts)),
                    );
                }
                add_edge_once(
                    &mut out.parsed,
                    &mut seen_edges,
                    &file_id,
                    &job_id,
                    RelationshipKind::Contains,
                );
                for rargs in ann_args(arena, *annotations, src, "ansible:role_ref") {
                    if let Some(&role) = rargs.first() {
                        out.parsed.add_unresolved(UnresolvedRef::new(
                            &job_id,
                            role,
                            RelationshipKind::DependsOn,
                        ));
                    }
                }
                for &mid in arena.children_of(*members) {
                    if let Some(mn) = arena.get(mid)
                        && let NodePayload::FunctionDeclaration {
                            name: tname,
                            annotations: manns,
                            ..
                        } = &mn.payload
                    {
                        let task_name = arena.slice_trimmed(*tname, src);
                        let fn_id = ids::function_id(ctx.file_path, task_name);
                        add_edge_once(
                            &mut out.parsed,
                            &mut seen_edges,
                            &job_id,
                            &fn_id,
                            RelationshipKind::Contains,
                        );
                        for dargs in ann_args(arena, *manns, src, "ansible:dep") {
                            if let Some(&dep) = dargs.first() {
                                out.parsed.add_unresolved(UnresolvedRef::new(
                                    &fn_id,
                                    dep,
                                    RelationshipKind::DependsOn,
                                ));
                            }
                        }
                    }
                }
                return false;
            }
            NodePayload::FunctionDeclaration {
                name, annotations, ..
            } if has_ann(arena, *annotations, src, "ansible:task") => {
                let task_name = arena.slice_trimmed(*name, src);
                let fn_id = ids::function_id(ctx.file_path, task_name);
                for dargs in ann_args(arena, *annotations, src, "ansible:dep") {
                    if let Some(&dep) = dargs.first() {
                        out.parsed.add_unresolved(UnresolvedRef::new(
                            &fn_id,
                            dep,
                            RelationshipKind::DependsOn,
                        ));
                    }
                }
            }
            _ => {}
        }
        true
    });
}

// ---------------------------------------------------------------------------
// 5. CI Pipeline (`ci_pipeline`)
// ---------------------------------------------------------------------------

pub fn apply_ci_pipeline_uast_semantics<'a>(
    arena: &UastArena,
    root: NodeId,
    ctx: &SemanticFileContext<'a>,
    out: &mut UastExtractOutput<'a>,
) {
    let mut seen_nodes: FxHashSet<String> = out.parsed.nodes.iter().map(|n| n.id.clone()).collect();
    let mut seen_edges: FxHashSet<(String, String, RelationshipKind)> = out
        .parsed
        .edges
        .iter()
        .map(|e| (e.from_id.clone(), e.to_id.clone(), e.kind))
        .collect();
    collect_ci_jobs_into_parsed(arena, root, ctx, out, &mut seen_nodes, &mut seen_edges);
}

fn collect_ci_jobs_into_parsed<'a>(
    arena: &UastArena,
    root: NodeId,
    ctx: &SemanticFileContext<'a>,
    out: &mut UastExtractOutput<'a>,
    seen_nodes: &mut FxHashSet<String>,
    seen_edges: &mut FxHashSet<(String, String, RelationshipKind)>,
) {
    let src = ctx.source;
    let file_id = ctx.file_id();
    let mut job_ids: FxHashMap<String, String> = FxHashMap::default();
    let mut pending_needs: Vec<(String, String)> = Vec::new();

    arena.walk_preorder_pruning(root, |id| {
        let Some(node) = arena.get(id) else {
            return false;
        };
        if let NodePayload::FunctionDeclaration {
            name, annotations, ..
        } = &node.payload
            && let Some(jargs) = ann_args(arena, *annotations, src, "ci:job").first()
        {
            let job_name = arena.slice_trimmed(*name, src);
            if job_name.is_empty() {
                return true;
            }
            let ci_kind = jargs.first().copied().unwrap_or("github_actions_job");
            let provider = match ci_kind {
                "gitlab_ci_job" => "gitlab_ci",
                "azure_pipelines_job" => "azure_pipelines",
                "circleci_job" => "circleci",
                "cloud_build_step" => "google_cloud_build",
                "jenkins_stage" => "jenkins",
                "bitbucket_step" => "bitbucket_pipelines",
                "github_action_step" => "github_actions",
                "argo_workflow_task" => "argo_workflows",
                _ => "github_actions",
            };
            let runs_on = jargs.get(1).copied().unwrap_or("");
            let jid = ids::symbol_id(ctx.file_path, NodeKind::Pipeline, job_name);
            if seen_nodes.insert(jid.clone()) {
                let mut n = ExtractedNode::new(&jid, NodeKind::Pipeline, job_name)
                    .with_file_path(ctx.file_path)
                    .with_language("ci_pipeline")
                    .with_prop("provider", provider)
                    .with_prop("ci_kind", ci_kind);
                if !runs_on.is_empty() {
                    n = n.with_prop("runs_on", runs_on);
                }
                out.parsed.add_node(n);
            }
            add_edge_once(
                &mut out.parsed,
                seen_edges,
                &file_id,
                &jid,
                RelationshipKind::Contains,
            );
            for uargs in ann_args(arena, *annotations, src, "ci:uses") {
                if let Some(&uses) = uargs.first() {
                    out.parsed.add_unresolved(UnresolvedRef::new(
                        &jid,
                        uses,
                        RelationshipKind::DependsOn,
                    ));
                }
            }
            for nargs in ann_args(arena, *annotations, src, "ci:needs") {
                if let Some(&need) = nargs.first() {
                    pending_needs.push((jid.clone(), need.to_owned()));
                }
            }
            job_ids.insert(job_name.to_owned(), jid);
        }
        true
    });

    for (from_id, need) in pending_needs {
        if let Some(to_id) = job_ids.get(&need) {
            add_edge_once(
                &mut out.parsed,
                seen_edges,
                &from_id,
                to_id,
                RelationshipKind::DependsOn,
            );
        }
    }
}

// ---------------------------------------------------------------------------
// 6. OpenAPI / AsyncAPI (`openapi`)
// ---------------------------------------------------------------------------

pub fn apply_openapi_uast_semantics<'a>(
    arena: &UastArena,
    root: NodeId,
    ctx: &SemanticFileContext<'a>,
    out: &mut UastExtractOutput<'a>,
) {
    let src = ctx.source;
    let file_id = ctx.file_id();
    let mut seen_nodes: FxHashSet<String> = out.parsed.nodes.iter().map(|n| n.id.clone()).collect();
    let mut seen_edges: FxHashSet<(String, String, RelationshipKind)> = out
        .parsed
        .edges
        .iter()
        .map(|e| (e.from_id.clone(), e.to_id.clone(), e.kind))
        .collect();

    arena.walk_preorder_pruning(root, |id| {
        let Some(node) = arena.get(id) else {
            return false;
        };
        match &node.payload {
            NodePayload::FunctionDeclaration { annotations, .. } => {
                if let Some(op_args) = ann_args(arena, *annotations, src, "openapi:op").first() {
                    let verb = op_args.first().copied().unwrap_or("GET");
                    let raw_path = op_args.get(1).copied().unwrap_or("/");
                    let op_id = op_args.get(2).copied().unwrap_or("");
                    let norm = normalize_http_route("", raw_path);
                    let ep_name = format!("{verb} {norm}");
                    let ep_id = format!(
                        "contract:{}:{verb}:{norm}",
                        ctx.project_name.unwrap_or("root")
                    );
                    if seen_nodes.insert(ep_id.clone()) {
                        let mut n = ExtractedNode::new(&ep_id, NodeKind::ContractDeclaration, &ep_name)
                            .with_path(ctx.file_path)
                            .with_file_path(ctx.file_path)
                            .with_language("openapi")
                            .with_prop("http_method", verb)
                            .with_prop("method", verb)
                            .with_prop("route", norm.as_str())
                            .with_prop("protocol", "REST")
                            .with_prop("spec_format", "openapi");
                        if !op_id.is_empty() {
                            n = n.with_prop("operation_id", op_id);
                        }
                        out.parsed.add_node(n);
                    }
                    add_edge_once(
                        &mut out.parsed,
                        &mut seen_edges,
                        &file_id,
                        &ep_id,
                        RelationshipKind::Declares,
                    );
                    for rargs in ann_args(arena, *annotations, src, "openapi:ref") {
                        if let Some(&sname) = rargs.first() {
                            out.parsed.add_unresolved(UnresolvedRef::new(
                                &ep_id,
                                sname,
                                RelationshipKind::UsesType,
                            ));
                        }
                    }
                } else if let Some(ch_args) =
                    ann_args(arena, *annotations, src, "openapi:channel").first()
                    && let Some(&ch_name) = ch_args.first()
                {
                    let tid = ids::topic_id("asyncapi", ch_name);
                    if seen_nodes.insert(tid.clone()) {
                        out.parsed.add_node(
                            ExtractedNode::new(&tid, NodeKind::Topic, ch_name)
                                .with_file_path(ctx.file_path)
                                .with_language("openapi")
                                .with_prop("spec_contract", true),
                        );
                    }
                    add_edge_once(
                        &mut out.parsed,
                        &mut seen_edges,
                        &file_id,
                        &tid,
                        RelationshipKind::Contains,
                    );
                }
            }
            NodePayload::TypeDeclaration {
                name, annotations, ..
            } if has_ann(arena, *annotations, src, "openapi:schema") => {
                let sname = arena.slice_trimmed(*name, src);
                let tid = ids::type_id(ctx.file_path, sname);
                for rargs in ann_args(arena, *annotations, src, "openapi:ref") {
                    if let Some(&target) = rargs.first() {
                        out.parsed.add_unresolved(UnresolvedRef::new(
                            &tid,
                            target,
                            RelationshipKind::UsesType,
                        ));
                    }
                }
            }
            _ => {}
        }
        true
    });
}

// ---------------------------------------------------------------------------
// 7. Nix (`nix`)
// ---------------------------------------------------------------------------

pub fn apply_nix_uast_semantics<'a>(
    arena: &UastArena,
    root: NodeId,
    ctx: &SemanticFileContext<'a>,
    out: &mut UastExtractOutput<'a>,
) {
    let src = ctx.source;
    let file_id = ctx.file_id();
    let mut seen_nodes: FxHashSet<String> = out.parsed.nodes.iter().map(|n| n.id.clone()).collect();
    let mut seen_edges: FxHashSet<(String, String, RelationshipKind)> = out
        .parsed
        .edges
        .iter()
        .map(|e| (e.from_id.clone(), e.to_id.clone(), e.kind))
        .collect();

    arena.walk_preorder_pruning(root, |id| {
        let Some(node) = arena.get(id) else {
            return false;
        };
        if let NodePayload::MemberDeclaration { annotations, .. } = &node.payload {
            let (sl, el) = node.span.line_range_1based();
            if let Some(fargs) = ann_args(arena, *annotations, src, "nix:flake_input").first()
                && let Some(&input_name) = fargs.first()
            {
                let url = fargs.get(1).copied().unwrap_or("");
                let pkg_id = ids::package_id("nix", input_name);
                if seen_nodes.insert(pkg_id.clone()) {
                    let mut pkg = ExtractedNode::new(&pkg_id, NodeKind::Package, input_name)
                        .with_path(ctx.file_path)
                        .with_file_path(ctx.file_path)
                        .with_language("nix")
                        .with_line_range(sl, el)
                        .with_prop("ecosystem", json!("nix"))
                        .with_prop("kind", json!("flake_input"));
                    if !url.is_empty() {
                        pkg = pkg.with_prop("url", json!(url));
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
            } else if let Some(oargs) = ann_args(arena, *annotations, src, "nix:output").first()
                && let Some(&full_attr) = oargs.first()
            {
                let display = oargs.get(1).copied().unwrap_or(full_attr);
                let mod_id = ids::symbol_id(ctx.file_path, NodeKind::Module, full_attr);
                if seen_nodes.insert(mod_id.clone()) {
                    out.parsed.add_node(
                        ExtractedNode::new(&mod_id, NodeKind::Module, display)
                            .with_path(ctx.file_path)
                            .with_file_path(ctx.file_path)
                            .with_language("nix")
                            .with_symbol(full_attr)
                            .with_line_range(sl, el)
                            .with_prop("kind", json!("nix_output")),
                    );
                }
                add_edge_once(
                    &mut out.parsed,
                    &mut seen_edges,
                    &file_id,
                    &mod_id,
                    RelationshipKind::Contains,
                );
            }
        }
        true
    });
}

// ---------------------------------------------------------------------------
// 8. OPA Rego (`rego`)
// ---------------------------------------------------------------------------

pub fn apply_rego_uast_semantics<'a>(
    arena: &UastArena,
    root: NodeId,
    ctx: &SemanticFileContext<'a>,
    out: &mut UastExtractOutput<'a>,
) {
    let src = ctx.source;
    let file_id = ctx.file_id();
    let mut seen_nodes: FxHashSet<String> = out.parsed.nodes.iter().map(|n| n.id.clone()).collect();
    let mut seen_edges: FxHashSet<(String, String, RelationshipKind)> = out
        .parsed
        .edges
        .iter()
        .map(|e| (e.from_id.clone(), e.to_id.clone(), e.kind))
        .collect();

    let pkg_name = out.file_namespace.clone();
    let pkg_id = pkg_name.as_deref().map(|pkg| {
        let pid = ids::symbol_id(ctx.file_path, NodeKind::Policy, pkg);
        if seen_nodes.insert(pid.clone()) {
            out.parsed.add_node(
                ExtractedNode::new(&pid, NodeKind::Policy, pkg)
                    .with_path(ctx.file_path)
                    .with_file_path(ctx.file_path)
                    .with_language("rego")
                    .with_symbol(pkg)
                    .with_prop("kind", json!("rego_package")),
            );
        }
        add_edge_once(
            &mut out.parsed,
            &mut seen_edges,
            &file_id,
            &pid,
            RelationshipKind::Contains,
        );
        pid
    });

    let owner = pkg_id.as_deref().unwrap_or(&file_id);

    arena.walk_preorder_pruning(root, |id| {
        let Some(node) = arena.get(id) else {
            return false;
        };
        if let NodePayload::FunctionDeclaration {
            name, annotations, ..
        } = &node.payload
            && let Some(rargs) = ann_args(arena, *annotations, src, "rego:rule").first()
        {
            let rname = arena.slice_trimmed(*name, src);
            if rname.is_empty() {
                return true;
            }
            let kind_label = rargs.first().copied().unwrap_or("rego_rule");
            let is_default = rargs.get(1).copied() == Some("true");
            let qualified = match pkg_name.as_deref() {
                Some(p) => format!("{p}.{rname}"),
                None => rname.to_owned(),
            };
            let (sl, el) = node.span.line_range_1based();
            let node_kind = match kind_label {
                "rego_test" => NodeKind::Test,
                "rego_function" => NodeKind::Function,
                _ => NodeKind::Policy,
            };
            let rule_id = ids::symbol_id(ctx.file_path, node_kind, &qualified);
            if seen_nodes.insert(rule_id.clone()) {
                out.parsed.add_node(
                    ExtractedNode::new(&rule_id, node_kind, rname)
                        .with_path(ctx.file_path)
                        .with_file_path(ctx.file_path)
                        .with_language("rego")
                        .with_symbol(&qualified)
                        .with_line_range(sl, el)
                        .with_prop("kind", json!(kind_label))
                        .with_prop("is_default", json!(is_default)),
                );
            }
            add_edge_once(
                &mut out.parsed,
                &mut seen_edges,
                owner,
                &rule_id,
                RelationshipKind::Contains,
            );
            for dargs in ann_args(arena, *annotations, src, "rego:data_ref") {
                if let Some(&target) = dargs.first() {
                    out.parsed.add_unresolved(UnresolvedRef::new(
                        &rule_id,
                        target,
                        RelationshipKind::References,
                    ));
                }
            }
        }
        true
    });
}

// ---------------------------------------------------------------------------
// 9. Starlark / Bazel (`starlark`)
// ---------------------------------------------------------------------------

pub fn apply_starlark_uast_semantics<'a>(
    arena: &UastArena,
    root: NodeId,
    ctx: &SemanticFileContext<'a>,
    out: &mut UastExtractOutput<'a>,
) {
    let src = ctx.source;
    let file_id = ctx.file_id();
    let mut seen_nodes: FxHashSet<String> = out.parsed.nodes.iter().map(|n| n.id.clone()).collect();
    let mut seen_edges: FxHashSet<(String, String, RelationshipKind)> = out
        .parsed
        .edges
        .iter()
        .map(|e| (e.from_id.clone(), e.to_id.clone(), e.kind))
        .collect();

    let mut target_ids: FxHashMap<String, String> = FxHashMap::default();
    let mut pending_deps: Vec<(String, String)> = Vec::new();

    arena.walk_preorder_pruning(root, |id| {
        let Some(node) = arena.get(id) else {
            return false;
        };
        if let NodePayload::TypeDeclaration {
            name, annotations, ..
        } = &node.payload
        {
            let tname = arena.slice_trimmed(*name, src);
            if tname.is_empty() {
                return true;
            }
            let (sl, el) = node.span.line_range_1based();

            if let Some(dargs) = ann_args(arena, *annotations, src, "bazel:dep").first() {
                let dep_name = dargs.first().copied().unwrap_or(tname);
                let version = dargs.get(1).copied().unwrap_or("");
                let pkg_id = ids::package_id("bazel", dep_name);
                if seen_nodes.insert(pkg_id.clone()) {
                    let mut pkg = ExtractedNode::new(&pkg_id, NodeKind::Package, dep_name)
                        .with_path(ctx.file_path)
                        .with_file_path(ctx.file_path)
                        .with_language("starlark")
                        .with_line_range(sl, el)
                        .with_prop("ecosystem", json!("bazel"));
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
            } else if let Some(targs) = ann_args(arena, *annotations, src, "bazel:target").first() {
                let rule = targs.first().copied().unwrap_or("rule");
                let kind = if rule.ends_with("_test") {
                    NodeKind::TestSuite
                } else {
                    NodeKind::Module
                };
                let tid = ids::symbol_id(ctx.file_path, NodeKind::Module, tname);
                if seen_nodes.insert(tid.clone()) {
                    out.parsed.add_node(
                        ExtractedNode::new(&tid, kind, tname)
                            .with_path(ctx.file_path)
                            .with_file_path(ctx.file_path)
                            .with_language("starlark")
                            .with_symbol(tname)
                            .with_line_range(sl, el)
                            .with_prop("rule", json!(rule)),
                    );
                }
                add_edge_once(
                    &mut out.parsed,
                    &mut seen_edges,
                    &file_id,
                    &tid,
                    RelationshipKind::Contains,
                );
                target_ids.insert(tname.to_owned(), tid.clone());

                for dlist in ann_args(arena, *annotations, src, "bazel:deps") {
                    for dep in dlist {
                        pending_deps.push((tid.clone(), dep.to_owned()));
                    }
                }
                for slist in ann_args(arena, *annotations, src, "bazel:srcs") {
                    for src_file in slist {
                        out.parsed.add_unresolved(UnresolvedRef::new(
                            &tid,
                            src_file,
                            RelationshipKind::DependsOn,
                        ));
                    }
                }
            }
        }
        true
    });

    for (from_id, dep_label) in pending_deps {
        if let Some(local) = dep_label.strip_prefix(':')
            && let Some(target_id) = target_ids.get(local)
        {
            add_edge_once(
                &mut out.parsed,
                &mut seen_edges,
                &from_id,
                target_id,
                RelationshipKind::DependsOn,
            );
            continue;
        }
        out.parsed.add_unresolved(UnresolvedRef::new(
            &from_id,
            dep_label,
            RelationshipKind::DependsOn,
        ));
    }
}

pub(crate) fn collect_kv_map<'a>(
    arena: &'a UastArena,
    members: NodeRange,
    src: &'a str,
) -> FxHashMap<&'a str, &'a str> {
    let mut map = FxHashMap::default();
    for &mid in arena.children_of(members) {
        if let Some(mn) = arena.get(mid)
            && let NodePayload::KeyValueExpression {
                key,
                value: Some(vid),
            } = &mn.payload
            && let Some(vn) = arena.get(*vid)
            && let NodePayload::LiteralExpression { value, .. } = &vn.payload
        {
            let k = arena.slice_trimmed(*key, src);
            let v = arena.slice_trimmed(*value, src);
            if !k.is_empty() {
                map.insert(k, v);
            }
        }
    }
    map
}

// ---------------------------------------------------------------------------
// 9b. Reverse Proxy / Gateway (`reverse_proxy` — Nginx, HAProxy, Envoy, Traefik)
// ---------------------------------------------------------------------------

pub fn apply_reverse_proxy_uast_semantics<'a>(
    arena: &UastArena,
    root: NodeId,
    ctx: &SemanticFileContext<'a>,
    out: &mut UastExtractOutput<'a>,
) {
    let src = ctx.source;
    let file_id = ctx.file_id();
    let mut seen_nodes: FxHashSet<String> = out.parsed.nodes.iter().map(|n| n.id.clone()).collect();
    let mut seen_edges: FxHashSet<(String, String, RelationshipKind)> = out
        .parsed
        .edges
        .iter()
        .map(|e| (e.from_id.clone(), e.to_id.clone(), e.kind))
        .collect();

    // Pass 1: collect named upstream/backend/cluster definitions within this file.
    let mut upstreams: FxHashMap<String, (String, Vec<String>)> = FxHashMap::default();
    arena.walk_preorder_pruning(root, |id| {
        let Some(node) = arena.get(id) else {
            return false;
        };
        if let NodePayload::TypeDeclaration {
            name, annotations, ..
        } = &node.payload
            && has_ann(arena, *annotations, src, "proxy:upstream")
        {
            let uname = arena.slice_trimmed(*name, src);
            if !uname.is_empty() {
                let servers: Vec<String> = ann_args(arena, *annotations, src, "proxy:server")
                    .into_iter()
                    .filter_map(|args| args.first().copied())
                    .filter(|s| !s.is_empty())
                    .map(str::to_owned)
                    .collect();
                upstreams.insert(uname.to_ascii_lowercase(), (uname.to_owned(), servers));
            }
        }
        true
    });

    // Pass 2: emit Ingress nodes for proxy routes (or server/listener fallback) + upstream links.
    let mut route_seq = 0usize;
    arena.walk_preorder_pruning(root, |id| {
        let Some(node) = arena.get(id) else {
            return false;
        };
        let NodePayload::TypeDeclaration {
            name,
            annotations,
            members,
            ..
        } = &node.payload
        else {
            return true;
        };
        let Some(ing_args) = ann_args(arena, *annotations, src, "proxy:ingress").into_iter().next()
        else {
            return true;
        };
        let proxy_kind = ing_args.first().copied().unwrap_or("nginx");
        let ing_host = ing_args.get(1).copied().unwrap_or("");
        let ing_name = arena.slice_trimmed(*name, src);
        let (ing_line, _) = node.span.line_range_1based();

        let mut emitted_route = false;
        for &mid in arena.children_of(*members) {
            let Some(mnode) = arena.get(mid) else {
                continue;
            };
            let NodePayload::FunctionDeclaration {
                annotations: manns, ..
            } = &mnode.payload
            else {
                continue;
            };
            let Some(rargs) = ann_args(arena, *manns, src, "proxy:route").into_iter().next() else {
                continue;
            };
            emitted_route = true;
            route_seq += 1;

            let r_kind = rargs.first().copied().unwrap_or(proxy_kind);
            let raw_path = rargs.get(1).copied().unwrap_or("/");
            let target = rargs.get(2).copied().unwrap_or("");
            let proto_raw = rargs.get(3).copied().unwrap_or("http");
            let route_host = ann_args(arena, *manns, src, "proxy:host")
                .into_iter()
                .next()
                .and_then(|v| v.first().copied())
                .filter(|h| !h.is_empty())
                .unwrap_or(ing_host);
            let (r_line, _) = mnode.span.line_range_1based();

            let norm_route = if raw_path.starts_with('/') {
                normalize_http_route("", raw_path)
            } else if raw_path.is_empty() {
                "/".to_owned()
            } else {
                raw_path.to_owned()
            };
            let (protocol, verb) = match proto_raw {
                "grpc" => ("GRPC", "GRPC"),
                "ws" => ("WEBSOCKET", "WS"),
                _ => ("REST", "ANY"),
            };
            let display_name = if !route_host.is_empty() && route_host != "_" && route_host != "*" {
                format!("{route_host}{norm_route}")
            } else {
                norm_route.clone()
            };
            let ing_id = ids::symbol_id(
                ctx.file_path,
                NodeKind::Ingress,
                &format!("{r_kind}:{route_seq}:{display_name}"),
            );
            if seen_nodes.insert(ing_id.clone()) {
                let mut n = ExtractedNode::new(&ing_id, NodeKind::Ingress, &display_name)
                    .with_file_path(ctx.file_path)
                    .with_language("reverse_proxy")
                    .with_prop("framework", r_kind)
                    .with_prop("protocol", protocol)
                    .with_prop("http_method", verb)
                    .with_prop("route", norm_route.as_str())
                    .with_prop("start_line", r_line);
                if !target.is_empty() {
                    n = n.with_prop("summary", format!("-> {target}"));
                }
                out.parsed.add_node(n);
            }
            add_edge_once(
                &mut out.parsed,
                &mut seen_edges,
                &file_id,
                &ing_id,
                RelationshipKind::Contains,
            );
            emit_proxy_target_links(
                target,
                proto_raw,
                protocol,
                r_line,
                &ing_id,
                ctx.file_path,
                &upstreams,
                &mut out.parsed,
                &mut seen_nodes,
                &mut seen_edges,
            );
        }

        if !emitted_route {
            route_seq += 1;
            let display = if !ing_host.is_empty() && ing_host != "_" && ing_host != "*" {
                ing_host
            } else if !ing_name.is_empty() {
                ing_name
            } else {
                proxy_kind
            };
            let ing_id = ids::symbol_id(
                ctx.file_path,
                NodeKind::Ingress,
                &format!("{proxy_kind}:{route_seq}:{display}"),
            );
            if seen_nodes.insert(ing_id.clone()) {
                out.parsed.add_node(
                    ExtractedNode::new(&ing_id, NodeKind::Ingress, display)
                        .with_file_path(ctx.file_path)
                        .with_language("reverse_proxy")
                        .with_prop("framework", proxy_kind)
                        .with_prop("protocol", "REST")
                        .with_prop("http_method", "ANY")
                        .with_prop("route", "/")
                        .with_prop("start_line", ing_line),
                );
            }
            add_edge_once(
                &mut out.parsed,
                &mut seen_edges,
                &file_id,
                &ing_id,
                RelationshipKind::Contains,
            );
            for sargs in ann_args(arena, *annotations, src, "proxy:server") {
                if let Some(&srv) = sargs.first() {
                    emit_proxy_target_links(
                        srv,
                        "http",
                        "REST",
                        ing_line,
                        &ing_id,
                        ctx.file_path,
                        &upstreams,
                        &mut out.parsed,
                        &mut seen_nodes,
                        &mut seen_edges,
                    );
                }
            }
        }
        false
    });
}

#[allow(clippy::too_many_arguments)]
fn emit_proxy_target_links(
    raw_target: &str,
    proto_raw: &str,
    protocol: &str,
    line: u32,
    ing_id: &str,
    file_path: &str,
    upstreams: &FxHashMap<String, (String, Vec<String>)>,
    pf: &mut crate::ParsedFile,
    seen_nodes: &mut FxHashSet<String>,
    seen_edges: &mut FxHashSet<(String, String, RelationshipKind)>,
) {
    let trimmed = raw_target.trim();
    if trimmed.is_empty() || trimmed.starts_with('$') {
        return;
    }
    let (scheme, host_only) = split_proxy_target(trimmed, proto_raw);
    if host_only.is_empty() || host_only.starts_with('$') {
        return;
    }

    let lookup_key = host_only.to_ascii_lowercase();
    if let Some((canonical_upstream, servers)) = upstreams.get(&lookup_key) {
        pf.add_unresolved(
            UnresolvedRef::new(ing_id, canonical_upstream.as_str(), RelationshipKind::Exposes)
                .with_line(line),
        );
        for srv in servers {
            let (_, s_host) = split_proxy_target(srv, scheme);
            if s_host.is_empty() || s_host.starts_with('$') {
                continue;
            }
            pf.add_unresolved(
                UnresolvedRef::new(ing_id, s_host, RelationshipKind::Exposes).with_line(line),
            );
        }
    } else {
        add_proxy_external_service(
            ing_id, file_path, trimmed, scheme, host_only, protocol, line, pf, seen_nodes,
            seen_edges,
        );
    }
}

#[allow(clippy::too_many_arguments)]
fn add_proxy_external_service(
    ing_id: &str,
    file_path: &str,
    raw_target: &str,
    scheme: &str,
    host_only: &str,
    protocol: &str,
    line: u32,
    pf: &mut crate::ParsedFile,
    seen_nodes: &mut FxHashSet<String>,
    seen_edges: &mut FxHashSet<(String, String, RelationshipKind)>,
) {
    let bare = host_only.trim_matches(|c| matches!(c, '[' | ']'));
    if !host_only.contains('.')
        || bare.parse::<std::net::IpAddr>().is_ok()
        || crate::lexicon::is_non_service_domain(host_only)
        || crate::lexicon::is_meta_url_host(host_only)
        || crate::lexicon::is_private_or_local_dev_host(host_only)
        || crate::lexicon::is_loopback_host(host_only)
        || crate::lexicon::is_generic_host_token(host_only)
    {
        pf.add_unresolved(
            UnresolvedRef::new(ing_id, host_only, RelationshipKind::Exposes).with_line(line),
        );
        return;
    }
    let ext_id = ids::external_service_id(scheme, host_only);
    if seen_nodes.insert(ext_id.clone()) {
        pf.add_node(
            ExtractedNode::new(&ext_id, NodeKind::ExternalService, host_only)
                .with_file_path(file_path)
                .with_language("reverse_proxy")
                .with_prop("protocol", protocol)
                .with_prop("target", raw_target)
                .with_prop("service_name", host_only)
                .with_prop("start_line", line),
        );
    }
    add_edge_once(pf, seen_edges, ing_id, &ext_id, RelationshipKind::ServiceCall);
    pf.add_unresolved(
        UnresolvedRef::new(ing_id, host_only, RelationshipKind::Exposes).with_line(line),
    );
}

fn split_proxy_target<'a>(raw: &'a str, default_scheme: &'a str) -> (&'a str, &'a str) {
    let (scheme, rest) = if let Some((s, r)) = raw.split_once("://") {
        (s, r)
    } else {
        (default_scheme, raw)
    };
    let authority = rest.split('/').next().unwrap_or(rest);
    let host_port = authority.rsplit('@').next().unwrap_or(authority);
    let host = if host_port.starts_with('[') {
        host_port
            .find(']')
            .map(|end| &host_port[..=end])
            .unwrap_or(host_port)
    } else {
        host_port.split(':').next().unwrap_or(host_port)
    };
    (scheme, host.trim())
}

// ---------------------------------------------------------------------------
// 9c. Pulumi YAML (`pulumi`) & Serverless Framework (`serverless`)
// ---------------------------------------------------------------------------

pub fn apply_pulumi_uast_semantics<'a>(
    arena: &UastArena,
    root: NodeId,
    ctx: &SemanticFileContext<'a>,
    out: &mut UastExtractOutput<'a>,
) {
    let src = ctx.source;
    let file_id = ctx.file_id();
    let mut seen_nodes: FxHashSet<String> = out.parsed.nodes.iter().map(|n| n.id.clone()).collect();
    let mut seen_edges: FxHashSet<(String, String, RelationshipKind)> = out
        .parsed
        .edges
        .iter()
        .map(|e| (e.from_id.clone(), e.to_id.clone(), e.kind))
        .collect();

    arena.walk_preorder_pruning(root, |id| {
        let Some(node) = arena.get(id) else {
            return false;
        };
        if let NodePayload::TypeDeclaration {
            name,
            annotations,
            members,
            ..
        } = &node.payload
            && let Some(args) = ann_args(arena, *annotations, src, "pulumi:resource").first()
        {
            let logical_id = arena.slice_trimmed(*name, src);
            let provider = args.first().copied().unwrap_or("pulumi");
            let res_type = args.get(1).copied().unwrap_or("");
            if logical_id.is_empty() || res_type.is_empty() {
                return true;
            }
            let props = collect_kv_map(arena, *members, src);
            let cr_id = ids::symbol_id(ctx.file_path, NodeKind::CloudResource, logical_id);
            if seen_nodes.insert(cr_id.clone()) {
                out.parsed.add_node(
                    ExtractedNode::new(&cr_id, NodeKind::CloudResource, logical_id)
                        .with_path(ctx.file_path)
                        .with_file_path(ctx.file_path)
                        .with_language("pulumi")
                        .with_prop("provider", json!(provider))
                        .with_prop("resource_type", json!(res_type)),
                );
            }
            add_edge_once(
                &mut out.parsed,
                &mut seen_edges,
                &file_id,
                &cr_id,
                RelationshipKind::Contains,
            );

            let rt_low = res_type.to_ascii_lowercase();
            let res_name = props
                .get("name")
                .or_else(|| props.get("bucket"))
                .or_else(|| props.get("tableName"))
                .copied()
                .unwrap_or(logical_id);

            if rt_low.contains("dynamodb") && rt_low.contains("table") {
                let tid = ids::table_id(res_name);
                if seen_nodes.insert(tid.clone()) {
                    out.parsed.add_node(
                        ExtractedNode::new(&tid, NodeKind::Table, res_name)
                            .with_path(ctx.file_path)
                            .with_file_path(ctx.file_path)
                            .with_language("pulumi"),
                    );
                }
                add_edge_once(
                    &mut out.parsed,
                    &mut seen_edges,
                    &cr_id,
                    &tid,
                    RelationshipKind::Contains,
                );
            } else if rt_low.contains("sqs")
                || rt_low.contains("sns")
                || rt_low.contains("pubsub")
                || rt_low.contains("servicebus")
                || rt_low.contains("eventhub")
            {
                let tid = ids::topic_id(provider, res_name);
                if seen_nodes.insert(tid.clone()) {
                    out.parsed.add_node(
                        ExtractedNode::new(&tid, NodeKind::Topic, res_name)
                            .with_path(ctx.file_path)
                            .with_file_path(ctx.file_path)
                            .with_language("pulumi"),
                    );
                }
                add_edge_once(
                    &mut out.parsed,
                    &mut seen_edges,
                    &cr_id,
                    &tid,
                    RelationshipKind::Contains,
                );
            } else if rt_low.contains("rds")
                || rt_low.contains("sql/database")
                || rt_low.contains("alloydb")
                || rt_low.contains("spanner")
                || rt_low.contains("cosmosdb")
            {
                let db_id = ids::database_id(provider, res_name);
                if seen_nodes.insert(db_id.clone()) {
                    out.parsed.add_node(
                        ExtractedNode::new(&db_id, NodeKind::Database, res_name)
                            .with_path(ctx.file_path)
                            .with_file_path(ctx.file_path)
                            .with_language("pulumi"),
                    );
                }
                add_edge_once(
                    &mut out.parsed,
                    &mut seen_edges,
                    &cr_id,
                    &db_id,
                    RelationshipKind::Contains,
                );
            }
        }
        true
    });
}

pub fn apply_serverless_uast_semantics<'a>(
    arena: &UastArena,
    root: NodeId,
    ctx: &SemanticFileContext<'a>,
    out: &mut UastExtractOutput<'a>,
) {
    if ctx.is_test_project
        || crate::is_generic_test_dir(ctx.file_path)
        || crate::is_docs_or_example_dir(ctx.file_path)
    {
        return;
    }
    // Reuse CloudFormation hook for any embedded `resources.Resources` (`cfn:resource`).
    apply_cloudformation_uast_semantics(arena, root, ctx, out);

    let src = ctx.source;
    let file_id = ctx.file_id();
    let project_name = ctx.project_name.unwrap_or(ctx.file_path);
    let mut seen_nodes: FxHashSet<String> = out.parsed.nodes.iter().map(|n| n.id.clone()).collect();
    let mut seen_edges: FxHashSet<(String, String, RelationshipKind)> = out
        .parsed
        .edges
        .iter()
        .map(|e| (e.from_id.clone(), e.to_id.clone(), e.kind))
        .collect();

    arena.walk_preorder_pruning(root, |id| {
        let Some(node) = arena.get(id) else {
            return false;
        };
        if let NodePayload::TypeDeclaration {
            name, annotations, ..
        } = &node.payload
            && let Some(fargs) = ann_args(arena, *annotations, src, "sls:function").first()
        {
            let fn_name = arena.slice_trimmed(*name, src);
            if fn_name.is_empty() {
                return true;
            }
            let provider = fargs.first().copied().unwrap_or("aws");
            let handler = fargs.get(1).copied().unwrap_or("");
            let cr_id = ids::symbol_id(ctx.file_path, NodeKind::CloudResource, fn_name);
            if seen_nodes.insert(cr_id.clone()) {
                let mut n = ExtractedNode::new(&cr_id, NodeKind::CloudResource, fn_name)
                    .with_path(ctx.file_path)
                    .with_file_path(ctx.file_path)
                    .with_language("serverless")
                    .with_prop("provider", json!(provider))
                    .with_prop("resource_type", json!("serverless_function"));
                if !handler.is_empty() {
                    n = n.with_prop("binding", json!(handler));
                }
                out.parsed.add_node(n);
            }
            add_edge_once(
                &mut out.parsed,
                &mut seen_edges,
                &file_id,
                &cr_id,
                RelationshipKind::Contains,
            );

            let handler_sym = handler
                .rsplit(['.', ':', '/'])
                .next()
                .filter(|s| !s.is_empty());

            for hargs in ann_args(arena, *annotations, src, "sls:http") {
                let verb = hargs.first().copied().unwrap_or("ANY");
                let raw_path = hargs.get(1).copied().unwrap_or("");
                if raw_path.is_empty() {
                    continue;
                }
                let norm = normalize_http_route("", raw_path);
                let ep_id = ids::endpoint_id(project_name, verb, &norm);
                if seen_nodes.insert(ep_id.clone()) {
                    out.parsed.add_node(
                        ExtractedNode::new(&ep_id, NodeKind::Endpoint, format!("{verb} {norm}"))
                            .with_path(ctx.file_path)
                            .with_file_path(ctx.file_path)
                            .with_language("serverless")
                            .with_prop("http_method", json!(verb))
                            .with_prop("route", json!(norm)),
                    );
                }
                add_edge_once(
                    &mut out.parsed,
                    &mut seen_edges,
                    &cr_id,
                    &ep_id,
                    RelationshipKind::Exposes,
                );
                if let Some(sym) = handler_sym {
                    out.parsed.add_unresolved(UnresolvedRef::new(
                        &ep_id,
                        sym,
                        RelationshipKind::Triggers,
                    ));
                }
            }

            for targs in ann_args(arena, *annotations, src, "sls:topic") {
                let broker = targs.first().copied().unwrap_or(provider);
                let topic_name = targs.get(1).copied().unwrap_or("");
                if topic_name.is_empty() {
                    continue;
                }
                let tid = ids::topic_id(broker, topic_name);
                if seen_nodes.insert(tid.clone()) {
                    out.parsed.add_node(
                        ExtractedNode::new(&tid, NodeKind::Topic, topic_name)
                            .with_path(ctx.file_path)
                            .with_file_path(ctx.file_path)
                            .with_language("serverless")
                            .with_prop("broker", json!(broker)),
                    );
                }
                add_edge_once(
                    &mut out.parsed,
                    &mut seen_edges,
                    &cr_id,
                    &tid,
                    RelationshipKind::SubscribesTo,
                );
            }

            for sargs in ann_args(arena, *annotations, src, "sls:schedule") {
                let schedule = sargs.first().copied().unwrap_or("schedule");
                let jid = ids::symbol_id(ctx.file_path, NodeKind::Job, fn_name);
                if seen_nodes.insert(jid.clone()) {
                    out.parsed.add_node(
                        ExtractedNode::new(&jid, NodeKind::Job, fn_name)
                            .with_path(ctx.file_path)
                            .with_file_path(ctx.file_path)
                            .with_language("serverless")
                            .with_prop("schedule", json!(schedule)),
                    );
                }
                add_edge_once(
                    &mut out.parsed,
                    &mut seen_edges,
                    &file_id,
                    &jid,
                    RelationshipKind::Contains,
                );
            }
        }
        true
    });
}

// ---------------------------------------------------------------------------
// 10. Content-detected Infra / Contract YAML & JSON (`apply_infra_config_uast`)
// ---------------------------------------------------------------------------

/// Inspects parsed YAML/JSON `UastArena` trees (from `YamlParser` / `JsonParser`) for
/// arbitrary-named infrastructure & contract documents whose filenames do not match a
/// path-specialized parser:
/// - AWS CloudFormation / SAM templates (`AWSTemplateFormatVersion` or `AWS::Serverless`)
/// - OpenAPI / Swagger / AsyncAPI specs (`openapi` / `swagger` / `asyncapi`)
/// - Kubernetes manifests (`apiVersion` + `kind` + `metadata`)
/// - Ansible playbooks (top-level sequence of plays with `hosts`)
///
/// Purely walks `&UastArena` — zero `tree-sitter` and zero disk I/O.
pub fn apply_infra_config_uast(
    arena: &UastArena,
    root: NodeId,
    src: &str,
    file_path: &str,
    pf: &mut crate::ParsedFile,
) {
    let Some(root_node) = arena.get(root) else {
        return;
    };
    let doc_children = match &root_node.payload {
        NodePayload::Document { children } => arena.children_of(*children),
        _ => return,
    };

    let file_id = ids::file_id(file_path);
    let mut seen_nodes: FxHashSet<String> = pf.nodes.iter().map(|n| n.id.clone()).collect();
    let mut seen_edges: FxHashSet<(String, String, RelationshipKind)> = pf
        .edges
        .iter()
        .map(|e| (e.from_id.clone(), e.to_id.clone(), e.kind))
        .collect();

    for &doc_id in doc_children {
        let Some(doc_node) = arena.get(doc_id) else {
            continue;
        };
        match &doc_node.payload {
            NodePayload::CollectionExpression {
                kind: ce_uast::CollectionSyntaxKind::Object,
                elements,
            } => {
                let top = uast_object_entries(arena, *elements, src);
                let is_cfn = top.contains_key("AWSTemplateFormatVersion")
                    || top
                        .get("Transform")
                        .and_then(|&v| uast_literal_str(arena, v, src))
                        .is_some_and(|t| t.contains("AWS::Serverless"));
                if is_cfn
                    && let Some(&res_node_id) = top.get("Resources")
                {
                    extract_cfn_from_uast_object(
                        arena,
                        res_node_id,
                        src,
                        file_path,
                        &file_id,
                        pf,
                        &mut seen_nodes,
                        &mut seen_edges,
                    );
                    continue;
                }

                if let Some(&schema_id) = top.get("$schema")
                    && let Some(schema_url) = uast_literal_str(arena, schema_id, src)
                    && schema_url.to_ascii_lowercase().contains("deploymenttemplate.json")
                    && let Some(&res_arr_id) = top.get("resources")
                {
                    extract_azure_arm_from_uast_array(
                        arena,
                        res_arr_id,
                        src,
                        file_path,
                        &file_id,
                        pf,
                        &mut seen_nodes,
                        &mut seen_edges,
                    );
                    continue;
                }

                if top.contains_key("openapi")
                    || top.contains_key("swagger")
                    || top.contains_key("asyncapi")
                {
                    extract_openapi_from_uast_object(
                        arena,
                        &top,
                        src,
                        file_path,
                        &file_id,
                        pf,
                        &mut seen_nodes,
                        &mut seen_edges,
                    );
                    continue;
                }

                if top.contains_key("apiVersion")
                    && let Some(&kind_id) = top.get("kind")
                    && let Some(k8s_kind) = uast_literal_str(arena, kind_id, src)
                    && let Some(&meta_id) = top.get("metadata")
                {
                    extract_k8s_from_uast_object(
                        arena,
                        k8s_kind,
                        meta_id,
                        src,
                        file_path,
                        &file_id,
                        pf,
                        &mut seen_nodes,
                        &mut seen_edges,
                    );
                }
            }
            NodePayload::CollectionExpression {
                kind: ce_uast::CollectionSyntaxKind::Array,
                elements,
            } => {
                extract_ansible_from_uast_array(
                    arena,
                    *elements,
                    src,
                    file_path,
                    &file_id,
                    pf,
                    &mut seen_nodes,
                    &mut seen_edges,
                );
            }
            _ => {}
        }
    }
}

fn uast_object_entries<'a>(
    arena: &'a UastArena,
    elements: NodeRange,
    src: &'a str,
) -> FxHashMap<&'a str, NodeId> {
    let mut out = FxHashMap::default();
    for &eid in arena.children_of(elements) {
        if let Some(en) = arena.get(eid)
            && let NodePayload::KeyValueExpression {
                key,
                value: Some(vid),
            } = &en.payload
        {
            let k = arena.slice_trimmed(*key, src);
            if !k.is_empty() {
                out.insert(k, *vid);
            }
        }
    }
    out
}

fn uast_object_entries_of<'a>(
    arena: &'a UastArena,
    node_id: NodeId,
    src: &'a str,
) -> Option<FxHashMap<&'a str, NodeId>> {
    let node = arena.get(node_id)?;
    if let NodePayload::CollectionExpression {
        kind: ce_uast::CollectionSyntaxKind::Object,
        elements,
    } = &node.payload
    {
        Some(uast_object_entries(arena, *elements, src))
    } else {
        None
    }
}

fn uast_literal_str<'a>(arena: &'a UastArena, node_id: NodeId, src: &'a str) -> Option<&'a str> {
    let node = arena.get(node_id)?;
    if let NodePayload::LiteralExpression { value, .. } = &node.payload {
        let s = arena.slice_trimmed(*value, src);
        (!s.is_empty()).then_some(s)
    } else {
        None
    }
}

#[allow(clippy::too_many_arguments)]
fn extract_cfn_from_uast_object(
    arena: &UastArena,
    resources_id: NodeId,
    src: &str,
    file_path: &str,
    file_id: &str,
    pf: &mut crate::ParsedFile,
    seen_nodes: &mut FxHashSet<String>,
    seen_edges: &mut FxHashSet<(String, String, RelationshipKind)>,
) {
    let Some(res_map) = uast_object_entries_of(arena, resources_id, src) else {
        return;
    };
    for (logical_id, res_val_id) in res_map {
        let Some(res_fields) = uast_object_entries_of(arena, res_val_id, src) else {
            continue;
        };
        let Some(res_type) = res_fields
            .get("Type")
            .and_then(|&tid| uast_literal_str(arena, tid, src))
        else {
            continue;
        };
        if !res_type.contains("::") {
            continue;
        }
        let classif = super::terraform::catalog::classify_aws_cfn_resource(res_type);
        let cr_id = ids::symbol_id(file_path, NodeKind::CloudResource, logical_id);
        if seen_nodes.insert(cr_id.clone()) {
            pf.add_node(
                ExtractedNode::new(&cr_id, NodeKind::CloudResource, logical_id)
                    .with_path(file_path)
                    .with_file_path(file_path)
                    .with_language("cloudformation")
                    .with_prop("provider", json!("aws"))
                    .with_prop("resource_role", json!(classif.resource_role))
                    .with_prop("resource_type", json!(res_type)),
            );
        }
        add_edge_once(pf, seen_edges, file_id, &cr_id, RelationshipKind::Contains);

        let props_map = res_fields
            .get("Properties")
            .and_then(|&pid| uast_object_entries_of(arena, pid, src));
        let prop = |k: &str| -> Option<&str> {
            props_map
                .as_ref()
                .and_then(|m| m.get(k))
                .and_then(|&vid| uast_literal_str(arena, vid, src))
        };

        emit_cfn_classified_child(
            pf,
            seen_nodes,
            seen_edges,
            file_path,
            &cr_id,
            logical_id,
            res_type,
            &classif,
            prop,
        );

        if res_type == "AWS::Serverless::Function"
            && let Some(ev_map) = props_map
                .as_ref()
                .and_then(|m| m.get("Events"))
                .and_then(|&eid| uast_object_entries_of(arena, eid, src))
        {
            for (_, ev_val_id) in ev_map {
                let Some(ev_fields) = uast_object_entries_of(arena, ev_val_id, src) else {
                    continue;
                };
                let ev_type = ev_fields
                    .get("Type")
                    .and_then(|&tid| uast_literal_str(arena, tid, src))
                    .unwrap_or("");
                if !matches!(ev_type, "Api" | "HttpApi") {
                    continue;
                }
                let Some(ev_props) = ev_fields
                    .get("Properties")
                    .and_then(|&pid| uast_object_entries_of(arena, pid, src))
                else {
                    continue;
                };
                let Some(path) = ev_props
                    .get("Path")
                    .and_then(|&pid| uast_literal_str(arena, pid, src))
                else {
                    continue;
                };
                let verb = ev_props
                    .get("Method")
                    .and_then(|&mid| uast_literal_str(arena, mid, src))
                    .unwrap_or("ANY")
                    .to_ascii_uppercase();
                let norm = normalize_http_route("", path);
                let ep_id = ids::endpoint_id(file_path, &verb, &norm);
                if seen_nodes.insert(ep_id.clone()) {
                    pf.add_node(
                        ExtractedNode::new(&ep_id, NodeKind::Endpoint, format!("{verb} {norm}"))
                            .with_path(file_path)
                            .with_file_path(file_path)
                            .with_language("cloudformation")
                            .with_prop("http_method", json!(verb))
                            .with_prop("route", json!(norm)),
                    );
                }
                add_edge_once(pf, seen_edges, &cr_id, &ep_id, RelationshipKind::Exposes);
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn emit_cfn_classified_child<'a, F>(
    pf: &mut crate::ParsedFile,
    seen_nodes: &mut FxHashSet<String>,
    seen_edges: &mut FxHashSet<(String, String, RelationshipKind)>,
    file_path: &str,
    cr_id: &str,
    logical_id: &'a str,
    res_type: &str,
    classif: &super::terraform::catalog::InfraClassification,
    prop: F,
) where
    F: Fn(&str) -> Option<&'a str>,
{
    use super::terraform::catalog::InfraCategory;
    match classif.category {
        InfraCategory::Table => {
            let tbl_name = prop("TableName").or_else(|| prop("Name")).unwrap_or(logical_id);
            let tbl_id = ids::table_id(tbl_name);
            if seen_nodes.insert(tbl_id.clone()) {
                let mut n = ExtractedNode::new(&tbl_id, NodeKind::Table, tbl_name)
                    .with_path(file_path)
                    .with_file_path(file_path)
                    .with_language("cloudformation")
                    .with_prop("provider", json!("aws"));
                if let Some(eng) = classif.db_system {
                    n = n.with_prop("engine", json!(eng));
                }
                pf.add_node(n);
            }
            add_edge_once(pf, seen_edges, cr_id, &tbl_id, RelationshipKind::Contains);
        }
        InfraCategory::DataSet => {
            let ds_name = prop("Name").unwrap_or(logical_id);
            let ds_id = ids::symbol_id(file_path, NodeKind::DataSet, ds_name);
            if seen_nodes.insert(ds_id.clone()) {
                pf.add_node(
                    ExtractedNode::new(&ds_id, NodeKind::DataSet, ds_name)
                        .with_path(file_path)
                        .with_file_path(file_path)
                        .with_language("cloudformation")
                        .with_prop("provider", json!("aws"))
                        .with_prop("resource_type", json!(res_type)),
                );
            }
            add_edge_once(pf, seen_edges, cr_id, &ds_id, RelationshipKind::Contains);
        }
        InfraCategory::Database => {
            let db_name = prop("DBName")
                .or_else(|| prop("DBClusterIdentifier"))
                .or_else(|| prop("ClusterName"))
                .or_else(|| prop("DomainName"))
                .or_else(|| prop("DatabaseName"))
                .unwrap_or(logical_id);
            let is_elasticache = res_type.starts_with("AWS::ElastiCache::");
            if is_elasticache {
                let cache_engine = match classif.db_system {
                    Some("memcached") => ce_ontology::CacheEngineKind::Memcached,
                    _ => ce_ontology::CacheEngineKind::Redis,
                };
                let cache_id = format!("cache:{}", db_name.to_ascii_lowercase());
                if seen_nodes.insert(cache_id.clone()) {
                    pf.add_node(
                        ExtractedNode::new(&cache_id, NodeKind::Cache, db_name)
                            .with_path(file_path)
                            .with_file_path(file_path)
                            .with_language("cloudformation")
                            .with_prop("provider", json!("aws"))
                            .with_prop("engine", json!(cache_engine.as_str()))
                            .with_prop("resource_type", json!(res_type)),
                    );
                }
                add_edge_once(pf, seen_edges, cr_id, &cache_id, RelationshipKind::Contains);
            } else {
                let db_id = ids::database_id(classif.db_system.unwrap_or("rds"), db_name);
                if seen_nodes.insert(db_id.clone()) {
                    let mut n = ExtractedNode::new(&db_id, NodeKind::Database, db_name)
                        .with_path(file_path)
                        .with_file_path(file_path)
                        .with_language("cloudformation")
                        .with_prop("provider", json!("aws"))
                        .with_prop("resource_type", json!(res_type));
                    if let Some(eng) = classif.db_system {
                        n = n.with_prop("engine", json!(eng));
                    }
                    pf.add_node(n);
                }
                add_edge_once(pf, seen_edges, cr_id, &db_id, RelationshipKind::Contains);
            }
        }
        InfraCategory::Topic => {
            let topic_name = prop("QueueName")
                .or_else(|| prop("TopicName"))
                .or_else(|| prop("ClusterName"))
                .or_else(|| prop("BrokerName"))
                .or_else(|| prop("Name"))
                .unwrap_or(logical_id);
            let topic_id = ids::topic_id(classif.broker_engine.unwrap_or("aws"), topic_name);
            if seen_nodes.insert(topic_id.clone()) {
                pf.add_node(
                    ExtractedNode::new(&topic_id, NodeKind::Topic, topic_name)
                        .with_path(file_path)
                        .with_file_path(file_path)
                        .with_language("cloudformation")
                        .with_prop("provider", json!("aws"))
                        .with_prop("resource_type", json!(res_type)),
                );
            }
            add_edge_once(pf, seen_edges, cr_id, &topic_id, RelationshipKind::Contains);
        }
        InfraCategory::Endpoint => {
            let ep_name = prop("Name").unwrap_or(logical_id);
            let ep_id = ids::symbol_id(file_path, NodeKind::Endpoint, ep_name);
            if seen_nodes.insert(ep_id.clone()) {
                pf.add_node(
                    ExtractedNode::new(&ep_id, NodeKind::Endpoint, ep_name)
                        .with_path(file_path)
                        .with_file_path(file_path)
                        .with_language("cloudformation")
                        .with_prop("provider", json!("aws"))
                        .with_prop("resource_type", json!(res_type)),
                );
            }
            add_edge_once(pf, seen_edges, cr_id, &ep_id, RelationshipKind::Exposes);
        }
        InfraCategory::Job => {
            let job_name = prop("StateMachineName")
                .or_else(|| prop("Name"))
                .unwrap_or(logical_id);
            let job_id = ids::symbol_id(file_path, NodeKind::Job, job_name);
            if seen_nodes.insert(job_id.clone()) {
                pf.add_node(
                    ExtractedNode::new(&job_id, NodeKind::Job, job_name)
                        .with_path(file_path)
                        .with_file_path(file_path)
                        .with_language("cloudformation")
                        .with_prop("provider", json!("aws"))
                        .with_prop("resource_type", json!(res_type)),
                );
            }
            add_edge_once(pf, seen_edges, cr_id, &job_id, RelationshipKind::Contains);
        }
        InfraCategory::Policy => {
            let pol_name = prop("PolicyName")
                .or_else(|| prop("Name"))
                .or_else(|| prop("UserPoolName"))
                .unwrap_or(logical_id);
            let pol_id = ids::symbol_id(file_path, NodeKind::Policy, pol_name);
            if seen_nodes.insert(pol_id.clone()) {
                pf.add_node(
                    ExtractedNode::new(&pol_id, NodeKind::Policy, pol_name)
                        .with_path(file_path)
                        .with_file_path(file_path)
                        .with_language("cloudformation")
                        .with_prop("provider", json!("aws"))
                        .with_prop("resource_type", json!(res_type)),
                );
            }
            add_edge_once(pf, seen_edges, cr_id, &pol_id, RelationshipKind::Contains);
        }
        InfraCategory::CloudResource => {}
    }
}

/// Extracts Azure ARM JSON template (`$schema` containing `deploymentTemplate.json`) resources
/// using the unified `Microsoft.*` catalog shared with Bicep.
#[allow(clippy::too_many_arguments)]
fn extract_azure_arm_from_uast_array(
    arena: &UastArena,
    resources_id: NodeId,
    src: &str,
    file_path: &str,
    file_id: &str,
    pf: &mut crate::ParsedFile,
    seen_nodes: &mut FxHashSet<String>,
    seen_edges: &mut FxHashSet<(String, String, RelationshipKind)>,
) {
    let Some(res_node) = arena.get(resources_id) else {
        return;
    };
    let NodePayload::CollectionExpression {
        kind: ce_uast::CollectionSyntaxKind::Array,
        elements,
    } = &res_node.payload
    else {
        return;
    };

    let cloud_id = ids::symbol_id(file_path, NodeKind::Cloud, "Azure");
    let mut emitted_cloud = false;

    for &item_id in arena.children_of(*elements) {
        let Some(fields) = uast_object_entries_of(arena, item_id, src) else {
            continue;
        };
        let Some(res_type) = fields
            .get("type")
            .and_then(|&tid| uast_literal_str(arena, tid, src))
        else {
            continue;
        };
        if !res_type.to_ascii_lowercase().starts_with("microsoft.") {
            continue;
        }
        let rname = fields
            .get("name")
            .and_then(|&nid| uast_literal_str(arena, nid, src))
            .unwrap_or(res_type);

        if !emitted_cloud {
            emitted_cloud = true;
            if seen_nodes.insert(cloud_id.clone()) {
                pf.add_node(
                    ExtractedNode::new(&cloud_id, NodeKind::Cloud, "Azure")
                        .with_path(file_path)
                        .with_file_path(file_path)
                        .with_language("arm"),
                );
            }
            add_edge_once(pf, seen_edges, file_id, &cloud_id, RelationshipKind::Contains);
        }

        let classif = super::terraform::catalog::classify_azure_arm_resource(res_type);
        let cr_id = ids::symbol_id(file_path, NodeKind::CloudResource, rname);
        if seen_nodes.insert(cr_id.clone()) {
            pf.add_node(
                ExtractedNode::new(&cr_id, NodeKind::CloudResource, rname)
                    .with_path(file_path)
                    .with_file_path(file_path)
                    .with_language("arm")
                    .with_prop("provider", json!("azure"))
                    .with_prop("resource_role", json!(classif.resource_role))
                    .with_prop("resource_type", json!(res_type)),
            );
        }
        add_edge_once(pf, seen_edges, file_id, &cr_id, RelationshipKind::Contains);

        use super::terraform::catalog::InfraCategory;
        let (child_kind, child_id, rel) = match classif.category {
            InfraCategory::Database => (
                Some(NodeKind::Database),
                Some(ids::database_id(classif.db_system.unwrap_or("azure"), rname)),
                RelationshipKind::Contains,
            ),
            InfraCategory::DataSet => (
                Some(NodeKind::DataSet),
                Some(ids::symbol_id(file_path, NodeKind::DataSet, rname)),
                RelationshipKind::Contains,
            ),
            InfraCategory::Table => (
                Some(NodeKind::Table),
                Some(ids::table_id(rname)),
                RelationshipKind::Contains,
            ),
            InfraCategory::Topic => (
                Some(NodeKind::Topic),
                Some(ids::topic_id(classif.broker_engine.unwrap_or("azure"), rname)),
                RelationshipKind::Contains,
            ),
            InfraCategory::Endpoint => (
                Some(NodeKind::Endpoint),
                Some(ids::symbol_id(file_path, NodeKind::Endpoint, rname)),
                RelationshipKind::Exposes,
            ),
            InfraCategory::Job => (
                Some(NodeKind::Job),
                Some(ids::symbol_id(file_path, NodeKind::Job, rname)),
                RelationshipKind::Contains,
            ),
            InfraCategory::Policy => (
                Some(NodeKind::Policy),
                Some(ids::symbol_id(file_path, NodeKind::Policy, rname)),
                RelationshipKind::Contains,
            ),
            InfraCategory::CloudResource => (None, None, RelationshipKind::Contains),
        };
        if let (Some(kind), Some(cid)) = (child_kind, child_id) {
            if seen_nodes.insert(cid.clone()) {
                let mut n = ExtractedNode::new(&cid, kind, rname)
                    .with_path(file_path)
                    .with_file_path(file_path)
                    .with_language("arm")
                    .with_prop("provider", json!("azure"))
                    .with_prop("resource_type", json!(res_type));
                if let Some(eng) = classif.db_system {
                    n = n.with_prop("engine", json!(eng));
                }
                pf.add_node(n);
            }
            add_edge_once(pf, seen_edges, &cr_id, &cid, rel);
        }
    }
}

const OPENAPI_HTTP_METHODS: &[&str] = &[
    "get", "post", "put", "patch", "delete", "head", "options", "trace",
];

#[allow(clippy::too_many_arguments)]
fn extract_openapi_from_uast_object(
    arena: &UastArena,
    top: &FxHashMap<&str, NodeId>,
    src: &str,
    file_path: &str,
    file_id: &str,
    pf: &mut crate::ParsedFile,
    seen_nodes: &mut FxHashSet<String>,
    seen_edges: &mut FxHashSet<(String, String, RelationshipKind)>,
) {
    if let Some(&paths_id) = top.get("paths")
        && let Some(paths_map) = uast_object_entries_of(arena, paths_id, src)
    {
        for (raw_path, ops_id) in paths_map {
            let Some(ops_map) = uast_object_entries_of(arena, ops_id, src) else {
                continue;
            };
            for (method, op_val_id) in ops_map {
                let lower_m = method.to_ascii_lowercase();
                if !OPENAPI_HTTP_METHODS.contains(&lower_m.as_str()) {
                    continue;
                }
                let verb = method.to_ascii_uppercase();
                let norm = normalize_http_route("", raw_path);
                let ep_name = format!("{verb} {norm}");
                let ep_id = format!("contract:{file_path}:{verb}:{norm}");
                let op_id = uast_object_entries_of(arena, op_val_id, src)
                    .and_then(|m| m.get("operationId").copied())
                    .and_then(|oid| uast_literal_str(arena, oid, src));
                if seen_nodes.insert(ep_id.clone()) {
                    let mut n = ExtractedNode::new(&ep_id, NodeKind::ContractDeclaration, &ep_name)
                        .with_path(file_path)
                        .with_file_path(file_path)
                        .with_language("openapi")
                        .with_prop("http_method", verb.as_str())
                        .with_prop("method", verb.as_str())
                        .with_prop("route", norm.as_str())
                        .with_prop("protocol", "REST")
                        .with_prop("spec_format", "openapi");
                    if let Some(oid) = op_id {
                        n = n.with_prop("operation_id", oid);
                    }
                    pf.add_node(n);
                }
                add_edge_once(pf, seen_edges, file_id, &ep_id, RelationshipKind::Declares);
            }
        }
    }

    if let Some(&ch_id) = top.get("channels")
        && let Some(ch_map) = uast_object_entries_of(arena, ch_id, src)
    {
        for ch_name in ch_map.keys() {
            let tid = ids::topic_id("asyncapi", ch_name);
            if seen_nodes.insert(tid.clone()) {
                pf.add_node(
                    ExtractedNode::new(&tid, NodeKind::Topic, *ch_name)
                        .with_file_path(file_path)
                        .with_language("openapi")
                        .with_prop("spec_contract", true),
                );
            }
            add_edge_once(pf, seen_edges, file_id, &tid, RelationshipKind::Contains);
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn extract_k8s_from_uast_object(
    arena: &UastArena,
    k8s_kind: &str,
    meta_id: NodeId,
    src: &str,
    file_path: &str,
    file_id: &str,
    pf: &mut crate::ParsedFile,
    seen_nodes: &mut FxHashSet<String>,
    seen_edges: &mut FxHashSet<(String, String, RelationshipKind)>,
) {
    let Some(meta) = uast_object_entries_of(arena, meta_id, src) else {
        return;
    };
    let Some(rname) = meta
        .get("name")
        .and_then(|&nid| uast_literal_str(arena, nid, src))
    else {
        return;
    };
    let ns = meta
        .get("namespace")
        .and_then(|&nid| uast_literal_str(arena, nid, src))
        .unwrap_or("");
    let node_kind = match k8s_kind {
        "Ingress" | "HTTPRoute" | "VirtualService" => NodeKind::Ingress,
        "CronJob" | "Job" => NodeKind::Job,
        "Workflow" | "CronWorkflow" | "WorkflowTemplate" | "ClusterWorkflowTemplate"
        | "Application" | "ApplicationSet" => NodeKind::Pipeline,
        _ => NodeKind::CloudResource,
    };
    let res_id = ids::symbol_id(file_path, node_kind, &format!("{k8s_kind}:{rname}"));
    if seen_nodes.insert(res_id.clone()) {
        let mut n = ExtractedNode::new(&res_id, node_kind, rname)
            .with_file_path(file_path)
            .with_language("kubernetes")
            .with_prop("k8s_kind", k8s_kind);
        if matches!(k8s_kind, "Application" | "ApplicationSet") {
            n = n.with_prop("provider", "argocd");
        } else if matches!(
            k8s_kind,
            "Workflow" | "CronWorkflow" | "WorkflowTemplate" | "ClusterWorkflowTemplate"
        ) {
            n = n.with_prop("provider", "argo_workflows");
        }
        if !ns.is_empty() {
            n = n.with_prop("namespace", ns);
        }
        pf.add_node(n);
    }
    add_edge_once(pf, seen_edges, file_id, &res_id, RelationshipKind::Contains);
}

#[allow(clippy::too_many_arguments)]
fn extract_ansible_from_uast_array(
    arena: &UastArena,
    elements: NodeRange,
    src: &str,
    file_path: &str,
    file_id: &str,
    pf: &mut crate::ParsedFile,
    seen_nodes: &mut FxHashSet<String>,
    seen_edges: &mut FxHashSet<(String, String, RelationshipKind)>,
) {
    let mut play_idx = 0usize;
    for &item_id in arena.children_of(elements) {
        let Some(play_map) = uast_object_entries_of(arena, item_id, src) else {
            continue;
        };
        let Some(hosts) = play_map
            .get("hosts")
            .and_then(|&hid| uast_literal_str(arena, hid, src))
        else {
            continue;
        };
        let play_name = play_map
            .get("name")
            .and_then(|&nid| uast_literal_str(arena, nid, src))
            .unwrap_or(hosts);
        let job_id = ids::symbol_id(
            file_path,
            NodeKind::Job,
            &format!("play:{play_idx}:{play_name}"),
        );
        play_idx += 1;
        if seen_nodes.insert(job_id.clone()) {
            pf.add_node(
                ExtractedNode::new(&job_id, NodeKind::Job, play_name)
                    .with_path(file_path)
                    .with_file_path(file_path)
                    .with_language("ansible")
                    .with_prop("hosts", json!(hosts)),
            );
        }
        add_edge_once(pf, seen_edges, file_id, &job_id, RelationshipKind::Contains);

        if let Some(&roles_id) = play_map.get("roles")
            && let Some(roles_node) = arena.get(roles_id)
            && let NodePayload::CollectionExpression {
                kind: ce_uast::CollectionSyntaxKind::Array,
                elements: role_elems,
            } = &roles_node.payload
        {
            for &rid in arena.children_of(*role_elems) {
                let rname = uast_literal_str(arena, rid, src).or_else(|| {
                    uast_object_entries_of(arena, rid, src).and_then(|m| {
                        m.get("role")
                            .or_else(|| m.get("name"))
                            .and_then(|&v| uast_literal_str(arena, v, src))
                    })
                });
                if let Some(role) = rname {
                    pf.add_unresolved(UnresolvedRef::new(
                        &job_id,
                        role,
                        RelationshipKind::DependsOn,
                    ));
                }
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Systemd Units (`systemd` — `.service`, `.timer`, `.socket`)
// ---------------------------------------------------------------------------

pub fn apply_systemd_uast_semantics<'a>(
    arena: &UastArena,
    root: NodeId,
    ctx: &SemanticFileContext<'a>,
    out: &mut UastExtractOutput<'a>,
) {
    let src = ctx.source;
    let file_id = ctx.file_id();
    let mut seen_nodes: FxHashSet<String> = out.parsed.nodes.iter().map(|n| n.id.clone()).collect();
    let mut seen_edges: FxHashSet<(String, String, RelationshipKind)> = out
        .parsed
        .edges
        .iter()
        .map(|e| (e.from_id.clone(), e.to_id.clone(), e.kind))
        .collect();

    arena.walk_preorder_pruning(root, |id| {
        let Some(node) = arena.get(id) else {
            return false;
        };
        if let NodePayload::TypeDeclaration {
            name,
            annotations,
            members,
            ..
        } = &node.payload
            && let Some(uargs) = ann_args(arena, *annotations, src, "systemd:unit").first()
        {
            let unit_name = arena.slice_trimmed(*name, src);
            if unit_name.is_empty() {
                return true;
            }
            let unit_kind = uargs.first().copied().unwrap_or("service");
            let desc = uargs.get(1).copied().unwrap_or("");
            let (sl, _) = node.span.line_range_1based();

            let mut schedule: Option<String> = None;
            let mut exec_entries: Vec<(String, String, u32)> = Vec::new();

            for &mid in arena.children_of(*members) {
                let Some(mn) = arena.get(mid) else { continue };
                match &mn.payload {
                    NodePayload::FunctionDeclaration {
                        annotations: manns, ..
                    } => {
                        for eargs in ann_args(arena, *manns, src, "systemd:exec") {
                            let dir = eargs.first().copied().unwrap_or("ExecStart");
                            let cmd = eargs.get(1).copied().unwrap_or("");
                            let (eline, _) = mn.span.start_pos_1based();
                            if !cmd.is_empty() {
                                exec_entries.push((dir.to_owned(), cmd.to_owned(), eline));
                            }
                        }
                    }
                    NodePayload::MemberDeclaration {
                        annotations: manns, ..
                    } => {
                        for pargs in ann_args(arena, *manns, src, "systemd:prop") {
                            if let (Some(&k), Some(&v)) = (pargs.first(), pargs.get(1))
                                && matches!(k, "OnCalendar" | "OnUnitActiveSec" | "OnBootSec")
                                && schedule.is_none()
                            {
                                schedule = Some(v.to_owned());
                            }
                        }
                    }
                    _ => {}
                }
            }

            let res_kind = if unit_kind == "timer" {
                NodeKind::Job
            } else {
                NodeKind::Container
            };
            let res_id = ids::symbol_id(ctx.file_path, res_kind, unit_name);
            if seen_nodes.insert(res_id.clone()) {
                let mut n = ExtractedNode::new(&res_id, res_kind, unit_name)
                    .with_path(ctx.file_path)
                    .with_file_path(ctx.file_path)
                    .with_language("systemd")
                    .with_prop("resource_type", format!("systemd_{unit_kind}"))
                    .with_prop("start_line", sl);
                if !desc.is_empty() {
                    n = n.with_prop("description", desc);
                }
                if let Some(ref sched) = schedule {
                    n = n.with_prop("schedule", sched.as_str());
                }
                out.parsed.add_node(n);
            }
            add_edge_once(
                &mut out.parsed,
                &mut seen_edges,
                &file_id,
                &res_id,
                RelationshipKind::Contains,
            );

            for (dir, cmd, eline) in exec_entries {
                let ep_id = format!("{file_id}:ep:{}:{eline}", dir.to_ascii_lowercase());
                if seen_nodes.insert(ep_id.clone()) {
                    out.parsed.add_node(
                        ExtractedNode::new(&ep_id, NodeKind::EntryPoint, &cmd)
                            .with_path(ctx.file_path)
                            .with_file_path(ctx.file_path)
                            .with_language("systemd")
                            .with_prop("entrypoint_kind", dir.as_str())
                            .with_prop("start_line", eline),
                    );
                }
                add_edge_once(
                    &mut out.parsed,
                    &mut seen_edges,
                    &res_id,
                    &ep_id,
                    RelationshipKind::HasEntrypoint,
                );
            }

            for dargs in ann_args(arena, *annotations, src, "systemd:dep") {
                if let Some(&dep_unit) = dargs.get(1) {
                    let target_stem = dep_unit.rsplit_once('.').map(|(s, _)| s).unwrap_or(dep_unit);
                    if !target_stem.is_empty() {
                        out.parsed.add_unresolved(UnresolvedRef::new(
                            &res_id,
                            target_stem,
                            RelationshipKind::DependsOn,
                        ));
                    }
                }
            }
        }
        true
    });
}

pub fn apply_helm_tpl_uast_semantics<'a>(
    _arena: &UastArena,
    _root: NodeId,
    _ctx: &SemanticFileContext<'a>,
    _out: &mut UastExtractOutput<'a>,
) {
}

pub fn apply_jsonnet_uast_semantics<'a>(
    _arena: &UastArena,
    _root: NodeId,
    _ctx: &SemanticFileContext<'a>,
    _out: &mut UastExtractOutput<'a>,
) {
}

#[cfg(test)]
mod tests {
    use super::*;
    use ce_uast::{CollectionSyntaxKind, LiteralSyntaxKind, TextSpan};

    fn lit_str(arena: &mut UastArena, s: &str) -> NodeId {
        let sl = arena.intern_str(s);
        arena.alloc(
            TextSpan::EMPTY,
            NodePayload::LiteralExpression {
                kind: LiteralSyntaxKind::String,
                value: sl,
            },
        )
    }

    fn kv(arena: &mut UastArena, k: &str, v: NodeId) -> NodeId {
        let ks = arena.intern_str(k);
        arena.alloc(
            TextSpan::EMPTY,
            NodePayload::KeyValueExpression {
                key: ks,
                value: Some(v),
            },
        )
    }

    fn obj(arena: &mut UastArena, entries: &[NodeId]) -> NodeId {
        let range = arena.push_children(entries);
        arena.alloc(
            TextSpan::EMPTY,
            NodePayload::CollectionExpression {
                kind: CollectionSyntaxKind::Object,
                elements: range,
            },
        )
    }

    #[test]
    fn infra_config_uast_extracts_cloudformation_resources_tables_and_topics() {
        let mut arena = UastArena::with_capacity(32);
        let t_type = lit_str(&mut arena, "AWS::DynamoDB::Table");
        let t_name = lit_str(&mut arena, "orders");
        let kv_tn = kv(&mut arena, "TableName", t_name);
        let t_props = obj(&mut arena, &[kv_tn]);
        let kv_tt = kv(&mut arena, "Type", t_type);
        let kv_tp = kv(&mut arena, "Properties", t_props);
        let t_res = obj(&mut arena, &[kv_tt, kv_tp]);

        let q_type = lit_str(&mut arena, "AWS::SQS::Queue");
        let q_name = lit_str(&mut arena, "orders-queue");
        let kv_qn = kv(&mut arena, "QueueName", q_name);
        let q_props = obj(&mut arena, &[kv_qn]);
        let kv_qt = kv(&mut arena, "Type", q_type);
        let kv_qp = kv(&mut arena, "Properties", q_props);
        let q_res = obj(&mut arena, &[kv_qt, kv_qp]);

        let kv_ot = kv(&mut arena, "OrdersTable", t_res);
        let kv_oq = kv(&mut arena, "OrdersQueue", q_res);
        let resources = obj(&mut arena, &[kv_ot, kv_oq]);
        let ver = lit_str(&mut arena, "2010-09-09");
        let kv_ver = kv(&mut arena, "AWSTemplateFormatVersion", ver);
        let kv_res = kv(&mut arena, "Resources", resources);
        let top = obj(&mut arena, &[kv_ver, kv_res]);
        let kids = arena.push_children(&[top]);
        let root = arena.alloc(TextSpan::EMPTY, NodePayload::Document { children: kids });

        let mut pf = crate::ParsedFile::new("ec2/al2-mutable-private.yaml", "yaml");
        apply_infra_config_uast(&arena, root, "", "ec2/al2-mutable-private.yaml", &mut pf);

        assert_eq!(
            pf.nodes
                .iter()
                .filter(|n| n.kind == NodeKind::CloudResource)
                .count(),
            2
        );
        assert!(pf
            .nodes
            .iter()
            .any(|n| n.kind == NodeKind::Table && n.name == "orders"));
        assert!(pf
            .nodes
            .iter()
            .any(|n| n.kind == NodeKind::Topic && n.name == "orders-queue"));
    }

    #[test]
    fn infra_config_uast_extracts_openapi_endpoints() {
        let mut arena = UastArena::with_capacity(32);
        let op_id = lit_str(&mut arena, "getItems");
        let kv_op = kv(&mut arena, "operationId", op_id);
        let get_obj = obj(&mut arena, &[kv_op]);
        let kv_get = kv(&mut arena, "get", get_obj);
        let path_obj = obj(&mut arena, &[kv_get]);
        let kv_path = kv(&mut arena, "/lists/{listId}/items", path_obj);
        let paths = obj(&mut arena, &[kv_path]);
        let ver = lit_str(&mut arena, "3.0.3");
        let kv_oa = kv(&mut arena, "openapi", ver);
        let kv_paths = kv(&mut arena, "paths", paths);
        let top = obj(&mut arena, &[kv_oa, kv_paths]);
        let kids = arena.push_children(&[top]);
        let root = arena.alloc(TextSpan::EMPTY, NodePayload::Document { children: kids });

        let mut pf = crate::ParsedFile::new("api/spec.yaml", "yaml");
        apply_infra_config_uast(&arena, root, "", "api/spec.yaml", &mut pf);

        assert!(pf.nodes.iter().any(|n| {
            n.kind == NodeKind::ContractDeclaration && n.name == "GET /lists/{listId}/items"
        }));
        assert!(!pf.nodes.iter().any(|n| n.kind == NodeKind::Endpoint));
    }

    #[test]
    fn infra_config_uast_extracts_azure_arm_template_resources() {
        let mut arena = UastArena::with_capacity(32);
        let schema_v = lit_str(
            &mut arena,
            "https://schema.management.azure.com/schemas/2019-04-01/deploymentTemplate.json#",
        );
        let r1_type = lit_str(&mut arena, "Microsoft.Sql/servers/databases");
        let r1_name = lit_str(&mut arena, "billing-db");
        let kv_r1t = kv(&mut arena, "type", r1_type);
        let kv_r1n = kv(&mut arena, "name", r1_name);
        let r1 = obj(&mut arena, &[kv_r1t, kv_r1n]);

        let r2_type = lit_str(&mut arena, "Microsoft.ServiceBus/namespaces/queues");
        let r2_name = lit_str(&mut arena, "invoices-queue");
        let kv_r2t = kv(&mut arena, "type", r2_type);
        let kv_r2n = kv(&mut arena, "name", r2_name);
        let r2 = obj(&mut arena, &[kv_r2t, kv_r2n]);

        let elems = arena.push_children(&[r1, r2]);
        let res_arr = arena.alloc(
            TextSpan::EMPTY,
            NodePayload::CollectionExpression {
                kind: CollectionSyntaxKind::Array,
                elements: elems,
            },
        );
        let kv_schema = kv(&mut arena, "$schema", schema_v);
        let kv_res = kv(&mut arena, "resources", res_arr);
        let top = obj(&mut arena, &[kv_schema, kv_res]);
        let kids = arena.push_children(&[top]);
        let root = arena.alloc(TextSpan::EMPTY, NodePayload::Document { children: kids });

        let mut pf = crate::ParsedFile::new("infra/azuredeploy.json", "json");
        apply_infra_config_uast(&arena, root, "", "infra/azuredeploy.json", &mut pf);

        assert!(pf.nodes.iter().any(|n| n.kind == NodeKind::Cloud && n.name == "Azure"));
        assert!(pf.nodes.iter().any(|n| n.kind == NodeKind::Database && n.name == "billing-db"));
        assert!(pf.nodes.iter().any(|n| n.kind == NodeKind::Topic && n.name == "invoices-queue"));
    }
}
