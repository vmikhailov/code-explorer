//! Core `AnalysisService<'a>` wrapper over `&'a GraphStore` and shared value helpers.

use ce_ontology::NodeKind;
use ce_storage::GraphStore;
use serde_json::Value;

use crate::error::{AnalysisError, Result};
use crate::helpers::normalize_slashes;
use crate::models::{FindSymbolReport, SymbolResult};

/// Read-only graph intelligence service wrapping a borrowed `GraphStore`.
pub struct AnalysisService<'a> {
    pub(crate) store: &'a GraphStore,
}

impl<'a> AnalysisService<'a> {
    /// Create a new `AnalysisService` backed by `store`.
    #[inline]
    pub fn new(store: &'a GraphStore) -> Self {
        Self { store }
    }

    /// Borrow the underlying `GraphStore`.
    #[inline]
    pub fn store(&self) -> &'a GraphStore {
        self.store
    }

    /// 3. `find_symbol`: delegate to `ce-storage` with alias normalization, ranking, and formatting.
    pub fn find_symbol(
        &self,
        query: &str,
        kind_filter: Option<&str>,
        project_filter: Option<&str>,
        limit: usize,
    ) -> Result<FindSymbolReport> {
        self.find_symbol_with_mode(query, kind_filter, project_filter, None, limit)
    }

    /// `find_symbol` with explicit search mode (`"substring"` vs `"hybrid"`).
    pub fn find_symbol_with_mode(
        &self,
        query: &str,
        kind_filter: Option<&str>,
        project_filter: Option<&str>,
        mode: Option<&str>,
        limit: usize,
    ) -> Result<FindSymbolReport> {
        let trimmed = query.trim();
        if trimmed.is_empty() {
            return Err(AnalysisError::InvalidArgument(
                "query must not be empty".to_string(),
            ));
        }

        let effective_limit = limit.clamp(1, 500);
        let mapped_kind = kind_filter.and_then(|k| {
            let kt = k.trim();
            if kt.is_empty() {
                None
            } else if kt.eq_ignore_ascii_case("Class") || kt.eq_ignore_ascii_case("Interface") {
                Some(NodeKind::Type.label())
            } else if kt.eq_ignore_ascii_case("Variable") {
                Some(NodeKind::Member.label())
            } else {
                Some(kt)
            }
        });

        let use_hybrid = mode.is_some_and(|m| m.trim().eq_ignore_ascii_case("hybrid"));
        let raw_matches = if use_hybrid {
            self.store
                .find_symbols_hybrid(trimmed, mapped_kind, project_filter, effective_limit)?
        } else {
            self.store
                .find_symbols(trimmed, mapped_kind, project_filter, effective_limit)?
        };

        let mut matches: Vec<SymbolResult> = raw_matches
            .into_iter()
            .map(|m| SymbolResult {
                kind: m.kind,
                name: m.name,
                full_name: m.full_name,
                file_path: m
                    .file_path
                    .map(|p| normalize_slashes(&p).into_owned())
                    .unwrap_or_default(),
                start_line: m.start_line.unwrap_or(0),
                end_line: 0,
                project: m.project.unwrap_or_default(),
                score: m.score,
            })
            .collect();

        // Deterministic tie-breaking: score DESC, name ASC, file_path ASC, start_line ASC
        matches.sort_by(|a, b| {
            b.score
                .total_cmp(&a.score)
                .then_with(|| a.name.cmp(&b.name))
                .then_with(|| a.file_path.cmp(&b.file_path))
                .then_with(|| a.start_line.cmp(&b.start_line))
        });

        Ok(FindSymbolReport {
            query: trimmed.to_string(),
            total_matches: matches.len(),
            matches,
        })
    }
}

/// Extract a string from a `serde_json::Value`, returning `""` for null/missing.
#[inline]
pub(crate) fn val_str(v: &Value) -> &str {
    v.as_str().unwrap_or("")
}

/// Extract an `i64` from a `serde_json::Value`, defaulting to `0`.
#[inline]
pub(crate) fn val_i64(v: &Value) -> i64 {
    match v {
        Value::Number(n) => n.as_i64().or_else(|| n.as_f64().map(|f| f as i64)).unwrap_or(0),
        Value::String(s) => s.parse::<i64>().unwrap_or(0),
        _ => 0,
    }
}

/// Extract a `bool` from a `serde_json::Value` (handles JSON booleans, 0/1 ints, `"true"` strings).
#[inline]
pub(crate) fn val_bool(v: &Value) -> bool {
    match v {
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_i64().unwrap_or(0) != 0,
        Value::String(s) => s.eq_ignore_ascii_case("true") || s == "1",
        _ => false,
    }
}
