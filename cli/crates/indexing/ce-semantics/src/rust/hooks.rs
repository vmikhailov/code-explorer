//! Strictly bounded UAST-only Rust semantic hooks (`ce-semantics/src/rust/hooks.rs`).
//!
//! Operates exclusively on `&UastArena` and `&mut UastExtractOutput` — zero `tree-sitter`.

use ce_ontology::{NodeKind, RelationshipKind};
use ce_uast::{CallSyntaxKind, LiteralSyntaxKind, NodeId, NodePayload, UastArena};
use rustc_hash::{FxHashMap, FxHashSet};

use crate::{
    ExtractedEdge, ExtractedNode, SemanticContext, SemanticFileContext, UastExtractOutput,
    UnresolvedRef, ids, normalize_http_route, promote_file_calls_to_module_init,
};

use super::libraries::{
    apply_rust_special_semantics, clean_aws_topic_or_queue_name, emit_topic_edge,
};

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
    collect_rust_uast_crate_imports(arena, root, src, &mut seen_imports, &mut extra_imports);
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
            let has_cfg_test = matches!(mname, "test" | "tests")
                || arena.children_of(*children).iter().any(|&cid| {
                    arena.get(cid).is_some_and(|cn| {
                        if let NodePayload::Annotation {
                            name: aname,
                            arguments,
                        } = &cn.payload
                        {
                            aname.as_trimmed(src) == "cfg"
                                && (cn.span.slice().as_trimmed(src).contains("test")
                                    || arena.children_of(*arguments).iter().any(|&aid| {
                                        arena
                                            .get(aid)
                                            .is_some_and(|an| an.span.slice().as_trimmed(src).contains("test"))
                                    }))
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
    let fn_id_by_name: FxHashMap<String, String> = out
        .parsed
        .nodes
        .iter()
        .filter(|n| n.kind == NodeKind::Function)
        .map(|n| (n.name.clone(), n.id.clone()))
        .collect();
    let type_id_by_name_line: FxHashMap<(String, u32), String> = out
        .parsed
        .nodes
        .iter()
        .filter(|n| n.kind == NodeKind::Type)
        .map(|n| {
            let line = n
                .prop("start_line")
                .and_then(|v| v.as_u64())
                .unwrap_or(0) as u32;
            ((n.name.clone(), line), n.id.clone())
        })
        .collect();

    if !ctx.file_name().eq_ignore_ascii_case("build.rs") {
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
            produced_packages: &[],
            is_test: out.is_test,
        };
        apply_rust_special_semantics(&out.semantics.calls, &sem_ctx, &mut out.parsed);

        apply_rust_uast_axum_seaorm_aws(
            arena,
            root,
            ctx,
            project_key,
            &test_mod_ranges,
            &fn_id_by_name_line,
            &fn_id_by_name,
            &type_id_by_name_line,
            out,
        );

        extract_rust_http_dispatch_endpoints(
            arena,
            root,
            ctx,
            project_key,
            &test_mod_ranges,
            &fn_id_by_name_line,
            out,
        );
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

fn collect_rust_uast_crate_imports(
    arena: &UastArena,
    root: NodeId,
    src: &str,
    seen: &mut FxHashSet<String>,
    extra: &mut Vec<String>,
) {
    let mut push_path = |raw: &str| {
        let cleaned = raw
            .trim()
            .trim_start_matches('&')
            .trim_start_matches("mut ")
            .trim();
        let Some((head, _)) = cleaned.split_once("::") else {
            return;
        };
        let root_crate = head.trim();
        if !root_crate.is_empty()
            && !matches!(root_crate, "crate" | "self" | "super" | "std" | "core" | "alloc")
            && root_crate
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'_')
            && seen.insert(root_crate.to_owned())
        {
            extra.push(root_crate.to_owned());
        }
    };

    arena.walk_preorder_pruning(root, |id| {
        let Some(node) = arena.get(id) else {
            return false;
        };
        match &node.payload {
            NodePayload::TypeReference { name, .. } => {
                push_path(name.as_trimmed(src));
            }
            NodePayload::IdentifierExpression { name, .. } => {
                push_path(name.as_trimmed(src));
            }
            NodePayload::CallExpression { receiver, method, .. } => {
                push_path(receiver.as_trimmed(src));
                push_path(method.as_trimmed(src));
            }
            _ => {}
        }
        true
    });
}

/// Extracts REST/HTTP endpoints from pure-Rust HTTP dispatch functions (e.g. `hyper`, `tiny_http`,
/// or custom TCP HTTP servers) that route requests via `if path == "/api/..."` or `match path { "/api/..." => ... }`.
fn extract_rust_http_dispatch_endpoints<'a>(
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
    let mut seen_eps: FxHashSet<String> = out
        .parsed
        .nodes
        .iter()
        .filter(|n| n.kind == NodeKind::Endpoint)
        .map(|n| n.id.clone())
        .collect();

    arena.walk_preorder_pruning(root, |id| {
        let Some(node) = arena.get(id) else {
            return false;
        };
        let NodePayload::FunctionDeclaration {
            name,
            body: Some(body_id),
            ..
        } = &node.payload
        else {
            return true;
        };

        let (fn_line, _) = node.span.start_pos_1based();
        if test_mod_ranges
            .iter()
            .any(|&(s, e)| fn_line >= s && fn_line <= e)
        {
            return false;
        }

        let Some(body_node) = arena.get(*body_id) else {
            return false;
        };
        let sig_start = (node.span.start_byte as usize).min(src.len());
        let sig_end = (body_node.span.start_byte as usize)
            .max(sig_start)
            .min(src.len());
        let sig_text = src.get(sig_start..sig_end).unwrap_or("");
        let is_http_dispatcher = sig_text.contains("HttpResponse")
            || sig_text.contains("HttpRequest")
            || (sig_text.contains("Response") && sig_text.contains("Request"));
        if !is_http_dispatcher {
            return false;
        }

        let fn_name = name.as_trimmed(src);
        let fn_tokens: Vec<&str> = fn_name
            .split('_')
            .filter(|t| !t.is_empty())
            .collect();
        let has_tok = |want: &str| fn_tokens.iter().any(|t| t.eq_ignore_ascii_case(want));
        let default_method = if has_tok("post") {
            "POST"
        } else if has_tok("put") {
            "PUT"
        } else if has_tok("delete") || has_tok("del") {
            "DELETE"
        } else if has_tok("patch") {
            "PATCH"
        } else {
            "GET"
        };

        let enclosing_id = fn_id_by_name_line
            .get(&(fn_name.to_owned(), fn_line))
            .map(String::as_str)
            .unwrap_or(file_id.as_str());

        arena.walk_preorder_pruning(*body_id, |cid| {
            let Some(cn) = arena.get(cid) else {
                return false;
            };
            if let NodePayload::LiteralExpression {
                kind: LiteralSyntaxKind::String | LiteralSyntaxKind::RawString,
                value,
            } = &cn.payload
            {
                let raw = value.as_trimmed(src).trim_matches('"');
                let is_route_lit = raw.len() >= 3
                    && raw.starts_with('/')
                    && !raw.chars().any(char::is_whitespace)
                    && (raw.starts_with("/api/")
                        || raw.starts_with("/v1/")
                        || raw.starts_with("/v2/")
                        || matches!(raw, "/ws" | "/health" | "/metrics"));
                if !is_route_lit {
                    return true;
                }

                // Only treat string literals that appear in a route comparison/match condition
                // (`==`, `=>`, `starts_with(`, `strip_prefix(`), never JSON response fields.
                let byte_pos = (cn.span.start_byte as usize).min(src.len());
                let line_start = src[..byte_pos].rfind('\n').map_or(0, |p| p + 1);
                let line_end = src[byte_pos..]
                    .find('\n')
                    .map_or(src.len(), |p| byte_pos + p);
                let line_str = src.get(line_start..line_end).unwrap_or("");
                let is_route_cond = line_str.contains("==")
                    || line_str.contains("=>")
                    || line_str.contains("starts_with(")
                    || line_str.contains("strip_prefix(");
                if !is_route_cond {
                    return true;
                }

                let http_method = if line_str.contains("\"POST\"") {
                    "POST"
                } else if line_str.contains("\"PUT\"") {
                    "PUT"
                } else if line_str.contains("\"DELETE\"") {
                    "DELETE"
                } else if line_str.contains("\"PATCH\"") {
                    "PATCH"
                } else if line_str.contains("\"GET\"") {
                    "GET"
                } else {
                    default_method
                };

                let route = normalize_http_route("", raw);
                let (ep_line, _) = cn.span.start_pos_1based();
                let ep_id = ids::endpoint_id(project_key, http_method, &route);
                if seen_eps.insert(ep_id.clone()) {
                    out.parsed.add_node(
                        ExtractedNode::new(&ep_id, NodeKind::Endpoint, format!("{http_method} {route}"))
                            .with_path(ctx.file_path)
                            .with_file_path(ctx.file_path)
                            .with_language("rust")
                            .with_line_range(ep_line, ep_line)
                            .with_prop("protocol", "REST")
                            .with_prop("http_method", http_method)
                            .with_prop("route", route)
                            .with_prop("framework", "rust-http"),
                    );
                    out.parsed.add_edge(ExtractedEdge::new(
                        enclosing_id,
                        &ep_id,
                        RelationshipKind::Exposes,
                    ));
                }
            }
            true
        });

        false
    });
}

#[allow(clippy::too_many_arguments)]
fn apply_rust_uast_axum_seaorm_aws<'a>(
    arena: &UastArena,
    root: NodeId,
    ctx: &SemanticFileContext<'a>,
    project_key: &str,
    test_mod_ranges: &[(u32, u32)],
    fn_id_by_name_line: &FxHashMap<(String, u32), String>,
    fn_id_by_name: &FxHashMap<String, String>,
    type_id_by_name_line: &FxHashMap<(String, u32), String>,
    out: &mut UastExtractOutput<'a>,
) {
    let src = ctx.source;
    let file_id = ctx.file_id();
    let has_axum_import = out.imports.iter().any(|i| i.starts_with("axum"));

    // 1. Collect file-wide struct FieldInitializers (`KeyValueExpression { key, value }`)
    //    so AWS SDK config paths like `&self.publish.topic_arn` resolve through `PublishTargets { topic_arn: ... }`.
    let mut field_initializers: FxHashMap<String, Vec<NodeId>> = FxHashMap::default();
    arena.walk_preorder_pruning(root, |id| {
        let Some(node) = arena.get(id) else {
            return false;
        };
        if let NodePayload::KeyValueExpression {
            key,
            value: Some(val_id),
        } = &node.payload
        {
            let k = key.as_trimmed(src);
            if !k.is_empty() {
                field_initializers.entry(k.to_owned()).or_default().push(*val_id);
            }
        }
        true
    });

    // 2. Walk top-level / impl items for SeaORM entities and Function bodies for Axum + AWS SDK chains.
    let mut seen_endpoints: FxHashSet<String> = FxHashSet::default();
    let mut seen_tables: FxHashSet<String> = FxHashSet::default();

    arena.walk_preorder_pruning(root, |id| {
        let Some(node) = arena.get(id) else {
            return false;
        };
        let (sl, _) = node.span.line_range_1based();
        if test_mod_ranges.iter().any(|&(ms, me)| sl >= ms && sl <= me) {
            return false;
        }
        match &node.payload {
            NodePayload::TypeDeclaration {
                name,
                annotations,
                ..
            } => {
                let tname = name.as_trimmed(src);
                let mut is_sea_orm_entity = false;
                let mut sea_orm_table: Option<String> = None;
                let mut sea_orm_schema: Option<String> = None;
                for &aid in arena.children_of(*annotations) {
                    if let Some(an) = arena.get(aid)
                        && let NodePayload::Annotation {
                            name: aname,
                            arguments,
                        } = &an.payload
                    {
                        let an_short = aname.as_trimmed(src);
                        if an_short == "DeriveEntityModel" {
                            is_sea_orm_entity = true;
                        } else if an_short == "sea_orm" {
                            is_sea_orm_entity = true;
                            for &arg_id in arena.children_of(*arguments) {
                                if let Some(arg_n) = arena.get(arg_id)
                                    && let NodePayload::Argument {
                                        name: k,
                                        expression: Some(expr),
                                    } = &arg_n.payload
                                {
                                    let kstr = k.as_trimmed(src);
                                    if let Some(val_str) = extract_rust_uast_string(arena, *expr, src) {
                                        if kstr == "table_name" && !val_str.is_empty() {
                                            sea_orm_table = Some(val_str);
                                        } else if kstr == "schema_name" && !val_str.is_empty() {
                                            sea_orm_schema = Some(val_str);
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
                if is_sea_orm_entity {
                    let tbl_name = sea_orm_table
                        .as_deref()
                        .filter(|s| !s.is_empty())
                        .unwrap_or(tname);
                    if !tbl_name.is_empty() {
                        let tid = ids::table_id(tbl_name);
                        if seen_tables.insert(tid.clone()) {
                            let mut tnode = ExtractedNode::new(&tid, NodeKind::Table, tbl_name)
                                .with_path(ctx.file_path)
                                .with_file_path(ctx.file_path);
                            if let Some(ref sch) = sea_orm_schema {
                                tnode = tnode.with_prop("schema", sch.as_str());
                            }
                            out.parsed.add_node(tnode);
                        }
                        let type_id = type_id_by_name_line
                            .get(&(tname.to_owned(), sl))
                            .cloned()
                            .unwrap_or_else(|| ids::symbol_id(ctx.file_path, NodeKind::Type, tname));
                        out.parsed.add_edge(ExtractedEdge::new(
                            &type_id,
                            &tid,
                            RelationshipKind::PersistedIn,
                        ));
                    }
                }
                true
            }
            NodePayload::FunctionDeclaration {
                name,
                body: Some(body_id),
                ..
            } => {
                let fname = name.as_trimmed(src);
                let enclosing_id = fn_id_by_name_line
                    .get(&(fname.to_owned(), sl))
                    .cloned()
                    .unwrap_or_else(|| file_id.clone());
                let mut let_env: FxHashMap<String, NodeId> = FxHashMap::default();
                let mut seen_aws_calls: FxHashSet<NodeId> = FxHashSet::default();
                walk_rust_fn_body_uast(
                    arena,
                    *body_id,
                    src,
                    ctx.file_path,
                    project_key,
                    &enclosing_id,
                    has_axum_import,
                    "",
                    fn_id_by_name,
                    &field_initializers,
                    &mut let_env,
                    &mut seen_endpoints,
                    &mut seen_aws_calls,
                    out,
                );
                false
            }
            _ => true,
        }
    });
}

#[allow(clippy::too_many_arguments)]
fn walk_rust_fn_body_uast<'a>(
    arena: &UastArena,
    node_id: NodeId,
    src: &str,
    file_path: &str,
    project_key: &str,
    enclosing_id: &str,
    has_axum_import: bool,
    route_prefix: &str,
    fn_id_by_name: &FxHashMap<String, String>,
    field_initializers: &FxHashMap<String, Vec<NodeId>>,
    let_env: &mut FxHashMap<String, NodeId>,
    seen_endpoints: &mut FxHashSet<String>,
    seen_aws_calls: &mut FxHashSet<NodeId>,
    out: &mut UastExtractOutput<'a>,
) {
    let Some(node) = arena.get(node_id) else {
        return;
    };
    let (sl, _) = node.span.line_range_1based();
    match &node.payload {
        NodePayload::BlockStatement { statements, .. } => {
            for &sid in arena.children_of(*statements) {
                walk_rust_fn_body_uast(
                    arena,
                    sid,
                    src,
                    file_path,
                    project_key,
                    enclosing_id,
                    has_axum_import,
                    route_prefix,
                    fn_id_by_name,
                    field_initializers,
                    let_env,
                    seen_endpoints,
                    seen_aws_calls,
                    out,
                );
            }
        }
        NodePayload::VariableDeclaration {
            name,
            initializer: Some(init_id),
            ..
        } => {
            let vname = name.as_trimmed(src);
            if !vname.is_empty() {
                let_env.insert(vname.to_owned(), *init_id);
            }
            walk_rust_fn_body_uast(
                arena,
                *init_id,
                src,
                file_path,
                project_key,
                enclosing_id,
                has_axum_import,
                route_prefix,
                fn_id_by_name,
                field_initializers,
                let_env,
                seen_endpoints,
                seen_aws_calls,
                out,
            );
        }
        NodePayload::CallExpression { .. } => {
            // A. Axum router route/nest chain
            walk_axum_call_chain(
                arena,
                node_id,
                src,
                file_path,
                project_key,
                enclosing_id,
                has_axum_import,
                route_prefix,
                fn_id_by_name,
                seen_endpoints,
                out,
            );
            // B. AWS SDK fluent operation chains (receive_message / send_message / publish)
            if !seen_aws_calls.contains(&node_id) {
                inspect_aws_fluent_chain(
                    arena,
                    node_id,
                    src,
                    enclosing_id,
                    let_env,
                    field_initializers,
                    seen_aws_calls,
                    out,
                );
            }
            // Also recurse into nested calls/arguments
            for child in rust_direct_expr_children(arena, node_id) {
                walk_rust_fn_body_uast(
                    arena,
                    child,
                    src,
                    file_path,
                    project_key,
                    enclosing_id,
                    has_axum_import,
                    route_prefix,
                    fn_id_by_name,
                    field_initializers,
                    let_env,
                    seen_endpoints,
                    seen_aws_calls,
                    out,
                );
            }
            let _ = sl;
        }
        _ => {
            for child in rust_direct_expr_children(arena, node_id) {
                walk_rust_fn_body_uast(
                    arena,
                    child,
                    src,
                    file_path,
                    project_key,
                    enclosing_id,
                    has_axum_import,
                    route_prefix,
                    fn_id_by_name,
                    field_initializers,
                    let_env,
                    seen_endpoints,
                    seen_aws_calls,
                    out,
                );
            }
        }
    }
}

fn rust_direct_expr_children(arena: &UastArena, node_id: NodeId) -> Vec<NodeId> {
    let mut kids = Vec::new();
    let Some(node) = arena.get(node_id) else {
        return kids;
    };
    match &node.payload {
        NodePayload::ReturnStatement { expression: Some(e) }
        | NodePayload::ParenthesizedExpression { expression: Some(e) }
        | NodePayload::UnaryExpression { operand: Some(e), .. }
        | NodePayload::AssignmentExpression { right: Some(e), .. } => {
            kids.push(*e);
        }
        NodePayload::ConditionalExpression {
            condition,
            consequence,
            alternative,
        } => {
            if let Some(c) = condition {
                kids.push(*c);
            }
            if let Some(t) = consequence {
                kids.push(*t);
            }
            if let Some(e) = alternative {
                kids.push(*e);
            }
        }
        NodePayload::CallExpression {
            callee, arguments, ..
        } => {
            if let Some(c) = callee {
                kids.push(*c);
            }
            for &aid in arena.children_of(*arguments) {
                if let Some(an) = arena.get(aid)
                    && let NodePayload::Argument {
                        expression: Some(e),
                        ..
                    } = &an.payload
                {
                    kids.push(*e);
                }
            }
        }
        NodePayload::MemberAccessExpression { object: Some(o), .. } => {
            kids.push(*o);
        }
        NodePayload::CollectionExpression { elements, .. } => {
            kids.extend(arena.children_of(*elements).iter().copied());
        }
        NodePayload::KeyValueExpression { value: Some(v), .. } => {
            kids.push(*v);
        }
        NodePayload::LambdaExpression { body: Some(b), .. } => {
            kids.push(*b);
        }
        NodePayload::ControlFlowStatement {
            condition,
            body,
            ..
        } => {
            if let Some(c) = condition {
                kids.push(*c);
            }
            if let Some(b) = body {
                kids.push(*b);
            }
        }
        NodePayload::SyntaxList { items, .. } => {
            kids.extend(arena.children_of(*items).iter().copied());
        }
        _ => {}
    }
    kids
}

#[allow(clippy::too_many_arguments)]
fn walk_axum_call_chain<'a>(
    arena: &UastArena,
    node_id: NodeId,
    src: &str,
    file_path: &str,
    project_key: &str,
    enclosing_id: &str,
    has_axum_import: bool,
    prefix: &str,
    fn_id_by_name: &FxHashMap<String, String>,
    seen_endpoints: &mut FxHashSet<String>,
    out: &mut UastExtractOutput<'a>,
) {
    let Some(node) = arena.get(node_id) else {
        return;
    };
    let NodePayload::CallExpression {
        callee,
        receiver,
        method,
        arguments,
        ..
    } = &node.payload
    else {
        return;
    };
    let mname = method.as_trimmed(src);
    if !matches!(mname, "route" | "route_service") {
        return;
    }
    let recv_raw = receiver.as_trimmed(src);
    let recv_lower = recv_raw.to_ascii_lowercase();
    let is_router_recv = has_axum_import
        || recv_lower.contains("router")
        || recv_lower.contains(".route")
        || recv_lower == "app"
        || recv_lower == "api"
        || recv_lower == "routes";
    if !is_router_recv {
        return;
    }
    let _ = callee;
    let args = arena.children_of(*arguments);
    if args.len() < 2 {
        return;
    }
    let Some(raw_path) = arg_expr(arena, args[0]).and_then(|e| extract_rust_uast_string(arena, e, src)) else {
        return;
    };
    let full_route = normalize_http_route(prefix, &raw_path);
    let (line, _) = node.span.line_range_1based();
    if let Some(handler_expr) = arg_expr(arena, args[1]) {
        let mut method_handlers = Vec::new();
        collect_axum_method_handlers(arena, handler_expr, src, &mut method_handlers);
        for (http_method, handler_name) in method_handlers {
            let ep_id = ids::endpoint_id(project_key, http_method, &full_route);
            if seen_endpoints.insert(ep_id.clone()) {
                let ep_name = format!("{http_method}:{full_route}");
                out.parsed.add_node(
                    ExtractedNode::new(&ep_id, NodeKind::Endpoint, ep_name)
                        .with_path(file_path)
                        .with_file_path(file_path)
                        .with_line_range(line, line)
                        .with_prop("http_method", http_method)
                        .with_prop("route", full_route.as_str())
                        .with_prop("framework", "axum")
                        .with_prop("protocol", "REST"),
                );
            }
            out.parsed.add_edge(ExtractedEdge::new(
                enclosing_id,
                &ep_id,
                RelationshipKind::Exposes,
            ));
            if let Some(hname) = handler_name {
                let short_h = hname.rsplit("::").next().unwrap_or(&hname);
                if let Some(h_fn_id) = fn_id_by_name.get(short_h) {
                    out.parsed.add_edge(ExtractedEdge::new(
                        &ep_id,
                        h_fn_id,
                        RelationshipKind::Triggers,
                    ));
                } else {
                    out.parsed.unresolved_refs.push(
                        UnresolvedRef::new(&ep_id, short_h, RelationshipKind::Calls)
                            .with_line(line),
                    );
                }
            }
        }
    }
}

fn collect_axum_method_handlers(
    arena: &UastArena,
    expr_id: NodeId,
    src: &str,
    out: &mut Vec<(&'static str, Option<String>)>,
) {
    let Some(node) = arena.get(expr_id) else {
        return;
    };
    let NodePayload::CallExpression {
        callee,
        method,
        arguments,
        ..
    } = &node.payload
    else {
        return;
    };
    // Recurse into inner receiver call first (e.g. `get(a)` inside `get(a).post(b)`).
    if let Some(cid) = callee
        && let Some(cn) = arena.get(*cid)
        && let NodePayload::MemberAccessExpression {
            object: Some(obj_id),
            ..
        } = &cn.payload
    {
        collect_axum_method_handlers(arena, *obj_id, src, out);
    }
    let mraw = method.as_trimmed(src);
    let mshort = mraw.rsplit("::").next().unwrap_or(mraw).to_ascii_lowercase();
    let http_method = match mshort.as_str() {
        "get" => Some("GET"),
        "post" => Some("POST"),
        "put" => Some("PUT"),
        "delete" => Some("DELETE"),
        "patch" => Some("PATCH"),
        "head" => Some("HEAD"),
        "options" => Some("OPTIONS"),
        "any" => Some("ANY"),
        "trace" => Some("TRACE"),
        _ => None,
    };
    if let Some(verb) = http_method {
        let handler_name = arena
            .children_of(*arguments)
            .first()
            .and_then(|&aid| arg_expr(arena, aid))
            .and_then(|eid| extract_rust_handler_name(arena, eid, src));
        out.push((verb, handler_name));
    }
}

fn extract_rust_handler_name(arena: &UastArena, expr_id: NodeId, src: &str) -> Option<String> {
    let node = arena.get(expr_id)?;
    match &node.payload {
        NodePayload::IdentifierExpression { name, .. } => Some(name.as_trimmed(src).to_owned()),
        NodePayload::MemberAccessExpression { member, .. } => {
            Some(member.as_trimmed(src).to_owned())
        }
        _ => None,
    }
}

#[allow(clippy::too_many_arguments)]
fn inspect_aws_fluent_chain<'a>(
    arena: &UastArena,
    outer_id: NodeId,
    src: &str,
    enclosing_id: &str,
    let_env: &FxHashMap<String, NodeId>,
    field_initializers: &FxHashMap<String, Vec<NodeId>>,
    seen_aws_calls: &mut FxHashSet<NodeId>,
    out: &mut UastExtractOutput<'a>,
) {
    // Walk outer -> inner call chain (`send().await?.queue_url(x).receive_message()`).
    let mut has_receive_message = false;
    let mut has_send_message = false;
    let mut has_publish = false;
    let mut queue_or_topic_arg: Option<NodeId> = None;
    let mut chain_nodes: Vec<NodeId> = Vec::new();
    let mut cur_opt = Some(outer_id);
    while let Some(cid) = cur_opt {
        let Some(unwrapped) = unwrap_rust_try_await(arena, cid) else {
            break;
        };
        let Some(cnode) = arena.get(unwrapped) else {
            break;
        };
        let NodePayload::CallExpression {
            callee,
            method,
            arguments,
            ..
        } = &cnode.payload
        else {
            break;
        };
        chain_nodes.push(unwrapped);
        let mraw = method.as_trimmed(src);
        let mshort = mraw.rsplit("::").next().unwrap_or(mraw);
        let arg_slice = arena.children_of(*arguments);
        let is_zero_arg_method_on_receiver = arg_slice.is_empty()
            && callee
                .and_then(|c| arena.get(c))
                .is_some_and(|cn| matches!(cn.payload, NodePayload::MemberAccessExpression { .. }));
        match mshort {
            "receive_message" if is_zero_arg_method_on_receiver => has_receive_message = true,
            "send_message" | "send_message_batch" if is_zero_arg_method_on_receiver => {
                has_send_message = true;
            }
            "publish" | "publish_batch" if is_zero_arg_method_on_receiver => {
                has_publish = true;
            }
            "queue_url" | "topic_arn" | "target_arn"
                if !arg_slice.is_empty() && queue_or_topic_arg.is_none() =>
            {
                queue_or_topic_arg = arg_expr(arena, arg_slice[0]);
            }
            _ => {}
        }
        cur_opt = callee
            .and_then(|c| arena.get(c))
            .and_then(|cn| match &cn.payload {
                NodePayload::MemberAccessExpression { object, .. } => *object,
                _ => None,
            });
    }

    if !has_receive_message && !has_send_message && !has_publish {
        return;
    }
    for n in chain_nodes {
        seen_aws_calls.insert(n);
    }
    let Some(arg_id) = queue_or_topic_arg else {
        return;
    };
    let topic = resolve_aws_queue_or_topic(arena, arg_id, src, let_env, field_initializers, 0);
    if topic.is_empty() {
        return;
    }
    let broker = if has_publish { "sns" } else { "sqs" };
    let is_pub = !has_receive_message;
    emit_topic_edge(&mut out.parsed, enclosing_id, broker, &topic, is_pub);
}

fn unwrap_rust_try_await(arena: &UastArena, mut id: NodeId) -> Option<NodeId> {
    for _ in 0..8 {
        let node = arena.get(id)?;
        match &node.payload {
            NodePayload::UnaryExpression {
                operand: Some(inner),
                ..
            }
            | NodePayload::ParenthesizedExpression {
                expression: Some(inner),
            } => id = *inner,
            NodePayload::SyntaxList { items, .. }
                if arena.children_of(*items).len() == 1 =>
            {
                id = arena.children_of(*items)[0];
            }
            _ => return Some(id),
        }
    }
    Some(id)
}

fn resolve_aws_queue_or_topic(
    arena: &UastArena,
    expr_id: NodeId,
    src: &str,
    let_env: &FxHashMap<String, NodeId>,
    field_initializers: &FxHashMap<String, Vec<NodeId>>,
    depth: u8,
) -> String {
    let Some(node) = arena.get(expr_id) else {
        return String::new();
    };
    let raw = node.span.slice().as_trimmed(src);
    let direct = if let Some(lit) = extract_rust_uast_string(arena, expr_id, src) {
        clean_aws_topic_or_queue_name(&format!("\"{lit}\""))
    } else {
        clean_aws_topic_or_queue_name(raw)
    };
    if !direct.is_empty() || depth >= 3 {
        return direct;
    }

    // Unwrap `&expr` / `*expr` / `.clone()` before identifier/field-path resolution.
    let unwrapped = unwrap_rust_ref_and_clone(arena, expr_id, src);
    if let Some(unode) = arena.get(unwrapped) {
        match &unode.payload {
            NodePayload::IdentifierExpression { name, .. } => {
                let ident = name.as_trimmed(src);
                if let Some(&bound_id) = let_env.get(ident) {
                    return resolve_aws_queue_or_topic(
                        arena,
                        bound_id,
                        src,
                        let_env,
                        field_initializers,
                        depth + 1,
                    );
                }
            }
            NodePayload::MemberAccessExpression { member, .. } => {
                let field_name = member.as_trimmed(src);
                if let Some(inits) = field_initializers.get(field_name) {
                    let mut candidates: FxHashSet<String> = FxHashSet::default();
                    for &init_id in inits {
                        let resolved = resolve_aws_queue_or_topic(
                            arena,
                            init_id,
                            src,
                            let_env,
                            field_initializers,
                            depth + 1,
                        );
                        if !resolved.is_empty() {
                            candidates.insert(resolved);
                        }
                    }
                    if candidates.len() == 1
                        && let Some(only) = candidates.into_iter().next()
                    {
                        return only;
                    }
                }
            }
            _ => {}
        }
    }
    String::new()
}

fn unwrap_rust_ref_and_clone(arena: &UastArena, mut id: NodeId, src: &str) -> NodeId {
    for _ in 0..8 {
        let Some(node) = arena.get(id) else {
            return id;
        };
        match &node.payload {
            NodePayload::UnaryExpression {
                operand: Some(inner),
                ..
            }
            | NodePayload::ParenthesizedExpression {
                expression: Some(inner),
            } => id = *inner,
            NodePayload::SyntaxList { items, .. }
                if arena.children_of(*items).len() == 1 =>
            {
                id = arena.children_of(*items)[0];
            }
            NodePayload::CallExpression {
                callee: Some(cid),
                method,
                arguments,
                ..
            } if arena.children_of(*arguments).is_empty()
                && matches!(
                    method.as_trimmed(src),
                    "clone"
                        | "to_string"
                        | "to_owned"
                        | "as_str"
                        | "as_ref"
                        | "as_deref"
                        | "into"
                        | "unwrap"
                        | "borrow"
                        | "deref"
                ) =>
            {
                if let Some(cn) = arena.get(*cid)
                    && let NodePayload::MemberAccessExpression {
                        object: Some(obj_id),
                        ..
                    } = &cn.payload
                {
                    id = *obj_id;
                } else {
                    return id;
                }
            }
            _ => return id,
        }
    }
    id
}

fn arg_expr(arena: &UastArena, arg_id: NodeId) -> Option<NodeId> {
    let node = arena.get(arg_id)?;
    match &node.payload {
        NodePayload::Argument {
            expression: Some(e),
            ..
        } => Some(*e),
        _ => Some(arg_id),
    }
}

fn extract_rust_uast_string(arena: &UastArena, expr_id: NodeId, src: &str) -> Option<String> {
    let node = arena.get(expr_id)?;
    if let NodePayload::LiteralExpression {
        kind: LiteralSyntaxKind::String,
        value,
    } = &node.payload
    {
        let raw = value.as_trimmed(src);
        let unquoted = raw
            .strip_prefix('"')
            .and_then(|s| s.strip_suffix('"'))
            .unwrap_or(raw);
        return Some(unquoted.to_owned());
    }
    None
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
                                    .with_prop("protocol", "GRPC")
                                    .with_prop("http_method", "RPC")
                                    .with_prop("framework", "tonic")
                                    .with_prop("rpc_service", trait_short)
                                    .with_prop("rpc_method", fname)
                                    .with_prop("route", route.as_str()),
                                );
                                out.parsed.add_edge(ExtractedEdge::new(
                                    &file_id,
                                    &ep_id,
                                    RelationshipKind::Exposes,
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
                                    .with_prop("protocol", "GRAPHQL")
                                    .with_prop("http_method", op)
                                    .with_prop("framework", "async-graphql")
                                    .with_prop("route", route.as_str()),
                                );
                                out.parsed.add_edge(ExtractedEdge::new(
                                    &file_id,
                                    &ep_id,
                                    RelationshipKind::Exposes,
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
                                    RelationshipKind::Exposes,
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

    // Actix-web `.route("/path", web::get().to(handler))` and `web::resource("/path").route(web::get().to(handler))`
    // Matched structurally over UAST subtrees so chained `.route(...).route(...)` calls sharing a
    // single outer call line never cross-contaminate routes and standalone `web::get().to(...)` never
    // collapses onto "/".
    let mut actix_nodes = Vec::new();
    let mut actix_edges = Vec::new();
    let mut actix_refs = Vec::new();
    collect_actix_routes_uast(
        arena,
        root,
        src,
        ctx.file_path,
        project_key,
        &file_id,
        test_mod_ranges,
        fn_id_by_name_line,
        &mut actix_nodes,
        &mut actix_edges,
        &mut actix_refs,
    );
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

#[allow(clippy::too_many_arguments)]
fn collect_actix_routes_uast(
    arena: &UastArena,
    node_id: NodeId,
    src: &str,
    file_path: &str,
    project_key: &str,
    enclosing_id: &str,
    test_mod_ranges: &[(u32, u32)],
    fn_id_by_name_line: &FxHashMap<(String, u32), String>,
    nodes_out: &mut Vec<ExtractedNode>,
    edges_out: &mut Vec<ExtractedEdge>,
    refs_out: &mut Vec<UnresolvedRef>,
) {
    let Some(node) = arena.get(node_id) else {
        return;
    };
    let (sl, _) = node.span.line_range_1based();
    if test_mod_ranges.iter().any(|&(ms, me)| sl >= ms && sl <= me) {
        return;
    }

    let mut next_enclosing = enclosing_id;
    match &node.payload {
        NodePayload::FunctionDeclaration { name, .. } => {
            let fname = name.as_trimmed(src);
            if let Some(fid) = fn_id_by_name_line.get(&(fname.to_owned(), sl)) {
                next_enclosing = fid.as_str();
            }
        }
        NodePayload::CallExpression {
            callee,
            method,
            arguments,
            ..
        } if method.as_trimmed(src) == "route" => {
            let args = arena.children_of(*arguments);
            if args.len() >= 2
                && let Some(path) = extract_rust_string_arg(arena, args[0], src)
                    .filter(|s| s.starts_with('/'))
            {
                let route = normalize_http_route("", &path);
                emit_actix_web_to_in_subtree(
                    arena,
                    args[1],
                    src,
                    file_path,
                    project_key,
                    next_enclosing,
                    &route,
                    nodes_out,
                    edges_out,
                    refs_out,
                );
            } else if args.len() == 1
                && let Some(path) = callee.and_then(|cid| find_enclosing_resource_path(arena, cid, src))
            {
                let route = normalize_http_route("", &path);
                emit_actix_web_to_in_subtree(
                    arena,
                    args[0],
                    src,
                    file_path,
                    project_key,
                    next_enclosing,
                    &route,
                    nodes_out,
                    edges_out,
                    refs_out,
                );
            }
        }
        _ => {}
    }

    let mut kids = Vec::new();
    arena.visit_direct_children(node_id, |c| kids.push(c));
    for c in kids {
        collect_actix_routes_uast(
            arena,
            c,
            src,
            file_path,
            project_key,
            next_enclosing,
            test_mod_ranges,
            fn_id_by_name_line,
            nodes_out,
            edges_out,
            refs_out,
        );
    }
}

fn extract_rust_string_arg(arena: &UastArena, arg_id: NodeId, src: &str) -> Option<String> {
    let mut cur = arg_id;
    if let Some(n) = arena.get(cur)
        && let NodePayload::Argument {
            expression: Some(e),
            ..
        } = &n.payload
    {
        cur = *e;
    }
    let node = arena.get(cur)?;
    if let NodePayload::LiteralExpression {
        kind: LiteralSyntaxKind::String | LiteralSyntaxKind::RawString,
        value,
    } = &node.payload
    {
        let raw = value.as_trimmed(src);
        let unquoted = raw
            .strip_prefix("r#\"")
            .and_then(|s| s.strip_suffix("\"#"))
            .or_else(|| raw.strip_prefix("r\"").and_then(|s| s.strip_suffix('"')))
            .unwrap_or_else(|| raw.trim_matches('"'));
        let trimmed = unquoted.trim();
        if !trimmed.is_empty() {
            return Some(trimmed.to_owned());
        }
    }
    None
}

fn find_enclosing_resource_path(arena: &UastArena, node_id: NodeId, src: &str) -> Option<String> {
    let mut found = None;
    arena.walk_preorder_pruning(node_id, |id| {
        if found.is_some() {
            return false;
        }
        if let Some(n) = arena.get(id)
            && let NodePayload::CallExpression {
                method, arguments, ..
            } = &n.payload
            && method.as_trimmed(src) == "resource"
            && let Some(&arg0) = arena.children_of(*arguments).first()
            && let Some(path) = extract_rust_string_arg(arena, arg0, src)
            && path.starts_with('/')
        {
            found = Some(path);
            return false;
        }
        true
    });
    found
}

#[allow(clippy::too_many_arguments)]
fn emit_actix_web_to_in_subtree(
    arena: &UastArena,
    subtree_id: NodeId,
    src: &str,
    file_path: &str,
    project_key: &str,
    enclosing_id: &str,
    route: &str,
    nodes_out: &mut Vec<ExtractedNode>,
    edges_out: &mut Vec<ExtractedEdge>,
    refs_out: &mut Vec<UnresolvedRef>,
) {
    arena.walk_preorder_pruning(subtree_id, |id| {
        let Some(n) = arena.get(id) else {
            return false;
        };
        if let NodePayload::CallExpression {
            receiver,
            method,
            arguments,
            ..
        } = &n.payload
            && method.as_trimmed(src) == "to"
        {
            let recv_text = receiver.as_trimmed(src);
            let rl = recv_text.to_ascii_lowercase();
            if rl.contains("web::") {
                let http_method = if rl.contains("post") {
                    "POST"
                } else if rl.contains("put") {
                    "PUT"
                } else if rl.contains("delete") {
                    "DELETE"
                } else if rl.contains("patch") {
                    "PATCH"
                } else if rl.contains("head") {
                    "HEAD"
                } else {
                    "GET"
                };
                let (call_line, _) = n.span.start_pos_1based();
                let ep_id = ids::endpoint_id(project_key, http_method, route);
                nodes_out.push(
                    ExtractedNode::new(&ep_id, NodeKind::Endpoint, format!("{http_method} {route}"))
                        .with_path(file_path)
                        .with_file_path(file_path)
                        .with_language("rust")
                        .with_line_range(call_line, call_line)
                        .with_prop("protocol", "REST")
                        .with_prop("http_method", http_method)
                        .with_prop("route", route)
                        .with_prop("framework", "actix-web"),
                );
                edges_out.push(ExtractedEdge::new(
                    enclosing_id,
                    &ep_id,
                    RelationshipKind::Exposes,
                ));
                if let Some(&harg_id) = arena.children_of(*arguments).first()
                    && let Some(hnode) = arena.get(harg_id)
                {
                    let h = hnode.span.slice().as_trimmed(src);
                    let short = h.rsplit("::").next().unwrap_or(h).trim();
                    if !short.is_empty() {
                        refs_out.push(
                            UnresolvedRef::new(&ep_id, short, RelationshipKind::ImplementedBy)
                                .with_line(call_line),
                        );
                    }
                }
            }
        }
        true
    });
}
