//! Wave 5 regression tests for `ce-http-server`:
//! - `mutations.rs`: gate path traversal & `baselinePath` rejection, retired `.codeexplorer/domains.json`
//! - `views_project.rs`: `CallFlow` `Triggers`, `DatabaseMap` `shared_only` by service (not function) & empty-match `scope`, `DataFlow` excludes raw `CALLS` chatter
//! - `topology.rs`: keeps `PostgreSQL.default` / `billing_schema` / 3-part names, rejects camelCase `responseSchema`, no `.first()` false coupling or dangling edges
//! - `ontology_api.rs`: `is_library: true` JSON boolean (SQLite `1`) & batch `build_ontology_services_list` counts match detail view
//! - `project_map.rs`: reads v2 `$.loc` on `File` nodes

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use ce_http_server::mutations::{load_domains_config, save_gate_yaml};
use ce_http_server::ontology_api::{
    build_bounded_contexts_dto, build_ontology_services_list, build_service_capabilities_dto,
};
use ce_http_server::routes::ServerContext;
use ce_http_server::topology::build_base_architecture_topology;
use ce_http_server::views_project::{
    build_call_flow_dto, build_data_flow_dto, build_database_map_dto, build_project_map_dto,
};
use ce_ontology::{NodeKind, RelationshipKind};
use ce_parser_sdk::ParserRegistry;
use ce_storage::GraphStore;
use serde_json::json;

static COUNTER: AtomicU64 = AtomicU64::new(0);

struct TempHttpWs {
    root: PathBuf,
    db: PathBuf,
}

impl TempHttpWs {
    fn new(tag: &str) -> Self {
        let id = COUNTER.fetch_add(1, Ordering::Relaxed);
        let root = std::env::temp_dir().join(format!(
            "ce_w5_http_{tag}_{}_{id}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&root);
        let ce_dir = root.join(".ce");
        std::fs::create_dir_all(&ce_dir).expect("create .ce dir");
        let db = ce_dir.join("graph.db");
        Self { root, db }
    }

    fn seed(&self, sql: &str) {
        let store = GraphStore::open(&self.db).expect("open writable store");
        store.seed_test_sql(sql).expect("seed sql");
    }

    fn ctx(&self) -> ServerContext {
        ServerContext {
            workspace_root: self.root.clone(),
            db_path: Some(self.db.clone()),
            version: "2.0.0".to_owned(),
            parsers: Arc::new(ParserRegistry::new()),
        }
    }
}

impl Drop for TempHttpWs {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

#[test]
fn mutations_rejects_gate_and_baseline_path_traversal_and_ignores_legacy_domains_json() {
    let ws = TempHttpWs::new("mutations_sec");
    ws.seed("");
    let ctx = ws.ctx();

    let err_tp = save_gate_yaml(
        &ctx,
        &json!({
            "targetPath": "../../escape.yaml",
            "gate": { "id": "SIG-EVIL-1", "name": "Evil", "query": "MATCH (n) RETURN n" }
        }),
    )
    .expect_err("must reject targetPath traversal");
    assert!(err_tp.contains("Refusing"), "err={err_tp}");

    let err_src = save_gate_yaml(
        &ctx,
        &json!({
            "gate": { "id": "SIG-EVIL-2", "name": "Evil", "source": "../escape.yaml", "query": "MATCH (n) RETURN n" }
        }),
    )
    .expect_err("must reject source traversal");
    assert!(err_src.contains("Refusing"), "err={err_src}");

    let err_bl = save_gate_yaml(
        &ctx,
        &json!({
            "gate": { "id": "SIG-EVIL-3", "name": "Evil", "baselinePath": "../../outside.json", "query": "MATCH (n) RETURN n" }
        }),
    )
    .expect_err("must reject baselinePath traversal");
    assert!(err_bl.contains("Refusing"), "err={err_bl}");

    // Retired `.codeexplorer/domains.json` must be ignored.
    let legacy = ws.root.join(".codeexplorer");
    std::fs::create_dir_all(&legacy).expect("mkdir .codeexplorer");
    std::fs::write(
        legacy.join("domains.json"),
        r#"{"domains":[{"name":"LegacyOnly","services":["orders"]}],"overrides":{}}"#,
    )
    .expect("write legacy domains.json");
    let cfg = load_domains_config(&ws.root);
    assert_eq!(cfg["domains"].as_array().map(Vec::len), Some(0));
}

#[test]
fn views_project_callflow_triggers_dbmap_shared_only_by_service_and_empty_scope() {
    let ws = TempHttpWs::new("views_project");
    let svc_k = NodeKind::Service.id();
    let ep_k = NodeKind::Endpoint.id();
    let fn_k = NodeKind::Function.id();
    let db_k = NodeKind::Database.id();
    let triggers = RelationshipKind::Triggers.id();
    let calls = RelationshipKind::Calls.id();
    let uses_db = RelationshipKind::UsesDb.id();

    let sql = format!(
        "INSERT INTO nodes (nid, id, kind, name, path, file_path, properties) VALUES
          (1, 'svc:orders', {svc_k}, 'orders', 'services/orders', 'services/orders', jsonb('{{}}')),
          (2, 'svc:billing', {svc_k}, 'billing', 'services/billing', 'services/billing', jsonb('{{}}')),
          (3, 'ep:create', {ep_k}, 'POST /orders', 'services/orders/api.rs', 'services/orders/api.rs', jsonb('{{}}')),
          (4, 'fn:h1', {fn_k}, 'CreateOrderHandler', 'services/orders/api.rs', 'services/orders/api.rs', jsonb('{{}}')),
          (5, 'fn:h2', {fn_k}, 'PersistOrder', 'services/orders/repo.rs', 'services/orders/repo.rs', jsonb('{{}}')),
          (6, 'fn:b1', {fn_k}, 'ChargeInvoice', 'services/billing/pay.rs', 'services/billing/pay.rs', jsonb('{{}}')),
          (7, 'db:private', {db_k}, 'PostgreSQL.orders_private', '', '', jsonb('{{}}')),
          (8, 'db:shared', {db_k}, 'PostgreSQL.ledger_shared', '', '', jsonb('{{}}'));
         INSERT INTO edges (from_id, to_id, kind, properties) VALUES
          (3, 4, {triggers}, jsonb('{{}}')),
          (4, 5, {calls}, jsonb('{{}}')),
          (4, 7, {uses_db}, jsonb('{{}}')),
          (5, 7, {uses_db}, jsonb('{{}}')),
          (5, 8, {uses_db}, jsonb('{{}}')),
          (6, 8, {uses_db}, jsonb('{{}}'));"
    );
    ws.seed(&sql);
    let ctx = ws.ctx();

    // 1. CallFlow follows TRIGGERS -> CALLS from Endpoint.
    let cf = build_call_flow_dto(&ctx, Some("POST /orders")).expect("call flow");
    let cf_names: Vec<&str> = cf["nodes"]
        .as_array()
        .expect("nodes")
        .iter()
        .filter_map(|n| n["name"].as_str())
        .collect();
    assert!(cf_names.contains(&"CreateOrderHandler"), "cf_names={cf_names:?}");
    assert!(cf_names.contains(&"PersistOrder"), "cf_names={cf_names:?}");

    // 2. DatabaseMap shared_only=true keeps ledger_shared (2 services) and excludes orders_private (2 functions in 1 service).
    let shared_db = build_database_map_dto(&ctx, None, true).expect("shared db map");
    let db_names: Vec<&str> = shared_db["nodes"]
        .as_array()
        .expect("nodes")
        .iter()
        .filter_map(|n| n["name"].as_str())
        .collect();
    assert!(db_names.contains(&"PostgreSQL.ledger_shared"), "db_names={db_names:?}");
    assert!(
        !db_names.contains(&"PostgreSQL.orders_private"),
        "2 functions in same service must not count as shared DB: {db_names:?}"
    );

    // 3. Non-matching scope returns empty (never dumps whole workspace).
    let miss_db = build_database_map_dto(&ctx, Some("nonexistent-xyz"), false).expect("miss db");
    assert_eq!(miss_db["nodes"].as_array().map(Vec::len), Some(0));
    let miss_df = build_data_flow_dto(&ctx, Some("nonexistent-xyz")).expect("miss df");
    assert_eq!(miss_df["nodes"].as_array().map(Vec::len), Some(0));

    // 4. DataFlow excludes raw internal Function -[:CALLS]-> Function edges.
    let df = build_data_flow_dto(&ctx, None).expect("data flow");
    let has_raw_calls = df["edges"]
        .as_array()
        .expect("edges")
        .iter()
        .any(|e| e["kind"] == "CALLS");
    assert!(!has_raw_calls, "DataFlow must not dump raw CALLS edges: {df}");
}

#[test]
fn topology_keeps_valid_db_names_rejects_camel_schema_and_avoids_false_coupling() {
    let ws = TempHttpWs::new("topo_db");
    let proj_k = NodeKind::Project.id();
    let db_k = NodeKind::Database.id();
    let uses_db = RelationshipKind::UsesDb.id();

    let sql = format!(
        "INSERT INTO nodes (nid, id, kind, name, path, file_path, properties) VALUES
          (1, 'proj:a', {proj_k}, 'orders-api', 'orders-api', 'orders-api/Cargo.toml', jsonb('{{\"role\":\"Service\"}}')),
          (2, 'proj:b', {proj_k}, 'billing-api', 'billing-api', 'billing-api/Cargo.toml', jsonb('{{\"role\":\"Service\"}}')),
          (3, 'proj:c', {proj_k}, 'audit-api', 'audit-api', 'audit-api/Cargo.toml', jsonb('{{\"role\":\"Service\"}}')),
          (10, 'ws:db:pg:orders', {db_k}, 'PostgreSQL.orders_schema', '', '', jsonb('{{\"engine\":\"PostgreSQL\"}}')),
          (11, 'ws:db:pg:billing', {db_k}, 'PostgreSQL.billing_schema', '', '', jsonb('{{\"engine\":\"PostgreSQL\"}}')),
          (12, 'ws:db:pg:generic', {db_k}, 'PostgreSQL', '', '', jsonb('{{\"engine\":\"PostgreSQL\"}}')),
          (13, 'ws:db:sqlite:def', {db_k}, 'SQLite.default', '', '', jsonb('{{\"engine\":\"SQLite\"}}')),
          (14, 'ws:db:pg:camel', {db_k}, 'PostgreSQL.responseSchema', '', '', jsonb('{{\"engine\":\"PostgreSQL\"}}'));
         INSERT INTO edges (from_id, to_id, kind, properties) VALUES
          (1, 10, {uses_db}, jsonb('{{}}')),
          (2, 11, {uses_db}, jsonb('{{}}')),
          (3, 12, {uses_db}, jsonb('{{}}')),
          (3, 13, {uses_db}, jsonb('{{}}')),
          (1, 14, {uses_db}, jsonb('{{}}'));"
    );
    ws.seed(&sql);

    let store = GraphStore::open_read_only(&ws.db).expect("open ro");
    let topo = build_base_architecture_topology(&store, &ws.root, true, true, false)
        .expect("build topology");

    let db_names: Vec<&str> = topo
        .nodes
        .iter()
        .filter(|n| n.kind == "Database")
        .map(|n| n.name.as_str())
        .collect();
    assert!(db_names.contains(&"PostgreSQL.orders_schema"), "db_names={db_names:?}");
    assert!(db_names.contains(&"PostgreSQL.billing_schema"), "db_names={db_names:?}");
    assert!(
        db_names.contains(&"SQLite.main") || db_names.contains(&"SQLite.default"),
        "SQLite.default must survive (canonicalized to SQLite.main): {db_names:?}"
    );
    assert!(
        !db_names.iter().any(|n| n.eq_ignore_ascii_case("PostgreSQL.responseSchema")),
        "camelCase responseSchema must be rejected: {db_names:?}"
    );
    // audit-api pointed to generic PostgreSQL while 2 concrete PG schemas exist -> must NOT be redirected to orders_schema!
    assert!(
        db_names.contains(&"PostgreSQL"),
        "generic PostgreSQL must be retained when ambiguous across 2 concrete DBs: {db_names:?}"
    );
    let node_ids: std::collections::HashSet<String> = topo
        .nodes
        .iter()
        .map(|n| n.id.to_ascii_lowercase())
        .collect();
    for e in &topo.edges {
        assert!(
            node_ids.contains(&e.source.to_ascii_lowercase())
                && node_ids.contains(&e.target.to_ascii_lowercase()),
            "dangling edge detected: {e:?}"
        );
    }
}

#[test]
fn ontology_api_respects_json_bool_is_library_batch_counts_and_project_map_loc() {
    let ws = TempHttpWs::new("onto_loc");
    let proj_k = NodeKind::Project.id();
    let file_k = NodeKind::File.id();
    let ep_k = NodeKind::Endpoint.id();
    let db_k = NodeKind::Database.id();
    let contains = RelationshipKind::Contains.id();
    let uses_db = RelationshipKind::UsesDb.id();

    // Note JSON boolean `true` -> SQLite json_extract returns integer `1`, NOT `"true"`.
    let sql = format!(
        "INSERT INTO nodes (nid, id, kind, name, path, file_path, properties) VALUES
          (1, 'proj:svc', {proj_k}, 'orders-api', 'services/orders/Cargo.toml', 'services/orders/Cargo.toml', jsonb('{{\"role\":\"Service\",\"is_library\":false,\"language\":\"rust\"}}')),
          (2, 'proj:lib', {proj_k}, 'shared-utils', 'libs/shared/Cargo.toml', 'libs/shared/Cargo.toml', jsonb('{{\"is_library\":true,\"language\":\"rust\"}}')),
          (3, 'file:main', {file_k}, 'main.rs', 'services/orders/src/main.rs', 'services/orders/src/main.rs', jsonb('{{\"loc\":142,\"is_test\":false}}')),
          (4, 'ep:list', {ep_k}, 'GET /orders', 'services/orders/src/main.rs', 'services/orders/src/main.rs', jsonb('{{\"http_method\":\"GET\",\"route\":\"/orders\"}}')),
          (5, 'db:pg', {db_k}, 'PostgreSQL.orders', '', '', jsonb('{{\"engine\":\"PostgreSQL\"}}'));
         INSERT INTO edges (from_id, to_id, kind, properties) VALUES
          (1, 3, {contains}, jsonb('{{}}')),
          (1, 5, {uses_db}, jsonb('{{}}'));"
    );
    ws.seed(&sql);
    let ctx = ws.ctx();

    // 1. Bounded contexts must exclude `shared-utils` (`is_library: true` JSON bool).
    let bc = build_bounded_contexts_dto(&ctx).expect("bounded contexts");
    let bc_text = bc.to_string();
    assert!(bc_text.contains("orders-api"), "bc={bc_text}");
    assert!(
        !bc_text.contains("shared-utils"),
        "JSON bool is_library:true must be filtered out: {bc_text}"
    );

    // 2. Batch `build_ontology_services_list` counts must match single-service `build_service_capabilities_dto`.
    let svcs = build_ontology_services_list(&ctx).expect("services list");
    let arr = svcs.as_array().expect("services array");
    assert_eq!(arr.len(), 1, "only orders-api should appear: {arr:?}");
    let summary = &arr[0];
    let detail = build_service_capabilities_dto(&ctx, "orders-api").expect("detail");
    let group_cnt = |key: &str| -> usize {
        detail["groups"]
            .as_array()
            .expect("groups")
            .iter()
            .find(|g| g["categoryKey"] == key)
            .and_then(|g| g["count"].as_u64())
            .unwrap_or(0) as usize
    };
    let detail_eps = group_cnt("endpoints");
    let detail_dbs = group_cnt("databases");
    assert_eq!(summary["endpointCount"].as_u64(), Some(detail_eps as u64));
    assert_eq!(summary["databaseCount"].as_u64(), Some(detail_dbs as u64));
    assert_eq!(detail_eps, 1);
    assert_eq!(detail_dbs, 1);

    // 3. Project map reads v2 `$.loc` (142, not 0).
    let pm = build_project_map_dto(&ctx, Some("orders-api")).expect("project map");
    let total_loc: i64 = pm["nodes"]
        .as_array()
        .expect("pm nodes")
        .iter()
        .filter_map(|n| {
            let v = &n["properties"]["line_count"];
            v.as_i64()
                .or_else(|| v.as_str().and_then(|s| s.parse::<i64>().ok()))
        })
        .sum();
    assert!(total_loc >= 142, "expected v2 $.loc >= 142 in project map, got {total_loc}: {pm}");
}
