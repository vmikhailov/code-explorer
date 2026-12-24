//! Typed graph query helpers on [`GraphStore`] for architecture, impact, and affected-tests
//! analysis (`ce-analysis`), keeping all SQLite schema & `json_extract` knowledge inside `ce-storage`.

use std::collections::BTreeMap;
use std::fmt::Write as _;

use ce_ontology::{NodeKind, RelationshipKind};
use serde_json::Value;

use crate::error::Result;
use crate::store::GraphStore;
use crate::types::QueryResult;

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
    /// Returns `(name, path)` of the workspace root node, if present.
    pub fn query_workspace_meta(&self) -> Result<QueryResult> {
        let sql = format!(
            "SELECT COALESCE(name, ''), COALESCE(path, '') FROM nodes WHERE kind = {} LIMIT 1",
            NodeKind::Workspace.id()
        );
        self.execute_sql(&sql, &BTreeMap::new())
    }

    /// Returns total count of nodes matching `kind`.
    pub fn query_node_count_by_kind(&self, kind: NodeKind) -> Result<u64> {
        if let Some(count) = self.get_cached_kind_count(kind)? {
            return Ok(count);
        }
        let sql = format!("SELECT COUNT(*) FROM nodes WHERE kind = {}", kind.id());
        let res = self.execute_sql(&sql, &BTreeMap::new())?;
        Ok(res
            .rows
            .first()
            .and_then(|r| r.first())
            .and_then(|v| v.as_i64())
            .map(|n| n.max(0) as u64)
            .unwrap_or(0))
    }

    /// Loads project/workload nodes `(nid, id, name, language, path)` for `kinds`.
    pub fn query_projects_by_kinds(&self, kinds: &[NodeKind]) -> Result<QueryResult> {
        if kinds.is_empty() {
            return Ok(QueryResult::default());
        }
        let kinds_sql = join_i32_csv(kinds.iter().map(|k| k.id()));
        let sql = format!(
            "SELECT nid, id, COALESCE(name, ''), \
             COALESCE(json_extract(properties, '$.project_type'), json_extract(properties, '$.language'), ''), \
             COALESCE(path, file_path, '') \
             FROM nodes WHERE kind IN ({kinds_sql}) AND name IS NOT NULL AND name != ''"
        );
        self.execute_sql(&sql, &BTreeMap::new())
    }

    /// Loads persisted project/module classification properties via `idx_nodes_kind` (`WHERE kind IN (...)`)
    /// so `get_architecture_map` never scans the full `nodes` table.
    pub fn query_project_architecture_props(&self, kinds: &[NodeKind]) -> Result<QueryResult> {
        if kinds.is_empty() {
            return Ok(QueryResult::default());
        }
        let kinds_sql = join_i32_csv(kinds.iter().map(|k| k.id()));
        let sql = format!(
            "SELECT nid, \
                    COALESCE(json_extract(properties, '$.layer'), ''), \
                    COALESCE(json_extract(properties, '$.is_test'), 0), \
                    COALESCE(json_extract(properties, '$.role'), ''), \
                    COALESCE(json_extract(properties, '$.primary_role'), ''), \
                    COALESCE(json_extract(properties, '$.project_type'), ''), \
                    COALESCE(json_extract(properties, '$.is_library'), 0), \
                    ce_node_kind(kind), \
                    COALESCE(json_extract(properties, '$.is_aggregator'), 0) \
             FROM nodes WHERE kind IN ({kinds_sql})"
        );
        self.execute_sql(&sql, &BTreeMap::new())
    }

    /// Loads `(from_id, to_id)` edges of `rel_kind` between nodes of `project_kinds`.
    /// Drives from the small `project_kinds` set (`CROSS JOIN`) so SQLite never scans
    /// all edges of `rel_kind` (e.g. hundreds of thousands of file-level `DEPENDS_ON` edges).
    pub fn query_edges_between_kinds(
        &self,
        rel_kind: RelationshipKind,
        project_kinds: &[NodeKind],
    ) -> Result<QueryResult> {
        if project_kinds.is_empty() {
            return Ok(QueryResult::default());
        }
        let kinds_sql = join_i32_csv(project_kinds.iter().map(|k| k.id()));
        let sql = format!(
            "SELECT e.from_id, e.to_id \
             FROM nodes p1 \
             CROSS JOIN edges e ON e.from_id = p1.nid \
             JOIN nodes p2 ON e.to_id = p2.nid \
             WHERE p1.kind IN ({kinds_sql}) AND e.kind = {} AND p2.kind IN ({kinds_sql})",
            rel_kind.id()
        );
        self.execute_sql(&sql, &BTreeMap::new())
    }

    /// Loads `(id, name)` for all non-empty nodes of `kind` (excluding dynamic
    /// `ArbitraryInternetResource` placeholders for architecture maps).
    pub fn query_named_nodes_by_kind(&self, kind: NodeKind) -> Result<QueryResult> {
        let extra = if kind == NodeKind::ExternalService {
            " AND COALESCE(json_extract(properties, '$.target_kind'), '') != 'dynamic'"
        } else {
            ""
        };
        let sql = format!(
            "SELECT id, COALESCE(name, '') FROM nodes WHERE kind = {} AND name IS NOT NULL AND name != ''{extra}",
            kind.id()
        );
        self.execute_sql(&sql, &BTreeMap::new())
    }

    /// Loads `(from_id, target_name)` for edges of `rel_kinds` from `source_kinds` to `target_kinds`.
    /// Drives from the small `target_kinds` set (`Endpoint`/`ExternalService`/`Database`) via
    /// `idx_nodes_kind_name` + `idx_edges_to_kind_from` (`CROSS JOIN`) so SQLite never scans
    /// hundreds of thousands of `CONTAINS` edges across files and folders.
    pub fn query_project_edge_targets(
        &self,
        rel_kinds: &[RelationshipKind],
        source_kinds: &[NodeKind],
        target_kinds: &[NodeKind],
    ) -> Result<QueryResult> {
        if rel_kinds.is_empty() || source_kinds.is_empty() || target_kinds.is_empty() {
            return Ok(QueryResult::default());
        }
        let rel_sql = join_i32_csv(rel_kinds.iter().map(|k| k.id()));
        let src_sql = join_i32_csv(source_kinds.iter().map(|k| k.id()));
        let tgt_sql = join_i32_csv(target_kinds.iter().map(|k| k.id()));
        let extra = if target_kinds.contains(&NodeKind::ExternalService) {
            " AND COALESCE(json_extract(t.properties, '$.target_kind'), '') != 'dynamic'"
        } else {
            ""
        };
        let sql = format!(
            "SELECT e.from_id, COALESCE(t.name, '') \
             FROM nodes t \
             CROSS JOIN edges e ON e.to_id = t.nid \
             CROSS JOIN nodes p ON e.from_id = p.nid \
             WHERE t.kind IN ({tgt_sql}) AND e.kind IN ({rel_sql}) AND p.kind IN ({src_sql}) \
             AND t.name IS NOT NULL AND t.name != ''{extra}"
        );
        self.execute_sql(&sql, &BTreeMap::new())
    }

    /// Loads project dependency rows `(project_name, dep_name, dep_kind, version, dep_type, pkg_name, raw_name)`.
    /// Drives from `nodes p` (`CROSS JOIN`) so SQLite probes `edges` per project instead of scanning
    /// all file-level `DEPENDS_ON` edges.
    pub fn query_project_dependencies_by_kinds(&self, kinds: &[NodeKind]) -> Result<QueryResult> {
        if kinds.is_empty() {
            return Ok(QueryResult::default());
        }
        let kinds_sql = join_i32_csv(kinds.iter().map(|k| k.id()));
        let sql = format!(
            "SELECT COALESCE(p.name, ''), \
             COALESCE(dep.name, ''), \
             COALESCE(ce_node_kind(dep.kind), ''), \
             COALESCE(json_extract(dep.properties, '$.version'), json_extract(e.properties, '$.version'), ''), \
             COALESCE(json_extract(e.properties, '$.dependency_type'), json_extract(e.properties, '$.scope'), ''), \
             COALESCE(json_extract(p.properties, '$.package_name'), ''), \
             COALESCE(json_extract(p.properties, '$.raw_name'), '') \
             FROM nodes p \
             CROSS JOIN edges e ON e.from_id = p.nid \
             JOIN nodes dep ON e.to_id = dep.nid \
             WHERE p.kind IN ({kinds_sql}) AND e.kind = {} \
             AND p.name IS NOT NULL AND dep.name IS NOT NULL",
            RelationshipKind::DependsOn.id()
        );
        self.execute_sql(&sql, &BTreeMap::new())
    }

    /// Loads structural AST outline rows `(name, node_kind, start_line, end_line, id, sub_kind)`
    /// for a file path or directory prefix using `idx_nodes_kind_path` + `idx_edges_to_kind_from`.
    pub fn query_file_outline(&self, norm_path: &str, limit: usize) -> Result<QueryResult> {
        let file_kind = NodeKind::File.id();
        let decl_rel = RelationshipKind::DeclaredIn.id();
        let sym_kinds = join_i32_csv(
            [
                NodeKind::Type,
                NodeKind::Function,
                NodeKind::Member,
                NodeKind::Endpoint,
            ]
            .into_iter()
            .map(|k| k.id()),
        );
        let has_files = self.query_node_count_by_kind(NodeKind::File)? > 0;
        let select_cols = "SELECT n.name, ce_node_kind(n.kind), \
            COALESCE(json_extract(n.properties, '$.start_line'), json_extract(n.properties, '$.line'), 0) AS start_line, \
            COALESCE(json_extract(n.properties, '$.end_line'), json_extract(n.properties, '$.line'), 0), \
            n.id, \
            COALESCE(json_extract(n.properties, '$.sub_kind'), ce_node_prop_decode(n.kind, 'kind', json_extract(n.properties, '$.kind')), '')";

        if has_files && !norm_path.is_empty() && norm_path != "." {
            // 1. Exact file path lookup via covering `idx_nodes_kind_path (kind, path)`.
            let exact_sql = format!(
                "{select_cols} \
                 FROM nodes f \
                 CROSS JOIN edges e ON e.to_id = f.nid \
                 CROSS JOIN nodes n ON e.from_id = n.nid \
                 WHERE f.kind = {file_kind} AND f.path = @path \
                   AND e.kind = {decl_rel} AND n.kind IN ({sym_kinds}) \
                 ORDER BY start_line LIMIT {limit}"
            );
            let mut params = BTreeMap::new();
            params.insert("path".to_string(), Value::String(norm_path.to_string()));
            let exact_res = self.execute_sql(&exact_sql, &params)?;
            if !exact_res.rows.is_empty() {
                return Ok(exact_res);
            }

            // 2. Directory prefix range scan via `idx_nodes_kind_path (kind, path >= prefix AND path < prefix_end)`.
            let prefix = format!("{norm_path}/");
            let prefix_end = format!("{norm_path}0"); // ASCII '/' (47) + 1 = '0' (48)
            let dir_sql = format!(
                "{select_cols} \
                 FROM nodes f \
                 CROSS JOIN edges e ON e.to_id = f.nid \
                 CROSS JOIN nodes n ON e.from_id = n.nid \
                 WHERE f.kind = {file_kind} AND f.path >= @prefix AND f.path < @prefix_end \
                   AND e.kind = {decl_rel} AND n.kind IN ({sym_kinds}) \
                 ORDER BY f.path, start_line LIMIT {limit}"
            );
            let mut dir_params = BTreeMap::new();
            dir_params.insert("prefix".to_string(), Value::String(prefix));
            dir_params.insert("prefix_end".to_string(), Value::String(prefix_end));
            return self.execute_sql(&dir_sql, &dir_params);
        }

        if has_files {
            let sql = format!(
                "{select_cols} \
                 FROM nodes f \
                 CROSS JOIN edges e ON e.to_id = f.nid \
                 CROSS JOIN nodes n ON e.from_id = n.nid \
                 WHERE f.kind = {file_kind} AND e.kind = {decl_rel} AND n.kind IN ({sym_kinds}) \
                 ORDER BY f.path, start_line LIMIT {limit}"
            );
            return self.execute_sql(&sql, &BTreeMap::new());
        }

        if norm_path.is_empty() || norm_path == "." {
            let sql = format!(
                "{select_cols} \
                 FROM nodes n \
                 WHERE n.kind IN ({sym_kinds}) AND n.file_path IS NOT NULL \
                 ORDER BY n.file_path, start_line LIMIT {limit}"
            );
            return self.execute_sql(&sql, &BTreeMap::new());
        }

        let prefix = format!("{norm_path}/");
        let prefix_end = format!("{norm_path}0");
        let sql = format!(
            "{select_cols} \
             FROM nodes n \
             WHERE n.kind IN ({sym_kinds}) \
               AND (n.file_path = @path OR (n.file_path >= @prefix AND n.file_path < @prefix_end)) \
             ORDER BY n.file_path, start_line LIMIT {limit}"
        );
        let mut params = BTreeMap::new();
        params.insert("path".to_string(), Value::String(norm_path.to_string()));
        params.insert("prefix".to_string(), Value::String(prefix));
        params.insert("prefix_end".to_string(), Value::String(prefix_end));
        self.execute_sql(&sql, &params)
    }

    /// Loads candidate changed symbols for `get_affected_tests`.
    pub fn query_symbols_for_affected_tests(&self, kinds: &[NodeKind]) -> Result<QueryResult> {
        if kinds.is_empty() {
            return Ok(QueryResult::default());
        }
        let kinds_sql = join_i32_csv(kinds.iter().map(|k| k.id()));
        let fp = ce_ontology::node_file_path_sql("n");
        let sql = format!(
            "SELECT n.nid, n.id, n.kind, COALESCE(ce_node_kind(n.kind), ''), \
             COALESCE(n.name, ''), \
             COALESCE(json_extract(n.properties, '$.symbol'), ''), \
             COALESCE(n.path, {fp}, ''), \
             COALESCE(json_extract(n.properties, '$.start_line'), 0), \
             COALESCE(json_extract(n.properties, '$.is_test'), 0), \
             COALESCE(json_extract(n.properties, '$.test_framework'), '') \
             FROM nodes n WHERE n.kind IN ({kinds_sql})"
        );
        self.execute_sql(&sql, &BTreeMap::new())
    }

    /// One reverse-BFS hop for `get_affected_tests`.
    pub fn query_reverse_callers_for_affected_tests(
        &self,
        target_nids: &[i64],
        rel_kinds: &[RelationshipKind],
    ) -> Result<QueryResult> {
        if target_nids.is_empty() || rel_kinds.is_empty() {
            return Ok(QueryResult::default());
        }
        let in_list = join_i64_csv(target_nids);
        let rel_sql = join_i32_csv(rel_kinds.iter().map(|k| k.id()));
        let fn_fp = ce_ontology::node_file_path_sql("fn");
        let sql = format!(
            "SELECT fn.nid, e.to_id, fn.kind, COALESCE(ce_rel_kind(e.kind), ''), \
             COALESCE(fn.name, ''), \
             COALESCE(json_extract(fn.properties, '$.symbol'), ''), \
             COALESCE(fn.path, {fn_fp}, ''), \
             COALESCE(json_extract(fn.properties, '$.start_line'), 0), \
             COALESCE(json_extract(fn.properties, '$.is_test'), 0), \
             COALESCE(json_extract(fn.properties, '$.test_framework'), '') \
             FROM edges e \
             JOIN nodes fn ON e.from_id = fn.nid \
             WHERE e.to_id IN ({in_list}) AND e.kind IN ({rel_sql})"
        );
        self.execute_sql(&sql, &BTreeMap::new())
    }

    /// Resolves `File` node `nid`s for workspace-relative file paths.
    pub fn query_file_nids_by_paths(&self, rel_paths: &[String]) -> Result<QueryResult> {
        if rel_paths.is_empty() {
            return Ok(QueryResult::default());
        }
        let quoted: Vec<String> = rel_paths
            .iter()
            .map(|p| format!("'{}'", p.replace('\'', "''")))
            .collect();
        let in_list = quoted.join(", ");
        let sql = format!(
            "SELECT nid, COALESCE(file_path, path, '') \
             FROM nodes \
             WHERE kind = {} AND (file_path IN ({in_list}) OR path IN ({in_list}))",
            NodeKind::File.id()
        );
        self.execute_sql(&sql, &BTreeMap::new())
    }

    /// One reverse-BFS hop over `File -[:DEPENDS_ON]-> File` for `get_affected_tests`.
    pub fn query_reverse_file_dependents(&self, target_file_nids: &[i64]) -> Result<QueryResult> {
        if target_file_nids.is_empty() {
            return Ok(QueryResult::default());
        }
        let in_list = join_i64_csv(target_file_nids);
        let sql = format!(
            "SELECT f.nid, e.to_id, COALESCE(f.name, ''), COALESCE(f.file_path, f.path, ''), \
             COALESCE(json_extract(f.properties, '$.is_test'), 0) \
             FROM edges e \
             JOIN nodes f ON e.from_id = f.nid AND f.kind = {} \
             WHERE e.to_id IN ({in_list}) AND e.kind = {}",
            NodeKind::File.id(),
            RelationshipKind::DependsOn.id()
        );
        self.execute_sql(&sql, &BTreeMap::new())
    }

    /// Loads direct inbound impact dependents for `target_nids`.
    pub fn query_impact_direct_dependents(
        &self,
        target_nids: &[i64],
        direct_rels: &[RelationshipKind],
    ) -> Result<QueryResult> {
        if target_nids.is_empty() || direct_rels.is_empty() {
            return Ok(QueryResult::default());
        }
        let target_in = join_i64_csv(target_nids);
        let rel_sql = join_i32_csv(direct_rels.iter().map(|k| k.id()));
        let sql = format!(
            "SELECT d.nid, d.kind, COALESCE(ce_node_kind(d.kind), ''), \
             COALESCE(ce_node_prop_decode(d.kind, 'kind', json_extract(d.properties, '$.kind')), ''), \
             COALESCE(d.name, ''), COALESCE(owner.name, ''), \
             COALESCE(ce_rel_kind(e.kind), ''), \
             COALESCE(json_extract(d.properties, '$.project_name'), json_extract(d.properties, '$.project'), ''), \
             COALESCE(d.path, d.file_path, f.path, owner.file_path, ''), \
             COALESCE(json_extract(d.properties, '$.start_line'), 0), \
             COALESCE(json_extract(d.properties, '$.is_test'), 0) \
             FROM edges e \
             JOIN nodes d ON e.from_id = d.nid \
             LEFT JOIN edges eo ON eo.to_id = d.nid AND eo.kind IN ({}, {}) \
             LEFT JOIN nodes owner ON eo.from_id = owner.nid AND owner.kind = {} \
             LEFT JOIN edges ed ON ed.from_id = d.nid AND ed.kind IN ({}, {}) \
             LEFT JOIN nodes f ON ed.to_id = f.nid AND f.kind = {} \
             WHERE e.to_id IN ({target_in}) AND e.kind IN ({rel_sql})",
            RelationshipKind::HasMethod.id(),
            RelationshipKind::HasMember.id(),
            NodeKind::Type.id(),
            RelationshipKind::DeclaredIn.id(),
            RelationshipKind::DeclaredIn.id(),
            NodeKind::File.id(),
        );
        self.execute_sql(&sql, &BTreeMap::new())
    }

    /// Loads external callers of methods belonging to types in `target_nids`.
    pub fn query_impact_type_method_callers(&self, target_nids: &[i64]) -> Result<QueryResult> {
        if target_nids.is_empty() {
            return Ok(QueryResult::default());
        }
        let target_in = join_i64_csv(target_nids);
        let has_method = RelationshipKind::HasMethod.id();
        let fn_kind = NodeKind::Function.id();
        let type_kind = NodeKind::Type.id();
        let sql = format!(
            "SELECT c.nid, c.kind, 'Function', '', \
             COALESCE(c.name, ''), COALESCE(owner.name, ''), \
             'CALLS_METHOD', \
             COALESCE(json_extract(c.properties, '$.project_name'), json_extract(c.properties, '$.project'), ''), \
             COALESCE(c.path, c.file_path, f.path, ''), \
             COALESCE(json_extract(c.properties, '$.start_line'), 0), \
             COALESCE(json_extract(c.properties, '$.is_test'), 0) \
             FROM nodes t \
             JOIN edges em_t ON em_t.from_id = t.nid AND em_t.kind = {has_method} \
             JOIN nodes fn ON em_t.to_id = fn.nid AND fn.kind = {fn_kind} \
             JOIN edges ec ON ec.to_id = fn.nid AND ec.kind = {} \
             JOIN nodes c ON ec.from_id = c.nid AND c.kind = {fn_kind} \
             LEFT JOIN edges em_c ON em_c.to_id = c.nid AND em_c.kind = {has_method} \
             LEFT JOIN nodes owner ON em_c.from_id = owner.nid AND owner.kind = {type_kind} \
             LEFT JOIN edges ed ON ed.from_id = c.nid AND ed.kind IN ({}, {}) \
             LEFT JOIN nodes f ON ed.to_id = f.nid AND f.kind = {} \
             WHERE t.nid IN ({target_in}) AND t.kind = {type_kind} \
             AND NOT EXISTS (SELECT 1 FROM edges self_m WHERE self_m.from_id = t.nid AND self_m.to_id = c.nid AND self_m.kind = {has_method})",
            RelationshipKind::Calls.id(),
            RelationshipKind::DeclaredIn.id(),
            RelationshipKind::DeclaredIn.id(),
            NodeKind::File.id(),
        );
        self.execute_sql(&sql, &BTreeMap::new())
    }

    /// One transitive impact hop for `frontier_nids`.
    pub fn query_impact_transitive_hop(
        &self,
        frontier_nids: &[i64],
        transitive_rels: &[RelationshipKind],
        limit: usize,
    ) -> Result<QueryResult> {
        if frontier_nids.is_empty() || transitive_rels.is_empty() {
            return Ok(QueryResult::default());
        }
        let frontier_in = join_i64_csv(frontier_nids);
        let rel_sql = join_i32_csv(transitive_rels.iter().map(|k| k.id()));
        let sql = format!(
            "SELECT d.nid, d.kind, COALESCE(ce_node_kind(d.kind), ''), \
             COALESCE(ce_node_prop_decode(d.kind, 'kind', json_extract(d.properties, '$.kind')), ''), \
             COALESCE(d.name, ''), COALESCE(owner.name, ''), \
             COALESCE(ce_rel_kind(e.kind), ''), \
             COALESCE(json_extract(d.properties, '$.project_name'), json_extract(d.properties, '$.project'), ''), \
             COALESCE(d.path, d.file_path, f.path, ''), \
             COALESCE(json_extract(d.properties, '$.start_line'), 0), \
             COALESCE(json_extract(d.properties, '$.is_test'), 0) \
             FROM edges e \
             JOIN nodes d ON e.from_id = d.nid \
             LEFT JOIN edges eo ON eo.to_id = d.nid AND eo.kind = {} \
             LEFT JOIN nodes owner ON eo.from_id = owner.nid AND owner.kind = {} \
             LEFT JOIN edges ed ON ed.from_id = d.nid AND ed.kind IN ({}, {}) \
             LEFT JOIN nodes f ON ed.to_id = f.nid AND f.kind = {} \
             WHERE e.to_id IN ({frontier_in}) AND e.kind IN ({rel_sql}) \
             LIMIT {limit}",
            RelationshipKind::HasMethod.id(),
            NodeKind::Type.id(),
            RelationshipKind::DeclaredIn.id(),
            RelationshipKind::DeclaredIn.id(),
            NodeKind::File.id(),
        );
        self.execute_sql(&sql, &BTreeMap::new())
    }

    /// Fast index-bounded type-to-type edges (`IMPLEMENTS`, `INHERITS_FROM`, `USES_TYPE`, and
    /// method-mediated `CALLS`) restricted strictly to `type_nids`. Avoids full-workspace
    /// 4-hop joins that stall `project-map` / `class-map` on large monorepos.
    pub fn query_scoped_type_edges(
        &self,
        type_nids: &[i64],
        limit: usize,
    ) -> Result<Vec<(String, String, String)>> {
        if type_nids.is_empty() {
            return Ok(Vec::new());
        }
        let in_csv = join_i64_csv(type_nids);
        let type_rels = join_i32_csv(
            [
                RelationshipKind::Implements.id(),
                RelationshipKind::InheritsFrom.id(),
                RelationshipKind::UsesType.id(),
            ]
            .into_iter(),
        );
        let direct_sql = format!(
            "SELECT COALESCE(a.name, ''), COALESCE(b.name, ''), COALESCE(ce_rel_kind(e.kind), '') \
             FROM edges e \
             JOIN nodes a ON a.nid = e.from_id \
             JOIN nodes b ON b.nid = e.to_id \
             WHERE e.from_id IN ({in_csv}) AND e.to_id IN ({in_csv}) AND e.kind IN ({type_rels}) \
             LIMIT {limit}"
        );
        let mut out: Vec<(String, String, String)> = Vec::new();
        let mut seen: std::collections::BTreeSet<(String, String, String)> =
            std::collections::BTreeSet::new();
        let direct = self.execute_sql(&direct_sql, &BTreeMap::new())?;
        for row in &direct.rows {
            let from = row.first().and_then(Value::as_str).unwrap_or("");
            let to = row.get(1).and_then(Value::as_str).unwrap_or("");
            let rel = row.get(2).and_then(Value::as_str).unwrap_or("");
            if !from.is_empty()
                && !to.is_empty()
                && from != to
                && seen.insert((from.to_owned(), to.to_owned(), rel.to_owned()))
            {
                out.push((from.to_owned(), to.to_owned(), rel.to_owned()));
            }
        }

        // Resolve method ownership for the scoped types using indexed `edges(from_id, kind)`.
        let methods_sql = format!(
            "SELECT e.from_id, COALESCE(t.name, ''), e.to_id \
             FROM edges e \
             JOIN nodes t ON t.nid = e.from_id \
             WHERE e.from_id IN ({in_csv}) AND e.kind = {}",
            RelationshipKind::HasMethod.id()
        );
        let methods_res = self.execute_sql(&methods_sql, &BTreeMap::new())?;
        let mut fn_to_type: std::collections::HashMap<i64, (i64, String)> =
            std::collections::HashMap::with_capacity(methods_res.rows.len());
        let mut fn_nids: Vec<i64> = Vec::with_capacity(methods_res.rows.len());
        for row in &methods_res.rows {
            let Some(tnid) = row.first().and_then(Value::as_i64) else {
                continue;
            };
            let tname = row.get(1).and_then(Value::as_str).unwrap_or("");
            let Some(fnid) = row.get(2).and_then(Value::as_i64) else {
                continue;
            };
            if !tname.is_empty() && fn_to_type.insert(fnid, (tnid, tname.to_owned())).is_none() {
                fn_nids.push(fnid);
            }
        }
        if fn_nids.is_empty() {
            return Ok(out);
        }

        // Batch `CALLS` lookups across owned functions so SQL `IN (...)` stays bounded.
        let mut call_edges = 0usize;
        for chunk in fn_nids.chunks(500) {
            if call_edges >= limit {
                break;
            }
            let fn_csv = join_i64_csv(chunk);
            let calls_sql = format!(
                "SELECT e.from_id, e.to_id FROM edges e \
                 WHERE e.from_id IN ({fn_csv}) AND e.kind = {}",
                RelationshipKind::Calls.id()
            );
            let calls_res = self.execute_sql(&calls_sql, &BTreeMap::new())?;
            for row in &calls_res.rows {
                let (Some(src_fn), Some(dst_fn)) = (
                    row.first().and_then(Value::as_i64),
                    row.get(1).and_then(Value::as_i64),
                ) else {
                    continue;
                };
                let (Some((src_tid, src_name)), Some((dst_tid, dst_name))) =
                    (fn_to_type.get(&src_fn), fn_to_type.get(&dst_fn))
                else {
                    continue;
                };
                if src_tid != dst_tid
                    && src_name != dst_name
                    && seen.insert((src_name.clone(), dst_name.clone(), "CALLS".to_owned()))
                {
                    out.push((src_name.clone(), dst_name.clone(), "CALLS".to_owned()));
                    call_edges += 1;
                    if call_edges >= limit {
                        break;
                    }
                }
            }
        }
        Ok(out)
    }

    /// Helper used by `lineage` and `calls` queries: executes a parameterized single-string lookup.
    pub(crate) fn query_with_single_param(
        &self,
        sql: &str,
        key: &str,
        val: &str,
    ) -> Result<QueryResult> {
        let mut p = BTreeMap::new();
        p.insert(key.to_string(), Value::String(val.to_string()));
        self.execute_sql(sql, &p)
    }
}
