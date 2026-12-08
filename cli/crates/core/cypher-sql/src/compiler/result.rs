use std::collections::BTreeMap;

use serde_json::Value;

/// Contains the generated SQL statement and associated parameters.
#[derive(Debug, Clone, PartialEq)]
pub struct CompiledQuery {
    /// The generated SQL query.
    pub sql: String,

    /// Named parameters defined in the query or passed by the caller.
    pub params: BTreeMap<String, Value>,

    /// Parameter names in positional order (`$1`, `$2`, ...) for dialects like PostgreSQL.
    pub param_order: Vec<String>,
}

impl CompiledQuery {
    /// Returns named `(name, &Value)` pairs (stripping any leading `@`) for SQLite named binding.
    pub fn named_args(&self) -> Vec<(String, &Value)> {
        self.params
            .iter()
            .map(|(k, v)| (k.strip_prefix('@').unwrap_or(k).to_string(), v))
            .collect()
    }

    /// Returns parameter values in `$1..$N` order for PostgreSQL.
    pub fn positional_args(&self) -> Vec<Value> {
        self.param_order
            .iter()
            .map(|name| {
                self.params
                    .get(name)
                    .or_else(|| self.params.get(&format!("@{}", name)))
                    .cloned()
                    .unwrap_or(Value::Null)
            })
            .collect()
    }
}
