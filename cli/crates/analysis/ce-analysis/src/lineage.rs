//! Database table data lineage analysis (`inspect_data_lineage`).

use std::collections::{BTreeMap, BTreeSet};

use ce_ontology::RelationshipKind;
use rustc_hash::{FxHashMap, FxHashSet};
use serde_json::Value;

use crate::error::Result;
use crate::helpers::{
    build_cypher_in_list, format_location, is_test_location, normalize_slashes,
};
use crate::models::{DataLineageReport, LineageQueryEntry, TableLineageEntry};
use crate::service::{val_i64, val_str, AnalysisService};

const MAX_TABLES: usize = 10;
const MAX_ACCESSORS: usize = 30;
const MAX_UPSTREAM_CALLERS: usize = 15;
const MAX_QUERIES: usize = 15;
const MAX_SQL_LEN: usize = 120;

impl<'a> AnalysisService<'a> {
    /// `inspect_data_lineage`: trace ORM entities, SQL queries, readers, writers,
    /// upstream callers, and foreign-key references for matching database tables.
    pub fn inspect_data_lineage(&self, table_name: &str) -> Result<DataLineageReport> {
        let trimmed = table_name.trim();
        // 1. Resolve matching Table nids (exact case-insensitive first, then substring / wildcard)
        let mut matched_tables: Vec<(i64, String)> = Vec::new();
        let res = self.store.query_matching_tables(trimmed, MAX_TABLES)?;
        for row in &res.rows {
            let name = val_str(&row[1]);
            if !name.is_empty() {
                matched_tables.push((val_i64(&row[0]), name.to_string()));
            }
        }

        if matched_tables.is_empty() {
            return Ok(DataLineageReport {
                query: trimmed.to_string(),
                tables_matched: 0,
                tables: Vec::new(),
            });
        }

        let nids: Vec<i64> = matched_tables.iter().map(|(nid, _)| *nid).collect();
        let writes_to = RelationshipKind::WritesTo.id();

        let mut entities_by_tbl: FxHashMap<String, BTreeSet<String>> = FxHashMap::default();
        let mut writers_by_tbl: FxHashMap<String, Vec<(bool, String)>> = FxHashMap::default();
        let mut readers_by_tbl: FxHashMap<String, Vec<(bool, String)>> = FxHashMap::default();
        let mut callers_by_tbl: FxHashMap<String, Vec<(bool, String)>> = FxHashMap::default();
        let mut queries_by_tbl: FxHashMap<String, Vec<LineageQueryEntry>> = FxHashMap::default();
        let mut fk_out_by_tbl: FxHashMap<String, BTreeSet<String>> = FxHashMap::default();
        let mut fk_in_by_tbl: FxHashMap<String, BTreeSet<String>> = FxHashMap::default();

        // Entities: (t)-[:IMPLEMENTED_BY]->(e:Type)
        for row in &self.store.query_table_entities(&nids)?.rows {
            let tbl = val_str(&row[0]);
            let ename = val_str(&row[1]);
            let epath = normalize_slashes(val_str(&row[2]));
            if !ename.is_empty() {
                let label = if epath.is_empty() {
                    ename.to_string()
                } else {
                    let mut s = String::with_capacity(ename.len() + epath.len() + 3);
                    s.push_str(ename);
                    s.push_str(" (");
                    s.push_str(&epath);
                    s.push(')');
                    s
                };
                entities_by_tbl.entry(tbl.to_string()).or_default().insert(label);
            }
        }

        // Direct Function writers/readers: (fn)-[WRITES_TO|READS_FROM]->(t)
        let mut accessor_fn_to_tables: FxHashMap<i64, Vec<String>> = FxHashMap::default();
        for row in &self.store.query_table_direct_rw_functions(&nids)?.rows {
            let tbl = val_str(&row[0]);
            let rkind = val_i64(&row[1]) as i32;
            let fn_name = val_str(&row[2]);
            let owner = val_str(&row[3]);
            let op = val_str(&row[4]);
            let path = val_str(&row[5]);
            let line = val_i64(&row[6]);
            let fn_nid = val_i64(&row[7]);
            if fn_name.is_empty() {
                continue;
            }
            accessor_fn_to_tables
                .entry(fn_nid)
                .or_default()
                .push(tbl.to_string());
            let is_writer = rkind == writes_to;
            let op_label = if is_writer {
                if op.is_empty() { "WRITE" } else { op }
            } else {
                ""
            };
            let formatted = format_accessor(fn_name, owner, op_label, path, line);
            let is_test = is_test_location(path, "");
            if is_writer {
                writers_by_tbl
                    .entry(tbl.to_string())
                    .or_default()
                    .push((is_test, formatted));
            } else {
                readers_by_tbl
                    .entry(tbl.to_string())
                    .or_default()
                    .push((is_test, formatted));
            }
        }

        // Legacy readers: (t)-[ACCESSED_BY|QUERIED_BY]->(fn:Function)
        for row in &self.store.query_table_legacy_readers(&nids)?.rows {
            let tbl = val_str(&row[0]);
            let fn_name = val_str(&row[1]);
            let owner = val_str(&row[2]);
            let path = val_str(&row[3]);
            let line = val_i64(&row[4]);
            let fn_nid = val_i64(&row[5]);
            if fn_name.is_empty() {
                continue;
            }
            accessor_fn_to_tables
                .entry(fn_nid)
                .or_default()
                .push(tbl.to_string());
            let formatted = format_accessor(fn_name, owner, "", path, line);
            let is_test = is_test_location(path, "");
            readers_by_tbl
                .entry(tbl.to_string())
                .or_default()
                .push((is_test, formatted));
        }

        // Query nodes: (q:Query)-[WRITES_TO|READS_FROM]->(t)
        self.collect_lineage_query_nodes(
            &nids,
            writes_to,
            &mut accessor_fn_to_tables,
            &mut writers_by_tbl,
            &mut readers_by_tbl,
            &mut queries_by_tbl,
        )?;

        // Upstream 1-hop callers of accessor functions
        self.collect_lineage_upstream_callers(&accessor_fn_to_tables, &mut callers_by_tbl)?;

        // Foreign key references out & in
        for row in &self.store.query_table_foreign_keys(&nids, true)?.rows {
            let tbl = val_str(&row[0]);
            let parent = val_str(&row[1]);
            if !parent.is_empty() {
                fk_out_by_tbl
                    .entry(tbl.to_string())
                    .or_default()
                    .insert(parent.to_string());
            }
        }

        for row in &self.store.query_table_foreign_keys(&nids, false)?.rows {
            let tbl = val_str(&row[0]);
            let child = val_str(&row[1]);
            if !child.is_empty() {
                fk_in_by_tbl
                    .entry(tbl.to_string())
                    .or_default()
                    .insert(child.to_string());
            }
        }

        // Build deterministic table summaries
        let mut table_names: Vec<String> = matched_tables
            .into_iter()
            .map(|(_, name)| name)
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect();
        table_names.sort();

        let table_meta = self.load_table_schema_meta(&table_names);

        let mut tables = Vec::with_capacity(table_names.len());
        for tbl in table_names {
            let (writers_count, writers) =
                dedup_and_cap(writers_by_tbl.remove(&tbl).unwrap_or_default(), MAX_ACCESSORS);
            let (readers_count, readers) =
                dedup_and_cap(readers_by_tbl.remove(&tbl).unwrap_or_default(), MAX_ACCESSORS);
            let (upstream_callers_count, upstream_callers) = dedup_and_cap(
                callers_by_tbl.remove(&tbl).unwrap_or_default(),
                MAX_UPSTREAM_CALLERS,
            );

            let mut queries_dedup = Vec::new();
            let mut seen_q = FxHashSet::default();
            for q in queries_by_tbl.remove(&tbl).unwrap_or_default() {
                if seen_q.insert((q.name.clone(), q.file_path.clone(), q.sql.clone())) {
                    queries_dedup.push(q);
                    if queries_dedup.len() >= MAX_QUERIES {
                        break;
                    }
                }
            }

            let (sub_kind, columns) = table_meta
                .get(&tbl)
                .cloned()
                .unwrap_or_default();

            tables.push(TableLineageEntry {
                table_name: tbl.clone(),
                entities: entities_by_tbl
                    .remove(&tbl)
                    .map(|s| s.into_iter().collect())
                    .unwrap_or_default(),
                writers_count,
                writers,
                readers_count,
                readers,
                upstream_callers_count,
                upstream_callers,
                queries: queries_dedup,
                references_tables: fk_out_by_tbl
                    .remove(&tbl)
                    .map(|s| s.into_iter().collect())
                    .unwrap_or_default(),
                referenced_by_tables: fk_in_by_tbl
                    .remove(&tbl)
                    .map(|s| s.into_iter().collect())
                    .unwrap_or_default(),
                sub_kind,
                columns,
            });
        }

        Ok(DataLineageReport {
            query: trimmed.to_string(),
            tables_matched: tables.len(),
            tables,
        })
    }

    #[allow(clippy::too_many_arguments)]
    fn collect_lineage_query_nodes(
        &self,
        nids: &[i64],
        writes_to: i32,
        accessor_fn_to_tables: &mut FxHashMap<i64, Vec<String>>,
        writers_by_tbl: &mut FxHashMap<String, Vec<(bool, String)>>,
        readers_by_tbl: &mut FxHashMap<String, Vec<(bool, String)>>,
        queries_by_tbl: &mut FxHashMap<String, Vec<LineageQueryEntry>>,
    ) -> Result<()> {
        let mut seen_standalone_sql: FxHashSet<(String, String, String)> = FxHashSet::default();
        for row in &self.store.query_table_query_nodes(nids)?.rows {
            let tbl = val_str(&row[0]);
            let rkind = val_i64(&row[1]) as i32;
            let qname = val_str(&row[2]);
            let qtext_raw = val_str(&row[3]);
            let qpath = val_str(&row[4]);
            let qline = val_i64(&row[5]);
            let fn_name = val_str(&row[6]);
            let owner = val_str(&row[7]);
            let fn_nid = val_i64(&row[8]);

            if fn_nid > 0 {
                accessor_fn_to_tables
                    .entry(fn_nid)
                    .or_default()
                    .push(tbl.to_string());
            }

            // Deduplicate repetitive standalone SQL statements (e.g. 100+ seed `INSERT Query`
            // rows in `import.sql` / `initialize-tables.sql`) to one entry per `(table, op, file)`
            // so application code writers/readers are never drowned out.
            if fn_name.is_empty()
                && !seen_standalone_sql.insert((
                    tbl.to_string(),
                    qname.to_string(),
                    qpath.to_string(),
                ))
            {
                continue;
            }

            let acc_name = if !fn_name.is_empty() { fn_name } else { qname };
            if !acc_name.is_empty() {
                let is_writer = rkind == writes_to;
                let op_label = if is_writer { "WRITE" } else { "" };
                let formatted = format_accessor(acc_name, owner, op_label, qpath, qline);
                let is_test = is_test_location(qpath, "");
                let bucket = if is_writer {
                    writers_by_tbl.entry(tbl.to_string()).or_default()
                } else {
                    readers_by_tbl.entry(tbl.to_string()).or_default()
                };
                bucket.push((is_test, formatted));
            }

            let clean_sql = collapse_whitespace_truncate(qtext_raw, MAX_SQL_LEN);
            if !clean_sql.is_empty() || !qname.is_empty() {
                queries_by_tbl
                    .entry(tbl.to_string())
                    .or_default()
                    .push(LineageQueryEntry {
                        name: qname.to_string(),
                        file_path: format_location(qpath, qline),
                        sql: clean_sql,
                    });
            }
        }
        Ok(())
    }

    fn collect_lineage_upstream_callers(
        &self,
        accessor_fn_to_tables: &FxHashMap<i64, Vec<String>>,
        callers_by_tbl: &mut FxHashMap<String, Vec<(bool, String)>>,
    ) -> Result<()> {
        if accessor_fn_to_tables.is_empty() {
            return Ok(());
        }
        let fn_nids: Vec<i64> = accessor_fn_to_tables.keys().copied().take(100).collect();
        for row in &self.store.query_upstream_function_callers(&fn_nids, 200)?.rows {
            let target_fn_nid = val_i64(&row[0]);
            let cname = val_str(&row[1]);
            let owner = val_str(&row[2]);
            let cpath = val_str(&row[3]);
            let cline = val_i64(&row[4]);
            if cname.is_empty() {
                continue;
            }
            if let Some(tables) = accessor_fn_to_tables.get(&target_fn_nid) {
                let formatted = format_accessor(cname, owner, "", cpath, cline);
                let is_test = is_test_location(cpath, "");
                for tbl in tables {
                    callers_by_tbl
                        .entry(tbl.clone())
                        .or_default()
                        .push((is_test, formatted.clone()));
                }
            }
        }
        Ok(())
    }

    fn load_table_schema_meta(
        &self,
        table_names: &[String],
    ) -> FxHashMap<String, (String, String)> {
        let mut out = FxHashMap::default();
        if table_names.is_empty() {
            return out;
        }
        let in_list = build_cypher_in_list(table_names.iter().map(String::as_str));
        let q = format!(
            "MATCH (t:Table) WHERE t.name IN [{in_list}] \
             RETURN t.name, coalesce(t.sub_kind, ''), t.columns"
        );
        let Ok(res) = self.store.execute_cypher(&q, &BTreeMap::new()) else {
            return out;
        };
        for row in &res.rows {
            let name = val_str(&row[0]);
            if name.is_empty() {
                continue;
            }
            let sub_kind = val_str(&row[1]).to_owned();
            let columns = match row.get(2) {
                Some(Value::String(s)) => s.clone(),
                Some(v @ (Value::Array(_) | Value::Object(_))) => {
                    serde_json::to_string(v).unwrap_or_default()
                }
                _ => String::new(),
            };
            if !sub_kind.is_empty() || !columns.is_empty() {
                out.entry(name.to_owned()).or_insert((sub_kind, columns));
            }
        }
        out
    }
}

fn format_accessor(fn_name: &str, owner: &str, op: &str, path: &str, line: i64) -> String {
    let loc = format_location(path, line);
    let mut s = String::with_capacity(owner.len() + fn_name.len() + op.len() + loc.len() + 8);
    if !owner.is_empty() {
        s.push_str(owner);
        s.push('.');
    }
    s.push_str(fn_name);
    if !op.is_empty() {
        s.push_str(" [");
        s.push_str(op);
        s.push(']');
    }
    if !loc.is_empty() {
        s.push_str(" (");
        s.push_str(&loc);
        s.push(')');
    }
    s
}

fn dedup_and_cap(mut items: Vec<(bool, String)>, cap: usize) -> (usize, Vec<String>) {
    items.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
    let mut seen = FxHashSet::with_capacity_and_hasher(items.len(), Default::default());
    let mut unique: Vec<String> = Vec::with_capacity(items.len());
    for (_, label) in items {
        if seen.insert(label.clone()) {
            unique.push(label);
        }
    }
    let total = unique.len();
    unique.truncate(cap);
    (total, unique)
}

fn collapse_whitespace_truncate(raw: &str, max_len: usize) -> String {
    let mut out = String::with_capacity(raw.len().min(max_len + 3));
    let mut prev_ws = false;
    for ch in raw.trim().chars() {
        if ch == '\r' || ch == '\n' || ch == '\t' || ch == ' ' {
            if !prev_ws {
                out.push(' ');
                prev_ws = true;
            }
        } else {
            out.push(ch);
            prev_ws = false;
        }
        if out.len() >= max_len {
            out.push_str("...");
            break;
        }
    }
    out
}
