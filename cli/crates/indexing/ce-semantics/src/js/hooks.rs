//! Strictly bounded UAST-only JS/TS/SFC semantic hooks (`ce-semantics/src/js/hooks.rs`).
//!
//! Operates exclusively on `&UastArena` and `&mut UastExtractOutput` — zero `tree-sitter`.

use ce_ontology::{NodeKind, RelationshipKind};
use ce_uast::{
    CollectionSyntaxKind, LiteralSyntaxKind, NodeId, NodePayload, SyntaxModifiers, UastArena,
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
    let file_id = ctx.file_id();
    let project_name = ctx.project_name.unwrap_or("default");

    let mut seen_nodes: FxHashSet<String> = out.parsed.nodes.iter().map(|n| n.id.clone()).collect();
    let mut seen_refs: FxHashSet<(String, String, RelationshipKind)> = out
        .parsed
        .unresolved_refs
        .iter()
        .map(|r| (r.from_id.clone(), r.target_name.clone(), r.kind))
        .collect();

    apply_js_test_case_semantics(arena, root, ctx, &file_id, out, &mut seen_nodes, &mut seen_refs);

    if out.is_test {
        return;
    }

    apply_ts_decorator_semantics(ctx, project_name, &file_id, out, &mut seen_nodes);
    apply_ts_call_semantics(ctx, project_name, &file_id, out, &mut seen_nodes);
    apply_cloudflare_default_export(arena, root, ctx, project_name, &file_id, out, &mut seen_nodes);
    apply_nextjs_route_handlers(arena, root, ctx, project_name, &file_id, out, &mut seen_nodes);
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

/// Pure-UAST extraction of JS/TS test suites and test cases (`describe`/`it`/`test`/`suite`/`context`/`specify`)
/// for Jest, Vitest, Mocha, Cypress, and Playwright, plus `jest.mock`/`vi.mock` module dependency refs.
fn apply_js_test_case_semantics<'a>(
    arena: &UastArena,
    root: NodeId,
    ctx: &SemanticFileContext<'a>,
    file_id: &str,
    out: &mut UastExtractOutput<'a>,
    seen_nodes: &mut FxHashSet<String>,
    seen_refs: &mut FxHashSet<(String, String, RelationshipKind)>,
) {
    let src = ctx.source;
    let base_framework = detect_js_test_framework(arena, root, ctx, out);
    let lang = if ctx.file_path.ends_with(".js")
        || ctx.file_path.ends_with(".jsx")
        || ctx.file_path.ends_with(".mjs")
        || ctx.file_path.ends_with(".cjs")
    {
        "javascript"
    } else {
        "typescript"
    };

    arena.walk_preorder_pruning(root, |id| {
        let Some(node) = arena.get(id) else {
            return true;
        };
        let NodePayload::CallExpression {
            callee,
            receiver,
            method,
            arguments,
            ..
        } = &node.payload
        else {
            return true;
        };

        let recv_str = arena.slice_trimmed(*receiver, src);
        let meth_str = arena.slice_trimmed(*method, src);

        // `jest.mock('./module')` / `vi.mock('./module')` -> file DEPENDS_ON module
        if (recv_str == "jest" || recv_str == "vi") && meth_str == "mock" {
            let args = arena.children_of(*arguments);
            if let Some(&first_arg) = args.first()
                && let Some(mod_path) = extract_uast_string_arg(arena, first_arg, src)
                && !mod_path.is_empty()
                && seen_refs.insert((
                    file_id.to_owned(),
                    mod_path.clone(),
                    RelationshipKind::DependsOn,
                ))
            {
                let (line, _) = node.span.start_pos_1based();
                out.parsed.add_unresolved(
                    UnresolvedRef::new(file_id, mod_path, RelationshipKind::DependsOn)
                        .with_line(line),
                );
            }
            return true;
        }

        let Some((is_suite, is_todo, call_fw_hint)) =
            classify_js_test_call(arena, *callee, recv_str, meth_str, src)
        else {
            return true;
        };

        let args = arena.children_of(*arguments);
        if args.is_empty() {
            return true;
        }

        let title_opt = extract_uast_string_arg(arena, args[0], src);
        let callback_node = args
            .iter()
            .skip(1)
            .copied()
            .find_map(|arg_id| unwrap_callback_arg(arena, arg_id));

        // Guard against false positives in production files:
        // - Always require a callback (unless `.todo`)
        // - Non-test files also require a string literal title as arg 0
        if callback_node.is_none() && !is_todo {
            return true;
        }
        if !out.is_test && title_opt.is_none() {
            return true;
        }

        let raw_title = title_opt.as_deref().unwrap_or("unnamed");
        let title = normalize_test_title(raw_title);
        let framework = call_fw_hint.unwrap_or(base_framework);
        let prefix = if is_suite { "Suite" } else { "Test" };
        let fn_name = format!("{framework}:{prefix}:{title}");
        let (start_line, end_line) = node.span.line_range_1based();
        let fn_id = ids::function_id(ctx.file_path, &format!("{fn_name}@{start_line}"));

        if seen_nodes.insert(fn_id.clone()) {
            out.parsed.add_node(
                ExtractedNode::new(&fn_id, NodeKind::Function, &fn_name)
                    .with_path(ctx.file_path)
                    .with_file_path(ctx.file_path)
                    .with_language(lang)
                    .with_symbol(&fn_name)
                    .with_line_range(start_line, end_line)
                    .with_prop("is_test", json!(true))
                    .with_prop("test_framework", json!(framework.to_ascii_lowercase()))
                    .with_prop("test_kind", json!(if is_suite { "suite" } else { "test" }))
                    .with_prop("test_title", json!(title)),
            );
            out.parsed.add_edge(ExtractedEdge::new(
                file_id,
                &fn_id,
                RelationshipKind::Contains,
            ));
            out.parsed.add_edge(ExtractedEdge::new(
                &fn_id,
                file_id,
                RelationshipKind::DeclaredIn,
            ));

            // For concrete test cases (`it`/`test`/`specify`), capture direct calls inside
            // the callback so `get_affected_tests` resolves to individual test cases.
            if !is_suite
                && let Some(cb_id) = callback_node
            {
                collect_test_callback_calls(arena, cb_id, src, &fn_id, out, seen_refs);
            }
        }

        true
    });
}

fn detect_js_test_framework(
    arena: &UastArena,
    root: NodeId,
    ctx: &SemanticFileContext<'_>,
    out: &UastExtractOutput<'_>,
) -> &'static str {
    let lower_path = ctx.file_path.to_ascii_lowercase();
    if lower_path.contains("/cypress/") || lower_path.contains(".cy.") {
        return "Cypress";
    }
    if lower_path.contains("/playwright/") || lower_path.contains(".pw.") {
        return "Playwright";
    }

    let mut has_vitest = false;
    let mut has_playwright = false;
    let mut has_mocha = false;
    let mut has_cypress = false;
    let mut has_jest = false;

    for imp in &out.imports {
        check_test_import(
            imp,
            &mut has_vitest,
            &mut has_playwright,
            &mut has_mocha,
            &mut has_cypress,
            &mut has_jest,
        );
    }

    if let Some(doc) = arena.get(root)
        && let NodePayload::Document { children } = &doc.payload
    {
        for &cid in arena.children_of(*children) {
            if let Some(n) = arena.get(cid)
                && let NodePayload::ImportDeclaration { source: mod_src, .. } = &n.payload
            {
                let mp = arena
                    .slice_trimmed(*mod_src, ctx.source)
                    .trim_matches(['"', '\'', '`']);
                check_test_import(
                    mp,
                    &mut has_vitest,
                    &mut has_playwright,
                    &mut has_mocha,
                    &mut has_cypress,
                    &mut has_jest,
                );
            }
        }
    }

    if has_playwright {
        "Playwright"
    } else if has_cypress {
        "Cypress"
    } else if has_vitest {
        "Vitest"
    } else if has_mocha && !has_jest {
        "Mocha"
    } else {
        "Jest"
    }
}

fn check_test_import(
    imp: &str,
    has_vitest: &mut bool,
    has_playwright: &mut bool,
    has_mocha: &mut bool,
    has_cypress: &mut bool,
    has_jest: &mut bool,
) {
    let low = imp.to_ascii_lowercase();
    if low == "vitest" || low.starts_with("vitest/") || low.starts_with("@vitest/") {
        *has_vitest = true;
    } else if low == "@playwright/test" || low.starts_with("playwright") {
        *has_playwright = true;
    } else if low == "mocha" || low.starts_with("mocha/") {
        *has_mocha = true;
    } else if low == "cypress" || low.starts_with("cypress/") {
        *has_cypress = true;
    } else if low == "@jest/globals" || low == "jest" {
        *has_jest = true;
    }
}

/// Classifies a `CallExpression` as a JS/TS test suite or test case call.
/// Returns `Some((is_suite, is_todo, optional_framework_override))`.
fn classify_js_test_call(
    arena: &UastArena,
    callee: Option<NodeId>,
    receiver: &str,
    method: &str,
    src: &str,
) -> Option<(bool, bool, Option<&'static str>)> {
    // Handle curried `.each(...)('title', cb)` where `receiver` & `method` are empty on the outer call.
    if receiver.is_empty() && method.is_empty() {
        if let Some(cid) = callee
            && let Some(cn) = arena.get(cid)
            && let NodePayload::CallExpression {
                callee: inner_callee,
                receiver: inner_recv,
                method: inner_meth,
                ..
            } = &cn.payload
        {
            let ir = arena.slice_trimmed(*inner_recv, src);
            let im = arena.slice_trimmed(*inner_meth, src);
            if im == "each" || im == "for" {
                return classify_js_test_call(arena, *inner_callee, ir, im, src);
            }
        }
        return None;
    }

    let (root_id, modifiers): (&str, Vec<&str>) = if receiver.is_empty() {
        (method, Vec::new())
    } else {
        let mut parts = receiver.split('.');
        let root = parts.next()?;
        let mut mods: Vec<&str> = parts.collect();
        if !method.is_empty() {
            mods.push(method);
        }
        (root, mods)
    };

    // Playwright `test.describe(...)` / `test.describe.only(...)`
    if root_id == "test" && modifiers.first().copied() == Some("describe") {
        let rest_valid = modifiers
            .iter()
            .skip(1)
            .all(|m| is_valid_test_modifier(m));
        if rest_valid {
            return Some((true, false, Some("Playwright")));
        }
        return None;
    }

    if !modifiers.iter().all(|m| is_valid_test_modifier(m)) {
        return None;
    }
    let is_todo = modifiers.contains(&"todo");

    match root_id {
        "describe" | "suite" | "fdescribe" | "xdescribe" => Some((true, is_todo, None)),
        "context" => Some((true, is_todo, Some("Mocha"))),
        "it" | "test" | "fit" | "xit" => Some((false, is_todo, None)),
        "specify" => Some((false, is_todo, Some("Mocha"))),
        _ => None,
    }
}

fn is_valid_test_modifier(m: &str) -> bool {
    matches!(
        m,
        "only"
            | "skip"
            | "each"
            | "for"
            | "concurrent"
            | "sequential"
            | "todo"
            | "failing"
            | "fixme"
            | "slow"
            | "serial"
            | "parallel"
    )
}

fn extract_uast_string_arg(arena: &UastArena, arg_id: NodeId, src: &str) -> Option<String> {
    let mut cur = arg_id;
    if let Some(n) = arena.get(cur)
        && let NodePayload::Argument {
            expression: Some(expr),
            ..
        } = &n.payload
    {
        cur = *expr;
    }
    let node = arena.get(cur)?;
    match &node.payload {
        NodePayload::LiteralExpression {
            kind: LiteralSyntaxKind::String,
            value,
        } => {
            let raw = arena.slice_trimmed(*value, src);
            let unquoted = strip_js_quotes(raw);
            Some(unquoted.to_owned())
        }
        NodePayload::InterpolatedStringExpression { .. } => {
            let raw = src.get(node.span.start_byte as usize..node.span.end_byte as usize)?;
            let unquoted = strip_js_quotes(raw.trim());
            Some(unquoted.to_owned())
        }
        _ => None,
    }
}

fn strip_js_quotes(raw: &str) -> &str {
    if raw.len() >= 2 {
        let b = raw.as_bytes();
        let first = b[0];
        let last = b[b.len() - 1];
        if (first == b'\'' && last == b'\'')
            || (first == b'"' && last == b'"')
            || (first == b'`' && last == b'`')
        {
            return &raw[1..raw.len() - 1];
        }
    }
    raw
}

fn unwrap_callback_arg(arena: &UastArena, arg_id: NodeId) -> Option<NodeId> {
    let mut cur = arg_id;
    if let Some(n) = arena.get(cur)
        && let NodePayload::Argument {
            expression: Some(expr),
            ..
        } = &n.payload
    {
        cur = *expr;
    }
    let node = arena.get(cur)?;
    match &node.payload {
        NodePayload::LambdaExpression { .. } | NodePayload::FunctionDeclaration { .. } => Some(cur),
        _ => None,
    }
}

fn normalize_test_title(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len().min(120));
    let mut prev_ws = false;
    for ch in raw.trim().chars() {
        if ch.is_whitespace() {
            if !prev_ws {
                out.push(' ');
                prev_ws = true;
            }
        } else {
            out.push(ch);
            prev_ws = false;
        }
        if out.len() >= 120 {
            break;
        }
    }
    if out.is_empty() {
        "unnamed".to_owned()
    } else {
        out
    }
}

fn collect_test_callback_calls(
    arena: &UastArena,
    callback_id: NodeId,
    src: &str,
    test_fn_id: &str,
    out: &mut UastExtractOutput<'_>,
    seen_refs: &mut FxHashSet<(String, String, RelationshipKind)>,
) {
    arena.walk_preorder_pruning(callback_id, |nid| {
        let Some(n) = arena.get(nid) else {
            return true;
        };
        if let NodePayload::CallExpression {
            receiver, method, ..
        } = &n.payload
        {
            let recv = arena.slice_trimmed(*receiver, src);
            let meth = arena.slice_trimmed(*method, src);
            if meth.is_empty()
                || matches!(
                    meth,
                    "expect"
                        | "assert"
                        | "toBe"
                        | "toEqual"
                        | "toStrictEqual"
                        | "toMatch"
                        | "toContain"
                        | "toThrow"
                        | "toHaveBeenCalled"
                        | "toHaveBeenCalledWith"
                        | "toHaveBeenCalledTimes"
                        | "toBeDefined"
                        | "toBeUndefined"
                        | "toBeNull"
                        | "toBeTruthy"
                        | "toBeFalsy"
                        | "toHaveLength"
                        | "toBeInstanceOf"
                        | "resolves"
                        | "rejects"
                )
            {
                return true;
            }
            if matches!(recv, "expect" | "assert" | "console" | "jest" | "vi" | "cy") {
                return true;
            }
            let target = if recv.is_empty() {
                meth.to_owned()
            } else {
                format!("{recv}.{meth}")
            };
            if seen_refs.insert((
                test_fn_id.to_owned(),
                target.clone(),
                RelationshipKind::Calls,
            )) {
                let (line, _) = n.span.start_pos_1based();
                out.parsed.add_unresolved(
                    UnresolvedRef::new(test_fn_id, target, RelationshipKind::Calls)
                        .with_line(line),
                );
            }
        }
        true
    });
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
    let mut class_versions: FxHashMap<&str, String> = FxHashMap::default();
    let mut method_versions: FxHashMap<&str, String> = FxHashMap::default();
    let mut fallback_prefix: Option<String> = None;
    let mut fallback_version: Option<String> = None;

    for dec in decorators {
        let short = short_name(dec.name);
        if matches!(short, "Controller" | "JsonController") {
            let ctrl_path = first_string_arg(&dec.args)
                .or_else(|| extract_obj_prop_string(&dec.args, "path"));
            if let Some(p) = ctrl_path {
                if !dec.target_id.is_empty() {
                    class_prefixes.insert(dec.target_id.as_str(), p.clone());
                }
                if fallback_prefix.is_none() {
                    fallback_prefix = Some(p);
                }
            }
            if let Some(v) = extract_obj_prop_string(&dec.args, "version") {
                if !dec.target_id.is_empty() {
                    class_versions.insert(dec.target_id.as_str(), v.clone());
                }
                if fallback_version.is_none() {
                    fallback_version = Some(v);
                }
            }
        } else if short == "Version"
            && let Some(v) = first_string_arg(&dec.args)
        {
            if dec.is_type_level {
                if !dec.target_id.is_empty() {
                    class_versions.insert(dec.target_id.as_str(), v.clone());
                }
                if fallback_version.is_none() {
                    fallback_version = Some(v);
                }
            } else if !dec.target_id.is_empty() {
                method_versions.insert(dec.target_id.as_str(), v);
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
                let base_prefix = if !dec.class_route_prefix.is_empty() {
                    dec.class_route_prefix.as_str()
                } else {
                    class_prefixes
                        .get(dec.owner_id.as_str())
                        .map(String::as_str)
                        .or(fallback_prefix.as_deref())
                        .unwrap_or("")
                };
                let version = method_versions
                    .get(dec.target_id.as_str())
                    .or_else(|| class_versions.get(dec.owner_id.as_str()))
                    .map(String::as_str)
                    .or(fallback_version.as_deref())
                    .map(str::trim)
                    .filter(|v| !v.is_empty());
                let combined_prefix = match version {
                    Some(v) => {
                        let v_seg = if v.starts_with('v') || v.starts_with('V') {
                            v.to_owned()
                        } else {
                            format!("v{v}")
                        };
                        if base_prefix.trim_matches('/').is_empty() {
                            v_seg
                        } else {
                            format!("{v_seg}/{}", base_prefix.trim_matches('/'))
                        }
                    }
                    None => base_prefix.to_owned(),
                };
                let route = normalize_http_route(&combined_prefix, &method_route);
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
                    .or_else(|| extract_obj_prop_string(&dec.args, "name"))
                    .or_else(|| extract_obj_prop_string(&dec.args, "tableName"))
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
    arena: &UastArena,
    root: NodeId,
    ctx: &SemanticFileContext<'a>,
    project_name: &str,
    file_id: &str,
    out: &mut UastExtractOutput<'a>,
    seen_nodes: &mut FxHashSet<String>,
) {
    let Some((route, is_pages_api)) = extract_nextjs_route_from_path(ctx.file_path) else {
        return;
    };
    let src = ctx.source;

    // Collect HTTP verb handlers directly from UAST so this works both via `parse_file_via_uast`
    // AND via `ce-indexing`'s `apply_uast_hook_typed` (where `out.parsed.nodes` only has `File`).
    let mut handlers: Vec<(Option<String>, String, u32)> = Vec::new();
    let mut seen_methods: FxHashSet<String> = FxHashSet::default();

    let mut fn_ids_by_name: FxHashMap<&str, &str> = FxHashMap::default();
    for n in &out.parsed.nodes {
        if n.kind == NodeKind::Function {
            fn_ids_by_name.insert(n.name.as_str(), n.id.as_str());
        }
    }

    if let Some(doc) = arena.get(root)
        && let NodePayload::Document { children } = &doc.payload
    {
        for &cid in arena.children_of(*children) {
            collect_nextjs_top_level_handlers(
                arena,
                cid,
                src,
                ctx.file_path,
                is_pages_api,
                &fn_ids_by_name,
                &mut seen_methods,
                &mut handlers,
            );
        }
    }

    // Fallback to already-extracted Function nodes in `out.parsed.nodes` (e.g. synthetic tests).
    for n in &out.parsed.nodes {
        if n.kind != NodeKind::Function {
            continue;
        }
        let Some(method) = match_nextjs_handler_verb(n.name.as_str(), is_pages_api) else {
            continue;
        };
        if seen_methods.insert(method.to_owned()) {
            let sl = n
                .prop("start_line")
                .and_then(|v| v.as_u64())
                .unwrap_or(1) as u32;
            handlers.push((Some(n.id.clone()), method.to_owned(), sl));
        }
    }

    for (fn_id_opt, http_method, sl) in handlers {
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
        if let Some(fn_id) = fn_id_opt {
            out.parsed.add_edge(ExtractedEdge::new(
                &ep_id,
                &fn_id,
                RelationshipKind::Triggers,
            ));
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn collect_nextjs_top_level_handlers(
    arena: &UastArena,
    node_id: NodeId,
    src: &str,
    file_path: &str,
    is_pages_api: bool,
    fn_ids_by_name: &FxHashMap<&str, &str>,
    seen_methods: &mut FxHashSet<String>,
    handlers: &mut Vec<(Option<String>, String, u32)>,
) {
    let Some(node) = arena.get(node_id) else {
        return;
    };
    let (sl, _) = node.span.start_pos_1based();
    match &node.payload {
        NodePayload::FunctionDeclaration { name, .. } => {
            let fn_name = arena.slice_trimmed(*name, src);
            if let Some(method) = match_nextjs_handler_verb(fn_name, is_pages_api)
                && seen_methods.insert(method.to_owned())
            {
                let fn_id = fn_ids_by_name
                    .get(fn_name)
                    .map(|s| (*s).to_owned())
                    .unwrap_or_else(|| ids::function_id(file_path, fn_name));
                handlers.push((Some(fn_id), method.to_owned(), sl.max(1)));
            }
        }
        NodePayload::VariableDeclaration { name, .. } => {
            let vname = arena.slice_trimmed(*name, src);
            if let Some(method) = match_nextjs_handler_verb(vname, is_pages_api)
                && seen_methods.insert(method.to_owned())
            {
                let fn_id = fn_ids_by_name
                    .get(vname)
                    .map(|s| (*s).to_owned())
                    .unwrap_or_else(|| ids::function_id(file_path, vname));
                handlers.push((Some(fn_id), method.to_owned(), sl.max(1)));
            }
        }
        NodePayload::ImportDeclaration {
            modifiers,
            is_reexport: true,
            specifiers,
            ..
        } => {
            if is_pages_api
                && modifiers.contains(SyntaxModifiers::DEFAULT)
                && seen_methods.insert("API".to_owned())
            {
                handlers.push((None, "API".to_owned(), sl.max(1)));
            }
            for &sid in arena.children_of(*specifiers) {
                if let Some(sn) = arena.get(sid) {
                    match &sn.payload {
                        NodePayload::FunctionDeclaration { .. }
                        | NodePayload::VariableDeclaration { .. }
                        | NodePayload::SyntaxList { .. } => {
                            collect_nextjs_top_level_handlers(
                                arena,
                                sid,
                                src,
                                file_path,
                                is_pages_api,
                                fn_ids_by_name,
                                seen_methods,
                                handlers,
                            );
                        }
                        NodePayload::IdentifierExpression { name, .. } => {
                            let sname = arena.slice_trimmed(*name, src);
                            if let Some(method) = match_nextjs_handler_verb(sname, is_pages_api)
                                && seen_methods.insert(method.to_owned())
                            {
                                let fn_id = fn_ids_by_name.get(sname).map(|s| (*s).to_owned());
                                handlers.push((fn_id, method.to_owned(), sl.max(1)));
                            }
                        }
                        _ => {
                            let raw = sn.span.slice().as_trimmed(src);
                            let exported = raw
                                .rsplit_once(" as ")
                                .map(|(_, alias)| alias.trim())
                                .unwrap_or(raw);
                            if let Some(method) = match_nextjs_handler_verb(exported, is_pages_api)
                                && seen_methods.insert(method.to_owned())
                            {
                                let fn_id = fn_ids_by_name.get(exported).map(|s| (*s).to_owned());
                                handlers.push((fn_id, method.to_owned(), sl.max(1)));
                            }
                        }
                    }
                }
            }
        }
        NodePayload::SyntaxList { items, .. } => {
            for &item_id in arena.children_of(*items) {
                collect_nextjs_top_level_handlers(
                    arena,
                    item_id,
                    src,
                    file_path,
                    is_pages_api,
                    fn_ids_by_name,
                    seen_methods,
                    handlers,
                );
            }
        }
        _ => {}
    }
}

fn match_nextjs_handler_verb(name: &str, is_pages_api: bool) -> Option<&'static str> {
    match name {
        "GET" => Some("GET"),
        "POST" => Some("POST"),
        "PUT" => Some("PUT"),
        "DELETE" => Some("DELETE"),
        "PATCH" => Some("PATCH"),
        "HEAD" => Some("HEAD"),
        "OPTIONS" => Some("OPTIONS"),
        s if is_pages_api && s.eq_ignore_ascii_case("handler") => Some("API"),
        _ => None,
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

fn extract_nextjs_route_from_path(file_path: &str) -> Option<(String, bool)> {
    let norm = file_path.replace('\\', "/");
    let norm = norm.trim_start_matches("./");
    let lower = norm.to_ascii_lowercase();

    let app_rest = if lower.starts_with("app/") {
        Some(&norm[4..])
    } else {
        lower.find("/app/").map(|idx| &norm[idx + 5..])
    };
    if let Some(rest) = app_rest {
        let fname = rest.rsplit('/').next().unwrap_or(rest).to_ascii_lowercase();
        if matches!(
            fname.as_str(),
            "route.ts" | "route.tsx" | "route.js" | "route.jsx" | "route.mts" | "route.mjs"
        ) {
            let dir = rest.rsplit_once('/').map(|(d, _)| d).unwrap_or("");
            let segs: Vec<&str> = dir
                .split('/')
                .filter(|s| {
                    !s.is_empty()
                        && !(s.starts_with('(') && s.ends_with(')'))
                        && !s.starts_with('@')
                })
                .collect();
            return Some((format!("/{}", segs.join("/")), false));
        }
    }

    let pages_rest = if lower.starts_with("pages/api/") {
        Some(&norm[6..])
    } else {
        lower.find("/pages/api/").map(|idx| &norm[idx + 7..])
    };
    if let Some(rest) = pages_rest {
        let without_ext = rest.rsplit_once('.').map(|(p, _)| p).unwrap_or(rest);
        let cleaned = without_ext
            .strip_suffix("/index")
            .unwrap_or(without_ext);
        return Some((format!("/{cleaned}"), true));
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

fn extract_obj_prop_string(args: &[crate::CallArg<'_>], prop: &str) -> Option<String> {
    let raw = args.first()?.raw.trim();
    if !raw.starts_with('{') {
        return None;
    }
    let bytes = raw.as_bytes();
    let prop_bytes = prop.as_bytes();
    let mut i = 0;
    while i + prop_bytes.len() < bytes.len() {
        if bytes[i..].starts_with(prop_bytes) {
            let before_ok = i == 0
                || (!bytes[i - 1].is_ascii_alphanumeric() && bytes[i - 1] != b'_');
            let after_idx = i + prop_bytes.len();
            if before_ok
                && let Some(tail) = raw.get(after_idx..)
            {
                let rest = tail.trim_start();
                if let Some(after_colon) = rest.strip_prefix(':') {
                    let val = after_colon.trim_start();
                    let quote = val.as_bytes().first().copied();
                    if matches!(quote, Some(b'\'' | b'"' | b'`')) {
                        let q = quote.unwrap() as char;
                        if let Some(end) = val[1..].find(q) {
                            let s = val[1..1 + end].trim();
                            if !s.is_empty() {
                                return Some(s.to_owned());
                            }
                        }
                    }
                }
            }
        }
        i += 1;
    }
    None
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
    let chars: Vec<char> = s.chars().collect();
    let mut out = String::with_capacity(s.len() + 4);
    for (idx, &ch) in chars.iter().enumerate() {
        if ch.is_ascii_uppercase() {
            if idx > 0 {
                let prev_lower = chars[idx - 1].is_ascii_lowercase() || chars[idx - 1].is_ascii_digit();
                let next_lower = chars.get(idx + 1).is_some_and(|c| c.is_ascii_lowercase());
                if prev_lower || (chars[idx - 1].is_ascii_uppercase() && next_lower) {
                    out.push('_');
                }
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
    use ce_uast::{FunctionSyntaxKind, NodeRange, SourceSlice, TextSpan};

    fn slice_for(src: &str, needle: &str) -> SourceSlice {
        let start = src.find(needle).expect("needle in src");
        SourceSlice::new(start, start + needle.len())
    }

    #[test]
    fn extracts_nextjs_app_router_endpoints_with_route_groups_and_no_leading_slash() {
        let src = "export async function GET(req) {}\nexport const POST = async (req) => {};\n";
        let mut arena = UastArena::with_capacity(16);

        let get_fn = arena.alloc(
            TextSpan {
                start_byte: 0,
                end_byte: 33,
                start_line: 0,
                start_col: 0,
                end_line: 0,
                end_col: 33,
            },
            NodePayload::FunctionDeclaration {
                kind: FunctionSyntaxKind::Function,
                name: slice_for(src, "GET"),
                receiver_type: SourceSlice::EMPTY,
                modifiers: SyntaxModifiers::ASYNC,
                annotations: NodeRange::EMPTY,
                parameters: NodeRange::EMPTY,
                return_type: None,
                body: None,
            },
        );
        let post_var = arena.alloc(
            TextSpan {
                start_byte: 34,
                end_byte: 72,
                start_line: 1,
                start_col: 0,
                end_line: 1,
                end_col: 38,
            },
            NodePayload::VariableDeclaration {
                name: slice_for(src, "POST"),
                modifiers: SyntaxModifiers::PUBLIC,
                is_global: true,
                type_ref: None,
                initializer: None,
            },
        );
        let kids = arena.push_children(&[get_fn, post_var]);
        let root = arena.alloc(TextSpan::EMPTY, NodePayload::Document { children: kids });

        let rel_path = "app/(ee)/api/ai/chat/[chatId]/route.ts";
        let mut ctx = SemanticFileContext::new(rel_path, src);
        ctx.project_name = Some("papermark");
        let mut out = UastExtractOutput {
            parsed: crate::ParsedFile::new(rel_path, "typescript"),
            imports: Vec::new(),
            semantics: crate::FileSemantics::default(),
            is_test: false,
            file_namespace: None,
            first_top_level_stmt_line: None,
        };

        apply_ts_uast_semantics(&arena, root, &ctx, &mut out);

        let eps: Vec<&str> = out
            .parsed
            .nodes
            .iter()
            .filter(|n| n.kind == NodeKind::Endpoint)
            .map(|n| n.name.as_str())
            .collect();
        assert!(
            eps.contains(&"GET:/api/ai/chat/[chatId]"),
            "expected GET:/api/ai/chat/[chatId], got {eps:?}"
        );
        assert!(
            eps.contains(&"POST:/api/ai/chat/[chatId]"),
            "expected POST:/api/ai/chat/[chatId], got {eps:?}"
        );
    }

    #[test]
    fn extract_nextjs_route_handles_app_and_pages_api_variants() {
        assert_eq!(
            extract_nextjs_route_from_path("app/api/links/route.ts"),
            Some(("/api/links".to_owned(), false))
        );
        assert_eq!(
            extract_nextjs_route_from_path("src/app/(marketing)/blog/[slug]/route.tsx"),
            Some(("/blog/[slug]".to_owned(), false))
        );
        assert_eq!(
            extract_nextjs_route_from_path("app/route.ts"),
            Some(("/".to_owned(), false))
        );
        assert_eq!(
            extract_nextjs_route_from_path("pages/api/auth/[...nextauth].ts"),
            Some(("/api/auth/[...nextauth]".to_owned(), true))
        );
        assert_eq!(extract_nextjs_route_from_path("app/api/links/page.tsx"), None);
    }

    #[test]
    fn extract_obj_prop_string_handles_multibyte_utf8_without_panicking() {
        let arg = crate::CallArg {
            raw: "{ comment: 'Таблица настроек — тест', name: 'users_table' }",
            string_value: None,
            is_numeric: false,
        };
        assert_eq!(
            extract_obj_prop_string(&[arg], "name"),
            Some("users_table".to_owned())
        );
    }

    #[test]
    fn extracts_jest_suite_and_test_functions_from_uast() {
        use ce_uast::{CallSyntaxKind, CallValueSemantics, TextSpan};

        let src = "describe('Awilix', () => { it('resolves singleton', () => { createContainer(); }); });";
        let mut arena = UastArena::with_capacity(16);
        let inner_call = arena.alloc(
            TextSpan::EMPTY,
            NodePayload::CallExpression {
                kind: CallSyntaxKind::Function,
                semantics: CallValueSemantics::None,
                callee: None,
                receiver: ce_uast::SourceSlice::EMPTY,
                method: slice_for(src, "createContainer"),
                arguments: ce_uast::NodeRange::EMPTY,
            },
        );
        let it_cb = arena.alloc(
            TextSpan::EMPTY,
            NodePayload::LambdaExpression {
                name: ce_uast::SourceSlice::EMPTY,
                is_async: false,
                parameters: ce_uast::NodeRange::EMPTY,
                body: Some(inner_call),
            },
        );
        let it_title = arena.alloc(
            TextSpan::EMPTY,
            NodePayload::LiteralExpression {
                kind: LiteralSyntaxKind::String,
                value: slice_for(src, "'resolves singleton'"),
            },
        );
        let it_args = arena.push_children(&[it_title, it_cb]);
        let it_call = arena.alloc(
            TextSpan {
                start_byte: 27,
                end_byte: 82,
                start_line: 1,
                start_col: 27,
                end_line: 1,
                end_col: 82,
            },
            NodePayload::CallExpression {
                kind: CallSyntaxKind::Function,
                semantics: CallValueSemantics::None,
                callee: None,
                receiver: ce_uast::SourceSlice::EMPTY,
                method: slice_for(src, "it"),
                arguments: it_args,
            },
        );
        let desc_cb = arena.alloc(
            TextSpan::EMPTY,
            NodePayload::LambdaExpression {
                name: ce_uast::SourceSlice::EMPTY,
                is_async: false,
                parameters: ce_uast::NodeRange::EMPTY,
                body: Some(it_call),
            },
        );
        let desc_title = arena.alloc(
            TextSpan::EMPTY,
            NodePayload::LiteralExpression {
                kind: LiteralSyntaxKind::String,
                value: slice_for(src, "'Awilix'"),
            },
        );
        let desc_args = arena.push_children(&[desc_title, desc_cb]);
        let desc_call = arena.alloc(
            TextSpan {
                start_byte: 0,
                end_byte: src.len() as u32,
                start_line: 0,
                start_col: 0,
                end_line: 1,
                end_col: 86,
            },
            NodePayload::CallExpression {
                kind: CallSyntaxKind::Function,
                semantics: CallValueSemantics::None,
                callee: None,
                receiver: ce_uast::SourceSlice::EMPTY,
                method: slice_for(src, "describe"),
                arguments: desc_args,
            },
        );
        let kids = arena.push_children(&[desc_call]);
        let root = arena.alloc(TextSpan::EMPTY, NodePayload::Document { children: kids });

        let rel_path = "src/__tests__/awilix.test.ts";
        let ctx = SemanticFileContext::new(rel_path, src);
        let mut out = UastExtractOutput {
            parsed: crate::ParsedFile::new(rel_path, "typescript"),
            imports: Vec::new(),
            semantics: crate::FileSemantics::default(),
            is_test: true,
            file_namespace: None,
            first_top_level_stmt_line: None,
        };

        apply_ts_uast_semantics(&arena, root, &ctx, &mut out);

        let fns: Vec<&str> = out
            .parsed
            .nodes
            .iter()
            .filter(|n| n.kind == NodeKind::Function)
            .map(|n| n.name.as_str())
            .collect();
        assert!(
            fns.contains(&"Jest:Suite:Awilix"),
            "expected Jest:Suite:Awilix, got {fns:?}"
        );
        assert!(
            fns.contains(&"Jest:Test:resolves singleton"),
            "expected Jest:Test:resolves singleton, got {fns:?}"
        );
        assert!(
            out.parsed
                .unresolved_refs
                .iter()
                .any(|r| r.kind == RelationshipKind::Calls && r.target_name == "createContainer"),
            "expected test case to record Calls -> createContainer"
        );
    }
}
