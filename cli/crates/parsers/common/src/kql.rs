//! Pure UAST Kusto Query Language (KQL) parser (`.kql`).
//!
//! Lowers `let <name> = ...;` variable bindings (`VariableDeclaration`), tabular query
//! statements (`SqlStatement`), and referenced source/joined/union tables (`Annotation("kql:query")`).

use std::collections::BTreeSet;

use ce_parser_sdk::{FileParser, ParseContext, ParseResult, ParserId, line_span, subslice_offset};
use ce_uast::{
    LiteralSyntaxKind, NodeId, NodePayload, SourceSlice, SqlOperationKind, SyntaxModifiers,
    TextSpan, UastArena,
};

pub const ID: ParserId = ParserId("kql");

#[derive(Debug, Default, Clone, Copy)]
pub struct KqlParser;

impl FileParser for KqlParser {
    #[inline]
    fn id(&self) -> ParserId {
        ID
    }

    #[inline]
    fn extensions(&self) -> &'static [&'static str] {
        &["kql"]
    }

    #[inline]
    fn supports_live_uast_hooks(&self) -> bool {
        true
    }

    fn parse_to_uast(&self, ctx: &ParseContext<'_>) -> ParseResult<(UastArena, NodeId)> {
        let source = ctx.source;
        let mut arena = UastArena::with_capacity((source.len() / 48).max(16));
        let mut top_kids = Vec::new();
        let mut let_names = BTreeSet::<String>::new();
        let line_starts = build_line_starts(source);

        for chunk in split_kql_statements(source) {
            let trimmed = chunk.trim();
            let body = strip_leading_kql_comments(trimmed);
            if body.is_empty() {
                continue;
            }
            let off = subslice_offset(source, body);
            let start_line = line_for_offset(&line_starts, off);
            let end_line = line_for_offset(&line_starts, off + body.len());
            let sp = TextSpan {
                start_byte: off as u32,
                end_byte: (off + body.len()) as u32,
                start_line,
                start_col: 0,
                end_line,
                end_col: 0,
            };

            if let Some(rest) = body.strip_prefix("let ")
                && let Some((lhs, _)) = rest.split_once('=')
            {
                let var = lhs.trim();
                if is_ident(var) {
                    let_names.insert(var.to_owned());
                    let voff = subslice_offset(source, var);
                    top_kids.push(arena.alloc(
                        line_span(voff, voff + var.len(), start_line),
                        NodePayload::VariableDeclaration {
                            name: SourceSlice::new(voff, voff + var.len()),
                            modifiers: SyntaxModifiers::CONST,
                            is_global: false,
                            type_ref: None,
                            initializer: None,
                        },
                    ));
                    continue;
                }
            }

            let op = if body.starts_with('.') {
                SqlOperationKind::Exec
            } else {
                SqlOperationKind::Select
            };
            top_kids.push(arena.alloc(
                sp,
                NodePayload::SqlStatement {
                    operation: op,
                    raw_sql: SourceSlice::new(off, off + body.len()),
                },
            ));

            let tables = extract_kql_tables(body, &let_names);
            if !tables.is_empty() {
                let mut arg_nodes = Vec::with_capacity(tables.len());
                for t in &tables {
                    let ts = arena.intern_str(t);
                    arg_nodes.push(arena.alloc(
                        sp,
                        NodePayload::LiteralExpression {
                            kind: LiteralSyntaxKind::String,
                            value: ts,
                        },
                    ));
                }
                let args = arena.push_children(&arg_nodes);
                let ann_name = arena.intern_str("kql:query");
                top_kids.push(arena.alloc(
                    sp,
                    NodePayload::Annotation {
                        name: ann_name,
                        arguments: args,
                    },
                ));
            }
        }

        let children = arena.push_children(&top_kids);
        let doc_span = TextSpan {
            start_byte: 0,
            end_byte: source.len() as u32,
            start_line: 0,
            start_col: 0,
            end_line: line_starts.len().saturating_sub(1) as u32,
            end_col: 0,
        };
        let root = arena.alloc(doc_span, NodePayload::Document { children });
        arena.set_parents(children, root);
        arena.root = Some(root);
        Ok((arena, root))
    }
}

fn extract_kql_tables(body: &str, let_names: &BTreeSet<String>) -> Vec<String> {
    let mut tables = BTreeSet::new();
    let first_tok = body
        .split(|c: char| c.is_ascii_whitespace() || c == '|' || c == '(')
        .find(|s| !s.is_empty())
        .unwrap_or("");
    if is_table_ident(first_tok) && !let_names.contains(first_tok) {
        tables.insert(first_tok.to_owned());
    }

    // Look for `table("Name")` or `join ... (TableName` / `union TableA, TableB`
    let lower = body.to_ascii_lowercase();
    let mut pos = 0usize;
    while let Some(rel) = lower[pos..].find("join") {
        let after = pos + rel + 4;
        if let Some(paren) = body[after..].find('(') {
            let inner = body[after + paren + 1..].trim_start();
            let tok = inner
                .split(|c: char| c.is_ascii_whitespace() || c == '|' || c == ')')
                .next()
                .unwrap_or("");
            if is_table_ident(tok) && !let_names.contains(tok) {
                tables.insert(tok.to_owned());
            }
        }
        pos = after;
    }

    tables.into_iter().collect()
}

fn is_ident(s: &str) -> bool {
    !s.is_empty()
        && (s.as_bytes()[0].is_ascii_alphabetic() || s.as_bytes()[0] == b'_')
        && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
}

fn is_table_ident(s: &str) -> bool {
    if !is_ident(s) {
        return false;
    }
    !matches!(
        s.to_ascii_lowercase().as_str(),
        "let"
            | "print"
            | "range"
            | "datatable"
            | "union"
            | "set"
            | "declare"
            | "alias"
            | "restrict"
            | "where"
            | "summarize"
            | "project"
            | "extend"
            | "join"
            | "sort"
            | "order"
            | "top"
            | "take"
            | "limit"
            | "render"
    )
}

fn split_kql_statements(source: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let bytes = source.as_bytes();
    let mut start = 0usize;
    let mut i = 0usize;
    let mut quote: Option<u8> = None;

    while i < bytes.len() {
        let b = bytes[i];
        if let Some(q) = quote {
            if b == b'\\' {
                i += 2;
                continue;
            }
            if b == q {
                quote = None;
            }
            i += 1;
            continue;
        }
        if b == b'/' && i + 1 < bytes.len() && bytes[i + 1] == b'/' {
            while i < bytes.len() && bytes[i] != b'\n' {
                i += 1;
            }
            continue;
        }
        if b == b'\'' || b == b'"' {
            quote = Some(b);
            i += 1;
            continue;
        }
        if b == b';' {
            out.push(&source[start..i]);
            start = i + 1;
        }
        i += 1;
    }
    if start < source.len() {
        out.push(&source[start..]);
    }
    out
}

fn strip_leading_kql_comments(mut s: &str) -> &str {
    loop {
        s = s.trim_start();
        if s.starts_with("//") {
            match s.find('\n') {
                Some(nl) => s = &s[nl + 1..],
                None => return "",
            }
        } else {
            return s;
        }
    }
}

fn build_line_starts(source: &str) -> Vec<usize> {
    let mut starts = vec![0usize];
    for (idx, b) in source.bytes().enumerate() {
        if b == b'\n' {
            starts.push(idx + 1);
        }
    }
    starts
}

fn line_for_offset(line_starts: &[usize], offset: usize) -> u32 {
    match line_starts.binary_search(&offset) {
        Ok(i) => i as u32,
        Err(i) => i.saturating_sub(1) as u32,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_kql_let_bindings_and_table_queries() {
        let src = r#"
// API usage query
let lookback = 7d;
ApiManagementGatewayLogs
| where TimeGenerated > ago(lookback)
| join kind=inner (AzureActivity | project CorrelationId) on CorrelationId
| summarize count() by OperationName
"#;
        let ctx = ParseContext::new("queries/api-usage.kql", src);
        let (arena, root) = KqlParser.parse_to_uast(&ctx).expect("parse kql");
        let mut vars = Vec::new();
        let mut tables = Vec::new();
        arena.walk_preorder_pruning(root, |id| {
            if let Some(node) = arena.get(id) {
                match &node.payload {
                    NodePayload::VariableDeclaration { name, .. } => {
                        vars.push(arena.slice_trimmed(*name, src).to_owned());
                    }
                    NodePayload::Annotation { name, arguments }
                        if arena.slice_trimmed(*name, src) == "kql:query" =>
                    {
                        for &aid in arena.children_of(*arguments) {
                            if let Some(an) = arena.get(aid)
                                && let NodePayload::LiteralExpression { value, .. } = &an.payload
                            {
                                tables.push(arena.slice_trimmed(*value, src).to_owned());
                            }
                        }
                    }
                    _ => {}
                }
            }
            true
        });
        assert_eq!(vars, vec!["lookback"]);
        assert_eq!(tables, vec!["ApiManagementGatewayLogs", "AzureActivity"]);
    }
}
