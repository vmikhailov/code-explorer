//! Pure-Rust SAP ABAP / ABAP Objects parser (`.abap`, including abapGit `.clas.abap`,
//! `.intf.abap`, `.prog.abap`, `.fugr.abap`).
//!
//! Extracts `REPORT`/`PROGRAM` entry points (`EntryPoint`), `CLASS`/`INTERFACE` types with
//! `INHERITING FROM` and `INTERFACES` (`InheritsFrom`), `METHOD`/`FORM`/`FUNCTION` routines
//! (`Function`), `INCLUDE` dependencies (`DependsOn`), `CALL FUNCTION`/`CALL METHOD`/`PERFORM`
//! calls (`Calls`), OpenSQL table access (`SELECT`/`INSERT`/`UPDATE`/`DELETE`/`MODIFY` ->
//! `Table` + `QueriesDb`), and outbound HTTP URLs (`ExternalService`).

use ce_ontology::{NodeKind, RelationshipKind};
use ce_parsers_shared::{
    emit_external_service_call, extract_file_node, ids, is_test_file_path, ExtractedEdge,
    ExtractedNode, LanguageParser, ParseContext, ParseResult, ParsedFile, UnresolvedRef,
};
use rustc_hash::FxHashSet;
use serde_json::json;

/// Pure-Rust SAP ABAP parser (`.abap`).
#[derive(Debug, Default, Clone, Copy)]
pub struct AbapParser;

impl LanguageParser for AbapParser {
    fn name(&self) -> &'static str {
        "abap"
    }

    fn extensions(&self) -> &'static [&'static str] {
        &["abap"]
    }

    fn is_test_file(&self, rel_path: &str) -> bool {
        let lower = rel_path.to_ascii_lowercase();
        lower.contains(".testclasses.")
            || lower.ends_with("_test.abap")
            || is_test_file_path(rel_path)
    }

    fn semantic_profile(&self) -> &'static ce_parsers_shared::LanguageSemanticProfile {
        &crate::profiles::GENERIC_CODE_TIER2_PROFILE
    }

    fn parse(&self, ctx: &ParseContext<'_>) -> ParseResult<ParsedFile> {
        let mut pf = ParsedFile::new(ctx.file_path, self.name());
        pf.add_node(extract_file_node(ctx, self.name()));

        let file_id = ctx.file_id();
        let is_test = self.is_test_file(ctx.file_path);
        let project_name = ctx.project_name.unwrap_or(ctx.file_path);

        let mut current_type: Option<(String, String)> = None;
        let mut current_fn: Option<String> = None;
        let mut seen_nodes: FxHashSet<String> = FxHashSet::default();
        let mut seen_edges: FxHashSet<(String, String, RelationshipKind)> = FxHashSet::default();
        let mut seen_imports: FxHashSet<String> = FxHashSet::default();
        let mut seen_calls: FxHashSet<(String, String)> = FxHashSet::default();

        for (idx, raw_line) in ctx.source.lines().enumerate() {
            let line_no = idx as u32 + 1;
            // Full-line ABAP comment starts with `*` in column 0
            if raw_line.starts_with('*') {
                continue;
            }
            // Inline comment starts with `"`
            let code = strip_abap_comment(raw_line).trim();
            if code.is_empty() {
                continue;
            }

            // Check outbound HTTP URLs in single-quoted or backtick literals
            check_abap_http_urls(
                code,
                ctx.file_path,
                current_fn.as_deref().unwrap_or(&file_id),
                line_no,
                &mut pf,
            );

            let tokens: Vec<&str> = code
                .split(|c: char| c.is_whitespace() || matches!(c, '.' | ',' | ':' | '(' | ')'))
                .filter(|t| !t.is_empty())
                .collect();
            if tokens.is_empty() {
                continue;
            }
            let kw0 = tokens[0].to_ascii_uppercase();

            match kw0.as_str() {
                "REPORT" | "PROGRAM" => {
                    if let Some(&name) = tokens.get(1) {
                        let ep_id = ids::entrypoint_id(project_name, "abap", name);
                        if seen_nodes.insert(ep_id.clone()) {
                            pf.add_node(
                                ExtractedNode::new(&ep_id, NodeKind::EntryPoint, name)
                                    .with_path(ctx.file_path)
                                    .with_file_path(ctx.file_path)
                                    .with_language("abap")
                                    .with_line_range(line_no, line_no),
                            );
                        }
                        add_edge_once(
                            &mut pf,
                            &mut seen_edges,
                            &file_id,
                            &ep_id,
                            RelationshipKind::Contains,
                        );
                    }
                }
                "INCLUDE" => {
                    if let Some(&target) = tokens.get(1)
                        && seen_imports.insert(target.to_ascii_lowercase())
                    {
                        pf.add_unresolved(
                            UnresolvedRef::new(&file_id, target, RelationshipKind::DependsOn)
                                .with_line(line_no),
                        );
                    }
                }
                "CLASS" | "INTERFACE" => {
                    if let Some(&name) = tokens.get(1) {
                        // Skip forward declarations like `CLASS lcl_foo DEFINITION DEFERRED.`
                        let upper_code = code.to_ascii_uppercase();
                        if upper_code.contains("DEFERRED") || upper_code.contains("LOAD") {
                            continue;
                        }
                        let type_id = ids::type_id(ctx.file_path, name);
                        let tkind = if kw0 == "INTERFACE" {
                            "interface"
                        } else {
                            "class"
                        };
                        if seen_nodes.insert(type_id.clone()) {
                            pf.add_node(
                                ExtractedNode::new(&type_id, NodeKind::Type, name)
                                    .with_path(ctx.file_path)
                                    .with_file_path(ctx.file_path)
                                    .with_language("abap")
                                    .with_symbol(name)
                                    .with_line_range(line_no, line_no)
                                    .with_prop("type_kind", json!(tkind))
                                    .with_prop("is_test", json!(is_test || upper_code.contains("FOR TESTING"))),
                            );
                        }
                        add_edge_once(
                            &mut pf,
                            &mut seen_edges,
                            &file_id,
                            &type_id,
                            RelationshipKind::Contains,
                        );

                        // `INHERITING FROM <base>`
                        for w in tokens.windows(3) {
                            if w[0].eq_ignore_ascii_case("INHERITING")
                                && w[1].eq_ignore_ascii_case("FROM")
                            {
                                pf.add_unresolved(
                                    UnresolvedRef::new(
                                        &type_id,
                                        w[2],
                                        RelationshipKind::InheritsFrom,
                                    )
                                    .with_line(line_no),
                                );
                            }
                        }
                        current_type = Some((name.to_owned(), type_id));
                    }
                }
                "ENDCLASS" | "ENDINTERFACE" => {
                    current_type = None;
                    current_fn = None;
                }
                "INTERFACES" => {
                    if let Some((_, ref type_id)) = current_type
                        && let Some(&iface) = tokens.get(1)
                    {
                        pf.add_unresolved(
                            UnresolvedRef::new(type_id, iface, RelationshipKind::InheritsFrom)
                                .with_line(line_no),
                        );
                    }
                }
                "METHOD" | "FORM" | "FUNCTION" => {
                    if let Some(&name_raw) = tokens.get(1) {
                        let name = name_raw.trim_matches('\'');
                        if !name.is_empty() {
                            let qualified = if let Some((ref tname, _)) = current_type {
                                format!("{tname}.{name}")
                            } else {
                                name.to_owned()
                            };
                            let fn_id = ids::function_id(ctx.file_path, &qualified);
                            let owner = current_type
                                .as_ref()
                                .map_or(file_id.as_str(), |(_, id)| id.as_str())
                                .to_owned();
                            if seen_nodes.insert(fn_id.clone()) {
                                pf.add_node(
                                    ExtractedNode::new(&fn_id, NodeKind::Function, name)
                                        .with_path(ctx.file_path)
                                        .with_file_path(ctx.file_path)
                                        .with_language("abap")
                                        .with_symbol(&qualified)
                                        .with_line_range(line_no, line_no)
                                        .with_prop("is_test", json!(is_test)),
                                );
                            }
                            add_edge_once(
                                &mut pf,
                                &mut seen_edges,
                                &owner,
                                &fn_id,
                                RelationshipKind::Contains,
                            );
                            current_fn = Some(fn_id);
                        }
                    }
                }
                "ENDMETHOD" | "ENDFORM" | "ENDFUNCTION" => {
                    current_fn = None;
                }
                "CALL" => {
                    if tokens.len() >= 3
                        && (tokens[1].eq_ignore_ascii_case("FUNCTION")
                            || tokens[1].eq_ignore_ascii_case("METHOD"))
                    {
                        let target = tokens[2].trim_matches('\'');
                        let short = target.rsplit(['>', '~']).next().unwrap_or(target);
                        if !short.is_empty() && short.len() <= 80 {
                            let src_id = current_fn.as_deref().unwrap_or(&file_id).to_owned();
                            if seen_calls.insert((src_id.clone(), short.to_owned())) {
                                pf.add_unresolved(
                                    UnresolvedRef::new(&src_id, short, RelationshipKind::Calls)
                                        .with_line(line_no),
                                );
                            }
                        }
                    }
                }
                "PERFORM" => {
                    if let Some(&target) = tokens.get(1) {
                        let src_id = current_fn.as_deref().unwrap_or(&file_id).to_owned();
                        if seen_calls.insert((src_id.clone(), target.to_owned())) {
                            pf.add_unresolved(
                                UnresolvedRef::new(&src_id, target, RelationshipKind::Calls)
                                    .with_line(line_no),
                            );
                        }
                    }
                }
                "SELECT" | "INSERT" | "UPDATE" | "DELETE" | "MODIFY" => {
                    if let Some(tbl) = extract_abap_opensql_table(&kw0, &tokens) {
                        let tbl_id = ids::table_id(tbl);
                        if seen_nodes.insert(tbl_id.clone()) {
                            pf.add_node(
                                ExtractedNode::new(&tbl_id, NodeKind::Table, tbl)
                                    .with_path(ctx.file_path)
                                    .with_file_path(ctx.file_path)
                                    .with_language("abap")
                                    .with_line_range(line_no, line_no)
                                    .with_prop("orm", json!("opensql")),
                            );
                        }
                        let src_id = current_fn
                            .as_deref()
                            .or_else(|| current_type.as_ref().map(|(_, id)| id.as_str()))
                            .unwrap_or(&file_id)
                            .to_owned();
                        add_edge_once(
                            &mut pf,
                            &mut seen_edges,
                            &src_id,
                            &tbl_id,
                            RelationshipKind::QueriesDb,
                        );
                    }
                }
                _ => {}
            }
        }

        Ok(pf)
    }
}

fn strip_abap_comment(line: &str) -> &str {
    let mut in_single = false;
    for (i, b) in line.bytes().enumerate() {
        if b == b'\'' {
            in_single = !in_single;
        } else if b == b'"' && !in_single {
            return &line[..i];
        }
    }
    line
}

fn extract_abap_opensql_table<'a>(kw0: &str, tokens: &[&'a str]) -> Option<&'a str> {
    let candidate = match kw0 {
        "SELECT" => tokens
            .windows(2)
            .find(|w| w[0].eq_ignore_ascii_case("FROM"))
            .map(|w| w[1]),
        "INSERT" => {
            if tokens.get(1).is_some_and(|t| t.eq_ignore_ascii_case("INTO")) {
                tokens.get(2).copied()
            } else {
                tokens.get(1).copied()
            }
        }
        "DELETE" => {
            if tokens.get(1).is_some_and(|t| t.eq_ignore_ascii_case("FROM")) {
                tokens.get(2).copied()
            } else {
                None
            }
        }
        "UPDATE" | "MODIFY" => tokens.get(1).copied(),
        _ => None,
    }?;

    let clean = candidate.trim_matches(|c| c == '(' || c == ')');
    // Skip ABAP internal table / memory operations (`TABLE`, `SCREEN`, `REPORT`, etc.)
    if clean.is_empty()
        || clean.starts_with('@')
        || clean.starts_with('<')
        || matches!(
            clean.to_ascii_uppercase().as_str(),
            "TABLE" | "INTERNAL" | "SCREEN" | "CURRENT" | "LINE" | "REPORT" | "MEMORY" | "INITIAL"
        )
    {
        return None;
    }
    Some(clean)
}

fn check_abap_http_urls(
    code: &str,
    file_path: &str,
    src_id: &str,
    line: u32,
    pf: &mut ParsedFile,
) {
    let mut rest = code;
    while let Some(start) = rest.find('\'') {
        let after = &rest[start + 1..];
        let Some(end) = after.find('\'') else { break };
        let lit = &after[..end];
        if (lit.starts_with("http://") || lit.starts_with("https://"))
            && let Some(parsed) = ce_parsers_shared::uri::parse_uri(lit)
        {
            let host = match parsed.port {
                Some(p) => format!("{}:{p}", parsed.host),
                None => parsed.host.to_owned(),
            };
            emit_external_service_call(pf, file_path, src_id, &host, "HTTP", lit, line);
        }
        rest = &after[end + 1..];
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
    fn parses_abap_class_methods_opensql_and_rfc_calls() {
        let src = r#"
* Order processing class
CLASS zcl_order_service DEFINITION PUBLIC INHERITING FROM zcl_base_service.
  PUBLIC SECTION.
    INTERFACES zif_order_api.
    METHODS fetch_orders.
ENDCLASS.

CLASS zcl_order_service IMPLEMENTATION.
  METHOD fetch_orders.
    SELECT vbeln, netwr FROM vbak INTO TABLE @DATA(lt_orders).
    CALL FUNCTION 'BAPI_SALESORDER_GETLIST'.
    DATA(lv_url) = 'https://sap-gw.internal:8443/odata/orders'.
  ENDMETHOD.
ENDCLASS.
"#;
        let ctx = ParseContext::new("src/zcl_order_service.clas.abap", src);
        let pf = AbapParser.parse(&ctx).expect("ABAP parse");

        assert!(pf.nodes.iter().any(|n| n.kind == NodeKind::Type && n.name == "zcl_order_service"));
        assert!(pf.nodes.iter().any(|n| n.kind == NodeKind::Function && n.name == "fetch_orders"));
        assert!(pf.nodes.iter().any(|n| n.kind == NodeKind::Table && n.name == "vbak"));
        assert!(pf.nodes.iter().any(|n| n.kind == NodeKind::ExternalService && n.name == "sap-gw.internal:8443"));
        assert!(pf.unresolved_refs.iter().any(|r| r.kind == RelationshipKind::InheritsFrom && r.target_name == "zcl_base_service"));
        assert!(pf.unresolved_refs.iter().any(|r| r.kind == RelationshipKind::InheritsFrom && r.target_name == "zif_order_api"));
        assert!(pf.unresolved_refs.iter().any(|r| r.kind == RelationshipKind::Calls && r.target_name == "BAPI_SALESORDER_GETLIST"));
    }
}
