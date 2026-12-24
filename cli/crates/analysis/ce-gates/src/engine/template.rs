use ce_ontology::NodeKind;
use serde_json::{Map, Value};

use super::{GraphEdgeRef, GraphNodeRef};

/// Hand-written single-pass `{token}` / `{token|fallback}` template interpolator (no regex).
#[allow(clippy::too_many_arguments)]
pub(super) fn interpolate_template(
    template: &str,
    columns: &[String],
    row: &[Value],
    graph_nodes: &[GraphNodeRef<'_>],
    graph_edges: &[GraphEdgeRef<'_>],
    file: Option<&str>,
    line: i32,
    column: i32,
    symbol: Option<&str>,
    target: Option<&str>,
) -> String {
    let bytes = template.as_bytes();
    let mut out = String::with_capacity(template.len() + 32);
    let mut i = 0;

    while i < bytes.len() {
        if bytes[i] == b'{'
            && let Some((token, fallback, end_idx)) = parse_placeholder(template, i) {
                let resolved = resolve_token_value(
                    token,
                    columns,
                    row,
                    graph_nodes,
                    graph_edges,
                    file,
                    line,
                    column,
                    symbol,
                    target,
                );
                if let Some(val) = resolved.filter(|s| !s.is_empty()) {
                    out.push_str(&val);
                } else if let Some(fb) = fallback {
                    out.push_str(fb);
                } else {
                    out.push_str(&template[i..=end_idx]);
                }
                i = end_idx + 1;
                continue;
            }
        let Some(ch) = template[i..].chars().next() else {
            break;
        };
        out.push(ch);
        i += ch.len_utf8();
    }

    out
}

/// Matches `\{([a-zA-Z0-9_\.]+)(?:\|([^}]*))?\}` starting at `start` (where `bytes[start] == b'{'`).
pub(super) fn parse_placeholder(template: &str, start: usize) -> Option<(&str, Option<&str>, usize)> {
    let bytes = template.as_bytes();
    let mut j = start + 1;
    let tok_start = j;
    while j < bytes.len() {
        let b = bytes[j];
        if b.is_ascii_alphanumeric() || b == b'_' || b == b'.' {
            j += 1;
        } else {
            break;
        }
    }
    if j == tok_start || j >= bytes.len() {
        return None;
    }
    let token = &template[tok_start..j];
    if bytes[j] == b'}' {
        return Some((token, None, j));
    }
    if bytes[j] == b'|' {
        let fb_start = j + 1;
        let close = template[fb_start..].find('}')? + fb_start;
        return Some((token, Some(&template[fb_start..close]), close));
    }
    None
}

const NODE_PATH_FALLBACKS: &[(&str, &str)] = &[
    ("path", "file_path"),
    ("file_path", "path"),
    ("full_name", "name"),
];

const NODE_TEXT_FALLBACKS: &[(&str, &str)] = &[("text", "value"), ("value", "text")];

const NODE_LINE_FALLBACKS: &[(&str, &str)] = &[("line", "start_line")];

#[allow(clippy::too_many_arguments)]
pub(super) fn resolve_token_value(
    token: &str,
    columns: &[String],
    row: &[Value],
    graph_nodes: &[GraphNodeRef<'_>],
    graph_edges: &[GraphEdgeRef<'_>],
    file: Option<&str>,
    line: i32,
    column: i32,
    symbol: Option<&str>,
    target: Option<&str>,
) -> Option<String> {
    if let Some(builtin) = resolve_builtin_token(token, file, line, column, symbol, target) {
        return Some(builtin);
    }

    if let Some((entity_key, prop_key)) = token.split_once('.')
        && let Some(dotted) =
            resolve_dotted_entity_token(entity_key, prop_key, graph_nodes, graph_edges)
    {
        return Some(dotted);
    }

    if let Some(v) = get_row_value_ci(columns, row, token)
        && !v.is_null()
    {
        return Some(format_json_value(v));
    }

    if let Some(first_node) = graph_nodes.first()
        && let Some(v) = get_map_value_ci(first_node.properties, token)
        && !v.is_null()
    {
        return Some(format_json_value(v));
    }

    None
}

fn resolve_builtin_token(
    token: &str,
    file: Option<&str>,
    line: i32,
    column: i32,
    symbol: Option<&str>,
    target: Option<&str>,
) -> Option<String> {
    if token.eq_ignore_ascii_case("file") {
        return Some(file.unwrap_or_default().to_owned());
    }
    if token.eq_ignore_ascii_case("line") {
        return Some(if line > 0 { line.to_string() } else { String::new() });
    }
    if token.eq_ignore_ascii_case("column") || token.eq_ignore_ascii_case("col") {
        return Some(if column > 0 {
            column.to_string()
        } else {
            String::new()
        });
    }
    if token.eq_ignore_ascii_case("symbol") {
        return Some(symbol.unwrap_or_default().to_owned());
    }
    if token.eq_ignore_ascii_case("target") {
        return Some(target.unwrap_or_default().to_owned());
    }
    if token.eq_ignore_ascii_case("location") {
        return Some(format_token_location(file.unwrap_or_default(), line, column));
    }
    None
}

fn format_token_location(file: &str, line: i32, column: i32) -> String {
    if line > 0 && column > 0 {
        format!("{file}:{line}:{column}")
    } else if line > 0 {
        format!("{file}:{line}")
    } else {
        file.to_owned()
    }
}

fn resolve_dotted_entity_token(
    entity_key: &str,
    prop_key: &str,
    graph_nodes: &[GraphNodeRef<'_>],
    graph_edges: &[GraphEdgeRef<'_>],
) -> Option<String> {
    if let Some(node) = graph_nodes
        .iter()
        .find(|n| n.prop_name.eq_ignore_ascii_case(entity_key))
        && let Some(val) = resolve_node_prop_token(node, prop_key)
    {
        return Some(val);
    }

    // Fall back across canonical role aliases (e.g. `{callee.name}` when query uses `callee AS target`).
    let role_group = if CANONICAL_TARGET_ROLES
        .iter()
        .any(|&cand| entity_key.eq_ignore_ascii_case(cand))
    {
        Some(CANONICAL_TARGET_ROLES)
    } else if CANONICAL_SOURCE_ROLES
        .iter()
        .any(|&cand| entity_key.eq_ignore_ascii_case(cand))
    {
        Some(CANONICAL_SOURCE_ROLES)
    } else {
        None
    };
    if let Some(roles) = role_group
        && let Some(node) = graph_nodes
            .iter()
            .find(|n| roles.iter().any(|&r| n.prop_name.eq_ignore_ascii_case(r)))
        && let Some(val) = resolve_node_prop_token(node, prop_key)
    {
        return Some(val);
    }

    if let Some(edge) = graph_edges
        .iter()
        .find(|e| e.prop_name.eq_ignore_ascii_case(entity_key))
    {
        if prop_key.eq_ignore_ascii_case("type") || prop_key.eq_ignore_ascii_case("kind") {
            return edge.rel_type.clone();
        }
        if let Some(v) = get_map_value_ci(edge.properties, prop_key)
            && !v.is_null()
        {
            return Some(format_json_value(v));
        }
    }
    None
}

fn resolve_node_prop_token(node: &GraphNodeRef<'_>, prop_key: &str) -> Option<String> {
    if prop_key.eq_ignore_ascii_case("id")
        && let Some(ref id) = node.id
        && !id.is_empty()
    {
        return Some(id.clone());
    }
    if prop_key.eq_ignore_ascii_case("label") && node.kind != NodeKind::Unspecified {
        return Some(node.kind.label().to_owned());
    }
    if let Some(v) = get_map_value_ci(node.properties, prop_key)
        && !v.is_null()
    {
        return Some(format_json_value(v));
    }
    if let Some(s) = node.get_string(&[prop_key]) {
        return Some(s);
    }
    if prop_key.eq_ignore_ascii_case("kind") && node.kind != NodeKind::Unspecified {
        return Some(node.kind.label().to_owned());
    }
    let fallback_key = NODE_PATH_FALLBACKS
        .iter()
        .chain(NODE_TEXT_FALLBACKS)
        .chain(NODE_LINE_FALLBACKS)
        .find(|&&(k, _)| prop_key.eq_ignore_ascii_case(k))
        .map(|&(_, v)| v)?;
    let v = get_map_value_ci(node.properties, fallback_key)?;
    (!v.is_null()).then(|| format_json_value(v))
}

pub(super) fn format_json_value(val: &Value) -> String {
    match val {
        Value::String(s) => s.clone(),
        Value::Array(arr) => {
            let mut out = String::new();
            for (idx, item) in arr.iter().enumerate() {
                if idx > 0 {
                    out.push_str(", ");
                }
                out.push_str(&format_json_value(item));
            }
            out
        }
        Value::Number(n) => n.to_string(),
        Value::Bool(b) => if *b { "true" } else { "false" }.to_owned(),
        Value::Null => String::new(),
        other => other.to_string(),
    }
}

pub(super) fn get_row_value_ci<'a>(columns: &[String], row: &'a [Value], key: &str) -> Option<&'a Value> {
    let n = columns.len().min(row.len());
    for i in 0..n {
        if columns[i].eq_ignore_ascii_case(key) {
            return Some(&row[i]);
        }
    }
    None
}

pub(super) fn get_map_value_ci<'a>(map: &'a Map<String, Value>, key: &str) -> Option<&'a Value> {
    if let Some(v) = map.get(key) {
        return Some(v);
    }
    map.iter()
        .find(|(k, _)| k.eq_ignore_ascii_case(key))
        .map(|(_, v)| v)
}

pub(super) fn value_to_scalar_string(val: &Value) -> Option<String> {
    match val {
        Value::String(s) => Some(s.clone()),
        Value::Number(n) => Some(n.to_string()),
        Value::Bool(b) => Some(if *b { "true" } else { "false" }.to_owned()),
        _ => None,
    }
}

pub(super) fn value_to_i32(val: &Value) -> Option<i32> {
    match val {
        Value::Number(n) => n
            .as_i64()
            .map(|v| v as i32)
            .or_else(|| n.as_f64().map(|v| v as i32)),
        Value::String(s) => s.trim().parse::<i32>().ok(),
        _ => None,
    }
}

pub(super) fn extract_row_string(columns: &[String], row: &[Value], keys: &[&str]) -> Option<String> {
    for &key in keys {
        if let Some(v) = get_row_value_ci(columns, row, key)
            && let Some(s) = value_to_scalar_string(v) {
                return Some(s);
            }
    }
    None
}

pub(super) fn extract_map_string(map: &Map<String, Value>, keys: &[&str]) -> Option<String> {
    for &key in keys {
        if let Some(v) = get_map_value_ci(map, key)
            && let Some(s) = value_to_scalar_string(v) {
                return Some(s);
            }
    }
    None
}

pub(super) fn extract_row_int(columns: &[String], row: &[Value], keys: &[&str]) -> i32 {
    for &key in keys {
        if let Some(v) = get_row_value_ci(columns, row, key)
            && let Some(i) = value_to_i32(v) {
                return i;
            }
    }
    0
}

pub(super) fn extract_map_int(map: &Map<String, Value>, keys: &[&str]) -> i32 {
    for &key in keys {
        if let Some(v) = get_map_value_ci(map, key)
            && let Some(i) = value_to_i32(v) {
                return i;
            }
    }
    0
}

pub(super) fn is_literal_evidence_node(prop_name: &str, kind: NodeKind) -> bool {
    matches!(
        kind,
        NodeKind::CallLiteral | NodeKind::CallArgument | NodeKind::Parameter
    ) || prop_name.eq_ignore_ascii_case("lit")
        || prop_name.eq_ignore_ascii_case("arg")
        || prop_name.eq_ignore_ascii_case("literal")
}

pub(super) fn is_relationship_alias(name: &str) -> bool {
    name.eq_ignore_ascii_case("r")
        || name.eq_ignore_ascii_case("rel")
        || name.eq_ignore_ascii_case("edge")
        || name.eq_ignore_ascii_case("call")
}

const CANONICAL_SOURCE_ROLES: &[&str] = &["source", "src", "caller", "from", "fn"];
const CANONICAL_TARGET_ROLES: &[&str] = &["target", "tgt", "callee", "destination", "to"];

pub(super) fn is_source_node_role(prop_name: &str, kind: NodeKind) -> bool {
    CANONICAL_SOURCE_ROLES
        .iter()
        .any(|&cand| prop_name.eq_ignore_ascii_case(cand))
        || matches!(
            kind,
            NodeKind::Function
                | NodeKind::Type
                | NodeKind::Member
                | NodeKind::Scope
                | NodeKind::Project
                | NodeKind::Service
                | NodeKind::App
                | NodeKind::Worker
                | NodeKind::Library
                | NodeKind::SharedLibrary
                | NodeKind::CliTool
                | NodeKind::TestSuite
        )
}

pub(super) fn is_target_node_role(prop_name: &str) -> bool {
    CANONICAL_TARGET_ROLES
        .iter()
        .any(|&cand| prop_name.eq_ignore_ascii_case(cand))
}
