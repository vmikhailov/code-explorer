//! Strictly bounded UAST-only Python semantic hooks (`ce-semantics/src/python/hooks.rs`).
//!
//! Operates exclusively on `&UastArena` and `&mut UastExtractOutput` — zero `tree-sitter`.

use ce_ontology::{NodeKind, RelationshipKind};
use ce_uast::{ControlFlowKind, NodeId, NodePayload, UastArena};
use rustc_hash::{FxHashMap, FxHashSet};
use serde_json::json;

use crate::{
    ExtractedEdge, ExtractedNode, SemanticFileContext, UastExtractOutput, UnresolvedRef, ids,
    normalize_http_route,
};

/// Python UAST-only semantic hook:
/// - FastAPI / Flask / Starlette / Litestar / Sanic / Quart / Django-Ninja HTTP route decorators
///   (with `APIRouter(prefix=...)` / `Blueprint(..., url_prefix=...)` resolution)
/// - Django `path(...)` / `re_path(...)` / `url(...)` URL route calls
/// - ORM model classes (SQLAlchemy, Django ORM, SQLModel, Tortoise, Peewee, Beanie/MongoEngine)
///   mapped to `Table` + `PersistedIn`
/// - `if __name__ == "__main__":` entrypoint detection -> `EntryPoint`
pub fn apply_python_uast_semantics<'a>(
    arena: &UastArena,
    root: NodeId,
    ctx: &SemanticFileContext<'a>,
    out: &mut UastExtractOutput<'a>,
) {
    if out.is_test {
        return;
    }

    let file_id = ctx.file_id();
    let project_name = ctx.project_name.or(ctx.project_id).unwrap_or("default");
    let mut seen_nodes: FxHashSet<String> = out.parsed.nodes.iter().map(|n| n.id.clone()).collect();

    let router_prefixes = collect_router_prefixes(arena, root, ctx.source);
    let mut handled_decorators = FxHashSet::default();
    let route_ctx = PyRouteCtx {
        project_name,
        file_id: &file_id,
        router_prefixes: &router_prefixes,
    };
    apply_python_uast_route_decorators(
        arena,
        root,
        ctx,
        &route_ctx,
        out,
        &mut seen_nodes,
        &mut handled_decorators,
    );
    apply_python_route_decorators(
        ctx,
        project_name,
        &file_id,
        &router_prefixes,
        out,
        &mut seen_nodes,
        &handled_decorators,
    );
    apply_django_url_calls(ctx, project_name, &file_id, out, &mut seen_nodes);
    apply_python_orm_models(arena, root, ctx, out, &mut seen_nodes);
    apply_python_library_extras(arena, root, ctx, project_name, &file_id, out, &mut seen_nodes);
    apply_python_pygresql_subclasses(ctx, out, &mut seen_nodes);
    let has_main_ep =
        apply_python_main_guard(arena, root, ctx, project_name, &file_id, out, &mut seen_nodes);
    if !has_main_ep {
        apply_python_cgi_entrypoint(arena, root, ctx, project_name, &file_id, out, &mut seen_nodes);
    }
}

fn collect_router_prefixes(
    arena: &UastArena,
    root: NodeId,
    source: &str,
) -> FxHashMap<String, String> {
    let mut own_prefixes: FxHashMap<String, String> = FxHashMap::default();
    let mut mount_prefixes: FxHashMap<String, String> = FxHashMap::default();
    arena.walk_preorder_pruning(root, |id| {
        let Some(node) = arena.get(id) else {
            return false;
        };
        if let NodePayload::VariableDeclaration {
            name,
            initializer: Some(init_id),
            ..
        } = &node.payload
            && let Some(init) = arena.get(*init_id)
            && let NodePayload::CallExpression {
                method, arguments, ..
            } = &init.payload
        {
            let var_name = arena.slice_trimmed(*name, source);
            let m = arena.slice_trimmed(*method, source);
            let leaf = m.rsplit('.').next().unwrap_or(m);
            if matches!(leaf, "APIRouter" | "Blueprint" | "Router") {
                for &aid in arena.children_of(*arguments) {
                    if let Some(an) = arena.get(aid)
                        && let NodePayload::Argument {
                            name: kname,
                            expression: Some(expr_id),
                        } = &an.payload
                        && matches!(
                            arena.slice_trimmed(*kname, source),
                            "prefix" | "url_prefix" | "path"
                        )
                        && let Some(p) = extract_py_string_literal(arena, *expr_id, source)
                        && !p.is_empty()
                        && !var_name.is_empty()
                    {
                        own_prefixes.insert(var_name.to_owned(), p.to_owned());
                    }
                }
            }
        } else if let NodePayload::CallExpression {
            method, arguments, ..
        } = &node.payload
        {
            let m = arena.slice_trimmed(*method, source);
            let leaf = m.rsplit('.').next().unwrap_or(m);
            if matches!(leaf, "include_router" | "register_blueprint") {
                let args = arena.children_of(*arguments);
                let mut target_var: Option<String> = None;
                let mut mount_prefix: Option<String> = None;
                for (idx, &aid) in args.iter().enumerate() {
                    let Some(an) = arena.get(aid) else {
                        continue;
                    };
                    let (kw_name, expr_opt) = match &an.payload {
                        NodePayload::Argument {
                            name: kname,
                            expression,
                        } => (arena.slice_trimmed(*kname, source), *expression),
                        _ => ("", Some(aid)),
                    };
                    let Some(expr_id) = expr_opt else {
                        continue;
                    };
                    if (kw_name.is_empty() && idx == 0) || matches!(kw_name, "router" | "blueprint")
                    {
                        if let Some(en) = arena.get(expr_id) {
                            let raw = match &en.payload {
                                NodePayload::IdentifierExpression { name, .. } => {
                                    arena.slice_trimmed(*name, source)
                                }
                                _ => en.span.slice().as_trimmed(source),
                            };
                            let clean = raw.trim();
                            if !clean.is_empty() {
                                target_var = Some(clean.to_owned());
                            }
                        }
                    } else if matches!(kw_name, "prefix" | "url_prefix" | "path")
                        && let Some(p) = extract_py_string_literal(arena, expr_id, source)
                        && !p.is_empty()
                    {
                        mount_prefix = Some(p.to_owned());
                    }
                }
                if let (Some(var), Some(mp)) = (target_var, mount_prefix) {
                    mount_prefixes.insert(var, mp);
                }
            }
        }
        true
    });
    let mut prefixes = FxHashMap::default();
    for (var, own) in &own_prefixes {
        let combined = match mount_prefixes.get(var) {
            Some(mp) => normalize_http_route(mp, own),
            None => own.clone(),
        };
        prefixes.insert(var.clone(), combined);
    }
    for (var, mp) in mount_prefixes {
        prefixes.entry(var).or_insert(mp);
    }
    prefixes
}

struct PyRouteCtx<'a> {
    project_name: &'a str,
    file_id: &'a str,
    router_prefixes: &'a FxHashMap<String, String>,
}

fn apply_python_uast_route_decorators<'a>(
    arena: &UastArena,
    root: NodeId,
    ctx: &SemanticFileContext<'a>,
    route_ctx: &PyRouteCtx<'_>,
    out: &mut UastExtractOutput<'a>,
    seen_nodes: &mut FxHashSet<String>,
    handled_decorators: &mut FxHashSet<(String, u32)>,
) {
    let project_name = route_ctx.project_name;
    let file_id = route_ctx.file_id;
    let router_prefixes = route_ctx.router_prefixes;
    let src = ctx.source;

    // Map (fn_name, start_line) -> emitted Function node ID (preferring L3 methods/decorators).
    let mut fn_id_by_name_line: FxHashMap<(String, u32), String> = FxHashMap::default();
    for m in &out.semantics.methods {
        if !m.method_name.is_empty() && !m.method_id.is_empty() {
            fn_id_by_name_line.insert((m.method_name.to_owned(), m.line), m.method_id.clone());
        }
    }
    for n in &out.parsed.nodes {
        if n.kind == NodeKind::Function {
            let sl = n
                .prop("start_line")
                .and_then(|v| v.as_u64())
                .unwrap_or(0) as u32;
            fn_id_by_name_line
                .entry((n.name.clone(), sl))
                .or_insert_with(|| n.id.clone());
        }
    }

    arena.walk_preorder_pruning(root, |id| {
        let Some(node) = arena.get(id) else {
            return false;
        };
        let NodePayload::FunctionDeclaration {
            name,
            annotations,
            parameters,
            return_type,
            ..
        } = &node.payload
        else {
            return true;
        };
        if annotations.is_empty() {
            return true;
        }

        let fn_name = arena.slice_trimmed(*name, src);
        let (fn_line, _) = node.span.start_pos_1based();
        let fn_id = if fn_name.is_empty() {
            String::new()
        } else {
            fn_id_by_name_line
                .get(&(fn_name.to_owned(), fn_line))
                .cloned()
                .unwrap_or_else(|| ids::function_id(ctx.file_path, fn_name))
        };

        let mut param_deps: Option<Vec<(Option<String>, String, u32)>> = None;
        let mut security_scopes: Option<Vec<String>> = None;
        let (fn_request_type, fn_return_type) =
            extract_fastapi_payload_types(arena, *parameters, *return_type, src);

        for &ann_id in arena.children_of(*annotations) {
            let Some(ann_node) = arena.get(ann_id) else {
                continue;
            };
            let NodePayload::Annotation {
                name: dec_name,
                arguments,
            } = &ann_node.payload
            else {
                continue;
            };
            let full_dec = arena.slice_trimmed(*dec_name, src);
            let (recv, verb_raw) = match full_dec.rsplit_once('.') {
                Some((r, m)) => (r.trim(), m.trim()),
                None => ("", full_dec.trim()),
            };
            let Some(base_method) = map_python_route_verb(verb_raw) else {
                continue;
            };

            let mut raw_route: Option<String> = None;
            let mut response_model: Option<String> = None;
            let mut status_code: Option<String> = None;
            let mut summary: Option<String> = None;
            let mut description: Option<String> = None;
            let mut operation_id: Option<String> = None;
            let mut deprecated = false;
            let mut api_route_method: Option<String> = None;

            for (arg_idx, &arg_id) in arena.children_of(*arguments).iter().enumerate() {
                let Some(arg_node) = arena.get(arg_id) else {
                    continue;
                };
                let (kw_name, expr_opt) = match &arg_node.payload {
                    NodePayload::Argument {
                        name: kname,
                        expression,
                    } => (arena.slice_trimmed(*kname, src), *expression),
                    _ => ("", Some(arg_id)),
                };
                let Some(expr_id) = expr_opt else {
                    continue;
                };
                let expr_raw = arena
                    .get(expr_id)
                    .map(|n| n.span.slice().as_trimmed(src))
                    .unwrap_or("");
                let expr_str = extract_py_string_literal(arena, expr_id, src);

                if kw_name.is_empty() {
                    if arg_idx == 0
                        && raw_route.is_none()
                        && let Some(s) = expr_str
                    {
                        raw_route = Some(s.to_owned());
                    }
                } else {
                    match kw_name {
                        "path" if raw_route.is_none() => {
                            if let Some(s) = expr_str {
                                raw_route = Some(s.to_owned());
                            }
                        }
                        "response_model" => {
                            let clean = clean_python_type_name(expr_raw);
                            if !clean.is_empty() && clean != "None" {
                                response_model = Some(clean);
                            }
                        }
                        "status_code" => {
                            let code = clean_http_status_code(expr_raw);
                            if !code.is_empty() {
                                status_code = Some(code);
                            }
                        }
                        "summary" => {
                            if let Some(s) = expr_str
                                && !s.is_empty()
                            {
                                summary = Some(s.to_owned());
                            }
                        }
                        "description" => {
                            if let Some(s) = expr_str
                                && !s.is_empty()
                            {
                                description = Some(s.to_owned());
                            }
                        }
                        "operation_id" => {
                            if let Some(s) = expr_str
                                && !s.is_empty()
                            {
                                operation_id = Some(s.to_owned());
                            }
                        }
                        "deprecated" => {
                            if expr_raw.eq_ignore_ascii_case("True") {
                                deprecated = true;
                            }
                        }
                        "methods" if matches!(verb_raw.to_ascii_lowercase().as_str(), "api_route" | "route") => {
                            if let Some(m) = extract_py_methods_list(arena, expr_id, src) {
                                api_route_method = Some(m);
                            }
                        }
                        _ => {}
                    }
                }
            }

            let raw_route_str = raw_route.as_deref().unwrap_or("");
            if recv.is_empty() && !raw_route_str.starts_with('/') {
                continue;
            }
            if raw_route_str.is_empty() && recv.is_empty() {
                continue;
            }

            let raw_methods = api_route_method.as_deref().unwrap_or(base_method);
            let prefix = router_prefixes
                .get(recv)
                .map(String::as_str)
                .unwrap_or("");
            let route = normalize_http_route(prefix, raw_route_str);
            let (dec_line, _) = ann_node.span.start_pos_1based();
            handled_decorators.insert((fn_name.to_owned(), dec_line));
            if !fn_id.is_empty() {
                handled_decorators.insert((fn_id.clone(), dec_line));
            }

            if param_deps.is_none() {
                let (deps, scopes) = collect_fastapi_param_dependencies(arena, *parameters, src);
                param_deps = Some(deps);
                security_scopes = Some(scopes);
            }

            for method in raw_methods.split(',').map(str::trim).filter(|m| !m.is_empty()) {
                let ep_id = ids::endpoint_id(project_name, method, &route);
                if seen_nodes.insert(ep_id.clone()) {
                    let mut ep_node =
                        ExtractedNode::new(&ep_id, NodeKind::Endpoint, format!("{method}:{route}"))
                            .with_path(ctx.file_path)
                            .with_file_path(ctx.file_path)
                            .with_language("python")
                            .with_line_range(dec_line, dec_line)
                            .with_prop("http_method", json!(method))
                            .with_prop("route", json!(route))
                            .with_prop("handler", json!(fn_name))
                            .with_prop("protocol", json!(if method == "WS" { "WS" } else { "REST" }));
                    let eff_resp = response_model.as_deref().or(fn_return_type.as_deref());
                    if let Some(ref req_ty) = fn_request_type {
                        ep_node = ep_node.with_prop("request_type", json!(req_ty));
                    }
                    if let Some(rm) = eff_resp {
                        ep_node = ep_node
                            .with_prop("response_model", json!(rm))
                            .with_prop("response_type", json!(rm));
                    }
                    if let Some(ref sc) = status_code {
                        ep_node = ep_node.with_prop("status_code", json!(sc));
                    }
                    if let Some(ref sum) = summary {
                        ep_node = ep_node.with_prop("summary", json!(sum));
                    }
                    if let Some(ref desc) = description {
                        ep_node = ep_node.with_prop("description", json!(desc));
                    }
                    if let Some(ref op_id) = operation_id {
                        ep_node = ep_node.with_prop("operation_id", json!(op_id));
                    }
                    if deprecated {
                        ep_node = ep_node.with_prop("deprecated", json!(true));
                    }
                    if let Some(ref scopes) = security_scopes
                        && !scopes.is_empty()
                    {
                        ep_node = ep_node.with_prop("required_roles", json!(scopes.join(",")));
                    }
                    out.parsed.add_node(ep_node);
                }
                out.parsed
                    .add_edge(ExtractedEdge::new(file_id, &ep_id, RelationshipKind::Exposes));
                if !fn_id.is_empty() {
                    out.parsed.add_edge(ExtractedEdge::new(
                        &ep_id,
                        &fn_id,
                        RelationshipKind::Triggers,
                    ));
                }
                if let Some(ref deps) = param_deps {
                    let mut seen_deps: FxHashSet<&str> = FxHashSet::default();
                    for (qual, dep_name, line) in deps {
                        if seen_deps.insert(dep_name.as_str()) {
                            let mut uref = UnresolvedRef::new(
                                &ep_id,
                                dep_name.as_str(),
                                RelationshipKind::Calls,
                            )
                            .with_line(*line);
                            if let Some(q) = qual {
                                uref = uref.with_qualifier(q.as_str());
                            }
                            out.parsed.add_unresolved(uref);
                        }
                    }
                }
            }
        }
        true
    });
}

fn map_python_route_verb(verb_raw: &str) -> Option<&'static str> {
    match verb_raw.to_ascii_lowercase().as_str() {
        "get" => Some("GET"),
        "post" => Some("POST"),
        "put" => Some("PUT"),
        "delete" => Some("DELETE"),
        "patch" => Some("PATCH"),
        "head" => Some("HEAD"),
        "options" => Some("OPTIONS"),
        "route" | "api_route" | "add_route" => Some("GET"),
        "websocket" => Some("WS"),
        _ => None,
    }
}

fn extract_py_string_literal<'a>(arena: &'a UastArena, id: NodeId, src: &'a str) -> Option<&'a str> {
    let node = arena.get(id)?;
    if let NodePayload::LiteralExpression { value, .. } = &node.payload {
        let raw = arena.slice_trimmed(*value, src);
        let stripped = raw
            .strip_prefix('f')
            .or_else(|| raw.strip_prefix('r'))
            .or_else(|| raw.strip_prefix('b'))
            .or_else(|| raw.strip_prefix('F'))
            .or_else(|| raw.strip_prefix('R'))
            .unwrap_or(raw);
        return Some(unquote_py(stripped));
    }
    None
}

fn extract_py_methods_list(arena: &UastArena, expr_id: NodeId, src: &str) -> Option<String> {
    let node = arena.get(expr_id)?;
    let NodePayload::CollectionExpression { elements, .. } = &node.payload else {
        return None;
    };
    let mut methods = Vec::new();
    for &el_id in arena.children_of(*elements) {
        if let Some(s) = extract_py_string_literal(arena, el_id, src) {
            let up = s.trim().to_ascii_uppercase();
            if !up.is_empty() {
                methods.push(up);
            }
        }
    }
    if methods.is_empty() {
        None
    } else {
        Some(methods.join(","))
    }
}

fn clean_python_type_name(raw: &str) -> String {
    let mut t = raw.trim().trim_start_matches("->").trim();
    loop {
        if let Some(rest) = t.strip_prefix("typing.") {
            t = rest.trim();
            continue;
        }
        if let Some(bracket_idx) = t.find('[')
            && t.ends_with(']')
        {
            let outer = t[..bracket_idx].trim();
            if matches!(
                outer,
                "List"
                    | "list"
                    | "Optional"
                    | "Set"
                    | "set"
                    | "Sequence"
                    | "Iterable"
                    | "Union"
                    | "Awaitable"
                    | "Coroutine"
            ) {
                let inner = t[bracket_idx + 1..t.len() - 1].trim();
                if outer == "Union"
                    && inner.contains(',')
                    && let Some(first_non_none) = inner
                        .split(',')
                        .map(str::trim)
                        .find(|p| !p.is_empty() && *p != "None" && *p != "NoneType")
                {
                    t = first_non_none;
                    continue;
                }
                t = inner;
                continue;
            }
        }
        break;
    }
    if t.contains('|')
        && let Some(first_non_none) = t
            .split('|')
            .map(str::trim)
            .find(|p| !p.is_empty() && *p != "None" && *p != "NoneType")
    {
        t = first_non_none;
    }
    t.to_owned()
}

fn clean_http_status_code(raw: &str) -> String {
    let trimmed = unquote_py(raw.trim());
    // Extract 3-digit HTTP status code (e.g. `201` or `status.HTTP_201_CREATED`).
    let bytes = trimmed.as_bytes();
    for i in 0..bytes.len() {
        if i + 3 <= bytes.len()
            && (b'1'..=b'5').contains(&bytes[i])
            && bytes[i + 1].is_ascii_digit()
            && bytes[i + 2].is_ascii_digit()
        {
            let left_ok = i == 0 || !bytes[i - 1].is_ascii_digit();
            let right_ok = i + 3 == bytes.len() || !bytes[i + 3].is_ascii_digit();
            if left_ok && right_ok {
                return trimmed[i..i + 3].to_owned();
            }
        }
    }
    trimmed.to_owned()
}

type FastApiParamDep = (Option<String>, String, u32);

fn collect_fastapi_param_dependencies(
    arena: &UastArena,
    parameters: ce_uast::NodeRange,
    src: &str,
) -> (Vec<FastApiParamDep>, Vec<String>) {
    let mut deps: Vec<FastApiParamDep> = Vec::new();
    let mut scopes: Vec<String> = Vec::new();

    for &pid in arena.children_of(parameters) {
        let Some(pnode) = arena.get(pid) else {
            continue;
        };
        let NodePayload::ParameterDeclaration {
            type_ref,
            default_value,
            ..
        } = &pnode.payload
        else {
            continue;
        };
        let (pline, _) = pnode.span.start_pos_1based();

        // 1. Walk `default_value` UAST subtree for `Depends(fn)` / `Security(fn, scopes=[...])`.
        if let Some(def_id) = *default_value {
            arena.walk_preorder_pruning(def_id, |cid| {
                let Some(cn) = arena.get(cid) else {
                    return false;
                };
                if let NodePayload::CallExpression {
                    method, arguments, ..
                } = &cn.payload
                {
                    let m = arena.slice_trimmed(*method, src);
                    let leaf = m.rsplit('.').next().unwrap_or(m);
                    if matches!(leaf, "Depends" | "Security") {
                        let (cline, _) = cn.span.start_pos_1based();
                        for (idx, &aid) in arena.children_of(*arguments).iter().enumerate() {
                            let Some(an) = arena.get(aid) else {
                                continue;
                            };
                            let (kname, expr_opt) = match &an.payload {
                                NodePayload::Argument { name, expression } => {
                                    (arena.slice_trimmed(*name, src), *expression)
                                }
                                _ => ("", Some(aid)),
                            };
                            let Some(eid) = expr_opt else {
                                continue;
                            };
                            if (kname.is_empty() && idx == 0) || kname == "dependency" {
                                if let Some((qual, target)) =
                                    extract_callable_ref_from_expr(arena, eid, src)
                                {
                                    deps.push((qual, target, cline.max(pline)));
                                }
                            } else if leaf == "Security"
                                && kname == "scopes"
                                && let Some(en) = arena.get(eid)
                                && let NodePayload::CollectionExpression { elements, .. } =
                                    &en.payload
                            {
                                for &sc_id in arena.children_of(*elements) {
                                    if let Some(s) = extract_py_string_literal(arena, sc_id, src)
                                        && !s.is_empty()
                                    {
                                        scopes.push(s.to_owned());
                                    }
                                }
                            }
                        }
                    }
                }
                true
            });
        }

        // 2. Also handle `Annotated[T, Depends(get_db)]` inside `type_ref` text.
        if let Some(tid) = *type_ref
            && let Some(tn) = arena.get(tid)
        {
            let type_txt = tn.span.slice().as_trimmed(src);
            for marker in ["Depends(", "Security("] {
                let mut rest = type_txt;
                while let Some(pos) = rest.find(marker) {
                    let after = &rest[pos + marker.len()..];
                    if let Some(close) = after.find([',', ')']) {
                        let raw_arg = after[..close].trim();
                        let raw_arg = raw_arg.strip_prefix("dependency=").unwrap_or(raw_arg).trim();
                        if let Some((qual, target)) = split_callable_name(raw_arg) {
                            deps.push((qual, target, pline));
                        }
                    }
                    rest = after;
                }
            }
        }
    }

    (deps, scopes)
}

fn extract_fastapi_payload_types(
    arena: &UastArena,
    params: ce_uast::NodeRange,
    return_type: Option<NodeId>,
    src: &str,
) -> (Option<String>, Option<String>) {
    let mut body_explicit: Option<String> = None;
    let mut model_fallback: Option<String> = None;
    for &pid in arena.children_of(params) {
        let Some(pnode) = arena.get(pid) else {
            continue;
        };
        let NodePayload::ParameterDeclaration {
            type_ref,
            default_value,
            ..
        } = &pnode.payload
        else {
            continue;
        };
        let def_txt = default_value
            .and_then(|d| arena.get(d))
            .map(|dn| dn.span.slice().as_trimmed(src))
            .unwrap_or("");
        if def_txt.contains("Depends(")
            || def_txt.contains("Security(")
            || def_txt.contains("Query(")
            || def_txt.contains("Path(")
            || def_txt.contains("Header(")
            || def_txt.contains("Cookie(")
        {
            continue;
        }
        let Some(tr_id) = *type_ref else {
            continue;
        };
        let Some(tn) = arena.get(tr_id) else {
            continue;
        };
        let tr_raw = tn.span.slice().as_trimmed(src);
        if tr_raw.contains("Depends(") || tr_raw.contains("Security(") {
            continue;
        }
        let clean = clean_python_type_name(tr_raw);
        if clean.is_empty() || clean == "None" || clean == "Any" {
            continue;
        }
        if def_txt.contains("Body(") || tr_raw.contains("Body(") {
            if body_explicit.is_none() {
                body_explicit = Some(clean);
            }
            continue;
        }
        if model_fallback.is_none()
            && !matches!(
                clean.as_str(),
                "str"
                    | "int"
                    | "float"
                    | "bool"
                    | "bytes"
                    | "dict"
                    | "list"
                    | "set"
                    | "tuple"
                    | "Request"
                    | "Response"
                    | "BackgroundTasks"
                    | "WebSocket"
                    | "Session"
                    | "AsyncSession"
                    | "UploadFile"
            )
        {
            model_fallback = Some(clean);
        }
    }
    let req_type = body_explicit.or(model_fallback);
    let ret_type = return_type.and_then(|rt| {
        let tn = arena.get(rt)?;
        let raw = tn.span.slice().as_trimmed(src);
        let clean = clean_python_type_name(raw);
        if clean.is_empty()
            || matches!(
                clean.as_str(),
                "None" | "Any" | "dict" | "str" | "int" | "float" | "bool" | "bytes"
            )
        {
            None
        } else {
            Some(clean)
        }
    });
    (req_type, ret_type)
}

fn extract_callable_ref_from_expr(
    arena: &UastArena,
    expr_id: NodeId,
    src: &str,
) -> Option<(Option<String>, String)> {
    let en = arena.get(expr_id)?;
    let raw = match &en.payload {
        NodePayload::IdentifierExpression { name, .. } => arena.slice_trimmed(*name, src),
        NodePayload::MemberAccessExpression { .. } => en.span.slice().as_trimmed(src),
        _ => en.span.slice().as_trimmed(src),
    };
    split_callable_name(raw)
}

fn split_callable_name(raw: &str) -> Option<(Option<String>, String)> {
    let clean = raw.trim();
    if clean.is_empty()
        || clean.starts_with(['"', '\'', '(', '[', '{'])
        || clean.contains([' ', '\n', '\t'])
    {
        return None;
    }
    if let Some((qual, leaf)) = clean.rsplit_once('.') {
        if !leaf.is_empty() && leaf.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
            return Some((Some(qual.to_owned()), leaf.to_owned()));
        }
        return None;
    }
    if clean.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
        Some((None, clean.to_owned()))
    } else {
        None
    }
}

fn apply_python_route_decorators<'a>(
    ctx: &SemanticFileContext<'a>,
    project_name: &str,
    file_id: &str,
    router_prefixes: &FxHashMap<String, String>,
    out: &mut UastExtractOutput<'a>,
    seen_nodes: &mut FxHashSet<String>,
    handled_decorators: &FxHashSet<(String, u32)>,
) {
    for dec in &out.semantics.decorators {
        if dec.is_type_level {
            continue;
        }
        if handled_decorators.contains(&(dec.target_id.clone(), dec.line))
            || handled_decorators.contains(&(dec.target_name.clone(), dec.line))
        {
            continue;
        }
        let (recv, verb_raw) = match dec.name.rsplit_once('.') {
            Some((r, m)) => (r.trim(), m.trim()),
            None => ("", dec.name.trim()),
        };
        let http_method = match verb_raw.to_ascii_lowercase().as_str() {
            "get" => Some("GET"),
            "post" => Some("POST"),
            "put" => Some("PUT"),
            "delete" => Some("DELETE"),
            "patch" => Some("PATCH"),
            "head" => Some("HEAD"),
            "options" => Some("OPTIONS"),
            "route" | "api_route" | "add_route" => Some("GET"),
            "websocket" => Some("WS"),
            _ => None,
        };
        let Some(method) = http_method else {
            continue;
        };
        // Avoid false positives on bare `@get` without receiver unless route starts with `/`
        let raw_route = dec
            .args
            .first()
            .and_then(|a| a.string_value.as_deref())
            .unwrap_or("");
        if recv.is_empty() && !raw_route.starts_with('/') {
            continue;
        }
        if raw_route.is_empty() && recv.is_empty() {
            continue;
        }
        let prefix = router_prefixes
            .get(recv)
            .map(String::as_str)
            .unwrap_or("");
        let route = normalize_http_route(prefix, raw_route);
        let ep_id = ids::endpoint_id(project_name, method, &route);
        if seen_nodes.insert(ep_id.clone()) {
            out.parsed.add_node(
                ExtractedNode::new(&ep_id, NodeKind::Endpoint, format!("{method}:{route}"))
                    .with_path(ctx.file_path)
                    .with_file_path(ctx.file_path)
                    .with_language("python")
                    .with_line_range(dec.line, dec.line)
                    .with_prop("http_method", json!(method))
                    .with_prop("route", json!(route))
                    .with_prop("handler", json!(dec.target_name)),
            );
        }
        out.parsed
            .add_edge(ExtractedEdge::new(file_id, &ep_id, RelationshipKind::Exposes));
        if !dec.target_id.is_empty() {
            out.parsed.add_edge(ExtractedEdge::new(
                &ep_id,
                &dec.target_id,
                RelationshipKind::Triggers,
            ));
        }
    }
}

fn apply_django_url_calls<'a>(
    ctx: &SemanticFileContext<'a>,
    project_name: &str,
    file_id: &str,
    out: &mut UastExtractOutput<'a>,
    seen_nodes: &mut FxHashSet<String>,
) {
    let has_django = out
        .imports
        .iter()
        .any(|i| i.to_ascii_lowercase().starts_with("django"));
    if !has_django {
        return;
    }

    for call in &out.semantics.calls {
        if !matches!(call.method, "path" | "re_path" | "url") {
            continue;
        }
        let Some(raw_route) = call.args.first().and_then(|a| a.string_value.as_deref()) else {
            continue;
        };
        let cleaned = raw_route.trim_start_matches('^').trim_end_matches('$');
        let route = normalize_http_route("", cleaned);
        let ep_id = ids::endpoint_id(project_name, "GET", &route);
        if seen_nodes.insert(ep_id.clone()) {
            out.parsed.add_node(
                ExtractedNode::new(&ep_id, NodeKind::Endpoint, format!("GET:{route}"))
                    .with_path(ctx.file_path)
                    .with_file_path(ctx.file_path)
                    .with_language("python")
                    .with_line_range(call.line, call.line)
                    .with_prop("http_method", json!("GET"))
                    .with_prop("route", json!(route))
                    .with_prop("framework", json!("django")),
            );
        }
        out.parsed
            .add_edge(ExtractedEdge::new(file_id, &ep_id, RelationshipKind::Exposes));
        if let Some(handler_arg) = call.args.get(1)
            && let Some((qual, fn_name)) = split_callable_name(handler_arg.raw.trim_end_matches("()"))
        {
            let local_match = out
                .semantics
                .methods
                .iter()
                .find(|m| {
                    m.method_name == fn_name
                        && qual
                            .as_deref()
                            .is_none_or(|q| m.owner_type_name.is_empty() || m.owner_type_name == q)
                });
            if let Some(m) = local_match {
                out.parsed.add_edge(ExtractedEdge::new(
                    &ep_id,
                    &m.method_id,
                    RelationshipKind::Triggers,
                ));
                if qual.is_some() && !m.owner_id.is_empty() {
                    out.parsed.add_edge(ExtractedEdge::new(
                        &ep_id,
                        &m.owner_id,
                        RelationshipKind::Triggers,
                    ));
                }
            } else {
                let mut uref = UnresolvedRef::new(&ep_id, fn_name, RelationshipKind::Triggers)
                    .with_line(call.line);
                if let Some(q) = qual {
                    uref = uref.with_qualifier(q);
                }
                out.parsed.add_unresolved(uref);
            }
        }
    }
}

fn apply_python_orm_models<'a>(
    arena: &UastArena,
    root: NodeId,
    ctx: &SemanticFileContext<'a>,
    out: &mut UastExtractOutput<'a>,
    seen_nodes: &mut FxHashSet<String>,
) {
    let src = ctx.source;
    let has_tortoise_import = out
        .imports
        .iter()
        .any(|imp| imp.to_ascii_lowercase().starts_with("tortoise"));
    let has_orm_import = has_tortoise_import
        || out
            .imports
            .iter()
            .chain(ctx.project_packages.iter())
            .any(|imp| {
                let low = imp.to_ascii_lowercase();
                low.starts_with("django")
                    || low.starts_with("sqlalchemy")
                    || low.starts_with("flask_sqlalchemy")
                    || low.starts_with("flask-sqlalchemy")
                    || low.starts_with("sqlmodel")
                    || low.starts_with("peewee")
                    || low.starts_with("mongoengine")
                    || low.starts_with("beanie")
            });

    arena.walk_preorder_pruning(root, |id| {
        let Some(node) = arena.get(id) else {
            return false;
        };
        if let NodePayload::TypeDeclaration {
            name,
            annotations,
            base_types,
            members,
            ..
        } = &node.payload
        {
            let class_name = arena.slice_trimmed(*name, src);
            if class_name.is_empty() || class_name == "Meta" {
                return true;
            }
            let (sl, el) = node.span.line_range_1based();

            // Check explicit `__tablename__ = "..."` or nested `class Meta: db_table = "..."`
            let mut explicit_table: Option<&str> = None;
            for &mid in arena.children_of(*members) {
                let Some(mn) = arena.get(mid) else {
                    continue;
                };
                match &mn.payload {
                    NodePayload::MemberDeclaration {
                        name: fname,
                        initializer: Some(init_id),
                        ..
                    } if arena.slice_trimmed(*fname, src) == "__tablename__" => {
                        if let Some(in_node) = arena.get(*init_id)
                            && let NodePayload::LiteralExpression { value, .. } = &in_node.payload
                        {
                            let t = unquote_py(arena.slice_trimmed(*value, src));
                            if !t.is_empty() {
                                explicit_table = Some(t);
                            }
                        }
                    }
                    NodePayload::TypeDeclaration {
                        name: inner_name,
                        members: meta_members,
                        ..
                    } if arena.slice_trimmed(*inner_name, src) == "Meta" => {
                        for &mmid in arena.children_of(*meta_members) {
                            if let Some(mmn) = arena.get(mmid)
                                && let NodePayload::MemberDeclaration {
                                    name: mfname,
                                    initializer: Some(minit),
                                    ..
                                } = &mmn.payload
                                && matches!(arena.slice_trimmed(*mfname, src), "db_table" | "table")
                                && let Some(in_node) = arena.get(*minit)
                                && let NodePayload::LiteralExpression { value, .. } =
                                    &in_node.payload
                            {
                                let t = unquote_py(arena.slice_trimmed(*value, src));
                                if !t.is_empty() {
                                    explicit_table = Some(t);
                                }
                            }
                        }
                    }
                    _ => {}
                }
            }

            let has_table_true = arena.children_of(*annotations).iter().any(|&aid| {
                arena.get(aid).is_some_and(|an| {
                    if let NodePayload::Annotation {
                        name: aname,
                        arguments,
                    } = &an.payload
                        && arena.slice_trimmed(*aname, src) == "table"
                    {
                        arena.children_of(*arguments).iter().any(|&arg_id| {
                            arena.get(arg_id).is_some_and(|arg_n| {
                                arg_n.span.slice().as_trimmed(src).contains("True")
                            })
                        })
                    } else {
                        false
                    }
                })
            });

            let mut is_orm_base = false;
            let mut is_tortoise_model = false;
            for &bid in arena.children_of(*base_types) {
                if let Some(bn) = arena.get(bid)
                    && let NodePayload::BaseTypeClause { type_ref, .. } = &bn.payload
                    && let Some(trn) = arena.get(*type_ref)
                    && let NodePayload::TypeReference { name: bname, .. } = &trn.payload
                {
                    let b = arena.slice_trimmed(*bname, src);
                    let leaf = b.rsplit('.').next().unwrap_or(b);
                    if b == "tortoise.models.Model" || (leaf == "Model" && has_tortoise_import) {
                        is_orm_base = true;
                        is_tortoise_model = true;
                        break;
                    }
                    if matches!(
                        b,
                        "models.Model"
                            | "db.Model"
                            | "peewee.Model"
                            | "DeclarativeBase"
                            | "AbstractUser"
                            | "AbstractBaseUser"
                    ) || (leaf == "SQLModel" && has_table_true)
                        || (matches!(leaf, "Model" | "Base" | "Document" | "DynamicDocument")
                            && has_orm_import)
                    {
                        is_orm_base = true;
                        break;
                    }
                }
            }

            let table_name = explicit_table.map(str::to_owned).or_else(|| {
                is_orm_base.then(|| {
                    let mut tbl = to_snake_case(class_name);
                    if is_tortoise_model && !tbl.ends_with('s') {
                        tbl.push('s');
                    }
                    tbl
                })
            });

            if let Some(tbl) = table_name {
                let tid = ids::table_id(&tbl);
                if seen_nodes.insert(tid.clone()) {
                    out.parsed.add_node(
                        ExtractedNode::new(&tid, NodeKind::Table, &tbl)
                            .with_path(ctx.file_path)
                            .with_file_path(ctx.file_path)
                            .with_language("python")
                            .with_line_range(sl, el)
                            .with_prop("model_class", class_name),
                    );
                }
                let type_id = ids::type_id(ctx.file_path, class_name);
                out.parsed.add_edge(ExtractedEdge::new(
                    &type_id,
                    &tid,
                    RelationshipKind::PersistedIn,
                ));
            }
        }
        true
    });
}

fn apply_python_library_extras<'a>(
    arena: &UastArena,
    root: NodeId,
    ctx: &SemanticFileContext<'a>,
    project_name: &str,
    file_id: &str,
    out: &mut UastExtractOutput<'a>,
    seen_nodes: &mut FxHashSet<String>,
) {
    let has_sqlalchemy = out.imports.iter().any(|imp| {
        let low = imp.to_ascii_lowercase();
        low.starts_with("sqlalchemy")
            || low.starts_with("flask_sqlalchemy")
            || low.starts_with("sqlmodel")
    });
    let has_redis = out
        .imports
        .iter()
        .chain(ctx.project_packages.iter())
        .any(|imp| {
            let low = imp.to_ascii_lowercase();
            low.starts_with("redis") || low.starts_with("aioredis") || low.starts_with("coredis")
        });
    let has_boto3 = out
        .imports
        .iter()
        .chain(ctx.project_packages.iter())
        .any(|imp| {
            let low = imp.to_ascii_lowercase();
            low.starts_with("boto3")
                || low.starts_with("aioboto3")
                || low.starts_with("botocore")
        });
    let has_graphql = out
        .imports
        .iter()
        .chain(ctx.project_packages.iter())
        .any(|imp| {
            let low = imp.to_ascii_lowercase();
            low.starts_with("strawberry") || low.starts_with("graphene")
        });

    let has_openai = out
        .imports
        .iter()
        .chain(ctx.project_packages.iter())
        .any(|imp| {
            let low = imp.to_ascii_lowercase();
            low == "openai" || low.starts_with("openai.")
        });

    let mut new_nodes = Vec::new();
    let mut new_edges = Vec::new();

    // Django-storages cloud storage backends (`storages.backends.s3boto3`, `gcloud`, `azure_storage`).
    if !ctx.is_test_project {
        for imp in &out.imports {
            let low = imp.to_ascii_lowercase();
            let backend = if low.starts_with("storages.backends.s3") {
                Some(("ws:cloud:aws:s3", "aws:s3", "aws", "AWS-S3"))
            } else if low.starts_with("storages.backends.gcloud") {
                Some(("ws:cloud:gcp:gcs", "gcp:gcs", "gcp", "GCP-GCS"))
            } else if low.starts_with("storages.backends.azure_storage") {
                Some(("ws:cloud:azure:blob", "azure:blob", "azure", "Azure-Blob"))
            } else {
                None
            };
            if let Some((cr_id, name, provider, rtype)) = backend {
                if seen_nodes.insert(cr_id.to_owned()) {
                    new_nodes.push(
                        ExtractedNode::new(cr_id, NodeKind::CloudResource, name)
                            .with_path(ctx.file_path)
                            .with_file_path(ctx.file_path)
                            .with_prop("provider", provider)
                            .with_prop("resource_type", rtype),
                    );
                }
                new_edges.push(ExtractedEdge::new(
                    file_id,
                    cr_id,
                    RelationshipKind::DependsOn,
                ));
            }
        }
    }
    let mut ext_calls: Vec<(String, &'static str, u32)> = Vec::new();

    for call in &out.semantics.calls {
        let leaf_method = call.method.rsplit('.').next().unwrap_or(call.method);

        // SQLAlchemy `Table("audit_events", metadata, ...)` (requires non-string metadata arg)
        let arg1_is_non_literal = call.args.get(1).is_some_and(|a| {
            let raw_t = a.raw.trim();
            let raw_quoted = (raw_t.starts_with('"') && raw_t.ends_with('"'))
                || (raw_t.starts_with('\'') && raw_t.ends_with('\''));
            !raw_quoted
                && a.string_value
                    .as_deref()
                    .is_none_or(|s| s.starts_with('{') && s.ends_with('}'))
        });
        if has_sqlalchemy
            && leaf_method == "Table"
            && call.args.len() >= 2
            && arg1_is_non_literal
            && let Some(tbl) = call
                .args
                .first()
                .and_then(|a| a.string_value.as_deref())
                .filter(|s| !s.is_empty() && s.len() <= 80 && !s.starts_with('{'))
        {
            let tid = ids::table_id(tbl);
            if seen_nodes.insert(tid.clone()) {
                new_nodes.push(
                    ExtractedNode::new(&tid, NodeKind::Table, tbl)
                        .with_path(ctx.file_path)
                        .with_file_path(ctx.file_path)
                        .with_language("python")
                        .with_line_range(call.line, call.line)
                        .with_prop("engine", "SQLAlchemy"),
                );
            }
            new_edges.push(ExtractedEdge::new(
                &call.enclosing_id,
                &tid,
                RelationshipKind::Defines,
            ));
        }

        // Redis Streams (`xadd`, `xread`, `xreadgroup`)
        if has_redis || call.receiver.to_ascii_lowercase().contains("redis") {
            if leaf_method == "xadd" {
                let stream_opt = call
                    .args
                    .first()
                    .and_then(|a| a.string_value.as_deref())
                    .filter(|s| !s.is_empty());
                if let Some(stream) = stream_opt {
                    let tid = ids::topic_id("redis-stream", stream);
                    if seen_nodes.insert(tid.clone()) {
                        new_nodes.push(
                            ExtractedNode::new(&tid, NodeKind::Topic, stream)
                                .with_path(ctx.file_path)
                                .with_file_path(ctx.file_path)
                                .with_prop("broker", "redis-stream"),
                        );
                    }
                    new_edges.push(ExtractedEdge::new(
                        &call.enclosing_id,
                        &tid,
                        RelationshipKind::PublishesTo,
                    ));
                }
            } else if matches!(leaf_method, "xread" | "xreadgroup") {
                for arg in &call.args {
                    for stream in extract_py_dict_string_keys(arg.raw) {
                        let tid = ids::topic_id("redis-stream", &stream);
                        if seen_nodes.insert(tid.clone()) {
                            new_nodes.push(
                                ExtractedNode::new(&tid, NodeKind::Topic, stream.as_str())
                                    .with_path(ctx.file_path)
                                    .with_file_path(ctx.file_path)
                                    .with_prop("broker", "redis-stream"),
                            );
                        }
                        new_edges.push(ExtractedEdge::new(
                            &call.enclosing_id,
                            &tid,
                            RelationshipKind::SubscribesTo,
                        ));
                    }
                }
            }
        }

        // AWS S3 via `boto3.client("s3")` / `boto3.resource("s3")`
        if has_boto3
            && matches!(leaf_method, "client" | "resource")
            && call
                .args
                .iter()
                .any(|a| a.string_value.as_deref() == Some("s3"))
        {
            let cr_id = "ws:cloud:aws:s3".to_owned();
            if seen_nodes.insert(cr_id.clone()) {
                new_nodes.push(
                    ExtractedNode::new(&cr_id, NodeKind::CloudResource, "aws:s3")
                        .with_path(ctx.file_path)
                        .with_file_path(ctx.file_path)
                        .with_prop("provider", "aws")
                        .with_prop("resource_type", "AWS-S3"),
                );
            }
            new_edges.push(ExtractedEdge::new(
                &call.enclosing_id,
                &cr_id,
                RelationshipKind::DependsOn,
            ));
        }

        // AWS SQS via `boto3` (`sqs_client.send_message(QueueUrl=...)`)
        if has_boto3
            && matches!(leaf_method, "send_message" | "send_message_batch")
            && (call.receiver.to_ascii_lowercase().contains("sqs")
                || call
                    .args
                    .iter()
                    .any(|a| a.raw.trim_start().starts_with("QueueUrl")))
        {
            let queue_name = call
                .args
                .iter()
                .find_map(|a| {
                    let trimmed = a.raw.trim();
                    if let Some(rest) = trimmed.strip_prefix("QueueUrl")
                        && let Some(val) = rest.trim_start().strip_prefix('=')
                    {
                        let v = unquote_py(val.trim()).trim();
                        if !v.is_empty() {
                            return Some(v.rsplit('/').next().unwrap_or(v).to_owned());
                        }
                    }
                    None
                })
                .unwrap_or_else(|| "aws:sqs".to_owned());
            let tid = ids::topic_id("aws-sqs", &queue_name);
            if seen_nodes.insert(tid.clone()) {
                new_nodes.push(
                    ExtractedNode::new(&tid, NodeKind::Topic, &queue_name)
                        .with_path(ctx.file_path)
                        .with_file_path(ctx.file_path)
                        .with_prop("broker", "aws-sqs"),
                );
            }
            new_edges.push(ExtractedEdge::new(
                &call.enclosing_id,
                &tid,
                RelationshipKind::PublishesTo,
            ));
        }

        // OpenAI SDK (`client.chat.completions.create(...)`)
        if has_openai
            && matches!(leaf_method, "create" | "stream" | "parse")
            && matches!(
                call.receiver.rsplit('.').next().unwrap_or(call.receiver).to_ascii_lowercase().as_str(),
                "completions" | "responses" | "embeddings" | "openai" | "client"
            )
        {
            ext_calls.push((call.enclosing_id.clone(), "POST", call.line));
        }
    }

    for (enc, verb, line) in ext_calls {
        crate::emit_external_service_call(
            &mut out.parsed,
            ctx.file_path,
            &enc,
            "llm:openai",
            verb,
            "",
            line,
        );
    }

    // Strawberry / Graphene GraphQL `@strawberry.field` / `@strawberry.mutation` / `@strawberry.subscription`
    if has_graphql {
        let src = ctx.source;
        let mut fn_id_by_name_line: FxHashMap<(String, u32), String> = FxHashMap::default();
        for m in &out.semantics.methods {
            if !m.method_name.is_empty() && !m.method_id.is_empty() {
                fn_id_by_name_line.insert((m.method_name.to_owned(), m.line), m.method_id.clone());
            }
        }
        for n in &out.parsed.nodes {
            if n.kind == NodeKind::Function {
                let sl = n
                    .prop("start_line")
                    .and_then(|v| v.as_u64())
                    .unwrap_or(0) as u32;
                fn_id_by_name_line
                    .entry((n.name.clone(), sl))
                    .or_insert_with(|| n.id.clone());
            }
        }
        arena.walk_preorder_pruning(root, |id| {
            let Some(node) = arena.get(id) else {
                return false;
            };
            let (target_name, annotations, sl, el) = match &node.payload {
                NodePayload::FunctionDeclaration {
                    name, annotations, ..
                } => {
                    let (sl, el) = node.span.line_range_1based();
                    (arena.slice_trimmed(*name, src), *annotations, sl, el)
                }
                NodePayload::MemberDeclaration {
                    name, annotations, ..
                } => {
                    let (sl, el) = node.span.line_range_1based();
                    (arena.slice_trimmed(*name, src), *annotations, sl, el)
                }
                _ => return true,
            };
            if target_name.is_empty() {
                return true;
            }
            for &aid in arena.children_of(annotations) {
                let Some(an) = arena.get(aid) else {
                    continue;
                };
                if let NodePayload::Annotation {
                    name: aname,
                    arguments,
                } = &an.payload
                {
                    let dec = arena.slice_trimmed(*aname, src);
                    let leaf = dec.rsplit('.').next().unwrap_or(dec);
                    let gql_kind = match leaf {
                        "field" => "FIELD",
                        "mutation" => "MUTATION",
                        "subscription" => "SUBSCRIPTION",
                        _ => continue,
                    };
                    let mut field_name = target_name.to_owned();
                    for &arg_id in arena.children_of(*arguments) {
                        if let Some(arg_n) = arena.get(arg_id)
                            && let NodePayload::Argument {
                                name: kname,
                                expression: Some(expr_id),
                            } = &arg_n.payload
                        {
                            let k = arena.slice_trimmed(*kname, src);
                            if (k.is_empty() || k == "name")
                                && let Some(lit) = extract_py_string_literal(arena, *expr_id, src)
                                && !lit.is_empty()
                            {
                                field_name = lit.to_owned();
                                break;
                            }
                        }
                    }
                    let gql_verb = match gql_kind {
                        "MUTATION" => "MUTATION",
                        "SUBSCRIPTION" => "SUBSCRIPTION",
                        _ => "QUERY",
                    };
                    let method_key = format!("GRAPHQL:{gql_kind}");
                    let ep_id = ids::endpoint_id(project_name, &method_key, &field_name);
                    let ep_name = format!("GRAPHQL:{gql_kind}:{field_name}");
                    if seen_nodes.insert(ep_id.clone()) {
                        new_nodes.push(
                            ExtractedNode::new(&ep_id, NodeKind::Endpoint, ep_name)
                                .with_path(ctx.file_path)
                                .with_file_path(ctx.file_path)
                                .with_language("python")
                                .with_line_range(sl, el)
                                .with_prop("protocol", "GRAPHQL")
                                .with_prop("http_method", gql_verb)
                                .with_prop("route", field_name.as_str())
                                .with_prop("framework", "python-graphql"),
                        );
                    }
                    let owner = fn_id_by_name_line
                        .get(&(target_name.to_owned(), sl))
                        .map(String::as_str)
                        .unwrap_or(file_id);
                    new_edges.push(ExtractedEdge::new(
                        owner,
                        &ep_id,
                        RelationshipKind::Exposes,
                    ));
                }
            }
            true
        });
    }

    for n in new_nodes {
        out.parsed.add_node(n);
    }
    for e in new_edges {
        out.parsed.add_edge(e);
    }
}

fn extract_py_dict_string_keys(raw: &str) -> Vec<String> {
    let mut keys = Vec::new();
    let bytes = raw.as_bytes();
    let mut i = 0;
    let mut brace_depth = 0usize;
    let mut bracket_depth = 0usize;
    let has_outer_brace = raw.trim_start().starts_with('{');
    let target_depth = usize::from(has_outer_brace);
    while i < bytes.len() {
        let b = bytes[i];
        match b {
            b'{' => {
                brace_depth += 1;
                i += 1;
            }
            b'}' => {
                brace_depth = brace_depth.saturating_sub(1);
                i += 1;
            }
            b'[' | b'(' => {
                bracket_depth += 1;
                i += 1;
            }
            b']' | b')' => {
                bracket_depth = bracket_depth.saturating_sub(1);
                i += 1;
            }
            b'"' | b'\'' => {
                let start = i + 1;
                let mut j = start;
                while j < bytes.len() {
                    if bytes[j] == b'\\' && j + 1 < bytes.len() {
                        j += 2;
                        continue;
                    }
                    if bytes[j] == b {
                        break;
                    }
                    j += 1;
                }
                if j < bytes.len() {
                    if brace_depth == target_depth && bracket_depth == 0 {
                        let candidate = &raw[start..j];
                        let after = raw[j + 1..].trim_start();
                        if after.starts_with(':')
                            && !candidate.is_empty()
                            && candidate.len() <= 128
                        {
                            keys.push(candidate.to_owned());
                        }
                    }
                    i = j + 1;
                    continue;
                }
                break;
            }
            _ => i += 1,
        }
    }
    keys
}

fn apply_python_pygresql_subclasses<'a>(
    ctx: &SemanticFileContext<'a>,
    out: &mut UastExtractOutput<'a>,
    seen_nodes: &mut FxHashSet<String>,
) {
    let has_pg_import = out.imports.iter().any(|imp| {
        let low = imp.trim().to_ascii_lowercase();
        low == "pg" || low.starts_with("pg.") || low == "pgdb" || low.starts_with("pgdb.")
    });
    if !has_pg_import {
        return;
    }

    let mut pg_subclasses: FxHashSet<&str> = FxHashSet::default();
    let mut new_nodes = Vec::new();
    let mut new_edges = Vec::new();
    let db_id = ids::database_id("PostgreSQL", "postgres");

    let ensure_pg_db = |nodes: &mut Vec<ExtractedNode>, seen: &mut FxHashSet<String>| {
        if seen.insert(db_id.clone()) {
            nodes.push(
                ExtractedNode::new(&db_id, NodeKind::Database, "postgres")
                    .with_prop("engine", json!("PostgreSQL"))
                    .with_prop("extension", json!("pygresql")),
            );
        }
    };

    for bt in &out.semantics.base_types {
        let base_trim = bt.base_raw.trim();
        let is_pg_db_base = base_trim == "pg.DB"
            || base_trim.ends_with(".pg.DB")
            || bt.base_simple.trim() == "DB";
        if is_pg_db_base {
            ensure_pg_db(&mut new_nodes, seen_nodes);
            pg_subclasses.insert(bt.type_name);
            new_edges.push(
                ExtractedEdge::new(&bt.type_id, &db_id, RelationshipKind::UsesDb)
                    .with_prop("via", json!("pygresql"))
                    .with_prop("provider", json!("PostgreSQL")),
            );
        }
    }

    let pg_subclass_method_ids: FxHashSet<&str> = out
        .semantics
        .methods
        .iter()
        .filter(|m| pg_subclasses.contains(m.owner_type_name.as_str()))
        .map(|m| m.method_id.as_str())
        .collect();

    // PyGreSQL `DB.insert/update/upsert/delete/get("table_name", ...)` direct table helpers.
    for call in &out.semantics.calls {
        let leaf = call.method.rsplit('.').next().unwrap_or(call.method);
        let recv_low = call.receiver.trim().to_ascii_lowercase();
        let on_pg_subclass = pg_subclass_method_ids.contains(call.enclosing_id.as_str())
            && (recv_low == "self" || recv_low.starts_with("super("));
        let on_pg_recv = on_pg_subclass
            || recv_low == "pg"
            || recv_low == "pgdb"
            || recv_low == "db"
            || recv_low.ends_with(".db")
            || recv_low.ends_with("_db");
        if !on_pg_recv {
            continue;
        }
        if matches!(leaf, "insert" | "update" | "upsert" | "delete" | "truncate" | "clear" | "get")
            && let Some(tbl_raw) = call
                .args
                .first()
                .and_then(|a| a.string_value.as_deref())
                .map(str::trim)
                .filter(|s| {
                    !s.is_empty()
                        && s.len() <= 80
                        && !crate::looks_like_sql(s)
                        && s.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.'))
                })
        {
            ensure_pg_db(&mut new_nodes, seen_nodes);
            let (schema_opt, tbl_name) = match tbl_raw.rsplit_once('.') {
                Some((s, t)) if !s.is_empty() && !t.is_empty() => (Some(s), t),
                _ => (None, tbl_raw),
            };
            let tid = ids::table_id_with_schema(schema_opt, tbl_name);
            if seen_nodes.insert(tid.clone()) {
                let mut tnode = ExtractedNode::new(&tid, NodeKind::Table, tbl_name)
                    .with_path(ctx.file_path)
                    .with_file_path(ctx.file_path)
                    .with_prop("database_name", json!("postgres"))
                    .with_prop("engine", json!("PostgreSQL"));
                if let Some(sc) = schema_opt {
                    tnode = tnode.with_prop("schema", json!(sc));
                }
                new_nodes.push(tnode);
            }
            let rel = if leaf == "get" {
                RelationshipKind::ReadsFrom
            } else {
                RelationshipKind::WritesTo
            };
            new_edges.push(ExtractedEdge::new(&call.enclosing_id, &tid, rel));
            new_edges.push(
                ExtractedEdge::new(&call.enclosing_id, &db_id, RelationshipKind::UsesDb)
                    .with_prop("via", json!("pygresql"))
                    .with_prop("provider", json!("PostgreSQL")),
            );
        }
    }

    for n in new_nodes {
        out.parsed.add_node(n);
    }
    for e in new_edges {
        out.parsed.add_edge(e);
    }
}

fn apply_python_main_guard<'a>(
    arena: &UastArena,
    root: NodeId,
    ctx: &SemanticFileContext<'a>,
    project_name: &str,
    file_id: &str,
    out: &mut UastExtractOutput<'a>,
    seen_nodes: &mut FxHashSet<String>,
) -> bool {
    let src = ctx.source;
    let Some(doc) = arena.get(root) else {
        return false;
    };
    let NodePayload::Document { children } = &doc.payload else {
        return false;
    };
    for &cid in arena.children_of(*children) {
        if let Some(node) = arena.get(cid)
            && let NodePayload::ControlFlowStatement {
                kind: ControlFlowKind::If,
                condition: Some(cond_id),
                ..
            } = &node.payload
            && let Some(cn) = arena.get(*cond_id)
        {
            let cond_txt = cn.span.slice().as_trimmed(src);
            if cond_txt.contains("__name__") && cond_txt.contains("__main__") {
                let (sl, el) = node.span.line_range_1based();
                let fname = ctx.file_name();
                if fname.eq_ignore_ascii_case("setup.py")
                    || fname.eq_ignore_ascii_case("conftest.py")
                {
                    return false;
                }
                let ep_id = ids::entrypoint_id(project_name, "python-main", fname);
                if seen_nodes.insert(ep_id.clone()) {
                    out.parsed.add_node(
                        ExtractedNode::new(&ep_id, NodeKind::EntryPoint, fname)
                            .with_path(ctx.file_path)
                            .with_file_path(ctx.file_path)
                            .with_language("python")
                            .with_line_range(sl, el)
                            .with_prop("entrypoint_kind", "python-main"),
                    );
                }
                out.parsed.add_edge(ExtractedEdge::new(
                    file_id,
                    &ep_id,
                    RelationshipKind::HasEntrypoint,
                ));
                return true;
            }
        }
    }
    false
}

/// Detects directly-executed Python CGI web scripts (module-level execution paired with
/// `import cgi`/`cgitb`, `cgi.FieldStorage()`, or CGI `Content-Type:` header emission).
fn apply_python_cgi_entrypoint<'a>(
    arena: &UastArena,
    root: NodeId,
    ctx: &SemanticFileContext<'a>,
    project_name: &str,
    file_id: &str,
    out: &mut UastExtractOutput<'a>,
    seen_nodes: &mut FxHashSet<String>,
) {
    let Some(doc) = arena.get(root) else {
        return;
    };
    let NodePayload::Document { children } = &doc.payload else {
        return;
    };
    let mut first_exec_line: Option<u32> = None;
    for &cid in arena.children_of(*children) {
        let Some(node) = arena.get(cid) else {
            continue;
        };
        let is_exec = match &node.payload {
            NodePayload::ImportDeclaration { .. }
            | NodePayload::TypeDeclaration { .. }
            | NodePayload::FunctionDeclaration { .. }
            | NodePayload::NamespaceDeclaration { .. }
            | NodePayload::LiteralExpression { .. } => false,
            NodePayload::VariableDeclaration { initializer, .. } => initializer
                .and_then(|iid| arena.get(iid))
                .is_some_and(|n| matches!(n.payload, NodePayload::CallExpression { .. })),
            _ => true,
        };
        if is_exec {
            let (sl, _) = node.span.line_range_1based();
            first_exec_line = Some(first_exec_line.map_or(sl, |p| p.min(sl)));
        }
    }
    let Some(exec_line) = first_exec_line else {
        return;
    };

    let imports_cgi = out.imports.iter().any(|imp| {
        let low = imp.trim().to_ascii_lowercase();
        low == "cgi" || low.starts_with("cgi.") || low == "cgitb" || low.starts_with("cgitb.")
    });
    let calls_cgi_or_header = out.semantics.calls.iter().any(|c| {
        let leaf = c.method.rsplit('.').next().unwrap_or(c.method);
        if leaf == "FieldStorage" {
            return true;
        }
        if matches!(leaf, "print" | "write") {
            return c.args.iter().any(|a| {
                a.string_value
                    .as_deref()
                    .is_some_and(|s| s.to_ascii_lowercase().contains("content-type:"))
            });
        }
        false
    });
    let has_cgi_header_literal = !calls_cgi_or_header && {
        // Python 2 `print "Content-Type: text/html"` is a statement, not a CallExpression.
        let src_low = ctx.source.to_ascii_lowercase();
        src_low.contains("content-type:")
            && (src_low.starts_with("#!") || src_low.contains("os.environ"))
    };

    if !(imports_cgi || calls_cgi_or_header || has_cgi_header_literal) {
        return;
    }

    let fname = ctx.file_name();
    let ep_id = ids::entrypoint_id(project_name, "cgi-script", ctx.file_path);
    if seen_nodes.insert(ep_id.clone()) {
        out.parsed.add_node(
            ExtractedNode::new(&ep_id, NodeKind::EntryPoint, fname)
                .with_path(ctx.file_path)
                .with_file_path(ctx.file_path)
                .with_language("python")
                .with_line_range(exec_line, exec_line)
                .with_prop("entrypoint_kind", "cgi-script"),
        );
    }
    out.parsed.add_edge(ExtractedEdge::new(
        file_id,
        &ep_id,
        RelationshipKind::HasEntrypoint,
    ));

    let route = normalize_http_route("", ctx.file_path);
    let http_ep_id = ids::endpoint_id(project_name, "ANY", &route);
    if seen_nodes.insert(http_ep_id.clone()) {
        out.parsed.add_node(
            ExtractedNode::new(&http_ep_id, NodeKind::Endpoint, format!("ANY:{route}"))
                .with_path(ctx.file_path)
                .with_file_path(ctx.file_path)
                .with_language("python")
                .with_line_range(exec_line, exec_line)
                .with_prop("protocol", "REST")
                .with_prop("http_method", "ANY")
                .with_prop("route", route.as_str())
                .with_prop("framework", "python-cgi"),
        );
    }
    out.parsed.add_edge(ExtractedEdge::new(
        file_id,
        &http_ep_id,
        RelationshipKind::Exposes,
    ));
}

fn unquote_py(raw: &str) -> &str {
    let s = raw.trim();
    for q in ["\"\"\"", "'''", "\"", "'"] {
        if s.len() >= q.len() * 2 && s.starts_with(q) && s.ends_with(q) {
            return &s[q.len()..s.len() - q.len()];
        }
    }
    s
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

#[cfg(test)]
mod tests {
    use super::*;
    use ce_uast::{
        CallSyntaxKind, CallValueSemantics, CollectionSyntaxKind, FunctionSyntaxKind,
        LiteralSyntaxKind, NodeRange, ParameterPassingMode, SourceSlice, SyntaxModifiers, TextSpan,
        TypeRefKind,
    };

    fn span_for(src: &str, needle: &str, line0: u32) -> TextSpan {
        let start = src.find(needle).expect("needle in src") as u32;
        TextSpan {
            start_byte: start,
            end_byte: start + needle.len() as u32,
            start_line: line0,
            start_col: 0,
            end_line: line0,
            end_col: needle.len() as u32,
        }
    }

    fn slice_for(src: &str, needle: &str) -> SourceSlice {
        let start = src.find(needle).expect("needle in src");
        SourceSlice::new(start, start + needle.len())
    }

    #[test]
    fn captures_fastapi_route_kwargs_and_depends_refs() {
        let src = concat!(
            "router = APIRouter(prefix=\"/api/v1\")\n",
            "@router.post(\"/orders\", response_model=list[OrderOut], status_code=status.HTTP_201_CREATED, summary=\"Create order\")\n",
            "async def create_order(db: Session = Depends(get_db), user: Annotated[User, Depends(auth.get_current_user)] = None):\n",
            "    pass\n",
        );

        let mut arena = UastArena::with_capacity(32);

        // router = APIRouter(prefix="/api/v1")
        let prefix_lit = arena.alloc(
            span_for(src, "\"/api/v1\"", 0),
            NodePayload::LiteralExpression {
                kind: LiteralSyntaxKind::String,
                value: slice_for(src, "\"/api/v1\""),
            },
        );
        let prefix_arg = arena.alloc(
            span_for(src, "prefix=\"/api/v1\"", 0),
            NodePayload::Argument {
                name: slice_for(src, "prefix"),
                expression: Some(prefix_lit),
            },
        );
        let router_args = arena.push_children(&[prefix_arg]);
        let router_call = arena.alloc(
            span_for(src, "APIRouter(prefix=\"/api/v1\")", 0),
            NodePayload::CallExpression {
                kind: CallSyntaxKind::Function,
                semantics: CallValueSemantics::None,
                callee: None,
                receiver: SourceSlice::EMPTY,
                method: slice_for(src, "APIRouter"),
                arguments: router_args,
            },
        );
        let router_var = arena.alloc(
            span_for(src, "router = APIRouter(prefix=\"/api/v1\")", 0),
            NodePayload::VariableDeclaration {
                name: slice_for(src, "router"),
                modifiers: SyntaxModifiers::NONE,
                is_global: true,
                type_ref: None,
                initializer: Some(router_call),
            },
        );

        // Decorator: @router.post("/orders", response_model=list[OrderOut], status_code=status.HTTP_201_CREATED, summary="Create order")
        let route_lit = arena.alloc(
            span_for(src, "\"/orders\"", 1),
            NodePayload::LiteralExpression {
                kind: LiteralSyntaxKind::String,
                value: slice_for(src, "\"/orders\""),
            },
        );
        let a0 = arena.alloc(
            span_for(src, "\"/orders\"", 1),
            NodePayload::Argument {
                name: SourceSlice::EMPTY,
                expression: Some(route_lit),
            },
        );
        let rm_expr = arena.alloc(
            span_for(src, "list[OrderOut]", 1),
            NodePayload::IdentifierExpression {
                name: slice_for(src, "list[OrderOut]"),
                role: ce_uast::IdentifierRole::Symbol,
            },
        );
        let a1 = arena.alloc(
            span_for(src, "response_model=list[OrderOut]", 1),
            NodePayload::Argument {
                name: slice_for(src, "response_model"),
                expression: Some(rm_expr),
            },
        );
        let sc_expr = arena.alloc(
            span_for(src, "status.HTTP_201_CREATED", 1),
            NodePayload::IdentifierExpression {
                name: slice_for(src, "status.HTTP_201_CREATED"),
                role: ce_uast::IdentifierRole::Symbol,
            },
        );
        let a2 = arena.alloc(
            span_for(src, "status_code=status.HTTP_201_CREATED", 1),
            NodePayload::Argument {
                name: slice_for(src, "status_code"),
                expression: Some(sc_expr),
            },
        );
        let sum_lit = arena.alloc(
            span_for(src, "\"Create order\"", 1),
            NodePayload::LiteralExpression {
                kind: LiteralSyntaxKind::String,
                value: slice_for(src, "\"Create order\""),
            },
        );
        let a3 = arena.alloc(
            span_for(src, "summary=\"Create order\"", 1),
            NodePayload::Argument {
                name: slice_for(src, "summary"),
                expression: Some(sum_lit),
            },
        );
        let dec_args = arena.push_children(&[a0, a1, a2, a3]);
        let dec_node = arena.alloc(
            span_for(src, "@router.post", 1),
            NodePayload::Annotation {
                name: slice_for(src, "router.post"),
                arguments: dec_args,
            },
        );

        // Parameter 1: db: Session = Depends(get_db)
        let get_db_ident = arena.alloc(
            span_for(src, "get_db", 2),
            NodePayload::IdentifierExpression {
                name: slice_for(src, "get_db"),
                role: ce_uast::IdentifierRole::Symbol,
            },
        );
        let dep_arg = arena.alloc(
            span_for(src, "get_db", 2),
            NodePayload::Argument {
                name: SourceSlice::EMPTY,
                expression: Some(get_db_ident),
            },
        );
        let dep_args = arena.push_children(&[dep_arg]);
        let depends_call = arena.alloc(
            span_for(src, "Depends(get_db)", 2),
            NodePayload::CallExpression {
                kind: CallSyntaxKind::Function,
                semantics: CallValueSemantics::None,
                callee: None,
                receiver: SourceSlice::EMPTY,
                method: slice_for(src, "Depends"),
                arguments: dep_args,
            },
        );
        let p1 = arena.alloc(
            span_for(src, "db: Session = Depends(get_db)", 2),
            NodePayload::ParameterDeclaration {
                name: slice_for(src, "db"),
                modifiers: SyntaxModifiers::NONE,
                passing_mode: ParameterPassingMode::Value,
                type_ref: None,
                default_value: Some(depends_call),
                pattern: None,
                annotations: NodeRange::EMPTY,
            },
        );

        // Parameter 2: user: Annotated[User, Depends(auth.get_current_user)] = None
        let p2_type = arena.alloc(
            span_for(src, "Annotated[User, Depends(auth.get_current_user)]", 2),
            NodePayload::TypeReference {
                kind: TypeRefKind::Named,
                name: slice_for(src, "Annotated[User, Depends(auth.get_current_user)]"),
                type_args: NodeRange::EMPTY,
            },
        );
        let p2 = arena.alloc(
            span_for(
                src,
                "user: Annotated[User, Depends(auth.get_current_user)] = None",
                2,
            ),
            NodePayload::ParameterDeclaration {
                name: slice_for(src, "user"),
                modifiers: SyntaxModifiers::NONE,
                passing_mode: ParameterPassingMode::Value,
                type_ref: Some(p2_type),
                default_value: None,
                pattern: None,
                annotations: NodeRange::EMPTY,
            },
        );

        let anns = arena.push_children(&[dec_node]);
        let params = arena.push_children(&[p1, p2]);
        let func = arena.alloc(
            span_for(src, "async def create_order", 2),
            NodePayload::FunctionDeclaration {
                kind: FunctionSyntaxKind::Function,
                name: slice_for(src, "create_order"),
                receiver_type: SourceSlice::EMPTY,
                modifiers: SyntaxModifiers::ASYNC,
                annotations: anns,
                parameters: params,
                return_type: None,
                body: None,
            },
        );

        let doc_kids = arena.push_children(&[router_var, func]);
        let root = arena.alloc(TextSpan::EMPTY, NodePayload::Document { children: doc_kids });

        let mut ctx = SemanticFileContext::new("app/routes/orders.py", src);
        ctx.project_name = Some("orders-api");
        let mut out = UastExtractOutput {
            parsed: crate::ParsedFile::new("app/routes/orders.py", "python"),
            imports: vec!["fastapi".to_owned()],
            semantics: crate::FileSemantics::default(),
            is_test: false,
            file_namespace: None,
            first_top_level_stmt_line: None,
        };

        apply_python_uast_semantics(&arena, root, &ctx, &mut out);

        let ep = out
            .parsed
            .nodes
            .iter()
            .find(|n| n.kind == NodeKind::Endpoint && n.name == "POST:/api/v1/orders")
            .expect("POST:/api/v1/orders Endpoint");
        assert_eq!(ep.prop("response_model"), Some(&json!("OrderOut")));
        assert_eq!(ep.prop("status_code"), Some(&json!("201")));
        assert_eq!(ep.prop("summary"), Some(&json!("Create order")));

        assert!(
            out.parsed.unresolved_refs.iter().any(|r| {
                r.from_id == ep.id
                    && r.kind == RelationshipKind::Calls
                    && r.target_name == "get_db"
            }),
            "expected Depends(get_db) Calls ref, got {:?}",
            out.parsed.unresolved_refs
        );
        assert!(
            out.parsed.unresolved_refs.iter().any(|r| {
                r.from_id == ep.id
                    && r.kind == RelationshipKind::Calls
                    && r.target_name == "get_current_user"
                    && r.qualifier.as_deref() == Some("auth")
            }),
            "expected Annotated Depends(auth.get_current_user) Calls ref, got {:?}",
            out.parsed.unresolved_refs
        );

        let _ = CollectionSyntaxKind::Array;
    }
}
