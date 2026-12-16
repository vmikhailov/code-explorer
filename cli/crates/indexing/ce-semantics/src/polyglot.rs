//! Pure UAST-only Layer 4 semantics bundles for Phase 3 templates and polyglot domains
//! (`ce-semantics/src/polyglot.rs` — zero `tree-sitter`):
//! - [`TemplateSemantics`]: `jinja`, `blade`, `twig`, `erb`, `gotemplate`, `js_template`
//! - [`ScientificSemantics`]: `r`, `julia`, `fortran`
//! - [`EnterpriseSemantics`]: `apex`, `delphi`
//! - [`Web3Semantics`]: `solidity`, `move`
//! - [`HdlSemantics`]: `verilog`, `vhdl`

use ce_ontology::{NodeKind, RelationshipKind, TargetRefKind};
use ce_parser_sdk::ParserId;
use ce_uast::{MemberSyntaxKind, NodeId, NodePayload, NodeRange, UastArena};
use rustc_hash::FxHashSet;

use crate::ast_common::{emit_external_service_call, emit_unresolved_external_service_call};
use crate::{
    ExtractedEdge, ExtractedNode, LanguageSemanticProfile, LanguageSemantics, ParsedFile,
    PlatformSemantics, SemanticFileContext, SemanticsRegistry, UastExtractOutput,
    extract_sql_table_ops, ids, normalize_http_route,
};

// ---------------------------------------------------------------------------
// Shared UAST annotation & edge helpers
// ---------------------------------------------------------------------------

fn ann_args_ci<'a>(
    arena: &'a UastArena,
    anns: NodeRange,
    src: &'a str,
    tag_lower: &str,
) -> Vec<Vec<&'a str>> {
    let mut out = Vec::new();
    for &aid in arena.children_of(anns) {
        let Some(an) = arena.get(aid) else { continue };
        let NodePayload::Annotation { name, arguments } = &an.payload else {
            continue;
        };
        if !arena.slice_trimmed(*name, src).eq_ignore_ascii_case(tag_lower) {
            continue;
        }
        let mut vals = Vec::new();
        for &arg_id in arena.children_of(*arguments) {
            let Some(arg_n) = arena.get(arg_id) else {
                continue;
            };
            match &arg_n.payload {
                NodePayload::LiteralExpression { value, .. } => {
                    vals.push(arena.slice_trimmed(*value, src));
                }
                NodePayload::Argument {
                    expression: Some(eid),
                    ..
                } => {
                    if let Some(en) = arena.get(*eid)
                        && let NodePayload::LiteralExpression { value, .. } = &en.payload
                    {
                        vals.push(arena.slice_trimmed(*value, src));
                    }
                }
                _ => {}
            }
        }
        out.push(vals);
    }
    out
}

fn has_ann_ci(arena: &UastArena, anns: NodeRange, src: &str, tag_lower: &str) -> bool {
    !ann_args_ci(arena, anns, src, tag_lower).is_empty()
}

fn add_edge_once(
    pf: &mut ParsedFile,
    seen: &mut FxHashSet<(String, String, RelationshipKind)>,
    from: &str,
    to: &str,
    kind: RelationshipKind,
) {
    if seen.insert((from.to_owned(), to.to_owned(), kind)) {
        pf.add_edge(ExtractedEdge::new(from, to, kind));
    }
}

fn emit_http_or_route_call(
    pf: &mut ParsedFile,
    file_path: &str,
    enclosing_id: &str,
    verb: &str,
    raw_url: &str,
    line: u32,
) {
    let url = raw_url.trim().trim_matches(['"', '\'']);
    if url.is_empty() {
        return;
    }
    if url.starts_with("http://") || url.starts_with("https://") {
        let _ = emit_external_service_call(pf, file_path, enclosing_id, "", verb, url, line);
    } else if url.starts_with('/') && !url.starts_with("//") {
        let _ = emit_unresolved_external_service_call(
            pf,
            file_path,
            enclosing_id,
            url,
            TargetRefKind::RelativeRoute,
            verb,
            line,
        );
    }
}

fn emit_sql_ops_for_query(
    pf: &mut ParsedFile,
    seen_nodes: &mut FxHashSet<String>,
    seen_edges: &mut FxHashSet<(String, String, RelationshipKind)>,
    file_path: &str,
    enclosing_id: &str,
    sql_text: &str,
    line: u32,
) {
    let ops = extract_sql_table_ops(sql_text);
    if ops.is_empty() {
        return;
    }
    for op in ops {
        let tbl_id = ids::table_id(&op.table_name);
        if seen_nodes.insert(tbl_id.clone()) {
            pf.add_node(
                ExtractedNode::new(&tbl_id, NodeKind::Table, &op.table_name)
                    .with_path(file_path)
                    .with_file_path(file_path)
                    .with_line_range(line, line),
            );
        }
        let rel = if op.is_write {
            RelationshipKind::WritesTo
        } else {
            RelationshipKind::ReadsFrom
        };
        add_edge_once(pf, seen_edges, enclosing_id, &tbl_id, rel);
    }
}

// ===========================================================================
// 1. Server-Side HTML Templates (`jinja`, `blade`, `twig`, `erb`, `gotemplate`, `js_template`)
// ===========================================================================

pub static TEMPLATE_SEMANTIC_PROFILE: LanguageSemanticProfile = LanguageSemanticProfile {
    is_code_language: true,
    ..LanguageSemanticProfile::EMPTY
};

/// Registers Layer 4 semantics for all 6 server-side HTML template engines.
#[derive(Debug, Default, Clone, Copy)]
pub struct TemplateSemantics;

impl PlatformSemantics for TemplateSemantics {
    fn name(&self) -> &'static str {
        "templates"
    }

    fn register(&self, registry: &mut SemanticsRegistry) {
        for pid in [
            ParserId("jinja"),
            ParserId("blade"),
            ParserId("twig"),
            ParserId("erb"),
            ParserId("gotemplate"),
            ParserId("js_template"),
        ] {
            registry.register(TemplateLangSemantics(pid));
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct TemplateLangSemantics(pub ParserId);

impl LanguageSemantics for TemplateLangSemantics {
    fn parser_id(&self) -> ParserId {
        self.0
    }

    fn semantic_profile(&self) -> &'static LanguageSemanticProfile {
        &TEMPLATE_SEMANTIC_PROFILE
    }

    fn requires_live_uast(&self) -> bool {
        true
    }

    fn apply_uast_semantics<'a>(
        &self,
        _arena: &UastArena,
        _root: NodeId,
        ctx: &SemanticFileContext<'a>,
        out: &mut UastExtractOutput<'a>,
    ) {
        let calls = out.semantics.calls.clone();
        for call in &calls {
            let recv_low = call.receiver.to_ascii_lowercase();
            let meth_low = call.method.to_ascii_lowercase();
            if (recv_low == "http" || recv_low == "axios" || recv_low == "$http")
                && matches!(
                    meth_low.as_str(),
                    "get" | "post" | "put" | "delete" | "patch" | "head" | "options"
                )
            {
                if let Some(url) = call.args.first().and_then(|a| a.string_value.as_deref()) {
                    emit_http_or_route_call(
                        &mut out.parsed,
                        ctx.file_path,
                        &call.enclosing_id,
                        &meth_low,
                        url,
                        call.line,
                    );
                }
            } else if meth_low == "fetch"
                && let Some(url) = call.args.first().and_then(|a| a.string_value.as_deref())
            {
                emit_http_or_route_call(
                    &mut out.parsed,
                    ctx.file_path,
                    &call.enclosing_id,
                    "GET",
                    url,
                    call.line,
                );
            }
        }
    }
}

// ===========================================================================
// 2. Scientific & Data (`r`, `julia`, `fortran`)
// ===========================================================================

pub static R_SEMANTIC_PROFILE: LanguageSemanticProfile = LanguageSemanticProfile {
    is_code_language: true,
    relative_import_suffixes: &[".r", ".R"],
    ..LanguageSemanticProfile::EMPTY
};

pub static JULIA_SEMANTIC_PROFILE: LanguageSemanticProfile = LanguageSemanticProfile {
    is_code_language: true,
    relative_import_suffixes: &[".jl"],
    ..LanguageSemanticProfile::EMPTY
};

pub static FORTRAN_SEMANTIC_PROFILE: LanguageSemanticProfile = LanguageSemanticProfile {
    is_code_language: true,
    relative_import_suffixes: &[".f90", ".f95", ".f03", ".f08", ".f"],
    ..LanguageSemanticProfile::EMPTY
};

/// Registers Layer 4 semantics for R, Julia, and Fortran (`ce-parser-scientific`).
#[derive(Debug, Default, Clone, Copy)]
pub struct ScientificSemantics;

impl PlatformSemantics for ScientificSemantics {
    fn name(&self) -> &'static str {
        "scientific"
    }

    fn register(&self, registry: &mut SemanticsRegistry) {
        registry.register(RLangSemantics);
        registry.register(JuliaLangSemantics);
        registry.register(FortranLangSemantics);
    }
}

#[derive(Debug, Default, Clone, Copy)]
pub struct RLangSemantics;

impl LanguageSemantics for RLangSemantics {
    fn parser_id(&self) -> ParserId {
        ParserId("r")
    }

    fn semantic_profile(&self) -> &'static LanguageSemanticProfile {
        &R_SEMANTIC_PROFILE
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
        let src = ctx.source;
        let project_name = ctx.project_name.unwrap_or(ctx.file_path);
        let mut seen_nodes: FxHashSet<String> =
            out.parsed.nodes.iter().map(|n| n.id.clone()).collect();
        let mut seen_edges: FxHashSet<(String, String, RelationshipKind)> = out
            .parsed
            .edges
            .iter()
            .map(|e| (e.from_id.clone(), e.to_id.clone(), e.kind))
            .collect();

        // 1. Plumber API annotations: `#* @get /api/orders`, `#* @post /api/orders`
        arena.walk_preorder_pruning(root, |id| {
            let Some(node) = arena.get(id) else {
                return false;
            };
            if let NodePayload::FunctionDeclaration {
                name, annotations, ..
            } = &node.payload
            {
                let fname = arena.slice_trimmed(*name, src);
                let (sl, _) = node.span.line_range_1based();
                let fn_id = if fname.is_empty() {
                    ctx.file_id()
                } else {
                    ids::function_id(ctx.file_path, fname)
                };
                for verb in ["get", "post", "put", "delete", "patch", "head", "options"] {
                    for args in ann_args_ci(arena, *annotations, src, verb) {
                        if let Some(&route) = args.first()
                            && route.starts_with('/')
                        {
                            let norm = normalize_http_route("", route);
                            let method = verb.to_ascii_uppercase();
                            let ep_id = ids::endpoint_id(project_name, &method, &norm);
                            if seen_nodes.insert(ep_id.clone()) {
                                out.parsed.add_node(
                                    ExtractedNode::new(
                                        &ep_id,
                                        NodeKind::Endpoint,
                                        format!("{method} {norm}"),
                                    )
                                    .with_path(ctx.file_path)
                                    .with_file_path(ctx.file_path)
                                    .with_language("r")
                                    .with_line_range(sl, sl)
                                    .with_prop("http_method", method.as_str())
                                    .with_prop("route", norm.as_str()),
                                );
                            }
                            add_edge_once(
                                &mut out.parsed,
                                &mut seen_edges,
                                &fn_id,
                                &ep_id,
                                RelationshipKind::Exposes,
                            );
                        }
                    }
                }
            }
            true
        });

        // 2. Outbound HTTP (`httr::GET`, `httr2::request`, `curl`) and DBI SQL/table calls
        let calls = out.semantics.calls.clone();
        for call in &calls {
            let recv_low = call.receiver.to_ascii_lowercase();
            let meth_low = call.method.to_ascii_lowercase();

            if (recv_low == "httr" || recv_low == "httr2" || recv_low.is_empty())
                && matches!(
                    meth_low.as_str(),
                    "get" | "post" | "put" | "delete" | "patch" | "request"
                )
                && let Some(url) = call.args.first().and_then(|a| a.string_value.as_deref())
            {
                let verb = if meth_low == "request" {
                    "GET"
                } else {
                    &meth_low
                };
                emit_http_or_route_call(
                    &mut out.parsed,
                    ctx.file_path,
                    &call.enclosing_id,
                    verb,
                    url,
                    call.line,
                );
            } else if matches!(
                meth_low.as_str(),
                "dbgetquery" | "dbsendquery" | "dbexecute" | "dbsendstatement"
            ) {
                for arg in &call.args {
                    if let Some(sql) = arg.string_value.as_deref() {
                        emit_sql_ops_for_query(
                            &mut out.parsed,
                            &mut seen_nodes,
                            &mut seen_edges,
                            ctx.file_path,
                            &call.enclosing_id,
                            sql,
                            call.line,
                        );
                    }
                }
            } else if matches!(meth_low.as_str(), "dbreadtable" | "dbwritetable" | "tbl")
                && let Some(tbl) = call.args.iter().find_map(|a| a.string_value.as_deref())
            {
                let clean = tbl.trim().trim_matches(['"', '\'']);
                if !clean.is_empty() && !clean.contains(' ') {
                    let tbl_id = ids::table_id(clean);
                    if seen_nodes.insert(tbl_id.clone()) {
                        out.parsed.add_node(
                            ExtractedNode::new(&tbl_id, NodeKind::Table, clean)
                                .with_path(ctx.file_path)
                                .with_file_path(ctx.file_path)
                                .with_line_range(call.line, call.line),
                        );
                    }
                    let rel = if meth_low == "dbwritetable" {
                        RelationshipKind::WritesTo
                    } else {
                        RelationshipKind::ReadsFrom
                    };
                    add_edge_once(
                        &mut out.parsed,
                        &mut seen_edges,
                        &call.enclosing_id,
                        &tbl_id,
                        rel,
                    );
                }
            }
        }
    }
}

#[derive(Debug, Default, Clone, Copy)]
pub struct JuliaLangSemantics;

impl LanguageSemantics for JuliaLangSemantics {
    fn parser_id(&self) -> ParserId {
        ParserId("julia")
    }

    fn semantic_profile(&self) -> &'static LanguageSemanticProfile {
        &JULIA_SEMANTIC_PROFILE
    }

    fn requires_live_uast(&self) -> bool {
        true
    }

    fn apply_uast_semantics<'a>(
        &self,
        _arena: &UastArena,
        _root: NodeId,
        ctx: &SemanticFileContext<'a>,
        out: &mut UastExtractOutput<'a>,
    ) {
        let project_name = ctx.project_name.unwrap_or(ctx.file_path);
        let mut seen_nodes: FxHashSet<String> =
            out.parsed.nodes.iter().map(|n| n.id.clone()).collect();
        let mut seen_edges: FxHashSet<(String, String, RelationshipKind)> = out
            .parsed
            .edges
            .iter()
            .map(|e| (e.from_id.clone(), e.to_id.clone(), e.kind))
            .collect();

        let calls = out.semantics.calls.clone();
        for call in &calls {
            let recv_low = call.receiver.to_ascii_lowercase();
            let meth_low = call.method.to_ascii_lowercase();

            // `HTTP.get("https://...")`, `HTTP.post(...)`
            if recv_low == "http"
                && matches!(
                    meth_low.as_str(),
                    "get" | "post" | "put" | "delete" | "patch" | "request"
                )
                && let Some(url) = call.args.iter().find_map(|a| a.string_value.as_deref())
            {
                let verb = if meth_low == "request" {
                    "GET"
                } else {
                    &meth_low
                };
                emit_http_or_route_call(
                    &mut out.parsed,
                    ctx.file_path,
                    &call.enclosing_id,
                    verb,
                    url,
                    call.line,
                );
            } else if meth_low == "route"
                && let Some(route) = call.args.first().and_then(|a| a.string_value.as_deref())
                && route.starts_with('/')
            {
                // Genie.jl `route("/api/predict", method = POST)`
                let norm = normalize_http_route("", route);
                let ep_id = ids::endpoint_id(project_name, "ANY", &norm);
                if seen_nodes.insert(ep_id.clone()) {
                    out.parsed.add_node(
                        ExtractedNode::new(&ep_id, NodeKind::Endpoint, format!("ANY {norm}"))
                            .with_path(ctx.file_path)
                            .with_file_path(ctx.file_path)
                            .with_language("julia")
                            .with_line_range(call.line, call.line)
                            .with_prop("http_method", "ANY")
                            .with_prop("route", norm.as_str()),
                    );
                }
                add_edge_once(
                    &mut out.parsed,
                    &mut seen_edges,
                    &call.enclosing_id,
                    &ep_id,
                    RelationshipKind::Exposes,
                );
            } else if matches!(meth_low.as_str(), "execute" | "query")
                && matches!(
                    recv_low.as_str(),
                    "libpq" | "dbinterface" | "sqlite" | "mysql" | "duckdb" | "db" | "conn"
                )
            {
                for arg in &call.args {
                    if let Some(sql) = arg.string_value.as_deref() {
                        emit_sql_ops_for_query(
                            &mut out.parsed,
                            &mut seen_nodes,
                            &mut seen_edges,
                            ctx.file_path,
                            &call.enclosing_id,
                            sql,
                            call.line,
                        );
                    }
                }
            }
        }
    }
}

#[derive(Debug, Default, Clone, Copy)]
pub struct FortranLangSemantics;

impl LanguageSemantics for FortranLangSemantics {
    fn parser_id(&self) -> ParserId {
        ParserId("fortran")
    }

    fn semantic_profile(&self) -> &'static LanguageSemanticProfile {
        &FORTRAN_SEMANTIC_PROFILE
    }
}

// ===========================================================================
// 3. Enterprise (`apex`, `delphi`)
// ===========================================================================

pub static APEX_SEMANTIC_PROFILE: LanguageSemanticProfile = LanguageSemanticProfile {
    is_code_language: true,
    relative_import_suffixes: &[".cls", ".trigger"],
    test_annotations: &["IsTest", "TestSetup"],
    ..LanguageSemanticProfile::EMPTY
};

pub static DELPHI_SEMANTIC_PROFILE: LanguageSemanticProfile = LanguageSemanticProfile {
    is_code_language: true,
    relative_import_suffixes: &[".pas"],
    ..LanguageSemanticProfile::EMPTY
};

/// Registers Layer 4 semantics for Salesforce Apex and Delphi (`ce-parser-enterprise`).
#[derive(Debug, Default, Clone, Copy)]
pub struct EnterpriseSemantics;

impl PlatformSemantics for EnterpriseSemantics {
    fn name(&self) -> &'static str {
        "enterprise"
    }

    fn register(&self, registry: &mut SemanticsRegistry) {
        registry.register(ApexLangSemantics);
        registry.register(DelphiLangSemantics);
    }
}

#[derive(Debug, Default, Clone, Copy)]
pub struct ApexLangSemantics;

impl LanguageSemantics for ApexLangSemantics {
    fn parser_id(&self) -> ParserId {
        ParserId("apex")
    }

    fn semantic_profile(&self) -> &'static LanguageSemanticProfile {
        &APEX_SEMANTIC_PROFILE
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
        let src = ctx.source;
        let project_name = ctx.project_name.unwrap_or(ctx.file_path);
        let mut seen_nodes: FxHashSet<String> =
            out.parsed.nodes.iter().map(|n| n.id.clone()).collect();
        let mut seen_edges: FxHashSet<(String, String, RelationshipKind)> = out
            .parsed
            .edges
            .iter()
            .map(|e| (e.from_id.clone(), e.to_id.clone(), e.kind))
            .collect();

        // 1. `@RestResource(urlMapping=...)` + `@HttpGet`/`@HttpPost`.. + `apex:trigger(SObject)`
        arena.walk_preorder_pruning(root, |id| {
            let Some(node) = arena.get(id) else {
                return false;
            };
            if let NodePayload::TypeDeclaration {
                name,
                annotations,
                members,
                ..
            } = &node.payload
            {
                let tname = arena.slice_trimmed(*name, src);
                let (sl, el) = node.span.line_range_1based();
                let type_id = ids::type_id(ctx.file_path, tname);

                // Salesforce Trigger -> EntryPoint + Table(SObject)
                for targs in ann_args_ci(arena, *annotations, src, "apex:trigger") {
                    if let Some(&sobject) = targs.first()
                        && !sobject.is_empty()
                    {
                        let ep_id = ids::entrypoint_id(project_name, "apex_trigger", tname);
                        if seen_nodes.insert(ep_id.clone()) {
                            out.parsed.add_node(
                                ExtractedNode::new(&ep_id, NodeKind::EntryPoint, tname)
                                    .with_path(ctx.file_path)
                                    .with_file_path(ctx.file_path)
                                    .with_language("apex")
                                    .with_line_range(sl, el)
                                    .with_prop("sobject", sobject),
                            );
                        }
                        add_edge_once(
                            &mut out.parsed,
                            &mut seen_edges,
                            &ep_id,
                            &type_id,
                            RelationshipKind::Calls,
                        );
                        let tbl_id = ids::table_id(sobject);
                        if seen_nodes.insert(tbl_id.clone()) {
                            out.parsed.add_node(
                                ExtractedNode::new(&tbl_id, NodeKind::Table, sobject)
                                    .with_path(ctx.file_path)
                                    .with_file_path(ctx.file_path)
                                    .with_line_range(sl, sl),
                            );
                        }
                        add_edge_once(
                            &mut out.parsed,
                            &mut seen_edges,
                            &type_id,
                            &tbl_id,
                            RelationshipKind::ReadsFrom,
                        );
                    }
                }

                // `@RestResource(urlMapping='/orders/*')`
                let base_route = ann_args_ci(arena, *annotations, src, "restresource")
                    .first()
                    .and_then(|a| a.first().copied())
                    .unwrap_or("");
                if !base_route.is_empty() {
                    let norm = normalize_http_route("", base_route);
                    for &mid in arena.children_of(*members) {
                        let Some(mn) = arena.get(mid) else { continue };
                        let NodePayload::FunctionDeclaration {
                            name: mname,
                            annotations: manns,
                            ..
                        } = &mn.payload
                        else {
                            continue;
                        };
                        let mname_s = arena.slice_trimmed(*mname, src);
                        let (msl, _) = mn.span.line_range_1based();
                        let fn_id = ids::function_id(ctx.file_path, &format!("{tname}.{mname_s}"));
                        for (tag, verb) in [
                            ("httpget", "GET"),
                            ("httppost", "POST"),
                            ("httpput", "PUT"),
                            ("httpdelete", "DELETE"),
                            ("httppatch", "PATCH"),
                        ] {
                            if has_ann_ci(arena, *manns, src, tag) {
                                let ep_id = ids::endpoint_id(project_name, verb, &norm);
                                if seen_nodes.insert(ep_id.clone()) {
                                    out.parsed.add_node(
                                        ExtractedNode::new(
                                            &ep_id,
                                            NodeKind::Endpoint,
                                            format!("{verb} {norm}"),
                                        )
                                        .with_path(ctx.file_path)
                                        .with_file_path(ctx.file_path)
                                        .with_language("apex")
                                        .with_line_range(msl, msl)
                                        .with_prop("http_method", verb)
                                        .with_prop("route", norm.as_str()),
                                    );
                                }
                                add_edge_once(
                                    &mut out.parsed,
                                    &mut seen_edges,
                                    &fn_id,
                                    &ep_id,
                                    RelationshipKind::Exposes,
                                );
                            }
                        }
                    }
                }
            }
            true
        });

        // 2. Call-site semantics: `HttpRequest.setEndpoint`, `Database.query`, `EventBus.publish`
        let calls = out.semantics.calls.clone();
        for call in &calls {
            let recv_low = call.receiver.to_ascii_lowercase();
            let meth_low = call.method.to_ascii_lowercase();

            if meth_low == "setendpoint"
                && let Some(url) = call.args.first().and_then(|a| a.string_value.as_deref())
            {
                emit_http_or_route_call(
                    &mut out.parsed,
                    ctx.file_path,
                    &call.enclosing_id,
                    "POST",
                    url,
                    call.line,
                );
            } else if recv_low == "database" && meth_low == "query" {
                if let Some(sql) = call.args.first().and_then(|a| a.string_value.as_deref()) {
                    emit_sql_ops_for_query(
                        &mut out.parsed,
                        &mut seen_nodes,
                        &mut seen_edges,
                        ctx.file_path,
                        &call.enclosing_id,
                        sql,
                        call.line,
                    );
                }
            } else if recv_low == "eventbus" && meth_low == "publish" {
                let topic_name = call
                    .args
                    .first()
                    .and_then(|a| a.string_value.as_deref())
                    .or_else(|| call.args.first().map(|a| a.raw))
                    .unwrap_or("PlatformEvent");
                let top_id = ids::topic_id("salesforce", topic_name);
                if seen_nodes.insert(top_id.clone()) {
                    out.parsed.add_node(
                        ExtractedNode::new(&top_id, NodeKind::Topic, topic_name)
                            .with_path(ctx.file_path)
                            .with_file_path(ctx.file_path)
                            .with_language("apex")
                            .with_line_range(call.line, call.line)
                            .with_prop("broker", "salesforce"),
                    );
                }
                add_edge_once(
                    &mut out.parsed,
                    &mut seen_edges,
                    &call.enclosing_id,
                    &top_id,
                    RelationshipKind::PublishesTo,
                );
            }
        }
    }
}

#[derive(Debug, Default, Clone, Copy)]
pub struct DelphiLangSemantics;

impl LanguageSemantics for DelphiLangSemantics {
    fn parser_id(&self) -> ParserId {
        ParserId("delphi")
    }

    fn semantic_profile(&self) -> &'static LanguageSemanticProfile {
        &DELPHI_SEMANTIC_PROFILE
    }

    fn requires_live_uast(&self) -> bool {
        true
    }

    fn apply_uast_semantics<'a>(
        &self,
        _arena: &UastArena,
        _root: NodeId,
        ctx: &SemanticFileContext<'a>,
        out: &mut UastExtractOutput<'a>,
    ) {
        let calls = out.semantics.calls.clone();
        for call in &calls {
            let recv_low = call.receiver.to_ascii_lowercase();
            let meth_low = call.method.to_ascii_lowercase();
            if (recv_low.contains("http") || recv_low.contains("rest"))
                && matches!(
                    meth_low.as_str(),
                    "get" | "post" | "put" | "delete" | "patch"
                )
                && let Some(url) = call.args.first().and_then(|a| a.string_value.as_deref())
            {
                emit_http_or_route_call(
                    &mut out.parsed,
                    ctx.file_path,
                    &call.enclosing_id,
                    &meth_low,
                    url,
                    call.line,
                );
            }
        }
    }
}

// ===========================================================================
// 4. Web3 Smart Contracts (`solidity`, `move`)
// ===========================================================================

pub static SOLIDITY_SEMANTIC_PROFILE: LanguageSemanticProfile = LanguageSemanticProfile {
    is_code_language: true,
    relative_import_suffixes: &[".sol"],
    ..LanguageSemanticProfile::EMPTY
};

pub static MOVE_SEMANTIC_PROFILE: LanguageSemanticProfile = LanguageSemanticProfile {
    is_code_language: true,
    relative_import_suffixes: &[".move"],
    ..LanguageSemanticProfile::EMPTY
};

/// Registers Layer 4 semantics for Solidity and Move (`ce-parser-web3`).
#[derive(Debug, Default, Clone, Copy)]
pub struct Web3Semantics;

impl PlatformSemantics for Web3Semantics {
    fn name(&self) -> &'static str {
        "web3"
    }

    fn register(&self, registry: &mut SemanticsRegistry) {
        registry.register(SolidityLangSemantics);
        registry.register(MoveLangSemantics);
    }
}

#[derive(Debug, Default, Clone, Copy)]
pub struct SolidityLangSemantics;

impl LanguageSemantics for SolidityLangSemantics {
    fn parser_id(&self) -> ParserId {
        ParserId("solidity")
    }

    fn semantic_profile(&self) -> &'static LanguageSemanticProfile {
        &SOLIDITY_SEMANTIC_PROFILE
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
        let src = ctx.source;
        let project_name = ctx.project_name.unwrap_or(ctx.file_path);
        let mut seen_nodes: FxHashSet<String> =
            out.parsed.nodes.iter().map(|n| n.id.clone()).collect();
        let mut seen_edges: FxHashSet<(String, String, RelationshipKind)> = out
            .parsed
            .edges
            .iter()
            .map(|e| (e.from_id.clone(), e.to_id.clone(), e.kind))
            .collect();

        arena.walk_preorder_pruning(root, |id| {
            let Some(node) = arena.get(id) else {
                return false;
            };
            if let NodePayload::TypeDeclaration { name, members, .. } = &node.payload {
                let cname = arena.slice_trimmed(*name, src);
                for &mid in arena.children_of(*members) {
                    let Some(mn) = arena.get(mid) else { continue };
                    let (msl, _) = mn.span.line_range_1based();
                    match &mn.payload {
                        NodePayload::FunctionDeclaration {
                            name: fname,
                            annotations,
                            ..
                        } => {
                            if has_ann_ci(arena, *annotations, src, "sol:external") {
                                let fn_name = arena.slice_trimmed(*fname, src);
                                let route = format!("/{cname}/{fn_name}");
                                let ep_id = ids::endpoint_id(project_name, "RPC", &route);
                                if seen_nodes.insert(ep_id.clone()) {
                                    out.parsed.add_node(
                                        ExtractedNode::new(
                                            &ep_id,
                                            NodeKind::Endpoint,
                                            format!("RPC {route}"),
                                        )
                                        .with_path(ctx.file_path)
                                        .with_file_path(ctx.file_path)
                                        .with_language("solidity")
                                        .with_line_range(msl, msl)
                                        .with_prop("protocol", "RPC")
                                        .with_prop("http_method", "RPC")
                                        .with_prop("route", route.as_str()),
                                    );
                                }
                                let fn_id =
                                    ids::function_id(ctx.file_path, &format!("{cname}.{fn_name}"));
                                add_edge_once(
                                    &mut out.parsed,
                                    &mut seen_edges,
                                    &fn_id,
                                    &ep_id,
                                    RelationshipKind::Exposes,
                                );
                            }
                        }
                        NodePayload::MemberDeclaration {
                            kind: MemberSyntaxKind::Event,
                            name: ev_name,
                            ..
                        } => {
                            let ev = arena.slice_trimmed(*ev_name, src);
                            let topic_name = format!("{cname}.{ev}");
                            let top_id = ids::topic_id("evm", &topic_name);
                            if seen_nodes.insert(top_id.clone()) {
                                out.parsed.add_node(
                                    ExtractedNode::new(&top_id, NodeKind::Topic, &topic_name)
                                        .with_path(ctx.file_path)
                                        .with_file_path(ctx.file_path)
                                        .with_language("solidity")
                                        .with_line_range(msl, msl)
                                        .with_prop("broker", "evm"),
                                );
                            }
                            let type_id = ids::type_id(ctx.file_path, cname);
                            add_edge_once(
                                &mut out.parsed,
                                &mut seen_edges,
                                &type_id,
                                &top_id,
                                RelationshipKind::PublishesTo,
                            );
                        }
                        _ => {}
                    }
                }
            }
            true
        });
    }
}

#[derive(Debug, Default, Clone, Copy)]
pub struct MoveLangSemantics;

impl LanguageSemantics for MoveLangSemantics {
    fn parser_id(&self) -> ParserId {
        ParserId("move")
    }

    fn semantic_profile(&self) -> &'static LanguageSemanticProfile {
        &MOVE_SEMANTIC_PROFILE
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
        let src = ctx.source;
        let project_name = ctx.project_name.unwrap_or(ctx.file_path);
        let mut seen_nodes: FxHashSet<String> =
            out.parsed.nodes.iter().map(|n| n.id.clone()).collect();
        let mut seen_edges: FxHashSet<(String, String, RelationshipKind)> = out
            .parsed
            .edges
            .iter()
            .map(|e| (e.from_id.clone(), e.to_id.clone(), e.kind))
            .collect();

        let mut mod_name = String::new();
        arena.walk_preorder_pruning(root, |id| {
            let Some(node) = arena.get(id) else {
                return false;
            };
            match &node.payload {
                NodePayload::NamespaceDeclaration { name, .. } => {
                    mod_name = arena.slice_trimmed(*name, src).to_owned();
                }
                NodePayload::FunctionDeclaration {
                    name, annotations, ..
                } if has_ann_ci(arena, *annotations, src, "move:entry") => {
                    let fn_name = arena.slice_trimmed(*name, src);
                    let (sl, _) = node.span.line_range_1based();
                    let prefix = if mod_name.is_empty() {
                        "move"
                    } else {
                        mod_name.as_str()
                    };
                    let route = format!("/{prefix}/{fn_name}");
                    let ep_id = ids::endpoint_id(project_name, "RPC", &route);
                    if seen_nodes.insert(ep_id.clone()) {
                        out.parsed.add_node(
                            ExtractedNode::new(&ep_id, NodeKind::Endpoint, format!("RPC {route}"))
                                .with_path(ctx.file_path)
                                .with_file_path(ctx.file_path)
                                .with_language("move")
                                .with_line_range(sl, sl)
                                .with_prop("protocol", "RPC")
                                .with_prop("http_method", "RPC")
                                .with_prop("route", route.as_str()),
                        );
                    }
                    let fn_id = ids::function_id(ctx.file_path, fn_name);
                    add_edge_once(
                        &mut out.parsed,
                        &mut seen_edges,
                        &fn_id,
                        &ep_id,
                        RelationshipKind::Exposes,
                    );
                }
                _ => {}
            }
            true
        });
    }
}

// ===========================================================================
// 5. Hardware HDL (`verilog`, `vhdl`)
// ===========================================================================

pub static VERILOG_SEMANTIC_PROFILE: LanguageSemanticProfile = LanguageSemanticProfile {
    is_code_language: true,
    relative_import_suffixes: &[".sv", ".v", ".svh", ".vh"],
    ..LanguageSemanticProfile::EMPTY
};

pub static VHDL_SEMANTIC_PROFILE: LanguageSemanticProfile = LanguageSemanticProfile {
    is_code_language: true,
    relative_import_suffixes: &[".vhd", ".vhdl"],
    ..LanguageSemanticProfile::EMPTY
};

/// Registers Layer 4 semantics for SystemVerilog/Verilog and VHDL (`ce-parser-hdl`).
#[derive(Debug, Default, Clone, Copy)]
pub struct HdlSemantics;

impl PlatformSemantics for HdlSemantics {
    fn name(&self) -> &'static str {
        "hdl"
    }

    fn register(&self, registry: &mut SemanticsRegistry) {
        registry.register(VerilogLangSemantics);
        registry.register(VhdlLangSemantics);
    }
}

#[derive(Debug, Default, Clone, Copy)]
pub struct VerilogLangSemantics;

impl LanguageSemantics for VerilogLangSemantics {
    fn parser_id(&self) -> ParserId {
        ParserId("verilog")
    }

    fn semantic_profile(&self) -> &'static LanguageSemanticProfile {
        &VERILOG_SEMANTIC_PROFILE
    }
}

#[derive(Debug, Default, Clone, Copy)]
pub struct VhdlLangSemantics;

impl LanguageSemantics for VhdlLangSemantics {
    fn parser_id(&self) -> ParserId {
        ParserId("vhdl")
    }

    fn semantic_profile(&self) -> &'static LanguageSemanticProfile {
        &VHDL_SEMANTIC_PROFILE
    }
}
