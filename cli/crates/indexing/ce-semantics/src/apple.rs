//! Apple (`swift`, `objc`) platform semantics bundle (`ce-semantics/src/apple.rs` — zero `tree-sitter`).

use ce_ontology::{NodeKind, RelationshipKind};
use ce_parser_sdk::ParserId;
use ce_uast::enricher::ScopeAnalysisProfile;
use ce_uast::{NodeId, NodePayload, NodeRange, UastArena};
use serde_json::json;

use crate::{
    ExtractedEdge, ExtractedNode, LanguageSemanticProfile, LanguageSemantics, ParameterNature,
    PlatformSemantics, SemanticFileContext, SemanticsRegistry, UastExtractOutput,
    emit_external_service_call, ids, normalize_http_route,
};

pub static SWIFT_SEMANTIC_PROFILE: LanguageSemanticProfile = LanguageSemanticProfile {
    is_code_language: true,
    sink_methods: &[
        ("dataTask", 0, ParameterNature::UrlOrRoute),
        ("data", 0, ParameterNature::UrlOrRoute),
        ("request", 0, ParameterNature::UrlOrRoute),
        ("URL", 0, ParameterNature::UrlOrRoute),
        ("raw", 0, ParameterNature::SqlQuery),
        ("execute", 0, ParameterNature::SqlQuery),
    ],
    object_prop_roles: &[
        ("url", ParameterNature::UrlOrRoute),
        ("uri", ParameterNature::UrlOrRoute),
        ("baseUrl", ParameterNature::UrlOrRoute),
        ("endpoint", ParameterNature::UrlOrRoute),
        ("sql", ParameterNature::SqlQuery),
    ],
    sql_option_callees: &["query", "execute", "raw"],
    http_option_callees: &["request", "dataTask", "data"],
    test_annotations: &["Test"],
    type_wrappers: &["Optional", "Result", "Task", "AnyPublisher"],
    ..LanguageSemanticProfile::EMPTY
};

pub static OBJC_SEMANTIC_PROFILE: LanguageSemanticProfile = LanguageSemanticProfile {
    is_code_language: true,
    sink_methods: &[
        ("URLWithString", 0, ParameterNature::UrlOrRoute),
        ("dataTaskWithURL", 0, ParameterNature::UrlOrRoute),
        ("executeQuery", 0, ParameterNature::SqlQuery),
        ("executeUpdate", 0, ParameterNature::SqlQuery),
    ],
    object_prop_roles: &[
        ("url", ParameterNature::UrlOrRoute),
        ("baseUrl", ParameterNature::UrlOrRoute),
        ("sql", ParameterNature::SqlQuery),
    ],
    sql_option_callees: &["executeQuery", "executeUpdate"],
    http_option_callees: &["URLWithString", "dataTaskWithURL"],
    ..LanguageSemanticProfile::EMPTY
};

const SWIFT_SCOPE_PROFILE: ScopeAnalysisProfile<'static> = ScopeAnalysisProfile {
    linear_scan_methods: &["first", "firstIndex", "contains", "filter", "allSatisfy"],
    functional_loop_methods: &["forEach", "map", "compactMap", "flatMap"],
    ..ScopeAnalysisProfile::EMPTY
};

/// Registers all Apple language semantics (`swift`, `objc`) into [`SemanticsRegistry`].
#[derive(Debug, Default, Clone, Copy)]
pub struct AppleSemantics;

impl PlatformSemantics for AppleSemantics {
    fn name(&self) -> &'static str {
        "apple"
    }

    fn register(&self, registry: &mut SemanticsRegistry) {
        registry.register(SwiftSemantics);
        registry.register(ObjcSemantics);
    }
}

#[derive(Debug, Default, Clone, Copy)]
pub struct SwiftSemantics;

impl LanguageSemantics for SwiftSemantics {
    fn parser_id(&self) -> ParserId {
        ParserId("swift")
    }

    fn scope_profile(&self) -> ScopeAnalysisProfile<'static> {
        SWIFT_SCOPE_PROFILE
    }

    fn semantic_profile(&self) -> &'static LanguageSemanticProfile {
        &SWIFT_SEMANTIC_PROFILE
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
        apply_swift_uast_semantics(arena, root, ctx, out);
    }
}

#[derive(Debug, Default, Clone, Copy)]
pub struct ObjcSemantics;

impl LanguageSemantics for ObjcSemantics {
    fn parser_id(&self) -> ParserId {
        ParserId("objc")
    }

    fn semantic_profile(&self) -> &'static LanguageSemanticProfile {
        &OBJC_SEMANTIC_PROFILE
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
        apply_objc_uast_semantics(arena, root, ctx, out);
    }
}

fn apply_swift_uast_semantics<'a>(
    arena: &UastArena,
    root: NodeId,
    ctx: &SemanticFileContext<'a>,
    out: &mut UastExtractOutput<'a>,
) {
    let src = ctx.source;
    let file_id = ctx.file_id();
    let project_name = ctx.project_name.unwrap_or("default");

    for node in &mut out.parsed.nodes {
        if node.kind == NodeKind::Function && node.name.starts_with("test") {
            node.set_prop("is_test", true);
        }
    }

    if out.is_test {
        return;
    }

    arena.walk_preorder_pruning(root, |id| {
        let Some(node) = arena.get(id) else {
            return false;
        };
        let (line_no, _) = node.span.start_pos_1based();
        match &node.payload {
            NodePayload::CallExpression {
                receiver,
                method,
                arguments,
                ..
            } => {
                let recv = arena.slice_trimmed(*receiver, src);
                let meth = arena.slice_trimmed(*method, src);

                // Vapor / Hummingbird HTTP routes (`app.get("orders") { ... }`)
                if matches!(recv, "app" | "routes" | "router") {
                    let verb = match meth {
                        "get" => Some("GET"),
                        "post" => Some("POST"),
                        "put" => Some("PUT"),
                        "delete" => Some("DELETE"),
                        "patch" => Some("PATCH"),
                        _ => None,
                    };
                    if let Some(http_verb) = verb
                        && let Some(route) = find_first_string_in_range(arena, *arguments, src)
                        && !route.starts_with("http://")
                        && !route.starts_with("https://")
                    {
                        let norm = normalize_http_route("", route);
                        let ep_id = ids::endpoint_id(project_name, http_verb, &norm);
                        out.parsed.add_node(
                            ExtractedNode::new(
                                &ep_id,
                                NodeKind::Endpoint,
                                format!("{http_verb} {norm}"),
                            )
                            .with_path(ctx.file_path)
                            .with_file_path(ctx.file_path)
                            .with_language("swift")
                            .with_line_range(line_no, line_no)
                            .with_prop("http_method", json!(http_verb))
                            .with_prop("route", json!(norm)),
                        );
                        out.parsed.add_edge(ExtractedEdge::new(
                            &file_id,
                            &ep_id,
                            RelationshipKind::Exposes,
                        ));
                    }
                }

                // URL(string: "https://...") / URLSession / Alamofire (`AF.request(...)`)
                if meth == "URL" || recv.contains("URLSession") || recv == "AF" {
                    emit_urls_in_range(arena, *arguments, src, ctx.file_path, &file_id, line_no, out);
                }
            }
            NodePayload::LiteralExpression { value, .. } => {
                let raw = arena.slice_trimmed(*value, src).trim_matches('"');
                maybe_emit_http_service(raw, ctx.file_path, &file_id, line_no, out);
            }
            _ => {}
        }
        true
    });
}

fn apply_objc_uast_semantics<'a>(
    arena: &UastArena,
    root: NodeId,
    ctx: &SemanticFileContext<'a>,
    out: &mut UastExtractOutput<'a>,
) {
    let src = ctx.source;
    let file_id = ctx.file_id();
    let project_key = ctx.project_name.or(ctx.project_id).unwrap_or("default");

    let mut main_fns: Vec<(String, u32, u32)> = Vec::new();
    for node in &mut out.parsed.nodes {
        if node.kind == NodeKind::Function {
            if node.name.starts_with("test") {
                node.set_prop("is_test", true);
            } else if !out.is_test && node.name == "main" {
                let sl = node
                    .prop("start_line")
                    .and_then(|v| v.as_u64())
                    .unwrap_or(1) as u32;
                let el = node
                    .prop("end_line")
                    .and_then(|v| v.as_u64())
                    .unwrap_or(sl as u64) as u32;
                main_fns.push((node.id.clone(), sl, el));
            }
        }
    }

    for (fn_id, sl, el) in main_fns {
        let ep_id = ids::entrypoint_id(project_key, "objc", "main");
        out.parsed.add_node(
            ExtractedNode::new(&ep_id, NodeKind::EntryPoint, "main")
                .with_path(ctx.file_path)
                .with_file_path(ctx.file_path)
                .with_language("objc")
                .with_line_range(sl, el)
                .with_prop("entrypoint_kind", "main-function"),
        );
        out.parsed.add_edge(ExtractedEdge::new(
            &file_id,
            &ep_id,
            RelationshipKind::HasEntrypoint,
        ));
        out.parsed.add_edge(ExtractedEdge::new(
            &ep_id,
            &fn_id,
            RelationshipKind::ImplementedBy,
        ));
    }

    if out.is_test {
        return;
    }

    arena.walk_preorder_pruning(root, |id| {
        let Some(node) = arena.get(id) else {
            return false;
        };
        if let NodePayload::LiteralExpression { value, .. } = &node.payload {
            let raw = arena
                .slice_trimmed(*value, src)
                .trim_start_matches('@')
                .trim_matches('"');
            let (line_no, _) = node.span.start_pos_1based();
            maybe_emit_http_service(raw, ctx.file_path, &file_id, line_no, out);
        }
        true
    });
}

fn emit_urls_in_range(
    arena: &UastArena,
    range: NodeRange,
    src: &str,
    file_path: &str,
    owner_id: &str,
    line_no: u32,
    out: &mut UastExtractOutput<'_>,
) {
    for &cid in arena.children_of(range) {
        arena.walk_preorder_pruning(cid, |id| {
            if let Some(n) = arena.get(id)
                && let NodePayload::LiteralExpression { value, .. } = &n.payload
            {
                let raw = arena.slice_trimmed(*value, src).trim_matches('"');
                maybe_emit_http_service(raw, file_path, owner_id, line_no, out);
            }
            true
        });
    }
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

fn find_first_string_in_range<'a>(
    arena: &'a UastArena,
    range: NodeRange,
    src: &'a str,
) -> Option<&'a str> {
    let mut found = None;
    for &cid in arena.children_of(range) {
        arena.walk_preorder_pruning(cid, |id| {
            if found.is_some() {
                return false;
            }
            if let Some(n) = arena.get(id)
                && let NodePayload::LiteralExpression { value, .. } = &n.payload
            {
                let v = arena.slice_trimmed(*value, src).trim_matches(['"', '\'']);
                if !v.is_empty() {
                    found = Some(v);
                    return false;
                }
            }
            true
        });
        if found.is_some() {
            break;
        }
    }
    found
}
