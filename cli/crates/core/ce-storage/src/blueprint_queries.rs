//! Typed graph snapshot queries on [`GraphStore`] for `ce-blueprint` (`Extract` & `Verify`),
//! keeping all SQLite `nodes`/`edges` schema and `json_extract` details encapsulated in `ce-storage`.

use std::collections::BTreeMap;

use ce_ontology::{NodeKind, RelationshipKind};
use serde_json::Value;

use crate::error::Result;
use crate::store::GraphStore;

#[derive(Debug, Clone, Default)]
pub struct BlueprintGraphSnapshot {
    pub workspace_name: String,
    pub total_nodes: usize,
    pub total_edges: usize,
    pub total_files: usize,
    pub languages: Vec<String>,
    pub projects: Vec<RawProjectRow>,
    pub project_deps: Vec<(String, String)>,
    pub endpoints: Vec<RawEndpointRow>,
    pub entry_points: Vec<RawEntryPointRow>,
    pub data_nodes: Vec<RawDataNodeRow>,
    pub external_services: Vec<String>,
    pub symbols: Vec<RawSymbolRow>,
}

#[derive(Debug, Clone)]
pub struct RawProjectRow {
    pub id: String,
    pub name: String,
    pub role: String,
    pub language: String,
    pub path: String,
}

#[derive(Debug, Clone)]
pub struct RawEndpointRow {
    pub nid: i64,
    pub name: String,
    pub method: String,
    pub route: String,
    pub file_path: String,
    pub handler_name: Option<String>,
    pub tables: Vec<String>,
    pub topics: Vec<String>,
    pub external_services: Vec<String>,
}

#[derive(Debug, Clone)]
pub struct RawEntryPointRow {
    pub name: String,
    pub kind_label: String,
    pub file_path: String,
}

#[derive(Debug, Clone)]
pub struct RawDataNodeRow {
    pub name: String,
    pub kind: NodeKind,
    pub writers: usize,
    pub readers: usize,
}

#[derive(Debug, Clone)]
pub struct RawSymbolRow {
    pub nid: i64,
    pub id: String,
    pub name: String,
    pub kind: NodeKind,
    pub file_path: String,
    pub visibility: String,
    pub complexity: u32,
    pub parameter_names: Vec<String>,
    pub call_out_count: usize,
    pub fan_in_count: usize,
    pub fan_out_count: usize,
    pub caller_files: Vec<String>,
    pub callee_files: Vec<String>,
}

fn val_str(v: Option<&Value>) -> String {
    v.and_then(Value::as_str).unwrap_or("").to_owned()
}

fn val_i64(v: Option<&Value>) -> i64 {
    v.and_then(Value::as_i64).unwrap_or(0)
}

impl GraphStore {
    /// Extracts a typed [`BlueprintGraphSnapshot`] for service blueprint generation & parity verification.
    pub fn query_blueprint_snapshot(&self) -> Result<BlueprintGraphSnapshot> {
        let empty = BTreeMap::new();
        let mut snap = BlueprintGraphSnapshot::default();

        // 1. Totals & workspace name
        let meta_res = self.query_workspace_meta()?;
        if let Some(row) = meta_res.rows.first() {
            snap.workspace_name = val_str(row.first());
        }
        let cnt_res = self.execute_sql(
            &format!(
                "SELECT \
                    (SELECT COUNT(*) FROM nodes), \
                    (SELECT COUNT(*) FROM edges), \
                    (SELECT COUNT(*) FROM nodes WHERE kind = {})",
                NodeKind::File.id()
            ),
            &empty,
        )?;
        if let Some(row) = cnt_res.rows.first() {
            snap.total_nodes = val_i64(row.first()).max(0) as usize;
            snap.total_edges = val_i64(row.get(1)).max(0) as usize;
            snap.total_files = val_i64(row.get(2)).max(0) as usize;
        }

        // Distinct languages on File nodes
        let lang_sql = format!(
            "SELECT DISTINCT COALESCE(json_extract(properties, '$.language'), '') AS lang \
             FROM nodes WHERE kind = {} AND lang != '' ORDER BY lang",
            NodeKind::File.id()
        );
        for row in self.execute_sql(&lang_sql, &empty)?.rows {
            let l = val_str(row.first());
            if !l.is_empty() {
                snap.languages.push(l);
            }
        }

        // 2. Projects / Workload modules
        let proj_sql = format!(
            "SELECT id, COALESCE(name, ''), kind, \
                    COALESCE(json_extract(properties, '$.language'), ''), \
                    COALESCE(path, COALESCE(file_path, '')) \
             FROM nodes \
             WHERE kind IN ({}, {}, {}, {}, {}, {}, {}, {}) \
             ORDER BY path, name",
            NodeKind::Project.id(),
            NodeKind::Service.id(),
            NodeKind::App.id(),
            NodeKind::Worker.id(),
            NodeKind::CliTool.id(),
            NodeKind::Library.id(),
            NodeKind::SharedLibrary.id(),
            NodeKind::TestSuite.id(),
        );
        for row in self.execute_sql(&proj_sql, &empty)?.rows {
            let kind_id = val_i64(row.get(2)) as i32;
            let nk = NodeKind::from_id(kind_id).unwrap_or(NodeKind::Project);
            // Skip duplicate Project node when workload node exists at same path; handled in ce-blueprint
            snap.projects.push(RawProjectRow {
                id: val_str(row.first()),
                name: val_str(row.get(1)),
                role: nk.label().to_owned(),
                language: val_str(row.get(3)),
                path: val_str(row.get(4)),
            });
        }

        // Inter-project DependsOn edges
        let dep_sql = format!(
            "SELECT COALESCE(s.name, ''), COALESCE(t.name, '') \
             FROM edges e \
             JOIN nodes s ON s.nid = e.from_id \
             JOIN nodes t ON t.nid = e.to_id \
             WHERE e.kind = {} \
               AND s.kind IN ({}, {}, {}, {}, {}, {}, {}) \
               AND t.kind IN ({}, {}, {}, {}, {}, {}, {}) \
               AND s.name != t.name",
            RelationshipKind::DependsOn.id(),
            NodeKind::Project.id(),
            NodeKind::Service.id(),
            NodeKind::App.id(),
            NodeKind::Worker.id(),
            NodeKind::CliTool.id(),
            NodeKind::Library.id(),
            NodeKind::SharedLibrary.id(),
            NodeKind::Project.id(),
            NodeKind::Service.id(),
            NodeKind::App.id(),
            NodeKind::Worker.id(),
            NodeKind::CliTool.id(),
            NodeKind::Library.id(),
            NodeKind::SharedLibrary.id(),
        );
        for row in self.execute_sql(&dep_sql, &empty)?.rows {
            let a = val_str(row.first());
            let b = val_str(row.get(1));
            if !a.is_empty() && !b.is_empty() {
                snap.project_deps.push((a, b));
            }
        }

        // 3. Endpoints + handler + 1..3 hop downstream Tables / Topics / ExternalServices
        let ep_fp = ce_ontology::node_file_path_sql("ep");
        let ep_sql = format!(
            "SELECT ep.nid, COALESCE(ep.name, ''), \
                    COALESCE(json_extract(ep.properties, '$.http_method'), COALESCE(json_extract(ep.properties, '$.httpMethod'), 'ANY')), \
                    COALESCE(json_extract(ep.properties, '$.route'), COALESCE(ep.path, '')), \
                    COALESCE({ep_fp}, ''), \
                    (SELECT h.name FROM edges eh JOIN nodes h ON h.nid = eh.from_id \
                     WHERE eh.to_id = ep.nid AND eh.kind IN ({}, {}) LIMIT 1) \
             FROM nodes ep WHERE ep.kind = {} ORDER BY ep.name",
            RelationshipKind::Exposes.id(),
            RelationshipKind::ExposesEndpoint.id(),
            NodeKind::Endpoint.id(),
        );
        for row in self.execute_sql(&ep_sql, &empty)?.rows {
            let ep_nid = val_i64(row.first());
            let name = val_str(row.get(1));
            let mut method = val_str(row.get(2));
            let mut route = val_str(row.get(3));
            if route.is_empty()
                && let Some((m, r)) = name.split_once(' ')
            {
                method = m.to_owned();
                route = r.to_owned();
            }
            let handler_raw = val_str(row.get(5));

            // 1..3 hop downstream targets from handlers exposing this endpoint
            let ds_sql = format!(
                "WITH RECURSIVE reach(nid, depth) AS ( \
                    SELECT eh.from_id, 0 FROM edges eh WHERE eh.to_id = {ep_nid} \
                    UNION \
                    SELECT e.to_id, r.depth + 1 FROM reach r JOIN edges e ON e.from_id = r.nid \
                    WHERE r.depth < 3 AND e.kind IN ({}, {}, {}, {}, {}, {}, {}, {}) \
                 ) \
                 SELECT DISTINCT n.kind, COALESCE(n.name, '') \
                 FROM reach r JOIN nodes n ON n.nid = r.nid \
                 WHERE n.kind IN ({}, {}, {})",
                RelationshipKind::Calls.id(),
                RelationshipKind::WritesTo.id(),
                RelationshipKind::ReadsFrom.id(),
                RelationshipKind::QueriesDb.id(),
                RelationshipKind::AccessesTable.id(),
                RelationshipKind::Produces.id(),
                RelationshipKind::PublishesTo.id(),
                RelationshipKind::ServiceCall.id(),
                NodeKind::Table.id(),
                NodeKind::Topic.id(),
                NodeKind::ExternalService.id(),
            );
            let mut tables = Vec::new();
            let mut topics = Vec::new();
            let mut ext_svcs = Vec::new();
            for drow in self.execute_sql(&ds_sql, &empty)?.rows {
                let dkind = val_i64(drow.first()) as i32;
                let dname = val_str(drow.get(1));
                if dname.is_empty() {
                    continue;
                }
                if dkind == NodeKind::Table.id() {
                    tables.push(dname);
                } else if dkind == NodeKind::Topic.id() {
                    topics.push(dname);
                } else if dkind == NodeKind::ExternalService.id() {
                    ext_svcs.push(dname);
                }
            }

            snap.endpoints.push(RawEndpointRow {
                nid: ep_nid,
                name,
                method,
                route,
                file_path: val_str(row.get(4)),
                handler_name: (!handler_raw.is_empty()).then_some(handler_raw),
                tables,
                topics,
                external_services: ext_svcs,
            });
        }

        // 4. EntryPoints
        let entry_fp = ce_ontology::node_file_path_sql("ep");
        let entry_sql = format!(
            "SELECT COALESCE(ep.name, ''), \
                    COALESCE(json_extract(ep.properties, '$.kind'), 'entrypoint'), \
                    COALESCE({entry_fp}, '') \
             FROM nodes ep WHERE ep.kind = {} ORDER BY ep.name",
            NodeKind::EntryPoint.id()
        );
        for row in self.execute_sql(&entry_sql, &empty)?.rows {
            snap.entry_points.push(RawEntryPointRow {
                name: val_str(row.first()),
                kind_label: val_str(row.get(1)),
                file_path: val_str(row.get(2)),
            });
        }

        // 5. Tables, Topics, Databases & ExternalServices
        let data_sql = format!(
            "SELECT n.kind, COALESCE(n.name, ''), \
                    (SELECT COUNT(*) FROM edges w WHERE w.to_id = n.nid AND w.kind IN ({}, {}, {})), \
                    (SELECT COUNT(*) FROM edges r WHERE r.to_id = n.nid AND r.kind IN ({}, {}, {}, {}, {})) \
             FROM nodes n WHERE n.kind IN ({}, {}, {}) ORDER BY n.kind, n.name",
            RelationshipKind::WritesTo.id(),
            RelationshipKind::Produces.id(),
            RelationshipKind::PublishesTo.id(),
            RelationshipKind::ReadsFrom.id(),
            RelationshipKind::QueriesDb.id(),
            RelationshipKind::AccessesTable.id(),
            RelationshipKind::Consumes.id(),
            RelationshipKind::SubscribesTo.id(),
            NodeKind::Table.id(),
            NodeKind::Topic.id(),
            NodeKind::Database.id(),
        );
        for row in self.execute_sql(&data_sql, &empty)?.rows {
            let k = NodeKind::from_id(val_i64(row.first()) as i32).unwrap_or(NodeKind::Table);
            let name = val_str(row.get(1));
            if !name.is_empty() {
                snap.data_nodes.push(RawDataNodeRow {
                    name,
                    kind: k,
                    writers: val_i64(row.get(2)).max(0) as usize,
                    readers: val_i64(row.get(3)).max(0) as usize,
                });
            }
        }

        let es_sql = format!(
            "SELECT DISTINCT COALESCE(name, '') FROM nodes WHERE kind = {} AND name != '' ORDER BY name",
            NodeKind::ExternalService.id()
        );
        for row in self.execute_sql(&es_sql, &empty)?.rows {
            let s = val_str(row.first());
            if !s.is_empty() {
                snap.external_services.push(s);
            }
        }

        // 6. Types & Functions (non-test) with complexity, parameter names, call_out, fan_in, fan_out
        let sym_fp = ce_ontology::node_file_path_sql("n");
        let sym_sql = format!(
            "SELECT n.nid, n.id, COALESCE(n.name, ''), n.kind, COALESCE({sym_fp}, '') AS fp, \
                    COALESCE(ce_enum_decode('Visibility', json_extract(n.properties, '$.visibility')), 'public'), \
                    COALESCE(CAST(json_extract(n.properties, '$.cyclomatic_complexity') AS INTEGER), 1), \
                    (CASE WHEN n.kind IN ({test_k}, {test_suite_k}) \
                            OR COALESCE(CAST(json_extract(n.properties, '$.is_test') AS INTEGER), 0) != 0 \
                            OR EXISTS (SELECT 1 FROM edges ed JOIN nodes f ON f.nid = ed.to_id \
                                       WHERE ed.from_id = n.nid AND ed.kind = {decl_in} AND f.kind = {file_k} \
                                         AND COALESCE(CAST(json_extract(f.properties, '$.is_test') AS INTEGER), 0) != 0) \
                          THEN 1 ELSE 0 END), \
                    (SELECT COUNT(*) FROM edges ec WHERE ec.from_id = n.nid AND ec.kind = {calls}), \
                    (SELECT COUNT(*) FROM edges ei WHERE ei.to_id = n.nid AND ei.kind IN ({calls}, {deps}, {inh}, {uses})), \
                    (SELECT COUNT(*) FROM edges eo WHERE eo.from_id = n.nid AND eo.kind IN ({calls}, {deps}, {inh}, {uses})) \
             FROM nodes n \
             WHERE n.kind IN ({ty}, {fn_k}) \
             ORDER BY fp, n.name",
            calls = RelationshipKind::Calls.id(),
            deps = RelationshipKind::DependsOn.id(),
            inh = RelationshipKind::InheritsFrom.id(),
            uses = RelationshipKind::UsesType.id(),
            decl_in = RelationshipKind::DeclaredIn.id(),
            file_k = NodeKind::File.id(),
            test_k = NodeKind::Test.id(),
            test_suite_k = NodeKind::TestSuite.id(),
            ty = NodeKind::Type.id(),
            fn_k = NodeKind::Function.id(),
        );

        // Preload parameter names grouped by parent function nid
        let param_sql = format!(
            "SELECT e.from_id, COALESCE(p.name, '') \
             FROM edges e JOIN nodes p ON p.nid = e.to_id \
             WHERE p.kind = {} AND e.kind IN ({}, {}) \
             ORDER BY e.from_id, p.nid",
            NodeKind::Parameter.id(),
            RelationshipKind::HasParameter.id(),
            RelationshipKind::Contains.id(),
        );
        let mut params_by_fn: BTreeMap<i64, Vec<String>> = BTreeMap::new();
        for prow in self.execute_sql(&param_sql, &empty)?.rows {
            let fn_nid = val_i64(prow.first());
            let pname = val_str(prow.get(1));
            if !pname.is_empty() {
                params_by_fn.entry(fn_nid).or_default().push(pname);
            }
        }

        // Preload cross-file caller/callee links for spine hub detection
        let s_fp = ce_ontology::node_file_path_sql("s");
        let t_fp = ce_ontology::node_file_path_sql("t");
        let cross_sql = format!(
            "SELECT e.from_id, e.to_id, COALESCE({s_fp}, ''), COALESCE({t_fp}, '') \
             FROM edges e \
             JOIN nodes s ON s.nid = e.from_id \
             JOIN nodes t ON t.nid = e.to_id \
             WHERE e.kind IN ({}, {}, {}, {}) \
               AND s.kind IN ({}, {}, {}) \
               AND t.kind IN ({}, {}, {})",
            RelationshipKind::Calls.id(),
            RelationshipKind::DependsOn.id(),
            RelationshipKind::InheritsFrom.id(),
            RelationshipKind::UsesType.id(),
            NodeKind::Type.id(),
            NodeKind::Function.id(),
            NodeKind::File.id(),
            NodeKind::Type.id(),
            NodeKind::Function.id(),
            NodeKind::File.id(),
        );
        let mut callers_by_nid: BTreeMap<i64, Vec<String>> = BTreeMap::new();
        let mut callees_by_nid: BTreeMap<i64, Vec<String>> = BTreeMap::new();
        for crow in self.execute_sql(&cross_sql, &empty)?.rows {
            let from_nid = val_i64(crow.first());
            let to_nid = val_i64(crow.get(1));
            let s_fp = val_str(crow.get(2));
            let t_fp = val_str(crow.get(3));
            if !s_fp.is_empty() {
                callers_by_nid.entry(to_nid).or_default().push(s_fp);
            }
            if !t_fp.is_empty() {
                callees_by_nid.entry(from_nid).or_default().push(t_fp);
            }
        }

        for row in self.execute_sql(&sym_sql, &empty)?.rows {
            let is_test_flag = val_i64(row.get(7)) != 0;
            if is_test_flag {
                continue;
            }
            let fp = val_str(row.get(4));
            let nid = val_i64(row.first());
            let k = NodeKind::from_id(val_i64(row.get(3)) as i32).unwrap_or(NodeKind::Function);
            snap.symbols.push(RawSymbolRow {
                nid,
                id: val_str(row.get(1)),
                name: val_str(row.get(2)),
                kind: k,
                file_path: fp,
                visibility: val_str(row.get(5)),
                complexity: val_i64(row.get(6)).max(1) as u32,
                parameter_names: params_by_fn.remove(&nid).unwrap_or_default(),
                call_out_count: val_i64(row.get(8)).max(0) as usize,
                fan_in_count: val_i64(row.get(9)).max(0) as usize,
                fan_out_count: val_i64(row.get(10)).max(0) as usize,
                caller_files: callers_by_nid.remove(&nid).unwrap_or_default(),
                callee_files: callees_by_nid.remove(&nid).unwrap_or_default(),
            });
        }

        Ok(snap)
    }
}
