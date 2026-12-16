//! Dart / Flutter platform semantics bundle (`ce-semantics/src/dart.rs` — zero `tree-sitter`).

use ce_ontology::{NodeKind, RelationshipKind};
use ce_parser_sdk::ParserId;
use ce_uast::{NodeId, NodePayload, UastArena};
use rustc_hash::FxHashSet;

use crate::{
    ExtractedEdge, ExtractedNode, LanguageSemanticProfile, LanguageSemantics, PlatformSemantics,
    SemanticFileContext, SemanticsRegistry, UastExtractOutput, emit_external_service_call, ids,
    normalize_http_route,
};

pub static DART_SEMANTIC_PROFILE: LanguageSemanticProfile = LanguageSemanticProfile {
    is_code_language: true,
    relative_import_suffixes: &[".dart"],
    ..LanguageSemanticProfile::EMPTY
};

/// Registers Dart / Flutter language semantics (`dart`) into [`SemanticsRegistry`].
#[derive(Debug, Default, Clone, Copy)]
pub struct DartSemantics;

impl PlatformSemantics for DartSemantics {
    fn name(&self) -> &'static str {
        "dart"
    }

    fn register(&self, registry: &mut SemanticsRegistry) {
        registry.register(DartLangSemantics);
    }
}

#[derive(Debug, Default, Clone, Copy)]
pub struct DartLangSemantics;

impl LanguageSemantics for DartLangSemantics {
    fn parser_id(&self) -> ParserId {
        ParserId("dart")
    }

    fn semantic_profile(&self) -> &'static LanguageSemanticProfile {
        &DART_SEMANTIC_PROFILE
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
        apply_dart_uast_semantics(arena, root, ctx, out);
    }
}

fn apply_dart_uast_semantics<'a>(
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

    // 1. Top-level `main()` function -> `EntryPoint`.
    let main_fns: Vec<(String, u32, u32)> = out
        .parsed
        .nodes
        .iter()
        .filter(|n| {
            n.kind == NodeKind::Function
                && n.name == "main"
                && n.prop("is_method").and_then(|v| v.as_bool()) != Some(true)
        })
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
        let ep_id = ids::entrypoint_id(project_name, "dart", "main");
        if seen_nodes.insert(ep_id.clone()) {
            out.parsed.add_node(
                ExtractedNode::new(&ep_id, NodeKind::EntryPoint, "main")
                    .with_path(ctx.file_path)
                    .with_file_path(ctx.file_path)
                    .with_language("dart")
                    .with_line_range(sl, el),
            );
        }
        if seen_edges.insert((ep_id.clone(), fn_id.clone(), RelationshipKind::Calls)) {
            out.parsed
                .add_edge(ExtractedEdge::new(&ep_id, &fn_id, RelationshipKind::Calls));
        }
    }

    // 2. `shelf_router` / `GoRoute` route registrations from CallSites.
    let calls: Vec<_> = out.semantics.calls.clone();
    for call in &calls {
        let lower_m = call.method.to_ascii_lowercase();
        if matches!(
            lower_m.as_str(),
            "get" | "post" | "put" | "delete" | "patch" | "head" | "options" | "all"
        ) && let Some(route) = call.args.first().and_then(|a| a.string_value.as_deref())
            && route.starts_with('/')
            && !route.starts_with("//")
        {
            let norm = normalize_http_route("", route);
            let verb = lower_m.to_ascii_uppercase();
            let ep_id = ids::endpoint_id(project_name, &verb, &norm);
            if seen_nodes.insert(ep_id.clone()) {
                out.parsed.add_node(
                    ExtractedNode::new(&ep_id, NodeKind::Endpoint, format!("{verb} {norm}"))
                        .with_path(ctx.file_path)
                        .with_file_path(ctx.file_path)
                        .with_language("dart")
                        .with_line_range(call.line, call.line)
                        .with_prop("http_method", verb.as_str())
                        .with_prop("route", norm.as_str()),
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

    // 3. Outbound `http(s)://` URL string literals -> `ExternalService`.
    arena.walk_preorder_pruning(root, |id| {
        if let Some(node) = arena.get(id)
            && let NodePayload::LiteralExpression { value, .. } = &node.payload
        {
            let raw = strip_dart_quotes(arena.slice_trimmed(*value, src));
            if (raw.starts_with("http://") || raw.starts_with("https://"))
                && let Some(parsed) = crate::uri::parse_uri(raw)
                && parsed.is_remote_rpc_endpoint()
            {
                let host = match parsed.port {
                    Some(p) => format!("{}:{p}", parsed.host),
                    None => parsed.host.to_owned(),
                };
                let (line, _) = node.span.start_pos_1based();
                emit_external_service_call(
                    &mut out.parsed,
                    ctx.file_path,
                    &file_id,
                    &host,
                    "HTTP",
                    raw,
                    line,
                );
            }
        }
        true
    });
}

fn strip_dart_quotes(s: &str) -> &str {
    let s = s.trim();
    let s = s.strip_prefix('r').unwrap_or(s);
    if let Some(inner) = s.strip_prefix("'''").and_then(|x| x.strip_suffix("'''")) {
        return inner;
    }
    if let Some(inner) = s
        .strip_prefix("\"\"\"")
        .and_then(|x| x.strip_suffix("\"\"\""))
    {
        return inner;
    }
    s.trim_matches(|c| c == '\'' || c == '"')
}
