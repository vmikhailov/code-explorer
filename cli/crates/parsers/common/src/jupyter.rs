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
                    let Some(cell_lang) = detect_cell_parser_id(cell, default_lang) else {
                        continue;
                    };
                    let (cell_byte, cell_line) = locate_next_code_cell(source, &mut search_from);
                    let Some((target_parser_id, prepared_code)) =
                        prepare_cell_code(&raw_code, cell_lang)
                    else {
                        continue;
                    };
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

fn map_notebook_lang(raw: &str) -> Option<ParserId> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "python" | "python3" | "py" => Some(ParserId("python")),
        "typescript" | "ts" | "javascript" | "js" | "deno" | "node" => Some(ParserId("typescript")),
        "c#" | "csharp" | "cs" | ".net-csharp" | "polyglot-notebook" => Some(ParserId("csharp")),
        "f#" | "fsharp" | "fs" | ".net-fsharp" => Some(ParserId("fsharp")),
        "scala" => Some(ParserId("scala")),
        "kotlin" | "kt" => Some(ParserId("kotlin")),
        "java" => Some(ParserId("java")),
        "go" | "golang" => Some(ParserId("go")),
        "rust" | "rs" => Some(ParserId("rust")),
        "sql" | "kql" => Some(ParserId("sql")),
        "bash" | "sh" | "shell" | "powershell" | "pwsh" | ".net-powershell" => {
            Some(ParserId("shell"))
        }
        _ => None,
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
                    m.get("polyglot_notebook")
                        .and_then(|p| p.get("kernelInfo"))
                        .and_then(|ki| ki.get("defaultKernelName"))
                        .and_then(Value::as_str)
                })
                .or_else(|| {
                    m.get("language_info")
                        .and_then(|l| l.get("name"))
                        .and_then(Value::as_str)
                })
        })
        .unwrap_or("python");

    map_notebook_lang(raw).unwrap_or(ParserId("python"))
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

fn detect_cell_parser_id(cell: &Value, default_lang: ParserId) -> Option<ParserId> {
    let cell_lang = cell.get("metadata").and_then(|m| {
        m.get("polyglot_notebook")
            .and_then(|p| p.get("kernelName"))
            .and_then(Value::as_str)
            .or_else(|| {
                m.get("dotnet_interactive")
                    .and_then(|d| d.get("language"))
                    .and_then(Value::as_str)
            })
            .or_else(|| {
                m.get("vscode")
                    .and_then(|v| v.get("languageId"))
                    .and_then(Value::as_str)
            })
    });
    if let Some(lang) = cell_lang {
        let low = lang.trim().to_ascii_lowercase();
        if matches!(
            low.as_str(),
            "markdown" | "md" | "html" | "mermaid" | "http" | "value"
        ) {
            return None;
        }
        if let Some(pid) = map_notebook_lang(&low) {
            return Some(pid);
        }
    }
    Some(default_lang)
}

fn comment_prefix_for(lang: ParserId) -> &'static str {
    match lang.as_str() {
        "csharp" | "fsharp" | "kotlin" | "java" | "scala" | "go" | "rust" | "typescript" => "// ",
        "sql" => "-- ",
        _ => "# ",
    }
}

/// Detects cell magics (`%%sql`, `%%bigquery`, `%%bash`, `%%sh`, `#!csharp`, `#!fsharp`, `#!pwsh`)
/// and neutralizes IPython/Polyglot line magics (`%...`, `#!...`, `#r ...`, `!cmd`) using the
/// target language's comment syntax while preserving line count so syntax trees stay clean.
fn prepare_cell_code(raw: &str, default_lang: ParserId) -> Option<(ParserId, String)> {
    let first_non_empty = raw.lines().find(|l| !l.trim().is_empty()).unwrap_or("");
    let magic = first_non_empty.trim();
    if let Some(after_pct) = magic.strip_prefix("%%") {
        let cmd = after_pct
            .split_whitespace()
            .next()
            .unwrap_or("")
            .to_ascii_lowercase();
        if matches!(cmd.as_str(), "markdown" | "md" | "html" | "svg" | "latex") {
            return None;
        }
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
            return Some((pid, body));
        }
    }

    let mut target_lang = default_lang;
    for line in raw.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        if let Some(after_bang) = trimmed.strip_prefix("#!") {
            let cmd = after_bang
                .split_whitespace()
                .next()
                .unwrap_or("")
                .to_ascii_lowercase();
            match cmd.as_str() {
                "csharp" | "cs" => {
                    target_lang = ParserId("csharp");
                    break;
                }
                "fsharp" | "fs" => {
                    target_lang = ParserId("fsharp");
                    break;
                }
                "pwsh" | "powershell" | "bash" | "sh" => {
                    target_lang = ParserId("shell");
                    break;
                }
                "javascript" | "js" | "typescript" | "ts" => {
                    target_lang = ParserId("typescript");
                    break;
                }
                "sql" | "kql" => {
                    target_lang = ParserId("sql");
                    break;
                }
                "markdown" | "md" | "html" | "mermaid" | "http" | "value" => return None,
                "import" | "r" | "set" | "share" | "time" | "about" | "who" | "lsmagic" => {
                    continue;
                }
                _ => continue,
            }
        } else {
            break;
        }
    }

    let comment_prefix = comment_prefix_for(target_lang);
    let is_dotnet = matches!(target_lang.as_str(), "csharp" | "fsharp");
    let is_python = target_lang.as_str() == "python";

    let mut cleaned = String::with_capacity(raw.len() + 32);
    for line in raw.split_inclusive('\n') {
        let t = line.trim_start();
        let is_magic = t.starts_with('%')
            || t.starts_with("#!")
            || (is_dotnet
                && (t.starts_with("#r ")
                    || t.starts_with("#r\"")
                    || t.starts_with("#load ")
                    || t.starts_with("#load\"")
                    || t.starts_with("#i ")
                    || t.starts_with("#i\"")))
            || (is_python && (t.starts_with('!') || t.starts_with("??")));
        if is_magic {
            cleaned.push_str(comment_prefix);
            cleaned.push_str(line);
        } else {
            cleaned.push_str(line);
        }
    }
    Some((target_lang, cleaned))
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

    #[test]
    fn jupyter_comments_polyglot_and_kotlin_magics_with_target_comment_syntax() {
        let (pid, cs_code) = prepare_cell_code(
            "#r \"nuget: Microsoft.SemanticKernel, 1.23.0\"\n#!import config/Settings.cs\nusing System;\nvar x = 1;\n",
            ParserId("csharp"),
        )
        .expect("csharp cell");
        assert_eq!(pid, ParserId("csharp"));
        assert!(cs_code.starts_with("// #r "));
        assert!(cs_code.contains("\n// #!import config/Settings.cs\n"));
        assert!(cs_code.contains("\nusing System;\n"));

        let (kt_pid, kt_code) = prepare_cell_code(
            "// header\n%useLatestDescriptors\n%use koog\nval x = 1\n",
            ParserId("kotlin"),
        )
        .expect("kotlin cell");
        assert_eq!(kt_pid, ParserId("kotlin"));
        assert!(kt_code.contains("\n// %useLatestDescriptors\n"));
        assert!(kt_code.contains("\n// %use koog\n"));

        let (pw_pid, pw_code) = prepare_cell_code(
            "#!pwsh\n#!import helper.ps1\nGet-Process\n",
            ParserId("csharp"),
        )
        .expect("pwsh cell");
        assert_eq!(pw_pid, ParserId("shell"));
        assert!(pw_code.starts_with("# #!pwsh\n# #!import helper.ps1\n"));

        assert!(prepare_cell_code("#!mermaid\ngraph TD\n  A-->B\n", ParserId("csharp")).is_none());
    }
}
