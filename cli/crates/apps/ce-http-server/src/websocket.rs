//! Zero-dependency RFC 6455 WebSocket server handler for VS Code Extension (`/ws`).

use crate::http::HttpRequest;
use crate::routes::{
    ServerContext, build_ontology_layers_json, handle_gates_check_json, handle_test_gate_json,
    list_gates_json,
};
use crate::views::{ViewQueryOptions, build_view_graph_with_opts};
use ce_analysis::AnalysisService;
use ce_indexing::ProgressDetail;
use serde_json::{Map, Value, json};
use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::net::TcpStream;
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

const WS_GUID: &str = "258EAFA5-E914-47DA-95CA-C5AB0DC85B11";

/// Computes RFC 6455 `Sec-WebSocket-Accept` = `base64(sha1(key + GUID))`.
pub fn compute_accept_key(client_key: &str) -> String {
    let mut input = Vec::with_capacity(client_key.len() + WS_GUID.len());
    input.extend_from_slice(client_key.trim().as_bytes());
    input.extend_from_slice(WS_GUID.as_bytes());
    let digest = sha1(&input);
    base64_encode(&digest)
}

/// Completes the RFC 6455 upgrade handshake and runs the JSON envelope loop.
pub fn handle_websocket_connection(
    mut stream: TcpStream,
    req: &HttpRequest,
    ctx: &ServerContext,
) -> std::io::Result<()> {
    let Some(key) = req.header("sec-websocket-key") else {
        let resp = "HTTP/1.1 400 Bad Request\r\nContent-Length: 0\r\n\r\n";
        stream.write_all(resp.as_bytes())?;
        return Ok(());
    };
    let accept = compute_accept_key(key);
    let upgrade = format!(
        "HTTP/1.1 101 Switching Protocols\r\n\
         Upgrade: websocket\r\n\
         Connection: Upgrade\r\n\
         Sec-WebSocket-Accept: {accept}\r\n\r\n"
    );
    stream.write_all(upgrade.as_bytes())?;
    stream.flush()?;

    let writer = Arc::new(Mutex::new(stream.try_clone()?));
    let _ws_client_guard =
        crate::mutations::register_ws_client(&ctx.workspace_root, Arc::clone(&writer));

    while let Some((opcode, payload)) = read_ws_frame(&mut stream)? {
        match opcode {
            0x1 => {
                let text = String::from_utf8_lossy(&payload);
                if try_handle_streaming_ws_message(&text, ctx, &writer)? {
                    continue;
                }
                for reply in dispatch_ws_messages(&text, ctx) {
                    if let Ok(mut w) = writer.lock() {
                        write_ws_frame(&mut w, 0x1, reply.as_bytes())?;
                    }
                }
            }
            0x8 => {
                if let Ok(mut w) = writer.lock() {
                    let _ = write_ws_frame(&mut w, 0x8, &[]);
                }
                break;
            }
            0x9 => {
                if let Ok(mut w) = writer.lock() {
                    write_ws_frame(&mut w, 0xA, &payload)?;
                }
            }
            _ => {}
        }
    }
    Ok(())
}

/// Parses optional `detail` / `verbosity` from a `TRIGGER_SCAN_REQUEST` payload.
fn parse_ws_progress_detail(payload: &Value) -> ProgressDetail {
    payload
        .get("detail")
        .or_else(|| payload.get("verbosity"))
        .or_else(|| payload.get("progressDetail"))
        .and_then(Value::as_str)
        .and_then(ProgressDetail::parse_str)
        .unwrap_or(ProgressDetail::Standard)
}

/// Streams real-time WebSocket frames for long-running commands (`TRIGGER_SCAN_REQUEST`),
/// flushing each `SCAN_PROGRESS_EVENT` to the socket as `IndexerV2` advances.
fn try_handle_streaming_ws_message(
    raw_json: &str,
    ctx: &ServerContext,
    writer: &Arc<Mutex<TcpStream>>,
) -> std::io::Result<bool> {
    let Ok(env) = serde_json::from_str::<Value>(raw_json) else {
        return Ok(false);
    };
    let msg_type = env
        .get("type")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_ascii_uppercase();
    if msg_type != "TRIGGER_SCAN_REQUEST" && msg_type != "TRIGGER_SCAN" {
        return Ok(false);
    }

    let req_id = env
        .get("requestId")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_owned();
    let payload = env.get("payload").cloned().unwrap_or(Value::Null);
    let clear = payload
        .get("clear")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let detail = parse_ws_progress_detail(&payload);

    // Coalesce if a scan or DB migration is already active on this workspace.
    if let Some(active_prog) =
        crate::mutations::current_workspace_scan_progress(&ctx.workspace_root)
    {
        let ack = envelope(
            "QUERY_RESPONSE",
            &req_id,
            json!({ "success": true, "rawJson": "{\"status\":\"already_scanning\"}" }),
        );
        let snap = envelope("SCAN_PROGRESS_EVENT", &req_id, active_prog);
        if let Ok(mut sock) = writer.lock() {
            write_ws_frame(&mut sock, 0x1, ack.as_bytes())?;
            write_ws_frame(&mut sock, 0x1, snap.as_bytes())?;
        }
        return Ok(true);
    }

    // Immediately acknowledge scan start and emit initial 0% frame before indexing begins.
    let ack = envelope(
        "QUERY_RESPONSE",
        &req_id,
        json!({ "success": true, "rawJson": "{\"status\":\"scanning_started\"}" }),
    );
    if let Ok(mut sock) = writer.lock() {
        write_ws_frame(&mut sock, 0x1, ack.as_bytes())?;
    }
    crate::mutations::broadcast_ws_message(
        &ctx.workspace_root,
        "SCAN_PROGRESS_EVENT",
        &req_id,
        json!({
            "phase": "Starting",
            "percentage": 0,
            "currentFile": ctx.workspace_root_str(),
            "totalFiles": 0,
            "processedFiles": 0
        }),
    );

    // `run_workspace_scan_streaming_with_req_id` broadcasts every SCAN_PROGRESS_EVENT to all
    // registered WebSocket clients (including `writer`) carrying `req_id`.
    let scan_res = crate::mutations::run_workspace_scan_streaming_with_req_id(
        ctx,
        clear,
        detail,
        &req_id,
        Arc::new(|_| {}),
    );

    match scan_res {
        Ok(_stats) => {
            let now_ms = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|d| d.as_millis() as u64)
                .unwrap_or(0);
            crate::mutations::broadcast_ws_message(
                &ctx.workspace_root,
                "GRAPH_PATCH_EVENT",
                &req_id,
                json!({
                    "timestamp": now_ms,
                    "reason": "scan_completed",
                    "addedNodes": [],
                    "updatedNodes": [],
                    "removedNodeIds": [],
                    "addedEdges": [],
                    "removedEdgeIds": []
                }),
            );
        }
        Err(e) => {
            crate::mutations::broadcast_ws_message(
                &ctx.workspace_root,
                "SCAN_PROGRESS_EVENT",
                &req_id,
                json!({
                    "phase": "Failed",
                    "percentage": 0,
                    "currentFile": e
                }),
            );
        }
    }

    Ok(true)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
enum WsCommandKind {
    TriggerScan,
    GetDomains,
    AddDomain,
    DeleteDomain,
    SetDomainOverride,
    SaveGate,
    RatchetGates,
    UpgradeSchema,
    InitGates,
    Handshake,
    Ping,
    GetView,
    GetBoundedContexts,
    GetGates,
    TestGate,
    GetOntologyLayers,
    GetArchitecture,
    GetDependencies,
    GetCallChain,
    GetImpact,
    GetSymbolNeighborhood,
    EvaluateGates,
    ExecuteCypher,
}

fn parse_ws_command(msg_type: &str) -> Option<WsCommandKind> {
    let base = msg_type.strip_suffix("_REQUEST").unwrap_or(msg_type);
    serde_json::from_value(Value::String(base.to_owned())).ok()
}

fn dispatch_ws_messages(raw_json: &str, ctx: &ServerContext) -> Vec<String> {
    let Ok(env) = serde_json::from_str::<Value>(raw_json) else {
        return vec![envelope(
            "ERROR_RESPONSE",
            "",
            json!({ "code": "PARSE_ERROR", "message": "Invalid JSON payload" }),
        )];
    };

    let msg_type = env
        .get("type")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_ascii_uppercase();
    let req_id = env
        .get("requestId")
        .and_then(Value::as_str)
        .unwrap_or("");
    let payload = env.get("payload").cloned().unwrap_or(Value::Null);

    match parse_ws_command(&msg_type) {
        Some(WsCommandKind::TriggerScan) => {
            let clear = payload
                .get("clear")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let detail = parse_ws_progress_detail(&payload);
            let frames = Arc::new(Mutex::new(vec![
                envelope(
                    "QUERY_RESPONSE",
                    req_id,
                    json!({ "success": true, "rawJson": "{\"status\":\"scanning_started\"}" }),
                ),
                envelope(
                    "SCAN_PROGRESS_EVENT",
                    req_id,
                    json!({
                        "phase": "Starting",
                        "percentage": 0,
                        "currentFile": ctx.workspace_root_str(),
                        "totalFiles": 0,
                        "processedFiles": 0
                    }),
                ),
            ]));
            let frames_cb = Arc::clone(&frames);
            let req_id_owned = req_id.to_owned();
            let scan_res = crate::mutations::run_workspace_scan_streaming(
                ctx,
                clear,
                detail,
                Arc::new(move |ev| {
                    if let Ok(mut list) = frames_cb.lock() {
                        list.push(envelope(
                            "SCAN_PROGRESS_EVENT",
                            &req_id_owned,
                            crate::mutations::progress_event_to_ws_payload(ev),
                        ));
                    }
                }),
            );
            let mut out = frames.lock().map(|g| g.clone()).unwrap_or_default();
            match scan_res {
                Ok(_stats) => {
                    let now_ms = SystemTime::now()
                        .duration_since(UNIX_EPOCH)
                        .map(|d| d.as_millis() as u64)
                        .unwrap_or(0);
                    out.push(envelope(
                        "GRAPH_PATCH_EVENT",
                        req_id,
                        json!({
                            "timestamp": now_ms,
                            "reason": "scan_completed",
                            "addedNodes": [],
                            "updatedNodes": [],
                            "removedNodeIds": [],
                            "addedEdges": [],
                            "removedEdgeIds": []
                        }),
                    ));
                }
                Err(e) => out.push(envelope(
                    "SCAN_PROGRESS_EVENT",
                    req_id,
                    json!({
                        "phase": "Failed",
                        "percentage": 0,
                        "currentFile": e
                    }),
                )),
            }
            out
        }
        Some(WsCommandKind::GetDomains) => vec![envelope(
            "GET_DOMAINS_RESPONSE",
            req_id,
            crate::mutations::load_domains_config(&ctx.workspace_root),
        )],
        Some(
            WsCommandKind::AddDomain | WsCommandKind::DeleteDomain | WsCommandKind::SetDomainOverride,
        ) => {
            match crate::mutations::mutate_domains_config(&ctx.workspace_root, &msg_type, &payload)
            {
                Ok(res) => vec![envelope("DOMAIN_MUTATION_RESPONSE", req_id, res)],
                Err(e) => vec![envelope(
                    "ERROR_RESPONSE",
                    req_id,
                    json!({ "code": "INVALID_REQUEST", "message": e }),
                )],
            }
        }
        Some(WsCommandKind::SaveGate) => {
            match crate::mutations::save_gate_yaml(ctx, &payload) {
                Ok(res) => vec![envelope("SAVE_GATE_RESPONSE", req_id, res)],
                Err(e) => vec![envelope(
                    "ERROR_RESPONSE",
                    req_id,
                    json!({ "code": "GATE_SAVE_ERROR", "message": e }),
                )],
            }
        }
        Some(WsCommandKind::RatchetGates) => {
            let gid = payload.get("gateId").and_then(Value::as_str);
            let update_all = payload
                .get("updateAll")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            match crate::mutations::ratchet_gates_with_all(ctx, gid, update_all) {
                Ok(res) => vec![envelope("RATCHET_GATES_RESPONSE", req_id, res)],
                Err(e) => vec![envelope(
                    "ERROR_RESPONSE",
                    req_id,
                    json!({ "code": "GATE_RATCHET_ERROR", "message": e }),
                )],
            }
        }
        Some(WsCommandKind::UpgradeSchema) => {
            let (nodes, edges) = ctx
                .open_store()
                .and_then(|s| s.get_graph_counts().map_err(|e| e.to_string()))
                .unwrap_or((0, 0));
            vec![
                envelope(
                    "QUERY_RESPONSE",
                    req_id,
                    json!({ "success": true, "rawJson": "{\"status\":\"upgrade_started\"}" }),
                ),
                envelope(
                    "SCAN_PROGRESS_EVENT",
                    req_id,
                    json!({
                        "phase": "Starting",
                        "percentage": 15,
                        "currentFile": "Verifying database schema v7..."
                    }),
                ),
                envelope(
                    "SCAN_PROGRESS_EVENT",
                    req_id,
                    json!({
                        "phase": "Completed",
                        "percentage": 100,
                        "totalFiles": nodes,
                        "processedFiles": nodes,
                        "currentFile": format!("Database schema is up to date (v7; {nodes} nodes, {edges} relationships).")
                    }),
                ),
            ]
        }
        Some(WsCommandKind::InitGates) => {
            let overwrite = payload
                .get("overwrite")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            match crate::mutations::init_gates_dir(ctx, overwrite) {
                Ok(res) => vec![envelope("INIT_GATES_RESPONSE", req_id, res)],
                Err(e) => vec![envelope(
                    "ERROR_RESPONSE",
                    req_id,
                    json!({ "code": "GATE_INIT_ERROR", "message": e }),
                )],
            }
        }
        _ => vec![dispatch_ws_message(raw_json, ctx)],
    }
}

fn dispatch_ws_message(raw_json: &str, ctx: &ServerContext) -> String {
    let Ok(env) = serde_json::from_str::<Value>(raw_json) else {
        return envelope(
            "ERROR_RESPONSE",
            "",
            json!({ "code": "PARSE_ERROR", "message": "Invalid JSON payload" }),
        );
    };

    let msg_type = env
        .get("type")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_ascii_uppercase();
    let req_id = env
        .get("requestId")
        .and_then(Value::as_str)
        .unwrap_or("");
    let payload = env.get("payload").cloned().unwrap_or(Value::Null);

    if msg_type.is_empty() {
        return envelope(
            "ERROR_RESPONSE",
            req_id,
            json!({ "code": "INVALID_MESSAGE", "message": "Message 'type' is required" }),
        );
    }

    match parse_ws_command(&msg_type) {
        Some(WsCommandKind::Handshake) => {
            // Avoid blocking on SQLite exclusive lock while a background DB migration or scan is active.
            let active_scan =
                crate::mutations::current_workspace_scan_progress(&ctx.workspace_root);
            let ((nodes, edges), schema_ver) = if active_scan.is_some() {
                ((0, 0), ce_storage::CURRENT_SCHEMA_VERSION)
            } else {
                ctx.open_store()
                    .and_then(|s| {
                        let counts = s.get_graph_counts().map_err(|e| e.to_string())?;
                        Ok((counts, s.schema_version()))
                    })
                    .unwrap_or(((0, 0), ce_storage::CURRENT_SCHEMA_VERSION))
            };
            let is_migrating = active_scan
                .as_ref()
                .and_then(|p| p.get("isMigrating"))
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let mut body = json!({
                "serverVersion": ctx.version,
                "workspaceRoot": ctx.workspace_root_native_str(),
                "dbPath": ctx.resolved_db_path_native_str(),
                "totalNodes": nodes,
                "totalEdges": edges,
                "capabilities": [
                    "architecture",
                    "dependencies",
                    "call_chain",
                    "impact",
                    "cypher",
                    "scan",
                    "graph_patch",
                    "gates"
                ],
                "isSchemaOutdated": schema_ver < ce_storage::CURRENT_SCHEMA_VERSION,
                "schemaVersion": schema_ver,
                "currentSchemaVersion": ce_storage::CURRENT_SCHEMA_VERSION,
                "isScanning": active_scan.is_some(),
                "isMigrating": is_migrating
            });
            if let Some(progress) = active_scan
                && let Some(map) = body.as_object_mut()
            {
                map.insert("scanProgress".to_owned(), progress);
            }
            envelope("HANDSHAKE_RESPONSE", req_id, body)
        }
        Some(WsCommandKind::Ping) => {
            let client_ts = payload
                .get("timestamp")
                .and_then(Value::as_u64)
                .unwrap_or(0);
            let server_ts = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|d| d.as_millis() as u64)
                .unwrap_or(0);
            envelope(
                "PONG_RESPONSE",
                req_id,
                json!({
                    "clientTimestamp": client_ts,
                    "serverTimestamp": server_ts
                }),
            )
        }
        Some(WsCommandKind::GetView) => {
            let view = payload
                .get("view")
                .and_then(Value::as_str)
                .unwrap_or("systemcontext");
            let scope = payload.get("scope").and_then(Value::as_str);
            let include_libs = payload
                .get("includeLibraries")
                .and_then(Value::as_bool)
                .unwrap_or_else(|| crate::views::default_include_libraries(view, true));
            let shared_databases_only = payload
                .get("sharedDatabasesOnly")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let clustered = payload.get("clustered").and_then(Value::as_bool);
            let cluster_mode = payload
                .get("clusterMode")
                .and_then(Value::as_str)
                .and_then(crate::cluster_projector::ClusterMode::parse);
            let expanded_clusters: Vec<String> = payload
                .get("expandedClusters")
                .and_then(Value::as_array)
                .map(|arr| {
                    arr.iter()
                        .filter_map(|v| v.as_str().map(str::to_owned))
                        .collect()
                })
                .unwrap_or_default();
            let max_nodes = payload
                .get("maxNodes")
                .and_then(Value::as_u64)
                .map(|n| n as usize);
            let max_edges = payload
                .get("maxEdges")
                .and_then(Value::as_u64)
                .map(|n| n as usize);
            let force = payload
                .get("force")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let hidden_types: Vec<String> = payload
                .get("hiddenTypes")
                .and_then(Value::as_array)
                .map(|arr| {
                    arr.iter()
                        .filter_map(|v| v.as_str().map(str::to_owned))
                        .collect()
                })
                .unwrap_or_default();
            let grouped_types: Vec<String> = payload
                .get("groupedTypes")
                .and_then(Value::as_array)
                .map(|arr| {
                    arr.iter()
                        .filter_map(|v| v.as_str().map(str::to_owned))
                        .collect()
                })
                .unwrap_or_default();
            let opts = ViewQueryOptions {
                view,
                scope,
                include_libs,
                shared_databases_only,
                clustered,
                cluster_mode,
                expanded_clusters,
                max_nodes,
                max_edges,
                force,
                hidden_types,
                grouped_types,
            };
            match build_view_graph_with_opts(ctx, &opts) {
                Ok(graph) => envelope(
                    "GET_VIEW_RESPONSE",
                    req_id,
                    json!({ "success": true, "graph": graph }),
                ),
                Err(e) => envelope(
                    "ERROR_RESPONSE",
                    req_id,
                    json!({ "code": "VIEW_ERROR", "message": e }),
                ),
            }
        }
        Some(WsCommandKind::GetBoundedContexts) => {
            match crate::ontology_api::build_bounded_contexts_dto(ctx) {
                Ok(dto) => envelope("GET_BOUNDED_CONTEXTS_RESPONSE", req_id, dto),
                Err(e) => envelope(
                    "ERROR_RESPONSE",
                    req_id,
                    json!({ "code": "CONTEXTS_ERROR", "message": e }),
                ),
            }
        }
        Some(WsCommandKind::GetGates) => {
            envelope("GET_GATES_RESPONSE", req_id, list_gates_json(ctx))
        }
        Some(WsCommandKind::TestGate) => match handle_test_gate_json(ctx, &payload) {
            Ok(res) => envelope("TEST_GATE_RESPONSE", req_id, res),
            Err(e) => envelope(
                "ERROR_RESPONSE",
                req_id,
                json!({ "code": "GATE_TEST_ERROR", "message": e }),
            ),
        },
        Some(WsCommandKind::GetOntologyLayers) => envelope(
            "GET_ONTOLOGY_LAYERS_RESPONSE",
            req_id,
            build_ontology_layers_json(ctx),
        ),
        Some(WsCommandKind::GetArchitecture) => {
            let incl = payload
                .get("includeLibraries")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let max_nodes = payload
                .get("maxNodes")
                .and_then(Value::as_u64)
                .map(|n| n as usize);
            let max_edges = payload
                .get("maxEdges")
                .and_then(Value::as_u64)
                .map(|n| n as usize);
            let force = payload
                .get("force")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let limits = crate::views::GraphSizeLimits::resolve(max_nodes, max_edges, force);
            match crate::views::build_tiers_or_c1_dto_with_limits(ctx, incl, true, limits) {
                Ok(graph) => envelope(
                    "QUERY_RESPONSE",
                    req_id,
                    json!({ "success": true, "graph": graph }),
                ),
                Err(e) => envelope(
                    "ERROR_RESPONSE",
                    req_id,
                    json!({ "code": "ARCH_ERROR", "message": e }),
                ),
            }
        }
        Some(WsCommandKind::GetDependencies) => {
            let proj = payload.get("projectName").and_then(Value::as_str);
            match crate::views_project::build_service_flow_dto(ctx, proj) {
                Ok(graph) => envelope(
                    "QUERY_RESPONSE",
                    req_id,
                    json!({ "success": true, "graph": graph }),
                ),
                Err(e) => envelope(
                    "ERROR_RESPONSE",
                    req_id,
                    json!({ "code": "DEP_ERROR", "message": e }),
                ),
            }
        }
        Some(WsCommandKind::GetCallChain) => {
            let from = payload
                .get("fromSymbol")
                .and_then(Value::as_str)
                .unwrap_or("");
            let to = payload
                .get("toSymbol")
                .and_then(Value::as_str)
                .unwrap_or("");
            let depth = payload.get("maxDepth").and_then(Value::as_u64).unwrap_or(5) as usize;
            match ctx.open_store().and_then(|s| {
                AnalysisService::new(&s)
                    .call_chain(from, to, depth.clamp(1, 10))
                    .map_err(|e| e.to_string())
            }) {
                Ok(r) => {
                    let raw = serde_json::to_string(&r).unwrap_or_else(|_| "{}".to_owned());
                    envelope(
                        "QUERY_RESPONSE",
                        req_id,
                        json!({ "success": true, "rawJson": raw }),
                    )
                }
                Err(e) => envelope(
                    "ERROR_RESPONSE",
                    req_id,
                    json!({ "code": "CHAIN_ERROR", "message": e }),
                ),
            }
        }
        Some(WsCommandKind::GetImpact | WsCommandKind::GetSymbolNeighborhood) => {
            let sym = payload
                .get("symbolName")
                .and_then(Value::as_str)
                .unwrap_or("");
            let depth = payload.get("depth").and_then(Value::as_u64).unwrap_or(3) as usize;
            match ctx.open_store().and_then(|s| {
                AnalysisService::new(&s)
                    .analyze_code_impact(sym, depth, 200)
                    .map_err(|e| e.to_string())
            }) {
                Ok(r) => {
                    let raw = serde_json::to_string(&r).unwrap_or_else(|_| "{}".to_owned());
                    envelope(
                        "QUERY_RESPONSE",
                        req_id,
                        json!({ "success": true, "rawJson": raw }),
                    )
                }
                Err(e) => envelope(
                    "ERROR_RESPONSE",
                    req_id,
                    json!({ "code": "IMPACT_ERROR", "message": e }),
                ),
            }
        }
        Some(WsCommandKind::EvaluateGates) => {
            let gate_id = payload.get("gateId").and_then(Value::as_str);
            let include_tol = payload
                .get("includeTolerated")
                .and_then(Value::as_bool)
                .unwrap_or(true);
            match handle_gates_check_json(ctx, gate_id, include_tol, 100) {
                Ok(res) => envelope("EVALUATE_GATES_RESPONSE", req_id, res),
                Err(e) => envelope(
                    "ERROR_RESPONSE",
                    req_id,
                    json!({ "code": "GATE_ERROR", "message": e }),
                ),
            }
        }
        Some(WsCommandKind::ExecuteCypher) => {
            let query = payload
                .get("query")
                .and_then(Value::as_str)
                .unwrap_or("");
            if query.trim().is_empty() {
                return envelope(
                    "ERROR_RESPONSE",
                    req_id,
                    json!({ "code": "INVALID_QUERY", "message": "Cypher query must not be empty." }),
                );
            }
            let mut cypher_params = BTreeMap::new();
            if let Some(obj) = payload.get("parameters").and_then(Value::as_object) {
                for (k, v) in obj {
                    cypher_params.insert(k.clone(), v.clone());
                }
            }
            match ctx
                .open_store()
                .and_then(|s| s.execute_cypher(query, &cypher_params).map_err(|e| e.to_string()))
            {
                Ok(res) => {
                    let rows: Vec<Map<String, Value>> = res
                        .rows
                        .iter()
                        .map(|r| {
                            res.columns
                                .iter()
                                .zip(r.iter())
                                .map(|(c, v)| (c.clone(), v.clone()))
                                .collect()
                        })
                        .collect();
                    let raw = serde_json::to_string_pretty(&rows).unwrap_or_else(|_| "[]".to_owned());
                    envelope(
                        "QUERY_RESPONSE",
                        req_id,
                        json!({ "success": true, "rawJson": raw }),
                    )
                }
                Err(e) => envelope(
                    "ERROR_RESPONSE",
                    req_id,
                    json!({ "code": "EXECUTION_ERROR", "message": e }),
                ),
            }
        }
        _ => envelope(
            "ERROR_RESPONSE",
            req_id,
            json!({
                "code": "UNKNOWN_TYPE",
                "message": format!("Unknown message type: '{msg_type}'")
            }),
        ),
    }
}

fn envelope(msg_type: &str, request_id: &str, payload: Value) -> String {
    json!({
        "type": msg_type,
        "requestId": request_id,
        "payload": payload
    })
    .to_string()
}

fn read_single_ws_frame(stream: &mut TcpStream) -> std::io::Result<Option<(bool, u8, Vec<u8>)>> {
    let mut header = [0u8; 2];
    match stream.read_exact(&mut header) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::UnexpectedEof => return Ok(None),
        Err(e) => return Err(e),
    }
    let fin = (header[0] & 0x80) != 0;
    let opcode = header[0] & 0x0F;
    let masked = (header[1] & 0x80) != 0;
    let len7 = (header[1] & 0x7F) as usize;
    let payload_len = if len7 <= 125 {
        len7
    } else if len7 == 126 {
        let mut ext = [0u8; 2];
        stream.read_exact(&mut ext)?;
        u16::from_be_bytes(ext) as usize
    } else {
        let mut ext = [0u8; 8];
        stream.read_exact(&mut ext)?;
        (u64::from_be_bytes(ext) as usize).min(32 * 1024 * 1024)
    };

    let mut mask_key = [0u8; 4];
    if masked {
        stream.read_exact(&mut mask_key)?;
    }
    let mut payload = vec![0u8; payload_len];
    if payload_len > 0 {
        stream.read_exact(&mut payload)?;
    }
    if masked {
        for (i, b) in payload.iter_mut().enumerate() {
            *b ^= mask_key[i % 4];
        }
    }
    Ok(Some((fin, opcode, payload)))
}

/// Reads a complete RFC 6455 message, reassembling fragmented (`FIN = 0` + continuation `0x0`) frames.
fn read_ws_frame(stream: &mut TcpStream) -> std::io::Result<Option<(u8, Vec<u8>)>> {
    let Some((fin, opcode, mut payload)) = read_single_ws_frame(stream)? else {
        return Ok(None);
    };
    if fin || (opcode & 0x08) != 0 {
        return Ok(Some((opcode, payload)));
    }
    const MAX_MESSAGE_BYTES: usize = 32 * 1024 * 1024;
    loop {
        let Some((next_fin, next_op, chunk)) = read_single_ws_frame(stream)? else {
            return Ok(None);
        };
        if next_op == 0x9 {
            write_ws_frame(stream, 0xA, &chunk)?;
            continue;
        }
        if next_op == 0x8 {
            return Ok(Some((0x8, chunk)));
        }
        if next_op == 0xA {
            continue;
        }
        if payload.len().saturating_add(chunk.len()) <= MAX_MESSAGE_BYTES {
            payload.extend_from_slice(&chunk);
        }
        if next_fin {
            return Ok(Some((opcode, payload)));
        }
    }
}

pub(crate) fn write_ws_frame(
    stream: &mut TcpStream,
    opcode: u8,
    payload: &[u8],
) -> std::io::Result<()> {
    let mut header = Vec::with_capacity(10);
    header.push(0x80 | (opcode & 0x0F));
    let len = payload.len();
    if len <= 125 {
        header.push(len as u8);
    } else if len <= 65535 {
        header.push(126);
        header.extend_from_slice(&(len as u16).to_be_bytes());
    } else {
        header.push(127);
        header.extend_from_slice(&(len as u64).to_be_bytes());
    }
    stream.write_all(&header)?;
    if !payload.is_empty() {
        stream.write_all(payload)?;
    }
    stream.flush()
}

fn sha1(data: &[u8]) -> [u8; 20] {
    let mut h0: u32 = 0x6745_2301;
    let mut h1: u32 = 0xEFCD_AB89;
    let mut h2: u32 = 0x98BA_DCFE;
    let mut h3: u32 = 0x1032_5476;
    let mut h4: u32 = 0xC3D2_E1F0;

    let bit_len = (data.len() as u64) * 8;
    let mut padded = Vec::with_capacity(data.len() + 72);
    padded.extend_from_slice(data);
    padded.push(0x80);
    while (padded.len() % 64) != 56 {
        padded.push(0);
    }
    padded.extend_from_slice(&bit_len.to_be_bytes());

    for chunk in padded.as_chunks::<64>().0 {
        let mut w = [0u32; 80];
        for (i, word) in chunk.as_chunks::<4>().0.iter().enumerate() {
            w[i] = u32::from_be_bytes(*word);
        }
        for i in 16..80 {
            w[i] = (w[i - 3] ^ w[i - 8] ^ w[i - 14] ^ w[i - 16]).rotate_left(1);
        }

        let (mut a, mut b, mut c, mut d, mut e) = (h0, h1, h2, h3, h4);
        for (i, &wi) in w.iter().enumerate() {
            let (f, k) = match i {
                0..=19 => ((b & c) | ((!b) & d), 0x5A82_7999),
                20..=39 => (b ^ c ^ d, 0x6ED9_EBA1),
                40..=59 => ((b & c) | (b & d) | (c & d), 0x8F1B_BCDC),
                _ => (b ^ c ^ d, 0xCA62_C1D6),
            };
            let temp = a
                .rotate_left(5)
                .wrapping_add(f)
                .wrapping_add(e)
                .wrapping_add(k)
                .wrapping_add(wi);
            e = d;
            d = c;
            c = b.rotate_left(30);
            b = a;
            a = temp;
        }
        h0 = h0.wrapping_add(a);
        h1 = h1.wrapping_add(b);
        h2 = h2.wrapping_add(c);
        h3 = h3.wrapping_add(d);
        h4 = h4.wrapping_add(e);
    }

    let mut out = [0u8; 20];
    out[0..4].copy_from_slice(&h0.to_be_bytes());
    out[4..8].copy_from_slice(&h1.to_be_bytes());
    out[8..12].copy_from_slice(&h2.to_be_bytes());
    out[12..16].copy_from_slice(&h3.to_be_bytes());
    out[16..20].copy_from_slice(&h4.to_be_bytes());
    out
}

fn base64_encode(bytes: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = chunk.get(1).copied().unwrap_or(0) as u32;
        let b2 = chunk.get(2).copied().unwrap_or(0) as u32;
        let triple = (b0 << 16) | (b1 << 8) | b2;

        out.push(TABLE[((triple >> 18) & 0x3F) as usize] as char);
        out.push(TABLE[((triple >> 12) & 0x3F) as usize] as char);
        if chunk.len() > 1 {
            out.push(TABLE[((triple >> 6) & 0x3F) as usize] as char);
        } else {
            out.push('=');
        }
        if chunk.len() > 2 {
            out.push(TABLE[(triple & 0x3F) as usize] as char);
        } else {
            out.push('=');
        }
    }
    out
}
