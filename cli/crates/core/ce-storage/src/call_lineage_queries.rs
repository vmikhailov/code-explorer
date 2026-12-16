//! Typed graph query helpers on [`GraphStore`] for data lineage and call-graph traversal
//! (`ce-analysis`), encapsulating all SQLite schema & `json_extract` access inside `ce-storage`.

use std::collections::BTreeMap;
use std::fmt::Write as _;

use ce_ontology::{NodeKind, RelationshipKind};
use serde_json::Value;

use crate::error::Result;
use crate::store::GraphStore;
use crate::types::QueryResult;

/// Metadata for a resolved symbol/resource target candidate used to support `--file`, `--project`,
/// `Project::Symbol`, and ambiguity reporting in `analyze_code_impact` and `get_callers`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TargetCandidate {
    pub nid: i64,
    pub kind_id: i32,
    pub kind: String,
    pub name: String,
    pub project: String,
    pub file_path: String,
    pub line: i64,
}

/// Optional scoping filters applied during target resolution.
#[derive(Debug, Clone, Default)]
pub struct TargetScope<'a> {
    pub file: Option<&'a str>,
    pub project: Option<&'a str>,
}

fn join_i32_csv(ids: impl Iterator<Item = i32>) -> String {
    let mut s = String::with_capacity(32);
    for (idx, id) in ids.enumerate() {
        if idx > 0 {
            s.push(',');
        }
        let _ = write!(s, "{id}");
    }
    s
}

fn join_i64_csv(ids: &[i64]) -> String {
    let mut s = String::with_capacity(ids.len() * 8);
    for (idx, id) in ids.iter().enumerate() {
        if idx > 0 {
            s.push(',');
        }
        let _ = write!(s, "{id}");
    }
    s
}

impl GraphStore {
    /// Resolves matching `Table` `(nid, name)` rows by exact case-insensitive name, or substring/wildcard.
    pub fn query_matching_tables(&self, query: &str, max_tables: usize) -> Result<QueryResult> {
        let table_kind = NodeKind::Table.id();
        if !query.is_empty() && query != "*" {
            let sql_exact = format!(
                "SELECT nid, COALESCE(name, '') FROM nodes \
                 WHERE kind = {table_kind} AND name = @name COLLATE NOCASE LIMIT {max_tables}"
            );
            let res = self.query_with_single_param(&sql_exact, "name", query)?;
            if !res.is_empty() {
                return Ok(res);
            }
        }
        if query.is_empty() || query == "*" {
            let sql_all = format!(
                "SELECT nid, COALESCE(name, '') FROM nodes \
                 WHERE kind = {table_kind} AND name IS NOT NULL AND name != '' \
                 ORDER BY name LIMIT {max_tables}"
            );
            self.execute_sql(&sql_all, &BTreeMap::new())
        } else {
            let pat = format!("%{query}%");
            let sql_sub = format!(
                "SELECT nid, COALESCE(name, '') FROM nodes \
                 WHERE kind = {table_kind} AND name LIKE @pat COLLATE NOCASE \
                 ORDER BY name LIMIT {max_tables}"
            );
            self.query_with_single_param(&sql_sub, "pat", &pat)
        }
    }

    /// Loads `(table_name, entity_name, entity_path)` for both
    /// `(t:Table)-[:IMPLEMENTED_BY]->(e:Type)` and `(e:Type)-[:PERSISTED_IN]->(t:Table)`.
    pub fn query_table_entities(&self, table_nids: &[i64]) -> Result<QueryResult> {
        if table_nids.is_empty() {
            return Ok(QueryResult::default());
        }
        let in_list = join_i64_csv(table_nids);
        let type_id = NodeKind::Type.id();
        let e_fp = ce_ontology::node_file_path_sql("e");
        let sql = format!(
            "SELECT t.name, COALESCE(e.name, ''), COALESCE({e_fp}, e.path, '') \
             FROM edges r \
             JOIN nodes t ON r.from_id = t.nid \
             JOIN nodes e ON r.to_id = e.nid AND e.kind = {type_id} \
             WHERE t.nid IN ({in_list}) AND r.kind = {} \
             UNION \
             SELECT t.name, COALESCE(e.name, ''), COALESCE({e_fp}, e.path, '') \
             FROM edges r \
             JOIN nodes t ON r.to_id = t.nid \
             JOIN nodes e ON r.from_id = e.nid AND e.kind = {type_id} \
             WHERE t.nid IN ({in_list}) AND r.kind = {}",
            RelationshipKind::ImplementedBy.id(),
            RelationshipKind::PersistedIn.id(),
        );
        self.execute_sql(&sql, &BTreeMap::new())
    }

    /// Loads direct `(fn)-[WRITES_TO|READS_FROM]->(t)` rows for `table_nids`.
    pub fn query_table_direct_rw_functions(&self, table_nids: &[i64]) -> Result<QueryResult> {
        if table_nids.is_empty() {
            return Ok(QueryResult::default());
        }
        let in_list = join_i64_csv(table_nids);
        let fn_fp = ce_ontology::node_file_path_sql("fn");
        let decl_in = RelationshipKind::DeclaredIn.id();
        let file_k = NodeKind::File.id();
        let test_k = NodeKind::Test.id();
        let test_suite_k = NodeKind::TestSuite.id();
        let sql = format!(
            "SELECT t.name, r.kind, COALESCE(fn.name, ''), COALESCE(owner.name, ''), \
             COALESCE(json_extract(r.properties, '$.operation'), ''), \
             COALESCE({fn_fp}, fn.path, json_extract(r.properties, '$.file_path'), ''), \
             COALESCE(json_extract(fn.properties, '$.start_line'), json_extract(r.properties, '$.line'), 0), \
             fn.nid, \
             (CASE WHEN fn.kind IN ({test_k}, {test_suite_k}) \
                     OR COALESCE(CAST(json_extract(fn.properties, '$.is_test') AS INTEGER), 0) != 0 \
                     OR EXISTS (SELECT 1 FROM edges ed JOIN nodes f ON f.nid = ed.to_id \
                                WHERE ed.from_id = fn.nid AND ed.kind = {decl_in} AND f.kind = {file_k} \
                                  AND COALESCE(CAST(json_extract(f.properties, '$.is_test') AS INTEGER), 0) != 0) \
                   THEN 1 ELSE 0 END) \
             FROM edges r \
             JOIN nodes t ON r.to_id = t.nid \
             JOIN nodes fn ON r.from_id = fn.nid AND fn.kind = {} \
             LEFT JOIN edges em ON em.to_id = fn.nid AND em.kind = {} \
             LEFT JOIN nodes owner ON em.from_id = owner.nid AND owner.kind = {} \
             WHERE t.nid IN ({in_list}) AND r.kind IN ({}, {})",
            NodeKind::Function.id(),
            RelationshipKind::HasMethod.id(),
            NodeKind::Type.id(),
            RelationshipKind::WritesTo.id(),
            RelationshipKind::ReadsFrom.id(),
        );
        self.execute_sql(&sql, &BTreeMap::new())
    }

    /// Loads legacy `(t)-[ACCESSED_BY|QUERIED_BY]->(fn:Function)` rows for `table_nids`.
    pub fn query_table_legacy_readers(&self, table_nids: &[i64]) -> Result<QueryResult> {
        if table_nids.is_empty() {
            return Ok(QueryResult::default());
        }
        let in_list = join_i64_csv(table_nids);
        let fn_fp = ce_ontology::node_file_path_sql("fn");
        let decl_in = RelationshipKind::DeclaredIn.id();
        let file_k = NodeKind::File.id();
        let test_k = NodeKind::Test.id();
        let test_suite_k = NodeKind::TestSuite.id();
        let sql = format!(
            "SELECT t.name, COALESCE(fn.name, ''), COALESCE(owner.name, ''), \
             COALESCE({fn_fp}, fn.path, ''), \
             COALESCE(json_extract(fn.properties, '$.start_line'), 0), fn.nid, \
             (CASE WHEN fn.kind IN ({test_k}, {test_suite_k}) \
                     OR COALESCE(CAST(json_extract(fn.properties, '$.is_test') AS INTEGER), 0) != 0 \
                     OR EXISTS (SELECT 1 FROM edges ed JOIN nodes f ON f.nid = ed.to_id \
                                WHERE ed.from_id = fn.nid AND ed.kind = {decl_in} AND f.kind = {file_k} \
                                  AND COALESCE(CAST(json_extract(f.properties, '$.is_test') AS INTEGER), 0) != 0) \
                   THEN 1 ELSE 0 END) \
             FROM edges r \
             JOIN nodes t ON r.from_id = t.nid \
             JOIN nodes fn ON r.to_id = fn.nid AND fn.kind = {} \
             LEFT JOIN edges em ON em.to_id = fn.nid AND em.kind = {} \
             LEFT JOIN nodes owner ON em.from_id = owner.nid AND owner.kind = {} \
             WHERE t.nid IN ({in_list}) AND r.kind IN ({}, {})",
            NodeKind::Function.id(),
            RelationshipKind::HasMethod.id(),
            NodeKind::Type.id(),
            RelationshipKind::AccessedBy.id(),
            RelationshipKind::QueriedBy.id(),
        );
        self.execute_sql(&sql, &BTreeMap::new())
    }

    /// Loads `(q:Query)-[WRITES_TO|READS_FROM]->(t)` rows with optional accessing function for `table_nids`.
    pub fn query_table_query_nodes(&self, table_nids: &[i64]) -> Result<QueryResult> {
        if table_nids.is_empty() {
            return Ok(QueryResult::default());
        }
        let in_list = join_i64_csv(table_nids);
        let q_fp = ce_ontology::node_file_path_sql("q");
        let decl_in = RelationshipKind::DeclaredIn.id();
        let file_k = NodeKind::File.id();
        let test_k = NodeKind::Test.id();
        let test_suite_k = NodeKind::TestSuite.id();
        let sql = format!(
            "SELECT t.name, r.kind, COALESCE(q.name, ''), \
             COALESCE(json_extract(q.properties, '$.query_text'), ''), \
             COALESCE(q.path, {q_fp}, json_extract(r.properties, '$.file_path'), ''), \
             COALESCE(json_extract(q.properties, '$.line'), json_extract(q.properties, '$.start_line'), 0), \
             COALESCE(fn.name, ''), COALESCE(owner.name, ''), COALESCE(fn.nid, 0), \
             (CASE WHEN fn.kind IN ({test_k}, {test_suite_k}) \
                     OR COALESCE(CAST(json_extract(fn.properties, '$.is_test') AS INTEGER), 0) != 0 \
                     OR COALESCE(CAST(json_extract(q.properties, '$.is_test') AS INTEGER), 0) != 0 \
                     OR EXISTS (SELECT 1 FROM edges ed JOIN nodes f ON f.nid = ed.to_id \
                                WHERE ed.from_id IN (q.nid, COALESCE(fn.nid, -1)) AND ed.kind = {decl_in} AND f.kind = {file_k} \
                                  AND COALESCE(CAST(json_extract(f.properties, '$.is_test') AS INTEGER), 0) != 0) \
                   THEN 1 ELSE 0 END) \
             FROM edges r \
             JOIN nodes t ON r.to_id = t.nid \
             JOIN nodes q ON r.from_id = q.nid AND q.kind = {} \
             LEFT JOIN edges qa ON qa.from_id = q.nid AND qa.kind = {} \
             LEFT JOIN nodes fn ON qa.to_id = fn.nid AND fn.kind = {} \
             LEFT JOIN edges em ON em.to_id = fn.nid AND em.kind = {} \
             LEFT JOIN nodes owner ON em.from_id = owner.nid AND owner.kind = {} \
             WHERE t.nid IN ({in_list}) AND r.kind IN ({}, {})",
            NodeKind::Query.id(),
            RelationshipKind::AccessedBy.id(),
            NodeKind::Function.id(),
            RelationshipKind::HasMethod.id(),
            NodeKind::Type.id(),
            RelationshipKind::WritesTo.id(),
            RelationshipKind::ReadsFrom.id(),
        );
        self.execute_sql(&sql, &BTreeMap::new())
    }

    /// Loads 1-hop upstream callers of accessor functions in `fn_nids`.
    pub fn query_upstream_function_callers(&self, fn_nids: &[i64], limit: usize) -> Result<QueryResult> {
        if fn_nids.is_empty() {
            return Ok(QueryResult::default());
        }
        let fn_in = join_i64_csv(fn_nids);
        let c_fp = ce_ontology::node_file_path_sql("c");
        let decl_in = RelationshipKind::DeclaredIn.id();
        let file_k = NodeKind::File.id();
        let test_k = NodeKind::Test.id();
        let test_suite_k = NodeKind::TestSuite.id();
        let sql = format!(
            "SELECT ec.to_id, COALESCE(c.name, ''), COALESCE(owner.name, ''), \
             COALESCE({c_fp}, c.path, ''), \
             COALESCE(json_extract(c.properties, '$.start_line'), 0), \
             (CASE WHEN c.kind IN ({test_k}, {test_suite_k}) \
                     OR COALESCE(CAST(json_extract(c.properties, '$.is_test') AS INTEGER), 0) != 0 \
                     OR EXISTS (SELECT 1 FROM edges ed JOIN nodes f ON f.nid = ed.to_id \
                                WHERE ed.from_id = c.nid AND ed.kind = {decl_in} AND f.kind = {file_k} \
                                  AND COALESCE(CAST(json_extract(f.properties, '$.is_test') AS INTEGER), 0) != 0) \
                   THEN 1 ELSE 0 END) \
             FROM edges ec \
             JOIN nodes c ON ec.from_id = c.nid AND c.kind = {} \
             LEFT JOIN edges em ON em.to_id = c.nid AND em.kind = {} \
             LEFT JOIN nodes owner ON em.from_id = owner.nid AND owner.kind = {} \
             WHERE ec.to_id IN ({fn_in}) AND ec.kind = {} LIMIT {limit}",
            NodeKind::Function.id(),
            RelationshipKind::HasMethod.id(),
            NodeKind::Type.id(),
            RelationshipKind::Calls.id(),
        );
        self.execute_sql(&sql, &BTreeMap::new())
    }

    /// Loads foreign-key `REFERENCES` between tables (`outgoing = true`: `t -> parent`, `false`: `child -> t`).
    pub fn query_table_foreign_keys(&self, table_nids: &[i64], outgoing: bool) -> Result<QueryResult> {
        if table_nids.is_empty() {
            return Ok(QueryResult::default());
        }
        let in_list = join_i64_csv(table_nids);
        let table_kind = NodeKind::Table.id();
        let ref_rel = RelationshipKind::References.id();
        let sql = if outgoing {
            format!(
                "SELECT t.name, COALESCE(p.name, '') FROM edges r \
                 JOIN nodes t ON r.from_id = t.nid \
                 JOIN nodes p ON r.to_id = p.nid AND p.kind = {table_kind} \
                 WHERE t.nid IN ({in_list}) AND r.kind = {ref_rel}"
            )
        } else {
            format!(
                "SELECT t.name, COALESCE(ch.name, '') FROM edges r \
                 JOIN nodes t ON r.to_id = t.nid \
                 JOIN nodes ch ON r.from_id = ch.nid AND ch.kind = {table_kind} \
                 WHERE t.nid IN ({in_list}) AND r.kind = {ref_rel}"
            )
        };
        self.execute_sql(&sql, &BTreeMap::new())
    }

    /// Loads outgoing function-to-function call edges `(from_id, to_id)` for BFS call-chain search.
    pub fn query_function_call_edges(
        &self,
        from_nids: &[i64],
        call_rels: &[RelationshipKind],
    ) -> Result<QueryResult> {
        if from_nids.is_empty() || call_rels.is_empty() {
            return Ok(QueryResult::default());
        }
        let in_list = join_i64_csv(from_nids);
        let rel_sql = join_i32_csv(call_rels.iter().map(|k| k.id()));
        let sql = format!(
            "SELECT e.from_id, e.to_id FROM edges e \
             JOIN nodes t ON e.to_id = t.nid \
             WHERE e.from_id IN ({in_list}) AND e.kind IN ({rel_sql}) AND t.kind = {}",
            NodeKind::Function.id()
        );
        self.execute_sql(&sql, &BTreeMap::new())
    }

    /// Loads direct inbound callers `(caller)-[r]->(target)` for `target_nids`.
    pub fn query_direct_callers(
        &self,
        target_nids: &[i64],
        inbound_rels: &[RelationshipKind],
    ) -> Result<QueryResult> {
        if target_nids.is_empty() || inbound_rels.is_empty() {
            return Ok(QueryResult::default());
        }
        let in_list = join_i64_csv(target_nids);
        let rel_sql = join_i32_csv(inbound_rels.iter().map(|k| k.id()));
        let sql = format!(
            "SELECT COALESCE(t.name, ''), COALESCE(ce_node_kind(t.kind), ''), \
             COALESCE(owner.name, ''), COALESCE(c.name, ''), COALESCE(ce_node_kind(c.kind), ''), \
             COALESCE(ce_rel_kind(e.kind), ''), \
             COALESCE(json_extract(c.properties, '$.project_name'), json_extract(c.properties, '$.project'), ''), \
             COALESCE(c.path, c.file_path, f.path, ''), \
             COALESCE(json_extract(c.properties, '$.start_line'), 0), \
             (CASE WHEN c.kind IN ({}, {}) \
                     OR COALESCE(CAST(json_extract(c.properties, '$.is_test') AS INTEGER), 0) != 0 \
                     OR COALESCE(CAST(json_extract(f.properties, '$.is_test') AS INTEGER), 0) != 0 \
                   THEN 1 ELSE 0 END) \
             FROM edges e \
             JOIN nodes t ON e.to_id = t.nid \
             JOIN nodes c ON e.from_id = c.nid \
             LEFT JOIN edges em ON em.to_id = c.nid AND em.kind = {} \
             LEFT JOIN nodes owner ON em.from_id = owner.nid AND owner.kind = {} \
             LEFT JOIN edges ed ON ed.from_id = c.nid AND ed.kind IN ({}, {}) \
             LEFT JOIN nodes f ON ed.to_id = f.nid AND f.kind = {} \
             WHERE t.nid IN ({in_list}) AND e.kind IN ({rel_sql})",
            NodeKind::Test.id(),
            NodeKind::TestSuite.id(),
            RelationshipKind::HasMethod.id(),
            NodeKind::Type.id(),
            RelationshipKind::DeclaredIn.id(),
            RelationshipKind::DeclaredIn.id(),
            NodeKind::File.id(),
        );
        self.execute_sql(&sql, &BTreeMap::new())
    }

    /// Loads external callers of methods belonging to types in `target_nids` for `get_callers`.
    pub fn query_type_method_callers(&self, target_nids: &[i64]) -> Result<QueryResult> {
        if target_nids.is_empty() {
            return Ok(QueryResult::default());
        }
        let in_list = join_i64_csv(target_nids);
        let has_method = RelationshipKind::HasMethod.id();
        let fn_kind = NodeKind::Function.id();
        let type_kind = NodeKind::Type.id();
        let sql = format!(
            "SELECT COALESCE(t.name, ''), 'Type', \
             COALESCE(owner.name, ''), COALESCE(c.name, ''), 'Function', \
             'CALLS_METHOD', \
             COALESCE(json_extract(c.properties, '$.project_name'), json_extract(c.properties, '$.project'), ''), \
             COALESCE(c.path, c.file_path, f.path, ''), \
             COALESCE(json_extract(c.properties, '$.start_line'), 0), \
             (CASE WHEN c.kind IN ({}, {}) \
                     OR COALESCE(CAST(json_extract(c.properties, '$.is_test') AS INTEGER), 0) != 0 \
                     OR COALESCE(CAST(json_extract(f.properties, '$.is_test') AS INTEGER), 0) != 0 \
                   THEN 1 ELSE 0 END) \
             FROM nodes t \
             JOIN edges em_t ON em_t.from_id = t.nid AND em_t.kind = {has_method} \
             JOIN nodes fn ON em_t.to_id = fn.nid AND fn.kind = {fn_kind} \
             JOIN edges ec ON ec.to_id = fn.nid AND ec.kind = {} \
             JOIN nodes c ON ec.from_id = c.nid AND c.kind = {fn_kind} \
             LEFT JOIN edges em_c ON em_c.to_id = c.nid AND em_c.kind = {has_method} \
             LEFT JOIN nodes owner ON em_c.from_id = owner.nid AND owner.kind = {type_kind} \
             LEFT JOIN edges ed ON ed.from_id = c.nid AND ed.kind IN ({}, {}) \
             LEFT JOIN nodes f ON ed.to_id = f.nid AND f.kind = {} \
             WHERE t.nid IN ({in_list}) AND t.kind = {type_kind} \
             AND NOT EXISTS (SELECT 1 FROM edges self_m WHERE self_m.from_id = t.nid AND self_m.to_id = c.nid AND self_m.kind = {has_method})",
            NodeKind::Test.id(),
            NodeKind::TestSuite.id(),
            RelationshipKind::Calls.id(),
            RelationshipKind::DeclaredIn.id(),
            RelationshipKind::DeclaredIn.id(),
            NodeKind::File.id(),
        );
        self.execute_sql(&sql, &BTreeMap::new())
    }

    /// Loads reverse semantic callers `(target)-[r]->(caller)` for `target_nids`.
    pub fn query_reverse_callers(
        &self,
        target_nids: &[i64],
        reverse_rels: &[RelationshipKind],
    ) -> Result<QueryResult> {
        if target_nids.is_empty() || reverse_rels.is_empty() {
            return Ok(QueryResult::default());
        }
        let in_list = join_i64_csv(target_nids);
        let rel_sql = join_i32_csv(reverse_rels.iter().map(|k| k.id()));
        let sql = format!(
            "SELECT COALESCE(t.name, ''), COALESCE(ce_node_kind(t.kind), ''), \
             COALESCE(owner.name, ''), COALESCE(c.name, ''), COALESCE(ce_node_kind(c.kind), ''), \
             COALESCE(ce_rel_kind(e.kind), ''), \
             COALESCE(json_extract(c.properties, '$.project_name'), json_extract(c.properties, '$.project'), ''), \
             COALESCE(c.path, c.file_path, f.path, ''), \
             COALESCE(json_extract(c.properties, '$.start_line'), 0), \
             (CASE WHEN c.kind IN ({}, {}) \
                     OR COALESCE(CAST(json_extract(c.properties, '$.is_test') AS INTEGER), 0) != 0 \
                     OR COALESCE(CAST(json_extract(f.properties, '$.is_test') AS INTEGER), 0) != 0 \
                   THEN 1 ELSE 0 END) \
             FROM edges e \
             JOIN nodes t ON e.from_id = t.nid \
             JOIN nodes c ON e.to_id = c.nid \
             LEFT JOIN edges em ON em.to_id = c.nid AND em.kind = {} \
             LEFT JOIN nodes owner ON em.from_id = owner.nid AND owner.kind = {} \
             LEFT JOIN edges ed ON ed.from_id = c.nid AND ed.kind IN ({}, {}) \
             LEFT JOIN nodes f ON ed.to_id = f.nid AND f.kind = {} \
             WHERE t.nid IN ({in_list}) AND e.kind IN ({rel_sql})",
            NodeKind::Test.id(),
            NodeKind::TestSuite.id(),
            RelationshipKind::HasMethod.id(),
            NodeKind::Type.id(),
            RelationshipKind::DeclaredIn.id(),
            RelationshipKind::DeclaredIn.id(),
            NodeKind::File.id(),
        );
        self.execute_sql(&sql, &BTreeMap::new())
    }

    /// Resolves a function identifier (`id`, `symbol`, `Class.Method`, `name`, or substring) to `nid`s.
    pub fn resolve_function_nids(&self, identifier: &str) -> Result<Vec<i64>> {
        let fn_kind = NodeKind::Function.id();
        let type_kind = NodeKind::Type.id();
        let has_method = RelationshipKind::HasMethod.id();

        let sql1 = format!(
            "SELECT nid FROM nodes WHERE kind = {fn_kind} \
             AND (id = @id OR json_extract(properties, '$.symbol') = @id) LIMIT 10"
        );
        let r1 = self.query_with_single_param(&sql1, "id", identifier)?;
        if !r1.is_empty() {
            return Ok(collect_nids(&r1));
        }

        if let Some(dot_idx) = identifier.rfind('.') {
            let method = &identifier[dot_idx + 1..];
            let class_part = &identifier[..dot_idx];
            let class_name = class_part
                .rfind('.')
                .map(|i| &class_part[i + 1..])
                .unwrap_or(class_part);

            let mut qp = BTreeMap::new();
            qp.insert("class".to_string(), Value::String(class_name.to_string()));
            qp.insert("method".to_string(), Value::String(method.to_string()));
            let sql_q = format!(
                "SELECT fn.nid FROM nodes owner \
                 JOIN edges e ON e.from_id = owner.nid AND e.kind = {has_method} \
                 JOIN nodes fn ON e.to_id = fn.nid AND fn.kind = {fn_kind} \
                 WHERE owner.kind = {type_kind} AND owner.name = @class AND fn.name = @method LIMIT 10"
            );
            let rq = self.execute_sql(&sql_q, &qp)?;
            if !rq.is_empty() {
                return Ok(collect_nids(&rq));
            }
        }

        let sql2 = format!(
            "SELECT nid FROM nodes WHERE kind = {fn_kind} AND name = @id LIMIT 15"
        );
        let r2 = self.query_with_single_param(&sql2, "id", identifier)?;
        if !r2.is_empty() {
            return Ok(collect_nids(&r2));
        }

        let pat = format!("%{identifier}%");
        let sql3 = format!(
            "SELECT nid FROM nodes WHERE kind = {fn_kind} \
             AND (name LIKE @pat COLLATE NOCASE OR json_extract(properties, '$.symbol') LIKE @pat COLLATE NOCASE) LIMIT 10"
        );
        let r3 = self.query_with_single_param(&sql3, "pat", &pat)?;
        Ok(collect_nids(&r3))
    }

    /// Resolves a general target (function, type, project, table, topic, external service) to `nid`s.
    pub fn resolve_target_nids(&self, target: &str) -> Result<Vec<i64>> {
        let type_kind = NodeKind::Type.id();
        let fn_kind = NodeKind::Function.id();
        let has_method = RelationshipKind::HasMethod.id();

        if let Some(dot_idx) = target.rfind('.')
            && !target.contains(':')
            && !target.contains('/')
        {
            let method = &target[dot_idx + 1..];
            let class_part = &target[..dot_idx];
            let class_name = class_part
                .rfind('.')
                .map(|i| &class_part[i + 1..])
                .unwrap_or(class_part);

            let mut qp = BTreeMap::new();
            qp.insert("class".to_string(), Value::String(class_name.to_string()));
            qp.insert("method".to_string(), Value::String(method.to_string()));
            let sql_q = format!(
                "SELECT fn.nid FROM nodes owner \
                 JOIN edges e ON e.from_id = owner.nid AND e.kind = {has_method} \
                 JOIN nodes fn ON e.to_id = fn.nid AND fn.kind = {fn_kind} \
                 WHERE owner.kind = {type_kind} AND owner.name = @class AND fn.name = @method LIMIT 20"
            );
            let rq = self.execute_sql(&sql_q, &qp)?;
            if !rq.is_empty() {
                return Ok(collect_nids(&rq));
            }
        }

        let sql_by_name = "SELECT nid FROM nodes WHERE name = @target LIMIT 25";
        let r_name = self.query_with_single_param(sql_by_name, "target", target)?;
        if !r_name.is_empty() {
            return Ok(collect_nids(&r_name));
        }

        let sql_by_id = "SELECT nid FROM nodes WHERE id = @target LIMIT 25";
        let r_id = self.query_with_single_param(sql_by_id, "target", target)?;
        if !r_id.is_empty() {
            return Ok(collect_nids(&r_id));
        }

        let sql_by_sym =
            "SELECT nid FROM nodes WHERE json_extract(properties, '$.symbol') = @target LIMIT 25";
        let r_exact = self.query_with_single_param(sql_by_sym, "target", target)?;
        if !r_exact.is_empty() {
            return Ok(collect_nids(&r_exact));
        }

        let mut lp = BTreeMap::new();
        lp.insert("target".to_string(), Value::String(target.to_string()));
        lp.insert("sdot".to_string(), Value::String(format!("%.{target}")));
        lp.insert("scol".to_string(), Value::String(format!("%:{target}")));

        let sql_fb = "SELECT nid FROM nodes \
             WHERE name = @target COLLATE NOCASE \
             OR json_extract(properties, '$.symbol') LIKE @sdot COLLATE NOCASE \
             OR json_extract(properties, '$.symbol') LIKE @scol COLLATE NOCASE \
             LIMIT 15";
        let r_fb = self.execute_sql(sql_fb, &lp)?;
        Ok(collect_nids(&r_fb))
    }

    /// Resolves a target with optional `--file`, `--project`, or `Qualifier::Symbol` scoping and
    /// returns hydrated [`TargetCandidate`] rows so callers can detect cross-project ambiguity.
    pub fn resolve_target_candidates(
        &self,
        raw_target: &str,
        scope: &TargetScope<'_>,
    ) -> Result<Vec<TargetCandidate>> {
        let trimmed = raw_target.trim();
        let (inline_proj, inline_file, bare_target) =
            if let Some((qual, sym)) = trimmed.rsplit_once("::") {
                let q = qual.trim();
                let s = sym.trim();
                if !q.is_empty() && !s.is_empty() {
                    let looks_like_file = q.contains('/')
                        || q.contains('\\')
                        || self.is_indexed_file_qualifier(q)?;
                    if looks_like_file {
                        (None, Some(q), s)
                    } else {
                        (Some(q), None, s)
                    }
                } else {
                    (None, None, trimmed)
                }
            } else {
                (None, None, trimmed)
            };

        let nids = self.resolve_target_nids(bare_target)?;
        if nids.is_empty() {
            return Ok(Vec::new());
        }

        let in_list = join_i64_csv(&nids);
        let n_fp = ce_ontology::node_file_path_sql("n");
        let decl_in = RelationshipKind::DeclaredIn.id();
        let contains = RelationshipKind::Contains.id();
        let file_kind = NodeKind::File.id();
        let proj_kind = NodeKind::Project.id();
        let sql = format!(
            "SELECT n.nid, n.kind, COALESCE(n.name, ''), \
             COALESCE(NULLIF(json_extract(n.properties, '$.project_name'), ''), \
                      NULLIF(json_extract(n.properties, '$.project'), ''), \
                      p.name, ''), \
             COALESCE(NULLIF({n_fp}, ''), NULLIF(n.path, ''), f.path, ''), \
             COALESCE(json_extract(n.properties, '$.start_line'), json_extract(n.properties, '$.line'), 0) \
             FROM nodes n \
             LEFT JOIN edges ed ON ed.from_id = n.nid AND ed.kind = {decl_in} \
             LEFT JOIN nodes f ON ed.to_id = f.nid AND f.kind = {file_kind} \
             LEFT JOIN edges ep ON ep.to_id = COALESCE(f.nid, n.nid) AND ep.kind = {contains} \
             LEFT JOIN nodes p ON ep.from_id = p.nid AND p.kind = {proj_kind} \
             WHERE n.nid IN ({in_list}) \
             GROUP BY n.nid"
        );
        let res = self.execute_sql(&sql, &BTreeMap::new())?;

        let file_filter = scope
            .file
            .or(inline_file)
            .map(|f| f.trim().replace('\\', "/").to_ascii_lowercase())
            .filter(|f| !f.is_empty());
        let proj_filter = scope
            .project
            .or(inline_proj)
            .map(|p| p.trim().replace('\\', "/").to_ascii_lowercase())
            .filter(|p| !p.is_empty());

        let mut out = Vec::with_capacity(res.rows.len());
        for row in &res.rows {
            let nid = row.first().and_then(|v| v.as_i64()).unwrap_or(0);
            if nid <= 0 {
                continue;
            }
            let kind_id = row.get(1).and_then(|v| v.as_i64()).unwrap_or(0) as i32;
            let kind = NodeKind::from_id(kind_id)
                .map(|k| k.label().to_owned())
                .unwrap_or_else(|| kind_id.to_string());
            let name = row.get(2).and_then(|v| v.as_str()).unwrap_or("").to_owned();
            let project = row.get(3).and_then(|v| v.as_str()).unwrap_or("").to_owned();
            let file_path = row
                .get(4)
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .replace('\\', "/");
            let line = row.get(5).and_then(|v| v.as_i64()).unwrap_or(0);

            if let Some(ref ff) = file_filter
                && !file_path.to_ascii_lowercase().contains(ff.as_str())
            {
                continue;
            }
            if let Some(ref pf) = proj_filter {
                let proj_low = project.to_ascii_lowercase();
                let fp_low = file_path.to_ascii_lowercase();
                if proj_low != *pf && !proj_low.contains(pf.as_str()) && !fp_low.contains(pf.as_str())
                {
                    continue;
                }
            }
            out.push(TargetCandidate {
                nid,
                kind_id,
                kind,
                name,
                project,
                file_path,
                line,
            });
        }
        Ok(out)
    }

    /// Loads function node metadata `(nid, id, name, symbol, file_path, start_line)` for `nids`.
    pub fn query_function_nodes_by_nids(&self, nids: &[i64]) -> Result<QueryResult> {
        if nids.is_empty() {
            return Ok(QueryResult::default());
        }
        let in_list = join_i64_csv(nids);
        let sql = format!(
            "SELECT n.nid, n.id, COALESCE(n.name, ''), \
             COALESCE(json_extract(n.properties, '$.symbol'), ''), \
             COALESCE(n.path, n.file_path, f.path, ''), \
             COALESCE(json_extract(n.properties, '$.start_line'), 0) \
             FROM nodes n \
             LEFT JOIN edges ed ON ed.from_id = n.nid AND ed.kind IN ({}, {}) \
             LEFT JOIN nodes f ON ed.to_id = f.nid AND f.kind = {} \
             WHERE n.nid IN ({in_list})",
            RelationshipKind::DeclaredIn.id(),
            RelationshipKind::DeclaredIn.id(),
            NodeKind::File.id(),
        );
        self.execute_sql(&sql, &BTreeMap::new())
    }

    fn is_indexed_file_qualifier(&self, qual: &str) -> Result<bool> {
        let norm = qual.trim().replace('\\', "/");
        if norm.is_empty() {
            return Ok(false);
        }
        let file_kind = NodeKind::File.id();
        let esc = norm
            .replace('\\', "\\\\")
            .replace('%', "\\%")
            .replace('_', "\\_");
        let suffix_pat = format!("%/{esc}");
        let mut params = BTreeMap::new();
        params.insert("q".to_owned(), Value::String(norm));
        params.insert("pat".to_owned(), Value::String(suffix_pat));
        let sql = format!(
            "SELECT 1 FROM nodes \
             WHERE kind = {file_kind} \
               AND (path = @q COLLATE NOCASE \
                    OR file_path = @q COLLATE NOCASE \
                    OR name = @q COLLATE NOCASE \
                    OR path LIKE @pat ESCAPE '\\' COLLATE NOCASE \
                    OR file_path LIKE @pat ESCAPE '\\' COLLATE NOCASE) \
             LIMIT 1"
        );
        let res = self.execute_sql(&sql, &params)?;
        Ok(!res.is_empty())
    }
}

fn collect_nids(res: &QueryResult) -> Vec<i64> {
    res.rows
        .iter()
        .filter_map(|r| r.first().and_then(|v| v.as_i64()))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolve_target_candidates_distinguishes_indexed_file_from_project_via_sqlite() {
        let store = GraphStore::open_in_memory().expect("open_in_memory");
        let file_k = NodeKind::File.id();
        let fn_k = NodeKind::Function.id();
        let proj_k = NodeKind::Project.id();
        let decl_in = RelationshipKind::DeclaredIn.id();
        let contains = RelationshipKind::Contains.id();

        store
            .seed_test_sql(&format!(
                "INSERT INTO nodes (nid, id, kind, name, path, file_path, properties) VALUES
                   (1, 'proj:ord', {proj_k}, 'Ordering.API', 'services/Ordering.API', 'services/Ordering.API', jsonb('{{}}')),
                   (2, 'f:ex', {file_k}, 'worker.ex', 'lib/worker.ex', 'lib/worker.ex', jsonb('{{}}')),
                   (3, 'f:ex2', {file_k}, 'other.ex', 'lib/other.ex', 'lib/other.ex', jsonb('{{}}')),
                   (4, 'fn:1', {fn_k}, 'perform', 'lib/worker.ex', 'lib/worker.ex', jsonb('{{\"project\":\"Ordering.API\",\"start_line\":12}}')),
                   (5, 'fn:2', {fn_k}, 'perform', 'lib/other.ex', 'lib/other.ex', jsonb('{{\"project\":\"Billing.API\",\"start_line\":20}}'));
                 INSERT INTO edges (from_id, to_id, kind, properties) VALUES
                   (4, 2, {decl_in}, jsonb('{{}}')),
                   (5, 3, {decl_in}, jsonb('{{}}')),
                   (1, 2, {contains}, jsonb('{{}}'));"
            ))
            .expect("seed");

        // Bare filename qualifier with non-hardcoded `.ex` extension resolves via SQLite File node
        let by_file = store
            .resolve_target_candidates("worker.ex::perform", &TargetScope::default())
            .expect("resolve file::sym");
        assert_eq!(by_file.len(), 1);
        assert_eq!(by_file[0].file_path, "lib/worker.ex");

        // Dotted project name (`Ordering.API`) that is NOT an indexed file resolves as project qualifier
        let by_proj = store
            .resolve_target_candidates("Ordering.API::perform", &TargetScope::default())
            .expect("resolve project::sym");
        assert_eq!(by_proj.len(), 1);
        assert_eq!(by_proj[0].project, "Ordering.API");
    }

    #[test]
    fn find_symbols_populates_is_test_from_graph_and_owning_file() {
        let store = GraphStore::open_in_memory().expect("open_in_memory");
        let file_k = NodeKind::File.id();
        let fn_k = NodeKind::Function.id();
        let decl_in = RelationshipKind::DeclaredIn.id();

        store
            .seed_test_sql(&format!(
                "INSERT INTO nodes (nid, id, kind, name, path, file_path, properties) VALUES
                   (1, 'f:prod', {file_k}, 'OrderService.cs', 'src/OrderService.cs', 'src/OrderService.cs', jsonb('{{\"is_test\":false}}')),
                   (2, 'f:spec', {file_k}, 'OrderChecks.cs', 'checks/OrderChecks.cs', 'checks/OrderChecks.cs', jsonb('{{\"is_test\":true}}')),
                   (3, 'fn:prod', {fn_k}, 'HandleOrder', 'src/OrderService.cs', 'src/OrderService.cs', jsonb('{{\"start_line\":5}}')),
                   (4, 'fn:spec', {fn_k}, 'HandleOrderCheck', 'checks/OrderChecks.cs', 'checks/OrderChecks.cs', jsonb('{{\"start_line\":9}}'));
                 INSERT INTO edges (from_id, to_id, kind, properties) VALUES
                   (3, 1, {decl_in}, jsonb('{{}}')),
                   (4, 2, {decl_in}, jsonb('{{}}'));"
            ))
            .expect("seed");

        let hits = store
            .find_symbols("HandleOrder", None, None, 10)
            .expect("find_symbols");
        assert_eq!(hits.len(), 2);
        let prod = hits.iter().find(|h| h.name == "HandleOrder").unwrap();
        let spec = hits.iter().find(|h| h.name == "HandleOrderCheck").unwrap();
        assert!(!prod.is_test);
        assert!(spec.is_test);
    }
}
