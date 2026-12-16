//! Haskell platform semantics bundle (`ce-semantics/src/haskell.rs` — zero `tree-sitter`).

use ce_ontology::{NodeKind, RelationshipKind};
use ce_parser_sdk::ParserId;
use ce_uast::enricher::ScopeAnalysisProfile;
use ce_uast::{LiteralSyntaxKind, NodeId, NodePayload, UastArena};
use rustc_hash::FxHashSet;

use crate::{
    ExtractedEdge, ExtractedNode, LanguageSemanticProfile, LanguageSemantics, PlatformSemantics,
    SemanticFileContext, SemanticsRegistry, UastExtractOutput, emit_external_service_call, ids,
};

const HASKELL_SCOPE_PROFILE: ScopeAnalysisProfile<'static> = ScopeAnalysisProfile {
    linear_scan_methods: &["find", "elem", "lookup", "filter"],
    functional_loop_methods: &["map", "mapM", "mapM_", "forM", "forM_", "traverse", "foldl", "foldr"],
    ..ScopeAnalysisProfile::EMPTY
};

static HASKELL_SEMANTIC_PROFILE: LanguageSemanticProfile = LanguageSemanticProfile {
    is_code_language: true,
    ..LanguageSemanticProfile::EMPTY
};

/// Registers Haskell language semantics (`haskell`) into [`SemanticsRegistry`].
#[derive(Debug, Default, Clone, Copy)]
pub struct HaskellSemantics;

impl PlatformSemantics for HaskellSemantics {
    fn name(&self) -> &'static str {
        "haskell"
    }

    fn register(&self, registry: &mut SemanticsRegistry) {
        registry.register(HaskellLanguageSemantics);
    }
}

#[derive(Debug, Default, Clone, Copy)]
pub struct HaskellLanguageSemantics;

impl LanguageSemantics for HaskellLanguageSemantics {
    fn parser_id(&self) -> ParserId {
        ParserId("haskell")
    }

    fn scope_profile(&self) -> ScopeAnalysisProfile<'static> {
        HASKELL_SCOPE_PROFILE
    }

    fn semantic_profile(&self) -> &'static LanguageSemanticProfile {
        &HASKELL_SEMANTIC_PROFILE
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
        apply_haskell_uast_semantics(arena, root, ctx, out);
    }
}

fn apply_haskell_uast_semantics<'a>(
    arena: &UastArena,
    root: NodeId,
    ctx: &SemanticFileContext<'a>,
    out: &mut UastExtractOutput<'a>,
) {
    let src = ctx.source;
    let file_id = ctx.file_id();
    let project_name = ctx.project_name.unwrap_or(ctx.file_path);

    let mut seen_nodes: FxHashSet<String> = out.parsed.nodes.iter().map(|n| n.id.clone()).collect();

    // 1. Promote top-level `main` function to `EntryPoint`.
    if !out.is_test {
        let main_fns: Vec<(String, u32, u32)> = out
            .parsed
            .nodes
            .iter()
            .filter(|n| n.kind == NodeKind::Function && n.name == "main")
            .map(|n| {
                let sl = n
                    .prop("start_line")
                    .and_then(|v| v.as_u64())
                    .unwrap_or(1) as u32;
                let el = n
                    .prop("end_line")
                    .and_then(|v| v.as_u64())
                    .unwrap_or(sl as u64) as u32;
                (n.id.clone(), sl, el)
            })
            .collect();

        for (fn_id, sl, el) in main_fns {
            let ep_id = ids::entrypoint_id(project_name, "haskell", "main");
            if seen_nodes.insert(ep_id.clone()) {
                out.parsed.add_node(
                    ExtractedNode::new(&ep_id, NodeKind::EntryPoint, "main")
                        .with_path(ctx.file_path)
                        .with_file_path(ctx.file_path)
                        .with_language("haskell")
                        .with_line_range(sl, el),
                );
                out.parsed.add_edge(ExtractedEdge::new(
                    &file_id,
                    &ep_id,
                    RelationshipKind::HasEntrypoint,
                ));
                out.parsed
                    .add_edge(ExtractedEdge::new(&ep_id, &fn_id, RelationshipKind::Calls));
            }
        }
    }

    // 2. Scan string literals for outbound `http://` / `https://` service URLs.
    let fn_id_by_name: Vec<(String, String)> = out
        .parsed
        .nodes
        .iter()
        .filter(|n| n.kind == NodeKind::Function)
        .map(|n| (n.name.clone(), n.id.clone()))
        .collect();

    walk_haskell_http_urls(arena, root, src, ctx.file_path, &file_id, &fn_id_by_name, None, out);
}

#[allow(clippy::too_many_arguments)]
fn walk_haskell_http_urls<'a>(
    arena: &UastArena,
    node_id: NodeId,
    src: &'a str,
    file_path: &str,
    file_id: &str,
    fn_id_by_name: &[(String, String)],
    enclosing_fn_id: Option<&str>,
    out: &mut UastExtractOutput<'a>,
) {
    let Some(node) = arena.get(node_id) else {
        return;
    };
    let mut next_fn_id = enclosing_fn_id;
    match &node.payload {
        NodePayload::FunctionDeclaration { name, .. } => {
            let fname = arena.slice_trimmed(*name, src);
            if let Some((_, fid)) = fn_id_by_name.iter().find(|(n, _)| n == fname) {
                next_fn_id = Some(fid.as_str());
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
                let (line, _) = node.span.start_pos_1based();
                let caller = next_fn_id.unwrap_or(file_id);
                emit_external_service_call(&mut out.parsed, file_path, caller, &host, "HTTP", raw, line);
            }
        }
        _ => {}
    }

    let mut kids = Vec::new();
    arena.visit_direct_children(node_id, |c| kids.push(c));
    for c in kids {
        walk_haskell_http_urls(
            arena,
            c,
            src,
            file_path,
            file_id,
            fn_id_by_name,
            next_fn_id,
            out,
        );
    }
}
