//! Tier-4 MCP stdio JSON-RPC 2.0 integration tests ported from
//! `CodeExplorer.Tests/McpIntegrationTests.cs` (16 tests).

use std::io::{BufRead, BufReader, Write};
use std::path::PathBuf;
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::sync::LazyLock;
use std::sync::atomic::{AtomicU64, Ordering};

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

struct TempWorkspace {
    root: PathBuf,
    db: PathBuf,
}

impl TempWorkspace {
    fn new_nestjs(tag: &str) -> Self {
        let id = SEQ.fetch_add(1, Ordering::Relaxed);
        let root = std::env::temp_dir().join(format!(
            "ce2_mcp_ws_{tag}_{}_{}",
            std::process::id(),
            id
        ));
        let proj = root.join("CodeExplorer");
        std::fs::create_dir_all(&proj).expect("create proj dir");
        std::fs::create_dir_all(root.join(".ce").join("gates")).expect("create .ce/gates");
        std::fs::write(
            proj.join("package.json"),
            r#"{"name":"CodeExplorer","dependencies":{"@nestjs/common":"^10.0.0"}}"#,
        )
        .expect("write package.json");
        std::fs::write(
            proj.join("server.ts"),
            r#"import { Controller, Post } from '@nestjs/common';
@Controller('orders')
export class OrdersController {
    @Post('charge')
    async chargeOrder() {}
}
"#,
        )
        .expect("write server.ts");

        std::fs::write(
            root.join(".ce").join("gates").join("sig-test-001.yaml"),
            r#"id: SIG-TEST-001
category: Architectural
platform: agnostic
scope: Module
dimension: Boundaries
name: Test Gate
query: "MATCH (ep:Endpoint) RETURN ep.path AS file, 1 AS line, ep.name AS symbol, 'target' AS target, 'msg' AS message"
"#,
        )
        .expect("write gate yaml");

        let db = root.join(".ce").join("graph.db");
        let env = &*ENV;
        let mut opts = IndexOptions::new(&root, &db);
        opts.clear = true;
        IndexerV2::new(&env.parsers, &env.semantics)
            .scan(&opts)
            .expect("scan nestjs workspace");

        Self { root, db }
    }
}

impl Drop for TempWorkspace {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

struct McpClient {
    child: Child,
    stdin: ChildStdin,
    stdout: BufReader<ChildStdout>,
    next_id: i64,
}

impl McpClient {
    fn spawn(ws: &TempWorkspace) -> Self {
        Self::spawn_with_profile(ws, None)
    }

    fn spawn_with_profile(ws: &TempWorkspace, profile: Option<&str>) -> Self {
        let mut args = vec![
            "mcp".to_owned(),
            "--workspace".to_owned(),
            ws.root.to_string_lossy().into_owned(),
            "--db-path".to_owned(),
            ws.db.to_string_lossy().into_owned(),
            "--quiet".to_owned(),
        ];
        if let Some(p) = profile {
            args.push("--profile".to_owned());
            args.push(p.to_owned());
        }
        let mut child = Command::new(env!("CARGO_BIN_EXE_ce"))
            .args(&args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("spawn ce mcp");

        let stdin = child.stdin.take().expect("stdin");
        let stdout = BufReader::new(child.stdout.take().expect("stdout"));
        let mut client = Self {
            child,
            stdin,
            stdout,
            next_id: 1,
        };

        let init_resp = client.send_raw(&json!({
            "jsonrpc": "2.0",
            "id": 100,
            "method": "initialize",
            "params": {
                "protocolVersion": "2024-11-05",
                "capabilities": {},
                "clientInfo": { "name": "RustMcpIntegrationTests", "version": "1.0.0" }
            }
        }));
        assert_eq!(init_resp["id"], 100);
        assert!(init_resp.get("result").is_some(), "init failed: {init_resp}");

        // Send notification (no response expected)
        client.send_notification(&json!({
            "jsonrpc": "2.0",
            "method": "notifications/initialized",
            "params": {}
        }));

        client
    }

    fn send_notification(&mut self, msg: &Value) {
        let line = serde_json::to_string(msg).expect("serialize notification");
        writeln!(self.stdin, "{line}").expect("write notification");
        self.stdin.flush().expect("flush notification");
    }

    fn send_raw(&mut self, msg: &Value) -> Value {
        let line = serde_json::to_string(msg).expect("serialize request");
        writeln!(self.stdin, "{line}").expect("write request");
        self.stdin.flush().expect("flush request");

        let mut resp_line = String::new();
        let n = self.stdout.read_line(&mut resp_line).expect("read response");
        assert!(n > 0, "MCP server closed stdout unexpectedly");
        serde_json::from_str(&resp_line).expect("parse JSON-RPC response")
    }

    fn call_tool(&mut self, name: &str, args: Value) -> String {
        let id = self.next_id;
        self.next_id += 1;
        let resp = self.send_raw(&json!({
            "jsonrpc": "2.0",
            "id": id,
            "method": "tools/call",
            "params": {
                "name": name,
                "arguments": args
            }
        }));
        assert_eq!(resp["id"], id);
        assert!(
            resp.get("error").is_none(),
            "Tool {name} returned JSON-RPC error: {resp}"
        );
        let result = &resp["result"];
        let is_err = result
            .get("isError")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let text = result["content"]
            .as_array()
            .and_then(|arr| arr.first())
            .and_then(|c| c.get("text"))
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned();
        assert!(!is_err, "Tool {name} returned isError=true: {text}");
        text
    }
}

impl Drop for McpClient {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

#[test]
fn test_get_taxonomy() {
    let ws = TempWorkspace::new_nestjs("taxonomy");
    let mut mcp = McpClient::spawn(&ws);
    let tax = mcp.call_tool("get_taxonomy", json!({}));
    assert!(tax.contains("nodes:"), "{tax}");
    let ws_kind = mcp.call_tool("get_taxonomy", json!({ "kind": "Workspace" }));
    assert!(ws_kind.contains("Workspace"), "{ws_kind}");
    let cls_kind = mcp.call_tool("get_taxonomy", json!({ "kind": "Class" }));
    assert!(cls_kind.contains("Type") || cls_kind.contains("Class"), "{cls_kind}");
    let status = mcp.call_tool("get_taxonomy", json!({ "statusOnly": true }));
    assert!(status.contains("ready"), "{status}");
}

#[test]
fn test_get_architecture_map() {
    let ws = TempWorkspace::new_nestjs("arch_map");
    let mut mcp = McpClient::spawn(&ws);
    let overview = mcp.call_tool("get_architecture_map", json!({}));
    assert!(overview.to_ascii_lowercase().contains("codeexplorer"), "{overview}");
    let c1 = mcp.call_tool("get_architecture_map", json!({ "view": "c1" }));
    assert!(!c1.trim().is_empty());
    let clusters_yaml = mcp.call_tool("get_architecture_map", json!({ "view": "clusters" }));
    assert!(
        clusters_yaml.contains("coarsened_unit_count:") || clusters_yaml.contains("clusters:"),
        "{clusters_yaml}"
    );
    let clusters_mermaid = mcp.call_tool(
        "get_architecture_map",
        json!({ "format": "mermaid", "view": "clusters" }),
    );
    assert!(
        clusters_mermaid.contains("flowchart") || clusters_mermaid.contains("graph"),
        "{clusters_mermaid}"
    );
    let mermaid = mcp.call_tool(
        "get_architecture_map",
        json!({ "format": "mermaid", "view": "c1" }),
    );
    assert!(!mermaid.trim().is_empty());
}

#[test]
fn test_get_workspace_clusters() {
    let ws = TempWorkspace::new_nestjs("clusters");
    let mut mcp = McpClient::spawn(&ws);
    let all_clusters = mcp.call_tool("get_workspace_clusters", json!({}));
    assert!(
        all_clusters.contains("raw_project_count:"),
        "{all_clusters}"
    );
    let sliced = mcp.call_tool(
        "get_workspace_clusters",
        json!({ "seeds": ["CodeExplorer"], "maxUnits": 5 }),
    );
    assert!(sliced.contains("CodeExplorer"), "{sliced}");
}

#[test]
fn test_execute_custom_read_cypher() {
    let ws = TempWorkspace::new_nestjs("cypher");
    let mut mcp = McpClient::spawn(&ws);
    let res = mcp.call_tool(
        "execute_custom_read_cypher",
        json!({ "query": "MATCH (n) RETURN count(n) AS nodeCount" }),
    );
    let parsed: serde_yaml::Value = serde_yaml::from_str(&res).expect("valid yaml");
    let first_count = parsed
        .as_sequence()
        .and_then(|seq| seq.first())
        .and_then(|v| v.as_i64().or_else(|| v.get("nodeCount").and_then(|n| n.as_i64())))
        .unwrap_or(0);
    assert!(first_count > 0, "expected positive nodeCount, got:\n{res}");
    let saved = mcp.call_tool("execute_custom_read_cypher", json!({ "listSaved": true }));
    assert!(saved.contains("saved_queries"), "{saved}");
}

#[test]
fn test_execute_custom_read_cypher_with_database_type_alias_succeeds() {
    let ws = TempWorkspace::new_nestjs("cypher_alias");
    let mut mcp = McpClient::spawn(&ws);
    let res = mcp.call_tool(
        "execute_custom_read_cypher",
        json!({ "query": "MATCH (n) RETURN n.kind AS databaseType LIMIT 1" }),
    );
    assert!(!res.trim().is_empty(), "expected non-empty result, got:\n{res}");
    assert!(
        res.contains("Workspace") || res.contains("Project") || res.contains("databaseType"),
        "{res}"
    );
}

#[test]
fn test_get_service_contracts_all_modes() {
    let ws = TempWorkspace::new_nestjs("contracts");
    let mut mcp = McpClient::spawn(&ws);
    let all = mcp.call_tool("get_service_contracts", json!({ "serviceName": "CodeExplorer" }));
    assert!(all.contains("CodeExplorer"), "{all}");
    let ep = mcp.call_tool(
        "get_service_contracts",
        json!({ "serviceName": "CodeExplorer", "direction": "entry_points" }),
    );
    assert!(ep.contains("entry_points"), "{ep}");
    let flow = mcp.call_tool(
        "get_service_contracts",
        json!({ "serviceName": "CodeExplorer", "direction": "flow" }),
    );
    assert!(flow.contains("flows"), "{flow}");
}

#[test]
fn test_get_project_dependencies() {
    let ws = TempWorkspace::new_nestjs("deps");
    let mut mcp = McpClient::spawn(&ws);
    let all_deps = mcp.call_tool("get_project_dependencies", json!({ "limit": 5 }));
    assert!(!all_deps.is_empty());
    let filtered = mcp.call_tool(
        "get_project_dependencies",
        json!({ "projectFilter": "CodeExplorer", "type": "runtime", "limit": 5 }),
    );
    assert!(!filtered.is_empty());
}

#[test]
fn test_find_symbol_substring_and_hybrid() {
    let ws = TempWorkspace::new_nestjs("find_sym");
    let mut mcp = McpClient::spawn(&ws);
    let sub = mcp.call_tool(
        "find_symbol",
        json!({ "name": "OrdersController", "symbolType": "Class" }),
    );
    assert!(sub.contains("OrdersController"), "{sub}");
    assert!(!sub.contains("ws:sym:"), "{sub}");

    let hyb = mcp.call_tool(
        "find_symbol",
        json!({ "name": "orders", "matchMode": "hybrid" }),
    );
    assert!(!hyb.contains("NodeId"), "{hyb}");
    assert!(!hyb.contains("ws:sym:"), "{hyb}");
}

#[test]
fn test_get_callers_and_resolve_implementations() {
    let ws = TempWorkspace::new_nestjs("callers");
    let mut mcp = McpClient::spawn(&ws);
    let c1 = mcp.call_tool("get_callers", json!({ "target": "OrdersController" }));
    assert!(!c1.is_empty());
    let c2 = mcp.call_tool(
        "get_callers",
        json!({ "target": "OrdersController", "methodName": "chargeOrder" }),
    );
    assert!(!c2.is_empty());
}

#[test]
fn test_get_affected_tests_impact_and_coverage() {
    let ws = TempWorkspace::new_nestjs("tia");
    let mut mcp = McpClient::spawn(&ws);
    let imp = mcp.call_tool(
        "get_affected_tests",
        json!({ "filePath": "CodeExplorer/server.ts" }),
    );
    assert!(!imp.is_empty());
    let cov = mcp.call_tool(
        "get_affected_tests",
        json!({ "coverageStatus": "all", "projectName": "CodeExplorer" }),
    );
    assert!(!cov.is_empty());
}

#[test]
fn test_get_file_outline() {
    let ws = TempWorkspace::new_nestjs("outline");
    let mut mcp = McpClient::spawn(&ws);
    let f_out = mcp.call_tool(
        "get_file_outline",
        json!({ "filePath": "CodeExplorer/server.ts" }),
    );
    assert!(f_out.contains("OrdersController"), "{f_out}");
    let d_out = mcp.call_tool("get_file_outline", json!({ "filePath": "CodeExplorer" }));
    assert!(d_out.contains("OrdersController"), "{d_out}");
}

#[test]
fn test_inspect_data_lineage() {
    let ws = TempWorkspace::new_nestjs("lineage");
    let mut mcp = McpClient::spawn(&ws);
    let out = mcp.call_tool("inspect_data_lineage", json!({ "tableName": "orders" }));
    assert!(out.contains("orders"), "{out}");
}

#[test]
fn test_scan_workspace() {
    let ws = TempWorkspace::new_nestjs("scan");
    let mut mcp = McpClient::spawn(&ws);
    let out = mcp.call_tool("scan_workspace", json!({ "clear": false }));
    assert!(out.contains("nodes_written"), "{out}");
}

#[test]
fn test_check_semantic_gates() {
    let ws = TempWorkspace::new_nestjs("check_gates");
    let mut mcp = McpClient::spawn(&ws);

    let suite = mcp.call_tool("check_semantic_gates", json!({}));
    assert!(suite.contains("summary:") || suite.contains("total_gates:"), "{suite}");
    assert!(suite.contains("SIG-TEST-001"), "{suite}");
    assert!(!suite.contains("Fingerprint"), "{suite}");
    assert!(!suite.contains("MATCH (ep:Endpoint)"), "{suite}");

    let single = mcp.call_tool("check_semantic_gates", json!({ "gateId": "SIG-TEST-001" }));
    assert!(single.contains("SIG-TEST-001"), "{single}");
    assert!(!single.contains("Fingerprint"), "{single}");
    assert!(!single.contains("MATCH (ep:Endpoint)"), "{single}");

    let grouped = mcp.call_tool("check_semantic_gates", json!({ "groupBy": "symbol" }));
    assert!(grouped.contains("grouped_by: symbol"), "{grouped}");

    let listed = mcp.call_tool(
        "check_semantic_gates",
        json!({ "listOnly": true, "scope": "Module" }),
    );
    assert!(listed.contains("SIG-TEST-001"), "{listed}");

    let anom = mcp.call_tool(
        "check_semantic_gates",
        json!({ "anomalies": "all", "projectName": "CodeExplorer" }),
    );
    assert!(anom.contains("CodeExplorer"), "{anom}");
}

#[test]
fn test_tools_list_omits_domain_and_bounded_context_tools_and_satisfies_tdqs() {
    let ws = TempWorkspace::new_nestjs("tools_list");
    let mut mcp = McpClient::spawn_with_profile(&ws, Some("full"));
    let resp = mcp.send_raw(&json!({
        "jsonrpc": "2.0",
        "id": 24,
        "method": "tools/list",
        "params": {}
    }));
    assert_eq!(resp["id"], 24);
    let tools = resp["result"]["tools"].as_array().expect("tools array");
    let tool_names: Vec<&str> = tools
        .iter()
        .filter_map(|t| t["name"].as_str())
        .collect();

    let expected = [
        "scan_workspace",
        "get_taxonomy",
        "execute_custom_read_cypher",
        "get_architecture_map",
        "get_project_dependencies",
        "get_service_contracts",
        "graph_grep",
        "find_symbol",
        "get_file_outline",
        "fetch_code_snippets",
        "get_callers",
        "get_call_chain",
        "analyze_code_impact",
        "inspect_data_lineage",
        "get_affected_tests",
        "check_semantic_gates",
        "get_task_context",
        "get_workspace_clusters",
        "manage_service_blueprint",
        "get_evidence",
        "run_architecture_xray",
        "diagnose_workspace",
    ];
    assert_eq!(tool_names.len(), expected.len(), "tool_names={tool_names:?}");
    for exp in expected {
        assert!(tool_names.contains(&exp), "missing {exp}");
    }

    let removed = [
        "get_architecture_overview",
        "get_bounded_contexts",
        "manage_domain",
        "assign_service_domain",
        "get_architecture_view",
        "export_architecture_diagram",
        "get_project_entry_points",
        "trace_cross_service_flow",
        "search_identifiers",
        "resolve_call_target",
        "get_test_coverage",
        "list_semantic_gates",
        "find_refactoring_opportunities",
        "get_workspace_status",
        "get_node_definition",
        "init_workspace",
        "clear_workspace_index",
        "ingest_graph_data",
        "list_project_queries",
        "execute_project_query",
        "save_project_query",
    ];
    for rem in removed {
        assert!(!tool_names.contains(&rem), "removed tool {rem} still present");
    }

    let arch_map = tools
        .iter()
        .find(|t| t["name"] == "get_architecture_map")
        .expect("get_architecture_map");
    let view_enum = arch_map["inputSchema"]["properties"]["view"]["enum"]
        .as_array()
        .expect("view enum");
    assert!(view_enum.len() >= 9);

    for tool in tools {
        let name = tool["name"].as_str().unwrap();
        let desc = tool["description"].as_str().unwrap();
        assert!(!desc.trim().is_empty(), "tool {name} empty description");
        assert_ne!(desc.trim().to_ascii_lowercase(), name);
        for rem in removed {
            assert!(
                !desc.contains(rem),
                "tool {name} references removed tool {rem}"
            );
        }

        let title = tool["title"].as_str().unwrap_or("");
        assert!(!title.trim().is_empty(), "tool {name} missing title");
        assert!(title.len() > name.len(), "tool {name} title too short");

        let ann = &tool["annotations"];
        let is_write = name == "scan_workspace"
            || name == "manage_service_blueprint"
            || name == "run_architecture_xray";
        assert_eq!(
            ann["readOnlyHint"].as_bool(),
            Some(!is_write),
            "tool {name} readOnlyHint"
        );
        assert_eq!(ann["destructiveHint"].as_bool(), Some(false));
        assert_eq!(ann["idempotentHint"].as_bool(), Some(true));
        assert_eq!(ann["openWorldHint"].as_bool(), Some(false));

        if let Some(props) = tool["inputSchema"]["properties"].as_object() {
            for (pname, pval) in props {
                let pdesc = pval["description"]
                    .as_str()
                    .unwrap_or_else(|| panic!("tool {name} param {pname} missing description"));
                assert!(!pdesc.trim().is_empty());
                for rem in removed {
                    assert!(!pdesc.contains(rem));
                }
            }
        }
    }
}

#[test]
fn test_inspect_data_lineage_latency_on_indexed_workspace() {
    let ws = TempWorkspace::new_nestjs("lineage_perf");
    let mut mcp = McpClient::spawn(&ws);
    let started = std::time::Instant::now();
    let out = mcp.call_tool("inspect_data_lineage", json!({ "tableName": "orders" }));
    let elapsed = started.elapsed();
    assert!(
        elapsed.as_millis() < 2000,
        "inspect_data_lineage took {}ms",
        elapsed.as_millis()
    );
    assert!(out.contains("orders"), "{out}");
}

#[test]
fn test_tools_list_default_coding_profile_is_compact_and_dispatches_all_tools() {
    let ws = TempWorkspace::new_nestjs("coding_profile");
    let mut mcp = McpClient::spawn(&ws);
    let resp = mcp.send_raw(&json!({
        "jsonrpc": "2.0",
        "id": 99,
        "method": "tools/list",
        "params": {}
    }));
    let tools = resp["result"]["tools"].as_array().expect("tools array");
    assert_eq!(tools.len(), 10, "default coding profile must advertise 10 core tools");
    let names: Vec<&str> = tools.iter().filter_map(|t| t["name"].as_str()).collect();
    assert!(names.contains(&"graph_grep"), "coding profile must include graph_grep: {names:?}");
    assert!(!names.contains(&"find_symbol"), "coding profile replaces find_symbol with graph_grep: {names:?}");
    let raw = serde_json::to_string(tools).unwrap();
    assert!(raw.len() < 4_600, "coding tools/list too large: {} bytes", raw.len());

    // Non-listed tools (including backward-compatible find_symbol) remain callable via tools/call.
    let tax = mcp.call_tool("get_taxonomy", json!({ "statusOnly": true }));
    assert!(tax.contains("ready"), "{tax}");
    let legacy_find = mcp.call_tool("find_symbol", json!({ "name": "OrdersController" }));
    assert!(legacy_find.contains("OrdersController"), "{legacy_find}");
}

#[test]
fn test_check_semantic_gates_auto_refreshes_edited_files_without_manual_scan() {
    let ws = TempWorkspace::new_nestjs("gates_autorefresh");
    // Write a gate that specifically flags any function named `forbiddenBypass`.
    std::fs::write(
        ws.root.join(".ce").join("gates").join("sig-test-001.yaml"),
        r#"id: SIG-TEST-001
category: Architectural
platform: agnostic
scope: Method
dimension: Boundaries
name: No Forbidden Bypass
query: "MATCH (f:Function) WHERE f.name = 'forbiddenBypass' RETURN f.file_path AS file, 1 AS line, f.name AS symbol, 'forbiddenBypass' AS target, 'forbiddenBypass is not allowed' AS message"
"#,
    )
    .expect("overwrite gate yaml");

    // Disable background watcher via --no-watch to prove check_semantic_gates itself auto-refreshes synchronously.
    let mut child = Command::new(env!("CARGO_BIN_EXE_ce"))
        .args([
            "mcp",
            "--workspace",
            &ws.root.to_string_lossy(),
            "--db-path",
            &ws.db.to_string_lossy(),
            "--quiet",
            "--no-watch",
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn ce mcp --no-watch");
    let stdin = child.stdin.take().expect("stdin");
    let stdout = BufReader::new(child.stdout.take().expect("stdout"));
    let mut mcp = McpClient {
        child,
        stdin,
        stdout,
        next_id: 1,
    };
    let _ = mcp.send_raw(&json!({
        "jsonrpc": "2.0",
        "id": 100,
        "method": "initialize",
        "params": { "protocolVersion": "2024-11-05", "capabilities": {}, "clientInfo": { "name": "t", "version": "1" } }
    }));

    // 1. Clean initially.
    let before = mcp.call_tool("check_semantic_gates", json!({}));
    assert!(
        before.contains("failed: 0") && before.contains("is_success: true"),
        "expected clean initial gates, got:\n{before}"
    );

    // 2. Introduce violation on disk WITHOUT calling scan_workspace.
    let server_ts = ws.root.join("CodeExplorer").join("server.ts");
    let orig = std::fs::read_to_string(&server_ts).expect("read server.ts");
    std::fs::write(
        &server_ts,
        format!("{orig}\nexport function forbiddenBypass() {{ return 1; }}\n"),
    )
    .expect("write violating server.ts");

    let after_edit = mcp.call_tool("check_semantic_gates", json!({}));
    assert!(
        after_edit.contains("failed: 1") && after_edit.contains("forbiddenBypass"),
        "check_semantic_gates must auto-refresh and catch newly introduced violation, got:\n{after_edit}"
    );

    // 3. Revert violation on disk WITHOUT calling scan_workspace -> gate returns to PASS immediately.
    std::fs::write(&server_ts, orig).expect("restore server.ts");
    let after_fix = mcp.call_tool("check_semantic_gates", json!({}));
    assert!(
        after_fix.contains("failed: 0") && after_fix.contains("is_success: true"),
        "check_semantic_gates must auto-refresh and clear resolved violation, got:\n{after_fix}"
    );
}

#[test]
fn test_mcp_background_watcher_auto_reindexes_file_edits() {
    let ws = TempWorkspace::new_nestjs("bg_watcher");
    // Spawn default `ce mcp` (background watch enabled by default).
    let mut mcp = McpClient::spawn(&ws);

    // Give the background watcher thread a brief moment to attach to the temp directory.
    std::thread::sleep(std::time::Duration::from_millis(250));

    // Add a brand-new symbol on disk WITHOUT calling scan_workspace or check_semantic_gates.
    let server_ts = ws.root.join("CodeExplorer").join("server.ts");
    let orig = std::fs::read_to_string(&server_ts).expect("read server.ts");
    std::fs::write(
        &server_ts,
        format!("{orig}\nexport function mcpWatchedAutoSymbol() {{ return 42; }}\n"),
    )
    .expect("edit server.ts");

    // Poll find_symbol until the background watcher finishes debounced incremental re-indexing.
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    let mut found = false;
    let mut last_out = String::new();
    while std::time::Instant::now() < deadline {
        last_out = mcp.call_tool("find_symbol", json!({ "name": "mcpWatchedAutoSymbol" }));
        if last_out.contains("mcpWatchedAutoSymbol") && !last_out.contains("total_matches: 0") {
            found = true;
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(200));
    }
    assert!(
        found,
        "MCP background watcher did not auto-reindex edited file within 10s; last find_symbol:\n{last_out}"
    );
}

#[test]
fn test_callers_and_impact_distinguish_unresolved_symbol_from_zero_callers() {
    let ws = TempWorkspace::new_nestjs("issue22_unresolved");
    // Add a genuinely uncalled helper function so we can contrast 0-caller existing vs non-existent typo.
    let server_ts = ws.root.join("CodeExplorer").join("server.ts");
    let orig = std::fs::read_to_string(&server_ts).expect("read server.ts");
    std::fs::write(
        &server_ts,
        format!("{orig}\nexport function unusedPriceReset() {{ return 0; }}\n"),
    )
    .expect("append unusedPriceReset");

    let mut mcp = McpClient::spawn(&ws);
    // Ensure fresh index contains unusedPriceReset.
    let _ = mcp.call_tool("scan_workspace", json!({}));

    // 1. Existing symbol with genuinely 0 callers / 0 dependents -> resolved: true, risk_level: NONE
    let existing_callers = mcp.call_tool("get_callers", json!({ "target": "unusedPriceReset" }));
    assert!(
        existing_callers.contains("resolved: true")
            && existing_callers.contains("total_callers: 0")
            && !existing_callers.contains("symbol_not_found"),
        "expected resolved existing 0-caller symbol in get_callers:\n{existing_callers}"
    );

    let existing_impact = mcp.call_tool(
        "analyze_code_impact",
        json!({ "symbolName": "unusedPriceReset" }),
    );
    assert!(
        existing_impact.contains("resolved: true")
            && existing_impact.contains("risk_level: NONE")
            && existing_impact.contains("total_dependents: 0"),
        "expected resolved NONE risk for existing 0-dependent symbol:\n{existing_impact}"
    );

    // 2. Typo / non-existent qualified symbol -> resolved: false, status: symbol_not_found, NO risk_level, closest trigram suggestion
    let typo_callers = mcp.call_tool(
        "get_callers",
        json!({ "target": "OrdersController.chargeOrderr" }),
    );
    assert!(
        typo_callers.contains("resolved: false")
            && typo_callers.contains("status: symbol_not_found")
            && typo_callers.contains("suggestions:")
            && typo_callers.contains("OrdersController.chargeOrder"),
        "expected unresolved status + suggestion in get_callers:\n{typo_callers}"
    );

    let typo_impact = mcp.call_tool(
        "analyze_code_impact",
        json!({ "symbolName": "OrdersController.chargeOrderr" }),
    );
    assert!(
        typo_impact.contains("resolved: false")
            && typo_impact.contains("status: symbol_not_found")
            && !typo_impact.contains("risk_level:")
            && typo_impact.contains("suggestions:")
            && typo_impact.contains("OrdersController.chargeOrder"),
        "expected unresolved status without risk_level + suggestion in analyze_code_impact:\n{typo_impact}"
    );

    // 3. CLI `ce callers` and `ce impact` exit non-zero (code 2) for unresolved symbols, and 0 for existing 0-caller symbols.
    let cli_ok = Command::new(env!("CARGO_BIN_EXE_ce"))
        .args([
            "impact",
            "unusedPriceReset",
            "--dir",
            &ws.root.to_string_lossy(),
            "--db-path",
            &ws.db.to_string_lossy(),
        ])
        .output()
        .expect("run ce impact on existing symbol");
    assert!(
        cli_ok.status.success(),
        "expected exit 0 for existing symbol; stderr={}",
        String::from_utf8_lossy(&cli_ok.stderr)
    );

    let cli_impact_miss = Command::new(env!("CARGO_BIN_EXE_ce"))
        .args([
            "impact",
            "OrdersController.chargeOrderr",
            "--dir",
            &ws.root.to_string_lossy(),
            "--db-path",
            &ws.db.to_string_lossy(),
        ])
        .output()
        .expect("run ce impact on typo symbol");
    let impact_stdout = String::from_utf8_lossy(&cli_impact_miss.stdout);
    assert_eq!(
        cli_impact_miss.status.code(),
        Some(2),
        "expected exit code 2 for unresolved impact target; stdout={impact_stdout}"
    );
    assert!(
        impact_stdout.contains("symbol_not_found")
            && !impact_stdout.contains("Risk Level: NONE")
            && impact_stdout.contains("OrdersController.chargeOrder"),
        "unexpected CLI impact output for typo:\n{impact_stdout}"
    );

    let cli_callers_miss = Command::new(env!("CARGO_BIN_EXE_ce"))
        .args([
            "callers",
            "OrdersController.chargeOrderr",
            "--dir",
            &ws.root.to_string_lossy(),
            "--db-path",
            &ws.db.to_string_lossy(),
        ])
        .output()
        .expect("run ce callers on typo symbol");
    let callers_stdout = String::from_utf8_lossy(&cli_callers_miss.stdout);
    assert_eq!(
        cli_callers_miss.status.code(),
        Some(2),
        "expected exit code 2 for unresolved callers target; stdout={callers_stdout}"
    );
    assert!(
        callers_stdout.contains("symbol_not_found")
            && callers_stdout.contains("OrdersController.chargeOrder"),
        "unexpected CLI callers output for typo:\n{callers_stdout}"
    );
}

#[test]
fn test_graph_grep_exhaustive_badges_extended_keys_and_auto_refresh() {
    let ws = TempWorkspace::new_nestjs("graph_grep_e2e");
    // Seed a workspace gate targeting the CodeExplorer project so ARCH_BADGE can lazily annotate it.
    std::fs::write(
        ws.root.join(".ce").join("gates").join("sig-orders-001.yaml"),
        r#"id: SIG-ORDERS-001
category: Architectural
platform: agnostic
scope: Method
dimension: Boundaries
name: Guard Orders Controller
target: CodeExplorer
query: "MATCH (ep:Endpoint) RETURN ep.path AS file, 1 AS line, ep.name AS symbol, 'orders' AS target, 'orders route' AS message"
"#,
    )
    .expect("write gate");

    // Spawn with --no-watch to verify synchronous auto-refresh inside graph_grep.
    let mut child = Command::new(env!("CARGO_BIN_EXE_ce"))
        .args([
            "mcp",
            "--no-watch",
            "--dir",
            &ws.root.to_string_lossy(),
            "--db-path",
            &ws.db.to_string_lossy(),
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn ce mcp --no-watch");

    let stdin = child.stdin.take().unwrap();
    let stdout = BufReader::new(child.stdout.take().unwrap());
    let mut mcp = McpClient {
        child,
        stdin,
        stdout,
        next_id: 1,
    };
    let _ = mcp.send_raw(&json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "initialize",
        "params": { "protocolVersion": "2024-11-05", "capabilities": {}, "clientInfo": { "name": "test", "version": "1" } }
    }));

    // 1. Default view=files with ARCH_BADGE & completeness header
    let out_files = mcp.call_tool("graph_grep", json!({ "query": "OrdersController" }));
    assert!(
        out_files.contains("GRAPH_GREP query=\"OrdersController\" view=files scope=production")
            && out_files.contains("exhaustive=true")
            && out_files.contains("index_fresh=true")
            && out_files.contains("key_index=standard")
            && out_files.contains("CodeExplorer/server.ts")
            && out_files.contains("gates=SIG-ORDERS-001"),
        "unexpected graph_grep files output:\n{out_files}"
    );

    // 2. view=symbols includes line numbers
    let out_syms = mcp.call_tool(
        "graph_grep",
        json!({ "query": "OrdersController", "view": "symbols" }),
    );
    assert!(
        out_syms.contains("view=symbols")
            && out_syms.contains("OrdersController (Type)")
            && out_syms.contains("CodeExplorer/server.ts:"),
        "unexpected graph_grep symbols output:\n{out_syms}"
    );

    // 3. Edit a file on disk WITHOUT calling scan_workspace -> graph_grep auto-refreshes!
    let ctrl_path = ws.root.join("CodeExplorer").join("server.ts");
    let mut ctrl_src = std::fs::read_to_string(&ctrl_path).expect("read server.ts");
    ctrl_src.push_str("\nexport function autoRefreshedGraphGrepFn() { return process.env.CE_G_GREP_KEY; }\n");
    std::fs::write(&ctrl_path, &ctrl_src).expect("update server.ts");

    let out_fresh = mcp.call_tool("graph_grep", json!({ "query": "autoRefreshedGraphGrepFn" }));
    assert!(
        out_fresh.contains("total_files=1")
            && out_fresh.contains("exhaustive=true")
            && out_fresh.contains("CodeExplorer/server.ts"),
        "graph_grep did not auto-refresh modified file:\n{out_fresh}"
    );

    // 4. Switch to keyIndex=extended via scan_workspace and verify persistence across subsequent calls
    let _ = mcp.call_tool(
        "scan_workspace",
        json!({ "clear": true, "keyIndex": "extended" }),
    );
    let out_ext = mcp.call_tool("graph_grep", json!({ "query": "OrdersController" }));
    assert!(
        out_ext.contains("key_index=extended"),
        "expected key_index=extended after scan_workspace switch:\n{out_ext}"
    );

    // 5. Completeness headers on get_callers & inspect_data_lineage
    let callers_out = mcp.call_tool("get_callers", json!({ "target": "OrdersController" }));
    assert!(
        callers_out.starts_with("# STATUS: total_count=")
            && callers_out.contains("index_fresh=true"),
        "expected completeness header on get_callers:\n{callers_out}"
    );
    let lineage_out = mcp.call_tool("inspect_data_lineage", json!({ "tableName": "orders" }));
    assert!(
        lineage_out.starts_with("# STATUS: tables_matched=")
            && lineage_out.contains("exhaustive=true")
            && lineage_out.contains("index_fresh=true"),
        "expected completeness header on inspect_data_lineage:\n{lineage_out}"
    );
}
