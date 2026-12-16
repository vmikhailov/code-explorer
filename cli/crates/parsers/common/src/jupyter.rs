//! Pure UAST Jupyter Notebook parser (`.ipynb`) (`ce-parser-common`, zero `std::fs`).
//!
//! Parses the notebook JSON container, detects the kernel language (`metadata.kernelspec.language`
//! or `metadata.language_info.name`, defaulting to `python`), extracts code cells (handling
//! cell magics like `%%sql`, `%%bigquery`, `%%bash`/`%%sh` and commenting line magics `%...`/`!...`),
//! and delegates each cell lazily through `ctx.registry` using `UastArena::splice_from_synthetic`.

use ce_parser_sdk::{
    ExtractionContext, ExtractionPolicy, FileParser, ParseContext, ParseResult, ParserId,
};
use ce_uast::{NodeId, NodePayload, TextSpan, UastArena};
use serde_json::Value;

pub const ID: ParserId = ParserId("jupyter");

/// Pure-Rust UAST composite parser for Jupyter Notebooks (`.ipynb`).
#[derive(Debug, Default, Clone, Copy)]
pub struct JupyterParser;

impl FileParser for JupyterParser {
    #[inline]
    fn id(&self) -> ParserId {
        ID
    }

    #[inline]
    fn extensions(&self) -> &'static [&'static str] {
        &["ipynb"]
    }

    #[inline]
    fn extraction_policy(&self, ctx: &ExtractionContext<'_>) -> ExtractionPolicy {
        if ctx.is_test() {
            ExtractionPolicy::TEST_MINIMAL
        } else {
            ExtractionPolicy::CODE_DEFAULT
        }
    }

    #[inline]
    fn supports_live_uast_hooks(&self) -> bool {
        true
    }

    fn parse_to_uast(&self, ctx: &ParseContext<'_>) -> ParseResult<(UastArena, NodeId)> {
        let source = ctx.source;
        let mut arena = UastArena::with_capacity((source.len() / 64).max(32));
        let mut doc_children = Vec::new();
        let (body, _) = ce_parser_sdk::strip_utf8_bom(source);

        if let Ok(doc) = serde_json::from_str::<Value>(body) {
            let default_lang = detect_kernel_parser_id(&doc);
            if let Some(cells) = doc.get("cells").and_then(Value::as_array) {
                let mut search_from = 0usize;
                for cell in cells {
                    let cell_type = cell.get("cell_type").and_then(Value::as_str).unwrap_or("");
                    if cell_type != "code" {
                        continue;
                    }
                    let raw_code = extract_cell_source(cell);
                    if raw_code.trim().is_empty() {
                        continue;
                    }
                    let (cell_byte, cell_line) = locate_next_code_cell(source, &mut search_from);
                    let (target_parser_id, prepared_code) =
                        prepare_cell_code(&raw_code, default_lang);
                    if prepared_code.trim().is_empty() {
                        continue;
                    }

                    if let Some(registry) = ctx.registry
                        && let Some(sub_parser) = registry.get_file_parser(target_parser_id)
                        && let Some(child_ctx) = ctx.child_embedded(&prepared_code)
                        && let Ok((child_arena, child_root)) = sub_parser.parse_to_uast(&child_ctx)
                        && let Some(doc_node) = child_arena.get(child_root)
                        && let NodePayload::Document { children } = &doc_node.payload
                    {
                        for &cid in child_arena.children_of(*children) {
                            let spliced = arena.splice_from_synthetic(
                                &child_arena,
                                cid,
                                &prepared_code,
                                cell_byte,
                                cell_line,
                            );
                            doc_children.push(spliced);
                        }
                    }
                }
            }
        }

        let range = arena.push_children(&doc_children);
        let total_lines = source.bytes().filter(|&b| b == b'\n').count() as u32;
        let root = arena.alloc(
            TextSpan {
                start_byte: 0,
                end_byte: source.len() as u32,
                start_line: 0,
                start_col: 0,
                end_line: total_lines,
                end_col: 0,
            },
            NodePayload::Document { children: range },
        );
        arena.set_parents(range, root);
        arena.root = Some(root);
        Ok((arena, root))
    }
}

fn detect_kernel_parser_id(doc: &Value) -> ParserId {
    let raw = doc
        .get("metadata")
        .and_then(|m| {
            m.get("kernelspec")
                .and_then(|k| k.get("language"))
                .and_then(Value::as_str)
                .or_else(|| {
                    m.get("language_info")
                        .and_then(|l| l.get("name"))
                        .and_then(Value::as_str)
                })
        })
        .unwrap_or("python")
        .to_ascii_lowercase();

    match raw.as_str() {
        "python" | "python3" | "py" => ParserId("python"),
        "typescript" | "javascript" | "deno" | "node" => ParserId("typescript"),
        "c#" | "csharp" => ParserId("csharp"),
        "f#" | "fsharp" => ParserId("fsharp"),
        "scala" => ParserId("scala"),
        "kotlin" => ParserId("kotlin"),
        "java" => ParserId("java"),
        "go" | "golang" => ParserId("go"),
        "rust" => ParserId("rust"),
        "sql" => ParserId("sql"),
        "bash" | "sh" | "shell" | "powershell" => ParserId("shell"),
        _ => ParserId("python"),
    }
}

fn extract_cell_source(cell: &Value) -> String {
    match cell.get("source") {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Array(lines)) => {
            let mut out = String::new();
            for item in lines {
                if let Some(s) = item.as_str() {
                    out.push_str(s);
                }
            }
            out
        }
        _ => String::new(),
    }
}

/// Detects cell magics (`%%sql`, `%%bigquery`, `%%bash`, `%%sh`) and neutralizes IPython line
/// magics (`%...`, `!cmd`) while preserving line count so syntax trees stay clean.
fn prepare_cell_code(raw: &str, default_lang: ParserId) -> (ParserId, String) {
    let first_non_empty = raw.lines().find(|l| !l.trim().is_empty()).unwrap_or("");
    let magic = first_non_empty.trim();
    if let Some(after_pct) = magic.strip_prefix("%%") {
        let cmd = after_pct
            .split_whitespace()
            .next()
            .unwrap_or("")
            .to_ascii_lowercase();
        let target = match cmd.as_str() {
            "sql" | "bigquery" | "sparksql" | "postgres" | "mysql" | "sqlite" => {
                Some(ParserId("sql"))
            }
            "bash" | "sh" | "script" => Some(ParserId("shell")),
            "javascript" | "js" | "typescript" | "ts" => Some(ParserId("typescript")),
            _ => None,
        };
        if let Some(pid) = target {
            let mut body = String::with_capacity(raw.len());
            let mut skipped_magic = false;
            for line in raw.split_inclusive('\n') {
                if !skipped_magic && line.trim().starts_with("%%") {
                    skipped_magic = true;
                    body.push('\n');
                } else {
                    body.push_str(line);
                }
            }
            return (pid, body);
        }
    }

    let mut cleaned = String::with_capacity(raw.len());
    for line in raw.split_inclusive('\n') {
        let t = line.trim_start();
        if t.starts_with('%') || t.starts_with('!') || t.starts_with("??") {
            cleaned.push_str("# ");
            cleaned.push_str(line);
        } else {
            cleaned.push_str(line);
        }
    }
    (default_lang, cleaned)
}

fn locate_next_code_cell(source: &str, cursor: &mut usize) -> (usize, u32) {
    let needle = "\"source\"";
    let pos = source
        .get(*cursor..)
        .and_then(|s| s.find(needle).map(|p| *cursor + p))
        .unwrap_or(*cursor);
    *cursor = (pos + needle.len()).min(source.len());
    let line = source.as_bytes()[..pos]
        .iter()
        .filter(|&&b| b == b'\n')
        .count() as u32;
    (pos, line)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::CommonPlatform;
    use ce_parser_sdk::ParserRegistry;

    #[test]
    fn jupyter_delegates_sql_and_shell_magic_cells_via_registry() {
        let mut reg = ParserRegistry::new();
        reg.register_platform(&CommonPlatform);

        let nb = r##"{
          "metadata": { "kernelspec": { "language": "python" } },
          "cells": [
            { "cell_type": "markdown", "source": ["# ETL Notebook"] },
            { "cell_type": "code", "source": ["%%sql\n", "SELECT id FROM orders JOIN customers ON orders.cid = customers.id;\n"] },
            { "cell_type": "code", "source": ["%%bash\n", "curl https://api.example.com/health\n"] }
          ]
        }"##;
        let ctx = ParseContext::new("notebooks/etl.ipynb", nb).with_registry(&reg);
        let (arena, root) = JupyterParser.parse_to_uast(&ctx).expect("parse ipynb");
        let mut sqls = Vec::new();
        arena.walk_preorder_pruning(root, |id| {
            if let Some(n) = arena.get(id)
                && let NodePayload::SqlStatement { raw_sql, .. } = &n.payload
            {
                sqls.push(arena.slice_trimmed(*raw_sql, nb).to_owned());
            }
            true
        });
        assert_eq!(sqls.len(), 1);
        assert!(sqls[0].contains("FROM orders"), "got {sqls:?}");
    }
}
