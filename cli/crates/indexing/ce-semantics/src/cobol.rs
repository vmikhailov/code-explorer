//! COBOL platform semantics bundle (`ce-semantics/src/cobol.rs` — zero `tree-sitter`).

use ce_ontology::{NodeKind, RelationshipKind};
use ce_parser_sdk::ParserId;
use ce_uast::{NodeId, NodePayload, UastArena};
use rustc_hash::FxHashSet;
use serde_json::json;

use crate::{
    ExtractedEdge, ExtractedNode, LanguageSemanticProfile, LanguageSemantics, PlatformSemantics,
    SemanticFileContext, SemanticsRegistry, UastExtractOutput, ids,
};

static COBOL_SEMANTIC_PROFILE: LanguageSemanticProfile = LanguageSemanticProfile {
    is_code_language: true,
    ..LanguageSemanticProfile::EMPTY
};

/// Registers COBOL language semantics (`cobol`) into [`SemanticsRegistry`].
#[derive(Debug, Default, Clone, Copy)]
pub struct CobolSemantics;

impl PlatformSemantics for CobolSemantics {
    fn name(&self) -> &'static str {
        "cobol"
    }

    fn register(&self, registry: &mut SemanticsRegistry) {
        registry.register(CobolLanguageSemantics);
    }
}

#[derive(Debug, Default, Clone, Copy)]
pub struct CobolLanguageSemantics;

impl LanguageSemantics for CobolLanguageSemantics {
    fn parser_id(&self) -> ParserId {
        ParserId("cobol")
    }

    fn semantic_profile(&self) -> &'static LanguageSemanticProfile {
        &COBOL_SEMANTIC_PROFILE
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
        apply_cobol_uast_semantics(arena, root, ctx, out);
    }
}

fn apply_cobol_uast_semantics<'a>(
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

    // 1. Mark `PROGRAM-ID` Type nodes with `type_kind = "program"` and promote to `EntryPoint`.
    let mut program_names: FxHashSet<String> = FxHashSet::default();
    arena.walk_preorder_pruning(root, |id| {
        if let Some(node) = arena.get(id)
            && let NodePayload::TypeDeclaration {
                name, annotations, ..
            } = &node.payload
        {
            let is_prog = arena.children_of(*annotations).iter().any(|&aid| {
                arena.get(aid).is_some_and(|an| {
                    if let NodePayload::Annotation { name: aname, .. } = &an.payload {
                        arena.slice_trimmed(*aname, src) == "cobol:program"
                    } else {
                        false
                    }
                })
            });
            if is_prog {
                let pname = arena.slice_trimmed(*name, src);
                if !pname.is_empty() {
                    program_names.insert(pname.to_owned());
                }
            }
        }
        true
    });

    let mut prog_entries: Vec<(String, String, u32, u32)> = Vec::new();
    for node in &mut out.parsed.nodes {
        if node.kind == NodeKind::Type && program_names.contains(&node.name) {
            node.set_prop("type_kind", "program");
            let sl = node
                .prop("start_line")
                .and_then(|v| v.as_u64())
                .unwrap_or(1) as u32;
            let el = node
                .prop("end_line")
                .and_then(|v| v.as_u64())
                .unwrap_or(sl as u64) as u32;
            prog_entries.push((node.id.clone(), node.name.clone(), sl, el));
        }
    }

    if !out.is_test {
        for (type_id, pname, sl, el) in prog_entries {
            let ep_id = ids::entrypoint_id(project_name, "cobol", &pname);
            if seen_nodes.insert(ep_id.clone()) {
                out.parsed.add_node(
                    ExtractedNode::new(&ep_id, NodeKind::EntryPoint, &pname)
                        .with_path(ctx.file_path)
                        .with_file_path(ctx.file_path)
                        .with_language("cobol")
                        .with_line_range(sl, el),
                );
            }
            if seen_edges.insert((
                file_id.clone(),
                ep_id.clone(),
                RelationshipKind::HasEntrypoint,
            )) {
                out.parsed.add_edge(ExtractedEdge::new(
                    &file_id,
                    &ep_id,
                    RelationshipKind::HasEntrypoint,
                ));
            }
            if seen_edges.insert((ep_id.clone(), type_id.clone(), RelationshipKind::Calls)) {
                out.parsed
                    .add_edge(ExtractedEdge::new(&ep_id, &type_id, RelationshipKind::Calls));
            }
        }
    }

    // 2. Extract `EXEC SQL` database table accesses from `SqlStatement` nodes.
    let type_id_by_name: Vec<(String, String)> = out
        .parsed
        .nodes
        .iter()
        .filter(|n| n.kind == NodeKind::Type)
        .map(|n| (n.name.clone(), n.id.clone()))
        .collect();
    let fn_id_by_name: Vec<(String, String)> = out
        .parsed
        .nodes
        .iter()
        .filter(|n| n.kind == NodeKind::Function)
        .map(|n| (n.name.clone(), n.id.clone()))
        .collect();

    walk_cobol_sql(
        arena,
        root,
        src,
        ctx.file_path,
        &file_id,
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
fn walk_cobol_sql<'a>(
    arena: &UastArena,
    node_id: NodeId,
    src: &'a str,
    file_path: &str,
    file_id: &str,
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
        NodePayload::SqlStatement { raw_sql, .. } => {
            let text = arena.slice_trimmed(*raw_sql, src);
            let tokens: Vec<&str> = text
                .split(|c: char| c.is_whitespace() || matches!(c, '(' | ')' | ',' | ';'))
                .filter(|t| !t.is_empty())
                .collect();
            let caller = next_fn_id.or(next_type_id).unwrap_or(file_id);
            for w in tokens.windows(2) {
                let kw = w[0].to_ascii_uppercase();
                if matches!(kw.as_str(), "FROM" | "INTO" | "UPDATE" | "JOIN") {
                    let tbl = w[1].trim_matches(['"', '\'', '`', '.']);
                    if !tbl.is_empty() && !tbl.starts_with(':') {
                        let tbl_id = ids::table_id(tbl);
                        if seen_nodes.insert(tbl_id.clone()) {
                            out.parsed.add_node(
                                ExtractedNode::new(&tbl_id, NodeKind::Table, tbl)
                                    .with_path(file_path)
                                    .with_file_path(file_path)
                                    .with_language("cobol")
                                    .with_line_range(line, line)
                                    .with_prop("orm", json!("exec_sql")),
                            );
                        }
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
            }
        }
        _ => {}
    }

    let mut kids = Vec::new();
    arena.visit_direct_children(node_id, |c| kids.push(c));
    for c in kids {
        walk_cobol_sql(
            arena,
            c,
            src,
            file_path,
            file_id,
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
