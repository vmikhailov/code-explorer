use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Structured result of executing a Cypher or SQL query against `GraphStore`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct QueryResult {
    pub columns: Vec<String>,
    pub rows: Vec<Vec<Value>>,
}

impl QueryResult {
    /// Number of returned rows.
    #[inline]
    pub fn len(&self) -> usize {
        self.rows.len()
    }

    /// Returns `true` if no rows were returned.
    #[inline]
    pub fn is_empty(&self) -> bool {
        self.rows.is_empty()
    }

    /// Finds the zero-based index of a column by case-insensitive name.
    pub fn column_index(&self, name: &str) -> Option<usize> {
        self.columns
            .iter()
            .position(|c| c.eq_ignore_ascii_case(name))
    }

    /// Converts rows into deterministic `column -> value` maps (useful for JSON/YAML output).
    pub fn to_maps(&self) -> Vec<BTreeMap<String, Value>> {
        self.rows
            .iter()
            .map(|row| {
                let mut map = BTreeMap::new();
                for (col, val) in self.columns.iter().zip(row.iter()) {
                    map.insert(col.clone(), val.clone());
                }
                map
            })
            .collect()
    }
}

/// Graph taxonomy summary returned by `GraphStore::get_taxonomy`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Taxonomy {
    pub total_nodes: u64,
    pub total_edges: u64,
    pub node_kinds: Vec<NodeKindStats>,
    pub relationship_kinds: Vec<RelationshipKindStats>,
    pub triples: Vec<TaxonomyTriple>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub relationship_properties: Vec<String>,
}

/// Per-node-kind count and sample property keys.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NodeKindStats {
    pub kind: String,
    pub kind_id: i32,
    pub count: u64,
    pub sample_properties: Vec<String>,
}

/// Per-relationship-kind count.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RelationshipKindStats {
    pub kind: String,
    pub kind_id: i32,
    pub count: u64,
}

/// Observed `(from_kind, relationship, to_kind)` edge pattern with count.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TaxonomyTriple {
    pub from_kind: String,
    pub relationship: String,
    pub to_kind: String,
    pub count: u64,
}

/// Ranked symbol/identifier lookup hit returned by `GraphStore::find_symbols`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SymbolMatch {
    pub node_id: String,
    pub name: String,
    pub full_name: String,
    pub kind: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub file_path: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub start_line: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub project: Option<String>,
    #[serde(default)]
    pub is_test: bool,
    pub score: f32,
}
