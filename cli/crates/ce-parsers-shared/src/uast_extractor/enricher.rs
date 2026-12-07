//! Universal Layer 3 UAST post-parse enricher (mirrors C# `Layer3SyntacticAnalyzer.EnrichSyntacticParametersPrototypesAndExports`,
//! `Layer3SemanticArgumentCollector.CollectForDocument`, and `Layer3LiteralMetricsEnricher`).
//!
//! Runs identically across all UAST-backed languages (`csharp`, `typescript`, `go`, `python`, `java`, `rust`)
//! immediately after `parser.parse(ctx)` inside `WorkspaceScanner`.

use ce_ontology::{NodeKind, RelationshipKind};
use ce_uast::{
    FunctionSyntaxKind, LiteralSyntaxKind, NodeId, NodePayload, NodeRange, UastArena,
};
use rustc_hash::FxHashMap;

use crate::ids;
use crate::ir::{ExtractedEdge, ExtractedNode, FnParamSignal, ParsedFile};
use crate::parser::{LanguageParser, ParseContext};

use super::arg_collector::{
    UastValueEnv, collect_assignment_slice_uast, collect_call_slices_uast, collect_flat_children,
    unquote_uast_literal,
};

/// Enriches `pf` in-place using its language-agnostic [`UastArena`]:
/// 1. Backfills ES5 `ClassName.prototype.method = function(...)` types & methods.
/// 2. Backfills top-level named `LambdaExpression`s (`module.exports = () => {}`, `export default () => {}`, etc.).
/// 3. Populates `string_literal_count` on `Member` declarations uniformly across all languages.
/// 4. Runs universal intra- & inter-procedural `UastSemanticArgumentCollector` (`UastValueEnv` constant
///    folding + `BackwardParameterSlicer` local variable tracing + options-object & property-assignment slices).
pub fn enrich_parsed_file_with_uast(
    arena: &UastArena,
    root: NodeId,
    ctx: &ParseContext<'_>,
    parser: &dyn LanguageParser,
    pf: &mut ParsedFile,
) {
    pf.semantic_profile = parser.semantic_profile();
    let is_test = ctx.is_test_project || parser.is_test_file(ctx.file_path);
    let file_id = ctx.file_id();
    let lang = parser.name();

    let mut fn_by_line_name: FxHashMap<(u32, String), String> = FxHashMap::default();
    let mut types_by_name: FxHashMap<String, String> = FxHashMap::default();
    let mut member_idx_by_line_name: FxHashMap<(u32, String), usize> = FxHashMap::default();

    for (idx, n) in pf.nodes.iter().enumerate() {
        let sl = n
            .prop("start_line")
            .and_then(|v| v.as_u64())
            .unwrap_or(0) as u32;
        match n.kind {
            NodeKind::Type => {
                types_by_name
                    .entry(n.name.clone())
                    .or_insert_with(|| n.id.clone());
            }
            NodeKind::Function if sl > 0 => {
                fn_by_line_name
                    .entry((sl, n.name.clone()))
                    .or_insert_with(|| n.id.clone());
                if let Some((_, short)) = n.name.rsplit_once('.')
                    && !short.is_empty()
                {
                    fn_by_line_name
                        .entry((sl, short.to_owned()))
                        .or_insert_with(|| n.id.clone());
                }
            }
            NodeKind::Member if sl > 0 => {
                member_idx_by_line_name
                    .entry((sl, n.name.clone()))
                    .or_insert(idx);
            }
            _ => {}
        }
    }

    // 1. ES5 `.prototype.` method backfill (`ClassName.prototype.methodName = function(...)`)
    if ctx.source.contains(".prototype.") {
        backfill_prototype_methods(
            arena,
            root,
            ctx,
            lang,
            &file_id,
            is_test,
            pf,
            &mut types_by_name,
            &mut fn_by_line_name,
        );
    }

    // 2. Top-level named `LambdaExpression` backfill (`EnumerateNamedLambdaFunctions`)
    backfill_top_level_named_lambdas(
        arena,
        root,
        None,
        ctx,
        lang,
        &file_id,
        is_test,
        pf,
        &mut fn_by_line_name,
    );

    // 3. Universal `Member` `string_literal_count` backfill
    enrich_member_literal_counts(arena, root, ctx.source, pf, &member_idx_by_line_name);

    // 4. Universal Layer 3 semantic argument & parameter collector (non-test files)
    if !is_test {
        let file_env = UastValueEnv::build(arena, root, ctx.source);
        collect_all_function_slices(arena, root, None, ctx, &file_env, &fn_by_line_name, pf);
    }
}

#[allow(clippy::too_many_arguments)]
fn backfill_prototype_methods(
    arena: &UastArena,
    node_id: NodeId,
    ctx: &ParseContext<'_>,
    lang: &'static str,
    file_id: &str,
    is_test: bool,
    pf: &mut ParsedFile,
    types_by_name: &mut FxHashMap<String, String>,
    fn_by_line_name: &mut FxHashMap<(u32, String), String>,
) {
    let Some(node) = arena.get(node_id) else {
        return;
    };
    if let NodePayload::AssignmentExpression {
        left: Some(lhs_id),
        right: Some(rhs_id),
        ..
    } = &node.payload
        && let Some((cls_name, method_name)) = parse_prototype_lhs(arena, *lhs_id, ctx.source)
        && let Some(rhs_node) = arena.get(*rhs_id)
        && matches!(
            rhs_node.payload,
            NodePayload::LambdaExpression { .. } | NodePayload::FunctionDeclaration { .. }
        )
    {
        let (sl, el) = rhs_node.span.line_range_1based();
        let type_id = types_by_name
            .entry(cls_name.to_owned())
            .or_insert_with(|| {
                let tid = ids::type_id(ctx.file_path, cls_name);
                pf.add_node(
                    ExtractedNode::new(&tid, NodeKind::Type, cls_name)
                        .with_path(ctx.file_path)
                        .with_file_path(ctx.file_path)
                        .with_language(lang)
                        .with_symbol(cls_name)
                        .with_line_range(sl, el)
                        .with_prop("type_kind", "class")
                        .with_prop("is_exported", true)
                        .with_prop("is_test", is_test),
                );
                pf.add_edge(ExtractedEdge::new(file_id, &tid, RelationshipKind::Contains));
                tid
            })
            .clone();

        fn_by_line_name
            .entry((sl, method_name.to_owned()))
            .or_insert_with(|| {
                let qual = format!("{cls_name}.{method_name}");
                let fid = ids::function_id(ctx.file_path, &qual);
                pf.add_node(
                    ExtractedNode::new(&fid, NodeKind::Function, method_name)
                        .with_path(ctx.file_path)
                        .with_file_path(ctx.file_path)
                        .with_language(lang)
                        .with_symbol(&qual)
                        .with_line_range(sl, el)
                        .with_prop("is_method", true)
                        .with_prop("is_exported", true)
                        .with_prop("is_test", is_test),
                );
                pf.add_edge(ExtractedEdge::new(&type_id, &fid, RelationshipKind::HasMethod));
                fid
            });
        return;
    }

    let mut kids = Vec::new();
    arena.visit_direct_children(node_id, |c| kids.push(c));
    for c in kids {
        backfill_prototype_methods(
            arena,
            c,
            ctx,
            lang,
            file_id,
            is_test,
            pf,
            types_by_name,
            fn_by_line_name,
        );
    }
}

fn parse_prototype_lhs<'a>(
    arena: &UastArena,
    lhs_id: NodeId,
    source: &'a str,
) -> Option<(&'a str, &'a str)> {
    let lhs = arena.get(lhs_id)?.span.slice().as_trimmed(source);
    let (cls, method) = lhs.split_once(".prototype.")?;
    let cls = cls.trim();
    let method = method.trim();
    if cls.is_empty()
        || method.is_empty()
        || method.contains('.')
        || !cls.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '$')
    {
        return None;
    }
    Some((cls, method))
}

#[allow(clippy::too_many_arguments)]
fn backfill_top_level_named_lambdas(
    arena: &UastArena,
    node_id: NodeId,
    parent_id: Option<NodeId>,
    ctx: &ParseContext<'_>,
    lang: &'static str,
    file_id: &str,
    is_test: bool,
    pf: &mut ParsedFile,
    fn_by_line_name: &mut FxHashMap<(u32, String), String>,
) {
    let Some(node) = arena.get(node_id) else {
        return;
    };
    match &node.payload {
        NodePayload::FunctionDeclaration { .. } | NodePayload::TypeDeclaration { .. } => return,
        NodePayload::LambdaExpression { is_async, .. } => {
            if let Some(name) = infer_lambda_name(arena, parent_id, ctx.source) {
                let (sl, el) = node.span.line_range_1based();
                let parent_sl = parent_id
                    .and_then(|pid| arena.get(pid))
                    .map(|pn| pn.span.start_pos_1based().0)
                    .unwrap_or(sl);
                let already_emitted = fn_by_line_name.contains_key(&(sl, name.clone()))
                    || fn_by_line_name.contains_key(&(parent_sl, name.clone()))
                    || fn_by_line_name
                        .keys()
                        .any(|(existing_sl, existing_n)| {
                            existing_n == &name && existing_sl.abs_diff(sl) <= 2
                        });
                if !already_emitted {
                    let fid = format!("{}@{sl}", ids::function_id(ctx.file_path, &name));
                    pf.add_node(
                        ExtractedNode::new(&fid, NodeKind::Function, &name)
                            .with_path(ctx.file_path)
                            .with_file_path(ctx.file_path)
                            .with_language(lang)
                            .with_symbol(&name)
                            .with_line_range(sl, el)
                            .with_prop("is_async", *is_async)
                            .with_prop("is_exported", true)
                            .with_prop("is_test", is_test),
                    );
                    pf.add_edge(ExtractedEdge::new(file_id, &fid, RelationshipKind::Contains));
                    fn_by_line_name.insert((sl, name), fid);
                }
            }
            return;
        }
        _ => {}
    }

    let mut kids = Vec::new();
    arena.visit_direct_children(node_id, |c| kids.push(c));
    for c in kids {
        backfill_top_level_named_lambdas(
            arena,
            c,
            Some(node_id),
            ctx,
            lang,
            file_id,
            is_test,
            pf,
            fn_by_line_name,
        );
    }
}

fn infer_lambda_name(arena: &UastArena, parent_id: Option<NodeId>, source: &str) -> Option<String> {
    let pnode = arena.get(parent_id?)?;
    match &pnode.payload {
        NodePayload::VariableDeclaration { name, .. } => {
            let n = name.as_trimmed(source);
            (!n.is_empty()).then(|| n.to_owned())
        }
        NodePayload::ImportDeclaration {
            is_reexport: true, ..
        } => Some("default".to_owned()),
        NodePayload::AssignmentExpression {
            left: Some(lhs_id), ..
        } => {
            let lhs = arena.get(*lhs_id)?.span.slice().as_trimmed(source);
            if lhs == "module.exports" || lhs == "exports" {
                Some("default".to_owned())
            } else if !lhs.contains(".prototype.") {
                let prop = lhs.rsplit('.').next().unwrap_or(lhs).trim();
                (!prop.is_empty()
                    && prop
                        .chars()
                        .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '$'))
                .then(|| prop.to_owned())
            } else {
                None
            }
        }
        NodePayload::KeyValueExpression { key, .. } => {
            let k = unquote_uast_literal(key.as_trimmed(source)).trim();
            (!k.is_empty()
                && k.chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '$'))
            .then(|| k.to_owned())
        }
        _ => None,
    }
}

fn enrich_member_literal_counts(
    arena: &UastArena,
    node_id: NodeId,
    source: &str,
    pf: &mut ParsedFile,
    member_idx_by_line_name: &FxHashMap<(u32, String), usize>,
) {
    let Some(node) = arena.get(node_id) else {
        return;
    };
    match &node.payload {
        NodePayload::FunctionDeclaration { .. } => return,
        NodePayload::MemberDeclaration {
            name,
            initializer: Some(init_id),
            ..
        }
        | NodePayload::VariableDeclaration {
            name,
            initializer: Some(init_id),
            ..
        } => {
            let mname = name.as_trimmed(source);
            let (sl, _) = node.span.start_pos_1based();
            if !mname.is_empty()
                && let Some(&idx) = member_idx_by_line_name.get(&(sl, mname.to_owned()))
                && pf.nodes[idx].prop("string_literal_count").is_none()
            {
                let count = count_uast_string_literals(arena, *init_id);
                if count > 0 {
                    pf.nodes[idx].set_prop("string_literal_count", count);
                }
            }
            return;
        }
        _ => {}
    }

    let mut kids = Vec::new();
    arena.visit_direct_children(node_id, |c| kids.push(c));
    for c in kids {
        enrich_member_literal_counts(arena, c, source, pf, member_idx_by_line_name);
    }
}

fn count_uast_string_literals(arena: &UastArena, root_id: NodeId) -> u32 {
    let Some(node) = arena.get(root_id) else {
        return 0;
    };
    let mut total = u32::from(matches!(
        node.payload,
        NodePayload::LiteralExpression {
            kind: LiteralSyntaxKind::String,
            ..
        }
    ));
    let mut kids = Vec::new();
    arena.visit_direct_children(root_id, |c| kids.push(c));
    for c in kids {
        total = total.saturating_add(count_uast_string_literals(arena, c));
    }
    total
}

fn collect_all_function_slices(
    arena: &UastArena,
    node_id: NodeId,
    parent_id: Option<NodeId>,
    ctx: &ParseContext<'_>,
    file_env: &UastValueEnv,
    fn_by_line_name: &FxHashMap<(u32, String), String>,
    pf: &mut ParsedFile,
) {
    let Some(node) = arena.get(node_id) else {
        return;
    };
    let src = ctx.source;
    match &node.payload {
        NodePayload::FunctionDeclaration {
            kind,
            name,
            parameters,
            body,
            ..
        } if *kind != FunctionSyntaxKind::Accessor => {
            let fname = name.as_trimmed(src);
            let (sl, _) = node.span.start_pos_1based();
            let parent_sl = parent_id
                .and_then(|pid| arena.get(pid))
                .map(|pn| pn.span.start_pos_1based().0)
                .unwrap_or(sl);
            if !fname.is_empty()
                && let Some(fn_id) = fn_by_line_name
                    .get(&(sl, fname.to_owned()))
                    .or_else(|| fn_by_line_name.get(&(parent_sl, fname.to_owned())))
            {
                ensure_uast_fn_params(arena, *parameters, *body, fn_id, src, pf);
                if let Some(body_id) = *body {
                    let scoped_env = file_env.with_function_body(arena, body_id, src);
                    walk_body_for_uast_slices(arena, body_id, fn_id, src, &scoped_env, pf);
                }
            }
            // Still recurse into body for nested named functions.
            if let Some(body_id) = *body {
                let mut kids = Vec::new();
                arena.visit_direct_children(body_id, |c| kids.push(c));
                for c in kids {
                    collect_all_function_slices(
                        arena,
                        c,
                        Some(body_id),
                        ctx,
                        file_env,
                        fn_by_line_name,
                        pf,
                    );
                }
            }
            return;
        }
        NodePayload::LambdaExpression {
            parameters, body, ..
        } => {
            if let Some(lname) = infer_lambda_name(arena, parent_id, src) {
                let (sl, _) = node.span.start_pos_1based();
                let parent_sl = parent_id
                    .and_then(|pid| arena.get(pid))
                    .map(|pn| pn.span.start_pos_1based().0)
                    .unwrap_or(sl);
                if let Some(fn_id) = fn_by_line_name
                    .get(&(sl, lname.clone()))
                    .or_else(|| fn_by_line_name.get(&(parent_sl, lname)))
                {
                    ensure_uast_fn_params(arena, *parameters, *body, fn_id, src, pf);
                    if let Some(body_id) = *body {
                        let scoped_env = file_env.with_function_body(arena, body_id, src);
                        walk_body_for_uast_slices(arena, body_id, fn_id, src, &scoped_env, pf);
                    }
                    return;
                }
            }
        }
        _ => {}
    }

    let mut kids = Vec::new();
    arena.visit_direct_children(node_id, |c| kids.push(c));
    for c in kids {
        collect_all_function_slices(arena, c, Some(node_id), ctx, file_env, fn_by_line_name, pf);
    }
}

fn ensure_uast_fn_params(
    arena: &UastArena,
    parameters: NodeRange,
    body: Option<NodeId>,
    fn_id: &str,
    source: &str,
    pf: &mut ParsedFile,
) {
    let mut flat = Vec::new();
    collect_flat_children(arena, parameters, source, &mut flat);
    if flat.is_empty()
        && let Some(body_id) = body
        && let Some(bn) = arena.get(body_id)
        && let NodePayload::SyntaxList { items, .. } = &bn.payload
    {
        collect_flat_children(arena, *items, source, &mut flat);
    }

    let mut param_idx = 0usize;
    for pid in flat {
        let Some(pnode) = arena.get(pid) else {
            continue;
        };
        let NodePayload::ParameterDeclaration { name, .. } = &pnode.payload else {
            continue;
        };
        let pname = name.as_trimmed(source);
        if pname.is_empty() || pname == "self" || pname == "this" {
            continue;
        }
        let idx = param_idx;
        param_idx += 1;
        if pf
            .fn_params
            .iter()
            .any(|p| p.fn_id == fn_id && p.index == idx)
        {
            continue;
        }
        let (pline, _) = pnode.span.start_pos_1based();
        pf.fn_params.push(FnParamSignal {
            fn_id: fn_id.to_owned(),
            file_path: pf.file_path.clone(),
            language: pf.language.clone(),
            name: pname.to_owned(),
            index: idx,
            data_type: String::new(),
            line: pline,
            is_test: false,
            nature: None,
            sink_callee: None,
        });
    }
}

fn walk_body_for_uast_slices(
    arena: &UastArena,
    node_id: NodeId,
    enclosing_fn_id: &str,
    source: &str,
    env: &UastValueEnv,
    pf: &mut ParsedFile,
) {
    let Some(node) = arena.get(node_id) else {
        return;
    };
    match &node.payload {
        NodePayload::FunctionDeclaration { .. } | NodePayload::TypeDeclaration { .. } => return,
        NodePayload::CallExpression {
            callee, arguments, ..
        } => {
            if let Some(callee_str) = extract_callee_text(arena, *callee, *arguments, source) {
                let short = callee_str
                    .rsplit(['.', ':', '/'])
                    .next()
                    .unwrap_or(callee_str);
                collect_call_slices_uast(
                    arena,
                    *arguments,
                    callee_str,
                    short,
                    enclosing_fn_id,
                    source,
                    false,
                    env,
                    pf,
                );
            }
        }
        NodePayload::AssignmentExpression {
            left: Some(lhs),
            right: Some(rhs),
            ..
        } => {
            collect_assignment_slice_uast(
                arena,
                *lhs,
                *rhs,
                enclosing_fn_id,
                source,
                false,
                env,
                pf,
            );
        }
        _ => {}
    }

    let mut kids = Vec::new();
    arena.visit_direct_children(node_id, |c| kids.push(c));
    for c in kids {
        walk_body_for_uast_slices(arena, c, enclosing_fn_id, source, env, pf);
    }
}

fn extract_callee_text<'a>(
    arena: &UastArena,
    callee: Option<NodeId>,
    arguments: NodeRange,
    source: &'a str,
) -> Option<&'a str> {
    let cid = callee.or_else(|| arena.children_of(arguments).first().copied())?;
    let cnode = arena.get(cid)?;
    let raw = cnode.span.slice().as_trimmed(source);
    (!raw.is_empty() && !raw.starts_with('(')).then_some(raw)
}
