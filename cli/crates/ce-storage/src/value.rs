use rusqlite::types::{Value as SqlValue, ValueRef};
use serde_json::{Number, Value};

/// Converts a `serde_json::Value` into a `rusqlite::types::Value` for parameter binding.
pub fn json_to_sql_value(val: &Value) -> SqlValue {
    match val {
        Value::Null => SqlValue::Null,
        Value::Bool(b) => SqlValue::Integer(if *b { 1 } else { 0 }),
        Value::Number(n) => {
            if let Some(i) = n.as_i64() {
                SqlValue::Integer(i)
            } else if let Some(u) = n.as_u64() {
                if u <= i64::MAX as u64 {
                    SqlValue::Integer(u as i64)
                } else {
                    SqlValue::Real(u as f64)
                }
            } else if let Some(f) = n.as_f64() {
                SqlValue::Real(f)
            } else {
                SqlValue::Null
            }
        }
        Value::String(s) => SqlValue::Text(s.clone()),
        Value::Array(_) | Value::Object(_) => SqlValue::Text(val.to_string()),
    }
}

/// Converts a SQLite `ValueRef` from a result row into a `serde_json::Value`.
///
/// If a text cell looks like a JSON array (`[...]`) or JSON object (`{...}`)
/// (e.g., from `json_group_array`, `json_object`, or `properties`), it is parsed
/// into structured JSON; otherwise it is returned as a `Value::String`.
pub fn sql_ref_to_json(val: ValueRef<'_>) -> Value {
    match val {
        ValueRef::Null => Value::Null,
        ValueRef::Integer(i) => Value::Number(Number::from(i)),
        ValueRef::Real(f) => Number::from_f64(f)
            .map(Value::Number)
            .unwrap_or(Value::Null),
        ValueRef::Text(bytes) => {
            let s = String::from_utf8_lossy(bytes);
            let trimmed = s.trim();
            if ((trimmed.starts_with('[') && trimmed.ends_with(']'))
                || (trimmed.starts_with('{') && trimmed.ends_with('}')))
                && let Ok(parsed) = serde_json::from_str::<Value>(trimmed) {
                    return parsed;
                }
            Value::String(s.into_owned())
        }
        ValueRef::Blob(bytes) => {
            // Blobs are rarely returned in Cypher queries; expose UTF-8 if valid, else byte array.
            match std::str::from_utf8(bytes) {
                Ok(s) => Value::String(s.to_string()),
                Err(_) => Value::Array(bytes.iter().map(|&b| Value::from(b)).collect()),
            }
        }
    }
}
