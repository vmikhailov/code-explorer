//! Pure UAST SQL parser (`ce-parser-common`).

use ce_parser_sdk::{FileParser, ParseContext, ParseResult, ParserId, subslice_offset};
use ce_uast::{NodeId, NodePayload, SourceSlice, SqlOperationKind, TextSpan, UastArena};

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
        &["sql", "ddl", "dml"]
    }

    fn parse_to_uast(&self, ctx: &ParseContext<'_>) -> ParseResult<(UastArena, NodeId)> {
        let mut arena = UastArena::with_capacity((ctx.source.len() / 64).max(16));
        let mut stmts = Vec::new();
        for chunk in split_sql_statements(ctx.source) {
            let trimmed = chunk.trim();
            if trimmed.is_empty() {
                continue;
            }
            let off = subslice_offset(ctx.source, trimmed);
            let start_line = ctx.source.as_bytes()[..off]
                .iter()
                .filter(|&&b| b == b'\n')
                .count() as u32;
            let end_line = start_line
                + trimmed.as_bytes().iter().filter(|&&b| b == b'\n').count() as u32;
            let op = classify_sql_op(trimmed);
            stmts.push(arena.alloc(
                TextSpan {
                    start_byte: off as u32,
                    end_byte: (off + trimmed.len()) as u32,
                    start_line,
                    start_col: 0,
                    end_line,
                    end_col: 0,
                },
                NodePayload::SqlStatement {
                    operation: op,
                    raw_sql: SourceSlice::new(off, off + trimmed.len()),
                },
            ));
        }
        let children = arena.push_children(&stmts);
        let doc_span = TextSpan {
            start_byte: 0,
            end_byte: ctx.source.len() as u32,
            start_line: 0,
            start_col: 0,
            end_line: ctx.source.lines().count().saturating_sub(1) as u32,
            end_col: 0,
        };
        let root = arena.alloc(doc_span, NodePayload::Document { children });
        arena.set_parents(children, root);
        arena.root = Some(root);
        Ok((arena, root))
    }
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
}
