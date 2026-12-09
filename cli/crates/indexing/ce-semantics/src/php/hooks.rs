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
/// - Symfony `#[Route]` / `@Route` class prefixes and method endpoints,
/// - Doctrine `#[ORM\Entity]` / `#[ORM\Table]` & Eloquent `Model` (`$table`) -> `Table` + `PersistedIn`,
/// - WordPress `register_rest_route('ns', '/route', ...)` -> `Endpoint`,
/// - Laravel `DB::table('orders')` -> `Table` + `ReadsFrom`.
pub fn apply_php_uast_semantics<'a>(
    arena: &UastArena,
    root: NodeId,
    ctx: &SemanticFileContext<'a>,
    out: &mut UastExtractOutput<'a>,
) {
    let src = ctx.source;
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

    // Walk UAST TypeDeclarations for Symfony routes, Doctrine/Eloquent entities, and controllers.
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
            let Some(type_id) = type_ids_by_name.get(type_name).cloned() else {
                return true;
            };

            let mut class_route_prefix = String::new();
            let mut doctrine_table: Option<String> = None;
            let mut is_doctrine_entity = false;

            for &aid in arena.children_of(*annotations) {
                if let Some((aname, args)) = get_annotation(arena, aid, src) {
                    let simple = aname.rsplit('\\').next().unwrap_or(aname);
                    if simple.eq_ignore_ascii_case("Route")
                        && let Some((path, _)) = extract_route_from_ann(arena, args, src)
                    {
                        class_route_prefix = path;
                    } else if simple.eq_ignore_ascii_case("Table")
                        && let Some(tbl) = extract_table_from_ann(arena, args, src)
                    {
                        doctrine_table = Some(tbl);
                    } else if simple.eq_ignore_ascii_case("Entity") {
                        is_doctrine_entity = true;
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

            // Inspect members for Eloquent `$table = '...'` and method `#[Route]` attributes.
            let mut eloquent_table: Option<String> = None;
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
                    } if !out.is_test => {
                        let fn_name = arena.slice_trimmed(*fname, src);
                        let (line_no, _) = mnode.span.start_pos_1based();
                        let fn_id = fn_ids_by_name
                            .get(fn_name)
                            .cloned()
                            .unwrap_or_else(|| type_id.clone());
                        for &fa_id in arena.children_of(*f_anns) {
                            if let Some((aname, args)) = get_annotation(arena, fa_id, src) {
                                let simple = aname.rsplit('\\').next().unwrap_or(aname);
                                if simple.eq_ignore_ascii_case("Route")
                                    && let Some((raw_route, http_method)) =
                                        extract_route_from_ann(arena, args, src)
                                {
                                    let full_route =
                                        normalize_http_route(&class_route_prefix, &raw_route);
                                    let ep_id =
                                        ids::endpoint_id(project_name, &http_method, &full_route);
                                    if seen_nodes.insert(ep_id.clone()) {
                                        out.parsed.add_node(
                                            ExtractedNode::new(
                                                &ep_id,
                                                NodeKind::Endpoint,
                                                format!("{http_method}:{full_route}"),
                                            )
                                            .with_path(ctx.file_path)
                                            .with_file_path(ctx.file_path)
                                            .with_prop("http_method", http_method.as_str())
                                            .with_prop("route", full_route.as_str())
                                            .with_prop("framework", "symfony")
                                            .with_prop("line", line_no),
                                        );
                                    }
                                    if seen_edges.insert((
                                        fn_id.clone(),
                                        ep_id.clone(),
                                        RelationshipKind::Exposes,
                                    )) {
                                        out.parsed.add_edge(ExtractedEdge::new(
                                            &fn_id,
                                            &ep_id,
                                            RelationshipKind::Exposes,
                                        ));
                                    }
                                }
                            }
                        }
                    }
                    _ => {}
                }
            }

            let bound_table = doctrine_table
                .or(eloquent_table)
                .or_else(|| is_doctrine_entity.then(|| to_snake_case(type_name)))
                .or_else(|| {
                    is_eloquent.then(|| {
                        let snake = to_snake_case(type_name);
                        if snake.ends_with('s') {
                            snake
                        } else {
                            format!("{snake}s")
                        }
                    })
                });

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
                    let ep_id = ids::endpoint_id(project_name, "REQUEST", &route);
                    if seen_nodes.insert(ep_id.clone()) {
                        out.parsed.add_node(
                            ExtractedNode::new(
                                &ep_id,
                                NodeKind::Endpoint,
                                format!("REQUEST {route}"),
                            )
                            .with_path(ctx.file_path)
                            .with_file_path(ctx.file_path)
                            .with_prop("http_method", "REQUEST")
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
            && !s.is_empty()
        {
            return Some(s.to_owned());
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
