//! Pure UAST SQL, PL/SQL, T-SQL & PL/pgSQL parser (`ce-parser-common`).
//!
//! Handles `.sql`, `.ddl`, `.dml`, and Oracle/SQL Server/PostgreSQL procedural packages & routines
//! (`.pks`, `.pkb`, `.pls`, `.plsql`, `.prc`, `.fnc`, `.trg`, `.vw`), emitting canonical
//! `TypeDeclaration` (packages), `FunctionDeclaration` (procedures/functions/triggers with nested
//! `SqlStatement`s), and top-level `SqlStatement` UAST nodes.

use ce_parser_sdk::{FileParser, ParseContext, ParseResult, ParserId, subslice_offset};
use ce_uast::{
    FunctionSyntaxKind, NodeId, NodePayload, NodeRange, SourceSlice, SqlOperationKind,
    SyntaxModifiers, TextSpan, TypeSyntaxKind, UastArena,
};

pub const ID: ParserId = ParserId("sql");

#[derive(Debug, Default, Clone, Copy)]
pub struct SqlParser;

impl FileParser for SqlParser {
    #[inline]
    fn id(&self) -> ParserId {
        ID
    }

    #[inline]
    fn extensions(&self) -> &'static [&'static str] {
        &[
            "sql", "ddl", "dml", "sq", "pgsql", "psql", "mysql", "pks", "pkb", "pls", "plsql",
            "prc", "fnc", "trg", "vw", "tps", "tpb", "sqm", "surql",
        ]
    }

    #[inline]
    fn is_callable_language(&self) -> bool {
        false
    }

    fn parse_to_uast(&self, ctx: &ParseContext<'_>) -> ParseResult<(UastArena, NodeId)> {
        let source = ctx.source;
        let mut arena = UastArena::with_capacity((source.len() / 64).max(16));
        let mut top_nodes = Vec::new();
        let mut current_pkg: Option<(String, TextSpan, Vec<NodeId>)> = None;
        let mut current_routine: Option<(String, FunctionSyntaxKind, TextSpan, Vec<NodeId>)> = None;

        for chunk in split_sql_statements(source) {
            let trimmed = strip_batch_markers(chunk);
            if trimmed.is_empty() {
                continue;
            }
            let off = subslice_offset(source, trimmed);
            let start_line = source.as_bytes()[..off]
                .iter()
                .filter(|&&b| b == b'\n')
                .count() as u32;
            let end_line = start_line
                + trimmed.as_bytes().iter().filter(|&&b| b == b'\n').count() as u32;
            let span = TextSpan {
                start_byte: off as u32,
                end_byte: (off + trimmed.len()) as u32,
                start_line,
                start_col: 0,
                end_line,
                end_col: 0,
            };

            let body = strip_leading_sql_comments(trimmed);
            let op = classify_sql_op(body);
            let sql_node = arena.alloc(
                span,
                NodePayload::SqlStatement {
                    operation: op,
                    raw_sql: SourceSlice::new(off, off + trimmed.len()),
                },
            );

            // Detect procedural DDL headers (PL/SQL PACKAGE, PROCEDURE, FUNCTION, TRIGGER).
            if let Some(pkg_name) = detect_create_package(body) {
                flush_routine(&mut arena, &mut current_routine, &mut current_pkg, &mut top_nodes);
                flush_package(&mut arena, &mut current_pkg, &mut top_nodes);
                current_pkg = Some((pkg_name, span, Vec::new()));
                // Extract any inner routine header directly following `PACKAGE [BODY] name AS/IS`
                if let Some((rname, rkind, inner_sql)) = detect_embedded_routine_after_header(body) {
                    let mut rstmts = Vec::new();
                    if let Some(inner) = inner_sql {
                        let ioff = subslice_offset(source, inner);
                        rstmts.push(arena.alloc(
                            span,
                            NodePayload::SqlStatement {
                                operation: classify_sql_op(inner),
                                raw_sql: SourceSlice::new(ioff, ioff + inner.len()),
                            },
                        ));
                    }
                    current_routine = Some((rname, rkind, span, rstmts));
                } else {
                    top_nodes.push(sql_node);
                }
                continue;
            }

            if let Some((rname, rkind)) = detect_routine_header(body, current_pkg.is_some()) {
                flush_routine(&mut arena, &mut current_routine, &mut current_pkg, &mut top_nodes);
                let mut rstmts = vec![sql_node];
                // Also extract inner statements from PostgreSQL dollar-quoted `$$ ... $$` bodies.
                if let Some(dollar_body) = extract_dollar_quoted_body(body) {
                    for sub in split_sql_statements(dollar_body) {
                        let st = sub.trim();
                        if st.is_empty() {
                            continue;
                        }
                        let sop = classify_sql_op(st);
                        if !matches!(sop, SqlOperationKind::Unknown) {
                            let soff = subslice_offset(source, st);
                            rstmts.push(arena.alloc(
                                span,
                                NodePayload::SqlStatement {
                                    operation: sop,
                                    raw_sql: SourceSlice::new(soff, soff + st.len()),
                                },
                            ));
                        }
                    }
                }
                current_routine = Some((rname, rkind, span, rstmts));
                continue;
            }

            if let Some((_, _, ref mut rspan, ref mut rstmts)) = current_routine {
                rspan.end_byte = span.end_byte;
                rspan.end_line = span.end_line;
                rstmts.push(sql_node);
                if is_plsql_block_end(body) {
                    flush_routine(
                        &mut arena,
                        &mut current_routine,
                        &mut current_pkg,
                        &mut top_nodes,
                    );
                }
            } else if current_pkg.is_some() && is_plsql_block_end(body) {
                top_nodes.push(sql_node);
                flush_package(&mut arena, &mut current_pkg, &mut top_nodes);
            } else {
                top_nodes.push(sql_node);
            }
        }

        flush_routine(&mut arena, &mut current_routine, &mut current_pkg, &mut top_nodes);
        flush_package(&mut arena, &mut current_pkg, &mut top_nodes);

        let children = arena.push_children(&top_nodes);
        let doc_span = TextSpan {
            start_byte: 0,
            end_byte: source.len() as u32,
            start_line: 0,
            start_col: 0,
            end_line: source.lines().count().saturating_sub(1) as u32,
            end_col: 0,
        };
        let root = arena.alloc(doc_span, NodePayload::Document { children });
        arena.set_parents(children, root);
        arena.root = Some(root);
        Ok((arena, root))
    }
}

fn flush_routine(
    arena: &mut UastArena,
    current_routine: &mut Option<(String, FunctionSyntaxKind, TextSpan, Vec<NodeId>)>,
    current_pkg: &mut Option<(String, TextSpan, Vec<NodeId>)>,
    top_nodes: &mut Vec<NodeId>,
) {
    let Some((name, kind, span, stmts)) = current_routine.take() else {
        return;
    };
    let name_slice = arena.intern_str(&name);
    let body_id = if stmts.is_empty() {
        None
    } else {
        let range = arena.push_children(&stmts);
        let blk = arena.alloc(
            span,
            NodePayload::BlockStatement {
                statements: range,
                has_comment: false,
            },
        );
        arena.set_parents(range, blk);
        Some(blk)
    };
    let fid = arena.alloc(
        span,
        NodePayload::FunctionDeclaration {
            kind,
            name: name_slice,
            receiver_type: SourceSlice::EMPTY,
            modifiers: SyntaxModifiers::PUBLIC,
            annotations: NodeRange::EMPTY,
            parameters: NodeRange::EMPTY,
            return_type: None,
            body: body_id,
        },
    );
    if let Some(b) = body_id {
        arena.set_parent(b, fid);
    }
    if let Some((_, pspan, members)) = current_pkg {
        pspan.end_byte = pspan.end_byte.max(span.end_byte);
        pspan.end_line = pspan.end_line.max(span.end_line);
        members.push(fid);
    } else {
        top_nodes.push(fid);
    }
}

fn flush_package(
    arena: &mut UastArena,
    current_pkg: &mut Option<(String, TextSpan, Vec<NodeId>)>,
    top_nodes: &mut Vec<NodeId>,
) {
    let Some((pkg_name, span, members)) = current_pkg.take() else {
        return;
    };
    let name_slice = arena.intern_str(&pkg_name);
    let mem_range = arena.push_children(&members);
    let tid = arena.alloc(
        span,
        NodePayload::TypeDeclaration {
            kind: TypeSyntaxKind::Class,
            name: name_slice,
            modifiers: SyntaxModifiers::PUBLIC,
            annotations: NodeRange::EMPTY,
            base_types: NodeRange::EMPTY,
            members: mem_range,
        },
    );
    arena.set_parents(mem_range, tid);
    top_nodes.push(tid);
}

fn strip_batch_markers(chunk: &str) -> &str {
    let mut s = chunk.trim();
    loop {
        if let Some(rest) = s.strip_prefix('/')
            && (rest.is_empty() || rest.starts_with('\n') || rest.starts_with('\r'))
        {
            s = rest.trim_start();
            continue;
        }
        let first_line = s.lines().next().unwrap_or("").trim();
        if first_line.eq_ignore_ascii_case("GO") {
            s = s.get(first_line.len()..).unwrap_or("").trim_start();
            continue;
        }
        break;
    }
    s.trim()
}

fn clean_sql_ident(raw: &str) -> String {
    let before_paren = raw.split(['(', ';', '\n', '\r', ' ', '\t']).next().unwrap_or("");
    before_paren
        .trim_matches(|c| matches!(c, '"' | '`' | '[' | ']'))
        .to_owned()
}

fn detect_create_package(body: &str) -> Option<String> {
    let mut words = body.split_whitespace();
    let w0 = words.next()?;
    if !w0.eq_ignore_ascii_case("CREATE") {
        return None;
    }
    let mut next = words.next()?;
    if next.eq_ignore_ascii_case("OR") {
        let rep = words.next()?;
        if !rep.eq_ignore_ascii_case("REPLACE") {
            return None;
        }
        next = words.next()?;
    }
    if next.eq_ignore_ascii_case("EDITIONABLE") || next.eq_ignore_ascii_case("NONEDITIONABLE") {
        next = words.next()?;
    }
    if !next.eq_ignore_ascii_case("PACKAGE") {
        return None;
    }
    let mut name_tok = words.next()?;
    if name_tok.eq_ignore_ascii_case("BODY") {
        name_tok = words.next()?;
    }
    let name = clean_sql_ident(name_tok);
    (!name.is_empty()).then_some(name)
}

fn detect_embedded_routine_after_header(
    body: &str,
) -> Option<(String, FunctionSyntaxKind, Option<&str>)> {
    // Handles `CREATE OR REPLACE PACKAGE BODY pkg AS PROCEDURE foo(...) IS BEGIN SELECT ...`
    for kw in ["PROCEDURE ", "FUNCTION ", "procedure ", "function "] {
        if let Some(pos) = body.find(kw) {
            let sub = &body[pos..];
            if let Some((rname, rkind)) = detect_routine_header(sub, true) {
                let inner_sql = sub
                    .find("BEGIN")
                    .or_else(|| sub.find("begin"))
                    .map(|b| sub[b + 5..].trim())
                    .filter(|s| !s.is_empty());
                return Some((rname, rkind, inner_sql));
            }
        }
    }
    None
}

fn detect_routine_header(body: &str, inside_package: bool) -> Option<(String, FunctionSyntaxKind)> {
    let mut words = body.split_whitespace();
    let first = words.next()?;

    if inside_package {
        if first.eq_ignore_ascii_case("PROCEDURE") || first.eq_ignore_ascii_case("PROC") {
            let name = clean_sql_ident(words.next()?);
            return (!name.is_empty()).then_some((name, FunctionSyntaxKind::Method));
        }
        if first.eq_ignore_ascii_case("FUNCTION") {
            let name = clean_sql_ident(words.next()?);
            return (!name.is_empty()).then_some((name, FunctionSyntaxKind::Method));
        }
    }

    if !first.eq_ignore_ascii_case("CREATE") && !first.eq_ignore_ascii_case("ALTER") {
        return None;
    }
    let mut cur = words.next()?;
    while cur.eq_ignore_ascii_case("OR")
        || cur.eq_ignore_ascii_case("REPLACE")
        || cur.eq_ignore_ascii_case("ALTER")
        || cur.eq_ignore_ascii_case("EDITIONABLE")
        || cur.eq_ignore_ascii_case("NONEDITIONABLE")
        || cur.eq_ignore_ascii_case("TEMP")
        || cur.eq_ignore_ascii_case("TEMPORARY")
    {
        cur = words.next()?;
    }
    let kind = if cur.eq_ignore_ascii_case("PROCEDURE")
        || cur.eq_ignore_ascii_case("PROC")
        || cur.eq_ignore_ascii_case("FUNCTION")
        || cur.eq_ignore_ascii_case("TRIGGER")
    {
        FunctionSyntaxKind::Function
    } else {
        return None;
    };
    let name_tok = words.next()?;
    let name = clean_sql_ident(name_tok);
    (!name.is_empty()).then_some((name, kind))
}

fn is_plsql_block_end(body: &str) -> bool {
    let mut words = body.split_whitespace();
    let Some(first) = words.next() else {
        return false;
    };
    if !first.eq_ignore_ascii_case("END") {
        return false;
    }
    match words.next() {
        None => true,
        Some(w) => !matches!(
            w.to_ascii_uppercase().as_str(),
            "IF" | "LOOP" | "CASE" | "WHILE" | "FOR"
        ),
    }
}

fn extract_dollar_quoted_body(body: &str) -> Option<&str> {
    let bytes = body.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'$' {
            let mut end = i + 1;
            while end < bytes.len()
                && (bytes[end].is_ascii_alphanumeric() || bytes[end] == b'_')
            {
                end += 1;
            }
            if end < bytes.len() && bytes[end] == b'$' {
                let delim = &body[i..=end];
                let inner_start = end + 1;
                if let Some(rel_close) = body[inner_start..].find(delim) {
                    return Some(&body[inner_start..inner_start + rel_close]);
                }
                return None;
            }
        }
        i += 1;
    }
    None
}

/// Splits a SQL script on top-level `;` delimiters while respecting single/double-quoted
/// literals, backtick/bracket identifiers, PostgreSQL dollar-quoted strings (`$$...$$`),
/// line comments (`--`), block comments (`/* ... */`), and Jinja/dbt comments (`{# ... #}`).
fn split_sql_statements(source: &str) -> Vec<&str> {
    let bytes = source.as_bytes();
    let len = bytes.len();
    let mut out = Vec::new();
    let mut start = 0usize;
    let mut i = 0usize;

    while i < len {
        let b = bytes[i];
        // Line comment `-- ... \n`
        if b == b'-' && i + 1 < len && bytes[i + 1] == b'-' {
            i += 2;
            while i < len && bytes[i] != b'\n' {
                i += 1;
            }
            continue;
        }
        // Block comment `/* ... */` (supports nesting)
        if b == b'/' && i + 1 < len && bytes[i + 1] == b'*' {
            i += 2;
            let mut depth = 1usize;
            while i + 1 < len && depth > 0 {
                if bytes[i] == b'/' && bytes[i + 1] == b'*' {
                    depth += 1;
                    i += 2;
                } else if bytes[i] == b'*' && bytes[i + 1] == b'/' {
                    depth -= 1;
                    i += 2;
                } else {
                    i += 1;
                }
            }
            if depth > 0 {
                i = len;
            }
            continue;
        }
        // Jinja / dbt comment `{# ... #}`
        if b == b'{' && i + 1 < len && bytes[i + 1] == b'#' {
            i += 2;
            while i + 1 < len && !(bytes[i] == b'#' && bytes[i + 1] == b'}') {
                i += 1;
            }
            i = (i + 2).min(len);
            continue;
        }
        // Single-quoted string literal `'...'` (with `''` and `\'` escapes)
        if b == b'\'' {
            i += 1;
            while i < len {
                if bytes[i] == b'\'' {
                    if i + 1 < len && bytes[i + 1] == b'\'' {
                        i += 2;
                        continue;
                    }
                    i += 1;
                    break;
                }
                if bytes[i] == b'\\' && i + 1 < len {
                    i += 2;
                    continue;
                }
                i += 1;
            }
            continue;
        }
        // Double-quoted identifier / string `"..."` (with `""` and `\"` escapes)
        if b == b'"' {
            i += 1;
            while i < len {
                if bytes[i] == b'"' {
                    if i + 1 < len && bytes[i + 1] == b'"' {
                        i += 2;
                        continue;
                    }
                    i += 1;
                    break;
                }
                if bytes[i] == b'\\' && i + 1 < len {
                    i += 2;
                    continue;
                }
                i += 1;
            }
            continue;
        }
        // Backtick identifier `` `...` ``
        if b == b'`' {
            i += 1;
            while i < len {
                if bytes[i] == b'`' {
                    if i + 1 < len && bytes[i + 1] == b'`' {
                        i += 2;
                        continue;
                    }
                    i += 1;
                    break;
                }
                i += 1;
            }
            continue;
        }
        // T-SQL bracket identifier `[...]`
        if b == b'[' {
            i += 1;
            while i < len && bytes[i] != b']' && bytes[i] != b'\n' {
                i += 1;
            }
            if i < len && bytes[i] == b']' {
                i += 1;
            }
            continue;
        }
        // PostgreSQL dollar-quoted string `$$...$$` or `$tag$...$tag$`
        if b == b'$' {
            let mut tag_end = i + 1;
            if tag_end < len
                && (bytes[tag_end].is_ascii_alphabetic() || bytes[tag_end] == b'_')
            {
                tag_end += 1;
                while tag_end < len
                    && (bytes[tag_end].is_ascii_alphanumeric() || bytes[tag_end] == b'_')
                {
                    tag_end += 1;
                }
            }
            if tag_end < len && bytes[tag_end] == b'$' {
                let delim = &bytes[i..=tag_end];
                i = tag_end + 1;
                while i + delim.len() <= len && &bytes[i..i + delim.len()] != delim {
                    i += 1;
                }
                i = (i + delim.len()).min(len);
                continue;
            }
        }
        if b == b';' {
            out.push(&source[start..i]);
            i += 1;
            start = i;
            continue;
        }
        i += 1;
    }

    if start < len {
        out.push(&source[start..]);
    }
    out
}

/// Strips leading whitespace, `-- ...` line comments, `/* ... */` block comments,
/// and `{# ... #}` Jinja/dbt comments to reach the first SQL keyword.
fn strip_leading_sql_comments(mut s: &str) -> &str {
    loop {
        s = s.trim_start();
        if let Some(rest) = s.strip_prefix("--") {
            s = match rest.find('\n') {
                Some(nl) => &rest[nl + 1..],
                None => "",
            };
        } else if let Some(rest) = s.strip_prefix("/*") {
            s = match rest.find("*/") {
                Some(end) => &rest[end + 2..],
                None => "",
            };
        } else if let Some(rest) = s.strip_prefix("{#") {
            s = match rest.find("#}") {
                Some(end) => &rest[end + 2..],
                None => "",
            };
        } else {
            return s;
        }
    }
}

fn classify_sql_op(stmt: &str) -> SqlOperationKind {
    let body = strip_leading_sql_comments(stmt);
    let mut words = body.split_whitespace();
    let first = words.next().unwrap_or("").to_ascii_uppercase();
    let mut second = words.next().unwrap_or("").to_ascii_uppercase();
    // Skip modifiers like `CREATE OR REPLACE VIEW`, `CREATE TEMPORARY TABLE`, `CREATE MATERIALIZED VIEW`
    while matches!(
        first.as_str(),
        "CREATE" | "ALTER" | "DROP"
    ) && matches!(
        second.as_str(),
        "OR" | "REPLACE" | "TEMPORARY" | "TEMP" | "EXTERNAL" | "MATERIALIZED" | "GLOBAL" | "LOCAL"
    ) {
        second = words.next().unwrap_or("").to_ascii_uppercase();
    }
    match (first.as_str(), second.as_str()) {
        ("SELECT" | "WITH", _) => SqlOperationKind::Select,
        ("INSERT", _) => SqlOperationKind::Insert,
        ("UPDATE", _) => SqlOperationKind::Update,
        ("DELETE", _) => SqlOperationKind::Delete,
        ("MERGE", _) => SqlOperationKind::Merge,
        ("EXEC" | "EXECUTE" | "CALL", _) => SqlOperationKind::Exec,
        ("CREATE", "TABLE") => SqlOperationKind::CreateTable,
        ("ALTER", "TABLE") => SqlOperationKind::AlterTable,
        ("DROP", "TABLE") => SqlOperationKind::DropTable,
        ("CREATE", "PROCEDURE" | "PROC") => SqlOperationKind::CreateProcedure,
        ("CREATE", "FUNCTION") => SqlOperationKind::CreateFunction,
        ("CREATE", "VIEW") => SqlOperationKind::CreateView,
        ("CREATE", "TRIGGER") => SqlOperationKind::CreateTrigger,
        ("CREATE", "DATABASE") => SqlOperationKind::CreateDatabase,
        _ => SqlOperationKind::Unknown,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn split_sql_does_not_split_inside_string_literals_or_comments() {
        let sql = r#"
/*******************************************************************************
   Banner; with semicolon inside comment
*******************************************************************************/
CREATE TABLE "Album" ("AlbumId" INT NOT NULL);
INSERT INTO "Track" ("Name", "Composer") VALUES
    (N'From Here To Eternity', N'Jerry Cantrell; Tony Rombola'),
    (N'From The Inside', N'Linkin Park');
"#;
        let parts: Vec<&str> = split_sql_statements(sql)
            .into_iter()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .collect();
        assert_eq!(parts.len(), 2, "expected 2 SQL statements, got {:?}", parts);
        assert_eq!(classify_sql_op(parts[0]), SqlOperationKind::CreateTable);
        assert_eq!(classify_sql_op(parts[1]), SqlOperationKind::Insert);
    }

    #[test]
    fn classify_sql_op_skips_dbt_comments_and_create_modifiers() {
        let dbt = "{#- Comment; with semicolon -#}\nWITH src AS (SELECT 1) SELECT * FROM src";
        let parts: Vec<&str> = split_sql_statements(dbt)
            .into_iter()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .collect();
        assert_eq!(parts.len(), 1);
        assert_eq!(classify_sql_op(parts[0]), SqlOperationKind::Select);
        assert_eq!(
            classify_sql_op("CREATE OR REPLACE MATERIALIZED VIEW v AS SELECT 1"),
            SqlOperationKind::CreateView
        );
    }

    #[test]
    fn plsql_package_and_pg_function_emit_type_and_function_nodes() {
        let pkb = r#"
CREATE OR REPLACE PACKAGE BODY billing_pkg AS
  PROCEDURE post_invoice(p_id NUMBER) IS
  BEGIN
    INSERT INTO invoices (id) VALUES (p_id);
  END post_invoice;

  FUNCTION get_balance(p_acct NUMBER) RETURN NUMBER IS
  BEGIN
    SELECT balance FROM accounts WHERE id = p_acct;
  END get_balance;
END billing_pkg;
/
"#;
        let (arena, _) = SqlParser
            .parse_to_uast(&ParseContext::new("db/billing_pkg.pkb", pkb))
            .expect("parse pkb");
        assert_eq!(arena.all_types.len(), 1);
        assert_eq!(arena.all_functions.len(), 2);
    }
}
