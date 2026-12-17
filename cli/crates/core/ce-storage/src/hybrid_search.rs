//! Hybrid trigram + subtoken (camelCase / snake_case / fuzzy 3-gram) identifier search
//! mirroring C# `IdentifierSearchEngine.cs` + `IdentifierVectorEncoder.cs`.

use ce_ontology::{NodeKind, RelationshipKind, expand_concrete_node_kinds};
use rustc_hash::FxHashSet;

use crate::error::{Result, StorageError};
use crate::store::{
    DEFAULT_SYMBOL_SEARCH_KINDS, infer_project_from_path, load_project_prefixes,
    normalize_symbol_path,
};
use crate::types::SymbolMatch;
use crate::GraphStore;

const MIN_HYBRID_SCORE: f32 = 0.35;

impl GraphStore {
    /// Hybrid identifier search combining FTS5 trigram union across subtokens, SQL `LIKE`
    /// subtoken recall, camelCase / snake_case token overlap, and character 3-gram similarity.
    pub fn find_symbols_hybrid(
        &self,
        query: &str,
        kind_filter: Option<&str>,
        project_filter: Option<&str>,
        limit: usize,
    ) -> Result<Vec<SymbolMatch>> {
        let query_trim = query.trim();
        if query_trim.is_empty() || limit == 0 {
            return Ok(Vec::new());
        }

        let kind_ids: Vec<i32> =
            if let Some(kf) = kind_filter.map(str::trim).filter(|s| !s.is_empty()) {
                match NodeKind::from_label(kf) {
                    Some(k) if k != NodeKind::Unspecified => {
                        expand_concrete_node_kinds(k).iter().map(|c| c.id()).collect()
                    }
                    _ => return Ok(Vec::new()),
                }
            } else {
                DEFAULT_SYMBOL_SEARCH_KINDS.iter().map(|k| k.id()).collect()
            };

        let kind_in = join_ints(&kind_ids);
        let proj_kind_ids = [
            NodeKind::Project.id(),
            NodeKind::Service.id(),
            NodeKind::App.id(),
            NodeKind::Worker.id(),
            NodeKind::CliTool.id(),
            NodeKind::Library.id(),
            NodeKind::TestSuite.id(),
        ];
        let proj_in = join_ints(&proj_kind_ids);
        let type_kind_id = NodeKind::Type.id();
        let has_method_id = RelationshipKind::HasMethod.id();
        let has_member_id = RelationshipKind::HasMember.id();
        let contains_id = RelationshipKind::Contains.id();
        let decl_in_id = RelationshipKind::DeclaredIn.id();
        let file_kind_id = NodeKind::File.id();
        let test_kind_id = NodeKind::Test.id();
        let test_suite_kind_id = NodeKind::TestSuite.id();

        let subtokens = split_identifier_subtokens(query_trim);
        let query_trigrams = extract_char_trigrams(&query_trim.to_ascii_lowercase());
        let fetch_limit = (limit.saturating_mul(16)).clamp(120, 1200) as i64;

        let conn = self.conn.lock().map_err(|_| StorageError::LockPoisoned)?;

        // 1. Collect candidate `nid`s from FTS5 trigram union over >=3-char subtokens (plus full query).
        let mut candidate_nids: FxHashSet<i64> = FxHashSet::default();
        if self.has_nid_fts {
            let mut fts_terms: Vec<String> = Vec::new();
            if query_trim.chars().count() >= 3 && !query_trim.contains(' ') {
                fts_terms.push(format!("\"{}\"", query_trim.replace('"', "\"\"")));
            }
            for tok in &subtokens {
                if tok.chars().count() >= 3 {
                    let q = format!("\"{}\"", tok.replace('"', "\"\""));
                    if !fts_terms.contains(&q) {
                        fts_terms.push(q);
                    }
                }
            }
            if !fts_terms.is_empty() {
                let fts_expr = fts_terms.join(" OR ");
                if let Ok(mut stmt) = conn.prepare_cached(
                    "SELECT rowid FROM identifier_fts WHERE identifier_fts MATCH ?1 ORDER BY rank LIMIT ?2",
                ) && let Ok(mut rows) = stmt.query(rusqlite::params![fts_expr, fetch_limit])
                {
                    while let Ok(Some(r)) = rows.next() {
                        if let Ok(nid) = r.get::<_, i64>(0) {
                            candidate_nids.insert(nid);
                        }
                    }
                }
            }
        }

        let sym_path_sql = ce_ontology::node_file_path_sql("n");
        let select_cols = format!(
            "SELECT n.id, n.kind, \
                    COALESCE(NULLIF(n.name, ''), json_extract(n.properties, '$.route_template'), json_extract(n.properties, '$.symbol'), n.id) AS sym_name, \
                    COALESCE(NULLIF({sym_path_sql}, ''), NULLIF(n.path, '')) AS sym_path, \
                    CAST(json_extract(n.properties, '$.start_line') AS INTEGER) AS start_line, \
                    (SELECT o.name FROM edges e JOIN nodes o ON o.nid = e.from_id \
                     WHERE e.to_id = n.nid AND e.kind IN ({has_method_id}, {has_member_id}) \
                       AND o.kind = {type_kind_id} LIMIT 1) AS owner_name, \
                    (SELECT p.name FROM edges ep JOIN nodes p ON p.nid = ep.from_id \
                     WHERE ep.to_id = n.nid AND ep.kind = {contains_id} \
                       AND p.kind IN ({proj_in}) LIMIT 1) AS direct_proj, \
                    (CASE WHEN n.kind IN ({test_kind_id}, {test_suite_kind_id}) \
                            OR COALESCE(CAST(json_extract(n.properties, '$.is_test') AS INTEGER), 0) != 0 \
                            OR EXISTS (SELECT 1 FROM edges ed JOIN nodes f ON f.nid = ed.to_id \
                                       WHERE ed.from_id = n.nid AND ed.kind = {decl_in_id} AND f.kind = {file_kind_id} \
                                         AND COALESCE(CAST(json_extract(f.properties, '$.is_test') AS INTEGER), 0) != 0) \
                          THEN 1 ELSE 0 END) AS is_test, \
                    COALESCE(CAST(json_extract(n.properties, '$.is_external') AS INTEGER), 0) AS is_external \
             FROM nodes n "
        );

        let sql = if !candidate_nids.is_empty() {
            let mut nids_vec: Vec<i64> = candidate_nids.into_iter().collect();
            nids_vec.sort_unstable();
            let nid_in = join_i64s(&nids_vec);
            format!(
                "{select_cols} WHERE n.kind IN ({kind_in}) AND n.nid IN ({nid_in}) LIMIT {fetch_limit};"
            )
        } else {
            // Subtoken LIKE union + fallback candidate scan for typo/fuzzy queries
            let mut clauses = Vec::new();
            for tok in subtokens.iter().take(6) {
                if tok.len() >= 2 {
                    let esc = tok.replace('\'', "''").replace(['%', '_'], "");
                    clauses.push(format!("lower(n.name) LIKE '%{esc}%'"));
                }
            }
            let where_extra = if clauses.is_empty() {
                "n.name IS NOT NULL".to_owned()
            } else {
                format!("({})", clauses.join(" OR "))
            };
            format!(
                "{select_cols} WHERE n.kind IN ({kind_in}) AND {where_extra} LIMIT {fetch_limit};"
            )
        };

        let mut stmt = conn.prepare(&sql)?;
        let mut rows = stmt.query([])?;

        let proj_filter_lower = project_filter
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|s| s.to_ascii_lowercase());
        let project_prefixes = load_project_prefixes(&conn, &proj_in)?;
        let query_lower = query_trim.to_ascii_lowercase();

        let mut matches = Vec::new();
        while let Some(row) = rows.next()? {
            let node_id: String = row.get(0)?;
            let kind_id: i32 = row.get(1)?;
            let name: String = row.get(2)?;
            let raw_path: Option<String> = row.get(3)?;
            let start_line: Option<i64> = row.get(4)?;
            let owner_name: Option<String> = row.get(5)?;
            let direct_proj: Option<String> = row.get(6)?;
            let is_test = row.get::<_, i64>(7).unwrap_or(0) != 0;
            let is_external = row.get::<_, i64>(8).unwrap_or(0) != 0;

            let file_path = raw_path.as_deref().map(normalize_symbol_path);
            let full_name = match owner_name.as_deref() {
                Some(owner) if !owner.is_empty() && !name.contains('.') => {
                    format!("{owner}.{name}")
                }
                _ => name.clone(),
            };
            let project = direct_proj.or_else(|| {
                file_path
                    .as_deref()
                    .and_then(|fp| infer_project_from_path(fp, &project_prefixes))
            });

            if let Some(ref pf) = proj_filter_lower {
                let proj_ok = project
                    .as_deref()
                    .is_some_and(|p| p.to_ascii_lowercase().contains(pf.as_str()));
                let path_ok = file_path
                    .as_deref()
                    .is_some_and(|fp| fp.to_ascii_lowercase().contains(pf.as_str()));
                if !proj_ok && !path_ok {
                    continue;
                }
            }

            let mut score = compute_hybrid_score(
                query_trim,
                &query_lower,
                &subtokens,
                &query_trigrams,
                &name,
                &full_name,
                file_path.as_deref().unwrap_or(""),
            );
            if is_external {
                score *= 0.60;
            }
            if score < MIN_HYBRID_SCORE {
                continue;
            }

            let kind = NodeKind::from_id(kind_id)
                .map(|k| k.label().to_string())
                .unwrap_or_else(|| kind_id.to_string());

            matches.push(SymbolMatch {
                node_id,
                name,
                full_name,
                kind,
                file_path,
                start_line: start_line.filter(|&l| l > 0),
                project,
                is_test,
                score,
            });
        }

        matches.sort_by(|a, b| {
            b.score
                .total_cmp(&a.score)
                .then_with(|| a.name.len().cmp(&b.name.len()))
                .then_with(|| a.full_name.cmp(&b.full_name))
        });
        matches.truncate(limit);
        Ok(matches)
    }
}

fn split_identifier_subtokens(raw: &str) -> Vec<String> {
    let chars: Vec<char> = raw.chars().collect();
    let mut out: Vec<String> = Vec::new();
    let mut start: Option<usize> = None;

    for i in 0..chars.len() {
        let ch = chars[i];
        if !ch.is_ascii_alphanumeric() {
            if let Some(s) = start.take() {
                let tok: String = chars[s..i].iter().map(char::to_ascii_lowercase).collect();
                if !tok.is_empty() {
                    out.push(tok);
                }
            }
            continue;
        }
        match start {
            None => start = Some(i),
            Some(s) => {
                let prev = chars[i - 1];
                let next_lower = chars.get(i + 1).is_some_and(|c| c.is_ascii_lowercase());
                if ch.is_ascii_uppercase()
                    && (prev.is_ascii_lowercase() || (prev.is_ascii_uppercase() && next_lower))
                {
                    let tok: String = chars[s..i].iter().map(char::to_ascii_lowercase).collect();
                    if !tok.is_empty() {
                        out.push(tok);
                    }
                    start = Some(i);
                }
            }
        }
    }
    if let Some(s) = start {
        let tok: String = chars[s..].iter().map(char::to_ascii_lowercase).collect();
        if !tok.is_empty() {
            out.push(tok);
        }
    }
    out
}

fn extract_char_trigrams(lower: &str) -> FxHashSet<[u8; 3]> {
    let clean: Vec<u8> = lower
        .bytes()
        .filter(|b| b.is_ascii_alphanumeric())
        .collect();
    let mut set = FxHashSet::default();
    if clean.len() >= 3 {
        for win in clean.windows(3) {
            set.insert([win[0], win[1], win[2]]);
        }
    }
    set
}

fn compute_hybrid_score(
    query: &str,
    query_lower: &str,
    query_tokens: &[String],
    query_trigrams: &FxHashSet<[u8; 3]>,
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
    let name_lower = name.to_ascii_lowercase();
    let full_lower = full_name.to_ascii_lowercase();
    if name_lower.starts_with(query_lower) {
        return 0.90;
    }
    if name_lower.contains(query_lower) || full_lower.contains(query_lower) {
        return 0.85;
    }

    let cand_tokens = split_identifier_subtokens(full_name);
    let token_recall = if query_tokens.is_empty() {
        0.0
    } else {
        let hits = query_tokens
            .iter()
            .filter(|qt| {
                cand_tokens
                    .iter()
                    .any(|ct| ct == *qt || ct.starts_with(qt.as_str()) || qt.starts_with(ct.as_str()))
                    || file_path.to_ascii_lowercase().contains(qt.as_str())
            })
            .count();
        hits as f32 / query_tokens.len() as f32
    };

    let trigram_cosine = if query_trigrams.is_empty() {
        0.0
    } else {
        let cand_trigrams = extract_char_trigrams(&full_lower);
        if cand_trigrams.is_empty() {
            0.0
        } else {
            let inter = query_trigrams.intersection(&cand_trigrams).count() as f32;
            let denom = ((query_trigrams.len() * cand_trigrams.len()) as f32).sqrt();
            if denom > 0.0 { inter / denom } else { 0.0 }
        }
    };

    let combined = 0.60 * token_recall + 0.40 * trigram_cosine;
    (combined * 1000.0).round() / 1000.0
}

fn join_ints(ids: &[i32]) -> String {
    use std::fmt::Write as _;
    let mut s = String::with_capacity(ids.len() * 4);
    for (idx, id) in ids.iter().enumerate() {
        if idx > 0 {
            s.push_str(", ");
        }
        let _ = write!(s, "{id}");
    }
    s
}

fn join_i64s(ids: &[i64]) -> String {
    use std::fmt::Write as _;
    let mut s = String::with_capacity(ids.len() * 8);
    for (idx, id) in ids.iter().enumerate() {
        if idx > 0 {
            s.push(',');
        }
        let _ = write!(s, "{id}");
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::schema::{META_FTS_MODE_CONTENTLESS_NID, META_FTS_MODE_KEY, create_compact_fts};

    #[test]
    fn fts5_hybrid_orders_by_rank_above_rowid_noise() {
        let mut store = GraphStore::open_in_memory().expect("open_in_memory");
        let type_kind = NodeKind::Type.id();
        {
            let conn = store.conn.lock().expect("lock");
            create_compact_fts(&conn).expect("create fts");
            conn.execute(
                "INSERT OR REPLACE INTO metadata (key, value) VALUES (?1, ?2)",
                rusqlite::params![META_FTS_MODE_KEY, META_FTS_MODE_CONTENTLESS_NID],
            )
            .expect("meta");

            // Insert 200 noisy rows matching single subtokens (`Create*` / `*Handler`) at low rowids
            // so an unranked `LIMIT 120` query would truncate before reaching the exact target.
            for i in 1..=200i64 {
                let name = if i % 2 == 0 {
                    format!("CreateNoiseItem{i}")
                } else {
                    format!("UnrelatedEventHandler{i}")
                };
                conn.execute(
                    "INSERT INTO nodes (nid, id, kind, name, file_path, properties) VALUES (?1, ?2, ?3, ?4, 'src/noise.cs', '{}')",
                    rusqlite::params![i, format!("sym:noise:{i}"), type_kind, name],
                )
                .expect("insert noise");
                conn.execute(
                    "INSERT INTO identifier_fts (rowid, full_name) VALUES (?1, ?2)",
                    rusqlite::params![i, name],
                )
                .expect("insert fts noise");
            }

            let target_nid = 201i64;
            conn.execute(
                "INSERT INTO nodes (nid, id, kind, name, file_path, properties) VALUES (?1, 'sym:target', ?2, 'CreateOrderCommandHandler', 'src/Orders.cs', '{}')",
                rusqlite::params![target_nid, type_kind],
            )
            .expect("insert target");
            conn.execute(
                "INSERT INTO identifier_fts (rowid, full_name) VALUES (?1, 'CreateOrderCommandHandler')",
                rusqlite::params![target_nid],
            )
            .expect("insert fts target");
        }
        store.has_nid_fts = true;

        let hits = store
            .find_symbols_hybrid("CreateOrderCommandHandler", None, None, 5)
            .expect("hybrid search");
        assert!(
            !hits.is_empty(),
            "expected CreateOrderCommandHandler despite >120 lower-rowid noisy FTS matches"
        );
        assert_eq!(hits[0].name, "CreateOrderCommandHandler");
        assert!((hits[0].score - 1.0).abs() < 1e-4);
    }
}
