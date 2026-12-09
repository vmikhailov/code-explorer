//! Perl platform semantics bundle (`ce-semantics/src/perl.rs` — zero `tree-sitter`).

use ce_ontology::{NodeKind, RelationshipKind};
use ce_parser_sdk::ParserId;
use ce_uast::{NodeId, UastArena};
use rustc_hash::FxHashSet;

use crate::{
    ExtractedEdge, ExtractedNode, LanguageSemanticProfile, LanguageSemantics, PlatformSemantics,
    SemanticFileContext, SemanticsRegistry, UastExtractOutput, emit_external_service_call,
    extract_sql_table_ops, ids, looks_like_sql, normalize_http_route,
};

pub static PERL_SEMANTIC_PROFILE: LanguageSemanticProfile = LanguageSemanticProfile {
    is_code_language: true,
    relative_import_suffixes: &[".pm", ".pl"],
    ..LanguageSemanticProfile::EMPTY
};

const DBI_SQL_METHODS: &[&str] = &[
    "prepare",
    "prepare_cached",
    "do",
    "selectall_arrayref",
    "selectall_hashref",
    "selectrow_array",
    "selectrow_arrayref",
    "selectrow_hashref",
    "selectcol_arrayref",
];

const HTTP_CLIENT_METHODS: &[&str] = &["get", "post", "put", "delete", "patch", "head", "request"];

const HTTP_CLIENT_RECEIVERS: &[&str] = &[
    "$ua",
    "$http",
    "$tiny",
    "$mech",
    "$client",
    "$lwp",
    "HTTP::Tiny",
    "LWP::UserAgent",
];

const ROUTE_METHODS: &[&str] = &[
    "get", "post", "put", "del", "delete", "patch", "options", "any", "under",
];

/// Registers Perl language semantics (`perl`) into [`SemanticsRegistry`].
#[derive(Debug, Default, Clone, Copy)]
pub struct PerlSemantics;

impl PlatformSemantics for PerlSemantics {
    fn name(&self) -> &'static str {
        "perl"
    }

    fn register(&self, registry: &mut SemanticsRegistry) {
        registry.register(PerlLangSemantics);
    }
}

#[derive(Debug, Default, Clone, Copy)]
pub struct PerlLangSemantics;

impl LanguageSemantics for PerlLangSemantics {
    fn parser_id(&self) -> ParserId {
        ParserId("perl")
    }

    fn semantic_profile(&self) -> &'static LanguageSemanticProfile {
        &PERL_SEMANTIC_PROFILE
    }

    fn apply_uast_semantics<'a>(
        &self,
        _arena: &UastArena,
        _root: NodeId,
        ctx: &SemanticFileContext<'a>,
        out: &mut UastExtractOutput<'a>,
    ) {
        apply_perl_uast_semantics(ctx, out);
    }
}

fn apply_perl_uast_semantics<'a>(
    ctx: &SemanticFileContext<'a>,
    out: &mut UastExtractOutput<'a>,
) {
    let file_id = ctx.file_id();
    let project_name = ctx.project_name.unwrap_or(ctx.file_path);

    let mut seen_nodes: FxHashSet<String> = out.parsed.nodes.iter().map(|n| n.id.clone()).collect();
    let mut seen_edges: FxHashSet<(String, String, RelationshipKind)> = out
        .parsed
        .edges
        .iter()
        .map(|e| (e.from_id.clone(), e.to_id.clone(), e.kind))
        .collect();
    let mut dbi_emitted = false;
    let mut query_idx = 0usize;

    // 1. Catalyst attribute routes: `sub list_orders :Path('/api/orders')` / `:Local` / `:Global`.
    let decorators: Vec<_> = out.semantics.decorators.clone();
    for dec in &decorators {
        if dec.name.eq_ignore_ascii_case("Path") {
            if let Some(route) = dec.args.first().and_then(|a| a.string_value.as_deref())
                && !route.is_empty()
            {
                emit_perl_endpoint(
                    out,
                    ctx.file_path,
                    project_name,
                    "REQUEST",
                    route,
                    "catalyst",
                    &dec.target_id,
                    dec.line,
                    &mut seen_nodes,
                    &mut seen_edges,
                );
            }
        } else if (dec.name.eq_ignore_ascii_case("Local")
            || dec.name.eq_ignore_ascii_case("Global"))
            && !dec.target_name.is_empty()
        {
            let route = format!("/{}", dec.target_name);
            emit_perl_endpoint(
                out,
                ctx.file_path,
                project_name,
                "REQUEST",
                &route,
                "catalyst",
                &dec.target_id,
                dec.line,
                &mut seen_nodes,
                &mut seen_edges,
            );
        }
    }

    // 2. DBI SQL queries, LWP / HTTP::Tiny outbound HTTP calls, and Mojolicious / Dancer routes.
    let calls: Vec<_> = out.semantics.calls.clone();
    for call in &calls {
        let lower_m = call.method.to_ascii_lowercase();
        let first_str = call.args.first().and_then(|a| a.string_value.as_deref());

        if !call.receiver.is_empty()
            && DBI_SQL_METHODS.contains(&lower_m.as_str())
            && let Some(sql_text) = first_str
            && looks_like_sql(sql_text)
        {
            emit_dbi_sql(
                out,
                ctx.file_path,
                &file_id,
                sql_text,
                &call.enclosing_id,
                call.line,
                &mut dbi_emitted,
                &mut query_idx,
                &mut seen_nodes,
                &mut seen_edges,
            );
        }

        if !call.receiver.is_empty()
            && HTTP_CLIENT_METHODS.contains(&lower_m.as_str())
            && HTTP_CLIENT_RECEIVERS
                .iter()
                .any(|r| call.receiver.eq_ignore_ascii_case(r) || call.receiver.contains(r))
        {
            if let Some(url) = first_str
                && (url.starts_with("http://") || url.starts_with("https://"))
            {
                emit_external_service_call(
                    &mut out.parsed,
                    ctx.file_path,
                    &call.enclosing_id,
                    url,
                    &lower_m.to_ascii_uppercase(),
                    url,
                    call.line,
                );
            }
        } else if ROUTE_METHODS.contains(&lower_m.as_str())
            && let Some(route) = first_str
            && route.starts_with('/')
        {
            let verb = normalize_perl_verb(&lower_m);
            let fw = if call.receiver.is_empty() {
                "dancer"
            } else {
                "mojolicious"
            };
            emit_perl_endpoint(
                out,
                ctx.file_path,
                project_name,
                verb,
                route,
                fw,
                &call.enclosing_id,
                call.line,
                &mut seen_nodes,
                &mut seen_edges,
            );
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn emit_perl_endpoint(
    out: &mut UastExtractOutput<'_>,
    file_path: &str,
    project_name: &str,
    verb: &str,
    raw_route: &str,
    framework: &str,
    owner: &str,
    line: u32,
    seen_nodes: &mut FxHashSet<String>,
    seen_edges: &mut FxHashSet<(String, String, RelationshipKind)>,
) {
    let route = normalize_http_route("", raw_route);
    let ep_id = ids::endpoint_id(project_name, verb, &route);
    let ep_name = format!("{verb} {route}");
    if seen_nodes.insert(ep_id.clone()) {
        out.parsed.add_node(
            ExtractedNode::new(&ep_id, NodeKind::Endpoint, ep_name.as_str())
                .with_path(file_path)
                .with_file_path(file_path)
                .with_language("perl")
                .with_line_range(line, line)
                .with_prop("http_method", verb)
                .with_prop("route", route.as_str())
                .with_prop("framework", framework),
        );
    }
    if seen_edges.insert((
        owner.to_owned(),
        ep_id.clone(),
        RelationshipKind::ExposesEndpoint,
    )) {
        out.parsed.add_edge(ExtractedEdge::new(
            owner,
            &ep_id,
            RelationshipKind::ExposesEndpoint,
        ));
    }
}

#[allow(clippy::too_many_arguments)]
fn emit_dbi_sql(
    out: &mut UastExtractOutput<'_>,
    file_path: &str,
    file_id: &str,
    sql_text: &str,
    owner: &str,
    line: u32,
    dbi_emitted: &mut bool,
    query_idx: &mut usize,
    seen_nodes: &mut FxHashSet<String>,
    seen_edges: &mut FxHashSet<(String, String, RelationshipKind)>,
) {
    let db_id = ids::database_id("dbi", "DBI");
    if !*dbi_emitted {
        *dbi_emitted = true;
        if seen_nodes.insert(db_id.clone()) {
            out.parsed.add_node(
                ExtractedNode::new(&db_id, NodeKind::Database, "DBI")
                    .with_path(file_path)
                    .with_file_path(file_path)
                    .with_language("perl")
                    .with_prop("engine", "DBI"),
            );
        }
        if seen_edges.insert((file_id.to_owned(), db_id.clone(), RelationshipKind::UsesDb)) {
            out.parsed
                .add_edge(ExtractedEdge::new(file_id, &db_id, RelationshipKind::UsesDb));
        }
    }

    *query_idx += 1;
    let q_id = ids::symbol_id(
        file_path,
        NodeKind::Query,
        &format!("dbi_query_{}", *query_idx),
    );
    if seen_nodes.insert(q_id.clone()) {
        out.parsed.add_node(
            ExtractedNode::new(&q_id, NodeKind::Query, format!("DBI Query #{}", *query_idx))
                .with_path(file_path)
                .with_file_path(file_path)
                .with_language("perl")
                .with_line_range(line, line)
                .with_prop("sql", sql_text),
        );
    }
    if seen_edges.insert((owner.to_owned(), q_id.clone(), RelationshipKind::QueriesDb)) {
        out.parsed
            .add_edge(ExtractedEdge::new(owner, &q_id, RelationshipKind::QueriesDb));
    }

    for op in extract_sql_table_ops(sql_text) {
        let table_id = ids::table_id(&op.table_name);
        if seen_nodes.insert(table_id.clone()) {
            out.parsed.add_node(
                ExtractedNode::new(&table_id, NodeKind::Table, op.table_name.as_str())
                    .with_path(file_path)
                    .with_file_path(file_path)
                    .with_language("sql"),
            );
        }
        if seen_edges.insert((q_id.clone(), table_id.clone(), op.rel_kind)) {
            out.parsed
                .add_edge(ExtractedEdge::new(&q_id, &table_id, op.rel_kind));
        }
        if seen_edges.insert((owner.to_owned(), table_id.clone(), op.rel_kind)) {
            out.parsed
                .add_edge(ExtractedEdge::new(owner, &table_id, op.rel_kind));
        }
    }
}

fn normalize_perl_verb(lower: &str) -> &'static str {
    match lower {
        "get" => "GET",
        "post" => "POST",
        "put" => "PUT",
        "del" | "delete" => "DELETE",
        "patch" => "PATCH",
        "options" => "OPTIONS",
        "any" | "under" => "ANY",
        _ => "REQUEST",
    }
}
