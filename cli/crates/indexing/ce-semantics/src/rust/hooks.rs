//! Strictly bounded UAST-only Rust semantic hooks (`ce-semantics/src/rust/hooks.rs`).
//!
//! Operates exclusively on `&UastArena` and `&mut UastExtractOutput` — zero `tree-sitter`.

use ce_ontology::{NodeKind, RelationshipKind};
use ce_uast::{CallSyntaxKind, NodeId, NodePayload, UastArena};
use rustc_hash::{FxHashMap, FxHashSet};

use crate::{
    ExtractedEdge, ExtractedNode, SemanticContext, SemanticFileContext, UastExtractOutput,
    UnresolvedRef, ids, normalize_http_route, promote_file_calls_to_module_init,
};

use super::libraries::apply_rust_special_semantics;

/// Rust UAST-only hook:
/// - Normalizes `use` root crates into `out.imports` (so `axum::Router` also registers `axum`).
/// - Marks items inside `#[cfg(test)] mod ...` or `mod tests` as `is_test = true`.
/// - Promotes top-level `fn main()` to `EntryPoint` (`main-method`).
/// - Handles Tonic gRPC `#[tonic::async_trait]` impls and `async-graphql` `#[Object]`/`#[Subscription]` impls.
/// - Handles Diesel `table! { users ... }` macro invocations.
/// - Handles `#[route("/path", method = "GET")]` / `#[endpoint { ... }]` / `#[oai(...)]` attributes.
/// - Applies Rust-specific library semantics (`apply_rust_special_semantics`) and module-init promotion.
pub fn apply_rust_uast_semantics<'a>(
    arena: &UastArena,
    root: NodeId,
    ctx: &SemanticFileContext<'a>,
    out: &mut UastExtractOutput<'a>,
) {
    let src = ctx.source;
    let file_id = ctx.file_id();
    let project_key = ctx.project_name.or(ctx.project_id).unwrap_or("default");

    // 1. Expand root crate names into `out.imports` (e.g. `axum::routing::get` -> `axum`)
    let mut seen_imports: FxHashSet<String> = out.imports.iter().cloned().collect();
    let mut extra_imports = Vec::new();
    for imp in &out.imports {
        if let Some(root_crate) = imp.split("::").next()
            && !root_crate.is_empty()
            && !matches!(root_crate, "crate" | "self" | "super")
            && seen_imports.insert(root_crate.to_owned())
        {
            extra_imports.push(root_crate.to_owned());
        }
    }
    out.imports.extend(extra_imports);

    for uref in &mut out.parsed.unresolved_refs {
        if uref.from_id == file_id
            && uref.kind == RelationshipKind::DependsOn
            && !uref.properties.iter().any(|(k, _)| k == "import_kind")
        {
            uref.properties
                .push(("import_kind".to_owned(), serde_json::json!("use")));
        }
    }

    // 2. Collect line ranges of `#[cfg(test)]` / `mod tests` blocks from UAST
    let mut test_mod_ranges: Vec<(u32, u32)> = Vec::new();
    arena.walk_preorder_pruning(root, |id| {
        if let Some(node) = arena.get(id)
            && let NodePayload::NamespaceDeclaration { name, children, .. } = &node.payload
        {
            let mname = name.as_trimmed(src);
            let has_cfg_test = mname == "tests"
                || arena.children_of(*children).iter().any(|&cid| {
                    arena.get(cid).is_some_and(|cn| {
                        if let NodePayload::Annotation {
                            name: aname,
                            arguments,
                        } = &cn.payload
                        {
                            aname.as_trimmed(src) == "cfg"
                                && arena.children_of(*arguments).iter().any(|&aid| {
                                    arena
                                        .get(aid)
                                        .is_some_and(|an| an.span.slice().as_trimmed(src).contains("test"))
                                })
                        } else {
                            false
                        }
                    })
                });
            if has_cfg_test {
                test_mod_ranges.push(node.span.line_range_1based());
                return false;
            }
        }
        true
    });

    // 3. Mark functions/types inside test modules and collect top-level `main`
    let mut main_fns: Vec<(String, u32, u32)> = Vec::new();
    let mut fn_id_by_name_line: FxHashMap<(String, u32), String> = FxHashMap::default();
    for node in &mut out.parsed.nodes {
        let sl = node
            .prop("start_line")
            .and_then(|v| v.as_u64())
            .unwrap_or(1) as u32;
        let el = node
            .prop("end_line")
            .and_then(|v| v.as_u64())
            .unwrap_or(sl as u64) as u32;
        if test_mod_ranges
            .iter()
            .any(|&(ms, me)| sl >= ms && sl <= me)
            && matches!(node.kind, NodeKind::Type | NodeKind::Function | NodeKind::Member)
        {
            node.set_prop("is_test", true);
        }
        if node.kind == NodeKind::Function {
            fn_id_by_name_line.insert((node.name.clone(), sl), node.id.clone());
            let is_test_fn = node.prop("is_test").and_then(|v| v.as_bool()) == Some(true);
            let is_method = node.prop("is_method").and_then(|v| v.as_bool()) == Some(true);
            if !out.is_test && !is_test_fn && !is_method && node.name == "main" {
                main_fns.push((node.id.clone(), sl, el));
            }
        }
    }

    for (fn_id, sl, el) in main_fns {
        let ep_id = ids::entrypoint_id(project_key, "main-method", ctx.file_name());
        out.parsed.add_node(
            ExtractedNode::new(&ep_id, NodeKind::EntryPoint, "main")
                .with_path(ctx.file_path)
                .with_file_path(ctx.file_path)
                .with_language("rust")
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
        extract_rust_uast_special_constructs(
            arena,
            root,
            ctx,
            project_key,
            &test_mod_ranges,
            &fn_id_by_name_line,
            out,
        );

        let sem_ctx = SemanticContext {
            file_path: ctx.file_path,
            project_name: project_key,
            imports: &out.imports,
            project_packages: ctx.project_packages,
            is_test: out.is_test,
        };
        apply_rust_special_semantics(&out.semantics.calls, &sem_ctx, &mut out.parsed);
    }

    promote_file_calls_to_module_init(
        &mut out.parsed,
        ctx.file_path,
        &file_id,
        "rust",
        out.is_test,
        false,
    );
}

fn extract_rust_uast_special_constructs<'a>(
    arena: &UastArena,
    root: NodeId,
    ctx: &SemanticFileContext<'a>,
    project_key: &str,
    test_mod_ranges: &[(u32, u32)],
    fn_id_by_name_line: &FxHashMap<(String, u32), String>,
    out: &mut UastExtractOutput<'a>,
) {
    let src = ctx.source;
    let file_id = ctx.file_id();
    let has_tonic_import = out.imports.iter().any(|i| i.starts_with("tonic"));

    arena.walk_preorder_pruning(root, |id| {
        let Some(node) = arena.get(id) else {
            return false;
        };
        let (sl, el) = node.span.line_range_1based();
        if test_mod_ranges.iter().any(|&(ms, me)| sl >= ms && sl <= me) {
            return false;
        }
        match &node.payload {
            NodePayload::ImplDeclaration {
                trait_type,
                annotations,
                members,
                ..
            } => {
                let tr = trait_type.as_trimmed(src);
                let mut is_tonic = false;
                let mut is_gql_obj = false;
                let mut is_gql_sub = false;
                for &aid in arena.children_of(*annotations) {
                    if let Some(an) = arena.get(aid)
                        && let NodePayload::Annotation { name, .. } = &an.payload
                    {
                        match name.as_trimmed(src) {
                            "async_trait" if !tr.is_empty() && has_tonic_import => {
                                is_tonic = true;
                            }
                            "Object" | "graphql_object" => is_gql_obj = true,
                            "Subscription" | "graphql_subscription" => is_gql_sub = true,
                            _ => {}
                        }
                    }
                }
                if is_tonic || is_gql_obj || is_gql_sub {
                    for &mid in arena.children_of(*members) {
                        if let Some(mnode) = arena.get(mid)
                            && let NodePayload::FunctionDeclaration { name, .. } = &mnode.payload
                        {
                            let fname = name.as_trimmed(src);
                            let (msl, mel) = mnode.span.line_range_1based();
                            if fname.is_empty() {
                                continue;
                            }
                            let fn_id = fn_id_by_name_line.get(&(fname.to_owned(), msl));
                            if is_tonic {
                                let trait_short = tr.rsplit("::").next().unwrap_or(tr);
                                let route = format!("/{trait_short}/{fname}");
                                let ep_id = ids::endpoint_id(project_key, "RPC", &route);
                                out.parsed.add_node(
                                    ExtractedNode::new(
                                        &ep_id,
                                        NodeKind::Endpoint,
                                        format!("RPC:{route}"),
                                    )
                                    .with_path(ctx.file_path)
                                    .with_file_path(ctx.file_path)
                                    .with_language("rust")
                                    .with_line_range(msl, mel)
                                    .with_prop("protocol", "gRPC")
                                    .with_prop("framework", "tonic")
                                    .with_prop("rpc_service", trait_short)
                                    .with_prop("rpc_method", fname)
                                    .with_prop("route", route.as_str()),
                                );
                                out.parsed.add_edge(ExtractedEdge::new(
                                    &file_id,
                                    &ep_id,
                                    RelationshipKind::ExposesEndpoint,
                                ));
                                if let Some(fid) = fn_id {
                                    out.parsed.add_edge(ExtractedEdge::new(
                                        &ep_id,
                                        fid,
                                        RelationshipKind::ImplementedBy,
                                    ));
                                }
                            } else {
                                let op = if is_gql_sub { "SUBSCRIPTION" } else { "QUERY" };
                                let route = format!("/graphql/{fname}");
                                let ep_id = ids::endpoint_id(project_key, op, &route);
                                out.parsed.add_node(
                                    ExtractedNode::new(
                                        &ep_id,
                                        NodeKind::Endpoint,
                                        format!("{op} {fname}"),
                                    )
                                    .with_path(ctx.file_path)
                                    .with_file_path(ctx.file_path)
                                    .with_language("rust")
                                    .with_line_range(msl, mel)
                                    .with_prop("protocol", "GraphQL")
                                    .with_prop("framework", "async-graphql")
                                    .with_prop("route", route.as_str()),
                                );
                                out.parsed.add_edge(ExtractedEdge::new(
                                    &file_id,
                                    &ep_id,
                                    RelationshipKind::ExposesEndpoint,
                                ));
                                if let Some(fid) = fn_id {
                                    out.parsed.add_edge(ExtractedEdge::new(
                                        &ep_id,
                                        fid,
                                        RelationshipKind::ImplementedBy,
                                    ));
                                }
                            }
                        }
                    }
                }
            }
            NodePayload::FunctionDeclaration {
                name, annotations, ..
            } => {
                // Actix `#[route("/path", method = "GET")]`, Dropshot `#[endpoint { ... }]`, Poem `#[oai(...)]`
                let fname = name.as_trimmed(src);
                let fn_id = fn_id_by_name_line.get(&(fname.to_owned(), sl));
                for &aid in arena.children_of(*annotations) {
                    if let Some(an) = arena.get(aid)
                        && let NodePayload::Annotation {
                            name: aname,
                            arguments,
                        } = &an.payload
                    {
                        let short = aname.as_trimmed(src);
                        if matches!(short, "route" | "endpoint" | "oai" | "api_operation") {
                            let mut route_val: Option<String> = None;
                            let mut method_val = "GET".to_owned();
                            for &arg_id in arena.children_of(*arguments) {
                                if let Some(arg_n) = arena.get(arg_id)
                                    && let NodePayload::Argument {
                                        name: k,
                                        expression: Some(expr),
                                    } = &arg_n.payload
                                    && let Some(en) = arena.get(*expr)
                                {
                                    let kstr = k.as_trimmed(src);
                                    let vstr = en
                                        .span
                                        .slice()
                                        .as_trimmed(src)
                                        .trim_matches('"');
                                    if (kstr.is_empty() && vstr.starts_with('/') && route_val.is_none())
                                        || (matches!(kstr, "path" | "uri") && !vstr.is_empty())
                                    {
                                        route_val = Some(normalize_http_route("", vstr));
                                    } else if kstr == "method" && !vstr.is_empty() {
                                        method_val = vstr.to_ascii_uppercase();
                                    }
                                }
                            }
                            if let Some(route) = route_val {
                                let ep_id = ids::endpoint_id(project_key, &method_val, &route);
                                out.parsed.add_node(
                                    ExtractedNode::new(
                                        &ep_id,
                                        NodeKind::Endpoint,
                                        format!("{method_val} {route}"),
                                    )
                                    .with_path(ctx.file_path)
                                    .with_file_path(ctx.file_path)
                                    .with_language("rust")
                                    .with_line_range(sl, el)
                                    .with_prop("protocol", "REST")
                                    .with_prop("http_method", method_val.as_str())
                                    .with_prop("route", route.as_str()),
                                );
                                out.parsed.add_edge(ExtractedEdge::new(
                                    &file_id,
                                    &ep_id,
                                    RelationshipKind::ExposesEndpoint,
                                ));
                                if let Some(fid) = fn_id {
                                    out.parsed.add_edge(ExtractedEdge::new(
                                        &ep_id,
                                        fid,
                                        RelationshipKind::ImplementedBy,
                                    ));
                                }
                            }
                        }
                    }
                }
            }
            NodePayload::CallExpression {
                kind: CallSyntaxKind::Macro,
                method,
                arguments,
                ..
            } if method.as_trimmed(src) == "table" => {
                // Diesel `table! { users (id) { ... } }`
                if let Some(&first_arg) = arena.children_of(*arguments).first()
                    && let Some(an) = arena.get(first_arg)
                {
                    let tname = match &an.payload {
                        NodePayload::Argument {
                            expression: Some(e),
                            ..
                        } => arena
                            .get(*e)
                            .map(|en| en.span.slice().as_trimmed(src))
                            .unwrap_or(""),
                        _ => an.span.slice().as_trimmed(src),
                    };
                    if !tname.is_empty() {
                        let tid = ids::table_id(tname);
                        out.parsed.add_node(
                            ExtractedNode::new(&tid, NodeKind::Table, tname)
                                .with_path(ctx.file_path)
                                .with_file_path(ctx.file_path)
                                .with_prop("orm", "diesel")
                                .with_prop("line", sl),
                        );
                        out.parsed.add_edge(ExtractedEdge::new(
                            &file_id,
                            &tid,
                            RelationshipKind::UsesDb,
                        ));
                    }
                }
            }
            _ => {}
        }
        true
    });

    // Actix-web standalone `web::get().to(handler)`
    let mut actix_nodes = Vec::new();
    let mut actix_edges = Vec::new();
    let mut actix_refs = Vec::new();
    for call in &out.semantics.calls {
        if call.method == "to" && call.receiver.to_ascii_lowercase().contains("web::") {
            let rl = call.receiver.to_ascii_lowercase();
            let http_method = if rl.contains("post") {
                "POST"
            } else if rl.contains("put") {
                "PUT"
            } else if rl.contains("delete") {
                "DELETE"
            } else if rl.contains("patch") {
                "PATCH"
            } else {
                "GET"
            };
            let ep_id = ids::endpoint_id(project_key, http_method, "/");
            actix_nodes.push(
                ExtractedNode::new(&ep_id, NodeKind::Endpoint, format!("{http_method} /"))
                    .with_path(ctx.file_path)
                    .with_file_path(ctx.file_path)
                    .with_language("rust")
                    .with_line_range(call.line, call.line)
                    .with_prop("protocol", "REST")
                    .with_prop("http_method", http_method)
                    .with_prop("route", "/")
                    .with_prop("framework", "actix-web"),
            );
            actix_edges.push(ExtractedEdge::new(
                &call.enclosing_id,
                &ep_id,
                RelationshipKind::Exposes,
            ));
            if let Some(harg) = call.args.first() {
                let h = harg.raw.trim();
                let short = h.rsplit("::").next().unwrap_or(h).trim();
                if !short.is_empty() {
                    actix_refs.push(
                        UnresolvedRef::new(&ep_id, short, RelationshipKind::ImplementedBy)
                            .with_line(call.line),
                    );
                }
            }
        }
    }
    for n in actix_nodes {
        out.parsed.add_node(n);
    }
    for e in actix_edges {
        out.parsed.add_edge(e);
    }
    for r in actix_refs {
        out.parsed.add_unresolved(r);
    }
}
