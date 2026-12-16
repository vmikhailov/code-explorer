//! BEAM (`elixir`, `erlang`) platform semantics bundle (`ce-semantics/src/beam.rs` — zero `tree-sitter`).

use ce_ontology::{NodeKind, RelationshipKind};
use ce_parser_sdk::ParserId;
use ce_uast::enricher::ScopeAnalysisProfile;
use ce_uast::{NodeId, NodePayload, NodeRange, UastArena};
use rustc_hash::FxHashSet;
use serde_json::json;

use crate::{
    ExtractedEdge, ExtractedNode, LanguageSemanticProfile, LanguageSemantics, ParameterNature,
    PlatformSemantics, SemanticFileContext, SemanticsRegistry, UastExtractOutput,
    emit_external_service_call, ids, normalize_http_route,
};

pub static ELIXIR_SEMANTIC_PROFILE: LanguageSemanticProfile = LanguageSemanticProfile {
    is_code_language: true,
    sink_methods: &[
        ("query", 1, ParameterNature::SqlQuery),
        ("query!", 1, ParameterNature::SqlQuery),
        ("get", 0, ParameterNature::UrlOrRoute),
        ("get!", 0, ParameterNature::UrlOrRoute),
        ("post", 0, ParameterNature::UrlOrRoute),
        ("post!", 0, ParameterNature::UrlOrRoute),
        ("put", 0, ParameterNature::UrlOrRoute),
        ("delete", 0, ParameterNature::UrlOrRoute),
        ("request", 0, ParameterNature::UrlOrRoute),
    ],
    object_prop_roles: &[
        ("url", ParameterNature::UrlOrRoute),
        ("sql", ParameterNature::SqlQuery),
    ],
    sql_option_callees: &["query", "query!"],
    http_option_callees: &["get", "post", "put", "delete", "request"],
    ..LanguageSemanticProfile::EMPTY
};

pub static ERLANG_SEMANTIC_PROFILE: LanguageSemanticProfile = LanguageSemanticProfile {
    is_code_language: true,
    sink_methods: &[
        ("request", 0, ParameterNature::UrlOrRoute),
        ("equery", 1, ParameterNature::SqlQuery),
        ("squery", 1, ParameterNature::SqlQuery),
    ],
    http_option_callees: &["request"],
    sql_option_callees: &["equery", "squery"],
    ..LanguageSemanticProfile::EMPTY
};

const ELIXIR_SCOPE_PROFILE: ScopeAnalysisProfile<'static> = ScopeAnalysisProfile {
    linear_scan_methods: &["find", "member?", "any?", "all?", "filter"],
    functional_loop_methods: &["each", "map", "flat_map", "reduce"],
    ..ScopeAnalysisProfile::EMPTY
};

/// Registers all BEAM language semantics (`elixir`, `erlang`) into [`SemanticsRegistry`].
#[derive(Debug, Default, Clone, Copy)]
pub struct BeamSemantics;

impl PlatformSemantics for BeamSemantics {
    fn name(&self) -> &'static str {
        "beam"
    }

    fn register(&self, registry: &mut SemanticsRegistry) {
        registry.register(ElixirSemantics);
        registry.register(ErlangSemantics);
    }
}

#[derive(Debug, Default, Clone, Copy)]
pub struct ElixirSemantics;

impl LanguageSemantics for ElixirSemantics {
    fn parser_id(&self) -> ParserId {
        ParserId("elixir")
    }

    fn scope_profile(&self) -> ScopeAnalysisProfile<'static> {
        ELIXIR_SCOPE_PROFILE
    }

    fn semantic_profile(&self) -> &'static LanguageSemanticProfile {
        &ELIXIR_SEMANTIC_PROFILE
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
        apply_elixir_uast_semantics(arena, root, ctx, out);
    }
}

#[derive(Debug, Default, Clone, Copy)]
pub struct ErlangSemantics;

impl LanguageSemantics for ErlangSemantics {
    fn parser_id(&self) -> ParserId {
        ParserId("erlang")
    }

    fn semantic_profile(&self) -> &'static LanguageSemanticProfile {
        &ERLANG_SEMANTIC_PROFILE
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
        apply_erlang_uast_semantics(arena, root, ctx, out);
    }
}

fn apply_elixir_uast_semantics<'a>(
    arena: &UastArena,
    root: NodeId,
    ctx: &SemanticFileContext<'a>,
    out: &mut UastExtractOutput<'a>,
) {
    if out.is_test {
        return;
    }

    let src = ctx.source;
    let file_id = ctx.file_id();
    let project_name = ctx.project_name.unwrap_or("default");
    let mut seen_nodes: FxHashSet<String> = out.parsed.nodes.iter().map(|n| n.id.clone()).collect();
    let mut seen_edges: FxHashSet<(String, String, RelationshipKind)> = out
        .parsed
        .edges
        .iter()
        .map(|e| (e.from_id.clone(), e.to_id.clone(), e.kind))
        .collect();

    walk_elixir_uast(
        arena,
        root,
        src,
        ctx.file_path,
        &file_id,
        project_name,
        "",
        &mut seen_nodes,
        &mut seen_edges,
        out,
    );
}

#[allow(clippy::too_many_arguments)]
fn walk_elixir_uast(
    arena: &UastArena,
    id: NodeId,
    src: &str,
    file_path: &str,
    owner_id: &str,
    project_name: &str,
    scope_prefix: &str,
    seen_nodes: &mut FxHashSet<String>,
    seen_edges: &mut FxHashSet<(String, String, RelationshipKind)>,
    out: &mut UastExtractOutput<'_>,
) {
    let Some(node) = arena.get(id) else {
        return;
    };
    let (sl, el) = node.span.line_range_1based();

    match &node.payload {
        NodePayload::TypeDeclaration { name, members, .. } => {
            let tname = arena.slice_trimmed(*name, src);
            let next_owner = if !tname.is_empty() {
                ids::type_id(file_path, tname)
            } else {
                owner_id.to_owned()
            };
            for &m in arena.children_of(*members) {
                walk_elixir_uast(
                    arena,
                    m,
                    src,
                    file_path,
                    &next_owner,
                    project_name,
                    scope_prefix,
                    seen_nodes,
                    seen_edges,
                    out,
                );
            }
            return;
        }
        NodePayload::CallExpression {
            receiver,
            method,
            arguments,
            ..
        } => {
            let recv = arena.slice_trimmed(*receiver, src);
            let meth = arena.slice_trimmed(*method, src);

            if recv.is_empty() && meth == "scope" {
                let prefix = find_first_string_arg(arena, *arguments, src)
                    .filter(|s| s.starts_with('/'))
                    .map(|p| normalize_http_route(scope_prefix, p))
                    .unwrap_or_else(|| scope_prefix.to_owned());
                for &arg in arena.children_of(*arguments) {
                    walk_elixir_uast(
                        arena,
                        arg,
                        src,
                        file_path,
                        owner_id,
                        project_name,
                        &prefix,
                        seen_nodes,
                        seen_edges,
                        out,
                    );
                }
                return;
            }

            if recv.is_empty() && meth == "schema" {
                if let Some(tbl) = find_first_string_arg(arena, *arguments, src)
                    && !tbl.is_empty()
                    && !tbl.contains(' ')
                {
                    let tbl_id = ids::table_id(tbl);
                    if seen_nodes.insert(tbl_id.clone()) {
                        out.parsed.add_node(
                            ExtractedNode::new(&tbl_id, NodeKind::Table, tbl)
                                .with_path(file_path)
                                .with_file_path(file_path)
                                .with_language("elixir")
                                .with_line_range(sl, el)
                                .with_prop("orm", json!("ecto")),
                        );
                    }
                    if seen_edges.insert((
                        owner_id.to_owned(),
                        tbl_id.clone(),
                        RelationshipKind::QueriesDb,
                    )) {
                        out.parsed.add_edge(ExtractedEdge::new(
                            owner_id,
                            &tbl_id,
                            RelationshipKind::QueriesDb,
                        ));
                    }
                }
            } else if recv.is_empty()
                && matches!(
                    meth,
                    "get" | "post" | "put" | "delete" | "patch" | "options" | "head" | "live"
                        | "forward"
                )
                && let Some(route) = find_first_string_arg(arena, *arguments, src)
                && route.starts_with('/')
            {
                let norm = normalize_http_route(scope_prefix, route);
                let verb = match meth {
                    "live" => "GET",
                    "forward" => "ANY",
                    v => v,
                }
                .to_ascii_uppercase();
                let ep_id = ids::endpoint_id(project_name, &verb, &norm);
                if seen_nodes.insert(ep_id.clone()) {
                    out.parsed.add_node(
                        ExtractedNode::new(&ep_id, NodeKind::Endpoint, format!("{verb} {norm}"))
                            .with_path(file_path)
                            .with_file_path(file_path)
                            .with_language("elixir")
                            .with_line_range(sl, sl)
                            .with_prop("http_method", json!(verb))
                            .with_prop("route", json!(norm)),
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
        }
        NodePayload::LiteralExpression { value, .. } => {
            let raw = arena.slice_trimmed(*value, src).trim_matches('"');
            maybe_emit_http_service(raw, file_path, owner_id, sl, out);
        }
        _ => {}
    }

    let mut kids = Vec::new();
    arena.visit_direct_children(id, |c| kids.push(c));
    for c in kids {
        walk_elixir_uast(
            arena,
            c,
            src,
            file_path,
            owner_id,
            project_name,
            scope_prefix,
            seen_nodes,
            seen_edges,
            out,
        );
    }
}

fn apply_erlang_uast_semantics<'a>(
    arena: &UastArena,
    root: NodeId,
    ctx: &SemanticFileContext<'a>,
    out: &mut UastExtractOutput<'a>,
) {
    if out.is_test {
        return;
    }
    let src = ctx.source;
    let file_id = ctx.file_id();

    arena.walk_preorder_pruning(root, |id| {
        let Some(node) = arena.get(id) else {
            return false;
        };
        if let NodePayload::LiteralExpression { value, .. } = &node.payload {
            let raw = arena.slice_trimmed(*value, src).trim_matches('"');
            let (line_no, _) = node.span.start_pos_1based();
            maybe_emit_http_service(raw, ctx.file_path, &file_id, line_no, out);
        }
        true
    });
}

fn maybe_emit_http_service(
    raw: &str,
    file_path: &str,
    owner_id: &str,
    line_no: u32,
    out: &mut UastExtractOutput<'_>,
) {
    if !(raw.starts_with("http://") || raw.starts_with("https://")) {
        return;
    }
    let Some(uri) = crate::uri::parse_uri(raw) else {
        return;
    };
    if !uri.is_remote_rpc_endpoint() {
        return;
    }
    let host = match uri.port {
        Some(p) => format!("{}:{p}", uri.host),
        None => uri.host.to_owned(),
    };
    emit_external_service_call(&mut out.parsed, file_path, owner_id, &host, "HTTP", raw, line_no);
}

fn find_first_string_arg<'a>(
    arena: &'a UastArena,
    range: NodeRange,
    src: &'a str,
) -> Option<&'a str> {
    let first = *arena.children_of(range).first()?;
    let arg_node = arena.get(first)?;
    let expr_id = match &arg_node.payload {
        NodePayload::Argument {
            expression: Some(e),
            ..
        } => *e,
        _ => first,
    };
    let expr_node = arena.get(expr_id)?;
    if let NodePayload::LiteralExpression { value, .. } = &expr_node.payload {
        let v = arena.slice_trimmed(*value, src).trim_matches('"');
        if !v.is_empty() {
            return Some(v);
        }
    }
    None
}
