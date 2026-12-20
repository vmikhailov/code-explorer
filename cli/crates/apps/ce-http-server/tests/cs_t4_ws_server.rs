//! Tier 4 WebSocket Server tests ported from C# `WebSocketServerTests.cs` (7 tests).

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

struct WsHarness {
    root: PathBuf,
    server: Option<RunningHttpServer>,
}

struct WsClient {
    stream: TcpStream,
    buf: Vec<u8>,
}

impl WsClient {
    fn connect(port: u16) -> Self {
        let mut stream = TcpStream::connect(("127.0.0.1", port)).expect("connect ws");
        stream
            .set_read_timeout(Some(Duration::from_secs(10)))
            .expect("set timeout");
        let hs = format!(
            "GET /ws HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\nSec-WebSocket-Version: 13\r\n\r\n"
        );
        stream.write_all(hs.as_bytes()).expect("send upgrade");
        let mut buf = Vec::new();
        let mut tmp = [0u8; 4096];
        let hdr_end = loop {
            let n = stream.read(&mut tmp).expect("read upgrade");
            assert!(n > 0, "EOF during WS upgrade");
            buf.extend_from_slice(&tmp[..n]);
            if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                break pos + 4;
            }
        };
        let hdr = String::from_utf8_lossy(&buf[..hdr_end]);
        assert!(hdr.contains("101 Switching Protocols"), "got {hdr}");
        let rest = buf.split_off(hdr_end);
        Self { stream, buf: rest }
    }

    fn send_text(&mut self, text: &str) {
        let payload = text.as_bytes();
        let mask = [0x37u8, 0xFA, 0x21, 0x3D];
        let mut frame = Vec::with_capacity(payload.len() + 14);
        frame.push(0x81);
        if payload.len() < 126 {
            frame.push(0x80 | (payload.len() as u8));
        } else if payload.len() <= u16::MAX as usize {
            frame.push(0x80 | 126);
            frame.extend_from_slice(&(payload.len() as u16).to_be_bytes());
        } else {
            frame.push(0x80 | 127);
            frame.extend_from_slice(&(payload.len() as u64).to_be_bytes());
        }
        frame.extend_from_slice(&mask);
        for (i, b) in payload.iter().enumerate() {
            frame.push(b ^ mask[i % 4]);
        }
        self.stream.write_all(&frame).expect("write ws frame");
    }

    fn read_exact(&mut self, n: usize) -> Vec<u8> {
        while self.buf.len() < n {
            let mut tmp = [0u8; 4096];
            let k = self.stream.read(&mut tmp).expect("read ws frame");
            assert!(k > 0, "EOF reading WS frame");
            self.buf.extend_from_slice(&tmp[..k]);
        }
        self.buf.drain(..n).collect()
    }

    fn recv_json(&mut self) -> Value {
        let h = self.read_exact(2);
        let len = match h[1] & 0x7F {
            126 => {
                let b = self.read_exact(2);
                u16::from_be_bytes([b[0], b[1]]) as usize
            }
            127 => {
                let b = self.read_exact(8);
                u64::from_be_bytes([b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7]]) as usize
            }
            x => x as usize,
        };
        let payload = self.read_exact(len);
        serde_json::from_slice(&payload).expect("valid JSON frame")
    }

    fn call(&mut self, msg: &Value) -> Value {
        let txt = serde_json::to_string(msg).expect("serialize");
        self.send_text(&txt);
        self.recv_json()
    }
}

impl WsHarness {
    fn start(tag: &str) -> Self {
        let seq = TEST_SEQ.fetch_add(1, Ordering::Relaxed);
        let root = std::env::temp_dir().join(format!(
            "ce_http_ws_{tag}_{}_{seq}",
            std::process::id()
        ));
        let ce_dir = root.join(".ce");
        std::fs::create_dir_all(&ce_dir).expect("create .ce");
        let db_path = ce_dir.join("graph.db");

        let nodes: Vec<(&str, NodeKind, &str, Option<&str>, Option<&str>, Value)> = vec![
            (
                "ws:svc:gateway",
                NodeKind::App,
                "Gateway",
                Some("apps/gateway"),
                Some("apps/gateway"),
                json!({ "role": "App", "language": "TypeScript" }),
            ),
            (
                "ws:svc:orders",
                NodeKind::Service,
                "Orders",
                Some("services/orders"),
                Some("services/orders"),
                json!({ "language": "C#" }),
            ),
            (
                "ws:fn:entry",
                NodeKind::Function,
                "HandleCheckout",
                Some("services/orders/Checkout.cs"),
                Some("services/orders/Checkout.cs"),
                json!({ "start_line": 10 }),
            ),
            (
                "ws:fn:save",
                NodeKind::Function,
                "PersistOrder",
                Some("services/orders/Repo.cs"),
                Some("services/orders/Repo.cs"),
                json!({ "start_line": 25 }),
            ),
            (
                "ws:db:orders",
                NodeKind::Database,
                "OrdersDb",
                None,
                None,
                json!({ "engine": "Postgres" }),
            ),
        ];
        let edges = [
            ("ws:svc:gateway", "ws:svc:orders", RelationshipKind::ServiceCall),
            ("ws:svc:orders", "ws:db:orders", RelationshipKind::UsesDb),
            ("ws:fn:entry", "ws:fn:save", RelationshipKind::Calls),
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
            .expect("seed db");

        let mut cfg = HttpServerConfig::new(root.clone());
        cfg.db_path = Some(db_path);
        cfg.port = 0;
        cfg.version = "2.0.0-test".into();
        let server = spawn_http_server(cfg).expect("spawn server");
        Self {
            root,
            server: Some(server),
        }
    }

    fn client(&self) -> WsClient {
        WsClient::connect(self.server.as_ref().expect("server").port)
    }
}

impl Drop for WsHarness {
    fn drop(&mut self) {
        if let Some(mut s) = self.server.take() {
            s.stop();
        }
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

#[test]
fn ws_handshake_returns_version_workspace_counts_and_capabilities() {
    let h = WsHarness::start("hs");
    let mut c = h.client();
    let res = c.call(&json!({ "type": "HANDSHAKE_REQUEST", "requestId": "hs-1", "payload": {} }));
    assert_eq!(res["type"], "HANDSHAKE_RESPONSE");
    assert_eq!(res["requestId"], "hs-1");
    assert_eq!(res["payload"]["serverVersion"], "2.0.0-test");
    assert_eq!(res["payload"]["totalNodes"], 5);
    assert_eq!(res["payload"]["totalEdges"], 3);
    assert_eq!(res["payload"]["schemaVersion"], ce_storage::CURRENT_SCHEMA_VERSION);
}

#[test]
fn ws_get_view_request_supports_domain_tiers_and_project_map() {
    let h = WsHarness::start("view");
    let mut c = h.client();
    for view in ["domain", "tiers", "projectmap", "callflow", "databasemap", "dataflow"] {
        let res = c.call(&json!({
            "type": "GET_VIEW_REQUEST",
            "requestId": format!("v-{view}"),
            "payload": { "view": view }
        }));
        assert_eq!(res["type"], "GET_VIEW_RESPONSE", "view={view}");
        assert_eq!(res["payload"]["success"], true);
        assert!(res["payload"]["graph"]["nodes"].is_array());
    }
}

#[test]
fn ws_query_request_executes_cypher_and_returns_error_on_malformed() {
    let h = WsHarness::start("query");
    let mut c = h.client();
    let ok = c.call(&json!({
        "type": "EXECUTE_CYPHER_REQUEST",
        "requestId": "q1",
        "payload": { "query": "MATCH (n:Service) RETURN n.name AS name" }
    }));
    assert_eq!(ok["type"], "QUERY_RESPONSE");
    assert_eq!(ok["payload"]["success"], true);
    let raw = ok["payload"]["rawJson"].as_str().expect("rawJson");
    assert!(raw.contains("Orders"));

    let bad = c.call(&json!({
        "type": "EXECUTE_CYPHER_REQUEST",
        "requestId": "q2",
        "payload": { "query": "MATCH ((" }
    }));
    assert_eq!(bad["type"], "ERROR_RESPONSE");
    assert_eq!(bad["payload"]["code"], "EXECUTION_ERROR");
}

#[test]
fn ws_get_bounded_contexts_and_ontology_requests_return_valid_payloads() {
    let h = WsHarness::start("bc_ont");
    let mut c = h.client();

    let bc = c.call(&json!({
        "type": "GET_BOUNDED_CONTEXTS_REQUEST",
        "requestId": "bc-1",
        "payload": {}
    }));
    assert_eq!(bc["type"], "GET_BOUNDED_CONTEXTS_RESPONSE");
    assert!(bc["payload"]["contexts"].is_array());

    let layers = c.call(&json!({
        "type": "GET_ONTOLOGY_LAYERS_REQUEST",
        "requestId": "ont-1",
        "payload": {}
    }));
    assert_eq!(layers["type"], "GET_ONTOLOGY_LAYERS_RESPONSE");
    assert_eq!(layers["payload"]["layers"].as_array().expect("layers").len(), 5);
}

#[test]
fn ws_get_architecture_dependencies_call_chain_and_impact_work() {
    let h = WsHarness::start("analysis");
    let mut c = h.client();

    let arch = c.call(&json!({ "type": "GET_ARCHITECTURE_REQUEST", "requestId": "a1", "payload": {} }));
    assert_eq!(arch["type"], "QUERY_RESPONSE");
    assert!(arch["payload"]["graph"]["nodes"].is_array());

    let deps = c.call(&json!({ "type": "GET_DEPENDENCIES_REQUEST", "requestId": "d1", "payload": {} }));
    assert_eq!(deps["type"], "QUERY_RESPONSE");
    assert!(deps["payload"]["graph"]["nodes"].is_array());

    let chain = c.call(&json!({
        "type": "GET_CALL_CHAIN_REQUEST",
        "requestId": "c1",
        "payload": { "fromSymbol": "HandleCheckout", "toSymbol": "PersistOrder", "maxDepth": 5 }
    }));
    assert_eq!(chain["type"], "QUERY_RESPONSE");
    assert!(chain["payload"]["rawJson"].as_str().is_some());

    let imp = c.call(&json!({
        "type": "GET_IMPACT_REQUEST",
        "requestId": "i1",
        "payload": { "symbolName": "PersistOrder", "depth": 2 }
    }));
    assert_eq!(imp["type"], "QUERY_RESPONSE");
    assert!(imp["payload"]["rawJson"].as_str().is_some());
}

#[test]
fn ws_invalid_json_and_missing_type_and_unknown_type_return_error_responses() {
    let h = WsHarness::start("errs");
    let mut c = h.client();

    c.send_text("{not valid json");
    let parse_err = c.recv_json();
    assert_eq!(parse_err["type"], "ERROR_RESPONSE");
    assert_eq!(parse_err["payload"]["code"], "PARSE_ERROR");

    let missing = c.call(&json!({ "requestId": "m1", "payload": {} }));
    assert_eq!(missing["type"], "ERROR_RESPONSE");
    assert_eq!(missing["requestId"], "m1");
    assert_eq!(missing["payload"]["code"], "INVALID_MESSAGE");

    let unknown = c.call(&json!({ "type": "NO_SUCH_OP", "requestId": "u1", "payload": {} }));
    assert_eq!(unknown["type"], "ERROR_RESPONSE");
    assert_eq!(unknown["requestId"], "u1");
    assert_eq!(unknown["payload"]["code"], "UNKNOWN_TYPE");
}

#[test]
fn ws_multiple_concurrent_clients_and_ping_pong_work_cleanly() {
    let h = WsHarness::start("multi_ping");
    let mut c1 = h.client();
    let mut c2 = h.client();

    let p1 = c1.call(&json!({
        "type": "PING_REQUEST",
        "requestId": "p1",
        "payload": { "timestamp": 123456 }
    }));
    let p2 = c2.call(&json!({
        "type": "PING_REQUEST",
        "requestId": "p2",
        "payload": { "timestamp": 654321 }
    }));
    assert_eq!(p1["type"], "PONG_RESPONSE");
    assert_eq!(p1["payload"]["clientTimestamp"], 123456);
    assert_eq!(p2["type"], "PONG_RESPONSE");
    assert_eq!(p2["payload"]["clientTimestamp"], 654321);
}
