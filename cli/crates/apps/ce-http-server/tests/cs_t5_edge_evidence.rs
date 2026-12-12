//! Tier 5 Edge, Node, Database Evidence & Node Usages tests ported from C# `EdgeEvidenceTests.cs` (23 tests).

use ce_http_server::evidence::{
    build_node_usages_response, build_nodes_response, dispatch_evidence_route,
};
use ce_http_server::http::HttpRequest;
use ce_http_server::routes::ServerContext;
use ce_ontology::{NodeKind, RelationshipKind};
use ce_parser_sdk::ParserRegistry;
use ce_storage::{IndexedEdgeRecord, IndexedGraphWriter, IndexedNodeRecord};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

static TEST_SEQ: AtomicU64 = AtomicU64::new(1);

struct EvWorkspace {
    root: PathBuf,
    db_path: PathBuf,
}

impl EvWorkspace {
    fn new(tag: &str) -> Self {
        let seq = TEST_SEQ.fetch_add(1, Ordering::Relaxed);
        let root = std::env::temp_dir().join(format!(
            "ce_http_ev_{tag}_{}_{seq}",
            std::process::id()
        ));
        let ce_dir = root.join(".ce");
        std::fs::create_dir_all(&ce_dir).expect("create .ce dir");
        let db_path = ce_dir.join("graph.db");
        Self { root, db_path }
    }

    fn write_graph(&self, nodes: &[SeedNode], edges: &[SeedEdge]) {
        let mut nid_map: HashMap<&str, i64> = HashMap::new();
        let mut n_recs = Vec::with_capacity(nodes.len());
        for (idx, n) in nodes.iter().enumerate() {
            let nid = (idx + 1) as i64;
            nid_map.insert(n.id.as_str(), nid);
            n_recs.push(IndexedNodeRecord {
                nid,
                id: &n.id,
                kind: n.kind,
                name: &n.name,
                path: n.path.as_deref(),
                file_path: n.file_path.as_deref(),
                properties_json: serde_json::to_string(&n.props).expect("props json"),
            });
        }
        let e_recs: Vec<IndexedEdgeRecord> = edges
            .iter()
            .map(|e| IndexedEdgeRecord {
                from_nid: *nid_map.get(e.from_id.as_str()).expect("from_nid"),
                to_nid: *nid_map.get(e.to_id.as_str()).expect("to_nid"),
                kind: e.kind,
                properties_json: e
                    .props
                    .as_ref()
                    .map(|v| serde_json::to_string(v).expect("edge props json")),
            })
            .collect();
        IndexedGraphWriter::write_atomic(&self.db_path, &self.root, &n_recs, &e_recs, &[], &[], false)
            .expect("write seeded graph");
    }

    fn ctx(&self) -> ServerContext {
        ServerContext {
            workspace_root: self.root.clone(),
            db_path: Some(self.db_path.clone()),
            version: "2.0.0-test".to_owned(),
            parsers: Arc::new(ParserRegistry::new()),
        }
    }
}

impl Drop for EvWorkspace {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

fn req(raw_target: &str) -> HttpRequest {
    let (path, query_string) = match raw_target.split_once('?') {
        Some((p, q)) => (p.to_owned(), q.to_owned()),
        None => (raw_target.to_owned(), String::new()),
    };
    let mut query: HashMap<String, String> = HashMap::new();
    let mut query_multi: HashMap<String, Vec<String>> = HashMap::new();
    for pair in query_string.split('&').filter(|s| !s.is_empty()) {
        let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
        query_multi
            .entry(k.to_owned())
            .or_default()
            .push(v.to_owned());
        query.insert(k.to_owned(), v.to_owned());
    }
    HttpRequest {
        method: "GET".to_owned(),
        path,
        query,
        query_multi,
        headers: HashMap::new(),
        body: Vec::new(),
    }
}

struct SeedNode {
    id: String,
    kind: NodeKind,
    name: String,
    path: Option<String>,
    file_path: Option<String>,
    props: Value,
}

struct SeedEdge {
    from_id: String,
    to_id: String,
    kind: RelationshipKind,
    props: Option<Value>,
}

fn node(id: &str, kind: NodeKind, name: &str, path: &str, props: Value) -> SeedNode {
    SeedNode {
        id: id.to_owned(),
        kind,
        name: name.to_owned(),
        path: if path.is_empty() { None } else { Some(path.to_owned()) },
        file_path: if path.is_empty() { None } else { Some(path.to_owned()) },
        props,
    }
}

fn edge(from: &str, to: &str, kind: RelationshipKind) -> SeedEdge {
    SeedEdge {
        from_id: from.to_owned(),
        to_id: to.to_owned(),
        kind,
        props: None,
    }
}

fn edge_props(from: &str, to: &str, kind: RelationshipKind, props: Value) -> SeedEdge {
    SeedEdge {
        from_id: from.to_owned(),
        to_id: to.to_owned(),
        kind,
        props: Some(props),
    }
}

#[test]
fn edge_evidence_returns_400_when_source_or_target_missing() {
    let ws = EvWorkspace::new("ee_400");
    ws.write_graph(&[], &[]);
    let err = dispatch_evidence_route(&req("/api/architecture/edge-evidence?sourceId=a"), &ws.ctx())
        .expect_err("missing targetId must return 400");
    assert_eq!(err.0, 400);
}

#[test]
fn edge_evidence_strips_manifest_filename_from_unit_path_prefix() {
    let ws = EvWorkspace::new("ee_manifest");
    let nodes = vec![
        node("ws:p:ord", NodeKind::Project, "order-service", "services/order-service/Order.Service.csproj", json!({})),
        node("ws:p:pay", NodeKind::Project, "payment-service", "services/payment-service/Payment.csproj", json!({})),
        node("ws:fn:call", NodeKind::Function, "PayAsync", "services/order-service/Client.cs", json!({ "start_line": 18 })),
        node("ws:ep:pay", NodeKind::Endpoint, "POST /pay", "services/payment-service/PayController.cs", json!({ "http_method": "POST" })),
    ];
    let edges = vec![edge("ws:fn:call", "ws:ep:pay", RelationshipKind::CallsEndpoint)];
    ws.write_graph(&nodes, &edges);

    let res = dispatch_evidence_route(
        &req("/api/architecture/edge-evidence?sourceId=order-service&targetId=payment-service"),
        &ws.ctx(),
    )
    .expect("edge evidence");
    assert_eq!(res["totalCount"], 1);
    assert_eq!(res["items"][0]["callerSymbol"], "PayAsync");
}

#[test]
fn edge_evidence_enforces_trailing_slash_boundary_preventing_sibling_prefix_collision() {
    let ws = EvWorkspace::new("ee_boundary");
    let nodes = vec![
        node("ws:p:ord", NodeKind::Project, "order-service", "services/order-service", json!({})),
        node("ws:p:leg", NodeKind::Project, "order-service-legacy", "services/order-service-legacy", json!({})),
        node("ws:p:pay", NodeKind::Project, "payment-service", "services/payment-service", json!({})),
        node("ws:fn:leg", NodeKind::Function, "LegacyCall", "services/order-service-legacy/Old.cs", json!({ "start_line": 9 })),
        node("ws:ep:pay", NodeKind::Endpoint, "POST /pay", "services/payment-service/Pay.cs", json!({})),
    ];
    let edges = vec![edge("ws:fn:leg", "ws:ep:pay", RelationshipKind::CallsEndpoint)];
    ws.write_graph(&nodes, &edges);

    let res = dispatch_evidence_route(
        &req("/api/architecture/edge-evidence?sourceId=order-service&targetId=payment-service"),
        &ws.ctx(),
    )
    .expect("edge evidence");
    assert_eq!(
        res["totalCount"], 0,
        "services/order-service-legacy must NOT match services/order-service"
    );
}

#[test]
fn edge_evidence_excludes_nested_child_project_files_from_parent_scope() {
    let ws = EvWorkspace::new("ee_nested");
    let nodes = vec![
        node("ws:p:parent", NodeKind::Project, "order-service", "services/order-service", json!({})),
        node("ws:p:child", NodeKind::Project, "order-child", "services/order-service/order-child", json!({})),
        node("ws:p:pay", NodeKind::Project, "payment-service", "services/payment-service", json!({})),
        node("ws:fn:child", NodeKind::Function, "ChildCall", "services/order-service/order-child/Child.cs", json!({ "start_line": 12 })),
        node("ws:ep:pay", NodeKind::Endpoint, "POST /pay", "services/payment-service/Pay.cs", json!({})),
    ];
    let edges = vec![edge("ws:fn:child", "ws:ep:pay", RelationshipKind::CallsEndpoint)];
    ws.write_graph(&nodes, &edges);

    let res = dispatch_evidence_route(
        &req("/api/architecture/edge-evidence?sourceId=order-service&targetId=payment-service"),
        &ws.ctx(),
    )
    .expect("edge evidence");
    assert_eq!(res["totalCount"], 0, "Nested child project must be excluded from parent");
}

#[test]
fn edge_evidence_extracts_http_method_from_endpoint_target_node() {
    let ws = EvWorkspace::new("ee_http_method");
    let nodes = vec![
        node("ws:p:ord", NodeKind::Project, "order-service", "services/orders", json!({})),
        node("ws:p:inv", NodeKind::Project, "inventory-service", "services/inventory", json!({})),
        node("ws:fn:reserve", NodeKind::Function, "ReserveStock", "services/orders/StockClient.cs", json!({ "start_line": 31 })),
        node("ws:ep:res", NodeKind::Endpoint, "/api/reserve", "services/inventory/StockController.cs", json!({ "http_method": "POST" })),
    ];
    let edges = vec![edge("ws:fn:reserve", "ws:ep:res", RelationshipKind::CallsEndpoint)];
    ws.write_graph(&nodes, &edges);

    let res = dispatch_evidence_route(
        &req("/api/architecture/edge-evidence?sourceId=order-service&targetId=inventory-service"),
        &ws.ctx(),
    )
    .expect("edge evidence");
    assert_eq!(res["totalCount"], 1);
    assert_eq!(res["items"][0]["operation"], "POST");
    assert_eq!(res["items"][0]["kind"], "http_call");
}

#[test]
fn edge_evidence_collects_topic_publishes_to_and_subscribes_to_directions() {
    let ws = EvWorkspace::new("ee_topic_fwd");
    let nodes = vec![
        node("ws:p:ord", NodeKind::Project, "orders", "services/orders", json!({})),
        node("ws:top:ev", NodeKind::Topic, "order.placed", "", json!({})),
        node("ws:fn:pub", NodeKind::Function, "PublishPlaced", "services/orders/Publisher.cs", json!({ "start_line": 14 })),
    ];
    let edges = vec![edge("ws:fn:pub", "ws:top:ev", RelationshipKind::PublishesTo)];
    ws.write_graph(&nodes, &edges);

    let res = dispatch_evidence_route(
        &req("/api/architecture/edge-evidence?sourceId=orders&targetId=order.placed"),
        &ws.ctx(),
    )
    .expect("topic fwd");
    assert_eq!(res["totalCount"], 1);
    assert_eq!(res["items"][0]["operation"], "PUBLISH");
    assert_eq!(res["items"][0]["kind"], "topic");
}

#[test]
fn edge_evidence_collects_topic_published_by_and_subscribed_by_reverse_directions() {
    let ws = EvWorkspace::new("ee_topic_rev");
    let nodes = vec![
        node("ws:p:bil", NodeKind::Project, "billing", "services/billing", json!({})),
        node("ws:top:ev", NodeKind::Topic, "order.placed", "", json!({})),
        node("ws:fn:sub", NodeKind::Function, "OnOrderPlaced", "services/billing/Handler.cs", json!({ "start_line": 22 })),
    ];
    let edges = vec![edge("ws:top:ev", "ws:fn:sub", RelationshipKind::SubscribedBy)];
    ws.write_graph(&nodes, &edges);

    let res = dispatch_evidence_route(
        &req("/api/architecture/edge-evidence?sourceId=billing&targetId=order.placed"),
        &ws.ctx(),
    )
    .expect("topic rev");
    assert_eq!(res["totalCount"], 1);
    assert_eq!(res["items"][0]["operation"], "SUBSCRIBE");
}

#[test]
fn edge_evidence_collects_package_implemented_by_bridge_evidence() {
    let ws = EvWorkspace::new("ee_pkg_bridge");
    let nodes = vec![
        node("ws:p:a", NodeKind::Project, "svc-a", "src/svc-a", json!({})),
        node("ws:p:b", NodeKind::Project, "svc-b", "src/svc-b", json!({})),
        node("ws:pkg:contracts", NodeKind::Package, "Company.Contracts", "", json!({})),
    ];
    let edges = vec![
        edge("ws:p:a", "ws:pkg:contracts", RelationshipKind::DependsOn),
        edge("ws:pkg:contracts", "ws:p:b", RelationshipKind::ImplementedBy),
    ];
    ws.write_graph(&nodes, &edges);

    let res = dispatch_evidence_route(
        &req("/api/architecture/edge-evidence?sourceId=svc-a&targetId=svc-b"),
        &ws.ctx(),
    )
    .expect("pkg bridge");
    assert_eq!(res["totalCount"], 1);
    assert_eq!(res["items"][0]["kind"], "import");
}

#[test]
fn edge_evidence_iterates_batch_source_ids_and_target_ids_pairs() {
    let ws = EvWorkspace::new("ee_batch");
    let nodes = vec![
        node("ws:p:a", NodeKind::Project, "svc-a", "src/a", json!({})),
        node("ws:p:b", NodeKind::Project, "svc-b", "src/b", json!({})),
        node("ws:p:c", NodeKind::Project, "svc-c", "src/c", json!({})),
        node("ws:fn:ab", NodeKind::Function, "CallB", "src/a/B.cs", json!({ "start_line": 5 })),
        node("ws:fn:cb", NodeKind::Function, "CallB2", "src/c/B.cs", json!({ "start_line": 7 })),
        node("ws:ep:b", NodeKind::Endpoint, "GET /b", "src/b/Ctrl.cs", json!({ "http_method": "GET" })),
    ];
    let edges = vec![
        edge("ws:fn:ab", "ws:ep:b", RelationshipKind::CallsEndpoint),
        edge("ws:fn:cb", "ws:ep:b", RelationshipKind::CallsEndpoint),
    ];
    ws.write_graph(&nodes, &edges);

    let res = dispatch_evidence_route(
        &req("/api/architecture/edge-evidence?sourceIds=svc-a&sourceIds=svc-c&targetIds=svc-b"),
        &ws.ctx(),
    )
    .expect("batch");
    assert_eq!(res["totalCount"], 2);
}

#[test]
fn edge_evidence_deduplicates_duplicate_records_from_same_file_and_line() {
    let ws = EvWorkspace::new("ee_dedup");
    let nodes = vec![
        node("ws:p:a", NodeKind::Project, "svc-a", "src/a", json!({})),
        node("ws:p:b", NodeKind::Project, "svc-b", "src/b", json!({})),
        node("ws:fn:1", NodeKind::Function, "Call", "src/a/Client.cs", json!({ "start_line": 10 })),
        node("ws:fn:2", NodeKind::Function, "Target", "src/b/Server.cs", json!({})),
    ];
    let edges = vec![edge("ws:fn:1", "ws:fn:2", RelationshipKind::Calls)];
    ws.write_graph(&nodes, &edges);

    let res = dispatch_evidence_route(
        &req("/api/architecture/edge-evidence?sourceIds=svc-a&sourceIds=ws:p:a&targetId=svc-b"),
        &ws.ctx(),
    )
    .expect("dedup");
    assert_eq!(res["totalCount"], 1);
}

#[test]
fn node_evidence_returns_400_when_id_missing() {
    let ws = EvWorkspace::new("ne_400");
    ws.write_graph(&[], &[]);
    let err = dispatch_evidence_route(&req("/api/architecture/node-evidence"), &ws.ctx())
        .expect_err("missing id must return 400");
    assert_eq!(err.0, 400);
}

#[test]
fn node_evidence_returns_endpoints_entrypoints_jobs_and_manifest() {
    let ws = EvWorkspace::new("ne_eps");
    let nodes = vec![
        node("ws:svc:ord", NodeKind::Service, "orders", "services/orders", json!({})),
        node("ws:ep:1", NodeKind::Endpoint, "POST /orders", "services/orders/Ctrl.cs", json!({ "http_method": "POST", "start_line": 15 })),
        node("ws:job:1", NodeKind::Job, "CleanupOrdersJob", "services/orders/Jobs.cs", json!({ "start_line": 8 })),
    ];
    ws.write_graph(&nodes, &[]);

    let res = dispatch_evidence_route(&req("/api/architecture/node-evidence?id=ws:svc:ord"), &ws.ctx())
        .expect("node evidence");
    let items = res["items"].as_array().expect("items");
    assert!(items.iter().any(|i| i["kind"] == "endpoint" && i["operation"] == "POST"));
    assert!(items.iter().any(|i| i["kind"] == "job"));
    assert!(items.iter().any(|i| i["kind"] == "config" && i["operation"] == "MANIFEST"));
}

#[test]
fn node_evidence_returns_orm_persisted_in_table_evidence() {
    let ws = EvWorkspace::new("ne_orm");
    let nodes = vec![
        node("ws:svc:ord", NodeKind::Service, "orders", "services/orders", json!({})),
        node("ws:t:order", NodeKind::Type, "OrderEntity", "services/orders/OrderEntity.cs", json!({ "start_line": 12 })),
        node("ws:tbl:orders", NodeKind::Table, "orders", "", json!({})),
    ];
    let edges = vec![edge("ws:t:order", "ws:tbl:orders", RelationshipKind::PersistedIn)];
    ws.write_graph(&nodes, &edges);

    let res = dispatch_evidence_route(&req("/api/architecture/node-evidence?id=ws:svc:ord"), &ws.ctx())
        .expect("node orm evidence");
    let items = res["items"].as_array().expect("items");
    assert!(
        items.iter().any(|i| i["kind"] == "orm" && i["operation"] == "PERSISTED_IN" && i["targetSymbol"] == "orders"),
        "Expected ORM PERSISTED_IN item, got {items:?}"
    );
}

#[test]
fn database_evidence_returns_400_when_id_missing() {
    let ws = EvWorkspace::new("db_400");
    ws.write_graph(&[], &[]);
    let err = dispatch_evidence_route(&req("/api/database/evidence"), &ws.ctx())
        .expect_err("missing id must return 400");
    assert_eq!(err.0, 400);
}

#[test]
fn database_evidence_traverses_two_hop_orm_type_persisted_in_table_database() {
    let ws = EvWorkspace::new("db_2hop_orm");
    let nodes = vec![
        node("ws:db:orders", NodeKind::Database, "OrdersDb", "", json!({ "engine": "Postgres", "schema": "public" })),
        node("ws:tbl:orders", NodeKind::Table, "orders", "", json!({})),
        node("ws:t:order", NodeKind::Type, "OrderRecord", "services/orders/OrderRecord.cs", json!({ "start_line": 9 })),
    ];
    let edges = vec![
        edge("ws:db:orders", "ws:tbl:orders", RelationshipKind::Contains),
        edge("ws:t:order", "ws:tbl:orders", RelationshipKind::PersistedIn),
    ];
    ws.write_graph(&nodes, &edges);

    let res = dispatch_evidence_route(&req("/api/database/evidence?id=OrdersDb"), &ws.ctx())
        .expect("2hop orm");
    assert_eq!(res["totalCount"], 1);
    assert_eq!(res["items"][0]["kind"], "orm");
    assert_eq!(res["items"][0]["operation"], "ORM");
    assert_eq!(res["items"][0]["callerSymbol"], "OrderRecord");
}

#[test]
fn database_evidence_traverses_two_hop_procedure_calls_to_database() {
    let ws = EvWorkspace::new("db_2hop_proc");
    let nodes = vec![
        node("ws:db:ledger", NodeKind::Database, "LedgerDb", "", json!({ "engine": "SqlServer" })),
        node("ws:proc:post", NodeKind::Procedure, "sp_PostJournal", "", json!({})),
        node("ws:fn:post", NodeKind::Function, "PostJournalAsync", "services/ledger/LedgerRepo.cs", json!({ "start_line": 44 })),
    ];
    let edges = vec![
        edge("ws:proc:post", "ws:db:ledger", RelationshipKind::DependsOn),
        edge("ws:fn:post", "ws:proc:post", RelationshipKind::Calls),
    ];
    ws.write_graph(&nodes, &edges);

    let res = dispatch_evidence_route(&req("/api/database/evidence?id=LedgerDb"), &ws.ctx())
        .expect("2hop proc");
    assert_eq!(res["totalCount"], 1);
    assert_eq!(res["items"][0]["callerSymbol"], "PostJournalAsync");
    assert_eq!(res["items"][0]["targetSymbol"], "sp_PostJournal");
}

#[test]
fn database_evidence_extracts_insert_update_delete_select_operation_verbs() {
    let ws = EvWorkspace::new("db_verbs");
    let nodes = vec![
        node("ws:db:pg", NodeKind::Database, "AppDb", "", json!({ "engine": "Postgres" })),
        node("ws:fn:upd", NodeKind::Function, "TouchStatus", "services/app/Repo.cs", json!({ "start_line": 15 })),
        node("ws:q:del", NodeKind::Query, "q_cleanup", "services/app/Repo.cs", json!({ "verb": "DELETE", "start_line": 30 })),
    ];
    let edges = vec![
        edge_props("ws:fn:upd", "ws:db:pg", RelationshipKind::WritesTo, json!({ "operation": "UPDATE" })),
        edge("ws:q:del", "ws:db:pg", RelationshipKind::UsesDb),
    ];
    ws.write_graph(&nodes, &edges);

    let res = dispatch_evidence_route(&req("/api/database/evidence?id=AppDb"), &ws.ctx())
        .expect("verbs");
    let ops: Vec<&str> = res["items"]
        .as_array()
        .expect("items")
        .iter()
        .filter_map(|i| i["operation"].as_str())
        .collect();
    assert!(ops.contains(&"UPDATE"), "Expected UPDATE in {ops:?}");
    assert!(ops.contains(&"DELETE"), "Expected DELETE in {ops:?}");
}

#[test]
fn database_evidence_filters_by_service_path_boundary() {
    let ws = EvWorkspace::new("db_svc_filter");
    let nodes = vec![
        node("ws:p:ord", NodeKind::Project, "orders", "services/orders", json!({})),
        node("ws:p:ord_v2", NodeKind::Project, "orders-v2", "services/orders-v2", json!({})),
        node("ws:db:shared", NodeKind::Database, "SharedDb", "", json!({})),
        node("ws:fn:1", NodeKind::Function, "ReadV1", "services/orders/Repo.cs", json!({})),
        node("ws:fn:2", NodeKind::Function, "ReadV2", "services/orders-v2/Repo.cs", json!({})),
    ];
    let edges = vec![
        edge("ws:fn:1", "ws:db:shared", RelationshipKind::ReadsFrom),
        edge("ws:fn:2", "ws:db:shared", RelationshipKind::ReadsFrom),
    ];
    ws.write_graph(&nodes, &edges);

    let res = dispatch_evidence_route(
        &req("/api/database/evidence?id=SharedDb&service=orders"),
        &ws.ctx(),
    )
    .expect("svc filter");
    assert_eq!(res["totalCount"], 1);
    assert_eq!(res["items"][0]["callerSymbol"], "ReadV1");
}

#[test]
fn database_evidence_avoids_substring_schema_collision_between_order_and_orders() {
    let ws = EvWorkspace::new("db_collision");
    let nodes = vec![
        node("ws:db:order", NodeKind::Database, "order", "", json!({ "engine": "Postgres" })),
        node("ws:db:orders", NodeKind::Database, "orders", "", json!({ "engine": "Postgres" })),
        node("ws:fn:1", NodeKind::Function, "QueryOrder", "src/order/Repo.cs", json!({})),
        node("ws:fn:2", NodeKind::Function, "QueryOrders", "src/orders/Repo.cs", json!({})),
    ];
    let edges = vec![
        edge("ws:fn:1", "ws:db:order", RelationshipKind::UsesDb),
        edge("ws:fn:2", "ws:db:orders", RelationshipKind::UsesDb),
    ];
    ws.write_graph(&nodes, &edges);

    let res = dispatch_evidence_route(&req("/api/database/evidence?id=order"), &ws.ctx())
        .expect("no collision");
    assert_eq!(res["totalCount"], 1);
    assert_eq!(res["items"][0]["callerSymbol"], "QueryOrder");
}

#[test]
fn database_evidence_resolves_engine_and_schema_metadata() {
    let ws = EvWorkspace::new("db_meta");
    let nodes = vec![node(
        "ws:db:pg",
        NodeKind::Database,
        "postgres.analytics",
        "",
        json!({}),
    )];
    ws.write_graph(&nodes, &[]);

    let res = dispatch_evidence_route(&req("/api/database/evidence?id=postgres.analytics"), &ws.ctx())
        .expect("meta");
    assert_eq!(res["databaseName"], "postgres.analytics");
    assert_eq!(res["engine"], "postgres");
    assert_eq!(res["schema"], "analytics");
}

#[test]
fn nodes_grid_excludes_system_node_kinds_like_counter_and_files_structure() {
    let ws = EvWorkspace::new("grid_sys");
    let nodes = vec![
        node("ws:sys:cnt", NodeKind::Counter, "node_cnt", "", json!({})),
        node("ws:sys:fs", NodeKind::FilesStructure, "files", "", json!({})),
        node("ws:svc:a", NodeKind::Service, "alpha", "svc/a", json!({})),
    ];
    ws.write_graph(&nodes, &[]);

    let r1 = build_nodes_response(&req("/api/nodes?kind=Counter"), &ws.ctx()).expect("counter");
    assert_eq!(r1["total"], 0);
    let r2 = build_nodes_response(&req("/api/nodes?kind=FilesStructure"), &ws.ctx()).expect("fs");
    assert_eq!(r2["total"], 0);
}

#[test]
fn nodes_grid_filters_by_kind_search_query_and_service_scope() {
    let ws = EvWorkspace::new("grid_filter");
    let nodes = vec![
        node("ws:svc:a", NodeKind::Service, "alpha", "services/alpha", json!({})),
        node("ws:ep:1", NodeKind::Endpoint, "/alpha/items", "services/alpha/Ctrl.cs", json!({})),
        node("ws:ep:2", NodeKind::Endpoint, "/beta/items", "services/beta/Ctrl.cs", json!({})),
    ];
    ws.write_graph(&nodes, &[]);

    let res = build_nodes_response(
        &req("/api/nodes?kind=Endpoint&service=alpha&q=items"),
        &ws.ctx(),
    )
    .expect("filtered nodes");
    assert_eq!(res["total"], 1);
    assert_eq!(res["nodes"][0]["name"], "/alpha/items");
}

#[test]
fn node_usages_returns_inbound_and_outbound_callers_with_service_and_warnings_field() {
    let ws = EvWorkspace::new("usages");
    let nodes = vec![
        node("ws:fn:callee", NodeKind::Function, "SaveOrder", "services/orders/Repo.cs", json!({ "start_line": 20 })),
        node("ws:fn:caller", NodeKind::Function, "CreateOrder", "services/orders/Handler.cs", json!({ "start_line": 10 })),
    ];
    let edges = vec![edge("ws:fn:caller", "ws:fn:callee", RelationshipKind::Calls)];
    ws.write_graph(&nodes, &edges);

    let res = build_node_usages_response(&req("/api/nodes/usages?id=ws:fn:callee"), &ws.ctx())
        .expect("usages");
    assert_eq!(res["total"], 1);
    assert_eq!(res["usages"][0]["sourceName"], "CreateOrder");
    assert!(res["warnings"].is_array());
}
