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
            let cr_id = ids::symbol_id(ctx.file_path, NodeKind::CloudResource, logical_id);
            if seen_nodes.insert(cr_id.clone()) {
                out.parsed.add_node(
                    ExtractedNode::new(&cr_id, NodeKind::CloudResource, logical_id)
                        .with_path(ctx.file_path)
                        .with_file_path(ctx.file_path)
                        .with_language("cloudformation")
                        .with_prop("provider", json!("aws"))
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

            match res_type {
                "AWS::DynamoDB::Table"
                | "AWS::DynamoDB::GlobalTable"
                | "AWS::Serverless::SimpleTable" => {
                    let tbl_name = props.get("TableName").copied().unwrap_or(logical_id);
                    let tbl_id = ids::table_id(tbl_name);
                    if seen_nodes.insert(tbl_id.clone()) {
                        out.parsed.add_node(
                            ExtractedNode::new(&tbl_id, NodeKind::Table, tbl_name)
                                .with_path(ctx.file_path)
                                .with_file_path(ctx.file_path)
                                .with_language("cloudformation")
                                .with_prop("engine", json!("dynamodb")),
                        );
                    }
                    add_edge_once(
                        &mut out.parsed,
                        &mut seen_edges,
                        &cr_id,
                        &tbl_id,
                        RelationshipKind::Contains,
                    );
                }
                "AWS::RDS::DBInstance" | "AWS::RDS::DBCluster" => {
                    let db_name = props
                        .get("DBName")
                        .or_else(|| props.get("DBClusterIdentifier"))
                        .copied()
                        .unwrap_or(logical_id);
                    let db_id = ids::database_id("rds", db_name);
                    if seen_nodes.insert(db_id.clone()) {
                        out.parsed.add_node(
                            ExtractedNode::new(&db_id, NodeKind::Database, db_name)
                                .with_path(ctx.file_path)
                                .with_file_path(ctx.file_path)
                                .with_language("cloudformation"),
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
                "AWS::SQS::Queue" | "AWS::SNS::Topic" | "AWS::Events::EventBus" => {
                    let topic_name = props
                        .get("QueueName")
                        .or_else(|| props.get("TopicName"))
                        .or_else(|| props.get("Name"))
                        .copied()
                        .unwrap_or(logical_id);
                    let topic_id = ids::topic_id("aws", topic_name);
                    if seen_nodes.insert(topic_id.clone()) {
                        out.parsed.add_node(
                            ExtractedNode::new(&topic_id, NodeKind::Topic, topic_name)
                                .with_path(ctx.file_path)
                                .with_file_path(ctx.file_path)
                                .with_language("cloudformation"),
                        );
                    }
                    add_edge_once(
                        &mut out.parsed,
                        &mut seen_edges,
                        &cr_id,
                        &topic_id,
                        RelationshipKind::Contains,
                    );
                }
                "AWS::Serverless::Function" => {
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
                _ => {}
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
    let src = ctx.source;
    let file_id = ctx.file_id();
    let mut seen_nodes: FxHashSet<String> = out.parsed.nodes.iter().map(|n| n.id.clone()).collect();
    let mut seen_edges: FxHashSet<(String, String, RelationshipKind)> = out
        .parsed
        .edges
        .iter()
        .map(|e| (e.from_id.clone(), e.to_id.clone(), e.kind))
        .collect();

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
            let runs_on = jargs.get(1).copied().unwrap_or("");
            let jid = ids::symbol_id(ctx.file_path, NodeKind::Pipeline, job_name);
            if seen_nodes.insert(jid.clone()) {
                let mut n = ExtractedNode::new(&jid, NodeKind::Pipeline, job_name)
                    .with_file_path(ctx.file_path)
                    .with_language("ci_pipeline")
                    .with_prop("ci_kind", ci_kind);
                if !runs_on.is_empty() {
                    n = n.with_prop("runs_on", runs_on);
                }
                out.parsed.add_node(n);
            }
            add_edge_once(
                &mut out.parsed,
                &mut seen_edges,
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
                &mut seen_edges,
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
                    let ep_id = ids::endpoint_id("", verb, &norm);
                    if seen_nodes.insert(ep_id.clone()) {
                        let mut n = ExtractedNode::new(&ep_id, NodeKind::Endpoint, &ep_name)
                            .with_path(ctx.file_path)
                            .with_file_path(ctx.file_path)
                            .with_language("openapi")
                            .with_prop("http_method", verb)
                            .with_prop("method", verb)
                            .with_prop("route", norm.as_str())
                            .with_prop("spec_contract", true);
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
                        RelationshipKind::Exposes,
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
