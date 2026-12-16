//! SAP ABAP platform semantics bundle (`ce-semantics/src/abap.rs` — zero `tree-sitter`).

use ce_ontology::{NodeKind, RelationshipKind};
use ce_parser_sdk::ParserId;
use ce_uast::{LiteralSyntaxKind, NodeId, NodePayload, UastArena};
use rustc_hash::FxHashSet;
use serde_json::json;

use crate::{
    ExtractedEdge, ExtractedNode, LanguageSemanticProfile, LanguageSemantics, PlatformSemantics,
    SemanticFileContext, SemanticsRegistry, UastExtractOutput, emit_external_service_call, ids,
};

static ABAP_SEMANTIC_PROFILE: LanguageSemanticProfile = LanguageSemanticProfile {
    is_code_language: true,
    test_annotations: &["FOR TESTING"],
    ..LanguageSemanticProfile::EMPTY
};

/// Registers SAP ABAP language semantics (`abap`) into [`SemanticsRegistry`].
#[derive(Debug, Default, Clone, Copy)]
pub struct AbapSemantics;

impl PlatformSemantics for AbapSemantics {
    fn name(&self) -> &'static str {
        "abap"
    }

    fn register(&self, registry: &mut SemanticsRegistry) {
        registry.register(AbapLanguageSemantics);
    }
}

#[derive(Debug, Default, Clone, Copy)]
pub struct AbapLanguageSemantics;

impl LanguageSemantics for AbapLanguageSemantics {
    fn parser_id(&self) -> ParserId {
        ParserId("abap")
    }

    fn semantic_profile(&self) -> &'static LanguageSemanticProfile {
        &ABAP_SEMANTIC_PROFILE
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
        apply_abap_uast_semantics(arena, root, ctx, out);
    }
}

fn apply_abap_uast_semantics<'a>(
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

    let fn_id_by_name: Vec<(String, String)> = out
        .parsed
        .nodes
        .iter()
        .filter(|n| n.kind == NodeKind::Function)
        .map(|n| (n.name.clone(), n.id.clone()))
        .collect();

    let type_id_by_name: Vec<(String, String)> = out
        .parsed
        .nodes
        .iter()
        .filter(|n| n.kind == NodeKind::Type)
        .map(|n| (n.name.clone(), n.id.clone()))
        .collect();

    walk_abap_uast(
        arena,
        root,
        src,
        ctx.file_path,
        &file_id,
        project_name,
        &type_id_by_name,
        &fn_id_by_name,
        None,
        None,
        &mut seen_nodes,
        &mut seen_edges,
        out,
    );
}

#[allow(clippy::too_many_arguments)]
fn walk_abap_uast<'a>(
    arena: &UastArena,
    node_id: NodeId,
    src: &'a str,
    file_path: &str,
    file_id: &str,
    project_name: &str,
    type_id_by_name: &[(String, String)],
    fn_id_by_name: &[(String, String)],
    enclosing_type_id: Option<&str>,
    enclosing_fn_id: Option<&str>,
    seen_nodes: &mut FxHashSet<String>,
    seen_edges: &mut FxHashSet<(String, String, RelationshipKind)>,
    out: &mut UastExtractOutput<'a>,
) {
    let Some(node) = arena.get(node_id) else {
        return;
    };
    let mut next_type_id = enclosing_type_id;
    let mut next_fn_id = enclosing_fn_id;
    let (line, _) = node.span.start_pos_1based();

    match &node.payload {
        NodePayload::TypeDeclaration { name, .. } => {
            let tname = arena.slice_trimmed(*name, src);
            if let Some((_, tid)) = type_id_by_name.iter().find(|(n, _)| n == tname) {
                next_type_id = Some(tid.as_str());
            }
        }
        NodePayload::FunctionDeclaration { name, .. } => {
            let fname = arena.slice_trimmed(*name, src);
            if let Some((_, fid)) = fn_id_by_name.iter().find(|(n, _)| n == fname) {
                next_fn_id = Some(fid.as_str());
            }
        }
        NodePayload::Annotation { name, arguments } => {
            let kw = arena.slice_trimmed(*name, src);
            if (kw.eq_ignore_ascii_case("REPORT") || kw.eq_ignore_ascii_case("PROGRAM"))
                && let Some(&arg_id) = arena.children_of(*arguments).first()
                && let Some(arg_node) = arena.get(arg_id)
            {
                let prog_name = match &arg_node.payload {
                    NodePayload::IdentifierExpression { name: id_name, .. } => {
                        arena.slice_trimmed(*id_name, src)
                    }
                    _ => arg_node.span.slice().as_trimmed(src),
                };
                if !prog_name.is_empty() {
                    let ep_id = ids::entrypoint_id(project_name, "abap", prog_name);
                    if seen_nodes.insert(ep_id.clone()) {
                        out.parsed.add_node(
                            ExtractedNode::new(&ep_id, NodeKind::EntryPoint, prog_name)
                                .with_path(file_path)
                                .with_file_path(file_path)
                                .with_language("abap")
                                .with_line_range(line, line),
                        );
                    }
                    if seen_edges.insert((
                        file_id.to_owned(),
                        ep_id.clone(),
                        RelationshipKind::Contains,
                    )) {
                        out.parsed.add_edge(ExtractedEdge::new(
                            file_id,
                            &ep_id,
                            RelationshipKind::Contains,
                        ));
                    }
                }
            }
        }
        NodePayload::SqlStatement { raw_sql, .. } => {
            let raw = arena.slice_trimmed(*raw_sql, src);
            if let Some(tbl) = extract_abap_opensql_table_from_raw(raw) {
                let tbl_id = ids::table_id(tbl);
                if seen_nodes.insert(tbl_id.clone()) {
                    out.parsed.add_node(
                        ExtractedNode::new(&tbl_id, NodeKind::Table, tbl)
                            .with_path(file_path)
                            .with_file_path(file_path)
                            .with_language("abap")
                            .with_line_range(line, line)
                            .with_prop("orm", json!("opensql")),
                    );
                }
                let caller = next_fn_id.or(next_type_id).unwrap_or(file_id);
                if seen_edges.insert((
                    caller.to_owned(),
                    tbl_id.clone(),
                    RelationshipKind::QueriesDb,
                )) {
                    out.parsed.add_edge(ExtractedEdge::new(
                        caller,
                        &tbl_id,
                        RelationshipKind::QueriesDb,
                    ));
                }
            }
        }
        NodePayload::LiteralExpression {
            kind: LiteralSyntaxKind::String | LiteralSyntaxKind::RawString,
            value,
        } => {
            let lit = arena.slice_trimmed(*value, src).trim_matches('\'');
            if (lit.starts_with("http://") || lit.starts_with("https://"))
                && let Some(parsed) = crate::uri::parse_uri(lit)
                && parsed.is_remote_rpc_endpoint()
            {
                let host = match parsed.port {
                    Some(p) => format!("{}:{p}", parsed.host),
                    None => parsed.host.to_owned(),
                };
                let caller = next_fn_id.unwrap_or(file_id);
                emit_external_service_call(
                    &mut out.parsed,
                    file_path,
                    caller,
                    &host,
                    "HTTP",
                    lit,
                    line,
                );
            }
        }
        _ => {}
    }

    let mut kids = Vec::new();
    arena.visit_direct_children(node_id, |c| kids.push(c));
    for c in kids {
        walk_abap_uast(
            arena,
            c,
            src,
            file_path,
            file_id,
            project_name,
            type_id_by_name,
            fn_id_by_name,
            next_type_id,
            next_fn_id,
            seen_nodes,
            seen_edges,
            out,
        );
    }
}

fn extract_abap_opensql_table_from_raw(raw: &str) -> Option<&str> {
    let tokens: Vec<&str> = raw
        .split(|c: char| c.is_whitespace() || matches!(c, '.' | ',' | ':' | '(' | ')'))
        .filter(|t| !t.is_empty())
        .collect();
    let kw0 = tokens.first()?.to_ascii_uppercase();
    let candidate = match kw0.as_str() {
        "SELECT" => tokens
            .windows(2)
            .find(|w| w[0].eq_ignore_ascii_case("FROM"))
            .map(|w| w[1]),
        "INSERT" => {
            if tokens.get(1).is_some_and(|t| t.eq_ignore_ascii_case("INTO")) {
                tokens.get(2).copied()
            } else {
                tokens.get(1).copied()
            }
        }
        "DELETE" => {
            if tokens.get(1).is_some_and(|t| t.eq_ignore_ascii_case("FROM")) {
                tokens.get(2).copied()
            } else {
                None
            }
        }
        "UPDATE" | "MODIFY" => tokens.get(1).copied(),
        _ => None,
    }?;
    let clean = candidate.trim_matches(|c| c == '(' || c == ')');
    if clean.is_empty()
        || clean.starts_with('@')
        || clean.starts_with('<')
        || matches!(
            clean.to_ascii_uppercase().as_str(),
            "TABLE" | "INTERNAL" | "SCREEN" | "CURRENT" | "LINE" | "REPORT" | "MEMORY" | "INITIAL"
        )
    {
        return None;
    }
    Some(clean)
}
