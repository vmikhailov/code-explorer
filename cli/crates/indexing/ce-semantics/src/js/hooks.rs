//! Strictly bounded UAST-only JS/TS/SFC semantic hooks (`ce-semantics/src/js/hooks.rs`).
//!
//! Operates exclusively on `&UastArena` and `&mut UastExtractOutput` — zero `tree-sitter`.

use ce_ontology::{NodeKind, RelationshipKind};
use ce_uast::{
    CollectionSyntaxKind, NodeId, NodePayload, SyntaxModifiers, UastArena,
};
use rustc_hash::{FxHashMap, FxHashSet};
use serde_json::json;

use crate::{
    ExtractedEdge, ExtractedNode, SemanticFileContext, UastExtractOutput, UnresolvedRef,
    emit_external_service_call, ids, normalize_http_route,
};

/// TypeScript / JavaScript UAST-only semantic hook:
/// - NestJS / Routing-Controllers HTTP, WebSocket, GraphQL, and gRPC decorator routes
/// - TypeORM / Sequelize `@Entity`/`@ViewEntity`/`@Table` mappings -> `Table` + `PersistedIn`
/// - `NestFactory.create*` -> `EntryPoint`
/// - Cloudflare Workers `export default { fetch, queue, scheduled, email, tail }` -> `EntryPoint`
///   and `env.<BINDING>.fetch(...)` service bindings
/// - Next.js App Router (`app/.../route.ts`) and Pages API (`pages/api/...`) handlers -> `Endpoint`
/// - JSX/TSX `UiElement` PascalCase component rendering (`Renders`)
pub fn apply_ts_uast_semantics<'a>(
    arena: &UastArena,
    root: NodeId,
    ctx: &SemanticFileContext<'a>,
    out: &mut UastExtractOutput<'a>,
) {
    if out.is_test {
        return;
    }

    let file_id = ctx.file_id();
    let project_name = ctx.project_name.unwrap_or("default");

    let mut seen_nodes: FxHashSet<String> = out.parsed.nodes.iter().map(|n| n.id.clone()).collect();
    let mut seen_refs: FxHashSet<(String, String, RelationshipKind)> = out
        .parsed
        .unresolved_refs
        .iter()
        .map(|r| (r.from_id.clone(), r.target_name.clone(), r.kind))
        .collect();

    apply_ts_decorator_semantics(ctx, project_name, &file_id, out, &mut seen_nodes);
    apply_ts_call_semantics(ctx, project_name, &file_id, out, &mut seen_nodes);
    apply_cloudflare_default_export(arena, root, ctx, project_name, &file_id, out, &mut seen_nodes);
    apply_nextjs_route_handlers(ctx, project_name, &file_id, out, &mut seen_nodes);
    apply_jsx_ui_renders(arena, root, ctx, &file_id, out, &mut seen_refs);
}

/// Vue / Svelte / Astro SFC UAST-only semantic hook:
/// - Emits SFC component `Type` node (`type_kind = "component"`, `framework = "vue"|"svelte"|"astro"`)
/// - Emits `Renders` unresolved refs from template `UiElement` nodes
/// - Applies TypeScript/JavaScript UAST semantics to spliced `<script>` blocks
pub fn apply_sfc_uast_semantics<'a>(
    arena: &UastArena,
    root: NodeId,
    ctx: &SemanticFileContext<'a>,
    out: &mut UastExtractOutput<'a>,
) {
    let src = ctx.source;
    let file_id = ctx.file_id();
    let framework = sfc_framework_from_path(ctx.file_path);
    let comp_name = component_name_from_path(ctx.file_path);
    let comp_id = ids::type_id(ctx.file_path, &comp_name);

    let mut seen_nodes: FxHashSet<String> = out.parsed.nodes.iter().map(|n| n.id.clone()).collect();
    let mut seen_refs: FxHashSet<(String, RelationshipKind)> = out
        .parsed
        .unresolved_refs
        .iter()
        .map(|r| (r.target_name.clone(), r.kind))
        .collect();

    if seen_nodes.insert(comp_id.clone()) {
        let total_lines = src.lines().count().max(1) as u32;
        out.parsed.add_node(
            ExtractedNode::new(&comp_id, NodeKind::Type, &comp_name)
                .with_path(ctx.file_path)
                .with_file_path(ctx.file_path)
                .with_language(framework)
                .with_symbol(&comp_name)
                .with_line_range(1, total_lines)
                .with_prop("type_kind", json!("component"))
                .with_prop("framework", json!(framework))
                .with_prop("is_test", out.is_test),
        );
        out.parsed.add_edge(ExtractedEdge::new(
            &file_id,
            &comp_id,
            RelationshipKind::Contains,
        ));
    }

    arena.walk_preorder_pruning(root, |id| {
        if let Some(node) = arena.get(id)
            && let NodePayload::UiElement { tag_name, .. } = &node.payload
        {
            let tag = arena.slice_trimmed(*tag_name, src);
            if !tag.is_empty()
                && tag != comp_name
                && seen_refs.insert((tag.to_owned(), RelationshipKind::Renders))
            {
                let (line_no, _) = node.span.start_pos_1based();
                out.parsed.add_unresolved(
                    UnresolvedRef::new(&comp_id, tag, RelationshipKind::Renders)
                        .with_line(line_no),
                );
            }
        }
        true
    });

    apply_ts_uast_semantics(arena, root, ctx, out);
}

fn apply_ts_decorator_semantics<'a>(
    ctx: &SemanticFileContext<'a>,
    project_name: &str,
    file_id: &str,
    out: &mut UastExtractOutput<'a>,
    seen_nodes: &mut FxHashSet<String>,
) {
    let decorators = &out.semantics.decorators;
    if decorators.is_empty() {
        return;
    }

    let has_graphql = out.imports.iter().any(|i| {
        let low = i.to_ascii_lowercase();
        low.contains("graphql") || low.contains("@apollo/server")
    });
    let is_routing_controllers = out
        .imports
        .iter()
        .any(|i| i.to_ascii_lowercase().contains("routing-controllers"));

    let mut class_prefixes: FxHashMap<&str, String> = FxHashMap::default();
    let mut fallback_prefix: Option<String> = None;

    for dec in decorators {
        let short = short_name(dec.name);
        if matches!(short, "Controller" | "JsonController")
            && let Some(p) = first_string_arg(&dec.args)
        {
            if !dec.target_id.is_empty() {
                class_prefixes.insert(dec.target_id.as_str(), p.clone());
            }
            if fallback_prefix.is_none() {
                fallback_prefix = Some(p);
            }
        }
    }

    let route_framework = if is_routing_controllers {
        "routing-controllers"
    } else {
        "nestjs"
    };

    for dec in decorators {
        let short = short_name(dec.name);
        match short {
            "Get" | "Post" | "Put" | "Delete" | "Patch" | "All" | "Head" | "Options" => {
                let http_method = short.to_ascii_uppercase();
                let method_route = first_string_arg(&dec.args).unwrap_or_default();
                let prefix = if !dec.class_route_prefix.is_empty() {
                    dec.class_route_prefix.as_str()
                } else {
                    class_prefixes
                        .get(dec.owner_id.as_str())
                        .map(String::as_str)
                        .or(fallback_prefix.as_deref())
                        .unwrap_or("")
                };
                let route = normalize_http_route(prefix, &method_route);
                let ep_id = ids::endpoint_id(project_name, &http_method, &route);
                if seen_nodes.insert(ep_id.clone()) {
                    out.parsed.add_node(
                        ExtractedNode::new(&ep_id, NodeKind::Endpoint, format!("{http_method}:{route}"))
                            .with_path(ctx.file_path)
                            .with_file_path(ctx.file_path)
                            .with_prop("http_method", json!(http_method))
                            .with_prop("route", json!(route))
                            .with_prop("framework", json!(route_framework))
                            .with_prop("handler", json!(dec.target_name))
                            .with_line_range(dec.line, dec.line),
                    );
                }
                out.parsed
                    .add_edge(ExtractedEdge::new(file_id, &ep_id, RelationshipKind::Exposes));
                if !dec.target_id.is_empty() {
                    out.parsed.add_edge(ExtractedEdge::new(
                        &dec.target_id,
                        &ep_id,
                        RelationshipKind::Exposes,
                    ));
                    out.parsed.add_edge(ExtractedEdge::new(
                        &ep_id,
                        &dec.target_id,
                        RelationshipKind::Triggers,
                    ));
                }
            }
            "SubscribeMessage" => {
                let ev = first_string_arg(&dec.args).unwrap_or_else(|| dec.target_name.clone());
                let route = ev.trim_start_matches('/').to_owned();
                let ep_id = ids::endpoint_id(project_name, "WS", &route);
                if seen_nodes.insert(ep_id.clone()) {
                    out.parsed.add_node(
                        ExtractedNode::new(&ep_id, NodeKind::Endpoint, format!("WS:{route}"))
                            .with_path(ctx.file_path)
                            .with_file_path(ctx.file_path)
                            .with_prop("http_method", json!("WS"))
                            .with_prop("protocol", json!("WS"))
                            .with_prop("route", json!(route))
                            .with_prop("framework", json!("nestjs"))
                            .with_prop("handler", json!(dec.target_name))
                            .with_line_range(dec.line, dec.line),
                    );
                }
                out.parsed
                    .add_edge(ExtractedEdge::new(file_id, &ep_id, RelationshipKind::Exposes));
            }
            "Query" | "Mutation" | "Subscription" if has_graphql => {
                let op = short.to_ascii_uppercase();
                let field = first_string_arg(&dec.args).unwrap_or_else(|| dec.target_name.clone());
                let route = format!("/{}", field.trim_start_matches('/'));
                let ep_id = ids::endpoint_id(project_name, &op, &route);
                if seen_nodes.insert(ep_id.clone()) {
                    out.parsed.add_node(
                        ExtractedNode::new(&ep_id, NodeKind::Endpoint, format!("{op} {route}"))
                            .with_path(ctx.file_path)
                            .with_file_path(ctx.file_path)
                            .with_prop("http_method", json!(op))
                            .with_prop("protocol", json!("GraphQL"))
                            .with_prop("route", json!(route))
                            .with_prop("framework", json!("nestjs-graphql"))
                            .with_line_range(dec.line, dec.line),
                    );
                }
                out.parsed
                    .add_edge(ExtractedEdge::new(file_id, &ep_id, RelationshipKind::Exposes));
            }
            "GrpcMethod" | "GrpcStreamMethod" => {
                let svc = first_string_arg(&dec.args).unwrap_or_else(|| dec.target_name.clone());
                let method = dec
                    .args
                    .get(1)
                    .and_then(|a| a.string_value.clone())
                    .unwrap_or_else(|| dec.target_name.clone());
                let route = format!("/{svc}/{method}");
                let ep_id = ids::endpoint_id(project_name, "RPC", &route);
                if seen_nodes.insert(ep_id.clone()) {
                    out.parsed.add_node(
                        ExtractedNode::new(&ep_id, NodeKind::Endpoint, format!("RPC {route}"))
                            .with_path(ctx.file_path)
                            .with_file_path(ctx.file_path)
                            .with_prop("http_method", json!("RPC"))
                            .with_prop("protocol", json!("gRPC"))
                            .with_prop("route", json!(route))
                            .with_prop("framework", json!("nestjs-grpc"))
                            .with_line_range(dec.line, dec.line),
                    );
                }
                out.parsed
                    .add_edge(ExtractedEdge::new(file_id, &ep_id, RelationshipKind::Exposes));
            }
            "Entity" | "ViewEntity" | "Table" if dec.is_type_level => {
                let table = first_string_arg(&dec.args)
                    .unwrap_or_else(|| to_snake_case(&dec.target_name));
                if !table.is_empty() {
                    let tid = ids::table_id(&table);
                    if seen_nodes.insert(tid.clone()) {
                        out.parsed.add_node(
                            ExtractedNode::new(&tid, NodeKind::Table, &table)
                                .with_path(ctx.file_path)
                                .with_file_path(ctx.file_path)
                                .with_line_range(dec.line, dec.line)
                                .with_prop("model_class", dec.target_name.as_str()),
                        );
                    }
                    if !dec.target_id.is_empty() {
                        out.parsed.add_edge(ExtractedEdge::new(
                            &dec.target_id,
                            &tid,
                            RelationshipKind::PersistedIn,
                        ));
                    }
                }
            }
            _ => {}
        }
    }
}

fn apply_ts_call_semantics<'a>(
    ctx: &SemanticFileContext<'a>,
    project_name: &str,
    file_id: &str,
    out: &mut UastExtractOutput<'a>,
    seen_nodes: &mut FxHashSet<String>,
) {
    for call in &out.semantics.calls {
        if call.receiver == "NestFactory"
            && matches!(
                call.method,
                "create" | "createMicroservice" | "createApplicationContext"
            )
        {
            let eid = ids::entrypoint_id(project_name, "Nest", "Bootstrap");
            if seen_nodes.insert(eid.clone()) {
                out.parsed.add_node(
                    ExtractedNode::new(&eid, NodeKind::EntryPoint, "Bootstrap")
                        .with_path(ctx.file_path)
                        .with_file_path(ctx.file_path)
                        .with_prop("entrypoint_kind", json!("nestjs_bootstrap"))
                        .with_prop("framework", json!("nestjs"))
                        .with_prop("bootstrap_method", json!(call.method))
                        .with_line_range(call.line, call.line),
                );
            }
            out.parsed.add_edge(ExtractedEdge::new(
                file_id,
                &eid,
                RelationshipKind::HasEntrypoint,
            ));
            if call.enclosing_id != file_id {
                out.parsed.add_edge(ExtractedEdge::new(
                    &eid,
                    &call.enclosing_id,
                    RelationshipKind::ImplementedBy,
                ));
            }
        } else if call.method == "fetch"
            && let Some(binding) = extract_cf_service_binding(call.receiver)
        {
            let url = call
                .args
                .first()
                .and_then(|a| a.string_value.as_deref())
                .unwrap_or("");
            emit_external_service_call(
                &mut out.parsed,
                ctx.file_path,
                &call.enclosing_id,
                binding,
                "cloudflare-service-binding",
                url,
                call.line,
            );
        }
    }
}

fn apply_cloudflare_default_export<'a>(
    arena: &UastArena,
    root: NodeId,
    ctx: &SemanticFileContext<'a>,
    project_name: &str,
    file_id: &str,
    out: &mut UastExtractOutput<'a>,
    seen_nodes: &mut FxHashSet<String>,
) {
    let src = ctx.source;
    let Some(doc) = arena.get(root) else {
        return;
    };
    let NodePayload::Document { children } = &doc.payload else {
        return;
    };

    for &cid in arena.children_of(*children) {
        let Some(node) = arena.get(cid) else {
            continue;
        };
        let NodePayload::ImportDeclaration {
            modifiers,
            is_reexport: true,
            specifiers,
            ..
        } = &node.payload
        else {
            continue;
        };
        if !modifiers.contains(SyntaxModifiers::DEFAULT) {
            continue;
        }
        for &sid in arena.children_of(*specifiers) {
            let Some(obj_id) = unwrap_to_object_collection(arena, sid) else {
                continue;
            };
            let Some(obj) = arena.get(obj_id) else {
                continue;
            };
            let NodePayload::CollectionExpression {
                kind: CollectionSyntaxKind::Object,
                elements,
            } = &obj.payload
            else {
                continue;
            };
            for &eid in arena.children_of(*elements) {
                let Some(en) = arena.get(eid) else {
                    continue;
                };
                let hname = match &en.payload {
                    NodePayload::FunctionDeclaration { name, .. } => {
                        arena.slice_trimmed(*name, src)
                    }
                    NodePayload::KeyValueExpression { key, .. } => {
                        arena.slice_trimmed(*key, src).trim_matches(['"', '\''])
                    }
                    _ => "",
                };
                let entry_kind = match hname {
                    "fetch" => Some("cf_worker_fetch"),
                    "queue" => Some("cf_worker_queue"),
                    "scheduled" => Some("cf_worker_scheduled"),
                    "email" => Some("cf_worker_email"),
                    "tail" => Some("cf_worker_tail"),
                    _ => None,
                };
                if let Some(ekind) = entry_kind {
                    let (sl, el) = en.span.line_range_1based();
                    let ep_id = ids::entrypoint_id(project_name, ekind, hname);
                    if seen_nodes.insert(ep_id.clone()) {
                        out.parsed.add_node(
                            ExtractedNode::new(
                                &ep_id,
                                NodeKind::EntryPoint,
                                format!("CloudflareWorker:{hname}"),
                            )
                            .with_path(ctx.file_path)
                            .with_file_path(ctx.file_path)
                            .with_line_range(sl, el)
                            .with_prop("entrypoint_kind", json!(ekind))
                            .with_prop("handler", json!(hname))
                            .with_prop("framework", json!("cloudflare-workers")),
                        );
                    }
                    out.parsed.add_edge(ExtractedEdge::new(
                        file_id,
                        &ep_id,
                        RelationshipKind::HasEntrypoint,
                    ));
                }
            }
        }
    }
}

fn unwrap_to_object_collection(arena: &UastArena, mut id: NodeId) -> Option<NodeId> {
    for _ in 0..4 {
        let node = arena.get(id)?;
        match &node.payload {
            NodePayload::CollectionExpression {
                kind: CollectionSyntaxKind::Object,
                ..
            } => return Some(id),
            NodePayload::TypeCastExpression {
                expression: Some(inner),
                ..
            }
            | NodePayload::ParenthesizedExpression {
                expression: Some(inner),
            } => {
                id = *inner;
            }
            _ => return None,
        }
    }
    None
}

fn apply_nextjs_route_handlers<'a>(
    ctx: &SemanticFileContext<'a>,
    project_name: &str,
    file_id: &str,
    out: &mut UastExtractOutput<'a>,
    seen_nodes: &mut FxHashSet<String>,
) {
    let Some(route) = extract_nextjs_route_from_path(ctx.file_path) else {
        return;
    };

    let handlers: Vec<(String, String, u32)> = out
        .parsed
        .nodes
        .iter()
        .filter(|n| n.kind == NodeKind::Function)
        .filter_map(|n| {
            let method = match n.name.as_str() {
                "GET" | "POST" | "PUT" | "DELETE" | "PATCH" | "HEAD" | "OPTIONS" => {
                    n.name.as_str()
                }
                s if s.eq_ignore_ascii_case("handler") => "API",
                _ => return None,
            };
            let sl = n
                .prop("start_line")
                .and_then(|v| v.as_u64())
                .unwrap_or(1) as u32;
            Some((n.id.clone(), method.to_owned(), sl))
        })
        .collect();

    for (fn_id, http_method, sl) in handlers {
        let ep_id = ids::endpoint_id(project_name, &http_method, &route);
        if seen_nodes.insert(ep_id.clone()) {
            out.parsed.add_node(
                ExtractedNode::new(&ep_id, NodeKind::Endpoint, format!("{http_method}:{route}"))
                    .with_path(ctx.file_path)
                    .with_file_path(ctx.file_path)
                    .with_line_range(sl, sl)
                    .with_prop("http_method", json!(http_method))
                    .with_prop("route", json!(route))
                    .with_prop("framework", json!("nextjs")),
            );
        }
        out.parsed
            .add_edge(ExtractedEdge::new(file_id, &ep_id, RelationshipKind::Exposes));
        out.parsed.add_edge(ExtractedEdge::new(
            &ep_id,
            &fn_id,
            RelationshipKind::Triggers,
        ));
    }
}

fn apply_jsx_ui_renders<'a>(
    arena: &UastArena,
    root: NodeId,
    ctx: &SemanticFileContext<'a>,
    file_id: &str,
    out: &mut UastExtractOutput<'a>,
    seen_refs: &mut FxHashSet<(String, String, RelationshipKind)>,
) {
    let src = ctx.source;
    arena.walk_preorder_pruning(root, |id| {
        if let Some(node) = arena.get(id)
            && let NodePayload::UiElement { tag_name, .. } = &node.payload
        {
            let tag = arena.slice_trimmed(*tag_name, src);
            if tag.bytes().next().is_some_and(|b| b.is_ascii_uppercase())
                && seen_refs.insert((
                    file_id.to_owned(),
                    tag.to_owned(),
                    RelationshipKind::Renders,
                ))
            {
                let (line_no, _) = node.span.start_pos_1based();
                out.parsed.add_unresolved(
                    UnresolvedRef::new(file_id, tag, RelationshipKind::Renders).with_line(line_no),
                );
            }
        }
        true
    });
}

fn extract_nextjs_route_from_path(file_path: &str) -> Option<String> {
    let norm = file_path.replace('\\', "/");
    let lower = norm.to_ascii_lowercase();
    if let Some(idx) = lower.find("/app/") {
        let rest = &norm[idx + 5..];
        let fname = rest.rsplit('/').next().unwrap_or(rest).to_ascii_lowercase();
        if matches!(fname.as_str(), "route.ts" | "route.tsx" | "route.js" | "route.jsx") {
            let dir = rest.rsplit_once('/').map(|(d, _)| d).unwrap_or("");
            let segs: Vec<&str> = dir
                .split('/')
                .filter(|s| !s.is_empty() && !(s.starts_with('(') && s.ends_with(')')))
                .collect();
            return Some(format!("/{}", segs.join("/")));
        }
    }
    if let Some(idx) = lower.find("/pages/api/") {
        let rest = &norm[idx + 7..];
        let without_ext = rest.rsplit_once('.').map(|(p, _)| p).unwrap_or(rest);
        let cleaned = without_ext
            .strip_suffix("/index")
            .unwrap_or(without_ext);
        return Some(format!("/{cleaned}"));
    }
    None
}

fn extract_cf_service_binding(recv: &str) -> Option<&str> {
    let rest = recv
        .strip_prefix("env.")
        .or_else(|| recv.strip_prefix("this.env."))
        .or_else(|| recv.strip_prefix("c.env."))?;
    let binding = rest.split('.').next()?.trim();
    if !binding.is_empty() && binding.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_') {
        Some(binding)
    } else {
        None
    }
}

fn short_name(name: &str) -> &str {
    name.rsplit('.').next().unwrap_or(name).trim()
}

fn first_string_arg(args: &[crate::CallArg<'_>]) -> Option<String> {
    args.first()
        .and_then(|a| a.string_value.clone())
        .filter(|s| !s.is_empty())
}

fn sfc_framework_from_path(path: &str) -> &'static str {
    let low = path.to_ascii_lowercase();
    if low.ends_with(".svelte") {
        "svelte"
    } else if low.ends_with(".astro") {
        "astro"
    } else {
        "vue"
    }
}

fn component_name_from_path(file_path: &str) -> String {
    let fname = file_path.rsplit(['/', '\\']).next().unwrap_or(file_path);
    let stem = fname.split('.').next().unwrap_or(fname);
    let mut out = String::with_capacity(stem.len());
    for part in stem.split(['-', '_']) {
        let mut chars = part.chars();
        if let Some(first) = chars.next() {
            out.extend(first.to_uppercase());
            out.push_str(chars.as_str());
        }
    }
    if out.is_empty() {
        stem.to_owned()
    } else {
        out
    }
}

fn to_snake_case(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 4);
    for (idx, ch) in s.chars().enumerate() {
        if ch.is_ascii_uppercase() {
            if idx > 0 {
                out.push('_');
            }
            out.push(ch.to_ascii_lowercase());
        } else {
            out.push(ch);
        }
    }
    out
}
