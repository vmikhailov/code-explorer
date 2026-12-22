//! `/api/nodes`, `/api/nodes/usages`, and `/api/architecture/*-evidence` + `/api/database/evidence`
//! handlers matching C# `CodeExplorer.Server` and `vscode-extension` (`NodeGridView`, `App.tsx`, `DomainInspector`).

use crate::http::HttpRequest;
use crate::routes::ServerContext;
use ce_ontology::{
    NodeKind, OntologyLayer, PROJECT_AND_WORKLOAD_KINDS, RelationshipKind,
    build_single_label_filter_sql, decode_node_kind, decode_rel_kind, node_kinds_in_sql,
    rel_kinds_in_sql,
};
use ce_storage::GraphStore;
use serde_json::{Map, Value, json};
use std::collections::{BTreeMap, HashSet};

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

const LAYER1_KINDS: &[NodeKind] = &[
    NodeKind::File,
    NodeKind::Folder,
    NodeKind::GitSettings,
    NodeKind::ScanIssue,
];
const LAYER2_KINDS: &[NodeKind] = &[NodeKind::Project, NodeKind::Package, NodeKind::EntryPoint];
const LAYER3_KINDS: &[NodeKind] = &[
    NodeKind::Type,
    NodeKind::Function,
    NodeKind::Member,
    NodeKind::Parameter,
    NodeKind::CallArgument,
    NodeKind::CallLiteral,
    NodeKind::Scope,
];
const LAYER4_KINDS: &[NodeKind] = &[
    NodeKind::Service,
    NodeKind::App,
    NodeKind::Worker,
    NodeKind::Library,
    NodeKind::SharedLibrary,
    NodeKind::CliTool,
    NodeKind::TestSuite,
    NodeKind::Test,
    NodeKind::Endpoint,
    NodeKind::Procedure,
    NodeKind::Database,
    NodeKind::Table,
    NodeKind::DataSet,
    NodeKind::Topic,
    NodeKind::ExternalService,
    NodeKind::CloudService,
    NodeKind::ApiInUse,
    NodeKind::Query,
    NodeKind::Job,
    NodeKind::Policy,
    NodeKind::Cloud,
    NodeKind::CloudResource,
    NodeKind::DbSchema,
    NodeKind::Cache,
    NodeKind::Transaction,
    NodeKind::Message,
];
const LAYER5_KINDS: &[NodeKind] = &[NodeKind::Cluster, NodeKind::Domain, NodeKind::BoundedContext];

fn non_internal_topic_sql_pred() -> String {
    format!(
        "(n.kind <> {} OR (coalesce(json_extract(n.properties, '$.is_internal'), 'false') NOT IN ('true', '1', 1) \
         AND coalesce(json_extract(n.properties, '$.broker_type'), '') NOT IN ({})))",
        NodeKind::Topic.id(),
        ce_ontology::BrokerKind::IN_PROCESS_SQL_IN,
    )
}

fn is_rel_kind_query(raw: &str) -> bool {
    raw.len() > 1
        && raw
            .bytes()
            .all(|b| b.is_ascii_uppercase() || b == b'_' || b.is_ascii_digit())
}

fn build_relationship_nodes_response(
    store: &GraphStore,
    rel_kind_str: &str,
    offset: usize,
    limit: usize,
    search: &str,
    service: &str,
) -> Result<Value, String> {
    let mut params = BTreeMap::new();
    let mut where_clauses = Vec::new();
    if let Some(rk) = RelationshipKind::from_label(rel_kind_str) {
        where_clauses.push(format!("e.kind = {}", rk.id()));
    } else {
        return Ok(json!({
            "kind": rel_kind_str,
            "nodes": [],
            "total": 0,
            "offset": offset,
            "limit": limit
        }));
    }

    if !service.is_empty() {
        let clean = strip_ui_prefix(service).to_ascii_lowercase();
        params.insert("svc".into(), json!(clean));
        where_clauses.push(
            "(lower(coalesce(src.name, '')) = @svc OR lower(src.id) = @svc OR lower(coalesce(tgt.name, '')) = @svc OR lower(tgt.id) = @svc)"
                .to_owned(),
        );
    }
    if !search.is_empty() {
        params.insert("q".into(), json!(format!("%{}%", search.to_ascii_lowercase())));
        where_clauses.push(
            "(lower(coalesce(src.name, src.id)) LIKE @q OR lower(coalesce(tgt.name, tgt.id)) LIKE @q)"
                .to_owned(),
        );
    }

    let where_sql = where_clauses.join(" AND ");
    let total_sql = format!(
        "SELECT count(*) FROM edges e \
         JOIN nodes src ON src.nid = e.from_id \
         JOIN nodes tgt ON tgt.nid = e.to_id \
         WHERE {where_sql};"
    );
    let total = store
        .execute_sql(&total_sql, &params)
        .ok()
        .and_then(|r| r.rows.first().and_then(|row| row.first()).and_then(Value::as_i64))
        .unwrap_or(0)
        .max(0) as usize;

    let src_fp = resolved_fp_sql("src");
    let page_sql = format!(
        "SELECT coalesce(src.name, src.id), coalesce(tgt.name, tgt.id), e.kind, \
                {src_fp}, json(src.properties) \
         FROM edges e \
         JOIN nodes src ON src.nid = e.from_id \
         JOIN nodes tgt ON tgt.nid = e.to_id \
         WHERE {where_sql} \
         ORDER BY lower(coalesce(src.name, src.id)) ASC, lower(coalesce(tgt.name, tgt.id)) ASC \
         LIMIT {limit} OFFSET {offset};"
    );
    let rows = store
        .execute_sql(&page_sql, &params)
        .map_err(|e| e.to_string())?
        .rows;

    let nodes: Vec<Value> = rows
        .into_iter()
        .enumerate()
        .map(|(idx, r)| {
            let src_name = r.first().and_then(Value::as_str).unwrap_or("");
            let tgt_name = r.get(1).and_then(Value::as_str).unwrap_or("");
            let rkind = decode_rel_kind(r.get(2).and_then(Value::as_i64).unwrap_or(0) as i32)
                .unwrap_or(rel_kind_str);
            let fp = r.get(3).and_then(Value::as_str).unwrap_or("");
            let props = parse_props_obj(r.get(4));
            let label = format!("{src_name} ➔ {tgt_name}");
            let mut item = json!({
                "id": format!("rel:{rkind}:{src_name}->{tgt_name}:{}", offset + idx),
                "kind": rkind,
                "name": label,
                "displayName": label,
                "filePath": fp,
                "properties": {
                    "source": src_name,
                    "target": tgt_name,
                    "type": rkind
                }
            });
            if let Some(ls) = extract_i64(&props, "start_line").filter(|&n| n > 0) {
                item["lineStart"] = json!(ls);
            }
            item
        })
        .collect();

    Ok(json!({
        "kind": rel_kind_str,
        "nodes": nodes,
        "total": total,
        "offset": offset,
        "limit": limit
    }))
}

fn parse_layer_query(raw: &str) -> Option<OntologyLayer> {
    let bytes = raw.as_bytes();
    if bytes.len() == 6
        && bytes[..5].eq_ignore_ascii_case(b"layer")
        && (b'1'..=b'5').contains(&bytes[5])
    {
        Some(OntologyLayer::from_u8(bytes[5] - b'0'))
    } else {
        None
    }
}

fn layer_grid_kinds(layer: OntologyLayer) -> (&'static str, &'static [NodeKind]) {
    match layer {
        OntologyLayer::L1 => ("Layer1", LAYER1_KINDS),
        OntologyLayer::L2 => ("Layer2", LAYER2_KINDS),
        OntologyLayer::L3 => ("Layer3", LAYER3_KINDS),
        OntologyLayer::L4 => ("Layer4", LAYER4_KINDS),
        OntologyLayer::L5 => ("Layer5", LAYER5_KINDS),
    }
}

/// `GET /api/nodes`: returns `{ kind, nodes, total, offset, limit }`.
pub fn build_nodes_response(req: &HttpRequest, ctx: &ServerContext) -> Result<Value, String> {
    let store = ctx.open_store()?;
    let raw_kind = req.query_param("kind").map(str::trim).unwrap_or("");
    let offset = req.query_usize("offset", 0);
    let limit = req.query_usize("limit", 50).clamp(1, 2000);
    let search = req.query_param("search").map(str::trim).unwrap_or("");
    let service = req.query_param("service").map(str::trim).unwrap_or("");

    if is_rel_kind_query(raw_kind) {
        return build_relationship_nodes_response(&store, raw_kind, offset, limit, search, service);
    }

    let topic_non_internal = non_internal_topic_sql_pred();
    let (kind_label, kind_pred) = if raw_kind.is_empty() || raw_kind.eq_ignore_ascii_case("all") {
        (
            "Unspecified".to_owned(),
            format!(
                "(n.kind IN ({}) AND {topic_non_internal})",
                node_kinds_in_sql(DEFAULT_GRID_KINDS)
            ),
        )
    } else if let Some(layer) = parse_layer_query(raw_kind) {
        let (lbl, kinds) = layer_grid_kinds(layer);
        let pred = if layer == OntologyLayer::L4 {
            format!("(n.kind IN ({}) AND {topic_non_internal})", node_kinds_in_sql(kinds))
        } else {
            format!("n.kind IN ({})", node_kinds_in_sql(kinds))
        };
        (lbl.to_owned(), pred)
    } else {
        match NodeKind::from_label(raw_kind) {
            Some(k) if k.is_system_node() => (raw_kind.to_owned(), "1 = 0".to_owned()),
            Some(NodeKind::App) => (
                "App".to_owned(),
                format!("n.kind = {}", NodeKind::App.id()),
            ),
            Some(NodeKind::Library) => (
                "Library".to_owned(),
                format!(
                    "n.kind IN ({})",
                    node_kinds_in_sql(&[NodeKind::Library, NodeKind::SharedLibrary])
                ),
            ),
            Some(NodeKind::TestSuite | NodeKind::Test) => (
                raw_kind.to_owned(),
                format!(
                    "n.kind IN ({})",
                    node_kinds_in_sql(&[NodeKind::TestSuite, NodeKind::Test])
                ),
            ),
            Some(NodeKind::Topic) => (
                "Topic".to_owned(),
                format!("(n.kind = {} AND {topic_non_internal})", NodeKind::Topic.id()),
            ),
            _ => match build_single_label_filter_sql("n.kind", raw_kind) {
                Ok(sql) => (raw_kind.to_owned(), sql),
                Err(_) => ("Unspecified".to_owned(), "1 = 0".to_owned()),
            },
        }
    };

    let n_fp = resolved_fp_sql("n");
    let mut params = BTreeMap::new();
    let mut where_clauses = vec![kind_pred];

    if !search.is_empty() {
        params.insert("q".into(), json!(format!("%{}%", search.to_ascii_lowercase())));
        where_clauses.push(format!(
            "(lower(coalesce(n.name, '')) LIKE @q OR lower({n_fp}) LIKE @q OR lower(n.id) LIKE @q)"
        ));
    }
    if !service.is_empty() {
        let svc_prefix = resolve_unit_path_prefix(&store, service);
        let clean_svc = strip_ui_prefix(service).to_ascii_lowercase();
        params.insert(
            "sp".into(),
            json!(format!("{}%", svc_prefix.to_ascii_lowercase())),
        );
        params.insert("svc_name".into(), json!(clean_svc));
        where_clauses.push(format!(
            "(lower({n_fp}) LIKE @sp \
              OR n.nid IN ( \
                SELECT e.to_id FROM edges e JOIN nodes s ON s.nid = e.from_id \
                WHERE lower(coalesce(s.name, '')) = @svc_name OR lower(s.id) = @svc_name \
                UNION \
                SELECT e.from_id FROM edges e JOIN nodes s ON s.nid = e.to_id \
                WHERE lower(coalesce(s.name, '')) = @svc_name OR lower(s.id) = @svc_name \
              ))"
        ));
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
        "SELECT n.id, n.kind, coalesce(n.name, n.id), {n_fp}, json(n.properties) \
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
            let line_end = extract_i64(&props, "end_line");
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
            if let Some(le) = line_end.filter(|&n| n > 0) {
                item["lineEnd"] = json!(le);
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

    let mut warnings: Vec<String> = Vec::new();
    let mut qparams = BTreeMap::new();
    qparams.insert("nid".into(), json!(target_nid));
    let peer_fp = resolved_fp_sql("peer");
    let edge_rows = match store.execute_sql(
        &format!(
            "SELECT peer.id, peer.kind, coalesce(peer.name, peer.id), e.kind, \
                    {peer_fp}, json(peer.properties) \
             FROM ( \
                 SELECT from_id AS peer_nid, kind FROM edges WHERE to_id = @nid \
                 UNION ALL \
                 SELECT to_id AS peer_nid, kind FROM edges WHERE from_id = @nid \
             ) e \
             JOIN nodes peer ON peer.nid = e.peer_nid \
             WHERE peer.nid != @nid \
             LIMIT 150;"
        ),
        &qparams,
    ) {
        Ok(r) => r.rows,
        Err(e) => {
            warnings.push(format!("Usage lookup failed: {e}"));
            Vec::new()
        }
    };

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
        "total": total,
        "warnings": warnings
    }))
}

/// Dispatches `/api/architecture/edge-evidence`, `/api/architecture/node-evidence`, `/api/database/evidence`.
/// Returns `Err((status_code, message))` so missing required parameters yield HTTP 400 matching C#.
pub fn dispatch_evidence_route(
    req: &HttpRequest,
    ctx: &ServerContext,
) -> Result<Value, (u16, String)> {
    if req.path.ends_with("/edge-evidence") {
        let sources = collect_ids(req, &["sourceIds", "sourceId", "source"]);
        let targets = collect_ids(req, &["targetIds", "targetId", "target"]);
        if sources.is_empty() || targets.is_empty() {
            return Err((
                400,
                "'sourceId'/'sourceIds' and 'targetId'/'targetIds' are required.".to_owned(),
            ));
        }
        let edge_kind = req.query_param("kind");
        return build_edge_evidence(ctx, &sources, &targets, edge_kind).map_err(|e| (500, e));
    }
    if req.path.ends_with("/node-evidence") {
        let ids = collect_ids(req, &["ids", "id", "nodeId"]);
        if ids.is_empty() {
            return Err((400, "'id' or 'ids' is required.".to_owned()));
        }
        let kind = req.query_param("kind");
        return build_node_evidence(ctx, &ids, kind).map_err(|e| (500, e));
    }
    let db_id = req
        .query_param("id")
        .or_else(|| req.query_param("table"))
        .or_else(|| req.query_param("target"))
        .or_else(|| req.query_param("nodeId"))
        .map(str::trim)
        .unwrap_or("");
    if db_id.is_empty() {
        return Err((400, "Query parameter 'id' is required.".to_owned()));
    }
    let service = req.query_param("service");
    build_database_evidence(ctx, db_id, service).map_err(|e| (500, e))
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

struct ResolvedEndpointRef {
    raw_exact: String,
    raw_lower: String,
    clean_lower: String,
    prefix: String,
    prefix_lower: String,
    is_project_unit: bool,
    is_test_unit: bool,
}

fn resolve_endpoint_ref(store: &GraphStore, raw: &str) -> ResolvedEndpointRef {
    let trimmed = raw.trim();
    let clean_lower = strip_ui_prefix(trimmed).to_ascii_lowercase();
    let (prefix, is_project_unit, is_test_unit) = resolve_unit_prefix_and_test(store, trimmed);
    let prefix_lower = prefix.to_ascii_lowercase();
    ResolvedEndpointRef {
        raw_exact: trimmed.to_owned(),
        raw_lower: trimmed.to_ascii_lowercase(),
        clean_lower,
        prefix,
        prefix_lower,
        is_project_unit,
        is_test_unit,
    }
}

const FAST_RESOURCE_NODE_KINDS: &[NodeKind] = &[
    NodeKind::Topic,
    NodeKind::Message,
    NodeKind::Database,
    NodeKind::ExternalService,
    NodeKind::Table,
    NodeKind::Cache,
    NodeKind::CloudService,
    NodeKind::CloudResource,
    NodeKind::Endpoint,
    NodeKind::Procedure,
    NodeKind::Job,
    NodeKind::DbSchema,
    NodeKind::DataSet,
];

const EVIDENCE_SOURCE_KINDS: &[NodeKind] = &[
    NodeKind::Project,
    NodeKind::Service,
    NodeKind::App,
    NodeKind::Worker,
    NodeKind::CliTool,
    NodeKind::Library,
    NodeKind::SharedLibrary,
    NodeKind::Workload,
    NodeKind::Module,
    NodeKind::TestSuite,
    NodeKind::Test,
    NodeKind::File,
    NodeKind::Function,
    NodeKind::Type,
    NodeKind::Member,
    NodeKind::Query,
    NodeKind::Endpoint,
    NodeKind::EntryPoint,
    NodeKind::Job,
];

fn join_i64_csv(ids: &[i64]) -> String {
    ids.iter().map(i64::to_string).collect::<Vec<_>>().join(",")
}

/// Resolves indexed `nid`s for a non-project resource endpoint (`Topic`, `Database`,
/// `ExternalService`, `Table`, `Endpoint`, etc.) using `idx_nodes_id` and `idx_nodes_kind`
/// so edge lookups hit `idx_edges_to_kind_from` / `idx_edges_from_kind_to` in < 1ms.
fn resolve_fast_resource_nids(store: &GraphStore, ep: &ResolvedEndpointRef) -> Vec<i64> {
    if ep.is_project_unit {
        return Vec::new();
    }
    let res_sql = node_kinds_in_sql(FAST_RESOURCE_NODE_KINDS);
    let mut params = BTreeMap::new();
    params.insert("raw_exact".into(), json!(&ep.raw_exact));
    params.insert("raw".into(), json!(&ep.raw_lower));
    params.insert("clean".into(), json!(&ep.clean_lower));

    let exact_rows = store
        .execute_sql(
            &format!(
                "SELECT nid FROM nodes WHERE id = @raw_exact AND kind IN ({res_sql}) LIMIT 64;"
            ),
            &params,
        )
        .map(|r| r.rows)
        .unwrap_or_default();
    if !exact_rows.is_empty() {
        return exact_rows
            .iter()
            .filter_map(|r| r.first().and_then(Value::as_i64))
            .collect();
    }

    let rows = store
        .execute_sql(
            &format!(
                "SELECT nid FROM nodes \
                 WHERE kind IN ({res_sql}) \
                   AND (lower(id) = @raw OR lower(coalesce(name, '')) = @clean) \
                 LIMIT 64;"
            ),
            &params,
        )
        .map(|r| r.rows)
        .unwrap_or_default();
    rows.iter()
        .filter_map(|r| r.first().and_then(Value::as_i64))
        .collect()
}

/// Resolves indexed `nid`s belonging to a project/unit scope (capped at 2000 so SQLite can
/// seek `idx_edges_from_kind_to` instead of scanning the full `edges` table).
fn resolve_scoped_source_nids(store: &GraphStore, ep: &ResolvedEndpointRef) -> Option<Vec<i64>> {
    let pref = ep.prefix_lower.replace('\\', "/").trim_matches('/').to_owned();
    let (sp_like, sp_bs_like, eq_sp, eq_sp_bs) = if pref.is_empty() {
        (
            "\u{ffff}".to_owned(),
            "\u{ffff}".to_owned(),
            "\u{ffff}".to_owned(),
            "\u{ffff}".to_owned(),
        )
    } else {
        let bs = pref.replace('/', "\\");
        (format!("{pref}/%"), format!("{bs}\\%"), pref, bs)
    };
    let mut params = BTreeMap::new();
    params.insert("sp".into(), json!(sp_like));
    params.insert("sp_bs".into(), json!(sp_bs_like));
    params.insert("eq_sp".into(), json!(eq_sp));
    params.insert("eq_sp_bs".into(), json!(eq_sp_bs));
    params.insert("sn".into(), json!(&ep.clean_lower));
    params.insert("raw_s".into(), json!(&ep.raw_lower));

    let kind_sql = node_kinds_in_sql(EVIDENCE_SOURCE_KINDS);
    let n_fp = resolved_fp_sql("n");
    let sql = format!(
        "SELECT n.nid FROM nodes n \
         WHERE n.kind IN ({kind_sql}) \
           AND (lower({n_fp}) LIKE @sp \
                OR lower({n_fp}) LIKE @sp_bs \
                OR lower({n_fp}) = @eq_sp \
                OR lower({n_fp}) = @eq_sp_bs \
                OR lower(coalesce(n.name, '')) = @sn \
                OR lower(n.id) = @raw_s) \
         LIMIT 2001;"
    );
    let rows = store.execute_sql(&sql, &params).map(|r| r.rows).unwrap_or_default();
    if rows.len() > 2000 {
        return None;
    }
    Some(
        rows.iter()
            .filter_map(|r| r.first().and_then(Value::as_i64))
            .collect(),
    )
}

fn node_matches_endpoint(
    nid_id: &str,
    name: &str,
    fp: &str,
    ep: &ResolvedEndpointRef,
    ep_children: &[String],
) -> bool {
    let pref_owned = ep.prefix_lower.replace('\\', "/");
    let pref = pref_owned.trim_matches('/');
    let fp_norm = fp.replace('\\', "/").to_ascii_lowercase();
    let matches_path = !pref.is_empty()
        && (fp_norm == pref || fp_norm.starts_with(&format!("{pref}/")));
    let matches_identity =
        name.eq_ignore_ascii_case(&ep.clean_lower) || nid_id.eq_ignore_ascii_case(&ep.raw_lower);
    if !matches_path && !matches_identity {
        return false;
    }
    if !fp.is_empty()
        && (fp.contains('/') || fp.contains('\\'))
        && !ep_children.is_empty()
        && !path_in_unit_scope(fp, pref, ep_children)
    {
        return false;
    }
    true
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

    if sources.is_empty() || targets.is_empty() {
        return Ok(json!({
            "sourceId": primary_src,
            "targetId": primary_tgt,
            "edgeKind": edge_kind.unwrap_or("UNSPECIFIED"),
            "totalCount": 0,
            "evidenceCount": 0,
            "evidenceTruncated": false,
            "confidence": "recorded",
            "items": [],
            "warnings": []
        }));
    }

    const MAX_EVIDENCE_ITEMS: usize = 150;
    if let Ok(Some(recorded)) = ce_analysis::resolve_recorded_edge_evidence(
        &store,
        sources,
        targets,
        edge_kind,
        MAX_EVIDENCE_ITEMS,
    ) {
        let only_manifest_deps = !recorded.items.is_empty()
            && recorded
                .items
                .iter()
                .all(|i| i.operation.eq_ignore_ascii_case("DEPENDS_ON"));
        if !only_manifest_deps {
            return serde_json::to_value(recorded).map_err(|e| e.to_string());
        }
        // For project-to-project `DEPENDS_ON` links, enrich the recorded manifest dependency with
        // concrete cross-project symbol calls (e.g. `OrdersController.CreateOrder -> ValidatePayment`)
        // so the inspector displays both the manifest reference and live code call sites.
        let mut val = serde_json::to_value(&recorded).map_err(|e| e.to_string())?;
        let mut items: Vec<Value> = val
            .get("items")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let mut seen: HashSet<(String, String, String, String, i64)> = HashSet::new();
        for it in &recorded.items {
            seen.insert((
                it.id.clone(),
                it.operation.clone(),
                it.target_symbol.clone(),
                it.file_path.clone(),
                it.line_start.unwrap_or(1),
            ));
        }
        let resolved_sources: Vec<ResolvedEndpointRef> = sources
            .iter()
            .map(|s| resolve_endpoint_ref(&store, s))
            .collect();
        let resolved_targets: Vec<ResolvedEndpointRef> = targets
            .iter()
            .map(|t| resolve_endpoint_ref(&store, t))
            .collect();
        for src in &resolved_sources {
            for tgt in &resolved_targets {
                if items.len() >= MAX_EVIDENCE_ITEMS {
                    break;
                }
                let include_tests = edge_kind.and_then(RelationshipKind::from_label)
                    == Some(RelationshipKind::Tests)
                    || src.is_test_unit
                    || tgt.is_test_unit;
                collect_direct_pair_evidence(
                    &store,
                    src,
                    tgt,
                    include_tests,
                    &mut seen,
                    &mut items,
                    MAX_EVIDENCE_ITEMS,
                );
            }
        }
        let total = items.len();
        if let Some(obj) = val.as_object_mut() {
            obj.insert("totalCount".to_owned(), json!(total));
            let prev_ev = obj
                .get("evidenceCount")
                .and_then(Value::as_u64)
                .unwrap_or(0) as usize;
            if total > prev_ev {
                obj.insert("evidenceCount".to_owned(), json!(total));
            }
            obj.insert("items".to_owned(), Value::Array(items));
        }
        return Ok(val);
    }

    let resolved_sources: Vec<ResolvedEndpointRef> = sources
        .iter()
        .map(|s| resolve_endpoint_ref(&store, s))
        .collect();
    let resolved_targets: Vec<ResolvedEndpointRef> = targets
        .iter()
        .map(|t| resolve_endpoint_ref(&store, t))
        .collect();

    let mut items: Vec<Value> = Vec::new();
    let mut seen: HashSet<(String, String, String, String, i64)> = HashSet::new();

    for src in &resolved_sources {
        for tgt in &resolved_targets {
            if items.len() >= MAX_EVIDENCE_ITEMS {
                break;
            }
            let before_pair = items.len();
            let include_tests =
                edge_kind.and_then(RelationshipKind::from_label) == Some(RelationshipKind::Tests)
                    || src.is_test_unit
                    || tgt.is_test_unit;
            collect_direct_pair_evidence(
                &store,
                src,
                tgt,
                include_tests,
                &mut seen,
                &mut items,
                MAX_EVIDENCE_ITEMS,
            );
            if items.len() < MAX_EVIDENCE_ITEMS {
                collect_topic_reverse_evidence(
                    &store,
                    src,
                    tgt,
                    &mut seen,
                    &mut items,
                    MAX_EVIDENCE_ITEMS,
                );
            }
            if items.len() == before_pair && items.len() < MAX_EVIDENCE_ITEMS {
                collect_package_implemented_by_evidence(
                    &store,
                    src,
                    tgt,
                    &mut seen,
                    &mut items,
                    MAX_EVIDENCE_ITEMS,
                );
            }
            if items.len() == before_pair && items.len() < MAX_EVIDENCE_ITEMS {
                collect_lifted_via_library_evidence(
                    &store,
                    src,
                    tgt,
                    include_tests,
                    &mut seen,
                    &mut items,
                    MAX_EVIDENCE_ITEMS,
                );
            }
        }
    }

    Ok(json!({
        "sourceId": primary_src,
        "targetId": primary_tgt,
        "edgeKind": edge_kind.unwrap_or("UNSPECIFIED"),
        "totalCount": items.len(),
        "evidenceCount": items.len(),
        "evidenceTruncated": false,
        "confidence": "inferred",
        "items": items,
        "warnings": []
    }))
}

fn nested_child_prefixes(store: &GraphStore, parent_prefix_lower: &str) -> Vec<String> {
    let parent = parent_prefix_lower.replace('\\', "/").trim_matches('/').to_owned();
    if parent.is_empty() {
        return Vec::new();
    }
    let parent_slash = format!("{parent}/");
    let wk_sql = node_kinds_in_sql(PROJECT_AND_WORKLOAD_KINDS);
    let rows = store
        .execute_sql(
            &format!(
                "SELECT coalesce(path, file_path, '') FROM nodes WHERE kind IN ({wk_sql});"
            ),
            &BTreeMap::new(),
        )
        .map(|r| r.rows)
        .unwrap_or_default();
    let mut children = Vec::new();
    for r in rows {
        let raw = r.first().and_then(Value::as_str).unwrap_or("");
        let dir = normalize_manifest_dir(raw).to_ascii_lowercase();
        if dir.starts_with(&parent_slash) && dir.len() > parent_slash.len() {
            children.push(format!("{dir}/"));
        }
    }
    children
}

fn path_in_unit_scope(fp: &str, prefix_lower: &str, child_prefixes: &[String]) -> bool {
    let p = fp.replace('\\', "/").trim_matches('/').to_ascii_lowercase();
    let pref = prefix_lower.replace('\\', "/").trim_matches('/').to_owned();
    if p.is_empty() || pref.is_empty() {
        return false;
    }
    let in_pref = p == pref || p.starts_with(&format!("{pref}/"));
    if !in_pref {
        return false;
    }
    !child_prefixes
        .iter()
        .any(|cp| p == cp.trim_end_matches('/') || p.starts_with(cp))
}

fn collect_direct_pair_evidence(
    store: &GraphStore,
    src: &ResolvedEndpointRef,
    tgt: &ResolvedEndpointRef,
    include_tests: bool,
    seen: &mut HashSet<(String, String, String, String, i64)>,
    items: &mut Vec<Value>,
    cap: usize,
) {
    let src_pref = src.prefix_lower.replace('\\', "/").trim_matches('/').to_owned();
    let tgt_pref = tgt.prefix_lower.replace('\\', "/").trim_matches('/').to_owned();
    let src_children = if src_pref.is_empty() {
        Vec::new()
    } else {
        nested_child_prefixes(store, &src_pref)
    };
    let tgt_children = if tgt_pref.is_empty() {
        Vec::new()
    } else {
        nested_child_prefixes(store, &tgt_pref)
    };

    let (sp_like, sp_bs_like, eq_sp, eq_sp_bs) = if src_pref.is_empty() {
        (
            "\u{ffff}".to_owned(),
            "\u{ffff}".to_owned(),
            "\u{ffff}".to_owned(),
            "\u{ffff}".to_owned(),
        )
    } else {
        let bs = src_pref.replace('/', "\\");
        (
            format!("{src_pref}/%"),
            format!("{bs}\\%"),
            src_pref.clone(),
            bs,
        )
    };
    let (tp_like, tp_bs_like, eq_tp, eq_tp_bs) = if tgt_pref.is_empty() {
        (
            "\u{ffff}".to_owned(),
            "\u{ffff}".to_owned(),
            "\u{ffff}".to_owned(),
            "\u{ffff}".to_owned(),
        )
    } else {
        let bs = tgt_pref.replace('/', "\\");
        (
            format!("{tgt_pref}/%"),
            format!("{bs}\\%"),
            tgt_pref.clone(),
            bs,
        )
    };

    let mut params = BTreeMap::new();
    params.insert("sp".into(), json!(sp_like));
    params.insert("sp_bs".into(), json!(sp_bs_like));
    params.insert("eq_sp".into(), json!(eq_sp));
    params.insert("eq_sp_bs".into(), json!(eq_sp_bs));
    params.insert("sn".into(), json!(&src.clean_lower));
    params.insert("raw_s".into(), json!(&src.raw_lower));
    params.insert("tp".into(), json!(tp_like));
    params.insert("tp_bs".into(), json!(tp_bs_like));
    params.insert("eq_tp".into(), json!(eq_tp));
    params.insert("eq_tp_bs".into(), json!(eq_tp_bs));
    params.insert("tn".into(), json!(&tgt.clean_lower));
    params.insert("raw_t".into(), json!(&tgt.raw_lower));

    let test_filter_sql = if include_tests {
        String::new()
    } else {
        let test_kind = NodeKind::Test.id();
        format!(
            " AND a.kind <> {test_kind} AND b.kind <> {test_kind} \
              AND coalesce(CAST(json_extract(a.properties, '$.is_test') AS TEXT), '') NOT IN ('1', 'true') \
              AND coalesce(CAST(json_extract(b.properties, '$.is_test') AS TEXT), '') NOT IN ('1', 'true')"
        )
    };
    let a_fp = resolved_fp_sql("a");
    let b_fp = resolved_fp_sql("b");

    // Push indexed edge-endpoint constraints into SQLite so it seeks `idx_edges_to_kind_from`
    // or `idx_edges_from_kind_to` instead of scanning the full `edges` table.
    let tgt_res_nids = resolve_fast_resource_nids(store, tgt);
    let src_res_nids = if tgt_res_nids.is_empty() {
        resolve_fast_resource_nids(store, src)
    } else {
        Vec::new()
    };
    let edge_anchor_sql = if !tgt_res_nids.is_empty() {
        format!("e.to_id IN ({}) AND ", join_i64_csv(&tgt_res_nids))
    } else if !src_res_nids.is_empty() {
        format!("e.from_id IN ({}) AND ", join_i64_csv(&src_res_nids))
    } else if let Some(scoped_src) = resolve_scoped_source_nids(store, src) {
        if scoped_src.is_empty() {
            return;
        }
        format!("e.from_id IN ({}) AND ", join_i64_csv(&scoped_src))
    } else {
        String::new()
    };

    let sql = format!(
        "SELECT a.id, coalesce(a.name, a.id), {a_fp}, json(a.properties), \
                e.kind, coalesce(b.name, b.id), b.kind, json(b.properties), json(e.properties), \
                {b_fp} \
         FROM edges e \
         JOIN nodes a ON a.nid = e.from_id \
         JOIN nodes b ON b.nid = e.to_id \
         WHERE {edge_anchor_sql}(lower({a_fp}) LIKE @sp \
                OR lower({a_fp}) LIKE @sp_bs \
                OR lower({a_fp}) = @eq_sp \
                OR lower({a_fp}) = @eq_sp_bs \
                OR lower(coalesce(a.name, '')) = @sn \
                OR lower(a.id) = @raw_s) \
           AND (lower({b_fp}) LIKE @tp \
                OR lower({b_fp}) LIKE @tp_bs \
                OR lower({b_fp}) = @eq_tp \
                OR lower({b_fp}) = @eq_tp_bs \
                OR lower(coalesce(b.name, '')) = @tn \
                OR lower(b.id) = @raw_t) \
           AND a.nid != b.nid{test_filter_sql} \
         ORDER BY ({a_fp} = '') ASC, a.kind DESC \
         LIMIT 100;"
    );
    let rows = store.execute_sql(&sql, &params).map(|r| r.rows).unwrap_or_default();

    for r in rows {
        if items.len() >= cap {
            break;
        }
        let aid = r.first().and_then(Value::as_str).unwrap_or("");
        let aname = r.get(1).and_then(Value::as_str).unwrap_or(&src.clean_lower);
        let fp = r.get(2).and_then(Value::as_str).unwrap_or(&src.prefix);
        if !fp.is_empty()
            && (fp.contains('/') || fp.contains('\\'))
            && !src_children.is_empty()
            && !path_in_unit_scope(fp, &src_pref, &src_children)
        {
            continue;
        }
        if !tgt_children.is_empty() {
            let b_fp = r.get(9).and_then(Value::as_str).unwrap_or("");
            if !b_fp.is_empty()
                && (b_fp.contains('/') || b_fp.contains('\\'))
                && !path_in_unit_scope(b_fp, &tgt_pref, &tgt_children)
            {
                continue;
            }
        }
        let aprops = parse_props_obj(r.get(3));
        let rel_id = r.get(4).and_then(Value::as_i64).unwrap_or(0) as i32;
        let rel_enum = RelationshipKind::from_id(rel_id);
        let rel_str = decode_rel_kind(rel_id).unwrap_or("CALLS");
        let bname = r.get(5).and_then(Value::as_str).unwrap_or(&tgt.clean_lower);
        let bkind_id = r.get(6).and_then(Value::as_i64).unwrap_or(0) as i32;
        let bkind_enum = NodeKind::from_id(bkind_id);
        let bprops = parse_props_obj(r.get(7));
        let eprops = parse_props_obj(r.get(8));

        let ls = extract_i64(&eprops, "line")
            .filter(|&n| n > 0)
            .or_else(|| extract_i64(&aprops, "start_line").filter(|&n| n > 0))
            .unwrap_or(1)
            .max(1);
        let le = extract_i64(&eprops, "line_end")
            .filter(|&n| n > 0)
            .or_else(|| extract_i64(&aprops, "end_line").filter(|&n| n > 0))
            .unwrap_or(ls)
            .max(ls);
        let is_pub_rel = matches!(
            rel_enum,
            Some(
                RelationshipKind::PublishesTo
                    | RelationshipKind::PublishedBy
                    | RelationshipKind::Publishes
                    | RelationshipKind::Produces
            )
        );
        let is_sub_rel = matches!(
            rel_enum,
            Some(
                RelationshipKind::SubscribesTo
                    | RelationshipKind::SubscribedBy
                    | RelationshipKind::Subscribes
                    | RelationshipKind::Consumes
            )
        );
        let op = if bkind_enum == Some(NodeKind::Endpoint) {
            bprops
                .get("http_method")
                .or_else(|| bprops.get("method"))
                .or_else(|| eprops.get("method"))
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .unwrap_or(rel_str)
        } else if bkind_enum == Some(NodeKind::Topic) || is_pub_rel || is_sub_rel {
            if is_pub_rel {
                "PUBLISH"
            } else if is_sub_rel {
                "SUBSCRIBE"
            } else {
                rel_str
            }
        } else {
            eprops
                .get("operation")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .unwrap_or(rel_str)
        };
        if !seen.insert((
            aid.to_owned(),
            op.to_owned(),
            bname.to_owned(),
            fp.to_owned(),
            ls,
        )) {
            continue;
        }
        let ev_kind = eprops
            .get("evidence_kind")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| classify_evidence_kind(rel_enum, bkind_enum));
        items.push(json!({
            "id": aid,
            "kind": ev_kind,
            "title": format!("{aname} → {bname}"),
            "operation": op,
            "filePath": fp,
            "lineStart": ls,
            "lineEnd": le,
            "confidence": if eprops.contains_key("evidence_kind") || eprops.contains_key("line") {
                "recorded"
            } else {
                "inferred"
            },
            "callerSymbol": aname,
            "targetSymbol": bname,
            "serviceName": src.clean_lower,
            "reason": format!("Cross-component {rel_str} from '{}' to '{bname}' ({})", src.clean_lower, tgt.clean_lower)
        }));
    }
}

fn collect_topic_reverse_evidence(
    store: &GraphStore,
    src: &ResolvedEndpointRef,
    tgt: &ResolvedEndpointRef,
    seen: &mut HashSet<(String, String, String, String, i64)>,
    items: &mut Vec<Value>,
    cap: usize,
) {
    // Indexed pre-filter on Topic/Message nodes (~5-50 rows via `idx_nodes_kind`):
    // returns in < 0.2ms for all non-topic edges instead of scanning the entire `edges` table.
    let topic_kind = NodeKind::Topic.id();
    let msg_kind = NodeKind::Message.id();
    let mut topic_params = BTreeMap::new();
    topic_params.insert("sn".into(), json!(&src.clean_lower));
    topic_params.insert("raw_s".into(), json!(&src.raw_lower));
    topic_params.insert("tn".into(), json!(&tgt.clean_lower));
    topic_params.insert("raw_t".into(), json!(&tgt.raw_lower));
    let topic_rows = store
        .execute_sql(
            &format!(
                "SELECT nid, id, coalesce(name, id) FROM nodes \
                 WHERE kind IN ({topic_kind}, {msg_kind}) \
                   AND (lower(coalesce(name, '')) IN (@sn, @tn) OR lower(id) IN (@raw_s, @raw_t)) \
                 LIMIT 32;"
            ),
            &topic_params,
        )
        .map(|r| r.rows)
        .unwrap_or_default();
    if topic_rows.is_empty() {
        return;
    }

    let topic_nids: Vec<i64> = topic_rows
        .iter()
        .filter_map(|r| r.first().and_then(Value::as_i64))
        .collect();
    let topic_csv = join_i64_csv(&topic_nids);

    let pub_by = RelationshipKind::PublishedBy.id();
    let sub_by = RelationshipKind::SubscribedBy.id();
    let pub_to = RelationshipKind::PublishesTo.id();
    let sub_to = RelationshipKind::SubscribesTo.id();
    let pub_rel = RelationshipKind::Publishes.id();
    let sub_rel = RelationshipKind::Subscribes.id();
    let produces = RelationshipKind::Produces.id();
    let consumes = RelationshipKind::Consumes.id();
    let sym_fp = resolved_fp_sql("sym");

    // Two index-backed queries: `idx_edges_from_kind_to` for reverse edges and
    // `idx_edges_to_kind_from` for forward edges (microseconds instead of full table scan).
    let sql = format!(
        "SELECT sym.id, coalesce(sym.name, sym.id), {sym_fp}, \
                json(sym.properties), e.kind, coalesce(t.name, t.id), json(e.properties), t.id \
         FROM edges e \
         JOIN nodes t ON t.nid = e.from_id \
         JOIN nodes sym ON sym.nid = e.to_id \
         WHERE e.from_id IN ({topic_csv}) AND e.kind IN ({pub_by}, {sub_by}) AND sym.nid != t.nid \
         UNION ALL \
         SELECT sym.id, coalesce(sym.name, sym.id), {sym_fp}, \
                json(sym.properties), e.kind, coalesce(t.name, t.id), json(e.properties), t.id \
         FROM edges e \
         JOIN nodes t ON t.nid = e.to_id \
         JOIN nodes sym ON sym.nid = e.from_id \
         WHERE e.to_id IN ({topic_csv}) \
           AND e.kind IN ({pub_to}, {sub_to}, {pub_rel}, {sub_rel}, {produces}, {consumes}) \
           AND sym.nid != t.nid \
         LIMIT 250;"
    );
    let rows = store
        .execute_sql(&sql, &BTreeMap::new())
        .map(|r| r.rows)
        .unwrap_or_default();

    for r in rows {
        if items.len() >= cap {
            break;
        }
        let sid = r.first().and_then(Value::as_str).unwrap_or("");
        let sname = r.get(1).and_then(Value::as_str).unwrap_or("");
        let fp = r.get(2).and_then(Value::as_str).unwrap_or("");
        let props = parse_props_obj(r.get(3));
        let rel_id = r.get(4).and_then(Value::as_i64).unwrap_or(0) as i32;
        let tname = r.get(5).and_then(Value::as_str).unwrap_or("");
        let eprops = parse_props_obj(r.get(6));
        let tid = r.get(7).and_then(Value::as_str).unwrap_or("");

        let topic_is_tgt =
            tname.eq_ignore_ascii_case(&tgt.clean_lower) || tid.eq_ignore_ascii_case(&tgt.raw_lower);
        let topic_is_src =
            tname.eq_ignore_ascii_case(&src.clean_lower) || tid.eq_ignore_ascii_case(&src.raw_lower);
        let matches_pair = (topic_is_tgt && node_matches_endpoint(sid, sname, fp, src, &[]))
            || (topic_is_src && node_matches_endpoint(sid, sname, fp, tgt, &[]));
        if !matches_pair {
            continue;
        }

        let is_publish =
            rel_id == pub_by || rel_id == pub_to || rel_id == pub_rel || rel_id == produces;
        let op = if is_publish { "PUBLISH" } else { "SUBSCRIBE" };
        let ls = extract_i64(&eprops, "line")
            .filter(|&n| n > 0)
            .or_else(|| extract_i64(&props, "start_line").filter(|&n| n > 0))
            .unwrap_or(1)
            .max(1);
        let le = extract_i64(&eprops, "line_end")
            .filter(|&n| n > 0)
            .or_else(|| extract_i64(&props, "end_line").filter(|&n| n > 0))
            .unwrap_or(ls)
            .max(ls);
        if !seen.insert((
            sid.to_owned(),
            op.to_owned(),
            tname.to_owned(),
            fp.to_owned(),
            ls,
        )) {
            continue;
        }
        let verb = if is_publish { "Publishes" } else { "Subscribes" };
        items.push(json!({
            "id": sid,
            "kind": "topic",
            "title": format!("{verb} {tname}"),
            "operation": op,
            "filePath": fp,
            "lineStart": ls,
            "lineEnd": le,
            "confidence": "recorded",
            "callerSymbol": sname,
            "targetSymbol": tname,
            "serviceName": src.clean_lower,
            "reason": format!("'{sname}' {verb} topic '{tname}'")
        }));
    }
}

fn collect_package_implemented_by_evidence(
    store: &GraphStore,
    src: &ResolvedEndpointRef,
    tgt: &ResolvedEndpointRef,
    seen: &mut HashSet<(String, String, String, String, i64)>,
    items: &mut Vec<Value>,
    cap: usize,
) {
    let mut params = BTreeMap::new();
    params.insert("sp".into(), json!(format!("{}%", src.prefix_lower)));
    params.insert("sn".into(), json!(src.clean_lower));
    params.insert("sraw".into(), json!(src.raw_lower));
    params.insert("tp".into(), json!(format!("{}%", tgt.prefix_lower)));
    params.insert("tn".into(), json!(tgt.clean_lower));
    params.insert("traw".into(), json!(tgt.raw_lower));

    let depends_on = RelationshipKind::DependsOn.id();
    let implemented_by = RelationshipKind::ImplementedBy.id();
    let pkg_kind = NodeKind::Package.id();
    let sql = format!(
        "SELECT p1.id, coalesce(p1.name, p1.id), coalesce(p1.file_path, p1.path, ''), \
                coalesce(pkg.name, pkg.id), coalesce(p2.name, p2.id) \
         FROM edges e1 \
         JOIN nodes p1 ON p1.nid = e1.from_id \
         JOIN nodes pkg ON pkg.nid = e1.to_id \
         JOIN edges e2 ON e2.from_id = pkg.nid \
         JOIN nodes p2 ON p2.nid = e2.to_id \
         WHERE e1.kind = {depends_on} AND pkg.kind = {pkg_kind} AND e2.kind = {implemented_by} \
           AND (lower(coalesce(p1.file_path, p1.path, p1.name, '')) LIKE @sp \
                OR lower(coalesce(p1.name, '')) = @sn \
                OR lower(p1.id) = @sraw) \
           AND (lower(coalesce(p2.file_path, p2.path, p2.name, '')) LIKE @tp \
                OR lower(coalesce(p2.name, '')) = @tn \
                OR lower(p2.id) = @traw) \
           AND p1.nid != p2.nid \
         LIMIT 50;"
    );
    let rows = store.execute_sql(&sql, &params).map(|r| r.rows).unwrap_or_default();

    for r in rows {
        if items.len() >= cap {
            break;
        }
        let p1_id = r.first().and_then(Value::as_str).unwrap_or("");
        let p1_name = r.get(1).and_then(Value::as_str).unwrap_or(&src.clean_lower);
        let p1_path = r.get(2).and_then(Value::as_str).unwrap_or(&src.prefix);
        let pkg_name = r.get(3).and_then(Value::as_str).unwrap_or("");
        let p2_name = r.get(4).and_then(Value::as_str).unwrap_or(&tgt.clean_lower);
        if !seen.insert((
            p1_id.to_owned(),
            "DEPENDS_ON".to_owned(),
            pkg_name.to_owned(),
            p1_path.to_owned(),
            0,
        )) {
            continue;
        }
        items.push(json!({
            "id": p1_id,
            "kind": "import",
            "title": format!("Depends on package {pkg_name}"),
            "operation": "DEPENDS_ON",
            "filePath": p1_path,
            "confidence": "inferred",
            "callerSymbol": p1_name,
            "targetSymbol": pkg_name,
            "serviceName": src.clean_lower,
            "reason": format!("Project '{p1_name}' depends on workspace package '{pkg_name}' implemented by '{p2_name}'")
        }));
    }
}

/// Resolves evidence for architecture edges that were lifted through shared workspace libraries
/// (e.g. `Service -[:DEPENDS_ON]-> SharedMessagingLib -[:PUBLISHES_TO]-> Topic` or reverse
/// `Topic -> Service` subscriptions via a shared library).
///
/// Uses a single indexed lookup on the resource target (O(log N) via `idx_edges_to_kind_from`)
/// and matches all dependent library scopes in memory to avoid N× full scans.
fn collect_lifted_via_library_evidence(
    store: &GraphStore,
    src: &ResolvedEndpointRef,
    tgt: &ResolvedEndpointRef,
    include_tests: bool,
    seen: &mut HashSet<(String, String, String, String, i64)>,
    items: &mut Vec<Value>,
    cap: usize,
) {
    let tgt_res_nids = resolve_fast_resource_nids(store, tgt);
    if !tgt_res_nids.is_empty() {
        let src_deps = collect_dependent_workspace_units(store, src, 24);
        if !src_deps.is_empty() {
            collect_lifted_into_resource_nids(
                store,
                &src_deps,
                &tgt_res_nids,
                tgt,
                include_tests,
                seen,
                items,
                cap,
            );
            return;
        }
    }

    // Reverse canonical event-flow (`Topic -> Service`) where `src` is the resource and `tgt`
    // subscribes via a workspace library it depends on.
    let src_res_nids = resolve_fast_resource_nids(store, src);
    if !src_res_nids.is_empty() {
        let tgt_deps = collect_dependent_workspace_units(store, tgt, 24);
        if !tgt_deps.is_empty() {
            collect_lifted_into_resource_nids(
                store,
                &tgt_deps,
                &src_res_nids,
                src,
                include_tests,
                seen,
                items,
                cap,
            );
            return;
        }
    }

    // Non-resource lifted service calls: bounded to 8 direct workspace dependencies.
    let src_deps = collect_dependent_workspace_units(store, src, 8);
    for dep in &src_deps {
        if items.len() >= cap {
            break;
        }
        let before = items.len();
        collect_direct_pair_evidence(store, &dep.endpoint, tgt, include_tests, seen, items, cap);
        annotate_via_dependency(&mut items[before..], &dep.name);
    }
}

#[allow(clippy::too_many_arguments)]
fn collect_lifted_into_resource_nids(
    store: &GraphStore,
    deps: &[DependentWorkspaceUnit],
    resource_nids: &[i64],
    resource_ref: &ResolvedEndpointRef,
    include_tests: bool,
    seen: &mut HashSet<(String, String, String, String, i64)>,
    items: &mut Vec<Value>,
    cap: usize,
) {
    let res_csv = join_i64_csv(resource_nids);
    let pub_by = RelationshipKind::PublishedBy.id();
    let sub_by = RelationshipKind::SubscribedBy.id();
    let a_fp = resolved_fp_sql("a");
    let test_filter_sql = if include_tests {
        String::new()
    } else {
        let test_kind = NodeKind::Test.id();
        format!(
            " AND a.kind <> {test_kind} \
              AND coalesce(CAST(json_extract(a.properties, '$.is_test') AS TEXT), '') NOT IN ('1', 'true')"
        )
    };
    let sql = format!(
        "SELECT a.id, coalesce(a.name, a.id), {a_fp}, json(a.properties), \
                e.kind, coalesce(b.name, b.id), b.kind, json(b.properties), json(e.properties) \
         FROM edges e \
         JOIN nodes a ON a.nid = e.from_id \
         JOIN nodes b ON b.nid = e.to_id \
         WHERE e.to_id IN ({res_csv}) AND a.nid != b.nid{test_filter_sql} \
         UNION ALL \
         SELECT a.id, coalesce(a.name, a.id), {a_fp}, json(a.properties), \
                e.kind, coalesce(b.name, b.id), b.kind, json(b.properties), json(e.properties) \
         FROM edges e \
         JOIN nodes b ON b.nid = e.from_id \
         JOIN nodes a ON a.nid = e.to_id \
         WHERE e.from_id IN ({res_csv}) AND e.kind IN ({pub_by}, {sub_by}) AND a.nid != b.nid{test_filter_sql} \
         LIMIT 250;"
    );
    let rows = store
        .execute_sql(&sql, &BTreeMap::new())
        .map(|r| r.rows)
        .unwrap_or_default();

    for r in rows {
        if items.len() >= cap {
            break;
        }
        let aid = r.first().and_then(Value::as_str).unwrap_or("");
        let aname = r.get(1).and_then(Value::as_str).unwrap_or("");
        let fp = r.get(2).and_then(Value::as_str).unwrap_or("");
        let Some(matched_dep) = deps
            .iter()
            .find(|d| node_matches_endpoint(aid, aname, fp, &d.endpoint, &[]))
        else {
            continue;
        };
        let aprops = parse_props_obj(r.get(3));
        let rel_id = r.get(4).and_then(Value::as_i64).unwrap_or(0) as i32;
        let rel_enum = RelationshipKind::from_id(rel_id);
        let rel_str = decode_rel_kind(rel_id).unwrap_or("CALLS");
        let bname = r.get(5).and_then(Value::as_str).unwrap_or(&resource_ref.clean_lower);
        let bkind_enum = NodeKind::from_id(r.get(6).and_then(Value::as_i64).unwrap_or(0) as i32);
        let eprops = parse_props_obj(r.get(8));
        let ls = extract_i64(&eprops, "line")
            .filter(|&n| n > 0)
            .or_else(|| extract_i64(&aprops, "start_line").filter(|&n| n > 0))
            .unwrap_or(1)
            .max(1);
        let le = extract_i64(&eprops, "line_end")
            .filter(|&n| n > 0)
            .or_else(|| extract_i64(&aprops, "end_line").filter(|&n| n > 0))
            .unwrap_or(ls)
            .max(ls);
        let is_pub = matches!(
            rel_enum,
            Some(
                RelationshipKind::PublishesTo
                    | RelationshipKind::PublishedBy
                    | RelationshipKind::Publishes
                    | RelationshipKind::Produces
            )
        );
        let is_sub = matches!(
            rel_enum,
            Some(
                RelationshipKind::SubscribesTo
                    | RelationshipKind::SubscribedBy
                    | RelationshipKind::Subscribes
                    | RelationshipKind::Consumes
            )
        );
        let op = if is_pub {
            "PUBLISH"
        } else if is_sub {
            "SUBSCRIBE"
        } else {
            eprops
                .get("operation")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .unwrap_or(rel_str)
        };
        if !seen.insert((
            aid.to_owned(),
            op.to_owned(),
            bname.to_owned(),
            fp.to_owned(),
            ls,
        )) {
            continue;
        }
        let ev_kind = eprops
            .get("evidence_kind")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| classify_evidence_kind(rel_enum, bkind_enum));
        items.push(json!({
            "id": aid,
            "kind": ev_kind,
            "title": format!("{aname} → {bname}"),
            "operation": op,
            "filePath": fp,
            "lineStart": ls,
            "lineEnd": le,
            "confidence": "inferred",
            "callerSymbol": aname,
            "targetSymbol": bname,
            "serviceName": matched_dep.endpoint.clean_lower,
            "reason": format!(
                "Via dependency '{}': {rel_str} from '{aname}' to '{bname}'",
                matched_dep.name
            )
        }));
    }
}

struct DependentWorkspaceUnit {
    name: String,
    endpoint: ResolvedEndpointRef,
}

fn annotate_via_dependency(slice: &mut [Value], dep_name: &str) {
    for item in slice {
        if let Some(obj) = item.as_object_mut() {
            let prev = obj
                .get("reason")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_owned();
            let reason = if prev.is_empty() {
                format!("Via dependency '{dep_name}'")
            } else {
                format!("Via dependency '{dep_name}': {prev}")
            };
            obj.insert("reason".to_owned(), Value::String(reason));
            obj.insert("confidence".to_owned(), Value::String("inferred".to_owned()));
        }
    }
}

fn collect_dependent_workspace_units(
    store: &GraphStore,
    unit: &ResolvedEndpointRef,
    max_units: usize,
) -> Vec<DependentWorkspaceUnit> {
    let wk_sql = node_kinds_in_sql(PROJECT_AND_WORKLOAD_KINDS);
    let test_suite_kind = NodeKind::TestSuite.id();
    let mut params = BTreeMap::new();
    params.insert("raw".into(), json!(&unit.raw_lower));
    params.insert("q".into(), json!(&unit.clean_lower));
    let seed_rows = store
        .execute_sql(
            &format!(
                "SELECT nid FROM nodes \
                 WHERE kind IN ({wk_sql}) AND (lower(id) = @raw OR lower(name) = @q) \
                 ORDER BY CASE WHEN lower(id) = @raw THEN 0 ELSE 1 END ASC, \
                          CASE WHEN kind = {test_suite_kind} THEN 1 ELSE 0 END ASC \
                 LIMIT 4;"
            ),
            &params,
        )
        .map(|r| r.rows)
        .unwrap_or_default();
    if seed_rows.is_empty() {
        return Vec::new();
    }

    let mut visited: HashSet<i64> = seed_rows
        .iter()
        .filter_map(|r| r.first().and_then(Value::as_i64))
        .collect();
    let mut frontier: Vec<i64> = visited.iter().copied().collect();
    let mut out: Vec<DependentWorkspaceUnit> = Vec::new();

    let depends_on = RelationshipKind::DependsOn.id();
    let library_rel = RelationshipKind::Library.id();
    let references = RelationshipKind::References.id();
    let implemented_by = RelationshipKind::ImplementedBy.id();
    let pkg_kind = NodeKind::Package.id();

    for _ in 0..3 {
        if frontier.is_empty() || out.len() >= max_units {
            break;
        }
        let ids_csv = join_i64_csv(&frontier);
        let sql = format!(
            "SELECT DISTINCT d.nid, d.id, coalesce(d.name, d.id), \
                    coalesce(d.path, d.file_path, d.name, ''), d.kind, \
                    json_extract(d.properties, '$.is_test') \
             FROM edges e \
             JOIN nodes d ON d.nid = e.to_id \
             WHERE e.from_id IN ({ids_csv}) AND e.kind IN ({depends_on}, {library_rel}, {references}) \
               AND d.kind IN ({wk_sql}) \
             UNION \
             SELECT DISTINCT d.nid, d.id, coalesce(d.name, d.id), \
                    coalesce(d.path, d.file_path, d.name, ''), d.kind, \
                    json_extract(d.properties, '$.is_test') \
             FROM edges e1 \
             JOIN nodes pkg ON pkg.nid = e1.to_id \
             JOIN edges e2 ON e2.from_id = pkg.nid \
             JOIN nodes d ON d.nid = e2.to_id \
             WHERE e1.from_id IN ({ids_csv}) AND e1.kind = {depends_on} \
               AND pkg.kind = {pkg_kind} AND e2.kind = {implemented_by} \
               AND d.kind IN ({wk_sql}) \
             LIMIT 32;"
        );
        let rows = store
            .execute_sql(&sql, &BTreeMap::new())
            .map(|r| r.rows)
            .unwrap_or_default();
        let mut next_frontier = Vec::new();
        for row in rows {
            let Some(nid) = row.first().and_then(Value::as_i64) else {
                continue;
            };
            if !visited.insert(nid) {
                continue;
            }
            let dep_id = row.get(1).and_then(Value::as_str).unwrap_or("").to_owned();
            let dep_name = row.get(2).and_then(Value::as_str).unwrap_or("").to_owned();
            let raw_path = row.get(3).and_then(Value::as_str).unwrap_or("");
            let prefix = if raw_path.is_empty() {
                strip_ui_prefix(&dep_id)
            } else {
                normalize_manifest_dir(raw_path)
            };
            let is_test = row.get(4).and_then(Value::as_i64) == Some(i64::from(test_suite_kind))
                || matches!(row.get(5), Some(Value::Bool(true)))
                || matches!(row.get(5), Some(Value::Number(n)) if n.as_i64() == Some(1));
            if !dep_id.is_empty() {
                let clean_lower = strip_ui_prefix(&dep_name).to_ascii_lowercase();
                let prefix_lower = prefix.to_ascii_lowercase();
                out.push(DependentWorkspaceUnit {
                    name: dep_name,
                    endpoint: ResolvedEndpointRef {
                        raw_lower: dep_id.to_ascii_lowercase(),
                        raw_exact: dep_id,
                        clean_lower,
                        prefix,
                        prefix_lower,
                        is_project_unit: true,
                        is_test_unit: is_test,
                    },
                });
                next_frontier.push(nid);
                if out.len() >= max_units {
                    break;
                }
            }
        }
        frontier = next_frontier;
    }
    out
}

fn build_node_evidence(
    ctx: &ServerContext,
    ids: &[String],
    requested_kind: Option<&str>,
) -> Result<Value, String> {
    let store = ctx.open_store()?;
    const MAX_NODE_EVIDENCE: usize = 150;
    if let Ok(Some(recorded)) =
        ce_analysis::resolve_recorded_node_evidence(&store, ids, requested_kind, MAX_NODE_EVIDENCE)
    {
        return serde_json::to_value(recorded).map_err(|e| e.to_string());
    }
    let primary = ids.first().map_or("", String::as_str);
    let wk_sql = node_kinds_in_sql(PROJECT_AND_WORKLOAD_KINDS);
    let ep_kinds = node_kinds_in_sql(&[
        NodeKind::Endpoint,
        NodeKind::EntryPoint,
        NodeKind::Job,
        NodeKind::Topic,
    ]);

    let mut primary_node_kind = requested_kind
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned);
    let mut primary_node_name: Option<String> = None;
    let mut items: Vec<Value> = Vec::new();
    let mut seen: HashSet<(String, String, String, i64)> = HashSet::new();

    for raw_id in ids {
        if items.len() >= MAX_NODE_EVIDENCE {
            break;
        }
        let clean = strip_ui_prefix(raw_id);
        if clean.is_empty() {
            continue;
        }
        let pref = resolve_unit_path_prefix(&store, raw_id);

        let mut params = BTreeMap::new();
        params.insert("raw".into(), json!(raw_id.trim().to_ascii_lowercase()));
        params.insert("q".into(), json!(clean.to_ascii_lowercase()));
        params.insert("pref".into(), json!(format!("{}/%", pref.to_ascii_lowercase())));
        params.insert("exact_pref".into(), json!(pref.to_ascii_lowercase()));

        let n_fp = resolved_fp_sql("n");
        params.insert("raw_exact".into(), json!(raw_id.trim()));
        params.insert("clean_exact".into(), json!(&clean));
        let res_sql = node_kinds_in_sql(FAST_RESOURCE_NODE_KINDS);
        let mut meta_rows = store
            .execute_sql(
                &format!(
                    "SELECT n.id, n.kind, coalesce(n.name, n.id), {n_fp} \
                     FROM nodes n WHERE n.id IN (@raw_exact, @clean_exact) \
                     ORDER BY CASE WHEN n.kind IN ({wk_sql}) THEN 0 ELSE 1 END LIMIT 1;"
                ),
                &params,
            )
            .map(|r| r.rows)
            .unwrap_or_default();
        if meta_rows.is_empty() {
            meta_rows = store
                .execute_sql(
                    &format!(
                        "SELECT n.id, n.kind, coalesce(n.name, n.id), {n_fp} \
                         FROM nodes n \
                         WHERE n.kind IN ({wk_sql}, {res_sql}) \
                           AND (lower(n.id) = @raw OR lower(n.id) = @q OR lower(n.name) = @q) \
                         ORDER BY CASE WHEN n.kind IN ({wk_sql}) THEN 0 ELSE 1 END LIMIT 1;"
                    ),
                    &params,
                )
                .map(|r| r.rows)
                .unwrap_or_default();
        }

        let fallback_pref = if pref.contains(':') && !pref.contains('/') && !pref.contains('\\') {
            String::new()
        } else {
            pref.clone()
        };

        let (resolved_id, node_kind, node_name, manifest_path) = if let Some(m) = meta_rows.first()
        {
            let raw_fp = m.get(3).and_then(Value::as_str).unwrap_or("");
            let resolved_manifest = if !raw_fp.is_empty() {
                raw_fp.to_owned()
            } else {
                fallback_pref.clone()
            };
            (
                m.first().and_then(Value::as_str).unwrap_or(raw_id).to_owned(),
                decode_node_kind(m.get(1).and_then(Value::as_i64).unwrap_or(0) as i32)
                    .unwrap_or("Service")
                    .to_owned(),
                m.get(2)
                    .and_then(Value::as_str)
                    .unwrap_or(&clean)
                    .to_ascii_lowercase(),
                resolved_manifest,
            )
        } else {
            (
                raw_id.clone(),
                primary_node_kind
                    .clone()
                    .unwrap_or_else(|| "Service".to_owned()),
                clean.to_ascii_lowercase(),
                fallback_pref,
            )
        };

        if primary_node_name.is_none() {
            primary_node_name = Some(node_name.clone());
        }
        if primary_node_kind.is_none() {
            primary_node_kind = Some(node_kind.clone());
        }

        let child_fp = resolved_fp_sql("n");
        let child_rows = store
            .execute_sql(
                &format!(
                    "SELECT n.id, n.kind, coalesce(n.name, n.id), {child_fp}, json(n.properties) \
                     FROM nodes n \
                     WHERE n.kind IN ({ep_kinds}) \
                       AND (lower({child_fp}) LIKE @pref \
                            OR lower({child_fp}) = @exact_pref) \
                     LIMIT 100;"
                ),
                &params,
            )
            .map(|r| r.rows)
            .unwrap_or_default();

        for r in child_rows {
            if items.len() >= MAX_NODE_EVIDENCE {
                break;
            }
            let cid = r.first().and_then(Value::as_str).unwrap_or("");
            let ckind = decode_node_kind(r.get(1).and_then(Value::as_i64).unwrap_or(0) as i32)
                .unwrap_or("Endpoint");
            let cname = r.get(2).and_then(Value::as_str).unwrap_or("");
            let fp = r.get(3).and_then(Value::as_str).unwrap_or(&manifest_path);
            let props = parse_props_obj(r.get(4));
            let ls = extract_i64(&props, "start_line").unwrap_or(1).max(1);
            let method = props
                .get("http_method")
                .or_else(|| props.get("method"))
                .and_then(Value::as_str)
                .unwrap_or("ENDPOINT");
            if !seen.insert((cid.to_owned(), method.to_owned(), fp.to_owned(), ls)) {
                continue;
            }
            items.push(json!({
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
            }));
        }

        // ORM entity persistence evidence (`Type -[:PERSISTED_IN]-> Table`) under node scope
        let persisted_id = RelationshipKind::PersistedIn.id();
        let t_fp = resolved_fp_sql("t");
        let orm_rows = store
            .execute_sql(
                &format!(
                    "SELECT t.id, coalesce(t.name, t.id), {t_fp}, json(t.properties), \
                            coalesce(tbl.name, tbl.id) \
                     FROM edges e \
                     JOIN nodes t ON t.nid = e.from_id \
                     JOIN nodes tbl ON tbl.nid = e.to_id \
                     WHERE e.kind = {persisted_id} AND t.kind = {} AND tbl.kind = {} \
                       AND (lower({t_fp}) LIKE @pref \
                            OR lower({t_fp}) = @exact_pref) \
                     LIMIT 100;",
                    NodeKind::Type.id(),
                    NodeKind::Table.id()
                ),
                &params,
            )
            .map(|r| r.rows)
            .unwrap_or_default();
        for r in orm_rows {
            if items.len() >= MAX_NODE_EVIDENCE {
                break;
            }
            let tid = r.first().and_then(Value::as_str).unwrap_or("");
            let tname = r.get(1).and_then(Value::as_str).unwrap_or(tid);
            let fp = r.get(2).and_then(Value::as_str).unwrap_or(&manifest_path);
            let props = parse_props_obj(r.get(3));
            let tbl_name = r.get(4).and_then(Value::as_str).unwrap_or("");
            let ls = extract_i64(&props, "start_line").unwrap_or(1).max(1);
            if !seen.insert((tid.to_owned(), "ORM".to_owned(), fp.to_owned(), ls)) {
                continue;
            }
            items.push(json!({
                "id": tid,
                "kind": "orm",
                "title": format!("{tname} → {tbl_name}"),
                "operation": "PERSISTED_IN",
                "filePath": fp,
                "lineStart": ls,
                "lineEnd": ls,
                "confidence": "recorded",
                "callerSymbol": tname,
                "targetSymbol": tbl_name,
                "serviceName": node_name,
                "reason": format!("ORM entity '{tname}' mapped to table '{tbl_name}'")
            }));
        }

        if items.len() < MAX_NODE_EVIDENCE
            && seen.insert((
                resolved_id.clone(),
                "MANIFEST".to_owned(),
                manifest_path.clone(),
                0,
            ))
        {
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
        }
    }

    Ok(json!({
        "nodeId": primary,
        "nodeName": primary_node_name.unwrap_or_else(|| strip_ui_prefix(primary).to_ascii_lowercase()),
        "nodeKind": primary_node_kind.unwrap_or_else(|| "Service".to_owned()),
        "totalCount": items.len(),
        "items": items,
        "warnings": []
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
            "evidenceCount": 0,
            "evidenceTruncated": false,
            "confidence": "recorded",
            "items": []
        }));
    }
    if let Ok(Some(recorded)) =
        ce_analysis::resolve_recorded_database_evidence(&store, db_id, service, 150)
    {
        return serde_json::to_value(recorded).map_err(|e| e.to_string());
    }

    let svc_pref = service
        .filter(|s| !s.trim().is_empty())
        .map(|s| resolve_unit_path_prefix(&store, s).to_ascii_lowercase());

    let mut params = BTreeMap::new();
    let clean_low = clean.to_ascii_lowercase();
    let db_short = clean_low
        .rsplit_once('.')
        .map(|(_, s)| s.to_owned())
        .unwrap_or_else(|| clean_low.clone());
    params.insert("raw".into(), json!(db_id.trim().to_ascii_lowercase()));
    params.insert("exact".into(), json!(&clean_low));
    params.insert("short".into(), json!(&db_short));
    params.insert("dot_short".into(), json!(format!("%.{db_short}")));
    let q_kinds = node_kinds_in_sql(&[NodeKind::Query, NodeKind::Table]);
    let tgt_kinds = node_kinds_in_sql(&[
        NodeKind::Database,
        NodeKind::Table,
        NodeKind::Procedure,
        NodeKind::Query,
    ]);
    let db_filter = "(lower(tgt.id) = @raw OR lower(tgt.id) = @exact OR lower(coalesce(tgt.name, '')) = @exact OR lower(coalesce(tgt.name, '')) = @short OR lower(coalesce(tgt.name, '')) LIKE @dot_short)";

    // Pre-resolve matching target `nid`s via `idx_nodes_kind` (< 0.5ms) so every edge join below
    // uses `idx_edges_to_kind_from` / `idx_edges_from_kind_to` via `UNION ALL` instead of `OR` full scans.
    let tgt_nid_rows = store
        .execute_sql(
            &format!(
                "SELECT tgt.nid, tgt.kind FROM nodes tgt \
                 WHERE tgt.kind IN ({tgt_kinds}) AND {db_filter} LIMIT 64;"
            ),
            &params,
        )
        .map(|r| r.rows)
        .unwrap_or_default();
    let all_tgt_nids: Vec<i64> = tgt_nid_rows
        .iter()
        .filter_map(|r| r.first().and_then(Value::as_i64))
        .collect();
    let db_kind_id = i64::from(NodeKind::Database.id());
    let db_only_nids: Vec<i64> = tgt_nid_rows
        .iter()
        .filter(|r| r.get(1).and_then(Value::as_i64) == Some(db_kind_id))
        .filter_map(|r| r.first().and_then(Value::as_i64))
        .collect();

    // 1-hop accesses to Database/Table/Procedure/Query (excluding internal Database<->Table/Procedure hierarchy edges)
    let hier_rels = rel_kinds_in_sql(&[
        RelationshipKind::Contains,
        RelationshipKind::DependsOn,
        RelationshipKind::BelongsTo,
    ]);
    let tbl_proc_kinds = node_kinds_in_sql(&[NodeKind::Table, NodeKind::Procedure]);
    let src_fp = resolved_fp_sql("src");
    let mut rows = if all_tgt_nids.is_empty() {
        Vec::new()
    } else {
        let tgt_csv = join_i64_csv(&all_tgt_nids);
        let sql = format!(
            "SELECT DISTINCT src.id, src.kind, coalesce(src.name, src.id), \
                    {src_fp}, json(src.properties), \
                    coalesce(tgt.name, tgt.id), e.kind, json(e.properties) \
             FROM edges e \
             JOIN nodes tgt ON tgt.nid = e.to_id \
             JOIN nodes src ON src.nid = e.from_id \
             WHERE e.to_id IN ({tgt_csv}) \
               AND NOT (tgt.kind = {db_kind_id} AND src.kind IN ({tbl_proc_kinds}) AND e.kind IN ({hier_rels})) \
             UNION ALL \
             SELECT DISTINCT src.id, src.kind, coalesce(src.name, src.id), \
                    {src_fp}, json(src.properties), \
                    coalesce(tgt.name, tgt.id), e.kind, json(e.properties) \
             FROM edges e \
             JOIN nodes tgt ON tgt.nid = e.from_id \
             JOIN nodes src ON src.nid = e.to_id \
             WHERE e.from_id IN ({tgt_csv}) \
               AND NOT (tgt.kind = {db_kind_id} AND src.kind IN ({tbl_proc_kinds}) AND e.kind IN ({hier_rels})) \
             LIMIT 100;"
        );
        store
            .execute_sql(&sql, &BTreeMap::new())
            .map(|r| r.rows)
            .unwrap_or_default()
    };

    // 2-hop accesses: Type/Function -> Table/Procedure -> Database (via CONTAINS/DEPENDS_ON/BELONGS_TO)
    if !db_only_nids.is_empty() {
        let db_csv = join_i64_csv(&db_only_nids);
        let contains_rel = RelationshipKind::Contains.id();
        let dep_bel_rels = rel_kinds_in_sql(&[RelationshipKind::DependsOn, RelationshipKind::BelongsTo]);
        let hop_sql = format!(
            "SELECT DISTINCT src.id, src.kind, coalesce(src.name, src.id), \
                    {src_fp}, json(src.properties), \
                    coalesce(mid.name, mid.id), e1.kind, json(e1.properties) \
             FROM edges e2 \
             JOIN nodes mid ON mid.nid = e2.to_id \
             JOIN edges e1 ON e1.to_id = mid.nid \
             JOIN nodes src ON src.nid = e1.from_id \
             WHERE e2.from_id IN ({db_csv}) AND e2.kind = {contains_rel} \
               AND mid.kind IN ({tbl_proc_kinds}) AND src.nid != e2.from_id AND src.nid != mid.nid \
             UNION ALL \
             SELECT DISTINCT src.id, src.kind, coalesce(src.name, src.id), \
                    {src_fp}, json(src.properties), \
                    coalesce(mid.name, mid.id), e1.kind, json(e1.properties) \
             FROM edges e2 \
             JOIN nodes mid ON mid.nid = e2.from_id \
             JOIN edges e1 ON e1.to_id = mid.nid \
             JOIN nodes src ON src.nid = e1.from_id \
             WHERE e2.to_id IN ({db_csv}) AND e2.kind IN ({dep_bel_rels}) \
               AND mid.kind IN ({tbl_proc_kinds}) AND src.nid != e2.to_id AND src.nid != mid.nid \
             LIMIT 100;"
        );
        if let Ok(hres) = store.execute_sql(&hop_sql, &BTreeMap::new()) {
            rows.extend(hres.rows);
        }
    }

    let mut items: Vec<Value> = Vec::new();
    let mut seen_db: HashSet<(String, String, String)> = HashSet::new();
    for r in rows {
        let Some(sid) = r.first().and_then(Value::as_str).filter(|s| !s.is_empty()) else {
            continue;
        };
        let skid_enum = NodeKind::from_id(r.get(1).and_then(Value::as_i64).unwrap_or(0) as i32);
        if matches!(
            skid_enum,
            Some(
                NodeKind::Workspace
                    | NodeKind::Folder
                    | NodeKind::File
                    | NodeKind::DbSchema
                    | NodeKind::Database
            )
        ) {
            continue;
        }
        let sname = r.get(2).and_then(Value::as_str).unwrap_or(sid);
        let fp = r.get(3).and_then(Value::as_str).unwrap_or("");
        if let Some(ref sp) = svc_pref
            && !sp.is_empty()
        {
            let fp_low = fp.replace('\\', "/").trim_matches('/').to_ascii_lowercase();
            let sp_low = sp.replace('\\', "/").trim_matches('/').to_ascii_lowercase();
            let matches_pref = fp_low == sp_low
                || (fp_low.starts_with(&sp_low)
                    && fp_low.as_bytes().get(sp_low.len()) == Some(&b'/'));
            if !matches_pref {
                continue;
            }
        }
        let props = parse_props_obj(r.get(4));
        let tname = r.get(5).and_then(Value::as_str).unwrap_or(&clean);
        let ek = r.get(6).and_then(Value::as_i64).unwrap_or(0) as i32;
        let ek_enum = RelationshipKind::from_id(ek);
        let eprops = parse_props_obj(r.get(7));
        let ls = extract_i64(&props, "start_line").unwrap_or(1).max(1);
        let le = extract_i64(&props, "end_line").unwrap_or(ls).max(ls);
        let verb_upper = props
            .get("verb")
            .or_else(|| eprops.get("operation"))
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_ascii_uppercase();
        let sname_upper = sname.to_ascii_uppercase();
        let op = if !verb_upper.is_empty() {
            verb_upper
        } else if let Some(v) = ["INSERT", "UPDATE", "DELETE"]
            .into_iter()
            .find(|&verb| sname_upper.contains(verb))
        {
            v.to_owned()
        } else if ek_enum == Some(RelationshipKind::PersistedIn) {
            "ORM".to_owned()
        } else if ek_enum == Some(RelationshipKind::WritesTo) {
            "WRITE".to_owned()
        } else {
            "SELECT".to_owned()
        };
        if !seen_db.insert((sid.to_owned(), tname.to_owned(), op.clone())) {
            continue;
        }
        let svc_name = fp
            .split_once('/')
            .map(|(s, _)| s.to_ascii_lowercase())
            .unwrap_or_default();
        let ev_kind = if ek_enum == Some(RelationshipKind::PersistedIn)
            || skid_enum == Some(NodeKind::Type)
        {
            "orm"
        } else if skid_enum == Some(NodeKind::Query) {
            "query"
        } else if skid_enum == Some(NodeKind::Procedure) {
            "procedure"
        } else {
            "table"
        };
        let mut item = json!({
            "id": sid,
            "kind": ev_kind,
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
        if skid_enum == Some(NodeKind::Query) {
            item["codeSnippet"] = json!(sname);
        }
        items.push(item);
    }

    if items.is_empty() {
        let q_fp = resolved_fp_sql("q");
        let direct = store
            .execute_sql(
                &format!(
                    "SELECT q.id, coalesce(q.name, q.id), {q_fp}, json(q.properties) \
                     FROM nodes q WHERE q.kind IN ({q_kinds}) \
                       AND (lower(q.id) = @raw OR lower(q.id) = @exact OR lower(coalesce(q.name, '')) = @exact OR lower(coalesce(q.name, '')) = @short) \
                     LIMIT 50;"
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

    let (resolved_db_name, resolved_engine, resolved_schema) =
        resolve_database_metadata(&store, db_id, &clean);

    let mut res = json!({
        "databaseId": db_id,
        "databaseName": resolved_db_name,
        "engine": resolved_engine,
        "schema": resolved_schema,
        "totalCount": items.len(),
        "items": items,
        "warnings": []
    });
    if let Some(svc) = service.map(str::trim).filter(|s| !s.is_empty()) {
        res["serviceId"] = json!(svc);
    }
    Ok(res)
}

fn resolve_database_metadata(store: &GraphStore, raw_id: &str, clean: &str) -> (String, String, String) {
    let mut params = BTreeMap::new();
    params.insert("raw".into(), json!(raw_id.trim().to_ascii_lowercase()));
    params.insert("exact".into(), json!(clean.to_ascii_lowercase()));
    params.insert("like".into(), json!(format!("%{}%", clean.to_ascii_lowercase())));
    let db_kind = NodeKind::Database.id();
    let sql = format!(
        "SELECT coalesce(name, id), json(properties) FROM nodes \
         WHERE kind = {db_kind} \
           AND (lower(id) = @raw OR lower(id) = @exact OR lower(coalesce(name, '')) = @exact \
                OR lower(id) LIKE @like OR lower(coalesce(name, '')) LIKE @like) \
         ORDER BY CASE WHEN lower(id) = @raw OR lower(coalesce(name, '')) = @exact THEN 0 ELSE 1 END \
         LIMIT 1;"
    );
    let rows = store.execute_sql(&sql, &params).map(|r| r.rows).unwrap_or_default();
    let Some(row) = rows.first() else {
        return (clean.to_owned(), "Database".to_owned(), String::new());
    };
    let db_name = row
        .first()
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .unwrap_or(clean)
        .to_owned();
    let props = parse_props_obj(row.get(1));
    let mut engine = props
        .get("engine")
        .or_else(|| props.get("technology"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .unwrap_or_default();
    let mut schema = props
        .get("schema")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .unwrap_or_default();
    if let Some((eng_part, sch_part)) = db_name.split_once('.') {
        if engine.is_empty() && !eng_part.is_empty() {
            engine = eng_part.to_owned();
        }
        if schema.is_empty() && !sch_part.is_empty() {
            schema = sch_part.to_owned();
        }
    }
    if engine.is_empty() {
        engine = "Database".to_owned();
    }
    (db_name, engine, schema)
}

pub(crate) fn strip_ui_prefix(raw: &str) -> String {
    ce_analysis::strip_ui_prefix(raw)
}

fn normalize_manifest_dir(raw: &str) -> String {
    let norm = raw.replace('\\', "/");
    let trimmed = norm.trim_matches('/');
    if let Some((parent, last)) = trimmed.rsplit_once('/')
        && last.contains('.')
        && !parent.is_empty()
    {
        return parent.to_owned();
    }
    trimmed.to_owned()
}

fn resolve_unit_prefix_and_test(store: &GraphStore, raw_unit: &str) -> (String, bool, bool) {
    let clean = strip_ui_prefix(raw_unit);
    if clean.is_empty() {
        return (String::new(), false, false);
    }
    let mut params = BTreeMap::new();
    params.insert("raw".into(), json!(raw_unit.trim().to_ascii_lowercase()));
    params.insert("q".into(), json!(clean.to_ascii_lowercase()));
    let wk_sql = node_kinds_in_sql(PROJECT_AND_WORKLOAD_KINDS);
    let test_suite_kind = NodeKind::TestSuite.id();
    let rows = store
        .execute_sql(
            &format!(
                "SELECT coalesce(path, file_path, name, ''), kind, json_extract(properties, '$.is_test') FROM nodes \
                 WHERE kind IN ({wk_sql}) AND (lower(id) = @raw OR lower(name) = @q OR lower(id) LIKE '%' || @q || '%') \
                 ORDER BY CASE WHEN lower(id) = @raw THEN 0 WHEN lower(name) = @q THEN 1 ELSE 2 END ASC, \
                          CASE WHEN kind = {test_suite_kind} \
                                    OR coalesce(CAST(json_extract(properties, '$.is_test') AS TEXT), '') IN ('1', 'true') \
                               THEN 1 ELSE 0 END ASC, \
                          length(coalesce(path, file_path, '')) DESC \
                 LIMIT 1;"
            ),
            &params,
        )
        .map(|r| r.rows)
        .unwrap_or_default();
    let Some(row) = rows.first() else {
        return (clean, false, false);
    };
    let prefix = row
        .first()
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(normalize_manifest_dir)
        .unwrap_or(clean);
    let kind_is_test = row.get(1).and_then(Value::as_i64) == Some(i64::from(NodeKind::TestSuite.id()));
    let prop_is_test = match row.get(2) {
        Some(Value::Bool(b)) => *b,
        Some(Value::Number(n)) => n.as_i64() == Some(1),
        Some(Value::String(s)) => s.eq_ignore_ascii_case("true") || s == "1",
        _ => false,
    };
    (prefix, true, kind_is_test || prop_is_test)
}

fn resolved_fp_sql(alias: &str) -> String {
    format!(
        "coalesce({}, {alias}.path, '')",
        ce_ontology::node_file_path_sql(alias)
    )
}

pub(crate) fn resolve_unit_path_prefix(store: &GraphStore, raw_unit: &str) -> String {
    resolve_unit_prefix_and_test(store, raw_unit).0
}

pub(crate) fn parse_props_obj(val: Option<&Value>) -> Map<String, Value> {
    let mut map = match val {
        Some(Value::Object(map)) => map.clone(),
        Some(Value::String(s)) => serde_json::from_str::<Map<String, Value>>(s).unwrap_or_default(),
        _ => Map::new(),
    };
    for &(prop_key, enum_name) in ce_ontology::GLOBAL_ENUM_PROPS {
        if let Some(entry) = map.get_mut(prop_key)
            && let Some(code) = entry.as_i64()
            && let Some(decoded) = ce_ontology::decode_ontology_enum(enum_name, code)
        {
            *entry = Value::String(decoded.to_owned());
        }
    }
    map
}

pub(crate) fn extract_i64(props: &Map<String, Value>, key: &str) -> Option<i64> {
    props.get(key).and_then(|v| {
        v.as_i64()
            .or_else(|| v.as_str().and_then(|s| s.parse::<i64>().ok()))
    })
}

fn classify_evidence_kind(
    rel: Option<RelationshipKind>,
    target_kind: Option<NodeKind>,
) -> &'static str {
    match (rel, target_kind) {
        (
            Some(
                RelationshipKind::UsesDb
                | RelationshipKind::ReadsFrom
                | RelationshipKind::WritesTo
                | RelationshipKind::QueriesDb
                | RelationshipKind::AccessesTable,
            ),
            _,
        )
        | (_, Some(NodeKind::Database | NodeKind::Table | NodeKind::Query)) => "query",
        (
            Some(
                RelationshipKind::Publishes
                | RelationshipKind::PublishesTo
                | RelationshipKind::PublishedBy
                | RelationshipKind::Subscribes
                | RelationshipKind::SubscribesTo
                | RelationshipKind::SubscribedBy
                | RelationshipKind::Consumes
                | RelationshipKind::Produces,
            ),
            _,
        )
        | (_, Some(NodeKind::Topic)) => "topic",
        (Some(RelationshipKind::DependsOn | RelationshipKind::Library), _) => "import",
        _ => "http_call",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ce_storage::{IndexedEdgeRecord, IndexedGraphWriter, IndexedNodeRecord};
    use std::path::PathBuf;
    use std::sync::Arc;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn create_test_ctx(
        tag: &str,
        nodes: &[IndexedNodeRecord<'_>],
        edges: &[IndexedEdgeRecord],
    ) -> (ServerContext, PathBuf) {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let dir = std::env::temp_dir().join(format!("ce_evidence_test_{tag}_{nanos}"));
        let db_path = ce_storage::resolve_ce_data_dir(&dir).join(ce_storage::GRAPH_DB_FILE);
        IndexedGraphWriter::write_atomic(&db_path, &dir, nodes, edges, &[], &[], false)
            .expect("write test graph");
        let ctx = ServerContext {
            workspace_root: dir.clone(),
            db_path: Some(db_path),
            version: "2.0.0".to_owned(),
            parsers: Arc::new(ce_parser_sdk::ParserRegistry::new()),
        };
        (ctx, dir)
    }

    #[test]
    fn batch_edge_evidence_iterates_all_source_and_target_pairs() {
        let nodes = vec![
            IndexedNodeRecord {
                nid: 1,
                id: "proj:svc-a",
                kind: NodeKind::Project,
                name: "svc-a",
                path: Some("src/svc-a"),
                file_path: None,
                properties_json: "{}".to_owned(),
            },
            IndexedNodeRecord {
                nid: 2,
                id: "proj:svc-b",
                kind: NodeKind::Project,
                name: "svc-b",
                path: Some("src/svc-b"),
                file_path: None,
                properties_json: "{}".to_owned(),
            },
            IndexedNodeRecord {
                nid: 3,
                id: "proj:svc-c",
                kind: NodeKind::Project,
                name: "svc-c",
                path: Some("src/svc-c"),
                file_path: None,
                properties_json: "{}".to_owned(),
            },
            IndexedNodeRecord {
                nid: 4,
                id: "sym:src/svc-b/Caller.cs:Function:CallC",
                kind: NodeKind::Function,
                name: "CallC",
                path: None,
                file_path: Some("src/svc-b/Caller.cs"),
                properties_json: r#"{"start_line":12,"end_line":20}"#.to_owned(),
            },
            IndexedNodeRecord {
                nid: 5,
                id: "sym:src/svc-c/Target.cs:Function:Handle",
                kind: NodeKind::Function,
                name: "Handle",
                path: None,
                file_path: Some("src/svc-c/Target.cs"),
                properties_json: r#"{"start_line":5,"end_line":10}"#.to_owned(),
            },
        ];
        let edges = vec![IndexedEdgeRecord {
            from_nid: 4,
            to_nid: 5,
            kind: RelationshipKind::Calls,
            properties_json: None,
        }];
        let (ctx, dir) = create_test_ctx("batch_pairs", &nodes, &edges);

        // First source (svc-a) has no edges to svc-c; second source (svc-b) calls second target (svc-c).
        let res = build_edge_evidence(
            &ctx,
            &["svc-a".to_owned(), "svc-b".to_owned()],
            &["svc-a".to_owned(), "svc-c".to_owned()],
            Some("CALLS"),
        )
        .expect("batch edge evidence");
        let items = res["items"].as_array().expect("items array");
        assert!(
            items.iter().any(|i| i["callerSymbol"] == "CallC" && i["targetSymbol"] == "Handle"),
            "expected cross-pair CallC -> Handle evidence, got: {res}"
        );
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn edge_evidence_handles_topic_reverse_edges_and_package_implemented_by_fallback() {
        let nodes = vec![
            IndexedNodeRecord {
                nid: 1,
                id: "proj:orders",
                kind: NodeKind::Project,
                name: "orders",
                path: Some("src/orders"),
                file_path: None,
                properties_json: "{}".to_owned(),
            },
            IndexedNodeRecord {
                nid: 2,
                id: "proj:shared-lib",
                kind: NodeKind::Project,
                name: "shared-lib",
                path: Some("src/shared-lib"),
                file_path: None,
                properties_json: "{}".to_owned(),
            },
            IndexedNodeRecord {
                nid: 3,
                id: "sym:src/orders/Publisher.cs:Function:EmitOrder",
                kind: NodeKind::Function,
                name: "EmitOrder",
                path: None,
                file_path: Some("src/orders/Publisher.cs"),
                properties_json: r#"{"start_line":42}"#.to_owned(),
            },
            IndexedNodeRecord {
                nid: 4,
                id: "topic:order-events",
                kind: NodeKind::Topic,
                name: "order-events",
                path: None,
                file_path: None,
                properties_json: "{}".to_owned(),
            },
            IndexedNodeRecord {
                nid: 5,
                id: "pkg:acme-shared",
                kind: NodeKind::Package,
                name: "@acme/shared",
                path: None,
                file_path: None,
                properties_json: "{}".to_owned(),
            },
        ];
        let edges = vec![
            IndexedEdgeRecord {
                from_nid: 4,
                to_nid: 3,
                kind: RelationshipKind::PublishedBy,
                properties_json: None,
            },
            IndexedEdgeRecord {
                from_nid: 1,
                to_nid: 5,
                kind: RelationshipKind::DependsOn,
                properties_json: None,
            },
            IndexedEdgeRecord {
                from_nid: 5,
                to_nid: 2,
                kind: RelationshipKind::ImplementedBy,
                properties_json: None,
            },
        ];
        let (ctx, dir) = create_test_ctx("topic_and_pkg", &nodes, &edges);

        // 1. Reverse Topic PUBLISHED_BY edge
        let topic_res = build_edge_evidence(
            &ctx,
            &["orders".to_owned()],
            &["order-events".to_owned()],
            Some("PUBLISHES_TO"),
        )
        .expect("topic evidence");
        let topic_items = topic_res["items"].as_array().expect("topic items");
        assert!(
            topic_items
                .iter()
                .any(|i| i["kind"] == "topic" && i["operation"] == "PUBLISH" && i["callerSymbol"] == "EmitOrder"),
            "expected reverse Topic PUBLISHED_BY evidence, got: {topic_res}"
        );

        // 2. Package -> IMPLEMENTED_BY fallback
        let pkg_res = build_edge_evidence(
            &ctx,
            &["orders".to_owned()],
            &["shared-lib".to_owned()],
            Some("DEPENDS_ON"),
        )
        .expect("package fallback evidence");
        let pkg_items = pkg_res["items"].as_array().expect("pkg items");
        assert!(
            pkg_items
                .iter()
                .any(|i| i["kind"] == "import" && i["targetSymbol"] == "@acme/shared"),
            "expected Package -> IMPLEMENTED_BY fallback evidence, got: {pkg_res}"
        );

        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn database_evidence_reads_engine_and_schema_from_database_node() {
        let nodes = vec![
            IndexedNodeRecord {
                nid: 1,
                id: "ws:db:relational:postgres:orders_db",
                kind: NodeKind::Database,
                name: "PostgreSQL.orders_db",
                path: None,
                file_path: None,
                properties_json: r#"{"engine":"PostgreSQL","schema":"orders_schema"}"#.to_owned(),
            },
            IndexedNodeRecord {
                nid: 2,
                id: "sym:src/orders/Repo.cs:Query:SelectOrders",
                kind: NodeKind::Query,
                name: "SELECT * FROM orders",
                path: None,
                file_path: Some("src/orders/Repo.cs"),
                properties_json: r#"{"start_line":18}"#.to_owned(),
            },
        ];
        let edges = vec![IndexedEdgeRecord {
            from_nid: 2,
            to_nid: 1,
            kind: RelationshipKind::UsesDb,
            properties_json: None,
        }];
        let (ctx, dir) = create_test_ctx("db_meta", &nodes, &edges);

        let res = build_database_evidence(&ctx, "ws:db:relational:postgres:orders_db", None)
            .expect("database evidence");
        assert_eq!(res["databaseName"], "PostgreSQL.orders_db");
        assert_eq!(res["engine"], "PostgreSQL");
        assert_eq!(res["schema"], "orders_schema");
        assert_eq!(res["totalCount"], 1);

        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn edge_evidence_excludes_test_calls_for_production_components_but_keeps_tests_edge() {
        let nodes = vec![
            IndexedNodeRecord {
                nid: 1,
                id: "proj:ce-cli",
                kind: NodeKind::Project,
                name: "ce-cli",
                path: Some("cli/crates/apps/ce-cli/Cargo.toml"),
                file_path: Some("cli/crates/apps/ce-cli/Cargo.toml"),
                properties_json: r#"{"role":"CliTool"}"#.to_owned(),
            },
            IndexedNodeRecord {
                nid: 2,
                id: "proj:ce-parser-rust",
                kind: NodeKind::Project,
                name: "ce-parser-rust",
                path: Some("cli/crates/parsers/rust/Cargo.toml"),
                file_path: Some("cli/crates/parsers/rust/Cargo.toml"),
                properties_json: r#"{"role":"Library"}"#.to_owned(),
            },
            IndexedNodeRecord {
                nid: 3,
                id: "fn:test_cargo_manifest",
                kind: NodeKind::Function,
                name: "test_cargo_manifest",
                path: None,
                file_path: Some("cli/crates/apps/ce-cli/tests/cs_t2_rust.rs"),
                properties_json: r#"{"start_line":42,"is_test":true}"#.to_owned(),
            },
            IndexedNodeRecord {
                nid: 4,
                id: "fn:parse_manifest_to_uast",
                kind: NodeKind::Function,
                name: "parse_manifest_to_uast",
                path: None,
                file_path: Some("cli/crates/parsers/rust/src/projects/cargo.rs"),
                properties_json: r#"{"start_line":10}"#.to_owned(),
            },
        ];
        let edges = vec![
            IndexedEdgeRecord {
                from_nid: 1,
                to_nid: 2,
                kind: RelationshipKind::DependsOn,
                properties_json: None,
            },
            IndexedEdgeRecord {
                from_nid: 3,
                to_nid: 4,
                kind: RelationshipKind::Calls,
                properties_json: None,
            },
        ];
        let (ctx, dir) = create_test_ctx("exclude_test_calls", &nodes, &edges);

        let prod_res = build_edge_evidence(
            &ctx,
            &["ce-cli".to_owned()],
            &["ce-parser-rust".to_owned()],
            Some("DEPENDS_ON"),
        )
        .expect("prod edge evidence");
        let prod_items = prod_res["items"].as_array().expect("prod items");
        assert!(
            prod_items.iter().all(|i| i["callerSymbol"] != "test_cargo_manifest"),
            "production component edge evidence must exclude is_test CALLS, got: {prod_res}"
        );
        assert!(
            prod_items
                .iter()
                .any(|i| i["operation"] == "DEPENDS_ON" && i["targetSymbol"] == "ce-parser-rust"),
            "production edge evidence must preserve project DEPENDS_ON, got: {prod_res}"
        );

        let tests_res = build_edge_evidence(
            &ctx,
            &["ce-cli".to_owned()],
            &["ce-parser-rust".to_owned()],
            Some("TESTS"),
        )
        .expect("tests edge evidence");
        let tests_items = tests_res["items"].as_array().expect("tests items");
        assert!(
            tests_items
                .iter()
                .any(|i| i["callerSymbol"] == "test_cargo_manifest" && i["targetSymbol"] == "parse_manifest_to_uast"),
            "explicit TESTS edge evidence must keep test CALLS, got: {tests_res}"
        );

        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn edge_evidence_resolves_topic_publishes_past_longer_test_project_and_lifted_libs() {
        let nodes = vec![
            IndexedNodeRecord {
                nid: 1,
                id: "ws:proj:src/Lightning.Services.Cartography/Lightning.Services.Cartography.csproj",
                kind: NodeKind::Project,
                name: "Lightning.Services.Cartography",
                path: Some("src/Lightning.Services.Cartography/Lightning.Services.Cartography.csproj"),
                file_path: Some("src/Lightning.Services.Cartography/Lightning.Services.Cartography.csproj"),
                properties_json: r#"{"role":"Service"}"#.to_owned(),
            },
            IndexedNodeRecord {
                nid: 2,
                id: "ws:proj:tests/Lightning.Services.Cartography.Tests/Lightning.Services.Cartography.Tests.csproj",
                kind: NodeKind::TestSuite,
                name: "Lightning.Services.Cartography.Tests",
                path: Some("tests/Lightning.Services.Cartography.Tests/Lightning.Services.Cartography.Tests.csproj"),
                file_path: Some("tests/Lightning.Services.Cartography.Tests/Lightning.Services.Cartography.Tests.csproj"),
                properties_json: r#"{"is_test":true}"#.to_owned(),
            },
            IndexedNodeRecord {
                nid: 3,
                id: "ws:proj:src/Lightning.Services.DataGenerator/Lightning.Services.DataGenerator.csproj",
                kind: NodeKind::Project,
                name: "Lightning.Services.DataGenerator",
                path: Some("src/Lightning.Services.DataGenerator/Lightning.Services.DataGenerator.csproj"),
                file_path: Some("src/Lightning.Services.DataGenerator/Lightning.Services.DataGenerator.csproj"),
                properties_json: r#"{"role":"Service"}"#.to_owned(),
            },
            IndexedNodeRecord {
                nid: 4,
                id: "ws:proj:src/Lightning.Messaging/Lightning.Messaging.csproj",
                kind: NodeKind::Project,
                name: "Lightning.Messaging",
                path: Some("src/Lightning.Messaging/Lightning.Messaging.csproj"),
                file_path: Some("src/Lightning.Messaging/Lightning.Messaging.csproj"),
                properties_json: r#"{"role":"Library"}"#.to_owned(),
            },
            IndexedNodeRecord {
                nid: 5,
                id: "sym:src/Lightning.Services.Cartography/Publisher.cs:Function:EmitMapUpdated",
                kind: NodeKind::Function,
                name: "EmitMapUpdated",
                path: None,
                file_path: Some("src/Lightning.Services.Cartography/Publisher.cs"),
                properties_json: r#"{"start_line":28}"#.to_owned(),
            },
            IndexedNodeRecord {
                nid: 6,
                id: "sym:src/Lightning.Messaging/EventBus.cs:Function:PublishEnvelope",
                kind: NodeKind::Function,
                name: "PublishEnvelope",
                path: None,
                file_path: Some("src/Lightning.Messaging/EventBus.cs"),
                properties_json: r#"{"start_line":64}"#.to_owned(),
            },
            IndexedNodeRecord {
                nid: 7,
                id: "ws:top:rabbitmq:map.updated",
                kind: NodeKind::Topic,
                name: "map.updated",
                path: None,
                file_path: None,
                properties_json: r#"{"broker_type":"rabbitmq"}"#.to_owned(),
            },
        ];
        let edges = vec![
            // Direct `Publishes` edge from Cartography method to canonical URN Topic
            IndexedEdgeRecord {
                from_nid: 5,
                to_nid: 7,
                kind: RelationshipKind::Publishes,
                properties_json: Some(r#"{"line":31}"#.to_owned()),
            },
            // DataGenerator depends on Lightning.Messaging which publishes to the topic (lifted edge)
            IndexedEdgeRecord {
                from_nid: 3,
                to_nid: 4,
                kind: RelationshipKind::DependsOn,
                properties_json: None,
            },
            IndexedEdgeRecord {
                from_nid: 6,
                to_nid: 7,
                kind: RelationshipKind::PublishesTo,
                properties_json: Some(r#"{"line":72}"#.to_owned()),
            },
        ];
        let (ctx, dir) = create_test_ctx("topic_publishes_and_lifted", &nodes, &edges);

        // 1. Direct publisher must not be shadowed by longer `.Tests` project path
        let direct = build_edge_evidence(
            &ctx,
            &["service:lightning.services.cartography".to_owned()],
            &["ws:top:rabbitmq:map.updated".to_owned()],
            Some("messaging"),
        )
        .expect("direct topic evidence");
        let direct_items = direct["items"].as_array().expect("direct items");
        assert!(
            direct_items.iter().any(|i| {
                i["operation"] == "PUBLISH"
                    && i["callerSymbol"] == "EmitMapUpdated"
                    && i["lineStart"] == 31
            }),
            "expected direct PUBLISH evidence at line 31, got: {direct}"
        );

        // 2. Lifted publisher via shared library dependency resolves with `Via dependency` context
        let lifted = build_edge_evidence(
            &ctx,
            &["service:lightning.services.datagenerator".to_owned()],
            &["ws:top:rabbitmq:map.updated".to_owned()],
            Some("messaging"),
        )
        .expect("lifted topic evidence");
        let lifted_items = lifted["items"].as_array().expect("lifted items");
        assert!(
            lifted_items.iter().any(|i| {
                i["operation"] == "PUBLISH"
                    && i["callerSymbol"] == "PublishEnvelope"
                    && i["lineStart"] == 72
                    && i["reason"]
                        .as_str()
                        .is_some_and(|r| r.contains("Lightning.Messaging"))
            }),
            "expected lifted library PUBLISH evidence at line 72, got: {lifted}"
        );

        let _ = std::fs::remove_dir_all(dir);
    }
}
