//! Tier-4 Indexing-backed E2E companion tests for HTTP REST & RFC 6455 WebSocket Server,
//! ported from `ApiServerTests.cs` & `WebSocketServerTests.cs` on a real indexed NestJS workspace.

use std::io::{Read, Write};
use std::net::TcpStream;
use std::path::PathBuf;
use std::sync::LazyLock;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use ce_http_server::{HttpServerConfig, RunningHttpServer, spawn_http_server};
use ce_indexing::{IndexOptions, IndexerV2, SemanticsRegistry};
use ce_parser_js::JsPlatform;
use ce_parser_sdk::ParserRegistry;
use serde_json::{Value, json};

static SEQ: AtomicU64 = AtomicU64::new(1);

struct SharedEnv {
    parsers: ParserRegistry,
    semantics: SemanticsRegistry,
}

static ENV: LazyLock<SharedEnv> = LazyLock::new(|| {
    let mut parsers = ParserRegistry::new();
    parsers.register_platform(&JsPlatform);
    let semantics = SemanticsRegistry::with_all_platforms();
    SharedEnv { parsers, semantics }
});

struct TempNestServer {
    root: PathBuf,
    server: RunningHttpServer,
}

impl TempNestServer {
    fn start(tag: &str) -> Self {
        let id = SEQ.fetch_add(1, Ordering::Relaxed);
        let root = std::env::temp_dir().join(format!(
            "ce2_http_ws_e2e_{tag}_{}_{}",
            std::process::id(),
            id
        ));
        let proj = root.join("SampleProject");
        std::fs::create_dir_all(&proj).expect("create SampleProject");
        std::fs::write(
            proj.join("package.json"),
            r#"{"name":"SampleProject","version":"1.0.0"}"#,
        )
        .unwrap();
        std::fs::write(
            proj.join("orders.controller.ts"),
            r#"import { Controller, Get, Post } from '@nestjs/common';
@Controller('orders')
export class OrdersController {
    @Get('list')
    async getOrders() { return this.chargeOrder(); }
    @Post('charge')
    async chargeOrder() { return true; }
}
"#,
        )
        .unwrap();

        let db = root.join(".ce").join("graph.db");
        std::fs::create_dir_all(db.parent().unwrap()).unwrap();
        let env = &*ENV;
        let mut opts = IndexOptions::new(&root, &db);
        opts.clear = true;
        IndexerV2::new(&env.parsers, &env.semantics)
            .scan(&opts)
            .expect("scan SampleProject");

        let mut cfg = HttpServerConfig::new(root.clone());
        cfg.port = 0; // ephemeral port
        cfg.db_path = Some(db);
        cfg.quiet = true;
        let mut reg = ParserRegistry::new();
        reg.register_platform(&JsPlatform);
        cfg.parsers = std::sync::Arc::new(reg);

        let server = spawn_http_server(cfg).expect("spawn http/ws server");
        Self { root, server }
    }

    fn port(&self) -> u16 {
        self.server.port
    }
}

impl Drop for TempNestServer {
    fn drop(&mut self) {
        self.server.stop();
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

fn http_request(port: u16, method: &str, path: &str, body: Option<&str>) -> (u16, String) {
    let mut stream = TcpStream::connect(("127.0.0.1", port)).expect("connect HTTP");
    stream
        .set_read_timeout(Some(Duration::from_secs(15)))
        .expect("timeout");

    let req = if let Some(b) = body {
        format!(
            "{method} {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{b}",
            b.len()
        )
    } else {
        format!(
            "{method} {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n\r\n"
        )
    };
    stream.write_all(req.as_bytes()).expect("write HTTP req");
    stream.flush().expect("flush HTTP req");

    let mut raw = Vec::new();
    stream.read_to_end(&mut raw).expect("read HTTP resp");
    let text = String::from_utf8_lossy(&raw).into_owned();
    let (head, resp_body) = text.split_once("\r\n\r\n").unwrap_or((&text, ""));
    let status: u16 = head
        .lines()
        .next()
        .and_then(|l| l.split_whitespace().nth(1))
        .and_then(|s| s.parse().ok())
        .unwrap_or(0);
    (status, resp_body.to_owned())
}

struct WsClient {
    stream: TcpStream,
}

impl WsClient {
    fn connect(port: u16) -> Self {
        let mut stream = TcpStream::connect(("127.0.0.1", port)).expect("connect WS");
        stream
            .set_read_timeout(Some(Duration::from_secs(20)))
            .expect("timeout");
        let req = format!(
            "GET /ws HTTP/1.1\r\n\
             Host: 127.0.0.1:{port}\r\n\
             Upgrade: websocket\r\n\
             Connection: Upgrade\r\n\
             Sec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n\
             Sec-WebSocket-Version: 13\r\n\r\n"
        );
        stream.write_all(req.as_bytes()).expect("send upgrade");
        stream.flush().expect("flush upgrade");

        let mut hdr = Vec::new();
        let mut b = [0u8; 1];
        while !hdr.ends_with(b"\r\n\r\n") {
            stream.read_exact(&mut b).expect("read upgrade hdr");
            hdr.push(b[0]);
        }
        let hdr_str = String::from_utf8_lossy(&hdr);
        assert!(
            hdr_str.starts_with("HTTP/1.1 101 Switching Protocols"),
            "unexpected upgrade response: {hdr_str}"
        );
        Self { stream }
    }

    fn send_text(&mut self, text: &str) {
        let payload = text.as_bytes();
        let mask: [u8; 4] = [0x11, 0x22, 0x33, 0x44];
        let mut frame = Vec::with_capacity(14 + payload.len());
        frame.push(0x81);
        let len = payload.len();
        if len <= 125 {
            frame.push(0x80 | (len as u8));
        } else if len <= 65535 {
            frame.push(0x80 | 126);
            frame.extend_from_slice(&(len as u16).to_be_bytes());
        } else {
            frame.push(0x80 | 127);
            frame.extend_from_slice(&(len as u64).to_be_bytes());
        }
        frame.extend_from_slice(&mask);
        for (i, &byte) in payload.iter().enumerate() {
            frame.push(byte ^ mask[i % 4]);
        }
        self.stream.write_all(&frame).expect("write WS frame");
        self.stream.flush().expect("flush WS frame");
    }

    fn recv_json(&mut self) -> Value {
        let mut hdr = [0u8; 2];
        self.stream.read_exact(&mut hdr).expect("read WS frame hdr");
        let opcode = hdr[0] & 0x0F;
        let len7 = (hdr[1] & 0x7F) as usize;
        let len = if len7 <= 125 {
            len7
        } else if len7 == 126 {
            let mut ext = [0u8; 2];
            self.stream.read_exact(&mut ext).unwrap();
            u16::from_be_bytes(ext) as usize
        } else {
            let mut ext = [0u8; 8];
            self.stream.read_exact(&mut ext).unwrap();
            u64::from_be_bytes(ext) as usize
        };
        let mut buf = vec![0u8; len];
        if len > 0 {
            self.stream.read_exact(&mut buf).expect("read WS payload");
        }
        assert_eq!(opcode, 0x1, "expected text frame, got {opcode:#x}");
        serde_json::from_slice(&buf).expect("parse WS JSON")
    }

    fn request(&mut self, msg_type: &str, req_id: &str, payload: Value) -> Value {
        let env = json!({
            "type": msg_type,
            "requestId": req_id,
            "payload": payload,
        });
        self.send_text(&env.to_string());
        let resp = self.recv_json();
        assert_eq!(resp["requestId"], req_id);
        resp
    }
}

#[test]
fn e2e_rest_api_root_status_architecture_projects_dependencies_and_errors() {
    let srv = TempNestServer::start("rest_core");
    let port = srv.port();

    let (st_root, root_body) = http_request(port, "GET", "/", None);
    assert_eq!(st_root, 200);
    let root_json: Value = serde_json::from_str(&root_body).unwrap();
    assert_eq!(root_json["service"], "CodeExplorer API Server");
    assert_eq!(root_json["wsEndpoint"], "/ws");

    let (st_status, status_body) = http_request(port, "GET", "/api/status", None);
    assert_eq!(st_status, 200);
    let status_json: Value = serde_json::from_str(&status_body).unwrap();
    assert_eq!(status_json["status"], "ok");

    let (st_arch, arch_body) = http_request(port, "GET", "/api/architecture", None);
    assert_eq!(st_arch, 200);
    let arch_json: Value = serde_json::from_str(&arch_body).unwrap();
    assert!(!arch_json["nodes"].as_array().unwrap().is_empty());

    let (st_proj, proj_body) = http_request(port, "GET", "/api/projects", None);
    assert_eq!(st_proj, 200);
    let proj_json: Value = serde_json::from_str(&proj_body).unwrap();
    assert!(
        proj_json
            .as_array()
            .unwrap()
            .iter()
            .any(|p| p == "SampleProject"),
        "{proj_json}"
    );

    let (st_deps, deps_body) =
        http_request(port, "GET", "/api/dependencies?project=SampleProject", None);
    assert_eq!(st_deps, 200);
    let deps_json: Value = serde_json::from_str(&deps_body).unwrap();
    assert!(deps_json["nodes"].is_array());
    assert!(deps_json["edges"].is_array());
    assert!(deps_json["metadata"].is_object());

    let (st_404, _) = http_request(port, "GET", "/api/non_existent_route", None);
    assert_eq!(st_404, 404);

    let (st_ws_http, ws_http_body) = http_request(port, "GET", "/ws", None);
    assert_eq!(st_ws_http, 400);
    assert!(ws_http_body.contains("WebSocket connection expected"));
}

#[test]
fn e2e_rest_api_gates_test_and_save_on_indexed_nestjs_workspace() {
    let srv = TempNestServer::start("rest_gates");
    let port = srv.port();

    let test_req = json!({
        "query": "MATCH (p:Project) RETURN p.name AS symbol, '' AS target, 'test project' AS message, 'package.json' AS file, 1 AS line"
    });
    let (st_test, test_body) =
        http_request(port, "POST", "/api/gates/test", Some(&test_req.to_string()));
    assert_eq!(st_test, 200, "body={test_body}");
    let test_json: Value = serde_json::from_str(&test_body).unwrap();
    assert_eq!(test_json["success"], true);
    assert!(test_json["missingColumns"].as_array().unwrap().is_empty());

    let save_req = json!({
        "gate": {
            "id": "SIG-TEST-API-001",
            "name": "API Test Gate",
            "category": "Architectural",
            "platform": "agnostic",
            "scope": "Project",
            "dimension": "Rules",
            "severity": "Warning",
            "description": "Testing gate save API endpoint.",
            "remediation": "None",
            "query": test_req["query"],
            "ratchetEnabled": false
        }
    });
    let (st_save, save_body) =
        http_request(port, "POST", "/api/gates/save", Some(&save_req.to_string()));
    assert_eq!(st_save, 200, "body={save_body}");
    let save_json: Value = serde_json::from_str(&save_body).unwrap();
    assert_eq!(save_json["success"], true);
    assert!(
        save_json["filePath"]
            .as_str()
            .is_some_and(|s| !s.is_empty()),
        "{save_json}"
    );
}

#[test]
fn e2e_ws_handshake_ping_architecture_cypher_dependencies_call_chain_and_impact() {
    let srv = TempNestServer::start("ws_ops");
    let mut ws = WsClient::connect(srv.port());

    let hs = ws.request(
        "HANDSHAKE_REQUEST",
        "hs-1",
        json!({ "clientName": "e2e", "clientVersion": "1.0.0" }),
    );
    assert_eq!(hs["type"], "HANDSHAKE_RESPONSE");
    let caps = hs["payload"]["capabilities"].as_array().unwrap();
    assert!(caps.iter().any(|c| c == "architecture"));
    assert!(caps.iter().any(|c| c == "cypher"));
    assert!(hs["payload"]["totalNodes"].as_u64().unwrap_or(0) > 0);

    let pong = ws.request("PING_REQUEST", "ping-1", json!({ "timestamp": 999888777 }));
    assert_eq!(pong["type"], "PONG_RESPONSE");
    assert_eq!(pong["payload"]["clientTimestamp"], 999888777);

    let arch = ws.request("GET_ARCHITECTURE_REQUEST", "arch-1", json!({}));
    assert_eq!(arch["type"], "QUERY_RESPONSE");
    assert_eq!(arch["payload"]["success"], true);
    assert!(!arch["payload"]["graph"]["nodes"].as_array().unwrap().is_empty());

    let cypher = ws.request(
        "EXECUTE_CYPHER_REQUEST",
        "cyp-1",
        json!({ "query": "MATCH (p:Project) RETURN p.name AS name" }),
    );
    assert_eq!(cypher["payload"]["success"], true);
    assert!(
        cypher["payload"]["rawJson"]
            .as_str()
            .unwrap_or("")
            .contains("SampleProject")
    );

    let deps = ws.request(
        "GET_DEPENDENCIES_REQUEST",
        "dep-1",
        json!({ "projectName": "SampleProject" }),
    );
    assert_eq!(deps["payload"]["success"], true);

    let chain = ws.request(
        "GET_CALL_CHAIN_REQUEST",
        "chain-1",
        json!({ "fromSymbol": "getOrders", "toSymbol": "chargeOrder", "maxDepth": 3 }),
    );
    assert_eq!(chain["payload"]["success"], true);

    let impact = ws.request(
        "GET_IMPACT_REQUEST",
        "imp-1",
        json!({ "symbolName": "chargeOrder" }),
    );
    assert_eq!(impact["payload"]["success"], true);
}

#[test]
fn e2e_ws_error_handling_for_malformed_and_invalid_messages() {
    let srv = TempNestServer::start("ws_errors");
    let mut ws = WsClient::connect(srv.port());

    let empty_q = ws.request(
        "EXECUTE_CYPHER_REQUEST",
        "err-empty",
        json!({ "query": "   " }),
    );
    assert_eq!(empty_q["type"], "ERROR_RESPONSE");
    assert_eq!(empty_q["payload"]["code"], "INVALID_QUERY");

    let bad_q = ws.request(
        "EXECUTE_CYPHER_REQUEST",
        "err-bad",
        json!({ "query": "THIS IS NOT VALID CYPHER SYNTAX !!!" }),
    );
    assert_eq!(bad_q["type"], "ERROR_RESPONSE");
    assert_eq!(bad_q["payload"]["code"], "EXECUTION_ERROR");

    ws.send_text("{ this is not: valid json }");
    let parse_err = ws.recv_json();
    assert_eq!(parse_err["type"], "ERROR_RESPONSE");
    assert_eq!(parse_err["payload"]["code"], "PARSE_ERROR");

    ws.send_text(r#"{"requestId":"no-type-1"}"#);
    let no_type = ws.recv_json();
    assert_eq!(no_type["type"], "ERROR_RESPONSE");
    assert_eq!(no_type["payload"]["code"], "INVALID_MESSAGE");

    let unk = ws.request(
        "UNSUPPORTED_RANDOM_ACTION",
        "unk-1",
        json!({ "foo": "bar" }),
    );
    assert_eq!(unk["type"], "ERROR_RESPONSE");
    assert_eq!(unk["payload"]["code"], "UNKNOWN_TYPE");
}

#[test]
fn e2e_ws_trigger_scan_and_concurrent_clients() {
    let srv = TempNestServer::start("ws_scan_multi");
    let port = srv.port();

    // 1. Multiple simultaneous WS clients can connect and ping concurrently
    let mut c1 = WsClient::connect(port);
    let mut c2 = WsClient::connect(port);
    let mut c3 = WsClient::connect(port);

    for (idx, client) in [&mut c1, &mut c2, &mut c3].into_iter().enumerate() {
        let resp = client.request(
            "PING_REQUEST",
            &format!("multi-{idx}"),
            json!({ "timestamp": idx }),
        );
        assert_eq!(resp["payload"]["clientTimestamp"], idx);
    }

    // 2. Trigger scan and verify ack + progress + completion frames
    let scan_ack = c1.request(
        "TRIGGER_SCAN_REQUEST",
        "scan-1",
        json!({ "clear": false }),
    );
    assert_eq!(scan_ack["type"], "QUERY_RESPONSE");
    assert_eq!(scan_ack["payload"]["success"], true);
    assert!(
        scan_ack["payload"]["rawJson"]
            .as_str()
            .unwrap_or("")
            .contains("scanning_started")
    );

    let mut saw_progress = false;
    let mut saw_completed = false;
    for _ in 0..32 {
        let msg = c1.recv_json();
        if msg["type"] == "SCAN_PROGRESS_EVENT" {
            saw_progress = true;
            if msg["payload"]["phase"] == "Completed" {
                saw_completed = true;
            }
        } else if msg["type"] == "GRAPH_PATCH_EVENT" {
            break;
        }
    }
    assert!(saw_progress, "expected SCAN_PROGRESS_EVENT");
    assert!(saw_completed, "expected Completed progress event");
}
