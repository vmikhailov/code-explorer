//! Pure UAST OpenCypher parser (`.cypher`) backed by our native `cypher-sql` AST parser.
//!
//! Splits multi-statement `.cypher` files, parses read queries through [`cypher_sql::parser::Parser`]
//! (extracting node labels, relationship types, `$parameters`, and read/write operation kinds),
//! and gracefully extracts labels/relationships/parameters from Neo4j write/DDL scripts
//! (`CREATE`, `MERGE`, `SET`, `DELETE`, `CALL`) without false-positive syntax errors.

use std::collections::BTreeSet;

use ce_parser_sdk::{
    FileParser, ParseContext, ParseResult, ParserId, line_span, subslice_offset,
};
use ce_uast::{
    LiteralSyntaxKind, NodeId, NodePayload, SourceSlice, SqlOperationKind, TextSpan, UastArena,
};
use cypher_sql::ast::{Expr, MatchClause, PathPattern, Query};

pub const ID: ParserId = ParserId("cypher");

#[derive(Debug, Default, Clone, Copy)]
pub struct CypherParser;

impl FileParser for CypherParser {
    #[inline]
    fn id(&self) -> ParserId {
        ID
    }

    #[inline]
    fn extensions(&self) -> &'static [&'static str] {
        &["cypher"]
    }

    #[inline]
    fn supports_live_uast_hooks(&self) -> bool {
        true
    }

    fn parse_to_uast(&self, ctx: &ParseContext<'_>) -> ParseResult<(UastArena, NodeId)> {
        let source = ctx.source;
        let mut arena = UastArena::with_capacity((source.len() / 48).max(16));
        let mut top_kids = Vec::new();
        let line_starts = build_line_starts(source);

        for chunk in split_cypher_statements(source) {
            let trimmed = chunk.trim();
            if trimmed.is_empty() {
                continue;
            }
            let body = strip_leading_comments(trimmed);
            if body.is_empty() {
                continue;
            }

            let off = subslice_offset(source, trimmed);
            let start_line = line_for_offset(&line_starts, off);
            let end_line = line_for_offset(&line_starts, off + trimmed.len());
            let sp = TextSpan {
                start_byte: off as u32,
                end_byte: (off + trimmed.len()) as u32,
                start_line,
                start_col: 0,
                end_line,
                end_col: 0,
            };

            let op = classify_cypher_op(body);
            let mut labels = BTreeSet::<String>::new();
            let mut rel_types = BTreeSet::<String>::new();
            let mut params = BTreeSet::<String>::new();

            let mut p = cypher_sql::parser::Parser::new(body);
            if let Ok(query) = p.parse() {
                collect_query_metadata(&query, &mut labels, &mut rel_types, &mut params);
            } else {
                // Neo4j write / DDL statements (`CREATE`, `MERGE`, `SET`, `DELETE`, `CREATE INDEX`,
                // `CALL db.labels()`) are intentionally outside `cypher-sql`'s read-only subset;
                // fall back to lightweight structural scanning for labels/rels/params.
                scan_cypher_metadata_fallback(body, &mut labels, &mut rel_types, &mut params);
            }

            top_kids.push(arena.alloc(
                sp,
                NodePayload::SqlStatement {
                    operation: op,
                    raw_sql: SourceSlice::new(off, off + trimmed.len()),
                },
            ));

            // Emit structured metadata annotations for Layer 4 Cypher query enrichment.
            let mut arg_nodes = Vec::new();
            let op_lit = arena.intern_str(cypher_op_label(op));
            arg_nodes.push(arena.alloc(
                line_span(off, off + trimmed.len(), start_line),
                NodePayload::LiteralExpression {
                    kind: LiteralSyntaxKind::String,
                    value: op_lit,
                },
            ));
            for lbl in &labels {
                let s = arena.intern_str(&format!("label:{lbl}"));
                arg_nodes.push(arena.alloc(
                    sp,
                    NodePayload::LiteralExpression {
                        kind: LiteralSyntaxKind::String,
                        value: s,
                    },
                ));
            }
            for rt in &rel_types {
                let s = arena.intern_str(&format!("rel:{rt}"));
                arg_nodes.push(arena.alloc(
                    sp,
                    NodePayload::LiteralExpression {
                        kind: LiteralSyntaxKind::String,
                        value: s,
                    },
                ));
            }
            for pm in &params {
                let s = arena.intern_str(&format!("param:{pm}"));
                arg_nodes.push(arena.alloc(
                    sp,
                    NodePayload::LiteralExpression {
                        kind: LiteralSyntaxKind::String,
                        value: s,
                    },
                ));
            }
            let args = arena.push_children(&arg_nodes);
            let ann_name = arena.intern_str("cypher:query");
            top_kids.push(arena.alloc(
                sp,
                NodePayload::Annotation {
                    name: ann_name,
                    arguments: args,
                },
            ));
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

fn cypher_op_label(op: SqlOperationKind) -> &'static str {
    match op {
        SqlOperationKind::Select => "MATCH",
        SqlOperationKind::Insert => "CREATE",
        SqlOperationKind::Update | SqlOperationKind::Merge => "MERGE",
        SqlOperationKind::Delete => "DELETE",
        SqlOperationKind::CreateTable | SqlOperationKind::DropTable => "DDL",
        SqlOperationKind::Exec => "CALL",
        _ => "QUERY",
    }
}

fn classify_cypher_op(body: &str) -> SqlOperationKind {
    let upper = body.to_ascii_uppercase();
    let first = upper
        .split(|c: char| !c.is_ascii_alphabetic())
        .find(|s| !s.is_empty())
        .unwrap_or("");
    match first {
        "MATCH" | "OPTIONAL" | "RETURN" | "WITH" | "UNWIND" => {
            if upper.contains("DELETE ") || upper.contains("DETACH DELETE") {
                SqlOperationKind::Delete
            } else if upper.contains("MERGE ") || upper.contains("\nSET ") || upper.contains(" SET ") {
                SqlOperationKind::Merge
            } else if upper.contains("CREATE ") {
                SqlOperationKind::Insert
            } else {
                SqlOperationKind::Select
            }
        }
        "CREATE" => {
            if upper.contains("CREATE CONSTRAINT")
                || upper.contains("CREATE INDEX")
                || upper.contains("CREATE FULLTEXT")
            {
                SqlOperationKind::CreateTable
            } else {
                SqlOperationKind::Insert
            }
        }
        "MERGE" => SqlOperationKind::Merge,
        "SET" | "REMOVE" => SqlOperationKind::Update,
        "DELETE" | "DETACH" => SqlOperationKind::Delete,
        "DROP" => SqlOperationKind::DropTable,
        "CALL" => SqlOperationKind::Exec,
        _ => SqlOperationKind::Unknown,
    }
}

fn collect_query_metadata(
    q: &Query<'_>,
    labels: &mut BTreeSet<String>,
    rels: &mut BTreeSet<String>,
    params: &mut BTreeSet<String>,
) {
    for m in &q.matches {
        collect_match(m, labels, rels, params);
    }
    for w in &q.with_clauses {
        for item in &w.items {
            collect_expr(&item.expression, labels, rels, params);
        }
        if let Some(ref wh) = w.r#where {
            collect_expr(wh, labels, rels, params);
        }
    }
    for u in &q.unwinds {
        collect_expr(&u.expression, labels, rels, params);
    }
    for c in &q.calls {
        collect_query_metadata(&c.subquery, labels, rels, params);
    }
    if let Some(ref wh) = q.r#where {
        collect_expr(wh, labels, rels, params);
    }
    for item in &q.return_clause.items {
        collect_expr(&item.expression, labels, rels, params);
    }
    for u in &q.unions {
        collect_query_metadata(&u.query, labels, rels, params);
    }
}

fn collect_match(
    m: &MatchClause<'_>,
    labels: &mut BTreeSet<String>,
    rels: &mut BTreeSet<String>,
    params: &mut BTreeSet<String>,
) {
    for p in &m.paths {
        collect_path(p, labels, rels, params);
    }
    if let Some(ref wh) = m.r#where {
        collect_expr(wh, labels, rels, params);
    }
}

fn collect_path(
    p: &PathPattern<'_>,
    labels: &mut BTreeSet<String>,
    rels: &mut BTreeSet<String>,
    params: &mut BTreeSet<String>,
) {
    for lbl in &p.head.labels {
        if !lbl.is_empty() {
            labels.insert(lbl.as_ref().to_owned());
        }
    }
    for (_, e) in &p.head.properties {
        collect_expr(e, labels, rels, params);
    }
    for step in &p.chain {
        for rt in &step.relationship.types {
            if !rt.is_empty() {
                rels.insert(rt.as_ref().to_owned());
            }
        }
        for (_, e) in &step.relationship.properties {
            collect_expr(e, labels, rels, params);
        }
        for lbl in &step.target.labels {
            if !lbl.is_empty() {
                labels.insert(lbl.as_ref().to_owned());
            }
        }
        for (_, e) in &step.target.properties {
            collect_expr(e, labels, rels, params);
        }
    }
}

fn collect_expr(
    e: &Expr<'_>,
    labels: &mut BTreeSet<String>,
    rels: &mut BTreeSet<String>,
    params: &mut BTreeSet<String>,
) {
    match e {
        Expr::Parameter(p) => {
            if !p.is_empty() {
                params.insert(p.as_ref().to_owned());
            }
        }
        Expr::HasLabel { node, label } => {
            collect_expr(node, labels, rels, params);
            if !label.is_empty() {
                labels.insert(label.as_ref().to_owned());
            }
        }
        Expr::Binary { left, right, .. } => {
            collect_expr(left, labels, rels, params);
            collect_expr(right, labels, rels, params);
        }
        Expr::Unary { operand, .. } => collect_expr(operand, labels, rels, params),
        Expr::FunctionCall { args, .. } => {
            for a in args {
                collect_expr(a, labels, rels, params);
            }
        }
        Expr::List(items) => {
            for it in items {
                collect_expr(it, labels, rels, params);
            }
        }
        Expr::Map(entries) => {
            for (_, v) in entries {
                collect_expr(v, labels, rels, params);
            }
        }
        Expr::Pattern(p) => collect_path(p, labels, rels, params),
        Expr::PatternComprehension {
            path,
            filter,
            projection,
        } => {
            collect_path(path, labels, rels, params);
            if let Some(f) = filter {
                collect_expr(f, labels, rels, params);
            }
            collect_expr(projection, labels, rels, params);
        }
        Expr::ListPredicate { list, predicate, .. } => {
            collect_expr(list, labels, rels, params);
            collect_expr(predicate, labels, rels, params);
        }
        Expr::ListComprehension {
            list,
            filter,
            projection,
            ..
        } => {
            collect_expr(list, labels, rels, params);
            if let Some(f) = filter {
                collect_expr(f, labels, rels, params);
            }
            if let Some(pr) = projection {
                collect_expr(pr, labels, rels, params);
            }
        }
        Expr::Case {
            test,
            when_branches,
            else_expr,
        } => {
            if let Some(t) = test {
                collect_expr(t, labels, rels, params);
            }
            for wb in when_branches {
                collect_expr(&wb.when, labels, rels, params);
                collect_expr(&wb.then, labels, rels, params);
            }
            if let Some(el) = else_expr {
                collect_expr(el, labels, rels, params);
            }
        }
        Expr::MapProjection { base, elements } => {
            collect_expr(base, labels, rels, params);
            for el in elements {
                if let Some(ref v) = el.value {
                    collect_expr(v, labels, rels, params);
                }
            }
        }
        Expr::Reduce {
            initial,
            list,
            expression,
            ..
        } => {
            collect_expr(initial, labels, rels, params);
            collect_expr(list, labels, rels, params);
            collect_expr(expression, labels, rels, params);
        }
        Expr::ListSlice { list, from, to } => {
            collect_expr(list, labels, rels, params);
            if let Some(f) = from {
                collect_expr(f, labels, rels, params);
            }
            if let Some(t) = to {
                collect_expr(t, labels, rels, params);
            }
        }
        Expr::ExistsSubquery {
            matches,
            r#where,
            full_query,
        }
        | Expr::CountSubquery {
            matches,
            r#where,
            full_query,
        } => {
            for m in matches {
                collect_match(m, labels, rels, params);
            }
            if let Some(w) = r#where {
                collect_expr(w, labels, rels, params);
            }
            if let Some(fq) = full_query {
                collect_query_metadata(fq, labels, rels, params);
            }
        }
        Expr::Identifier(_) | Expr::PropertyAccess { .. } | Expr::Literal(_) | Expr::Wildcard => {}
    }
}

fn scan_cypher_metadata_fallback(
    body: &str,
    labels: &mut BTreeSet<String>,
    rels: &mut BTreeSet<String>,
    params: &mut BTreeSet<String>,
) {
    let bytes = body.as_bytes();
    let mut i = 0usize;
    let mut in_bracket = false;
    let mut in_paren = false;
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
        if b == b'\'' || b == b'"' {
            quote = Some(b);
            i += 1;
            continue;
        }
        match b {
            b'(' => in_paren = true,
            b')' => in_paren = false,
            b'[' => in_bracket = true,
            b']' => in_bracket = false,
            b'$' if i + 1 < bytes.len() && (bytes[i + 1].is_ascii_alphabetic() || bytes[i + 1] == b'_') => {
                let start = i + 1;
                let mut end = start + 1;
                while end < bytes.len() && (bytes[end].is_ascii_alphanumeric() || bytes[end] == b'_') {
                    end += 1;
                }
                params.insert(body[start..end].to_owned());
                i = end;
                continue;
            }
            b':' if (in_paren || in_bracket)
                && i + 1 < bytes.len()
                && bytes[i + 1].is_ascii_alphabetic() =>
            {
                let start = i + 1;
                let mut end = start + 1;
                while end < bytes.len() && (bytes[end].is_ascii_alphanumeric() || bytes[end] == b'_') {
                    end += 1;
                }
                let ident = &body[start..end];
                if in_bracket {
                    rels.insert(ident.to_owned());
                } else {
                    labels.insert(ident.to_owned());
                }
                i = end;
                continue;
            }
            _ => {}
        }
        i += 1;
    }
}

fn split_cypher_statements(source: &str) -> Vec<&str> {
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
        if b == b'/' && i + 1 < bytes.len() && bytes[i + 1] == b'*' {
            i += 2;
            while i + 1 < bytes.len() && !(bytes[i] == b'*' && bytes[i + 1] == b'/') {
                i += 1;
            }
            i = (i + 2).min(bytes.len());
            continue;
        }
        if b == b'\'' || b == b'"' || b == b'`' {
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

fn strip_leading_comments(mut s: &str) -> &str {
    loop {
        s = s.trim_start();
        if s.starts_with("//") {
            match s.find('\n') {
                Some(nl) => s = &s[nl + 1..],
                None => return "",
            }
        } else if s.starts_with("/*") {
            match s.find("*/") {
                Some(end) => s = &s[end + 2..],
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
    fn parses_read_and_write_cypher_statements_via_cypher_sql() {
        let src = r#"
// Find callers of a function
MATCH (caller:Function)-[:CALLS]->(callee:Function)
WHERE callee.name = $targetName
RETURN caller.name, callee.name;

MERGE (p:Project {name: $proj})-[:DEPENDS_ON]->(lib:Library {name: 'serde'});
"#;
        let ctx = ParseContext::new("queries/callers.cypher", src);
        let (arena, root) = CypherParser.parse_to_uast(&ctx).expect("parse cypher");
        let mut ops = Vec::new();
        let mut meta = Vec::new();
        arena.walk_preorder_pruning(root, |id| {
            if let Some(node) = arena.get(id) {
                match &node.payload {
                    NodePayload::SqlStatement { operation, .. } => ops.push(*operation),
                    NodePayload::Annotation { name, arguments }
                        if arena.slice_trimmed(*name, src) == "cypher:query" =>
                    {
                        for &aid in arena.children_of(*arguments) {
                            if let Some(an) = arena.get(aid)
                                && let NodePayload::LiteralExpression { value, .. } = &an.payload
                            {
                                meta.push(arena.slice_trimmed(*value, src).to_owned());
                            }
                        }
                    }
                    _ => {}
                }
            }
            true
        });
        assert_eq!(ops, vec![SqlOperationKind::Select, SqlOperationKind::Merge]);
        assert!(meta.contains(&"label:Function".to_owned()));
        assert!(meta.contains(&"rel:CALLS".to_owned()));
        assert!(meta.contains(&"param:targetName".to_owned()));
        assert!(meta.contains(&"label:Project".to_owned()));
        assert!(meta.contains(&"rel:DEPENDS_ON".to_owned()));
    }
}
