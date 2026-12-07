//! JVM View Template parser for JSF / Facelets (`.xhtml`) and JSP (`.jsp`, `.jspx`).
//!
//! Extracts template composition/includes (`<ui:composition template="...">`,
//! `<ui:decorate template="...">`, `<ui:include src="...">`, `<%@ include file="..." %>`,
//! `<jsp:include page="..." />` -> `DependsOn`), `<%@ page import="..." %>` and
//! `<jsp:useBean class="..." />` (`DependsOn`), and JSF/JSP EL bean method/property
//! bindings (`#{orderBean.submit}` / `${orderBean.total}` -> `Calls`).

use ce_ontology::{NodeKind, RelationshipKind};
use ce_parsers_shared::{
    extract_file_node, ids, is_test_file_path, ExtractedEdge, ExtractedNode, LanguageParser,
    ParseContext, ParseResult, ParsedFile, UnresolvedRef,
};
use rustc_hash::FxHashSet;
use serde_json::json;

/// Pure-Rust parser for JSF/Facelets `.xhtml` and `.jsp`/`.jspx` view templates.
#[derive(Debug, Default, Clone, Copy)]
pub struct JvmViewParser;

impl LanguageParser for JvmViewParser {
    fn name(&self) -> &'static str {
        "jvm-view"
    }

    fn extensions(&self) -> &'static [&'static str] {
        &["xhtml", "jsp", "jspx"]
    }

    fn is_test_file(&self, rel_path: &str) -> bool {
        is_test_file_path(rel_path)
    }

    fn semantic_profile(&self) -> &'static ce_parsers_shared::LanguageSemanticProfile {
        &crate::profiles::GENERIC_CODE_TIER2_PROFILE
    }

    fn parse(&self, ctx: &ParseContext<'_>) -> ParseResult<ParsedFile> {
        let mut pf = ParsedFile::new(ctx.file_path, self.name());
        pf.add_node(extract_file_node(ctx, self.name()));

        let file_id = ctx.file_id();
        let fname = ctx
            .file_path
            .rsplit(['/', '\\'])
            .next()
            .unwrap_or(ctx.file_path);
        let view_name = fname.split('.').next().unwrap_or(fname);
        let type_id = ids::type_id(ctx.file_path, view_name);

        let mut seen_nodes: FxHashSet<String> = FxHashSet::default();
        let mut seen_edges: FxHashSet<(String, String, RelationshipKind)> = FxHashSet::default();
        let mut seen_refs: FxHashSet<(String, RelationshipKind)> = FxHashSet::default();

        if seen_nodes.insert(type_id.clone()) {
            pf.add_node(
                ExtractedNode::new(&type_id, NodeKind::Type, view_name)
                    .with_path(ctx.file_path)
                    .with_file_path(ctx.file_path)
                    .with_language("jvm-view")
                    .with_symbol(view_name)
                    .with_line_range(1, ctx.source.lines().count().max(1) as u32)
                    .with_prop("type_kind", json!("view_template")),
            );
        }
        add_edge_once(&mut pf, &mut seen_edges, &file_id, &type_id, RelationshipKind::Contains);

        for (idx, raw_line) in ctx.source.lines().enumerate() {
            let line_no = idx as u32 + 1;
            let trimmed = raw_line.trim();
            if trimmed.is_empty() {
                continue;
            }

            // Facelets `<ui:composition template="...">`, `<ui:decorate template="...">`, `<ui:include src="...">`
            if (trimmed.contains("ui:composition") || trimmed.contains("ui:decorate"))
                && let Some(tpl) = extract_attr(trimmed, "template")
                && seen_refs.insert((tpl.to_owned(), RelationshipKind::DependsOn))
            {
                pf.add_unresolved(
                    UnresolvedRef::new(&file_id, tpl, RelationshipKind::DependsOn)
                        .with_line(line_no),
                );
            }
            if trimmed.contains("ui:include")
                && let Some(src) = extract_attr(trimmed, "src")
                && seen_refs.insert((src.to_owned(), RelationshipKind::DependsOn))
            {
                pf.add_unresolved(
                    UnresolvedRef::new(&file_id, src, RelationshipKind::DependsOn)
                        .with_line(line_no),
                );
            }

            // JSP `<%@ page import="a.B, c.D" %>`, `<%@ include file="..." %>`
            if trimmed.contains("<%@") {
                if let Some(imports) = extract_attr(trimmed, "import") {
                    for imp in imports.split(',') {
                        let clean = imp.trim();
                        if !clean.is_empty()
                            && seen_refs.insert((clean.to_owned(), RelationshipKind::DependsOn))
                        {
                            pf.add_unresolved(
                                UnresolvedRef::new(&file_id, clean, RelationshipKind::DependsOn)
                                    .with_line(line_no),
                            );
                        }
                    }
                }
                if let Some(inc) = extract_attr(trimmed, "file")
                    && seen_refs.insert((inc.to_owned(), RelationshipKind::DependsOn))
                {
                    pf.add_unresolved(
                        UnresolvedRef::new(&file_id, inc, RelationshipKind::DependsOn)
                            .with_line(line_no),
                    );
                }
            }

            // `<jsp:include page="..." />`, `<jsp:useBean class="..." />`
            if trimmed.contains("jsp:include")
                && let Some(page) = extract_attr(trimmed, "page")
                && seen_refs.insert((page.to_owned(), RelationshipKind::DependsOn))
            {
                pf.add_unresolved(
                    UnresolvedRef::new(&file_id, page, RelationshipKind::DependsOn)
                        .with_line(line_no),
                );
            }
            if trimmed.contains("jsp:useBean")
                && let Some(cls) = extract_attr(trimmed, "class")
                && seen_refs.insert((cls.to_owned(), RelationshipKind::DependsOn))
            {
                pf.add_unresolved(
                    UnresolvedRef::new(&type_id, cls, RelationshipKind::DependsOn)
                        .with_line(line_no),
                );
            }

            // JSF/JSP EL expressions `#{orderBean.submitOrder}` / `${orderBean.items}`
            scan_el_expressions(trimmed, line_no, &type_id, &mut seen_refs, &mut pf);
        }

        Ok(pf)
    }
}

fn extract_attr<'a>(line: &'a str, attr: &str) -> Option<&'a str> {
    let idx = line.find(attr)?;
    let rest = &line[idx + attr.len()..];
    let after_eq = rest.trim_start().strip_prefix('=')?.trim_start();
    let quote = after_eq.chars().next().filter(|&c| c == '"' || c == '\'')?;
    let inner = &after_eq[1..];
    let end = inner.find(quote)?;
    let val = inner[..end].trim();
    (!val.is_empty()).then_some(val)
}

fn scan_el_expressions(
    line: &str,
    line_no: u32,
    owner_id: &str,
    seen_refs: &mut FxHashSet<(String, RelationshipKind)>,
    pf: &mut ParsedFile,
) {
    let bytes = line.as_bytes();
    let mut i = 0;
    while i + 2 < bytes.len() {
        if (bytes[i] == b'#' || bytes[i] == b'$')
            && bytes[i + 1] == b'{'
            && let Some(close_rel) = bytes[i + 2..].iter().position(|&b| b == b'}')
        {
            let expr = line[i + 2..i + 2 + close_rel].trim();
            if let Some((bean, member_rest)) = expr.split_once('.') {
                let bean_name = bean.trim();
                let member = member_rest
                    .split(['(', ' ', '.', '['])
                    .next()
                    .unwrap_or("")
                    .trim();
                if !bean_name.is_empty()
                    && bean_name
                        .chars()
                        .all(|c| c.is_ascii_alphanumeric() || c == '_')
                    && seen_refs.insert((bean_name.to_owned(), RelationshipKind::DependsOn))
                {
                    pf.add_unresolved(
                        UnresolvedRef::new(owner_id, bean_name, RelationshipKind::DependsOn)
                            .with_line(line_no),
                    );
                }
                if !member.is_empty()
                    && member
                        .chars()
                        .all(|c| c.is_ascii_alphanumeric() || c == '_')
                    && seen_refs.insert((member.to_owned(), RelationshipKind::Calls))
                {
                    pf.add_unresolved(
                        UnresolvedRef::new(owner_id, member, RelationshipKind::Calls)
                            .with_line(line_no),
                    );
                }
            }
            i = i + 2 + close_rel + 1;
            continue;
        }
        i += 1;
    }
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_facelets_xhtml_and_jsp_templates() {
        let xhtml = r##"
<ui:composition template="/WEB-INF/layout.xhtml">
  <ui:include src="/WEB-INF/header.xhtml" />
  <h:commandButton action="#{orderBean.submitOrder}" />
</ui:composition>
"##;
        let pf = JvmViewParser
            .parse(&ParseContext::new("webapp/orders.xhtml", xhtml))
            .expect("XHTML parse");
        assert!(pf.unresolved_refs.iter().any(|r| r.kind == RelationshipKind::DependsOn && r.target_name == "/WEB-INF/layout.xhtml"));
        assert!(pf.unresolved_refs.iter().any(|r| r.kind == RelationshipKind::DependsOn && r.target_name == "orderBean"));
        assert!(pf.unresolved_refs.iter().any(|r| r.kind == RelationshipKind::Calls && r.target_name == "submitOrder"));

        let jsp = r#"
<%@ page import="com.acme.OrderService, com.acme.Order" %>
<jsp:useBean id="svc" class="com.acme.OrderService" />
<jsp:include page="/fragments/nav.jsp" />
"#;
        let pf2 = JvmViewParser
            .parse(&ParseContext::new("webapp/orders.jsp", jsp))
            .expect("JSP parse");
        assert!(pf2.unresolved_refs.iter().any(|r| r.kind == RelationshipKind::DependsOn && r.target_name == "com.acme.OrderService"));
        assert!(pf2.unresolved_refs.iter().any(|r| r.kind == RelationshipKind::DependsOn && r.target_name == "/fragments/nav.jsp"));
    }
}
