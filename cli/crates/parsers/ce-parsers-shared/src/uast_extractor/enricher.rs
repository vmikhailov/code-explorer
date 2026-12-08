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

    // 4. Universal Layer 3 semantic argument & parameter collector + DB signals & standalone SQL queries
    if !is_test {
        let file_env = UastValueEnv::build(arena, root, ctx.source);
        collect_all_function_slices(arena, root, None, ctx, &file_env, &fn_by_line_name, pf);
    }
    enrich_file_db_signals_and_standalone_sql(arena, root, ctx, &file_id, is_test, pf);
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
            if let Some(name) = infer_lambda_name(arena, parent_id, src) {
                let (sl, _) = node.span.start_pos_1based();
                let parent_sl = parent_id
                    .and_then(|pid| arena.get(pid))
                    .map(|pn| pn.span.start_pos_1based().0)
                    .unwrap_or(sl);
                let fn_id_opt = fn_by_line_name
                    .get(&(sl, name.clone()))
                    .or_else(|| fn_by_line_name.get(&(parent_sl, name.clone())))
                    .or_else(|| {
                        fn_by_line_name.iter().find_map(|((esl, en), id)| {
                            (en == &name && esl.abs_diff(sl) <= 2).then_some(id)
                        })
                    });
                let eff_body = (*body).or_else(|| arena.children_of(*parameters).last().copied());
                if let (Some(fn_id), Some(body_id)) = (fn_id_opt, eff_body) {
                    ensure_uast_fn_params(arena, *parameters, Some(body_id), fn_id, src, pf);
                    let scoped_env = file_env.with_function_body(arena, body_id, src);
                    walk_body_for_uast_slices(arena, body_id, fn_id, src, &scoped_env, pf);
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
        NodePayload::FunctionDeclaration { .. }
        | NodePayload::TypeDeclaration { .. }
        | NodePayload::Annotation { .. } => return,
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

const STANDARD_SQL_CLIENT_METHODS_SPEC: &str = "Query|QueryRow|QueryContext|QueryRowContext|Exec|ExecContext|NamedExec|Execer|Prepare|PrepareContext|PrepareNamed|Begin|BeginTx|Commit|Rollback|Ping|PingContext|SelectContext|GetContext|Rebind";

const NON_SCHEMA_QUALIFIERS_SPEC: &str = "the|this|self|cls|super|src|app|lib|pkg|com|org|net|java|javax|jakarta|python|numpy|pandas|tmp|temp|sql|data|test|demo|sample|log|logs|url|uri|string|true|false|null|default|database|db|dbname|db_name|dataset|example|localhost";

fn is_standard_sql_client_method(name: &str) -> bool {
    STANDARD_SQL_CLIENT_METHODS_SPEC.split('|').any(|m| m == name)
}

fn is_non_schema_qualifier(name: &str) -> bool {
    NON_SCHEMA_QUALIFIERS_SPEC
        .split('|')
        .any(|q| q.eq_ignore_ascii_case(name))
}

const ENTITY_OR_TABLE_MARKERS: &[&str] = &[
    "@Entity",
    "@ViewEntity",
    "@Table",
    "[Table(",
    "DbSet<",
    ": DbContext",
    "__tablename__",
    "declarative_base",
    "modelBuilder.Entity",
];

const SQL_CLAUSE_PREPS: &[&str] = &["from", "into", "update", "join", "table"];

const FRONTEND_SKIP_MARKERS: &[&str] = &[
    ".component.ts",
    ".component.tsx",
    ".stories.ts",
    ".stories.tsx",
    "/proto/generated/",
];

const TS_CONFIG_PG_MARKERS: &[&str] = &[
    "type: 'postgres'",
    "type: \"postgres\"",
    "dialect: 'postgres'",
    "dialect: \"postgres\"",
];
const TS_CONFIG_MYSQL_MARKERS: &[&str] = &[
    "type: 'mysql'",
    "type: \"mysql\"",
    "dialect: 'mysql'",
    "dialect: \"mysql\"",
];
const TS_CONFIG_SQLITE_MARKERS: &[&str] = &[
    "type: 'sqlite'",
    "type: \"sqlite\"",
    "dialect: 'sqlite'",
    "dialect: \"sqlite\"",
];

fn detect_ts_config_db_driver(low_fp: &str, language: &str, source: &str) -> Option<&'static str> {
    if !matches!(language, "typescript" | "javascript") {
        return None;
    }
    let fname = low_fp.rsplit('/').next().unwrap_or(low_fp);
    if !fname.contains("config") && !fname.contains("datasource") {
        return None;
    }
    let low_src = source.to_ascii_lowercase();
    if TS_CONFIG_PG_MARKERS.iter().any(|m| low_src.contains(m)) {
        Some("PostgreSQL")
    } else if TS_CONFIG_MYSQL_MARKERS.iter().any(|m| low_src.contains(m)) {
        Some("MySQL")
    } else if TS_CONFIG_SQLITE_MARKERS.iter().any(|m| low_src.contains(m)) {
        Some("SQLite")
    } else {
        None
    }
}

#[derive(Default)]
struct FileDbSignalAcc {
    has_sql_call: bool,
    has_sql_lit: bool,
    imports: Vec<String>,
    declared_schemas: Vec<String>,
    sql_schemas: Vec<String>,
    standalone_sqls: Vec<(u32, Option<String>, String)>,
    covered_query_lines: rustc_hash::FxHashSet<u32>,
}

fn enrich_file_db_signals_and_standalone_sql(
    arena: &UastArena,
    root: NodeId,
    ctx: &ParseContext<'_>,
    file_id: &str,
    is_test: bool,
    pf: &mut ParsedFile,
) {
    let fp = ctx.file_path;
    let low_fp = fp.to_ascii_lowercase();
    if low_fp.ends_with(".sql") {
        return;
    }
    let is_frontend_or_gen = FRONTEND_SKIP_MARKERS.iter().any(|m| low_fp.contains(m));
    let has_entity = ENTITY_OR_TABLE_MARKERS.iter().any(|m| ctx.source.contains(m))
        || pf.edges.iter().any(|e| e.kind == RelationshipKind::PersistedIn);
    let cfg_driver = detect_ts_config_db_driver(&low_fp, &pf.language, ctx.source);

    let mut acc = FileDbSignalAcc::default();
    collect_declared_schemas_from_source(ctx.source, &mut acc.declared_schemas);

    let mut fn_spans: Vec<(u32, u32, String)> = Vec::new();
    collect_existing_query_and_fn_spans(pf, &mut acc, &mut fn_spans);

    walk_uast_for_db_signals(arena, root, ctx.source, &fn_spans, &mut acc);
    attach_file_db_signal_props(pf, cfg_driver, has_entity, &acc);

    if is_frontend_or_gen || acc.standalone_sqls.is_empty() {
        return;
    }
    emit_standalone_sql_queries(pf, fp, file_id, is_test, &acc);
}

fn collect_existing_query_and_fn_spans(
    pf: &ParsedFile,
    acc: &mut FileDbSignalAcc,
    fn_spans: &mut Vec<(u32, u32, String)>,
) {
    for n in &pf.nodes {
        let sl = n
            .prop("start_line")
            .or_else(|| n.prop("line"))
            .and_then(|v| v.as_u64())
            .unwrap_or(0) as u32;
        if n.kind == NodeKind::Query && sl > 0 {
            let extra_lines = n
                .prop("raw_sql")
                .and_then(|v| v.as_str())
                .map_or(1, |s| s.bytes().filter(|&b| b == b'\n').count() as u32 + 2);
            for ln in sl..=(sl + extra_lines) {
                acc.covered_query_lines.insert(ln);
            }
        } else if n.kind == NodeKind::Function && sl > 0 {
            let el = n
                .prop("end_line")
                .and_then(|v| v.as_u64())
                .unwrap_or(sl as u64) as u32;
            fn_spans.push((sl, el, n.id.clone()));
        }
    }
}

fn attach_file_db_signal_props(
    pf: &mut ParsedFile,
    cfg_driver: Option<&'static str>,
    has_entity: bool,
    acc: &FileDbSignalAcc,
) {
    if let Some(fnode) = pf.nodes.iter_mut().find(|n| n.kind == NodeKind::File) {
        if let Some(drv) = cfg_driver {
            fnode.set_prop("db_proj_driver", drv);
        }
        if has_entity {
            fnode.set_prop("db_has_entity", true);
        }
        if acc.has_sql_call {
            fnode.set_prop("db_has_sql_call", true);
        }
        if acc.has_sql_lit {
            fnode.set_prop("db_has_sql_lit", true);
        }
        if !acc.imports.is_empty() {
            fnode.set_prop("db_imports", serde_json::json!(acc.imports));
        }
        if !acc.declared_schemas.is_empty() {
            fnode.set_prop("db_declared_schemas", serde_json::json!(acc.declared_schemas));
        }
        if !acc.sql_schemas.is_empty() {
            fnode.set_prop("db_sql_schemas", serde_json::json!(acc.sql_schemas));
        }
    }
}

fn emit_standalone_sql_queries(
    pf: &mut ParsedFile,
    fp: &str,
    file_id: &str,
    is_test: bool,
    acc: &FileDbSignalAcc,
) {
    let mut seen_q_ids: rustc_hash::FxHashSet<String> = pf
        .nodes
        .iter()
        .filter(|n| n.kind == NodeKind::Query)
        .map(|n| n.id.clone())
        .collect();

    for (sl, enc_fn, sql_text) in &acc.standalone_sqls {
        if acc.covered_query_lines.contains(sl) {
            continue;
        }
        let Some(verb) = extract_leading_sql_verb(sql_text) else {
            continue;
        };
        let q_name = format!("{verb} Query");
        let q_id = ids::query_id(fp, &q_name);
        if seen_q_ids.insert(q_id.clone()) {
            let mut qn = ExtractedNode::new(&q_id, NodeKind::Query, &q_name)
                .with_path(fp)
                .with_file_path(fp)
                .with_prop("start_line", *sl)
                .with_prop("line", *sl)
                .with_prop("raw_sql", sql_text.as_str())
                .with_prop("is_standalone_sql", true);
            if is_test {
                qn = qn.with_prop("is_test", true);
            }
            pf.add_node(qn);
        }
        if let Some(fn_id) = enc_fn {
            pf.add_edge(ExtractedEdge::new(fn_id, &q_id, RelationshipKind::QueriesDb));
        } else {
            pf.add_edge(ExtractedEdge::new(file_id, &q_id, RelationshipKind::Contains));
        }
    }
}

fn walk_uast_for_db_signals(
    arena: &UastArena,
    node_id: NodeId,
    source: &str,
    fn_spans: &[(u32, u32, String)],
    acc: &mut FileDbSignalAcc,
) {
    let Some(node) = arena.get(node_id) else {
        return;
    };
    match &node.payload {
        NodePayload::ImportDeclaration {
            source: mod_path, ..
        } => {
            let raw_imp = unquote_uast_literal(mod_path.as_trimmed(source)).trim();
            if !raw_imp.is_empty()
                && !raw_imp.starts_with('.')
                && !acc.imports.iter().any(|x| x == raw_imp)
            {
                acc.imports.push(raw_imp.to_owned());
            }
        }
        NodePayload::CallExpression {
            callee, arguments, ..
        } => {
            let (call_sl, call_el) = node.span.line_range_1based();
            if acc.covered_query_lines.contains(&call_sl) {
                for ln in call_sl..=call_el {
                    acc.covered_query_lines.insert(ln);
                }
            }
            if !acc.has_sql_call
                && let Some(c) = extract_callee_text(arena, *callee, *arguments, source)
            {
                let short = c.rsplit(['.', ':']).next().unwrap_or(c).trim();
                if is_standard_sql_client_method(short) {
                    acc.has_sql_call = true;
                }
            }
        }
        NodePayload::Annotation { name, .. } => {
            if !acc.has_sql_call {
                let raw_ann = name.as_trimmed(source);
                let clean = raw_ann
                    .trim_start_matches('@')
                    .split('(')
                    .next()
                    .unwrap_or("")
                    .trim();
                let short = clean.rsplit('.').next().unwrap_or(clean);
                if is_standard_sql_client_method(short) {
                    acc.has_sql_call = true;
                }
            }
        }
        NodePayload::LiteralExpression {
            kind: LiteralSyntaxKind::String | LiteralSyntaxKind::RawString,
            ..
        } => {
            let raw = node.span.slice().as_trimmed(source);
            let is_full_quoted = raw.len() >= 2
                && ((raw.starts_with('\'') && raw.ends_with('\''))
                    || (raw.starts_with('"') && raw.ends_with('"'))
                    || (raw.starts_with('`') && raw.ends_with('`')));
            if !is_full_quoted {
                return;
            }
            let unq = unquote_uast_literal(raw);
            let cleaned = if raw.starts_with('`') && unq.contains("\\`") {
                std::borrow::Cow::Owned(unq.replace("\\`", "`"))
            } else {
                std::borrow::Cow::Borrowed(unq)
            };
            record_sql_literal_candidate(
                &cleaned,
                unq,
                node.span.start_pos_1based().0,
                raw.starts_with('`'),
                fn_spans,
                acc,
            );
            return;
        }
        NodePayload::SyntaxList { .. } => {
            let raw = node.span.slice().as_trimmed(source);
            if raw.len() > 14 && raw.starts_with('`') && raw.ends_with('`') {
                let inner = &raw[1..raw.len() - 1];
                let cleaned = if inner.contains("\\`") {
                    std::borrow::Cow::Owned(inner.replace("\\`", "`"))
                } else {
                    std::borrow::Cow::Borrowed(inner)
                };
                record_sql_literal_candidate(
                    &cleaned,
                    inner,
                    node.span.start_pos_1based().0,
                    true,
                    fn_spans,
                    acc,
                );
            }
        }
        _ => {}
    }

    let mut kids = Vec::new();
    arena.visit_direct_children(node_id, |c| kids.push(c));
    for c in kids {
        walk_uast_for_db_signals(arena, c, source, fn_spans, acc);
    }
}

fn record_sql_literal_candidate(
    unq: &str,
    raw_inner: &str,
    sl: u32,
    is_backtick_template: bool,
    fn_spans: &[(u32, u32, String)],
    acc: &mut FileDbSignalAcc,
) {
    if unq.len() >= 6 && unq.len() <= 16_384 && crate::looks_like_sql(unq) {
        let first_frag = if is_backtick_template {
            let pre_interp = raw_inner.split("${").next().unwrap_or(raw_inner);
            pre_interp.split('\\').next().unwrap_or(pre_interp)
        } else {
            unq
        };
        if first_frag.len() > 12 && first_frag.len() < 4096 {
            acc.has_sql_lit = true;
            if acc.sql_schemas.len() < 5 {
                extract_unquoted_sql_schema_candidates(first_frag, &mut acc.sql_schemas);
            }
        }
        if !acc.standalone_sqls.iter().any(|(line, _, _)| *line == sl) {
            let enc_fn = fn_spans
                .iter()
                .filter(|(s, e, _)| *s <= sl && sl <= *e)
                .min_by_key(|(s, e, _)| e.saturating_sub(*s))
                .map(|(_, _, id)| id.clone());
            acc.standalone_sqls.push((sl, enc_fn, unq.to_owned()));
        }
    }
}

fn extract_leading_sql_verb(sql: &str) -> Option<&'static str> {
    let mut s = sql.trim();
    loop {
        if let Some(rest) = s.strip_prefix("--") {
            s = rest.split_once('\n').map_or("", |(_, r)| r.trim_start());
        } else if let Some(rest) = s.strip_prefix("/*") {
            s = rest.split_once("*/").map_or("", |(_, r)| r.trim_start());
        } else {
            break;
        }
    }
    s = s.trim_start_matches(['(', ' ', '\t', '\r', '\n']);
    let tok_end = s
        .find(|c: char| !c.is_ascii_alphabetic())
        .unwrap_or(s.len());
    let tok = &s[..tok_end];
    "SELECT|INSERT|UPDATE|DELETE|WITH|MERGE|CREATE|ALTER|DROP|TRUNCATE"
        .split('|')
        .find(|v| v.eq_ignore_ascii_case(tok))
}

fn extract_unquoted_sql_schema_candidates(sql: &str, out: &mut Vec<String>) {
    let bytes = sql.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() && out.len() < 5 {
        if !bytes[i].is_ascii_alphabetic() {
            i += 1;
            continue;
        }
        let start = i;
        while i < bytes.len() && (bytes[i].is_ascii_alphabetic() || bytes[i] == b'_') {
            i += 1;
        }
        let word = &sql[start..i];
        if SQL_CLAUSE_PREPS.iter().any(|p| p.eq_ignore_ascii_case(word)) {
            while i < bytes.len() && bytes[i].is_ascii_whitespace() {
                i += 1;
            }
            if i < bytes.len() && (bytes[i].is_ascii_alphabetic() || bytes[i] == b'_') {
                let s_start = i;
                while i < bytes.len() && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
                    i += 1;
                }
                let schema = &sql[s_start..i];
                if i + 1 < bytes.len()
                    && bytes[i] == b'.'
                    && (bytes[i + 1].is_ascii_alphabetic() || bytes[i + 1] == b'_')
                    && schema.len() >= 3
                    && schema.len() <= 63
                    && !is_non_schema_qualifier(schema)
                    && !out.iter().any(|e| e.eq_ignore_ascii_case(schema))
                {
                    out.push(schema.to_owned());
                }
            }
        }
    }
}

fn collect_declared_schemas_from_source(source: &str, out: &mut Vec<String>) {
    for marker in ["schema:", "defaultSchema:"] {
        let mut rest = source;
        while let Some(idx) = rest.find(marker) {
            let after = rest[idx + marker.len()..].trim_start();
            rest = after;
            let Some(first) = after.chars().next() else {
                break;
            };
            let cand = if matches!(first, '\'' | '"' | '`') {
                let inner = &after[1..];
                inner.split(first).next().unwrap_or("").trim()
            } else if first.is_ascii_alphabetic() || first == '_' {
                let end = after
                    .find(|c: char| !(c.is_ascii_alphanumeric() || c == '_' || c == '.' || c == '-'))
                    .unwrap_or(after.len());
                after[..end].trim()
            } else {
                ""
            };
            if cand.len() >= 2
                && cand.len() <= 96
                && !matches!(cand, "true" | "false" | "null" | "undefined")
                && !out.iter().any(|e| e == cand)
            {
                out.push(cand.to_owned());
            }
        }
    }
}
