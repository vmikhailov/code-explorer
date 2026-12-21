//! Pure-Rust UAST ColdFusion / CFML file parser (`.cfm`, `.cfc`, `.cfml`).
//!
//! Supports `<cfcomponent>` / CFScript `component {}`, `<cffunction>` / CFScript `function`,
//! `<cfquery>` / `queryExecute`, `<cfhttp>`, `<cfinclude>`, `createObject`, and `<cfinvoke>`.
//! Zero `std::fs`, zero `ce-ontology`, zero `tree_sitter`.

use std::collections::HashSet;
use std::sync::LazyLock;

use ce_parser_sdk::{
    FileParser, ParseContext, ParseResult, ParserId, is_test_file_path, subslice_offset,
};
use ce_uast::{
    CallSyntaxKind, CallValueSemantics, FunctionSyntaxKind, LiteralSyntaxKind, NodeId, NodePayload,
    NodeRange, SourceSlice, SqlOperationKind, SyntaxModifiers, TextSpan, TypeRefKind,
    TypeSyntaxKind, UastArena,
};
use regex::Regex;

pub const ID: ParserId = ParserId("coldfusion");

static CF_COMPONENT_TAG_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?is)<cfcomponent\b([^>]*)>"#).expect("valid cfcomponent tag regex")
});
static CF_COMPONENT_SCRIPT_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?im)^\s*component\b([^{]*)\{"#).expect("valid cfcomponent script regex")
});
static CF_EXTENDS_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?i)\bextends\s*=\s*["']([^"']+)["']"#).expect("valid cf extends regex")
});
static CF_FUNCTION_TAG_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?is)<cffunction\b([^>]*)>"#).expect("valid cffunction tag regex")
});
static CF_FUNCTION_SCRIPT_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r#"(?im)^\s*(?:(public|private|remote|package)\s+)?(?:[A-Za-z0-9_.]+\s+)?function\s+([A-Za-z_][A-Za-z0-9_]*)\s*\("#,
    )
    .expect("valid cffunction script regex")
});
static CF_QUERY_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?is)<cfquery\b([^>]*)>(.*?)</cfquery>"#).expect("valid cfquery regex")
});
static CF_QUERY_EXEC_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?is)\bqueryExecute\s*\(\s*(?:'([^']+)'|"([^"]+)")"#)
        .expect("valid queryExecute regex")
});
static CF_NAME_ATTR_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?i)\bname\s*=\s*["']([^"']+)["']"#).expect("valid cf name attr regex")
});
static CF_ACCESS_ATTR_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?i)\baccess\s*=\s*["']([^"']+)["']"#).expect("valid cf access attr regex")
});
static CF_DATASOURCE_ATTR_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?i)\bdatasource\s*=\s*["']?([^"'>\s]+)["']?"#)
        .expect("valid cf datasource attr regex")
});
static CF_DBTYPE_QUERY_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?i)\bdbtype\s*=\s*["']query["']"#).expect("valid cf dbtype query regex")
});
static CF_HTTP_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"(?is)<cfhttp\b([^>]*)>"#).expect("valid cfhttp regex"));
static CF_URL_ATTR_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?i)\burl\s*=\s*["']([^"']+)["']"#).expect("valid cf url attr regex")
});
static CF_METHOD_ATTR_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?i)\bmethod\s*=\s*["']([^"']+)["']"#).expect("valid cf method attr regex")
});
static CF_INCLUDE_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?is)<cfinclude\b[^>]*\btemplate\s*=\s*["']([^"']+)["']"#)
        .expect("valid cfinclude regex")
});
static CF_FORM_ACTION_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?is)<form\b[^>]*\baction\s*=\s*["']([^"']+)["']"#)
        .expect("valid form action regex")
});
static CF_LOCATION_URL_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?is)<cflocation\b[^>]*\burl\s*=\s*["']([^"']+)["']"#)
        .expect("valid cflocation url regex")
});
static CF_CREATE_OBJECT_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?i)\bcreateObject\s*\(\s*["']([^"']+)["']\s*,\s*["']([^"']+)["']"#)
        .expect("valid createObject regex")
});
static CF_INVOKE_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"(?is)<cfinvoke\b([^>]*)>"#).expect("valid cfinvoke regex"));
static CF_COMPONENT_ATTR_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?i)\bcomponent\s*=\s*["']([^"']+)["']"#).expect("valid cf component attr regex")
});
static CF_STOREDPROC_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?is)<cfstoredproc\b([^>]*)>"#).expect("valid cfstoredproc regex")
});
static CF_PROC_ATTR_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?i)\bprocedure\s*=\s*["']([^"']+)["']"#).expect("valid cf procedure attr regex")
});
static CF_QE_DATASOURCE_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?i)\bdatasource\s*[:=]\s*["']([^"']+)["']"#)
        .expect("valid queryExecute datasource regex")
});

#[derive(Debug, Default, Clone, Copy)]
pub struct ColdfusionParser;

impl FileParser for ColdfusionParser {
    #[inline]
    fn id(&self) -> ParserId {
        ID
    }

    #[inline]
    fn extensions(&self) -> &'static [&'static str] {
        &["cfm", "cfc", "cfml"]
    }

    #[inline]
    fn supports_live_uast_hooks(&self) -> bool {
        true
    }

    #[inline]
    fn is_callable_language(&self) -> bool {
        true
    }

    fn is_test_file(&self, rel_path: &str) -> bool {
        let lower = rel_path.to_ascii_lowercase();
        lower.ends_with("test.cfc")
            || lower.ends_with("spec.cfc")
            || is_test_file_path(rel_path)
    }

    fn parse_to_uast(&self, ctx: &ParseContext<'_>) -> ParseResult<(UastArena, NodeId)> {
        Ok(parse_coldfusion_to_uast(ctx))
    }
}

struct PendingCfFn {
    start_byte: usize,
    span: TextSpan,
    name: SourceSlice,
    modifiers: SyntaxModifiers,
    is_remote: bool,
    body_items: Vec<NodeId>,
}

fn parse_coldfusion_to_uast(ctx: &ParseContext<'_>) -> (UastArena, NodeId) {
    let masked = mask_cfml_comments(ctx.source);
    let src = masked.as_str();
    let mut arena = UastArena::with_capacity((src.len() / 48).max(32));
    let mut doc_kids: Vec<NodeId> = Vec::new();
    let comp_name = ctx.file_stem();
    let mut has_component = false;

    // 1. Component (`<cfcomponent>` or `component {`) -> `TypeDeclaration`
    let comp_match = CF_COMPONENT_TAG_RE
        .captures(src)
        .or_else(|| CF_COMPONENT_SCRIPT_RE.captures(src));
    if let Some(cap) = comp_match
        && let Some(full) = cap.get(0)
    {
        has_component = true;
        let attrs = cap.get(1).map(|m| m.as_str()).unwrap_or("");
        let sp = span_for_range(src, full.start(), full.end());
        let mut bases = Vec::new();
        if let Some(ext_cap) = CF_EXTENDS_RE.captures(attrs)
            && let Some(parent_m) = ext_cap.get(1)
        {
            let parent = parent_m.as_str();
            let tr = arena.alloc(
                sp,
                NodePayload::TypeReference {
                    kind: TypeRefKind::Named,
                    name: slice_of(src, parent),
                    type_args: NodeRange::EMPTY,
                },
            );
            bases.push(arena.alloc(
                sp,
                NodePayload::BaseTypeClause {
                    type_ref: tr,
                    is_interface: false,
                },
            ));
        }
        let ann_name = arena.intern_str("cfcomponent");
        let ann = arena.alloc(
            sp,
            NodePayload::Annotation {
                name: ann_name,
                arguments: NodeRange::EMPTY,
            },
        );
        let annotations = arena.push_children(&[ann]);
        let base_types = arena.push_children(&bases);
        let name_slice = arena.intern_str(comp_name);
        doc_kids.push(arena.alloc(
            sp,
            NodePayload::TypeDeclaration {
                kind: TypeSyntaxKind::Class,
                name: name_slice,
                modifiers: SyntaxModifiers::PUBLIC,
                annotations,
                base_types,
                members: NodeRange::EMPTY,
            },
        ));
    }

    // 2. Functions (`<cffunction name="...">` and CFScript `function foo(...)`)
    let mut seen_fns: HashSet<String> = HashSet::new();
    let mut pending_fns: Vec<PendingCfFn> = Vec::new();

    for cap in CF_FUNCTION_TAG_RE.captures_iter(src) {
        let Some(full) = cap.get(0) else { continue };
        let attrs = cap.get(1).map(|m| m.as_str()).unwrap_or("");
        let Some(name_m) = CF_NAME_ATTR_RE.captures(attrs).and_then(|c| c.get(1)) else {
            continue;
        };
        let name = name_m.as_str();
        if name.is_empty() || !seen_fns.insert(name.to_ascii_lowercase()) {
            continue;
        }
        let access = CF_ACCESS_ATTR_RE
            .captures(attrs)
            .and_then(|c| c.get(1))
            .map(|m| m.as_str())
            .unwrap_or("public");
        pending_fns.push(PendingCfFn {
            start_byte: full.start(),
            span: span_for_range(src, full.start(), full.end()),
            name: slice_of(src, name),
            modifiers: cf_access_modifiers(access),
            is_remote: access.eq_ignore_ascii_case("remote"),
            body_items: Vec::new(),
        });
    }

    for cap in CF_FUNCTION_SCRIPT_RE.captures_iter(src) {
        let Some(full) = cap.get(0) else { continue };
        let access = cap.get(1).map(|m| m.as_str()).unwrap_or("public");
        let Some(name_m) = cap.get(2) else { continue };
        let name = name_m.as_str();
        if name.is_empty() || !seen_fns.insert(name.to_ascii_lowercase()) {
            continue;
        }
        pending_fns.push(PendingCfFn {
            start_byte: full.start(),
            span: span_for_range(src, full.start(), full.end()),
            name: slice_of(src, name),
            modifiers: cf_access_modifiers(access),
            is_remote: access.eq_ignore_ascii_case("remote"),
            body_items: Vec::new(),
        });
    }
    pending_fns.sort_by_key(|f| f.start_byte);

    // 3. `<cfinclude template="...">`, `<form action="*.cfm">`, and `<cflocation url="*.cfm">` -> `ImportDeclaration`
    let mut seen_inc: HashSet<String> = HashSet::new();
    for cap in CF_INCLUDE_RE.captures_iter(src) {
        let Some(full) = cap.get(0) else { continue };
        let Some(tmpl_m) = cap.get(1) else { continue };
        let tmpl = tmpl_m.as_str();
        if !tmpl.is_empty() && seen_inc.insert(tmpl.to_ascii_lowercase()) {
            let sp = span_for_range(src, full.start(), full.end());
            doc_kids.push(arena.alloc(
                sp,
                NodePayload::ImportDeclaration {
                    source: slice_of(src, tmpl),
                    alias: SourceSlice::EMPTY,
                    modifiers: SyntaxModifiers::NONE,
                    is_reexport: false,
                    is_wildcard: false,
                    specifiers: NodeRange::EMPTY,
                },
            ));
        }
    }
    for re in [&*CF_FORM_ACTION_RE, &*CF_LOCATION_URL_RE] {
        for cap in re.captures_iter(src) {
            let Some(full) = cap.get(0) else { continue };
            let Some(target_m) = cap.get(1) else { continue };
            let raw = target_m.as_str().trim();
            let clean = raw
                .split(['?', '#'])
                .next()
                .unwrap_or("")
                .trim();
            if clean.is_empty()
                || raw.contains('#')
                || clean.contains("://")
                || clean.to_ascii_lowercase().starts_with("javascript:")
                || clean.to_ascii_lowercase().starts_with("mailto:")
            {
                continue;
            }
            let low = clean.to_ascii_lowercase();
            if !(low.ends_with(".cfm") || low.ends_with(".cfml") || low.ends_with(".cfc")) {
                continue;
            }
            if seen_inc.insert(low) {
                let sp = span_for_range(src, full.start(), full.end());
                doc_kids.push(arena.alloc(
                    sp,
                    NodePayload::ImportDeclaration {
                        source: slice_of(src, clean),
                        alias: SourceSlice::EMPTY,
                        modifiers: SyntaxModifiers::NONE,
                        is_reexport: false,
                        is_wildcard: false,
                        specifiers: NodeRange::EMPTY,
                    },
                ));
            }
        }
    }

    // 4. `<cfquery>` -> `UiElement("cfquery")` wrapping attributes + `SqlStatement`
    for cap in CF_QUERY_RE.captures_iter(src) {
        let Some(full) = cap.get(0) else { continue };
        let attrs_str = cap.get(1).map(|m| m.as_str()).unwrap_or("");
        if CF_DBTYPE_QUERY_RE.is_match(attrs_str) {
            continue;
        }
        let body_str = cap.get(2).map(|m| m.as_str()).unwrap_or("");
        let sp = span_for_range(src, full.start(), full.end());

        let mut attr_nodes = Vec::new();
        if let Some(qm) = CF_NAME_ATTR_RE.captures(attrs_str).and_then(|c| c.get(1)) {
            attr_nodes.push(make_kv_literal(&mut arena, src, sp, "name", qm.as_str()));
        }
        if let Some(dm) = CF_DATASOURCE_ATTR_RE.captures(attrs_str).and_then(|c| c.get(1)) {
            let ds = dm.as_str().trim_matches('#');
            if !ds.is_empty() {
                attr_nodes.push(make_kv_literal(&mut arena, src, sp, "datasource", ds));
            }
        }
        let sql_node = arena.alloc(
            sp,
            NodePayload::SqlStatement {
                operation: infer_sql_op(body_str),
                raw_sql: slice_of(src, body_str),
            },
        );
        let tag = arena.intern_str("cfquery");
        let attributes = arena.push_children(&attr_nodes);
        let children = arena.push_children(&[sql_node]);
        let elem = arena.alloc(
            sp,
            NodePayload::UiElement {
                tag_name: tag,
                attributes,
                children,
            },
        );
        attach_to_fn_or_doc(elem, full.start(), &mut pending_fns, &mut doc_kids);
    }

    // 5. `queryExecute("...")` -> `CallExpression`
    for cap in CF_QUERY_EXEC_RE.captures_iter(src) {
        let Some(full) = cap.get(0) else { continue };
        let Some(body_m) = cap.get(1).or_else(|| cap.get(2)) else {
            continue;
        };
        let sp = span_for_range(src, full.start(), full.end());
        let lit = arena.alloc(
            sp,
            NodePayload::LiteralExpression {
                kind: LiteralSyntaxKind::String,
                value: slice_of(src, body_m.as_str()),
            },
        );
        let arg = arena.alloc(
            sp,
            NodePayload::Argument {
                name: SourceSlice::EMPTY,
                expression: Some(lit),
            },
        );
        let mut arg_nodes = vec![arg];
        if let Some(rel_paren) = src[full.start()..full.end()].find('(') {
            let tail_start = full.end();
            let tail_bytes = src.as_bytes();
            let mut depth = 1i32;
            let mut end_call = tail_start;
            let mut idx = tail_start;
            let scan_limit = (tail_start + 4096).min(tail_bytes.len());
            let mut quote: Option<u8> = None;
            let _ = rel_paren;
            while idx < scan_limit {
                let b = tail_bytes[idx];
                match quote {
                    Some(q) => {
                        if b == q {
                            if idx + 1 < scan_limit && tail_bytes[idx + 1] == q {
                                idx += 2;
                                continue;
                            }
                            quote = None;
                        }
                    }
                    None => match b {
                        b'\'' | b'"' => quote = Some(b),
                        b'(' => depth += 1,
                        b')' => {
                            depth -= 1;
                            if depth == 0 {
                                end_call = idx + 1;
                                break;
                            }
                        }
                        _ => {}
                    },
                }
                idx += 1;
            }
            let args_tail = &src[tail_start..end_call];
            if let Some(ds_m) = CF_QE_DATASOURCE_RE.captures(args_tail).and_then(|c| c.get(1)) {
                let ds_val = ds_m.as_str().trim();
                if !ds_val.is_empty() {
                    let ds_lit = arena.alloc(
                        sp,
                        NodePayload::LiteralExpression {
                            kind: LiteralSyntaxKind::String,
                            value: slice_of(src, ds_val),
                        },
                    );
                    let ds_key = arena.intern_str("datasource");
                    let ds_arg = arena.alloc(
                        sp,
                        NodePayload::Argument {
                            name: ds_key,
                            expression: Some(ds_lit),
                        },
                    );
                    arg_nodes.push(ds_arg);
                }
            }
        }
        let arguments = arena.push_children(&arg_nodes);
        let meth_end = full.start() + "queryExecute".len();
        let call = arena.alloc(
            sp,
            NodePayload::CallExpression {
                kind: CallSyntaxKind::Function,
                semantics: CallValueSemantics::None,
                callee: None,
                receiver: SourceSlice::EMPTY,
                method: SourceSlice::new(full.start(), meth_end),
                arguments,
            },
        );
        attach_to_fn_or_doc(call, full.start(), &mut pending_fns, &mut doc_kids);
    }

    // 6. `<cfhttp url="..." method="...">` -> `UiElement("cfhttp")`
    for cap in CF_HTTP_RE.captures_iter(src) {
        let Some(full) = cap.get(0) else { continue };
        let attrs_str = cap.get(1).map(|m| m.as_str()).unwrap_or("");
        let Some(url_m) = CF_URL_ATTR_RE.captures(attrs_str).and_then(|c| c.get(1)) else {
            continue;
        };
        let url = url_m.as_str().trim();
        if url.is_empty() {
            continue;
        }
        let sp = span_for_range(src, full.start(), full.end());
        let mut attr_nodes = vec![make_kv_literal(&mut arena, src, sp, "url", url)];
        if let Some(mm) = CF_METHOD_ATTR_RE.captures(attrs_str).and_then(|c| c.get(1)) {
            let m = mm.as_str().trim();
            if !m.is_empty() {
                attr_nodes.push(make_kv_literal(&mut arena, src, sp, "method", m));
            }
        }
        let tag = arena.intern_str("cfhttp");
        let attributes = arena.push_children(&attr_nodes);
        let elem = arena.alloc(
            sp,
            NodePayload::UiElement {
                tag_name: tag,
                attributes,
                children: NodeRange::EMPTY,
            },
        );
        attach_to_fn_or_doc(elem, full.start(), &mut pending_fns, &mut doc_kids);
    }

    // 7. `createObject("component" | "webservice", "...")` -> `CallExpression(Constructor)`
    for cap in CF_CREATE_OBJECT_RE.captures_iter(src) {
        let Some(full) = cap.get(0) else { continue };
        let Some(kind_m) = cap.get(1) else { continue };
        let Some(target_m) = cap.get(2) else { continue };
        if target_m.as_str().is_empty() {
            continue;
        }
        let sp = span_for_range(src, full.start(), full.end());
        let a0_lit = arena.alloc(
            sp,
            NodePayload::LiteralExpression {
                kind: LiteralSyntaxKind::String,
                value: slice_of(src, kind_m.as_str()),
            },
        );
        let a0 = arena.alloc(
            sp,
            NodePayload::Argument {
                name: SourceSlice::EMPTY,
                expression: Some(a0_lit),
            },
        );
        let a1_lit = arena.alloc(
            sp,
            NodePayload::LiteralExpression {
                kind: LiteralSyntaxKind::String,
                value: slice_of(src, target_m.as_str()),
            },
        );
        let a1 = arena.alloc(
            sp,
            NodePayload::Argument {
                name: SourceSlice::EMPTY,
                expression: Some(a1_lit),
            },
        );
        let arguments = arena.push_children(&[a0, a1]);
        let meth_end = full.start() + "createObject".len();
        let call = arena.alloc(
            sp,
            NodePayload::CallExpression {
                kind: CallSyntaxKind::Constructor,
                semantics: CallValueSemantics::None,
                callee: None,
                receiver: SourceSlice::EMPTY,
                method: SourceSlice::new(full.start(), meth_end),
                arguments,
            },
        );
        attach_to_fn_or_doc(call, full.start(), &mut pending_fns, &mut doc_kids);
    }

    // 8. `<cfinvoke component="..." method="...">` -> `UiElement("cfinvoke")`
    for cap in CF_INVOKE_RE.captures_iter(src) {
        let Some(full) = cap.get(0) else { continue };
        let attrs_str = cap.get(1).map(|m| m.as_str()).unwrap_or("");
        let sp = span_for_range(src, full.start(), full.end());
        let mut attr_nodes = Vec::new();
        if let Some(cm) = CF_COMPONENT_ATTR_RE
            .captures(attrs_str)
            .and_then(|c| c.get(1))
        {
            attr_nodes.push(make_kv_literal(&mut arena, src, sp, "component", cm.as_str()));
        }
        if let Some(mm) = CF_METHOD_ATTR_RE.captures(attrs_str).and_then(|c| c.get(1)) {
            attr_nodes.push(make_kv_literal(&mut arena, src, sp, "method", mm.as_str()));
        }
        if !attr_nodes.is_empty() {
            let tag = arena.intern_str("cfinvoke");
            let attributes = arena.push_children(&attr_nodes);
            let elem = arena.alloc(
                sp,
                NodePayload::UiElement {
                    tag_name: tag,
                    attributes,
                    children: NodeRange::EMPTY,
                },
            );
            attach_to_fn_or_doc(elem, full.start(), &mut pending_fns, &mut doc_kids);
        }
    }

    // 9. `<cfstoredproc procedure="..." datasource="...">` -> `UiElement("cfstoredproc")`
    for cap in CF_STOREDPROC_RE.captures_iter(src) {
        let Some(full) = cap.get(0) else { continue };
        let attrs_str = cap.get(1).map(|m| m.as_str()).unwrap_or("");
        let sp = span_for_range(src, full.start(), full.end());
        let mut attr_nodes = Vec::new();
        if let Some(pm) = CF_PROC_ATTR_RE.captures(attrs_str).and_then(|c| c.get(1)) {
            let pv = pm.as_str().trim();
            if !pv.is_empty() {
                attr_nodes.push(make_kv_literal(&mut arena, src, sp, "procedure", pv));
            }
        }
        if let Some(dm) = CF_DATASOURCE_ATTR_RE.captures(attrs_str).and_then(|c| c.get(1)) {
            let dv = dm.as_str().trim();
            if !dv.is_empty() {
                attr_nodes.push(make_kv_literal(&mut arena, src, sp, "datasource", dv));
            }
        }
        if !attr_nodes.is_empty() {
            let tag = arena.intern_str("cfstoredproc");
            let attributes = arena.push_children(&attr_nodes);
            let elem = arena.alloc(
                sp,
                NodePayload::UiElement {
                    tag_name: tag,
                    attributes,
                    children: NodeRange::EMPTY,
                },
            );
            attach_to_fn_or_doc(elem, full.start(), &mut pending_fns, &mut doc_kids);
        }
    }

    // Emit finalized functions
    let fkind = if has_component {
        FunctionSyntaxKind::Method
    } else {
        FunctionSyntaxKind::Function
    };
    for pfn in pending_fns {
        let annotations = if pfn.is_remote {
            let r = arena.intern_str("remote");
            let ann = arena.alloc(
                pfn.span,
                NodePayload::Annotation {
                    name: r,
                    arguments: NodeRange::EMPTY,
                },
            );
            arena.push_children(&[ann])
        } else {
            NodeRange::EMPTY
        };
        let body = if pfn.body_items.is_empty() {
            None
        } else {
            let statements = arena.push_children(&pfn.body_items);
            Some(arena.alloc(
                pfn.span,
                NodePayload::BlockStatement {
                    statements,
                    has_comment: false,
                },
            ))
        };
        doc_kids.push(arena.alloc(
            pfn.span,
            NodePayload::FunctionDeclaration {
                kind: fkind,
                name: pfn.name,
                receiver_type: SourceSlice::EMPTY,
                modifiers: pfn.modifiers,
                annotations,
                parameters: NodeRange::EMPTY,
                return_type: None,
                body,
            },
        ));
    }

    let doc_span = TextSpan {
        start_byte: 0,
        end_byte: src.len() as u32,
        start_line: 0,
        start_col: 0,
        end_line: src.lines().count().saturating_sub(1) as u32,
        end_col: 0,
    };
    let children = arena.push_children(&doc_kids);
    let doc = arena.alloc(doc_span, NodePayload::Document { children });
    arena.set_parents(children, doc);
    arena.root = Some(doc);
    (arena, doc)
}

fn attach_to_fn_or_doc(
    node_id: NodeId,
    pos: usize,
    pending_fns: &mut [PendingCfFn],
    doc_kids: &mut Vec<NodeId>,
) {
    if let Some(pfn) = pending_fns.iter_mut().rev().find(|f| f.start_byte < pos) {
        pfn.body_items.push(node_id);
    } else {
        doc_kids.push(node_id);
    }
}

fn make_kv_literal(
    arena: &mut UastArena,
    src: &str,
    sp: TextSpan,
    key_str: &str,
    val_sub: &str,
) -> NodeId {
    let key = arena.intern_str(key_str);
    let val_node = arena.alloc(
        sp,
        NodePayload::LiteralExpression {
            kind: LiteralSyntaxKind::String,
            value: slice_of(src, val_sub),
        },
    );
    arena.alloc(
        sp,
        NodePayload::KeyValueExpression {
            key,
            value: Some(val_node),
        },
    )
}

fn cf_access_modifiers(access: &str) -> SyntaxModifiers {
    match access.to_ascii_lowercase().as_str() {
        "private" => SyntaxModifiers::PRIVATE,
        "package" => SyntaxModifiers::INTERNAL,
        _ => SyntaxModifiers::PUBLIC,
    }
}

fn infer_sql_op(body: &str) -> SqlOperationKind {
    let upper = body.trim_start().to_ascii_uppercase();
    if upper.starts_with("SELECT") || upper.contains("SELECT ") {
        SqlOperationKind::Select
    } else if upper.starts_with("INSERT") || upper.contains("INSERT ") {
        SqlOperationKind::Insert
    } else if upper.starts_with("UPDATE") || upper.contains("UPDATE ") {
        SqlOperationKind::Update
    } else if upper.starts_with("DELETE") || upper.contains("DELETE ") {
        SqlOperationKind::Delete
    } else {
        SqlOperationKind::Unknown
    }
}

fn span_for_range(src: &str, start: usize, end: usize) -> TextSpan {
    let start_line = src.as_bytes()[..start.min(src.len())]
        .iter()
        .filter(|&&b| b == b'\n')
        .count() as u32;
    let end_line = src.as_bytes()[..end.min(src.len())]
        .iter()
        .filter(|&&b| b == b'\n')
        .count() as u32;
    TextSpan {
        start_byte: start as u32,
        end_byte: end as u32,
        start_line,
        start_col: 0,
        end_line,
        end_col: end.saturating_sub(start) as u32,
    }
}

#[inline]
fn slice_of(source: &str, sub: &str) -> SourceSlice {
    if sub.is_empty() {
        return SourceSlice::EMPTY;
    }
    let off = subslice_offset(source, sub);
    SourceSlice::new(off, off + sub.len())
}

/// Replaces CFML comments (`<!--- ... --->`, supporting nesting), block comments (`/* ... */`),
/// and CFScript line comments (`// ...`) with ASCII spaces while preserving exact byte offsets
/// and line breaks (`\n`, `\r`).
fn mask_cfml_comments(src: &str) -> String {
    let bytes = src.as_bytes();
    let len = bytes.len();
    let mut out = bytes.to_vec();
    let mut i = 0usize;
    let mut cfml_depth = 0usize;
    let mut in_block = false;
    let mut in_line = false;
    let mut quote: Option<u8> = None;

    while i < len {
        let b = bytes[i];
        if cfml_depth > 0 {
            if i + 5 <= len && &bytes[i..i + 5] == b"<!---" {
                cfml_depth += 1;
                for slot in &mut out[i..i + 5] {
                    *slot = b' ';
                }
                i += 5;
                continue;
            }
            if i + 4 <= len && &bytes[i..i + 4] == b"--->" {
                cfml_depth -= 1;
                for slot in &mut out[i..i + 4] {
                    *slot = b' ';
                }
                i += 4;
                continue;
            }
            if b != b'\n' && b != b'\r' {
                out[i] = b' ';
            }
            i += 1;
            continue;
        }
        if in_block {
            if i + 2 <= len && bytes[i] == b'*' && bytes[i + 1] == b'/' {
                in_block = false;
                out[i] = b' ';
                out[i + 1] = b' ';
                i += 2;
                continue;
            }
            if b != b'\n' && b != b'\r' {
                out[i] = b' ';
            }
            i += 1;
            continue;
        }
        if in_line {
            if b == b'\n' || b == b'\r' {
                in_line = false;
            } else {
                out[i] = b' ';
            }
            i += 1;
            continue;
        }

        if b == b'\n' || b == b'\r' {
            quote = None;
            i += 1;
            continue;
        }

        if let Some(q) = quote {
            if b == q {
                quote = None;
            }
            i += 1;
            continue;
        }

        if i + 5 <= len && &bytes[i..i + 5] == b"<!---" {
            cfml_depth = 1;
            for slot in &mut out[i..i + 5] {
                *slot = b' ';
            }
            i += 5;
            continue;
        }
        if i + 2 <= len && bytes[i] == b'/' && bytes[i + 1] == b'*' {
            in_block = true;
            out[i] = b' ';
            out[i + 1] = b' ';
            i += 2;
            continue;
        }
        if i + 2 <= len
            && bytes[i] == b'/'
            && bytes[i + 1] == b'/'
            && (i == 0 || bytes[i - 1] != b':')
        {
            in_line = true;
            out[i] = b' ';
            out[i + 1] = b' ';
            i += 2;
            continue;
        }
        if b == b'"' || b == b'\'' {
            quote = Some(b);
        }
        i += 1;
    }

    // SAFETY: We only replaced bytes with ASCII spaces (`b' '`) outside multi-byte UTF-8 sequences
    // or replaced entire multi-byte sequences inside comments with ASCII spaces; any remaining bytes
    // are untouched valid UTF-8 from `src`.
    String::from_utf8(out).unwrap_or_else(|_| src.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn masks_cfml_and_script_comments_while_extracting_form_actions() {
        let src = r#"
<cfinclude template="haf/params.cfm">
<!---
<cfinclude template="haf/commented_out.cfm">
<form action="commented_page.cfm" method="post"></form>
--->
<cfscript>
    //ws = CreateObject("webservice", "NSA3");
    live = CreateObject("webservice", "http://wsielogdbweb1.postag.intern:90/PAC.asmx?wsdl");
</cfscript>
<form action="ver_neue_adr.cfm" method="post"></form>
<cflocation url="back.cfm?step=1">
"#;
        let ctx = ParseContext::new("CF_apps_NSA/ver_bis_adr.cfm", src);
        let (arena, root) = parse_coldfusion_to_uast(&ctx);
        let doc = arena.get(root).expect("doc");
        let NodePayload::Document { children } = doc.payload else {
            panic!("expected Document");
        };
        let mut imports = Vec::new();
        let mut create_targets = Vec::new();
        for &cid in arena.children_of(children) {
            let node = arena.get(cid).expect("child");
            match &node.payload {
                NodePayload::ImportDeclaration { source, .. } => {
                    imports.push(arena.slice_str(*source, src).to_owned());
                }
                NodePayload::CallExpression { arguments, .. } => {
                    if let Some(&arg1) = arena.children_of(*arguments).get(1)
                        && let Some(an) = arena.get(arg1)
                        && let NodePayload::Argument {
                            expression: Some(expr),
                            ..
                        } = an.payload
                        && let Some(en) = arena.get(expr)
                        && let NodePayload::LiteralExpression { value, .. } = en.payload
                    {
                        create_targets.push(arena.slice_str(value, src).to_owned());
                    }
                }
                _ => {}
            }
        }
        assert_eq!(
            imports,
            vec!["haf/params.cfm", "ver_neue_adr.cfm", "back.cfm"]
        );
        assert_eq!(
            create_targets,
            vec!["http://wsielogdbweb1.postag.intern:90/PAC.asmx?wsdl"]
        );
    }
}
