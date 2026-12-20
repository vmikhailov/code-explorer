use std::cell::RefCell;

use ce_ontology::{
    decode_node_kind_prop, decode_ontology_enum, edge_kind_enum_props, encode_ontology_enum,
    node_kind_enum_props, NodeKind, RelationshipKind,
};
use regex::Regex;
use rusqlite::functions::FunctionFlags;
use rusqlite::types::ValueRef;
use rusqlite::Connection;
use rustc_hash::FxHashMap;
use serde_json::Value;

use crate::error::Result;

const MAX_REGEX_CACHE_ENTRIES: usize = 64;

thread_local! {
    static REGEX_CACHE: RefCell<FxHashMap<String, Option<Regex>>> = RefCell::new(FxHashMap::default());
}

/// Registers all CodeExplorer Cypher scalar functions on a SQLite connection.
///
/// Mirrors `SqliteCypherFunctions.cs`:
/// - Kind codec: `ce_node_kind`, `ce_node_kind_id`, `ce_rel_kind`, `ce_rel_kind_id`
/// - Math: `power`, `sqrt`
/// - Regex: `regexp` (linear-time Rust `regex` with thread-local cache)
/// - String: `reverse`, `split`
/// - Object: `properties`, `keys`
/// - List: `head`, `last`, `tail`, `range`
pub fn register_cypher_functions(conn: &Connection) -> Result<()> {
    let det = FunctionFlags::SQLITE_UTF8 | FunctionFlags::SQLITE_DETERMINISTIC;

    // --- Kind codec functions ---
    conn.create_scalar_function("ce_node_kind", 1, det, |ctx| {
        let out: Option<String> = match ctx.get_raw(0) {
            ValueRef::Null => None,
            ValueRef::Integer(i) => Some(decode_node_kind_i64(i)),
            ValueRef::Real(f) => Some(decode_node_kind_i64(f as i64)),
            ValueRef::Text(bytes) => {
                let s = String::from_utf8_lossy(bytes);
                if let Ok(parsed) = s.parse::<i64>() {
                    Some(decode_node_kind_i64(parsed))
                } else {
                    Some(s.into_owned())
                }
            }
            ValueRef::Blob(_) => None,
        };
        Ok(out)
    })?;

    conn.create_scalar_function("ce_node_kind_id", 1, det, |ctx| {
        let out: Option<i64> = match ctx.get_raw(0) {
            ValueRef::Null => None,
            ValueRef::Integer(i) => Some(i),
            ValueRef::Real(f) => Some(f as i64),
            ValueRef::Text(bytes) => {
                let s = std::str::from_utf8(bytes).unwrap_or("");
                let id = NodeKind::from_label(s)
                    .map(|k| k.id() as i64)
                    .unwrap_or(0);
                Some(id)
            }
            ValueRef::Blob(_) => None,
        };
        Ok(out)
    })?;

    conn.create_scalar_function("ce_rel_kind", 1, det, |ctx| {
        let out: Option<String> = match ctx.get_raw(0) {
            ValueRef::Null => None,
            ValueRef::Integer(i) => Some(decode_rel_kind_i64(i)),
            ValueRef::Real(f) => Some(decode_rel_kind_i64(f as i64)),
            ValueRef::Text(bytes) => {
                let s = String::from_utf8_lossy(bytes);
                if let Ok(parsed) = s.parse::<i64>() {
                    Some(decode_rel_kind_i64(parsed))
                } else {
                    Some(s.into_owned())
                }
            }
            ValueRef::Blob(_) => None,
        };
        Ok(out)
    })?;

    conn.create_scalar_function("ce_rel_kind_id", 1, det, |ctx| {
        let out: Option<i64> = match ctx.get_raw(0) {
            ValueRef::Null => None,
            ValueRef::Integer(i) => Some(i),
            ValueRef::Real(f) => Some(f as i64),
            ValueRef::Text(bytes) => {
                let s = std::str::from_utf8(bytes).unwrap_or("");
                let id = RelationshipKind::from_label(s)
                    .map(|k| k.id() as i64)
                    .unwrap_or(0);
                Some(id)
            }
            ValueRef::Blob(_) => None,
        };
        Ok(out)
    })?;

    // --- v8 numeric enum property encode/decode functions ---
    conn.create_scalar_function("ce_enum_encode", 2, det, |ctx| {
        let enum_name: Option<String> = ctx.get(0)?;
        let Some(enum_name) = enum_name else {
            return Ok(None::<i64>);
        };
        let out: Option<i64> = match ctx.get_raw(1) {
            ValueRef::Null => None,
            ValueRef::Integer(i) => Some(i),
            ValueRef::Real(f) => Some(f as i64),
            ValueRef::Text(bytes) => {
                let s = std::str::from_utf8(bytes).unwrap_or("");
                encode_ontology_enum(&enum_name, s).map(i64::from)
            }
            ValueRef::Blob(_) => None,
        };
        Ok(out)
    })?;

    conn.create_scalar_function("ce_enum_decode", 2, det, |ctx| {
        let enum_name: Option<String> = ctx.get(0)?;
        let Some(enum_name) = enum_name else {
            return Ok(None::<String>);
        };
        let out: Option<String> = match ctx.get_raw(1) {
            ValueRef::Null => None,
            ValueRef::Integer(i) => decode_ontology_enum(&enum_name, i)
                .map(str::to_owned)
                .or_else(|| Some(i.to_string())),
            ValueRef::Real(f) => decode_ontology_enum(&enum_name, f as i64)
                .map(str::to_owned)
                .or_else(|| Some((f as i64).to_string())),
            ValueRef::Text(bytes) => Some(String::from_utf8_lossy(bytes).into_owned()),
            ValueRef::Blob(_) => None,
        };
        Ok(out)
    })?;

    conn.create_scalar_function("ce_node_prop_decode", 3, det, |ctx| {
        let kind_id: i32 = match ctx.get_raw(0) {
            ValueRef::Integer(i) => i as i32,
            ValueRef::Real(f) => f as i32,
            _ => 0,
        };
        let prop_name: Option<String> = ctx.get(1)?;
        let Some(prop_name) = prop_name else {
            return Ok(None::<String>);
        };
        let out: Option<String> = match ctx.get_raw(2) {
            ValueRef::Null => None,
            ValueRef::Integer(i) => decode_node_kind_prop(kind_id, &prop_name, i)
                .map(str::to_owned)
                .or_else(|| Some(i.to_string())),
            ValueRef::Real(f) => decode_node_kind_prop(kind_id, &prop_name, f as i64)
                .map(str::to_owned)
                .or_else(|| Some((f as i64).to_string())),
            ValueRef::Text(bytes) => Some(String::from_utf8_lossy(bytes).into_owned()),
            ValueRef::Blob(_) => None,
        };
        Ok(out)
    })?;

    conn.create_scalar_function("ce_decode_node_props", 2, det, |ctx| {
        let kind_id: i32 = match ctx.get_raw(0) {
            ValueRef::Integer(i) => i as i32,
            ValueRef::Real(f) => f as i32,
            _ => 0,
        };
        let raw: Option<String> = ctx.get(1)?;
        let Some(raw) = raw else {
            return Ok(Some("{}".to_owned()));
        };
        let enum_props = node_kind_enum_props(kind_id);
        if enum_props.is_empty() {
            return Ok(Some(raw));
        }
        Ok(Some(decode_json_enum_fields(&raw, enum_props)))
    })?;

    conn.create_scalar_function("ce_decode_edge_props", 2, det, |ctx| {
        let kind_id: i32 = match ctx.get_raw(0) {
            ValueRef::Integer(i) => i as i32,
            ValueRef::Real(f) => f as i32,
            _ => 0,
        };
        let raw: Option<String> = ctx.get(1)?;
        let Some(raw) = raw else {
            return Ok(Some("{}".to_owned()));
        };
        let enum_props = edge_kind_enum_props(kind_id);
        if enum_props.is_empty() {
            return Ok(Some(raw));
        }
        Ok(Some(decode_json_enum_fields(&raw, enum_props)))
    })?;

    // --- Math functions ---
    conn.create_scalar_function("power", 2, det, |ctx| {
        let x: f64 = ctx.get(0)?;
        let y: f64 = ctx.get(1)?;
        Ok(x.powf(y))
    })?;

    conn.create_scalar_function("sqrt", 1, det, |ctx| {
        let x: f64 = ctx.get(0)?;
        Ok(x.sqrt())
    })?;

    // --- Regex function (linear-time, cached) ---
    conn.create_scalar_function("regexp", 2, det, |ctx| {
        let pattern: Option<String> = ctx.get(0)?;
        let input: Option<String> = ctx.get(1)?;
        let (Some(pattern), Some(input)) = (pattern, input) else {
            return Ok(0i64);
        };
        if pattern.is_empty() || input.is_empty() {
            return Ok(0i64);
        }
        let matched = REGEX_CACHE.with(|cache| {
            let mut map = cache.borrow_mut();
            if let Some(entry) = map.get(&pattern) {
                return entry.as_ref().is_some_and(|re| re.is_match(&input));
            }
            if map.len() >= MAX_REGEX_CACHE_ENTRIES {
                map.clear();
            }
            let compiled = Regex::new(&pattern).ok();
            let hit = compiled.as_ref().is_some_and(|re| re.is_match(&input));
            map.insert(pattern, compiled);
            hit
        });
        Ok(if matched { 1i64 } else { 0i64 })
    })?;

    // --- String functions ---
    conn.create_scalar_function("reverse", 1, det, |ctx| {
        let s: Option<String> = ctx.get(0)?;
        Ok(s.map(|text| text.chars().rev().collect::<String>()))
    })?;

    conn.create_scalar_function("split", 2, det, |ctx| {
        let s: Option<String> = ctx.get(0)?;
        let delim: Option<String> = ctx.get(1)?;
        let Some(s) = s else {
            return Ok("[]".to_string());
        };
        let d = delim.as_deref().unwrap_or(",");
        let parts: Vec<&str> = s.split(d).collect();
        Ok(serde_json::to_string(&parts).unwrap_or_else(|_| "[]".to_string()))
    })?;

    // --- Object functions ---
    conn.create_scalar_function("properties", 1, det, |ctx| {
        let props: Option<String> = ctx.get(0)?;
        Ok(props.unwrap_or_else(|| "{}".to_string()))
    })?;

    conn.create_scalar_function("keys", 1, det, |ctx| {
        let props: Option<String> = ctx.get(0)?;
        let Some(props) = props else {
            return Ok("[]".to_string());
        };
        if let Ok(Value::Object(map)) = serde_json::from_str::<Value>(&props) {
            let keys: Vec<&str> = map.keys().map(String::as_str).collect();
            return Ok(serde_json::to_string(&keys).unwrap_or_else(|_| "[]".to_string()));
        }
        Ok("[]".to_string())
    })?;

    // --- List functions ---
    conn.create_scalar_function("head", 1, det, |ctx| {
        let json_list: Option<String> = ctx.get(0)?;
        Ok(safe_list_element(json_list.as_deref(), false))
    })?;

    conn.create_scalar_function("last", 1, det, |ctx| {
        let json_list: Option<String> = ctx.get(0)?;
        Ok(safe_list_element(json_list.as_deref(), true))
    })?;

    conn.create_scalar_function("tail", 1, det, |ctx| {
        let json_list: Option<String> = ctx.get(0)?;
        Ok(safe_list_tail(json_list.as_deref()))
    })?;

    conn.create_scalar_function("range", 3, det, |ctx| {
        let start: i64 = ctx.get(0)?;
        let end: i64 = ctx.get(1)?;
        let step: i64 = ctx.get(2)?;
        Ok(generate_range_json(start, end, step))
    })?;

    Ok(())
}

#[inline]
fn decode_node_kind_i64(id: i64) -> String {
    i32::try_from(id)
        .ok()
        .and_then(NodeKind::from_id)
        .map(|k| k.label().to_string())
        .unwrap_or_else(|| id.to_string())
}

#[inline]
fn decode_rel_kind_i64(id: i64) -> String {
    i32::try_from(id)
        .ok()
        .and_then(RelationshipKind::from_id)
        .map(|k| k.label().to_string())
        .unwrap_or_else(|| id.to_string())
}

fn safe_list_element(json_list: Option<&str>, is_last: bool) -> Option<String> {
    let text = json_list?;
    if text.is_empty() {
        return None;
    }
    let Value::Array(items) = serde_json::from_str::<Value>(text).ok()? else {
        return None;
    };
    let item = if is_last {
        items.last()?
    } else {
        items.first()?
    };
    match item {
        Value::Null => None,
        Value::String(s) => Some(s.clone()),
        other => Some(other.to_string()),
    }
}

fn safe_list_tail(json_list: Option<&str>) -> String {
    let Some(text) = json_list else {
        return "[]".to_string();
    };
    if let Ok(Value::Array(items)) = serde_json::from_str::<Value>(text) {
        if items.len() <= 1 {
            return "[]".to_string();
        }
        return serde_json::to_string(&items[1..]).unwrap_or_else(|_| "[]".to_string());
    }
    "[]".to_string()
}

fn generate_range_json(start: i64, end: i64, step: i64) -> String {
    let step = if step == 0 { 1 } else { step };
    let mut list = Vec::new();
    let mut cur = start;
    if step > 0 {
        while cur <= end && list.len() < 10_000 {
            list.push(cur);
            match cur.checked_add(step) {
                Some(next) => cur = next,
                None => break,
            }
        }
    } else {
        while cur >= end && list.len() < 10_000 {
            list.push(cur);
            match cur.checked_add(step) {
                Some(next) => cur = next,
                None => break,
            }
        }
    }
    serde_json::to_string(&list).unwrap_or_else(|_| "[]".to_string())
}

fn decode_json_enum_fields(raw_json: &str, enum_props: &[(&str, &str)]) -> String {
    let Ok(mut val) = serde_json::from_str::<Value>(raw_json) else {
        return raw_json.to_owned();
    };
    let Some(map) = val.as_object_mut() else {
        return raw_json.to_owned();
    };
    let mut changed = false;
    for &(prop_key, enum_name) in enum_props {
        if let Some(entry) = map.get_mut(prop_key)
            && let Some(code) = entry.as_i64()
            && let Some(decoded) = decode_ontology_enum(enum_name, code)
        {
            *entry = Value::String(decoded.to_owned());
            changed = true;
        }
    }
    if changed {
        serde_json::to_string(&val).unwrap_or_else(|_| raw_json.to_owned())
    } else {
        raw_json.to_owned()
    }
}
