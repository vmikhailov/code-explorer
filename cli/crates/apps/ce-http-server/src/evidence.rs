//! `/api/nodes`, `/api/nodes/usages`, and `/api/architecture/*-evidence` + `/api/database/evidence`
//! handlers matching C# `CodeExplorer.Server` and `vscode-extension` (`NodeGridView`, `App.tsx`, `DomainInspector`).

use crate::http::HttpRequest;
use crate::routes::ServerContext;
use ce_ontology::{
    NodeKind, PROJECT_AND_WORKLOAD_KINDS, build_single_label_filter_sql, decode_node_kind,
    decode_rel_kind, node_kinds_in_sql,
};
use ce_storage::GraphStore;
use serde_json::{Map, Value, json};
use std::collections::BTreeMap;

const DEFAULT_GRID_KINDS: &[NodeKind] = &[
    NodeKind::Service,
    NodeKind::App,
    NodeKind::Library,
    NodeKind::Worker,
    NodeKind::CliTool,
    NodeKind::Endpoint,
    NodeKind::Database,
    NodeKind::Table,
    NodeKind::Topic,
    NodeKind::ExternalService,
];

/// `GET /api/nodes`: returns `{ kind, nodes, total, offset, limit }`.
pub fn build_nodes_response(req: &HttpRequest, ctx: &ServerContext) -> Result<Value, String> {
    let store = ctx.open_store()?;
    let raw_kind = req.query_param("kind").map(str::trim).unwrap_or("");
    let offset = req.query_usize("offset", 0);
    let limit = req.query_usize("limit", 50).clamp(1, 2000);
    let search = req.query_param("search").map(str::trim).unwrap_or("");
    let service = req.query_param("service").map(str::trim).unwrap_or("");

    let (kind_label, kind_pred) = if raw_kind.is_empty() || raw_kind.eq_ignore_ascii_case("all") {
        (
            "Unspecified".to_owned(),
            format!("n.kind IN ({})", node_kinds_in_sql(DEFAULT_GRID_KINDS)),
        )
    } else {
        match build_single_label_filter_sql("n.kind", raw_kind) {
            Ok(sql) => (raw_kind.to_owned(), sql),
            Err(_) => ("Unspecified".to_owned(), "1 = 0".to_owned()),
        }
    };

    let mut params = BTreeMap::new();
    let mut where_clauses = vec![kind_pred];

    if !search.is_empty() {
        params.insert("q".into(), json!(format!("%{}%", search.to_ascii_lowercase())));
        where_clauses.push(
            "(lower(coalesce(n.name, '')) LIKE @q OR lower(coalesce(n.file_path, n.path, '')) LIKE @q OR lower(n.id) LIKE @q)"
                .to_owned(),
        );
    }
    if !service.is_empty() {
        let svc_prefix = resolve_unit_path_prefix(&store, service);
        params.insert(
            "sp".into(),
            json!(format!("{}%", svc_prefix.to_ascii_lowercase())),
        );
        where_clauses.push("lower(coalesce(n.file_path, n.path, '')) LIKE @sp".to_owned());
    }

    let where_sql = where_clauses.join(" AND ");
    let total_sql = format!("SELECT count(*) FROM nodes n WHERE {where_sql};");
    let total = store
        .execute_sql(&total_sql, &params)
        .ok()
        .and_then(|r| r.rows.first().and_then(|row| row.first()).and_then(Value::as_i64))
        .unwrap_or(0)
        .max(0) as usize;

    let page_sql = format!(
        "SELECT n.id, n.kind, coalesce(n.name, n.id), coalesce(n.file_path, n.path, ''), json(n.properties) \
         FROM nodes n WHERE {where_sql} \
         ORDER BY n.kind ASC, lower(coalesce(n.name, n.id)) ASC \
         LIMIT {limit} OFFSET {offset};"
    );
    let rows = store
        .execute_sql(&page_sql, &params)
        .map_err(|e| e.to_string())?
        .rows;

    let nodes: Vec<Value> = rows
        .into_iter()
        .map(|r| {
            let id = r.first().and_then(Value::as_str).unwrap_or("");
            let kid = r.get(1).and_then(Value::as_i64).unwrap_or(0) as i32;
            let kstr = decode_node_kind(kid).unwrap_or("Node");
            let name = r.get(2).and_then(Value::as_str).unwrap_or(id);
            let fp = r.get(3).and_then(Value::as_str).unwrap_or("");
            let mut props = parse_props_obj(r.get(4));
            let line_start = extract_i64(&props, "start_line");
            props.remove("start_line");
            props.remove("end_line");

            let mut item = json!({
                "id": id,
                "kind": kstr,
                "name": name,
                "filePath": fp,
                "properties": Value::Object(props),
            });
            if let Some(ls) = line_start.filter(|&n| n > 0) {
                item["lineStart"] = json!(ls);
            }
            item
        })
        .collect();

    Ok(json!({
        "kind": kind_label,
        "nodes": nodes,
        "total": total,
        "offset": offset,
        "limit": limit
    }))
}

/// `GET /api/nodes/usages?id=...`: returns `{ targetId, targetName, targetKind, usages, total }`.
pub fn build_node_usages_response(req: &HttpRequest, ctx: &ServerContext) -> Result<Value, String> {
    let raw_target = req
        .query_param("id")
        .or_else(|| req.query_param("name"))
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| "Query parameter 'id' is required.".to_owned())?;

    let store = ctx.open_store()?;
    let norm = strip_ui_prefix(raw_target);
    let mut params = BTreeMap::new();
    params.insert("raw".into(), json!(raw_target.to_ascii_lowercase()));
    params.insert("norm".into(), json!(norm.to_ascii_lowercase()));

    let target_rows = store
        .execute_sql(
            "SELECT nid, id, kind, coalesce(name, id) FROM nodes \
             WHERE lower(id) = @raw OR lower(id) = @norm OR lower(name) = @norm \
                OR lower(id) LIKE '%' || @norm \
             ORDER BY CASE WHEN lower(id) = @raw THEN 0 WHEN lower(name) = @norm THEN 1 ELSE 2 END \
             LIMIT 1;",
            &params,
        )
        .map_err(|e| e.to_string())?
        .rows;

    let Some(trow) = target_rows.first() else {
        return Ok(json!({
            "targetId": raw_target,
            "targetName": norm,
            "targetKind": "Node",
            "usages": [],
            "total": 0
        }));
    };

    let target_nid = trow.first().and_then(Value::as_i64).unwrap_or(0);
    let target_id = trow.get(1).and_then(Value::as_str).unwrap_or(raw_target);
    let target_kind = decode_node_kind(trow.get(2).and_then(Value::as_i64).unwrap_or(0) as i32)
        .unwrap_or("Node");
    let target_name = trow.get(3).and_then(Value::as_str).unwrap_or(&norm);

    let mut qparams = BTreeMap::new();
    qparams.insert("nid".into(), json!(target_nid));
    let edge_rows = store
        .execute_sql(
            "SELECT peer.id, peer.kind, coalesce(peer.name, peer.id), e.kind, \
                    coalesce(peer.file_path, peer.path, ''), json(peer.properties) \
             FROM ( \
                 SELECT from_id AS peer_nid, kind FROM edges WHERE to_id = @nid \
                 UNION ALL \
                 SELECT to_id AS peer_nid, kind FROM edges WHERE from_id = @nid \
             ) e \
             JOIN nodes peer ON peer.nid = e.peer_nid \
             WHERE peer.nid != @nid \
             LIMIT 150;",
            &qparams,
        )
        .map(|r| r.rows)
        .unwrap_or_default();

    let mut usages = Vec::with_capacity(edge_rows.len());
    for r in edge_rows {
        let sid = r.first().and_then(Value::as_str).unwrap_or("");
        let skid = decode_node_kind(r.get(1).and_then(Value::as_i64).unwrap_or(0) as i32)
            .unwrap_or("Node");
        let sname = r.get(2).and_then(Value::as_str).unwrap_or(sid);
        let rel = decode_rel_kind(r.get(3).and_then(Value::as_i64).unwrap_or(0) as i32)
            .unwrap_or("USES");
        let fp = r.get(4).and_then(Value::as_str).unwrap_or("");
        let props = parse_props_obj(r.get(5));
        let mut u = json!({
            "sourceId": sid,
            "sourceName": sname,
            "sourceKind": skid,
            "relationship": rel,
        });
        if !fp.is_empty() {
            u["filePath"] = json!(fp);
            if let Some((svc, _)) = fp.split_once('/') {
                u["serviceName"] = json!(svc.to_ascii_lowercase());
            }
        }
        if let Some(ls) = extract_i64(&props, "start_line").filter(|&n| n > 0) {
            u["lineStart"] = json!(ls);
        }
        usages.push(u);
    }

    let total = usages.len();
    Ok(json!({
        "targetId": target_id,
        "targetName": target_name,
        "targetKind": target_kind,
        "usages": usages,
        "total": total
    }))
}

/// Dispatches `/api/architecture/edge-evidence`, `/api/architecture/node-evidence`, `/api/database/evidence`.
pub fn dispatch_evidence_route(req: &HttpRequest, ctx: &ServerContext) -> Result<Value, String> {
    if req.path.ends_with("/edge-evidence") {
        let sources = collect_ids(req, &["sourceIds", "sourceId", "source"]);
        let targets = collect_ids(req, &["targetIds", "targetId", "target"]);
        let edge_kind = req.query_param("kind");
        return build_edge_evidence(ctx, &sources, &targets, edge_kind);
    }
    if req.path.ends_with("/node-evidence") {
        let ids = collect_ids(req, &["ids", "id", "nodeId"]);
        return build_node_evidence(ctx, &ids);
    }
    let db_id = req
        .query_param("id")
        .or_else(|| req.query_param("table"))
        .or_else(|| req.query_param("target"))
        .or_else(|| req.query_param("nodeId"))
        .unwrap_or("");
    let service = req.query_param("service");
    build_database_evidence(ctx, db_id, service)
}

fn collect_ids(req: &HttpRequest, keys: &[&str]) -> Vec<String> {
    let mut out = Vec::new();
    for k in keys {
        for val in req.query_list(k) {
            let trimmed = val.trim();
            if !trimmed.is_empty() && !out.iter().any(|x| x == trimmed) {
                out.push(trimmed.to_owned());
            }
        }
    }
    out
}

fn build_edge_evidence(
    ctx: &ServerContext,
    sources: &[String],
    targets: &[String],
    edge_kind: Option<&str>,
) -> Result<Value, String> {
    let store = ctx.open_store()?;
    let primary_src = sources.first().map_or("", String::as_str);
    let primary_tgt = targets.first().map_or("", String::as_str);
    let src_pref = resolve_unit_path_prefix(&store, primary_src);
    let tgt_pref = resolve_unit_path_prefix(&store, primary_tgt);
    let tgt_norm = strip_ui_prefix(primary_tgt).to_ascii_lowercase();

    let mut params = BTreeMap::new();
    params.insert("sp".into(), json!(format!("{}%", src_pref.to_ascii_lowercase())));
    params.insert("tp".into(), json!(format!("{}%", tgt_pref.to_ascii_lowercase())));
    params.insert("tn".into(), json!(format!("%{tgt_norm}%")));

    let sql = "SELECT a.id, coalesce(a.name, a.id), coalesce(a.file_path, a.path, ''), json(a.properties), \
                      e.kind, coalesce(b.name, b.id), b.kind \
               FROM edges e \
               JOIN nodes a ON a.nid = e.from_id \
               JOIN nodes b ON b.nid = e.to_id \
               WHERE (lower(coalesce(a.file_path, a.path, a.name, '')) LIKE @sp) \
                 AND (lower(coalesce(b.file_path, b.path, '')) LIKE @tp \
                      OR lower(coalesce(b.name, '')) LIKE @tn \
                      OR lower(b.id) LIKE @tn) \
                 AND a.nid != b.nid \
               ORDER BY a.file_path IS NULL ASC, a.kind DESC \
               LIMIT 100;";
    let rows = store.execute_sql(sql, &params).map(|r| r.rows).unwrap_or_default();

    let svc_clean = strip_ui_prefix(primary_src).to_ascii_lowercase();
    let tgt_clean = strip_ui_prefix(primary_tgt).to_ascii_lowercase();
    let items: Vec<Value> = rows
        .into_iter()
        .map(|r| {
            let aid = r.first().and_then(Value::as_str).unwrap_or("");
            let aname = r.get(1).and_then(Value::as_str).unwrap_or(primary_src);
            let fp = r.get(2).and_then(Value::as_str).unwrap_or(&src_pref);
            let aprops = parse_props_obj(r.get(3));
            let rel_id = r.get(4).and_then(Value::as_i64).unwrap_or(0) as i32;
            let rel_str = decode_rel_kind(rel_id).unwrap_or("CALLS");
            let bname = r.get(5).and_then(Value::as_str).unwrap_or(primary_tgt);
            let bkind = decode_node_kind(r.get(6).and_then(Value::as_i64).unwrap_or(0) as i32)
                .unwrap_or("Symbol");

            let ls = extract_i64(&aprops, "start_line").unwrap_or(1).max(1);
            let le = extract_i64(&aprops, "end_line").unwrap_or(ls).max(ls);
            let ev_kind = classify_evidence_kind(rel_str, bkind);
            json!({
                "id": aid,
                "kind": ev_kind,
                "title": format!("{aname} → {bname}"),
                "operation": rel_str,
                "filePath": fp,
                "lineStart": ls,
                "lineEnd": le,
                "confidence": "recorded",
                "callerSymbol": aname,
                "targetSymbol": bname,
                "serviceName": svc_clean,
                "reason": format!("Cross-component {rel_str} from '{svc_clean}' to '{bname}' ({tgt_clean})")
            })
        })
        .collect();

    Ok(json!({
        "sourceId": primary_src,
        "targetId": primary_tgt,
        "edgeKind": edge_kind.unwrap_or("UNSPECIFIED"),
        "totalCount": items.len(),
        "items": items,
        "warnings": []
    }))
}

fn build_node_evidence(ctx: &ServerContext, ids: &[String]) -> Result<Value, String> {
    let store = ctx.open_store()?;
    let primary = ids.first().map_or("", String::as_str);
    let clean = strip_ui_prefix(primary);
    let pref = resolve_unit_path_prefix(&store, primary);

    let mut params = BTreeMap::new();
    params.insert("q".into(), json!(clean.to_ascii_lowercase()));
    params.insert("pref".into(), json!(format!("{}/%", pref.to_ascii_lowercase())));
    params.insert("exact_pref".into(), json!(pref.to_ascii_lowercase()));

    let wk_sql = node_kinds_in_sql(PROJECT_AND_WORKLOAD_KINDS);
    let meta_rows = store
        .execute_sql(
            &format!(
                "SELECT id, kind, coalesce(name, id), coalesce(path, file_path, '') \
                 FROM nodes WHERE (lower(id) = @q OR lower(name) = @q) \
                 ORDER BY CASE WHEN kind IN ({wk_sql}) THEN 0 ELSE 1 END LIMIT 1;"
            ),
            &params,
        )
        .map(|r| r.rows)
        .unwrap_or_default();

    let (resolved_id, node_kind, node_name, manifest_path) = if let Some(m) = meta_rows.first() {
        (
            m.first().and_then(Value::as_str).unwrap_or(primary).to_owned(),
            decode_node_kind(m.get(1).and_then(Value::as_i64).unwrap_or(0) as i32)
                .unwrap_or("Service")
                .to_owned(),
            m.get(2)
                .and_then(Value::as_str)
                .unwrap_or(&clean)
                .to_ascii_lowercase(),
            m.get(3).and_then(Value::as_str).unwrap_or(&pref).to_owned(),
        )
    } else {
        (
            primary.to_owned(),
            "Service".to_owned(),
            clean.to_ascii_lowercase(),
            pref.clone(),
        )
    };

    let ep_kinds = node_kinds_in_sql(&[
        NodeKind::Endpoint,
        NodeKind::EntryPoint,
        NodeKind::Job,
        NodeKind::Topic,
    ]);
    let child_rows = store
        .execute_sql(
            &format!(
                "SELECT id, kind, coalesce(name, id), coalesce(file_path, path, ''), json(properties) \
                 FROM nodes \
                 WHERE kind IN ({ep_kinds}) \
                   AND (lower(coalesce(file_path, path, '')) LIKE @pref \
                        OR lower(coalesce(file_path, path, '')) = @exact_pref) \
                 LIMIT 100;"
            ),
            &params,
        )
        .map(|r| r.rows)
        .unwrap_or_default();

    let mut items: Vec<Value> = child_rows
        .into_iter()
        .map(|r| {
            let cid = r.first().and_then(Value::as_str).unwrap_or("");
            let ckind = decode_node_kind(r.get(1).and_then(Value::as_i64).unwrap_or(0) as i32)
                .unwrap_or("Endpoint");
            let cname = r.get(2).and_then(Value::as_str).unwrap_or("");
            let fp = r.get(3).and_then(Value::as_str).unwrap_or(&manifest_path);
            let props = parse_props_obj(r.get(4));
            let ls = extract_i64(&props, "start_line").unwrap_or(1).max(1);
            let method = props
                .get("method")
                .and_then(Value::as_str)
                .unwrap_or("ENDPOINT");
            json!({
                "id": cid,
                "kind": ckind.to_ascii_lowercase(),
                "title": cname.replace(':', " "),
                "operation": method,
                "filePath": fp,
                "lineStart": ls,
                "lineEnd": ls,
                "confidence": "recorded",
                "targetSymbol": cname,
                "serviceName": node_name,
                "reason": format!("HTTP/RPC {ckind} exposed by '{node_name}'")
            })
        })
        .collect();

    items.push(json!({
        "id": resolved_id,
        "kind": "config",
        "title": format!("{node_name} ({node_kind})"),
        "operation": "MANIFEST",
        "filePath": manifest_path,
        "confidence": "recorded",
        "serviceName": node_name,
        "reason": format!("Project / service manifest for '{node_name}'")
    }));

    Ok(json!({
        "nodeId": primary,
        "nodeName": node_name,
        "nodeKind": node_kind,
        "totalCount": items.len(),
        "items": items
    }))
}

fn build_database_evidence(
    ctx: &ServerContext,
    db_id: &str,
    service: Option<&str>,
) -> Result<Value, String> {
    let store = ctx.open_store()?;
    let clean = strip_ui_prefix(db_id);
    if clean.is_empty() {
        return Ok(json!({
            "databaseId": "",
            "databaseName": "",
            "engine": "Database",
            "schema": "",
            "totalCount": 0,
            "items": []
        }));
    }

    let svc_pref = service
        .filter(|s| !s.trim().is_empty())
        .map(|s| resolve_unit_path_prefix(&store, s).to_ascii_lowercase());

    let mut params = BTreeMap::new();
    params.insert("q".into(), json!(format!("%{}%", clean.to_ascii_lowercase())));
    let q_kinds = node_kinds_in_sql(&[NodeKind::Query, NodeKind::Table]);
    let sql = format!(
        "SELECT DISTINCT src.id, src.kind, coalesce(src.name, src.id), \
                coalesce(src.file_path, src.path, ''), json(src.properties), coalesce(tgt.name, tgt.id) \
         FROM nodes tgt \
         LEFT JOIN edges e ON (e.to_id = tgt.nid OR e.from_id = tgt.nid) \
         LEFT JOIN nodes src ON (src.nid = CASE WHEN e.to_id = tgt.nid THEN e.from_id ELSE e.to_id END) \
         WHERE tgt.kind IN ({}) \
           AND (lower(tgt.id) LIKE @q OR lower(coalesce(tgt.name, '')) LIKE @q) \
         LIMIT 100;",
        node_kinds_in_sql(&[NodeKind::Database, NodeKind::Table, NodeKind::Query])
    );
    let rows = store.execute_sql(&sql, &params).map(|r| r.rows).unwrap_or_default();

    let mut items: Vec<Value> = Vec::new();
    for r in rows {
        let Some(sid) = r.first().and_then(Value::as_str).filter(|s| !s.is_empty()) else {
            continue;
        };
        let skid = decode_node_kind(r.get(1).and_then(Value::as_i64).unwrap_or(0) as i32)
            .unwrap_or("Function");
        if matches!(skid, "Workspace" | "Folder" | "File" | "DbSchema") {
            continue;
        }
        let sname = r.get(2).and_then(Value::as_str).unwrap_or(sid);
        let fp = r.get(3).and_then(Value::as_str).unwrap_or("");
        if let Some(ref sp) = svc_pref
            && !fp.to_ascii_lowercase().starts_with(sp)
        {
            continue;
        }
        let props = parse_props_obj(r.get(4));
        let tname = r.get(5).and_then(Value::as_str).unwrap_or(&clean);
        let ls = extract_i64(&props, "start_line").unwrap_or(1).max(1);
        let le = extract_i64(&props, "end_line").unwrap_or(ls).max(ls);
        let op = if sname.to_ascii_uppercase().contains("INSERT") {
            "INSERT"
        } else if sname.to_ascii_uppercase().contains("UPDATE") {
            "UPDATE"
        } else if sname.to_ascii_uppercase().contains("DELETE") {
            "DELETE"
        } else {
            "SELECT"
        };
        let svc_name = fp
            .split_once('/')
            .map(|(s, _)| s.to_ascii_lowercase())
            .unwrap_or_default();
        let mut item = json!({
            "id": sid,
            "kind": if skid == "Query" { "query" } else { "table" },
            "title": format!("{sname} ({op})"),
            "operation": op,
            "filePath": fp,
            "lineStart": ls,
            "lineEnd": le,
            "confidence": "recorded",
            "callerSymbol": sname,
            "targetSymbol": tname,
            "serviceName": svc_name,
            "reason": format!("SQL {op} accessing '{tname}'")
        });
        if skid == "Query" {
            item["codeSnippet"] = json!(sname);
        }
        items.push(item);
    }

    if items.is_empty() {
        let direct = store
            .execute_sql(
                &format!(
                    "SELECT id, coalesce(name, id), coalesce(file_path, path, ''), json(properties) \
                     FROM nodes WHERE kind IN ({q_kinds}) AND lower(coalesce(name, id)) LIKE @q LIMIT 50;"
                ),
                &params,
            )
            .map(|r| r.rows)
            .unwrap_or_default();
        for r in direct {
            let sid = r.first().and_then(Value::as_str).unwrap_or("");
            let sname = r.get(1).and_then(Value::as_str).unwrap_or(sid);
            let fp = r.get(2).and_then(Value::as_str).unwrap_or("");
            let props = parse_props_obj(r.get(3));
            let ls = extract_i64(&props, "start_line").unwrap_or(1).max(1);
            items.push(json!({
                "id": sid,
                "kind": "query",
                "title": sname,
                "operation": "SQL",
                "filePath": fp,
                "lineStart": ls,
                "lineEnd": ls,
                "confidence": "recorded",
                "serviceName": "",
                "reason": "Database reference"
            }));
        }
    }

    Ok(json!({
        "databaseId": db_id,
        "databaseName": clean,
        "engine": "Database",
        "schema": "",
        "totalCount": items.len(),
        "items": items
    }))
}

pub(crate) fn strip_ui_prefix(raw: &str) -> String {
    let trimmed = raw.trim().trim_end_matches(':');
    for pref in [
        "service:",
        "library:",
        "cluster:",
        "subcluster:",
        "context:",
        "domain:",
        "workspace:s:",
        "workspace:lib:",
        "workspace:p:",
        "ws:p:",
        "ws:db:",
        "workspace:db:",
    ] {
        if let Some(rest) = trimmed.strip_prefix(pref) {
            return rest.trim_end_matches(':').to_owned();
        }
    }
    trimmed.to_owned()
}

pub(crate) fn resolve_unit_path_prefix(store: &GraphStore, raw_unit: &str) -> String {
    let clean = strip_ui_prefix(raw_unit);
    if clean.is_empty() {
        return String::new();
    }
    let mut params = BTreeMap::new();
    params.insert("q".into(), json!(clean.to_ascii_lowercase()));
    let wk_sql = node_kinds_in_sql(PROJECT_AND_WORKLOAD_KINDS);
    let rows = store
        .execute_sql(
            &format!(
                "SELECT coalesce(path, file_path, name, '') FROM nodes \
                 WHERE kind IN ({wk_sql}) AND (lower(name) = @q OR lower(id) LIKE '%' || @q || '%') \
                 ORDER BY length(coalesce(path, file_path, '')) DESC LIMIT 1;"
            ),
            &params,
        )
        .map(|r| r.rows)
        .unwrap_or_default();
    rows.first()
        .and_then(|r| r.first())
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(|s| s.trim_end_matches('/').to_owned())
        .unwrap_or(clean)
}

pub(crate) fn parse_props_obj(val: Option<&Value>) -> Map<String, Value> {
    match val {
        Some(Value::Object(map)) => map.clone(),
        Some(Value::String(s)) => serde_json::from_str::<Map<String, Value>>(s).unwrap_or_default(),
        _ => Map::new(),
    }
}

pub(crate) fn extract_i64(props: &Map<String, Value>, key: &str) -> Option<i64> {
    props.get(key).and_then(|v| {
        v.as_i64()
            .or_else(|| v.as_str().and_then(|s| s.parse::<i64>().ok()))
    })
}

fn classify_evidence_kind(rel: &str, target_kind: &str) -> &'static str {
    match (rel, target_kind) {
        (
            "USES_DB" | "READS_FROM" | "WRITES_TO" | "QUERIES_DB" | "ACCESSES_TABLE",
            _,
        )
        | (_, "Database" | "Table" | "Query") => "query",
        (
            "PUBLISHES"
            | "PUBLISHES_TO"
            | "PUBLISHED_BY"
            | "SUBSCRIBES"
            | "SUBSCRIBES_TO"
            | "SUBSCRIBED_BY"
            | "CONSUMES"
            | "PRODUCES",
            _,
        )
        | (_, "Topic") => "topic",
        ("DEPENDS_ON" | "LIBRARY", _) => "import",
        _ => "http_call",
    }
}
