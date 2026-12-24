//! Strictly bounded UAST-only Go semantic hooks (`ce-semantics/src/go/hooks.rs`).
//!
//! Operates exclusively on `&UastArena` and `&mut UastExtractOutput` — zero `tree-sitter`.

use ce_ontology::{NodeKind, RelationshipKind};
use ce_uast::{NodeId, NodePayload, TypeSyntaxKind, UastArena};
use rustc_hash::{FxHashMap, FxHashSet};

use crate::uast_extractor::arg_collector::UastValueEnv;
use crate::{
    ExtractedEdge, ExtractedNode, SemanticContext, SemanticFileContext, UastExtractOutput,
    UnresolvedRef, emit_external_service_call, ids, normalize_http_route,
    promote_file_calls_to_module_init,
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

    for m in &out.semantics.methods {
        if !m.method_name.is_empty() && !m.method_id.is_empty() {
            fn_id_by_name_line
                .entry((m.method_name.to_owned(), m.line))
                .or_insert_with(|| m.method_id.clone());
        }
    }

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
        extract_go_group_routes_and_kafka(
            arena,
            root,
            ctx,
            project_key,
            &fn_id_by_name_line,
            out,
        );
        extract_go_net_http_routes(ctx, project_key, out);
        extract_go_http_outbound_calls(arena, root, ctx, &fn_id_by_name_line, out);
        extract_go_sql_driver_databases(ctx, out);

        let sem_ctx = SemanticContext {
            file_path: ctx.file_path,
            project_name: project_key,
            imports: &out.imports,
            project_packages: ctx.project_packages,
            produced_packages: &[],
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

    // Collect gRPC service interfaces and their method -> service mappings.
    let mut iface_method_to_svc: FxHashMap<String, String> = FxHashMap::default();
    let mut file_grpc_services: Vec<String> = Vec::new();
    let mut var_types: FxHashMap<String, String> = FxHashMap::default();
    for m in &out.semantics.member_types {
        if !m.member_name.is_empty() && !m.type_raw.is_empty() {
            var_types
                .entry(m.member_name.to_owned())
                .or_insert_with(|| m.type_raw.to_owned());
        }
    }
    let has_dapr_sdk = out
        .imports
        .iter()
        .chain(ctx.project_packages.iter())
        .any(|i| i.contains("github.com/dapr/go-sdk"));
    let has_dapr_endpoints = out
        .imports
        .iter()
        .chain(ctx.project_packages.iter())
        .any(|i| i.contains("github.com/dapr/dapr/pkg/api/http/endpoints"));
    let has_grpc_gw = out
        .imports
        .iter()
        .chain(ctx.project_packages.iter())
        .any(|i| i.contains("grpc-gateway"))
        || ctx.file_path.ends_with(".pb.gw.go");
    let has_gcp_pubsub = out
        .imports
        .iter()
        .chain(ctx.project_packages.iter())
        .any(|i| i.contains("cloud.google.com/go/pubsub"));

    // Pre-pass: collect gRPC service interfaces, grpc-gateway runtime.NewPattern variables,
    // constant strings, and GCP PubSub topic/subscription receiver variables.
    let mut gw_patterns: FxHashMap<String, (String, String, String)> = FxHashMap::default();
    let mut const_strings: FxHashMap<String, String> = FxHashMap::default();
    let mut pubsub_topic_vars: FxHashMap<String, String> = FxHashMap::default();
    let mut pubsub_sub_vars: FxHashMap<String, String> = FxHashMap::default();
    arena.walk_preorder_pruning(root, |id| {
        let Some(node) = arena.get(id) else {
            return false;
        };
        match &node.payload {
            NodePayload::TypeDeclaration {
                kind: TypeSyntaxKind::Interface,
                name,
                members,
                ..
            } => {
                let iname = name.as_trimmed(src);
                if iname.ends_with("Server")
                    && !iname.starts_with("Unimplemented")
                    && !iname.starts_with("Unsafe")
                {
                    let svc = if let Some((prefix, _)) = iname.split_once('_') {
                        normalize_grpc_service_name(prefix)
                    } else {
                        normalize_grpc_service_name(iname)
                    };
                    if let Some(svc_name) = svc {
                        if !file_grpc_services.contains(&svc_name) {
                            file_grpc_services.push(svc_name.clone());
                        }
                        for &mid in arena.children_of(*members) {
                            if let Some(mn) = arena.get(mid)
                                && let NodePayload::FunctionDeclaration { name: mname, .. } =
                                    &mn.payload
                            {
                                let m = mname.as_trimmed(src);
                                if !m.is_empty() {
                                    iface_method_to_svc.insert(m.to_owned(), svc_name.clone());
                                }
                            }
                        }
                    }
                }
            }
            NodePayload::VariableDeclaration {
                name,
                type_ref,
                initializer,
                ..
            } => {
                let vname = name.as_trimmed(src);
                if let Some(tr) = type_ref
                    && let Some(tn) = arena.get(*tr)
                {
                    let tr_str = tn.span.slice().as_trimmed(src);
                    if !vname.is_empty() && !tr_str.is_empty() {
                        var_types.entry(vname.to_owned()).or_insert_with(|| tr_str.to_owned());
                    }
                }
                if !vname.is_empty()
                    && let Some(init_id) = initializer
                    && let Some(init_node) = arena.get(*init_id)
                {
                    if let NodePayload::LiteralExpression { value, .. } = &init_node.payload {
                        let lit = value.as_trimmed(src).trim_matches(['"', '`']);
                        if !lit.is_empty() {
                            const_strings.insert(vname.to_owned(), lit.to_owned());
                        }
                    } else if has_gcp_pubsub
                        && let Some((kind_tag, target_str)) =
                            extract_go_pubsub_var_init(arena, *init_id, &const_strings, src)
                    {
                        if kind_tag == "topic" {
                            pubsub_topic_vars.insert(vname.to_owned(), target_str);
                        } else if kind_tag == "sub" {
                            pubsub_sub_vars.insert(vname.to_owned(), target_str);
                        }
                    }
                }
                if has_grpc_gw
                    && vname.starts_with("pattern_")
                    && let Some(init_id) = initializer
                    && let Some(route) = extract_grpc_gateway_pattern_route(arena, *init_id, src)
                    && let Some((svc, meth)) = parse_grpc_gw_pattern_var_name(vname)
                {
                    gw_patterns.insert(vname.to_owned(), (route, svc, meth));
                }
            }
            NodePayload::MemberDeclaration {
                name, initializer, ..
            } => {
                let mname = name.as_trimmed(src);
                if !mname.is_empty()
                    && let Some(init_id) = initializer
                    && let Some(init_node) = arena.get(*init_id)
                    && let NodePayload::LiteralExpression { value, .. } = &init_node.payload
                {
                    let lit = value.as_trimmed(src).trim_matches(['"', '`']);
                    if !lit.is_empty() {
                        const_strings.insert(mname.to_owned(), lit.to_owned());
                    }
                }
            }
            _ => {}
        }
        true
    });

    let has_grpc_context = !file_grpc_services.is_empty()
        || !iface_method_to_svc.is_empty()
        || out.imports.iter().chain(ctx.project_packages.iter()).any(|i| {
            i.contains("google.golang.org/grpc")
                || i.contains("connectrpc.com/connect")
                || i.contains("github.com/bufbuild/connect-go")
        });

    let mut current_fn: Option<(u32, String)> = None;
    let mut emitted_gw_eps: FxHashSet<String> = FxHashSet::default();
    let mut emitted_cqrs: FxHashSet<(String, String)> = FxHashSet::default();

    arena.walk_preorder_pruning(root, |id| {
        let Some(node) = arena.get(id) else {
            return false;
        };
        let (sl, el) = node.span.line_range_1based();
        if let Some((fn_end, _)) = &current_fn
            && sl > *fn_end
        {
            current_fn = None;
        }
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
                current_fn = fn_id_by_name_line
                    .get(&(fname.to_owned(), sl))
                    .map(|fid| (el, fid.clone()));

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

                // 2. Dapr declarative endpoints table `Endpoints() []endpoints.Endpoint`
                if has_dapr_endpoints
                    && fname == "Endpoints"
                    && let Some(body_id) = body
                {
                    let owner_fn_id = fn_id_by_name_line
                        .get(&(fname.to_owned(), sl))
                        .map(String::as_str)
                        .unwrap_or(&file_id);
                    extract_dapr_declarative_endpoints(
                        arena,
                        *body_id,
                        src,
                        ctx.file_path,
                        project_key,
                        &file_id,
                        owner_fn_id,
                        out,
                    );
                }

                // 3. Go gRPC server methods (gated on gRPC/protobuf imports or service registrations)
                if has_grpc_context
                    && !rtype.is_empty()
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
                        && let Some(svc_name) = infer_go_grpc_service_from_uast(
                            arena,
                            *parameters,
                            rtype,
                            fname,
                            &iface_method_to_svc,
                            &file_grpc_services,
                            src,
                        )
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

                // 4. Go CQRS handler methods (`Handle`, `Execute`, `Consume`, `Handle*`)
                if fname == "Handle"
                    || fname == "Execute"
                    || fname == "Consume"
                    || fname.starts_with("Handle")
                {
                    let owner_fn_id = fn_id_by_name_line
                        .get(&(fname.to_owned(), sl))
                        .map(String::as_str)
                        .unwrap_or(&file_id);
                    for &pid in arena.children_of(*parameters) {
                        let Some(pn) = arena.get(pid) else {
                            continue;
                        };
                        if matches!(
                            pn.payload,
                            NodePayload::ParameterDeclaration {
                                passing_mode: ce_uast::ParameterPassingMode::Receiver,
                                ..
                            }
                        ) {
                            continue;
                        }
                        let raw_ty = match &pn.payload {
                            NodePayload::ParameterDeclaration { type_ref: Some(tr), .. } => {
                                arena.get(*tr).map(|tn| tn.span.slice().as_trimmed(src)).unwrap_or("")
                            }
                            _ => pn
                                .span
                                .slice()
                                .as_trimmed(src)
                                .split_whitespace()
                                .last()
                                .unwrap_or(""),
                        };
                        let clean_ty = raw_ty
                            .trim_start_matches('*')
                            .trim_start_matches("[]")
                            .rsplit('.')
                            .next()
                            .unwrap_or(raw_ty)
                            .trim();
                        let cqrs_role = if clean_ty.ends_with("Query") && clean_ty.len() > "Query".len() {
                            Some(("query", RelationshipKind::HandlesQuery))
                        } else if clean_ty.ends_with("Command") && clean_ty.len() > "Command".len() {
                            Some(("command", RelationshipKind::HandlesCommand))
                        } else if clean_ty.ends_with("Event") && clean_ty.len() > "Event".len() {
                            Some(("event", RelationshipKind::HandlesEvent))
                        } else {
                            None
                        };
                        if let Some((role, rel)) = cqrs_role
                            && emitted_cqrs.insert((owner_fn_id.to_owned(), clean_ty.to_owned()))
                        {
                            let msg_id = format!("ws:msg:{clean_ty}");
                            out.parsed.add_node(
                                ExtractedNode::new(&msg_id, NodeKind::Message, clean_ty)
                                    .with_path(ctx.file_path)
                                    .with_file_path(ctx.file_path)
                                    .with_language("go")
                                    .with_prop("role", role)
                                    .with_prop("type_name", clean_ty),
                            );
                            out.parsed.add_edge(ExtractedEdge::new(owner_fn_id, &msg_id, rel));
                        }
                    }
                }
            }
            NodePayload::CollectionExpression { elements, .. } => {
                if has_dapr_sdk
                    && let Some(topic) = extract_collection_kv_string(arena, *elements, "Topic", src)
                {
                    let has_pubsub_or_route =
                        extract_collection_kv_string(arena, *elements, "PubsubName", src).is_some()
                            || extract_collection_kv_string(arena, *elements, "Route", src)
                                .is_some();
                    if has_pubsub_or_route {
                        let tid = ids::topic_id("dapr", &topic);
                        out.parsed.add_node(
                            ExtractedNode::new(&tid, NodeKind::Topic, topic.as_str())
                                .with_path(ctx.file_path)
                                .with_file_path(ctx.file_path)
                                .with_prop("broker", "dapr"),
                        );
                        let owner = current_fn
                            .as_ref()
                            .map(|(_, id)| id.as_str())
                            .unwrap_or(&file_id);
                        out.parsed.add_edge(ExtractedEdge::new(
                            owner,
                            &tid,
                            RelationshipKind::Consumes,
                        ));
                    }
                }
                if has_gcp_pubsub
                    && let Some(topic) = extract_collection_kv_ident_or_string(
                        arena,
                        *elements,
                        &["TopicID", "TopicName"],
                        &const_strings,
                        src,
                    )
                    .or_else(|| {
                        extract_collection_kv_ident_or_string(
                            arena,
                            *elements,
                            &["SubID"],
                            &const_strings,
                            src,
                        )
                    })
                {
                    let tid = ids::topic_id("gcp", &topic);
                    out.parsed.add_node(
                        ExtractedNode::new(&tid, NodeKind::Topic, topic.as_str())
                            .with_path(ctx.file_path)
                            .with_file_path(ctx.file_path)
                            .with_prop("broker", "gcp"),
                    );
                    let owner = current_fn
                        .as_ref()
                        .map(|(_, id)| id.as_str())
                        .unwrap_or(&file_id);
                    out.parsed.add_edge(ExtractedEdge::new(
                        owner,
                        &tid,
                        RelationshipKind::SubscribesTo,
                    ));
                }
            }
            NodePayload::CallExpression {
                method, arguments, ..
            } if has_grpc_gw && method.as_trimmed(src) == "Handle" => {
                let args = arena.children_of(*arguments);
                if args.len() >= 2 {
                    let arg0 = unwrap_arg_expr(arena, args[0]);
                    let arg1 = unwrap_arg_expr(arena, args[1]);
                    if let (Some(n0), Some(n1)) = (arena.get(arg0), arena.get(arg1))
                        && let NodePayload::LiteralExpression { value, .. } = &n0.payload
                    {
                        let verb = value.as_trimmed(src).trim_matches(['"', '`']).to_ascii_uppercase();
                        let pat_var = n1.span.slice().as_trimmed(src);
                        if !verb.is_empty()
                            && let Some((route, svc, rpc_meth)) = gw_patterns.get(pat_var)
                        {
                            let ep_id = ids::endpoint_id(project_key, &verb, route);
                            if emitted_gw_eps.insert(ep_id.clone()) {
                                let ep_name = format!("{verb}:{route}");
                                out.parsed.add_node(
                                    ExtractedNode::new(&ep_id, NodeKind::Endpoint, ep_name)
                                        .with_path(ctx.file_path)
                                        .with_file_path(ctx.file_path)
                                        .with_language("go")
                                        .with_line_range(sl, el)
                                        .with_prop("protocol", "REST")
                                        .with_prop("http_method", verb.as_str())
                                        .with_prop("route", route.as_str())
                                        .with_prop("framework", "grpc-gateway"),
                                );
                                let owner = current_fn
                                    .as_ref()
                                    .map(|(_, id)| id.as_str())
                                    .unwrap_or(&file_id);
                                out.parsed.add_edge(ExtractedEdge::new(
                                    &file_id,
                                    &ep_id,
                                    RelationshipKind::ExposesEndpoint,
                                ));
                                out.parsed.add_edge(ExtractedEdge::new(
                                    owner,
                                    &ep_id,
                                    RelationshipKind::Exposes,
                                ));

                                let rpc_target = format!("RPC:/{svc}/{rpc_meth}");
                                let rpc_id = format!("ws:ext:grpcgw:{svc}:{rpc_meth}");
                                out.parsed.add_node(
                                    ExtractedNode::new(&rpc_id, NodeKind::ExternalService, &rpc_target)
                                        .with_path(ctx.file_path)
                                        .with_file_path(ctx.file_path)
                                        .with_prop("protocol", "gRPC")
                                        .with_prop("http_method", "RPC")
                                        .with_prop("target", rpc_target.as_str())
                                        .with_prop("line", sl),
                                );
                                out.parsed.add_edge(ExtractedEdge::new(
                                    owner,
                                    &rpc_id,
                                    RelationshipKind::ServiceCall,
                                ));
                            }
                        }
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

    // GCP PubSub receiver tracking (`topic := client.Topic("events_topic"); topic.Publish(...)`,
    // `client.Subscription("events_sub")`, `sub.Receive(...)`, never publishing from `CreateSubscription`).
    if has_gcp_pubsub {
        let mut emitted_pubsub: FxHashSet<(String, String, &'static str)> = FxHashSet::default();
        for call in &out.semantics.calls {
            if call.method == "Publish" {
                let recv_leaf = call.receiver.rsplit('.').next().unwrap_or(call.receiver).trim();
                let topic_name = extract_inline_chained_arg_string(call.receiver, "Topic")
                    .or_else(|| pubsub_topic_vars.get(recv_leaf).cloned());
                if let Some(tname) = topic_name.filter(|s| !s.is_empty())
                    && emitted_pubsub.insert((call.enclosing_id.clone(), tname.clone(), "pub"))
                {
                    let tid = ids::topic_id("gcp", &tname);
                    out.parsed.add_node(
                        ExtractedNode::new(&tid, NodeKind::Topic, tname.as_str())
                            .with_path(ctx.file_path)
                            .with_file_path(ctx.file_path)
                            .with_prop("broker", "gcp"),
                    );
                    out.parsed.add_edge(ExtractedEdge::new(
                        &call.enclosing_id,
                        &tid,
                        RelationshipKind::PublishesTo,
                    ));
                }
            } else if call.method == "Subscription" {
                let sub_name = call
                    .args
                    .first()
                    .and_then(|a| {
                        a.string_value
                            .clone()
                            .or_else(|| const_strings.get(a.raw.trim()).cloned())
                    })
                    .filter(|s| !s.is_empty());
                if let Some(sname) = sub_name
                    && emitted_pubsub.insert((call.enclosing_id.clone(), sname.clone(), "sub"))
                {
                    let tid = ids::topic_id("gcp", &sname);
                    out.parsed.add_node(
                        ExtractedNode::new(&tid, NodeKind::Topic, sname.as_str())
                            .with_path(ctx.file_path)
                            .with_file_path(ctx.file_path)
                            .with_prop("broker", "gcp"),
                    );
                    out.parsed.add_edge(ExtractedEdge::new(
                        &call.enclosing_id,
                        &tid,
                        RelationshipKind::SubscribesTo,
                    ));
                }
            } else if call.method == "Receive" {
                let recv_leaf = call.receiver.rsplit('.').next().unwrap_or(call.receiver).trim();
                let sub_name = extract_inline_chained_arg_string(call.receiver, "Subscription")
                    .or_else(|| pubsub_sub_vars.get(recv_leaf).cloned());
                if let Some(sname) = sub_name.filter(|s| !s.is_empty())
                    && emitted_pubsub.insert((call.enclosing_id.clone(), sname.clone(), "sub"))
                {
                    let tid = ids::topic_id("gcp", &sname);
                    out.parsed.add_node(
                        ExtractedNode::new(&tid, NodeKind::Topic, sname.as_str())
                            .with_path(ctx.file_path)
                            .with_file_path(ctx.file_path)
                            .with_prop("broker", "gcp"),
                    );
                    out.parsed.add_edge(ExtractedEdge::new(
                        &call.enclosing_id,
                        &tid,
                        RelationshipKind::SubscribesTo,
                    ));
                }
            }
        }
    }

    // Typed gRPC client calls where receiver field/var has a *Client / *ServiceClient type
    // (e.g. `s.client.ScheduleTraining(ctx, &UpdateHourRequest{})` where `client TrainerServiceClient`).
    let has_grpc_imp = out
        .imports
        .iter()
        .chain(ctx.project_packages.iter())
        .any(|i| i.contains("google.golang.org/grpc"));
    if has_grpc_imp && !var_types.is_empty() {
        for call in &out.semantics.calls {
            if call.receiver.is_empty()
                || !call.method.chars().next().is_some_and(char::is_uppercase)
                || call.args.len() < 2
            {
                continue;
            }
            let first_arg_low = call.args[0].raw.to_ascii_lowercase();
            if !first_arg_low.contains("ctx") && !first_arg_low.contains("context") {
                continue;
            }
            let leaf = call.receiver.rsplit('.').next().unwrap_or(call.receiver).trim();
            if let Some(ty) = var_types.get(leaf) {
                let ty_leaf = ty.trim_start_matches('*').rsplit('.').next().unwrap_or(ty).trim();
                if let Some(stem) = ty_leaf
                    .strip_suffix("ServiceClient")
                    .or_else(|| ty_leaf.strip_suffix("SvcClient"))
                    .or_else(|| ty_leaf.strip_suffix("Client"))
                    && !stem.is_empty()
                {
                    let lower = stem.to_ascii_lowercase();
                    let svc_lower = if lower.ends_with("service") {
                        lower
                    } else {
                        format!("{lower}service")
                    };
                    let svc_url = format!("grpc://{svc_lower}/{}", call.method);
                    if let Some(eid) = emit_external_service_call(
                        &mut out.parsed,
                        ctx.file_path,
                        &call.enclosing_id,
                        &svc_lower,
                        "GRPC",
                        &svc_url,
                        call.line,
                    ) && let Some(node) = out.parsed.nodes.iter_mut().rev().find(|n| n.id == eid)
                    {
                        node.set_prop("target", svc_url.as_str());
                    }
                }
            }
        }
    }
}

fn extract_go_net_http_routes<'a>(
    ctx: &SemanticFileContext<'a>,
    project_key: &str,
    out: &mut UastExtractOutput<'a>,
) {
    let has_gorilla_mux = out
        .imports
        .iter()
        .chain(ctx.project_packages.iter())
        .any(|i| i.contains("github.com/gorilla/mux"));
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
                ("GET", raw_route)
            }
        } else if has_gorilla_mux {
            ("ALL", raw_route)
        } else {
            ("GET", raw_route)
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

fn extract_go_group_routes_and_kafka<'a>(
    arena: &UastArena,
    root: NodeId,
    ctx: &SemanticFileContext<'a>,
    project_key: &str,
    fn_id_by_name_line: &FxHashMap<(String, u32), String>,
    out: &mut UastExtractOutput<'a>,
) {
    let src = ctx.source;
    let file_id = ctx.file_id();

    let has_web_fw = out
        .imports
        .iter()
        .chain(ctx.project_packages.iter())
        .any(|i| {
            i.contains("github.com/gin-gonic/gin")
                || i.contains("github.com/labstack/echo")
                || i.contains("github.com/gofiber/fiber")
                || i.contains("github.com/go-chi/chi")
                || i.contains("github.com/valyala/fasthttp")
                || i.contains("github.com/fasthttp/router")
                || i.contains("github.com/buaazp/fasthttprouter")
        })
        || src.contains("gin.Engine")
        || src.contains("gin.IRouter")
        || src.contains("echo.Echo")
        || src.contains("echo.Group")
        || src.contains("fiber.App")
        || src.contains("fiber.Router")
        || src.contains("chi.Router");
    let is_chi = out
        .imports
        .iter()
        .chain(ctx.project_packages.iter())
        .any(|i| i.contains("github.com/go-chi/chi"))
        || src.contains("github.com/go-chi/chi")
        || src.contains("chi.Router")
        || src.contains("chi.NewRouter");

    let mut new_nodes = Vec::new();
    let mut new_edges = Vec::new();
    let mut new_refs = Vec::new();

    if has_web_fw {
        let base_env = UastValueEnv::build(arena, root, src);
        let mut emitted_eps: FxHashSet<String> = FxHashSet::default();
        let mut ctx_walk = GoRouterWalkCtx {
            arena,
            src,
            file_path: ctx.file_path,
            file_id: &file_id,
            project_key,
            is_chi,
            fn_id_by_name_line,
            emitted_eps: &mut emitted_eps,
            new_nodes: &mut new_nodes,
            new_edges: &mut new_edges,
            new_refs: &mut new_refs,
        };
        let mut prefixes: FxHashMap<String, String> = FxHashMap::default();
        walk_go_router_node(&mut ctx_walk, root, &base_env, &file_id, &mut prefixes);
    }

    for call in &out.semantics.calls {
        // `segmentio/kafka-go` `kafka.NewReader(kafka.ReaderConfig{Topic: "events"})` / `NewWriter`.
        if call.receiver.eq_ignore_ascii_case("kafka")
            && matches!(call.method, "NewReader" | "NewWriter")
            && let Some(arg0) = call.args.first()
            && let Some(topic) = extract_go_struct_string_field(arg0.raw, "Topic")
        {
            let tid = ids::topic_id("kafka", &topic);
            new_nodes.push(
                ExtractedNode::new(&tid, NodeKind::Topic, topic.as_str())
                    .with_path(ctx.file_path)
                    .with_file_path(ctx.file_path)
                    .with_prop("broker", "kafka"),
            );
            let rel = if call.method == "NewReader" {
                RelationshipKind::SubscribesTo
            } else {
                RelationshipKind::PublishesTo
            };
            new_edges.push(ExtractedEdge::new(&call.enclosing_id, &tid, rel));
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

struct GoRouterWalkCtx<'a, 'b> {
    arena: &'b UastArena,
    src: &'a str,
    file_path: &'a str,
    file_id: &'b str,
    project_key: &'a str,
    is_chi: bool,
    fn_id_by_name_line: &'b FxHashMap<(String, u32), String>,
    emitted_eps: &'b mut FxHashSet<String>,
    new_nodes: &'b mut Vec<ExtractedNode>,
    new_edges: &'b mut Vec<ExtractedEdge>,
    new_refs: &'b mut Vec<UnresolvedRef>,
}

fn unwrap_arg_expr(arena: &UastArena, node_id: NodeId) -> NodeId {
    match arena.get(node_id).map(|n| &n.payload) {
        Some(NodePayload::Argument {
            expression: Some(e),
            ..
        }) => *e,
        _ => node_id,
    }
}

fn walk_go_router_node(
    w: &mut GoRouterWalkCtx<'_, '_>,
    node_id: NodeId,
    env: &UastValueEnv,
    enclosing_id: &str,
    prefixes: &mut FxHashMap<String, String>,
) {
    let Some(node) = w.arena.get(node_id) else {
        return;
    };
    let (sl, _) = node.span.line_range_1based();
    match &node.payload {
        NodePayload::FunctionDeclaration { name, body, .. } => {
            let fn_id = w
                .fn_id_by_name_line
                .get(&(name.as_trimmed(w.src).to_owned(), sl))
                .map(String::as_str)
                .unwrap_or(enclosing_id);
            if let Some(b) = body {
                let scoped = env.with_function_body(w.arena, *b, w.src);
                let mut fn_prefixes = prefixes.clone();
                walk_go_router_node(w, *b, &scoped, fn_id, &mut fn_prefixes);
            }
            return;
        }
        NodePayload::VariableDeclaration {
            name,
            initializer: Some(init_id),
            ..
        } => {
            let var_name = name.as_trimmed(w.src);
            if !var_name.is_empty()
                && let Some(init) = w.arena.get(*init_id)
                && let NodePayload::CallExpression {
                    receiver,
                    method,
                    arguments,
                    ..
                } = &init.payload
            {
                let m = method.as_trimmed(w.src);
                if matches!(m, "Group" | "Route")
                    && let Some(&first_arg) = w.arena.children_of(*arguments).first()
                {
                    let expr_id = unwrap_arg_expr(w.arena, first_arg);
                    if let Some(seg) = env.resolve_string(w.arena, expr_id, w.src) {
                        let seg = seg.trim();
                        if !seg.is_empty() {
                            let recv = receiver.as_trimmed(w.src);
                            let full = if let Some(parent) = prefixes.get(recv) {
                                normalize_http_route(parent, seg)
                            } else {
                                normalize_http_route("", seg)
                            };
                            prefixes.insert(var_name.to_owned(), full);
                        }
                    }
                }
            }
        }
        NodePayload::CallExpression {
            receiver,
            method,
            arguments,
            ..
        } => {
            let recv = receiver.as_trimmed(w.src);
            let meth = method.as_trimmed(w.src);
            let args = w.arena.children_of(*arguments);

            // Handle `r.Route("/api/v1", func(r chi.Router) { ... })` or `r.Group(func(...) { ... })`
            if matches!(meth, "Route" | "Group") {
                let mut lambda_info = None;
                let mut seg_opt = None;
                for (idx, &aid) in args.iter().enumerate() {
                    let expr_id = unwrap_arg_expr(w.arena, aid);
                    if idx == 0 && seg_opt.is_none() {
                        seg_opt = env
                            .resolve_string(w.arena, expr_id, w.src)
                            .map(|s| s.trim().to_owned())
                            .filter(|s| !s.is_empty());
                    }
                    if let Some(en) = w.arena.get(expr_id)
                        && let NodePayload::LambdaExpression {
                            parameters,
                            body: Some(lbody),
                            ..
                        } = &en.payload
                    {
                        let param_name = w
                            .arena
                            .children_of(*parameters)
                            .first()
                            .and_then(|&pid| w.arena.get(pid))
                            .and_then(|pn| match &pn.payload {
                                NodePayload::ParameterDeclaration { name, .. } => {
                                    let s = name.as_trimmed(w.src);
                                    (!s.is_empty()).then(|| s.to_owned())
                                }
                                _ => None,
                            })
                            .unwrap_or_else(|| recv.to_owned());
                        lambda_info = Some((param_name, *lbody));
                    }
                }
                if let Some((param_name, lbody)) = lambda_info {
                    let parent = prefixes.get(recv).map(String::as_str).unwrap_or("");
                    let next_prefix = if let Some(ref seg) = seg_opt {
                        normalize_http_route(parent, seg)
                    } else {
                        parent.to_owned()
                    };
                    let prev = prefixes.insert(param_name.clone(), next_prefix);
                    let scoped = env.with_function_body(w.arena, lbody, w.src);
                    walk_go_router_node(w, lbody, &scoped, enclosing_id, prefixes);
                    match prev {
                        Some(p) => {
                            prefixes.insert(param_name, p);
                        }
                        None => {
                            prefixes.remove(&param_name);
                        }
                    }
                    return;
                }
            }

            // Handle route calls: `GET("/x", h)`, `Post(pathPrefix + "/x", h)`, `Add("PUT", "/x", h)`, `Handle("DELETE", "/x", h)`
            let recv_low = recv.to_ascii_lowercase();
            let skip_recv = matches!(
                recv_low.as_str(),
                "http" | "resty" | "req" | "client" | "httpclient"
            );
            if !skip_recv && !recv.is_empty() {
                let parsed_call = if matches!(meth, "Add" | "Handle") && args.len() >= 2 {
                    let a0 = unwrap_arg_expr(w.arena, args[0]);
                    let a1 = unwrap_arg_expr(w.arena, args[1]);
                    env.resolve_string(w.arena, a0, w.src).and_then(|v| {
                        let up = v.trim().to_ascii_uppercase();
                        is_http_verb(&up).then(|| (up, a1, args.get(2).copied()))
                    })
                } else {
                    let up = meth.to_ascii_uppercase();
                    let mapped_verb = if up == "ALL" { "ANY".to_owned() } else { up };
                    if (is_http_verb(&mapped_verb) || mapped_verb == "ANY") && !args.is_empty() {
                        Some((mapped_verb, unwrap_arg_expr(w.arena, args[0]), args.get(1).copied()))
                    } else {
                        None
                    }
                };

                if let Some((verb, route_expr_id, handler_arg_opt)) = parsed_call
                    && let Some(raw_route) =
                        resolve_go_route_or_template(w.arena, route_expr_id, env, w.src)
                {
                    let rr = raw_route.trim();
                    let is_expr = w.arena.get(route_expr_id).is_some_and(|n| {
                        matches!(
                            n.payload,
                            NodePayload::BinaryExpression { .. }
                                | NodePayload::IdentifierExpression { .. }
                                | NodePayload::MemberAccessExpression { .. }
                        )
                    });
                    let prefix = prefixes.get(recv).map(String::as_str).unwrap_or("");
                    let valid_shape = !rr.is_empty()
                        && !rr.contains("://")
                        && !rr.contains('\n')
                        && !rr.contains(' ')
                        && (rr.starts_with('/')
                            || rr.starts_with('*')
                            || !prefix.is_empty()
                            || is_expr);
                    if valid_shape {
                        let raw_full = normalize_http_route(prefix, rr);
                        let full_route = if w.is_chi {
                            normalize_chi_braces(&raw_full)
                        } else {
                            raw_full
                        };
                        let ep_id = ids::endpoint_id(w.project_key, &verb, &full_route);
                        if w.emitted_eps.insert(ep_id.clone()) {
                            let ep_name = format!("{verb}:{full_route}");
                            w.new_nodes.push(
                                ExtractedNode::new(&ep_id, NodeKind::Endpoint, ep_name)
                                    .with_path(w.file_path)
                                    .with_file_path(w.file_path)
                                    .with_language("go")
                                    .with_line_range(sl, sl)
                                    .with_prop("protocol", "REST")
                                    .with_prop("http_method", verb.as_str())
                                    .with_prop("route", full_route.as_str()),
                            );
                            w.new_edges.push(ExtractedEdge::new(
                                w.file_id,
                                &ep_id,
                                RelationshipKind::ExposesEndpoint,
                            ));
                            w.new_edges.push(ExtractedEdge::new(
                                enclosing_id,
                                &ep_id,
                                RelationshipKind::Exposes,
                            ));
                            if let Some(haid) = handler_arg_opt {
                                let hexpr = unwrap_arg_expr(w.arena, haid);
                                if let Some(hn) = w.arena.get(hexpr)
                                    && !matches!(hn.payload, NodePayload::LambdaExpression { .. })
                                {
                                    let hname = hn.span.slice().as_trimmed(w.src);
                                    if !hname.is_empty() && !hname.starts_with("func") {
                                        let short = hname.rsplit('.').next().unwrap_or(hname);
                                        w.new_refs.push(
                                            UnresolvedRef::new(
                                                &ep_id,
                                                short,
                                                RelationshipKind::ImplementedBy,
                                            )
                                            .with_line(sl),
                                        );
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
        _ => {}
    }

    let mut kids = Vec::new();
    w.arena.visit_direct_children(node_id, |c| kids.push(c));
    for c in kids {
        walk_go_router_node(w, c, env, enclosing_id, prefixes);
    }
}

fn extract_go_sql_driver_databases<'a>(
    ctx: &SemanticFileContext<'a>,
    out: &mut UastExtractOutput<'a>,
) {
    let has_sqlite_import = out.imports.iter().any(|i| {
        i.contains("modernc.org/sqlite")
            || i.contains("mattn/go-sqlite3")
            || i.contains("ncruces/go-sqlite3")
    });
    let file_id = ctx.file_id();
    let mut new_nodes = Vec::new();
    let mut new_edges = Vec::new();

    for call in &out.semantics.calls {
        if matches!(call.receiver, "sql" | "sqlx") && matches!(call.method, "Open" | "Connect") {
            let driver = call
                .args
                .first()
                .and_then(|a| a.string_value.as_deref())
                .map(|s| s.to_ascii_lowercase());
            let engine_pair = match driver.as_deref() {
                Some("sqlite" | "sqlite3" | "sqlite3_custom") => Some(("SQLite", "sqlite")),
                Some("postgres" | "pgx" | "pgx/v4" | "pgx/v5") => {
                    Some(("PostgreSQL", "postgresql"))
                }
                Some("mysql") => Some(("MySQL", "mysql")),
                _ => None,
            };
            if let Some((engine, name)) = engine_pair {
                let db_id = ids::database_id(engine, name);
                new_nodes.push(
                    ExtractedNode::new(&db_id, NodeKind::Database, name)
                        .with_path(ctx.file_path)
                        .with_file_path(ctx.file_path)
                        .with_prop("engine", engine),
                );
                new_edges.push(ExtractedEdge::new(
                    &call.enclosing_id,
                    &db_id,
                    RelationshipKind::UsesDb,
                ));
            }
        } else if has_sqlite_import
            && matches!(
                call.method,
                "Query" | "QueryContext" | "QueryRow" | "QueryRowContext" | "Exec" | "ExecContext"
            )
        {
            let db_id = ids::database_id("SQLite", "sqlite");
            new_nodes.push(
                ExtractedNode::new(&db_id, NodeKind::Database, "sqlite")
                    .with_path(ctx.file_path)
                    .with_file_path(ctx.file_path)
                    .with_prop("engine", "SQLite"),
            );
            new_edges.push(ExtractedEdge::new(
                &call.enclosing_id,
                &db_id,
                RelationshipKind::UsesDb,
            ));
            let _ = &file_id;
        }
    }

    for n in new_nodes {
        out.parsed.add_node(n);
    }
    for e in new_edges {
        out.parsed.add_edge(e);
    }
}

fn is_http_verb(s: &str) -> bool {
    matches!(
        s,
        "GET" | "POST" | "PUT" | "DELETE" | "PATCH" | "HEAD" | "OPTIONS"
    )
}

fn extract_go_struct_string_field(raw: &str, field: &str) -> Option<String> {
    let mut rest = raw;
    while let Some(idx) = rest.find(field) {
        let before_ok = idx == 0
            || (!rest.as_bytes()[idx - 1].is_ascii_alphanumeric()
                && rest.as_bytes()[idx - 1] != b'_');
        let after = &rest[idx + field.len()..];
        let after_ok = after
            .as_bytes()
            .first()
            .is_none_or(|b| !b.is_ascii_alphanumeric() && *b != b'_');
        if before_ok
            && after_ok
            && let Some(val_part) = after.trim_start().strip_prefix(':')
        {
            let val_part = val_part.trim_start();
            if let Some(quote) = val_part.chars().next().filter(|&c| c == '"' || c == '`') {
                let inner = &val_part[1..];
                if let Some(end) = inner.find(quote) {
                    let val = inner[..end].trim();
                    if !val.is_empty() {
                        return Some(val.to_owned());
                    }
                }
            }
        }
        rest = after;
    }
    None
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

fn normalize_grpc_service_name(raw: &str) -> Option<String> {
    let stem = raw
        .strip_suffix("Server")
        .or_else(|| raw.strip_suffix("Handler"))
        .unwrap_or(raw);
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

fn infer_go_grpc_service_from_uast(
    arena: &UastArena,
    params: ce_uast::NodeRange,
    receiver_type: &str,
    method_name: &str,
    iface_method_to_svc: &FxHashMap<String, String>,
    file_grpc_services: &[String],
    src: &str,
) -> Option<String> {
    let mut has_ctx = false;
    let mut has_grpc_req = false;
    let mut stream_svc: Option<String> = None;
    let param_children: Vec<ce_uast::NodeId> = arena
        .children_of(params)
        .iter()
        .copied()
        .filter(|&pid| {
            !matches!(
                arena.get(pid).map(|n| &n.payload),
                Some(NodePayload::ParameterDeclaration {
                    passing_mode: ce_uast::ParameterPassingMode::Receiver,
                    ..
                })
            )
        })
        .collect();
    if param_children.is_empty() || param_children.len() > 2 {
        return None;
    }
    for pid in param_children {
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
            if t.contains("http.Request") || t.contains("http.ResponseWriter") {
                return None;
            }
            if t == "context.Context" {
                has_ctx = true;
            } else if t.ends_with("Server") {
                has_grpc_req = true;
                if let Some((prefix, _)) = t.split_once('_') {
                    stream_svc = normalize_grpc_service_name(prefix);
                }
            } else if t.starts_with('*')
                && (t.ends_with("Request")
                    || t.ends_with("Query")
                    || t.ends_with("Empty"))
            {
                has_grpc_req = true;
            }
        }
    }
    if !(has_ctx && has_grpc_req) && stream_svc.is_none() {
        return None;
    }
    let is_generic_recv = matches!(receiver_type, "Service" | "Server" | "Handler");
    if !is_generic_recv {
        return normalize_grpc_service_name(receiver_type);
    }
    iface_method_to_svc
        .get(method_name)
        .cloned()
        .or(stream_svc)
        .or_else(|| (file_grpc_services.len() == 1).then(|| file_grpc_services[0].clone()))
        .or_else(|| normalize_grpc_service_name(receiver_type))
}

fn extract_collection_kv_string(
    arena: &UastArena,
    elements: ce_uast::NodeRange,
    field_name: &str,
    src: &str,
) -> Option<String> {
    for &eid in arena.children_of(elements) {
        if let Some(en) = arena.get(eid)
            && let NodePayload::KeyValueExpression {
                key,
                value: Some(val_id),
            } = &en.payload
            && key.as_trimmed(src) == field_name
            && let Some(vn) = arena.get(*val_id)
            && let NodePayload::LiteralExpression { value, .. } = &vn.payload
        {
            let s = value.as_trimmed(src).trim_matches(['"', '`']).trim();
            if !s.is_empty() {
                return Some(s.to_owned());
            }
        }
    }
    None
}

#[allow(clippy::too_many_arguments)]
fn extract_dapr_declarative_endpoints<'a>(
    arena: &UastArena,
    body_id: NodeId,
    src: &'a str,
    file_path: &'a str,
    project_key: &str,
    file_id: &str,
    owner_fn_id: &str,
    out: &mut UastExtractOutput<'a>,
) {
    let _ = owner_fn_id;
    let mut new_nodes = Vec::new();
    let mut new_edges = Vec::new();
    let mut new_refs = Vec::new();

    arena.walk_preorder_pruning(body_id, |id| {
        let Some(n) = arena.get(id) else {
            return false;
        };
        let (sl, _) = n.span.line_range_1based();
        if let NodePayload::CollectionExpression { elements, .. } = &n.payload {
            let mut methods: Vec<&'static str> = Vec::new();
            let mut route: Option<String> = None;
            let mut version: Option<String> = None;
            let mut handler: Option<String> = None;

            for &eid in arena.children_of(*elements) {
                if let Some(en) = arena.get(eid)
                    && let NodePayload::KeyValueExpression {
                        key,
                        value: Some(val_id),
                    } = &en.payload
                {
                    let k = key.as_trimmed(src);
                    match k {
                        "Route" => {
                            if let Some(vn) = arena.get(*val_id)
                                && let NodePayload::LiteralExpression { value, .. } = &vn.payload
                            {
                                route = Some(
                                    value
                                        .as_trimmed(src)
                                        .trim_matches(['"', '`'])
                                        .trim()
                                        .to_owned(),
                                );
                            }
                        }
                        "Version" => {
                            if let Some(vn) = arena.get(*val_id) {
                                let raw = vn.span.slice().as_trimmed(src);
                                if !raw.is_empty() && raw.chars().all(|c| c.is_ascii_digit()) {
                                    version = Some(format!("/v{raw}.0"));
                                }
                            }
                        }
                        "Handler" => {
                            if let Some(vn) = arena.get(*val_id) {
                                let raw = vn.span.slice().as_trimmed(src);
                                if !raw.is_empty() {
                                    let short = raw.rsplit('.').next().unwrap_or(raw);
                                    handler = Some(short.to_owned());
                                }
                            }
                        }
                        "Methods" => {
                            if let Some(vn) = arena.get(*val_id)
                                && let NodePayload::CollectionExpression {
                                    elements: melems, ..
                                } = &vn.payload
                            {
                                for &mid in arena.children_of(*melems) {
                                    if let Some(mn) = arena.get(mid) {
                                        let mtext = mn
                                            .span
                                            .slice()
                                            .as_trimmed(src)
                                            .trim_matches(['"', '`']);
                                        let m = match mtext {
                                            "http.MethodGet" | "GET" | "get" => Some("GET"),
                                            "http.MethodPost" | "POST" | "post" => Some("POST"),
                                            "http.MethodPut" | "PUT" | "put" => Some("PUT"),
                                            "http.MethodDelete" | "DELETE" | "delete" => {
                                                Some("DELETE")
                                            }
                                            "http.MethodPatch" | "PATCH" | "patch" => Some("PATCH"),
                                            _ => None,
                                        };
                                        if let Some(v) = m {
                                            methods.push(v);
                                        }
                                    }
                                }
                            }
                        }
                        _ => {}
                    }
                }
            }

            if !methods.is_empty()
                && let Some(r) = route
                && !r.is_empty()
            {
                let prefix = version.as_deref().unwrap_or("");
                let full_route = normalize_http_route(prefix, &r);
                for verb in methods {
                    let ep_id = ids::endpoint_id(project_key, verb, &full_route);
                    let ep_name = format!("{verb}:{full_route}");
                    new_nodes.push(
                        ExtractedNode::new(&ep_id, NodeKind::Endpoint, ep_name)
                            .with_path(file_path)
                            .with_file_path(file_path)
                            .with_language("go")
                            .with_line_range(sl, sl)
                            .with_prop("protocol", "REST")
                            .with_prop("http_method", verb)
                            .with_prop("route", full_route.as_str())
                            .with_prop("framework", "dapr"),
                    );
                    new_edges.push(ExtractedEdge::new(
                        file_id,
                        &ep_id,
                        RelationshipKind::ExposesEndpoint,
                    ));
                    if let Some(ref h) = handler {
                        new_refs.push(
                            UnresolvedRef::new(&ep_id, h, RelationshipKind::ImplementedBy)
                                .with_line(sl),
                        );
                    }
                }
            }
        }
        true
    });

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

fn parse_grpc_gw_pattern_var_name(var_name: &str) -> Option<(String, String)> {
    let rest = var_name.strip_prefix("pattern_")?;
    let without_idx = match rest.rfind('_') {
        Some(idx) if rest[idx + 1..].chars().all(|c| c.is_ascii_digit()) => &rest[..idx],
        _ => rest,
    };
    let (svc, meth) = without_idx.rsplit_once('_')?;
    (!svc.is_empty() && !meth.is_empty()).then(|| (svc.to_owned(), meth.to_owned()))
}

fn extract_grpc_gateway_pattern_route(
    arena: &UastArena,
    init_id: NodeId,
    src: &str,
) -> Option<String> {
    let mut found_call = None;
    arena.walk_preorder_pruning(init_id, |id| {
        if found_call.is_some() {
            return false;
        }
        if let Some(n) = arena.get(id)
            && let NodePayload::CallExpression {
                method, arguments, ..
            } = &n.payload
            && method.as_trimmed(src) == "NewPattern"
        {
            found_call = Some(*arguments);
            return false;
        }
        true
    });
    let args_range = found_call?;
    let args = arena.children_of(args_range);
    if args.len() < 3 {
        return None;
    }
    let ops_id = unwrap_arg_expr(arena, args[1]);
    let pool_id = unwrap_arg_expr(arena, args[2]);
    let mut ops: Vec<usize> = Vec::new();
    if let Some(n) = arena.get(ops_id)
        && let NodePayload::CollectionExpression { elements, .. } = &n.payload
    {
        for &eid in arena.children_of(*elements) {
            if let Some(en) = arena.get(eid)
                && let Ok(v) = en.span.slice().as_trimmed(src).parse::<usize>()
            {
                ops.push(v);
            }
        }
    }
    let mut pool: Vec<String> = Vec::new();
    if let Some(n) = arena.get(pool_id)
        && let NodePayload::CollectionExpression { elements, .. } = &n.payload
    {
        for &eid in arena.children_of(*elements) {
            if let Some(en) = arena.get(eid)
                && let NodePayload::LiteralExpression { value, .. } = &en.payload
            {
                let s = value.as_trimmed(src).trim_matches(['"', '`']).to_owned();
                pool.push(s);
            }
        }
    }
    if pool.is_empty() {
        return None;
    }
    if ops.len() >= 2 && ops.len().is_multiple_of(2) {
        let mut segs: Vec<String> = Vec::new();
        for &[op, operand] in ops.as_chunks::<2>().0 {
            match op {
                2 => {
                    if let Some(lit) = pool.get(operand)
                        && !lit.is_empty()
                    {
                        segs.push(lit.clone());
                    }
                }
                1 => segs.push("*".to_owned()),
                3 => segs.push("**".to_owned()),
                5 => {
                    if let Some(field) = pool.get(operand)
                        && !field.is_empty()
                        && let Some(last) = segs.last_mut()
                        && last == "*"
                    {
                        *last = format!("{{{field}}}");
                    }
                }
                _ => {}
            }
        }
        if !segs.is_empty() {
            return Some(format!("/{}", segs.join("/")));
        }
    }
    Some(format!("/{}", pool.join("/")))
}

fn extract_go_http_outbound_calls<'a>(
    arena: &UastArena,
    root: NodeId,
    ctx: &SemanticFileContext<'a>,
    fn_id_by_name_line: &FxHashMap<(String, u32), String>,
    out: &mut UastExtractOutput<'a>,
) {
    let has_net_http = out
        .imports
        .iter()
        .any(|i| i == "net/http" || i.starts_with("net/http") || i.contains("resty"));
    if !has_net_http {
        return;
    }
    let src = ctx.source;
    let file_id = ctx.file_id();
    let env = UastValueEnv::build(arena, root, src);
    let mut current_fn: Option<(u32, String)> = None;

    arena.walk_preorder_pruning(root, |id| {
        let Some(node) = arena.get(id) else {
            return false;
        };
        let (sl, el) = node.span.line_range_1based();
        if let Some((fn_end, _)) = &current_fn
            && sl > *fn_end
        {
            current_fn = None;
        }
        match &node.payload {
            NodePayload::FunctionDeclaration {
                name,
                receiver_type,
                ..
            } => {
                let fname = name.as_trimmed(src);
                if !fname.is_empty() {
                    let fid = fn_id_by_name_line
                        .get(&(fname.to_owned(), sl))
                        .cloned()
                        .unwrap_or_else(|| {
                            let rtype = receiver_type.as_trimmed(src);
                            if rtype.is_empty() {
                                ids::function_id(ctx.file_path, fname)
                            } else {
                                ids::function_id(ctx.file_path, &format!("{rtype}.{fname}"))
                            }
                        });
                    current_fn = Some((el, fid));
                }
            }
            NodePayload::CallExpression {
                receiver,
                method,
                arguments,
                ..
            } => {
                let recv = receiver.as_trimmed(src);
                let meth = method.as_trimmed(src);
                let recv_leaf = recv.rsplit('.').next().unwrap_or(recv).trim();
                let arg_ids = arena.children_of(*arguments);
                let extract_req_verb = |method_arg_idx: usize| -> String {
                    arg_ids
                        .get(method_arg_idx)
                        .and_then(|&aid| env.resolve_string(arena, unwrap_arg_expr(arena, aid), src))
                        .map(|v| v.trim().to_ascii_uppercase())
                        .filter(|v| is_http_verb(v))
                        .unwrap_or_else(|| "ANY".to_owned())
                };
                let url_idx = if recv_leaf == "http"
                    && matches!(meth, "Get" | "Post" | "Head" | "PostForm")
                {
                    let verb = if meth == "PostForm" {
                        "POST".to_owned()
                    } else {
                        meth.to_ascii_uppercase()
                    };
                    Some((0usize, verb))
                } else if recv_leaf == "http" && meth == "NewRequest" {
                    Some((1usize, extract_req_verb(0)))
                } else if recv_leaf == "http" && meth == "NewRequestWithContext" {
                    Some((2usize, extract_req_verb(1)))
                } else if matches!(recv_leaf, "client" | "httpClient" | "resty")
                    && matches!(meth, "Get" | "Post" | "Put" | "Delete" | "Patch" | "Head")
                {
                    Some((0usize, meth.to_ascii_uppercase()))
                } else {
                    None
                };
                if let Some((idx, verb)) = url_idx
                    && let Some(&arg_id) = arg_ids.get(idx)
                {
                    let expr_id = unwrap_arg_expr(arena, arg_id);
                    let resolved = env
                        .resolve_string(arena, expr_id, src)
                        .or_else(|| extract_leftmost_url_prefix(arena, expr_id, &env, src));
                    if let Some(url) = resolved
                        && (url.starts_with("http://") || url.starts_with("https://"))
                        && let Some(uri) = crate::uri::parse_uri(&url)
                        && uri.is_remote_rpc_endpoint()
                    {
                        let svc = match uri.port {
                            Some(p) => format!("{}:{p}", uri.host),
                            None => uri.host.to_owned(),
                        };
                        let owner = current_fn
                            .as_ref()
                            .map(|(_, id)| id.as_str())
                            .unwrap_or(&file_id);
                        emit_external_service_call(
                            &mut out.parsed,
                            ctx.file_path,
                            owner,
                            &svc,
                            &verb,
                            &url,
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

fn resolve_go_route_or_template(
    arena: &UastArena,
    expr_id: NodeId,
    env: &UastValueEnv,
    src: &str,
) -> Option<String> {
    if let Some(resolved) = env.resolve_string(arena, expr_id, src) {
        return Some(resolved);
    }
    let mut parts = Vec::new();
    let mut has_route_literal = false;
    collect_go_concat_route_parts(arena, expr_id, env, src, 0, &mut parts, &mut has_route_literal);
    if has_route_literal && !parts.is_empty() {
        Some(parts.concat())
    } else {
        None
    }
}

fn collect_go_concat_route_parts(
    arena: &UastArena,
    node_id: NodeId,
    env: &UastValueEnv,
    src: &str,
    depth: u8,
    parts: &mut Vec<String>,
    has_route_literal: &mut bool,
) {
    if depth > 8 {
        return;
    }
    if let Some(resolved) = env.resolve_string(arena, node_id, src) {
        if resolved.contains('/') {
            *has_route_literal = true;
        }
        parts.push(resolved);
        return;
    }
    let Some(n) = arena.get(node_id) else {
        return;
    };
    match &n.payload {
        NodePayload::BinaryExpression {
            operator,
            left: Some(lhs),
            right: Some(rhs),
            ..
        } if operator.as_trimmed(src) == "+" => {
            collect_go_concat_route_parts(arena, *lhs, env, src, depth + 1, parts, has_route_literal);
            collect_go_concat_route_parts(arena, *rhs, env, src, depth + 1, parts, has_route_literal);
        }
        NodePayload::ParenthesizedExpression {
            expression: Some(inner),
        } => {
            collect_go_concat_route_parts(arena, *inner, env, src, depth + 1, parts, has_route_literal);
        }
        NodePayload::IdentifierExpression { name, .. } => {
            let ident = name.as_trimmed(src);
            if !ident.is_empty() {
                parts.push(format!("${{{ident}}}"));
            }
        }
        NodePayload::MemberAccessExpression { .. } => {
            let raw = n.span.slice().as_str(src).trim();
            if !raw.is_empty() && !raw.contains([' ', '\n', '(']) {
                parts.push(format!("${{{raw}}}"));
            }
        }
        _ => {}
    }
}

fn extract_leftmost_url_prefix(
    arena: &UastArena,
    node_id: NodeId,
    env: &UastValueEnv,
    src: &str,
) -> Option<String> {
    if let Some(s) = env.resolve_string(arena, node_id, src) {
        return Some(s);
    }
    let n = arena.get(node_id)?;
    match &n.payload {
        NodePayload::BinaryExpression { left: Some(lhs), .. } => {
            extract_leftmost_url_prefix(arena, *lhs, env, src)
        }
        NodePayload::LiteralExpression { value, .. } => {
            let s = value.as_trimmed(src).trim_matches(['"', '`']);
            (!s.is_empty()).then(|| s.to_owned())
        }
        _ => None,
    }
}

fn extract_go_event_type_tag(raw: &str) -> Option<&str> {
    let idx = raw.find("event_type:\"")?;
    let after = &raw[idx + "event_type:\"".len()..];
    let end = after.find('"')?;
    let val = after[..end].trim();
    (!val.is_empty()).then_some(val)
}

fn extract_go_pubsub_var_init(
    arena: &UastArena,
    init_id: NodeId,
    const_strings: &FxHashMap<String, String>,
    src: &str,
) -> Option<(&'static str, String)> {
    let mut result: Option<(&'static str, String)> = None;
    arena.walk_preorder_pruning(init_id, |id| {
        if result.is_some() {
            return false;
        }
        let Some(n) = arena.get(id) else {
            return false;
        };
        if let NodePayload::CallExpression {
            method, arguments, ..
        } = &n.payload
        {
            let m = method.as_trimmed(src);
            let kind_tag = if m == "Topic" {
                Some("topic")
            } else if m == "Subscription" {
                Some("sub")
            } else {
                None
            };
            if let Some(tag) = kind_tag
                && let Some(&first_arg) = arena.children_of(*arguments).first()
            {
                let arg_id = unwrap_arg_expr(arena, first_arg);
                if let Some(an) = arena.get(arg_id) {
                    let val = match &an.payload {
                        NodePayload::LiteralExpression { value, .. } => {
                            let s = value.as_trimmed(src).trim_matches(['"', '`']);
                            (!s.is_empty()).then(|| s.to_owned())
                        }
                        NodePayload::IdentifierExpression { name, .. } => {
                            const_strings.get(name.as_trimmed(src)).cloned()
                        }
                        _ => None,
                    };
                    if let Some(v) = val {
                        result = Some((tag, v));
                        return false;
                    }
                }
            }
        }
        true
    });
    result
}

fn extract_inline_chained_arg_string(receiver: &str, method: &str) -> Option<String> {
    let pat = format!(".{method}(");
    let idx = receiver.find(&pat)?;
    let after = receiver[idx + pat.len()..].trim_start();
    let quote = after.chars().next().filter(|&c| c == '"' || c == '`')?;
    let rest = &after[quote.len_utf8()..];
    let end = rest.find(quote)?;
    let val = &rest[..end];
    (!val.is_empty()).then(|| val.to_owned())
}

fn extract_collection_kv_ident_or_string(
    arena: &UastArena,
    elements: ce_uast::NodeRange,
    keys: &[&str],
    const_strings: &FxHashMap<String, String>,
    src: &str,
) -> Option<String> {
    for key in keys {
        if let Some(lit) = extract_collection_kv_string(arena, elements, key, src) {
            return Some(lit);
        }
    }
    for &eid in arena.children_of(elements) {
        let Some(en) = arena.get(eid) else {
            continue;
        };
        let raw = en.span.slice().as_trimmed(src);
        for key in keys {
            if let Some((lhs, rhs)) = raw.split_once(':')
                && lhs.trim() == *key
            {
                let rhs_trim = rhs.trim().trim_end_matches(',');
                if let Some(val) = const_strings.get(rhs_trim) {
                    return Some(val.clone());
                }
                let leaf = rhs_trim.rsplit('.').next().unwrap_or(rhs_trim).trim();
                if !leaf.is_empty()
                    && leaf.len() <= 80
                    && leaf
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
                {
                    return Some(leaf.to_owned());
                }
            }
        }
    }
    None
}

fn normalize_chi_braces(route: &str) -> String {
    if !route.contains('{') {
        return route.to_owned();
    }
    let mut out = String::with_capacity(route.len());
    let mut in_brace = false;
    for ch in route.chars() {
        if ch == '{' {
            in_brace = true;
            out.push('*');
        } else if ch == '}' {
            in_brace = false;
        } else if !in_brace {
            out.push(ch);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extract_go_struct_string_field_respects_identifier_boundaries() {
        let raw = r#"kafka.Message{TopicPartition: kafka.TopicPartition{Topic: "orders.created"}}"#;
        assert_eq!(
            extract_go_struct_string_field(raw, "Topic").as_deref(),
            Some("orders.created")
        );
        let only_prefix = r#"kafka.Message{TopicPartition: "should-not-match"}"#;
        assert_eq!(extract_go_struct_string_field(only_prefix, "Topic"), None);
    }
}
