//! Strictly bounded UAST-only PHP semantic hooks (`ce-semantics/src/php/hooks.rs`).
//!
//! Operates exclusively on `&UastArena` and `&mut UastExtractOutput` — zero `tree-sitter`.

use ce_ontology::{NodeKind, RelationshipKind};
use ce_uast::{NodeId, NodePayload, NodeRange, UastArena};
use rustc_hash::{FxHashMap, FxHashSet};

use crate::{
    ExtractedEdge, ExtractedNode, SemanticFileContext, UastExtractOutput, ids,
    normalize_http_route,
};

/// PHP UAST-only hook:
/// - Symfony `#[Route]` / `@Route` class prefixes, invokable controllers, and method endpoints,
/// - API Platform `#[ApiResource]` (including `uriTemplate` and `operations: [new Get(...)]`) and
///   operation attributes (`#[Get]`, `#[GetCollection]`, `#[Post]`, `#[Put]`, `#[Patch]`, `#[Delete]`),
/// - Doctrine `#[ORM\Entity]` / `@ORM\Entity` / `#[ORM\Table]` / `#[Entity]` & Eloquent `Model`
///   (`$table`) -> `Table` + `PersistedIn`,
/// - WordPress `register_rest_route('ns', '/route', ...)` -> `Endpoint`,
/// - Laravel `DB::table('orders')` -> `Table` + `ReadsFrom`.
pub fn apply_php_uast_semantics<'a>(
    arena: &UastArena,
    root: NodeId,
    ctx: &SemanticFileContext<'a>,
    out: &mut UastExtractOutput<'a>,
) {
    let src = ctx.source;
    let file_id = ctx.file_id();
    let project_name = ctx.project_name.unwrap_or(ctx.file_path);

    let mut seen_nodes: FxHashSet<String> = out.parsed.nodes.iter().map(|n| n.id.clone()).collect();
    let mut seen_edges: FxHashSet<(String, String, RelationshipKind)> = out
        .parsed
        .edges
        .iter()
        .map(|e| (e.from_id.clone(), e.to_id.clone(), e.kind))
        .collect();

    // Map type name -> node id and function name -> node id for linking endpoints / tables.
    let mut type_ids_by_name: FxHashMap<String, String> = FxHashMap::default();
    let mut fn_ids_by_name: FxHashMap<String, String> = FxHashMap::default();
    for n in &out.parsed.nodes {
        if n.kind == NodeKind::Type {
            type_ids_by_name
                .entry(n.name.clone())
                .or_insert_with(|| n.id.clone());
        } else if n.kind == NodeKind::Function {
            fn_ids_by_name
                .entry(n.name.clone())
                .or_insert_with(|| n.id.clone());
        }
    }

    let mut entity_roles: FxHashSet<String> = FxHashSet::default();
    let mut controller_roles: FxHashSet<String> = FxHashSet::default();

    // Walk UAST TypeDeclarations for Symfony/API-Platform routes, Doctrine/Eloquent entities, and controllers.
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
            let type_name = arena.slice_trimmed(*name, src);
            if type_name.is_empty() {
                return true;
            }
            let type_id = type_ids_by_name
                .get(type_name)
                .cloned()
                .unwrap_or_else(|| file_id.clone());
            let (type_line, _) = node.span.start_pos_1based();

            let mut class_route_prefix = String::new();
            let mut class_route_method = String::from("GET");
            let mut doctrine_table: Option<String> = None;
            let mut is_doctrine_entity = false;
            let mut api_platform_endpoints: Vec<(String, String, u32)> = Vec::new();

            for &aid in arena.children_of(*annotations) {
                let ann_line = arena
                    .get(aid)
                    .map(|n| n.span.start_pos_1based().0)
                    .unwrap_or(type_line);
                if let Some((aname, args)) = get_annotation(arena, aid, src) {
                    let simple = aname.rsplit('\\').next().unwrap_or(aname);
                    if simple.eq_ignore_ascii_case("Route")
                        && let Some((path, verb)) = extract_route_from_ann(arena, args, src)
                    {
                        class_route_prefix = path;
                        class_route_method = verb;
                    } else if simple.eq_ignore_ascii_case("Table")
                        && let Some(tbl) = extract_table_from_ann(arena, args, src)
                    {
                        doctrine_table = Some(tbl);
                    } else if simple.eq_ignore_ascii_case("Entity") {
                        is_doctrine_entity = true;
                    } else if simple.eq_ignore_ascii_case("ApiResource") {
                        extract_api_resource_endpoints(
                            arena,
                            args,
                            src,
                            type_name,
                            ann_line,
                            &mut api_platform_endpoints,
                        );
                    } else if let Some(verb) = api_platform_operation_verb(simple)
                        && let Some(uri) = extract_uri_template_from_args(arena, args, src)
                    {
                        api_platform_endpoints.push((verb.to_owned(), uri, ann_line));
                    }
                }
            }

            let mut base_names = Vec::new();
            for &bt_id in arena.children_of(*base_types) {
                if let Some(bt_n) = arena.get(bt_id)
                    && let NodePayload::BaseTypeClause { type_ref, .. } = &bt_n.payload
                    && let Some(tr_n) = arena.get(*type_ref)
                    && let NodePayload::TypeReference { name: bn, .. } = &tr_n.payload
                {
                    base_names.push(arena.slice_trimmed(*bn, src));
                }
            }

            let is_eloquent = base_names.iter().any(|b| {
                let short = b.rsplit('\\').next().unwrap_or(b);
                matches!(short, "Model" | "Authenticatable" | "Pivot" | "Zend_Db_Table")
            });

            let is_zend_controller = base_names.iter().any(|b| {
                let short = b.rsplit('\\').next().unwrap_or(b);
                matches!(short, "Zend_Controller_Action" | "Zend_Rest_Controller")
            });

            // Inspect members for Eloquent `$table = '...'`, `__invoke`, Zend `*Action`, and method `#[Route]` attributes.
            let mut eloquent_table: Option<String> = None;
            let mut has_method_route = false;
            let mut invoke_fn_id: Option<String> = None;
            for &mid in arena.children_of(*members) {
                let Some(mnode) = arena.get(mid) else {
                    continue;
                };
                match &mnode.payload {
                    NodePayload::MemberDeclaration {
                        name: mname,
                        initializer: Some(init_id),
                        ..
                    } => {
                        let mn = arena.slice_trimmed(*mname, src);
                        if matches!(mn, "table" | "_name" | "_tableName")
                            && let Some(val) = extract_string_literal(arena, *init_id, src)
                        {
                            eloquent_table = Some(val.to_owned());
                        }
                    }
                    NodePayload::FunctionDeclaration {
                        name: fname,
                        annotations: f_anns,
                        ..
                    } => {
                        let fn_name = arena.slice_trimmed(*fname, src);
                        let (line_no, _) = mnode.span.start_pos_1based();
                        let fn_id = fn_ids_by_name
                            .get(fn_name)
                            .cloned()
                            .unwrap_or_else(|| type_id.clone());
                        if fn_name.eq_ignore_ascii_case("__invoke") {
                            invoke_fn_id = Some(fn_id.clone());
                        }
                        if out.is_test {
                            continue;
                        }
                        if is_zend_controller
                            && let Some(action) = fn_name.strip_suffix("Action")
                            && !action.is_empty()
                        {
                            let ctrl_stem = type_name
                                .strip_suffix("Controller")
                                .unwrap_or(type_name)
                                .replace('_', "/")
                                .to_ascii_lowercase();
                            let full_route = normalize_http_route(
                                &ctrl_stem,
                                &action.to_ascii_lowercase(),
                            );
                            emit_php_endpoint(
                                out,
                                &mut seen_nodes,
                                &mut seen_edges,
                                project_name,
                                ctx.file_path,
                                &fn_id,
                                "ANY",
                                &full_route,
                                "zend-framework",
                                line_no,
                            );
                        }
                        for &fa_id in arena.children_of(*f_anns) {
                            if let Some((aname, args)) = get_annotation(arena, fa_id, src) {
                                let simple = aname.rsplit('\\').next().unwrap_or(aname);
                                if simple.eq_ignore_ascii_case("Route")
                                    && let Some((raw_route, http_method)) =
                                        extract_route_from_ann(arena, args, src)
                                {
                                    has_method_route = true;
                                    let full_route =
                                        normalize_http_route(&class_route_prefix, &raw_route);
                                    emit_php_endpoint(
                                        out,
                                        &mut seen_nodes,
                                        &mut seen_edges,
                                        project_name,
                                        ctx.file_path,
                                        &fn_id,
                                        &http_method,
                                        &full_route,
                                        "symfony",
                                        line_no,
                                    );
                                }
                            }
                        }
                    }
                    _ => {}
                }
            }

            // Invokable Symfony controller: class-level `#[Route('/path')]` + `__invoke()`.
            if !out.is_test && !class_route_prefix.is_empty() && !has_method_route
                && let Some(ref inv_id) = invoke_fn_id
            {
                let full_route = normalize_http_route("", &class_route_prefix);
                emit_php_endpoint(
                    out,
                    &mut seen_nodes,
                    &mut seen_edges,
                    project_name,
                    ctx.file_path,
                    inv_id,
                    &class_route_method,
                    &full_route,
                    "symfony",
                    type_line,
                );
            }

            // API Platform `#[ApiResource]` / operation endpoints on non-test classes.
            if !out.is_test {
                for (verb, raw_route, ep_line) in api_platform_endpoints {
                    let full_route = normalize_http_route("", &raw_route);
                    emit_php_endpoint(
                        out,
                        &mut seen_nodes,
                        &mut seen_edges,
                        project_name,
                        ctx.file_path,
                        &type_id,
                        &verb,
                        &full_route,
                        "api-platform",
                        ep_line,
                    );
                }
            }

            let bound_table = doctrine_table
                .or(eloquent_table)
                .or_else(|| is_doctrine_entity.then(|| type_name.to_owned()))
                .or_else(|| is_eloquent.then(|| type_name.to_owned()));

            if let Some(tbl) = bound_table {
                entity_roles.insert(type_id.clone());
                if !out.is_test {
                    let tid = ids::table_id(&tbl);
                    if seen_nodes.insert(tid.clone()) {
                        out.parsed.add_node(
                            ExtractedNode::new(&tid, NodeKind::Table, tbl.as_str())
                                .with_path(ctx.file_path)
                                .with_file_path(ctx.file_path)
                                .with_language("sql"),
                        );
                    }
                    if seen_edges.insert((
                        type_id.clone(),
                        tid.clone(),
                        RelationshipKind::PersistedIn,
                    )) {
                        out.parsed.add_edge(ExtractedEdge::new(
                            &type_id,
                            &tid,
                            RelationshipKind::PersistedIn,
                        ));
                    }
                }
            } else if type_name.ends_with("Controller")
                || base_names.iter().any(|b| b.contains("Controller"))
            {
                controller_roles.insert(type_id);
            }
        }
        true
    });

    for n in &mut out.parsed.nodes {
        if n.kind == NodeKind::Type {
            if entity_roles.contains(&n.id) {
                n.set_prop("role", "Entity");
            } else if controller_roles.contains(&n.id) {
                n.set_prop("role", "Controller");
            }
        }
    }

    // Special PHP call rules: WordPress `register_rest_route` and Laravel `DB::table`.
    if !out.is_test {
        let calls: Vec<_> = out.semantics.calls.clone();
        for call in &calls {
            if matches!(
                call.method.to_ascii_lowercase().as_str(),
                "update" | "insert" | "delete"
            ) && (call.receiver.to_ascii_lowercase().contains("conn")
                || call.receiver.to_ascii_lowercase().contains("db"))
                && let Some(tbl) = call.args.first().and_then(|a| a.string_value.as_deref())
                && !tbl.is_empty()
                && !tbl.contains(' ')
            {
                let op_upper = call.method.to_ascii_uppercase();
                let tid = ids::table_id(tbl);
                if seen_nodes.insert(tid.clone()) {
                    out.parsed.add_node(
                        ExtractedNode::new(&tid, NodeKind::Table, tbl)
                            .with_path(ctx.file_path)
                            .with_file_path(ctx.file_path)
                            .with_language("sql"),
                    );
                }
                let qname = format!("{op_upper} {tbl}");
                let qid = ids::symbol_id(
                    ctx.file_path,
                    NodeKind::Query,
                    &format!("dbal_{}_{}_{}", call.method.to_ascii_lowercase(), tbl, call.line),
                );
                if seen_nodes.insert(qid.clone()) {
                    out.parsed.add_node(
                        ExtractedNode::new(&qid, NodeKind::Query, &qname)
                            .with_path(ctx.file_path)
                            .with_file_path(ctx.file_path)
                            .with_language("sql")
                            .with_line_range(call.line, call.line)
                            .with_prop("operation", op_upper.as_str()),
                    );
                }
                if seen_edges.insert((
                    call.enclosing_id.clone(),
                    qid.clone(),
                    RelationshipKind::QueriesDb,
                )) {
                    out.parsed.add_edge(ExtractedEdge::new(
                        &call.enclosing_id,
                        &qid,
                        RelationshipKind::QueriesDb,
                    ));
                }
                if seen_edges.insert((qid.clone(), tid.clone(), RelationshipKind::WritesTo)) {
                    out.parsed.add_edge(ExtractedEdge::new(
                        &qid,
                        &tid,
                        RelationshipKind::WritesTo,
                    ));
                }
                if seen_edges.insert((
                    call.enclosing_id.clone(),
                    tid.clone(),
                    RelationshipKind::WritesTo,
                )) {
                    out.parsed.add_edge(ExtractedEdge::new(
                        &call.enclosing_id,
                        &tid,
                        RelationshipKind::WritesTo,
                    ));
                }
            }
            if call.method.eq_ignore_ascii_case("register_rest_route") {
                let ns = call
                    .args
                    .first()
                    .and_then(|a| a.string_value.as_deref())
                    .unwrap_or("");
                let path = call
                    .args
                    .get(1)
                    .and_then(|a| a.string_value.as_deref())
                    .unwrap_or("");
                if !ns.is_empty() || !path.is_empty() {
                    let route = normalize_http_route(ns, path);
                    let ep_id = ids::endpoint_id(project_name, "ANY", &route);
                    if seen_nodes.insert(ep_id.clone()) {
                        out.parsed.add_node(
                            ExtractedNode::new(
                                &ep_id,
                                NodeKind::Endpoint,
                                format!("ANY {route}"),
                            )
                            .with_path(ctx.file_path)
                            .with_file_path(ctx.file_path)
                            .with_prop("http_method", "ANY")
                            .with_prop("route", route.as_str())
                            .with_prop("framework", "wordpress")
                            .with_prop("line", call.line),
                        );
                    }
                    if seen_edges.insert((
                        call.enclosing_id.clone(),
                        ep_id.clone(),
                        RelationshipKind::Exposes,
                    )) {
                        out.parsed.add_edge(ExtractedEdge::new(
                            &call.enclosing_id,
                            &ep_id,
                            RelationshipKind::Exposes,
                        ));
                    }
                }
            }
            if call.method.eq_ignore_ascii_case("table")
                && call.receiver.to_ascii_lowercase().contains("db")
                && let Some(tbl) = call
                    .args
                    .first()
                    .and_then(|a| a.string_value.as_deref())
                    .filter(|s| !s.is_empty() && s.len() <= 80)
            {
                let tid = ids::table_id(tbl);
                if seen_nodes.insert(tid.clone()) {
                    out.parsed.add_node(
                        ExtractedNode::new(&tid, NodeKind::Table, tbl)
                            .with_path(ctx.file_path)
                            .with_file_path(ctx.file_path)
                            .with_language("sql"),
                    );
                }
                if seen_edges.insert((
                    call.enclosing_id.clone(),
                    tid.clone(),
                    RelationshipKind::ReadsFrom,
                )) {
                    out.parsed.add_edge(ExtractedEdge::new(
                        &call.enclosing_id,
                        &tid,
                        RelationshipKind::ReadsFrom,
                    ));
                }
            }
            if matches!(
                call.method.to_ascii_lowercase().as_str(),
                "display" | "fetch"
            ) && let Some(tpl) = call
                .args
                .first()
                .and_then(|a| a.string_value.as_deref())
                .filter(|s| {
                    s.ends_with(".tpl")
                        || call.receiver.to_ascii_lowercase().contains("smarty")
                })
                && !tpl.is_empty()
            {
                out.parsed.add_unresolved(
                    crate::UnresolvedRef::new(&file_id, tpl, RelationshipKind::DependsOn)
                        .with_line(call.line)
                        .with_prop("import_kind", "template"),
                );
            }
        }
    }
}

fn get_annotation<'a>(
    arena: &'a UastArena,
    id: NodeId,
    src: &'a str,
) -> Option<(&'a str, NodeRange)> {
    let node = arena.get(id)?;
    let NodePayload::Annotation { name, arguments } = &node.payload else {
        return None;
    };
    Some((arena.slice_trimmed(*name, src), *arguments))
}

fn extract_route_from_ann(
    arena: &UastArena,
    args: NodeRange,
    src: &str,
) -> Option<(String, String)> {
    let mut path: Option<String> = None;
    let mut method = "GET".to_owned();
    for (idx, &aid) in arena.children_of(args).iter().enumerate() {
        let Some(anode) = arena.get(aid) else {
            continue;
        };
        let (arg_name, expr_id) = match &anode.payload {
            NodePayload::Argument { name, expression } => {
                (arena.slice_trimmed(*name, src), *expression)
            }
            _ => ("", Some(aid)),
        };
        if (idx == 0 && arg_name.is_empty())
            || arg_name.eq_ignore_ascii_case("path")
            || arg_name.eq_ignore_ascii_case("value")
        {
            if let Some(eid) = expr_id
                && let Some(s) = extract_string_literal(arena, eid, src)
                && !s.is_empty()
            {
                path = Some(s.to_owned());
            }
        } else if arg_name.eq_ignore_ascii_case("methods")
            && let Some(eid) = expr_id
            && let Some(m) = find_http_verb_in_subtree(arena, eid, src)
        {
            method = m.to_owned();
        }
    }
    path.map(|p| (p, method))
}

#[allow(clippy::too_many_arguments)]
fn emit_php_endpoint<'a>(
    out: &mut UastExtractOutput<'a>,
    seen_nodes: &mut FxHashSet<String>,
    seen_edges: &mut FxHashSet<(String, String, RelationshipKind)>,
    project_name: &str,
    file_path: &str,
    owner_id: &str,
    http_method: &str,
    full_route: &str,
    framework: &str,
    line_no: u32,
) {
    let ep_id = ids::endpoint_id(project_name, http_method, full_route);
    if seen_nodes.insert(ep_id.clone()) {
        out.parsed.add_node(
            ExtractedNode::new(
                &ep_id,
                NodeKind::Endpoint,
                format!("{http_method}:{full_route}"),
            )
            .with_path(file_path)
            .with_file_path(file_path)
            .with_prop("http_method", http_method)
            .with_prop("route", full_route)
            .with_prop("framework", framework)
            .with_prop("line", line_no),
        );
    }
    if seen_edges.insert((
        owner_id.to_owned(),
        ep_id.clone(),
        RelationshipKind::Exposes,
    )) {
        out.parsed.add_edge(ExtractedEdge::new(
            owner_id,
            &ep_id,
            RelationshipKind::Exposes,
        ));
    }
}

fn api_platform_operation_verb(simple_name: &str) -> Option<&'static str> {
    match simple_name.to_ascii_lowercase().as_str() {
        "get" | "getcollection" => Some("GET"),
        "post" => Some("POST"),
        "put" => Some("PUT"),
        "patch" => Some("PATCH"),
        "delete" => Some("DELETE"),
        "head" => Some("HEAD"),
        "options" => Some("OPTIONS"),
        _ => None,
    }
}

fn extract_uri_template_from_args(arena: &UastArena, args: NodeRange, src: &str) -> Option<String> {
    for (idx, &aid) in arena.children_of(args).iter().enumerate() {
        let Some(anode) = arena.get(aid) else {
            continue;
        };
        let (arg_name, expr_id) = match &anode.payload {
            NodePayload::Argument { name, expression } => {
                (arena.slice_trimmed(*name, src), *expression)
            }
            _ => ("", Some(aid)),
        };
        if ((idx == 0 && arg_name.is_empty())
            || arg_name.eq_ignore_ascii_case("uriTemplate")
            || arg_name.eq_ignore_ascii_case("path"))
            && let Some(eid) = expr_id
            && let Some(s) = extract_string_literal(arena, eid, src)
            && !s.is_empty()
        {
            return Some(s.to_owned());
        }
    }
    None
}

fn extract_api_resource_endpoints(
    arena: &UastArena,
    args: NodeRange,
    src: &str,
    type_name: &str,
    default_line: u32,
    out: &mut Vec<(String, String, u32)>,
) {
    let mut uri_template: Option<String> = None;
    let mut route_prefix: Option<String> = None;
    let mut operations_expr: Option<NodeId> = None;

    for &aid in arena.children_of(args) {
        let Some(anode) = arena.get(aid) else {
            continue;
        };
        let NodePayload::Argument { name, expression } = &anode.payload else {
            continue;
        };
        let arg_name = arena.slice_trimmed(*name, src);
        let Some(eid) = *expression else {
            continue;
        };
        if arg_name.eq_ignore_ascii_case("uriTemplate") {
            if let Some(s) = extract_string_literal(arena, eid, src) {
                uri_template = Some(s.to_owned());
            }
        } else if arg_name.eq_ignore_ascii_case("routePrefix") {
            if let Some(s) = extract_string_literal(arena, eid, src) {
                route_prefix = Some(s.to_owned());
            }
        } else if arg_name.eq_ignore_ascii_case("operations") {
            operations_expr = Some(eid);
        }
    }

    let default_resource_route = || {
        let snake = to_snake_case(type_name);
        let plural = if snake.ends_with('s') {
            snake
        } else {
            format!("{snake}s")
        };
        if let Some(ref p) = route_prefix {
            normalize_http_route(p, &plural)
        } else {
            format!("/{plural}")
        }
    };

    let mut found_ops = false;
    if let Some(ops_id) = operations_expr {
        arena.walk_preorder_pruning(ops_id, |nid| {
            let Some(n) = arena.get(nid) else {
                return false;
            };
            if let NodePayload::CallExpression {
                method,
                arguments,
                ..
            } = &n.payload
            {
                let callee = arena.slice_trimmed(*method, src);
                let simple = callee.rsplit('\\').next().unwrap_or(callee);
                if let Some(verb) = api_platform_operation_verb(simple) {
                    found_ops = true;
                    let op_uri = extract_uri_template_from_args(arena, *arguments, src)
                        .or_else(|| uri_template.clone())
                        .unwrap_or_else(&default_resource_route);
                    let route = if let Some(ref p) = route_prefix {
                        normalize_http_route(p, &op_uri)
                    } else {
                        op_uri
                    };
                    let (op_line, _) = n.span.start_pos_1based();
                    out.push((verb.to_owned(), route, op_line.max(1)));
                }
            }
            true
        });
    }

    if !found_ops {
        let route = uri_template.unwrap_or_else(default_resource_route);
        out.push(("GET".to_owned(), route, default_line));
    }
}

fn extract_table_from_ann(arena: &UastArena, args: NodeRange, src: &str) -> Option<String> {
    for (idx, &aid) in arena.children_of(args).iter().enumerate() {
        let Some(anode) = arena.get(aid) else {
            continue;
        };
        let (arg_name, expr_id) = match &anode.payload {
            NodePayload::Argument { name, expression } => {
                (arena.slice_trimmed(*name, src), *expression)
            }
            _ => ("", Some(aid)),
        };
        if ((idx == 0 && arg_name.is_empty()) || arg_name.eq_ignore_ascii_case("name"))
            && let Some(eid) = expr_id
            && let Some(s) = extract_string_literal(arena, eid, src)
        {
            let clean = s.trim_matches('`').trim();
            if !clean.is_empty() {
                return Some(clean.to_owned());
            }
        }
    }
    None
}

fn extract_string_literal<'a>(arena: &'a UastArena, id: NodeId, src: &'a str) -> Option<&'a str> {
    let node = arena.get(id)?;
    if let NodePayload::LiteralExpression { value, .. } = &node.payload {
        let s = arena.slice_trimmed(*value, src).trim_matches(['\'', '"']);
        if !s.is_empty() {
            return Some(s);
        }
    }
    None
}

fn find_http_verb_in_subtree(arena: &UastArena, id: NodeId, src: &str) -> Option<&'static str> {
    let mut found = None;
    arena.walk_preorder_pruning(id, |nid| {
        if found.is_some() {
            return false;
        }
        if let Some(n) = arena.get(nid)
            && let NodePayload::LiteralExpression { value, .. } = &n.payload
        {
            let raw = arena.slice_trimmed(*value, src);
            for tok in raw.split(|c: char| !c.is_ascii_alphabetic()) {
                match tok.to_ascii_uppercase().as_str() {
                    "GET" => {
                        found = Some("GET");
                        return false;
                    }
                    "POST" => {
                        found = Some("POST");
                        return false;
                    }
                    "PUT" => {
                        found = Some("PUT");
                        return false;
                    }
                    "DELETE" => {
                        found = Some("DELETE");
                        return false;
                    }
                    "PATCH" => {
                        found = Some("PATCH");
                        return false;
                    }
                    "OPTIONS" => {
                        found = Some("OPTIONS");
                        return false;
                    }
                    "HEAD" => {
                        found = Some("HEAD");
                        return false;
                    }
                    _ => {}
                }
            }
        }
        true
    });
    found
}

fn to_snake_case(name: &str) -> String {
    let mut out = String::with_capacity(name.len() + 4);
    for (i, ch) in name.chars().enumerate() {
        if ch.is_ascii_uppercase() {
            if i > 0 {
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
    use crate::php::libraries::php_extension_registry;
    use crate::{CallArg, DecoratorSite, FileSemantics, ParsedFile, SemanticContext};
    use ce_uast::{
        CallSyntaxKind, CallValueSemantics, CollectionSyntaxKind, FunctionSyntaxKind,
        LiteralSyntaxKind, SourceSlice, SyntaxModifiers, TextSpan, TypeSyntaxKind,
    };

    fn sp(line: u32) -> TextSpan {
        TextSpan {
            start_byte: 0,
            end_byte: 0,
            start_line: line.saturating_sub(1),
            start_col: 0,
            end_line: line.saturating_sub(1),
            end_col: 0,
        }
    }

    #[test]
    fn php_extension_registry_emits_doctrine_tables_and_symfony_routes() {
        let reg = php_extension_registry();
        let file_sem = FileSemantics {
            decorators: vec![
                DecoratorSite {
                    name: "ORM\\Entity",
                    args: vec![],
                    line: 10,
                    owner_id: "sym:src/Entity/Book.php:Type:Book".to_owned(),
                    target_id: "sym:src/Entity/Book.php:Type:Book".to_owned(),
                    target_name: "Book".to_owned(),
                    class_route_prefix: String::new(),
                    is_type_level: true,
                },
                DecoratorSite {
                    name: "ORM\\Entity",
                    args: vec![],
                    line: 20,
                    owner_id: "sym:src/Entity/User.php:Type:User".to_owned(),
                    target_id: "sym:src/Entity/User.php:Type:User".to_owned(),
                    target_name: "User".to_owned(),
                    class_route_prefix: String::new(),
                    is_type_level: true,
                },
                DecoratorSite {
                    name: "ORM\\Table",
                    args: vec![CallArg {
                        raw: "'app_users'",
                        string_value: Some("app_users".to_owned()),
                        is_numeric: false,
                    }],
                    line: 21,
                    owner_id: "sym:src/Entity/User.php:Type:User".to_owned(),
                    target_id: "sym:src/Entity/User.php:Type:User".to_owned(),
                    target_name: "User".to_owned(),
                    class_route_prefix: String::new(),
                    is_type_level: true,
                },
                DecoratorSite {
                    name: "Route",
                    args: vec![CallArg {
                        raw: "'/api'",
                        string_value: Some("/api".to_owned()),
                        is_numeric: false,
                    }],
                    line: 30,
                    owner_id: "sym:src/Controller/BookController.php:Type:BookController".to_owned(),
                    target_id: "sym:src/Controller/BookController.php:Type:BookController".to_owned(),
                    target_name: "BookController".to_owned(),
                    class_route_prefix: String::new(),
                    is_type_level: true,
                },
                DecoratorSite {
                    name: "Route",
                    args: vec![CallArg {
                        raw: "'/books'",
                        string_value: Some("/books".to_owned()),
                        is_numeric: false,
                    }],
                    line: 35,
                    owner_id: "sym:src/Controller/BookController.php:Type:BookController".to_owned(),
                    target_id: "sym:src/Controller/BookController.php:Function:BookController.list"
                        .to_owned(),
                    target_name: "list".to_owned(),
                    class_route_prefix: String::new(),
                    is_type_level: false,
                },
            ],
            ..FileSemantics::default()
        };
        let ctx = SemanticContext {
            file_path: "src/Entity/Book.php",
            project_name: "demo",
            imports: &[],
            project_packages: &[],
            produced_packages: &[],
            is_test: false,
        };
        let mut pf = ParsedFile::new(ctx.file_path, "php");
        reg.apply(&file_sem, &ctx, &mut pf);

        let tables: Vec<&str> = pf
            .nodes
            .iter()
            .filter(|n| n.kind == NodeKind::Table)
            .map(|n| n.name.as_str())
            .collect();
        assert!(tables.contains(&"Book"), "expected Book table, got {tables:?}");
        assert!(
            tables.contains(&"app_users"),
            "expected explicit app_users table, got {tables:?}"
        );
        assert!(
            !tables.contains(&"User"),
            "ORM\\Table should override ORM\\Entity class-name fallback, got {tables:?}"
        );

        let endpoints: Vec<&str> = pf
            .nodes
            .iter()
            .filter(|n| n.kind == NodeKind::Endpoint)
            .map(|n| n.name.as_str())
            .collect();
        assert!(
            endpoints.iter().any(|e| e.contains("/api/books")),
            "expected /api/books endpoint, got {endpoints:?}"
        );
    }

    #[test]
    fn php_uast_hook_emits_doctrine_symfony_and_api_resource_without_prepopulated_nodes() {
        let mut arena = UastArena::with_capacity(32);

        // #[ORM\Entity] #[ORM\Table(name: '`orders`')] #[ApiResource(operations: [new Post(uriTemplate: '/orders')])]
        // class Order { #[Route('/health', methods: ['POST'])] public function ping() {} }
        let s_orm_entity = arena.intern_str("ORM\\Entity");
        let s_orm_table = arena.intern_str("ORM\\Table");
        let s_name = arena.intern_str("name");
        let s_orders_lit = arena.intern_str("'`orders`'");
        let s_api_res = arena.intern_str("ApiResource");
        let s_operations = arena.intern_str("operations");
        let s_post = arena.intern_str("Post");
        let s_uri_template = arena.intern_str("uriTemplate");
        let s_orders_path = arena.intern_str("'/orders'");
        let s_route = arena.intern_str("Route");
        let s_methods = arena.intern_str("methods");
        let s_post_lit = arena.intern_str("'POST'");
        let s_health = arena.intern_str("'/health'");
        let s_order_cls = arena.intern_str("Order");
        let s_ping = arena.intern_str("ping");

        let tbl_lit = arena.alloc(
            sp(2),
            NodePayload::LiteralExpression {
                kind: LiteralSyntaxKind::String,
                value: s_orders_lit,
            },
        );
        let tbl_arg = arena.alloc(
            sp(2),
            NodePayload::Argument {
                name: s_name,
                expression: Some(tbl_lit),
            },
        );
        let tbl_args = arena.push_children(&[tbl_arg]);
        let ann_entity = arena.alloc(
            sp(1),
            NodePayload::Annotation {
                name: s_orm_entity,
                arguments: NodeRange::EMPTY,
            },
        );
        let ann_table = arena.alloc(
            sp(2),
            NodePayload::Annotation {
                name: s_orm_table,
                arguments: tbl_args,
            },
        );

        let op_uri_lit = arena.alloc(
            sp(3),
            NodePayload::LiteralExpression {
                kind: LiteralSyntaxKind::String,
                value: s_orders_path,
            },
        );
        let op_uri_arg = arena.alloc(
            sp(3),
            NodePayload::Argument {
                name: s_uri_template,
                expression: Some(op_uri_lit),
            },
        );
        let op_args = arena.push_children(&[op_uri_arg]);
        let post_call = arena.alloc(
            sp(3),
            NodePayload::CallExpression {
                kind: CallSyntaxKind::Constructor,
                semantics: CallValueSemantics::None,
                callee: None,
                receiver: SourceSlice::EMPTY,
                method: s_post,
                arguments: op_args,
            },
        );
        let ops_arr_elems = arena.push_children(&[post_call]);
        let ops_arr = arena.alloc(
            sp(3),
            NodePayload::CollectionExpression {
                kind: CollectionSyntaxKind::Array,
                elements: ops_arr_elems,
            },
        );
        let ops_arg = arena.alloc(
            sp(3),
            NodePayload::Argument {
                name: s_operations,
                expression: Some(ops_arr),
            },
        );
        let api_res_args = arena.push_children(&[ops_arg]);
        let ann_api_res = arena.alloc(
            sp(3),
            NodePayload::Annotation {
                name: s_api_res,
                arguments: api_res_args,
            },
        );

        let route_path_lit = arena.alloc(
            sp(5),
            NodePayload::LiteralExpression {
                kind: LiteralSyntaxKind::String,
                value: s_health,
            },
        );
        let route_path_arg = arena.alloc(
            sp(5),
            NodePayload::Argument {
                name: SourceSlice::EMPTY,
                expression: Some(route_path_lit),
            },
        );
        let route_verb_lit = arena.alloc(
            sp(5),
            NodePayload::LiteralExpression {
                kind: LiteralSyntaxKind::String,
                value: s_post_lit,
            },
        );
        let route_verb_arg = arena.alloc(
            sp(5),
            NodePayload::Argument {
                name: s_methods,
                expression: Some(route_verb_lit),
            },
        );
        let route_args = arena.push_children(&[route_path_arg, route_verb_arg]);
        let ann_route = arena.alloc(
            sp(5),
            NodePayload::Annotation {
                name: s_route,
                arguments: route_args,
            },
        );
        let fn_anns = arena.push_children(&[ann_route]);
        let ping_fn = arena.alloc(
            sp(6),
            NodePayload::FunctionDeclaration {
                kind: FunctionSyntaxKind::Method,
                name: s_ping,
                receiver_type: SourceSlice::EMPTY,
                modifiers: SyntaxModifiers::PUBLIC,
                annotations: fn_anns,
                parameters: NodeRange::EMPTY,
                return_type: None,
                body: None,
            },
        );
        let members = arena.push_children(&[ping_fn]);
        let cls_anns = arena.push_children(&[ann_entity, ann_table, ann_api_res]);
        let cls = arena.alloc(
            sp(4),
            NodePayload::TypeDeclaration {
                kind: TypeSyntaxKind::Class,
                name: s_order_cls,
                modifiers: SyntaxModifiers::PUBLIC,
                annotations: cls_anns,
                base_types: NodeRange::EMPTY,
                members,
            },
        );
        let doc_kids = arena.push_children(&[cls]);
        let root = arena.alloc(sp(1), NodePayload::Document { children: doc_kids });
        arena.root = Some(root);

        let ctx = SemanticFileContext {
            file_path: "src/Entity/Order.php",
            source: "",
            project_id: None,
            project_name: Some("shop"),
            is_test_project: false,
            project_packages: &[],
            is_test_file: false,
        };
        let mut pf = ParsedFile::new(ctx.file_path, "php");
        pf.add_node(crate::extract_file_node_from_ctx(&ctx, "php"));
        let mut out = UastExtractOutput {
            parsed: pf,
            imports: Vec::new(),
            semantics: FileSemantics::default(),
            is_test: false,
            file_namespace: None,
            first_top_level_stmt_line: None,
        };

        apply_php_uast_semantics(&arena, root, &ctx, &mut out);

        assert!(
            out.parsed
                .nodes
                .iter()
                .any(|n| n.kind == NodeKind::Table && n.name == "orders"),
            "expected trimmed `orders` Table, got: {:?}",
            out.parsed.nodes
        );
        let endpoints: Vec<&str> = out
            .parsed
            .nodes
            .iter()
            .filter(|n| n.kind == NodeKind::Endpoint)
            .map(|n| n.name.as_str())
            .collect();
        assert!(
            endpoints.contains(&"POST:/orders"),
            "expected API Platform POST:/orders endpoint, got {endpoints:?}"
        );
        assert!(
            endpoints.contains(&"POST:/health"),
            "expected Symfony POST:/health endpoint, got {endpoints:?}"
        );
    }
}
