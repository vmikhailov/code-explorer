//! Token-efficient YAML and TOON (Token-Oriented Object Notation) serializer & parser.
//!
//! Direct port of C# `ToonYamlSerializer.cs`, preserving JSON key insertion order so TOON
//! tabular headers (`[col1,col2,...]:`) and compact Cypher YAML tables stay 100% deterministic.

use ce_storage::QueryResult;
use serde::de::{self, DeserializeSeed, Deserializer, MapAccess, SeqAccess, Visitor};
use serde_json::Value;
use std::fmt::{self, Write};

const TABULAR_ROW_THRESHOLD: usize = 5;

/// YAML standby response returned when the MCP server is running globally with no workspace bound.
pub const STANDBY_MESSAGE_YAML: &str = "\
status: standby
message: No workspace is currently bound to this MCP session.
hint: Pass 'workspacePath' on any tool call, or open an indexed workspace as an MCP client root.";

/// Order-preserving JSON/YAML value representation for deterministic TOON and YAML formatting.
#[derive(Debug, Clone, PartialEq)]
pub enum OrderedValue {
    Null,
    Bool(bool),
    Int(i64),
    Float(f64),
    String(String),
    Array(Vec<OrderedValue>),
    Object(Vec<(String, OrderedValue)>),
}

impl OrderedValue {
    pub fn is_null(&self) -> bool {
        matches!(self, Self::Null)
    }

    pub fn as_bool(&self) -> Option<bool> {
        match self {
            Self::Bool(b) => Some(*b),
            _ => None,
        }
    }

    pub fn as_i64(&self) -> Option<i64> {
        match self {
            Self::Int(n) => Some(*n),
            _ => None,
        }
    }

    pub fn as_f64(&self) -> Option<f64> {
        match self {
            Self::Float(f) => Some(*f),
            Self::Int(n) => Some(*n as f64),
            _ => None,
        }
    }

    pub fn as_str(&self) -> Option<&str> {
        match self {
            Self::String(s) => Some(s.as_str()),
            _ => None,
        }
    }

    pub fn as_array(&self) -> Option<&[OrderedValue]> {
        match self {
            Self::Array(a) => Some(a.as_slice()),
            _ => None,
        }
    }

    pub fn as_object(&self) -> Option<&[(String, OrderedValue)]> {
        match self {
            Self::Object(o) => Some(o.as_slice()),
            _ => None,
        }
    }

    pub fn get(&self, key: &str) -> Option<&OrderedValue> {
        self.as_object()?
            .iter()
            .find(|(k, _)| k == key)
            .map(|(_, v)| v)
    }

    pub fn from_json_value(v: &Value) -> Self {
        match v {
            Value::Null => Self::Null,
            Value::Bool(b) => Self::Bool(*b),
            Value::Number(n) => {
                if let Some(i) = n.as_i64() {
                    Self::Int(i)
                } else {
                    Self::Float(n.as_f64().unwrap_or(0.0))
                }
            }
            Value::String(s) => Self::String(s.clone()),
            Value::Array(arr) => Self::Array(arr.iter().map(Self::from_json_value).collect()),
            Value::Object(map) => Self::Object(
                map.iter()
                    .map(|(k, val)| (k.clone(), Self::from_json_value(val)))
                    .collect(),
            ),
        }
    }
}

struct OrderedVisitor;

impl<'de> Visitor<'de> for OrderedVisitor {
    type Value = OrderedValue;

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("any valid JSON value")
    }

    fn visit_bool<E>(self, v: bool) -> Result<Self::Value, E> {
        Ok(OrderedValue::Bool(v))
    }

    fn visit_i64<E>(self, v: i64) -> Result<Self::Value, E> {
        Ok(OrderedValue::Int(v))
    }

    fn visit_u64<E>(self, v: u64) -> Result<Self::Value, E> {
        match i64::try_from(v) {
            Ok(i) => Ok(OrderedValue::Int(i)),
            Err(_) => Ok(OrderedValue::Float(v as f64)),
        }
    }

    fn visit_f64<E>(self, v: f64) -> Result<Self::Value, E> {
        Ok(OrderedValue::Float(v))
    }

    fn visit_str<E>(self, v: &str) -> Result<Self::Value, E> {
        Ok(OrderedValue::String(v.to_owned()))
    }

    fn visit_string<E>(self, v: String) -> Result<Self::Value, E> {
        Ok(OrderedValue::String(v))
    }

    fn visit_none<E>(self) -> Result<Self::Value, E> {
        Ok(OrderedValue::Null)
    }

    fn visit_unit<E>(self) -> Result<Self::Value, E> {
        Ok(OrderedValue::Null)
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
        let mut items = Vec::with_capacity(seq.size_hint().unwrap_or(0));
        while let Some(el) = seq.next_element_seed(OrderedSeed)? {
            items.push(el);
        }
        Ok(OrderedValue::Array(items))
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
        let mut entries = Vec::with_capacity(map.size_hint().unwrap_or(0));
        while let Some(key) = map.next_key::<String>()? {
            let val = map.next_value_seed(OrderedSeed)?;
            entries.push((key, val));
        }
        Ok(OrderedValue::Object(entries))
    }
}

struct OrderedSeed;

impl<'de> de::DeserializeSeed<'de> for OrderedSeed {
    type Value = OrderedValue;

    fn deserialize<D: Deserializer<'de>>(self, deserializer: D) -> Result<Self::Value, D::Error> {
        deserializer.deserialize_any(OrderedVisitor)
    }
}

/// Parses JSON while preserving exact object key order.
pub fn parse_json_ordered(json: &str) -> Result<OrderedValue, String> {
    let mut de = serde_json::Deserializer::from_str(json);
    OrderedSeed
        .deserialize(&mut de)
        .map_err(|e| format!("Invalid JSON: {e}"))
}

/// Serializes a JSON string to TOON (Token-Oriented Object Notation).
pub fn serialize_toon(json: &str) -> Result<String, String> {
    let val = parse_json_ordered(json)?;
    Ok(serialize_toon_value(&val))
}

/// Serializes an [`OrderedValue`] to TOON.
pub fn serialize_toon_value(element: &OrderedValue) -> String {
    let mut sb = String::new();
    write_toon_element(&mut sb, element, 0, None);
    sb.trim_end().to_owned()
}

/// Serializes a JSON string to compact YAML (omitting empty/null object fields and inlining scalar arrays).
pub fn serialize_yaml(json: &str) -> Result<String, String> {
    let val = parse_json_ordered(json)?;
    Ok(serialize_yaml_value(&val))
}

/// Serializes an [`OrderedValue`] to compact YAML.
pub fn serialize_yaml_value(element: &OrderedValue) -> String {
    let mut sb = String::new();
    write_yaml_element(&mut sb, element, 0, false);
    sb.trim_end().to_owned()
}

/// Serializes a [`QueryResult`] into compact YAML (tabular `columns`+`rows` for >=5 scalar rows,
/// flat array for single-column results, or object list otherwise).
pub fn serialize_cypher_result_yaml(result: &QueryResult) -> String {
    if result.rows.len() >= TABULAR_ROW_THRESHOLD
        && result.columns.len() >= 2
        && is_scalar_table_result(result)
    {
        let mut sb = String::new();
        let cols: Vec<String> = result.columns.iter().map(|c| format_yaml_string(c)).collect();
        let _ = writeln!(sb, "columns: [{}]", cols.join(", "));
        let _ = writeln!(sb, "rows:");
        for row in &result.rows {
            let count = result.columns.len().min(row.len());
            let mut cells = Vec::with_capacity(count);
            for v in &row[..count] {
                let ov = OrderedValue::from_json_value(v);
                let cell = match &ov {
                    OrderedValue::Null => "null".to_owned(),
                    OrderedValue::Array(items) => format_inline_scalar_array(items),
                    _ => format_yaml_primitive(&ov),
                };
                cells.push(cell);
            }
            let _ = writeln!(sb, "- [{}]", cells.join(", "));
        }
        return sb.trim_end().to_owned();
    }

    let val = query_result_to_ordered(result);
    serialize_yaml_value(&val)
}

fn is_scalar_table_result(result: &QueryResult) -> bool {
    for row in &result.rows {
        for val in row {
            match val {
                Value::Object(_) => return false,
                Value::Array(arr) if arr.iter().any(|x| x.is_object() || x.is_array()) => {
                    return false;
                }
                _ => {}
            }
        }
    }
    true
}

fn query_result_to_ordered(result: &QueryResult) -> OrderedValue {
    if result.rows.is_empty() {
        return OrderedValue::Array(Vec::new());
    }
    if result.columns.len() == 1 {
        let list = result
            .rows
            .iter()
            .map(|row| {
                row.first()
                    .map(OrderedValue::from_json_value)
                    .unwrap_or(OrderedValue::Null)
            })
            .collect();
        return OrderedValue::Array(list);
    }
    let list = result
        .rows
        .iter()
        .map(|row| {
            let count = result.columns.len().min(row.len());
            let entries = result.columns[..count]
                .iter()
                .zip(row[..count].iter())
                .map(|(c, v)| (c.clone(), OrderedValue::from_json_value(v)))
                .collect();
            OrderedValue::Object(entries)
        })
        .collect();
    OrderedValue::Array(list)
}

fn is_empty_yaml_value(val: &OrderedValue) -> bool {
    match val {
        OrderedValue::Null => true,
        OrderedValue::String(s) => s.is_empty(),
        OrderedValue::Array(arr) => arr.is_empty() || arr.iter().all(is_empty_yaml_value),
        OrderedValue::Object(obj) => {
            obj.is_empty() || obj.iter().all(|(_, v)| is_empty_yaml_value(v))
        }
        _ => false,
    }
}

fn is_scalar_yaml_array(items: &[OrderedValue]) -> bool {
    !items
        .iter()
        .any(|i| matches!(i, OrderedValue::Object(_) | OrderedValue::Array(_)))
}

fn format_inline_scalar_array(items: &[OrderedValue]) -> String {
    let parts: Vec<String> = items
        .iter()
        .filter(|item| !is_empty_yaml_value(item))
        .map(format_yaml_primitive)
        .collect();
    format!("[{}]", parts.join(", "))
}

fn write_yaml_element(
    sb: &mut String,
    element: &OrderedValue,
    indent_level: usize,
    is_list_item: bool,
) {
    let indent = " ".repeat(indent_level);
    match element {
        OrderedValue::Object(props) => {
            let non_empty: Vec<&(String, OrderedValue)> = props
                .iter()
                .filter(|(_, v)| !is_empty_yaml_value(v))
                .collect();
            if non_empty.is_empty() {
                let pfx = if is_list_item { "" } else { indent.as_str() };
                let _ = writeln!(sb, "{pfx}{{}}");
                return;
            }
            for (idx, (k, v)) in non_empty.iter().enumerate() {
                let prefix = if idx == 0 && is_list_item {
                    ""
                } else {
                    indent.as_str()
                };
                match v {
                    OrderedValue::Object(_) => {
                        let _ = writeln!(sb, "{prefix}{}:", escape_yaml_key(k));
                        write_yaml_element(sb, v, indent_level + 2, false);
                    }
                    OrderedValue::Array(arr) => {
                        if is_scalar_yaml_array(arr) {
                            let _ = writeln!(
                                sb,
                                "{prefix}{}: {}",
                                escape_yaml_key(k),
                                format_inline_scalar_array(arr)
                            );
                        } else {
                            let _ = writeln!(sb, "{prefix}{}:", escape_yaml_key(k));
                            write_yaml_element(sb, v, indent_level + 2, false);
                        }
                    }
                    _ => {
                        let _ = writeln!(
                            sb,
                            "{prefix}{}: {}",
                            escape_yaml_key(k),
                            format_yaml_primitive(v)
                        );
                    }
                }
            }
        }
        OrderedValue::Array(raw_items) => {
            let items: Vec<&OrderedValue> = if indent_level == 0 {
                raw_items.iter().collect()
            } else {
                raw_items
                    .iter()
                    .filter(|i| !is_empty_yaml_value(i))
                    .collect()
            };
            if items.is_empty() {
                let _ = writeln!(sb, "{indent}[]");
                return;
            }
            if indent_level > 0
                && items
                    .iter()
                    .all(|i| !matches!(i, OrderedValue::Object(_) | OrderedValue::Array(_)))
            {
                let owned: Vec<OrderedValue> = items.into_iter().cloned().collect();
                let _ = writeln!(sb, "{indent}{}", format_inline_scalar_array(&owned));
                return;
            }
            for item in items {
                match item {
                    OrderedValue::Object(_) => {
                        sb.push_str(&indent);
                        sb.push_str("- ");
                        write_yaml_element(sb, item, indent_level + 2, true);
                    }
                    OrderedValue::Array(_) => {
                        let _ = writeln!(sb, "{indent}-");
                        write_yaml_element(sb, item, indent_level + 2, false);
                    }
                    _ => {
                        let _ = writeln!(sb, "{indent}- {}", format_yaml_primitive(item));
                    }
                }
            }
        }
        _ => {
            let _ = writeln!(sb, "{indent}{}", format_yaml_primitive(element));
        }
    }
}

fn escape_yaml_key(key: &str) -> String {
    if key.is_empty() {
        return "\"\"".to_owned();
    }
    if needs_yaml_quoting(key) {
        quote_yaml_double(key)
    } else {
        key.to_owned()
    }
}

fn format_yaml_primitive(elem: &OrderedValue) -> String {
    match elem {
        OrderedValue::Null => "null".to_owned(),
        OrderedValue::Bool(b) => {
            if *b {
                "true".to_owned()
            } else {
                "false".to_owned()
            }
        }
        OrderedValue::Int(i) => i.to_string(),
        OrderedValue::Float(f) => format!("{f}"),
        OrderedValue::String(s) => format_yaml_string(s),
        OrderedValue::Array(_) | OrderedValue::Object(_) => String::new(),
    }
}

fn format_yaml_string(s: &str) -> String {
    if s.is_empty() {
        return "\"\"".to_owned();
    }
    if needs_yaml_quoting(s) {
        quote_yaml_double(s)
    } else {
        s.to_owned()
    }
}

fn needs_yaml_quoting(s: &str) -> bool {
    if s.eq_ignore_ascii_case("true")
        || s.eq_ignore_ascii_case("false")
        || s.eq_ignore_ascii_case("null")
        || s.eq_ignore_ascii_case("yes")
        || s.eq_ignore_ascii_case("no")
        || s.eq_ignore_ascii_case("on")
        || s.eq_ignore_ascii_case("off")
        || s == "~"
        || s.parse::<i64>().is_ok()
        || s.parse::<f64>().is_ok()
    {
        return true;
    }
    if s.starts_with([
        ' ', '\t', '-', '?', '&', '*', '!', '|', '>', '\'', '"', '%', '@', '`',
    ]) || s.ends_with([' ', '\t'])
    {
        return true;
    }
    s.chars().any(|c| {
        matches!(
            c,
            ',' | ':' | '#' | '\n' | '\r' | '\t' | '"' | '[' | ']' | '{' | '}' | '\\'
        )
    })
}

fn quote_yaml_double(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for ch in s.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// Parses block YAML mappings, sequences, flow arrays/objects, or JSON into [`OrderedValue`].
pub fn parse_yaml_or_json(input: &str) -> OrderedValue {
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return OrderedValue::Null;
    }

    if (trimmed.starts_with('{') || trimmed.starts_with('['))
        && let Ok(parsed) = parse_json_ordered(trimmed)
        && !parsed.is_null()
    {
        return parsed;
    }
    if (trimmed.starts_with('[') && trimmed.ends_with(']'))
        || (trimmed.starts_with('{') && trimmed.ends_with('}'))
    {
        return parse_yaml_scalar_or_flow(trimmed);
    }

    let normalized = trimmed.replace("\r\n", "\n");
    let non_empty: Vec<&str> = normalized
        .split('\n')
        .map(str::trim_end)
        .filter(|l| !l.trim().is_empty() && !l.trim_start().starts_with('#'))
        .collect();

    if non_empty.is_empty() {
        return OrderedValue::Null;
    }

    let first_t = non_empty[0].trim_start();
    if first_t.starts_with("- ") || first_t == "-" {
        parse_yaml_sequence(&non_empty)
    } else {
        parse_yaml_object(&non_empty)
    }
}

fn parse_yaml_sequence(lines: &[&str]) -> OrderedValue {
    let mut items = Vec::new();
    let mut current: Option<Vec<String>> = None;
    let base_indent = lines
        .iter()
        .filter_map(|line| {
            let t = line.trim_start();
            if t.starts_with("- ") || t == "-" {
                Some(line.len() - t.len())
            } else {
                None
            }
        })
        .min()
        .unwrap_or(0);
    let child_strip = base_indent + 2;

    for &line in lines {
        let t = line.trim_start();
        let indent = line.len() - t.len();
        if indent == base_indent && (t.starts_with("- ") || t == "-") {
            if let Some(prev) = current.take()
                && !prev.is_empty()
            {
                items.push(finalize_sequence_item(&prev));
            }
            let mut next_vec = Vec::new();
            let after_dash = if t.len() > 2 { t[2..].trim() } else { "" };
            if !after_dash.is_empty() {
                next_vec.push(after_dash.to_owned());
            }
            current = Some(next_vec);
        } else if let Some(ref mut cur) = current {
            let stripped = if indent >= child_strip {
                &line[child_strip..]
            } else {
                t
            };
            cur.push(stripped.to_owned());
        }
    }

    if let Some(prev) = current
        && !prev.is_empty()
    {
        items.push(finalize_sequence_item(&prev));
    }

    OrderedValue::Array(items)
}

fn finalize_sequence_item(item_lines: &[String]) -> OrderedValue {
    if item_lines.len() == 1
        && (item_lines[0].starts_with('[')
            || item_lines[0].starts_with('{')
            || !item_lines[0].contains(':'))
    {
        return parse_yaml_scalar_or_flow(&item_lines[0]);
    }
    let refs: Vec<&str> = item_lines.iter().map(String::as_str).collect();
    parse_yaml_object(&refs)
}

fn parse_yaml_object(lines: &[&str]) -> OrderedValue {
    let mut props = Vec::new();
    let mut i = 0;
    while i < lines.len() {
        let line = lines[i].trim();
        let Some(colon_idx) = line.find(':') else {
            i += 1;
            continue;
        };
        if colon_idx == 0 {
            i += 1;
            continue;
        }
        let key = unquote_yaml(line[..colon_idx].trim());
        let val_part = line[colon_idx + 1..].trim();
        if !val_part.is_empty() {
            props.push((key, parse_yaml_scalar_or_flow(val_part)));
        } else {
            let base_indent = lines[i].len() - lines[i].trim_start().len();
            let mut child_lines = Vec::new();
            while i + 1 < lines.len() {
                let next_line = lines[i + 1];
                let next_trimmed = next_line.trim_start();
                let next_indent = next_line.len() - next_trimmed.len();
                let is_same_indent_list = next_indent == base_indent
                    && (next_trimmed.starts_with("- ") || next_trimmed == "-");
                if next_indent < base_indent || (next_indent == base_indent && !is_same_indent_list)
                {
                    break;
                }
                i += 1;
                child_lines.push(lines[i]);
            }
            if !child_lines.is_empty() {
                let child_val = if child_lines[0].trim_start().starts_with('-') {
                    parse_yaml_sequence(&child_lines)
                } else {
                    parse_yaml_object(&child_lines)
                };
                props.push((key, child_val));
            }
        }
        i += 1;
    }
    OrderedValue::Object(props)
}

fn parse_yaml_scalar_or_flow(text: &str) -> OrderedValue {
    let normalized_owned;
    let normalized = if text.contains('\n') {
        normalized_owned = text.replace("\r\n", " ").replace('\n', " ");
        normalized_owned.trim()
    } else {
        text.trim()
    };

    if normalized.starts_with('[') && normalized.ends_with(']') {
        if let Ok(json_try) = parse_json_ordered(normalized)
            && !json_try.is_null()
        {
            return json_try;
        }
        let inner = normalized[1..normalized.len() - 1].trim();
        if inner.is_empty() {
            return OrderedValue::Array(Vec::new());
        }
        let parts = split_top_level_flow_items(inner);
        return OrderedValue::Array(
            parts
                .iter()
                .map(|p| parse_yaml_scalar_or_flow(p))
                .collect(),
        );
    }

    if normalized.starts_with('{') && normalized.ends_with('}') {
        if let Ok(json_try) = parse_json_ordered(normalized)
            && !json_try.is_null()
        {
            return json_try;
        }
        let inner = normalized[1..normalized.len() - 1].trim();
        if inner.is_empty() {
            return OrderedValue::Object(Vec::new());
        }
        let parts = split_top_level_flow_items(inner);
        let refs: Vec<&str> = parts.iter().map(String::as_str).collect();
        return parse_yaml_object(&refs);
    }

    parse_yaml_scalar(text)
}

fn parse_yaml_scalar(raw: &str) -> OrderedValue {
    let s = raw.trim();
    if s == "null" || s == "~" || s.is_empty() {
        return OrderedValue::Null;
    }
    if s.eq_ignore_ascii_case("true") {
        return OrderedValue::Bool(true);
    }
    if s.eq_ignore_ascii_case("false") {
        return OrderedValue::Bool(false);
    }
    if !s.starts_with('"') && !s.starts_with('\'') {
        if let Ok(i) = s.parse::<i64>() {
            return OrderedValue::Int(i);
        }
        if let Ok(f) = s.parse::<f64>() {
            return OrderedValue::Float(f);
        }
    }
    OrderedValue::String(unquote_yaml(s))
}

fn unquote_yaml(s: &str) -> String {
    if s.len() >= 2 && s.starts_with('"') && s.ends_with('"') {
        let inner = &s[1..s.len() - 1];
        let mut out = String::with_capacity(inner.len());
        let mut chars = inner.chars();
        while let Some(ch) = chars.next() {
            if ch == '\\' {
                match chars.next() {
                    Some('"') => out.push('"'),
                    Some('\\') => out.push('\\'),
                    Some('n') => out.push('\n'),
                    Some('r') => out.push('\r'),
                    Some('t') => out.push('\t'),
                    Some(other) => {
                        out.push('\\');
                        out.push(other);
                    }
                    None => out.push('\\'),
                }
            } else {
                out.push(ch);
            }
        }
        return out;
    }
    if s.len() >= 2 && s.starts_with('\'') && s.ends_with('\'') {
        return s[1..s.len() - 1].replace("''", "'");
    }
    s.to_owned()
}

fn split_top_level_flow_items(inner: &str) -> Vec<String> {
    let mut items = Vec::new();
    let mut depth = 0usize;
    let mut in_dq = false;
    let mut in_sq = false;
    let mut start = 0usize;
    let bytes = inner.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        let ch = bytes[i];
        if ch == b'\\' && in_dq {
            i += 2;
            continue;
        }
        if ch == b'"' && !in_sq {
            in_dq = !in_dq;
        } else if ch == b'\'' && !in_dq {
            in_sq = !in_sq;
        } else if !in_dq && !in_sq {
            if ch == b'[' || ch == b'{' {
                depth += 1;
            } else if (ch == b']' || ch == b'}') && depth > 0 {
                depth -= 1;
            } else if ch == b',' && depth == 0 {
                items.push(inner[start..i].trim().to_owned());
                start = i + 1;
            }
        }
        i += 1;
    }
    if start <= inner.len() {
        let tail = inner[start..].trim();
        if !tail.is_empty() {
            items.push(tail.to_owned());
        }
    }
    items
}

fn write_toon_element(
    sb: &mut String,
    element: &OrderedValue,
    indent_level: usize,
    property_name: Option<&str>,
) {
    let indent = " ".repeat(indent_level);
    match element {
        OrderedValue::Array(items) => {
            if items.is_empty() {
                match property_name {
                    Some(pn) => {
                        let _ = writeln!(sb, "{indent}{pn}: []");
                    }
                    None => {
                        let _ = writeln!(sb, "{indent}[]");
                    }
                }
                return;
            }

            if let Some(field_names) = uniform_object_fields(items) {
                let header = field_names.join(",");
                let pfx = property_name.unwrap_or("");
                let _ = writeln!(sb, "{indent}{pfx}[{header}]:");
                let row_indent = " ".repeat(indent_level + 2);
                for row in items {
                    let values: Vec<String> = field_names
                        .iter()
                        .map(|f| {
                            row.get(f)
                                .map(format_toon_scalar)
                                .unwrap_or_default()
                        })
                        .collect();
                    let _ = writeln!(sb, "{row_indent}{}", values.join(","));
                }
                return;
            }

            if let Some(pn) = property_name {
                let _ = writeln!(sb, "{indent}{pn}:");
            }
            let next_indent = if property_name.is_some() {
                indent_level + 2
            } else {
                indent_level
            };
            let item_indent = " ".repeat(next_indent);
            for item in items {
                if matches!(item, OrderedValue::Object(_)) {
                    write_toon_element(sb, item, next_indent, None);
                } else {
                    let _ = writeln!(sb, "{item_indent}- {}", format_toon_scalar(item));
                }
            }
        }
        OrderedValue::Object(props) => {
            let mut cur_indent = indent;
            let mut cur_level = indent_level;
            if let Some(pn) = property_name {
                let _ = writeln!(sb, "{cur_indent}{pn}:");
                cur_level += 2;
                cur_indent = " ".repeat(cur_level);
            }
            for (k, v) in props {
                if matches!(v, OrderedValue::Object(_) | OrderedValue::Array(_)) {
                    write_toon_element(sb, v, cur_level, Some(k));
                } else {
                    let _ = writeln!(sb, "{cur_indent}{k}: {}", format_toon_scalar(v));
                }
            }
        }
        _ => {
            let scalar = format_toon_scalar(element);
            match property_name {
                Some(pn) => {
                    let _ = writeln!(sb, "{indent}{pn}: {scalar}");
                }
                None => {
                    let _ = writeln!(sb, "{indent}{scalar}");
                }
            }
        }
    }
}

fn uniform_object_fields(items: &[OrderedValue]) -> Option<Vec<String>> {
    let mut fields = Vec::new();
    for (idx, item) in items.iter().enumerate() {
        let obj = item.as_object()?;
        if idx == 0 {
            for (k, v) in obj {
                if matches!(v, OrderedValue::Object(_) | OrderedValue::Array(_)) {
                    return None;
                }
                fields.push(k.clone());
            }
            if fields.is_empty() {
                return None;
            }
        } else {
            if obj.len() != fields.len() {
                return None;
            }
            for (k, v) in obj {
                if matches!(v, OrderedValue::Object(_) | OrderedValue::Array(_)) {
                    return None;
                }
                if !fields.iter().any(|f| f == k) {
                    return None;
                }
            }
        }
    }
    if fields.is_empty() {
        None
    } else {
        Some(fields)
    }
}

fn format_toon_scalar(elem: &OrderedValue) -> String {
    match elem {
        OrderedValue::Null => "-".to_owned(),
        OrderedValue::Bool(b) => {
            if *b {
                "true".to_owned()
            } else {
                "false".to_owned()
            }
        }
        OrderedValue::Int(i) => i.to_string(),
        OrderedValue::Float(f) => format!("{f}"),
        OrderedValue::String(s) => escape_toon_csv_value(s),
        OrderedValue::Array(_) | OrderedValue::Object(_) => "-".to_owned(),
    }
}

fn escape_toon_csv_value(value: &str) -> String {
    if value.is_empty() {
        return "-".to_owned();
    }
    if value.contains(',')
        || value.contains('"')
        || value.contains('\n')
        || value.contains('\r')
        || value.starts_with(' ')
        || value.ends_with(' ')
    {
        format!(
            "\"{}\"",
            value
                .replace('"', "\"\"")
                .replace("\r\n", " ")
                .replace('\n', " ")
        )
    } else {
        value.to_owned()
    }
}
