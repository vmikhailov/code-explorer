//! Typed graph query helpers on [`GraphStore`] encapsulating SQLite table, column,
//! and JSONB layout so higher-layer crates (`ce-analysis`, `ce-intent`) never issue
//! raw SQLite SQL directly (`SIG-P-B-002` / `SIG-S-B-001`).

use std::collections::BTreeMap;
use std::fmt::Write as _;

use ce_ontology::{NodeKind, RelationshipKind};
use rustc_hash::FxHashSet;

use crate::error::Result;
use crate::store::GraphStore;
use crate::types::QueryResult;
use serde_json::Value;

fn join_i32_ids(ids: impl Iterator<Item = i32>) -> String {
    let mut s = String::with_capacity(32);
    for (idx, id) in ids.enumerate() {
        if idx > 0 {
            s.push(',');
        }
        let _ = write!(s, "{id}");
    }
    s
}

impl GraphStore {
    /// Searches the `intents` table for rows matching any of `keywords` (case-insensitive)
    /// and optional `project_filter` substring on `file_path`. Returns empty if `intents`
    /// is absent or empty.
    pub fn query_intents_by_keywords(
        &self,
        keywords: &[String],
        project_filter: Option<&str>,
        limit: usize,
    ) -> Result<QueryResult> {
        if keywords.is_empty() {
            return Ok(QueryResult::default());
        }

        let mut sql = String::from(
            "SELECT file_path, domain, layer, intent_summary, capability_tag \
             FROM intents WHERE (",
        );
        let mut params = BTreeMap::new();
        for (idx, kw) in keywords.iter().enumerate() {
            if idx > 0 {
                sql.push_str(" OR ");
            }
            let pname = format!("kw{idx}");
            let _ = write!(
                sql,
                "lower(file_path) LIKE @{pname} OR lower(COALESCE(intent_summary,'')) LIKE @{pname} \
                 OR lower(COALESCE(domain,'')) LIKE @{pname} OR lower(COALESCE(capability_tag,'')) LIKE @{pname}"
            );
            params.insert(pname, Value::String(format!("%{}%", kw.to_ascii_lowercase())));
        }
        sql.push(')');

        if let Some(pf) = project_filter {
            sql.push_str(" AND lower(file_path) LIKE @pf");
            params.insert(
                "pf".to_string(),
                Value::String(format!("%{}%", pf.to_ascii_lowercase())),
            );
        }

        let _ = write!(sql, " LIMIT {limit};");

        match self.execute_sql(&sql, &params) {
            Ok(r) => Ok(r),
            Err(_) => Ok(QueryResult::default()),
        }
    }

    /// Loads cluster/project/workload nodes of the given `kinds` with their path and `$.domain`.
    pub fn query_cluster_nodes(&self, kinds: &[NodeKind], limit: usize) -> Result<QueryResult> {
        if kinds.is_empty() {
            return Ok(QueryResult::default());
        }
        let kind_in = join_i32_ids(kinds.iter().map(|k| k.id()));
        let sql = format!(
            "SELECT name, kind, COALESCE(NULLIF(path, ''), NULLIF(file_path, '')) AS p, \
                    json_extract(properties, '$.domain') AS domain \
             FROM nodes \
             WHERE kind IN ({kind_in}) AND name IS NOT NULL AND name != '' \
             LIMIT {limit};"
        );
        self.execute_sql(&sql, &BTreeMap::new())
    }

    /// Loads 1-hop architectural neighborhood edges touching any node in `seed_ids`
    /// restricted to `rel_kinds`.
    pub fn query_neighborhood_edges(
        &self,
        seed_ids: &[&str],
        rel_kinds: &[RelationshipKind],
        limit: usize,
    ) -> Result<QueryResult> {
        if seed_ids.is_empty() || rel_kinds.is_empty() {
            return Ok(QueryResult::default());
        }
        let rel_in = join_i32_ids(rel_kinds.iter().map(|k| k.id()));
        let mut params = BTreeMap::new();
        let mut id_placeholders = String::new();
        for (idx, id) in seed_ids.iter().enumerate() {
            if idx > 0 {
                id_placeholders.push_str(", ");
            }
            let pname = format!("s{idx}");
            let _ = write!(id_placeholders, "@{pname}");
            params.insert(pname, Value::String((*id).to_string()));
        }
        let fp1 = ce_ontology::node_file_path_sql("n1");
        let fp2 = ce_ontology::node_file_path_sql("n2");
        let sql = format!(
            "SELECT n1.id, COALESCE(NULLIF(n1.name, ''), n1.id), n1.kind, \
                    e.kind, \
                    n2.id, COALESCE(NULLIF(n2.name, ''), n2.id), n2.kind, \
                    COALESCE(NULLIF({fp1}, ''), NULLIF({fp2}, '')) \
             FROM edges e \
             JOIN nodes n1 ON n1.nid = e.from_id \
             JOIN nodes n2 ON n2.nid = e.to_id \
             WHERE e.kind IN ({rel_in}) \
               AND (n1.id IN ({id_placeholders}) OR n2.id IN ({id_placeholders})) \
             LIMIT {limit};"
        );
        self.execute_sql(&sql, &params)
    }

    /// Returns sorted, case-insensitively deduplicated names of neighbors connected to nodes
    /// matching `(source_kinds, source_name)` via `rel_kinds` and `target_kinds`.
    /// When `outgoing` is `true`, traverses `source -> target`; otherwise `target -> source`.
    pub fn query_neighbor_names(
        &self,
        source_kinds: &[NodeKind],
        source_name: &str,
        rel_kinds: &[RelationshipKind],
        target_kinds: &[NodeKind],
        outgoing: bool,
    ) -> Result<Vec<String>> {
        if source_kinds.is_empty() || rel_kinds.is_empty() || target_kinds.is_empty() {
            return Ok(Vec::new());
        }
        let src_in = join_i32_ids(source_kinds.iter().map(|k| k.id()));
        let rel_in = join_i32_ids(rel_kinds.iter().map(|k| k.id()));
        let tgt_in = join_i32_ids(target_kinds.iter().map(|k| k.id()));
        let sql = if outgoing {
            format!(
                "SELECT DISTINCT t.name \
                 FROM nodes s \
                 JOIN edges e ON e.from_id = s.nid AND e.kind IN ({rel_in}) \
                 JOIN nodes t ON t.nid = e.to_id AND t.kind IN ({tgt_in}) \
                 WHERE s.kind IN ({src_in}) AND s.name = @name AND t.name IS NOT NULL;"
            )
        } else {
            format!(
                "SELECT DISTINCT t.name \
                 FROM nodes s \
                 JOIN edges e ON e.to_id = s.nid AND e.kind IN ({rel_in}) \
                 JOIN nodes t ON t.nid = e.from_id AND t.kind IN ({tgt_in}) \
                 WHERE s.kind IN ({src_in}) AND s.name = @name AND t.name IS NOT NULL;"
            )
        };
        let mut params = BTreeMap::new();
        params.insert("name".to_string(), Value::String(source_name.to_string()));
        let res = self.execute_sql(&sql, &params)?;
        let mut seen: FxHashSet<String> = FxHashSet::default();
        let mut out = Vec::new();
        for row in res.rows {
            if let Some(Value::String(s)) = row.first() {
                let t = s.trim();
                if !t.is_empty() && seen.insert(t.to_ascii_lowercase()) {
                    out.push(t.to_string());
                }
            }
        }
        out.sort();
        Ok(out)
    }

    /// Returns sorted, case-insensitively deduplicated names of `target_kind` nodes whose `path`
    /// starts with the `path` of a `(source_kinds, source_name)` node.
    pub fn query_descendant_names_by_path(
        &self,
        source_kinds: &[NodeKind],
        source_name: &str,
        target_kind: NodeKind,
    ) -> Result<Vec<String>> {
        if source_kinds.is_empty() {
            return Ok(Vec::new());
        }
        let src_in = join_i32_ids(source_kinds.iter().map(|k| k.id()));
        let tgt_id = target_kind.id();
        let sql = format!(
            "SELECT DISTINCT ep.name \
             FROM nodes s \
             JOIN nodes ep ON ep.kind = {tgt_id} \
             WHERE s.kind IN ({src_in}) AND s.name = @name \
               AND s.path IS NOT NULL AND ep.path IS NOT NULL \
               AND ep.path LIKE s.path || '%' \
               AND ep.name IS NOT NULL;"
        );
        let mut params = BTreeMap::new();
        params.insert("name".to_string(), Value::String(source_name.to_string()));
        let res = self.execute_sql(&sql, &params)?;
        let mut seen: FxHashSet<String> = FxHashSet::default();
        let mut out = Vec::new();
        for row in res.rows {
            if let Some(Value::String(s)) = row.first() {
                let t = s.trim();
                if !t.is_empty() && seen.insert(t.to_ascii_lowercase()) {
                    out.push(t.to_string());
                }
            }
        }
        out.sort();
        Ok(out)
    }
}
