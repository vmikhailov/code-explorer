//! Bounded UAST-only semantic hooks for shared `ce-parser-common` languages:
//! `proto`, `graphql`, `thrift`, `prisma`, `shell`, and `make`.
//!
//! Operates exclusively on `&UastArena` and `&mut UastExtractOutput` — zero `tree-sitter`.

use ce_ontology::{NodeKind, RelationshipKind};
use ce_uast::{NodeId, NodePayload, NodeRange, UastArena};
use rustc_hash::{FxHashMap, FxHashSet};
use serde_json::json;

use crate::{
    ExtractedEdge, ExtractedNode, SemanticFileContext, UastExtractOutput, UnresolvedRef,
    emit_external_service_call, extract_sql_table_ops, ids,
};

const INFRA_TOOLS: &[&str] = &[
    "docker",
    "kubectl",
    "helm",
    "terraform",
    "dotnet",
    "cargo",
    "npm",
    "npx",
    "node",
    "python",
    "python3",
    "pwsh",
    "powershell",
    "git",
    "curl",
    "wget",
    "aws",
    "az",
    "gcloud",
    "make",
    "psql",
    "mysql",
    "sqlite3",
    "sqlcmd",
    "bq",
];
const DB_CLI_TOOLS: &[&str] = &["psql", "mysql", "sqlite3", "sqlcmd", "bq"];
const HTTP_CLI_TOOLS: &[&str] = &["curl", "wget", "invoke-restmethod", "invoke-webrequest"];
const PRISMA_SCALARS: &[&str] = &[
    "String", "Boolean", "Int", "BigInt", "Float", "Decimal", "DateTime", "Json", "Bytes",
];

// ---------------------------------------------------------------------------
// 1. Protobuf (`proto`)
// ---------------------------------------------------------------------------

pub fn apply_proto_uast_semantics<'a>(
    arena: &UastArena,
    root: NodeId,
    ctx: &SemanticFileContext<'a>,
    out: &mut UastExtractOutput<'a>,
) {
    let src = ctx.source;
    let project_name = ctx.project_name.unwrap_or(ctx.file_path);
    let pkg = out.file_namespace.as_deref();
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
            && has_ann(arena, *annotations, src, "proto:service")
        {
            let svc_name = arena.slice_trimmed(*name, src);
            let svc_qual = match pkg {
                Some(p) if !p.is_empty() => format!("{p}.{svc_name}"),
                _ => svc_name.to_owned(),
            };
            for &mid in arena.children_of(*members) {
                let Some(mn) = arena.get(mid) else { continue };
                if let NodePayload::FunctionDeclaration {
                    name: rname,
                    annotations: manns,
                    ..
                } = &mn.payload
                    && has_ann(arena, *manns, src, "proto:rpc")
                {
                    let rpc_name = arena.slice_trimmed(*rname, src);
                    if rpc_name.is_empty() {
                        continue;
                    }
                    let (sl, el) = mn.span.line_range_1based();
                    let route = format!("/{svc_qual}/{rpc_name}");
                    let contract_id = format!("contract:{project_name}:GRPC:{route}");
                    let file_id = ids::file_id(ctx.file_path);

                    if seen_nodes.insert(contract_id.clone()) {
                        out.parsed.add_node(
                            ExtractedNode::new(
                                &contract_id,
                                NodeKind::ContractDeclaration,
                                &route,
                            )
                            .with_path(ctx.file_path)
                            .with_file_path(ctx.file_path)
                            .with_language("proto")
                            .with_line_range(sl, el)
                            .with_prop("protocol", json!("grpc"))
                            .with_prop("method", json!("GRPC"))
                            .with_prop("route", json!(&route))
                            .with_prop("spec_format", json!("protobuf"))
                            .with_prop("service_name", json!(&svc_qual))
                            .with_prop("operation_id", json!(rpc_name)),
                        );
                    }
                    add_edge_once(
                        &mut out.parsed,
                        &mut seen_edges,
                        &file_id,
                        &contract_id,
                        RelationshipKind::Declares,
                    );
                }
            }
        }
        true
    });
}

// ---------------------------------------------------------------------------
// 2. GraphQL (`graphql`)
// ---------------------------------------------------------------------------

pub fn apply_graphql_uast_semantics<'a>(
    arena: &UastArena,
    root: NodeId,
    ctx: &SemanticFileContext<'a>,
    out: &mut UastExtractOutput<'a>,
) {
    let src = ctx.source;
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
        if let NodePayload::TypeDeclaration { name, members, .. } = &node.payload {
            let owner_name = arena.slice_trimmed(*name, src);
            for &mid in arena.children_of(*members) {
                let Some(mn) = arena.get(mid) else { continue };
                if let NodePayload::FunctionDeclaration {
                    name: fname,
                    annotations,
                    ..
                } = &mn.payload
                    && let Some(op_verb) = first_ann_arg(arena, *annotations, src, "graphql:resolver")
                {
                    let field_name = arena.slice_trimmed(*fname, src);
                    if field_name.is_empty() {
                        continue;
                    }
                    let (sl, el) = mn.span.line_range_1based();
                    let full_name = format!("{owner_name}.{field_name}");
                    let route = format!("/graphql/{owner_name}/{field_name}");
                    let contract_id = format!("contract:{project_name}:{op_verb}:{route}");
                    let file_id = ids::file_id(ctx.file_path);

                    if seen_nodes.insert(contract_id.clone()) {
                        out.parsed.add_node(
                            ExtractedNode::new(
                                &contract_id,
                                NodeKind::ContractDeclaration,
                                &full_name,
                            )
                            .with_path(ctx.file_path)
                            .with_file_path(ctx.file_path)
                            .with_language("graphql")
                            .with_line_range(sl, el)
                            .with_prop("protocol", json!("graphql"))
                            .with_prop("method", json!(op_verb))
                            .with_prop("route", json!(&route))
                            .with_prop("spec_format", json!("graphql"))
                            .with_prop("operation_id", json!(&full_name)),
                        );
                    }
                    add_edge_once(
                        &mut out.parsed,
                        &mut seen_edges,
                        &file_id,
                        &contract_id,
                        RelationshipKind::Declares,
                    );
                }
            }
        } else if let NodePayload::FunctionDeclaration {
            name,
            annotations,
            body: Some(body_id),
            ..
        } = &node.payload
            && let Some(op_verb) = first_ann_arg(arena, *annotations, src, "graphql:operation")
        {
            let op_name = arena.slice_trimmed(*name, src);
            if !op_name.is_empty() && !op_name.starts_with("anonymous_") {
                let suffix = match op_verb.to_ascii_uppercase().as_str() {
                    "MUTATION" => "Mutation",
                    "SUBSCRIPTION" => "Subscription",
                    _ => "Query",
                };
                let hook_name = format!("use{op_name}{suffix}");
                let hook_id = ids::function_id(ctx.file_path, &hook_name);
                let (sl, el) = node.span.line_range_1based();
                if seen_nodes.insert(hook_id.clone()) {
                    out.parsed.add_node(
                        ExtractedNode::new(&hook_id, NodeKind::Function, &hook_name)
                            .with_path(ctx.file_path)
                            .with_file_path(ctx.file_path)
                            .with_language("graphql")
                            .with_symbol(&hook_name)
                            .with_prop("is_exported", json!(true))
                            .with_line_range(sl, el),
                    );
                }
                let file_id = ctx.file_id();
                add_edge_once(
                    &mut out.parsed,
                    &mut seen_edges,
                    &file_id,
                    &hook_id,
                    RelationshipKind::Contains,
                );
                arena.walk_preorder_pruning(*body_id, |cid| {
                    if let Some(cn) = arena.get(cid)
                        && let NodePayload::CallExpression {
                            receiver, method, ..
                        } = &cn.payload
                    {
                        let recv = arena.slice_trimmed(*receiver, src);
                        let field = arena.slice_trimmed(*method, src);
                        if matches!(recv, "Query" | "Mutation" | "Subscription")
                            && !field.is_empty()
                        {
                            let resolver_target = format!("{field}.resolve");
                            out.parsed.add_unresolved(
                                crate::UnresolvedRef::new(
                                    &hook_id,
                                    resolver_target,
                                    RelationshipKind::Calls,
                                )
                                .with_line(sl),
                            );
                        }
                    }
                    true
                });
            }
        }
        true
    });
}

// ---------------------------------------------------------------------------
// 3. Apache Thrift (`thrift`)
// ---------------------------------------------------------------------------

pub fn apply_thrift_uast_semantics<'a>(
    arena: &UastArena,
    root: NodeId,
    ctx: &SemanticFileContext<'a>,
    out: &mut UastExtractOutput<'a>,
) {
    let src = ctx.source;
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
            && has_ann(arena, *annotations, src, "thrift:service")
        {
            let svc_name = arena.slice_trimmed(*name, src);
            let svc_id = ids::type_id(ctx.file_path, svc_name);
            for &mid in arena.children_of(*members) {
                let Some(mn) = arena.get(mid) else { continue };
                if let NodePayload::FunctionDeclaration {
                    name: rname,
                    annotations: manns,
                    ..
                } = &mn.payload
                    && has_ann(arena, *manns, src, "thrift:rpc")
                {
                    let method = arena.slice_trimmed(*rname, src);
                    if method.is_empty() {
                        continue;
                    }
                    let (sl, el) = mn.span.line_range_1based();
                    let route = format!("/{svc_name}/{method}");
                    let ep_id = ids::endpoint_id(project_name, "THRIFT", &route);
                    if seen_nodes.insert(ep_id.clone()) {
                        out.parsed.add_node(
                            ExtractedNode::new(&ep_id, NodeKind::Endpoint, format!("THRIFT {route}"))
                                .with_path(ctx.file_path)
                                .with_file_path(ctx.file_path)
                                .with_language("thrift")
                                .with_line_range(sl, el)
                                .with_prop("protocol", json!("thrift")),
                        );
                    }
                    add_edge_once(
                        &mut out.parsed,
                        &mut seen_edges,
                        &svc_id,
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
// 4. Prisma (`prisma`)
// ---------------------------------------------------------------------------

pub fn apply_prisma_uast_semantics<'a>(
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
        {
            let bname = arena.slice_trimmed(*name, src);
            if bname.is_empty() {
                return true;
            }
            let (sl, el) = node.span.line_range_1based();

            if has_ann(arena, *annotations, src, "prisma:datasource") {
                let provider = first_ann_arg(arena, *annotations, src, "prisma:datasource")
                    .unwrap_or("database");
                let db_id = ids::database_id(provider, bname);
                if seen_nodes.insert(db_id.clone()) {
                    out.parsed.add_node(
                        ExtractedNode::new(&db_id, NodeKind::Database, bname)
                            .with_path(ctx.file_path)
                            .with_file_path(ctx.file_path)
                            .with_language("prisma")
                            .with_line_range(sl, el)
                            .with_prop("engine", json!(provider)),
                    );
                }
                add_edge_once(
                    &mut out.parsed,
                    &mut seen_edges,
                    &file_id,
                    &db_id,
                    RelationshipKind::Contains,
                );
            } else if has_ann(arena, *annotations, src, "prisma:model")
                || has_ann(arena, *annotations, src, "prisma:view")
            {
                let mapped = first_ann_arg(arena, *annotations, src, "prisma:map").unwrap_or(bname);
                let tbl_id = ids::table_id(mapped);
                if seen_nodes.insert(tbl_id.clone()) {
                    out.parsed.add_node(
                        ExtractedNode::new(&tbl_id, NodeKind::Table, mapped)
                            .with_path(ctx.file_path)
                            .with_file_path(ctx.file_path)
                            .with_language("prisma")
                            .with_symbol(bname)
                            .with_line_range(sl, el)
                            .with_prop("orm", json!("prisma"))
                            .with_prop("model_name", json!(bname)),
                    );
                }
                add_edge_once(
                    &mut out.parsed,
                    &mut seen_edges,
                    &file_id,
                    &tbl_id,
                    RelationshipKind::Contains,
                );

                for &mid in arena.children_of(*members) {
                    let Some(mn) = arena.get(mid) else { continue };
                    if let NodePayload::MemberDeclaration {
                        type_ref,
                        annotations: manns,
                        ..
                    } = &mn.payload
                        && has_ann(arena, *manns, src, "prisma:relation")
                        && let Some(tr_id) = type_ref
                        && let Some(tr_node) = arena.get(*tr_id)
                        && let NodePayload::TypeReference { name: tname, .. } = &tr_node.payload
                    {
                        let target = arena.slice_trimmed(*tname, src);
                        if !target.is_empty() && !PRISMA_SCALARS.contains(&target) {
                            let (fline, _) = mn.span.start_pos_1based();
                            out.parsed.add_unresolved(
                                UnresolvedRef::new(&tbl_id, target, RelationshipKind::DependsOn)
                                    .with_line(fline),
                            );
                        }
                    }
                }
            }
        }
        true
    });
}

// ---------------------------------------------------------------------------
// 5. Shell (`shell` — Bash / PowerShell / Batch)
// ---------------------------------------------------------------------------

pub fn apply_shell_uast_semantics<'a>(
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
    let mut seen_cmds: FxHashSet<(String, String)> = FxHashSet::default();
    let mut query_idx = 0usize;

    arena.walk_preorder_pruning(root, |id| {
        let Some(node) = arena.get(id) else {
            return false;
        };
        if let NodePayload::CallExpression {
            method, arguments, ..
        } = &node.payload
        {
            let cmd = arena.slice_trimmed(*method, src);
            if cmd.is_empty() {
                return true;
            }
            let lower = cmd.to_ascii_lowercase();
            let (line, _) = node.span.start_pos_1based();

            let mut args: Vec<&str> = Vec::new();
            for &aid in arena.children_of(*arguments) {
                if let Some(an) = arena.get(aid)
                    && let NodePayload::Argument {
                        expression: Some(eid),
                        ..
                    } = &an.payload
                    && let Some(en) = arena.get(*eid)
                    && let NodePayload::LiteralExpression { value, .. } = &en.payload
                {
                    let v = arena.slice_trimmed(*value, src);
                    if !v.is_empty() {
                        args.push(v);
                    }
                }
            }

            if HTTP_CLI_TOOLS.contains(&lower.as_str()) {
                let http_method = extract_http_method(&args);
                for &arg in &args {
                    if arg.starts_with("http://") || arg.starts_with("https://") {
                        emit_external_service_call(
                            &mut out.parsed,
                            ctx.file_path,
                            &file_id,
                            arg,
                            http_method.as_deref().unwrap_or("GET"),
                            arg,
                            line,
                        );
                    }
                }
            }

            if DB_CLI_TOOLS.contains(&lower.as_str()) {
                let engine_name = match lower.as_str() {
                    "sqlcmd" => "SQL Server",
                    "psql" => "PostgreSQL",
                    "mysql" => "MySQL",
                    "sqlite3" => "SQLite",
                    "bq" => "BigQuery",
                    _ => lower.as_str(),
                };
                let db_id = ids::database_id(engine_name, engine_name);
                if seen_nodes.insert(db_id.clone()) {
                    out.parsed.add_node(
                        ExtractedNode::new(&db_id, NodeKind::Database, engine_name)
                            .with_path(ctx.file_path)
                            .with_file_path(ctx.file_path)
                            .with_language("shell")
                            .with_prop("engine", json!(engine_name)),
                    );
                }
                add_edge_once(
                    &mut out.parsed,
                    &mut seen_edges,
                    &file_id,
                    &db_id,
                    RelationshipKind::UsesDb,
                );

                for &arg in &args {
                    let ops = extract_sql_table_ops(arg);
                    if !ops.is_empty() {
                        query_idx += 1;
                        let q_id = ids::symbol_id(
                            ctx.file_path,
                            NodeKind::Query,
                            &format!("{lower}_query_{query_idx}"),
                        );
                        if seen_nodes.insert(q_id.clone()) {
                            out.parsed.add_node(
                                ExtractedNode::new(
                                    &q_id,
                                    NodeKind::Query,
                                    format!("{} Query #{query_idx}", lower.to_ascii_uppercase()),
                                )
                                .with_path(ctx.file_path)
                                .with_file_path(ctx.file_path)
                                .with_language("shell")
                                .with_line_range(line, line)
                                .with_prop("sql", json!(arg)),
                            );
                            add_edge_once(
                                &mut out.parsed,
                                &mut seen_edges,
                                &file_id,
                                &q_id,
                                RelationshipKind::QueriesDb,
                            );
                        }
                        for op in ops {
                            let table_id = ids::table_id(&op.table_name);
                            if seen_nodes.insert(table_id.clone()) {
                                out.parsed.add_node(
                                    ExtractedNode::new(
                                        &table_id,
                                        NodeKind::Table,
                                        op.table_name.as_str(),
                                    )
                                    .with_path(ctx.file_path)
                                    .with_file_path(ctx.file_path)
                                    .with_language("sql"),
                                );
                            }
                            add_edge_once(
                                &mut out.parsed,
                                &mut seen_edges,
                                &q_id,
                                &table_id,
                                op.rel_kind,
                            );
                            add_edge_once(
                                &mut out.parsed,
                                &mut seen_edges,
                                &file_id,
                                &table_id,
                                op.rel_kind,
                            );
                        }
                    }
                }
            }

            if INFRA_TOOLS.contains(&lower.as_str())
                && seen_cmds.insert((file_id.clone(), lower.clone()))
            {
                out.parsed.add_unresolved(
                    UnresolvedRef::new(&file_id, lower, RelationshipKind::Calls).with_line(line),
                );
            }
        }
        true
    });
}

// ---------------------------------------------------------------------------
// 6. Makefile (`make`)
// ---------------------------------------------------------------------------

pub fn apply_make_uast_semantics<'a>(
    arena: &UastArena,
    root: NodeId,
    ctx: &SemanticFileContext<'a>,
    out: &mut UastExtractOutput<'a>,
) {
    let src = ctx.source;
    let mut target_ids: FxHashMap<String, String> = FxHashMap::default();
    for node in &out.parsed.nodes {
        if node.kind == NodeKind::Function {
            target_ids.insert(node.name.clone(), node.id.clone());
        }
    }

    let mut seen_edges: FxHashSet<(String, String, RelationshipKind)> = out
        .parsed
        .edges
        .iter()
        .map(|e| (e.from_id.clone(), e.to_id.clone(), e.kind))
        .collect();

    let mut phony_set: FxHashSet<String> = FxHashSet::default();
    let mut pending_prereqs: Vec<(String, String)> = Vec::new();

    arena.walk_preorder_pruning(root, |id| {
        let Some(node) = arena.get(id) else {
            return false;
        };
        if let NodePayload::FunctionDeclaration {
            name, annotations, ..
        } = &node.payload
            && has_ann(arena, *annotations, src, "make:target")
        {
            let tname = arena.slice_trimmed(*name, src);
            if has_ann(arena, *annotations, src, "make:phony") {
                phony_set.insert(tname.to_owned());
            }
            if let Some(from_id) = target_ids.get(tname) {
                for &aid in arena.children_of(*annotations) {
                    if let Some(an) = arena.get(aid)
                        && let NodePayload::Annotation {
                            name: aname,
                            arguments,
                        } = &an.payload
                        && arena.slice_trimmed(*aname, src) == "make:prereqs"
                    {
                        for &pid in arena.children_of(*arguments) {
                            if let Some(pn) = arena.get(pid)
                                && let NodePayload::IdentifierExpression { name: pname, .. } =
                                    &pn.payload
                            {
                                let prereq = arena.slice_trimmed(*pname, src);
                                if !prereq.is_empty() {
                                    pending_prereqs.push((from_id.clone(), prereq.to_owned()));
                                }
                            }
                        }
                    }
                }
            }
        }
        true
    });

    for node in &mut out.parsed.nodes {
        if node.kind == NodeKind::Function {
            node.set_prop("kind", "make_target");
            node.set_prop("is_phony", phony_set.contains(&node.name));
        }
    }

    for (from_id, prereq) in pending_prereqs {
        if let Some(local_id) = target_ids.get(&prereq) {
            add_edge_once(
                &mut out.parsed,
                &mut seen_edges,
                &from_id,
                local_id,
                RelationshipKind::DependsOn,
            );
        } else {
            out.parsed.add_unresolved(UnresolvedRef::new(
                &from_id,
                prereq,
                RelationshipKind::DependsOn,
            ));
        }
    }
}

// ---------------------------------------------------------------------------
// Shared UAST annotation helpers
// ---------------------------------------------------------------------------

pub(crate) fn has_ann(arena: &UastArena, range: NodeRange, src: &str, tag: &str) -> bool {
    arena.children_of(range).iter().any(|&aid| {
        arena.get(aid).is_some_and(|an| {
            if let NodePayload::Annotation { name, .. } = &an.payload {
                arena.slice_trimmed(*name, src) == tag
            } else {
                false
            }
        })
    })
}

pub(crate) fn first_ann_arg<'a>(
    arena: &'a UastArena,
    range: NodeRange,
    src: &'a str,
    tag: &str,
) -> Option<&'a str> {
    ann_args(arena, range, src, tag).into_iter().next().and_then(|v| v.into_iter().next())
}

pub(crate) fn ann_args<'a>(
    arena: &'a UastArena,
    range: NodeRange,
    src: &'a str,
    tag: &str,
) -> Vec<Vec<&'a str>> {
    let mut out = Vec::new();
    for &aid in arena.children_of(range) {
        let Some(an) = arena.get(aid) else { continue };
        if let NodePayload::Annotation { name, arguments } = &an.payload
            && arena.slice_trimmed(*name, src) == tag
        {
            let mut args = Vec::new();
            for &arg_id in arena.children_of(*arguments) {
                if let Some(arg_n) = arena.get(arg_id)
                    && let NodePayload::LiteralExpression { value, .. } = &arg_n.payload
                {
                    args.push(arena.slice_trimmed(*value, src));
                }
            }
            out.push(args);
        }
    }
    out
}

pub(crate) fn add_edge_once(
    pf: &mut crate::ParsedFile,
    seen: &mut FxHashSet<(String, String, RelationshipKind)>,
    from: &str,
    to: &str,
    kind: RelationshipKind,
) {
    if seen.insert((from.to_owned(), to.to_owned(), kind)) {
        pf.add_edge(ExtractedEdge::new(from, to, kind));
    }
}

fn extract_http_method(args: &[&str]) -> Option<String> {
    for i in 0..args.len() {
        let a = args[i];
        if (a == "-X" || a == "--request" || a.eq_ignore_ascii_case("-Method"))
            && let Some(&next) = args.get(i + 1)
        {
            let up = next.to_ascii_uppercase();
            if matches!(
                up.as_str(),
                "GET" | "POST" | "PUT" | "DELETE" | "PATCH" | "HEAD" | "OPTIONS"
            ) {
                return Some(up);
            }
        }
    }
    None
}

// ---------------------------------------------------------------------------
// 7. Apache Avro (`avro` — .avsc / .avpr / .avdl)
// ---------------------------------------------------------------------------

pub fn apply_avro_uast_semantics<'a>(
    arena: &UastArena,
    root: NodeId,
    ctx: &SemanticFileContext<'a>,
    out: &mut UastExtractOutput<'a>,
) {
    let src = ctx.source;
    let project_name = ctx.project_name.unwrap_or(ctx.file_path);
    let file_id = ids::file_id(ctx.file_path);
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
        {
            let tname = arena.slice_trimmed(*name, src);
            if tname.is_empty() {
                return true;
            }
            let (sl, el) = node.span.line_range_1based();
            if let Some(pargs) = ann_args(arena, *annotations, src, "avro:protocol").first() {
                let ns = pargs.first().copied().unwrap_or("");
                let proto_qual = if ns.is_empty() {
                    tname.to_owned()
                } else {
                    format!("{ns}.{tname}")
                };
                for &mid in arena.children_of(*members) {
                    let Some(mn) = arena.get(mid) else { continue };
                    if let NodePayload::FunctionDeclaration {
                        name: mname,
                        annotations: manns,
                        ..
                    } = &mn.payload
                        && has_ann(arena, *manns, src, "avro:message")
                    {
                        let msg_name = arena.slice_trimmed(*mname, src);
                        if msg_name.is_empty() {
                            continue;
                        }
                        let (msl, mel) = mn.span.line_range_1based();
                        let route = format!("/{proto_qual}/{msg_name}");
                        let contract_id = format!("contract:{project_name}:AVRO:{route}");
                        if seen_nodes.insert(contract_id.clone()) {
                            out.parsed.add_node(
                                ExtractedNode::new(
                                    &contract_id,
                                    NodeKind::ContractDeclaration,
                                    &route,
                                )
                                .with_path(ctx.file_path)
                                .with_file_path(ctx.file_path)
                                .with_language("avro")
                                .with_line_range(msl, mel)
                                .with_prop("protocol", json!("rpc"))
                                .with_prop("method", json!("RPC"))
                                .with_prop("route", json!(&route))
                                .with_prop("spec_format", json!("avro"))
                                .with_prop("service_name", json!(&proto_qual))
                                .with_prop("operation_id", json!(msg_name)),
                            );
                        }
                        add_edge_once(
                            &mut out.parsed,
                            &mut seen_edges,
                            &file_id,
                            &contract_id,
                            RelationshipKind::Declares,
                        );
                    }
                }
            } else if let Some(rargs) = ann_args(arena, *annotations, src, "avro:record").first() {
                let ns = rargs.first().copied().unwrap_or("");
                let fq = if ns.is_empty() {
                    tname.to_owned()
                } else {
                    format!("{ns}.{tname}")
                };
                let route = format!("/avro/{fq}");
                let contract_id = format!("contract:{project_name}:AVRO:{route}");
                if seen_nodes.insert(contract_id.clone()) {
                    out.parsed.add_node(
                        ExtractedNode::new(&contract_id, NodeKind::ContractDeclaration, &fq)
                            .with_path(ctx.file_path)
                            .with_file_path(ctx.file_path)
                            .with_language("avro")
                            .with_line_range(sl, el)
                            .with_prop("protocol", json!("message"))
                            .with_prop("method", json!("MSG"))
                            .with_prop("route", json!(&route))
                            .with_prop("spec_format", json!("avro"))
                            .with_prop("operation_id", json!(&fq)),
                    );
                }
                add_edge_once(
                    &mut out.parsed,
                    &mut seen_edges,
                    &file_id,
                    &contract_id,
                    RelationshipKind::Declares,
                );
            }
        }
        true
    });
}

// ---------------------------------------------------------------------------
// 7. WSDL & XSD (`wsdl`)
// ---------------------------------------------------------------------------

pub fn apply_wsdl_uast_semantics<'a>(
    arena: &UastArena,
    root: NodeId,
    ctx: &SemanticFileContext<'a>,
    out: &mut UastExtractOutput<'a>,
) {
    let src = ctx.source;
    let project_name = ctx.project_name.unwrap_or(ctx.file_path);
    let file_id = ids::file_id(ctx.file_path);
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
            NodePayload::TypeDeclaration {
                name,
                annotations,
                members,
                ..
            } => {
                let tname = arena.slice_trimmed(*name, src);
                if tname.is_empty() {
                    return true;
                }
                let is_port_or_svc = has_ann(arena, *annotations, src, "wsdl:portType")
                    || has_ann(arena, *annotations, src, "wsdl:service");
                if is_port_or_svc {
                    for &mid in arena.children_of(*members) {
                        let Some(mn) = arena.get(mid) else { continue };
                        if let NodePayload::FunctionDeclaration {
                            name: op_name_slice,
                            annotations: manns,
                            ..
                        } = &mn.payload
                            && has_ann(arena, *manns, src, "wsdl:operation")
                        {
                            let op_name = arena.slice_trimmed(*op_name_slice, src);
                            if op_name.is_empty() {
                                continue;
                            }
                            let (sl, el) = mn.span.line_range_1based();
                            let route = format!("/{tname}/{op_name}");
                            let contract_id = format!("contract:{project_name}:SOAP:{route}");
                            if seen_nodes.insert(contract_id.clone()) {
                                out.parsed.add_node(
                                    ExtractedNode::new(
                                        &contract_id,
                                        NodeKind::ContractDeclaration,
                                        &route,
                                    )
                                    .with_path(ctx.file_path)
                                    .with_file_path(ctx.file_path)
                                    .with_language("wsdl")
                                    .with_line_range(sl, el)
                                    .with_prop("protocol", json!("soap"))
                                    .with_prop("method", json!("SOAP"))
                                    .with_prop("route", json!(&route))
                                    .with_prop("spec_format", json!("wsdl"))
                                    .with_prop("service_name", json!(tname))
                                    .with_prop("operation_id", json!(op_name)),
                                );
                            }
                            add_edge_once(
                                &mut out.parsed,
                                &mut seen_edges,
                                &file_id,
                                &contract_id,
                                RelationshipKind::Declares,
                            );
                        }
                    }
                    for addr_args in ann_args(arena, *annotations, src, "wsdl:address") {
                        if let Some(&url) = addr_args.first()
                            && (url.starts_with("http://") || url.starts_with("https://"))
                        {
                            let (sl, _) = node.span.start_pos_1based();
                            emit_external_service_call(
                                &mut out.parsed,
                                ctx.file_path,
                                &file_id,
                                tname,
                                "SOAP",
                                url,
                                sl,
                            );
                        }
                    }
                }
            }
            NodePayload::Annotation { name, arguments }
                if arena.slice_trimmed(*name, src) == "wsdl:address" =>
            {
                if let Some(&aid) = arena.children_of(*arguments).first()
                    && let Some(an) = arena.get(aid)
                    && let NodePayload::LiteralExpression { value, .. } = &an.payload
                {
                    let url = arena.slice_trimmed(*value, src);
                    if url.starts_with("http://") || url.starts_with("https://") {
                        let (sl, _) = node.span.start_pos_1based();
                        emit_external_service_call(
                            &mut out.parsed,
                            ctx.file_path,
                            &file_id,
                            ctx.file_name(),
                            "SOAP",
                            url,
                            sl,
                        );
                    }
                }
            }
            _ => {}
        }
        true
    });
}

// ---------------------------------------------------------------------------
// 8. Cypher (`cypher`)
// ---------------------------------------------------------------------------

pub fn apply_cypher_uast_semantics<'a>(
    arena: &UastArena,
    root: NodeId,
    ctx: &SemanticFileContext<'a>,
    out: &mut UastExtractOutput<'a>,
) {
    let src = ctx.source;
    let file_id = ids::file_id(ctx.file_path);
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
        if let NodePayload::Annotation { name, arguments } = &node.payload
            && arena.slice_trimmed(*name, src) == "cypher:query"
        {
            let (sl, el) = node.span.line_range_1based();
            let mut op = "MATCH".to_owned();
            let mut labels = Vec::new();
            let mut rels = Vec::new();
            let mut params = Vec::new();
            for (idx, &aid) in arena.children_of(*arguments).iter().enumerate() {
                if let Some(an) = arena.get(aid)
                    && let NodePayload::LiteralExpression { value, .. } = &an.payload
                {
                    let val = arena.slice_trimmed(*value, src);
                    if idx == 0 {
                        op = val.to_owned();
                    } else if let Some(l) = val.strip_prefix("label:") {
                        labels.push(l.to_owned());
                    } else if let Some(r) = val.strip_prefix("rel:") {
                        rels.push(r.to_owned());
                    } else if let Some(p) = val.strip_prefix("param:") {
                        params.push(p.to_owned());
                    }
                }
            }
            let qname = format!("{op} ({})", ctx.file_name());
            let qid = format!("{file_id}:cypher:{sl}");
            if seen_nodes.insert(qid.clone()) {
                let mut qnode = ExtractedNode::new(&qid, NodeKind::Query, &qname)
                    .with_path(ctx.file_path)
                    .with_file_path(ctx.file_path)
                    .with_language("cypher")
                    .with_line_range(sl, el)
                    .with_prop("query_type", json!("cypher"))
                    .with_prop("operation", json!(op));
                if !labels.is_empty() {
                    qnode = qnode.with_prop("labels", json!(labels));
                }
                if !rels.is_empty() {
                    qnode = qnode.with_prop("rel_types", json!(rels));
                }
                if !params.is_empty() {
                    qnode = qnode.with_prop("parameters", json!(params));
                }
                out.parsed.add_node(qnode);
            }
            add_edge_once(
                &mut out.parsed,
                &mut seen_edges,
                &file_id,
                &qid,
                RelationshipKind::Contains,
            );
        }
        true
    });
}

// ---------------------------------------------------------------------------
// 9. KQL (`kql`)
// ---------------------------------------------------------------------------

pub fn apply_kql_uast_semantics<'a>(
    arena: &UastArena,
    root: NodeId,
    ctx: &SemanticFileContext<'a>,
    out: &mut UastExtractOutput<'a>,
) {
    let src = ctx.source;
    let file_id = ids::file_id(ctx.file_path);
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
        if let NodePayload::Annotation { name, arguments } = &node.payload
            && arena.slice_trimmed(*name, src) == "kql:query"
        {
            let (sl, el) = node.span.line_range_1based();
            let qid = format!("{file_id}:kql:{sl}");
            if seen_nodes.insert(qid.clone()) {
                out.parsed.add_node(
                    ExtractedNode::new(&qid, NodeKind::Query, ctx.file_name())
                        .with_path(ctx.file_path)
                        .with_file_path(ctx.file_path)
                        .with_language("kql")
                        .with_line_range(sl, el)
                        .with_prop("query_type", json!("kql")),
                );
            }
            add_edge_once(
                &mut out.parsed,
                &mut seen_edges,
                &file_id,
                &qid,
                RelationshipKind::Contains,
            );
            for &aid in arena.children_of(*arguments) {
                if let Some(an) = arena.get(aid)
                    && let NodePayload::LiteralExpression { value, .. } = &an.payload
                {
                    let tbl = arena.slice_trimmed(*value, src);
                    if tbl.is_empty() {
                        continue;
                    }
                    let tid = ids::table_id(tbl);
                    if seen_nodes.insert(tid.clone()) {
                        out.parsed.add_node(
                            ExtractedNode::new(&tid, NodeKind::Table, tbl)
                                .with_path(ctx.file_path)
                                .with_file_path(ctx.file_path)
                                .with_language("kql"),
                        );
                    }
                    add_edge_once(
                        &mut out.parsed,
                        &mut seen_edges,
                        &qid,
                        &tid,
                        RelationshipKind::ReadsFrom,
                    );
                }
            }
        }
        true
    });
}

// ---------------------------------------------------------------------------
// 10. HTTP Request Files (`http_file`)
// ---------------------------------------------------------------------------

pub fn apply_http_file_uast_semantics<'a>(
    arena: &UastArena,
    root: NodeId,
    ctx: &SemanticFileContext<'a>,
    out: &mut UastExtractOutput<'a>,
) {
    let src = ctx.source;
    let file_id = ids::file_id(ctx.file_path);

    arena.walk_preorder_pruning(root, |id| {
        let Some(node) = arena.get(id) else {
            return false;
        };
        if let NodePayload::FunctionDeclaration { annotations, .. } = &node.payload {
            for rargs in ann_args(arena, *annotations, src, "http_file:request") {
                if let (Some(&method), Some(&url)) = (rargs.first(), rargs.get(1))
                    && (url.starts_with("http://") || url.starts_with("https://"))
                {
                    let (sl, _) = node.span.start_pos_1based();
                    emit_external_service_call(
                        &mut out.parsed,
                        ctx.file_path,
                        &file_id,
                        url,
                        method,
                        url,
                        sl,
                    );
                }
            }
        }
        true
    });
}

// ---------------------------------------------------------------------------
// 11. Gherkin (`gherkin`) — structural Feature/Scenario nodes handled in L3
// ---------------------------------------------------------------------------

pub fn apply_gherkin_uast_semantics<'a>(
    _arena: &UastArena,
    _root: NodeId,
    _ctx: &SemanticFileContext<'a>,
    _out: &mut UastExtractOutput<'a>,
) {
}
