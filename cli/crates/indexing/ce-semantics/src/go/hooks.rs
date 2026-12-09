//! Strictly bounded UAST-only Go semantic hooks (`ce-semantics/src/go/hooks.rs`).
//!
//! Operates exclusively on `&UastArena` and `&mut UastExtractOutput` — zero `tree-sitter`.

use ce_ontology::{NodeKind, RelationshipKind};
use ce_uast::{NodeId, NodePayload, UastArena};
use rustc_hash::FxHashMap;

use crate::{
    ExtractedEdge, ExtractedNode, SemanticContext, SemanticFileContext, UastExtractOutput,
    UnresolvedRef, ids, promote_file_calls_to_module_init,
};

use super::libraries::apply_go_special_semantics;

#[inline]
fn is_go_test_function(name: &str) -> bool {
    (name.starts_with("Test") && name.len() > 4)
        || (name.starts_with("Benchmark") && name.len() > 9)
        || (name.starts_with("Fuzz") && name.len() > 4)
        || (name.starts_with("Example") && name.len() > 7)
}

/// Go UAST-only hook:
/// - Stamps `package` property on the `File` node and marks `import_kind = "import"`.
/// - Marks `Test*`/`Benchmark*`/`Fuzz*`/`Example*` functions with `is_test = true`, `test_framework = "go-test"`.
/// - Promotes `func main()` to an `EntryPoint` (`main-method`).
/// - Extracts `net/http` `HandleFunc`/`Handle` inbound routes (including Go 1.22 `"GET /..."` syntax).
/// - Extracts GORM `func (T) TableName() string { return "..." }` table persistence links.
/// - Extracts Go gRPC server methods (`func (s *Svc) Method(ctx context.Context, req *pb.*Request) (*pb.*Response, error)`).
/// - Applies Go-specific framework/library semantics (`apply_go_special_semantics`) and module-init call promotion.
pub fn apply_go_uast_semantics<'a>(
    arena: &UastArena,
    root: NodeId,
    ctx: &SemanticFileContext<'a>,
    out: &mut UastExtractOutput<'a>,
) {
    let file_id = ctx.file_id();
    let project_key = ctx.project_name.or(ctx.project_id).unwrap_or("default");

    if let Some(ref pkg) = out.file_namespace
        && let Some(file_node) = out.parsed.nodes.first_mut()
    {
        file_node.set_prop("package", pkg.as_str());
    }

    for uref in &mut out.parsed.unresolved_refs {
        if uref.from_id == file_id
            && uref.kind == RelationshipKind::DependsOn
            && !uref.properties.iter().any(|(k, _)| k == "import_kind")
        {
            uref.properties
                .push(("import_kind".to_owned(), serde_json::json!("import")));
        }
    }

    // Mark Go test functions (`Test*`, `Benchmark*`, `Fuzz*`, `Example*`).
    let mut main_fns: Vec<(String, u32, u32)> = Vec::new();
    let mut local_types: FxHashMap<String, String> = FxHashMap::default();
    let mut fn_id_by_name_line: FxHashMap<(String, u32), String> = FxHashMap::default();

    for node in &mut out.parsed.nodes {
        match node.kind {
            NodeKind::Type => {
                local_types
                    .entry(node.name.clone())
                    .or_insert_with(|| node.id.clone());
            }
            NodeKind::Function => {
                let sl = node
                    .prop("start_line")
                    .and_then(|v| v.as_u64())
                    .unwrap_or(1) as u32;
                let el = node
                    .prop("end_line")
                    .and_then(|v| v.as_u64())
                    .unwrap_or(sl as u64) as u32;
                fn_id_by_name_line.insert((node.name.clone(), sl), node.id.clone());

                if is_go_test_function(&node.name) {
                    node.set_prop("is_test", true);
                    node.set_prop("test_framework", "go-test");
                } else if !out.is_test
                    && node.name == "main"
                    && node.prop("is_method").and_then(|v| v.as_bool()) != Some(true)
                {
                    main_fns.push((node.id.clone(), sl, el));
                }
            }
            _ => {}
        }
    }

    // Promote `func main()` to EntryPoint
    for (fn_id, sl, el) in main_fns {
        let norm_fp = ctx.file_path.replace('\\', "/");
        let ep_label = norm_fp
            .rsplit_once('/')
            .map(|(dir, _)| dir.rsplit('/').next().unwrap_or(""))
            .filter(|seg| !seg.is_empty() && *seg != "." && *seg != "src")
            .unwrap_or("main");
        let ep_id = ids::entrypoint_id(project_key, "main-method", ep_label);
        out.parsed.add_node(
            ExtractedNode::new(&ep_id, NodeKind::EntryPoint, ep_label)
                .with_path(ctx.file_path)
                .with_file_path(ctx.file_path)
                .with_language("go")
                .with_prop("entry_type", "main-method")
                .with_line_range(sl, el),
        );
        out.parsed.add_edge(ExtractedEdge::new(
            &file_id,
            &ep_id,
            RelationshipKind::HasEntrypoint,
        ));
        out.parsed.add_edge(ExtractedEdge::new(
            &ep_id,
            &fn_id,
            RelationshipKind::ImplementedBy,
        ));
    }

    if !out.is_test {
        extract_go_uast_special_constructs(
            arena,
            root,
            ctx,
            project_key,
            &local_types,
            &fn_id_by_name_line,
            out,
        );
        extract_go_net_http_routes(ctx, project_key, out);

        let sem_ctx = SemanticContext {
            file_path: ctx.file_path,
            project_name: project_key,
            imports: &out.imports,
            project_packages: ctx.project_packages,
            is_test: out.is_test,
        };
        apply_go_special_semantics(&out.semantics.calls, &sem_ctx, &mut out.parsed);
    }

    promote_file_calls_to_module_init(
        &mut out.parsed,
        ctx.file_path,
        &file_id,
        "go",
        out.is_test,
        false,
    );
}

fn extract_go_uast_special_constructs<'a>(
    arena: &UastArena,
    root: NodeId,
    ctx: &SemanticFileContext<'a>,
    project_key: &str,
    local_types: &FxHashMap<String, String>,
    fn_id_by_name_line: &FxHashMap<(String, u32), String>,
    out: &mut UastExtractOutput<'a>,
) {
    let src = ctx.source;
    let file_id = ctx.file_id();

    arena.walk_preorder_pruning(root, |id| {
        let Some(node) = arena.get(id) else {
            return false;
        };
        let (sl, el) = node.span.line_range_1based();
        match &node.payload {
            NodePayload::FunctionDeclaration {
                name,
                receiver_type,
                parameters,
                return_type,
                body,
                ..
            } => {
                let fname = name.as_trimmed(src);
                let rtype = receiver_type.as_trimmed(src);

                // 1. GORM / Beego ORM `func (User) TableName() string { return "users" }`
                if fname == "TableName"
                    && !rtype.is_empty()
                    && let Some(body_id) = body
                    && let Some(tname) = find_returned_string_uast(arena, *body_id, src)
                {
                    let tid = ids::table_id(tname);
                    out.parsed.add_node(
                        ExtractedNode::new(&tid, NodeKind::Table, tname)
                            .with_path(ctx.file_path)
                            .with_file_path(ctx.file_path),
                    );
                    if let Some(type_id) = local_types.get(rtype) {
                        out.parsed.add_edge(ExtractedEdge::new(
                            type_id,
                            &tid,
                            RelationshipKind::PersistedIn,
                        ));
                    }
                }

                // 2. Go gRPC server methods
                if !rtype.is_empty()
                    && fname.chars().next().is_some_and(char::is_uppercase)
                    && !rtype.starts_with("Unimplemented")
                    && !rtype.ends_with("Client")
                {
                    let res_has_error = return_type.is_none_or(|rt| {
                        arena
                            .get(rt)
                            .is_some_and(|n| n.span.slice().as_trimmed(src).contains("error"))
                    });
                    if res_has_error
                        && let Some(svc_name) =
                            infer_go_grpc_service_from_uast(arena, *parameters, rtype, src)
                    {
                        let route = format!("/{svc_name}/{fname}");
                        let ep_name = format!("RPC:{route}");
                        let ep_id = ids::endpoint_id(project_key, "RPC", &route);
                        out.parsed.add_node(
                            ExtractedNode::new(&ep_id, NodeKind::Endpoint, &ep_name)
                                .with_path(ctx.file_path)
                                .with_file_path(ctx.file_path)
                                .with_language("go")
                                .with_line_range(sl, el)
                                .with_prop("http_method", "RPC")
                                .with_prop("route", route.as_str())
                                .with_prop("framework", "grpc")
                                .with_prop("protocol", "gRPC"),
                        );
                        let owner_fn_id = fn_id_by_name_line
                            .get(&(fname.to_owned(), sl))
                            .map(String::as_str)
                            .unwrap_or(&file_id);
                        out.parsed.add_edge(ExtractedEdge::new(
                            owner_fn_id,
                            &ep_id,
                            RelationshipKind::Exposes,
                        ));
                    }
                }
            }
            NodePayload::MemberDeclaration {
                name,
                initializer,
                annotations,
                ..
            } => {
                // Const topic literal (`const OrderTopic = "orders_topic"`)
                let mname = name.as_trimmed(src);
                if mname.to_ascii_lowercase().contains("topic")
                    && let Some(init_id) = initializer
                    && let Some(init_node) = arena.get(*init_id)
                    && let NodePayload::LiteralExpression { value, .. } = &init_node.payload
                {
                    let sv = value.as_trimmed(src).trim_matches(['"', '`']);
                    let low = sv.to_ascii_lowercase();
                    if !sv.is_empty() && (low.ends_with("_topic") || low.ends_with("-topic")) {
                        let tid = format!("ws:top:gcp:$sym:{}:{sl}:{sv}", ctx.file_path);
                        out.parsed.add_node(
                            ExtractedNode::new(&tid, NodeKind::Topic, sv)
                                .with_path(ctx.file_path)
                                .with_file_path(ctx.file_path)
                                .with_prop("broker", "gcp")
                                .with_prop("symbolic_topic_expr", sv)
                                .with_prop("is_go_const_literal", true),
                        );
                        out.parsed.add_edge(ExtractedEdge::new(
                            &file_id,
                            &tid,
                            RelationshipKind::Consumes,
                        ));
                    }
                }
                // Struct tag `event_type:"..."`
                for &aid in arena.children_of(*annotations) {
                    if let Some(an) = arena.get(aid)
                        && let NodePayload::Annotation { name: tag_slice, .. } = &an.payload
                    {
                        let raw_tag = tag_slice.as_trimmed(src);
                        if let Some(ev_type) = extract_go_event_type_tag(raw_tag) {
                            let tid = ids::topic_id("gcp", ev_type);
                            out.parsed.add_node(
                                ExtractedNode::new(&tid, NodeKind::Topic, ev_type)
                                    .with_path(ctx.file_path)
                                    .with_file_path(ctx.file_path)
                                    .with_prop("broker", "gcp"),
                            );
                            out.parsed.add_edge(ExtractedEdge::new(
                                &file_id,
                                &tid,
                                RelationshipKind::Consumes,
                            ));
                        }
                    }
                }
            }
            _ => {}
        }
        true
    });
}

fn extract_go_net_http_routes<'a>(
    ctx: &SemanticFileContext<'a>,
    project_key: &str,
    out: &mut UastExtractOutput<'a>,
) {
    let file_id = ctx.file_id();
    let mut new_nodes = Vec::new();
    let mut new_edges = Vec::new();
    let mut new_refs = Vec::new();

    for call in &out.semantics.calls {
        // Skip outbound http.Get/Post/Head/PostForm
        if call.receiver == "http" && !matches!(call.method, "Handle" | "HandleFunc") {
            continue;
        }
        if !matches!(call.method, "HandleFunc" | "Handle") {
            continue;
        }
        let Some(raw_route) = call
            .args
            .first()
            .and_then(|a| a.string_value.as_deref())
            .filter(|s| s.starts_with('/') || s.contains(" /"))
        else {
            continue;
        };

        // Go 1.22 net/http pattern: "GET /users/{id}"
        let (final_method, final_route) = if let Some((m, r)) = raw_route.split_once(' ') {
            if matches!(
                m,
                "GET" | "POST" | "PUT" | "DELETE" | "PATCH" | "HEAD" | "OPTIONS"
            ) && r.starts_with('/')
            {
                (m, r.trim())
            } else {
                ("ANY", raw_route)
            }
        } else {
            ("ANY", raw_route)
        };

        let ep_id = ids::endpoint_id(project_key, final_method, final_route);
        let ep_name = format!("{final_method}:{final_route}");
        new_nodes.push(
            ExtractedNode::new(&ep_id, NodeKind::Endpoint, ep_name)
                .with_path(ctx.file_path)
                .with_file_path(ctx.file_path)
                .with_language("go")
                .with_line_range(call.line, call.line)
                .with_prop("protocol", "REST")
                .with_prop("http_method", final_method)
                .with_prop("route", final_route),
        );
        new_edges.push(ExtractedEdge::new(
            &file_id,
            &ep_id,
            RelationshipKind::ExposesEndpoint,
        ));
        new_edges.push(ExtractedEdge::new(
            &call.enclosing_id,
            &ep_id,
            RelationshipKind::Exposes,
        ));
        if let Some(harg) = call.args.get(1) {
            let hname = harg.raw.trim();
            if !hname.is_empty() && !hname.starts_with("func") {
                let short = hname.rsplit('.').next().unwrap_or(hname);
                new_refs.push(
                    UnresolvedRef::new(&ep_id, short, RelationshipKind::ImplementedBy)
                        .with_line(call.line),
                );
            }
        }
    }

    for n in new_nodes {
        out.parsed.add_node(n);
    }
    for e in new_edges {
        out.parsed.add_edge(e);
    }
    for r in new_refs {
        out.parsed.add_unresolved(r);
    }
}

fn find_returned_string_uast<'a>(
    arena: &UastArena,
    body: NodeId,
    src: &'a str,
) -> Option<&'a str> {
    let mut found = None;
    arena.walk_preorder_pruning(body, |id| {
        if found.is_some() {
            return false;
        }
        if let Some(n) = arena.get(id)
            && let NodePayload::ReturnStatement {
                expression: Some(expr),
            } = &n.payload
            && let Some(en) = arena.get(*expr)
            && let NodePayload::LiteralExpression { value, .. } = &en.payload
        {
            let v = value.as_trimmed(src).trim_matches(['"', '`']);
            if !v.is_empty() {
                found = Some(v);
                return false;
            }
        }
        true
    });
    found
}

fn infer_go_grpc_service_from_uast(
    arena: &UastArena,
    params: ce_uast::NodeRange,
    receiver_type: &str,
    src: &str,
) -> Option<String> {
    let mut has_ctx = false;
    let mut has_grpc_req = false;
    for &pid in arena.children_of(params) {
        let Some(pnode) = arena.get(pid) else {
            continue;
        };
        if let NodePayload::ParameterDeclaration {
            type_ref: Some(tr_id),
            ..
        } = &pnode.payload
            && let Some(tn) = arena.get(*tr_id)
        {
            let t = tn.span.slice().as_trimmed(src);
            if t == "context.Context" {
                has_ctx = true;
            } else if t.ends_with("Request")
                || t.ends_with("Query")
                || t.ends_with("Empty")
                || t.ends_with("Server")
            {
                has_grpc_req = true;
            }
        }
    }
    if !has_ctx || !has_grpc_req {
        return None;
    }
    let stem = receiver_type
        .strip_suffix("Server")
        .or_else(|| receiver_type.strip_suffix("Handler"))
        .unwrap_or(receiver_type);
    if stem.is_empty() {
        return None;
    }
    let low = stem.to_ascii_lowercase();
    if low.ends_with("service") {
        Some(stem.to_owned())
    } else {
        Some(format!("{stem}Service"))
    }
}

fn extract_go_event_type_tag(raw: &str) -> Option<&str> {
    let idx = raw.find("event_type:\"")?;
    let after = &raw[idx + "event_type:\"".len()..];
    let end = after.find('"')?;
    let val = after[..end].trim();
    (!val.is_empty()).then_some(val)
}
