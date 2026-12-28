//! Core `AnalysisService<'a>` wrapper over `&'a GraphStore` and shared value helpers.

use std::collections::BTreeMap;

use ce_ontology::NodeKind;
use ce_storage::{GraphStore, SymbolMatch};
use rustc_hash::FxHashMap;
use serde_json::Value;

use crate::error::{AnalysisError, Result};
use crate::helpers::normalize_slashes;
use crate::models::{FindSymbolReport, SymbolResult};

const VECTOR_DIM: usize = 128;
const HYBRID_MIN_SCORE: f32 = 0.35;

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
            self.search_symbols_hybrid_enhanced(
                trimmed,
                mapped_kind,
                project_filter,
                effective_limit,
            )?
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

    /// Returns up to `limit` closest symbol names from the hybrid/trigram index for an unresolved
    /// `callers` or `impact` target (handling `Project::Type.Method`, `Type.Method`, and plain names).
    pub(crate) fn suggest_similar_symbols(
        &self,
        raw_target: &str,
        project: Option<&str>,
        limit: usize,
    ) -> Vec<String> {
        if limit == 0 {
            return Vec::new();
        }
        // Strip optional `Project::` scope qualifier if present.
        let (eff_project, clean_target) = match raw_target.trim().split_once("::") {
            Some((proj, rest)) if !proj.trim().is_empty() && !rest.trim().is_empty() => {
                (project.or(Some(proj.trim())), rest.trim())
            }
            _ => (project, raw_target.trim()),
        };
        if clean_target.is_empty() {
            return Vec::new();
        }

        let mut ranked: Vec<(bool, f32, String)> = Vec::new();
        let mut seen: rustc_hash::FxHashSet<String> = rustc_hash::FxHashSet::default();

        let qualified_owner = clean_target.rsplit_once('.').map(|(lhs, _)| lhs.to_ascii_lowercase());
        let mut queries: Vec<&str> = vec![clean_target];
        if let Some((lhs, rhs)) = clean_target.rsplit_once('.') {
            if !rhs.is_empty() {
                queries.push(rhs);
            }
            if !lhs.is_empty() {
                queries.push(lhs);
            }
        }

        let fetch_limit = (limit * 3).clamp(8, 25);
        for q in queries {
            if let Ok(hits) = self.search_symbols_hybrid_enhanced(q, None, eff_project, fetch_limit) {
                for m in hits {
                    let label = if !m.full_name.is_empty() {
                        m.full_name
                    } else {
                        m.name
                    };
                    if label.is_empty() || !seen.insert(label.clone()) {
                        continue;
                    }
                    let matches_owner = qualified_owner.as_ref().is_some_and(|owner| {
                        let low = label.to_ascii_lowercase();
                        low.starts_with(owner) && low.as_bytes().get(owner.len()) == Some(&b'.')
                    });
                    ranked.push((matches_owner, m.score, label));
                }
            }
        }

        ranked.sort_by(|a, b| {
            b.0.cmp(&a.0)
                .then_with(|| b.1.total_cmp(&a.1))
                .then_with(|| a.2.len().cmp(&b.2.len()))
                .then_with(|| a.2.cmp(&b.2))
        });
        ranked.into_iter().take(limit).map(|(_, _, s)| s).collect()
    }

    /// Hybrid identifier search combining exact/substring recall, storage FTS5 trigram
    /// recall, subtoken union recall, and 128-dim FNV-1a feature-hashing cosine scoring
    /// (matching C# `IdentifierVectorEncoder.cs`).
    fn search_symbols_hybrid_enhanced(
        &self,
        query: &str,
        kind_filter: Option<&str>,
        project_filter: Option<&str>,
        limit: usize,
    ) -> Result<Vec<SymbolMatch>> {
        let mut by_key: FxHashMap<(String, String, String, i64), SymbolMatch> = FxHashMap::default();
        let query_vec = encode_identifier_vector(query);
        let query_tokens = tokenize_identifier(query);

        // 1. Always merge exact & substring hits first so exact identifiers are never lost to FTS truncation.
        let exact_hits = self
            .store
            .find_symbols(query, kind_filter, project_filter, limit)?;
        for m in exact_hits {
            merge_symbol_match(&mut by_key, m);
        }

        // 2. Merge storage hybrid FTS5 / trigram hits for typo tolerance.
        let fts_hits = self
            .store
            .find_symbols_hybrid(query, kind_filter, project_filter, limit)?;
        for m in fts_hits {
            merge_symbol_match(&mut by_key, m);
        }

        // 3. Subtoken recall + 128-dim vector re-ranking for multi-word queries (`OrderCommand`, `create_order_handler`).
        if by_key.len() < limit && query_tokens.len() >= 2 {
            self.collect_subtoken_vector_candidates(
                query,
                &query_vec,
                &query_tokens,
                kind_filter,
                project_filter,
                limit,
                &mut by_key,
            )?;
        }

        // 4. Acronym recall (`coch` -> `CreateOrderCommandHandler`) via 128-dim vector scoring.
        if by_key.len() < limit && is_acronym_candidate(query) {
            self.collect_acronym_vector_candidates(
                query,
                &query_vec,
                kind_filter,
                project_filter,
                &mut by_key,
            );
        }

        let mut merged: Vec<SymbolMatch> = by_key.into_values().collect();
        merged.sort_by(|a, b| {
            b.score
                .total_cmp(&a.score)
                .then_with(|| a.name.len().cmp(&b.name.len()))
                .then_with(|| a.full_name.cmp(&b.full_name))
        });
        merged.truncate(limit);
        Ok(merged)
    }

    #[allow(clippy::too_many_arguments)]
    fn collect_subtoken_vector_candidates(
        &self,
        query: &str,
        query_vec: &[f32; VECTOR_DIM],
        tokens: &[String],
        kind_filter: Option<&str>,
        project_filter: Option<&str>,
        limit: usize,
        by_key: &mut FxHashMap<(String, String, String, i64), SymbolMatch>,
    ) -> Result<()> {
        let per_tok_limit = (limit * 6).clamp(30, 120);
        let mut ranked_tokens: Vec<&String> = tokens.iter().filter(|t| t.len() >= 3).collect();
        ranked_tokens.sort_by_key(|a| std::cmp::Reverse(a.len()));
        for tok in ranked_tokens.into_iter().take(4) {
            let hits = self
                .store
                .find_symbols(tok, kind_filter, project_filter, per_tok_limit)?;
            for mut m in hits {
                let score = score_identifier_candidate(query, query_vec, &m.name, &m.full_name, m.file_path.as_deref().unwrap_or(""));
                if score >= HYBRID_MIN_SCORE {
                    m.score = score;
                    merge_symbol_match(by_key, m);
                }
            }
        }
        Ok(())
    }

    fn collect_acronym_vector_candidates(
        &self,
        query: &str,
        query_vec: &[f32; VECTOR_DIM],
        kind_filter: Option<&str>,
        project_filter: Option<&str>,
        by_key: &mut FxHashMap<(String, String, String, i64), SymbolMatch>,
    ) {
        let first_char = match query.chars().next() {
            Some(c) => c.to_ascii_uppercase(),
            None => return,
        };
        let cypher = format!(
            "MATCH (n) WHERE (n:Type OR n:Function) AND n.name STARTS WITH '{first_char}' \
             RETURN n.id, labels(n), n.name, coalesce(n.file_path, ''), \
                    coalesce(n.start_line, 0), coalesce(n.project_name, ''), \
                    coalesce(n.is_test, false) LIMIT 500"
        );
        let Ok(res) = self.store.execute_cypher(&cypher, &BTreeMap::new()) else {
            return;
        };
        let query_lower = query.to_ascii_lowercase();
        let proj_lower = project_filter
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_ascii_lowercase);
        for row in &res.rows {
            let name = val_str(&row[2]);
            if name.is_empty() {
                continue;
            }
            let kind = first_row_label(row.get(1));
            if let Some(kf) = kind_filter
                && !kind.eq_ignore_ascii_case(kf)
            {
                continue;
            }
            let file_path = val_str(&row[3]);
            let project = val_str(&row[5]);
            if let Some(ref pf) = proj_lower
                && !project.to_ascii_lowercase().contains(pf.as_str())
                && !file_path.to_ascii_lowercase().contains(pf.as_str())
            {
                continue;
            }
            let acronym = identifier_acronym(name);
            let mut score = score_identifier_candidate(query, query_vec, name, name, file_path);
            if acronym == query_lower {
                score = score.max(0.82);
            } else if acronym.starts_with(&query_lower) {
                score = score.max(0.65);
            }
            if score >= HYBRID_MIN_SCORE {
                let start_line = val_i64(&row[4]);
                merge_symbol_match(
                    by_key,
                    SymbolMatch {
                        node_id: val_str(&row[0]).to_owned(),
                        name: name.to_owned(),
                        full_name: name.to_owned(),
                        kind: kind.to_owned(),
                        file_path: if file_path.is_empty() {
                            None
                        } else {
                            Some(file_path.to_owned())
                        },
                        start_line: (start_line > 0).then_some(start_line),
                        project: if project.is_empty() {
                            None
                        } else {
                            Some(project.to_owned())
                        },
                        is_test: val_bool(&row[6]),
                        score,
                    },
                );
            }
        }
    }
}

/// Encodes a code identifier or search query into a 128-dimensional L2-normalized
/// signed FNV-1a feature vector (parity with C# `IdentifierVectorEncoder.Encode`).
pub fn encode_identifier_vector(text: &str) -> [f32; VECTOR_DIM] {
    let mut vec = [0.0f32; VECTOR_DIM];
    let words = tokenize_identifier(text);
    if words.is_empty() {
        return vec;
    }

    let full_norm: String = words.iter().map(String::as_str).collect();
    hash_feature(&mut vec, &full_norm, 3.5);

    if words.len() > 1 {
        let acronym: String = words
            .iter()
            .filter_map(|w| w.chars().next())
            .collect();
        hash_feature(&mut vec, &acronym, 2.5);
    }

    for word in &words {
        hash_feature(&mut vec, word, 2.0);
        let bytes = word.as_bytes();
        if bytes.len() >= 3 {
            for win in bytes.windows(3) {
                if let Ok(s) = std::str::from_utf8(win) {
                    hash_feature(&mut vec, s, 1.0);
                }
            }
        }
        if bytes.len() >= 4 {
            for win in bytes.windows(4) {
                if let Ok(s) = std::str::from_utf8(win) {
                    hash_feature(&mut vec, s, 1.2);
                }
            }
        }
    }

    l2_normalize(&mut vec);
    vec
}

/// Computes clamped `[0.0, 1.0]` cosine similarity between two 128-dim L2-normalized vectors.
#[inline]
pub fn vector_cosine_similarity(a: &[f32; VECTOR_DIM], b: &[f32; VECTOR_DIM]) -> f32 {
    let mut dot = 0.0f32;
    for i in 0..VECTOR_DIM {
        dot += a[i] * b[i];
    }
    dot.clamp(0.0, 1.0)
}

/// Splits camelCase, PascalCase, snake_case, kebab-case, and path delimiters into lowercase tokens.
pub fn tokenize_identifier(raw: &str) -> Vec<String> {
    let chars: Vec<char> = raw.trim().chars().collect();
    let mut out = Vec::new();
    let mut start: Option<usize> = None;

    for i in 0..chars.len() {
        let ch = chars[i];
        if !ch.is_ascii_alphanumeric() {
            if let Some(s) = start.take() {
                push_lower_token(&chars[s..i], &mut out);
            }
            continue;
        }
        match start {
            None => start = Some(i),
            Some(s) => {
                let prev = chars[i - 1];
                let next_lower = chars.get(i + 1).is_some_and(|c| c.is_ascii_lowercase());
                if ch.is_ascii_uppercase()
                    && (prev.is_ascii_lowercase()
                        || prev.is_ascii_digit()
                        || (prev.is_ascii_uppercase() && next_lower))
                {
                    push_lower_token(&chars[s..i], &mut out);
                    start = Some(i);
                }
            }
        }
    }
    if let Some(s) = start {
        push_lower_token(&chars[s..], &mut out);
    }
    out
}

fn push_lower_token(slice: &[char], out: &mut Vec<String>) {
    let tok: String = slice.iter().map(char::to_ascii_lowercase).collect();
    if !tok.is_empty() {
        out.push(tok);
    }
}

fn hash_feature(vec: &mut [f32; VECTOR_DIM], feature: &str, weight: f32) {
    let mut hash: u32 = 2_166_136_261;
    for b in feature.bytes() {
        hash ^= u32::from(b);
        hash = hash.wrapping_mul(16_777_619);
    }
    let dim = (hash as usize) % VECTOR_DIM;
    let sign = if (hash & 0x8000_0000) == 0 { 1.0 } else { -1.0 };
    vec[dim] += sign * weight;
}

fn l2_normalize(vec: &mut [f32; VECTOR_DIM]) {
    let sum_sq: f64 = vec.iter().map(|&v| f64::from(v) * f64::from(v)).sum();
    if sum_sq > 0.0 {
        let inv = (1.0 / sum_sq.sqrt()) as f32;
        for v in vec.iter_mut() {
            *v *= inv;
        }
    }
}

fn score_identifier_candidate(
    query: &str,
    query_vec: &[f32; VECTOR_DIM],
    name: &str,
    full_name: &str,
    file_path: &str,
) -> f32 {
    if name == query || full_name == query {
        return 1.0;
    }
    if name.eq_ignore_ascii_case(query) || full_name.eq_ignore_ascii_case(query) {
        return 0.96;
    }
    let q_low = query.to_ascii_lowercase();
    let cand_text = format!("{full_name} {name} {file_path}");
    let cand_vec = encode_identifier_vector(&cand_text);
    let mut score = vector_cosine_similarity(query_vec, &cand_vec);
    if name.to_ascii_lowercase().contains(&q_low) || full_name.to_ascii_lowercase().contains(&q_low)
    {
        score = score.max(0.85);
    }
    (score * 1000.0).round() / 1000.0
}

fn identifier_acronym(name: &str) -> String {
    tokenize_identifier(name)
        .into_iter()
        .filter_map(|w| w.chars().next())
        .collect()
}

fn is_acronym_candidate(query: &str) -> bool {
    let len = query.len();
    (2..=8).contains(&len) && query.bytes().all(|b| b.is_ascii_alphabetic())
}

fn merge_symbol_match(
    by_key: &mut FxHashMap<(String, String, String, i64), SymbolMatch>,
    m: SymbolMatch,
) {
    let key = (
        m.kind.clone(),
        m.full_name.clone(),
        m.file_path.clone().unwrap_or_default(),
        m.start_line.unwrap_or(0),
    );
    match by_key.get_mut(&key) {
        Some(existing) => {
            if m.score > existing.score {
                existing.score = m.score;
            }
        }
        None => {
            by_key.insert(key, m);
        }
    }
}

fn first_row_label(val: Option<&Value>) -> &str {
    match val {
        Some(Value::Array(arr)) => arr.first().and_then(Value::as_str).unwrap_or(""),
        Some(Value::String(s)) => s.as_str(),
        _ => "",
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
