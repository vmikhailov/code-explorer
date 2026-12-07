//! `/api/ontology*` and `/api/catalog/*` DTO builders matching C# `CodeExplorer.Server`
//! and `vscode-extension` (`OntologyExplorerView`, `CodeExplorerTreeDataProvider`).

use crate::routes::ServerContext;
use ce_analysis::AnalysisService;
use ce_ontology::{
    NodeKind, RelationshipKind, WORKLOAD_CONCRETE_KINDS, decode_node_kind, node_kinds_in_sql,
    rel_kinds_in_sql,
};
use serde_json::{Map, Value, json};
use std::collections::{BTreeMap, HashMap};
use std::sync::OnceLock;

const BUNDLED_ONTOLOGY_JSON: &str = include_str!("ontology_schema.json");

fn cached_ontology_schema() -> &'static Value {
    static SCHEMA: OnceLock<Value> = OnceLock::new();
    SCHEMA.get_or_init(|| serde_json::from_str(BUNDLED_ONTOLOGY_JSON).unwrap_or_else(|_| json!({})))
}

/// `GET /api/ontology`: `{ schema, workspace: { totalNodes, totalEdges, nodeCounts, relationshipCounts } }`.
pub fn build_ontology_schema_response(ctx: &ServerContext) -> Result<Value, String> {
    let store = ctx.open_store()?;
    let (total_nodes, total_edges) = store.get_graph_counts().unwrap_or((0, 0));
    let tax = store.get_taxonomy().map_err(|e| e.to_string())?;

    let mut node_counts = Map::new();
    for nk in tax.node_kinds {
        node_counts.insert(nk.kind, json!(nk.count));
    }
    let mut rel_counts = Map::new();
    for rk in tax.relationship_kinds {
        rel_counts.insert(rk.kind, json!(rk.count));
    }
    let observed_triples: Vec<Value> = tax
        .triples
        .into_iter()
        .map(|t| {
            json!({
                "fromKind": t.from_kind,
                "rel": t.relationship,
                "toKind": t.to_kind,
                "count": t.count
            })
        })
        .collect();

    Ok(json!({
        "schema": cached_ontology_schema(),
        "workspace": {
            "totalNodes": total_nodes,
            "totalEdges": total_edges,
            "nodeCounts": node_counts,
            "relationshipCounts": rel_counts,
            "observedTriples": observed_triples
        }
    }))
}

type LayerCategoryDef = (&'static str, &'static str, &'static str);
type LayerDef = (
    i32,
    &'static str,
    &'static str,
    &'static str,
    &'static str,
    &'static [LayerCategoryDef],
);

const LAYER_1_CATS: &[LayerCategoryDef] = &[
    ("File", "Files", "file-code"),
    ("Folder", "Folders", "folder"),
    ("GitSettings", "Git Settings", "git-commit"),
    ("ScanIssue", "Scan Issues", "warning"),
];
const LAYER_2_CATS: &[LayerCategoryDef] = &[
    ("Project", "Projects", "project"),
    ("Package", "Packages & Dependencies", "package"),
    ("EntryPoint", "Entry Points", "play"),
];
const LAYER_3_CATS: &[LayerCategoryDef] = &[
    ("Type", "Types (Classes, Interfaces)", "symbol-class"),
    ("Function", "Functions & Methods", "symbol-method"),
    ("Member", "Members & Fields", "symbol-field"),
    ("Parameter", "Parameters", "symbol-parameter"),
    ("Scope", "Scopes & Catch Blocks", "symbol-namespace"),
    ("CallArgument", "Call Arguments", "symbol-variable"),
    ("CallLiteral", "Call Literals", "symbol-constant"),
];
const LAYER_4_CATS: &[LayerCategoryDef] = &[
    ("Service", "Services & Workloads", "server"),
    ("Library", "Shared Libraries", "library"),
    ("Endpoint", "API Endpoints", "radio-tower"),
    ("Database", "Databases", "database"),
    ("Table", "Tables", "table"),
    ("Query", "SQL Queries", "search"),
    ("Topic", "Topics & Queues", "mail"),
    ("ExternalService", "External Services", "cloud"),
    ("Job", "Background Jobs", "watch"),
    ("Policy", "Authz Policies", "shield"),
    ("Cache", "Caches", "flame"),
    ("Transaction", "Transactions", "sync"),
    ("Message", "CQRS Messages", "comment"),
];
const LAYER_5_CATS: &[LayerCategoryDef] = &[
    ("DbSchema", "Database Schemas", "layers"),
    ("DataSet", "Data Sets", "archive"),
];

const ONTOLOGY_LAYERS: &[LayerDef] = &[
    (
        1,
        "File Structure",
        "Layer 1: File Structure",
        "Files, Folders, and Git configuration",
        "folder-library",
        LAYER_1_CATS,
    ),
    (
        2,
        "Project Structure",
        "Layer 2: Project Structure",
        "Logical compilation scopes, projects, and external packages",
        "project",
        LAYER_2_CATS,
    ),
    (
        3,
        "Syntax Structure",
        "Layer 3: Syntax Structure",
        "Abstract Syntax Tree declarations (Types, Methods, Fields, Variables)",
        "symbol-structure",
        LAYER_3_CATS,
    ),
    (
        4,
        "Semantic Structure",
        "Layer 4: Semantic Structure",
        "Services, API Endpoints, Databases, Tables, Topics, and Cloud APIs",
        "server-process",
        LAYER_4_CATS,
    ),
    (
        5,
        "Logical Structure",
        "Layer 5: Logical Structure",
        "Cross-service schemas, datasets, and global lineage",
        "globe",
        LAYER_5_CATS,
    ),
];

/// `GET /api/ontology/layers` and WS `GET_ONTOLOGY_LAYERS`.
pub fn build_ontology_layers_dto(ctx: &ServerContext) -> Value {
    let (total_nodes, total_edges, counts): (u64, u64, HashMap<String, u64>) = ctx
        .open_store()
        .ok()
        .map(|s| {
            let (n, e) = s.get_graph_counts().unwrap_or((0, 0));
            let m = s
                .get_taxonomy()
                .ok()
                .map(|tax| tax.node_kinds.into_iter().map(|nk| (nk.kind, nk.count)).collect())
                .unwrap_or_default();
            (n, e, m)
        })
        .unwrap_or_default();

    let layers: Vec<Value> = ONTOLOGY_LAYERS
        .iter()
        .map(|(lid, name, title, desc, icon, cats)| {
            let mut total = 0u64;
            let cat_vals: Vec<Value> = cats
                .iter()
                .map(|(kind, label, cicon)| {
                    let cnt = counts.get(*kind).copied().unwrap_or(0);
                    total += cnt;
                    json!({
                        "kind": kind,
                        "label": label,
                        "icon": cicon,
                        "count": cnt,
                        "layerId": lid
                    })
                })
                .collect();
            json!({
                "layerId": lid,
                "name": name,
                "title": title,
                "description": desc,
                "icon": icon,
                "totalCount": total,
                "categories": cat_vals
            })
        })
        .collect();

    json!({
        "layers": layers,
        "totalNodes": total_nodes,
        "totalEdges": total_edges
    })
}

/// `GET /api/ontology/bounded-contexts` and WS `GET_BOUNDED_CONTEXTS_REQUEST`.
pub fn build_bounded_contexts_dto(ctx: &ServerContext) -> Result<Value, String> {
    let store = ctx.open_store()?;
    let svc = AnalysisService::new(&store);
    let report = svc
        .partition_workspace_clusters(None, 1.0, 0.15, None)
        .map_err(|e| e.to_string())?;
    let domains_cfg = crate::mutations::load_domains_config(&ctx.workspace_root);
    let overrides = domains_cfg.get("overrides").and_then(Value::as_object);
    let empty = BTreeMap::new();

    let ep_rows = store
        .execute_sql(
            &format!(
                "SELECT name, coalesce(file_path, path, '') FROM nodes WHERE kind = {} LIMIT 500;",
                NodeKind::Endpoint.id()
            ),
            &empty,
        )
        .map(|r| r.rows)
        .unwrap_or_default();
    let type_rows = store
        .execute_sql(
            &format!(
                "SELECT name, coalesce(file_path, path, '') FROM nodes WHERE kind = {} LIMIT 500;",
                NodeKind::Type.id()
            ),
            &empty,
        )
        .map(|r| r.rows)
        .unwrap_or_default();
    let file_rows = store
        .execute_sql(
            &format!(
                "SELECT coalesce(file_path, path, name, '') FROM nodes WHERE kind = {};",
                NodeKind::File.id()
            ),
            &empty,
        )
        .map(|r| r.rows)
        .unwrap_or_default();

    let mut domains: Vec<Value> = Vec::new();
    let mut contexts: Vec<Value> = Vec::new();

    for cl in &report.clusters {
        let dom_name = overrides
            .and_then(|ov| cl.members.iter().find_map(|m| ov.get(m).and_then(Value::as_str)))
            .unwrap_or(cl.name.as_str());
        let clean_slug: String = dom_name
            .chars()
            .filter(char::is_ascii_alphanumeric)
            .collect::<String>()
            .to_ascii_lowercase();
        let slug = if clean_slug.is_empty() {
            "core".to_owned()
        } else {
            clean_slug
        };
        let dom_id = format!("domain:{slug}");
        let ctx_id = format!("context:{slug}");
        let display = humanize_title(dom_name);

        let proj_names: Vec<String> = cl.members.clone();
        let roots: Vec<String> = cl
            .members
            .iter()
            .map(|m| m.replace('\\', "/").to_ascii_lowercase())
            .filter(|s| !s.is_empty())
            .collect();

        let file_count = file_rows
            .iter()
            .filter_map(|r| r.first().and_then(Value::as_str))
            .filter(|fp| {
                let fl = fp.to_ascii_lowercase();
                roots.is_empty() || roots.iter().any(|rt| fl.starts_with(rt))
            })
            .count()
            .max(1);

        let capabilities: Vec<String> = ep_rows
            .iter()
            .filter(|r| {
                let fl = r.get(1).and_then(Value::as_str).unwrap_or("").to_ascii_lowercase();
                roots.is_empty() || roots.iter().any(|rt| fl.starts_with(rt))
            })
            .filter_map(|r| r.first().and_then(Value::as_str).map(str::to_owned))
            .take(15)
            .collect();

        let entities: Vec<String> = type_rows
            .iter()
            .filter(|r| {
                let fl = r.get(1).and_then(Value::as_str).unwrap_or("").to_ascii_lowercase();
                roots.is_empty() || roots.iter().any(|rt| fl.starts_with(rt))
            })
            .filter_map(|r| r.first().and_then(Value::as_str).map(str::to_owned))
            .take(15)
            .collect();

        domains.push(json!({
            "id": dom_id,
            "name": dom_name,
            "displayName": display,
            "domainType": "Core",
            "description": format!("Domain encompassing {display} capabilities and bounded contexts."),
            "icon": "📦",
            "boundedContextIds": [ctx_id],
            "totalFiles": file_count,
            "totalEntities": entities.len()
        }));

        contexts.push(json!({
            "id": ctx_id,
            "name": dom_name,
            "displayName": proj_names.first().cloned().unwrap_or_else(|| display.clone()),
            "domainId": dom_id,
            "domainName": display,
            "domainType": "Core",
            "summary": format!("Bounded context for {} (Domain: {}).", proj_names.join(", "), display),
            "fileCount": file_count,
            "pureDomainCount": 0,
            "purityPercentage": 0,
            "layers": {},
            "patterns": {},
            "operations": {},
            "targetEntities": entities,
            "capabilities": capabilities,
            "emittedEvents": [],
            "handledEvents": [],
            "projects": proj_names,
            "files": [],
            "bgColor": "#4f46e5",
            "borderColor": "#4338ca",
            "size": 81
        }));
    }

    let interactions: Vec<Value> = report
        .boundary_edges
        .iter()
        .map(|e| {
            json!({
                "sourceContextId": format!("context:{}", e.from_cluster.to_ascii_lowercase()),
                "targetContextId": format!("context:{}", e.to_cluster.to_ascii_lowercase()),
                "relationship": "DEPENDS_ON",
                "weight": e.weight
            })
        })
        .collect();

    Ok(json!({
        "hasIntents": false,
        "domains": domains,
        "contexts": contexts,
        "interactions": interactions,
        "totalIntents": 0,
        "totalPureDomains": 0
    }))
}

/// `GET /api/ontology/services`: returns `Vec<ServiceSummaryDto>`.
pub fn build_ontology_services_list(ctx: &ServerContext) -> Result<Value, String> {
    let store = ctx.open_store()?;
    let empty = BTreeMap::new();
    let wk_sql = node_kinds_in_sql(WORKLOAD_CONCRETE_KINDS);
    let rows = store
        .execute_sql(
            &format!(
                "SELECT nid, id, kind, coalesce(name, id), coalesce(path, file_path, ''), json(properties) \
                 FROM nodes WHERE kind IN ({wk_sql}) ORDER BY lower(coalesce(name, id));"
            ),
            &empty,
        )
        .map_err(|e| e.to_string())?
        .rows;

    let mut out = Vec::with_capacity(rows.len());
    for row in rows {
        let nid = row.first().and_then(Value::as_i64).unwrap_or(0);
        let sid = row.get(1).and_then(Value::as_str).unwrap_or("").to_owned();
        let kind_id = row.get(2).and_then(Value::as_i64).unwrap_or(0) as i32;
        let kind_str = decode_node_kind(kind_id).unwrap_or("Service");
        let name = row.get(3).and_then(Value::as_str).unwrap_or("").to_owned();
        let path = row.get(4).and_then(Value::as_str).unwrap_or("");
        let props: Value = row
            .get(5)
            .and_then(Value::as_str)
            .and_then(|s| serde_json::from_str(s).ok())
            .unwrap_or_else(|| json!({}));

        let language = props
            .get("language")
            .or_else(|| props.get("project_type"))
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned();
        let framework = props
            .get("framework")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned();

        let (ep_cnt, db_cnt, top_cnt, svc_cnt, ext_cnt) =
            count_service_neighbors(&store, nid, path);

        out.push(json!({
            "serviceName": name.to_ascii_lowercase(),
            "serviceId": sid,
            "kind": kind_str,
            "primaryRole": kind_str,
            "secondaryRoles": [],
            "framework": framework,
            "language": language,
            "endpointCount": ep_cnt,
            "databaseCount": db_cnt,
            "topicCount": top_cnt,
            "serviceCount": svc_cnt,
            "externalCount": ext_cnt
        }));
    }
    Ok(Value::Array(out))
}

/// `GET /api/ontology/services/{serviceName}`: returns `ServiceCapabilitiesDto`.
pub fn build_service_capabilities_dto(
    ctx: &ServerContext,
    service_name: &str,
) -> Result<Value, String> {
    let store = ctx.open_store()?;
    let mut params = BTreeMap::new();
    params.insert("q".into(), json!(service_name.to_ascii_lowercase()));
    let wk_sql = node_kinds_in_sql(&[
        NodeKind::Service,
        NodeKind::App,
        NodeKind::Worker,
        NodeKind::CliTool,
        NodeKind::Project,
        NodeKind::Library,
    ]);
    let rows = store
        .execute_sql(
            &format!(
                "SELECT nid, id, kind, coalesce(name, id), coalesce(path, file_path, ''), json(properties) \
                 FROM nodes WHERE kind IN ({wk_sql}) \
                   AND (lower(name) = @q OR lower(id) = @q OR lower(id) LIKE '%' || @q) \
                 ORDER BY kind ASC LIMIT 1;"
            ),
            &params,
        )
        .map_err(|e| e.to_string())?
        .rows;

    let (nid, sid, kind_str, clean_name, svc_path, language) = if let Some(r) = rows.first() {
        let nid = r.first().and_then(Value::as_i64).unwrap_or(0);
        let sid = r.get(1).and_then(Value::as_str).unwrap_or("").to_owned();
        let kid = r.get(2).and_then(Value::as_i64).unwrap_or(0) as i32;
        let kstr = decode_node_kind(kid).unwrap_or("Service").to_owned();
        let nm = r.get(3).and_then(Value::as_str).unwrap_or(service_name).to_ascii_lowercase();
        let sp = r.get(4).and_then(Value::as_str).unwrap_or("").to_owned();
        let props: Value = r
            .get(5)
            .and_then(Value::as_str)
            .and_then(|s| serde_json::from_str(s).ok())
            .unwrap_or_else(|| json!({}));
        let lang = props
            .get("language")
            .or_else(|| props.get("project_type"))
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned();
        (nid, sid, kstr, nm, sp, lang)
    } else {
        (
            0,
            format!("workspace:s:{}", service_name.to_ascii_lowercase()),
            "Service".to_owned(),
            service_name.to_ascii_lowercase(),
            service_name.to_owned(),
            String::new(),
        )
    };

    let eps = query_service_group_items(&store, nid, &svc_path, &[NodeKind::Endpoint]);
    let svcs = query_service_peer_workloads(&store, nid);
    let dbs = query_service_group_items(&store, nid, &svc_path, &[NodeKind::Database]);
    let topics = query_service_group_items(&store, nid, &svc_path, &[NodeKind::Topic]);
    let exts = query_service_group_items(
        &store,
        nid,
        &svc_path,
        &[NodeKind::ExternalService, NodeKind::CloudService],
    );

    Ok(json!({
        "serviceName": clean_name,
        "serviceId": sid,
        "kind": kind_str,
        "language": language,
        "groups": [
            { "categoryKey": "endpoints", "label": "API Endpoints", "icon": "radio-tower", "count": eps.len(), "items": eps },
            { "categoryKey": "services", "label": "Downstream Services", "icon": "zap", "count": svcs.len(), "items": svcs },
            { "categoryKey": "databases", "label": "Databases & Storage", "icon": "database", "count": dbs.len(), "items": dbs },
            { "categoryKey": "topics", "label": "Message Topics & Queues", "icon": "mail", "count": topics.len(), "items": topics },
            { "categoryKey": "external", "label": "External & Cloud APIs", "icon": "cloud", "count": exts.len(), "items": exts }
        ]
    }))
}

/// `GET /api/catalog/entrypoints` and `GET /api/catalog/databases`: `{ items, count }`.
pub fn build_catalog_dto(ctx: &ServerContext, is_database: bool) -> Result<Value, String> {
    let store = ctx.open_store()?;
    let kinds = if is_database {
        node_kinds_in_sql(&[NodeKind::Database, NodeKind::Table])
    } else {
        node_kinds_in_sql(&[NodeKind::Endpoint, NodeKind::EntryPoint])
    };
    let rows = store
        .execute_sql(
            &format!(
                "SELECT id, kind, coalesce(name, id), coalesce(file_path, path), json(properties) \
                 FROM nodes WHERE kind IN ({kinds}) ORDER BY kind ASC, name ASC LIMIT 500;"
            ),
            &BTreeMap::new(),
        )
        .map_err(|e| e.to_string())?
        .rows;

    let items: Vec<Value> = rows
        .into_iter()
        .map(|r| {
            let id = r.first().and_then(Value::as_str).unwrap_or("");
            let kid = r.get(1).and_then(Value::as_i64).unwrap_or(0) as i32;
            let kind = decode_node_kind(kid).unwrap_or("Node");
            let name = r.get(2).and_then(Value::as_str).unwrap_or(id);
            let fp = r.get(3).and_then(Value::as_str).filter(|s| !s.is_empty());
            let props: Value = r
                .get(4)
                .and_then(Value::as_str)
                .and_then(|s| serde_json::from_str(s).ok())
                .unwrap_or_else(|| json!({}));
            let mut item = json!({
                "id": id,
                "kind": kind,
                "name": name,
                "displayName": name,
            });
            if let Some(p) = fp {
                item["filePath"] = json!(p);
            }
            if let Some(ls) = props.get("start_line").and_then(Value::as_i64).filter(|&n| n > 0) {
                item["lineStart"] = json!(ls);
            }
            if is_database {
                let eng = props
                    .get("engine")
                    .and_then(Value::as_str)
                    .unwrap_or("Relational");
                item["properties"] = json!({ "engine": eng });
            }
            item
        })
        .collect();

    let count = items.len();
    Ok(json!({ "items": items, "count": count }))
}

fn count_service_neighbors(
    store: &ce_storage::GraphStore,
    nid: i64,
    svc_path: &str,
) -> (usize, usize, usize, usize, usize) {
    let ep_cnt = query_service_group_items(store, nid, svc_path, &[NodeKind::Endpoint]).len();
    let db_cnt = query_service_group_items(store, nid, svc_path, &[NodeKind::Database]).len();
    let top_cnt = query_service_group_items(store, nid, svc_path, &[NodeKind::Topic]).len();
    let svc_cnt = query_service_peer_workloads(store, nid).len();
    let ext_cnt = query_service_group_items(
        store,
        nid,
        svc_path,
        &[NodeKind::ExternalService, NodeKind::CloudService],
    )
    .len();
    (ep_cnt, db_cnt, top_cnt, svc_cnt, ext_cnt)
}

fn query_service_group_items(
    store: &ce_storage::GraphStore,
    nid: i64,
    svc_path: &str,
    kinds: &[NodeKind],
) -> Vec<Value> {
    let k_sql = node_kinds_in_sql(kinds);
    let mut params = BTreeMap::new();
    params.insert("nid".into(), json!(nid));
    params.insert(
        "pref".into(),
        json!(if svc_path.is_empty() {
            "\u{ffff}".to_owned()
        } else {
            format!("{}/%", svc_path.trim_end_matches('/'))
        }),
    );
    let sql = format!(
        "SELECT DISTINCT n.id, n.kind, coalesce(n.name, n.id), coalesce(n.file_path, n.path, ''), json(n.properties) \
         FROM nodes n \
         WHERE n.kind IN ({k_sql}) \
           AND (n.nid IN (SELECT to_id FROM edges WHERE from_id = @nid UNION SELECT from_id FROM edges WHERE to_id = @nid) \
                OR coalesce(n.file_path, n.path, '') LIKE @pref) \
         LIMIT 100;"
    );
    store
        .execute_sql(&sql, &params)
        .map(|r| {
            r.rows
                .into_iter()
                .map(|row| {
                    let raw_id = row.first().and_then(Value::as_str).unwrap_or("");
                    let kid = row.get(1).and_then(Value::as_i64).unwrap_or(0) as i32;
                    let kstr = decode_node_kind(kid).unwrap_or("Node");
                    let id = if kstr == "Database" {
                        raw_id.replacen("workspace:db:", "ws:db:", 1)
                    } else {
                        raw_id.to_owned()
                    };
                    let name = row.get(2).and_then(Value::as_str).unwrap_or("");
                    let fp = row.get(3).and_then(Value::as_str).unwrap_or("");
                    let props: Value = row
                        .get(4)
                        .and_then(Value::as_str)
                        .and_then(|s| serde_json::from_str(s).ok())
                        .unwrap_or_else(|| json!({}));
                    let details = props
                        .get("engine")
                        .or_else(|| props.get("route"))
                        .and_then(Value::as_str)
                        .unwrap_or(kstr);
                    json!({
                        "id": id,
                        "name": name,
                        "kind": kstr,
                        "filePath": fp,
                        "details": details
                    })
                })
                .collect()
        })
        .unwrap_or_default()
}

fn query_service_peer_workloads(store: &ce_storage::GraphStore, nid: i64) -> Vec<Value> {
    if nid <= 0 {
        return Vec::new();
    }
    let wk_sql = node_kinds_in_sql(WORKLOAD_CONCRETE_KINDS);
    let rel_sql = rel_kinds_in_sql(&[RelationshipKind::ServiceCall, RelationshipKind::DependsOn]);
    let mut params = BTreeMap::new();
    params.insert("nid".into(), json!(nid));
    let sql = format!(
        "SELECT DISTINCT n.id, n.kind, coalesce(n.name, n.id), coalesce(n.path, n.file_path, '') \
         FROM edges e JOIN nodes n ON n.nid = e.to_id \
         WHERE e.from_id = @nid AND e.kind IN ({rel_sql}) AND n.kind IN ({wk_sql}) AND n.nid != @nid \
         LIMIT 50;"
    );
    store
        .execute_sql(&sql, &params)
        .map(|r| {
            r.rows
                .into_iter()
                .map(|row| {
                    let kid = row.get(1).and_then(Value::as_i64).unwrap_or(0) as i32;
                    let kstr = decode_node_kind(kid).unwrap_or("Service");
                    json!({
                        "id": row.first().and_then(Value::as_str).unwrap_or(""),
                        "name": row.get(2).and_then(Value::as_str).unwrap_or(""),
                        "kind": kstr,
                        "filePath": row.get(3).and_then(Value::as_str).unwrap_or(""),
                        "details": kstr
                    })
                })
                .collect()
        })
        .unwrap_or_default()
}

pub(crate) fn humanize_title(raw: &str) -> String {
    let cleaned = raw.replace(['.', '_', '-'], " ");
    let mut out = String::with_capacity(cleaned.len() + 4);
    for (idx, word) in cleaned.split_whitespace().enumerate() {
        if idx > 0 {
            out.push(' ');
        }
        let mut chars = word.chars();
        if let Some(first) = chars.next() {
            out.extend(first.to_uppercase());
            out.push_str(chars.as_str());
        }
    }
    if out.is_empty() {
        raw.to_owned()
    } else {
        out
    }
}
