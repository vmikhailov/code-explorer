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
    apply_python_uast_route_decorators(
        arena,
        root,
        ctx,
        project_name,
        &file_id,
        &router_prefixes,
        out,
        &mut seen_nodes,
    );
    apply_python_route_decorators(
        ctx,
        project_name,
        &file_id,
        &router_prefixes,
        out,
        &mut seen_nodes,
    );
    apply_django_url_calls(ctx, project_name, &file_id, out, &mut seen_nodes);
    apply_python_orm_models(arena, root, ctx, out, &mut seen_nodes);
    apply_python_main_guard(arena, root, ctx, project_name, &file_id, out, &mut seen_nodes);
}

fn collect_router_prefixes(
    arena: &UastArena,
    root: NodeId,
    source: &str,
) -> FxHashMap<String, String> {
    let mut prefixes = FxHashMap::default();
    arena.walk_preorder_pruning(root, |id| {
        if let Some(node) = arena.get(id)
            && let NodePayload::VariableDeclaration {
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
                        && let Some(en) = arena.get(*expr_id)
                        && let NodePayload::LiteralExpression { value, .. } = &en.payload
                    {
                        let p = unquote_py(arena.slice_trimmed(*value, source));
                        if !p.is_empty() && !var_name.is_empty() {
                            prefixes.insert(var_name.to_owned(), p.to_owned());
                        }
                    }
                }
            }
        }
        true
    });
    prefixes
}

fn apply_python_uast_route_decorators<'a>(
    arena: &UastArena,
    root: NodeId,
    ctx: &SemanticFileContext<'a>,
    project_name: &str,
    file_id: &str,
    router_prefixes: &FxHashMap<String, String>,
    out: &mut UastExtractOutput<'a>,
    seen_nodes: &mut FxHashSet<String>,
) {
    let src = ctx.source;

    // Map (fn_name, start_line) -> emitted Function node ID (if already extracted in L3).
    let mut fn_id_by_name_line: FxHashMap<(String, u32), String> = FxHashMap::default();
    for n in &out.parsed.nodes {
        if n.kind == NodeKind::Function {
            let sl = n
                .prop("start_line")
                .and_then(|v| v.as_u64())
                .unwrap_or(0) as u32;
            fn_id_by_name_line.insert((n.name.clone(), sl), n.id.clone());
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
                    if arg_idx == 0 && raw_route.is_none() {
                        if let Some(s) = expr_str {
                            raw_route = Some(s.to_owned());
                        }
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

            let method = api_route_method.as_deref().unwrap_or(base_method);
            let prefix = router_prefixes
                .get(recv)
                .map(String::as_str)
                .unwrap_or("");
            let route = normalize_http_route(prefix, raw_route_str);
            let ep_id = ids::endpoint_id(project_name, method, &route);
            let (dec_line, _) = ann_node.span.start_pos_1based();

            if param_deps.is_none() {
                let (deps, scopes) = collect_fastapi_param_dependencies(arena, *parameters, src);
                param_deps = Some(deps);
                security_scopes = Some(scopes);
            }

            if seen_nodes.insert(ep_id.clone()) {
                let mut ep_node = ExtractedNode::new(&ep_id, NodeKind::Endpoint, format!("{method}:{route}"))
                    .with_path(ctx.file_path)
                    .with_file_path(ctx.file_path)
                    .with_language("python")
                    .with_line_range(dec_line, dec_line)
                    .with_prop("http_method", json!(method))
                    .with_prop("route", json!(route))
                    .with_prop("handler", json!(fn_name))
                    .with_prop("protocol", json!(if method == "WS" { "WS" } else { "REST" }));
                if let Some(ref rm) = response_model {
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
                        let mut uref =
                            UnresolvedRef::new(&ep_id, dep_name.as_str(), RelationshipKind::Calls)
                                .with_line(*line);
                        if let Some(q) = qual {
                            uref = uref.with_qualifier(q.as_str());
                        }
                        out.parsed.add_unresolved(uref);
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
        "route" | "api_route" | "add_route" => Some("ANY"),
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
                if outer == "Union" && inner.contains(',') {
                    if let Some(first_non_none) = inner
                        .split(',')
                        .map(str::trim)
                        .find(|p| !p.is_empty() && *p != "None" && *p != "NoneType")
                    {
                        t = first_non_none;
                        continue;
                    }
                }
                t = inner;
                continue;
            }
        }
        break;
    }
    if t.contains('|') {
        if let Some(first_non_none) = t
            .split('|')
            .map(str::trim)
            .find(|p| !p.is_empty() && *p != "None" && *p != "NoneType")
        {
            t = first_non_none;
        }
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

fn collect_fastapi_param_dependencies(
    arena: &UastArena,
    parameters: ce_uast::NodeRange,
    src: &str,
) -> (Vec<(Option<String>, String, u32)>, Vec<String>) {
    let mut deps: Vec<(Option<String>, String, u32)> = Vec::new();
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
) {
    for dec in &out.semantics.decorators {
        if dec.is_type_level {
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
            "route" | "api_route" | "add_route" => Some("ANY"),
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
        let ep_id = ids::endpoint_id(project_name, "ANY", &route);
        if seen_nodes.insert(ep_id.clone()) {
            out.parsed.add_node(
                ExtractedNode::new(&ep_id, NodeKind::Endpoint, format!("ANY:{route}"))
                    .with_path(ctx.file_path)
                    .with_file_path(ctx.file_path)
                    .with_language("python")
                    .with_line_range(call.line, call.line)
                    .with_prop("http_method", json!("ANY"))
                    .with_prop("route", json!(route))
                    .with_prop("framework", json!("django")),
            );
        }
        out.parsed
            .add_edge(ExtractedEdge::new(file_id, &ep_id, RelationshipKind::Exposes));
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
    let has_orm_import = out.imports.iter().any(|imp| {
        let low = imp.to_ascii_lowercase();
        low.starts_with("django")
            || low.starts_with("sqlalchemy")
            || low.starts_with("flask_sqlalchemy")
            || low.starts_with("sqlmodel")
            || low.starts_with("tortoise")
            || low.starts_with("peewee")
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
                                && arena.slice_trimmed(*mfname, src) == "db_table"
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
            for &bid in arena.children_of(*base_types) {
                if let Some(bn) = arena.get(bid)
                    && let NodePayload::BaseTypeClause { type_ref, .. } = &bn.payload
                    && let Some(trn) = arena.get(*type_ref)
                    && let NodePayload::TypeReference { name: bname, .. } = &trn.payload
                {
                    let b = arena.slice_trimmed(*bname, src);
                    let leaf = b.rsplit('.').next().unwrap_or(b);
                    if matches!(
                        b,
                        "models.Model"
                            | "db.Model"
                            | "peewee.Model"
                            | "tortoise.models.Model"
                            | "Base"
                            | "DeclarativeBase"
                            | "AbstractUser"
                            | "AbstractBaseUser"
                            | "Document"
                            | "DynamicDocument"
                    ) || (leaf == "SQLModel" && has_table_true)
                        || (leaf == "Model" && has_orm_import)
                    {
                        is_orm_base = true;
                        break;
                    }
                }
            }

            let table_name = explicit_table
                .map(str::to_owned)
                .or_else(|| is_orm_base.then(|| to_snake_case(class_name)));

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

fn apply_python_main_guard<'a>(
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
                break;
            }
        }
    }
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
