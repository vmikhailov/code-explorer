//! Razor / Blazor / ASP.NET WebForms parser (`.razor`, `.cshtml`, `.aspx`, `.ascx`).
//!
//! Extracts page routes (`@page "/..."` -> `Endpoint`), `@using` / `@inject` / `@model` /
//! `@inherits` / `Inherits="..."` dependencies (`DependsOn` / `InheritsFrom`), PascalCase
//! Blazor component tags (`Renders`), and parses embedded `@code { ... }` / `@functions { ... }`
//! blocks via [`CSharpParser`] so C# methods, calls, and semantic extensions inside Razor
//! components are indexed with full Tree-sitter C# fidelity.

use ce_ontology::{NodeKind, RelationshipKind};
use ce_parsers_shared::{
    extract_file_node, ids, is_test_file_path, normalize_http_route, ExtractedEdge, ExtractedNode,
    LanguageParser, ParseContext, ParseResult, ParsedFile, UnresolvedRef,
};
use rustc_hash::FxHashSet;
use serde_json::json;

use super::CSharpParser;

/// Parser for `.razor`, `.cshtml`, `.aspx`, and `.ascx` .NET UI templates.
pub struct RazorParser {
    cs: CSharpParser,
}

impl Default for RazorParser {
    fn default() -> Self {
        Self::new()
    }
}

impl RazorParser {
    pub fn new() -> Self {
        Self {
            cs: CSharpParser::new(),
        }
    }
}

impl LanguageParser for RazorParser {
    fn name(&self) -> &'static str {
        "razor"
    }

    fn extensions(&self) -> &'static [&'static str] {
        &["razor", "cshtml", "aspx", "ascx"]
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
        let project_name = ctx.project_name.unwrap_or(ctx.file_path);
        let comp_name = component_name_from_path(ctx.file_path);
        let type_id = ids::type_id(ctx.file_path, &comp_name);

        let mut seen_nodes: FxHashSet<String> = FxHashSet::default();
        let mut seen_edges: FxHashSet<(String, String, RelationshipKind)> = FxHashSet::default();
        let mut seen_refs: FxHashSet<(String, RelationshipKind)> = FxHashSet::default();

        if seen_nodes.insert(type_id.clone()) {
            pf.add_node(
                ExtractedNode::new(&type_id, NodeKind::Type, &comp_name)
                    .with_path(ctx.file_path)
                    .with_file_path(ctx.file_path)
                    .with_language("razor")
                    .with_symbol(&comp_name)
                    .with_line_range(1, ctx.source.lines().count().max(1) as u32)
                    .with_prop("type_kind", json!("component")),
            );
        }
        add_edge_once(&mut pf, &mut seen_edges, &file_id, &type_id, RelationshipKind::Contains);

        for (idx, raw_line) in ctx.source.lines().enumerate() {
            let line_no = idx as u32 + 1;
            let trimmed = raw_line.trim();

            if let Some(rest) = trimmed.strip_prefix("@page") {
                if let Some(route) = extract_quoted(rest) {
                    let norm = normalize_http_route("", route);
                    let ep_id = ids::endpoint_id(project_name, "GET", &norm);
                    if seen_nodes.insert(ep_id.clone()) {
                        pf.add_node(
                            ExtractedNode::new(&ep_id, NodeKind::Endpoint, format!("GET {norm}"))
                                .with_path(ctx.file_path)
                                .with_file_path(ctx.file_path)
                                .with_language("razor")
                                .with_line_range(line_no, line_no)
                                .with_prop("http_method", json!("GET"))
                                .with_prop("route", json!(norm)),
                        );
                    }
                    add_edge_once(&mut pf, &mut seen_edges, &type_id, &ep_id, RelationshipKind::Exposes);
                }
            } else if let Some(rest) = trimmed.strip_prefix("@using ") {
                let ns = rest.trim().trim_end_matches(';');
                if !ns.is_empty() && seen_refs.insert((ns.to_owned(), RelationshipKind::DependsOn)) {
                    pf.add_unresolved(
                        UnresolvedRef::new(&file_id, ns, RelationshipKind::DependsOn)
                            .with_line(line_no),
                    );
                }
            } else if let Some(rest) = trimmed.strip_prefix("@inject ") {
                if let Some(svc_type) = rest.split_whitespace().next() {
                    let clean = svc_type.split('<').next().unwrap_or(svc_type).trim();
                    if !clean.is_empty()
                        && seen_refs.insert((clean.to_owned(), RelationshipKind::DependsOn))
                    {
                        pf.add_unresolved(
                            UnresolvedRef::new(&type_id, clean, RelationshipKind::DependsOn)
                                .with_line(line_no),
                        );
                    }
                }
            } else if let Some(rest) = trimmed.strip_prefix("@model ") {
                let model = rest.split('<').next().unwrap_or(rest).trim();
                if !model.is_empty()
                    && seen_refs.insert((model.to_owned(), RelationshipKind::DependsOn))
                {
                    pf.add_unresolved(
                        UnresolvedRef::new(&type_id, model, RelationshipKind::DependsOn)
                            .with_line(line_no),
                    );
                }
            } else if let Some(rest) = trimmed.strip_prefix("@inherits ") {
                let base = rest.split('<').next().unwrap_or(rest).trim();
                if !base.is_empty()
                    && seen_refs.insert((base.to_owned(), RelationshipKind::InheritsFrom))
                {
                    pf.add_unresolved(
                        UnresolvedRef::new(&type_id, base, RelationshipKind::InheritsFrom)
                            .with_line(line_no),
                    );
                }
            } else if trimmed.starts_with("<%@") {
                // ASP.NET WebForms `<%@ Page Inherits="MyApp.OrdersPage" %>`
                if let Some(base) = extract_xml_attr(trimmed, "Inherits")
                    && seen_refs.insert((base.to_owned(), RelationshipKind::InheritsFrom))
                {
                    pf.add_unresolved(
                        UnresolvedRef::new(&type_id, base, RelationshipKind::InheritsFrom)
                            .with_line(line_no),
                    );
                }
            }

            // Scan PascalCase Blazor component references (`<OrderCard ...>`)
            scan_razor_component_tags(trimmed, line_no, &type_id, &mut seen_refs, &mut pf);
        }

        // Extract `@code { ... }` / `@functions { ... }` blocks and parse via CSharpParser
        let code_blocks = extract_razor_code_blocks(ctx.source);
        if !code_blocks.is_empty() {
            let synthetic_cs = format!("public partial class {comp_name} {{\n{code_blocks}\n}}\n");
            let mut cs_ctx = ParseContext::new(ctx.file_path, &synthetic_cs);
            cs_ctx.project_name = ctx.project_name;
            if let Ok(cs_pf) = self.cs.parse(&cs_ctx) {
                for n in cs_pf.nodes {
                    if n.kind != NodeKind::File && seen_nodes.insert(n.id.clone()) {
                        pf.add_node(n);
                    }
                }
                for e in cs_pf.edges {
                    add_edge_once(&mut pf, &mut seen_edges, &e.from_id, &e.to_id, e.kind);
                }
                for u in cs_pf.unresolved_refs {
                    pf.add_unresolved(u);
                }
            }
        }

        Ok(pf)
    }
}

fn component_name_from_path(rel_path: &str) -> String {
    let fname = rel_path.rsplit(['/', '\\']).next().unwrap_or(rel_path);
    fname.split('.').next().unwrap_or(fname).to_owned()
}

fn extract_quoted(s: &str) -> Option<&str> {
    let start = s.find('"')?;
    let end = s[start + 1..].find('"')?;
    let inner = &s[start + 1..start + 1 + end];
    (!inner.is_empty()).then_some(inner)
}

fn extract_xml_attr<'a>(line: &'a str, attr: &str) -> Option<&'a str> {
    let idx = line.find(attr)?;
    let rest = &line[idx + attr.len()..];
    let after_eq = rest.trim_start().strip_prefix('=')?.trim_start();
    let quote = after_eq.chars().next().filter(|&c| c == '"' || c == '\'')?;
    let inner = &after_eq[1..];
    let end = inner.find(quote)?;
    let val = inner[..end].trim();
    (!val.is_empty()).then_some(val)
}

fn scan_razor_component_tags(
    line: &str,
    line_no: u32,
    owner_id: &str,
    seen_refs: &mut FxHashSet<(String, RelationshipKind)>,
    pf: &mut ParsedFile,
) {
    let bytes = line.as_bytes();
    let mut i = 0;
    while i + 2 < bytes.len() {
        if bytes[i] == b'<' && bytes[i + 1].is_ascii_uppercase() {
            let start = i + 1;
            let mut end = start + 1;
            while end < bytes.len()
                && (bytes[end].is_ascii_alphanumeric() || bytes[end] == b'_' || bytes[end] == b'.')
            {
                end += 1;
            }
            if end < bytes.len()
                && matches!(bytes[end], b' ' | b'\t' | b'>' | b'/')
                && end - start >= 2
            {
                let tag = &line[start..end];
                if seen_refs.insert((tag.to_owned(), RelationshipKind::Renders)) {
                    pf.add_unresolved(
                        UnresolvedRef::new(owner_id, tag, RelationshipKind::Renders)
                            .with_line(line_no),
                    );
                }
            }
            i = end;
            continue;
        }
        i += 1;
    }
}

fn extract_razor_code_blocks(source: &str) -> String {
    let mut out = String::new();
    let bytes = source.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        let matched = if bytes[i..].starts_with(b"@code") {
            Some(5)
        } else if bytes[i..].starts_with(b"@functions") {
            Some(10)
        } else {
            None
        };
        if let Some(kw_len) = matched {
            let mut j = i + kw_len;
            while j < bytes.len() && bytes[j].is_ascii_whitespace() {
                j += 1;
            }
            if j < bytes.len() && bytes[j] == b'{' {
                let start = j + 1;
                let mut depth = 1i32;
                j += 1;
                while j < bytes.len() && depth > 0 {
                    if bytes[j] == b'{' {
                        depth += 1;
                    } else if bytes[j] == b'}' {
                        depth -= 1;
                    }
                    j += 1;
                }
                if depth == 0 && j > start {
                    out.push_str(&source[start..j - 1]);
                    out.push('\n');
                }
                i = j;
                continue;
            }
        }
        i += 1;
    }
    out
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
    fn parses_blazor_razor_page_inject_components_and_code_block() {
        let src = r#"
@page "/orders/{id}"
@using Acme.Services
@inject IOrderService OrderService

<OrderHeader Title="Orders" />
<OrderGrid Items="@_orders" />

@code {
    private async Task LoadOrdersAsync()
    {
        await OrderService.GetAllAsync();
    }
}
"#;
        let ctx = ParseContext::new("Pages/Orders.razor", src);
        let pf = RazorParser::new().parse(&ctx).expect("Razor parse");

        assert!(pf.nodes.iter().any(|n| n.kind == NodeKind::Type && n.name == "Orders"));
        assert!(pf.nodes.iter().any(|n| n.kind == NodeKind::Endpoint && n.name == "GET /orders/{id}"));
        assert!(pf.nodes.iter().any(|n| n.kind == NodeKind::Function && n.name == "LoadOrdersAsync"));
        assert!(pf.unresolved_refs.iter().any(|r| r.kind == RelationshipKind::DependsOn && r.target_name == "Acme.Services"));
        assert!(pf.unresolved_refs.iter().any(|r| r.kind == RelationshipKind::DependsOn && r.target_name == "IOrderService"));
        assert!(pf.unresolved_refs.iter().any(|r| r.kind == RelationshipKind::Renders && r.target_name == "OrderHeader"));
        assert!(pf.unresolved_refs.iter().any(|r| r.kind == RelationshipKind::Renders && r.target_name == "OrderGrid"));
    }
}
