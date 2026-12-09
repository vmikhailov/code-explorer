//! Strictly bounded UAST-only Python semantic hooks (`ce-semantics/src/python/hooks.rs`).
//!
//! Operates exclusively on `&UastArena` and `&mut UastExtractOutput` — zero `tree-sitter`.

use ce_ontology::{NodeKind, RelationshipKind};
use ce_uast::{ControlFlowKind, NodeId, NodePayload, UastArena};
use rustc_hash::{FxHashMap, FxHashSet};
use serde_json::json;

use crate::{
    ExtractedEdge, ExtractedNode, SemanticFileContext, UastExtractOutput, ids,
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
