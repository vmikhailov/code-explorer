use std::sync::LazyLock;

use ce_parsers_shared::{
    emit_external_service_call, extract_file_node, extract_sql_table_ops, ids, looks_like_sql,
    normalize_http_route, ExtractedEdge, ExtractedNode, LanguageParser, NodeKind, ParseContext,
    ParseResult, ParsedFile, RelationshipKind, UnresolvedRef,
};
use regex::Regex;
use rustc_hash::FxHashSet;
use serde_json::json;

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
static CF_HTTP_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?is)<cfhttp\b([^>]*)>"#).expect("valid cfhttp regex")
});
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
static CF_CREATE_OBJECT_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?i)\bcreateObject\s*\(\s*["']([^"']+)["']\s*,\s*["']([^"']+)["']"#)
        .expect("valid createObject regex")
});
static CF_INVOKE_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?is)<cfinvoke\b([^>]*)>"#).expect("valid cfinvoke regex")
});
static CF_COMPONENT_ATTR_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?i)\bcomponent\s*=\s*["']([^"']+)["']"#)
        .expect("valid cf component attr regex")
});

/// ColdFusion scanner (`.cfm`, `.cfc`, `.cfml`) supporting `<cfcomponent>`/`component {}`,
/// `<cffunction>`/CFScript `function`, `<cfquery>`/`queryExecute` (SQL table ops), `<cfhttp>`,
/// `<cfinclude>`, `createObject`, and `<cfinvoke>`.
pub struct ColdFusionParser;

impl LanguageParser for ColdFusionParser {
    fn name(&self) -> &'static str {
        "coldfusion"
    }

    fn extensions(&self) -> &'static [&'static str] {
        &["cfm", "cfc", "cfml"]
    }

    fn semantic_profile(&self) -> &'static ce_parsers_shared::LanguageSemanticProfile {
        &crate::profiles::GENERIC_CODE_TIER2_PROFILE
    }

    fn parse(&self, ctx: &ParseContext<'_>) -> ParseResult<ParsedFile> {
        let mut pf = ParsedFile::new(ctx.file_path, self.name());
        pf.add_node(extract_file_node(ctx, self.name()));

        let file_id = ctx.file_id();
        let src = ctx.source;
        let project_name = ctx.project_name.unwrap_or(ctx.file_path);

        // 1. Component (`<cfcomponent>` or `component {`) -> `NodeKind::Type`
        let comp_name = ctx
            .file_name()
            .rsplit_once('.')
            .map(|(stem, _)| stem)
            .unwrap_or(ctx.file_name());
        let mut component_id: Option<String> = None;
        let comp_match = CF_COMPONENT_TAG_RE
            .captures(src)
            .or_else(|| CF_COMPONENT_SCRIPT_RE.captures(src));
        if let Some(cap) = comp_match
            && let Some(full) = cap.get(0)
        {
            let attrs = cap.get(1).map(|m| m.as_str()).unwrap_or("");
            let tid = ids::type_id(ctx.file_path, comp_name);
            let line = byte_offset_to_line(src, full.start());

            pf.add_node(
                ExtractedNode::new(&tid, NodeKind::Type, comp_name)
                    .with_path(ctx.file_path)
                    .with_file_path(ctx.file_path)
                    .with_language("coldfusion")
                    .with_line_range(line, line)
                    .with_prop("type_kind", json!("component")),
            );
            pf.add_edge(ExtractedEdge::new(
                &file_id,
                &tid,
                RelationshipKind::Contains,
            ));

            if let Some(ext_cap) = CF_EXTENDS_RE.captures(attrs)
                && let Some(parent) = ext_cap.get(1).map(|m| m.as_str()) {
                    pf.add_unresolved(
                        UnresolvedRef::new(&tid, parent, RelationshipKind::InheritsFrom)
                            .with_line(line),
                    );
                }
            component_id = Some(tid);
        }

        // 2. Functions (`<cffunction name="...">` and CFScript `function foo(...)`)
        let mut seen_fns: FxHashSet<String> = FxHashSet::default();
        let mut fn_spans: Vec<(usize, String)> = Vec::new();

        for cap in CF_FUNCTION_TAG_RE.captures_iter(src) {
            let Some(full) = cap.get(0) else { continue; };
            let attrs = cap.get(1).map(|m| m.as_str()).unwrap_or("");
            let Some(name) = CF_NAME_ATTR_RE
                .captures(attrs)
                .and_then(|c| c.get(1))
                .map(|m| m.as_str())
            else {
                continue;
            };
            if name.is_empty() || !seen_fns.insert(name.to_ascii_lowercase()) {
                continue;
            }
            let access = CF_ACCESS_ATTR_RE
                .captures(attrs)
                .and_then(|c| c.get(1))
                .map(|m| m.as_str().to_ascii_lowercase())
                .unwrap_or_else(|| "public".to_owned());
            let line = byte_offset_to_line(src, full.start());
            let fn_id = emit_cf_function(
                &mut pf,
                ctx.file_path,
                &file_id,
                component_id.as_deref(),
                comp_name,
                project_name,
                name,
                &access,
                line,
            );
            fn_spans.push((full.start(), fn_id));
        }

        for cap in CF_FUNCTION_SCRIPT_RE.captures_iter(src) {
            let Some(full) = cap.get(0) else { continue; };
            let access = cap
                .get(1)
                .map(|m| m.as_str().to_ascii_lowercase())
                .unwrap_or_else(|| "public".to_owned());
            let name = cap.get(2).map(|m| m.as_str()).unwrap_or("");
            if name.is_empty() || !seen_fns.insert(name.to_ascii_lowercase()) {
                continue;
            }
            let line = byte_offset_to_line(src, full.start());
            let fn_id = emit_cf_function(
                &mut pf,
                ctx.file_path,
                &file_id,
                component_id.as_deref(),
                comp_name,
                project_name,
                name,
                &access,
                line,
            );
            fn_spans.push((full.start(), fn_id));
        }
        fn_spans.sort_by_key(|(pos, _)| *pos);

        // 3. `<cfquery>` and `queryExecute(...)` -> `NodeKind::Query` + `NodeKind::Table` via `extract_sql_table_ops`
        let mut seen_tables: FxHashSet<String> = FxHashSet::default();
        for (idx, cap) in CF_QUERY_RE.captures_iter(src).enumerate() {
            let Some(full) = cap.get(0) else { continue; };
            let attrs = cap.get(1).map(|m| m.as_str()).unwrap_or("");
            if CF_DBTYPE_QUERY_RE.is_match(attrs) {
                continue;
            }
            let body = cap.get(2).map(|m| m.as_str()).unwrap_or("");
            let line = byte_offset_to_line(src, full.start());
            let qname = CF_NAME_ATTR_RE
                .captures(attrs)
                .and_then(|c| c.get(1))
                .map(|m| m.as_str().to_string())
                .unwrap_or_else(|| format!("cfquery_{idx}"));
            let ds_name = CF_DATASOURCE_ATTR_RE
                .captures(attrs)
                .and_then(|c| c.get(1))
                .map(|m| m.as_str().trim_matches('#'));
            let owner = enclosing_cf_fn(&fn_spans, full.start()).unwrap_or(file_id.as_str());

            emit_cf_query(
                &mut pf,
                ctx.file_path,
                owner,
                &qname,
                ds_name,
                body,
                line,
                &mut seen_tables,
            );
        }

        for (idx, cap) in CF_QUERY_EXEC_RE.captures_iter(src).enumerate() {
            let Some(full) = cap.get(0) else { continue; };
            let body = cap
                .get(1)
                .or_else(|| cap.get(2))
                .map(|m| m.as_str())
                .unwrap_or("");
            if !looks_like_sql(body) {
                continue;
            }
            let line = byte_offset_to_line(src, full.start());
            let qname = format!("queryExecute_{line}_{idx}");
            let owner = enclosing_cf_fn(&fn_spans, full.start()).unwrap_or(file_id.as_str());
            emit_cf_query(
                &mut pf,
                ctx.file_path,
                owner,
                &qname,
                None,
                body,
                line,
                &mut seen_tables,
            );
        }

        // 4. `<cfhttp url="..." method="...">` -> `ExternalService`
        for cap in CF_HTTP_RE.captures_iter(src) {
            let Some(full) = cap.get(0) else { continue; };
            let attrs = cap.get(1).map(|m| m.as_str()).unwrap_or("");
            let Some(url) = CF_URL_ATTR_RE
                .captures(attrs)
                .and_then(|c| c.get(1))
                .map(|m| m.as_str().trim())
                .filter(|s| !s.is_empty())
            else {
                continue;
            };
            let method = CF_METHOD_ATTR_RE
                .captures(attrs)
                .and_then(|c| c.get(1))
                .map(|m| m.as_str().trim())
                .unwrap_or("GET");
            let line = byte_offset_to_line(src, full.start());
            let owner = enclosing_cf_fn(&fn_spans, full.start()).unwrap_or(file_id.as_str());
            let svc = extract_host_from_url(url, "cfhttp");
            emit_external_service_call(&mut pf, ctx.file_path, owner, &svc, method, url, line);
        }

        // 5. `<cfinclude template="...">` -> `UnresolvedRef(DependsOn)`
        let mut seen_inc: FxHashSet<String> = FxHashSet::default();
        for cap in CF_INCLUDE_RE.captures_iter(src) {
            let Some(full) = cap.get(0) else { continue; };
            let tmpl = cap.get(1).map(|m| m.as_str()).unwrap_or("");
            if !tmpl.is_empty() && seen_inc.insert(tmpl.to_string()) {
                let line = byte_offset_to_line(src, full.start());
                pf.add_unresolved(
                    UnresolvedRef::new(&file_id, tmpl, RelationshipKind::DependsOn).with_line(line),
                );
            }
        }

        // 6. `createObject("component" | "webservice", "...")` -> `UnresolvedRef` / `ExternalService`
        for cap in CF_CREATE_OBJECT_RE.captures_iter(src) {
            let Some(full) = cap.get(0) else { continue; };
            let obj_type = cap.get(1).map(|m| m.as_str()).unwrap_or("");
            let target = cap.get(2).map(|m| m.as_str()).unwrap_or("");
            if target.is_empty() {
                continue;
            }
            let line = byte_offset_to_line(src, full.start());
            let owner = enclosing_cf_fn(&fn_spans, full.start()).unwrap_or(file_id.as_str());
            if obj_type.eq_ignore_ascii_case("webservice") {
                let svc = extract_host_from_url(target, "cf-webservice");
                emit_external_service_call(&mut pf, ctx.file_path, owner, &svc, "SOAP", target, line);
            } else {
                pf.add_unresolved(
                    UnresolvedRef::new(owner, target, RelationshipKind::Instantiates)
                        .with_line(line),
                );
            }
        }

        // 7. `<cfinvoke component="..." method="...">` -> `UnresolvedRef`
        for cap in CF_INVOKE_RE.captures_iter(src) {
            let Some(full) = cap.get(0) else { continue; };
            let attrs = cap.get(1).map(|m| m.as_str()).unwrap_or("");
            let line = byte_offset_to_line(src, full.start());
            let owner = enclosing_cf_fn(&fn_spans, full.start()).unwrap_or(file_id.as_str());
            if let Some(comp) = CF_COMPONENT_ATTR_RE
                .captures(attrs)
                .and_then(|c| c.get(1))
                .map(|m| m.as_str())
            {
                pf.add_unresolved(
                    UnresolvedRef::new(owner, comp, RelationshipKind::DependsOn).with_line(line),
                );
            }
            if let Some(meth) = CF_METHOD_ATTR_RE
                .captures(attrs)
                .and_then(|c| c.get(1))
                .map(|m| m.as_str())
            {
                pf.add_unresolved(
                    UnresolvedRef::new(owner, meth, RelationshipKind::Calls).with_line(line),
                );
            }
        }

        Ok(pf)
    }
}

#[allow(clippy::too_many_arguments)]
fn emit_cf_function(
    pf: &mut ParsedFile,
    file_path: &str,
    file_id: &str,
    component_id: Option<&str>,
    comp_name: &str,
    project_name: &str,
    name: &str,
    access: &str,
    line: u32,
) -> String {
    let fn_id = ids::function_id_with_line(file_path, name, line);
    pf.add_node(
        ExtractedNode::new(&fn_id, NodeKind::Function, name)
            .with_path(file_path)
            .with_file_path(file_path)
            .with_language("coldfusion")
            .with_line_range(line, line)
            .with_visibility(access),
    );
    if let Some(cid) = component_id {
        pf.add_edge(ExtractedEdge::new(cid, &fn_id, RelationshipKind::HasMethod));
    } else {
        pf.add_edge(ExtractedEdge::new(
            file_id,
            &fn_id,
            RelationshipKind::Contains,
        ));
    }
    if access == "remote" {
        let route = normalize_http_route(comp_name, name);
        let ep_id = ids::endpoint_id(project_name, "POST", &route);
        pf.add_node(
            ExtractedNode::new(&ep_id, NodeKind::Endpoint, format!("POST {route}"))
                .with_path(file_path)
                .with_file_path(file_path)
                .with_prop("http_method", json!("POST"))
                .with_prop("route", json!(route))
                .with_prop("framework", json!("coldfusion"))
                .with_prop("line", json!(line)),
        );
        pf.add_edge(ExtractedEdge::new(&fn_id, &ep_id, RelationshipKind::Exposes));
    }
    fn_id
}

#[allow(clippy::too_many_arguments)]
fn emit_cf_query(
    pf: &mut ParsedFile,
    file_path: &str,
    owner: &str,
    qname: &str,
    ds_name: Option<&str>,
    body: &str,
    line: u32,
    seen_tables: &mut FxHashSet<String>,
) {
    let qid = ids::query_id(file_path, qname);
    let mut qnode = ExtractedNode::new(&qid, NodeKind::Query, qname)
        .with_path(file_path)
        .with_file_path(file_path)
        .with_language("coldfusion")
        .with_line_range(line, line);
    if let Some(ds) = ds_name.filter(|s| !s.is_empty()) {
        qnode = qnode.with_prop("datasource", json!(ds));
        let db_id = ids::database_id("cfml", ds);
        pf.add_node(
            ExtractedNode::new(&db_id, NodeKind::Database, ds)
                .with_prop("engine", json!("cfml")),
        );
        pf.add_edge(ExtractedEdge::new(owner, &db_id, RelationshipKind::UsesDb));
    }
    pf.add_node(qnode);
    pf.add_edge(ExtractedEdge::new(owner, &qid, RelationshipKind::QueriesDb));

    // Strip CFML `#var#` expressions and `<cfqueryparam ...>` tags before SQL table extraction.
    let cleaned_sql = strip_cfml_tags_for_sql(body);
    for op in extract_sql_table_ops(&cleaned_sql) {
        let tid = ids::table_id(&op.table_name);
        if seen_tables.insert(tid.clone()) {
            pf.add_node(ExtractedNode::new(&tid, NodeKind::Table, &op.table_name).with_language("sql"));
        }
        let rel = if op.is_write {
            RelationshipKind::WritesTo
        } else {
            RelationshipKind::ReadsFrom
        };
        pf.add_edge(ExtractedEdge::new(&qid, &tid, RelationshipKind::AccessesTable));
        pf.add_edge(ExtractedEdge::new(owner, &tid, rel));
    }
}

fn strip_cfml_tags_for_sql(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut in_tag = false;
    for ch in raw.chars() {
        match ch {
            '<' => in_tag = true,
            '>' if in_tag => {
                in_tag = false;
                out.push(' ');
            }
            _ if !in_tag => out.push(ch),
            _ => {}
        }
    }
    out
}

fn enclosing_cf_fn(spans: &[(usize, String)], pos: usize) -> Option<&str> {
    spans
        .iter()
        .rev()
        .find(|(p, _)| *p < pos)
        .map(|(_, fid)| fid.as_str())
}

fn extract_host_from_url(url: &str, fallback: &str) -> String {
    if let Some(after) = url
        .strip_prefix("https://")
        .or_else(|| url.strip_prefix("http://"))
    {
        let host = after.split('/').next().unwrap_or(after);
        if !host.is_empty() && host.len() <= 80 {
            return host.to_owned();
        }
    }
    fallback.to_owned()
}

fn byte_offset_to_line(src: &str, offset: usize) -> u32 {
    src.as_bytes()[..offset.min(src.len())]
        .iter()
        .filter(|&&b| b == b'\n')
        .count() as u32
        + 1
}

#[cfg(test)]
#[path = "coldfusion_tests.rs"]
mod tests;
