//! Human-readable terminal renderers for `ce` CLI commands when `--format text` (default) is active.
//!
//! Machine formats (`--format yaml`, `--format json`, `--format csv`, etc.) bypass this module
//! and emit raw structured data directly.

use serde::Serialize;
use serde_json::Value;
use std::collections::BTreeMap;
use std::fmt::Write as _;

use crate::cli::OutputFormat;

/// Writes `text` to stdout (ensuring a trailing newline) without panicking on `BrokenPipe`.
pub fn write_stdout_safe(text: &str) -> Result<(), String> {
    use std::io::Write;
    let mut out = std::io::stdout().lock();
    if let Err(err) = out.write_all(text.as_bytes()) {
        if err.kind() == std::io::ErrorKind::BrokenPipe {
            return Ok(());
        }
        return Err(err.to_string());
    }
    if !text.ends_with('\n')
        && let Err(err) = out.write_all(b"\n")
        && err.kind() != std::io::ErrorKind::BrokenPipe
    {
        return Err(err.to_string());
    }
    Ok(())
}

/// Writes exact bytes to stdout without appending a newline and without panicking on `BrokenPipe`.
pub fn write_stdout_raw(text: &str) -> Result<(), String> {
    use std::io::Write;
    let mut out = std::io::stdout().lock();
    if let Err(err) = out.write_all(text.as_bytes())
        && err.kind() != std::io::ErrorKind::BrokenPipe
    {
        return Err(err.to_string());
    }
    Ok(())
}

/// Best-effort stdout line writer for terminal reports that silently ignores `BrokenPipe`.
pub fn write_stdout_line_best_effort(text: &str) {
    let _ = write_stdout_safe(text);
}

/// Best-effort raw stdout writer for terminal reports that silently ignores `BrokenPipe`.
pub fn write_stdout_raw_best_effort(text: &str) {
    let _ = write_stdout_raw(text);
}

/// Formats and prints any serializable value according to `format`.
///
/// - `Text`: renders a clean, human-readable terminal view.
/// - `Yaml`: renders compact YAML (identical to MCP).
/// - `Json`: renders pretty JSON (for CI / `jq` scripts).
pub fn print_output<T: Serialize>(
    value: &T,
    format: OutputFormat,
    hint: Option<&str>,
) -> Result<(), String> {
    let out = match format {
        OutputFormat::Yaml => serde_yaml::to_string(value).map_err(|e| e.to_string())?,
        OutputFormat::Json => serde_json::to_string_pretty(value).map_err(|e| e.to_string())?,
        OutputFormat::Text => {
            let v = serde_json::to_value(value).map_err(|e| e.to_string())?;
            render_human_for_command(&v, hint)
        }
    };
    write_stdout_safe(&out)
}

/// Converts a raw YAML/text payload returned by an MCP tool into `Text`, `Yaml`, or `Json`.
pub fn format_mcp_payload(raw_text: &str, tool_name: &str, format: OutputFormat) -> String {
    match format {
        OutputFormat::Yaml => raw_text.to_owned(),
        OutputFormat::Json => match serde_yaml::from_str::<Value>(raw_text) {
            Ok(v) => serde_json::to_string_pretty(&v).unwrap_or_else(|_| raw_text.to_owned()),
            Err(_) => raw_text.to_owned(),
        },
        OutputFormat::Text => {
            // `fetch_code_snippets` already emits human-readable fenced code blocks.
            if tool_name == "fetch_code_snippets" {
                return raw_text.to_owned();
            }
            match serde_yaml::from_str::<Value>(raw_text) {
                Ok(v) if v.is_object() || v.is_array() => render_human_for_command(&v, Some(tool_name)),
                _ => raw_text.to_owned(),
            }
        }
    }
}

/// Renders an aligned ASCII table from column headers and string rows.
pub fn render_table(headers: &[String], rows: &[Vec<String>]) -> String {
    if headers.is_empty() {
        return String::new();
    }
    let col_count = headers.len();
    let mut widths: Vec<usize> = headers.iter().map(|h| h.chars().count()).collect();
    for row in rows {
        for (i, cell) in row.iter().take(col_count).enumerate() {
            let len = cell.chars().count().min(80);
            if len > widths[i] {
                widths[i] = len;
            }
        }
    }

    let mut out = String::new();
    // Header row
    for (i, h) in headers.iter().enumerate() {
        if i > 0 {
            out.push_str("  ");
        }
        let w = widths[i];
        let _ = write!(out, "{:<width$}", h.to_ascii_uppercase(), width = w);
    }
    out.push('\n');
    // Divider
    let total_w: usize = widths.iter().sum::<usize>() + col_count.saturating_sub(1) * 2;
    for _ in 0..total_w.min(140) {
        out.push('-');
    }
    out.push('\n');

    for row in rows {
        for (i, w) in widths.iter().enumerate() {
            if i > 0 {
                out.push_str("  ");
            }
            let raw = row.get(i).map(String::as_str).unwrap_or("");
            if i + 1 == col_count {
                out.push_str(raw);
            } else {
                let cell = truncate_cell(raw, 80);
                let _ = write!(out, "{cell:<width$}", width = *w);
            }
        }
        out.push('\n');
    }
    out
}

/// Renders Cypher query results (`ce query`) as a clean aligned ASCII table.
pub fn render_query_table(columns: &[String], rows: &[Vec<Value>]) -> String {
    if columns.is_empty() {
        return "(no columns returned)\n".to_owned();
    }
    if rows.is_empty() {
        return format!("(0 rows returned; columns: {})\n", columns.join(", "));
    }
    let str_rows: Vec<Vec<String>> = rows
        .iter()
        .map(|row| row.iter().map(format_scalar_compact).collect())
        .collect();
    let mut out = render_table(columns, &str_rows);
    let _ = writeln!(out, "\n({} row{})", rows.len(), if rows.len() == 1 { "" } else { "s" });
    out
}

/// Dispatches to specialized human renderers by command/tool name, with a clean generic fallback.
pub fn render_human_for_command(val: &Value, hint: Option<&str>) -> String {
    match hint {
        Some("status") => render_status(val),
        Some("doctor") => render_doctor(val),
        Some("taxonomy") => render_taxonomy(val),
        Some("deps") => render_deps(val),
        Some("find") => render_find(val),
        Some("map") => render_map(val),
        _ => render_generic_human(val),
    }
}

fn render_status(val: &Value) -> String {
    let Some(obj) = val.as_object() else {
        return render_generic_human(val);
    };
    let mut out = String::new();
    let ws_name = str_field(obj, &["workspaceName", "workspace_name"]).unwrap_or("workspace");
    let ws_path = str_field(obj, &["workspacePath", "workspace_path"]).unwrap_or("");
    let db_path = str_field(obj, &["dbPath", "db_path"]).unwrap_or("");
    let status = str_field(obj, &["status"]).unwrap_or("ready");
    let schema_ver = u64_field(obj, &["schemaVersion", "schema_version"]);
    let db_mb = obj
        .get("databaseSizeMb")
        .or_else(|| obj.get("database_size_mb"))
        .and_then(Value::as_f64);
    let total_nodes = u64_field(obj, &["totalNodes", "total_nodes"]).unwrap_or(0);
    let total_edges = u64_field(obj, &["totalEdges", "total_edges"]).unwrap_or(0);
    let last_updated = str_field(obj, &["lastUpdated", "last_updated"]).unwrap_or("");

    let _ = writeln!(out, "Workspace: {ws_name} ({status})");
    if !ws_path.is_empty() {
        let _ = writeln!(out, "  Path:     {ws_path}");
    }
    if !db_path.is_empty() {
        let mut meta = Vec::new();
        if let Some(mb) = db_mb {
            meta.push(format!("{mb:.1} MB"));
        }
        if let Some(ver) = schema_ver {
            meta.push(format!("schema v{ver}"));
        }
        if meta.is_empty() {
            let _ = writeln!(out, "  Database: {db_path}");
        } else {
            let _ = writeln!(out, "  Database: {db_path} ({})", meta.join(", "));
        }
    }
    let _ = writeln!(
        out,
        "  Graph:    {} nodes · {} edges",
        format_int(total_nodes),
        format_int(total_edges)
    );
    if !last_updated.is_empty() {
        let _ = writeln!(out, "  Updated:  {last_updated}");
    }

    if let Some(projects) = obj.get("projects").and_then(Value::as_array) {
        let _ = writeln!(out, "\nProjects ({}):", projects.len());
        if !projects.is_empty() {
            let mut by_lang: BTreeMap<String, usize> = BTreeMap::new();
            let mut rows = Vec::new();
            for p in projects {
                let name = p.get("name").and_then(Value::as_str).unwrap_or("");
                let lang = p
                    .get("language")
                    .or_else(|| p.get("type"))
                    .and_then(Value::as_str)
                    .unwrap_or("-");
                let path = p.get("path").and_then(Value::as_str).unwrap_or("");
                *by_lang.entry(lang.to_owned()).or_insert(0) += 1;
                rows.push(vec![name.to_owned(), lang.to_owned(), path.to_owned()]);
            }
            let summary: Vec<String> = by_lang
                .iter()
                .map(|(l, c)| format!("{l}: {c}"))
                .collect();
            if !summary.is_empty() {
                let _ = writeln!(out, "  Languages: {}", summary.join(" · "));
            }
            if rows.len() <= 25 {
                out.push('\n');
                out.push_str(&render_table(
                    &["Project".into(), "Language".into(), "Path".into()],
                    &rows,
                ));
            } else {
                out.push('\n');
                out.push_str(&render_table(
                    &["Project".into(), "Language".into(), "Path".into()],
                    &rows[..20],
                ));
                let _ = writeln!(
                    out,
                    "  ... and {} more (run `ce status --format yaml` for full list)",
                    rows.len() - 20
                );
            }
        }
    }

    if let Some(counts) = obj.get("nodeCounts").and_then(Value::as_object) {
        let mut pairs: Vec<(&String, u64)> = counts
            .iter()
            .filter_map(|(k, v)| v.as_u64().map(|n| (k, n)))
            .collect();
        pairs.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(b.0)));
        if !pairs.is_empty() {
            let _ = writeln!(out, "\nTop Node Kinds:");
            for (k, n) in pairs.iter().take(12) {
                let _ = writeln!(out, "  {:<20} {:>10}", k, format_int(*n));
            }
            if pairs.len() > 12 {
                let _ = writeln!(out, "  ... ({} total kinds; run `ce taxonomy` for details)", pairs.len());
            }
        }
    }
    out
}

fn render_doctor(val: &Value) -> String {
    let Some(obj) = val.as_object() else {
        return render_generic_human(val);
    };
    let mut out = String::new();
    let ws = str_field(obj, &["workspace"]).unwrap_or("");
    let db = str_field(obj, &["db_path"]).unwrap_or("");
    let _ = writeln!(out, "Workspace Health Report");
    if !ws.is_empty() {
        let _ = writeln!(out, "  Workspace: {ws}");
    }
    if !db.is_empty() {
        let _ = writeln!(out, "  Database:  {db}");
    }
    if let (Some(n), Some(e)) = (
        u64_field(obj, &["total_nodes"]),
        u64_field(obj, &["total_edges"]),
    ) {
        let _ = writeln!(
            out,
            "  Graph:     {} nodes · {} edges",
            format_int(n),
            format_int(e)
        );
    }

    if let Some(issues) = obj.get("scan_issues").and_then(Value::as_array) {
        let count = u64_field(obj, &["scan_issues_count"]).unwrap_or(issues.len() as u64);
        if count == 0 {
            let _ = writeln!(out, "\n✓ Scan issues: 0 (all files parsed cleanly)");
        } else {
            let _ = writeln!(out, "\n⚠ Scan issues ({count}):");
            let rows: Vec<Vec<String>> = issues
                .iter()
                .map(|i| {
                    let sev = i.get("severity").and_then(Value::as_str).unwrap_or("warn");
                    let path = i.get("path").and_then(Value::as_str).unwrap_or("");
                    let line = i.get("line").and_then(Value::as_i64).unwrap_or(0);
                    let loc = if line > 0 {
                        format!("{path}:{line}")
                    } else {
                        path.to_owned()
                    };
                    let msg = i.get("message").and_then(Value::as_str).unwrap_or("");
                    vec![sev.to_owned(), loc, msg.to_owned()]
                })
                .collect();
            out.push_str(&render_table(
                &["Severity".into(), "Location".into(), "Message".into()],
                &rows,
            ));
        }
    }

    if let Some(exts) = obj.get("unindexed_extensions").and_then(Value::as_object) {
        if exts.is_empty() {
            let _ = writeln!(out, "✓ Unindexed source extensions: none");
        } else {
            let _ = writeln!(out, "\nUnindexed File Extensions ({}):", exts.len());
            let mut pairs: Vec<(&String, u64)> = exts
                .iter()
                .map(|(k, v)| (k, v.as_u64().unwrap_or(0)))
                .collect();
            pairs.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(b.0)));
            let rows: Vec<Vec<String>> = pairs
                .into_iter()
                .map(|(ext, cnt)| vec![ext.clone(), format_int(cnt)])
                .collect();
            out.push_str(&render_table(&["Extension".into(), "Files".into()], &rows));
        }
    }
    out
}

fn render_taxonomy(val: &Value) -> String {
    let Some(obj) = val.as_object() else {
        return render_generic_human(val);
    };
    if !obj.contains_key("nodes") && !obj.contains_key("relationships") {
        return render_generic_human(val);
    }
    let mut out = String::new();
    let _ = writeln!(out, "Graph Taxonomy\n");

    if let Some(nodes_obj) = obj.get("nodes").and_then(Value::as_object) {
        for (layer, kinds_val) in nodes_obj {
            if let Some(kinds_map) = kinds_val.as_object() {
                let _ = writeln!(out, "{} ({} kinds):", humanize_key(layer), kinds_map.len());
                let rows: Vec<Vec<String>> = kinds_map
                    .iter()
                    .map(|(kind, props)| {
                        let pstr = props
                            .as_array()
                            .map(|arr| {
                                arr.iter()
                                    .filter_map(Value::as_str)
                                    .take(8)
                                    .collect::<Vec<_>>()
                                    .join(", ")
                            })
                            .unwrap_or_default();
                        vec![kind.clone(), pstr]
                    })
                    .collect();
                out.push_str(&render_table(&["Kind".into(), "Properties".into()], &rows));
                out.push('\n');
            }
        }
    } else if let Some(nodes) = obj.get("nodes").and_then(Value::as_array) {
        let rows: Vec<Vec<String>> = nodes
            .iter()
            .map(|n| {
                let kind = n.get("kind").and_then(Value::as_str).unwrap_or("");
                let count = n.get("count").and_then(Value::as_u64).unwrap_or(0);
                let props = n
                    .get("properties")
                    .and_then(Value::as_array)
                    .map(|arr| {
                        arr.iter()
                            .filter_map(Value::as_str)
                            .take(6)
                            .collect::<Vec<_>>()
                            .join(", ")
                    })
                    .unwrap_or_default();
                vec![kind.to_owned(), format_int(count), props]
            })
            .collect();
        if !rows.is_empty() {
            let _ = writeln!(out, "Node Kinds ({}):", rows.len());
            out.push_str(&render_table(
                &["Kind".into(), "Count".into(), "Properties".into()],
                &rows,
            ));
            out.push('\n');
        }
    }

    if let Some(rels) = obj.get("relationships").and_then(Value::as_object) {
        let mut rows: Vec<Vec<String>> = rels
            .iter()
            .map(|(k, v)| {
                let pairs = v
                    .as_array()
                    .map(|arr| {
                        let items: Vec<&str> = arr.iter().filter_map(Value::as_str).collect();
                        if items.len() > 4 {
                            format!("{} (+{} more)", items[..4].join(", "), items.len() - 4)
                        } else {
                            items.join(", ")
                        }
                    })
                    .unwrap_or_else(|| format_scalar_compact(v));
                vec![k.clone(), pairs]
            })
            .collect();
        rows.sort_by(|a, b| a[0].cmp(&b[0]));
        if !rows.is_empty() {
            let _ = writeln!(out, "Relationship Kinds ({}):", rows.len());
            out.push_str(&render_table(
                &["Relationship".into(), "Connections".into()],
                &rows,
            ));
        }
    }
    out
}

fn render_deps(val: &Value) -> String {
    let Some(obj) = val.as_object() else {
        return render_generic_human(val);
    };
    let mut out = String::new();
    let edges = obj
        .get("dependencies")
        .or_else(|| obj.get("edges"))
        .and_then(Value::as_array);
    if let Some(list) = edges {
        let _ = writeln!(out, "Project Dependencies ({}):\n", list.len());
        if list.is_empty() {
            let _ = writeln!(out, "  (none)");
            return out;
        }
        let rows: Vec<Vec<String>> = list
            .iter()
            .map(|e| {
                let from = e
                    .get("project")
                    .or_else(|| e.get("from"))
                    .or_else(|| e.get("source"))
                    .and_then(Value::as_str)
                    .unwrap_or("");
                let to = e
                    .get("dependency")
                    .or_else(|| e.get("to"))
                    .or_else(|| e.get("target"))
                    .and_then(Value::as_str)
                    .unwrap_or("");
                let kind = e
                    .get("dependency_type")
                    .or_else(|| e.get("kind"))
                    .or_else(|| e.get("relationship"))
                    .and_then(Value::as_str)
                    .unwrap_or("DEPENDS_ON");
                vec![from.to_owned(), to.to_owned(), kind.to_owned()]
            })
            .collect();
        out.push_str(&render_table(
            &["Source".into(), "Target".into(), "Kind".into()],
            &rows,
        ));
        return out;
    }
    render_generic_human(val)
}

fn render_find(val: &Value) -> String {
    let Some(obj) = val.as_object() else {
        return render_generic_human(val);
    };
    let matches = obj
        .get("matches")
        .or_else(|| obj.get("symbols"))
        .or_else(|| obj.get("results"))
        .and_then(Value::as_array);
    if let Some(list) = matches {
        let mut out = String::new();
        let query = str_field(obj, &["query", "symbol"]).unwrap_or("");
        if query.is_empty() {
            let _ = writeln!(out, "Matches ({}):\n", list.len());
        } else {
            let _ = writeln!(out, "Matches for '{query}' ({}):\n", list.len());
        }
        if list.is_empty() {
            let _ = writeln!(out, "  (no matches)");
            return out;
        }
        let rows: Vec<Vec<String>> = list
            .iter()
            .map(|m| {
                let kind = m.get("kind").and_then(Value::as_str).unwrap_or("");
                let name = m.get("name").and_then(Value::as_str).unwrap_or("");
                let file = m
                    .get("file_path")
                    .or_else(|| m.get("filePath"))
                    .or_else(|| m.get("path"))
                    .and_then(Value::as_str)
                    .unwrap_or("");
                let line = m
                    .get("start_line")
                    .or_else(|| m.get("line"))
                    .and_then(Value::as_i64)
                    .unwrap_or(0);
                let loc = if !file.is_empty() && line > 0 {
                    format!("{file}:{line}")
                } else {
                    file.to_owned()
                };
                vec![kind.to_owned(), name.to_owned(), loc]
            })
            .collect();
        out.push_str(&render_table(
            &["Kind".into(), "Symbol".into(), "Location".into()],
            &rows,
        ));
        return out;
    }
    render_generic_human(val)
}

fn render_map(val: &Value) -> String {
    // Overview and viewpoint projections are structured objects with arrays of projects,
    // endpoints, databases, etc. — the generic human renderer formats each section as
    // a clean heading + aligned table.
    render_generic_human(val)
}

/// Smart generic human renderer for structured JSON/YAML reports:
/// - `{ columns: [...], rows: [[...]] }` -> aligned ASCII table
/// - Arrays of flat objects -> aligned ASCII table
/// - Objects -> clean top-level key/value summary + titled sections
pub fn render_generic_human(val: &Value) -> String {
    let mut out = String::new();
    write_human_node(&mut out, val, 0);
    out
}

fn write_human_node(out: &mut String, val: &Value, indent: usize) {
    let pad = "  ".repeat(indent);
    match val {
        Value::Null => {
            let _ = writeln!(out, "{pad}(none)");
        }
        Value::Bool(b) => {
            let _ = writeln!(out, "{pad}{b}");
        }
        Value::Number(n) => {
            let _ = writeln!(out, "{pad}{n}");
        }
        Value::String(s) => {
            for line in s.lines() {
                let _ = writeln!(out, "{pad}{line}");
            }
        }
        Value::Array(arr) => {
            if arr.is_empty() {
                let _ = writeln!(out, "{pad}(none)");
                return;
            }
            if let Some(table_str) = try_render_object_array_table(arr) {
                for line in table_str.lines() {
                    let _ = writeln!(out, "{pad}{line}");
                }
                return;
            }
            for item in arr {
                if is_scalar(item) {
                    let _ = writeln!(out, "{pad}- {}", format_scalar_compact(item));
                } else if let Some(obj) = item.as_object() {
                    let first_kv = obj.iter().next();
                    if let Some((k, v)) = first_kv
                        && is_scalar(v)
                    {
                        let _ = writeln!(
                            out,
                            "{pad}- {}: {}",
                            humanize_key(k),
                            format_scalar_compact(v)
                        );
                        for (rk, rv) in obj.iter().skip(1) {
                            write_kv(out, rk, rv, indent + 1);
                        }
                    } else {
                        let _ = writeln!(out, "{pad}-");
                        write_human_node(out, item, indent + 1);
                    }
                } else {
                    let _ = writeln!(out, "{pad}-");
                    write_human_node(out, item, indent + 1);
                }
            }
        }
        Value::Object(map) => {
            if let Some(table_str) = try_render_columns_rows_table(map) {
                for line in table_str.lines() {
                    let _ = writeln!(out, "{pad}{line}");
                }
                return;
            }
            // Print scalar fields first as a compact header block, then nested sections.
            let mut nested: Vec<(&String, &Value)> = Vec::new();
            for (k, v) in map {
                if is_scalar(v) {
                    if let Value::String(s) = v
                        && s.is_empty()
                    {
                        continue;
                    }
                    let _ = writeln!(
                        out,
                        "{pad}{}: {}",
                        humanize_key(k),
                        format_scalar_compact(v)
                    );
                } else {
                    nested.push((k, v));
                }
            }
            for (k, v) in nested {
                write_kv(out, k, v, indent);
            }
        }
    }
}

fn write_kv(out: &mut String, key: &str, val: &Value, indent: usize) {
    let pad = "  ".repeat(indent);
    let label = humanize_key(key);
    match val {
        Value::Array(arr) if arr.is_empty() => {
            let _ = writeln!(out, "{pad}{label}: (none)");
        }
        Value::Object(m) if m.is_empty() => {
            let _ = writeln!(out, "{pad}{label}: (none)");
        }
        Value::Array(arr) if arr.iter().all(is_scalar) && arr.len() <= 8 => {
            let joined: Vec<String> = arr.iter().map(format_scalar_compact).collect();
            let _ = writeln!(out, "{pad}{label}: {}", joined.join(", "));
        }
        Value::Array(arr) => {
            if indent == 0 {
                out.push('\n');
            }
            let _ = writeln!(out, "{pad}{label} ({}):", arr.len());
            write_human_node(out, val, indent + 1);
        }
        Value::Object(_) => {
            if indent == 0 {
                out.push('\n');
            }
            let _ = writeln!(out, "{pad}{label}:");
            write_human_node(out, val, indent + 1);
        }
        _ => {
            let _ = writeln!(out, "{pad}{label}: {}", format_scalar_compact(val));
        }
    }
}

fn try_render_columns_rows_table(map: &serde_json::Map<String, Value>) -> Option<String> {
    let cols = map.get("columns")?.as_array()?;
    let rows = map.get("rows")?.as_array()?;
    if cols.is_empty() {
        return None;
    }
    let headers: Vec<String> = cols
        .iter()
        .map(|c| c.as_str().map(humanize_key).unwrap_or_else(|| format_scalar_compact(c)))
        .collect();
    let str_rows: Vec<Vec<String>> = rows
        .iter()
        .filter_map(Value::as_array)
        .map(|r| r.iter().map(format_scalar_compact).collect())
        .collect();
    if str_rows.is_empty() {
        return Some("(none)\n".to_owned());
    }
    Some(render_table(&headers, &str_rows))
}

fn try_render_object_array_table(arr: &[Value]) -> Option<String> {
    if arr.is_empty() {
        return None;
    }
    let first = arr.first()?.as_object()?;
    if first.is_empty() || first.len() > 7 {
        return None;
    }
    let keys: Vec<&String> = first.keys().collect();
    // Require all elements to be flat scalar-valued objects with compatible keys.
    for item in arr {
        let obj = item.as_object()?;
        if obj.len() > 7 {
            return None;
        }
        for v in obj.values() {
            if !is_scalar(v) {
                return None;
            }
        }
    }
    let headers: Vec<String> = keys.iter().map(|k| humanize_key(k)).collect();
    let rows: Vec<Vec<String>> = arr
        .iter()
        .map(|item| {
            let obj = item.as_object().expect("checked object");
            keys.iter()
                .map(|k| {
                    obj.get(*k)
                        .map(format_scalar_compact)
                        .unwrap_or_default()
                })
                .collect()
        })
        .collect();
    Some(render_table(&headers, &rows))
}

fn is_scalar(v: &Value) -> bool {
    matches!(
        v,
        Value::Null | Value::Bool(_) | Value::Number(_) | Value::String(_)
    )
}

fn format_scalar_compact(v: &Value) -> String {
    match v {
        Value::Null => "-".to_owned(),
        Value::Bool(b) => b.to_string(),
        Value::Number(n) => n.to_string(),
        Value::String(s) => s.replace('\n', " "),
        Value::Array(arr) => {
            if arr.is_empty() {
                "-".to_owned()
            } else {
                arr.iter()
                    .take(5)
                    .map(format_scalar_compact)
                    .collect::<Vec<_>>()
                    .join(", ")
            }
        }
        Value::Object(m) => {
            if m.is_empty() {
                "-".to_owned()
            } else {
                format!("{{{} fields}}", m.len())
            }
        }
    }
}

fn humanize_key(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len() + 4);
    let mut prev_lower = false;
    let mut capitalize_next = true;
    for ch in raw.chars() {
        if ch == '_' || ch == '-' {
            out.push(' ');
            capitalize_next = true;
            prev_lower = false;
            continue;
        }
        if ch.is_ascii_uppercase() && prev_lower {
            out.push(' ');
            out.push(ch.to_ascii_lowercase());
            prev_lower = false;
            capitalize_next = false;
            continue;
        }
        if capitalize_next {
            out.push(ch.to_ascii_uppercase());
            capitalize_next = false;
        } else {
            out.push(ch);
        }
        prev_lower = ch.is_ascii_lowercase();
    }
    out
}

fn str_field<'a>(obj: &'a serde_json::Map<String, Value>, keys: &[&str]) -> Option<&'a str> {
    for k in keys {
        if let Some(s) = obj.get(*k).and_then(Value::as_str) {
            return Some(s);
        }
    }
    None
}

fn u64_field(obj: &serde_json::Map<String, Value>, keys: &[&str]) -> Option<u64> {
    for k in keys {
        if let Some(n) = obj.get(*k).and_then(Value::as_u64) {
            return Some(n);
        }
    }
    None
}

fn format_int(n: u64) -> String {
    let s = n.to_string();
    let mut out = String::with_capacity(s.len() + s.len() / 3);
    for (i, ch) in s.chars().enumerate() {
        if i > 0 && (s.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(ch);
    }
    out
}

fn truncate_cell(s: &str, max_chars: usize) -> String {
    let count = s.chars().count();
    if count <= max_chars {
        return s.to_owned();
    }
    let mut out: String = s.chars().take(max_chars.saturating_sub(1)).collect();
    out.push('…');
    out
}
