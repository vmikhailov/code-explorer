//! Strictly bounded UAST-only JVM semantic hooks (`ce-semantics/src/jvm/hooks.rs`).
//!
//! Operates exclusively on `&UastArena` and `&mut UastExtractOutput` — zero `tree-sitter`.

use ce_ontology::{NodeKind, RelationshipKind};
use ce_uast::{NodeId, NodePayload, NodeRange, SyntaxModifiers, UastArena};
use rustc_hash::{FxHashMap, FxHashSet};
use serde_json::json;

use crate::uast_extractor::arg_collector::UastValueEnv;
use crate::{
    ExtractedEdge, ExtractedNode, SemanticFileContext, UastExtractOutput, UnresolvedRef, ids,
    normalize_http_route,
};

/// Java UAST-only hook: tags `package` on the File node, adds `import_kind = "import"`,
/// and promotes `static main` methods to `EntryPoint`.
pub fn apply_java_uast_semantics<'a>(
    arena: &UastArena,
    root: NodeId,
    ctx: &SemanticFileContext<'a>,
    out: &mut UastExtractOutput<'a>,
) {
    let file_id = ctx.file_id();
    let src = ctx.source;
    let project_key = ctx.project_name.or(ctx.project_id).unwrap_or("default");
    if let Some(ref ns) = out.file_namespace
        && let Some(file_node) = out.parsed.nodes.first_mut()
    {
        file_node.set_prop("package", ns.as_str());
    }

    for uref in &mut out.parsed.unresolved_refs {
        if uref.from_id == file_id
            && uref.kind == RelationshipKind::DependsOn
            && !uref.properties.iter().any(|(k, _)| k == "import_kind")
        {
            uref.properties
                .push(("import_kind".to_owned(), json!("import")));
        }
    }

    if out.is_test {
        return;
    }

    let mut seen_nodes: FxHashSet<String> = out.parsed.nodes.iter().map(|n| n.id.clone()).collect();
    let env = UastValueEnv::build(arena, root, src);

    // Lookup maps from L3 semantic sites (populated even when L3 nodes live outside out.parsed.nodes)
    let mut fn_id_by_name_line: FxHashMap<(String, u32), String> = FxHashMap::default();
    let mut fn_id_by_owner_name_line: FxHashMap<(String, String, u32), String> = FxHashMap::default();
    let mut type_id_by_name: FxHashMap<String, String> = FxHashMap::default();
    for m in &out.semantics.methods {
        if !m.method_id.is_empty() {
            fn_id_by_name_line.insert((m.method_name.to_owned(), m.line), m.method_id.clone());
            if !m.owner_type_name.is_empty() {
                fn_id_by_owner_name_line.insert(
                    (
                        m.owner_type_name.clone(),
                        m.method_name.to_owned(),
                        m.line,
                    ),
                    m.method_id.clone(),
                );
                if !m.owner_id.is_empty() {
                    type_id_by_name
                        .entry(m.owner_type_name.clone())
                        .or_insert_with(|| m.owner_id.clone());
                }
            }
        }
    }
    for bt in &out.semantics.base_types {
        if !bt.type_name.is_empty() && !bt.type_id.is_empty() {
            type_id_by_name
                .entry(bt.type_name.to_owned())
                .or_insert_with(|| bt.type_id.clone());
        }
    }
    for n in &out.parsed.nodes {
        if n.kind == NodeKind::Function {
            let sl = n.prop("start_line").and_then(|v| v.as_u64()).unwrap_or(0) as u32;
            fn_id_by_name_line
                .entry((n.name.clone(), sl))
                .or_insert_with(|| n.id.clone());
        } else if n.kind == NodeKind::Type {
            type_id_by_name
                .entry(n.name.clone())
                .or_insert_with(|| n.id.clone());
        }
    }

    // Track entity -> explicit table name within file (e.g. `@Table(name="orders")`, `@Document(collection="inventory_items")`, `@Table` fallback)
    let mut file_entity_tables: FxHashMap<String, String> = FxHashMap::default();
    let mut var_types: FxHashMap<String, String> = FxHashMap::default();

    // 1. Walk UAST types, fields, and methods using UastValueEnv (bypasses CachedArg arg-name loss & resolves class constants)
    let has_dubbo_import = out.imports.iter().any(|i| i.contains("dubbo"));
    let has_dagger_import = out
        .imports
        .iter()
        .chain(ctx.project_packages.iter())
        .any(|i| i.contains("dagger."));
    let has_spring_events = out
        .imports
        .iter()
        .chain(ctx.project_packages.iter())
        .any(|i| i.contains("springframework"));
    let has_axon_import = out
        .imports
        .iter()
        .chain(ctx.project_packages.iter())
        .any(|i| i.contains("org.axonframework"));
    let has_camel_import = out
        .imports
        .iter()
        .chain(ctx.project_packages.iter())
        .any(|i| i.contains("org.apache.camel"));
    let has_pulsar_import = out
        .imports
        .iter()
        .chain(ctx.project_packages.iter())
        .any(|i| i.contains("org.apache.pulsar") || i.contains("org.springframework.pulsar"));
    let has_jooq_import = out
        .imports
        .iter()
        .chain(ctx.project_packages.iter())
        .any(|i| i.contains("org.jooq"));
    arena.walk_preorder_pruning(root, |id| {
        let Some(node) = arena.get(id) else {
            return false;
        };
        if let NodePayload::VariableDeclaration {
            name: vname_slice,
            type_ref: vtype,
            ..
        } = &node.payload
        {
            let vn = arena.slice_trimmed(*vname_slice, src);
            if !vn.is_empty()
                && let Some(vt) = vtype.and_then(|tr| arena.get(tr))
            {
                let ty = vt.span.slice().as_trimmed(src);
                if !ty.is_empty() {
                    var_types.entry(vn.to_owned()).or_insert_with(|| ty.to_owned());
                }
            }
            return true;
        }
        if let NodePayload::TypeDeclaration {
            name: tname_slice,
            annotations,
            base_types: _,
            members,
            ..
        } = &node.payload
        {
            let tname = arena.slice_trimmed(*tname_slice, src);
            let tid = type_id_by_name
                .get(tname)
                .cloned()
                .unwrap_or_else(|| ids::type_id(ctx.file_path, tname));

            let mut class_route_prefix = String::new();
            let mut class_roles: Vec<String> = Vec::new();
            let mut class_is_anonymous = false;
            let mut explicit_table_name: Option<String> = None;
            let mut is_entity = false;
            let mut is_external_client = false;
            let mut client_service_name: Option<String> = None;
            let mut client_base_uri: Option<String> = None;
            let mut is_grpc_service = false;
            let mut dubbo_proto: Option<String> = None;
            let mut dubbo_iface: Option<String> = None;

            for &ann_id in arena.children_of(*annotations) {
                let Some(ann) = arena.get(ann_id) else {
                    continue;
                };
                let NodePayload::Annotation {
                    name: aname,
                    arguments,
                } = &ann.payload
                else {
                    continue;
                };
                let simple = annotation_simple_name(arena.slice_trimmed(*aname, src));
                let (ann_line, _) = ann.span.start_pos_1based();
                match simple {
                    "RequestMapping" | "Path" => {
                        if let Some(p) =
                            resolve_java_ann_arg(arena, *arguments, src, &env, &["value", "path"])
                            && class_route_prefix.is_empty()
                        {
                            class_route_prefix = p;
                        }
                    }
                    "RolesAllowed" | "Secured" | "PreAuthorize" => {
                        extract_jvm_security_roles(
                            arena,
                            *arguments,
                            src,
                            simple,
                            &env,
                            &mut class_roles,
                            &mut class_is_anonymous,
                        );
                    }
                    "PermitAll" | "Anonymous" | "AnonymousAllowed" => {
                        class_is_anonymous = true;
                    }
                    "Table" | "MappedEntity" | "TableName" | "Document" | "MongoEntity" => {
                        is_entity = true;
                        if let Some(tbl) = resolve_java_ann_arg(
                            arena,
                            *arguments,
                            src,
                            &env,
                            &["name", "value", "collection"],
                        ) {
                            explicit_table_name = Some(tbl);
                        }
                    }
                    "Entity" => {
                        is_entity = true;
                        if explicit_table_name.is_none()
                            && let Some(tbl) =
                                resolve_java_ann_arg(arena, *arguments, src, &env, &["name"])
                        {
                            explicit_table_name = Some(tbl);
                        }
                    }
                    "WebSocket" | "ServerEndpoint" | "ServerWebSocket" => {
                        if let Some(ws_path) = resolve_java_ann_arg(
                            arena,
                            *arguments,
                            src,
                            &env,
                            &["path", "value", "uri"],
                        ) {
                            let route = normalize_http_route("", &ws_path);
                            let ep_id = ids::endpoint_id(project_key, "WS", &route);
                            if seen_nodes.insert(ep_id.clone()) {
                                out.parsed.add_node(
                                    ExtractedNode::new(
                                        &ep_id,
                                        NodeKind::Endpoint,
                                        format!("WS:{route}"),
                                    )
                                    .with_path(ctx.file_path)
                                    .with_file_path(ctx.file_path)
                                    .with_language("java")
                                    .with_line_range(ann_line, ann_line)
                                    .with_prop("http_method", "WS")
                                    .with_prop("route", route.as_str())
                                    .with_prop("protocol", "WS"),
                                );
                            }
                            out.parsed.add_edge(ExtractedEdge::new(
                                &file_id,
                                &ep_id,
                                RelationshipKind::Exposes,
                            ));
                            if !tid.is_empty() {
                                out.parsed.add_edge(ExtractedEdge::new(
                                    &ep_id,
                                    &tid,
                                    RelationshipKind::Triggers,
                                ));
                            }
                        }
                    }
                    "RegisterRestClient" | "FeignClient" | "HttpExchange" | "Client" => {
                        is_external_client = true;
                        if client_service_name.is_none() {
                            client_service_name = resolve_java_ann_arg(
                                arena,
                                *arguments,
                                src,
                                &env,
                                &["configKey", "name", "id", "value"],
                            );
                        }
                        if client_base_uri.is_none() {
                            client_base_uri = resolve_java_ann_arg(
                                arena,
                                *arguments,
                                src,
                                &env,
                                &["baseUri", "url"],
                            );
                        }
                        if simple == "HttpExchange"
                            && class_route_prefix.is_empty()
                            && let Some(p) = resolve_java_ann_arg(
                                arena,
                                *arguments,
                                src,
                                &env,
                                &["value", "url", "path"],
                            )
                            && p.starts_with('/')
                        {
                            class_route_prefix = p;
                        }
                    }
                    "GrpcService" => {
                        is_grpc_service = true;
                    }
                    "DubboService" | "Service"
                        if simple == "DubboService" || has_dubbo_import =>
                    {
                        let proto = resolve_java_ann_arg(
                            arena,
                            *arguments,
                            src,
                            &env,
                            &["protocol"],
                        )
                        .unwrap_or_else(|| "dubbo".to_owned());
                        let iface = resolve_java_ann_arg(
                            arena,
                            *arguments,
                            src,
                            &env,
                            &["interfaceClass", "interfaceName"],
                        );
                        dubbo_proto = Some(proto);
                        dubbo_iface = iface;
                    }
                    _ => {}
                }
            }

            if is_entity && !tname.is_empty() {
                let tbl_name = explicit_table_name.unwrap_or_else(|| tname.to_owned());
                file_entity_tables.insert(tname.to_owned(), tbl_name.clone());
                let tbl_id = ids::table_id(&tbl_name);
                if seen_nodes.insert(tbl_id.clone()) {
                    out.parsed.add_node(
                        ExtractedNode::new(&tbl_id, NodeKind::Table, tbl_name.as_str())
                            .with_path(ctx.file_path)
                            .with_file_path(ctx.file_path),
                    );
                }
                if !tid.is_empty() {
                    out.parsed.add_edge(ExtractedEdge::new(
                        &tid,
                        &tbl_id,
                        RelationshipKind::PersistedIn,
                    ));
                }
            }

            // Dubbo service interface from implements / annotation (emitted below only if class has 0 methods)
            let mut has_dubbo_methods = false;

            // Detect Spring Data / Panache / Hibernate repository base type on this type
            let repo_entity = find_java_repo_entity(&out.semantics.base_types, tname);

            // Inspect members (fields & methods) inside this TypeDeclaration
            for &mid in arena.children_of(*members) {
                let Some(mnode) = arena.get(mid) else {
                    continue;
                };
                match &mnode.payload {
                    NodePayload::MemberDeclaration {
                        name: mname_slice,
                        annotations: manns,
                        type_ref: mtype,
                        ..
                    } => {
                        let (mline, _) = mnode.span.start_pos_1based();
                        let field_name = arena.slice_trimmed(*mname_slice, src);
                        let mut field_type = mtype
                            .and_then(|tr| arena.get(tr))
                            .map(|n| n.span.slice().as_trimmed(src))
                            .unwrap_or("");
                        if field_type.is_empty() && !field_name.is_empty() {
                            // Fallback: token immediately preceding field_name in declaration header (before `=`).
                            let decl = mnode.span.slice().as_trimmed(src);
                            let header = decl.split('=').next().unwrap_or(decl);
                            let tokens: Vec<&str> = header.split_whitespace().collect();
                            if let Some(pos) = tokens
                                .iter()
                                .rposition(|tok| tok.trim_end_matches([';', ',']) == field_name)
                                && pos > 0
                            {
                                field_type = tokens[pos - 1];
                            }
                        }
                        for &ann_id in arena.children_of(*manns) {
                            let Some(ann) = arena.get(ann_id) else {
                                continue;
                            };
                            let NodePayload::Annotation {
                                name: aname,
                                arguments,
                            } = &ann.payload
                            else {
                                continue;
                            };
                            let simple =
                                annotation_simple_name(arena.slice_trimmed(*aname, src));
                            if matches!(simple, "Inject" | "Autowired") && !field_type.is_empty()
                            {
                                let clean_ty = clean_jvm_type_leaf(field_type);
                                if !clean_ty.is_empty() {
                                    out.parsed.add_unresolved(
                                        UnresolvedRef::new(
                                            &tid,
                                            clean_ty,
                                            RelationshipKind::DependsOn,
                                        )
                                        .with_line(mline),
                                    );
                                }
                            }
                            if simple == "GrpcClient" {
                                let svc_arg = resolve_java_ann_arg(
                                    arena,
                                    *arguments,
                                    src,
                                    &env,
                                    &["value", "name"],
                                );
                                let clean_ty = clean_jvm_type_leaf(field_type);
                                let contract_svc = clean_ty
                                    .strip_suffix("BlockingStub")
                                    .or_else(|| clean_ty.strip_suffix("FutureStub"))
                                    .or_else(|| clean_ty.strip_suffix("Stub"))
                                    .or_else(|| clean_ty.strip_suffix("Client"))
                                    .filter(|s| !s.is_empty())
                                    .unwrap_or(clean_ty);
                                let svc_name = svc_arg
                                    .as_deref()
                                    .filter(|s| !s.is_empty())
                                    .or_else(|| (!contract_svc.is_empty()).then_some(contract_svc))
                                    .unwrap_or(field_name);
                                if !svc_name.is_empty() {
                                    let url = format!("grpc://{svc_name}");
                                    let caller = if tid.is_empty() { &file_id } else { &tid };
                                    if let Some(eid) = crate::emit_external_service_call(
                                        &mut out.parsed,
                                        ctx.file_path,
                                        caller,
                                        svc_name,
                                        "GRPC",
                                        &url,
                                        mline,
                                    ) && !contract_svc.is_empty()
                                        && let Some(ext_node) = out
                                            .parsed
                                            .nodes
                                            .iter_mut()
                                            .rev()
                                            .find(|n| n.id == eid)
                                    {
                                        ext_node.set_prop("contract", contract_svc);
                                    }
                                }
                            } else if simple == "DubboReference"
                                || (simple == "Reference" && has_dubbo_import)
                            {
                                let simple_svc =
                                    field_type.rsplit('.').next().unwrap_or(field_type).trim();
                                if !simple_svc.is_empty() {
                                    let proto = resolve_java_ann_arg(
                                        arena,
                                        *arguments,
                                        src,
                                        &env,
                                        &["protocol"],
                                    )
                                    .unwrap_or_else(|| "dubbo".to_owned());
                                    let url = format!("{proto}://{simple_svc}");
                                    crate::emit_external_service_call(
                                        &mut out.parsed,
                                        ctx.file_path,
                                        &file_id,
                                        simple_svc,
                                        &proto,
                                        &url,
                                        mline,
                                    );
                                }
                            } else if simple == "Channel"
                                && let Some(ch) = resolve_java_ann_arg(
                                    arena,
                                    *arguments,
                                    src,
                                    &env,
                                    &["value"],
                                )
                            {
                                let is_pub = is_jvm_channel_emitter(field_type);
                                emit_java_topic(
                                    &mut out.parsed,
                                    &mut seen_nodes,
                                    ctx.file_path,
                                    &tid,
                                    &file_id,
                                    "smallrye",
                                    &ch,
                                    is_pub,
                                    false,
                                    mline,
                                    None,
                                );
                            }
                        }
                    }
                    NodePayload::FunctionDeclaration {
                        name: fname_slice,
                        modifiers,
                        annotations: fanns,
                        parameters: fparams,
                        return_type,
                        body,
                        ..
                    } => {
                        let fn_name = arena.slice_trimmed(*fname_slice, src);
                        let (fn_sl, _) = mnode.span.start_pos_1based();
                        let fn_end_line = (mnode.span.end_line + 1).max(fn_sl);
                        let fn_id = fn_id_by_owner_name_line
                            .get(&(tname.to_owned(), fn_name.to_owned(), fn_sl))
                            .or_else(|| fn_id_by_name_line.get(&(fn_name.to_owned(), fn_sl)))
                            .cloned()
                            .unwrap_or_else(|| ids::function_id(ctx.file_path, fn_name));

                        // Inspect parameter types & annotations (`@Channel`, `@RequestBody`, `@Argument`, Spring/Axon events)
                        let mut first_param_type: Option<String> = None;
                        let mut request_body_type: Option<String> = None;
                        let mut graphql_arg_type: Option<String> = None;
                        let mut fallback_body_type: Option<String> = None;
                        let mut method_param_types: Vec<String> = Vec::new();
                        for &pid in arena.children_of(*fparams) {
                            if let Some(pnode) = arena.get(pid)
                                && let NodePayload::ParameterDeclaration {
                                    name: pname_slice,
                                    type_ref: ptype_ref,
                                    annotations: panns,
                                    ..
                                } = &pnode.payload
                            {
                                let (pline, _) = pnode.span.start_pos_1based();
                                let pname = arena.slice_trimmed(*pname_slice, src);
                                let ptype_raw = ptype_ref
                                    .and_then(|tr| arena.get(tr))
                                    .map(|tn| tn.span.slice().as_trimmed(src))
                                    .unwrap_or("");
                                if !pname.is_empty() && !ptype_raw.is_empty() {
                                    var_types
                                        .entry(pname.to_owned())
                                        .or_insert_with(|| ptype_raw.to_owned());
                                }
                                let ptype_clean = clean_jvm_type_leaf(ptype_raw);
                                if !ptype_clean.is_empty() {
                                    if first_param_type.is_none() {
                                        first_param_type = Some(ptype_clean.to_owned());
                                    }
                                    method_param_types.push(ptype_clean.to_owned());
                                }
                                let mut has_request_body = false;
                                let mut has_graphql_arg = false;
                                let mut has_skip_body_ann = false;
                                for &ann_id in arena.children_of(*panns) {
                                    if let Some(ann) = arena.get(ann_id)
                                        && let NodePayload::Annotation {
                                            name: aname,
                                            arguments,
                                        } = &ann.payload
                                    {
                                        let p_ann_simple = annotation_simple_name(
                                            arena.slice_trimmed(*aname, src),
                                        );
                                        if p_ann_simple == "RequestBody" {
                                            has_request_body = true;
                                        } else if p_ann_simple == "Argument" {
                                            has_graphql_arg = true;
                                        } else if matches!(
                                            p_ann_simple,
                                            "PathVariable" | "RequestParam" | "RequestHeader" | "CookieValue"
                                        ) {
                                            has_skip_body_ann = true;
                                        } else if p_ann_simple == "GrpcClient" {
                                            let svc_arg = resolve_java_ann_arg(
                                                arena,
                                                *arguments,
                                                src,
                                                &env,
                                                &["value", "name"],
                                            );
                                            let contract_svc = ptype_clean
                                                .strip_suffix("BlockingStub")
                                                .or_else(|| ptype_clean.strip_suffix("FutureStub"))
                                                .or_else(|| ptype_clean.strip_suffix("Stub"))
                                                .or_else(|| ptype_clean.strip_suffix("Client"))
                                                .filter(|s| !s.is_empty())
                                                .unwrap_or(ptype_clean);
                                            let svc_name = svc_arg
                                                .as_deref()
                                                .filter(|s| !s.is_empty())
                                                .or_else(|| {
                                                    (!contract_svc.is_empty())
                                                        .then_some(contract_svc)
                                                })
                                                .unwrap_or(pname);
                                            if !svc_name.is_empty() {
                                                let url = format!("grpc://{svc_name}");
                                                let caller = if !fn_id.is_empty() {
                                                    &fn_id
                                                } else if !tid.is_empty() {
                                                    &tid
                                                } else {
                                                    &file_id
                                                };
                                                if let Some(eid) = crate::emit_external_service_call(
                                                    &mut out.parsed,
                                                    ctx.file_path,
                                                    caller,
                                                    svc_name,
                                                    "GRPC",
                                                    &url,
                                                    pline,
                                                ) && !contract_svc.is_empty()
                                                    && let Some(ext_node) = out
                                                        .parsed
                                                        .nodes
                                                        .iter_mut()
                                                        .rev()
                                                        .find(|n| n.id == eid)
                                                {
                                                    ext_node.set_prop("contract", contract_svc);
                                                }
                                            }
                                        } else if p_ann_simple == "Channel"
                                            && let Some(ch) = resolve_java_ann_arg(
                                                arena,
                                                *arguments,
                                                src,
                                                &env,
                                                &["value"],
                                            )
                                        {
                                            let is_pub = is_jvm_channel_emitter(ptype_raw);
                                            emit_java_topic(
                                                &mut out.parsed,
                                                &mut seen_nodes,
                                                ctx.file_path,
                                                &tid,
                                                &file_id,
                                                "smallrye",
                                                &ch,
                                                is_pub,
                                                false,
                                                pline,
                                                None,
                                            );
                                        }
                                    }
                                }
                                if !ptype_clean.is_empty() {
                                    if has_request_body && request_body_type.is_none() {
                                        request_body_type = Some(ptype_clean.to_owned());
                                    } else if has_graphql_arg && graphql_arg_type.is_none() {
                                        graphql_arg_type = Some(ptype_clean.to_owned());
                                    } else if !has_skip_body_ann
                                        && fallback_body_type.is_none()
                                        && !is_jvm_scalar_or_framework_type(ptype_clean)
                                    {
                                        fallback_body_type = Some(ptype_clean.to_owned());
                                    }
                                }
                            }
                        }
                        let return_type_clean = return_type
                            .and_then(|rt| arena.get(rt))
                            .map(|tn| unwrap_jvm_return_type(tn.span.slice().as_trimmed(src)))
                            .filter(|s| !s.is_empty());

                        // `public static void main(...)`
                        if fn_name == "main" && modifiers.contains(SyntaxModifiers::STATIC) {
                            let ep_id =
                                ids::entrypoint_id(project_key, "main-method", "main");
                            if seen_nodes.insert(ep_id.clone()) {
                                out.parsed.add_node(
                                    ExtractedNode::new(&ep_id, NodeKind::EntryPoint, "main")
                                        .with_path(ctx.file_path)
                                        .with_file_path(ctx.file_path)
                                        .with_language("java")
                                        .with_line_range(fn_sl, fn_end_line)
                                        .with_prop("entrypoint_kind", "main-method"),
                                );
                            }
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

                        // Derived repository method lineage (JPA / Mongo / Panache / Hibernate DAO)
                        if let Some(ref entity_name) = repo_entity
                            && let Some(is_write) = classify_repo_method_op(fn_name)
                        {
                            let tbl_name = file_entity_tables
                                .get(entity_name.as_str())
                                .cloned()
                                .unwrap_or_else(|| entity_name.clone());
                            let tbl_id = ids::table_id(&tbl_name);
                            if seen_nodes.insert(tbl_id.clone()) {
                                out.parsed.add_node(
                                    ExtractedNode::new(&tbl_id, NodeKind::Table, tbl_name.as_str())
                                        .with_path(ctx.file_path)
                                        .with_file_path(ctx.file_path),
                                );
                            }
                            let rel = if is_write {
                                RelationshipKind::WritesTo
                            } else {
                                RelationshipKind::ReadsFrom
                            };
                            out.parsed.add_edge(ExtractedEdge::new(&fn_id, &tbl_id, rel));
                            if tbl_name != *entity_name {
                                // Also connect via UnresolvedRef so entity name matches @Table/@Document in another file
                                out.parsed.add_unresolved(
                                    UnresolvedRef::new(&fn_id, entity_name.as_str(), rel)
                                        .with_line(fn_sl),
                                );
                            }
                        }

                        // gRPC server method endpoints for `@GrpcService` classes
                        if is_grpc_service && !fn_name.is_empty() && fn_name != tname {
                            let raw_iface = out
                                .semantics
                                .base_types
                                .iter()
                                .find(|bt| bt.type_name == tname)
                                .map(|bt| bt.base_simple)
                                .filter(|s| !s.is_empty())
                                .unwrap_or(tname);
                            let svc_iface = raw_iface
                                .strip_suffix("CoroutineImplBase")
                                .or_else(|| raw_iface.strip_suffix("ImplBase"))
                                .filter(|s| !s.is_empty())
                                .unwrap_or(raw_iface);
                            let m_route = format!("/{svc_iface}/{fn_name}");
                            let ep_id = ids::endpoint_id(project_key, "GRPC", &m_route);
                            if seen_nodes.insert(ep_id.clone()) {
                                out.parsed.add_node(
                                    ExtractedNode::new(
                                        &ep_id,
                                        NodeKind::Endpoint,
                                        format!("GRPC:{m_route}"),
                                    )
                                    .with_path(ctx.file_path)
                                    .with_file_path(ctx.file_path)
                                    .with_language("java")
                                    .with_line_range(fn_sl, fn_sl)
                                    .with_prop("http_method", "GRPC")
                                    .with_prop("route", m_route.as_str())
                                    .with_prop("protocol", "GRPC")
                                    .with_prop("framework", "grpc"),
                                );
                            }
                            out.parsed.add_edge(ExtractedEdge::new(
                                &file_id,
                                &ep_id,
                                RelationshipKind::Exposes,
                            ));
                            out.parsed.add_edge(ExtractedEdge::new(
                                &ep_id,
                                &fn_id,
                                RelationshipKind::Triggers,
                            ));
                        }

                        // Dubbo method-level RPC endpoints
                        if let Some(ref proto) = dubbo_proto {
                            let raw_iface = dubbo_iface
                                .as_deref()
                                .map(|s| s.trim_end_matches(".class").rsplit('.').next().unwrap_or(s))
                                .or_else(|| {
                                    out.semantics
                                        .base_types
                                        .iter()
                                        .find(|bt| bt.type_name == tname)
                                        .map(|bt| bt.base_simple)
                                })
                                .filter(|s| !s.is_empty())
                                .unwrap_or(tname);
                            let svc_iface = raw_iface
                                .strip_suffix("ImplBase")
                                .or_else(|| raw_iface.strip_suffix("Stub"))
                                .filter(|s| !s.is_empty())
                                .unwrap_or(raw_iface);
                            if !fn_name.is_empty() && fn_name != tname {
                                has_dubbo_methods = true;
                                let m_route = format!("/{svc_iface}/{fn_name}");
                                let ep_id = ids::endpoint_id(project_key, "RPC", &m_route);
                                if seen_nodes.insert(ep_id.clone()) {
                                    out.parsed.add_node(
                                        ExtractedNode::new(
                                            &ep_id,
                                            NodeKind::Endpoint,
                                            format!("RPC:{m_route}"),
                                        )
                                        .with_path(ctx.file_path)
                                        .with_file_path(ctx.file_path)
                                        .with_language("java")
                                        .with_line_range(fn_sl, fn_sl)
                                        .with_prop("http_method", "RPC")
                                        .with_prop("route", m_route.as_str())
                                        .with_prop("protocol", proto.as_str())
                                        .with_prop("framework", "dubbo"),
                                    );
                                }
                                out.parsed.add_edge(ExtractedEdge::new(
                                    &file_id,
                                    &ep_id,
                                    RelationshipKind::Exposes,
                                ));
                                out.parsed.add_edge(ExtractedEdge::new(
                                    &ep_id,
                                    &fn_id,
                                    RelationshipKind::Triggers,
                                ));
                            }
                        }

                        // Method-level annotation walk (Spring MVC, JAX-RS, GraphQL, Security, Events, Axon, Dagger)
                        let mut method_sub_path: Option<String> = None;
                        let mut method_http_verbs: Vec<(&'static str, u32)> = Vec::new();
                        let mut spring_routes: Vec<(&'static str, String, u32)> = Vec::new();
                        let mut graphql_routes: Vec<(&'static str, &'static str, String, u32)> =
                            Vec::new();
                        let mut method_roles: Vec<String> = class_roles.clone();
                        let mut method_is_anonymous = class_is_anonymous;
                        let mut has_dagger_di = false;
                        for &ann_id in arena.children_of(*fanns) {
                            let Some(ann) = arena.get(ann_id) else {
                                continue;
                            };
                            let NodePayload::Annotation {
                                name: aname,
                                arguments,
                            } = &ann.payload
                            else {
                                continue;
                            };
                            let simple =
                                annotation_simple_name(arena.slice_trimmed(*aname, src));
                            let (ann_line, _) = ann.span.start_pos_1based();
                            match simple {
                                "Path" => {
                                    method_sub_path = resolve_java_ann_arg(
                                        arena,
                                        *arguments,
                                        src,
                                        &env,
                                        &["value", "path"],
                                    );
                                }
                                "GET" => method_http_verbs.push(("GET", ann_line)),
                                "POST" => method_http_verbs.push(("POST", ann_line)),
                                "PUT" => method_http_verbs.push(("PUT", ann_line)),
                                "DELETE" => method_http_verbs.push(("DELETE", ann_line)),
                                "PATCH" => method_http_verbs.push(("PATCH", ann_line)),
                                "GetMapping" | "Get" => {
                                    let sub = resolve_java_ann_arg(
                                        arena,
                                        *arguments,
                                        src,
                                        &env,
                                        &["value", "path", "uri"],
                                    )
                                    .unwrap_or_default();
                                    spring_routes.push(("GET", sub, ann_line));
                                }
                                "PostMapping" | "Post" => {
                                    let sub = resolve_java_ann_arg(
                                        arena,
                                        *arguments,
                                        src,
                                        &env,
                                        &["value", "path", "uri"],
                                    )
                                    .unwrap_or_default();
                                    spring_routes.push(("POST", sub, ann_line));
                                }
                                "PutMapping" | "Put" => {
                                    let sub = resolve_java_ann_arg(
                                        arena,
                                        *arguments,
                                        src,
                                        &env,
                                        &["value", "path", "uri"],
                                    )
                                    .unwrap_or_default();
                                    spring_routes.push(("PUT", sub, ann_line));
                                }
                                "DeleteMapping" | "Delete" => {
                                    let sub = resolve_java_ann_arg(
                                        arena,
                                        *arguments,
                                        src,
                                        &env,
                                        &["value", "path", "uri"],
                                    )
                                    .unwrap_or_default();
                                    spring_routes.push(("DELETE", sub, ann_line));
                                }
                                "PatchMapping" | "Patch" => {
                                    let sub = resolve_java_ann_arg(
                                        arena,
                                        *arguments,
                                        src,
                                        &env,
                                        &["value", "path", "uri"],
                                    )
                                    .unwrap_or_default();
                                    spring_routes.push(("PATCH", sub, ann_line));
                                }
                                "RequestMapping" => {
                                    let sub = resolve_java_ann_arg(
                                        arena,
                                        *arguments,
                                        src,
                                        &env,
                                        &["value", "path", "uri"],
                                    )
                                    .unwrap_or_default();
                                    let req_verb = resolve_java_request_mapping_verb(
                                        arena, *arguments, src,
                                    );
                                    spring_routes.push((req_verb, sub, ann_line));
                                }
                                "QueryMapping" | "DgsQuery" | "SchemaMapping" | "DgsData" => {
                                    let field = resolve_java_ann_arg(
                                        arena,
                                        *arguments,
                                        src,
                                        &env,
                                        &["field", "name", "value"],
                                    )
                                    .unwrap_or_else(|| fn_name.to_owned());
                                    graphql_routes.push(("QUERY", "query", field, ann_line));
                                }
                                "MutationMapping" | "DgsMutation" => {
                                    let field = resolve_java_ann_arg(
                                        arena,
                                        *arguments,
                                        src,
                                        &env,
                                        &["field", "name", "value"],
                                    )
                                    .unwrap_or_else(|| fn_name.to_owned());
                                    graphql_routes.push(("MUTATION", "mutation", field, ann_line));
                                }
                                "SubscriptionMapping" | "DgsSubscription" => {
                                    let field = resolve_java_ann_arg(
                                        arena,
                                        *arguments,
                                        src,
                                        &env,
                                        &["field", "name", "value"],
                                    )
                                    .unwrap_or_else(|| fn_name.to_owned());
                                    graphql_routes.push((
                                        "SUBSCRIPTION",
                                        "subscription",
                                        field,
                                        ann_line,
                                    ));
                                }
                                "RolesAllowed" | "Secured" | "PreAuthorize" => {
                                    extract_jvm_security_roles(
                                        arena,
                                        *arguments,
                                        src,
                                        simple,
                                        &env,
                                        &mut method_roles,
                                        &mut method_is_anonymous,
                                    );
                                }
                                "PermitAll" | "Anonymous" | "AnonymousAllowed" => {
                                    method_roles.clear();
                                    method_is_anonymous = true;
                                }
                                "EventListener" | "TransactionalEventListener" => {
                                    let ev_name = resolve_java_ann_arg(
                                        arena,
                                        *arguments,
                                        src,
                                        &env,
                                        &["classes", "value"],
                                    )
                                    .map(|s| s.trim_end_matches(".class").rsplit('.').next().unwrap_or(&s).to_owned())
                                    .or_else(|| first_param_type.clone());
                                    if let Some(ev) = ev_name.filter(|s| !s.is_empty()) {
                                        emit_java_topic(
                                            &mut out.parsed,
                                            &mut seen_nodes,
                                            ctx.file_path,
                                            &fn_id,
                                            &file_id,
                                            "spring",
                                            &ev,
                                            false,
                                            false,
                                            ann_line,
                                            None,
                                        );
                                    }
                                }
                                "CommandHandler" | "EventHandler" | "EventSourcingHandler"
                                | "QueryHandler" => {
                                    if let Some(ref pty) = first_param_type {
                                        emit_java_topic(
                                            &mut out.parsed,
                                            &mut seen_nodes,
                                            ctx.file_path,
                                            &fn_id,
                                            &file_id,
                                            "axon",
                                            pty,
                                            false,
                                            false,
                                            ann_line,
                                            None,
                                        );
                                    }
                                }
                                "Provides" | "Binds" | "Inject" => {
                                    has_dagger_di = true;
                                }
                                "Consume" | "EndpointInject" if has_camel_import => {
                                    if let Some(uri) = resolve_java_ann_arg(
                                        arena,
                                        *arguments,
                                        src,
                                        &env,
                                        &["value", "uri"],
                                    ) && !uri.is_empty()
                                    {
                                        emit_java_topic(
                                            &mut out.parsed,
                                            &mut seen_nodes,
                                            ctx.file_path,
                                            &fn_id,
                                            &file_id,
                                            "camel",
                                            &uri,
                                            false,
                                            false,
                                            ann_line,
                                            None,
                                        );
                                    }
                                }
                                "PayloadRoot" | "WebMethod" | "SoapAction" => {
                                    let op = resolve_java_ann_arg(
                                        arena,
                                        *arguments,
                                        src,
                                        &env,
                                        &["localPart", "operationName", "action", "value", "name"],
                                    )
                                    .unwrap_or_else(|| fn_name.to_owned());
                                    let route = normalize_http_route("", &op);
                                    let ep_id = ids::endpoint_id(project_key, "SOAP", &route);
                                    if seen_nodes.insert(ep_id.clone()) {
                                        out.parsed.add_node(
                                            ExtractedNode::new(
                                                &ep_id,
                                                NodeKind::Endpoint,
                                                format!("SOAP:{route}"),
                                            )
                                            .with_path(ctx.file_path)
                                            .with_file_path(ctx.file_path)
                                            .with_language("java")
                                            .with_line_range(ann_line, ann_line)
                                            .with_prop("http_method", "SOAP")
                                            .with_prop("route", route.as_str())
                                            .with_prop("protocol", "SOAP"),
                                        );
                                    }
                                    out.parsed.add_edge(ExtractedEdge::new(
                                        &file_id,
                                        &ep_id,
                                        RelationshipKind::Exposes,
                                    ));
                                    out.parsed.add_edge(ExtractedEdge::new(
                                        &ep_id,
                                        &fn_id,
                                        RelationshipKind::Triggers,
                                    ));
                                }
                                "Incoming" | "Observer" => {
                                    if let Some(ch) = resolve_java_ann_arg(
                                        arena,
                                        *arguments,
                                        src,
                                        &env,
                                        &["value"],
                                    ) {
                                        let broker = if simple == "Observer" {
                                            "seam"
                                        } else {
                                            "smallrye"
                                        };
                                        emit_java_topic(
                                            &mut out.parsed,
                                            &mut seen_nodes,
                                            ctx.file_path,
                                            &fn_id,
                                            &file_id,
                                            broker,
                                            &ch,
                                            false,
                                            simple == "Incoming",
                                            ann_line,
                                            Some((project_key, fn_name)),
                                        );
                                    }
                                }
                                "Outgoing" | "RaiseEvent" => {
                                    if let Some(ch) = resolve_java_ann_arg(
                                        arena,
                                        *arguments,
                                        src,
                                        &env,
                                        &["value"],
                                    ) {
                                        let broker = if simple == "RaiseEvent" {
                                            "seam"
                                        } else {
                                            "smallrye"
                                        };
                                        emit_java_topic(
                                            &mut out.parsed,
                                            &mut seen_nodes,
                                            ctx.file_path,
                                            &fn_id,
                                            &file_id,
                                            broker,
                                            &ch,
                                            true,
                                            false,
                                            ann_line,
                                            None,
                                        );
                                    }
                                }
                                "KafkaListener" | "KafkaHandler" | "RabbitListener"
                                | "JmsListener" | "SqsListener" => {
                                    let broker = match simple {
                                        "RabbitListener" => "rabbitmq",
                                        "JmsListener" => "jms",
                                        "SqsListener" => "sqs",
                                        _ => "kafka",
                                    };
                                    let topics = resolve_java_ann_arg_list(
                                        arena,
                                        *arguments,
                                        src,
                                        &env,
                                        &[
                                            "topics",
                                            "queues",
                                            "destination",
                                            "value",
                                            "topicPattern",
                                            "queuesToDeclare",
                                        ],
                                    );
                                    for t in topics {
                                        emit_java_topic(
                                            &mut out.parsed,
                                            &mut seen_nodes,
                                            ctx.file_path,
                                            &fn_id,
                                            &file_id,
                                            broker,
                                            &t,
                                            false,
                                            true,
                                            ann_line,
                                            Some((project_key, fn_name)),
                                        );
                                    }
                                }
                                "Scheduled" => {
                                    let cron = resolve_java_ann_arg(
                                        arena,
                                        *arguments,
                                        src,
                                        &env,
                                        &["cron"],
                                    );
                                    let ep_name = match cron {
                                        Some(ref c) if !c.is_empty() => format!("{fn_name} ({c})"),
                                        _ => fn_name.to_owned(),
                                    };
                                    let ep_id =
                                        ids::entrypoint_id(project_key, "scheduled", &ep_name);
                                    if seen_nodes.insert(ep_id.clone()) {
                                        out.parsed.add_node(
                                            ExtractedNode::new(
                                                &ep_id,
                                                NodeKind::EntryPoint,
                                                ep_name.as_str(),
                                            )
                                            .with_path(ctx.file_path)
                                            .with_file_path(ctx.file_path)
                                            .with_language("java")
                                            .with_line_range(ann_line, fn_end_line)
                                            .with_prop("entrypoint_kind", "scheduled"),
                                        );
                                    }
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
                                "Async" => {
                                    let api_id = ids::symbol_id(
                                        ctx.file_path,
                                        NodeKind::ApiInUse,
                                        "Spring:Async",
                                    );
                                    if seen_nodes.insert(api_id.clone()) {
                                        out.parsed.add_node(
                                            ExtractedNode::new(
                                                &api_id,
                                                NodeKind::ApiInUse,
                                                "Spring:Async",
                                            )
                                            .with_path(ctx.file_path)
                                            .with_file_path(ctx.file_path)
                                            .with_language("java"),
                                        );
                                    }
                                    out.parsed.add_edge(ExtractedEdge::new(
                                        &fn_id,
                                        &api_id,
                                        RelationshipKind::UsesApi,
                                    ));
                                }
                                "Cacheable" | "CacheEvict" | "CachePut" => {
                                    let cache_name = resolve_java_ann_arg(
                                        arena,
                                        *arguments,
                                        src,
                                        &env,
                                        &["value", "cacheNames"],
                                    )
                                    .unwrap_or_else(|| "cache".to_owned());
                                    let api_id = ids::symbol_id(
                                        ctx.file_path,
                                        NodeKind::ApiInUse,
                                        &format!("Spring:{simple}"),
                                    );
                                    if seen_nodes.insert(api_id.clone()) {
                                        out.parsed.add_node(
                                            ExtractedNode::new(
                                                &api_id,
                                                NodeKind::ApiInUse,
                                                format!("Spring:{simple}"),
                                            )
                                            .with_path(ctx.file_path)
                                            .with_file_path(ctx.file_path)
                                            .with_language("java"),
                                        );
                                    }
                                    out.parsed.add_edge(ExtractedEdge::new(
                                        &fn_id,
                                        &api_id,
                                        RelationshipKind::UsesApi,
                                    ));
                                    let cache_id = format!("cache:{}", cache_name.to_ascii_lowercase());
                                    let cache_rel = match simple {
                                        "CachePut" => RelationshipKind::WritesCache,
                                        "CacheEvict" => RelationshipKind::InvalidatesCache,
                                        _ => RelationshipKind::ReadsCache,
                                    };
                                    if seen_nodes.insert(cache_id.clone()) {
                                        out.parsed.add_node(
                                            ExtractedNode::new(
                                                &cache_id,
                                                NodeKind::Cache,
                                                cache_name.as_str(),
                                            )
                                            .with_path(ctx.file_path)
                                            .with_file_path(ctx.file_path)
                                            .with_prop("engine", "memory"),
                                        );
                                    }
                                    out.parsed.add_edge(ExtractedEdge::new(
                                        &fn_id,
                                        &cache_id,
                                        cache_rel,
                                    ));
                                }
                                _ => {}
                            }
                        }

                        if (has_dagger_di || has_dagger_import) && (!method_param_types.is_empty() || return_type_clean.is_some()) {
                            for pty in &method_param_types {
                                if !is_jvm_scalar_or_framework_type(pty) {
                                    out.parsed.add_unresolved(
                                        UnresolvedRef::new(&fn_id, pty.as_str(), RelationshipKind::DependsOn)
                                            .with_line(fn_sl),
                                    );
                                }
                            }
                            if let Some(ref rty) = return_type_clean
                                && !is_jvm_scalar_or_framework_type(rty)
                            {
                                out.parsed.add_unresolved(
                                    UnresolvedRef::new(&fn_id, rty.as_str(), RelationshipKind::DependsOn)
                                        .with_line(fn_sl),
                                );
                            }
                        }

                        let req_type_rest = request_body_type.clone().or_else(|| fallback_body_type.clone());
                        let roles_prop = (!method_roles.is_empty()).then(|| {
                            let mut uniq = Vec::new();
                            for r in &method_roles {
                                if !uniq.contains(r) {
                                    uniq.push(r.clone());
                                }
                            }
                            uniq.join(",")
                        });

                        for (verb, sub_path, vline) in spring_routes {
                            let composed = normalize_http_route(&class_route_prefix, &sub_path);
                            if is_external_client {
                                let svc = client_service_name
                                    .as_deref()
                                    .filter(|s| !s.is_empty())
                                    .unwrap_or(tname);
                                let url = compose_jvm_client_url(
                                    svc,
                                    client_base_uri.as_deref(),
                                    &composed,
                                );
                                if let Some(eid) = crate::emit_external_service_call(
                                    &mut out.parsed,
                                    ctx.file_path,
                                    &fn_id,
                                    svc,
                                    verb,
                                    &url,
                                    vline,
                                ) && let Some(ext_node) = out
                                    .parsed
                                    .nodes
                                    .iter_mut()
                                    .rev()
                                    .find(|n| n.id == eid)
                                {
                                    ext_node.set_prop("path", composed.as_str());
                                }
                                continue;
                            }
                            let ep_id = ids::endpoint_id(project_key, verb, &composed);
                            if let Some(existing) = out.parsed.nodes.iter_mut().find(|n| n.id == ep_id)
                            {
                                if let Some(ref rt) = req_type_rest {
                                    existing.set_prop("request_type", rt.as_str());
                                }
                                if let Some(ref resp) = return_type_clean {
                                    existing.set_prop("response_type", resp.as_str());
                                }
                                if let Some(ref r) = roles_prop {
                                    existing.set_prop("required_roles", r.as_str());
                                }
                                if method_is_anonymous {
                                    existing.set_prop("is_anonymous", true);
                                }
                            } else {
                                if seen_nodes.insert(ep_id.clone()) {
                                    let mut ep = ExtractedNode::new(
                                        &ep_id,
                                        NodeKind::Endpoint,
                                        format!("{verb}:{composed}"),
                                    )
                                    .with_path(ctx.file_path)
                                    .with_file_path(ctx.file_path)
                                    .with_language("java")
                                    .with_line_range(vline, vline)
                                    .with_prop("http_method", verb)
                                    .with_prop("route", composed.as_str())
                                    .with_prop("protocol", "REST");
                                    if let Some(ref rt) = req_type_rest {
                                        ep = ep.with_prop("request_type", rt.as_str());
                                    }
                                    if let Some(ref resp) = return_type_clean {
                                        ep = ep.with_prop("response_type", resp.as_str());
                                    }
                                    if let Some(ref r) = roles_prop {
                                        ep = ep.with_prop("required_roles", r.as_str());
                                    }
                                    if method_is_anonymous {
                                        ep = ep.with_prop("is_anonymous", true);
                                    }
                                    out.parsed.add_node(ep);
                                }
                                out.parsed.add_edge(ExtractedEdge::new(
                                    &file_id,
                                    &ep_id,
                                    RelationshipKind::Exposes,
                                ));
                                out.parsed.add_edge(ExtractedEdge::new(
                                    &ep_id,
                                    &fn_id,
                                    RelationshipKind::Triggers,
                                ));
                            }
                        }

                        let req_type_gql = graphql_arg_type.or_else(|| first_param_type.clone());
                        for (verb, op_type, field, gline) in graphql_routes {
                            let ep_id = ids::endpoint_id(project_key, verb, &field);
                            if let Some(existing) = out.parsed.nodes.iter_mut().find(|n| n.id == ep_id)
                            {
                                existing.set_prop("operation_type", op_type);
                                if let Some(ref rt) = req_type_gql {
                                    existing.set_prop("request_type", rt.as_str());
                                }
                                if let Some(ref resp) = return_type_clean {
                                    existing.set_prop("response_type", resp.as_str());
                                }
                                if let Some(ref r) = roles_prop {
                                    existing.set_prop("required_roles", r.as_str());
                                }
                                if method_is_anonymous {
                                    existing.set_prop("is_anonymous", true);
                                }
                            } else if seen_nodes.insert(ep_id.clone()) {
                                let mut ep = ExtractedNode::new(
                                    &ep_id,
                                    NodeKind::Endpoint,
                                    format!("{verb}:{field}"),
                                )
                                .with_path(ctx.file_path)
                                .with_file_path(ctx.file_path)
                                .with_language("java")
                                .with_line_range(gline, gline)
                                .with_prop("http_method", verb)
                                .with_prop("route", field.as_str())
                                .with_prop("protocol", "GraphQL")
                                .with_prop("operation_type", op_type);
                                if let Some(ref rt) = req_type_gql {
                                    ep = ep.with_prop("request_type", rt.as_str());
                                }
                                if let Some(ref resp) = return_type_clean {
                                    ep = ep.with_prop("response_type", resp.as_str());
                                }
                                if let Some(ref r) = roles_prop {
                                    ep = ep.with_prop("required_roles", r.as_str());
                                }
                                if method_is_anonymous {
                                    ep = ep.with_prop("is_anonymous", true);
                                }
                                out.parsed.add_node(ep);
                                out.parsed.add_edge(ExtractedEdge::new(
                                    &file_id,
                                    &ep_id,
                                    RelationshipKind::Exposes,
                                ));
                                out.parsed.add_edge(ExtractedEdge::new(
                                    &ep_id,
                                    &fn_id,
                                    RelationshipKind::Triggers,
                                ));
                            }
                        }

                        if !method_http_verbs.is_empty()
                            && (!class_route_prefix.is_empty() || method_sub_path.is_some())
                        {
                            let composed = normalize_http_route(
                                &class_route_prefix,
                                method_sub_path.as_deref().unwrap_or(""),
                            );
                            for (verb, vline) in method_http_verbs {
                                if is_external_client {
                                    let svc = client_service_name
                                        .as_deref()
                                        .filter(|s| !s.is_empty())
                                        .unwrap_or(tname);
                                    let url = compose_jvm_client_url(
                                        svc,
                                        client_base_uri.as_deref(),
                                        &composed,
                                    );
                                    if let Some(eid) = crate::emit_external_service_call(
                                        &mut out.parsed,
                                        ctx.file_path,
                                        &fn_id,
                                        svc,
                                        verb,
                                        &url,
                                        vline,
                                    ) && let Some(ext_node) = out
                                        .parsed
                                        .nodes
                                        .iter_mut()
                                        .rev()
                                        .find(|n| n.id == eid)
                                    {
                                        ext_node.set_prop("path", composed.as_str());
                                    }
                                    continue;
                                }
                                let ep_id = ids::endpoint_id(project_key, verb, &composed);
                                if seen_nodes.insert(ep_id.clone()) {
                                    let mut ep = ExtractedNode::new(
                                        &ep_id,
                                        NodeKind::Endpoint,
                                        format!("{verb}:{composed}"),
                                    )
                                    .with_path(ctx.file_path)
                                    .with_file_path(ctx.file_path)
                                    .with_language("java")
                                    .with_line_range(vline, vline)
                                    .with_prop("http_method", verb)
                                    .with_prop("route", composed.as_str())
                                    .with_prop("protocol", "REST");
                                    if let Some(ref rt) = req_type_rest {
                                        ep = ep.with_prop("request_type", rt.as_str());
                                    }
                                    if let Some(ref resp) = return_type_clean {
                                        ep = ep.with_prop("response_type", resp.as_str());
                                    }
                                    if let Some(ref r) = roles_prop {
                                        ep = ep.with_prop("required_roles", r.as_str());
                                    }
                                    if method_is_anonymous {
                                        ep = ep.with_prop("is_anonymous", true);
                                    }
                                    out.parsed.add_node(ep);
                                }
                                out.parsed.add_edge(ExtractedEdge::new(
                                    &file_id,
                                    &ep_id,
                                    RelationshipKind::Exposes,
                                ));
                                out.parsed.add_edge(ExtractedEdge::new(
                                    &ep_id,
                                    &fn_id,
                                    RelationshipKind::Triggers,
                                ));
                            }
                        }

                        // Scan method body for JDBC literals & partial HTTP URLs (`"https://..." + id`)
                        if let Some(body_id) = *body {
                            let fn_env = env.with_function_body(arena, body_id, src);
                            scan_jvm_body_urls_and_jdbc(
                                arena,
                                body_id,
                                src,
                                ctx.file_path,
                                &fn_id,
                                &fn_env,
                                &mut seen_nodes,
                                out,
                            );
                        }
                    }
                    _ => {}
                }
            }
            if !has_dubbo_methods
                && let Some(ref proto) = dubbo_proto
            {
                let raw_iface = dubbo_iface
                    .as_deref()
                    .map(|s| s.trim_end_matches(".class").rsplit('.').next().unwrap_or(s))
                    .or_else(|| {
                        out.semantics
                            .base_types
                            .iter()
                            .find(|bt| bt.type_name == tname)
                            .map(|bt| bt.base_simple)
                    })
                    .filter(|s| !s.is_empty())
                    .unwrap_or(tname);
                let svc_iface = raw_iface
                    .strip_suffix("ImplBase")
                    .or_else(|| raw_iface.strip_suffix("Stub"))
                    .filter(|s| !s.is_empty())
                    .unwrap_or(raw_iface);
                let svc_route = format!("/{svc_iface}");
                let svc_ep_id = ids::endpoint_id(project_key, "RPC", &svc_route);
                let (tline, _) = node.span.start_pos_1based();
                if seen_nodes.insert(svc_ep_id.clone()) {
                    out.parsed.add_node(
                        ExtractedNode::new(
                            &svc_ep_id,
                            NodeKind::Endpoint,
                            format!("RPC:{svc_route}"),
                        )
                        .with_path(ctx.file_path)
                        .with_file_path(ctx.file_path)
                        .with_language("java")
                        .with_line_range(tline, tline)
                        .with_prop("http_method", "RPC")
                        .with_prop("route", svc_route.as_str())
                        .with_prop("protocol", proto.as_str())
                        .with_prop("framework", "dubbo"),
                    );
                }
                out.parsed.add_edge(ExtractedEdge::new(
                    &file_id,
                    &svc_ep_id,
                    RelationshipKind::Exposes,
                ));
                if !tid.is_empty() {
                    out.parsed.add_edge(ExtractedEdge::new(
                        &svc_ep_id,
                        &tid,
                        RelationshipKind::Triggers,
                    ));
                }
            }
            return false;
        }
        true
    });

    // 2. Call-site semantic resolution (Spring Events, Axon, Camel, Pulsar, jOOQ)
    let calls: Vec<_> = out.semantics.calls.clone();
    for call in &calls {
        let leaf_m = call.method.rsplit('.').next().unwrap_or(call.method);
        if (has_spring_events || leaf_m == "publishEvent")
            && leaf_m == "publishEvent"
            && let Some(arg0) = call.args.first()
            && let Some(ev) = resolve_jvm_event_arg(arg0.raw, arg0.string_value.as_deref(), &var_types)
        {
            emit_java_topic(
                &mut out.parsed,
                &mut seen_nodes,
                ctx.file_path,
                &call.enclosing_id,
                &file_id,
                "spring",
                &ev,
                true,
                false,
                call.line,
                None,
            );
        }
        if has_axon_import
            && matches!(leaf_m, "send" | "sendAndWait" | "publish" | "apply")
        {
            let recv_low = call.receiver.trim().to_ascii_lowercase();
            let axon_recv_ok = if leaf_m == "apply" {
                recv_low.is_empty() || recv_low.ends_with("aggregatelifecycle")
            } else {
                recv_low.is_empty()
                    || recv_low.contains("gateway")
                    || recv_low.contains("bus")
                    || recv_low.contains("lifecycle")
                    || recv_low.contains("axon")
                    || recv_low.contains("dispatcher")
                    || recv_low.contains("emitter")
                    || recv_low.contains("publisher")
            };
            if axon_recv_ok
                && let Some(arg0) = call.args.first()
                && let Some(ev) =
                    resolve_jvm_event_arg(arg0.raw, arg0.string_value.as_deref(), &var_types)
            {
                emit_java_topic(
                    &mut out.parsed,
                    &mut seen_nodes,
                    ctx.file_path,
                    &call.enclosing_id,
                    &file_id,
                    "axon",
                    &ev,
                    true,
                    false,
                    call.line,
                    None,
                );
            }
        }
        if has_camel_import {
            if matches!(leaf_m, "from" | "fromF")
                && let Some(uri) = call.args.first().and_then(|a| a.string_value.as_deref()).filter(|s| !s.is_empty())
            {
                emit_java_topic(
                    &mut out.parsed,
                    &mut seen_nodes,
                    ctx.file_path,
                    &call.enclosing_id,
                    &file_id,
                    "camel",
                    uri,
                    false,
                    false,
                    call.line,
                    None,
                );
            } else if matches!(leaf_m, "to" | "toD" | "wireTap" | "sendBody" | "requestBody")
                && let Some(uri) = call.args.first().and_then(|a| a.string_value.as_deref()).filter(|s| !s.is_empty())
            {
                emit_java_topic(
                    &mut out.parsed,
                    &mut seen_nodes,
                    ctx.file_path,
                    &call.enclosing_id,
                    &file_id,
                    "camel",
                    uri,
                    true,
                    false,
                    call.line,
                    None,
                );
            }
        }
        if has_pulsar_import
            && leaf_m == "topic"
            && let Some(t) = call.args.first().and_then(|a| a.string_value.as_deref()).filter(|s| !s.is_empty())
        {
            let is_pub = call.receiver.to_ascii_lowercase().contains("producer");
            emit_java_topic(
                &mut out.parsed,
                &mut seen_nodes,
                ctx.file_path,
                &call.enclosing_id,
                &file_id,
                "pulsar",
                t,
                is_pub,
                false,
                call.line,
                None,
            );
        }
        if has_jooq_import
            && matches!(leaf_m, "selectFrom" | "insertInto" | "update" | "deleteFrom")
            && let Some(arg0) = call.args.first()
            && let Some(tbl) = extract_jooq_table_name(arg0.raw, arg0.string_value.as_deref())
        {
            let tbl_id = ids::table_id(&tbl);
            if seen_nodes.insert(tbl_id.clone()) {
                out.parsed.add_node(
                    ExtractedNode::new(&tbl_id, NodeKind::Table, tbl.as_str())
                        .with_path(ctx.file_path)
                        .with_file_path(ctx.file_path)
                        .with_prop("engine", "jOOQ"),
                );
            }
            let rel = if leaf_m == "selectFrom" {
                RelationshipKind::ReadsFrom
            } else {
                RelationshipKind::WritesTo
            };
            out.parsed.add_edge(ExtractedEdge::new(&call.enclosing_id, &tbl_id, rel));
        }
    }
}

/// Kotlin UAST-only hook: sets `package`, promotes `fun main` to `EntryPoint`, and extracts
/// Ktor routing DSL (`routing { route("/prefix") { get/post/... } }`) endpoints purely from UAST.
pub fn apply_kotlin_uast_semantics<'a>(
    arena: &UastArena,
    root: NodeId,
    ctx: &SemanticFileContext<'a>,
    out: &mut UastExtractOutput<'a>,
) {
    let file_id = ctx.file_id();
    let project_key = ctx.project_name.or(ctx.project_id).unwrap_or("default");

    if let Some(ref ns) = out.file_namespace
        && let Some(file_node) = out.parsed.nodes.first_mut()
    {
        file_node.set_prop("package", ns.as_str());
    }

    if !out.is_test {
        let mut seen_nodes: FxHashSet<String> =
            out.parsed.nodes.iter().map(|n| n.id.clone()).collect();
        let mut main_fns: Vec<(String, u32, u32)> = out
            .semantics
            .methods
            .iter()
            .filter(|m| m.method_name == "main" && !m.is_test && !m.method_id.is_empty())
            .map(|m| (m.method_id.clone(), m.line, m.line))
            .collect();
        if main_fns.is_empty() {
            main_fns = out
                .parsed
                .nodes
                .iter()
                .filter(|n| {
                    n.kind == NodeKind::Function
                        && n.name == "main"
                        && n.prop("is_test").and_then(|v| v.as_bool()) != Some(true)
                })
                .map(|n| {
                    let sl = n.prop("start_line").and_then(|v| v.as_u64()).unwrap_or(1) as u32;
                    let el = n
                        .prop("end_line")
                        .and_then(|v| v.as_u64())
                        .unwrap_or(sl as u64) as u32;
                    (n.id.clone(), sl, el)
                })
                .collect();
        }
        for (fn_id, sl, el) in main_fns {
            let ep_id = ids::entrypoint_id(project_key, "main-method", "main");
            if seen_nodes.insert(ep_id.clone()) {
                out.parsed.add_node(
                    ExtractedNode::new(&ep_id, NodeKind::EntryPoint, "main")
                        .with_path(ctx.file_path)
                        .with_file_path(ctx.file_path)
                        .with_language("kotlin")
                        .with_line_range(sl, el)
                        .with_prop("entrypoint_kind", "main-method"),
                );
            }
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

        // Ktor routing DSL traversal (both `routing { ... }` and `fun Route.*()` extension functions)
        let has_ktor = out
            .imports
            .iter()
            .any(|i| i.starts_with("io.ktor.server"));
        if has_ktor {
            let mut seen_eps = seen_nodes.clone();
            walk_ktor_routes(
                arena,
                root,
                ctx.source,
                ctx.file_path,
                &file_id,
                project_key,
                "",
                false,
                &mut seen_eps,
                out,
            );
            seen_nodes.extend(seen_eps);
        }

        apply_kotlin_room_exposed_and_flutter(
            arena,
            root,
            ctx,
            project_key,
            &file_id,
            &mut seen_nodes,
            out,
        );

        // Emit canonical `GRPC:/<Service>` endpoints for Kotlin gRPC `*CoroutineImplBase` / `*ImplBase`
        for bt in &out.semantics.base_types {
            if bt.is_test {
                continue;
            }
            let svc = bt
                .base_simple
                .strip_suffix("CoroutineImplBase")
                .or_else(|| bt.base_simple.strip_suffix("ImplBase"))
                .filter(|s| !s.is_empty());
            if let Some(svc_name) = svc {
                let route = format!("/{svc_name}");
                let ep_id = ids::endpoint_id(project_key, "GRPC", &route);
                let ep_name = format!("GRPC:{route}");
                if seen_nodes.insert(ep_id.clone()) {
                    out.parsed.add_node(
                        ExtractedNode::new(&ep_id, NodeKind::Endpoint, ep_name)
                            .with_path(ctx.file_path)
                            .with_file_path(ctx.file_path)
                            .with_language("kotlin")
                            .with_line_range(bt.line, bt.line)
                            .with_prop("http_method", "GRPC")
                            .with_prop("route", route.as_str())
                            .with_prop("framework", "grpc-kotlin")
                            .with_prop("protocol", "GRPC"),
                    );
                }
                out.parsed.add_edge(ExtractedEdge::new(
                    &bt.type_id,
                    &ep_id,
                    RelationshipKind::Exposes,
                ));
                out.parsed.add_edge(ExtractedEdge::new(
                    &bt.type_id,
                    &ep_id,
                    RelationshipKind::ExposesEndpoint,
                ));
            }
        }

        // Emit canonical `GRPC:/<Service>/<method>` (or `GRPC:/<Service>`) endpoints for `@GrpcService` Kotlin classes
        for dec in &out.semantics.decorators {
            if !dec.is_type_level {
                continue;
            }
            if annotation_simple_name(dec.name) != "GrpcService" {
                continue;
            }
            let raw_iface = out
                .semantics
                .base_types
                .iter()
                .find(|bt| bt.type_id == dec.target_id)
                .map(|bt| bt.base_simple)
                .filter(|s| !s.is_empty())
                .unwrap_or(&dec.target_name);
            let svc_name = raw_iface
                .strip_suffix("CoroutineImplBase")
                .or_else(|| raw_iface.strip_suffix("ImplBase"))
                .filter(|s| !s.is_empty())
                .unwrap_or(raw_iface);
            let method_nodes: Vec<(String, String, u32)> = out
                .parsed
                .nodes
                .iter()
                .filter(|n| {
                    n.kind == NodeKind::Function
                        && !n.name.is_empty()
                        && n.name != dec.target_name
                        && out.parsed.edges.iter().any(|e| {
                            e.from_id == dec.target_id
                                && e.to_id == n.id
                                && e.kind == RelationshipKind::HasMethod
                        })
                })
                .map(|n| {
                    let fline = n
                        .prop("start_line")
                        .and_then(|v| v.as_u64())
                        .map(|v| v as u32)
                        .unwrap_or(dec.line);
                    (n.id.clone(), n.name.clone(), fline)
                })
                .collect();
            if method_nodes.is_empty() {
                let route = format!("/{svc_name}");
                let ep_id = ids::endpoint_id(project_key, "GRPC", &route);
                if seen_nodes.insert(ep_id.clone()) {
                    out.parsed.add_node(
                        ExtractedNode::new(&ep_id, NodeKind::Endpoint, format!("GRPC:{route}"))
                            .with_path(ctx.file_path)
                            .with_file_path(ctx.file_path)
                            .with_language("kotlin")
                            .with_line_range(dec.line, dec.line)
                            .with_prop("http_method", "GRPC")
                            .with_prop("route", route.as_str())
                            .with_prop("framework", "grpc-kotlin")
                            .with_prop("protocol", "GRPC"),
                    );
                }
                out.parsed.add_edge(ExtractedEdge::new(
                    &dec.target_id,
                    &ep_id,
                    RelationshipKind::Exposes,
                ));
                out.parsed.add_edge(ExtractedEdge::new(
                    &dec.target_id,
                    &ep_id,
                    RelationshipKind::ExposesEndpoint,
                ));
            } else {
                for (fn_id, fn_name, fline) in method_nodes {
                    let route = format!("/{svc_name}/{fn_name}");
                    let ep_id = ids::endpoint_id(project_key, "GRPC", &route);
                    if seen_nodes.insert(ep_id.clone()) {
                        out.parsed.add_node(
                            ExtractedNode::new(
                                &ep_id,
                                NodeKind::Endpoint,
                                format!("GRPC:{route}"),
                            )
                            .with_path(ctx.file_path)
                            .with_file_path(ctx.file_path)
                            .with_language("kotlin")
                            .with_line_range(fline, fline)
                            .with_prop("http_method", "GRPC")
                            .with_prop("route", route.as_str())
                            .with_prop("framework", "grpc-kotlin")
                            .with_prop("protocol", "GRPC"),
                        );
                    }
                    out.parsed.add_edge(ExtractedEdge::new(
                        &file_id,
                        &ep_id,
                        RelationshipKind::Exposes,
                    ));
                    out.parsed.add_edge(ExtractedEdge::new(
                        &ep_id,
                        &fn_id,
                        RelationshipKind::Triggers,
                    ));
                }
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn walk_ktor_routes<'a>(
    arena: &UastArena,
    node_id: NodeId,
    src: &str,
    file_path: &str,
    file_id: &str,
    project_key: &str,
    prefix: &str,
    in_routing: bool,
    seen_eps: &mut FxHashSet<String>,
    out: &mut UastExtractOutput<'a>,
) {
    let Some(node) = arena.get(node_id) else {
        return;
    };
    if let NodePayload::FunctionDeclaration { .. } = &node.payload {
        let sig = node
            .span
            .slice()
            .as_trimmed(src)
            .lines()
            .next()
            .unwrap_or("");
        if sig.contains("Route.") {
            arena.visit_direct_children(node_id, |cid| {
                walk_ktor_routes(
                    arena, cid, src, file_path, file_id, project_key, prefix, true, seen_eps, out,
                );
            });
            return;
        }
    }
    if let NodePayload::CallExpression {
        callee,
        method,
        arguments,
        ..
    } = &node.payload
    {
        // Kotlin trailing-lambda syntax `route("vote") { ... }` / `get("all") { ... }` produces an outer
        // CallExpression whose `callee` is the inner CallExpression (`route("vote")` / `get("all")`)
        // and whose `arguments` holds the trailing `LambdaExpression`.
        let (eff_method, eff_arg_ranges) = if let Some(cid) = *callee
            && let Some(cnode) = arena.get(cid)
            && let NodePayload::CallExpression {
                method: inner_m,
                arguments: inner_args,
                ..
            } = &cnode.payload
        {
            (*inner_m, [*inner_args, *arguments])
        } else {
            (*method, [*arguments, NodeRange::EMPTY])
        };

        let m = arena.slice_trimmed(eff_method, src);
        let leaf = m.rsplit('.').next().unwrap_or(m);
        let (line_no, _) = node.span.start_pos_1based();
        if leaf == "routing" {
            for r in eff_arg_ranges {
                for &aid in arena.children_of(r) {
                    walk_ktor_routes(
                        arena, aid, src, file_path, file_id, project_key, prefix, true, seen_eps,
                        out,
                    );
                }
            }
            return;
        }
        if in_routing && leaf == "route" {
            let seg = find_first_route_arg_string(arena, eff_arg_ranges[0], src)
                .or_else(|| find_first_route_arg_string(arena, eff_arg_ranges[1], src))
                .unwrap_or("");
            let next_prefix = if seg.is_empty() {
                prefix.to_owned()
            } else {
                normalize_http_route(prefix, seg)
            };
            for r in eff_arg_ranges {
                for &aid in arena.children_of(r) {
                    walk_ktor_routes(
                        arena,
                        aid,
                        src,
                        file_path,
                        file_id,
                        project_key,
                        &next_prefix,
                        true,
                        seen_eps,
                        out,
                    );
                }
            }
            return;
        }
        if in_routing {
            let verb = match leaf {
                "get" | "staticResources" => Some("GET"),
                "post" => Some("POST"),
                "put" => Some("PUT"),
                "delete" => Some("DELETE"),
                "patch" => Some("PATCH"),
                "head" => Some("HEAD"),
                "options" => Some("OPTIONS"),
                "webSocket" => Some("WS"),
                _ => None,
            };
            if let Some(http_verb) = verb {
                let sub = find_first_route_arg_string(arena, eff_arg_ranges[0], src)
                    .or_else(|| find_first_route_arg_string(arena, eff_arg_ranges[1], src))
                    .unwrap_or("");
                let norm = normalize_http_route(prefix, sub);
                let ep_id = ids::endpoint_id(project_key, http_verb, &norm);
                if seen_eps.insert(ep_id.clone()) {
                    out.parsed.add_node(
                        ExtractedNode::new(&ep_id, NodeKind::Endpoint, format!("{http_verb} {norm}"))
                            .with_path(file_path)
                            .with_file_path(file_path)
                            .with_language("kotlin")
                            .with_line_range(line_no, line_no)
                            .with_prop("http_method", http_verb)
                            .with_prop("route", norm.as_str())
                            .with_prop("framework", "ktor"),
                    );
                    out.parsed.add_edge(ExtractedEdge::new(
                        file_id,
                        &ep_id,
                        RelationshipKind::Exposes,
                    ));
                }
                // Recurse only into trailing arguments (avoid re-visiting inner callee)
                for &aid in arena.children_of(*arguments) {
                    walk_ktor_routes(
                        arena, aid, src, file_path, file_id, project_key, prefix, in_routing,
                        seen_eps, out,
                    );
                }
                return;
            }
        }
    }

    arena.visit_direct_children(node_id, |cid| {
        walk_ktor_routes(
            arena,
            cid,
            src,
            file_path,
            file_id,
            project_key,
            prefix,
            in_routing,
            seen_eps,
            out,
        );
    });
}

/// Groovy UAST-only hook: promotes `main` to `EntryPoint` and extracts outbound HTTP URL literals.
pub fn apply_groovy_uast_semantics<'a>(
    arena: &UastArena,
    root: NodeId,
    ctx: &SemanticFileContext<'a>,
    out: &mut UastExtractOutput<'a>,
) {
    let file_id = ctx.file_id();
    let project_key = ctx.project_name.unwrap_or(ctx.file_path);

    if !out.is_test {
        let main_fns: Vec<(String, u32, u32)> = out
            .parsed
            .nodes
            .iter()
            .filter(|n| n.kind == NodeKind::Function && n.name == "main")
            .map(|n| {
                let sl = n.prop("start_line").and_then(|v| v.as_u64()).unwrap_or(1) as u32;
                let el = n
                    .prop("end_line")
                    .and_then(|v| v.as_u64())
                    .unwrap_or(sl as u64) as u32;
                (n.id.clone(), sl, el)
            })
            .collect();
        for (fn_id, sl, el) in main_fns {
            let ep_id = ids::entrypoint_id(project_key, "groovy", "main");
            out.parsed.add_node(
                ExtractedNode::new(&ep_id, NodeKind::EntryPoint, "main")
                    .with_path(ctx.file_path)
                    .with_file_path(ctx.file_path)
                    .with_language("groovy")
                    .with_line_range(sl, el),
            );
            out.parsed
                .add_edge(ExtractedEdge::new(&ep_id, &fn_id, RelationshipKind::Calls));
        }

        emit_http_url_literals(arena, root, ctx.source, ctx.file_path, &file_id, out);
    }
}

/// Scala UAST-only hook: extracts Akka HTTP / Tapir `path`/`pathPrefix` routes, `main` entrypoints,
/// and outbound HTTP URL literals.
pub fn apply_scala_uast_semantics<'a>(
    arena: &UastArena,
    root: NodeId,
    ctx: &SemanticFileContext<'a>,
    out: &mut UastExtractOutput<'a>,
) {
    let src = ctx.source;
    let file_id = ctx.file_id();
    let project_key = ctx.project_name.unwrap_or(ctx.file_path);

    if out.is_test {
        return;
    }

    let mut seen_eps = FxHashSet::default();
    arena.walk_preorder_pruning(root, |id| {
        let Some(node) = arena.get(id) else {
            return false;
        };
        let (line_no, _) = node.span.start_pos_1based();
        if let NodePayload::CallExpression {
            method, arguments, ..
        } = &node.payload
        {
            let m = arena.slice_trimmed(*method, src);
            if (m == "path" || m == "pathPrefix")
                && let Some(route_raw) = find_first_string_in_range(arena, *arguments, src)
            {
                let route = normalize_http_route("", route_raw);
                let ep_id = ids::endpoint_id(project_key, "ANY", &route);
                if seen_eps.insert(ep_id.clone()) {
                    out.parsed.add_node(
                        ExtractedNode::new(&ep_id, NodeKind::Endpoint, format!("ANY {route}"))
                            .with_path(ctx.file_path)
                            .with_file_path(ctx.file_path)
                            .with_language("scala")
                            .with_line_range(line_no, line_no)
                            .with_prop("http_method", json!("ANY"))
                            .with_prop("route", json!(route))
                            .with_prop("framework", json!("akka-http")),
                    );
                    out.parsed.add_edge(ExtractedEdge::new(
                        &file_id,
                        &ep_id,
                        RelationshipKind::ExposesEndpoint,
                    ));
                }
            }
        }
        true
    });

    emit_http_url_literals(arena, root, src, ctx.file_path, &file_id, out);
}

/// Clojure UAST-only hook: promotes `-main` to `EntryPoint`, extracts Compojure HTTP route forms
/// (`(GET "/..." ...)` / `(POST ...)`), and outbound HTTP URL literals.
pub fn apply_clojure_uast_semantics<'a>(
    arena: &UastArena,
    root: NodeId,
    ctx: &SemanticFileContext<'a>,
    out: &mut UastExtractOutput<'a>,
) {
    let src = ctx.source;
    let file_id = ctx.file_id();
    let project_key = ctx.project_name.unwrap_or(ctx.file_path);

    if out.is_test {
        return;
    }

    let main_fns: Vec<(String, u32, u32)> = out
        .parsed
        .nodes
        .iter()
        .filter(|n| n.kind == NodeKind::Function && n.name == "-main")
        .map(|n| {
            let sl = n.prop("start_line").and_then(|v| v.as_u64()).unwrap_or(1) as u32;
            let el = n
                .prop("end_line")
                .and_then(|v| v.as_u64())
                .unwrap_or(sl as u64) as u32;
            (n.id.clone(), sl, el)
        })
        .collect();
    for (fn_id, sl, el) in main_fns {
        let ep_id = ids::entrypoint_id(project_key, "clojure", "-main");
        out.parsed.add_node(
            ExtractedNode::new(&ep_id, NodeKind::EntryPoint, "-main")
                .with_path(ctx.file_path)
                .with_file_path(ctx.file_path)
                .with_language("clojure")
                .with_line_range(sl, el),
        );
        out.parsed
            .add_edge(ExtractedEdge::new(&ep_id, &fn_id, RelationshipKind::Calls));
    }

    let mut seen_eps = FxHashSet::default();
    arena.walk_preorder_pruning(root, |id| {
        let Some(node) = arena.get(id) else {
            return false;
        };
        let (line_no, _) = node.span.start_pos_1based();
        if let NodePayload::CallExpression {
            method, arguments, ..
        } = &node.payload
        {
            let m = arena.slice_trimmed(*method, src);
            if matches!(m, "GET" | "POST" | "PUT" | "DELETE" | "PATCH" | "ANY")
                && let Some(route_raw) = find_first_string_in_range(arena, *arguments, src)
                && route_raw.starts_with('/')
            {
                let norm = normalize_http_route("", route_raw);
                let ep_id = ids::endpoint_id(project_key, m, &norm);
                if seen_eps.insert(ep_id.clone()) {
                    out.parsed.add_node(
                        ExtractedNode::new(&ep_id, NodeKind::Endpoint, format!("{m} {norm}"))
                            .with_path(ctx.file_path)
                            .with_file_path(ctx.file_path)
                            .with_language("clojure")
                            .with_line_range(line_no, line_no)
                            .with_prop("http_method", json!(m))
                            .with_prop("route", json!(norm)),
                    );
                    out.parsed.add_edge(ExtractedEdge::new(
                        &file_id,
                        &ep_id,
                        RelationshipKind::Exposes,
                    ));
                }
            }
        }
        true
    });

    emit_http_url_literals(arena, root, src, ctx.file_path, &file_id, out);
}

/// JVM views UAST-only hook: creates the view template `Type`, emits `<jsp:useBean>` class
/// `DependsOn` refs, and emits EL bean/member `DependsOn` + `Calls` refs.
pub fn apply_jvm_views_uast_semantics<'a>(
    arena: &UastArena,
    root: NodeId,
    ctx: &SemanticFileContext<'a>,
    out: &mut UastExtractOutput<'a>,
) {
    let src = ctx.source;
    let file_id = ctx.file_id();
    let fname = ctx.file_name();
    let view_name = fname.split('.').next().unwrap_or(fname);
    let type_id = ids::type_id(ctx.file_path, view_name);

    let mut seen_refs: FxHashSet<(String, RelationshipKind)> = out
        .parsed
        .unresolved_refs
        .iter()
        .map(|r| (r.target_name.clone(), r.kind))
        .collect();

    out.parsed.add_node(
        ExtractedNode::new(&type_id, NodeKind::Type, view_name)
            .with_path(ctx.file_path)
            .with_file_path(ctx.file_path)
            .with_language("jvm_views")
            .with_symbol(view_name)
            .with_line_range(1, src.lines().count().max(1) as u32)
            .with_prop("type_kind", json!("view_template")),
    );
    out.parsed.add_edge(ExtractedEdge::new(
        &file_id,
        &type_id,
        RelationshipKind::Contains,
    ));

    arena.walk_preorder_pruning(root, |id| {
        let Some(node) = arena.get(id) else {
            return false;
        };
        let (line_no, _) = node.span.start_pos_1based();
        match &node.payload {
            NodePayload::Annotation { name, arguments } => {
                if arena.slice_trimmed(*name, src) == "jsp:useBean"
                    && let Some(cls) = find_first_string_in_range(arena, *arguments, src)
                    && seen_refs.insert((cls.to_owned(), RelationshipKind::DependsOn))
                {
                    out.parsed.add_unresolved(
                        UnresolvedRef::new(&type_id, cls, RelationshipKind::DependsOn)
                            .with_line(line_no),
                    );
                }
            }
            NodePayload::CallExpression {
                receiver, method, ..
            } => {
                let bean = arena.slice_trimmed(*receiver, src);
                let mem = arena.slice_trimmed(*method, src);
                if !bean.is_empty()
                    && seen_refs.insert((bean.to_owned(), RelationshipKind::DependsOn))
                {
                    out.parsed.add_unresolved(
                        UnresolvedRef::new(&type_id, bean, RelationshipKind::DependsOn)
                            .with_line(line_no),
                    );
                }
                if !mem.is_empty() && seen_refs.insert((mem.to_owned(), RelationshipKind::Calls)) {
                    out.parsed.add_unresolved(
                        UnresolvedRef::new(&type_id, mem, RelationshipKind::Calls)
                            .with_line(line_no),
                    );
                }
            }
            _ => {}
        }
        true
    });
}

/// Android manifest UAST-only hook: extracts `activity`/`activity-alias`/`service`/`receiver`/
/// `provider` `UiElement`s as `EntryPoint` + `Handles`, `<intent-filter>` deep links & intent
/// actions as `Endpoint`, and `<uses-permission>` / `<permission>` `Annotation`s as `Policy`.
pub fn apply_android_uast_semantics<'a>(
    arena: &UastArena,
    root: NodeId,
    ctx: &SemanticFileContext<'a>,
    out: &mut UastExtractOutput<'a>,
) {
    let src = ctx.source;
    let file_id = ctx.file_id();
    let proj_key = ctx.project_name.unwrap_or(ctx.file_path);
    let package_name = out.file_namespace.as_deref();

    let mut seen_components = FxHashSet::default();
    let mut seen_endpoints = FxHashSet::default();
    let mut seen_permissions = FxHashSet::default();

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
        let (line_no, _) = node.span.start_pos_1based();
        match &node.payload {
            NodePayload::Annotation { name, arguments } => {
                let tag = arena.slice_trimmed(*name, src);
                if matches!(
                    tag.to_ascii_lowercase().as_str(),
                    "uses-permission" | "uses-permission-sdk-23" | "permission"
                ) && let Some(perm) = find_first_string_in_range(arena, *arguments, src)
                    && seen_permissions.insert(perm.to_owned())
                {
                    let policy_id = ids::symbol_id(ctx.file_path, NodeKind::Policy, perm);
                    out.parsed.add_node(
                        ExtractedNode::new(&policy_id, NodeKind::Policy, perm)
                            .with_path(ctx.file_path)
                            .with_file_path(ctx.file_path)
                            .with_language("android")
                            .with_line_range(line_no, line_no)
                            .with_prop("policy_kind", json!(tag)),
                    );
                    out.parsed.add_edge(ExtractedEdge::new(
                        &file_id,
                        &policy_id,
                        RelationshipKind::Contains,
                    ));
                }
            }
            NodePayload::UiElement {
                tag_name,
                attributes,
                children: comp_children,
            } => {
                let comp_kind = arena.slice_trimmed(*tag_name, src);
                if !matches!(
                    comp_kind.to_ascii_lowercase().as_str(),
                    "activity" | "activity-alias" | "service" | "receiver" | "provider"
                ) {
                    continue;
                }
                let Some(raw_name) = find_ui_attr(arena, *attributes, src, "android:name") else {
                    continue;
                };
                let exported = find_ui_attr(arena, *attributes, src, "android:exported")
                    .map(|v| v.eq_ignore_ascii_case("true"));
                let authorities = find_ui_attr(arena, *attributes, src, "android:authorities");
                let fq_name = resolve_android_class_name(package_name, raw_name);
                let ep_id = ids::entrypoint_id(proj_key, comp_kind, &fq_name);

                let mut is_launcher = false;
                let mut deep_links: Vec<(String, String)> = Vec::new();
                let mut intent_actions: Vec<String> = Vec::new();

                for &child_id in arena.children_of(*comp_children) {
                    if let Some(fnode) = arena.get(child_id)
                        && let NodePayload::UiElement {
                            tag_name: ftag,
                            children: fchildren,
                            ..
                        } = &fnode.payload
                        && arena
                            .slice_trimmed(*ftag, src)
                            .eq_ignore_ascii_case("intent-filter")
                    {
                        let mut actions = Vec::new();
                        let mut categories = Vec::new();
                        let mut data_nodes = Vec::new();
                        for &item_id in arena.children_of(*fchildren) {
                            if let Some(in_node) = arena.get(item_id)
                                && let NodePayload::UiElement {
                                    tag_name: itag,
                                    attributes: iattrs,
                                    ..
                                } = &in_node.payload
                            {
                                let it = arena.slice_trimmed(*itag, src);
                                if it.eq_ignore_ascii_case("action") {
                                    if let Some(a) =
                                        find_ui_attr(arena, *iattrs, src, "android:name")
                                    {
                                        actions.push(a);
                                    }
                                } else if it.eq_ignore_ascii_case("category") {
                                    if let Some(c) =
                                        find_ui_attr(arena, *iattrs, src, "android:name")
                                    {
                                        categories.push(c);
                                    }
                                } else if it.eq_ignore_ascii_case("data") {
                                    data_nodes.push(*iattrs);
                                }
                            }
                        }

                        if actions
                            .iter()
                            .any(|a| a.eq_ignore_ascii_case("android.intent.action.MAIN"))
                            && categories
                                .iter()
                                .any(|c| c.eq_ignore_ascii_case("android.intent.category.LAUNCHER"))
                        {
                            is_launcher = true;
                        }

                        if actions
                            .iter()
                            .any(|a| a.eq_ignore_ascii_case("android.intent.action.VIEW"))
                        {
                            for dattrs in data_nodes {
                                if let Some(scheme) =
                                    find_ui_attr(arena, dattrs, src, "android:scheme")
                                {
                                    let host = find_ui_attr(arena, dattrs, src, "android:host")
                                        .unwrap_or("*");
                                    let path = find_ui_attr(arena, dattrs, src, "android:path")
                                        .or_else(|| {
                                            find_ui_attr(arena, dattrs, src, "android:pathPrefix")
                                        })
                                        .or_else(|| {
                                            find_ui_attr(arena, dattrs, src, "android:pathPattern")
                                        })
                                        .unwrap_or("");
                                    deep_links
                                        .push((scheme.to_owned(), format!("{scheme}://{host}{path}")));
                                }
                            }
                        }

                        for act in actions {
                            if !act.eq_ignore_ascii_case("android.intent.action.MAIN")
                                && !act.eq_ignore_ascii_case("android.intent.action.VIEW")
                            {
                                intent_actions.push(act.to_owned());
                            }
                        }
                    }
                }

                if seen_components.insert(ep_id.clone()) {
                    let mut enode = ExtractedNode::new(&ep_id, NodeKind::EntryPoint, &fq_name)
                        .with_path(ctx.file_path)
                        .with_file_path(ctx.file_path)
                        .with_language("android")
                        .with_line_range(line_no, line_no)
                        .with_prop("android_component", json!(comp_kind))
                        .with_prop("is_launcher", json!(is_launcher));
                    if let Some(exp) = exported {
                        enode = enode.with_prop("exported", json!(exp));
                    }
                    if let Some(auth) = authorities {
                        enode = enode.with_prop("authorities", json!(auth));
                    }
                    if !intent_actions.is_empty() {
                        enode = enode.with_prop("intent_actions", json!(intent_actions));
                    }
                    out.parsed.add_node(enode);
                    out.parsed.add_edge(ExtractedEdge::new(
                        &file_id,
                        &ep_id,
                        RelationshipKind::HasEntrypoint,
                    ));
                    let short_name = fq_name.rsplit('.').next().unwrap_or(&fq_name);
                    out.parsed.add_unresolved(
                        UnresolvedRef::new(&ep_id, short_name, RelationshipKind::Handles)
                            .with_qualifier(&fq_name)
                            .with_line(line_no),
                    );
                }

                for (scheme, route) in deep_links {
                    let dl_id = ids::endpoint_id(proj_key, "VIEW", &route);
                    if seen_endpoints.insert(dl_id.clone()) {
                        out.parsed.add_node(
                            ExtractedNode::new(&dl_id, NodeKind::Endpoint, format!("VIEW {route}"))
                                .with_path(ctx.file_path)
                                .with_file_path(ctx.file_path)
                                .with_language("android")
                                .with_line_range(line_no, line_no)
                                .with_prop("http_method", json!("VIEW"))
                                .with_prop("route", json!(route))
                                .with_prop("protocol", json!("DeepLink"))
                                .with_prop("scheme", json!(scheme))
                                .with_prop("activity", json!(&fq_name)),
                        );
                        out.parsed.add_edge(ExtractedEdge::new(
                            &ep_id,
                            &dl_id,
                            RelationshipKind::Exposes,
                        ));
                    }
                }

                // Non-VIEW Android `<intent-filter>` actions are already recorded in
                // `EntryPoint.intent_actions`; do not emit them as HTTP/REST `Endpoint` nodes.
            }
            _ => {}
        }
    }
}

fn emit_http_url_literals<'a>(
    arena: &UastArena,
    root: NodeId,
    src: &str,
    file_path: &str,
    file_id: &str,
    out: &mut UastExtractOutput<'a>,
) {
    arena.walk_preorder_pruning(root, |id| {
        let Some(node) = arena.get(id) else {
            return false;
        };
        if let NodePayload::LiteralExpression { value, .. } = &node.payload {
            let v = arena.slice_trimmed(*value, src).trim_matches(['"', '\'']);
            if (v.starts_with("http://") || v.starts_with("https://"))
                && let Some(uri) = crate::uri::parse_uri(v)
                && uri.is_remote_rpc_endpoint()
            {
                let (line_no, _) = node.span.start_pos_1based();
                let svc = match uri.port {
                    Some(p) => format!("{}:{p}", uri.host),
                    None => uri.host.to_owned(),
                };
                crate::emit_external_service_call(
                    &mut out.parsed,
                    file_path,
                    file_id,
                    &svc,
                    "HTTP",
                    v,
                    line_no,
                );
            }
        }
        true
    });
}

fn find_first_route_arg_string<'a>(
    arena: &'a UastArena,
    range: NodeRange,
    src: &'a str,
) -> Option<&'a str> {
    let mut found = None;
    for &cid in arena.children_of(range) {
        arena.walk_preorder_pruning(cid, |id| {
            if found.is_some() {
                return false;
            }
            if let Some(n) = arena.get(id) {
                match &n.payload {
                    NodePayload::LambdaExpression { .. }
                    | NodePayload::FunctionDeclaration { .. } => return false,
                    NodePayload::LiteralExpression { value, .. } => {
                        let v = arena.slice_trimmed(*value, src).trim_matches(['"', '\'']);
                        if !v.is_empty() {
                            found = Some(v);
                            return false;
                        }
                    }
                    _ => {}
                }
            }
            true
        });
        if found.is_some() {
            break;
        }
    }
    found
}

fn find_first_string_in_range<'a>(
    arena: &'a UastArena,
    range: NodeRange,
    src: &'a str,
) -> Option<&'a str> {
    let mut found = None;
    for &cid in arena.children_of(range) {
        arena.walk_preorder_pruning(cid, |id| {
            if found.is_some() {
                return false;
            }
            if let Some(n) = arena.get(id)
                && let NodePayload::LiteralExpression { value, .. } = &n.payload
            {
                let v = arena.slice_trimmed(*value, src).trim_matches(['"', '\'']);
                if !v.is_empty() {
                    found = Some(v);
                    return false;
                }
            }
            true
        });
        if found.is_some() {
            break;
        }
    }
    found
}

fn find_ui_attr<'a>(
    arena: &'a UastArena,
    attrs: NodeRange,
    src: &'a str,
    attr_name: &str,
) -> Option<&'a str> {
    for &aid in arena.children_of(attrs) {
        if let Some(an) = arena.get(aid)
            && let NodePayload::KeyValueExpression {
                key,
                value: Some(vid),
            } = &an.payload
            && arena
                .slice_trimmed(*key, src)
                .eq_ignore_ascii_case(attr_name)
            && let Some(vn) = arena.get(*vid)
        {
            let v = match &vn.payload {
                NodePayload::LiteralExpression { value, .. } => arena.slice_trimmed(*value, src),
                _ => arena.slice_trimmed(vn.span.slice(), src),
            };
            let trimmed = v.trim_matches(['"', '\'']);
            if !trimmed.is_empty() {
                return Some(trimmed);
            }
        }
    }
    None
}

fn resolve_android_class_name(package: Option<&str>, raw: &str) -> String {
    if let Some(pkg) = package {
        if raw.starts_with('.') {
            return format!("{pkg}{raw}");
        }
        if !raw.contains('.') {
            return format!("{pkg}.{raw}");
        }
    }
    raw.trim_start_matches('.').to_owned()
}

fn annotation_simple_name(raw: &str) -> &str {
    let no_at = raw.trim().trim_start_matches('@');
    let no_args = no_at.split('(').next().unwrap_or(no_at).trim();
    no_args.rsplit('.').next().unwrap_or(no_args)
}

fn resolve_java_ann_arg(
    arena: &UastArena,
    args: NodeRange,
    src: &str,
    env: &UastValueEnv,
    preferred_keys: &[&str],
) -> Option<String> {
    let mut positional: Option<String> = None;
    for (idx, &aid) in arena.children_of(args).iter().enumerate() {
        let Some(an) = arena.get(aid) else {
            continue;
        };
        let (kw, expr_id) = match &an.payload {
            NodePayload::Argument { name, expression } => {
                (arena.slice_trimmed(*name, src), (*expression)?)
            }
            NodePayload::KeyValueExpression { key, value } => {
                (arena.slice_trimmed(*key, src), (*value)?)
            }
            _ => ("", aid),
        };
        let resolved = env.resolve_string(arena, expr_id, src).or_else(|| {
            let raw = arena
                .get(expr_id)
                .map(|n| n.span.slice().as_trimmed(src))
                .unwrap_or("");
            let trimmed = raw.trim().trim_matches(['"', '\'']);
            if !trimmed.is_empty() && !trimmed.contains('{') {
                Some(trimmed.to_owned())
            } else {
                None
            }
        });
        let Some(val) = resolved else {
            continue;
        };
        if kw.is_empty() {
            if idx == 0 && positional.is_none() {
                positional = Some(val);
            }
        } else if preferred_keys.iter().any(|k| kw.eq_ignore_ascii_case(k)) {
            return Some(val);
        }
    }
    positional
}

fn resolve_java_ann_arg_list(
    arena: &UastArena,
    args: NodeRange,
    src: &str,
    env: &UastValueEnv,
    preferred_keys: &[&str],
) -> Vec<String> {
    let mut out = Vec::new();
    for (idx, &aid) in arena.children_of(args).iter().enumerate() {
        let Some(an) = arena.get(aid) else {
            continue;
        };
        let (kw, expr_id) = match &an.payload {
            NodePayload::Argument { name, expression } => match *expression {
                Some(e) => (arena.slice_trimmed(*name, src), e),
                None => continue,
            },
            _ => ("", aid),
        };
        let matched = if kw.is_empty() {
            idx == 0
        } else {
            preferred_keys.iter().any(|k| kw.eq_ignore_ascii_case(k))
        };
        if !matched {
            continue;
        }
        if let Some(en) = arena.get(expr_id)
            && let NodePayload::CollectionExpression { elements, .. } = &en.payload
        {
            for &el in arena.children_of(*elements) {
                if let Some(v) = env.resolve_string(arena, el, src)
                    && !v.is_empty()
                {
                    out.push(v);
                }
            }
            if !out.is_empty() {
                return out;
            }
        }
        if let Some(v) = env.resolve_string(arena, expr_id, src)
            && !v.is_empty()
        {
            out.push(v);
            return out;
        }
    }
    out
}

fn find_java_repo_entity(base_types: &[crate::BaseTypeSite<'_>], type_name: &str) -> Option<String> {
    for bt in base_types {
        if bt.type_name != type_name {
            continue;
        }
        let is_repo = matches!(
            bt.base_simple,
            "JpaRepository"
                | "CrudRepository"
                | "PagingAndSortingRepository"
                | "ListCrudRepository"
                | "ListPagingAndSortingRepository"
                | "ReactiveCrudRepository"
                | "R2dbcRepository"
                | "MongoRepository"
                | "ReactiveMongoRepository"
                | "PanacheRepository"
                | "PanacheRepositoryBase"
                | "AbstractDAOImpl"
        );
        if is_repo
            && let Some(lt) = bt.base_raw.find('<')
            && let Some(end) = bt.base_raw[lt + 1..].find([',', '>', '<'])
        {
            let first_arg = bt.base_raw[lt + 1..lt + 1 + end].trim();
            let clean = first_arg.rsplit('.').next().unwrap_or(first_arg).trim();
            if !clean.is_empty()
                && !clean.contains(['<', '>', ' ', '\t', '(', ')', '[', ']', '?'])
            {
                return Some(clean.to_owned());
            }
        }
    }
    None
}

fn classify_repo_method_op(method_name: &str) -> Option<bool> {
    let low = method_name.to_ascii_lowercase();
    if low.starts_with("save")
        || low.starts_with("delete")
        || low.starts_with("remove")
        || low.starts_with("update")
        || low.starts_with("insert")
        || low.starts_with("persist")
        || low.starts_with("makepersistent")
        || low.starts_with("merge")
    {
        Some(true)
    } else if low.starts_with("find")
        || low.starts_with("get")
        || low.starts_with("read")
        || low.starts_with("count")
        || low.starts_with("exists")
        || low.starts_with("list")
        || low.starts_with("query")
        || low.starts_with("stream")
    {
        Some(false)
    } else {
        None
    }
}

#[allow(clippy::too_many_arguments)]
fn emit_java_topic(
    pf: &mut crate::ParsedFile,
    seen_nodes: &mut FxHashSet<String>,
    file_path: &str,
    enclosing_id: &str,
    file_id: &str,
    broker: &str,
    topic_name: &str,
    is_publish: bool,
    emit_entrypoint_ep: bool,
    line_no: u32,
    handler: Option<(&str, &str)>,
) {
    let clean = topic_name.trim();
    if clean.len() <= 1 {
        return;
    }
    let tid = ids::topic_id(broker, clean);
    if seen_nodes.insert(tid.clone()) {
        pf.add_node(
            ExtractedNode::new(&tid, NodeKind::Topic, clean)
                .with_path(file_path)
                .with_file_path(file_path)
                .with_line_range(line_no, line_no)
                .with_prop("broker", broker),
        );
    }
    let rel = if is_publish {
        RelationshipKind::PublishesTo
    } else {
        RelationshipKind::SubscribesTo
    };
    pf.add_edge(ExtractedEdge::new(enclosing_id, &tid, rel));

    if emit_entrypoint_ep && let Some((proj_key, fn_name)) = handler {
        let ep_id = ids::entrypoint_id(proj_key, "message-consumer", clean);
        if seen_nodes.insert(ep_id.clone()) {
            pf.add_node(
                ExtractedNode::new(&ep_id, NodeKind::EntryPoint, format!("{broker}:{clean}"))
                    .with_path(file_path)
                    .with_file_path(file_path)
                    .with_language("java")
                    .with_line_range(line_no, line_no)
                    .with_prop("entrypoint_kind", "message-consumer")
                    .with_prop("handler", fn_name),
            );
        }
        pf.add_edge(ExtractedEdge::new(
            file_id,
            &ep_id,
            RelationshipKind::HasEntrypoint,
        ));
        pf.add_edge(ExtractedEdge::new(
            &ep_id,
            enclosing_id,
            RelationshipKind::ImplementedBy,
        ));
    }
}

/// Per MicroProfile Reactive Messaging spec, `@Channel` on `Emitter`/`MutinyEmitter` is a
/// producer, while `@Channel` on `Multi`/`Publisher`/`Flow.Publisher`/`Message` is a consumer.
fn is_jvm_channel_emitter(raw_type: &str) -> bool {
    let head = raw_type
        .split('<')
        .next()
        .unwrap_or(raw_type)
        .rsplit('.')
        .next()
        .unwrap_or(raw_type)
        .trim();
    if head.is_empty() {
        return true;
    }
    let low = head.to_ascii_lowercase();
    if low.contains("emitter") || low.contains("sink") || low.contains("producer") {
        return true;
    }
    if matches!(
        low.as_str(),
        "multi" | "publisher" | "publisherbuilder" | "flow" | "message" | "stream" | "flux"
    ) {
        return false;
    }
    true
}

fn compose_jvm_client_url(svc_name: &str, base_uri: Option<&str>, route: &str) -> String {
    let trimmed_route = route.trim();
    if trimmed_route.starts_with("http://") || trimmed_route.starts_with("https://") {
        return trimmed_route.to_owned();
    }
    if let Some(base) = base_uri.map(str::trim).filter(|b| !b.is_empty()) {
        let base_clean = base.trim_end_matches('/');
        if trimmed_route.is_empty() || trimmed_route == "/" {
            return base_clean.to_owned();
        }
        if trimmed_route.starts_with('/') {
            return format!("{base_clean}{trimmed_route}");
        }
        return format!("{base_clean}/{trimmed_route}");
    }
    if trimmed_route.is_empty() || trimmed_route == "/" {
        format!("http://{svc_name}")
    } else if trimmed_route.starts_with('/') {
        format!("http://{svc_name}{trimmed_route}")
    } else {
        format!("http://{svc_name}/{trimmed_route}")
    }
}

#[allow(clippy::too_many_arguments)]
fn scan_jvm_body_urls_and_jdbc<'a>(
    arena: &UastArena,
    body_id: NodeId,
    src: &str,
    file_path: &str,
    enclosing_id: &str,
    fn_env: &UastValueEnv,
    seen_nodes: &mut FxHashSet<String>,
    out: &mut UastExtractOutput<'a>,
) {
    arena.walk_preorder_pruning(body_id, |id| {
        let Some(node) = arena.get(id) else {
            return false;
        };
        let (line_no, _) = node.span.start_pos_1based();
        if let NodePayload::LiteralExpression { value, .. } = &node.payload {
            let v = arena.slice_trimmed(*value, src).trim_matches(['"', '\'']);
            let low = v.to_ascii_lowercase();
            if let Some(engine) = infer_jdbc_engine(&low) {
                let db_id = ids::database_id(engine, v);
                if seen_nodes.insert(db_id.clone()) {
                    out.parsed.add_node(
                        ExtractedNode::new(&db_id, NodeKind::Database, v)
                            .with_path(file_path)
                            .with_file_path(file_path)
                            .with_prop("engine", engine),
                    );
                }
                out.parsed.add_edge(ExtractedEdge::new(
                    enclosing_id,
                    &db_id,
                    RelationshipKind::UsesDb,
                ));
            }
        } else if let NodePayload::CallExpression {
            receiver,
            method,
            arguments,
            ..
        } = &node.payload
        {
            let recv_low = arena.slice_trimmed(*receiver, src).to_ascii_lowercase();
            let meth_raw = arena.slice_trimmed(*method, src);
            let meth_leaf = meth_raw.rsplit('.').next().unwrap_or(meth_raw);
            let meth_low = meth_leaf.to_ascii_lowercase();
            let is_non_http_sink = matches!(
                meth_low.as_str(),
                "info"
                    | "debug"
                    | "warn"
                    | "error"
                    | "trace"
                    | "log"
                    | "println"
                    | "print"
                    | "printf"
                    | "format"
                    | "equals"
                    | "startswith"
                    | "endswith"
                    | "contains"
                    | "replace"
                    | "split"
                    | "matches"
            ) || meth_low.starts_with("assert")
                || recv_low.contains("log")
                || recv_low == "system.out"
                || recv_low == "system.err";
            let is_http_or_url_call = !is_non_http_sink
                && (matches!(
                    meth_low.as_str(),
                    "url"
                        | "uri"
                        | "baseurl"
                        | "create"
                        | "parse"
                        | "get"
                        | "post"
                        | "put"
                        | "delete"
                        | "patch"
                        | "head"
                        | "exchange"
                        | "execute"
                        | "send"
                        | "sendasync"
                        | "newcall"
                        | "openconnection"
                        | "getforobject"
                        | "getforentity"
                        | "postforobject"
                        | "postforentity"
                        | "putforobject"
                        | "request"
                        | "fetch"
                        | "connect"
                ) || recv_low.contains("http")
                    || recv_low.contains("resttemplate")
                    || recv_low.contains("webclient")
                    || recv_low.contains("client")
                    || recv_low.contains("uri")
                    || recv_low.contains("url"));
            if is_http_or_url_call {
                for &aid in arena.children_of(*arguments) {
                    if let Some(resolved) = fn_env.resolve_string(arena, aid, src)
                        && (resolved.starts_with("http://") || resolved.starts_with("https://"))
                        && let Some(uri) = crate::uri::parse_uri(&resolved)
                        && uri.is_remote_rpc_endpoint()
                    {
                        let svc = match uri.port {
                            Some(p) => format!("{}:{p}", uri.host),
                            None => uri.host.to_owned(),
                        };
                        crate::emit_external_service_call(
                            &mut out.parsed,
                            file_path,
                            enclosing_id,
                            &svc,
                            "HTTP",
                            &resolved,
                            line_no,
                        );
                    }
                }
            }
        }
        true
    });
}

fn infer_jdbc_engine(low: &str) -> Option<&'static str> {
    if low.starts_with("jdbc:h2:") {
        Some("h2")
    } else if low.starts_with("jdbc:postgresql:") {
        Some("postgresql")
    } else if low.starts_with("jdbc:mysql:") || low.starts_with("jdbc:mariadb:") {
        Some("mysql")
    } else if low.starts_with("jdbc:sqlite:") {
        Some("sqlite")
    } else if low.starts_with("jdbc:oracle:") {
        Some("oracle")
    } else if low.starts_with("jdbc:sqlserver:") {
        Some("sqlserver")
    } else {
        None
    }
}

#[allow(clippy::too_many_arguments)]
fn apply_kotlin_room_exposed_and_flutter<'a>(
    arena: &UastArena,
    root: NodeId,
    ctx: &SemanticFileContext<'a>,
    project_key: &str,
    file_id: &str,
    seen_nodes: &mut FxHashSet<String>,
    out: &mut UastExtractOutput<'a>,
) {
    let src = ctx.source;
    let env = UastValueEnv::build(arena, root, src);
    let mut fn_id_by_name_line: FxHashMap<(String, u32), String> = FxHashMap::default();
    let mut type_id_by_name: FxHashMap<String, String> = FxHashMap::default();
    for m in &out.semantics.methods {
        if !m.method_id.is_empty() {
            fn_id_by_name_line.insert((m.method_name.to_owned(), m.line), m.method_id.clone());
            if !m.owner_id.is_empty() {
                type_id_by_name
                    .entry(m.owner_type_name.clone())
                    .or_insert_with(|| m.owner_id.clone());
            }
        }
    }
    for bt in &out.semantics.base_types {
        if !bt.type_id.is_empty() {
            type_id_by_name
                .entry(bt.type_name.to_owned())
                .or_insert_with(|| bt.type_id.clone());
        }
    }

    let is_flutter = out
        .imports
        .iter()
        .any(|i| i.contains("flutter") || i.contains("MethodChannel"))
        || out
            .semantics
            .base_types
            .iter()
            .any(|bt| bt.base_simple == "FlutterActivity");
    let has_http4k = out
        .imports
        .iter()
        .chain(ctx.project_packages.iter())
        .any(|i| i.contains("org.http4k"));
    let has_dagger = out
        .imports
        .iter()
        .chain(ctx.project_packages.iter())
        .any(|i| i.contains("dagger."));
    let has_jooq = out
        .imports
        .iter()
        .chain(ctx.project_packages.iter())
        .any(|i| i.contains("org.jooq"));

    for bt in &out.semantics.base_types {
        if bt.base_simple == "FlutterActivity" && !bt.type_id.is_empty() {
            out.parsed.add_unresolved(
                UnresolvedRef::new(&bt.type_id, bt.base_simple, RelationshipKind::InheritsFrom)
                    .with_line(bt.line),
            );
        }
    }

    let mut exposed_tables: FxHashMap<String, String> = FxHashMap::default();
    let mut query_idx = 0u32;

    arena.walk_preorder_pruning(root, |id| {
        let Some(node) = arena.get(id) else {
            return false;
        };
        let (line_no, _) = node.span.start_pos_1based();
        match &node.payload {
            NodePayload::TypeDeclaration {
                name: tname_slice,
                annotations,
                base_types,
                members,
                ..
            } => {
                let tname = arena.slice_trimmed(*tname_slice, src);
                let tid = type_id_by_name
                    .get(tname)
                    .cloned()
                    .unwrap_or_else(|| ids::type_id(ctx.file_path, tname));

                // Exposed: `object Users : Table("users")`
                let mut is_exposed_table = false;
                let mut exposed_tbl_name: Option<String> = None;
                let mut is_room_db = false;
                for &bid in arena.children_of(*base_types) {
                    if let Some(bn) = arena.get(bid) {
                        let raw_base = bn.span.slice().as_trimmed(src);
                        let base_head = raw_base.split('(').next().unwrap_or(raw_base).trim();
                        if matches!(
                            base_head,
                            "Table" | "IntIdTable" | "LongIdTable" | "UUIDTable" | "IdTable"
                        ) {
                            is_exposed_table = true;
                            if let Some(q1) = raw_base.find('"')
                                && let Some(q2) = raw_base[q1 + 1..].find('"')
                            {
                                let n = &raw_base[q1 + 1..q1 + 1 + q2];
                                if !n.is_empty() {
                                    exposed_tbl_name = Some(n.to_owned());
                                }
                            }
                        } else if base_head == "RoomDatabase" {
                            is_room_db = true;
                        }
                    }
                }
                if is_exposed_table
                    && exposed_tbl_name.is_none()
                    && let Some(header) = node.span.slice().as_trimmed(src).split('{').next()
                    && let Some((_, rhs)) = header.split_once(':')
                    && let Some(q1) = rhs.find('"')
                    && let Some(q2) = rhs[q1 + 1..].find('"')
                {
                    let n = &rhs[q1 + 1..q1 + 1 + q2];
                    if !n.is_empty() {
                        exposed_tbl_name = Some(n.to_owned());
                    }
                }
                if is_exposed_table && !tname.is_empty() {
                    let tbl_name = exposed_tbl_name.unwrap_or_else(|| tname.to_owned());
                    exposed_tables.insert(tname.to_owned(), tbl_name.clone());
                    let tbl_id = ids::table_id(&tbl_name);
                    if seen_nodes.insert(tbl_id.clone()) {
                        out.parsed.add_node(
                            ExtractedNode::new(&tbl_id, NodeKind::Table, tbl_name.as_str())
                                .with_path(ctx.file_path)
                                .with_file_path(ctx.file_path),
                        );
                    }
                    out.parsed.add_edge(ExtractedEdge::new(
                        &tid,
                        &tbl_id,
                        RelationshipKind::PersistedIn,
                    ));
                }

                // Room @Entity(tableName = "topics") / @Database / @Dao
                let mut is_dao = false;
                for &ann_id in arena.children_of(*annotations) {
                    let Some(ann) = arena.get(ann_id) else {
                        continue;
                    };
                    let NodePayload::Annotation {
                        name: aname,
                        arguments,
                    } = &ann.payload
                    else {
                        continue;
                    };
                    let simple = annotation_simple_name(arena.slice_trimmed(*aname, src));
                    if simple == "Entity" {
                        if let Some(tbl) = resolve_java_ann_arg(
                            arena,
                            *arguments,
                            src,
                            &env,
                            &["tableName", "name"],
                        ) {
                            let tbl_id = ids::table_id(&tbl);
                            if seen_nodes.insert(tbl_id.clone()) {
                                out.parsed.add_node(
                                    ExtractedNode::new(&tbl_id, NodeKind::Table, tbl.as_str())
                                        .with_path(ctx.file_path)
                                        .with_file_path(ctx.file_path),
                                );
                            }
                            out.parsed.add_edge(ExtractedEdge::new(
                                &tid,
                                &tbl_id,
                                RelationshipKind::PersistedIn,
                            ));
                        }
                    } else if simple == "Database" || is_room_db {
                        is_room_db = true;
                    } else if simple == "Dao" {
                        is_dao = true;
                    }
                }
                if is_room_db {
                    let db_id = ids::database_id("sqlite", "room");
                    if seen_nodes.insert(db_id.clone()) {
                        out.parsed.add_node(
                            ExtractedNode::new(&db_id, NodeKind::Database, "room")
                                .with_path(ctx.file_path)
                                .with_file_path(ctx.file_path)
                                .with_prop("engine", "sqlite"),
                        );
                    }
                    out.parsed.add_edge(ExtractedEdge::new(
                        &tid,
                        &db_id,
                        RelationshipKind::UsesDb,
                    ));
                }

                // Walk Kotlin type members for Room @Dao annotations / Flutter channels / JDBC / Exposed
                for &mid in arena.children_of(*members) {
                    let Some(mnode) = arena.get(mid) else {
                        continue;
                    };
                    if let NodePayload::FunctionDeclaration {
                        name: mname_slice,
                        annotations: manns,
                        parameters: mparams,
                        return_type: mret,
                        body,
                        ..
                    } = &mnode.payload
                    {
                        let mname = arena.slice_trimmed(*mname_slice, src);
                        let (msl, _) = mnode.span.start_pos_1based();
                        let fn_id = fn_id_by_name_line
                            .get(&(mname.to_owned(), msl))
                            .cloned()
                            .unwrap_or_else(|| ids::function_id(ctx.file_path, mname));

                        let mut is_dagger_provider = false;
                        for &ann_id in arena.children_of(*manns) {
                            let Some(ann) = arena.get(ann_id) else {
                                continue;
                            };
                            let NodePayload::Annotation { name: aname, .. } = &ann.payload else {
                                continue;
                            };
                            let simple =
                                annotation_simple_name(arena.slice_trimmed(*aname, src));
                            if matches!(simple, "Provides" | "Binds" | "Inject") {
                                is_dagger_provider = true;
                            }
                            if is_dao
                                && matches!(simple, "Insert" | "Upsert" | "Update" | "Delete")
                            {
                                query_idx += 1;
                                let op = simple.to_ascii_uppercase();
                                let q_name = format!("{mname}@{msl}");
                                let q_id = ids::query_id(ctx.file_path, &q_name);
                                if seen_nodes.insert(q_id.clone()) {
                                    out.parsed.add_node(
                                        ExtractedNode::new(&q_id, NodeKind::Query, mname)
                                            .with_path(ctx.file_path)
                                            .with_file_path(ctx.file_path)
                                            .with_line_range(msl, msl)
                                            .with_prop("operation", op.as_str()),
                                    );
                                }
                                out.parsed.add_edge(ExtractedEdge::new(
                                    &fn_id,
                                    &q_id,
                                    RelationshipKind::Contains,
                                ));
                            }
                        }

                        if (has_dagger || is_dagger_provider)
                            && (is_dagger_provider || !arena.children_of(*mparams).is_empty())
                            && is_dagger_provider
                        {
                            for &pid in arena.children_of(*mparams) {
                                if let Some(pn) = arena.get(pid)
                                    && let NodePayload::ParameterDeclaration {
                                        type_ref: Some(tr),
                                        ..
                                    } = &pn.payload
                                    && let Some(tn) = arena.get(*tr)
                                {
                                    let clean = clean_jvm_type_leaf(tn.span.slice().as_trimmed(src));
                                    if !clean.is_empty() && !is_jvm_scalar_or_framework_type(clean)
                                    {
                                        out.parsed.add_unresolved(
                                            UnresolvedRef::new(
                                                &fn_id,
                                                clean,
                                                RelationshipKind::DependsOn,
                                            )
                                            .with_line(msl),
                                        );
                                    }
                                }
                            }
                            if let Some(rt) = *mret
                                && let Some(tn) = arena.get(rt)
                            {
                                let clean = clean_jvm_type_leaf(tn.span.slice().as_trimmed(src));
                                if !clean.is_empty() && !is_jvm_scalar_or_framework_type(clean) {
                                    out.parsed.add_unresolved(
                                        UnresolvedRef::new(
                                            &fn_id,
                                            clean,
                                            RelationshipKind::DependsOn,
                                        )
                                        .with_line(msl),
                                    );
                                }
                            }
                        }

                        if let Some(body_id) = *body {
                            let fn_env = env.with_function_body(arena, body_id, src);
                            scan_jvm_body_urls_and_jdbc(
                                arena,
                                body_id,
                                src,
                                ctx.file_path,
                                &fn_id,
                                &fn_env,
                                seen_nodes,
                                out,
                            );
                        }
                    }
                }
            }
            NodePayload::BinaryExpression {
                operator,
                left: Some(lhs),
                right: Some(rhs),
            } if has_http4k => {
                let op = arena.slice_trimmed(*operator, src);
                if op == "bind"
                    && let Some((verb, route)) = extract_http4k_bind_pair(arena, *lhs, *rhs, src)
                {
                    let norm = normalize_http_route("", route);
                    let ep_id = ids::endpoint_id(project_key, verb, &norm);
                    if seen_nodes.insert(ep_id.clone()) {
                        out.parsed.add_node(
                            ExtractedNode::new(&ep_id, NodeKind::Endpoint, format!("{verb}:{norm}"))
                                .with_path(ctx.file_path)
                                .with_file_path(ctx.file_path)
                                .with_language("kotlin")
                                .with_line_range(line_no, line_no)
                                .with_prop("http_method", verb)
                                .with_prop("route", norm.as_str())
                                .with_prop("protocol", "REST")
                                .with_prop("framework", "http4k"),
                        );
                    }
                    out.parsed.add_edge(ExtractedEdge::new(
                        file_id,
                        &ep_id,
                        RelationshipKind::ExposesEndpoint,
                    ));
                }
            }
            NodePayload::SyntaxList { items, .. } if has_http4k => {
                let kids = arena.children_of(*items);
                if kids.len() == 3
                    && let Some(op_n) = arena.get(kids[1])
                    && op_n.span.slice().as_trimmed(src) == "bind"
                    && let Some((verb, route)) =
                        extract_http4k_bind_pair(arena, kids[0], kids[2], src)
                {
                    let norm = normalize_http_route("", route);
                    let ep_id = ids::endpoint_id(project_key, verb, &norm);
                    if seen_nodes.insert(ep_id.clone()) {
                        out.parsed.add_node(
                            ExtractedNode::new(
                                &ep_id,
                                NodeKind::Endpoint,
                                format!("{verb}:{norm}"),
                            )
                            .with_path(ctx.file_path)
                            .with_file_path(ctx.file_path)
                            .with_language("kotlin")
                            .with_line_range(line_no, line_no)
                            .with_prop("http_method", verb)
                            .with_prop("route", norm.as_str())
                            .with_prop("protocol", "REST")
                            .with_prop("framework", "http4k"),
                        );
                    }
                    out.parsed.add_edge(ExtractedEdge::new(
                        file_id,
                        &ep_id,
                        RelationshipKind::ExposesEndpoint,
                    ));
                }
            }
            NodePayload::CallExpression {
                receiver,
                method,
                arguments,
                ..
            } => {
                let m = arena.slice_trimmed(*method, src);
                let leaf_call = m.rsplit('.').next().unwrap_or(m);
                if matches!(leaf_call, "mockk" | "mockkStatic" | "spyk")
                    || (leaf_call.starts_with("mockk<") || leaf_call.starts_with("spyk<"))
                {
                    let call_raw = node.span.slice().as_trimmed(src);
                    if let Some(open) = call_raw.find('<')
                        && let Some(close) = call_raw[open + 1..].find('>')
                    {
                        let inner = call_raw[open + 1..open + 1 + close].trim();
                        let clean = clean_jvm_type_leaf(inner);
                        if !clean.is_empty() && !is_jvm_scalar_or_framework_type(clean) {
                            out.parsed.add_unresolved(
                                UnresolvedRef::new(file_id, clean, RelationshipKind::Calls)
                                    .with_line(line_no),
                            );
                        }
                    }
                }
                if has_http4k && m == "bind" {
                    let recv_txt = arena.slice_trimmed(*receiver, src).trim_matches(['"', '\'']);
                    let arg0_txt = arena
                        .children_of(*arguments)
                        .first()
                        .and_then(|&a| arena.get(a))
                        .map(|an| an.span.slice().as_trimmed(src))
                        .unwrap_or("");
                    if let Some((verb, route)) = parse_http4k_parts(recv_txt, arg0_txt) {
                        let norm = normalize_http_route("", route);
                        let ep_id = ids::endpoint_id(project_key, verb, &norm);
                        if seen_nodes.insert(ep_id.clone()) {
                            out.parsed.add_node(
                                ExtractedNode::new(
                                    &ep_id,
                                    NodeKind::Endpoint,
                                    format!("{verb}:{norm}"),
                                )
                                .with_path(ctx.file_path)
                                .with_file_path(ctx.file_path)
                                .with_language("kotlin")
                                .with_line_range(line_no, line_no)
                                .with_prop("http_method", verb)
                                .with_prop("route", norm.as_str())
                                .with_prop("protocol", "REST")
                                .with_prop("framework", "http4k"),
                            );
                        }
                        out.parsed.add_edge(ExtractedEdge::new(
                            file_id,
                            &ep_id,
                            RelationshipKind::ExposesEndpoint,
                        ));
                    }
                }
                if let Some((recv, meth)) = m.rsplit_once('.') {
                    let recv_clean = recv.trim();
                    let meth_clean = meth.trim();
                    let op_info = match meth_clean {
                        "selectAll" | "select" | "selectWhere" => Some(("SELECT", false)),
                        "insert" | "insertIgnore" | "batchInsert" => Some(("INSERT", true)),
                        "update" | "upsert" => Some(("UPDATE", true)),
                        "deleteWhere" | "deleteAll" => Some(("DELETE", true)),
                        _ => None,
                    };
                    if let Some((op, is_write)) = op_info {
                        let first_char = recv_clean.chars().next().unwrap_or('a');
                        if exposed_tables.contains_key(recv_clean)
                            || (first_char.is_ascii_uppercase()
                                && !matches!(recv_clean, "Log" | "System" | "Math" | "String"))
                        {
                            let tbl_name = exposed_tables
                                .get(recv_clean)
                                .cloned()
                                .unwrap_or_else(|| recv_clean.to_owned());
                            let tbl_id = ids::table_id(&tbl_name);
                            if seen_nodes.insert(tbl_id.clone()) {
                                out.parsed.add_node(
                                    ExtractedNode::new(&tbl_id, NodeKind::Table, tbl_name.as_str())
                                        .with_path(ctx.file_path)
                                        .with_file_path(ctx.file_path),
                                );
                            }
                            query_idx += 1;
                            let q_name = format!("{recv_clean}.{meth_clean}@{line_no}_{query_idx}");
                            let q_id = ids::query_id(ctx.file_path, &q_name);
                            if seen_nodes.insert(q_id.clone()) {
                                out.parsed.add_node(
                                    ExtractedNode::new(
                                        &q_id,
                                        NodeKind::Query,
                                        format!("{recv_clean}.{meth_clean}"),
                                    )
                                    .with_path(ctx.file_path)
                                    .with_file_path(ctx.file_path)
                                    .with_line_range(line_no, line_no)
                                    .with_prop("operation", op),
                                );
                            }
                            out.parsed.add_edge(ExtractedEdge::new(
                                file_id,
                                &q_id,
                                RelationshipKind::Contains,
                            ));
                            let rel = if is_write {
                                RelationshipKind::WritesTo
                            } else {
                                RelationshipKind::ReadsFrom
                            };
                            out.parsed.add_edge(ExtractedEdge::new(&q_id, &tbl_id, rel));
                        }
                    }
                } else if m == "exec"
                    && let Some(sql_txt) = find_first_string_in_range(arena, *arguments, src)
                    && crate::sql::looks_like_sql(sql_txt)
                {
                    let q_id = ids::query_id(ctx.file_path, sql_txt);
                    if seen_nodes.insert(q_id.clone()) {
                        out.parsed.add_node(
                            ExtractedNode::new(&q_id, NodeKind::Query, sql_txt)
                                .with_path(ctx.file_path)
                                .with_file_path(ctx.file_path)
                                .with_line_range(line_no, line_no)
                                .with_prop("raw_sql_preview", sql_txt),
                        );
                    }
                    out.parsed.add_edge(ExtractedEdge::new(
                        file_id,
                        &q_id,
                        RelationshipKind::Contains,
                    ));
                    for top in crate::sql::extract_sql_table_ops(sql_txt) {
                        let tbl_id = ids::table_id(&top.table_name);
                        if seen_nodes.insert(tbl_id.clone()) {
                            out.parsed.add_node(
                                ExtractedNode::new(&tbl_id, NodeKind::Table, top.table_name.as_str())
                                    .with_path(ctx.file_path)
                                    .with_file_path(ctx.file_path),
                            );
                        }
                        out.parsed.add_edge(ExtractedEdge::new(
                            &q_id,
                            &tbl_id,
                            if top.is_write {
                                RelationshipKind::WritesTo
                            } else {
                                RelationshipKind::ReadsFrom
                            },
                        ));
                    }
                }
            }
            NodePayload::LiteralExpression { value, .. } => {
                let v = arena.slice_trimmed(*value, src).trim_matches(['"', '\'']);
                let low = v.to_ascii_lowercase();
                if let Some(engine) = infer_jdbc_engine(&low) {
                    let db_id = ids::database_id(engine, v);
                    if seen_nodes.insert(db_id.clone()) {
                        out.parsed.add_node(
                            ExtractedNode::new(&db_id, NodeKind::Database, v)
                                .with_path(ctx.file_path)
                                .with_file_path(ctx.file_path)
                                .with_prop("engine", engine),
                        );
                    }
                    out.parsed.add_edge(ExtractedEdge::new(
                        file_id,
                        &db_id,
                        RelationshipKind::UsesDb,
                    ));
                } else if is_flutter
                    && v.contains('/')
                    && !v.starts_with("http")
                    && !v.contains(' ')
                    && v.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '/' | '_' | '-' | '.'))
                {
                    let ep_id = ids::entrypoint_id(project_key, "method-channel", v);
                    if seen_nodes.insert(ep_id.clone()) {
                        out.parsed.add_node(
                            ExtractedNode::new(&ep_id, NodeKind::EntryPoint, v)
                                .with_path(ctx.file_path)
                                .with_file_path(ctx.file_path)
                                .with_language("kotlin")
                                .with_line_range(line_no, line_no)
                                .with_prop("entrypoint_kind", "method-channel"),
                        );
                    }
                    out.parsed.add_edge(ExtractedEdge::new(
                        file_id,
                        &ep_id,
                        RelationshipKind::HasEntrypoint,
                    ));
                }
            }
            _ => {}
        }
        true
    });

    if has_jooq {
        let calls: Vec<_> = out.semantics.calls.clone();
        for call in &calls {
            let leaf_m = call.method.rsplit('.').next().unwrap_or(call.method);
            if matches!(leaf_m, "selectFrom" | "insertInto" | "update" | "deleteFrom")
                && let Some(arg0) = call.args.first()
                && let Some(tbl) = extract_jooq_table_name(arg0.raw, arg0.string_value.as_deref())
            {
                let tbl_id = ids::table_id(&tbl);
                if seen_nodes.insert(tbl_id.clone()) {
                    out.parsed.add_node(
                        ExtractedNode::new(&tbl_id, NodeKind::Table, tbl.as_str())
                            .with_path(ctx.file_path)
                            .with_file_path(ctx.file_path)
                            .with_prop("engine", "jOOQ"),
                    );
                }
                let rel = if leaf_m == "selectFrom" {
                    RelationshipKind::ReadsFrom
                } else {
                    RelationshipKind::WritesTo
                };
                out.parsed.add_edge(ExtractedEdge::new(&call.enclosing_id, &tbl_id, rel));
            }
        }
    }
}

fn clean_jvm_type_leaf(raw: &str) -> &str {
    let no_gen = raw.split('<').next().unwrap_or(raw).trim();
    let no_arr = no_gen.trim_end_matches("[]").trim_end_matches('?').trim();
    no_arr.rsplit('.').next().unwrap_or(no_arr).trim()
}

fn unwrap_jvm_return_type(raw: &str) -> String {
    let mut cur = raw.trim();
    loop {
        let head = cur.split('<').next().unwrap_or(cur).trim();
        let leaf = head.rsplit('.').next().unwrap_or(head).trim();
        if matches!(
            leaf,
            "ResponseEntity"
                | "HttpEntity"
                | "Optional"
                | "CompletableFuture"
                | "CompletionStage"
                | "Mono"
                | "Flux"
                | "List"
                | "Set"
                | "Collection"
                | "Iterable"
                | "DataFetcherResult"
                | "Response"
        ) && let Some(open) = cur.find('<')
            && let Some(close) = cur.rfind('>')
            && close > open + 1
        {
            cur = cur[open + 1..close].trim();
            continue;
        }
        break;
    }
    let clean = clean_jvm_type_leaf(cur);
    if is_jvm_scalar_or_framework_type(clean) {
        String::new()
    } else {
        clean.to_owned()
    }
}

fn is_jvm_scalar_or_framework_type(ty: &str) -> bool {
    matches!(
        ty,
        "" | "void"
            | "Void"
            | "Unit"
            | "boolean"
            | "Boolean"
            | "byte"
            | "Byte"
            | "short"
            | "Short"
            | "int"
            | "Integer"
            | "Int"
            | "long"
            | "Long"
            | "float"
            | "Float"
            | "double"
            | "Double"
            | "char"
            | "Character"
            | "String"
            | "Object"
            | "Any"
            | "BigDecimal"
            | "BigInteger"
            | "UUID"
            | "Instant"
            | "LocalDate"
            | "LocalDateTime"
            | "ZonedDateTime"
            | "Principal"
            | "Authentication"
            | "HttpServletRequest"
            | "HttpServletResponse"
            | "Pageable"
            | "MultipartFile"
            | "BindingResult"
            | "Model"
    )
}

fn extract_jvm_security_roles(
    arena: &UastArena,
    args: NodeRange,
    src: &str,
    ann_simple: &str,
    env: &UastValueEnv,
    roles_out: &mut Vec<String>,
    is_anonymous: &mut bool,
) {
    for &aid in arena.children_of(args) {
        let Some(an) = arena.get(aid) else {
            continue;
        };
        let expr_id = match &an.payload {
            NodePayload::Argument {
                expression: Some(e),
                ..
            } => *e,
            NodePayload::KeyValueExpression { value: Some(v), .. } => *v,
            _ => aid,
        };
        if let Some(en) = arena.get(expr_id) {
            if let NodePayload::CollectionExpression { elements, .. } = &en.payload {
                for &el in arena.children_of(*elements) {
                    if let Some(s) = env.resolve_string(arena, el, src)
                        && !s.is_empty()
                    {
                        roles_out.push(s);
                    }
                }
                continue;
            }
            if let Some(val) = env.resolve_string(arena, expr_id, src) {
                if ann_simple == "PreAuthorize" {
                    if val.contains("permitAll") {
                        *is_anonymous = true;
                        continue;
                    }
                    let mut rest = val.as_str();
                    while let Some(q1) = rest.find('\'') {
                        let after = &rest[q1 + 1..];
                        if let Some(q2) = after.find('\'') {
                            let role = after[..q2].trim();
                            if !role.is_empty() {
                                roles_out.push(role.to_owned());
                            }
                            rest = &after[q2 + 1..];
                        } else {
                            break;
                        }
                    }
                } else if !val.is_empty() {
                    roles_out.push(val);
                }
            }
        }
    }
}

fn resolve_java_request_mapping_verb(
    arena: &UastArena,
    args: NodeRange,
    src: &str,
) -> &'static str {
    for &aid in arena.children_of(args) {
        let Some(an) = arena.get(aid) else {
            continue;
        };
        let txt = an.span.slice().as_trimmed(src).to_ascii_uppercase();
        if txt.contains("METHOD") || txt.contains("REQUESTMETHOD") {
            if txt.contains("DELETE") {
                return "DELETE";
            } else if txt.contains("POST") {
                return "POST";
            } else if txt.contains("PUT") {
                return "PUT";
            } else if txt.contains("PATCH") {
                return "PATCH";
            } else if txt.contains("GET") {
                return "GET";
            }
        }
    }
    "ANY"
}

fn resolve_jvm_event_arg(
    raw: &str,
    str_val: Option<&str>,
    var_types: &FxHashMap<String, String>,
) -> Option<String> {
    if let Some(s) = str_val.filter(|s| !s.is_empty()) {
        return Some(s.to_owned());
    }
    let trimmed = raw.trim();
    if let Some(after_new) = trimmed.strip_prefix("new ") {
        let head = after_new
            .split(['(', '<'])
            .next()
            .unwrap_or(after_new)
            .trim();
        let leaf = clean_jvm_type_leaf(head);
        if !leaf.is_empty() {
            return Some(leaf.to_owned());
        }
    }
    if let Some(ty) = var_types.get(trimmed) {
        let leaf = clean_jvm_type_leaf(ty);
        if !leaf.is_empty() {
            return Some(leaf.to_owned());
        }
    }
    None
}

fn extract_jooq_table_name(raw: &str, str_val: Option<&str>) -> Option<String> {
    if let Some(s) = str_val.filter(|s| !s.is_empty()) {
        return Some(s.to_owned());
    }
    let trimmed = raw.trim();
    if let Some(q1) = trimmed.find('"')
        && let Some(q2) = trimmed[q1 + 1..].find('"')
    {
        let lit = trimmed[q1 + 1..q1 + 1 + q2].trim();
        if !lit.is_empty() {
            return Some(lit.to_owned());
        }
    }
    let leaf = trimmed.rsplit('.').next().unwrap_or(trimmed).trim();
    if !leaf.is_empty()
        && leaf.len() <= 80
        && leaf
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_')
    {
        return Some(leaf.to_ascii_lowercase());
    }
    None
}

fn extract_http4k_bind_pair<'a>(
    arena: &UastArena,
    lhs: NodeId,
    rhs: NodeId,
    src: &'a str,
) -> Option<(&'static str, &'a str)> {
    let lhs_txt = arena
        .get(lhs)
        .map(|n| n.span.slice().as_trimmed(src).trim_matches(['"', '\'']))?;
    let rhs_txt = arena.get(rhs).map(|n| n.span.slice().as_trimmed(src))?;
    parse_http4k_parts(lhs_txt, rhs_txt)
}

fn parse_http4k_parts<'a>(route_raw: &'a str, method_raw: &str) -> Option<(&'static str, &'a str)> {
    let route = route_raw.trim();
    if !route.starts_with('/') {
        return None;
    }
    let m_leaf = method_raw
        .split_whitespace()
        .next()
        .unwrap_or(method_raw)
        .rsplit('.')
        .next()
        .unwrap_or(method_raw)
        .trim();
    let verb = match m_leaf {
        "GET" => "GET",
        "POST" => "POST",
        "PUT" => "PUT",
        "DELETE" => "DELETE",
        "PATCH" => "PATCH",
        "HEAD" => "HEAD",
        "OPTIONS" => "OPTIONS",
        _ => return None,
    };
    Some((verb, route))
}

/// Spring Boot SPI (`AutoConfiguration.imports`, `spring.factories`) UAST hook.
///
/// Emits `EntryPoint` (`spring-autoconfig` / `spring-factory`) + `ImplementedBy` unresolved
/// references to every registered FQN configuration/implementation class so Spring auto-config
/// beans are connected in the dependency/call graph.
pub fn apply_spring_spi_uast_semantics<'a>(
    arena: &UastArena,
    root: NodeId,
    ctx: &SemanticFileContext<'a>,
    out: &mut UastExtractOutput<'a>,
) {
    let src = ctx.source;
    let file_id = ctx.file_id();
    let project_key = ctx.project_name.or(ctx.project_id).unwrap_or(ctx.file_path);
    let mut seen_nodes: FxHashSet<String> = out.parsed.nodes.iter().map(|n| n.id.clone()).collect();

    arena.walk_preorder_pruning(root, |id| {
        let Some(node) = arena.get(id) else {
            return false;
        };
        if let NodePayload::Annotation { name, arguments } = &node.payload {
            let tag = arena.slice_trimmed(*name, src);
            let (line_no, _) = node.span.start_pos_1based();
            let args: Vec<&str> = arena
                .children_of(*arguments)
                .iter()
                .filter_map(|&aid| {
                    let an = arena.get(aid)?;
                    let NodePayload::LiteralExpression { value, .. } = &an.payload else {
                        return None;
                    };
                    Some(arena.slice_trimmed(*value, src))
                })
                .collect();

            let (ep_kind, impl_fqn) = if tag == "spring:autoconfig" {
                ("spring-autoconfig", args.first().copied().unwrap_or(""))
            } else if tag == "spring:factory" {
                ("spring-factory", args.get(1).copied().unwrap_or(""))
            } else {
                return true;
            };

            if impl_fqn.is_empty() {
                return true;
            }
            let simple = impl_fqn.rsplit('.').next().unwrap_or(impl_fqn);
            let ep_id = ids::entrypoint_id(project_key, ep_kind, impl_fqn);
            if seen_nodes.insert(ep_id.clone()) {
                out.parsed.add_node(
                    ExtractedNode::new(&ep_id, NodeKind::EntryPoint, simple)
                        .with_path(ctx.file_path)
                        .with_file_path(ctx.file_path)
                        .with_language("spring_spi")
                        .with_line_range(line_no, line_no)
                        .with_prop("entrypoint_kind", ep_kind)
                        .with_prop("target_class", impl_fqn),
                );
                out.parsed.add_edge(ExtractedEdge::new(
                    &file_id,
                    &ep_id,
                    RelationshipKind::HasEntrypoint,
                ));
                out.parsed.add_unresolved(
                    UnresolvedRef::new(&ep_id, simple, RelationshipKind::ImplementedBy)
                        .with_line(line_no),
                );
            }
        }
        true
    });
}
