//! End-to-end WebSocket (RFC 6455) + REST integration test simulating `vscode-extension`
//! (`ProcessManager`, `ServerTransport`, `HostRpcBroker`, `WebviewServerTransport`, `GateStateManager`).

use ce_http_server::{HttpServerConfig, spawn_http_server};
use serde_json::{Value, json};
use std::io::{Read, Write};
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

static NEXT_ID: AtomicU64 = AtomicU64::new(1);

struct TempWorkspace {
    root: PathBuf,
}

impl TempWorkspace {
    fn create_sample_solution() -> Self {
        let unique = format!(
            "ce_vscode_e2e_{}_{}",
            std::process::id(),
            NEXT_ID.fetch_add(1, Ordering::Relaxed)
        );
        let root = std::env::temp_dir().join(unique);
        let orders_dir = root.join("src").join("Orders.Api");
        let billing_dir = root.join("src").join("Billing.Core");
        std::fs::create_dir_all(&orders_dir).expect("create Orders.Api dir");
        std::fs::create_dir_all(&billing_dir).expect("create Billing.Core dir");
        std::fs::create_dir_all(root.join(".ce")).expect("create .ce dir");

        std::fs::write(
            billing_dir.join("Billing.Core.csproj"),
            r#"<Project Sdk="Microsoft.NET.Sdk">
  <PropertyGroup>
    <TargetFramework>net8.0</TargetFramework>
  </PropertyGroup>
</Project>
"#,
        )
        .expect("write Billing.Core.csproj");

        std::fs::write(
            billing_dir.join("PaymentValidator.cs"),
            r#"namespace Billing.Core;

public class PaymentValidator
{
    public bool ValidatePayment(decimal amount, string customerEmail)
    {
        if (amount <= 0)
        {
            return false;
        }
        return !string.IsNullOrEmpty(customerEmail);
    }
}
"#,
        )
        .expect("write PaymentValidator.cs");

        std::fs::write(
            orders_dir.join("Orders.Api.csproj"),
            r#"<Project Sdk="Microsoft.NET.Sdk.Web">
  <PropertyGroup>
    <TargetFramework>net8.0</TargetFramework>
  </PropertyGroup>
  <ItemGroup>
    <ProjectReference Include="..\Billing.Core\Billing.Core.csproj" />
    <PackageReference Include="Dapper" Version="2.1.35" />
  </ItemGroup>
</Project>
"#,
        )
        .expect("write Orders.Api.csproj");

        std::fs::write(
            orders_dir.join("OrdersController.cs"),
            r#"using System;
using System.Data;
using Microsoft.AspNetCore.Mvc;
using Billing.Core;

namespace Orders.Api;

[ApiController]
[Route("api/orders")]
public class OrdersController
{
    private readonly PaymentValidator _validator = new PaymentValidator();

    [HttpPost]
    public string CreateOrder(IDbConnection db, decimal amount, string email)
    {
        if (!_validator.ValidatePayment(amount, email))
        {
            return "invalid";
        }
        try
        {
            var checkSql = "SELECT id, email FROM customers WHERE email = @email";
            var insertSql = "INSERT INTO orders (customer_email, total) VALUES (@email, @amount)";
            return insertSql + checkSql;
        }
        catch (Exception)
        {
        }
        return "ok";
    }
}
"#,
        )
        .expect("write OrdersController.cs");

        Self { root }
    }

    fn path(&self) -> &Path {
        &self.root
    }
}

impl Drop for TempWorkspace {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

/// Minimal RFC 6455 masked WebSocket client matching browser `WebSocket` framing.
struct WsTestClient {
    stream: TcpStream,
}

impl WsTestClient {
    fn connect(port: u16) -> Self {
        let mut stream =
            TcpStream::connect(("127.0.0.1", port)).expect("connect TCP to WebSocket port");
        stream
            .set_read_timeout(Some(Duration::from_secs(30)))
            .expect("set read timeout");

        let req = format!(
            "GET /ws HTTP/1.1\r\n\
             Host: 127.0.0.1:{port}\r\n\
             Upgrade: websocket\r\n\
             Connection: Upgrade\r\n\
             Sec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n\
             Sec-WebSocket-Version: 13\r\n\r\n"
        );
        stream.write_all(req.as_bytes()).expect("send upgrade request");
        stream.flush().expect("flush upgrade");

        let mut header_buf = Vec::with_capacity(256);
        let mut byte = [0u8; 1];
        while !header_buf.ends_with(b"\r\n\r\n") {
            stream
                .read_exact(&mut byte)
                .expect("read WebSocket 101 response headers");
            header_buf.push(byte[0]);
        }
        let header_str = String::from_utf8_lossy(&header_buf);
        assert!(
            header_str.starts_with("HTTP/1.1 101 Switching Protocols"),
            "Expected 101 Switching Protocols, got: {header_str}"
        );
        assert!(
            header_str.contains("Sec-WebSocket-Accept: s3pPLMBiTxaQ9kYGzzhZRbK+xOo="),
            "Missing valid RFC 6455 Sec-WebSocket-Accept header: {header_str}"
        );

        Self { stream }
    }

    /// Sends a client-masked RFC 6455 frame with explicit FIN bit.
    fn send_masked_frame_fin(&mut self, fin: bool, opcode: u8, payload: &[u8]) {
        let mask_key: [u8; 4] = [0x37, 0xFA, 0x21, 0x3D];
        let mut frame = Vec::with_capacity(14 + payload.len());
        frame.push((if fin { 0x80 } else { 0x00 }) | (opcode & 0x0F));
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
        frame.extend_from_slice(&mask_key);
        for (i, &b) in payload.iter().enumerate() {
            frame.push(b ^ mask_key[i % 4]);
        }
        self.stream.write_all(&frame).expect("write masked WS frame");
        self.stream.flush().expect("flush masked WS frame");
    }

    /// Sends a client-masked RFC 6455 frame (supports 7-bit, 16-bit, and 64-bit extended lengths).
    fn send_masked_frame(&mut self, opcode: u8, payload: &[u8]) {
        self.send_masked_frame_fin(true, opcode, payload);
    }

    fn read_frame(&mut self) -> (u8, Vec<u8>) {
        let mut hdr = [0u8; 2];
        self.stream.read_exact(&mut hdr).expect("read WS frame header");
        let opcode = hdr[0] & 0x0F;
        let masked = (hdr[1] & 0x80) != 0;
        assert!(!masked, "Server-to-client WebSocket frames must NOT be masked");
        let len7 = (hdr[1] & 0x7F) as usize;
        let len = if len7 <= 125 {
            len7
        } else if len7 == 126 {
            let mut ext = [0u8; 2];
            self.stream.read_exact(&mut ext).expect("read 16-bit WS len");
            u16::from_be_bytes(ext) as usize
        } else {
            let mut ext = [0u8; 8];
            self.stream.read_exact(&mut ext).expect("read 64-bit WS len");
            u64::from_be_bytes(ext) as usize
        };
        let mut body = vec![0u8; len];
        if len > 0 {
            self.stream.read_exact(&mut body).expect("read WS payload");
        }
        (opcode, body)
    }

    fn send_json(&mut self, msg_type: &str, req_id: &str, payload: Value) {
        let env = json!({
            "type": msg_type,
            "requestId": req_id,
            "payload": payload,
        });
        let text = env.to_string();
        self.send_masked_frame(0x1, text.as_bytes());
    }

    fn recv_json(&mut self) -> Value {
        let (opcode, bytes) = self.read_frame();
        assert_eq!(opcode, 0x1, "Expected text frame (0x1), got {opcode:#x}");
        serde_json::from_slice(&bytes).expect("parse server WS JSON envelope")
    }

    fn request(&mut self, msg_type: &str, req_id: &str, payload: Value) -> Value {
        self.send_json(msg_type, req_id, payload);
        let resp = self.recv_json();
        assert_eq!(resp["requestId"], req_id);
        resp
    }
}

fn http_call(port: u16, method: &str, path: &str, json_body: Option<&Value>) -> (u16, Vec<u8>) {
    let mut stream = TcpStream::connect(("127.0.0.1", port)).expect("connect HTTP");
    stream
        .set_read_timeout(Some(Duration::from_secs(30)))
        .expect("set HTTP read timeout");

    let body_bytes = json_body.map(|v| v.to_string().into_bytes()).unwrap_or_default();
    let req = if json_body.is_some() {
        format!(
            "{method} {path} HTTP/1.1\r\n\
             Host: 127.0.0.1:{port}\r\n\
             Accept: application/json\r\n\
             Content-Type: application/json\r\n\
             Content-Length: {}\r\n\
             Connection: close\r\n\r\n",
            body_bytes.len()
        )
    } else {
        format!(
            "{method} {path} HTTP/1.1\r\n\
             Host: 127.0.0.1:{port}\r\n\
             Accept: application/json\r\n\
             Connection: close\r\n\r\n"
        )
    };
    stream.write_all(req.as_bytes()).expect("write HTTP headers");
    if !body_bytes.is_empty() {
        stream.write_all(&body_bytes).expect("write HTTP body");
    }
    stream.flush().expect("flush HTTP request");

    let mut raw = Vec::new();
    stream.read_to_end(&mut raw).expect("read HTTP response");
    let split = raw
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .expect("HTTP header separator");
    let head = String::from_utf8_lossy(&raw[..split]);
    let first_line = head.lines().next().unwrap_or("");
    let status: u16 = first_line
        .split_whitespace()
        .nth(1)
        .and_then(|s| s.parse().ok())
        .expect("parse HTTP status code");
    (status, raw[split + 4..].to_vec())
}

fn http_json(port: u16, method: &str, path: &str, body: Option<&Value>) -> (u16, Value) {
    let (status, bytes) = http_call(port, method, path, body);
    let val = if bytes.is_empty() {
        Value::Null
    } else {
        serde_json::from_slice(&bytes).unwrap_or_else(|e| {
            panic!(
                "Invalid JSON on {method} {path} (status {status}): {e}\nBody: {}",
                String::from_utf8_lossy(&bytes)
            )
        })
    };
    (status, val)
}

#[test]
fn vscode_extension_full_websocket_and_rest_simulation() {
    let ws = TempWorkspace::create_sample_solution();
    let mut cfg = HttpServerConfig::new(ws.path().to_path_buf());
    let mut reg = ce_parser_sdk::ParserRegistry::new();
    reg.register_platform(&ce_parser_common::CommonPlatform);
    reg.register_platform(&ce_parser_dotnet::DotnetPlatform);
    cfg.parsers = std::sync::Arc::new(reg);
    cfg.quiet = true;

    let mut server = spawn_http_server(cfg).expect("spawn in-process HTTP + WS server");
    let port = server.port;
    assert!(port > 0);
    assert_eq!(server.handshake_json["status"], "ready");
    assert_eq!(server.handshake_json["port"], port);
    assert_eq!(
        server.handshake_json["wsUrl"],
        format!("ws://127.0.0.1:{port}/ws")
    );
    assert_eq!(
        server.handshake_json["httpUrl"],
        format!("http://127.0.0.1:{port}")
    );

    // 1. Plain HTTP GET to /ws without Upgrade header must return 400.
    let (bad_ws_status, _) = http_call(port, "GET", "/ws", None);
    assert_eq!(bad_ws_status, 400);

    // 2. Connect simulated `WebviewServerTransport` over RFC 6455 WebSocket.
    let mut client = WsTestClient::connect(port);

    // 2a. Low-level RFC 6455 Ping (0x9) -> Pong (0xA).
    client.send_masked_frame(0x9, b"ce-keepalive");
    let (pong_op, pong_payload) = client.read_frame();
    assert_eq!(pong_op, 0xA);
    assert_eq!(pong_payload, b"ce-keepalive");

    // 2b. Initial HANDSHAKE_REQUEST & PING_REQUEST (before workspace is indexed).
    let hs0 = client.request(
        "HANDSHAKE_REQUEST",
        "req_hs_0",
        json!({
            "clientVersion": "0.1.0",
            "clientName": "vscode-extension",
            "workspacePath": ws.path().to_string_lossy()
        }),
    );
    assert_eq!(hs0["type"], "HANDSHAKE_RESPONSE");
    assert_eq!(hs0["payload"]["schemaVersion"], ce_storage::CURRENT_SCHEMA_VERSION);
    assert!(hs0["payload"]["workspaceRoot"].as_str().is_some());
    assert!(hs0["payload"]["capabilities"].as_array().is_some());

    let pong = client.request(
        "PING_REQUEST",
        "req_ping_1",
        json!({ "timestamp": 1_700_000_000_123u64 }),
    );
    assert_eq!(pong["type"], "PONG_RESPONSE");
    assert_eq!(pong["payload"]["clientTimestamp"], 1_700_000_000_123u64);
    assert!(pong["payload"]["serverTimestamp"].as_u64().unwrap_or(0) > 0);

    // 2c. TRIGGER_SCAN_REQUEST -> QUERY_RESPONSE + stream of SCAN_PROGRESS_EVENT + GRAPH_PATCH_EVENT.
    client.send_json("TRIGGER_SCAN_REQUEST", "req_scan_1", json!({ "clear": true }));
    let mut saw_query_ack = false;
    let mut saw_started = false;
    let mut running_events = 0usize;
    let mut saw_completed = false;
    loop {
        let frame = client.recv_json();
        assert_eq!(frame["requestId"], "req_scan_1");
        match frame["type"].as_str().unwrap_or("") {
            "QUERY_RESPONSE" => {
                assert_eq!(frame["payload"]["success"], true);
                assert!(frame["payload"]["rawJson"].as_str().is_some());
                saw_query_ack = true;
            }
            "SCAN_PROGRESS_EVENT" => match frame["payload"]["phase"].as_str().unwrap_or("") {
                "Starting" => {
                    let pct = frame["payload"]["percentage"].as_u64().unwrap_or(999);
                    assert!(pct <= 5, "expected Starting percentage <= 5, got {pct}");
                    saw_started = true;
                }
                "Indexing" => {
                    let pct = frame["payload"]["percentage"].as_u64().unwrap_or(0);
                    assert!((1..100).contains(&pct));
                    running_events += 1;
                }
                "Completed" => {
                    assert_eq!(frame["payload"]["percentage"], 100);
                    saw_completed = true;
                }
                other => panic!("Unexpected scan phase: {other}"),
            },
            "GRAPH_PATCH_EVENT" => {
                assert_eq!(frame["payload"]["reason"], "scan_completed");
                assert!(frame["payload"]["addedNodes"].is_array());
                break;
            }
            other => panic!("Unexpected frame during TRIGGER_SCAN_REQUEST: {other}: {frame}"),
        }
    }
    assert!(saw_query_ack, "Missing QUERY_RESPONSE ack");
    assert!(saw_started, "Missing Starting SCAN_PROGRESS_EVENT");
    assert!(running_events >= 3, "Expected >= 3 Indexing progress events, got {running_events}");
    assert!(saw_completed, "Missing Completed SCAN_PROGRESS_EVENT");

    // 2d. Verify post-scan HANDSHAKE_RESPONSE reports populated graph counts.
    let hs1 = client.request("HANDSHAKE_REQUEST", "req_hs_1", json!({ "clientVersion": "0.1.0" }));
    assert!(hs1["payload"]["totalNodes"].as_u64().unwrap_or(0) >= 15);
    assert!(hs1["payload"]["totalEdges"].as_u64().unwrap_or(0) >= 15);

    // 2e. Projections via GET_VIEW_REQUEST (`domain`, `component`, `contexts`, `layers`, `c1`).
    for (idx, (view_name, expected_meta_view, scope_opt)) in [
        ("domain", "DomainMap", None),
        ("component", "ProjectMap", Some("Orders.Api")),
        ("contexts", "BoundedContexts", None),
        ("layers", "Tiers", None),
        ("c1", "SystemContext", None),
    ]
    .into_iter()
    .enumerate()
    {
        let view_resp = client.request(
            "GET_VIEW_REQUEST",
            &format!("req_view_{idx}"),
            json!({
                "view": view_name,
                "scope": scope_opt,
                "includeLibraries": true
            }),
        );
        assert_eq!(view_resp["type"], "GET_VIEW_RESPONSE");
        assert_eq!(view_resp["payload"]["success"], true);
        let nodes = view_resp["payload"]["graph"]["nodes"]
            .as_array()
            .expect("graph.nodes array");
        assert!(
            !nodes.is_empty(),
            "Expected non-empty graph.nodes for view '{view_name}'"
        );
        assert!(view_resp["payload"]["graph"]["edges"].is_array());
        assert_eq!(view_resp["payload"]["graph"]["metadata"]["view"], expected_meta_view);
    }

    // 2f. Bounded contexts & Domain override round-trip (`UniversalGraphMap` + `DomainInspector`).
    let bc_resp = client.request("GET_BOUNDED_CONTEXTS_REQUEST", "req_bc_1", json!({}));
    assert_eq!(bc_resp["type"], "GET_BOUNDED_CONTEXTS_RESPONSE");
    assert!(bc_resp["payload"]["contexts"].is_array());

    let dom0 = client.request("GET_DOMAINS_REQUEST", "req_dom_0", json!({}));
    assert_eq!(dom0["type"], "GET_DOMAINS_RESPONSE");

    let dom_add = client.request(
        "ADD_DOMAIN_REQUEST",
        "req_dom_add",
        json!({ "name": "Commerce", "description": "Order fulfillment", "color": "#10b981" }),
    );
    assert_eq!(dom_add["type"], "DOMAIN_MUTATION_RESPONSE");
    assert_eq!(dom_add["payload"]["success"], true);

    let dom_ov = client.request(
        "SET_DOMAIN_OVERRIDE_REQUEST",
        "req_dom_ov",
        json!({ "serviceName": "Orders.Api", "domain": "Commerce", "removeOverride": false }),
    );
    assert_eq!(dom_ov["type"], "DOMAIN_MUTATION_RESPONSE");

    let view_after_ov = client.request(
        "GET_VIEW_REQUEST",
        "req_view_ov",
        json!({ "view": "domain", "includeLibraries": true }),
    );
    let orders_node = view_after_ov["payload"]["graph"]["nodes"]
        .as_array()
        .and_then(|arr| {
            arr.iter().find(|n| {
                n["name"]
                    .as_str()
                    .is_some_and(|s| s.eq_ignore_ascii_case("orders.api"))
            })
        })
        .unwrap_or_else(|| {
            panic!(
                "Orders.Api node not found in domain view: {}",
                view_after_ov["payload"]["graph"]["nodes"]
            )
        });
    assert_eq!(orders_node["properties"]["domain"], "domain:commerce");

    let dom_del = client.request(
        "DELETE_DOMAIN_REQUEST",
        "req_dom_del",
        json!({ "name": "Commerce", "reassignTo": "Sales" }),
    );
    assert_eq!(dom_del["type"], "DOMAIN_MUTATION_RESPONSE");
    let dom_after_reassign = client.request("GET_DOMAINS_REQUEST", "req_dom_after", json!({}));
    assert_eq!(
        dom_after_reassign["payload"]["overrides"]["Orders.Api"],
        "Sales",
        "DELETE_DOMAIN with reassignTo must remap existing overrides"
    );

    // SET_DOMAIN_OVERRIDE with removeOverride=false and empty domain must return ERROR_RESPONSE.
    let dom_bad = client.request(
        "SET_DOMAIN_OVERRIDE_REQUEST",
        "req_dom_bad",
        json!({ "serviceName": "Orders.Api", "domain": "", "removeOverride": false }),
    );
    assert_eq!(dom_bad["type"], "ERROR_RESPONSE");
    assert_eq!(dom_bad["payload"]["code"], "INVALID_REQUEST");

    // Clean up override via removeOverride=true.
    let dom_rm = client.request(
        "SET_DOMAIN_OVERRIDE_REQUEST",
        "req_dom_rm",
        json!({ "serviceName": "Orders.Api", "removeOverride": true }),
    );
    assert_eq!(dom_rm["type"], "DOMAIN_MUTATION_RESPONSE");
    assert_eq!(dom_rm["payload"]["success"], true);

    // 2g. Full SIG Gates lifecycle over WebSocket (`GateStateManager` + `GateEditorView`).
    let gates_pre = client.request("GET_GATES_REQUEST", "req_gates_pre", json!({}));
    assert_eq!(gates_pre["type"], "GET_GATES_RESPONSE");
    assert_eq!(
        gates_pre["payload"]["totalGates"].as_u64(),
        Some(0),
        "Expected 0 gates before .ce/gates/ is initialized"
    );

    let init_res = client.request("INIT_GATES_REQUEST", "req_gates_init", json!({}));
    assert_eq!(init_res["type"], "INIT_GATES_RESPONSE");
    assert!(init_res["payload"]["updatedGatesCount"].as_u64().unwrap_or(0) >= 55);
    assert!(ws.path().join(".ce/gates/example-gate.yaml.example").is_file());

    // Save custom gate with thresholds (> 126 bytes payload to exercise 16-bit extended masked WS frame).
    let custom_gate_req = json!({
        "gate": {
            "id": "SIG-CUSTOM-E2E-001",
            "name": "Custom Order Method Audit",
            "category": "Architectural",
            "platform": "agnostic",
            "scope": "Method",
            "dimension": "Rules",
            "severity": "Error",
            "description": "Flags CreateOrder for ratchet E2E testing.",
            "message": "Found audited method {fn.name}",
            "thresholds": { "warning": 1, "error": 1 },
            "query": "MATCH (fn:Function) WHERE fn.name CONTAINS 'CreateOrder' RETURN fn"
        }
    });
    let save_res = client.request("SAVE_GATE_REQUEST", "req_gate_save", custom_gate_req);
    assert_eq!(save_res["type"], "SAVE_GATE_RESPONSE");
    assert_eq!(save_res["payload"]["success"], true);
    assert_eq!(save_res["payload"]["gate"]["thresholds"]["warning"], 1);
    assert_eq!(save_res["payload"]["gate"]["thresholds"]["error"], 1);

    let test_res = client.request(
        "TEST_GATE_REQUEST",
        "req_gate_test",
        json!({
            "gateId": "SIG-CUSTOM-E2E-001",
            "query": "MATCH (fn:Function) WHERE fn.name CONTAINS $needle RETURN fn",
            "parameters": { "needle": "CreateOrder" },
            "message": "Matched {fn.name}"
        }),
    );
    assert_eq!(test_res["type"], "TEST_GATE_RESPONSE");
    assert_eq!(test_res["payload"]["success"], true);
    assert!(test_res["payload"]["violationsCount"].as_u64().unwrap_or(0) >= 1);
    assert_eq!(test_res["payload"]["missingColumns"].as_array().map(Vec::len), Some(0));

    // Scalar projection missing required violation columns should populate `missingColumns`.
    let test_missing_cols = client.request(
        "TEST_GATE_REQUEST",
        "req_gate_test_missing",
        json!({
            "query": "MATCH (fn:Function) RETURN fn.name AS symbol LIMIT 1"
        }),
    );
    assert_eq!(test_missing_cols["type"], "TEST_GATE_RESPONSE");
    let missing_arr = test_missing_cols["payload"]["missingColumns"]
        .as_array()
        .expect("missingColumns array");
    assert!(
        missing_arr.iter().any(|v| v == "file") && missing_arr.iter().any(|v| v == "line"),
        "Expected missingColumns to flag file/line, got: {test_missing_cols}"
    );

    let eval_before = client.request(
        "EVALUATE_GATES_REQUEST",
        "req_gate_eval_1",
        json!({ "gateId": "SIG-CUSTOM-E2E-001", "includeTolerated": true }),
    );
    assert_eq!(eval_before["type"], "EVALUATE_GATES_RESPONSE");
    assert_eq!(eval_before["payload"]["gates"][0]["status"], "FailedNew");
    assert!(eval_before["payload"]["newViolationsCount"].as_u64().unwrap_or(0) >= 1);

    let ratchet_res = client.request(
        "RATCHET_GATES_REQUEST",
        "req_gate_ratchet",
        json!({ "gateId": "SIG-CUSTOM-E2E-001" }),
    );
    assert_eq!(ratchet_res["type"], "RATCHET_GATES_RESPONSE");
    assert_eq!(ratchet_res["payload"]["updatedGatesCount"], 1);

    let eval_after = client.request(
        "EVALUATE_GATES_REQUEST",
        "req_gate_eval_2",
        json!({ "gateId": "SIG-CUSTOM-E2E-001", "includeTolerated": true }),
    );
    assert_eq!(eval_after["payload"]["gates"][0]["status"], "PassedTolerated");
    assert_eq!(eval_after["payload"]["newViolationsCount"], 0);
    assert!(eval_after["payload"]["toleratedViolationsCount"].as_u64().unwrap_or(0) >= 1);

    // 2h. Remaining WebSocket query/analysis message types from `proto/types.ts`.
    // Test parameterized Cypher + RFC 6455 fragmented frame reassembly (FIN=0 + continuation 0x0).
    let frag_msg = json!({
        "type": "EXECUTE_CYPHER_REQUEST",
        "requestId": "req_cypher_frag",
        "payload": {
            "query": "MATCH (p:Project) WHERE p.name CONTAINS $prefix RETURN p.name AS name ORDER BY name",
            "parameters": { "prefix": "Orders" }
        }
    })
    .to_string();
    let mid = frag_msg.len() / 2;
    client.send_masked_frame_fin(false, 0x1, &frag_msg.as_bytes()[..mid]);
    client.send_masked_frame_fin(true, 0x0, &frag_msg.as_bytes()[mid..]);
    let cypher_frag = client.recv_json();
    assert_eq!(cypher_frag["requestId"], "req_cypher_frag");
    assert_eq!(cypher_frag["type"], "QUERY_RESPONSE");
    let frag_rows: Value = serde_json::from_str(
        cypher_frag["payload"]["rawJson"].as_str().expect("rawJson"),
    )
    .expect("valid rawJson");
    assert_eq!(frag_rows.as_array().map(Vec::len), Some(1));

    let cypher_res = client.request(
        "EXECUTE_CYPHER_REQUEST",
        "req_cypher",
        json!({ "query": "MATCH (p:Project) RETURN p.name AS name ORDER BY name" }),
    );
    assert_eq!(cypher_res["type"], "QUERY_RESPONSE");
    let raw_cypher: Value = serde_json::from_str(
        cypher_res["payload"]["rawJson"]
            .as_str()
            .expect("rawJson string on EXECUTE_CYPHER_REQUEST"),
    )
    .expect("valid rawJson array");
    assert_eq!(raw_cypher.as_array().map(Vec::len), Some(2));

    let layers_ws = client.request("GET_ONTOLOGY_LAYERS", "req_layers", json!({}));
    assert_eq!(layers_ws["type"], "GET_ONTOLOGY_LAYERS_RESPONSE");
    assert_eq!(layers_ws["payload"]["layers"].as_array().map(Vec::len), Some(5));

    // UPGRADE_SCHEMA_REQUEST must emit QUERY_RESPONSE + SCAN_PROGRESS_EVENT (Starting -> Completed)
    // so App.tsx clears `isScanning` instead of hanging indefinitely.
    client.send_json("UPGRADE_SCHEMA_REQUEST", "req_upg", json!({}));
    let upg_ack = client.recv_json();
    assert_eq!(upg_ack["requestId"], "req_upg");
    assert_eq!(upg_ack["type"], "QUERY_RESPONSE");
    assert!(upg_ack["payload"]["rawJson"].as_str().is_some());
    let upg_start = client.recv_json();
    assert_eq!(upg_start["type"], "SCAN_PROGRESS_EVENT");
    assert_eq!(upg_start["payload"]["phase"], "Starting");
    let upg_done = client.recv_json();
    assert_eq!(upg_done["type"], "SCAN_PROGRESS_EVENT");
    assert_eq!(upg_done["payload"]["phase"], "Completed");
    assert_eq!(upg_done["payload"]["percentage"], 100);

    for (msg_type, payload) in [
        ("GET_ARCHITECTURE_REQUEST", json!({ "includeLibraries": true })),
        ("GET_DEPENDENCIES_REQUEST", json!({ "projectName": "Orders.Api" })),
        (
            "GET_CALL_CHAIN_REQUEST",
            json!({ "fromSymbol": "CreateOrder", "toSymbol": "ValidatePayment", "maxDepth": 4 }),
        ),
        ("GET_IMPACT_REQUEST", json!({ "symbolName": "ValidatePayment" })),
        ("GET_SYMBOL_NEIGHBORHOOD_REQUEST", json!({ "symbolName": "OrdersController" })),
        ("GET_SYMBOL_NEIGHBORHOOD", json!({ "symbolName": "OrdersController" })),
    ] {
        let r = client.request(msg_type, msg_type, payload);
        assert_eq!(r["type"], "QUERY_RESPONSE", "Failed WS {msg_type}: {r}");
        assert_eq!(r["payload"]["success"], true);
    }

    let unknown_ws = client.request("NO_SUCH_TYPE", "req_bad", json!({}));
    assert_eq!(unknown_ws["type"], "ERROR_RESPONSE");
    assert_eq!(unknown_ws["payload"]["code"], "UNKNOWN_TYPE");

    // Clean RFC 6455 close handshake.
    client.send_masked_frame(0x8, &[]);
    let (close_op, _) = client.read_frame();
    assert_eq!(close_op, 0x8);
    drop(client);

    // 3. Simulate `HostRpcBroker` & `ServerTransport` across ALL REST endpoints.
    let (opt_status, _) = http_call(port, "OPTIONS", "/api/status", None);
    assert_eq!(opt_status, 204);

    for path in [
        "/",
        "/api/status",
        "/api/metadata",
        "/api/projects",
        "/api/nodes?limit=25",
        "/api/nodes?kind=Function&limit=10",
        "/api/nodes?kind=Layer1&limit=10",
        "/api/nodes?kind=Layer2&limit=10",
        "/api/nodes?kind=Layer3&limit=10",
        "/api/nodes?kind=Layer4&limit=10",
        "/api/nodes?kind=CALLS&limit=10",
        "/api/nodes/usages?id=ValidatePayment",
        "/api/view?view=c2&includeLibraries=true",
        "/api/view?view=tiers",
        "/api/view?view=clusters&sharedDatabasesOnly=false",
        "/api/view?view=project-map&scope=Orders.Api",
        "/api/view?view=project-dependencies&scope=Orders.Api&includeLibraries=true",
        "/api/view?view=component&project=Orders",
        "/api/architecture?project=Orders.Api",
        "/api/domain/architecture",
        "/api/architecture/edge-evidence?sourceIds=Orders.Api&targetIds=Billing.Core",
        "/api/architecture/node-evidence?ids=Orders.Api&ids=Billing.Core&kind=Service",
        "/api/database/evidence?id=orders&service=Orders.Api",
        "/api/dependencies?project=Orders.Api&type=all",
        "/api/trace/flow?from=CreateOrder&to=ValidatePayment&maxDepth=4",
        "/api/context?query=validate+order+payment",
        "/api/ontology",
        "/api/ontology/bounded-contexts",
        "/api/ontology/layers",
        "/api/ontology/services",
        "/api/ontology/services/Orders.Api",
        "/api/contracts/Orders.Api?direction=all",
        "/api/clusters",
        "/api/catalog/databases",
        "/api/catalog/entrypoints",
        "/api/gates",
        "/api/gates/check?gateId=SIG-M-I-005&includeTolerated=true",
    ] {
        let (status, body) = http_json(port, "GET", path, None);
        assert_eq!(status, 200, "GET {path} failed with {status}: {body}");
    }

    // Verify specific VS Code Extension DTO field contracts on key REST endpoints.
    let (_, layer3_nodes) = http_json(port, "GET", "/api/nodes?kind=Layer3&limit=25", None);
    assert_eq!(layer3_nodes["kind"], "Layer3");
    assert!(
        layer3_nodes["total"].as_u64().unwrap_or(0) >= 2,
        "Expected Layer3 nodes (Types/Functions) from scanned workspace: {layer3_nodes}"
    );
    let (_, calls_nodes) = http_json(port, "GET", "/api/nodes?kind=CALLS&limit=10", None);
    assert_eq!(calls_nodes["kind"], "CALLS");
    assert!(calls_nodes["nodes"].is_array());

    // Multi-ID node-evidence must aggregate evidence from all member IDs (grouped nodes).
    let (_, multi_node_ev) = http_json(
        port,
        "GET",
        "/api/architecture/node-evidence?ids=Orders.Api&ids=Billing.Core",
        None,
    );
    let multi_items = multi_node_ev["items"].as_array().expect("items array");
    assert!(
        multi_items.iter().any(|i| i["serviceName"] == "orders.api")
            && multi_items.iter().any(|i| i["serviceName"] == "billing.core"),
        "Expected multi-ID node-evidence to cover both Orders.Api and Billing.Core: {multi_node_ev}"
    );

    // Database evidence must preserve `serviceId` and `warnings` per proto/types.ts.
    let (_, db_ev) = http_json(
        port,
        "GET",
        "/api/database/evidence?id=orders&service=Orders.Api",
        None,
    );
    assert_eq!(db_ev["serviceId"], "Orders.Api");
    assert!(db_ev["warnings"].is_array());

    // Service contracts endpoint must return ServiceContractDto shape.
    let (_, contract_dto) = http_json(port, "GET", "/api/contracts/Orders.Api?direction=all", None);
    assert!(contract_dto["ingressEndpoints"].is_array());
    assert!(contract_dto["outboundServiceCalls"].is_array());
    assert!(contract_dto["databases"].is_array());
    assert!(contract_dto["publishedTopics"].is_array());
    assert!(contract_dto["subscribedTopics"].is_array());
    assert!(contract_dto["externalServices"].is_array());

    // Service capabilities endpoint must include `framework` and endpoint `line` / `details`.
    let (_, svc_caps) = http_json(port, "GET", "/api/ontology/services/Orders.Api", None);
    assert!(svc_caps.get("framework").is_some());
    assert!(svc_caps["groups"].is_array());

    // Missing required query parameters on evidence endpoints must yield HTTP 400 matching C#.
    for bad_path in [
        "/api/nodes/usages",
        "/api/architecture/edge-evidence?sourceIds=Orders.Api",
        "/api/architecture/node-evidence",
        "/api/database/evidence",
    ] {
        let (st_bad, _) = http_call(port, "GET", bad_path, None);
        assert_eq!(st_bad, 400, "Expected 400 Bad Request on {bad_path}, got {st_bad}");
    }

    // Plain-text Mermaid diagram export (`/api/diagram?type=...&format=mermaid`).
    for dtype in ["architecture", "lineage", "cqrs"] {
        let (st, bytes) = http_call(port, "GET", &format!("/api/diagram?type={dtype}&format=mermaid"), None);
        assert_eq!(st, 200);
        let text = String::from_utf8_lossy(&bytes);
        assert!(text.starts_with("flowchart "), "Expected valid Mermaid flowchart for {dtype}, got: {text}");
    }

    // POST mutations (`/api/database/upgrade`, `/api/gates/check`, `/api/gates/test`, `/api/gates/save`, `/api/gates/ratchet`, `/api/gates/init`).
    let (st_upg, upg_json) = http_json(port, "POST", "/api/database/upgrade", Some(&json!({})));
    assert_eq!(st_upg, 200);
    assert_eq!(upg_json["currentVersion"], ce_storage::CURRENT_SCHEMA_VERSION);

    let (st_chk, chk_json) = http_json(
        port,
        "POST",
        "/api/gates/check",
        Some(&json!({ "gateId": "SIG-M-I-005" })),
    );
    assert_eq!(st_chk, 200);
    assert_eq!(chk_json["totalGates"], 1);
    assert!(chk_json["gates"].is_array());
    // OrdersController.CreateOrder has an intentional silent empty catch block!
    assert!(
        chk_json["gates"][0]["totalViolations"].as_u64().unwrap_or(0) >= 1,
        "Expected SIG-M-I-005 to detect silent empty catch in OrdersController.cs: {chk_json}"
    );

    let (st_tst, tst_json) = http_json(
        port,
        "POST",
        "/api/gates/test",
        Some(&json!({ "query": "MATCH (t:Table) RETURN t" })),
    );
    assert_eq!(st_tst, 200);
    assert_eq!(tst_json["success"], true);
    assert!(tst_json["violationsCount"].as_u64().unwrap_or(0) >= 2);

    let (st_404, _) = http_call(port, "GET", "/api/does-not-exist", None);
    assert_eq!(st_404, 404);

    server.stop();
}

#[test]
fn server_startup_auto_migrates_outdated_v7_db_in_background_and_supports_http_scan() {
    let ws = TempWorkspace::create_sample_solution();
    let db_path = ws.path().join(".ce").join("graph.db");

    // Seed a valid SQLite graph DB, then backdate SQLite header `user_version` (bytes 60..64) to v7.
    let n_recs = vec![ce_storage::IndexedNodeRecord {
        nid: 1,
        id: "Project:Billing.Core",
        kind: ce_ontology::NodeKind::Project,
        name: "Billing.Core",
        path: Some("src/Billing.Core"),
        file_path: Some("src/Billing.Core/Billing.Core.csproj"),
        properties_json: serde_json::to_string(&json!({
            "name": "Billing.Core",
            "project_type": "library",
            "language": "csharp"
        }))
        .expect("props json"),
    }];
    ce_storage::IndexedGraphWriter::write_atomic(&db_path, ws.path(), &n_recs, &[], &[], &[], false)
        .expect("seed initial graph.db");
    let _ = std::fs::remove_file(ws.path().join(".ce").join("graph.db-wal"));
    let _ = std::fs::remove_file(ws.path().join(".ce").join("graph.db-shm"));
    let mut raw_bytes = std::fs::read(&db_path).expect("read seeded graph.db");
    assert!(raw_bytes.len() > 100);
    raw_bytes[60..64].copy_from_slice(&7i32.to_be_bytes());
    std::fs::write(&db_path, &raw_bytes).expect("write v7 user_version header");
    assert_eq!(
        ce_storage::migration::peek_needs_migration(&db_path).expect("peek v7"),
        Some(7)
    );

    let mut cfg = HttpServerConfig::new(ws.path().to_path_buf());
    let mut reg = ce_parser_sdk::ParserRegistry::new();
    reg.register_platform(&ce_parser_common::CommonPlatform);
    reg.register_platform(&ce_parser_dotnet::DotnetPlatform);
    cfg.parsers = std::sync::Arc::new(reg);
    cfg.quiet = true;

    let mut server = spawn_http_server(cfg).expect("spawn server on outdated v7 db");
    let port = server.port;

    // `/api/status` must respond immediately without 500 or lock failure while migrating or after completion.
    let deadline = std::time::Instant::now() + Duration::from_secs(10);
    loop {
        let (st, status_json) = http_json(port, "GET", "/api/status", None);
        assert_eq!(st, 200);
        let is_scanning = status_json["isScanning"].as_bool().unwrap_or(false);
        if !is_scanning {
            assert_eq!(
                ce_storage::migration::peek_needs_migration(&db_path).expect("peek after migration"),
                None,
                "Expected startup background migration to upgrade v7 DB to CURRENT_SCHEMA_VERSION"
            );
            assert!(
                status_json["nodes"]
                    .as_str()
                    .unwrap_or("")
                    .contains("\"cnt\":1"),
                "Expected migrated node count == 1, got {status_json}"
            );
            break;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "Timed out waiting for startup migration to finish: {status_json}"
        );
        std::thread::sleep(Duration::from_millis(25));
    }

    // Also verify `POST /api/scan` triggers an async background scan and broadcasts progress to WebSocket listeners.
    let mut ws_client = WsTestClient::connect(port);
    let _ = ws_client.request(
        "HANDSHAKE_REQUEST",
        "req_hs_mig",
        json!({ "clientVersion": "0.1.0" }),
    );
    let (scan_st, scan_ack) = http_json(port, "POST", "/api/scan", Some(&json!({ "clear": false })));
    assert_eq!(scan_st, 200);
    assert_eq!(scan_ack["success"], true);

    let mut saw_broadcast_progress = false;
    let mut saw_broadcast_patch = false;
    while !saw_broadcast_patch {
        let frame = ws_client.recv_json();
        match frame["type"].as_str().unwrap_or("") {
            "SCAN_PROGRESS_EVENT" => {
                saw_broadcast_progress = true;
            }
            "GRAPH_PATCH_EVENT" => {
                assert_eq!(frame["payload"]["reason"], "scan_completed");
                saw_broadcast_patch = true;
            }
            other => panic!("Unexpected frame during HTTP-triggered scan broadcast: {other}: {frame}"),
        }
    }
    assert!(saw_broadcast_progress, "Expected WebSocket client to receive broadcast SCAN_PROGRESS_EVENT from POST /api/scan");

    server.stop();
}
