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
        for chunk in ctx.source.split(';') {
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

fn classify_sql_op(stmt: &str) -> SqlOperationKind {
    let mut words = stmt
        .split_whitespace()
        .filter(|w| !w.starts_with("--") && !w.starts_with("/*"));
    let first = words.next().unwrap_or("").to_ascii_uppercase();
    let second = words.next().unwrap_or("").to_ascii_uppercase();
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
