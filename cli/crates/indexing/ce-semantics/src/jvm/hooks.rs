//! Strictly bounded UAST-only JVM semantic hooks (`ce-semantics/src/jvm/hooks.rs`).
//!
//! Operates exclusively on `&UastArena` and `&mut UastExtractOutput` — zero `tree-sitter`.

use ce_ontology::{NodeKind, RelationshipKind};
use ce_uast::{NodeId, NodePayload, NodeRange, UastArena};
use rustc_hash::FxHashSet;
use serde_json::json;

use crate::{
    ExtractedEdge, ExtractedNode, SemanticFileContext, UastExtractOutput, UnresolvedRef, ids,
    normalize_http_route,
};

/// Java UAST-only hook: tags `package` on the File node, adds `import_kind = "import"`,
/// and promotes `static main` methods to `EntryPoint`.
pub fn apply_java_uast_semantics<'a>(
    _arena: &UastArena,
    _root: NodeId,
    ctx: &SemanticFileContext<'a>,
    out: &mut UastExtractOutput<'a>,
) {
    let file_id = ctx.file_id();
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

    if !out.is_test {
        let main_methods: Vec<(String, u32, u32)> = out
            .parsed
            .nodes
            .iter()
            .filter(|n| {
                n.kind == NodeKind::Function
                    && n.name == "main"
                    && n.prop("is_static").and_then(|v| v.as_bool()) == Some(true)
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
        let ep_proj_key = ctx.project_name.or(ctx.project_id).unwrap_or("default");
        for (fn_id, sl, el) in main_methods {
            let ep_id = ids::entrypoint_id(ep_proj_key, "main-method", "main");
            out.parsed.add_node(
                ExtractedNode::new(&ep_id, NodeKind::EntryPoint, "main")
                    .with_path(ctx.file_path)
                    .with_file_path(ctx.file_path)
                    .with_language("java")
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
        let main_fns: Vec<(String, u32, u32)> = out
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
        for (fn_id, sl, el) in main_fns {
            let ep_id = ids::entrypoint_id(project_key, "main-method", "main");
            out.parsed.add_node(
                ExtractedNode::new(&ep_id, NodeKind::EntryPoint, "main")
                    .with_path(ctx.file_path)
                    .with_file_path(ctx.file_path)
                    .with_language("kotlin")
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

        // Ktor routing DSL traversal over CallExpression + nested LambdaExpression
        let has_ktor = out
            .imports
            .iter()
            .any(|i| i.starts_with("io.ktor.server"));
        if has_ktor {
            let mut seen_eps = FxHashSet::default();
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
    if let NodePayload::CallExpression {
        method, arguments, ..
    } = &node.payload
    {
        let m = arena.slice_trimmed(*method, src);
        let (line_no, _) = node.span.start_pos_1based();
        if m == "routing" {
            for &aid in arena.children_of(*arguments) {
                walk_ktor_routes(
                    arena, aid, src, file_path, file_id, project_key, prefix, true, seen_eps, out,
                );
            }
            return;
        }
        if in_routing && m == "route" {
            let seg = find_first_string_in_range(arena, *arguments, src).unwrap_or("");
            let next_prefix = if seg.is_empty() {
                prefix.to_owned()
            } else {
                normalize_http_route(prefix, seg)
            };
            for &aid in arena.children_of(*arguments) {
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
            return;
        }
        if in_routing {
            let verb = match m {
                "get" => Some("GET"),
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
                let sub = find_first_string_in_range(arena, *arguments, src).unwrap_or("");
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

                for action in intent_actions {
                    let act_id = ids::endpoint_id(proj_key, "INTENT", &action);
                    if seen_endpoints.insert(act_id.clone()) {
                        out.parsed.add_node(
                            ExtractedNode::new(
                                &act_id,
                                NodeKind::Endpoint,
                                format!("INTENT {action}"),
                            )
                            .with_path(ctx.file_path)
                            .with_file_path(ctx.file_path)
                            .with_language("android")
                            .with_line_range(line_no, line_no)
                            .with_prop("http_method", json!("INTENT"))
                            .with_prop("route", json!(action))
                            .with_prop("protocol", json!("AndroidIntent"))
                            .with_prop("component", json!(&fq_name)),
                        );
                        out.parsed.add_edge(ExtractedEdge::new(
                            &ep_id,
                            &act_id,
                            RelationshipKind::Exposes,
                        ));
                    }
                }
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
    raw.to_owned()
}
