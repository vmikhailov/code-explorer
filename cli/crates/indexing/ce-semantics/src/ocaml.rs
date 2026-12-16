//! OCaml platform semantics bundle (`ce-semantics/src/ocaml.rs` — zero `tree-sitter`).

use ce_ontology::{NodeKind, RelationshipKind};
use ce_parser_sdk::ParserId;
use ce_uast::enricher::ScopeAnalysisProfile;
use ce_uast::{LiteralSyntaxKind, NodeId, NodePayload, UastArena};

use crate::{
    ExtractedEdge, ExtractedNode, LanguageSemanticProfile, LanguageSemantics, PlatformSemantics,
    SemanticFileContext, SemanticsRegistry, UastExtractOutput, emit_external_service_call, ids,
    normalize_http_route,
};

const OCAML_SCOPE_PROFILE: ScopeAnalysisProfile<'static> = ScopeAnalysisProfile {
    linear_scan_methods: &["find", "find_opt", "exists", "mem", "filter"],
    functional_loop_methods: &["map", "iter", "fold_left", "fold_right"],
    ..ScopeAnalysisProfile::EMPTY
};

static OCAML_SEMANTIC_PROFILE: LanguageSemanticProfile = LanguageSemanticProfile {
    is_code_language: true,
    ..LanguageSemanticProfile::EMPTY
};

/// Registers OCaml language semantics (`ocaml`) into [`SemanticsRegistry`].
#[derive(Debug, Default, Clone, Copy)]
pub struct OcamlSemantics;

impl PlatformSemantics for OcamlSemantics {
    fn name(&self) -> &'static str {
        "ocaml"
    }

    fn register(&self, registry: &mut SemanticsRegistry) {
        registry.register(OcamlLanguageSemantics);
    }
}

#[derive(Debug, Default, Clone, Copy)]
pub struct OcamlLanguageSemantics;

impl LanguageSemantics for OcamlLanguageSemantics {
    fn parser_id(&self) -> ParserId {
        ParserId("ocaml")
    }

    fn scope_profile(&self) -> ScopeAnalysisProfile<'static> {
        OCAML_SCOPE_PROFILE
    }

    fn semantic_profile(&self) -> &'static LanguageSemanticProfile {
        &OCAML_SEMANTIC_PROFILE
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
        apply_ocaml_uast_semantics(arena, root, ctx, out);
    }
}

fn apply_ocaml_uast_semantics<'a>(
    arena: &UastArena,
    root: NodeId,
    ctx: &SemanticFileContext<'a>,
    out: &mut UastExtractOutput<'a>,
) {
    let src = ctx.source;
    let file_id = ctx.file_id();
    let project_name = ctx.project_name.unwrap_or("default");

    let fn_id_by_name: Vec<(String, String)> = out
        .parsed
        .nodes
        .iter()
        .filter(|n| n.kind == NodeKind::Function)
        .map(|n| (n.name.clone(), n.id.clone()))
        .collect();

    walk_ocaml_uast(
        arena,
        root,
        src,
        ctx.file_path,
        &file_id,
        project_name,
        &fn_id_by_name,
        None,
        out,
    );
}

#[allow(clippy::too_many_arguments)]
fn walk_ocaml_uast<'a>(
    arena: &UastArena,
    node_id: NodeId,
    src: &'a str,
    file_path: &str,
    file_id: &str,
    project_name: &str,
    fn_id_by_name: &[(String, String)],
    enclosing_fn_id: Option<&str>,
    out: &mut UastExtractOutput<'a>,
) {
    let Some(node) = arena.get(node_id) else {
        return;
    };
    let mut next_fn_id = enclosing_fn_id;
    let (line, _) = node.span.start_pos_1based();

    match &node.payload {
        NodePayload::FunctionDeclaration { name, .. } => {
            let fname = arena.slice_trimmed(*name, src);
            if let Some((_, fid)) = fn_id_by_name.iter().find(|(n, _)| n == fname) {
                next_fn_id = Some(fid.as_str());
            }
        }
        NodePayload::CallExpression {
            receiver,
            method,
            arguments,
            ..
        } => {
            let recv = arena.slice_trimmed(*receiver, src);
            let meth = arena.slice_trimmed(*method, src);
            if matches!(recv, "Dream" | "Opium" | "App") {
                let verb = match meth {
                    "get" => Some("GET"),
                    "post" => Some("POST"),
                    "put" => Some("PUT"),
                    "delete" => Some("DELETE"),
                    "patch" => Some("PATCH"),
                    _ => None,
                };
                if let Some(http_verb) = verb
                    && let Some(route) = first_string_arg(arena, *arguments, src)
                    && route.starts_with('/')
                {
                    let norm = normalize_http_route("", route);
                    let ep_id = ids::endpoint_id(project_name, http_verb, &norm);
                    out.parsed.add_node(
                        ExtractedNode::new(
                            &ep_id,
                            NodeKind::Endpoint,
                            format!("{http_verb} {norm}"),
                        )
                        .with_path(file_path)
                        .with_file_path(file_path)
                        .with_language("ocaml")
                        .with_line_range(line, line)
                        .with_prop("http_method", http_verb)
                        .with_prop("route", norm.as_str()),
                    );
                    out.parsed.add_edge(ExtractedEdge::new(
                        next_fn_id.unwrap_or(file_id),
                        &ep_id,
                        RelationshipKind::Exposes,
                    ));
                }
            }
        }
        NodePayload::LiteralExpression {
            kind: LiteralSyntaxKind::String | LiteralSyntaxKind::RawString,
            value,
        } => {
            let raw = arena.slice_trimmed(*value, src).trim_matches('"');
            if (raw.starts_with("http://") || raw.starts_with("https://"))
                && let Some(parsed) = crate::uri::parse_uri(raw)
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
                    raw,
                    line,
                );
            }
        }
        _ => {}
    }

    let mut kids = Vec::new();
    arena.visit_direct_children(node_id, |c| kids.push(c));
    for c in kids {
        walk_ocaml_uast(
            arena,
            c,
            src,
            file_path,
            file_id,
            project_name,
            fn_id_by_name,
            next_fn_id,
            out,
        );
    }
}

fn first_string_arg<'a>(
    arena: &'a UastArena,
    args: ce_uast::NodeRange,
    src: &'a str,
) -> Option<&'a str> {
    for &aid in arena.children_of(args) {
        let Some(an) = arena.get(aid) else { continue };
        let inner = match &an.payload {
            NodePayload::Argument {
                expression: Some(e),
                ..
            } => *e,
            _ => aid,
        };
        if let Some(en) = arena.get(inner)
            && let NodePayload::LiteralExpression {
                kind: LiteralSyntaxKind::String | LiteralSyntaxKind::RawString,
                value,
            } = &en.payload
        {
            let v = arena.slice_trimmed(*value, src).trim_matches('"');
            if !v.is_empty() {
                return Some(v);
            }
        }
    }
    None
}
