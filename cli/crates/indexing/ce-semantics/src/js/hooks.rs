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
#[inline]
fn contains_ascii_ci(haystack: &str, needle_lower: &str) -> bool {
    let hb = haystack.as_bytes();
    let nb = needle_lower.as_bytes();
    if nb.is_empty() {
        return true;
    }
    if hb.len() < nb.len() {
        return false;
    }
    hb.windows(nb.len()).any(|w| w.eq_ignore_ascii_case(nb))
}

#[inline]
fn starts_with_ascii_ci(haystack: &str, prefix_lower: &str) -> bool {
    haystack.len() >= prefix_lower.len()
        && haystack.as_bytes()[..prefix_lower.len()].eq_ignore_ascii_case(prefix_lower.as_bytes())
}

#[derive(Default)]
struct JsImportFlags {
    has_graphql: bool,
    has_bullmq: bool,
    has_event_emitter: bool,
    is_routing_controllers: bool,
    has_sequelize: bool,
    has_typeorm_or_mikro: bool,
    has_knex_cfg: bool,
    is_knex_imported: bool,
    has_drizzle: bool,
    has_angular_router: bool,
    has_angular_http: bool,
    has_pothos: bool,
    has_apollo: bool,
    has_oidc: bool,
    has_express_family: bool,
    has_nest: bool,
    has_pubsub: bool,
    has_rabbit: bool,
    has_axios: bool,
    has_inngest: bool,
    has_bull: bool,
    has_trpc: bool,
    has_remix: bool,
    has_yoga: bool,
    has_temporal: bool,
    has_ai: bool,
}

impl JsImportFlags {
    fn from_imports(imports: &[String], project_packages: &[String]) -> Self {
        let mut f = Self::default();
        for i in imports {
            if contains_ascii_ci(i, "graphql") {
                f.has_graphql = true;
                f.has_apollo = true;
            } else if contains_ascii_ci(i, "@apollo/server") {
                f.has_graphql = true;
            }
            if contains_ascii_ci(i, "bullmq") {
                f.has_bullmq = true;
            }
            if contains_ascii_ci(i, "@nestjs/bull") {
                f.has_bullmq = true;
                if i.eq_ignore_ascii_case("@nestjs/bull") {
                    f.has_bull = true;
                }
            }
            if contains_ascii_ci(i, "@nestjs/event-emitter") || contains_ascii_ci(i, "eventemitter2") {
                f.has_event_emitter = true;
            }
            if contains_ascii_ci(i, "routing-controllers") {
                f.is_routing_controllers = true;
            }
            if i.eq_ignore_ascii_case("sequelize")
                || starts_with_ascii_ci(i, "sequelize/")
                || i.eq_ignore_ascii_case("sequelize-typescript")
                || i.eq_ignore_ascii_case("@nestjs/sequelize")
            {
                f.has_sequelize = true;
            }
            if i.eq_ignore_ascii_case("typeorm")
                || starts_with_ascii_ci(i, "typeorm/")
                || i.eq_ignore_ascii_case("@nestjs/typeorm")
                || starts_with_ascii_ci(i, "@mikro-orm/")
            {
                f.has_typeorm_or_mikro = true;
            }
            if i.eq_ignore_ascii_case("knex") {
                f.has_knex_cfg = true;
                f.is_knex_imported = true;
            } else if starts_with_ascii_ci(i, "knex/") {
                f.has_knex_cfg = true;
            }
            if starts_with_ascii_ci(i, "drizzle-orm") {
                f.has_drizzle = true;
            }
            if contains_ascii_ci(i, "@angular/router") {
                f.has_angular_router = true;
            }
            if i.eq_ignore_ascii_case("@angular/common/http") || i.eq_ignore_ascii_case("@angular/http") {
                f.has_angular_http = true;
            }
            if contains_ascii_ci(i, "@pothos/") {
                f.has_pothos = true;
            }
            if contains_ascii_ci(i, "@apollo/client") || contains_ascii_ci(i, "urql") {
                f.has_apollo = true;
            }
            if contains_ascii_ci(i, "angular-oauth2-oidc") {
                f.has_oidc = true;
            }
            if i.eq_ignore_ascii_case("express")
                || i.eq_ignore_ascii_case("fastify")
                || i.eq_ignore_ascii_case("@koa/router")
                || i.eq_ignore_ascii_case("koa-router")
                || i.eq_ignore_ascii_case("koa")
            {
                f.has_express_family = true;
            }
            if starts_with_ascii_ci(i, "@nestjs/") {
                f.has_nest = true;
            }
            if contains_ascii_ci(i, "pubsub") {
                f.has_pubsub = true;
            }
            if contains_ascii_ci(i, "rabbit")
                || contains_ascii_ci(i, "amqplib")
                || contains_ascii_ci(i, "amqp-connection-manager")
            {
                f.has_rabbit = true;
            }
            if i.eq_ignore_ascii_case("axios") || contains_ascii_ci(i, "@nestjs/axios") {
                f.has_axios = true;
            }
            if i.eq_ignore_ascii_case("inngest") || starts_with_ascii_ci(i, "inngest/") {
                f.has_inngest = true;
            }
            if i.eq_ignore_ascii_case("bull") {
                f.has_bull = true;
            }
            if starts_with_ascii_ci(i, "@trpc/") {
                f.has_trpc = true;
            }
            if starts_with_ascii_ci(i, "@remix-run/") {
                f.has_remix = true;
            }
            if i.eq_ignore_ascii_case("graphql-yoga") {
                f.has_yoga = true;
            }
            if starts_with_ascii_ci(i, "@temporalio/") {
                f.has_temporal = true;
            }
            if i.eq_ignore_ascii_case("ai") || starts_with_ascii_ci(i, "@ai-sdk/") {
                f.has_ai = true;
            }
        }
        for p in project_packages {
            if p.eq_ignore_ascii_case("bullmq")
                || p.eq_ignore_ascii_case("@nestjs/bullmq")
                || p.eq_ignore_ascii_case("@nestjs/bull")
            {
                f.has_bullmq = true;
            }
            if p.eq_ignore_ascii_case("@nestjs/event-emitter") {
                f.has_event_emitter = true;
            }
        }
        f
    }

    #[inline]
    fn has_orm_dialect(&self) -> bool {
        self.has_sequelize || self.has_typeorm_or_mikro || self.has_knex_cfg
    }
}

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

    if out.is_test {
        apply_js_test_case_semantics(arena, root, ctx, &file_id, out, &mut seen_nodes, &mut seen_refs);
        apply_e2e_test_http_calls(ctx, out);
        return;
    }

    apply_e2e_test_http_calls(ctx, out);

    let flags = JsImportFlags::from_imports(&out.imports, ctx.project_packages);
    apply_ts_decorator_semantics(arena, ctx, project_name, &file_id, &flags, out, &mut seen_nodes);
    apply_ts_call_semantics(ctx, project_name, &file_id, out, &mut seen_nodes);
    apply_ts_uast_fused(
        arena,
        root,
        ctx,
        project_name,
        &file_id,
        &flags,
        out,
        &mut seen_nodes,
        &mut seen_refs,
    );
    apply_cloudflare_default_export(arena, root, ctx, project_name, &file_id, out, &mut seen_nodes);
    apply_nextjs_route_handlers(arena, root, ctx, project_name, &file_id, out, &mut seen_nodes);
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

fn map_js_orm_dialect_to_engine(raw: &str) -> Option<&'static str> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "postgres" | "postgresql" | "pg" | "cockroachdb" => Some("PostgreSQL"),
        "mysql" | "mysql2" | "mariadb" => Some("MySQL"),
        "mssql" | "tedious" => Some("SqlServer"),
        "sqlite" | "sqlite3" | "better-sqlite3" | "libsql" => Some("SQLite"),
        "oracle" | "oracledb" => Some("Oracle"),
        _ => None,
    }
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

    let mut suite_spans: Vec<(u32, u32, String)> = Vec::new();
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

            if is_suite {
                suite_spans.push((start_line, end_line, fn_id.clone()));
            } else {
                if let Some((_, _, parent_suite_id)) = suite_spans
                    .iter()
                    .rev()
                    .find(|(s, e, _)| start_line >= *s && end_line <= *e)
                {
                    out.parsed.add_edge(ExtractedEdge::new(
                        parent_suite_id,
                        &fn_id,
                        RelationshipKind::Calls,
                    ));
                }
                // For concrete test cases (`it`/`test`/`specify`), capture direct calls inside
                // the callback so `get_affected_tests` resolves to individual test cases.
                if let Some(cb_id) = callback_node {
                    collect_test_callback_calls(arena, cb_id, src, &fn_id, out, seen_refs);
                }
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
    if imp.eq_ignore_ascii_case("vitest")
        || starts_with_ascii_ci(imp, "vitest/")
        || starts_with_ascii_ci(imp, "@vitest/")
    {
        *has_vitest = true;
    } else if imp.eq_ignore_ascii_case("@playwright/test")
        || starts_with_ascii_ci(imp, "playwright")
    {
        *has_playwright = true;
    } else if imp.eq_ignore_ascii_case("mocha") || starts_with_ascii_ci(imp, "mocha/") {
        *has_mocha = true;
    } else if imp.eq_ignore_ascii_case("cypress") || starts_with_ascii_ci(imp, "cypress/") {
        *has_cypress = true;
    } else if imp.eq_ignore_ascii_case("@jest/globals") || imp.eq_ignore_ascii_case("jest") {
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

    let (root_id, rest_recv) = if receiver.is_empty() {
        (method, None)
    } else {
        match receiver.split_once('.') {
            Some((root, rest)) => (root, Some(rest)),
            None => (receiver, None),
        }
    };

    // Fast path: bail immediately on non-test roots before scanning modifiers.
    let (base_is_suite, base_fw_hint) = match root_id {
        "describe" | "suite" | "fdescribe" | "xdescribe" => (true, None),
        "context" => (true, Some("Mocha")),
        "it" | "test" | "fit" | "xit" => (false, None),
        "specify" => (false, Some("Mocha")),
        _ => return None,
    };

    if receiver.is_empty() {
        return Some((base_is_suite, false, base_fw_hint));
    }

    let mut mods = rest_recv
        .into_iter()
        .flat_map(|r| r.split('.'))
        .chain((!method.is_empty()).then_some(method));

    let first_mod = mods.next();
    // Playwright `test.describe(...)` / `test.describe.only(...)`
    if root_id == "test" && first_mod == Some("describe") {
        if mods.all(is_valid_test_modifier) {
            return Some((true, false, Some("Playwright")));
        }
        return None;
    }

    let mut is_todo = false;
    for m in first_mod.into_iter().chain(mods) {
        if !is_valid_test_modifier(m) {
            return None;
        }
        if m == "todo" {
            is_todo = true;
        }
    }

    Some((base_is_suite, is_todo, base_fw_hint))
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
    arena: &UastArena,
    ctx: &SemanticFileContext<'a>,
    project_name: &str,
    file_id: &str,
    flags: &JsImportFlags,
    out: &mut UastExtractOutput<'a>,
    seen_nodes: &mut FxHashSet<String>,
) {
    let decorators = &out.semantics.decorators;
    if decorators.is_empty() {
        return;
    }

    let needs_fn_sigs = decorators.iter().any(|d| {
        matches!(
            short_name(d.name),
            "Get"
                | "Post"
                | "Put"
                | "Delete"
                | "Patch"
                | "All"
                | "Head"
                | "Options"
                | "Query"
                | "Mutation"
                | "Subscription"
                | "GrpcMethod"
                | "GrpcStreamMethod"
        )
    });
    let fn_signatures = if needs_fn_sigs {
        collect_ts_fn_payload_signatures(arena, ctx.source)
    } else {
        FxHashMap::default()
    };

    let has_graphql = flags.has_graphql;
    let has_bullmq = flags.has_bullmq;
    let has_event_emitter = flags.has_event_emitter;
    let is_routing_controllers = flags.is_routing_controllers;

    let mut class_prefixes: FxHashMap<&str, String> = FxHashMap::default();
    let mut class_versions: FxHashMap<&str, String> = FxHashMap::default();
    let mut method_versions: FxHashMap<&str, String> = FxHashMap::default();
    let mut class_roles: FxHashMap<&str, Vec<String>> = FxHashMap::default();
    let mut method_roles: FxHashMap<&str, Vec<String>> = FxHashMap::default();
    let mut class_public: FxHashSet<&str> = FxHashSet::default();
    let mut method_public: FxHashSet<&str> = FxHashSet::default();
    let mut fallback_prefix: Option<String> = None;
    let mut fallback_version: Option<String> = None;

    for dec in decorators {
        let short = short_name(dec.name);
        if matches!(short, "Controller" | "JsonController") {
            let ctrl_path = first_string_arg(&dec.args)
                .or_else(|| extract_obj_prop_string(&dec.args, "path"))
                .or_else(|| extract_ident_or_template_arg(&dec.args));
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
        } else if short == "Roles" {
            let roles: Vec<String> = dec
                .args
                .iter()
                .filter_map(|a| {
                    a.string_value
                        .clone()
                        .or_else(|| {
                            let r = a.raw.trim();
                            is_valid_ts_ident_path(r).then(|| r.to_owned())
                        })
                })
                .filter(|s| !s.is_empty())
                .collect();
            if !roles.is_empty() && !dec.target_id.is_empty() {
                let entry = if dec.is_type_level {
                    class_roles.entry(dec.target_id.as_str()).or_default()
                } else {
                    method_roles.entry(dec.target_id.as_str()).or_default()
                };
                for r in roles {
                    if !entry.contains(&r) {
                        entry.push(r);
                    }
                }
            }
        } else if matches!(short, "Public" | "AllowAnonymous" | "AllowAny") {
            if !dec.target_id.is_empty() {
                if dec.is_type_level {
                    class_public.insert(dec.target_id.as_str());
                } else {
                    method_public.insert(dec.target_id.as_str());
                }
            }
        } else if short == "Version"
            && let Some(v) = first_string_arg(&dec.args)
                .or_else(|| first_array_string_arg(&dec.args))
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
        } else if short == "Component"
            && dec.is_type_level
            && !dec.target_id.is_empty()
            && let Some(tpl) = extract_obj_prop_string(&dec.args, "templateUrl")
        {
            out.parsed.add_unresolved(
                UnresolvedRef::new(&dec.target_id, tpl, RelationshipKind::DependsOn)
                    .with_line(dec.line),
            );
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
                let method_route = first_string_arg(&dec.args)
                    .or_else(|| extract_ident_or_template_arg(&dec.args))
                    .unwrap_or_default();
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
                    let (req_type, resp_type) =
                        lookup_ts_fn_payload(&fn_signatures, &dec.target_name, dec.line);
                    let mut ep_node = ExtractedNode::new(
                        &ep_id,
                        NodeKind::Endpoint,
                        format!("{http_method}:{route}"),
                    )
                    .with_path(ctx.file_path)
                    .with_file_path(ctx.file_path)
                    .with_prop("http_method", json!(http_method))
                    .with_prop("route", json!(route))
                    .with_prop("framework", json!(route_framework))
                    .with_prop("handler", json!(dec.target_name))
                    .with_line_range(dec.line, dec.line);
                    if let Some(req) = req_type {
                        ep_node = ep_node.with_prop("request_type", json!(req));
                    }
                    if let Some(resp) = resp_type {
                        ep_node = ep_node.with_prop("response_type", json!(resp));
                    }

                    let roles = method_roles
                        .get(dec.target_id.as_str())
                        .or_else(|| class_roles.get(dec.owner_id.as_str()));
                    if let Some(r) = roles
                        && !r.is_empty()
                    {
                        ep_node = ep_node.with_prop("required_roles", json!(r.join(",")));
                    } else if method_public.contains(dec.target_id.as_str())
                        || class_public.contains(dec.owner_id.as_str())
                    {
                        ep_node = ep_node.with_prop("is_anonymous", json!(true));
                    }
                    out.parsed.add_node(ep_node);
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
                let (req_type, resp_type) =
                    lookup_ts_fn_payload(&fn_signatures, &dec.target_name, dec.line);
                if seen_nodes.insert(ep_id.clone()) {
                    let mut ep_node =
                        ExtractedNode::new(&ep_id, NodeKind::Endpoint, format!("{op} {route}"))
                            .with_path(ctx.file_path)
                            .with_file_path(ctx.file_path)
                            .with_prop("http_method", json!(op))
                            .with_prop("protocol", json!("GraphQL"))
                            .with_prop("route", json!(route))
                            .with_prop("framework", json!("nestjs-graphql"))
                            .with_prop("handler", json!(dec.target_name))
                            .with_line_range(dec.line, dec.line);
                    if let Some(req) = req_type {
                        ep_node = ep_node.with_prop("request_type", json!(req));
                    }
                    if let Some(resp) = resp_type {
                        ep_node = ep_node.with_prop("response_type", json!(resp));
                    }
                    out.parsed.add_node(ep_node);
                }
                out.parsed
                    .add_edge(ExtractedEdge::new(file_id, &ep_id, RelationshipKind::Exposes));
                if !dec.target_id.is_empty() {
                    out.parsed.add_edge(ExtractedEdge::new(
                        &ep_id,
                        &dec.target_id,
                        RelationshipKind::ExposedBy,
                    ));
                }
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
                let (req_type, resp_type) =
                    lookup_ts_fn_payload(&fn_signatures, &dec.target_name, dec.line);
                if seen_nodes.insert(ep_id.clone()) {
                    let mut ep_node =
                        ExtractedNode::new(&ep_id, NodeKind::Endpoint, format!("RPC {route}"))
                            .with_path(ctx.file_path)
                            .with_file_path(ctx.file_path)
                            .with_prop("http_method", json!("RPC"))
                            .with_prop("protocol", json!("gRPC"))
                            .with_prop("route", json!(route))
                            .with_prop("framework", json!("nestjs-grpc"))
                            .with_prop("handler", json!(dec.target_name))
                            .with_line_range(dec.line, dec.line);
                    if let Some(req) = req_type {
                        ep_node = ep_node.with_prop("request_type", json!(req));
                    }
                    if let Some(resp) = resp_type {
                        ep_node = ep_node.with_prop("response_type", json!(resp));
                    }
                    out.parsed.add_node(ep_node);
                }
                out.parsed
                    .add_edge(ExtractedEdge::new(file_id, &ep_id, RelationshipKind::Exposes));
                if !dec.target_id.is_empty() {
                    out.parsed.add_edge(ExtractedEdge::new(
                        &ep_id,
                        &dec.target_id,
                        RelationshipKind::ExposedBy,
                    ));
                }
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
            "Processor" if has_bullmq => {
                let queue_spec = first_string_arg(&dec.args)
                    .map(|s| (s, false))
                    .or_else(|| extract_obj_prop_string(&dec.args, "queueName").map(|s| (s, false)))
                    .or_else(|| extract_obj_prop_raw(&dec.args, "queueName").map(|s| (s, true)))
                    .or_else(|| {
                        dec.args.first().and_then(|a| {
                            let r = a.raw.trim();
                            is_valid_ts_ident_path(r).then(|| (r.to_owned(), true))
                        })
                    });
                if let Some((queue_target, is_symbolic)) = queue_spec {
                    let tid = ids::topic_id("bullmq", &queue_target);
                    if seen_nodes.insert(tid.clone()) {
                        let mut tn = ExtractedNode::new(&tid, NodeKind::Topic, &queue_target)
                            .with_path(ctx.file_path)
                            .with_file_path(ctx.file_path)
                            .with_line_range(dec.line, dec.line)
                            .with_prop("broker", json!("bullmq"))
                            .with_prop("channel", json!(queue_target));
                        if is_symbolic {
                            tn = tn.with_prop("target_kind", json!("symbol_expr"));
                        }
                        out.parsed.add_node(tn);
                    }
                    let sub_src = if !dec.target_id.is_empty() {
                        dec.target_id.as_str()
                    } else {
                        file_id
                    };
                    out.parsed.add_edge(
                        ExtractedEdge::new(sub_src, &tid, RelationshipKind::SubscribesTo)
                            .with_prop("line", json!(dec.line)),
                    );
                }
            }
            "OnQueueEvent" | "OnWorkerEvent" if has_bullmq => {
                let ev_spec = first_string_arg(&dec.args)
                    .map(|s| (s, false))
                    .or_else(|| {
                        dec.args.first().and_then(|a| {
                            let r = a.raw.trim();
                            is_valid_ts_ident_path(r).then(|| (r.to_owned(), true))
                        })
                    });
                if let Some((topic_target, is_sym)) = ev_spec {
                    let tid = ids::topic_id("bullmq", &topic_target);
                    if seen_nodes.insert(tid.clone()) {
                        let mut tn = ExtractedNode::new(&tid, NodeKind::Topic, &topic_target)
                            .with_path(ctx.file_path)
                            .with_file_path(ctx.file_path)
                            .with_line_range(dec.line, dec.line)
                            .with_prop("broker", json!("bullmq"))
                            .with_prop("channel", json!(topic_target));
                        if is_sym {
                            tn = tn.with_prop("target_kind", json!("symbol_expr"));
                        }
                        out.parsed.add_node(tn);
                    }
                    let sub_src = if !dec.target_id.is_empty() {
                        dec.target_id.as_str()
                    } else {
                        file_id
                    };
                    out.parsed.add_edge(
                        ExtractedEdge::new(sub_src, &tid, RelationshipKind::SubscribesTo)
                            .with_prop("line", json!(dec.line)),
                    );
                }
            }
            "OnEvent" if has_event_emitter => {
                let ev_spec = first_string_arg(&dec.args)
                    .map(|s| (s, false))
                    .or_else(|| {
                        dec.args.first().and_then(|a| {
                            let r = a.raw.trim();
                            is_valid_ts_ident_path(r).then(|| (r.to_owned(), true))
                        })
                    });
                if let Some((topic_target, is_sym)) = ev_spec {
                    let tid = ids::topic_id("event-emitter", &topic_target);
                    if seen_nodes.insert(tid.clone()) {
                        let mut tn = ExtractedNode::new(&tid, NodeKind::Topic, &topic_target)
                            .with_path(ctx.file_path)
                            .with_file_path(ctx.file_path)
                            .with_line_range(dec.line, dec.line)
                            .with_prop("broker", json!("event-emitter"))
                            .with_prop("channel", json!(topic_target));
                        if is_sym {
                            tn = tn.with_prop("target_kind", json!("symbol_expr"));
                        }
                        out.parsed.add_node(tn);
                    }
                    let sub_src = if !dec.target_id.is_empty() {
                        dec.target_id.as_str()
                    } else {
                        file_id
                    };
                    out.parsed.add_edge(
                        ExtractedEdge::new(sub_src, &tid, RelationshipKind::SubscribesTo)
                            .with_prop("line", json!(dec.line)),
                    );
                }
            }
            _ => {}
        }
    }
}

type TsFnPayloadMap = FxHashMap<String, Vec<(u32, u32, Option<String>, Option<String>)>>;

fn collect_ts_fn_payload_signatures(arena: &UastArena, source: &str) -> TsFnPayloadMap {
    let mut map: TsFnPayloadMap = FxHashMap::default();
    for node in &arena.nodes {
        let NodePayload::FunctionDeclaration {
            name,
            parameters,
            return_type,
            ..
        } = &node.payload
        else {
            continue;
        };
        let fn_name = arena.slice_trimmed(*name, source);
        if fn_name.is_empty() {
            continue;
        }
        let req_type = extract_ts_request_type(arena, *parameters, source);
        let resp_type = return_type.and_then(|rt| extract_ts_response_type(arena, rt, source));
        if req_type.is_none() && resp_type.is_none() {
            continue;
        }
        let (sl, el) = node.span.line_range_1based();
        map.entry(fn_name.to_owned())
            .or_default()
            .push((sl, el, req_type, resp_type));
    }
    map
}

fn lookup_ts_fn_payload(
    map: &TsFnPayloadMap,
    fn_name: &str,
    dec_line: u32,
) -> (Option<String>, Option<String>) {
    let Some(cands) = map.get(fn_name) else {
        return (None, None);
    };
    let best = cands
        .iter()
        .min_by_key(|(sl, el, _, _)| {
            if dec_line >= *sl && dec_line <= *el {
                0
            } else if *sl >= dec_line {
                sl.saturating_sub(dec_line) + 1
            } else {
                dec_line.saturating_sub(*sl) + 100
            }
        });
    match best {
        Some((_, _, req, resp)) => (req.clone(), resp.clone()),
        None => (None, None),
    }
}

fn extract_ts_request_type(
    arena: &UastArena,
    parameters: ce_uast::NodeRange,
    source: &str,
) -> Option<String> {
    let mut first_dto_cand: Option<String> = None;
    let mut first_typed_cand: Option<String> = None;
    for &pid in arena.children_of(parameters) {
        let Some(pnode) = arena.get(pid) else {
            continue;
        };
        let NodePayload::ParameterDeclaration {
            type_ref: Some(tr_id),
            annotations,
            ..
        } = &pnode.payload
        else {
            continue;
        };
        let Some(ty_str) = format_uast_type_ref(arena, *tr_id, source, false) else {
            continue;
        };
        if is_ts_framework_or_ignored_param_type(&ty_str) {
            continue;
        }
        let is_body_or_payload = arena.children_of(*annotations).iter().any(|&aid| {
            arena.get(aid).is_some_and(|an| {
                if let NodePayload::Annotation { name, .. } = &an.payload {
                    let s = short_name(arena.slice_trimmed(*name, source));
                    matches!(s, "Body" | "Payload" | "Args" | "Input" | "MessageBody")
                } else {
                    false
                }
            })
        });
        if is_body_or_payload {
            return Some(ty_str);
        }
        if first_typed_cand.is_none() {
            first_typed_cand = Some(ty_str.clone());
        }
        if first_dto_cand.is_none() && !is_ts_primitive_type(&ty_str) {
            first_dto_cand = Some(ty_str);
        }
    }
    first_dto_cand.or(first_typed_cand)
}

fn extract_ts_response_type(arena: &UastArena, tr_id: NodeId, source: &str) -> Option<String> {
    let ty = format_uast_type_ref(arena, tr_id, source, true)?;
    if matches!(
        ty.as_str(),
        "void" | "undefined" | "never" | "any" | "unknown" | "Promise" | "Observable"
    ) {
        None
    } else {
        Some(ty)
    }
}

fn format_uast_type_ref(
    arena: &UastArena,
    tr_id: NodeId,
    source: &str,
    unwrap_async: bool,
) -> Option<String> {
    let node = arena.get(tr_id)?;
    let NodePayload::TypeReference {
        kind,
        name,
        type_args,
    } = &node.payload
    else {
        let raw = arena.slice_trimmed(node.span.slice(), source);
        return (!raw.is_empty()).then(|| raw.to_owned());
    };
    let base = arena.slice_trimmed(*name, source);
    let args = arena.children_of(*type_args);
    if unwrap_async
        && *kind == ce_uast::TypeRefKind::Generic
        && matches!(
            short_name(base),
            "Promise" | "Observable" | "AsyncIterable" | "Task" | "ValueTask"
        )
        && let Some(&inner) = args.first()
    {
        return format_uast_type_ref(arena, inner, source, true);
    }
    if base.is_empty() {
        return None;
    }
    if *kind == ce_uast::TypeRefKind::Generic && !args.is_empty() {
        let rendered: Vec<String> = args
            .iter()
            .filter_map(|&aid| format_uast_type_ref(arena, aid, source, unwrap_async))
            .collect();
        if !rendered.is_empty() {
            return Some(format!("{base}<{}>", rendered.join(", ")));
        }
    }
    Some(base.to_owned())
}

fn is_ts_framework_or_ignored_param_type(ty: &str) -> bool {
    matches!(
        short_name(ty),
        "ExecutionContext"
            | "ArgumentsHost"
            | "Request"
            | "Response"
            | "Req"
            | "Res"
            | "NextFunction"
            | "Metadata"
            | "ServerUnaryCall"
            | "ServerReadableStream"
            | "ServerWritableStream"
            | "ServerDuplexStream"
            | "Context"
    )
}

fn is_ts_primitive_type(ty: &str) -> bool {
    matches!(
        ty,
        "string" | "number" | "boolean" | "any" | "unknown" | "void" | "never" | "object" | "null" | "undefined"
    )
}

fn apply_e2e_test_http_calls<'a>(
    ctx: &SemanticFileContext<'a>,
    out: &mut UastExtractOutput<'a>,
) {
    for call in &out.semantics.calls {
        let is_e2e_nav = (call.receiver == "cy" && matches!(call.method, "visit" | "request" | "intercept"))
            || (call.receiver == "page" && call.method == "goto")
            || (call.receiver == "request"
                && matches!(call.method, "get" | "post" | "put" | "delete" | "patch"));
        if !is_e2e_nav {
            continue;
        }
        let url_opt = call
            .args
            .iter()
            .filter_map(|a| a.string_value.as_deref())
            .find(|s| s.starts_with("http://") || s.starts_with("https://"));
        if let Some(url) = url_opt {
            let verb = if call.method.eq_ignore_ascii_case("request") {
                call.args
                    .first()
                    .and_then(|a| a.string_value.as_deref())
                    .filter(|s| {
                        matches!(
                            s.to_ascii_uppercase().as_str(),
                            "GET" | "POST" | "PUT" | "DELETE" | "PATCH"
                        )
                    })
                    .unwrap_or("GET")
            } else if matches!(call.method, "visit" | "goto") {
                "GET"
            } else {
                call.method
            };
            emit_external_service_call_with_props(
                &mut out.parsed,
                ctx.file_path,
                &call.enclosing_id,
                url,
                &verb.to_ascii_uppercase(),
                url,
                call.line,
                None,
            );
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
        } else if matches!(call.method, "createRoot" | "hydrateRoot")
            || (call.method == "render" && call.receiver.contains("ReactDOM"))
        {
            let eid = ids::entrypoint_id(project_name, "React", "Root");
            if seen_nodes.insert(eid.clone()) {
                out.parsed.add_node(
                    ExtractedNode::new(&eid, NodeKind::EntryPoint, "Root")
                        .with_path(ctx.file_path)
                        .with_file_path(ctx.file_path)
                        .with_prop("entrypoint_kind", json!("react_root"))
                        .with_prop("framework", json!("react"))
                        .with_line_range(call.line, call.line),
                );
            }
            out.parsed.add_edge(ExtractedEdge::new(
                file_id,
                &eid,
                RelationshipKind::HasEntrypoint,
            ));
        } else if call.method == "createApp" {
            let eid = ids::entrypoint_id(project_name, "Vue", "Root");
            if seen_nodes.insert(eid.clone()) {
                out.parsed.add_node(
                    ExtractedNode::new(&eid, NodeKind::EntryPoint, "Root")
                        .with_path(ctx.file_path)
                        .with_file_path(ctx.file_path)
                        .with_prop("entrypoint_kind", json!("vue_root"))
                        .with_prop("framework", json!("vue"))
                        .with_line_range(call.line, call.line),
                );
            }
            out.parsed.add_edge(ExtractedEdge::new(
                file_id,
                &eid,
                RelationshipKind::HasEntrypoint,
            ));
        } else if matches!(call.method, "bootstrapApplication" | "bootstrapModule") {
            let eid = ids::entrypoint_id(project_name, "Angular", "Bootstrap");
            if seen_nodes.insert(eid.clone()) {
                out.parsed.add_node(
                    ExtractedNode::new(&eid, NodeKind::EntryPoint, "Bootstrap")
                        .with_path(ctx.file_path)
                        .with_file_path(ctx.file_path)
                        .with_prop("entrypoint_kind", json!("angular_bootstrap"))
                        .with_prop("framework", json!("angular"))
                        .with_line_range(call.line, call.line),
                );
            }
            out.parsed.add_edge(ExtractedEdge::new(
                file_id,
                &eid,
                RelationshipKind::HasEntrypoint,
            ));
        } else if call.method == "mount"
            && !call.receiver.starts_with("createApp")
            && out.imports.iter().any(|i| {
                let l = i.to_ascii_lowercase();
                l == "svelte"
                    || l.starts_with("svelte/")
                    || l == "solid-js/web"
                    || l == "preact"
            })
        {
            let eid = ids::entrypoint_id(project_name, "Frontend", "Mount");
            if seen_nodes.insert(eid.clone()) {
                out.parsed.add_node(
                    ExtractedNode::new(&eid, NodeKind::EntryPoint, "Mount")
                        .with_path(ctx.file_path)
                        .with_file_path(ctx.file_path)
                        .with_prop("entrypoint_kind", json!("frontend_mount"))
                        .with_line_range(call.line, call.line),
                );
            }
            out.parsed.add_edge(ExtractedEdge::new(
                file_id,
                &eid,
                RelationshipKind::HasEntrypoint,
            ));
        } else if call.method == "defineConfig" {
            let file_lower = ctx.file_path.replace('\\', "/").to_ascii_lowercase();
            let base = file_lower.rsplit('/').next().unwrap_or(&file_lower);
            let is_vite = base.starts_with("vite.config.")
                || out.imports.iter().any(|i| {
                    let l = i.trim().to_ascii_lowercase();
                    l == "vite" || l.starts_with("vite/")
                });
            let is_vite_lib = is_vite
                && (out
                    .imports
                    .iter()
                    .any(|i| i.trim().eq_ignore_ascii_case("vite-plugin-dts"))
                    || ctx.source.contains("lib:")
                    || ctx.source.contains("\"lib\":")
                    || ctx.source.contains("'lib':")
                    || ctx.source.contains("build.lib"));
            let ep_kind = if is_vite && !is_vite_lib {
                "vite_config"
            } else {
                "build_config"
            };
            let eid = ids::entrypoint_id(project_name, "Build", "Config");
            if seen_nodes.insert(eid.clone()) {
                let mut node = ExtractedNode::new(&eid, NodeKind::EntryPoint, "Config")
                    .with_path(ctx.file_path)
                    .with_file_path(ctx.file_path)
                    .with_prop("entrypoint_kind", json!(ep_kind))
                    .with_line_range(call.line, call.line);
                if is_vite {
                    node = node.with_prop("framework", json!("vite"));
                }
                out.parsed.add_node(node);
            }
            out.parsed.add_edge(ExtractedEdge::new(
                file_id,
                &eid,
                RelationshipKind::HasEntrypoint,
            ));
        } else if matches!(call.method, "insert")
            && (call.receiver.to_ascii_lowercase().contains("clickhouse")
                || out
                    .imports
                    .iter()
                    .any(|i| i.to_ascii_lowercase().contains("clickhouse")))
            && let Some(tbl) = extract_obj_prop_string(&call.args, "table")
        {
            let tid = ids::table_id(&tbl);
            if seen_nodes.insert(tid.clone()) {
                out.parsed.add_node(
                    ExtractedNode::new(&tid, NodeKind::Table, &tbl)
                        .with_path(ctx.file_path)
                        .with_file_path(ctx.file_path)
                        .with_line_range(call.line, call.line),
                );
            }
            let qname = format!("INSERT Query: INSERT INTO {tbl}");
            let qid = ids::symbol_id(
                ctx.file_path,
                NodeKind::Query,
                &format!("clickhouse_insert_{tbl}_{}", call.line),
            );
            if seen_nodes.insert(qid.clone()) {
                out.parsed.add_node(
                    ExtractedNode::new(&qid, NodeKind::Query, &qname)
                        .with_path(ctx.file_path)
                        .with_file_path(ctx.file_path)
                        .with_language("sql")
                        .with_line_range(call.line, call.line)
                        .with_prop("operation", "INSERT"),
                );
            }
            out.parsed.add_edge(ExtractedEdge::new(
                &call.enclosing_id,
                &qid,
                RelationshipKind::QueriesDb,
            ));
            out.parsed.add_edge(ExtractedEdge::new(
                &qid,
                &tid,
                RelationshipKind::WritesTo,
            ));
            out.parsed.add_edge(ExtractedEdge::new(
                &call.enclosing_id,
                &tid,
                RelationshipKind::WritesTo,
            ));
        } else if call.method == "table"
            && (call.receiver.to_ascii_lowercase().contains("dataset")
                || call.receiver.to_ascii_lowercase().contains("bigquery"))
            && let Some(tbl) = first_string_arg(&call.args)
        {
            let tid = ids::table_id(&tbl);
            if seen_nodes.insert(tid.clone()) {
                out.parsed.add_node(
                    ExtractedNode::new(&tid, NodeKind::Table, &tbl)
                        .with_path(ctx.file_path)
                        .with_file_path(ctx.file_path)
                        .with_line_range(call.line, call.line),
                );
            }
            let is_write = out.semantics.calls.iter().any(|other| {
                other.enclosing_id == call.enclosing_id
                    && other.line >= call.line
                    && other.line <= call.line.saturating_add(2)
                    && matches!(
                        other.method,
                        "insert" | "createWriteStream" | "load" | "delete" | "setMetadata"
                    )
            });
            let (qname, op_label, rel_kind) = if is_write {
                (
                    format!("INSERT Query: INSERT INTO {tbl}"),
                    "INSERT",
                    RelationshipKind::WritesTo,
                )
            } else {
                (
                    format!("SELECT Query: SELECT FROM {tbl}"),
                    "SELECT",
                    RelationshipKind::ReadsFrom,
                )
            };
            let qid = ids::symbol_id(
                ctx.file_path,
                NodeKind::Query,
                &format!("bigquery_table_{tbl}_{}", call.line),
            );
            if seen_nodes.insert(qid.clone()) {
                out.parsed.add_node(
                    ExtractedNode::new(&qid, NodeKind::Query, &qname)
                        .with_path(ctx.file_path)
                        .with_file_path(ctx.file_path)
                        .with_language("sql")
                        .with_line_range(call.line, call.line)
                        .with_prop("operation", op_label),
                );
            }
            out.parsed.add_edge(ExtractedEdge::new(
                &call.enclosing_id,
                &qid,
                RelationshipKind::QueriesDb,
            ));
            out.parsed.add_edge(ExtractedEdge::new(&qid, &tid, rel_kind));
            out.parsed
                .add_edge(ExtractedEdge::new(&call.enclosing_id, &tid, rel_kind));
        } else if call.method == "container"
            && {
                let rl = call.receiver.to_ascii_lowercase();
                rl.contains("cosmos")
                    || rl.contains("database")
                    || out
                        .imports
                        .iter()
                        .any(|i| i.to_ascii_lowercase().contains("@azure/cosmos"))
            }
            && let Some(container_name) = first_string_arg(&call.args)
        {
            let tid = ids::table_id(&container_name);
            if seen_nodes.insert(tid.clone()) {
                out.parsed.add_node(
                    ExtractedNode::new(&tid, NodeKind::Table, &container_name)
                        .with_path(ctx.file_path)
                        .with_file_path(ctx.file_path)
                        .with_line_range(call.line, call.line),
                );
            }
            let qname = format!("CosmosDB: {container_name}");
            let qid = ids::symbol_id(
                ctx.file_path,
                NodeKind::Query,
                &format!("cosmos_{container_name}_{}", call.line),
            );
            if seen_nodes.insert(qid.clone()) {
                out.parsed.add_node(
                    ExtractedNode::new(&qid, NodeKind::Query, &qname)
                        .with_path(ctx.file_path)
                        .with_file_path(ctx.file_path)
                        .with_line_range(call.line, call.line)
                        .with_prop("operation", "COSMOSDB"),
                );
            }
            out.parsed.add_edge(ExtractedEdge::new(
                &call.enclosing_id,
                &qid,
                RelationshipKind::QueriesDb,
            ));
            out.parsed.add_edge(ExtractedEdge::new(
                &qid,
                &tid,
                RelationshipKind::DependsOn,
            ));
            out.parsed.add_edge(ExtractedEdge::new(
                &call.enclosing_id,
                &tid,
                RelationshipKind::DependsOn,
            ));
        } else if call.method == "getContainerClient"
            && let Some(container_name) = first_string_arg(&call.args)
        {
            let did = ids::dataset_id("azure_blob", &container_name);
            if seen_nodes.insert(did.clone()) {
                out.parsed.add_node(
                    ExtractedNode::new(&did, NodeKind::DataSet, &container_name)
                        .with_path(ctx.file_path)
                        .with_file_path(ctx.file_path)
                        .with_prop("engine", json!("AzureBlob")),
                );
            }
            out.parsed.add_edge(ExtractedEdge::new(
                &call.enclosing_id,
                &did,
                RelationshipKind::DependsOn,
            ));
        } else if matches!(
            call.method,
            "PutObjectCommand"
                | "GetObjectCommand"
                | "DeleteObjectCommand"
                | "HeadObjectCommand"
                | "ListObjectsCommand"
                | "ListObjectsV2Command"
                | "CopyObjectCommand"
        ) && let Some(bucket) = extract_obj_prop_string(&call.args, "Bucket")
        {
            let did = ids::dataset_id("aws_s3", &bucket);
            if seen_nodes.insert(did.clone()) {
                out.parsed.add_node(
                    ExtractedNode::new(&did, NodeKind::DataSet, &bucket)
                        .with_path(ctx.file_path)
                        .with_file_path(ctx.file_path)
                        .with_prop("engine", json!("S3")),
                );
            }
            out.parsed.add_edge(ExtractedEdge::new(
                &call.enclosing_id,
                &did,
                RelationshipKind::DependsOn,
            ));
        } else if matches!(
            call.method,
            "PutItemCommand"
                | "GetItemCommand"
                | "UpdateItemCommand"
                | "DeleteItemCommand"
                | "QueryCommand"
                | "ScanCommand"
                | "BatchGetItemCommand"
                | "BatchWriteItemCommand"
        ) && let Some(tbl) = extract_obj_prop_string(&call.args, "TableName")
        {
            let tid = ids::table_id(&tbl);
            if seen_nodes.insert(tid.clone()) {
                out.parsed.add_node(
                    ExtractedNode::new(&tid, NodeKind::Table, &tbl)
                        .with_path(ctx.file_path)
                        .with_file_path(ctx.file_path)
                        .with_line_range(call.line, call.line),
                );
            }
            let is_write = matches!(
                call.method,
                "PutItemCommand" | "UpdateItemCommand" | "DeleteItemCommand" | "BatchWriteItemCommand"
            );
            let qname = format!("DynamoDB: {} ({tbl})", call.method);
            let qid = ids::symbol_id(
                ctx.file_path,
                NodeKind::Query,
                &format!("dynamodb_{tbl}_{}", call.line),
            );
            if seen_nodes.insert(qid.clone()) {
                out.parsed.add_node(
                    ExtractedNode::new(&qid, NodeKind::Query, &qname)
                        .with_path(ctx.file_path)
                        .with_file_path(ctx.file_path)
                        .with_line_range(call.line, call.line)
                        .with_prop("engine", json!("DynamoDB"))
                        .with_prop("operation", json!(if is_write { "WRITE" } else { "READ" })),
                );
            }
            let rel = if is_write {
                RelationshipKind::WritesTo
            } else {
                RelationshipKind::ReadsFrom
            };
            out.parsed.add_edge(ExtractedEdge::new(
                &call.enclosing_id,
                &qid,
                RelationshipKind::QueriesDb,
            ));
            out.parsed.add_edge(ExtractedEdge::new(&qid, &tid, rel));
            out.parsed
                .add_edge(ExtractedEdge::new(&call.enclosing_id, &tid, rel));
        } else if call.receiver.to_ascii_lowercase().starts_with("stripe.") {
            let stripe_path = stripe_resource_path(call.receiver);
            let full_url = format!("https://api.stripe.com{stripe_path}");
            let verb = match call.method {
                "retrieve" | "list" => "GET",
                "del" => "DELETE",
                _ => "POST",
            };
            let eid = ids::external_service_id("https", &format!("api.stripe.com{stripe_path}"));
            if seen_nodes.insert(eid.clone()) {
                out.parsed.add_node(
                    ExtractedNode::new(&eid, NodeKind::ExternalService, "api.stripe.com")
                        .with_path(ctx.file_path)
                        .with_file_path(ctx.file_path)
                        .with_prop("scheme", json!("https"))
                        .with_prop("host", json!("api.stripe.com"))
                        .with_prop("target", json!(full_url))
                        .with_prop("http_method", json!(verb)),
                );
            }
            out.parsed.add_edge(
                ExtractedEdge::new(&call.enclosing_id, &eid, RelationshipKind::ServiceCall)
                    .with_prop("http_method", json!(verb))
                    .with_prop("url", json!(full_url))
                    .with_prop("line", json!(call.line)),
            );
        } else if call.method == "withUrl"
            && out
                .imports
                .iter()
                .any(|i| i.to_ascii_lowercase().contains("signalr"))
            && let Some(raw_url) = first_string_arg(&call.args)
            && (raw_url.starts_with("http://")
                || raw_url.starts_with("https://")
                || raw_url.starts_with("ws://")
                || raw_url.starts_with("wss://"))
        {
            let ws_url = if let Some(rest) = raw_url.strip_prefix("http://") {
                format!("ws://{rest}")
            } else if let Some(rest) = raw_url.strip_prefix("https://") {
                format!("wss://{rest}")
            } else {
                raw_url
            };
            emit_external_service_call_with_props(
                &mut out.parsed,
                ctx.file_path,
                &call.enclosing_id,
                &ws_url,
                "WS",
                &ws_url,
                call.line,
                Some("WS"),
            );
        } else if call.method == "emit"
            && out
                .imports
                .iter()
                .any(|i| i.to_ascii_lowercase().contains("socket.io"))
            && let Some(ev) = first_string_arg(&call.args)
            && !ev.is_empty()
        {
            let eid = ids::external_service_id("socketio", &ev);
            if seen_nodes.insert(eid.clone()) {
                out.parsed.add_node(
                    ExtractedNode::new(&eid, NodeKind::ExternalService, format!("socketio:{ev}"))
                        .with_path(ctx.file_path)
                        .with_file_path(ctx.file_path)
                        .with_prop("protocol", json!("WS"))
                        .with_prop("target", json!(format!("socketio://{ev}")))
                        .with_line_range(call.line, call.line),
                );
            }
            out.parsed.add_edge(
                ExtractedEdge::new(&call.enclosing_id, &eid, RelationshipKind::ServiceCall)
                    .with_prop("line", json!(call.line)),
            );
        } else if call.method == "route"
            && out
                .imports
                .iter()
                .any(|i| i.to_ascii_lowercase().contains("fastify"))
            && let Some(url) = extract_obj_prop_string(&call.args, "url")
            && (url.starts_with('/') || url.starts_with('*'))
        {
            let verb = extract_obj_prop_string(&call.args, "method")
                .map(|m| m.to_ascii_uppercase())
                .unwrap_or_else(|| "GET".to_owned());
            let route = normalize_http_route("", &url);
            let ep_id = ids::endpoint_id(project_name, &verb, &route);
            if seen_nodes.insert(ep_id.clone()) {
                out.parsed.add_node(
                    ExtractedNode::new(&ep_id, NodeKind::Endpoint, format!("{verb}:{route}"))
                        .with_path(ctx.file_path)
                        .with_file_path(ctx.file_path)
                        .with_prop("http_method", json!(verb))
                        .with_prop("route", json!(route))
                        .with_prop("framework", json!("fastify"))
                        .with_line_range(call.line, call.line),
                );
            }
            out.parsed
                .add_edge(ExtractedEdge::new(file_id, &ep_id, RelationshipKind::Exposes));
        } else if call.method == "joinPath" && call.receiver.ends_with("Uri") {
            let parts: Vec<String> = call
                .args
                .iter()
                .skip(1)
                .filter_map(|a| a.string_value.clone())
                .filter(|s| !s.is_empty())
                .collect();
            if !parts.is_empty() {
                let joined = parts.join("/");
                out.parsed.add_unresolved(
                    UnresolvedRef::new(&call.enclosing_id, joined, RelationshipKind::Instantiates)
                        .with_line(call.line),
                );
            }
        } else if matches!(call.method, "createSender" | "createReceiver")
            && let Some(qname) = first_string_arg(&call.args)
        {
            let tid = ids::topic_id("azure-service-bus", &qname);
            if seen_nodes.insert(tid.clone()) {
                out.parsed.add_node(
                    ExtractedNode::new(&tid, NodeKind::Topic, &qname)
                        .with_path(ctx.file_path)
                        .with_file_path(ctx.file_path)
                        .with_prop("broker", json!("azure-service-bus")),
                );
            }
            let rel = if call.method == "createSender" {
                RelationshipKind::PublishesTo
            } else {
                RelationshipKind::SubscribesTo
            };
            out.parsed
                .add_edge(ExtractedEdge::new(&call.enclosing_id, &tid, rel));
        } else if call.method == "SendMessageCommand"
            && let Some(qurl) = extract_obj_prop_string(&call.args, "QueueUrl")
            && let Some(qname) = qurl.trim_end_matches('/').rsplit('/').next()
            && !qname.is_empty()
        {
            let tid = ids::topic_id("aws-sqs", qname);
            if seen_nodes.insert(tid.clone()) {
                out.parsed.add_node(
                    ExtractedNode::new(&tid, NodeKind::Topic, qname)
                        .with_path(ctx.file_path)
                        .with_file_path(ctx.file_path)
                        .with_prop("broker", json!("aws-sqs")),
                );
            }
            out.parsed.add_edge(ExtractedEdge::new(
                &call.enclosing_id,
                &tid,
                RelationshipKind::PublishesTo,
            ));
        } else if call.method == "CosmosClient"
            && let Some(ep_url) = extract_obj_prop_string(&call.args, "endpoint")
            && (ep_url.starts_with("http://") || ep_url.starts_with("https://"))
        {
            emit_external_service_call_with_props(
                &mut out.parsed,
                ctx.file_path,
                &call.enclosing_id,
                &ep_url,
                "HTTPS",
                &ep_url,
                call.line,
                None,
            );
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
        } else if matches!(call.method, "Worker" | "Queue")
            && out.imports.iter().any(|i| {
                let l = i.to_ascii_lowercase();
                l == "bullmq" || l == "bull" || l == "@nestjs/bullmq" || l == "@nestjs/bull"
            })
        {
            let target_spec = first_string_arg(&call.args)
                .map(|s| (s, false))
                .or_else(|| {
                    call.args.first().and_then(|a| {
                        let r = a.raw.trim();
                        is_valid_ts_ident_path(r).then(|| (r.to_owned(), true))
                    })
                });
            if let Some((qname, is_sym)) = target_spec {
                let tid = ids::topic_id("bullmq", &qname);
                if seen_nodes.insert(tid.clone()) {
                    let mut tn = ExtractedNode::new(&tid, NodeKind::Topic, &qname)
                        .with_path(ctx.file_path)
                        .with_file_path(ctx.file_path)
                        .with_line_range(call.line, call.line)
                        .with_prop("broker", json!("bullmq"))
                        .with_prop("channel", json!(qname));
                    if is_sym {
                        tn = tn.with_prop("target_kind", json!("symbol_expr"));
                    }
                    out.parsed.add_node(tn);
                }
                let rel = if call.method == "Worker" {
                    RelationshipKind::SubscribesTo
                } else {
                    RelationshipKind::PublishesTo
                };
                out.parsed.add_edge(
                    ExtractedEdge::new(&call.enclosing_id, &tid, rel)
                        .with_prop("line", json!(call.line)),
                );
            }
        } else if matches!(
            call.method,
            "findMany"
                | "findFirst"
                | "findUnique"
                | "findFirstOrThrow"
                | "findUniqueOrThrow"
                | "create"
                | "createMany"
                | "update"
                | "updateMany"
                | "upsert"
                | "delete"
                | "deleteMany"
                | "count"
                | "aggregate"
                | "groupBy"
        ) && call.receiver.contains('.')
            && out.imports.iter().any(|i| {
                let l = i.to_ascii_lowercase();
                l.contains("@prisma/client") || l == "prisma"
            })
        {
            let recv_low = call.receiver.to_ascii_lowercase();
            if let Some(model) = call.receiver.rsplit('.').next().map(str::trim)
                && !model.is_empty()
                && !model.starts_with('$')
                && !model.eq_ignore_ascii_case("prisma")
                && recv_low.contains("prisma")
            {
                let is_write = matches!(
                    call.method,
                    "create" | "createMany" | "update" | "updateMany" | "upsert" | "delete" | "deleteMany"
                );
                let tid = ids::table_id(model);
                if seen_nodes.insert(tid.clone()) {
                    out.parsed.add_node(
                        ExtractedNode::new(&tid, NodeKind::Table, model)
                            .with_path(ctx.file_path)
                            .with_file_path(ctx.file_path)
                            .with_line_range(call.line, call.line),
                    );
                }
                let qname = format!("Prisma: {model}.{}", call.method);
                let qid = ids::symbol_id(
                    ctx.file_path,
                    NodeKind::Query,
                    &format!("prisma_{model}_{}_{}", call.method, call.line),
                );
                if seen_nodes.insert(qid.clone()) {
                    out.parsed.add_node(
                        ExtractedNode::new(&qid, NodeKind::Query, &qname)
                            .with_path(ctx.file_path)
                            .with_file_path(ctx.file_path)
                            .with_line_range(call.line, call.line)
                            .with_prop("engine", json!("Prisma"))
                            .with_prop("operation", json!(if is_write { "WRITE" } else { "READ" })),
                    );
                }
                let rel = if is_write {
                    RelationshipKind::WritesTo
                } else {
                    RelationshipKind::ReadsFrom
                };
                out.parsed.add_edge(ExtractedEdge::new(
                    &call.enclosing_id,
                    &qid,
                    RelationshipKind::QueriesDb,
                ));
                out.parsed.add_edge(ExtractedEdge::new(&qid, &tid, rel));
                out.parsed
                    .add_edge(ExtractedEdge::new(&call.enclosing_id, &tid, rel));
            }
        } else if matches!(
            call.method,
            "find"
                | "findOne"
                | "insertOne"
                | "insertMany"
                | "updateOne"
                | "updateMany"
                | "replaceOne"
                | "deleteOne"
                | "deleteMany"
                | "aggregate"
                | "countDocuments"
        ) && call.receiver.contains(".collection(")
            && out.imports.iter().any(|i| i.eq_ignore_ascii_case("mongodb"))
            && let Some(coll) = extract_mongo_collection(call.receiver)
        {
            let is_write = matches!(
                call.method,
                "insertOne"
                    | "insertMany"
                    | "updateOne"
                    | "updateMany"
                    | "replaceOne"
                    | "deleteOne"
                    | "deleteMany"
            );
            let tid = ids::table_id(&coll);
            if seen_nodes.insert(tid.clone()) {
                out.parsed.add_node(
                    ExtractedNode::new(&tid, NodeKind::Table, &coll)
                        .with_path(ctx.file_path)
                        .with_file_path(ctx.file_path)
                        .with_line_range(call.line, call.line),
                );
            }
            let qname = format!("MongoDB: {coll}.{}", call.method);
            let qid = ids::symbol_id(
                ctx.file_path,
                NodeKind::Query,
                &format!("mongo_{coll}_{}_{}", call.method, call.line),
            );
            if seen_nodes.insert(qid.clone()) {
                out.parsed.add_node(
                    ExtractedNode::new(&qid, NodeKind::Query, &qname)
                        .with_path(ctx.file_path)
                        .with_file_path(ctx.file_path)
                        .with_line_range(call.line, call.line)
                        .with_prop("engine", json!("MongoDB"))
                        .with_prop("operation", json!(if is_write { "WRITE" } else { "READ" })),
                );
            }
            let rel = if is_write {
                RelationshipKind::WritesTo
            } else {
                RelationshipKind::ReadsFrom
            };
            out.parsed.add_edge(ExtractedEdge::new(
                &call.enclosing_id,
                &qid,
                RelationshipKind::QueriesDb,
            ));
            out.parsed.add_edge(ExtractedEdge::new(&qid, &tid, rel));
            out.parsed
                .add_edge(ExtractedEdge::new(&call.enclosing_id, &tid, rel));
        } else if matches!(
            call.method,
            "search" | "index" | "update" | "delete" | "get" | "count" | "msearch"
        ) && out.imports.iter().any(|i| {
            let l = i.to_ascii_lowercase();
            l.contains("@elastic/elasticsearch") || l == "elasticsearch"
        }) && let Some(idx_name) = extract_obj_prop_string(&call.args, "index")
        {
            let is_write = matches!(call.method, "index" | "update" | "delete");
            let tid = ids::table_id(&idx_name);
            if seen_nodes.insert(tid.clone()) {
                out.parsed.add_node(
                    ExtractedNode::new(&tid, NodeKind::Table, &idx_name)
                        .with_path(ctx.file_path)
                        .with_file_path(ctx.file_path)
                        .with_line_range(call.line, call.line),
                );
            }
            let qname = format!("Elasticsearch: {} ({idx_name})", call.method);
            let qid = ids::symbol_id(
                ctx.file_path,
                NodeKind::Query,
                &format!("es_{idx_name}_{}_{}", call.method, call.line),
            );
            if seen_nodes.insert(qid.clone()) {
                out.parsed.add_node(
                    ExtractedNode::new(&qid, NodeKind::Query, &qname)
                        .with_path(ctx.file_path)
                        .with_file_path(ctx.file_path)
                        .with_line_range(call.line, call.line)
                        .with_prop("engine", json!("Elasticsearch"))
                        .with_prop("operation", json!(if is_write { "WRITE" } else { "READ" })),
                );
            }
            let rel = if is_write {
                RelationshipKind::WritesTo
            } else {
                RelationshipKind::ReadsFrom
            };
            out.parsed.add_edge(ExtractedEdge::new(
                &call.enclosing_id,
                &qid,
                RelationshipKind::QueriesDb,
            ));
            out.parsed.add_edge(ExtractedEdge::new(&qid, &tid, rel));
            out.parsed
                .add_edge(ExtractedEdge::new(&call.enclosing_id, &tid, rel));
        } else if call.method == "run"
            && out.imports.iter().any(|i| i.to_ascii_lowercase().contains("neo4j"))
            && let Some(cypher) = first_string_arg(&call.args)
        {
            let qname = format!("Neo4j: {cypher}");
            let qid = ids::symbol_id(
                ctx.file_path,
                NodeKind::Query,
                &format!("neo4j_run_{}", call.line),
            );
            if seen_nodes.insert(qid.clone()) {
                out.parsed.add_node(
                    ExtractedNode::new(&qid, NodeKind::Query, &qname)
                        .with_path(ctx.file_path)
                        .with_file_path(ctx.file_path)
                        .with_line_range(call.line, call.line)
                        .with_prop("engine", json!("Neo4j"))
                        .with_prop("operation", json!("CYPHER")),
                );
            }
            out.parsed.add_edge(ExtractedEdge::new(
                &call.enclosing_id,
                &qid,
                RelationshipKind::QueriesDb,
            ));
        }
    }
}

fn first_array_string_arg(args: &[crate::CallArg<'_>]) -> Option<String> {
    let raw = args.first()?.raw.trim();
    if !raw.starts_with('[') {
        return None;
    }
    let mut i = 1usize;
    let bytes = raw.as_bytes();
    while i < bytes.len() {
        let b = bytes[i];
        if b == b'\'' || b == b'"' || b == b'`' {
            if let Some(end) = raw[i + 1..].find(b as char) {
                let s = raw[i + 1..i + 1 + end].trim();
                if !s.is_empty() {
                    return Some(s.to_owned());
                }
            }
            break;
        }
        i += 1;
    }
    None
}

fn stripe_resource_path(receiver: &str) -> String {
    let rest = receiver
        .split_once('.')
        .map(|(_, r)| r)
        .unwrap_or(receiver);
    let mut segs = Vec::new();
    for part in rest.split('.') {
        let p = part.trim();
        if !p.is_empty() {
            segs.push(to_snake_case(p));
        }
    }
    if segs.is_empty() {
        String::new()
    } else {
        format!("/v1/{}", segs.join("/"))
    }
}

#[allow(clippy::too_many_arguments)]
fn emit_external_service_call_with_props(
    pf: &mut crate::ParsedFile,
    rel_path: &str,
    enclosing_fn_id: &str,
    service_name: &str,
    method: &str,
    url: &str,
    line: u32,
    protocol_override: Option<&str>,
) -> Option<String> {
    let eid = emit_external_service_call(
        pf,
        rel_path,
        enclosing_fn_id,
        service_name,
        method,
        url,
        line,
    )?;
    if let Some(slot) = pf.nodes.iter_mut().rev().find(|n| n.id == eid) {
        let mut node =
            std::mem::replace(slot, ExtractedNode::new("", NodeKind::ExternalService, ""));
        node = node
            .with_prop("target", json!(url))
            .with_prop("http_method", json!(method.to_ascii_uppercase()));
        if let Some(proto) = protocol_override {
            node = node.with_prop("protocol", json!(proto));
        }
        *slot = node;
    }
    Some(eid)
}

enum Pass1StateKind {
    Constructor,
    Assignment,
    VarCall,
}

#[allow(clippy::too_many_arguments)]
fn apply_ts_uast_fused<'a: 'ar, 'ar>(
    arena: &'ar UastArena,
    root: NodeId,
    ctx: &SemanticFileContext<'a>,
    project_name: &str,
    file_id: &str,
    flags: &JsImportFlags,
    out: &mut UastExtractOutput<'a>,
    seen_nodes: &mut FxHashSet<String>,
    seen_refs: &mut FxHashSet<(String, String, RelationshipKind)>,
) {
    let src: &'ar str = ctx.source;
    let lang = if ctx.file_path.ends_with(".js")
        || ctx.file_path.ends_with(".jsx")
        || ctx.file_path.ends_with(".mjs")
        || ctx.file_path.ends_with(".cjs")
    {
        "javascript"
    } else {
        "typescript"
    };

    let mut file_consts: FxHashMap<String, String> = FxHashMap::default();
    let mut knex_vars: FxHashSet<String> = FxHashSet::default();
    let mut local_obj_vars: FxHashSet<String> = FxHashSet::default();
    let mut cjs_imported_idents: FxHashSet<String> = FxHashSet::default();
    let mut is_knex_imported = flags.is_knex_imported;
    let mut fn_params_map: FxHashMap<&'ar str, Vec<&'ar str>> = FxHashMap::default();
    let mut intra_call_candidates: Vec<(Option<NodeId>, NodeId)> = Vec::new();
    let mut fn_decls_with_vars: FxHashSet<NodeId> = FxHashSet::default();
    let mut fn_stack: Vec<NodeId> = Vec::new();
    let mut parent_fn_map: FxHashMap<NodeId, NodeId> = FxHashMap::default();
    let mut state_candidates: Vec<(Pass1StateKind, Option<&'ar str>, NodeId)> = Vec::new();
    let mut has_inject_queue_or_rabbit_create = false;
    let mut suite_spans: Vec<(u32, u32, String)> = Vec::new();
    let mut lazy_base_framework: Option<&'static str> = None;
    let mut saw_pass2_work = false;
    let mut kids_stack: Vec<NodeId> = Vec::with_capacity(32);

    struct Pass1Ctx<'a, 'ar, 'b> {
        arena: &'ar UastArena,
        root: NodeId,
        ctx: &'b SemanticFileContext<'a>,
        src: &'ar str,
        file_id: &'b str,
        lang: &'static str,
        flags: &'b JsImportFlags,
        file_consts: &'b mut FxHashMap<String, String>,
        knex_vars: &'b mut FxHashSet<String>,
        local_obj_vars: &'b mut FxHashSet<String>,
        cjs_imported_idents: &'b mut FxHashSet<String>,
        is_knex_imported: &'b mut bool,
        fn_params_map: &'b mut FxHashMap<&'ar str, Vec<&'ar str>>,
        intra_call_candidates: &'b mut Vec<(Option<NodeId>, NodeId)>,
        fn_decls_with_vars: &'b mut FxHashSet<NodeId>,
        fn_stack: &'b mut Vec<NodeId>,
        parent_fn_map: &'b mut FxHashMap<NodeId, NodeId>,
        state_candidates: &'b mut Vec<(Pass1StateKind, Option<&'ar str>, NodeId)>,
        has_inject_queue_or_rabbit_create: &'b mut bool,
        suite_spans: &'b mut Vec<(u32, u32, String)>,
        lazy_base_framework: &'b mut Option<&'static str>,
        saw_pass2_work: &'b mut bool,
        kids_stack: &'b mut Vec<NodeId>,
        out: &'b mut UastExtractOutput<'a>,
        seen_nodes: &'b mut FxHashSet<String>,
        seen_refs: &'b mut FxHashSet<(String, String, RelationshipKind)>,
    }

    fn walk_pass1<'a, 'ar, 'b>(
        p: &mut Pass1Ctx<'a, 'ar, 'b>,
        nid: NodeId,
        enc_type: Option<&'ar str>,
        allow_file_bindings: bool,
    ) {
        let Some(node) = p.arena.get(nid) else {
            return;
        };
        let src = p.src;
        let arena = p.arena;
        let mut next_type = enc_type;
        let mut child_allow_file_bindings = allow_file_bindings;
        let mut pushed_fn = false;

        match &node.payload {
            NodePayload::TypeDeclaration { name, .. } => {
                let tname = arena.slice_trimmed(*name, src);
                if !tname.is_empty() {
                    next_type = Some(tname);
                }
            }
            NodePayload::MemberDeclaration {
                name,
                initializer: Some(init_id),
                ..
            } => {
                if allow_file_bindings {
                    let mname = arena.slice_trimmed(*name, src);
                    if !mname.is_empty()
                        && let Some(val) = resolve_ts_expr_str(arena, *init_id, src, p.file_consts, 0)
                    {
                        if let Some(ty) = enc_type {
                            p.file_consts
                                .entry(format!("{ty}.{mname}"))
                                .or_insert_with(|| val.clone());
                        }
                        p.file_consts
                            .entry(format!("this.{mname}"))
                            .or_insert_with(|| val.clone());
                        p.file_consts.entry(mname.to_owned()).or_insert(val);
                    }
                }
                child_allow_file_bindings = false;
            }
            NodePayload::MemberDeclaration { .. } => {
                child_allow_file_bindings = false;
            }
            NodePayload::VariableDeclaration {
                name, initializer, ..
            } => {
                let vname = arena.slice_trimmed(*name, src);
                if let Some(init_id) = initializer {
                    if !p.fn_stack.is_empty() {
                        for &fid in p.fn_stack.iter() {
                            p.fn_decls_with_vars.insert(fid);
                        }
                    }
                    if allow_file_bindings {
                        if !vname.is_empty()
                            && let Some(val) =
                                resolve_ts_expr_str(arena, *init_id, src, p.file_consts, 0)
                        {
                            p.file_consts.entry(vname.to_owned()).or_insert(val);
                        }
                        if let Some(init_n) = arena.get(*init_id) {
                            match &init_n.payload {
                                NodePayload::CollectionExpression {
                                    kind: CollectionSyntaxKind::Object,
                                    ..
                                } if !vname.is_empty() => {
                                    p.local_obj_vars.insert(vname.to_owned());
                                }
                                NodePayload::CallExpression {
                                    method, arguments, ..
                                } => {
                                    let m = arena.slice_trimmed(*method, src);
                                    if m == "knex" {
                                        *p.is_knex_imported = true;
                                        if !vname.is_empty() {
                                            p.knex_vars.insert(vname.to_owned());
                                        }
                                    } else if m == "require" {
                                        let args = arena.children_of(*arguments);
                                        let is_rel = args
                                            .first()
                                            .and_then(|&a| extract_uast_string_arg(arena, a, src))
                                            .is_some_and(|s| s.starts_with('.'));
                                        if is_rel {
                                            collect_pattern_ident_names(
                                                arena,
                                                nid,
                                                src,
                                                p.cjs_imported_idents,
                                            );
                                        }
                                    }
                                }
                                _ => {}
                            }
                        }
                    }
                    if p.flags.has_apollo && !vname.is_empty() {
                        let raw_init = arena
                            .get(*init_id)
                            .map(|n| n.span.slice().as_trimmed(src))
                            .unwrap_or("");
                        if raw_init.contains("OperationDefinition") && raw_init.contains("'Document'")
                        {
                            let (sl, el) = node.span.line_range_1based();
                            let fn_id = ids::function_id(p.ctx.file_path, vname);
                            if p.seen_nodes.insert(fn_id.clone()) {
                                p.out.parsed.add_node(
                                    ExtractedNode::new(&fn_id, NodeKind::Function, vname)
                                        .with_path(p.ctx.file_path)
                                        .with_file_path(p.ctx.file_path)
                                        .with_language("typescript")
                                        .with_symbol(vname)
                                        .with_prop("is_exported", json!(true))
                                        .with_line_range(sl, el),
                                );
                                p.out.parsed.add_edge(ExtractedEdge::new(
                                    p.file_id,
                                    &fn_id,
                                    RelationshipKind::Contains,
                                ));
                            }
                            let mut field_names = Vec::new();
                            collect_apollo_doc_field_names(
                                arena,
                                *init_id,
                                src,
                                &mut field_names,
                                p.kids_stack,
                            );
                            if let Some(root_field) = field_names.first() {
                                let resolver_target = format!("{root_field}.resolve");
                                if p.seen_refs.insert((
                                    fn_id.clone(),
                                    resolver_target.clone(),
                                    RelationshipKind::Calls,
                                )) {
                                    p.out.parsed.add_unresolved(
                                        UnresolvedRef::new(
                                            &fn_id,
                                            resolver_target,
                                            RelationshipKind::Calls,
                                        )
                                        .with_line(sl),
                                    );
                                }
                                if p.seen_refs.insert((
                                    fn_id.clone(),
                                    root_field.clone(),
                                    RelationshipKind::Calls,
                                )) {
                                    p.out.parsed.add_unresolved(
                                        UnresolvedRef::new(
                                            &fn_id,
                                            root_field.clone(),
                                            RelationshipKind::Calls,
                                        )
                                        .with_line(sl),
                                    );
                                }
                            }
                        }
                    }
                    if !vname.is_empty() {
                        let rhs_call_id = match arena.get(*init_id).map(|n| &n.payload) {
                            Some(NodePayload::UnaryExpression {
                                operand: Some(inner), ..
                            }) => *inner,
                            _ => *init_id,
                        };
                        if let Some(rn) = arena.get(rhs_call_id)
                            && let NodePayload::CallExpression { method, .. } = &rn.payload
                        {
                            let rm = arena.slice_trimmed(*method, src);
                            if rm == "createQueue" {
                                *p.has_inject_queue_or_rabbit_create = true;
                                p.state_candidates.push((Pass1StateKind::VarCall, enc_type, nid));
                            } else if (p.flags.has_pubsub && rm == "topic")
                                || (p.flags.has_axios && rm == "create")
                            {
                                p.state_candidates.push((Pass1StateKind::VarCall, enc_type, nid));
                            }
                        }
                    }
                }
                child_allow_file_bindings = false;
            }
            NodePayload::FunctionDeclaration {
                name,
                parameters,
                body,
                ..
            } => {
                let fname = arena.slice_trimmed(*name, src);
                if allow_file_bindings
                    && let Some(body_id) = body
                    && !fname.is_empty()
                    && let Some(val) = resolve_simple_return_expr(arena, *body_id, src, p.file_consts)
                {
                    if let Some(ty) = enc_type {
                        p.file_consts
                            .entry(format!("{ty}.{fname}"))
                            .or_insert_with(|| val.clone());
                    }
                    p.file_consts.entry(fname.to_owned()).or_insert(val);
                }
                if !fname.is_empty() {
                    if !p.fn_params_map.contains_key(fname) {
                        let mut pnames = Vec::new();
                        for &pid in arena.children_of(*parameters) {
                            if let Some(pn) = arena.get(pid)
                                && let NodePayload::ParameterDeclaration { name: pns, .. } = &pn.payload
                            {
                                let pn_str = arena.slice_trimmed(*pns, src);
                                if !pn_str.is_empty() {
                                    pnames.push(pn_str);
                                }
                            }
                        }
                        if !pnames.is_empty() {
                            p.fn_params_map.insert(fname, pnames);
                        }
                    }
                    if fname == "constructor" && enc_type.is_some() {
                        let has_ann = arena.children_of(*parameters).iter().any(|&pid| {
                            arena.get(pid).is_some_and(|pn| {
                                matches!(
                                    &pn.payload,
                                    NodePayload::ParameterDeclaration { annotations, .. }
                                    if !arena.children_of(*annotations).is_empty()
                                )
                            })
                        });
                        if has_ann {
                            *p.has_inject_queue_or_rabbit_create = true;
                            p.state_candidates
                                .push((Pass1StateKind::Constructor, enc_type, nid));
                        }
                    }
                    if p.flags.has_remix && enc_type.is_none() && matches!(fname, "loader" | "action")
                    {
                        *p.saw_pass2_work = true;
                    }
                }
                if let Some(&parent_fid) = p.fn_stack.last() {
                    p.parent_fn_map.insert(nid, parent_fid);
                }
                p.fn_stack.push(nid);
                pushed_fn = true;
                child_allow_file_bindings = false;
            }
            NodePayload::LambdaExpression { .. } => {
                child_allow_file_bindings = false;
            }
            NodePayload::AssignmentExpression {
                left: Some(_),
                right: Some(_),
                ..
            } => {
                p.state_candidates
                    .push((Pass1StateKind::Assignment, enc_type, nid));
            }
            NodePayload::KeyValueExpression {
                key,
                value: Some(val_id),
            } => {
                if p.flags.has_orm_dialect() || p.flags.has_oidc || p.flags.has_angular_router {
                    let k = arena.slice_trimmed(*key, src).trim_matches(['"', '\'']);
                    if p.flags.has_orm_dialect() {
                        let key_matches = (p.flags.has_sequelize && k == "dialect")
                            || (p.flags.has_typeorm_or_mikro && k == "type")
                            || (p.flags.has_knex_cfg && k == "client");
                        if key_matches
                            && let Some(raw_val) = extract_uast_string_arg(arena, *val_id, src)
                            && let Some(engine_name) = map_js_orm_dialect_to_engine(&raw_val)
                        {
                            let (line, _) = node.span.start_pos_1based();
                            let db_id = ids::database_id(engine_name, engine_name);
                            if p.seen_nodes.insert(db_id.clone()) {
                                p.out.parsed.add_node(
                                    ExtractedNode::new(&db_id, NodeKind::Database, engine_name)
                                        .with_path(p.ctx.file_path)
                                        .with_file_path(p.ctx.file_path)
                                        .with_line_range(line, line)
                                        .with_prop("engine", engine_name),
                                );
                                p.out.parsed.add_edge(
                                    ExtractedEdge::new(
                                        p.file_id,
                                        &db_id,
                                        RelationshipKind::UsesDb,
                                    )
                                    .with_prop("via", "orm-config")
                                    .with_prop("provider", engine_name)
                                    .with_prop("line", line),
                                );
                            }
                        }
                    }
                    if p.flags.has_oidc
                        && k == "issuer"
                        && let Some(issuer_url) = extract_uast_string_arg(arena, *val_id, src)
                        && (issuer_url.starts_with("http://") || issuer_url.starts_with("https://"))
                    {
                        let disc = format!(
                            "{}/.well-known/openid-configuration",
                            issuer_url.trim_end_matches('/')
                        );
                        let (line, _) = node.span.start_pos_1based();
                        emit_external_service_call_with_props(
                            &mut p.out.parsed,
                            p.ctx.file_path,
                            p.file_id,
                            &disc,
                            "GET",
                            &disc,
                            line,
                            None,
                        );
                    }
                    if p.flags.has_angular_router
                        && k == "services"
                        && let Some(arr) = arena.get(*val_id)
                        && let NodePayload::CollectionExpression {
                            kind: CollectionSyntaxKind::Array,
                            elements,
                        } = &arr.payload
                    {
                        for &eid in arena.children_of(*elements) {
                            let Some(en) = arena.get(eid) else {
                                continue;
                            };
                            let (line, _) = en.span.start_pos_1based();
                            let raw_name = match &en.payload {
                                NodePayload::LiteralExpression {
                                    kind: LiteralSyntaxKind::String | LiteralSyntaxKind::RawString,
                                    value,
                                } => strip_js_quotes(arena.slice_trimmed(*value, src)).to_owned(),
                                NodePayload::MemberAccessExpression { member, .. } => {
                                    let m = arena.slice_trimmed(*member, src);
                                    if m.is_empty() {
                                        String::new()
                                    } else {
                                        format!("/{m}")
                                    }
                                }
                                NodePayload::IdentifierExpression { name, .. } => {
                                    let s = arena.slice_trimmed(*name, src);
                                    if s.is_empty() {
                                        String::new()
                                    } else {
                                        format!("/{s}")
                                    }
                                }
                                _ => String::new(),
                            };
                            if !raw_name.is_empty() {
                                let es_id = ids::symbol_id(
                                    p.ctx.file_path,
                                    NodeKind::ExternalService,
                                    &format!("ng_route_svc_{raw_name}_{line}"),
                                );
                                if p.seen_nodes.insert(es_id.clone()) {
                                    p.out.parsed.add_node(
                                        ExtractedNode::new(
                                            &es_id,
                                            NodeKind::ExternalService,
                                            &raw_name,
                                        )
                                        .with_path(p.ctx.file_path)
                                        .with_file_path(p.ctx.file_path)
                                        .with_line_range(line, line)
                                        .with_prop("target", json!(raw_name))
                                        .with_prop("http_method", json!("GET")),
                                    );
                                }
                                p.out.parsed.add_edge(ExtractedEdge::new(
                                    p.file_id,
                                    &es_id,
                                    RelationshipKind::ServiceCall,
                                ));
                            }
                        }
                    }
                }
                if p.flags.has_trpc {
                    *p.saw_pass2_work = true;
                }
            }
            NodePayload::UiElement { tag_name, .. } => {
                let tag = arena.slice_trimmed(*tag_name, src);
                if tag.bytes().next().is_some_and(|b| b.is_ascii_uppercase()) {
                    *p.saw_pass2_work = true;
                }
            }
            NodePayload::CallExpression {
                callee,
                receiver,
                method,
                arguments,
                ..
            } => {
                *p.saw_pass2_work = true;
                let recv_str = arena.slice_trimmed(*receiver, src);
                let meth_str = arena.slice_trimmed(*method, src);
                if recv_str.is_empty() && !meth_str.is_empty() {
                    p.intra_call_candidates
                        .push((p.fn_stack.last().copied(), nid));
                }

                // Inline non-test `apply_js_test_case_semantics` check (`out.is_test == false`).
                if (recv_str == "jest" || recv_str == "vi") && meth_str == "mock" {
                    let args = arena.children_of(*arguments);
                    if let Some(&first_arg) = args.first()
                        && let Some(mod_path) = extract_uast_string_arg(arena, first_arg, src)
                        && !mod_path.is_empty()
                        && p.seen_refs.insert((
                            p.file_id.to_owned(),
                            mod_path.clone(),
                            RelationshipKind::DependsOn,
                        ))
                    {
                        let (line, _) = node.span.start_pos_1based();
                        p.out.parsed.add_unresolved(
                            UnresolvedRef::new(p.file_id, mod_path, RelationshipKind::DependsOn)
                                .with_line(line),
                        );
                    }
                } else if let Some((is_suite, is_todo, call_fw_hint)) =
                    classify_js_test_call(arena, *callee, recv_str, meth_str, src)
                {
                    let args = arena.children_of(*arguments);
                    if !args.is_empty()
                        && let Some(raw_title) = extract_uast_string_arg(arena, args[0], src)
                    {
                        let callback_node = args
                            .iter()
                            .skip(1)
                            .copied()
                            .find_map(|arg_id| unwrap_callback_arg(arena, arg_id));
                        if callback_node.is_some() || is_todo {
                            let title = normalize_test_title(&raw_title);
                            let framework = call_fw_hint.unwrap_or_else(|| {
                                *p.lazy_base_framework.get_or_insert_with(|| {
                                    detect_js_test_framework(arena, p.root, p.ctx, p.out)
                                })
                            });
                            let prefix = if is_suite { "Suite" } else { "Test" };
                            let fn_name = format!("{framework}:{prefix}:{title}");
                            let (start_line, end_line) = node.span.line_range_1based();
                            let fn_id =
                                ids::function_id(p.ctx.file_path, &format!("{fn_name}@{start_line}"));
                            if p.seen_nodes.insert(fn_id.clone()) {
                                p.out.parsed.add_node(
                                    ExtractedNode::new(&fn_id, NodeKind::Function, &fn_name)
                                        .with_path(p.ctx.file_path)
                                        .with_file_path(p.ctx.file_path)
                                        .with_language(p.lang)
                                        .with_symbol(&fn_name)
                                        .with_line_range(start_line, end_line)
                                        .with_prop("is_test", json!(true))
                                        .with_prop(
                                            "test_framework",
                                            json!(framework.to_ascii_lowercase()),
                                        )
                                        .with_prop(
                                            "test_kind",
                                            json!(if is_suite { "suite" } else { "test" }),
                                        )
                                        .with_prop("test_title", json!(title)),
                                );
                                p.out.parsed.add_edge(ExtractedEdge::new(
                                    p.file_id,
                                    &fn_id,
                                    RelationshipKind::Contains,
                                ));
                                p.out.parsed.add_edge(ExtractedEdge::new(
                                    &fn_id,
                                    p.file_id,
                                    RelationshipKind::DeclaredIn,
                                ));
                                if is_suite {
                                    p.suite_spans.push((start_line, end_line, fn_id.clone()));
                                } else {
                                    if let Some((_, _, parent_suite_id)) = p
                                        .suite_spans
                                        .iter()
                                        .rev()
                                        .find(|(s, e, _)| start_line >= *s && end_line <= *e)
                                    {
                                        p.out.parsed.add_edge(ExtractedEdge::new(
                                            parent_suite_id,
                                            &fn_id,
                                            RelationshipKind::Calls,
                                        ));
                                    }
                                    if let Some(cb_id) = callback_node {
                                        collect_test_callback_calls(
                                            arena,
                                            cb_id,
                                            src,
                                            &fn_id,
                                            p.out,
                                            p.seen_refs,
                                        );
                                    }
                                }
                            }
                        }
                    }
                }
            }
            _ => {}
        }

        let start = p.kids_stack.len();
        arena.visit_direct_children(nid, |c| p.kids_stack.push(c));
        let end = p.kids_stack.len();
        for idx in start..end {
            let c = p.kids_stack[idx];
            walk_pass1(p, c, next_type, child_allow_file_bindings);
        }
        p.kids_stack.truncate(start);
        if pushed_fn {
            p.fn_stack.pop();
        }
    }

    {
        let mut p1 = Pass1Ctx {
            arena,
            root,
            ctx,
            src,
            file_id,
            lang,
            flags,
            file_consts: &mut file_consts,
            knex_vars: &mut knex_vars,
            local_obj_vars: &mut local_obj_vars,
            cjs_imported_idents: &mut cjs_imported_idents,
            is_knex_imported: &mut is_knex_imported,
            fn_params_map: &mut fn_params_map,
            intra_call_candidates: &mut intra_call_candidates,
            fn_decls_with_vars: &mut fn_decls_with_vars,
            fn_stack: &mut fn_stack,
            parent_fn_map: &mut parent_fn_map,
            state_candidates: &mut state_candidates,
            has_inject_queue_or_rabbit_create: &mut has_inject_queue_or_rabbit_create,
            suite_spans: &mut suite_spans,
            lazy_base_framework: &mut lazy_base_framework,
            saw_pass2_work: &mut saw_pass2_work,
            kids_stack: &mut kids_stack,
            out,
            seen_nodes,
            seen_refs,
        };
        walk_pass1(&mut p1, root, None, true);
    }

    if !saw_pass2_work {
        return;
    }

    // Resolve intra-file call arg constants only for candidate calls to local functions,
    // including local const bindings in each caller function scope (cached per caller).
    let mut fn_param_consts: FxHashMap<&'ar str, FxHashMap<&'ar str, String>> =
        FxHashMap::default();
    if !fn_params_map.is_empty() && !intra_call_candidates.is_empty() {
        let mut caller_consts_cache: FxHashMap<NodeId, FxHashMap<String, String>> =
            FxHashMap::default();
        for &(enc_fn_opt, cid) in &intra_call_candidates {
            if let Some(n) = arena.get(cid)
                && let NodePayload::CallExpression {
                    method, arguments, ..
                } = &n.payload
            {
                let meth = arena.slice_trimmed(*method, src);
                if let Some(pnames) = fn_params_map.get(meth) {
                    let caller_consts: &FxHashMap<String, String> = match enc_fn_opt {
                        Some(enc_fn) if fn_decls_with_vars.contains(&enc_fn) => {
                            caller_consts_cache.entry(enc_fn).or_insert_with(|| {
                                let mut chain = vec![enc_fn];
                                let mut cur = enc_fn;
                                while let Some(&parent) = parent_fn_map.get(&cur) {
                                    chain.push(parent);
                                    cur = parent;
                                }
                                let mut merged = file_consts.clone();
                                for &fid in chain.iter().rev() {
                                    if fn_decls_with_vars.contains(&fid) {
                                        collect_local_ts_consts(
                                            arena,
                                            fid,
                                            src,
                                            &mut merged,
                                            0,
                                            &mut kids_stack,
                                        );
                                    }
                                }
                                merged
                            })
                        }
                        _ => &file_consts,
                    };
                    let args = arena.children_of(*arguments);
                    for (idx, &arg_id) in args.iter().enumerate() {
                        if let Some(&pname) = pnames.get(idx) {
                            let expr_id = unwrap_arg_expr(arena, arg_id);
                            if let Some(val) =
                                resolve_ts_expr_str(arena, expr_id, src, caller_consts, 0)
                            {
                                fn_param_consts
                                    .entry(meth)
                                    .or_default()
                                    .insert(pname, val);
                            }
                        }
                    }
                }
            }
        }
    }

    fn eval_config_or_str(
        arena: &UastArena,
        id: NodeId,
        src: &str,
        consts: &FxHashMap<String, String>,
    ) -> Option<(String, bool)> {
        let id = unwrap_arg_expr(arena, id);
        if let Some(s) = resolve_ts_expr_str(arena, id, src, consts, 0) {
            return Some((s, false));
        }
        let n = arena.get(id)?;
        match &n.payload {
            NodePayload::CallExpression {
                method, arguments, ..
            } => {
                let meth = arena.slice_trimmed(*method, src);
                if matches!(
                    meth,
                    "getString" | "get" | "getOrThrow" | "getNumber" | "getBoolean"
                ) && let Some(&arg0) = arena.children_of(*arguments).first()
                    && let Some(s) = extract_uast_string_arg(arena, arg0, src)
                {
                    return Some((s, false));
                }
                None
            }
            NodePayload::IdentifierExpression { .. }
            | NodePayload::MemberAccessExpression { .. } => {
                let raw = expr_uast_text(arena, id, src);
                if let Some(v) = consts.get(&raw) {
                    return Some((v.clone(), false));
                }
                is_valid_ts_ident_path(&raw).then_some((raw, true))
            }
            _ => None,
        }
    }

    fn emit_topic_node<'a>(
        file_path: &str,
        out: &mut UastExtractOutput<'a>,
        seen_nodes: &mut FxHashSet<String>,
        seen_refs: &mut FxHashSet<(String, String, RelationshipKind)>,
        enclosing: &str,
        broker: &str,
        channel: &str,
        is_symbolic: bool,
        rel: RelationshipKind,
        line: u32,
    ) {
        if channel.is_empty() {
            return;
        }
        let tid = ids::topic_id(broker, channel);
        if seen_nodes.insert(tid.clone()) {
            let mut tn = ExtractedNode::new(&tid, NodeKind::Topic, channel)
                .with_path(file_path)
                .with_file_path(file_path)
                .with_prop("broker", json!(broker))
                .with_prop("channel", json!(channel));
            if is_symbolic {
                tn = tn.with_prop("target_kind", json!("symbol_expr"));
            }
            out.parsed.add_node(tn);
        }
        out.parsed.add_edge(ExtractedEdge::new(enclosing, &tid, rel));
        let ref_tgt = format!("{broker}:{channel}");
        if seen_refs.insert((enclosing.to_owned(), ref_tgt.clone(), rel)) {
            out.parsed
                .add_unresolved(UnresolvedRef::new(enclosing, ref_tgt, rel).with_line(line));
        }
    }

    let mut injected_queues: FxHashMap<(String, String), (String, bool)> = FxHashMap::default();
    let mut pubsub_topic_vars: FxHashMap<String, (String, bool)> = FxHashMap::default();
    let mut rabbit_queue_vars: FxHashMap<String, (String, bool)> = FxHashMap::default();
    let mut axios_base_urls: FxHashMap<String, String> = FxHashMap::default();
    let needs_field_consts = flags.has_pubsub
        || flags.has_rabbit
        || flags.has_axios
        || has_inject_queue_or_rabbit_create;
    let mut field_consts_owned: Option<FxHashMap<String, String>> = None;

    if needs_field_consts && !state_candidates.is_empty() {
        let mut field_consts = file_consts.clone();
        for (kind, enc_type, nid) in state_candidates {
            let Some(node) = arena.get(nid) else {
                continue;
            };
            match (kind, &node.payload) {
                (
                    Pass1StateKind::Constructor,
                    NodePayload::FunctionDeclaration { parameters, .. },
                ) => {
                    if let Some(ty) = enc_type {
                        for &pid in arena.children_of(*parameters) {
                            if let Some(pn) = arena.get(pid)
                                && let NodePayload::ParameterDeclaration {
                                    name: pns,
                                    annotations,
                                    ..
                                } = &pn.payload
                            {
                                let pname = arena.slice_trimmed(*pns, src);
                                if pname.is_empty() {
                                    continue;
                                }
                                for &aid in arena.children_of(*annotations) {
                                    if let Some(an) = arena.get(aid)
                                        && let NodePayload::Annotation {
                                            name: aname,
                                            arguments,
                                        } = &an.payload
                                    {
                                        let dn = short_name(arena.slice_trimmed(*aname, src));
                                        if dn == "InjectQueue"
                                            && let Some(&arg0) = arena.children_of(*arguments).first()
                                            && let Some(spec) =
                                                eval_config_or_str(arena, arg0, src, &field_consts)
                                        {
                                            injected_queues.insert(
                                                (ty.to_owned(), pname.to_owned()),
                                                spec.clone(),
                                            );
                                            injected_queues.insert(
                                                (ty.to_owned(), format!("this.{pname}")),
                                                spec,
                                            );
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
                (
                    Pass1StateKind::Assignment,
                    NodePayload::AssignmentExpression {
                        left: Some(lhs),
                        right: Some(rhs),
                        ..
                    },
                ) => {
                    let ltxt = expr_uast_text(arena, *lhs, src);
                    if !ltxt.is_empty() {
                        if let Some(ty) = enc_type
                            && let Some(rident) = extract_ident_name(arena, *rhs, src)
                            && let Some(qspec) =
                                injected_queues.get(&(ty.to_owned(), rident.to_owned())).cloned()
                        {
                            injected_queues.insert((ty.to_owned(), ltxt.clone()), qspec);
                        }
                        if let Some((val, is_sym)) = eval_config_or_str(arena, *rhs, src, &field_consts)
                            && !is_sym
                        {
                            field_consts.insert(ltxt.clone(), val);
                        }
                        let rhs_call_id = match arena.get(*rhs).map(|n| &n.payload) {
                            Some(NodePayload::UnaryExpression {
                                operand: Some(inner), ..
                            }) => *inner,
                            _ => *rhs,
                        };
                        if let Some(rn) = arena.get(rhs_call_id)
                            && let NodePayload::CallExpression {
                                method, arguments, ..
                            } = &rn.payload
                        {
                            let rm = arena.slice_trimmed(*method, src);
                            let rargs = arena.children_of(*arguments);
                            if flags.has_pubsub
                                && rm == "topic"
                                && let Some(&a0) = rargs.first()
                                && let Some(tspec) =
                                    eval_config_or_str(arena, a0, src, &field_consts)
                            {
                                pubsub_topic_vars.insert(ltxt.clone(), tspec);
                            } else if rm == "createQueue"
                                && let Some(&a0) = rargs.first()
                                && let Some(qspec) =
                                    eval_config_or_str(arena, a0, src, &field_consts)
                            {
                                rabbit_queue_vars.insert(ltxt.clone(), qspec);
                            } else if flags.has_axios
                                && rm == "create"
                                && let Some(&a0) = rargs.first()
                            {
                                let a0e = unwrap_arg_expr(arena, a0);
                                if let Some(base_node) =
                                    find_obj_prop_value_node(arena, a0e, src, "baseURL")
                                    && let Some((bval, _)) =
                                        eval_config_or_str(arena, base_node, src, &field_consts)
                                {
                                    axios_base_urls.insert(ltxt, bval);
                                }
                            }
                        }
                    }
                }
                (
                    Pass1StateKind::VarCall,
                    NodePayload::VariableDeclaration {
                        name,
                        initializer: Some(init_id),
                        ..
                    },
                ) => {
                    let vname = arena.slice_trimmed(*name, src);
                    if !vname.is_empty() {
                        let rhs_call_id = match arena.get(*init_id).map(|n| &n.payload) {
                            Some(NodePayload::UnaryExpression {
                                operand: Some(inner), ..
                            }) => *inner,
                            _ => *init_id,
                        };
                        if let Some(rn) = arena.get(rhs_call_id)
                            && let NodePayload::CallExpression {
                                method, arguments, ..
                            } = &rn.payload
                        {
                            let rm = arena.slice_trimmed(*method, src);
                            let rargs = arena.children_of(*arguments);
                            if flags.has_pubsub
                                && rm == "topic"
                                && let Some(&a0) = rargs.first()
                                && let Some(tspec) =
                                    eval_config_or_str(arena, a0, src, &field_consts)
                            {
                                pubsub_topic_vars.insert(vname.to_owned(), tspec);
                            } else if rm == "createQueue"
                                && let Some(&a0) = rargs.first()
                                && let Some(qspec) =
                                    eval_config_or_str(arena, a0, src, &field_consts)
                            {
                                rabbit_queue_vars.insert(vname.to_owned(), qspec);
                            } else if flags.has_axios
                                && rm == "create"
                                && let Some(&a0) = rargs.first()
                            {
                                let a0e = unwrap_arg_expr(arena, a0);
                                if let Some(base_node) =
                                    find_obj_prop_value_node(arena, a0e, src, "baseURL")
                                    && let Some((bval, _)) =
                                        eval_config_or_str(arena, base_node, src, &field_consts)
                                {
                                    axios_base_urls.insert(vname.to_owned(), bval);
                                }
                            }
                        }
                    }
                }
                _ => {}
            }
        }
        field_consts_owned = Some(field_consts);
    }

    let field_consts_ref: &FxHashMap<String, String> =
        field_consts_owned.as_ref().unwrap_or(&file_consts);

    // Build single zero-alloc lookup map `method_name -> [(owner_type_name, id)]`.
    let mut fn_ids: FxHashMap<String, Vec<(String, String)>> = FxHashMap::default();
    for m in &out.semantics.methods {
        fn_ids
            .entry(m.method_name.to_owned())
            .or_default()
            .push((m.owner_type_name.clone(), m.method_id.clone()));
    }
    for n in &out.parsed.nodes {
        if n.kind == NodeKind::Function {
            fn_ids
                .entry(n.name.clone())
                .or_default()
                .push((String::new(), n.id.clone()));
        }
    }

    #[inline]
    fn resolve_fn_id_cow<'m>(
        fn_ids: &'m FxHashMap<String, Vec<(String, String)>>,
        file_path: &str,
        enc_type: Option<&str>,
        fname: &str,
    ) -> std::borrow::Cow<'m, str> {
        if let Some(list) = fn_ids.get(fname) {
            let enc_key = enc_type.unwrap_or("");
            if let Some((_, fid)) = list.iter().find(|(owner, _)| owner == enc_key) {
                return std::borrow::Cow::Borrowed(fid.as_str());
            }
            if !enc_key.is_empty()
                && let Some((_, fid)) = list.iter().find(|(owner, _)| owner.is_empty())
            {
                return std::borrow::Cow::Borrowed(fid.as_str());
            }
            if let Some((_, fid)) = list.first() {
                return std::borrow::Cow::Borrowed(fid.as_str());
            }
        }
        let qualified = match enc_type {
            Some(ty) => format!("{ty}.{fname}"),
            None => fname.to_owned(),
        };
        std::borrow::Cow::Owned(ids::function_id(file_path, &qualified))
    }

    struct Pass2Ctx<'a, 'ar, 'b> {
        arena: &'ar UastArena,
        ctx: &'b SemanticFileContext<'a>,
        src: &'ar str,
        project_name: &'b str,
        file_id: &'b str,
        flags: &'b JsImportFlags,
        is_express_only: bool,
        is_knex_imported: bool,
        fn_param_consts: &'b FxHashMap<&'ar str, FxHashMap<&'ar str, String>>,
        fn_decls_with_vars: &'b FxHashSet<NodeId>,
        knex_vars: &'b FxHashSet<String>,
        local_obj_vars: &'b FxHashSet<String>,
        cjs_imported_idents: &'b FxHashSet<String>,
        fn_ids: &'b FxHashMap<String, Vec<(String, String)>>,
        injected_queues: &'b FxHashMap<(String, String), (String, bool)>,
        field_consts: &'b FxHashMap<String, String>,
        pubsub_topic_vars: &'b FxHashMap<String, (String, bool)>,
        rabbit_queue_vars: &'b FxHashMap<String, (String, bool)>,
        axios_base_urls: &'b FxHashMap<String, String>,
        kids_stack: &'b mut Vec<NodeId>,
        out: &'b mut UastExtractOutput<'a>,
        seen_nodes: &'b mut FxHashSet<String>,
        seen_refs: &'b mut FxHashSet<(String, String, RelationshipKind)>,
    }

    fn walk_pass2<'a, 'ar, 'b>(
        p: &mut Pass2Ctx<'a, 'ar, 'b>,
        nid: NodeId,
        enc_fn: &str,
        enc_fn_no_lambda: &str,
        enc_type: Option<&'ar str>,
        consts_ref: &FxHashMap<String, String>,
        fn_params: &FxHashSet<&'ar str>,
    ) {
        let Some(node) = p.arena.get(nid) else {
            return;
        };
        let arena = p.arena;
        let src = p.src;
        let mut owned_enc_fn: Option<std::borrow::Cow<'_, str>> = None;
        let mut owned_no_lambda: Option<std::borrow::Cow<'_, str>> = None;
        let mut next_type = enc_type;
        let mut local_consts: Option<FxHashMap<String, String>> = None;
        let mut next_params_owned: Option<FxHashSet<&'ar str>> = None;

        match &node.payload {
            NodePayload::TypeDeclaration { name, .. } => {
                let tname = arena.slice_trimmed(*name, src);
                if !tname.is_empty() {
                    next_type = Some(tname);
                }
            }
            NodePayload::FunctionDeclaration {
                name, parameters, ..
            } => {
                let fname = arena.slice_trimmed(*name, src);
                if !fname.is_empty() {
                    let fid = resolve_fn_id_cow(p.fn_ids, p.ctx.file_path, enc_type, fname);
                    owned_no_lambda = Some(std::borrow::Cow::Owned(fid.as_ref().to_owned()));
                    owned_enc_fn = Some(fid);

                    if p.flags.has_remix && enc_type.is_none() && matches!(fname, "loader" | "action")
                    {
                        let (line, _) = node.span.start_pos_1based();
                        let verb = if fname == "loader" { "GET" } else { "POST" };
                        let route = format!("/{fname}");
                        let ep_id = ids::endpoint_id(p.project_name, verb, &route);
                        if p.seen_nodes.insert(ep_id.clone()) {
                            p.out.parsed.add_node(
                                ExtractedNode::new(
                                    &ep_id,
                                    NodeKind::Endpoint,
                                    format!("{verb}:{route}"),
                                )
                                .with_path(p.ctx.file_path)
                                .with_file_path(p.ctx.file_path)
                                .with_prop("http_method", json!(verb))
                                .with_prop("route", json!(route))
                                .with_prop("framework", json!("remix"))
                                .with_line_range(line, line),
                            );
                            p.out.parsed.add_edge(ExtractedEdge::new(
                                p.file_id,
                                &ep_id,
                                RelationshipKind::Exposes,
                            ));
                        }
                        if p.seen_refs.insert((
                            p.file_id.to_owned(),
                            route.clone(),
                            RelationshipKind::Exposes,
                        )) {
                            p.out.parsed.add_unresolved(
                                UnresolvedRef::new(p.file_id, route, RelationshipKind::Exposes)
                                    .with_line(line),
                            );
                        }
                    }
                }
                let has_pconsts = !fname.is_empty() && p.fn_param_consts.contains_key(fname);
                if p.fn_decls_with_vars.contains(&nid) || has_pconsts {
                    let mut merged = consts_ref.clone();
                    if has_pconsts
                        && let Some(pconsts) = p.fn_param_consts.get(fname)
                    {
                        for (&pk, pv) in pconsts {
                            merged.insert(pk.to_owned(), pv.clone());
                        }
                    }
                    collect_local_ts_consts(arena, nid, src, &mut merged, 0, p.kids_stack);
                    local_consts = Some(merged);
                }
                if p.flags.has_rabbit {
                    let param_kids = arena.children_of(*parameters);
                    if !param_kids.is_empty() {
                        let mut params_set = fn_params.clone();
                        for &pid in param_kids {
                            if let Some(pn) = arena.get(pid)
                                && let NodePayload::ParameterDeclaration { name: pns, .. } =
                                    &pn.payload
                            {
                                let pname = arena.slice_trimmed(*pns, src);
                                if !pname.is_empty() {
                                    params_set.insert(pname);
                                }
                            }
                        }
                        next_params_owned = Some(params_set);
                    }
                }
            }
            NodePayload::LambdaExpression {
                name, parameters, ..
            } => {
                let fname = arena.slice_trimmed(*name, src);
                if !fname.is_empty() {
                    owned_enc_fn =
                        Some(resolve_fn_id_cow(p.fn_ids, p.ctx.file_path, enc_type, fname));
                }
                if p.flags.has_rabbit {
                    let param_kids = arena.children_of(*parameters);
                    if !param_kids.is_empty() {
                        let mut params_set = fn_params.clone();
                        for &pid in param_kids {
                            if let Some(pn) = arena.get(pid)
                                && let NodePayload::ParameterDeclaration { name: pns, .. } =
                                    &pn.payload
                            {
                                let pname = arena.slice_trimmed(*pns, src);
                                if !pname.is_empty() {
                                    params_set.insert(pname);
                                }
                            }
                        }
                        next_params_owned = Some(params_set);
                    }
                }
            }
            NodePayload::UiElement { tag_name, .. } => {
                let tag = arena.slice_trimmed(*tag_name, src);
                if tag.bytes().next().is_some_and(|b| b.is_ascii_uppercase()) {
                    let (line_no, _) = node.span.start_pos_1based();
                    for rel_kind in [RelationshipKind::Renders, RelationshipKind::Calls] {
                        if p.seen_refs.insert((
                            enc_fn_no_lambda.to_owned(),
                            tag.to_owned(),
                            rel_kind,
                        )) {
                            p.out.parsed.add_unresolved(
                                UnresolvedRef::new(enc_fn_no_lambda, tag, rel_kind)
                                    .with_line(line_no),
                            );
                        }
                    }
                }
            }
            NodePayload::KeyValueExpression {
                key,
                value: Some(vid),
            } if p.flags.has_trpc => {
                let kname = strip_js_quotes(arena.slice_trimmed(*key, src)).trim();
                if !kname.is_empty()
                    && let Some(vn) = arena.get(*vid)
                    && let NodePayload::CallExpression { method, .. } = &vn.payload
                {
                    let vm = arena.slice_trimmed(*method, src);
                    if matches!(vm, "query" | "mutation" | "subscription") {
                        let (line, _) = node.span.start_pos_1based();
                        let verb = if vm == "query" { "GET" } else { "POST" };
                        let route = format!("/trpc/{kname}");
                        let ep_id = ids::endpoint_id(p.project_name, verb, &route);
                        if p.seen_nodes.insert(ep_id.clone()) {
                            p.out.parsed.add_node(
                                ExtractedNode::new(
                                    &ep_id,
                                    NodeKind::Endpoint,
                                    format!("{verb}:{route}"),
                                )
                                .with_path(p.ctx.file_path)
                                .with_file_path(p.ctx.file_path)
                                .with_prop("http_method", json!(verb))
                                .with_prop("route", json!(route))
                                .with_prop("framework", json!("trpc"))
                                .with_line_range(line, line),
                            );
                            p.out.parsed.add_edge(ExtractedEdge::new(
                                p.file_id,
                                &ep_id,
                                RelationshipKind::Exposes,
                            ));
                        }
                        if p.seen_refs.insert((
                            p.file_id.to_owned(),
                            route.clone(),
                            RelationshipKind::Exposes,
                        )) {
                            p.out.parsed.add_unresolved(
                                UnresolvedRef::new(p.file_id, route, RelationshipKind::Exposes)
                                    .with_line(line),
                            );
                        }
                    }
                }
            }
            NodePayload::CallExpression {
                kind,
                callee,
                receiver,
                method,
                arguments,
                ..
            } => {
                let recv_str = arena.slice_trimmed(*receiver, src);
                let meth_str = arena.slice_trimmed(*method, src);
                let (line, _) = node.span.start_pos_1based();
                let args = arena.children_of(*arguments);

                // A. File/local const template resolution for `fetch` / HTTP calls & Angular HttpClient
                let is_ng_http_call = p.flags.has_angular_http
                    && contains_ascii_ci(recv_str, "http")
                    && matches!(
                        meth_str,
                        "get"
                            | "post"
                            | "put"
                            | "delete"
                            | "patch"
                            | "head"
                            | "options"
                            | "request"
                            | "jsonp"
                    );
                if (matches!(meth_str, "fetch" | "get" | "post" | "put" | "delete" | "patch")
                    || is_ng_http_call)
                    && let Some(&arg0) = args.first()
                {
                    let expr_id = unwrap_arg_expr(arena, arg0);
                    let verb = if matches!(meth_str, "fetch" | "jsonp") {
                        "GET"
                    } else {
                        meth_str
                    };
                    if let Some(resolved) =
                        resolve_ts_expr_str(arena, expr_id, src, consts_ref, 0)
                        && (resolved.starts_with("http://") || resolved.starts_with("https://"))
                    {
                        if resolved.contains('{')
                            || crate::canonical::is_unresolved_template_topic(&resolved)
                        {
                            crate::ast_common::emit_unresolved_external_service_call(
                                &mut p.out.parsed,
                                p.ctx.file_path,
                                enc_fn,
                                &resolved,
                                ce_ontology::TargetRefKind::TemplateExpr,
                                &verb.to_ascii_uppercase(),
                                line,
                            );
                        } else if let Some(uri) = crate::uri::parse_uri(&resolved) {
                            let scheme_low = uri.scheme.to_ascii_lowercase();
                            let eid = format!("ws:es:{scheme_low}:{}:{}", uri.host, uri.path);
                            if p.seen_nodes.insert(eid.clone()) {
                                let mut en =
                                    ExtractedNode::new(&eid, NodeKind::ExternalService, uri.host)
                                        .with_path(p.ctx.file_path)
                                        .with_file_path(p.ctx.file_path)
                                        .with_prop("scheme", json!(scheme_low))
                                        .with_prop("host", json!(uri.host))
                                        .with_prop("target", json!(resolved))
                                        .with_prop("http_method", json!(verb.to_ascii_uppercase()));
                                if let Some(port) = uri.port {
                                    en = en.with_prop("port", json!(port));
                                }
                                p.out.parsed.add_node(en);
                            }
                            p.out.parsed.add_edge(
                                ExtractedEdge::new(enc_fn, &eid, RelationshipKind::ServiceCall)
                                    .with_prop("http_method", json!(verb.to_ascii_uppercase()))
                                    .with_prop("url", json!(resolved))
                                    .with_prop("line", json!(line)),
                            );
                        }
                    } else if is_ng_http_call {
                        let raw_target =
                            extract_uast_string_arg(arena, expr_id, src).unwrap_or_else(|| {
                                arena
                                    .get(expr_id)
                                    .map(|n| arena.slice_trimmed(n.span.slice(), src).to_owned())
                                    .unwrap_or_default()
                            });
                        let trimmed = raw_target.trim();
                        if !trimmed.is_empty()
                            && trimmed != "/"
                            && !trimmed.contains('\n')
                            && trimmed.len() <= 500
                        {
                            let tkind = if trimmed.starts_with('/') {
                                ce_ontology::TargetRefKind::RelativeRoute
                            } else if trimmed.contains("${")
                                || trimmed.contains('{')
                                || trimmed.contains('+')
                            {
                                ce_ontology::TargetRefKind::TemplateExpr
                            } else {
                                ce_ontology::TargetRefKind::SymbolExpr
                            };
                            let emit_target = if tkind == ce_ontology::TargetRefKind::SymbolExpr {
                                trimmed.strip_suffix("()").unwrap_or(trimmed).trim()
                            } else {
                                trimmed
                            };
                            crate::ast_common::emit_unresolved_external_service_call(
                                &mut p.out.parsed,
                                p.ctx.file_path,
                                enc_fn,
                                emit_target,
                                tkind,
                                &verb.to_ascii_uppercase(),
                                line,
                            );
                        }
                    } else if (contains_ascii_ci(recv_str, "client")
                        || contains_ascii_ci(recv_str, "axios")
                        || contains_ascii_ci(recv_str, "apiclient")
                        || contains_ascii_ci(recv_str, "rest"))
                        && let Some(obj_url) =
                            extract_obj_prop_from_uast(arena, expr_id, src, "url")
                    {
                        let trimmed = obj_url.trim();
                        if !trimmed.is_empty()
                            && trimmed != "/"
                            && !trimmed.contains('\n')
                            && trimmed.len() <= 500
                        {
                            if trimmed.starts_with("http://") || trimmed.starts_with("https://") {
                                if trimmed.contains('{')
                                    || crate::canonical::is_unresolved_template_topic(trimmed)
                                {
                                    crate::ast_common::emit_unresolved_external_service_call(
                                        &mut p.out.parsed,
                                        p.ctx.file_path,
                                        enc_fn,
                                        trimmed,
                                        ce_ontology::TargetRefKind::TemplateExpr,
                                        &verb.to_ascii_uppercase(),
                                        line,
                                    );
                                } else if let Some(uri) = crate::uri::parse_uri(trimmed) {
                                    let scheme_low = uri.scheme.to_ascii_lowercase();
                                    let eid = format!("ws:es:{scheme_low}:{}:{}", uri.host, uri.path);
                                    if p.seen_nodes.insert(eid.clone()) {
                                        let mut en = ExtractedNode::new(
                                            &eid,
                                            NodeKind::ExternalService,
                                            uri.host,
                                        )
                                        .with_path(p.ctx.file_path)
                                        .with_file_path(p.ctx.file_path)
                                        .with_prop("scheme", json!(scheme_low))
                                        .with_prop("host", json!(uri.host))
                                        .with_prop("target", json!(trimmed))
                                        .with_prop(
                                            "http_method",
                                            json!(verb.to_ascii_uppercase()),
                                        );
                                        if let Some(port) = uri.port {
                                            en = en.with_prop("port", json!(port));
                                        }
                                        p.out.parsed.add_node(en);
                                    }
                                    p.out.parsed.add_edge(
                                        ExtractedEdge::new(
                                            enc_fn,
                                            &eid,
                                            RelationshipKind::ServiceCall,
                                        )
                                        .with_prop("http_method", json!(verb.to_ascii_uppercase()))
                                        .with_prop("url", json!(trimmed))
                                        .with_prop("line", json!(line)),
                                    );
                                }
                            } else {
                                let tkind = if trimmed.starts_with('/') {
                                    ce_ontology::TargetRefKind::RelativeRoute
                                } else if trimmed.contains("${")
                                    || trimmed.contains('{')
                                    || trimmed.contains('+')
                                {
                                    ce_ontology::TargetRefKind::TemplateExpr
                                } else {
                                    ce_ontology::TargetRefKind::SymbolExpr
                                };
                                crate::ast_common::emit_unresolved_external_service_call(
                                    &mut p.out.parsed,
                                    p.ctx.file_path,
                                    enc_fn,
                                    trimmed,
                                    tkind,
                                    &verb.to_ascii_uppercase(),
                                    line,
                                );
                            }
                        }
                    }
                }

                // B. `new ApolloClient({ uri: 'http://...' })`
                if *kind == ce_uast::CallSyntaxKind::Constructor
                    && meth_str == "ApolloClient"
                    && let Some(&arg0) = args.first()
                {
                    let expr_id = unwrap_arg_expr(arena, arg0);
                    if let Some(uri) = extract_obj_prop_from_uast(arena, expr_id, src, "uri")
                        && (uri.starts_with("http://") || uri.starts_with("https://"))
                    {
                        emit_external_service_call_with_props(
                            &mut p.out.parsed,
                            p.ctx.file_path,
                            enc_fn,
                            &uri,
                            "POST",
                            &uri,
                            line,
                            Some("GRAPHQL"),
                        );
                    }
                }

                // C. CommonJS `require('./...')` & dynamic `import('./...')` -> `File -[:DEPENDS_ON]-> target`
                if matches!(meth_str, "require" | "import")
                    && recv_str.is_empty()
                    && let Some(&arg0) = args.first()
                    && let Some(req_path) = extract_uast_string_arg(arena, arg0, src)
                    && req_path.starts_with('.')
                    && p.seen_refs.insert((
                        p.file_id.to_owned(),
                        req_path.clone(),
                        RelationshipKind::DependsOn,
                    ))
                {
                    p.out.parsed.add_unresolved(
                        UnresolvedRef::new(p.file_id, req_path, RelationshipKind::DependsOn)
                            .with_line(line),
                    );
                }

                // D. Higher-order callback arguments for CJS imported functions
                if !p.cjs_imported_idents.is_empty()
                    && matches!(meth_str, "map" | "forEach" | "filter" | "flatMap" | "reduce")
                    && let Some(&arg0) = args.first()
                {
                    let expr_id = unwrap_arg_expr(arena, arg0);
                    if let Some(ident) = extract_ident_name(arena, expr_id, src)
                        && p.cjs_imported_idents.contains(ident)
                        && p.seen_refs.insert((
                            enc_fn.to_owned(),
                            ident.to_owned(),
                            RelationshipKind::Calls,
                        ))
                    {
                        p.out.parsed.add_unresolved(
                            UnresolvedRef::new(enc_fn, ident, RelationshipKind::Calls)
                                .with_line(line),
                        );
                    }
                }

                // E. Knex `k('products')` -> Table node `products`
                if p.is_knex_imported
                    && recv_str.is_empty()
                    && (p.knex_vars.contains(meth_str) || meth_str == "knex")
                    && let Some(&arg0) = args.first()
                    && let Some(tbl) = extract_uast_string_arg(arena, arg0, src)
                    && !tbl.is_empty()
                {
                    let tid = ids::table_id(&tbl);
                    if p.seen_nodes.insert(tid.clone()) {
                        p.out.parsed.add_node(
                            ExtractedNode::new(&tid, NodeKind::Table, &tbl)
                                .with_path(p.ctx.file_path)
                                .with_file_path(p.ctx.file_path)
                                .with_line_range(line, line),
                        );
                    }
                    p.out.parsed.add_edge(ExtractedEdge::new(
                        enc_fn,
                        &tid,
                        RelationshipKind::UsesDb,
                    ));
                }

                // F. Express / Fastify / Koa route handler TRIGGERS edges
                if p.is_express_only
                    && matches!(
                        meth_str,
                        "get" | "post" | "put" | "delete" | "del" | "patch" | "options" | "head" | "all"
                    )
                    && let Some(&arg0) = args.first()
                    && let Some(route_raw) = extract_uast_string_arg(arena, arg0, src)
                    && (route_raw.starts_with('/') || route_raw.starts_with('*'))
                {
                    let http_method = if meth_str == "del" {
                        "DELETE".to_owned()
                    } else {
                        meth_str.to_ascii_uppercase()
                    };
                    let route = normalize_http_route("", &route_raw);
                    let ep_id = ids::endpoint_id(p.project_name, &http_method, &route);
                    if p.seen_nodes.insert(ep_id.clone()) {
                        p.out.parsed.add_node(
                            ExtractedNode::new(
                                &ep_id,
                                NodeKind::Endpoint,
                                format!("{http_method}:{route}"),
                            )
                            .with_path(p.ctx.file_path)
                            .with_file_path(p.ctx.file_path)
                            .with_prop("http_method", json!(http_method))
                            .with_prop("route", json!(route))
                            .with_prop("framework", json!("express"))
                            .with_line_range(line, line),
                        );
                        p.out.parsed.add_edge(ExtractedEdge::new(
                            p.file_id,
                            &ep_id,
                            RelationshipKind::Exposes,
                        ));
                    }
                    for &handler_arg in args.iter().skip(1) {
                        let expr_id = unwrap_arg_expr(arena, handler_arg);
                        if let Some(hname) = extract_ident_name(arena, expr_id, src)
                            && p.seen_refs.insert((
                                ep_id.clone(),
                                hname.to_owned(),
                                RelationshipKind::Triggers,
                            ))
                        {
                            p.out.parsed.add_unresolved(
                                UnresolvedRef::new(&ep_id, hname, RelationshipKind::Triggers)
                                    .with_line(line),
                            );
                        }
                    }
                }

                // G. Frontend EntryPoint targets
                if matches!(
                    meth_str,
                    "createApp" | "bootstrapApplication" | "bootstrapModule" | "mount"
                ) && let Some(&arg0) = args.first()
                {
                    let expr_id = unwrap_arg_expr(arena, arg0);
                    if let Some(target_ident) = extract_ident_name(arena, expr_id, src) {
                        let ep_id = match meth_str {
                            "createApp" => ids::entrypoint_id(p.project_name, "Vue", "Root"),
                            "bootstrapApplication" | "bootstrapModule" => {
                                ids::entrypoint_id(p.project_name, "Angular", "Bootstrap")
                            }
                            _ => ids::entrypoint_id(p.project_name, "Frontend", "Mount"),
                        };
                        if meth_str == "createApp" && p.local_obj_vars.contains(target_ident) {
                            let comp_id = ids::type_id(p.ctx.file_path, target_ident);
                            if p.seen_nodes.insert(comp_id.clone()) {
                                p.out.parsed.add_node(
                                    ExtractedNode::new(&comp_id, NodeKind::Type, target_ident)
                                        .with_path(p.ctx.file_path)
                                        .with_file_path(p.ctx.file_path)
                                        .with_language("typescript")
                                        .with_symbol(target_ident)
                                        .with_prop("type_kind", json!("component"))
                                        .with_line_range(line, line),
                                );
                                p.out.parsed.add_edge(ExtractedEdge::new(
                                    p.file_id,
                                    &comp_id,
                                    RelationshipKind::Contains,
                                ));
                            }
                        }
                        let target_kinds: &[RelationshipKind] = match meth_str {
                            "bootstrapApplication" | "bootstrapModule" => {
                                &[RelationshipKind::UsesType]
                            }
                            "createApp" if p.local_obj_vars.contains(target_ident) => {
                                &[RelationshipKind::UsesType]
                            }
                            _ => &[RelationshipKind::Calls, RelationshipKind::UsesType],
                        };
                        for &rel_kind in target_kinds {
                            if p.seen_refs.insert((
                                ep_id.clone(),
                                target_ident.to_owned(),
                                rel_kind,
                            )) {
                                p.out.parsed.add_unresolved(
                                    UnresolvedRef::new(&ep_id, target_ident, rel_kind)
                                        .with_line(line),
                                );
                            }
                        }
                    }
                } else if meth_str == "render"
                    && let Some(&arg0) = args.first()
                {
                    let expr_id = unwrap_arg_expr(arena, arg0);
                    if let Some(app_name) = extract_react_render_target(arena, expr_id, src) {
                        let ep_id = ids::entrypoint_id(p.project_name, "React", "Root");
                        for rel_kind in [RelationshipKind::Calls, RelationshipKind::UsesType] {
                            if p.seen_refs.insert((ep_id.clone(), app_name.clone(), rel_kind)) {
                                p.out.parsed.add_unresolved(
                                    UnresolvedRef::new(&ep_id, app_name.clone(), rel_kind)
                                        .with_line(line),
                                );
                            }
                        }
                    }
                } else if meth_str == "defineConfig"
                    && let Some(&arg0) = args.first()
                {
                    let expr_id = unwrap_arg_expr(arena, arg0);
                    let ep_id = ids::entrypoint_id(p.project_name, "Build", "Config");
                    collect_vite_plugins(arena, expr_id, src, &ep_id, line, p.out, p.seen_refs);
                }

                // H. Pothos GraphQL
                if p.flags.has_pothos {
                    handle_pothos_call(
                        arena,
                        nid,
                        meth_str,
                        args,
                        p.ctx,
                        p.project_name,
                        p.file_id,
                        line,
                        p.out,
                        p.seen_nodes,
                        p.seen_refs,
                    );
                }

                // I. Apollo hook `use*Query` / `use*Mutation`
                if p.flags.has_apollo
                    && meth_str.starts_with("use")
                    && (meth_str.ends_with("Query") || meth_str.ends_with("Mutation"))
                {
                    if let Some(&arg0) = args.first() {
                        let expr_id = unwrap_arg_expr(arena, arg0);
                        if let Some(doc_ident) = extract_ident_name(arena, expr_id, src)
                            && p.seen_refs.insert((
                                enc_fn.to_owned(),
                                doc_ident.to_owned(),
                                RelationshipKind::Calls,
                            ))
                        {
                            p.out.parsed.add_unresolved(
                                UnresolvedRef::new(enc_fn, doc_ident, RelationshipKind::Calls)
                                    .with_line(line),
                            );
                        }
                    }
                    let is_generic_apollo_hook = matches!(
                        meth_str,
                        "useQuery" | "useMutation" | "useLazyQuery" | "useSubscription"
                    );
                    let stripped_prefix = meth_str.strip_prefix("use").unwrap_or(meth_str);
                    let base_op = stripped_prefix
                        .strip_suffix("Query")
                        .or_else(|| stripped_prefix.strip_suffix("Mutation"))
                        .unwrap_or(stripped_prefix);
                    if !is_generic_apollo_hook && !base_op.is_empty() {
                        let mut chars = base_op.chars();
                        if let Some(first) = chars.next() {
                            let camel = format!("{}{}", first.to_ascii_lowercase(), chars.as_str());
                            let target_res = format!("{camel}.resolve");
                            let source_id = enc_fn.to_owned();
                            for tgt in [&target_res, &camel] {
                                if p.seen_refs.insert((
                                    source_id.clone(),
                                    (*tgt).clone(),
                                    RelationshipKind::Calls,
                                )) {
                                    p.out.parsed.add_unresolved(
                                        UnresolvedRef::new(
                                            &source_id,
                                            (*tgt).clone(),
                                            RelationshipKind::Calls,
                                        )
                                        .with_line(line),
                                    );
                                }
                            }
                        }
                    }
                }

                // J. Drizzle ORM schema & queries
                if p.flags.has_drizzle
                    && matches!(
                        meth_str,
                        "pgTable" | "mysqlTable" | "sqliteTable" | "singlestoreTable"
                    )
                    && let Some(&arg0) = args.first()
                    && let Some(tbl_name) = extract_uast_string_arg(arena, arg0, src)
                    && !tbl_name.is_empty()
                {
                    let tid = ids::table_id(&tbl_name);
                    if p.seen_nodes.insert(tid.clone()) {
                        p.out.parsed.add_node(
                            ExtractedNode::new(&tid, NodeKind::Table, &tbl_name)
                                .with_path(p.ctx.file_path)
                                .with_file_path(p.ctx.file_path)
                                .with_line_range(line, line)
                                .with_prop("orm", json!("drizzle")),
                        );
                    }
                    p.out.parsed.add_edge(ExtractedEdge::new(
                        enc_fn,
                        &tid,
                        RelationshipKind::Defines,
                    ));
                }

                if p.flags.has_drizzle
                    && let Some(&arg0) = args.first()
                    && let Some(tbl_ident) =
                        extract_ident_name(arena, unwrap_arg_expr(arena, arg0), src)
                    && !tbl_ident.is_empty()
                {
                    let is_drizzle_read =
                        meth_str == "from" && contains_ascii_ci(recv_str, "select");
                    let is_drizzle_write = matches!(meth_str, "insert" | "update" | "delete");
                    if is_drizzle_read || is_drizzle_write {
                        let tid = ids::table_id(tbl_ident);
                        if p.seen_nodes.insert(tid.clone()) {
                            p.out.parsed.add_node(
                                ExtractedNode::new(&tid, NodeKind::Table, tbl_ident)
                                    .with_path(p.ctx.file_path)
                                    .with_file_path(p.ctx.file_path)
                                    .with_line_range(line, line),
                            );
                        }
                        let op = if is_drizzle_read {
                            "SELECT"
                        } else {
                            match meth_str {
                                "insert" => "INSERT",
                                "update" => "UPDATE",
                                "delete" => "DELETE",
                                _ => "WRITE",
                            }
                        };
                        let qname = format!("Drizzle: {meth_str}({tbl_ident})");
                        let qid = ids::symbol_id(
                            p.ctx.file_path,
                            NodeKind::Query,
                            &format!("drizzle_{meth_str}_{tbl_ident}_{line}"),
                        );
                        if p.seen_nodes.insert(qid.clone()) {
                            p.out.parsed.add_node(
                                ExtractedNode::new(&qid, NodeKind::Query, &qname)
                                    .with_path(p.ctx.file_path)
                                    .with_file_path(p.ctx.file_path)
                                    .with_line_range(line, line)
                                    .with_prop("engine", json!("Drizzle"))
                                    .with_prop("operation", json!(op)),
                            );
                        }
                        let rel = if is_drizzle_read {
                            RelationshipKind::ReadsFrom
                        } else {
                            RelationshipKind::WritesTo
                        };
                        p.out.parsed.add_edge(ExtractedEdge::new(
                            enc_fn,
                            &qid,
                            RelationshipKind::QueriesDb,
                        ));
                        p.out.parsed.add_edge(ExtractedEdge::new(&qid, &tid, rel));
                        p.out.parsed.add_edge(ExtractedEdge::new(enc_fn, &tid, rel));
                    }
                }

                // --- Extra semantics rules 1..8 ---
                // 1. BullMQ `@InjectQueue` field
                if !p.injected_queues.is_empty()
                    && matches!(meth_str, "add" | "addBulk" | "upsertJobScheduler")
                    && let Some(ty) = enc_type
                    && let Some((qname, is_sym)) =
                        p.injected_queues.get(&(ty.to_owned(), recv_str.to_owned()))
                {
                    emit_topic_node(
                        p.ctx.file_path,
                        p.out,
                        p.seen_nodes,
                        p.seen_refs,
                        enc_fn,
                        "bullmq",
                        qname,
                        *is_sym,
                        RelationshipKind::PublishesTo,
                        line,
                    );
                }

                // 2. GCP PubSub chained
                if p.flags.has_pubsub {
                    if matches!(meth_str, "publish" | "publishMessage" | "publishJSON") {
                        if let Some(cid) = callee
                            && let Some(cn) = arena.get(*cid)
                            && let NodePayload::MemberAccessExpression {
                                object: Some(obj_id),
                                ..
                            } = &cn.payload
                            && let Some(inner) = arena.get(*obj_id)
                            && let NodePayload::CallExpression {
                                method: im,
                                arguments: ia,
                                ..
                            } = &inner.payload
                            && arena.slice_trimmed(*im, src) == "topic"
                            && let Some(&ta0) = arena.children_of(*ia).first()
                            && let Some((tname, is_sym)) =
                                eval_config_or_str(arena, ta0, src, p.field_consts)
                        {
                            emit_topic_node(
                                p.ctx.file_path,
                                p.out,
                                p.seen_nodes,
                                p.seen_refs,
                                enc_fn,
                                "gcp",
                                &tname,
                                is_sym,
                                RelationshipKind::PublishesTo,
                                line,
                            );
                        } else if let Some((tname, is_sym)) = p.pubsub_topic_vars.get(recv_str) {
                            emit_topic_node(
                                p.ctx.file_path,
                                p.out,
                                p.seen_nodes,
                                p.seen_refs,
                                enc_fn,
                                "gcp",
                                tname,
                                *is_sym,
                                RelationshipKind::PublishesTo,
                                line,
                            );
                        } else if let Some(&a0) = args.first() {
                            let a0e = unwrap_arg_expr(arena, a0);
                            if let Some(tval_node) =
                                find_obj_prop_value_node(arena, a0e, src, "topicName").or_else(|| {
                                    find_obj_prop_value_node(arena, a0e, src, "topic")
                                })
                                && let Some((tname, is_sym)) =
                                    eval_config_or_str(arena, tval_node, src, p.field_consts)
                            {
                                emit_topic_node(
                                    p.ctx.file_path,
                                    p.out,
                                    p.seen_nodes,
                                    p.seen_refs,
                                    enc_fn,
                                    "gcp",
                                    &tname,
                                    is_sym,
                                    RelationshipKind::PublishesTo,
                                    line,
                                );
                            }
                        }
                    } else if meth_str == "on"
                        && let Some(cid) = callee
                        && let Some(cn) = arena.get(*cid)
                        && let NodePayload::MemberAccessExpression {
                            object: Some(obj_id),
                            ..
                        } = &cn.payload
                        && let Some(inner) = arena.get(*obj_id)
                        && let NodePayload::CallExpression {
                            method: im,
                            arguments: ia,
                            ..
                        } = &inner.payload
                        && arena.slice_trimmed(*im, src) == "subscription"
                        && let Some(&sa0) = arena.children_of(*ia).first()
                        && let Some((sname, is_sym)) =
                            eval_config_or_str(arena, sa0, src, p.field_consts)
                    {
                        emit_topic_node(
                            p.ctx.file_path,
                            p.out,
                            p.seen_nodes,
                            p.seen_refs,
                            enc_fn,
                            "gcp",
                            &sname,
                            is_sym,
                            RelationshipKind::SubscribesTo,
                            line,
                        );
                    }
                }

                // 3. RabbitMQ wrapper
                if let Some((qname, is_sym)) = p.rabbit_queue_vars.get(recv_str) {
                    if matches!(meth_str, "listen" | "consume") {
                        emit_topic_node(
                            p.ctx.file_path,
                            p.out,
                            p.seen_nodes,
                            p.seen_refs,
                            enc_fn,
                            "rabbitmq",
                            qname,
                            *is_sym,
                            RelationshipKind::SubscribesTo,
                            line,
                        );
                    } else if matches!(meth_str, "send" | "sendToQueue" | "publish") {
                        emit_topic_node(
                            p.ctx.file_path,
                            p.out,
                            p.seen_nodes,
                            p.seen_refs,
                            enc_fn,
                            "rabbitmq",
                            qname,
                            *is_sym,
                            RelationshipKind::PublishesTo,
                            line,
                        );
                    }
                } else if p.flags.has_rabbit
                    && matches!(meth_str, "sendToQueue" | "publish" | "consume")
                    && let Some(&a0) = args.first()
                    && let Some((qname, is_sym)) =
                        eval_config_or_str(arena, a0, src, p.field_consts)
                    && !(is_sym && fn_params.contains(qname.as_str()))
                    && !qname.contains("://")
                    && !qname.starts_with("http:")
                    && !qname.starts_with("https:")
                {
                    let rel = if meth_str == "consume" {
                        RelationshipKind::SubscribesTo
                    } else {
                        RelationshipKind::PublishesTo
                    };
                    emit_topic_node(
                        p.ctx.file_path,
                        p.out,
                        p.seen_nodes,
                        p.seen_refs,
                        enc_fn,
                        "rabbitmq",
                        &qname,
                        is_sym,
                        rel,
                        line,
                    );
                }

                // 4. Axios
                if p.flags.has_axios
                    && matches!(
                        meth_str,
                        "get" | "post" | "put" | "delete" | "patch" | "request"
                    )
                    && let Some(base) = p.axios_base_urls.get(recv_str)
                {
                    let svc = base.to_ascii_lowercase();
                    let rel_path_arg = args
                        .first()
                        .and_then(|&a| extract_uast_string_arg(arena, a, src))
                        .unwrap_or_default();
                    let full_url = if rel_path_arg.starts_with("http://")
                        || rel_path_arg.starts_with("https://")
                    {
                        rel_path_arg
                    } else {
                        format!("http://{svc}{}", normalize_http_route("", &rel_path_arg))
                    };
                    emit_external_service_call_with_props(
                        &mut p.out.parsed,
                        p.ctx.file_path,
                        enc_fn,
                        &svc,
                        meth_str,
                        &full_url,
                        line,
                        None,
                    );
                }

                // 5. Inngest & Legacy Bull
                if p.flags.has_inngest {
                    if meth_str == "createFunction"
                        && let Some(&a1) = args.get(1)
                        && let Some(ev_node) = find_obj_prop_value_node(
                            arena,
                            unwrap_arg_expr(arena, a1),
                            src,
                            "event",
                        )
                        && let Some(ev) = extract_uast_string_arg(arena, ev_node, src)
                    {
                        emit_topic_node(
                            p.ctx.file_path,
                            p.out,
                            p.seen_nodes,
                            p.seen_refs,
                            enc_fn,
                            "inngest",
                            &ev,
                            false,
                            RelationshipKind::SubscribesTo,
                            line,
                        );
                    } else if matches!(meth_str, "send" | "sendEvent")
                        && let Some(&a0) = args.first()
                        && let Some(ev_node) = find_obj_prop_value_node(
                            arena,
                            unwrap_arg_expr(arena, a0),
                            src,
                            "name",
                        )
                        && let Some(ev) = extract_uast_string_arg(arena, ev_node, src)
                    {
                        emit_topic_node(
                            p.ctx.file_path,
                            p.out,
                            p.seen_nodes,
                            p.seen_refs,
                            enc_fn,
                            "inngest",
                            &ev,
                            false,
                            RelationshipKind::PublishesTo,
                            line,
                        );
                    }
                }
                if p.flags.has_bull
                    && meth_str == "process"
                    && let Some(&a0) = args.first()
                    && let Some(qname) = extract_uast_string_arg(arena, a0, src)
                {
                    emit_topic_node(
                        p.ctx.file_path,
                        p.out,
                        p.seen_nodes,
                        p.seen_refs,
                        enc_fn,
                        "bull",
                        &qname,
                        false,
                        RelationshipKind::SubscribesTo,
                        line,
                    );
                }

                // 6. tRPC client
                if p.flags.has_trpc
                    && matches!(meth_str, "useQuery" | "useMutation" | "useInfiniteQuery")
                    && let Some(rest) = recv_str.strip_prefix("trpc.")
                    && !rest.is_empty()
                {
                    let tgt = format!("trpc:{rest}");
                    if p.seen_refs
                        .insert((enc_fn.to_owned(), tgt.clone(), RelationshipKind::Calls))
                    {
                        p.out.parsed.add_unresolved(
                            UnresolvedRef::new(enc_fn, tgt, RelationshipKind::Calls)
                                .with_line(line),
                        );
                    }
                }

                // 7. GraphQL Yoga
                if p.flags.has_yoga && meth_str == "createYoga" {
                    let route = "GRAPHQL:/graphql";
                    let ep_id = ids::endpoint_id(p.project_name, "POST", "/graphql");
                    if p.seen_nodes.insert(ep_id.clone()) {
                        p.out.parsed.add_node(
                            ExtractedNode::new(&ep_id, NodeKind::Endpoint, route)
                                .with_path(p.ctx.file_path)
                                .with_file_path(p.ctx.file_path)
                                .with_prop("http_method", json!("POST"))
                                .with_prop("protocol", json!("GraphQL"))
                                .with_prop("route", json!("/graphql"))
                                .with_prop("framework", json!("graphql-yoga"))
                                .with_line_range(line, line),
                        );
                        p.out.parsed.add_edge(ExtractedEdge::new(
                            p.file_id,
                            &ep_id,
                            RelationshipKind::Exposes,
                        ));
                    }
                    if p.seen_refs.insert((
                        p.file_id.to_owned(),
                        route.to_owned(),
                        RelationshipKind::Exposes,
                    )) {
                        p.out.parsed.add_unresolved(
                            UnresolvedRef::new(p.file_id, route, RelationshipKind::Exposes)
                                .with_line(line),
                        );
                    }
                }

                // 8. Temporal & Vercel AI SDK
                if p.flags.has_temporal {
                    if matches!(meth_str, "proxyActivities" | "proxyLocalActivities") {
                        let tgt = "temporal:activities";
                        if p.seen_refs.insert((
                            enc_fn.to_owned(),
                            tgt.to_owned(),
                            RelationshipKind::PublishesTo,
                        )) {
                            p.out.parsed.add_unresolved(
                                UnresolvedRef::new(enc_fn, tgt, RelationshipKind::PublishesTo)
                                    .with_line(line),
                            );
                        }
                    } else if matches!(meth_str, "executeChild" | "startChild" | "start" | "execute")
                        && let Some(&a0) = args.first()
                        && let Some(wf) = extract_uast_string_arg(arena, a0, src)
                    {
                        let tgt = format!("temporal:{wf}");
                        if p.seen_refs.insert((
                            enc_fn.to_owned(),
                            tgt.clone(),
                            RelationshipKind::PublishesTo,
                        )) {
                            p.out.parsed.add_unresolved(
                                UnresolvedRef::new(enc_fn, tgt, RelationshipKind::PublishesTo)
                                    .with_line(line),
                            );
                        }
                    }
                }
                if p.flags.has_ai
                    && matches!(
                        meth_str,
                        "generateText" | "streamText" | "generateObject" | "streamObject" | "embed"
                    )
                {
                    let tgt = format!("llm:{meth_str}");
                    if p.seen_refs
                        .insert((enc_fn.to_owned(), tgt.clone(), RelationshipKind::Calls))
                    {
                        p.out.parsed.add_unresolved(
                            UnresolvedRef::new(enc_fn, tgt, RelationshipKind::Calls)
                                .with_line(line),
                        );
                    }
                }
            }
            _ => {}
        }

        let next_fn: &str = owned_enc_fn.as_deref().unwrap_or(enc_fn);
        let next_no_lambda: &str = owned_no_lambda.as_deref().unwrap_or(enc_fn_no_lambda);
        let next_consts = local_consts.as_ref().unwrap_or(consts_ref);
        let next_params = next_params_owned.as_ref().unwrap_or(fn_params);

        let start = p.kids_stack.len();
        arena.visit_direct_children(nid, |c| p.kids_stack.push(c));
        let end = p.kids_stack.len();
        for idx in start..end {
            let c = p.kids_stack[idx];
            walk_pass2(
                p,
                c,
                next_fn,
                next_no_lambda,
                next_type,
                next_consts,
                next_params,
            );
        }
        p.kids_stack.truncate(start);
    }

    let empty_params: FxHashSet<&'ar str> = FxHashSet::default();
    let mut p2 = Pass2Ctx {
        arena,
        ctx,
        src,
        project_name,
        file_id,
        flags,
        is_express_only: flags.has_express_family && !flags.has_nest,
        is_knex_imported,
        fn_param_consts: &fn_param_consts,
        fn_decls_with_vars: &fn_decls_with_vars,
        knex_vars: &knex_vars,
        local_obj_vars: &local_obj_vars,
        cjs_imported_idents: &cjs_imported_idents,
        fn_ids: &fn_ids,
        injected_queues: &injected_queues,
        field_consts: field_consts_ref,
        pubsub_topic_vars: &pubsub_topic_vars,
        rabbit_queue_vars: &rabbit_queue_vars,
        axios_base_urls: &axios_base_urls,
        kids_stack: &mut kids_stack,
        out,
        seen_nodes,
        seen_refs,
    };
    walk_pass2(&mut p2, root, file_id, file_id, None, &file_consts, &empty_params);
}

fn resolve_simple_return_expr(
    arena: &UastArena,
    body_id: NodeId,
    src: &str,
    consts: &FxHashMap<String, String>,
) -> Option<String> {
    let body = arena.get(body_id)?;
    match &body.payload {
        NodePayload::BlockStatement { statements, .. } => {
            for &sid in arena.children_of(*statements) {
                if let Some(sn) = arena.get(sid)
                    && let NodePayload::ReturnStatement {
                        expression: Some(val_id),
                    } = &sn.payload
                    && let Some(v) = resolve_ts_expr_str(arena, *val_id, src, consts, 0)
                {
                    return Some(v);
                }
            }
            None
        }
        _ => resolve_ts_expr_str(arena, body_id, src, consts, 0),
    }
}

fn collect_pattern_ident_names(
    arena: &UastArena,
    var_decl_id: NodeId,
    src: &str,
    out: &mut FxHashSet<String>,
) {
    let Some(n) = arena.get(var_decl_id) else {
        return;
    };
    if let NodePayload::VariableDeclaration { name, .. } = &n.payload {
        let raw = arena.slice_trimmed(*name, src);
        if raw.starts_with('{') && raw.ends_with('}') {
            for part in raw[1..raw.len() - 1].split(',') {
                let p = part.trim();
                if p.is_empty() {
                    continue;
                }
                let local = p
                    .split_once(':')
                    .map(|(_, alias)| alias.trim())
                    .unwrap_or(p);
                if !local.is_empty()
                    && local
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'$')
                {
                    out.insert(local.to_owned());
                }
            }
        }
    }
}

fn resolve_ts_expr_str(
    arena: &UastArena,
    expr_id: NodeId,
    src: &str,
    consts: &FxHashMap<String, String>,
    depth: u8,
) -> Option<String> {
    if depth > 6 {
        return None;
    }
    let node = arena.get(expr_id)?;
    match &node.payload {
        NodePayload::LiteralExpression {
            kind: LiteralSyntaxKind::String | LiteralSyntaxKind::RawString,
            value,
        } => Some(strip_js_quotes(arena.slice_trimmed(*value, src)).to_owned()),
        NodePayload::IdentifierExpression { name, .. } => {
            let ident = arena.slice_trimmed(*name, src);
            consts.get(ident).cloned()
        }
        NodePayload::MemberAccessExpression { object, member } => {
            let m = arena.slice_trimmed(*member, src);
            if let Some(obj_id) = object
                && let Some(obj_n) = arena.get(*obj_id)
                && let NodePayload::IdentifierExpression { name, .. } = &obj_n.payload
            {
                let obj = arena.slice_trimmed(*name, src);
                if let Some(v) = consts.get(&format!("{obj}.{m}")) {
                    return Some(v.clone());
                }
            }
            consts.get(m).cloned()
        }
        NodePayload::ParenthesizedExpression { expression: Some(inner) } => {
            resolve_ts_expr_str(arena, *inner, src, consts, depth + 1)
        }
        NodePayload::BinaryExpression {
            operator,
            left: Some(l),
            right: Some(r),
        } => {
            let op = arena.slice_trimmed(*operator, src);
            if op == "+" {
                let a = resolve_ts_expr_str(arena, *l, src, consts, depth + 1)?;
                let b = resolve_ts_expr_str(arena, *r, src, consts, depth + 1)?;
                Some(format!("{a}{b}"))
            } else if op == "||" || op == "??" {
                resolve_ts_expr_str(arena, *l, src, consts, depth + 1)
                    .or_else(|| resolve_ts_expr_str(arena, *r, src, consts, depth + 1))
            } else {
                None
            }
        }
        NodePayload::CallExpression {
            callee,
            receiver,
            method,
            ..
        } => {
            let recv = arena.slice_trimmed(*receiver, src);
            let meth = arena.slice_trimmed(*method, src);
            if meth == "replace"
                && let Some(cid) = callee
                && let Some(cn) = arena.get(*cid)
                && let NodePayload::MemberAccessExpression {
                    object: Some(obj_id), ..
                } = &cn.payload
                && let Some(base) = resolve_ts_expr_str(arena, *obj_id, src, consts, depth + 1)
            {
                return Some(base.trim_end_matches('/').to_owned());
            }
            if !recv.is_empty()
                && let Some(v) = consts.get(&format!("{recv}.{meth}"))
            {
                return Some(v.clone());
            }
            consts.get(meth).cloned()
        }
        NodePayload::InterpolatedStringExpression { parts } => {
            let mut out = String::new();
            for &pid in arena.children_of(*parts) {
                let Some(pn) = arena.get(pid) else {
                    continue;
                };
                if let NodePayload::LiteralExpression { value, .. } = &pn.payload {
                    out.push_str(strip_js_quotes(arena.slice_trimmed(*value, src)));
                } else if let Some(resolved) =
                    resolve_ts_expr_str(arena, pid, src, consts, depth + 1)
                {
                    out.push_str(&resolved);
                } else {
                    let raw = pn.span.slice().as_trimmed(src);
                    let inner = raw
                        .strip_prefix("${")
                        .and_then(|s| s.strip_suffix('}'))
                        .map(str::trim);
                    if let Some(ident) = inner
                        && let Some(v) = consts.get(ident)
                    {
                        out.push_str(v);
                    } else if let Some((_, after_scheme)) = out.split_once("://")
                        && after_scheme.contains('/')
                        && let Some(expr) = inner
                    {
                        out.push('{');
                        out.push_str(expr);
                        out.push('}');
                    } else {
                        return None;
                    }
                }
            }
            (!out.is_empty()).then_some(out)
        }
        NodePayload::SyntaxList { items, .. } => {
            let kids = arena.children_of(*items);
            if kids.len() == 1 {
                resolve_ts_expr_str(arena, kids[0], src, consts, depth + 1)
            } else {
                None
            }
        }
        _ => None,
    }
}

fn collect_apollo_doc_field_names(
    arena: &UastArena,
    node_id: NodeId,
    src: &str,
    out: &mut Vec<String>,
    kids_stack: &mut Vec<NodeId>,
) {
    let Some(n) = arena.get(node_id) else {
        return;
    };
    if let NodePayload::CollectionExpression {
        kind: CollectionSyntaxKind::Object,
        elements,
    } = &n.payload
    {
        let mut is_field = false;
        let mut name_obj: Option<NodeId> = None;
        for &eid in arena.children_of(*elements) {
            if let Some(en) = arena.get(eid)
                && let NodePayload::KeyValueExpression { key, value } = &en.payload
            {
                let k = arena.slice_trimmed(*key, src).trim_matches(['"', '\'']);
                if k == "kind"
                    && let Some(vid) = value
                    && extract_uast_string_arg(arena, *vid, src).as_deref() == Some("Field")
                {
                    is_field = true;
                } else if k == "name" {
                    name_obj = *value;
                }
            }
        }
        if is_field
            && let Some(noid) = name_obj
            && let Some(no) = arena.get(noid)
            && let NodePayload::CollectionExpression {
                kind: CollectionSyntaxKind::Object,
                elements: nelts,
            } = &no.payload
        {
            for &eid in arena.children_of(*nelts) {
                if let Some(en) = arena.get(eid)
                    && let NodePayload::KeyValueExpression { key, value } = &en.payload
                    && arena.slice_trimmed(*key, src).trim_matches(['"', '\'']) == "value"
                    && let Some(vid) = value
                    && let Some(fname) = extract_uast_string_arg(arena, *vid, src)
                {
                    out.push(fname);
                    return;
                }
            }
        }
    }
    let start = kids_stack.len();
    arena.visit_direct_children(node_id, |c| kids_stack.push(c));
    let end = kids_stack.len();
    for idx in start..end {
        let c = kids_stack[idx];
        collect_apollo_doc_field_names(arena, c, src, out, kids_stack);
    }
    kids_stack.truncate(start);
}

fn expr_uast_text(arena: &UastArena, id: NodeId, src: &str) -> String {
    let Some(n) = arena.get(id) else {
        return String::new();
    };
    match &n.payload {
        NodePayload::IdentifierExpression { name, .. } => {
            arena.slice_trimmed(*name, src).to_owned()
        }
        NodePayload::MemberAccessExpression { object, member } => {
            let m = arena.slice_trimmed(*member, src);
            match object.map(|o| expr_uast_text(arena, o, src)).filter(|s| !s.is_empty()) {
                Some(o) => format!("{o}.{m}"),
                None => m.to_owned(),
            }
        }
        _ => n.span.slice().as_trimmed(src).to_owned(),
    }
}

fn find_obj_prop_value_node(
    arena: &UastArena,
    obj_id: NodeId,
    src: &str,
    prop: &str,
) -> Option<NodeId> {
    let n = arena.get(obj_id)?;
    if let NodePayload::CollectionExpression {
        kind: CollectionSyntaxKind::Object,
        elements,
    } = &n.payload
    {
        for &eid in arena.children_of(*elements) {
            if let Some(en) = arena.get(eid)
                && let NodePayload::KeyValueExpression { key, value: Some(v) } = &en.payload
            {
                let k = strip_js_quotes(arena.slice_trimmed(*key, src)).trim();
                if k == prop {
                    return Some(*v);
                }
            }
        }
    }
    None
}

fn collect_local_ts_consts(
    arena: &UastArena,
    node_id: NodeId,
    src: &str,
    consts: &mut FxHashMap<String, String>,
    depth: u8,
    kids_stack: &mut Vec<NodeId>,
) {
    if depth > 6 {
        return;
    }
    let Some(n) = arena.get(node_id) else {
        return;
    };
    if let NodePayload::VariableDeclaration {
        name,
        initializer: Some(init_id),
        ..
    } = &n.payload
    {
        let vname = arena.slice_trimmed(*name, src);
        if !vname.is_empty()
            && let Some(val) = resolve_ts_expr_str(arena, *init_id, src, consts, 0)
        {
            consts.insert(vname.to_owned(), val);
        }
    }
    let start = kids_stack.len();
    arena.visit_direct_children(node_id, |c| kids_stack.push(c));
    let end = kids_stack.len();
    for idx in start..end {
        let c = kids_stack[idx];
        collect_local_ts_consts(arena, c, src, consts, depth + 1, kids_stack);
    }
    kids_stack.truncate(start);
}

fn unwrap_arg_expr(arena: &UastArena, id: NodeId) -> NodeId {
    if let Some(n) = arena.get(id)
        && let NodePayload::Argument {
            expression: Some(expr),
            ..
        } = &n.payload
    {
        return *expr;
    }
    id
}

fn extract_ident_name<'a>(arena: &'a UastArena, id: NodeId, src: &'a str) -> Option<&'a str> {
    let n = arena.get(id)?;
    match &n.payload {
        NodePayload::IdentifierExpression { name, .. } => {
            let s = arena.slice_trimmed(*name, src);
            (!s.is_empty()).then_some(s)
        }
        NodePayload::ParenthesizedExpression {
            expression: Some(inner),
        } => extract_ident_name(arena, *inner, src),
        _ => None,
    }
}

fn extract_obj_prop_from_uast(
    arena: &UastArena,
    obj_id: NodeId,
    src: &str,
    prop_name: &str,
) -> Option<String> {
    let n = arena.get(obj_id)?;
    if let NodePayload::CollectionExpression {
        kind: CollectionSyntaxKind::Object,
        elements,
    } = &n.payload
    {
        for &eid in arena.children_of(*elements) {
            if let Some(en) = arena.get(eid)
                && let NodePayload::KeyValueExpression {
                    key,
                    value: Some(val_id),
                } = &en.payload
                && arena.slice_trimmed(*key, src).trim_matches(['"', '\'']) == prop_name
            {
                return extract_uast_string_arg(arena, *val_id, src);
            }
        }
    }
    None
}

fn extract_react_render_target(arena: &UastArena, id: NodeId, src: &str) -> Option<String> {
    let n = arena.get(id)?;
    match &n.payload {
        NodePayload::CallExpression {
            method, arguments, ..
        } if arena.slice_trimmed(*method, src) == "createElement" => {
            let args = arena.children_of(*arguments);
            args.first()
                .and_then(|&a| extract_ident_name(arena, unwrap_arg_expr(arena, a), src))
                .map(str::to_owned)
        }
        NodePayload::UiElement { tag_name, .. } => {
            let t = arena.slice_trimmed(*tag_name, src);
            (!t.is_empty()).then(|| t.to_owned())
        }
        _ => None,
    }
}

fn collect_vite_plugins(
    arena: &UastArena,
    obj_id: NodeId,
    src: &str,
    ep_id: &str,
    line: u32,
    out: &mut UastExtractOutput<'_>,
    seen_refs: &mut FxHashSet<(String, String, RelationshipKind)>,
) {
    let Some(n) = arena.get(obj_id) else {
        return;
    };
    let NodePayload::CollectionExpression {
        kind: CollectionSyntaxKind::Object,
        elements,
    } = &n.payload
    else {
        return;
    };
    for &eid in arena.children_of(*elements) {
        if let Some(en) = arena.get(eid)
            && let NodePayload::KeyValueExpression {
                key,
                value: Some(val_id),
            } = &en.payload
            && arena.slice_trimmed(*key, src).trim_matches(['"', '\'']) == "plugins"
            && let Some(arr_n) = arena.get(*val_id)
            && let NodePayload::CollectionExpression {
                kind: CollectionSyntaxKind::Array,
                elements: arr_elts,
            } = &arr_n.payload
        {
            for &item in arena.children_of(*arr_elts) {
                let target = match arena.get(item).map(|in_| &in_.payload) {
                    Some(NodePayload::CallExpression { method, .. }) => {
                        let m = arena.slice_trimmed(*method, src);
                        (!m.is_empty()).then(|| m.to_owned())
                    }
                    Some(NodePayload::IdentifierExpression { name, .. }) => {
                        let s = arena.slice_trimmed(*name, src);
                        (!s.is_empty()).then(|| s.to_owned())
                    }
                    _ => None,
                };
                if let Some(t) = target {
                    for rel_kind in [
                        RelationshipKind::Calls,
                        RelationshipKind::UsesType,
                        RelationshipKind::DependsOn,
                    ] {
                        if seen_refs.insert((ep_id.to_owned(), t.clone(), rel_kind)) {
                            out.parsed.add_unresolved(
                                UnresolvedRef::new(ep_id, t.clone(), rel_kind).with_line(line),
                            );
                        }
                    }
                }
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn handle_pothos_call(
    arena: &UastArena,
    _call_id: NodeId,
    meth_str: &str,
    args: &[NodeId],
    ctx: &SemanticFileContext<'_>,
    project_name: &str,
    file_id: &str,
    line: u32,
    out: &mut UastExtractOutput<'_>,
    seen_nodes: &mut FxHashSet<String>,
    seen_refs: &mut FxHashSet<(String, String, RelationshipKind)>,
) {
    let src = ctx.source;
    let op = match meth_str {
        "queryField" | "queryFields" => "QUERY",
        "mutationField" | "mutationFields" => "MUTATION",
        "subscriptionField" | "subscriptionFields" => "SUBSCRIPTION",
        _ => return,
    };

    if matches!(meth_str, "queryField" | "mutationField" | "subscriptionField") {
        let Some(&arg0) = args.first() else {
            return;
        };
        let Some(field_name) = extract_uast_string_arg(arena, arg0, src) else {
            return;
        };
        let Some(&arg1) = args.get(1) else {
            return;
        };
        let cb = unwrap_arg_expr(arena, arg1);
        emit_pothos_field(
            arena,
            cb,
            &field_name,
            op,
            ctx,
            project_name,
            file_id,
            line,
            out,
            seen_nodes,
            seen_refs,
        );
    } else if let Some(&arg0) = args.first() {
        // `queryFields((t) => ({ healthCheck: t.field({ ... }) }))`
        let cb = unwrap_arg_expr(arena, arg0);
        let mut pairs = Vec::new();
        arena.walk_preorder_pruning(cb, |id| {
            if let Some(n) = arena.get(id)
                && let NodePayload::KeyValueExpression {
                    key,
                    value: Some(val_id),
                } = &n.payload
            {
                let k = arena.slice_trimmed(*key, src).trim_matches(['"', '\'']);
                if let Some(vn) = arena.get(*val_id)
                    && let NodePayload::CallExpression { method, .. } = &vn.payload
                    && arena.slice_trimmed(*method, src) == "field"
                {
                    pairs.push((k.to_owned(), *val_id));
                    return false;
                }
            }
            true
        });
        for (fname, field_call_id) in pairs {
            emit_pothos_field(
                arena,
                field_call_id,
                &fname,
                op,
                ctx,
                project_name,
                file_id,
                line,
                out,
                seen_nodes,
                seen_refs,
            );
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn emit_pothos_field(
    arena: &UastArena,
    scope_id: NodeId,
    field_name: &str,
    op: &str,
    ctx: &SemanticFileContext<'_>,
    project_name: &str,
    file_id: &str,
    line: u32,
    out: &mut UastExtractOutput<'_>,
    seen_nodes: &mut FxHashSet<String>,
    seen_refs: &mut FxHashSet<(String, String, RelationshipKind)>,
) {
    let src = ctx.source;
    let route = format!("/{field_name}");
    let ep_id = ids::endpoint_id(project_name, op, &route);
    let resolver_name = format!("{field_name}.resolve");
    let resolver_id = ids::function_id(ctx.file_path, &resolver_name);

    // Extract `type: [PublishedItemRef]` / `type: AuditLogConnection` and `resolve` body calls first
    let mut resolve_body: Option<NodeId> = None;
    let mut response_type: Option<String> = None;
    arena.walk_preorder_pruning(scope_id, |id| {
        let Some(n) = arena.get(id) else {
            return true;
        };
        if let NodePayload::KeyValueExpression {
            key,
            value: Some(val_id),
        } = &n.payload
        {
            let k = arena.slice_trimmed(*key, src).trim_matches(['"', '\'']);
            if k == "type" {
                let raw = arena
                    .get(*val_id)
                    .map(|vn| vn.span.slice().as_trimmed(src))
                    .unwrap_or("");
                let clean = raw.trim_matches(|c| matches!(c, '[' | ']' | ' ' | '\'' | '"'));
                if !clean.is_empty()
                    && !matches!(clean, "String" | "Int" | "Float" | "Boolean" | "ID")
                {
                    if response_type.is_none() {
                        response_type = Some(clean.to_owned());
                    }
                    if seen_refs.insert((
                        ep_id.clone(),
                        clean.to_owned(),
                        RelationshipKind::UsesType,
                    )) {
                        out.parsed.add_unresolved(
                            UnresolvedRef::new(&ep_id, clean, RelationshipKind::UsesType)
                                .with_line(line),
                        );
                    }
                }
            } else if k == "resolve" {
                resolve_body = Some(*val_id);
            }
        }
        true
    });

    if seen_nodes.insert(ep_id.clone()) {
        let mut ep_node = ExtractedNode::new(&ep_id, NodeKind::Endpoint, field_name)
            .with_path(ctx.file_path)
            .with_file_path(ctx.file_path)
            .with_prop("http_method", json!(op))
            .with_prop("protocol", json!("GraphQL"))
            .with_prop("route", json!(route))
            .with_prop("framework", json!("pothos-graphql"))
            .with_prop("handler", json!(resolver_name))
            .with_line_range(line, line);
        if let Some(ref rt) = response_type {
            ep_node = ep_node.with_prop("response_type", json!(rt));
        }
        out.parsed.add_node(ep_node);
    }
    out.parsed
        .add_edge(ExtractedEdge::new(file_id, &ep_id, RelationshipKind::Exposes));

    if seen_nodes.insert(resolver_id.clone()) {
        out.parsed.add_node(
            ExtractedNode::new(&resolver_id, NodeKind::Function, &resolver_name)
                .with_path(ctx.file_path)
                .with_file_path(ctx.file_path)
                .with_language("typescript")
                .with_symbol(&resolver_name)
                .with_prop("is_exported", json!(true))
                .with_line_range(line, line),
        );
        out.parsed.add_edge(ExtractedEdge::new(
            file_id,
            &resolver_id,
            RelationshipKind::Contains,
        ));
    }
    out.parsed.add_edge(ExtractedEdge::new(
        &ep_id,
        &resolver_id,
        RelationshipKind::Triggers,
    ));

    if let Some(res_id) = resolve_body {
        // Track `const repo = ctx.container.resolve<PublishedItemRepo>(...)` and direct chained `.resolve<T>(...).method(...)`
        let mut var_types: FxHashMap<String, String> = FxHashMap::default();
        arena.walk_preorder_pruning(res_id, |id| {
            let Some(n) = arena.get(id) else {
                return true;
            };
            match &n.payload {
                NodePayload::VariableDeclaration {
                    name,
                    initializer: Some(init_id),
                    ..
                } => {
                    let vname = arena.slice_trimmed(*name, src);
                    let raw_init = arena
                        .get(*init_id)
                        .map(|in_| in_.span.slice().as_trimmed(src))
                        .unwrap_or("");
                    if let Some(ty) = extract_generic_resolve_type(raw_init) {
                        var_types.insert(vname.to_owned(), ty);
                    }
                }
                NodePayload::CallExpression {
                    receiver, method, ..
                } => {
                    let recv = arena.slice_trimmed(*receiver, src);
                    let meth = arena.slice_trimmed(*method, src);
                    if meth.is_empty() || meth == "resolve" {
                        return true;
                    }
                    let qualifier = var_types
                        .get(recv)
                        .cloned()
                        .or_else(|| extract_generic_resolve_type(recv));
                    if seen_refs.insert((
                        resolver_id.clone(),
                        meth.to_owned(),
                        RelationshipKind::Calls,
                    )) {
                        let mut uref =
                            UnresolvedRef::new(&resolver_id, meth, RelationshipKind::Calls)
                                .with_line(line);
                        if let Some(q) = qualifier {
                            uref = uref.with_qualifier(q);
                        }
                        out.parsed.add_unresolved(uref);
                    }
                }
                _ => {}
            }
            true
        });
    }
}

fn extract_generic_resolve_type(expr_raw: &str) -> Option<String> {
    let idx = expr_raw.find("resolve<")?;
    let after = &expr_raw[idx + "resolve<".len()..];
    let end = after.find('>')?;
    let ty = after[..end].trim();
    (!ty.is_empty()).then(|| ty.to_owned())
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

fn is_valid_ts_ident_path(raw: &str) -> bool {
    !raw.is_empty()
        && !raw.starts_with('{')
        && !raw.starts_with('[')
        && raw.chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '.' || c == '$')
}

fn extract_ident_or_template_arg(args: &[crate::CallArg<'_>]) -> Option<String> {
    let raw = args.first()?.raw.trim();
    if is_valid_ts_ident_path(raw) {
        Some(format!("{{{raw}}}"))
    } else {
        None
    }
}

/// Scans a JS/TS `{ key: value, ... }` object literal for a top-level property `prop`,
/// skipping string literals (with escapes) and nested braces/brackets/parens.
/// Returns the slice immediately following the `:` after `prop`.
fn find_top_level_obj_prop_value<'a>(raw: &'a str, prop: &str) -> Option<&'a str> {
    let trimmed = raw.trim();
    if !trimmed.starts_with('{') {
        return None;
    }
    let bytes = trimmed.as_bytes();
    let prop_bytes = prop.as_bytes();
    let mut i = 0usize;
    let mut brace_depth = 0usize;
    let mut other_depth = 0usize;
    while i < bytes.len() {
        let b = bytes[i];
        match b {
            b'\'' | b'"' | b'`' => {
                // Quoted key at depth 1 (`{ "prop": ... }`) or string value to skip.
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
                if j >= bytes.len() {
                    break;
                }
                if brace_depth == 1
                    && other_depth == 0
                    && &bytes[start..j] == prop_bytes
                    && let Some(tail) = trimmed.get(j + 1..)
                    && let Some(after_colon) = tail.trim_start().strip_prefix(':')
                {
                    return Some(after_colon.trim_start());
                }
                i = j + 1;
            }
            b'{' => {
                brace_depth += 1;
                i += 1;
            }
            b'}' => {
                brace_depth = brace_depth.saturating_sub(1);
                i += 1;
            }
            b'[' | b'(' => {
                other_depth += 1;
                i += 1;
            }
            b']' | b')' => {
                other_depth = other_depth.saturating_sub(1);
                i += 1;
            }
            _ => {
                if brace_depth == 1
                    && other_depth == 0
                    && bytes[i..].starts_with(prop_bytes)
                {
                    let before_ok = i == 0
                        || (!bytes[i - 1].is_ascii_alphanumeric() && bytes[i - 1] != b'_');
                    let after_idx = i + prop_bytes.len();
                    let after_ok = bytes
                        .get(after_idx)
                        .is_none_or(|c| !c.is_ascii_alphanumeric() && *c != b'_');
                    if before_ok
                        && after_ok
                        && let Some(tail) = trimmed.get(after_idx..)
                        && let Some(after_colon) = tail.trim_start().strip_prefix(':')
                    {
                        return Some(after_colon.trim_start());
                    }
                }
                i += 1;
            }
        }
    }
    None
}

fn extract_obj_prop_raw(args: &[crate::CallArg<'_>], prop: &str) -> Option<String> {
    let val = find_top_level_obj_prop_value(args.first()?.raw, prop)?;
    let end = val.find([',', '}', '\n', '\r']).unwrap_or(val.len());
    let tok = val[..end].trim();
    is_valid_ts_ident_path(tok).then(|| tok.to_owned())
}

fn extract_mongo_collection(receiver: &str) -> Option<String> {
    let idx = receiver.find(".collection(")?;
    let rest = receiver[idx + ".collection(".len()..].trim_start();
    let quote = rest.as_bytes().first().copied()?;
    if !matches!(quote, b'\'' | b'"' | b'`') {
        return None;
    }
    let q = quote as char;
    let end = rest[1..].find(q)?;
    let coll = rest[1..1 + end].trim();
    (!coll.is_empty()).then(|| coll.to_owned())
}

fn first_string_arg(args: &[crate::CallArg<'_>]) -> Option<String> {
    args.first()
        .and_then(|a| a.string_value.clone())
        .filter(|s| !s.is_empty())
}

fn extract_obj_prop_string(args: &[crate::CallArg<'_>], prop: &str) -> Option<String> {
    let val = find_top_level_obj_prop_value(args.first()?.raw, prop)?;
    let qb = val.as_bytes().first().copied()?;
    if !matches!(qb, b'\'' | b'"' | b'`') {
        return None;
    }
    let vb = val.as_bytes();
    let mut j = 1usize;
    while j < vb.len() {
        if vb[j] == b'\\' && j + 1 < vb.len() {
            j += 2;
            continue;
        }
        if vb[j] == qb {
            let s = val[1..j].trim();
            return (!s.is_empty()).then(|| s.to_owned());
        }
        j += 1;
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

    #[test]
    fn nestjs_roles_public_processor_and_stripe_distinct_calls() {
        use crate::{CallArg, CallSite, DecoratorSite};

        let src = "";
        let mut arena = UastArena::with_capacity(4);
        let kids = arena.push_children(&[]);
        let root = arena.alloc(ce_uast::TextSpan::EMPTY, NodePayload::Document { children: kids });

        let ctx = SemanticFileContext::new("payments.controller.ts", src);
        let mut out = UastExtractOutput {
            parsed: crate::ParsedFile::new("payments.controller.ts", "typescript"),
            imports: vec![
                "@nestjs/common".to_owned(),
                "@nestjs/bullmq".to_owned(),
                "stripe".to_owned(),
            ],
            semantics: crate::FileSemantics {
                decorators: vec![
                    DecoratorSite {
                        name: "Controller",
                        args: vec![CallArg {
                            raw: "'payments'",
                            string_value: Some("payments".to_owned()),
                            is_numeric: false,
                        }],
                        line: 1,
                        owner_id: "cls:PaymentsController".to_owned(),
                        target_id: "cls:PaymentsController".to_owned(),
                        target_name: "PaymentsController".to_owned(),
                        class_route_prefix: String::new(),
                        is_type_level: true,
                    },
                    DecoratorSite {
                        name: "Roles",
                        args: vec![CallArg {
                            raw: "'finance-admin'",
                            string_value: Some("finance-admin".to_owned()),
                            is_numeric: false,
                        }],
                        line: 2,
                        owner_id: "cls:PaymentsController".to_owned(),
                        target_id: "fn:charge".to_owned(),
                        target_name: "charge".to_owned(),
                        class_route_prefix: String::new(),
                        is_type_level: false,
                    },
                    DecoratorSite {
                        name: "Post",
                        args: vec![CallArg {
                            raw: "'charge'",
                            string_value: Some("charge".to_owned()),
                            is_numeric: false,
                        }],
                        line: 3,
                        owner_id: "cls:PaymentsController".to_owned(),
                        target_id: "fn:charge".to_owned(),
                        target_name: "charge".to_owned(),
                        class_route_prefix: String::new(),
                        is_type_level: false,
                    },
                    DecoratorSite {
                        name: "Public",
                        args: vec![],
                        line: 5,
                        owner_id: "cls:PaymentsController".to_owned(),
                        target_id: "fn:getPlans".to_owned(),
                        target_name: "getPlans".to_owned(),
                        class_route_prefix: String::new(),
                        is_type_level: false,
                    },
                    DecoratorSite {
                        name: "Get",
                        args: vec![CallArg {
                            raw: "'plans'",
                            string_value: Some("plans".to_owned()),
                            is_numeric: false,
                        }],
                        line: 6,
                        owner_id: "cls:PaymentsController".to_owned(),
                        target_id: "fn:getPlans".to_owned(),
                        target_name: "getPlans".to_owned(),
                        class_route_prefix: String::new(),
                        is_type_level: false,
                    },
                    DecoratorSite {
                        name: "Processor",
                        args: vec![CallArg {
                            raw: "{ queueName: MessageQueue.emailQueue }",
                            string_value: None,
                            is_numeric: false,
                        }],
                        line: 9,
                        owner_id: "cls:EmailProcessor".to_owned(),
                        target_id: "cls:EmailProcessor".to_owned(),
                        target_name: "EmailProcessor".to_owned(),
                        class_route_prefix: String::new(),
                        is_type_level: true,
                    },
                ],
                calls: vec![
                    CallSite {
                        receiver: "stripe.paymentIntents",
                        method: "create",
                        full_callee: "stripe.paymentIntents.create",
                        args: vec![],
                        line: 12,
                        col: 5,
                        enclosing_id: "fn:charge".to_owned(),
                    },
                    CallSite {
                        receiver: "stripe.charges",
                        method: "create",
                        full_callee: "stripe.charges.create",
                        args: vec![],
                        line: 13,
                        col: 5,
                        enclosing_id: "fn:charge".to_owned(),
                    },
                    CallSite {
                        receiver: "stripe.checkout.sessions",
                        method: "create",
                        full_callee: "stripe.checkout.sessions.create",
                        args: vec![],
                        line: 14,
                        col: 5,
                        enclosing_id: "fn:charge".to_owned(),
                    },
                ],
                ..Default::default()
            },
            is_test: false,
            file_namespace: None,
            first_top_level_stmt_line: None,
        };

        apply_ts_uast_semantics(&arena, root, &ctx, &mut out);

        let charge_ep = out
            .parsed
            .nodes
            .iter()
            .find(|n| n.kind == NodeKind::Endpoint && n.name == "POST:/payments/charge")
            .expect("POST:/payments/charge");
        assert_eq!(
            charge_ep.prop("required_roles").and_then(|v| v.as_str()),
            Some("finance-admin")
        );

        let plans_ep = out
            .parsed
            .nodes
            .iter()
            .find(|n| n.kind == NodeKind::Endpoint && n.name == "GET:/payments/plans")
            .expect("GET:/payments/plans");
        assert_eq!(
            plans_ep.prop("is_anonymous").and_then(|v| v.as_bool()),
            Some(true)
        );

        let proc_topic = out
            .parsed
            .nodes
            .iter()
            .find(|n| n.kind == NodeKind::Topic && n.name == "MessageQueue.emailQueue")
            .expect("Processor enum Topic");
        assert_eq!(
            proc_topic.prop("target_kind").and_then(|v| v.as_str()),
            Some("symbol_expr")
        );

        let stripe_urls: Vec<&str> = out
            .parsed
            .nodes
            .iter()
            .filter(|n| n.kind == NodeKind::ExternalService)
            .filter_map(|n| n.prop("target").and_then(|v| v.as_str()))
            .collect();
        assert!(stripe_urls.contains(&"https://api.stripe.com/v1/payment_intents"));
        assert!(stripe_urls.contains(&"https://api.stripe.com/v1/charges"));
        assert!(stripe_urls.contains(&"https://api.stripe.com/v1/checkout/sessions"));
    }

    #[test]
    fn nestjs_payload_types_and_gcp_pubsub_ref_prefix() {
        use crate::{CallArg, DecoratorSite, FileSemantics, SemanticFileContext, UastExtractOutput};
        use ce_uast::{
            FunctionSyntaxKind, NodePayload, NodeRange, ParameterPassingMode, SyntaxModifiers,
            TextSpan, TypeRefKind, UastArena,
        };

        let src = r#"
import { Controller, Post, Body } from '@nestjs/common';
import { Resolver, Mutation } from '@nestjs/graphql';
import { GrpcMethod } from '@nestjs/microservices';
import { PubSub } from '@google-cloud/pubsub';
const pubsub = new PubSub();
class RidesController {
  async startRide(@Body() dto: StartRideDto): Promise<RideResultDto> { return {} as any; }
}
class RidesResolver {
  async createRide(@Body() dto: StartRideDto): Promise<RideResultDto> { return {} as any; }
}
class RidesGrpcService {
  startRide(dto: StartRideDto): RideResultDto { return {} as any; }
}
async function run() {
  await pubsub.topic('negative-profit-topic').publish(Buffer.from('data'));
}
"#;
        let mut arena = UastArena::with_capacity(32);
        let span_at = |pat: &str| {
            let start = src.find(pat).expect("pat") as u32;
            let end = start + pat.len() as u32;
            let line = src[..start as usize].bytes().filter(|&b| b == b'\n').count() as u32;
            TextSpan {
                start_byte: start,
                end_byte: end,
                start_line: line,
                start_col: 0,
                end_line: line,
                end_col: pat.len() as u32,
            }
        };
        let make_tr = |arena: &mut UastArena, pat: &str| {
            let sp = span_at(pat);
            arena.alloc(
                sp,
                NodePayload::TypeReference {
                    kind: TypeRefKind::Named,
                    name: sp.slice(),
                    type_args: NodeRange::EMPTY,
                },
            )
        };
        let mk_fn = |arena: &mut UastArena,
                     fn_pat: &str,
                     with_body_dec: bool,
                     req_pat: &str,
                     resp_pat: &str,
                     is_promise: bool| {
            let req_tr = make_tr(arena, req_pat);
            let mut anns = Vec::new();
            if with_body_dec {
                let bsp = span_at("Body");
                anns.push(arena.alloc(
                    bsp,
                    NodePayload::Annotation {
                        name: bsp.slice(),
                        arguments: NodeRange::EMPTY,
                    },
                ));
            }
            let ann_range = arena.push_children(&anns);
            let psp = span_at("dto");
            let param = arena.alloc(
                psp,
                NodePayload::ParameterDeclaration {
                    name: psp.slice(),
                    modifiers: SyntaxModifiers::NONE,
                    type_ref: Some(req_tr),
                    default_value: None,
                    passing_mode: ParameterPassingMode::Value,
                    pattern: None,
                    annotations: ann_range,
                },
            );
            let params = arena.push_children(&[param]);
            let inner_resp = make_tr(arena, resp_pat);
            let resp_tr = if is_promise {
                let p_sp = span_at("Promise");
                let r = arena.push_children(&[inner_resp]);
                arena.alloc(
                    p_sp,
                    NodePayload::TypeReference {
                        kind: TypeRefKind::Generic,
                        name: p_sp.slice(),
                        type_args: r,
                    },
                )
            } else {
                inner_resp
            };
            let fsp = span_at(fn_pat);
            arena.alloc(
                fsp,
                NodePayload::FunctionDeclaration {
                    kind: FunctionSyntaxKind::Method,
                    name: fsp.slice(),
                    receiver_type: ce_uast::SourceSlice::EMPTY,
                    modifiers: SyntaxModifiers::NONE,
                    annotations: NodeRange::EMPTY,
                    parameters: params,
                    return_type: Some(resp_tr),
                    body: None,
                },
            )
        };
        let fn1 = mk_fn(&mut arena, "startRide", true, "StartRideDto", "RideResultDto", true);
        let fn2 = mk_fn(&mut arena, "createRide", true, "StartRideDto", "RideResultDto", true);
        let fn3 = mk_fn(&mut arena, "startRide(dto", false, "StartRideDto", "RideResultDto", false);

        let topic_sp = span_at("topic('negative-profit-topic')");
        let topic_m = span_at("topic");
        let topic_lit_sp = span_at("'negative-profit-topic'");
        let topic_lit = arena.alloc(
            topic_lit_sp,
            NodePayload::LiteralExpression {
                kind: LiteralSyntaxKind::String,
                value: topic_lit_sp.slice(),
            },
        );
        let topic_args = arena.push_children(&[topic_lit]);
        let topic_call = arena.alloc(
            topic_sp,
            NodePayload::CallExpression {
                kind: ce_uast::CallSyntaxKind::Method,
                semantics: ce_uast::CallValueSemantics::None,
                callee: None,
                receiver: span_at("pubsub").slice(),
                method: topic_m.slice(),
                arguments: topic_args,
            },
        );
        let mem_sp = span_at("pubsub.topic('negative-profit-topic').publish");
        let mem = arena.alloc(
            mem_sp,
            NodePayload::MemberAccessExpression {
                object: Some(topic_call),
                member: span_at("publish").slice(),
            },
        );
        let pub_sp = span_at("publish(Buffer.from('data'))");
        let pub_call = arena.alloc(
            pub_sp,
            NodePayload::CallExpression {
                kind: ce_uast::CallSyntaxKind::Method,
                semantics: ce_uast::CallValueSemantics::None,
                callee: Some(mem),
                receiver: topic_sp.slice(),
                method: span_at("publish").slice(),
                arguments: NodeRange::EMPTY,
            },
        );
        let doc_children = arena.push_children(&[fn1, fn2, fn3, pub_call]);
        let root = arena.alloc(
            TextSpan {
                start_byte: 0,
                end_byte: src.len() as u32,
                start_line: 0,
                start_col: 0,
                end_line: 20,
                end_col: 0,
            },
            NodePayload::Document {
                children: doc_children,
            },
        );

        let mut ctx = SemanticFileContext::new("rides.ts", src);
        ctx.project_name = Some("nest-gateway");
        let mut out = UastExtractOutput {
            parsed: crate::ParsedFile::new("rides.ts", "typescript"),
            imports: vec![
                "@nestjs/common".to_owned(),
                "@nestjs/graphql".to_owned(),
                "@nestjs/microservices".to_owned(),
                "@google-cloud/pubsub".to_owned(),
            ],
            semantics: FileSemantics {
                decorators: vec![
                    DecoratorSite {
                        name: "Controller",
                        args: vec![CallArg {
                            raw: "'rides'",
                            string_value: Some("rides".to_owned()),
                            is_numeric: false,
                        }],
                        line: 7,
                        owner_id: "cls:RidesController".to_owned(),
                        target_id: "cls:RidesController".to_owned(),
                        target_name: "RidesController".to_owned(),
                        class_route_prefix: String::new(),
                        is_type_level: true,
                    },
                    DecoratorSite {
                        name: "Post",
                        args: vec![CallArg {
                            raw: "'start'",
                            string_value: Some("start".to_owned()),
                            is_numeric: false,
                        }],
                        line: 8,
                        owner_id: "cls:RidesController".to_owned(),
                        target_id: "fn:startRide".to_owned(),
                        target_name: "startRide".to_owned(),
                        class_route_prefix: "rides".to_owned(),
                        is_type_level: false,
                    },
                    DecoratorSite {
                        name: "Mutation",
                        args: vec![],
                        line: 11,
                        owner_id: "cls:RidesResolver".to_owned(),
                        target_id: "fn:createRide".to_owned(),
                        target_name: "createRide".to_owned(),
                        class_route_prefix: String::new(),
                        is_type_level: false,
                    },
                    DecoratorSite {
                        name: "GrpcMethod",
                        args: vec![
                            CallArg {
                                raw: "'RidesService'",
                                string_value: Some("RidesService".to_owned()),
                                is_numeric: false,
                            },
                            CallArg {
                                raw: "'StartRide'",
                                string_value: Some("StartRide".to_owned()),
                                is_numeric: false,
                            },
                        ],
                        line: 14,
                        owner_id: "cls:RidesGrpcService".to_owned(),
                        target_id: "fn:grpcStartRide".to_owned(),
                        target_name: "startRide".to_owned(),
                        class_route_prefix: String::new(),
                        is_type_level: false,
                    },
                ],
                ..Default::default()
            },
            is_test: false,
            file_namespace: None,
            first_top_level_stmt_line: None,
        };

        apply_ts_uast_semantics(&arena, root, &ctx, &mut out);

        let eps: Vec<_> = out
            .parsed
            .nodes
            .iter()
            .filter(|n| n.kind == NodeKind::Endpoint)
            .collect();
        assert_eq!(eps.len(), 3, "expected REST, GraphQL, gRPC endpoints");
        for ep in &eps {
            assert_eq!(
                ep.prop("request_type").and_then(|v| v.as_str()),
                Some("StartRideDto"),
                "expected StartRideDto on {}",
                ep.name
            );
            assert_eq!(
                ep.prop("response_type").and_then(|v| v.as_str()),
                Some("RideResultDto"),
                "expected RideResultDto on {}",
                ep.name
            );
        }
        assert!(
            out.parsed.unresolved_refs.iter().any(|r| {
                r.kind == RelationshipKind::PublishesTo
                    && r.target_name == "gcp:negative-profit-topic"
            }),
            "expected PublishesTo gcp:negative-profit-topic, got {:?}",
            out.parsed.unresolved_refs
        );
    }
}
