//! ColdFusion / CFML platform semantics bundle (`ce-semantics/src/coldfusion.rs` — zero `tree-sitter`).

use ce_ontology::{NodeKind, RelationshipKind};
use ce_parser_sdk::ParserId;
use ce_uast::{LiteralSyntaxKind, NodeId, NodePayload, NodeRange, UastArena};
use rustc_hash::FxHashSet;
use serde_json::json;

use crate::{
    ExtractedEdge, ExtractedNode, LanguageSemanticProfile, LanguageSemantics, PlatformSemantics,
    SemanticFileContext, SemanticsRegistry, UastExtractOutput, UnresolvedRef,
    emit_external_service_call, extract_sql_table_ops, ids, looks_like_sql, normalize_http_route,
};

static COLDFUSION_SEMANTIC_PROFILE: LanguageSemanticProfile = LanguageSemanticProfile {
    is_code_language: true,
    ..LanguageSemanticProfile::EMPTY
};

/// Registers ColdFusion/CFML language semantics (`coldfusion`) into [`SemanticsRegistry`].
#[derive(Debug, Default, Clone, Copy)]
pub struct ColdfusionSemantics;

impl PlatformSemantics for ColdfusionSemantics {
    fn name(&self) -> &'static str {
        "coldfusion"
    }

    fn register(&self, registry: &mut SemanticsRegistry) {
        registry.register(ColdfusionLanguageSemantics);
    }
}

#[derive(Debug, Default, Clone, Copy)]
pub struct ColdfusionLanguageSemantics;

impl LanguageSemantics for ColdfusionLanguageSemantics {
    fn parser_id(&self) -> ParserId {
        ParserId("coldfusion")
    }

    fn semantic_profile(&self) -> &'static LanguageSemanticProfile {
        &COLDFUSION_SEMANTIC_PROFILE
    }

    fn requires_live_uast(&self) -> bool {
        true
    }

    fn apply_uast_semantics<'a>(
        &self,
        arena: &UastArena,
        root: NodeId,
        ctx: &SemanticFileContext<'a>,
        out: &mut UastExtractOutput<'a>,
    ) {
        apply_coldfusion_uast_semantics(arena, root, ctx, out);
    }
}

fn apply_coldfusion_uast_semantics<'a>(
    arena: &UastArena,
    root: NodeId,
    ctx: &SemanticFileContext<'a>,
    out: &mut UastExtractOutput<'a>,
) {
    let src = ctx.source;
    let file_id = ctx.file_id();
    let project_name = ctx.project_name.unwrap_or(ctx.file_path);

    let comp_name = ctx
        .file_name()
        .rsplit_once('.')
        .map(|(stem, _)| stem)
        .unwrap_or(ctx.file_name());

    let mut seen_nodes: FxHashSet<String> = out.parsed.nodes.iter().map(|n| n.id.clone()).collect();
    let mut seen_edges: FxHashSet<(String, String, RelationshipKind)> = out
        .parsed
        .edges
        .iter()
        .map(|e| (e.from_id.clone(), e.to_id.clone(), e.kind))
        .collect();
    let mut seen_tables: FxHashSet<String> = FxHashSet::default();

    // 1. Emit `<cfcomponent>` / `component {}` as `NodeKind::Type` with `InheritsFrom`
    //    and attach component methods via `HasMethod`.
    let mut component_id: Option<String> = None;
    if let Some(&tid_node_id) = arena.all_types.first()
        && let Some(tnode) = arena.get(tid_node_id)
        && let NodePayload::TypeDeclaration {
            name, base_types, ..
        } = &tnode.payload
    {
        let resolved_name = {
            let n = arena.slice_trimmed(*name, src);
            if n.is_empty() { comp_name } else { n }
        };
        let tid = ids::type_id(ctx.file_path, resolved_name);
        let (sl, _) = tnode.span.line_range_1based();
        if seen_nodes.insert(tid.clone()) {
            out.parsed.add_node(
                ExtractedNode::new(&tid, NodeKind::Type, resolved_name)
                    .with_path(ctx.file_path)
                    .with_file_path(ctx.file_path)
                    .with_language("coldfusion")
                    .with_line_range(sl, sl)
                    .with_prop("type_kind", json!("component")),
            );
        }
        if seen_edges.insert((file_id.clone(), tid.clone(), RelationshipKind::Contains)) {
            out.parsed.add_edge(ExtractedEdge::new(
                &file_id,
                &tid,
                RelationshipKind::Contains,
            ));
        }

        for &bt_id in arena.children_of(*base_types) {
            if let Some(bt_node) = arena.get(bt_id)
                && let NodePayload::BaseTypeClause { type_ref, .. } = &bt_node.payload
                && let Some(tr_node) = arena.get(*type_ref)
                && let NodePayload::TypeReference { name: bname, .. } = &tr_node.payload
            {
                let parent = arena.slice_trimmed(*bname, src);
                if !parent.is_empty() {
                    out.parsed.add_unresolved(
                        UnresolvedRef::new(&tid, parent, RelationshipKind::InheritsFrom)
                            .with_line(sl),
                    );
                }
            }
        }
        component_id = Some(tid);
    }

    let fn_id_by_name: Vec<(String, String)> = out
        .parsed
        .nodes
        .iter()
        .filter(|n| n.kind == NodeKind::Function)
        .map(|n| (n.name.clone(), n.id.clone()))
        .collect();

    if let Some(ref cid) = component_id {
        for (_, fid) in &fn_id_by_name {
            if seen_edges.insert((cid.clone(), fid.clone(), RelationshipKind::HasMethod)) {
                out.parsed.add_edge(ExtractedEdge::new(
                    cid,
                    fid,
                    RelationshipKind::HasMethod,
                ));
            }
        }
    }

    // 1b. ColdFusion `.cfm` templates act as page-routed HTTP GET endpoints
    //     (skip partials starting with `_` and test files).
    let lower_path = ctx.file_path.to_ascii_lowercase();
    let file_name_low = ctx.file_name().to_ascii_lowercase();
    if !out.is_test
        && (file_name_low.ends_with(".cfm") || file_name_low.ends_with(".cfml"))
        && !file_name_low.starts_with('_')
        && !lower_path.contains("/includes/")
        && !lower_path.contains("/layouts/")
        && !lower_path.contains("/views/")
    {
        let route = normalize_http_route("", ctx.file_path);
        let ep_id = ids::endpoint_id(project_name, "GET", &route);
        if seen_nodes.insert(ep_id.clone()) {
            out.parsed.add_node(
                ExtractedNode::new(&ep_id, NodeKind::Endpoint, format!("GET {route}"))
                    .with_path(ctx.file_path)
                    .with_file_path(ctx.file_path)
                    .with_language("coldfusion")
                    .with_line_range(1, 1)
                    .with_prop("http_method", json!("GET"))
                    .with_prop("protocol", json!("REST"))
                    .with_prop("route", json!(route))
                    .with_prop("framework", json!("coldfusion")),
            );
        }
        if seen_edges.insert((file_id.clone(), ep_id.clone(), RelationshipKind::Exposes)) {
            out.parsed.add_edge(ExtractedEdge::new(
                &file_id,
                &ep_id,
                RelationshipKind::Exposes,
            ));
        }
    }

    // 2. Walk UAST for remote `Endpoint`, `<cfquery>`, `queryExecute`, `<cfhttp>`,
    //    `createObject`, and `<cfinvoke>`.
    let mut query_counter = 0usize;
    walk_coldfusion_uast(
        arena,
        root,
        src,
        ctx.file_path,
        &file_id,
        comp_name,
        project_name,
        &fn_id_by_name,
        None,
        &mut query_counter,
        &mut seen_nodes,
        &mut seen_edges,
        &mut seen_tables,
        out,
    );
}

#[allow(clippy::too_many_arguments)]
fn walk_coldfusion_uast<'a>(
    arena: &UastArena,
    node_id: NodeId,
    src: &'a str,
    file_path: &str,
    file_id: &str,
    comp_name: &str,
    project_name: &str,
    fn_id_by_name: &[(String, String)],
    enclosing_fn_id: Option<&str>,
    query_counter: &mut usize,
    seen_nodes: &mut FxHashSet<String>,
    seen_edges: &mut FxHashSet<(String, String, RelationshipKind)>,
    seen_tables: &mut FxHashSet<String>,
    out: &mut UastExtractOutput<'a>,
) {
    let Some(node) = arena.get(node_id) else {
        return;
    };
    let mut next_fn_id = enclosing_fn_id;
    let (line, _) = node.span.start_pos_1based();

    match &node.payload {
        NodePayload::FunctionDeclaration {
            name, annotations, ..
        } => {
            let fname = arena.slice_trimmed(*name, src);
            if let Some((_, fid)) = fn_id_by_name.iter().find(|(n, _)| n == fname) {
                next_fn_id = Some(fid.as_str());

                let is_remote = arena.children_of(*annotations).iter().any(|&aid| {
                    arena.get(aid).is_some_and(|an| {
                        if let NodePayload::Annotation { name: aname, .. } = &an.payload {
                            arena
                                .slice_trimmed(*aname, src)
                                .eq_ignore_ascii_case("remote")
                        } else {
                            false
                        }
                    })
                });
                if is_remote && !fname.is_empty() {
                    let route = normalize_http_route(comp_name, fname);
                    let ep_id = ids::endpoint_id(project_name, "POST", &route);
                    if seen_nodes.insert(ep_id.clone()) {
                        out.parsed.add_node(
                            ExtractedNode::new(&ep_id, NodeKind::Endpoint, format!("POST {route}"))
                                .with_path(file_path)
                                .with_file_path(file_path)
                                .with_prop("http_method", json!("POST"))
                                .with_prop("route", json!(route))
                                .with_prop("framework", json!("coldfusion"))
                                .with_prop("line", json!(line)),
                        );
                    }
                    if seen_edges.insert((fid.clone(), ep_id.clone(), RelationshipKind::Exposes)) {
                        out.parsed.add_edge(ExtractedEdge::new(
                            fid,
                            &ep_id,
                            RelationshipKind::Exposes,
                        ));
                    }
                }
            }
        }
        NodePayload::UiElement {
            tag_name,
            attributes,
            children,
        } => {
            let tag = arena.slice_trimmed(*tag_name, src);
            let owner = next_fn_id.unwrap_or(file_id);
            match tag {
                "cfquery" => {
                    let qname = find_kv_str(arena, *attributes, src, "name")
                        .map(str::to_owned)
                        .unwrap_or_else(|| {
                            let idx = *query_counter;
                            *query_counter += 1;
                            format!("cfquery_{idx}")
                        });
                    let ds_name = find_kv_str(arena, *attributes, src, "datasource");
                    let sql_body = arena
                        .children_of(*children)
                        .first()
                        .and_then(|&cid| arena.get(cid))
                        .and_then(|cn| match &cn.payload {
                            NodePayload::SqlStatement { raw_sql, .. } => {
                                Some(arena.slice_trimmed(*raw_sql, src))
                            }
                            _ => None,
                        })
                        .unwrap_or("");
                    emit_cf_query(
                        out,
                        file_path,
                        owner,
                        &qname,
                        ds_name,
                        sql_body,
                        line,
                        seen_nodes,
                        seen_edges,
                        seen_tables,
                    );
                    return;
                }
                "cfhttp" => {
                    if let Some(url) = find_kv_str(arena, *attributes, src, "url") {
                        let method = find_kv_str(arena, *attributes, src, "method").unwrap_or("GET");
                        let svc = extract_host_from_url(url, "cfhttp");
                        emit_external_service_call(
                            &mut out.parsed,
                            file_path,
                            owner,
                            &svc,
                            method,
                            url,
                            line,
                        );
                    }
                    return;
                }
                "cfinvoke" => {
                    if let Some(comp) = find_kv_str(arena, *attributes, src, "component") {
                        out.parsed.add_unresolved(
                            UnresolvedRef::new(owner, comp, RelationshipKind::DependsOn)
                                .with_line(line),
                        );
                    }
                    if let Some(meth) = find_kv_str(arena, *attributes, src, "method") {
                        out.parsed.add_unresolved(
                            UnresolvedRef::new(owner, meth, RelationshipKind::Calls).with_line(line),
                        );
                    }
                    return;
                }
                "cfstoredproc" => {
                    let ds_name = find_kv_str(arena, *attributes, src, "datasource");
                    if let Some(ds) = ds_name.filter(|s| !s.is_empty()) {
                        let db_id = ids::database_id("cfml", ds);
                        if seen_nodes.insert(db_id.clone()) {
                            out.parsed.add_node(
                                ExtractedNode::new(&db_id, NodeKind::Database, ds)
                                    .with_path(file_path)
                                    .with_file_path(file_path)
                                    .with_prop("engine", json!("cfml")),
                            );
                        }
                        if seen_edges.insert((owner.to_owned(), db_id.clone(), RelationshipKind::UsesDb)) {
                            out.parsed.add_edge(ExtractedEdge::new(
                                owner,
                                &db_id,
                                RelationshipKind::UsesDb,
                            ));
                        }
                    }
                    if let Some(proc_name) = find_kv_str(arena, *attributes, src, "procedure") {
                        let pid = ids::procedure_id(proc_name);
                        if seen_nodes.insert(pid.clone()) {
                            out.parsed.add_node(
                                ExtractedNode::new(&pid, NodeKind::Procedure, proc_name)
                                    .with_path(file_path)
                                    .with_file_path(file_path)
                                    .with_language("coldfusion")
                                    .with_line_range(line, line),
                            );
                        }
                        if seen_edges.insert((owner.to_owned(), pid.clone(), RelationshipKind::Calls)) {
                            out.parsed.add_edge(ExtractedEdge::new(
                                owner,
                                &pid,
                                RelationshipKind::Calls,
                            ));
                        }
                    }
                    return;
                }
                _ => {}
            }
        }
        NodePayload::CallExpression {
            method, arguments, ..
        } => {
            let meth = arena.slice_trimmed(*method, src);
            let owner = next_fn_id.unwrap_or(file_id);
            if meth.eq_ignore_ascii_case("queryExecute") {
                if let Some(body) = nth_string_arg(arena, *arguments, src, 0)
                    && looks_like_sql(body)
                {
                    let ds_name = named_string_arg(arena, *arguments, src, "datasource");
                    let idx = *query_counter;
                    *query_counter += 1;
                    let qname = format!("queryExecute_{line}_{idx}");
                    emit_cf_query(
                        out,
                        file_path,
                        owner,
                        &qname,
                        ds_name,
                        body,
                        line,
                        seen_nodes,
                        seen_edges,
                        seen_tables,
                    );
                }
            } else if meth.eq_ignore_ascii_case("createObject")
                && let Some(obj_type) = nth_string_arg(arena, *arguments, src, 0)
                && let Some(target) = nth_string_arg(arena, *arguments, src, 1)
            {
                if obj_type.eq_ignore_ascii_case("webservice") {
                    let svc = extract_host_from_url(target, "cf-webservice");
                    emit_external_service_call(
                        &mut out.parsed,
                        file_path,
                        owner,
                        &svc,
                        "SOAP",
                        target,
                        line,
                    );
                } else {
                    out.parsed.add_unresolved(
                        UnresolvedRef::new(owner, target, RelationshipKind::Instantiates)
                            .with_line(line),
                    );
                }
            }
        }
        _ => {}
    }

    let mut kids = Vec::new();
    arena.visit_direct_children(node_id, |c| kids.push(c));
    for c in kids {
        walk_coldfusion_uast(
            arena,
            c,
            src,
            file_path,
            file_id,
            comp_name,
            project_name,
            fn_id_by_name,
            next_fn_id,
            query_counter,
            seen_nodes,
            seen_edges,
            seen_tables,
            out,
        );
    }
}

#[allow(clippy::too_many_arguments)]
fn emit_cf_query(
    out: &mut UastExtractOutput<'_>,
    file_path: &str,
    owner: &str,
    qname: &str,
    ds_name: Option<&str>,
    body: &str,
    line: u32,
    seen_nodes: &mut FxHashSet<String>,
    seen_edges: &mut FxHashSet<(String, String, RelationshipKind)>,
    seen_tables: &mut FxHashSet<String>,
) {
    let qid = ids::query_id(file_path, qname);
    let mut qnode = ExtractedNode::new(&qid, NodeKind::Query, qname)
        .with_path(file_path)
        .with_file_path(file_path)
        .with_language("coldfusion")
        .with_line_range(line, line);
    if let Some(ds) = ds_name.filter(|s| !s.is_empty()) {
        qnode = qnode.with_prop("datasource", json!(ds));
        let db_id = ids::database_id("cfml", ds);
        if seen_nodes.insert(db_id.clone()) {
            out.parsed.add_node(
                ExtractedNode::new(&db_id, NodeKind::Database, ds)
                    .with_path(file_path)
                    .with_file_path(file_path)
                    .with_prop("engine", json!("cfml")),
            );
        }
        if seen_edges.insert((owner.to_owned(), db_id.clone(), RelationshipKind::UsesDb)) {
            out.parsed
                .add_edge(ExtractedEdge::new(owner, &db_id, RelationshipKind::UsesDb));
        }
    }
    if seen_nodes.insert(qid.clone()) {
        out.parsed.add_node(qnode);
    }
    if seen_edges.insert((owner.to_owned(), qid.clone(), RelationshipKind::QueriesDb)) {
        out.parsed
            .add_edge(ExtractedEdge::new(owner, &qid, RelationshipKind::QueriesDb));
    }

    let cleaned_sql = strip_cfml_tags_for_sql(body);
    for op in extract_sql_table_ops(&cleaned_sql) {
        let tid = ids::table_id(&op.table_name);
        if seen_tables.insert(tid.clone()) && seen_nodes.insert(tid.clone()) {
            out.parsed.add_node(
                ExtractedNode::new(&tid, NodeKind::Table, &op.table_name).with_language("sql"),
            );
        }
        let rel = if op.is_write {
            RelationshipKind::WritesTo
        } else {
            RelationshipKind::ReadsFrom
        };
        if seen_edges.insert((qid.clone(), tid.clone(), RelationshipKind::AccessesTable)) {
            out.parsed.add_edge(ExtractedEdge::new(
                &qid,
                &tid,
                RelationshipKind::AccessesTable,
            ));
        }
        if seen_edges.insert((qid.clone(), tid.clone(), rel)) {
            out.parsed.add_edge(ExtractedEdge::new(&qid, &tid, rel));
        }
        if seen_edges.insert((owner.to_owned(), tid.clone(), rel)) {
            out.parsed.add_edge(ExtractedEdge::new(owner, &tid, rel));
        }
    }
}

fn find_kv_str<'a>(
    arena: &'a UastArena,
    attrs: NodeRange,
    src: &'a str,
    wanted_key: &str,
) -> Option<&'a str> {
    for &aid in arena.children_of(attrs) {
        let Some(an) = arena.get(aid) else { continue };
        if let NodePayload::KeyValueExpression {
            key,
            value: Some(vid),
        } = &an.payload
            && arena.slice_trimmed(*key, src) == wanted_key
            && let Some(vn) = arena.get(*vid)
            && let NodePayload::LiteralExpression { value, .. } = &vn.payload
        {
            let v = arena.slice_trimmed(*value, src);
            if !v.is_empty() {
                return Some(v);
            }
        }
    }
    None
}

fn nth_string_arg<'a>(
    arena: &'a UastArena,
    args: NodeRange,
    src: &'a str,
    idx: usize,
) -> Option<&'a str> {
    let &aid = arena.children_of(args).get(idx)?;
    let an = arena.get(aid)?;
    let inner = match &an.payload {
        NodePayload::Argument {
            expression: Some(e),
            ..
        } => *e,
        _ => aid,
    };
    let en = arena.get(inner)?;
    if let NodePayload::LiteralExpression {
        kind: LiteralSyntaxKind::String | LiteralSyntaxKind::RawString,
        value,
    } = &en.payload
    {
        let v = arena.slice_trimmed(*value, src).trim_matches(['"', '\'']);
        if !v.is_empty() {
            return Some(v);
        }
    }
    None
}

fn named_string_arg<'a>(
    arena: &'a UastArena,
    args: NodeRange,
    src: &'a str,
    wanted_name: &str,
) -> Option<&'a str> {
    for &aid in arena.children_of(args) {
        let Some(an) = arena.get(aid) else { continue };
        if let NodePayload::Argument {
            name,
            expression: Some(expr_id),
        } = &an.payload
            && arena.slice_trimmed(*name, src) == wanted_name
            && let Some(en) = arena.get(*expr_id)
            && let NodePayload::LiteralExpression {
                kind: LiteralSyntaxKind::String | LiteralSyntaxKind::RawString,
                value,
            } = &en.payload
        {
            let v = arena.slice_trimmed(*value, src).trim_matches(['"', '\'']);
            if !v.is_empty() {
                return Some(v);
            }
        }
    }
    None
}

fn strip_cfml_tags_for_sql(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut in_tag = false;
    for ch in raw.chars() {
        match ch {
            '<' => in_tag = true,
            '>' if in_tag => {
                in_tag = false;
                out.push(' ');
            }
            _ if !in_tag => out.push(ch),
            _ => {}
        }
    }
    out
}

fn extract_host_from_url(url: &str, fallback: &str) -> String {
    if let Some(after) = url
        .strip_prefix("https://")
        .or_else(|| url.strip_prefix("http://"))
    {
        let host = after.split('/').next().unwrap_or(after);
        if !host.is_empty() && host.len() <= 80 {
            return host.to_owned();
        }
    }
    fallback.to_owned()
}
