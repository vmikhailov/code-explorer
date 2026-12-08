//! Strictly bounded UAST-only `.NET` semantic hooks (`ce-semantics/src/dotnet/hooks.rs`).
//!
//! Operates exclusively on `&UastArena` and `&mut UastExtractOutput` — zero `tree-sitter`.

use ce_ontology::{NodeKind, RelationshipKind};
use ce_uast::{NodeId, NodePayload, UastArena};
use rustc_hash::FxHashSet;
use serde_json::json;

use crate::{
    ExtractedEdge, ExtractedNode, SemanticFileContext, UastExtractOutput, UnresolvedRef, ids,
    normalize_http_route, promote_file_calls_to_module_init,
};

/// C# UAST-only hook: `DbContext` marker, `using` tag, `static Main` entrypoint, top-level
/// statements (`Program.cs`) `EntryPoint` + module-init promotion.
pub fn apply_csharp_uast_semantics<'a>(
    _arena: &UastArena,
    _root: NodeId,
    ctx: &SemanticFileContext<'a>,
    out: &mut UastExtractOutput<'a>,
) {
    let file_id = ctx.file_id();
    let project_key = ctx.project_name.unwrap_or("default");

    let db_ctx_type_ids: FxHashSet<&str> = out
        .semantics
        .base_types
        .iter()
        .filter(|bt| matches!(bt.base_simple, "DbContext" | "IdentityDbContext"))
        .map(|bt| bt.type_id.as_str())
        .collect();
    if !db_ctx_type_ids.is_empty() {
        for node in &mut out.parsed.nodes {
            if node.kind == NodeKind::Type && db_ctx_type_ids.contains(node.id.as_str()) {
                node.set_prop("is_db_context", true);
            }
        }
    }

    for uref in &mut out.parsed.unresolved_refs {
        if uref.from_id == file_id
            && uref.kind == RelationshipKind::DependsOn
            && !uref.properties.iter().any(|(k, _)| k == "import_kind")
        {
            uref.properties
                .push(("import_kind".to_owned(), serde_json::json!("using")));
        }
    }

    if !out.is_test {
        let main_methods: Vec<(String, u32, u32)> = out
            .parsed
            .nodes
            .iter()
            .filter(|n| {
                n.kind == NodeKind::Function
                    && n.name == "Main"
                    && n.prop("member_kind").and_then(|v| v.as_str()) == Some("method")
                    && n.prop("is_static").and_then(|v| v.as_bool()) == Some(true)
                    && n.prop("is_test").and_then(|v| v.as_bool()) != Some(true)
            })
            .map(|n| {
                let sl = n
                    .prop("start_line")
                    .and_then(|v| v.as_u64())
                    .unwrap_or(1) as u32;
                let el = n
                    .prop("end_line")
                    .and_then(|v| v.as_u64())
                    .unwrap_or(sl as u64) as u32;
                (n.id.clone(), sl, el)
            })
            .collect();
        let ep_proj_key = ctx.project_name.or(ctx.project_id).unwrap_or("default");
        for (fn_id, sl, el) in main_methods {
            let ep_id = ids::entrypoint_id(ep_proj_key, "main-method", "Main");
            out.parsed.add_node(
                ExtractedNode::new(&ep_id, NodeKind::EntryPoint, "Main")
                    .with_path(ctx.file_path)
                    .with_file_path(ctx.file_path)
                    .with_language("csharp")
                    .with_line_range(sl, el)
                    .with_prop("entrypoint_kind", "main-method"),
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
    }

    if !out.is_test
        && let Some(gline) = out.first_top_level_stmt_line
    {
        let fname = ctx.file_name();
        let ep_id = ids::entrypoint_id(project_key, "top-level", fname);
        out.parsed.add_node(
            ExtractedNode::new(&ep_id, NodeKind::EntryPoint, fname)
                .with_path(ctx.file_path)
                .with_file_path(ctx.file_path)
                .with_language("csharp")
                .with_line_range(gline, gline)
                .with_prop("entrypoint_kind", "top-level"),
        );
        out.parsed.add_edge(ExtractedEdge::new(
            &file_id,
            &ep_id,
            RelationshipKind::HasEntrypoint,
        ));
        promote_file_calls_to_module_init(
            &mut out.parsed,
            ctx.file_path,
            &file_id,
            "csharp",
            out.is_test,
            true,
        );
    }
}

/// Razor UAST-only hook: component `Type`, `@page` `Endpoint`, `@inject`/`@model`/`@inherits`,
/// and `UiElement` `Renders`.
pub fn apply_razor_uast_semantics<'a>(
    arena: &UastArena,
    root: NodeId,
    ctx: &SemanticFileContext<'a>,
    out: &mut UastExtractOutput<'a>,
) {
    let src = ctx.source;
    let file_id = ctx.file_id();
    let project_name = ctx.project_name.unwrap_or(ctx.file_path);
    let comp_name = component_name_from_path(ctx.file_path);
    let type_id = ids::type_id(ctx.file_path, &comp_name);

    let mut seen_nodes: FxHashSet<String> = out.parsed.nodes.iter().map(|n| n.id.clone()).collect();
    let mut seen_edges: FxHashSet<(String, String, RelationshipKind)> = out
        .parsed
        .edges
        .iter()
        .map(|e| (e.from_id.clone(), e.to_id.clone(), e.kind))
        .collect();
    let mut seen_refs: FxHashSet<(String, RelationshipKind)> = out
        .parsed
        .unresolved_refs
        .iter()
        .map(|r| (r.target_name.clone(), r.kind))
        .collect();

    if seen_nodes.insert(type_id.clone()) {
        out.parsed.add_node(
            ExtractedNode::new(&type_id, NodeKind::Type, &comp_name)
                .with_path(ctx.file_path)
                .with_file_path(ctx.file_path)
                .with_language("razor")
                .with_symbol(&comp_name)
                .with_line_range(1, src.lines().count().max(1) as u32)
                .with_prop("type_kind", json!("component")),
        );
    }
    if seen_edges.insert((file_id.clone(), type_id.clone(), RelationshipKind::Contains)) {
        out.parsed
            .add_edge(ExtractedEdge::new(&file_id, &type_id, RelationshipKind::Contains));
    }

    let member_fn_ids: FxHashSet<String> = out
        .parsed
        .nodes
        .iter()
        .filter(|n| matches!(n.kind, NodeKind::Function | NodeKind::Member))
        .map(|n| n.id.clone())
        .collect();
    for e in &mut out.parsed.edges {
        if e.from_id == file_id
            && e.kind == RelationshipKind::Contains
            && member_fn_ids.contains(&e.to_id)
        {
            e.from_id = type_id.clone();
        }
    }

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
                let directive = arena.slice_trimmed(*name, src);
                match directive {
                    "@page" => {
                        if let Some(&arg_id) = arena.children_of(*arguments).first()
                            && let Some(arg_n) = arena.get(arg_id)
                        {
                            let raw = arg_n.span.slice().as_trimmed(src).trim_matches('"');
                            if !raw.is_empty() {
                                let norm = normalize_http_route("", raw);
                                let ep_id = ids::endpoint_id(project_name, "GET", &norm);
                                if seen_nodes.insert(ep_id.clone()) {
                                    out.parsed.add_node(
                                        ExtractedNode::new(
                                            &ep_id,
                                            NodeKind::Endpoint,
                                            format!("GET {norm}"),
                                        )
                                        .with_path(ctx.file_path)
                                        .with_file_path(ctx.file_path)
                                        .with_language("razor")
                                        .with_line_range(line_no, line_no)
                                        .with_prop("http_method", json!("GET"))
                                        .with_prop("route", json!(norm)),
                                    );
                                }
                                if seen_edges.insert((
                                    type_id.clone(),
                                    ep_id.clone(),
                                    RelationshipKind::Exposes,
                                )) {
                                    out.parsed.add_edge(ExtractedEdge::new(
                                        &type_id,
                                        &ep_id,
                                        RelationshipKind::Exposes,
                                    ));
                                }
                            }
                        }
                    }
                    "@inject" | "@model" => {
                        if let Some(&arg_id) = arena.children_of(*arguments).first()
                            && let Some(arg_n) = arena.get(arg_id)
                        {
                            let target = arg_n.span.slice().as_trimmed(src);
                            if !target.is_empty()
                                && seen_refs.insert((target.to_owned(), RelationshipKind::DependsOn))
                            {
                                out.parsed.add_unresolved(
                                    UnresolvedRef::new(
                                        &type_id,
                                        target,
                                        RelationshipKind::DependsOn,
                                    )
                                    .with_line(line_no),
                                );
                            }
                        }
                    }
                    _ => {}
                }
            }
            NodePayload::BaseTypeClause { type_ref, .. } => {
                if let Some(tn) = arena.get(*type_ref) {
                    let base = tn.span.slice().as_trimmed(src);
                    if !base.is_empty()
                        && seen_refs.insert((base.to_owned(), RelationshipKind::InheritsFrom))
                    {
                        out.parsed.add_unresolved(
                            UnresolvedRef::new(&type_id, base, RelationshipKind::InheritsFrom)
                                .with_line(line_no),
                        );
                    }
                }
            }
            NodePayload::UiElement { tag_name, .. } => {
                let tag = arena.slice_trimmed(*tag_name, src);
                if !tag.is_empty()
                    && seen_refs.insert((tag.to_owned(), RelationshipKind::Renders))
                {
                    out.parsed.add_unresolved(
                        UnresolvedRef::new(&type_id, tag, RelationshipKind::Renders)
                            .with_line(line_no),
                    );
                }
            }
            _ => {}
        }
    }
}

/// XAML UAST-only hook: `x:Class` view `Type`, `x:DataType`, custom controls (`Renders`),
/// and event/command bindings (`Calls`).
pub fn apply_xaml_uast_semantics<'a>(
    arena: &UastArena,
    root: NodeId,
    ctx: &SemanticFileContext<'a>,
    out: &mut UastExtractOutput<'a>,
) {
    let src = ctx.source;
    let file_id = ctx.file_id();

    let mut x_class: Option<&'a str> = None;
    let mut kv_entries: Vec<(&'a str, &'a str, u32)> = Vec::new();
    let mut rendered_tags: Vec<(&'a str, u32)> = Vec::new();

    if let Some(doc) = arena.get(root)
        && let NodePayload::Document { children } = &doc.payload
    {
        for &cid in arena.children_of(*children) {
            let Some(node) = arena.get(cid) else {
                continue;
            };
            let (line_no, _) = node.span.start_pos_1based();
            match &node.payload {
                NodePayload::UiElement {
                    tag_name,
                    attributes,
                    ..
                } => {
                    let tag = tag_name.as_trimmed(src);
                    if let Some((prefix, local)) = tag.split_once(':')
                        && !matches!(prefix, "x" | "d" | "mc")
                        && local.chars().next().is_some_and(|c| c.is_ascii_uppercase())
                    {
                        rendered_tags.push((local, line_no));
                    }
                    for &aid in arena.children_of(*attributes) {
                        collect_xaml_kv(arena, aid, src, &mut x_class, &mut kv_entries);
                    }
                }
                NodePayload::KeyValueExpression { .. } => {
                    collect_xaml_kv(arena, cid, src, &mut x_class, &mut kv_entries);
                }
                _ => {}
            }
        }
    }

    let view_name = x_class
        .map(|c| c.rsplit('.').next().unwrap_or(c).to_owned())
        .unwrap_or_else(|| component_name_from_path(ctx.file_path));
    let qualified = x_class.unwrap_or(view_name.as_str());
    let type_id = ids::type_id(ctx.file_path, qualified);

    let mut seen_nodes: FxHashSet<String> = out.parsed.nodes.iter().map(|n| n.id.clone()).collect();
    let mut seen_edges: FxHashSet<(String, String, RelationshipKind)> = out
        .parsed
        .edges
        .iter()
        .map(|e| (e.from_id.clone(), e.to_id.clone(), e.kind))
        .collect();
    let mut seen_refs: FxHashSet<(String, RelationshipKind)> = out
        .parsed
        .unresolved_refs
        .iter()
        .map(|r| (r.target_name.clone(), r.kind))
        .collect();

    if seen_nodes.insert(type_id.clone()) {
        out.parsed.add_node(
            ExtractedNode::new(&type_id, NodeKind::Type, &view_name)
                .with_path(ctx.file_path)
                .with_file_path(ctx.file_path)
                .with_language("xaml")
                .with_symbol(qualified)
                .with_line_range(1, src.lines().count().max(1) as u32)
                .with_prop("type_kind", json!("xaml_view")),
        );
    }
    if seen_edges.insert((file_id.clone(), type_id.clone(), RelationshipKind::Contains)) {
        out.parsed
            .add_edge(ExtractedEdge::new(&file_id, &type_id, RelationshipKind::Contains));
    }

    if let Some(cls) = x_class
        && seen_refs.insert((cls.to_owned(), RelationshipKind::DependsOn))
    {
        out.parsed.add_unresolved(
            UnresolvedRef::new(&type_id, cls, RelationshipKind::DependsOn).with_line(1),
        );
    }

    for (key, val, line_no) in kv_entries {
        match key {
            "x:DataType" => {
                let vm = val.rsplit(':').next().unwrap_or(val).trim();
                if !vm.is_empty() && seen_refs.insert((vm.to_owned(), RelationshipKind::DependsOn))
                {
                    out.parsed.add_unresolved(
                        UnresolvedRef::new(&type_id, vm, RelationshipKind::DependsOn)
                            .with_line(line_no),
                    );
                }
            }
            "Click" | "Loaded" | "Tapped" | "SelectionChanged" | "TextChanged" => {
                if !val.starts_with('{')
                    && seen_refs.insert((val.to_owned(), RelationshipKind::Calls))
                {
                    out.parsed.add_unresolved(
                        UnresolvedRef::new(&type_id, val, RelationshipKind::Calls)
                            .with_line(line_no),
                    );
                }
            }
            "Command" => {
                if let Some(pos) = val.find("Binding ") {
                    let target = val[pos + "Binding ".len()..]
                        .split([',', '}', ' '])
                        .next()
                        .unwrap_or("")
                        .trim();
                    if !target.is_empty()
                        && seen_refs.insert((target.to_owned(), RelationshipKind::Calls))
                    {
                        out.parsed.add_unresolved(
                            UnresolvedRef::new(&type_id, target, RelationshipKind::Calls)
                                .with_line(line_no),
                        );
                    }
                }
            }
            _ => {}
        }
    }

    for (local, line_no) in rendered_tags {
        if seen_refs.insert((local.to_owned(), RelationshipKind::Renders)) {
            out.parsed.add_unresolved(
                UnresolvedRef::new(&type_id, local, RelationshipKind::Renders).with_line(line_no),
            );
        }
    }
}

/// Azure Bicep UAST-only hook: emits `Cloud("Azure")`, promotes `bicep:resource` declarations
/// to `CloudResource` (+ Azure `Database` / `Topic` stores), and promotes `bicep:module`
/// declarations to `Module` + `DependsOn` unresolved refs.
pub fn apply_bicep_uast_semantics<'a>(
    arena: &UastArena,
    root: NodeId,
    ctx: &SemanticFileContext<'a>,
    out: &mut UastExtractOutput<'a>,
) {
    let src = ctx.source;
    let file_id = ctx.file_id();
    let mut emitted_azure_cloud = false;
    let cloud_id = ids::symbol_id(ctx.file_path, NodeKind::Cloud, "Azure");

    arena.walk_preorder_pruning(root, |id| {
        let Some(node) = arena.get(id) else {
            return false;
        };
        if let NodePayload::TypeDeclaration {
            name, annotations, ..
        } = &node.payload
        {
            let rname = arena.slice_trimmed(*name, src);
            let (sl, el) = node.span.line_range_1based();
            for &aid in arena.children_of(*annotations) {
                let Some(an) = arena.get(aid) else {
                    continue;
                };
                let NodePayload::Annotation {
                    name: aname,
                    arguments,
                } = &an.payload
                else {
                    continue;
                };
                let ann_name = arena.slice_trimmed(*aname, src);
                let arg_str = arena
                    .children_of(*arguments)
                    .first()
                    .and_then(|&tid| arena.get(tid))
                    .map(|tn| tn.span.slice().as_trimmed(src).trim_matches(['\'', '"']))
                    .unwrap_or("");

                if ann_name == "bicep:resource" {
                    if !emitted_azure_cloud {
                        emitted_azure_cloud = true;
                        out.parsed.add_node(
                            ExtractedNode::new(&cloud_id, NodeKind::Cloud, "Azure")
                                .with_path(ctx.file_path)
                                .with_file_path(ctx.file_path)
                                .with_language("bicep")
                                .with_line_range(1, 1),
                        );
                        out.parsed.add_edge(ExtractedEdge::new(
                            &file_id,
                            &cloud_id,
                            RelationshipKind::Contains,
                        ));
                    }

                    let res_id = ids::symbol_id(ctx.file_path, NodeKind::CloudResource, rname);
                    out.parsed.add_node(
                        ExtractedNode::new(&res_id, NodeKind::CloudResource, rname)
                            .with_path(ctx.file_path)
                            .with_file_path(ctx.file_path)
                            .with_language("bicep")
                            .with_line_range(sl, el)
                            .with_prop("provider", "azure")
                            .with_prop("resource_type", arg_str),
                    );
                    out.parsed.add_edge(ExtractedEdge::new(
                        &file_id,
                        &res_id,
                        RelationshipKind::Contains,
                    ));

                    let low = arg_str.to_ascii_lowercase();
                    if low.contains("dbforpostgresql")
                        || low.contains("dbformysql")
                        || low.contains("sql/servers")
                        || low.contains("documentdb")
                        || low.contains("cache/redis")
                    {
                        let db_id = ids::database_id("azure", rname);
                        out.parsed.add_node(
                            ExtractedNode::new(&db_id, NodeKind::Database, rname)
                                .with_path(ctx.file_path)
                                .with_file_path(ctx.file_path)
                                .with_language("bicep")
                                .with_line_range(sl, el)
                                .with_prop("resource_type", arg_str),
                        );
                        out.parsed.add_edge(ExtractedEdge::new(
                            &res_id,
                            &db_id,
                            RelationshipKind::Contains,
                        ));
                    } else if low.contains("servicebus")
                        || low.contains("eventhub")
                        || low.contains("eventgrid")
                    {
                        let topic_id = ids::topic_id("azure", rname);
                        out.parsed.add_node(
                            ExtractedNode::new(&topic_id, NodeKind::Topic, rname)
                                .with_path(ctx.file_path)
                                .with_file_path(ctx.file_path)
                                .with_language("bicep")
                                .with_line_range(sl, el)
                                .with_prop("resource_type", arg_str),
                        );
                        out.parsed.add_edge(ExtractedEdge::new(
                            &res_id,
                            &topic_id,
                            RelationshipKind::Contains,
                        ));
                    }
                } else if ann_name == "bicep:module" {
                    let mod_id = ids::symbol_id(ctx.file_path, NodeKind::Module, rname);
                    out.parsed.add_node(
                        ExtractedNode::new(&mod_id, NodeKind::Module, rname)
                            .with_path(ctx.file_path)
                            .with_file_path(ctx.file_path)
                            .with_language("bicep")
                            .with_line_range(sl, el)
                            .with_prop("source", arg_str),
                    );
                    out.parsed.add_edge(ExtractedEdge::new(
                        &file_id,
                        &mod_id,
                        RelationshipKind::Contains,
                    ));
                    if !arg_str.is_empty() {
                        out.parsed.add_unresolved(
                            UnresolvedRef::new(&mod_id, arg_str, RelationshipKind::DependsOn)
                                .with_line(sl),
                        );
                    }
                }
            }
        }
        true
    });
}

/// VB.NET UAST-only hook: extracts `<HttpGet/HttpPost/...>` attributes as `Endpoint` nodes
/// and outbound `http(s)://` URL literals as `ExternalService` nodes.
pub fn apply_vbnet_uast_semantics<'a>(
    arena: &UastArena,
    root: NodeId,
    ctx: &SemanticFileContext<'a>,
    out: &mut UastExtractOutput<'a>,
) {
    let src = ctx.source;
    let file_id = ctx.file_id();
    let project_name = ctx.project_name.unwrap_or("default");

    arena.walk_preorder_pruning(root, |id| {
        let Some(node) = arena.get(id) else {
            return false;
        };
        let (line_no, _) = node.span.start_pos_1based();
        match &node.payload {
            NodePayload::Annotation { name, arguments } => {
                let aname = arena.slice_trimmed(*name, src);
                let verb = match aname.to_ascii_lowercase().as_str() {
                    "httpget" | "httpgetattribute" => Some("GET"),
                    "httppost" | "httppostattribute" => Some("POST"),
                    "httpput" | "httpputattribute" => Some("PUT"),
                    "httpdelete" | "httpdeleteattribute" => Some("DELETE"),
                    "httppatch" | "httppatchattribute" => Some("PATCH"),
                    _ => None,
                };
                if let Some(http_verb) = verb
                    && let Some(route) = find_first_string_in_range(arena, *arguments, src)
                {
                    let norm = normalize_http_route("", route);
                    let ep_id = ids::endpoint_id(project_name, http_verb, &norm);
                    out.parsed.add_node(
                        ExtractedNode::new(&ep_id, NodeKind::Endpoint, format!("{http_verb} {norm}"))
                            .with_path(ctx.file_path)
                            .with_file_path(ctx.file_path)
                            .with_language("vbnet")
                            .with_line_range(line_no, line_no)
                            .with_prop("http_method", http_verb)
                            .with_prop("route", norm.as_str()),
                    );
                    out.parsed.add_edge(ExtractedEdge::new(
                        &file_id,
                        &ep_id,
                        RelationshipKind::Exposes,
                    ));
                }
            }
            NodePayload::LiteralExpression { value, .. } => {
                let v = arena.slice_trimmed(*value, src).trim_matches('"');
                if let Some(uri) = crate::uri::parse_uri(v)
                    && uri.is_remote_rpc_endpoint()
                {
                    let svc = match uri.port {
                        Some(p) => format!("{}:{p}", uri.host),
                        None => uri.host.to_owned(),
                    };
                    crate::emit_external_service_call(
                        &mut out.parsed,
                        ctx.file_path,
                        &file_id,
                        &svc,
                        "HTTP",
                        v,
                        line_no,
                    );
                }
            }
            _ => {}
        }
        true
    });
}

/// F# UAST-only hook: extracts `[<EntryPoint>]` functions, Giraffe/Saturn `route` endpoints,
/// and outbound `http(s)://` URL literals.
pub fn apply_fsharp_uast_semantics<'a>(
    arena: &UastArena,
    root: NodeId,
    ctx: &SemanticFileContext<'a>,
    out: &mut UastExtractOutput<'a>,
) {
    let src = ctx.source;
    let file_id = ctx.file_id();
    let project_name = ctx.project_name.unwrap_or("default");

    let mut pending_entry_point = false;

    arena.walk_preorder_pruning(root, |id| {
        let Some(node) = arena.get(id) else {
            return false;
        };
        let (line_no, _) = node.span.start_pos_1based();
        match &node.payload {
            NodePayload::Annotation { name, .. } => {
                if arena
                    .slice_trimmed(*name, src)
                    .eq_ignore_ascii_case("EntryPoint")
                {
                    pending_entry_point = true;
                }
            }
            NodePayload::FunctionDeclaration {
                name, annotations, ..
            } => {
                let fname = arena.slice_trimmed(*name, src);
                let is_entry = pending_entry_point
                    || arena.children_of(*annotations).iter().any(|&aid| {
                        arena.get(aid).is_some_and(|an| {
                            if let NodePayload::Annotation { name: aname, .. } = &an.payload {
                                arena
                                    .slice_trimmed(*aname, src)
                                    .eq_ignore_ascii_case("EntryPoint")
                            } else {
                                false
                            }
                        })
                    });
                if is_entry && !fname.is_empty() {
                    pending_entry_point = false;
                    let ep_id = ids::symbol_id(ctx.file_path, NodeKind::EntryPoint, fname);
                    out.parsed.add_node(
                        ExtractedNode::new(&ep_id, NodeKind::EntryPoint, fname)
                            .with_path(ctx.file_path)
                            .with_file_path(ctx.file_path)
                            .with_language("fsharp")
                            .with_line_range(line_no, line_no),
                    );
                    out.parsed.add_edge(ExtractedEdge::new(
                        &file_id,
                        &ep_id,
                        RelationshipKind::Contains,
                    ));
                }
            }
            NodePayload::CallExpression {
                method, arguments, ..
            } => {
                let m = arena.slice_trimmed(*method, src);
                let verb = match m {
                    "route" | "routef" | "routeCi" | "subRoute" => Some("ANY"),
                    "GET" | "get" => Some("GET"),
                    "POST" | "post" => Some("POST"),
                    "PUT" | "put" => Some("PUT"),
                    "DELETE" | "delete" => Some("DELETE"),
                    _ => None,
                };
                if let Some(http_verb) = verb
                    && let Some(route) = find_first_string_in_range(arena, *arguments, src)
                    && route.starts_with('/')
                {
                    let norm = normalize_http_route("", route);
                    let ep_id = ids::endpoint_id(project_name, http_verb, &norm);
                    out.parsed.add_node(
                        ExtractedNode::new(&ep_id, NodeKind::Endpoint, format!("{http_verb} {norm}"))
                            .with_path(ctx.file_path)
                            .with_file_path(ctx.file_path)
                            .with_language("fsharp")
                            .with_line_range(line_no, line_no)
                            .with_prop("http_method", http_verb)
                            .with_prop("route", norm.as_str()),
                    );
                    out.parsed.add_edge(ExtractedEdge::new(
                        &file_id,
                        &ep_id,
                        RelationshipKind::Exposes,
                    ));
                }
            }
            NodePayload::LiteralExpression { value, .. } => {
                let v = arena.slice_trimmed(*value, src).trim_matches('"');
                if let Some(uri) = crate::uri::parse_uri(v)
                    && uri.is_remote_rpc_endpoint()
                {
                    let svc = match uri.port {
                        Some(p) => format!("{}:{p}", uri.host),
                        None => uri.host.to_owned(),
                    };
                    crate::emit_external_service_call(
                        &mut out.parsed,
                        ctx.file_path,
                        &file_id,
                        &svc,
                        "HTTP",
                        v,
                        line_no,
                    );
                }
            }
            _ => {}
        }
        true
    });
}

fn find_first_string_in_range<'a>(
    arena: &'a UastArena,
    range: ce_uast::NodeRange,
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

fn collect_xaml_kv<'a>(
    arena: &UastArena,
    id: NodeId,
    src: &'a str,
    x_class: &mut Option<&'a str>,
    out: &mut Vec<(&'a str, &'a str, u32)>,
) {
    let Some(node) = arena.get(id) else {
        return;
    };
    let NodePayload::KeyValueExpression { key, value } = &node.payload else {
        return;
    };
    let k = key.as_trimmed(src);
    let Some(val_id) = value else {
        return;
    };
    let Some(val_node) = arena.get(*val_id) else {
        return;
    };
    let v = val_node.span.slice().as_trimmed(src);
    if v.is_empty() {
        return;
    }
    let (line_no, _) = node.span.start_pos_1based();
    if k == "x:Class" && x_class.is_none() {
        *x_class = Some(v);
    }
    out.push((k, v, line_no));
}

fn component_name_from_path(rel_path: &str) -> String {
    let fname = rel_path.rsplit(['/', '\\']).next().unwrap_or(rel_path);
    fname.split('.').next().unwrap_or(fname).to_owned()
}
