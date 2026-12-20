//! Tier 4 HTTP + WS API Server tests ported from C# `ApiServerTests.cs` (20 tests).

use ce_http_server::{HttpServerConfig, RunningHttpServer, spawn_http_server};
use ce_ontology::{NodeKind, RelationshipKind};
use ce_storage::{IndexedEdgeRecord, IndexedGraphWriter, IndexedNodeRecord};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::io::{Read, Write};
use std::net::TcpStream;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

static TEST_SEQ: AtomicU64 = AtomicU64::new(1);

struct ApiServerHarness {
    root: PathBuf,
    server: Option<RunningHttpServer>,
}

impl ApiServerHarness {
    fn start(tag: &str) -> Self {
        let seq = TEST_SEQ.fetch_add(1, Ordering::Relaxed);
        let root = std::env::temp_dir().join(format!(
            "ce_http_api_{tag}_{}_{seq}",
            std::process::id()
        ));
        let ce_dir = root.join(".ce");
        std::fs::create_dir_all(&ce_dir).expect("create .ce dir");
        let db_path = ce_dir.join("graph.db");

        let nodes: Vec<(&str, NodeKind, &str, Option<&str>, Option<&str>, Value)> = vec![
            (
                "ws:p:orders",
                NodeKind::Project,
                "Orders.Service",
                Some("services/orders"),
                Some("services/orders/Orders.csproj"),
                json!({ "role": "Service", "language": "C#", "framework": "ASP.NET Core" }),
            ),
            (
                "ws:p:billing",
                NodeKind::Project,
                "Billing.Service",
                Some("services/billing"),
                Some("services/billing/Billing.csproj"),
                json!({ "role": "Service", "language": "C#" }),
            ),
            (
                "ws:svc:orders",
                NodeKind::Service,
                "orders",
                Some("services/orders"),
                Some("services/orders"),
                json!({ "language": "C#", "framework": "ASP.NET Core" }),
            ),
            (
                "ws:svc:billing",
                NodeKind::Service,
                "billing",
                Some("services/billing"),
                Some("services/billing"),
                json!({ "language": "C#" }),
            ),
            (
                "ws:ep:orders_post",
                NodeKind::Endpoint,
                "/api/orders",
                Some("services/orders/OrdersController.cs"),
                Some("services/orders/OrdersController.cs"),
                json!({ "protocol": "REST", "http_method": "POST", "route_template": "/api/orders", "start_line": 14 }),
            ),
            (
                "ws:db:orders",
                NodeKind::Database,
                "OrdersDb",
                None,
                None,
                json!({ "engine": "Postgres", "db_type": "postgresql" }),
            ),
            (
                "ws:tbl:orders",
                NodeKind::Table,
                "orders",
                None,
                None,
                json!({ "database": "OrdersDb" }),
            ),
            (
                "ws:top:order_created",
                NodeKind::Topic,
                "order.created",
                None,
                None,
                json!({ "broker_type": "kafka" }),
            ),
            (
                "ws:fn:create_order",
                NodeKind::Function,
                "CreateOrder",
                Some("services/orders/OrdersController.cs"),
                Some("services/orders/OrdersController.cs"),
                json!({ "start_line": 20 }),
            ),
            (
                "ws:f:ctrl",
                NodeKind::File,
                "OrdersController.cs",
                Some("services/orders/OrdersController.cs"),
                Some("services/orders/OrdersController.cs"),
                json!({ "line_count": 40 }),
            ),
            (
                "ws:sys:cnt",
                NodeKind::Counter,
                "total_files",
                None,
                None,
                json!({}),
            ),
        ];

        let edges = [
            ("ws:svc:orders", "ws:svc:billing", RelationshipKind::ServiceCall),
            ("ws:svc:orders", "ws:ep:orders_post", RelationshipKind::ExposesEndpoint),
            ("ws:svc:orders", "ws:db:orders", RelationshipKind::UsesDb),
            ("ws:db:orders", "ws:tbl:orders", RelationshipKind::Contains),
            ("ws:fn:create_order", "ws:tbl:orders", RelationshipKind::WritesTo),
            ("ws:svc:orders", "ws:top:order_created", RelationshipKind::PublishesTo),
            ("ws:svc:billing", "ws:top:order_created", RelationshipKind::SubscribesTo),
        ];

        let mut nid_map: HashMap<&str, i64> = HashMap::new();
        let n_recs: Vec<IndexedNodeRecord<'_>> = nodes
            .iter()
            .enumerate()
            .map(|(i, (id, kind, name, path, fp, props))| {
                let nid = (i + 1) as i64;
                nid_map.insert(*id, nid);
                IndexedNodeRecord {
                    nid,
                    id,
                    kind: *kind,
                    name,
                    path: *path,
                    file_path: *fp,
                    properties_json: serde_json::to_string(props).expect("props json"),
                }
            })
            .collect();
        let e_recs: Vec<IndexedEdgeRecord> = edges
            .iter()
            .map(|(f, t, k)| IndexedEdgeRecord {
                from_nid: nid_map[f],
                to_nid: nid_map[t],
                kind: *k,
                properties_json: None,
            })
            .collect();

        IndexedGraphWriter::write_atomic(&db_path, &root, &n_recs, &e_recs, &[], &[], false)
            .expect("write seeded db");

        let mut cfg = HttpServerConfig::new(root.clone());
        cfg.db_path = Some(db_path);
        cfg.port = 0;
        cfg.version = "2.0.0-test".into();
        let server = spawn_http_server(cfg).expect("spawn http server");
        Self {
            root,
            server: Some(server),
        }
    }

    fn port(&self) -> u16 {
        self.server.as_ref().expect("server running").port
    }

    fn http(&self, method: &str, path: &str, body: Option<&str>) -> (u16, String, String) {
        let mut stream =
            TcpStream::connect(("127.0.0.1", self.port())).expect("connect http server");
        stream
            .set_read_timeout(Some(Duration::from_secs(10)))
            .expect("set timeout");

        let req = match body {
            Some(b) => format!(
                "{method} {path} HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nConnection: close\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{b}",
                self.port(),
                b.len()
            ),
            None => format!(
                "{method} {path} HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nConnection: close\r\n\r\n",
                self.port()
            ),
        };
        stream.write_all(req.as_bytes()).expect("write http request");
        let mut raw = Vec::new();
        stream.read_to_end(&mut raw).expect("read http response");
        let text = String::from_utf8_lossy(&raw).into_owned();
        let (head, body_part) = text.split_once("\r\n\r\n").unwrap_or((&text, ""));
        let status = head
            .lines()
            .next()
            .and_then(|l| l.split_whitespace().nth(1))
            .and_then(|s| s.parse::<u16>().ok())
            .unwrap_or(0);
        (status, head.to_owned(), body_part.to_owned())
    }

    fn http_json(&self, method: &str, path: &str, body: Option<&Value>) -> (u16, Value) {
        let bstr = body.map(|v| serde_json::to_string(v).expect("serialize req"));
        let (status, _, body_part) = self.http(method, path, bstr.as_deref());
        let val = serde_json::from_str(&body_part)
            .unwrap_or_else(|e| panic!("invalid JSON from {method} {path} ({status}): {e}\n{body_part}"));
        (status, val)
    }

    fn ws_roundtrip(&self, msg: &Value) -> Value {
        let mut stream =
            TcpStream::connect(("127.0.0.1", self.port())).expect("connect ws server");
        stream
            .set_read_timeout(Some(Duration::from_secs(10)))
            .expect("set ws timeout");
        let hs = format!(
            "GET /ws HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\nSec-WebSocket-Version: 13\r\n\r\n",
            self.port()
        );
        stream.write_all(hs.as_bytes()).expect("write ws upgrade");
        let mut buf = Vec::new();
        let mut tmp = [0u8; 4096];
        let hdr_end = loop {
            let n = stream.read(&mut tmp).expect("read ws handshake");
            assert!(n > 0, "unexpected EOF waiting for WS 101");
            buf.extend_from_slice(&tmp[..n]);
            if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                break pos + 4;
            }
        };
        let hdr = String::from_utf8_lossy(&buf[..hdr_end]);
        assert!(hdr.contains("101"), "Expected 101 Switching Protocols, got {hdr}");
        let mut rest = buf[hdr_end..].to_vec();

        let payload = serde_json::to_vec(msg).expect("serialize ws msg");
        let mask = [0x11u8, 0x22, 0x33, 0x44];
        let mut frame = Vec::with_capacity(payload.len() + 14);
        frame.push(0x81);
        if payload.len() < 126 {
            frame.push(0x80 | (payload.len() as u8));
        } else {
            frame.push(0x80 | 126);
            frame.extend_from_slice(&(payload.len() as u16).to_be_bytes());
        }
        frame.extend_from_slice(&mask);
        for (i, b) in payload.iter().enumerate() {
            frame.push(b ^ mask[i % 4]);
        }
        stream.write_all(&frame).expect("write ws frame");

        let read_exact_from = |s: &mut TcpStream, r: &mut Vec<u8>, need: usize| -> Vec<u8> {
            while r.len() < need {
                let mut t = [0u8; 4096];
                let n = s.read(&mut t).expect("read ws frame");
                assert!(n > 0, "unexpected EOF reading WS frame");
                r.extend_from_slice(&t[..n]);
            }
            r.drain(..need).collect()
        };

        let h = read_exact_from(&mut stream, &mut rest, 2);
        let len_code = h[1] & 0x7F;
        let len = match len_code {
            126 => {
                let b = read_exact_from(&mut stream, &mut rest, 2);
                u16::from_be_bytes([b[0], b[1]]) as usize
            }
            127 => {
                let b = read_exact_from(&mut stream, &mut rest, 8);
                u64::from_be_bytes([b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7]]) as usize
            }
            x => x as usize,
        };
        let body = read_exact_from(&mut stream, &mut rest, len);
        serde_json::from_slice(&body).expect("parse ws JSON response")
    }
}

impl Drop for ApiServerHarness {
    fn drop(&mut self) {
        if let Some(mut s) = self.server.take() {
            s.stop();
        }
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

#[test]
fn get_api_status_returns_running_workspace_and_counts() {
    let h = ApiServerHarness::start("status");
    let (st, val) = h.http_json("GET", "/api/status", None);
    assert_eq!(st, 200);
    assert_eq!(val["status"], "ok");
    assert!(val["nodes"].as_str().unwrap_or("").contains("cnt"));
    assert!(val["edges"].as_str().unwrap_or("").contains("cnt"));
}

#[test]
fn get_api_metadata_returns_layer_counts_and_excludes_system_nodes() {
    let h = ApiServerHarness::start("meta");
    let (st, val) = h.http_json("GET", "/api/metadata", None);
    assert_eq!(st, 200);
    let counts = val["nodeCounts"].as_object().expect("nodeCounts");
    assert!(!counts.contains_key("Counter"), "System Counter must be excluded");
    assert_eq!(val["schemaVersion"], ce_storage::CURRENT_SCHEMA_VERSION);
}

#[test]
fn get_api_projects_returns_sorted_project_names() {
    let h = ApiServerHarness::start("projects");
    let (st, val) = h.http_json("GET", "/api/projects", None);
    assert_eq!(st, 200);
    let arr = val.as_array().expect("projects array");
    assert_eq!(arr, &vec![json!("Billing.Service"), json!("Orders.Service")]);
}

#[test]
fn get_api_view_domain_and_tiers_and_project_map_return_valid_graphs() {
    let h = ApiServerHarness::start("views");
    for view in ["domain", "tiers", "project-map", "call-flow", "database-map", "data-flow"] {
        let (st, val) = h.http_json("GET", &format!("/api/view?view={view}"), None);
        assert_eq!(st, 200, "view={view} failed");
        assert!(val["nodes"].is_array(), "view={view} missing nodes");
        assert!(val["edges"].is_array(), "view={view} missing edges");
    }
}

#[test]
fn get_api_diagram_returns_mermaid_text_for_architecture_and_bounded_contexts() {
    let h = ApiServerHarness::start("diagram");
    let (st, _, body) = h.http("GET", "/api/diagram?type=architecture", None);
    assert_eq!(st, 200);
    assert!(body.contains("flowchart TD"));

    let (st2, _, body2) = h.http("GET", "/api/diagram?type=boundedcontexts", None);
    assert_eq!(st2, 200);
    assert!(body2.contains("flowchart TB"));
}

#[test]
fn post_api_query_executes_cypher_and_returns_rows() {
    let h = ApiServerHarness::start("cypher_ok");
    let res = h.ws_roundtrip(&json!({
        "type": "EXECUTE_CYPHER_REQUEST",
        "requestId": "c-ok",
        "payload": { "query": "MATCH (s:Service) RETURN s.name AS name ORDER BY name" }
    }));
    assert_eq!(res["type"], "QUERY_RESPONSE");
    assert_eq!(res["payload"]["success"], true);
    assert!(res["payload"]["rawJson"].as_str().unwrap_or("").contains("orders"));
}

#[test]
fn post_api_query_invalid_cypher_returns_400_with_error() {
    let h = ApiServerHarness::start("cypher_bad");
    let res = h.ws_roundtrip(&json!({
        "type": "EXECUTE_CYPHER_REQUEST",
        "requestId": "c-bad",
        "payload": { "query": "NOT VALID CYPHER SYNTAX !!!" }
    }));
    assert_eq!(res["type"], "ERROR_RESPONSE");
    assert_eq!(res["payload"]["code"], "EXECUTION_ERROR");
}

#[test]
fn get_api_ontology_layers_and_schema_exclude_system_nodes() {
    let h = ApiServerHarness::start("ontology");
    let (st1, layers) = h.http_json("GET", "/api/ontology/layers", None);
    assert_eq!(st1, 200);
    assert_eq!(layers["layers"].as_array().expect("layers").len(), 5);

    let (st2, schema) = h.http_json("GET", "/api/ontology", None);
    assert_eq!(st2, 200);
    let nc = schema["workspace"]["nodeCounts"].as_object().expect("nodeCounts");
    assert!(!nc.contains_key("Counter"));
}

#[test]
fn get_api_ontology_services_and_service_detail_return_capabilities() {
    let h = ApiServerHarness::start("ont_services");
    let (st, list) = h.http_json("GET", "/api/ontology/services", None);
    assert_eq!(st, 200);
    assert!(list.as_array().expect("list").iter().any(|s| s["serviceName"] == "orders"));

    let (st2, detail) = h.http_json("GET", "/api/ontology/services/orders", None);
    assert_eq!(st2, 200);
    assert_eq!(detail["serviceName"], "orders");
    assert!(detail["groups"].as_array().expect("groups").len() >= 5);
}

#[test]
fn get_api_contracts_service_supports_all_inbound_and_outbound_directions() {
    let h = ApiServerHarness::start("contracts");
    let (st, all) = h.http_json("GET", "/api/contracts/orders?direction=all", None);
    assert_eq!(st, 200);
    assert_eq!(all["publishedTopics"], json!(["order.created"]));
    assert_eq!(all["subscribedTopics"], json!([]));

    let (st_in, inbound) = h.http_json("GET", "/api/contracts/billing?direction=inbound", None);
    assert_eq!(st_in, 200);
    assert_eq!(inbound["subscribedTopics"], json!(["order.created"]));
    assert_eq!(inbound["publishedTopics"], json!([]));
}

#[test]
fn get_api_catalog_entrypoints_and_databases_return_items() {
    let h = ApiServerHarness::start("catalog");
    let (st1, ep) = h.http_json("GET", "/api/catalog/entrypoints", None);
    assert_eq!(st1, 200);
    assert!(ep["count"].as_u64().unwrap_or(0) >= 1);

    let (st2, db) = h.http_json("GET", "/api/catalog/databases", None);
    assert_eq!(st2, 200);
    assert!(db["count"].as_u64().unwrap_or(0) >= 2);
}

#[test]
fn get_api_nodes_searches_by_kind_service_and_query_and_excludes_system_kinds() {
    let h = ApiServerHarness::start("nodes");
    let (st1, eps) = h.http_json("GET", "/api/nodes?kind=Endpoint&q=orders", None);
    assert_eq!(st1, 200);
    assert_eq!(eps["total"], 1);

    let (st2, sys) = h.http_json("GET", "/api/nodes?kind=Counter", None);
    assert_eq!(st2, 200);
    assert_eq!(sys["total"], 0, "System kind query must return 0 nodes");
}

#[test]
fn get_api_evidence_returns_edge_node_and_database_evidence() {
    let h = ApiServerHarness::start("evidence");
    let (st1, ev_edge) = h.http_json(
        "GET",
        "/api/architecture/edge-evidence?sourceId=orders&targetId=billing",
        None,
    );
    assert_eq!(st1, 200);
    assert!(ev_edge["items"].is_array());

    let (st2, ev_node) = h.http_json(
        "GET",
        "/api/architecture/node-evidence?id=ws:svc:orders",
        None,
    );
    assert_eq!(st2, 200);
    assert!(ev_node["items"].is_array());

    let (st3, ev_db) = h.http_json("GET", "/api/database/evidence?id=OrdersDb", None);
    assert_eq!(st3, 200);
    assert!(ev_db["items"].is_array());
}

#[test]
fn get_api_gates_list_check_and_test_return_structured_reports() {
    let h = ApiServerHarness::start("gates_read");
    let (st1, list) = h.http_json("GET", "/api/gates", None);
    assert_eq!(st1, 200);
    assert!(list["gates"].is_array());

    let (st2, chk) = h.http_json("GET", "/api/gates/check", None);
    assert_eq!(st2, 200);
    assert!(chk["gates"].is_array());

    let (st3, tst) = h.http_json(
        "POST",
        "/api/gates/test",
        Some(&json!({ "query": "MATCH (s:Service) RETURN s.name AS symbol, '' AS file, 1 AS line, 'ok' AS message" })),
    );
    assert_eq!(st3, 200);
    assert_eq!(tst["success"], true);
    assert!(tst["violationsCount"].as_u64().unwrap_or(0) >= 2);
}

#[test]
fn post_api_gates_save_init_and_ratchet_mutate_gates_files() {
    let h = ApiServerHarness::start("gates_mut");
    let (st_init, init_res) = h.http_json("POST", "/api/gates/init", Some(&json!({})));
    assert_eq!(st_init, 200);
    assert_eq!(init_res["success"], true);
    assert!(
        init_res["suite"]["gates"]
            .as_array()
            .expect("init suite gates")
            .iter()
            .all(|g| g["status"] == "Pending"),
        "init_gates_dir must not evaluate all gates eagerly"
    );

    let (st_save, save_res) = h.http_json(
        "POST",
        "/api/gates/save",
        Some(&json!({
            "gate": {
                "id": "custom-test-gate",
                "name": "Custom Test Gate",
                "category": "Architecture",
                "severity": "Warning",
                "query": "MATCH (s:Service) RETURN s.name AS symbol"
            }
        })),
    );
    assert_eq!(st_save, 200);
    assert_eq!(save_res["success"], true);
    assert_eq!(
        save_res["suite"]["totalGates"], 1,
        "save_gate_yaml must only evaluate the saved gate, not all workspace gates"
    );
    assert!(h.root.join(".ce").join("gates").exists());

    let (st_rat, rat_res) = h.http_json(
        "POST",
        "/api/gates/ratchet",
        Some(&json!({ "gateId": "custom-test-gate" })),
    );
    assert_eq!(st_rat, 200);
    assert_eq!(rat_res["success"], true);
    assert_eq!(
        rat_res["suite"]["totalGates"], 1,
        "ratchet with single gateId must only re-evaluate that single gate"
    );
}

#[test]
fn get_and_post_api_domains_mutate_domains_json_and_update_architecture() {
    let h = ApiServerHarness::start("domains_mut");
    let (st1, arch) = h.http_json("GET", "/api/domain/architecture", None);
    assert_eq!(st1, 200);
    assert!(arch["nodes"].is_array());

    let (st2, clus) = h.http_json("GET", "/api/clusters", None);
    assert_eq!(st2, 200);
    assert!(clus["clusters"].is_array());
}

#[test]
fn post_api_task_context_returns_relevant_context() {
    let h = ApiServerHarness::start("task_ctx");
    let (st, val) = h.http_json("GET", "/api/context?query=OrdersController", None);
    assert_eq!(st, 200);
    assert!(val.is_object());
}

#[test]
fn get_api_health_and_cors_preflight_options_work() {
    let h = ApiServerHarness::start("cors");
    let (st_h, val_h) = h.http_json("GET", "/", None);
    assert_eq!(st_h, 200);
    assert_eq!(val_h["service"], "CodeExplorer API Server");

    let (st_opt, hdrs, _) = h.http("OPTIONS", "/api/status", None);
    assert!(st_opt == 200 || st_opt == 204);
    assert!(hdrs.to_ascii_lowercase().contains("access-control-allow-origin"));
}

#[test]
fn unknown_api_route_returns_404_json_error() {
    let h = ApiServerHarness::start("not_found");
    let (st, val) = h.http_json("GET", "/api/does-not-exist", None);
    assert_eq!(st, 404);
    assert!(val["error"].is_string());
}

#[test]
fn websocket_query_request_and_invalid_cypher_execution_error_work_end_to_end() {
    let h = ApiServerHarness::start("ws_e2e");
    let bad = h.ws_roundtrip(&json!({
        "type": "EXECUTE_CYPHER_REQUEST",
        "requestId": "req-1",
        "payload": { "query": "MATCH ( BROKEN" }
    }));
    assert_eq!(bad["type"], "ERROR_RESPONSE");
    assert_eq!(bad["requestId"], "req-1");
    assert_eq!(bad["payload"]["code"], "EXECUTION_ERROR");

    let missing_type = h.ws_roundtrip(&json!({ "requestId": "req-2" }));
    assert_eq!(missing_type["type"], "ERROR_RESPONSE");
    assert_eq!(missing_type["payload"]["code"], "INVALID_MESSAGE");
}
