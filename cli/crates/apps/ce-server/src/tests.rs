use super::*;
use serde_json::{Value, json};

struct MockDispatcher;

impl ToolDispatcher for MockDispatcher {
    fn call_tool(&self, name: &str, args: &Value) -> CallToolResult {
        match name {
            "get_taxonomy" => CallToolResult::text(format!("mock_taxonomy:{args}")),
            _ => CallToolResult::error(format!("Unknown tool: {name}")),
        }
    }
}

#[test]
fn tools_list_exposes_all_thirteen_tools() {
    let defs = tool_definitions();
    let names: Vec<&str> = defs.iter().map(|t| t.name).collect();
    for expected in [
        "get_architecture_map",
        "get_project_dependencies",
        "graph_grep",
        "find_symbol",
        "get_call_chain",
        "get_callers",
        "analyze_code_impact",
        "inspect_data_lineage",
        "get_affected_tests",
        "execute_custom_read_cypher",
        "get_taxonomy",
        "check_semantic_gates",
        "scan_workspace",
        "get_task_context",
        "fetch_code_snippets",
        "get_file_outline",
        "get_service_contracts",
        "get_workspace_clusters",
        "manage_service_blueprint",
        "get_evidence",
        "run_architecture_xray",
        "diagnose_workspace",
    ] {
        assert!(names.contains(&expected), "missing tool: {expected}");
    }
    assert_eq!(defs.len(), 22);

    let coding_defs = tool_definitions_for_profile(McpToolProfile::Coding);
    assert_eq!(coding_defs.len(), 10);
    let coding_names: Vec<&str> = coding_defs.iter().map(|t| t.name).collect();
    assert!(coding_names.contains(&"graph_grep"), "coding profile must advertise graph_grep");
    assert!(!coding_names.contains(&"find_symbol"), "graph_grep replaces find_symbol in coding profile");
    let coding_json = serde_json::to_string(tools_list_result_for_profile(McpToolProfile::Coding)).unwrap();
    let full_json = serde_json::to_string(tools_list_result_for_profile(McpToolProfile::Full)).unwrap();
    println!("coding tools/list = {} bytes (~{} tok/turn)", coding_json.len(), coding_json.len() / 4);
    println!("full   tools/list = {} bytes (~{} tok/turn)", full_json.len(), full_json.len() / 4);
    assert!(
        coding_json.len() < 4_600,
        "coding tools/list payload unexpectedly large: {} bytes",
        coding_json.len()
    );
    assert!(
        full_json.len() < 18_500,
        "full tools/list payload unexpectedly large: {} bytes",
        full_json.len()
    );
}

#[test]
fn jsonrpc_initialize_ping_tools_list_and_call() {
    let server = McpServer::new(MockDispatcher);

    // initialize
    let resp: Value = serde_json::from_str(
        &server
            .handle_line(r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{}}"#)
            .expect("initialize response"),
    )
    .unwrap();
    assert_eq!(resp["id"], 1);
    assert_eq!(resp["result"]["serverInfo"]["name"], "code-explorer");
    assert!(resp["result"]["capabilities"]["tools"].is_object());

    // notifications/initialized -> no response
    assert!(
        server
            .handle_line(r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#)
            .is_none()
    );

    // ping
    let ping: Value = serde_json::from_str(
        &server
            .handle_line(r#"{"jsonrpc":"2.0","id":2,"method":"ping"}"#)
            .expect("ping response"),
    )
    .unwrap();
    assert_eq!(ping["id"], 2);
    assert_eq!(ping["result"], json!({}));

    // tools/list
    let list: Value = serde_json::from_str(
        &server
            .handle_line(r#"{"jsonrpc":"2.0","id":3,"method":"tools/list"}"#)
            .expect("tools/list response"),
    )
    .unwrap();
    assert_eq!(list["result"]["tools"].as_array().unwrap().len(), 22);

    // tools/call
    let call: Value = serde_json::from_str(
        &server
            .handle_line(r#"{"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"get_taxonomy","arguments":{"statusOnly":true}}}"#)
            .expect("tools/call response"),
    )
    .unwrap();
    assert_eq!(call["id"], 4);
    let text = call["result"]["content"][0]["text"].as_str().unwrap();
    assert!(text.contains("mock_taxonomy"));

    // unknown method
    let err: Value = serde_json::from_str(
        &server
            .handle_line(r#"{"jsonrpc":"2.0","id":5,"method":"does/not/exist"}"#)
            .expect("error response"),
    )
    .unwrap();
    assert_eq!(err["error"]["code"], protocol::ERR_METHOD_NOT_FOUND);
}

#[test]
fn stdio_loop_handles_multiple_lines() {
    let server = McpServer::new(MockDispatcher);
    let input = concat!(
        r#"{"jsonrpc":"2.0","id":1,"method":"ping"}"#,
        "\n",
        r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#,
        "\n",
        r#"{"jsonrpc":"2.0","id":2,"method":"tools/list"}"#,
        "\n"
    );
    let mut output = Vec::new();
    server
        .run_stdio(input.as_bytes(), &mut output)
        .expect("stdio loop");
    let out_str = String::from_utf8(output).unwrap();
    let lines: Vec<&str> = out_str.lines().collect();
    assert_eq!(lines.len(), 2);
}

#[test]
fn live_mcp_dispatcher_smoke_against_code_explorer_repo() {
    let ws = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../..");
    if !ws.join(".ce").join("graph.db").is_file() {
        return;
    }

    let server = McpServer::new(CodeExplorerDispatcher::new(
        Some(ws),
        None,
        std::sync::Arc::new(ce_parser_sdk::ParserRegistry::new()),
    ));

    // get_taxonomy statusOnly
    let status_resp: Value = serde_json::from_str(
        &server
            .handle_line(
                r#"{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"get_taxonomy","arguments":{"statusOnly":true}}}"#,
            )
            .unwrap(),
    )
    .unwrap();
    assert!(!status_resp["result"]["isError"].as_bool().unwrap_or(false));
    let status_text = status_resp["result"]["content"][0]["text"].as_str().unwrap();
    assert!(status_text.contains("ready"));

    // get_architecture_map
    let map_resp: Value = serde_json::from_str(
        &server
            .handle_line(
                r#"{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"get_architecture_map","arguments":{}}}"#,
            )
            .unwrap(),
    )
    .unwrap();
    assert!(!map_resp["result"]["isError"].as_bool().unwrap_or(false));
    let map_text = map_resp["result"]["content"][0]["text"].as_str().unwrap();
    assert!(map_text.contains("ce-storage"));

    // find_symbol
    let sym_resp: Value = serde_json::from_str(
        &server
            .handle_line(
                r#"{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"find_symbol","arguments":{"name":"GraphStore","limit":5}}}"#,
            )
            .unwrap(),
    )
    .unwrap();
    assert!(!sym_resp["result"]["isError"].as_bool().unwrap_or(false));
    let sym_text = sym_resp["result"]["content"][0]["text"].as_str().unwrap();
    assert!(sym_text.contains("GraphStore"));

    // check_semantic_gates listOnly
    let gates_resp: Value = serde_json::from_str(
        &server
            .handle_line(
                r#"{"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"check_semantic_gates","arguments":{"listOnly":true}}}"#,
            )
            .unwrap(),
    )
    .unwrap();
    assert!(!gates_resp["result"]["isError"].as_bool().unwrap_or(false));
    let gates_text = gates_resp["result"]["content"][0]["text"].as_str().unwrap();
    assert!(gates_text.contains("SIG-"));

    // get_task_context
    let ctx_resp: Value = serde_json::from_str(
        &server
            .handle_line(
                r#"{"jsonrpc":"2.0","id":5,"method":"tools/call","params":{"name":"get_task_context","arguments":{"query":"GraphStore query cypher"}}}"#,
            )
            .unwrap(),
    )
    .unwrap();
    assert!(!ctx_resp["result"]["isError"].as_bool().unwrap_or(false));
    let ctx_text = ctx_resp["result"]["content"][0]["text"].as_str().unwrap();
    assert!(ctx_text.contains("GraphStore"));

    // All 11 architecture views in YAML and Mermaid must succeed and return non-empty, view-appropriate output
    for (view, expected_yaml_key) in [
        ("overview", "projects:"),
        ("c1", "systems:"),
        ("c2", "containers:"),
        ("c3", "components:"),
        ("layers", "tiers:"),
        ("domain", "bounded_contexts:"),
        ("bounded-context", "bounded_contexts:"),
        ("services", "containers:"),
        ("database", "databases:"),
        ("project-map", "modules:"),
        ("class-map", "classes:"),
    ] {
        let req_yaml = json!({
            "jsonrpc": "2.0",
            "id": 100,
            "method": "tools/call",
            "params": {
                "name": "get_architecture_map",
                "arguments": { "view": view, "format": "yaml" }
            }
        });
        let resp: Value =
            serde_json::from_str(&server.handle_line(&req_yaml.to_string()).unwrap()).unwrap();
        assert!(
            !resp["result"]["isError"].as_bool().unwrap_or(false),
            "view {view} (yaml) returned error: {resp}"
        );
        let text = resp["result"]["content"][0]["text"].as_str().unwrap();
        assert!(
            text.contains(expected_yaml_key),
            "view {view} (yaml) missing expected key '{expected_yaml_key}': {text}"
        );

        let req_mmd = json!({
            "jsonrpc": "2.0",
            "id": 101,
            "method": "tools/call",
            "params": {
                "name": "get_architecture_map",
                "arguments": { "view": view, "format": "mermaid" }
            }
        });
        let mmd_resp: Value =
            serde_json::from_str(&server.handle_line(&req_mmd.to_string()).unwrap()).unwrap();
        assert!(
            !mmd_resp["result"]["isError"].as_bool().unwrap_or(false),
            "view {view} (mermaid) returned error: {mmd_resp}"
        );
        let mmd_text = mmd_resp["result"]["content"][0]["text"].as_str().unwrap();
        assert!(
            mmd_text.starts_with("flowchart ") || mmd_text.starts_with("classDiagram"),
            "view {view} (mermaid) invalid header: {mmd_text}"
        );
    }
}

#[test]
fn gate_and_scan_descriptions_reflect_auto_refresh() {
    for profile in [McpToolProfile::Coding, McpToolProfile::Full] {
        let defs = tool_definitions_for_profile(profile);
        let scan_def = defs
            .iter()
            .find(|t| t.name == "scan_workspace")
            .expect("scan_workspace tool");
        assert!(
            !scan_def
                .description
                .to_ascii_lowercase()
                .contains("before checking gates"),
            "scan_workspace ({profile:?}) must not require manual scan before checking gates: {}",
            scan_def.description
        );

        let gate_def = defs
            .iter()
            .find(|t| t.name == "check_semantic_gates")
            .expect("check_semantic_gates tool");
        assert!(
            gate_def
                .description
                .to_ascii_lowercase()
                .contains("auto-refresh"),
            "check_semantic_gates ({profile:?}) should document auto-refresh: {}",
            gate_def.description
        );
    }
}

#[test]
fn watcher_filter_ignores_db_and_ignored_dirs_and_accepts_known_files() {
    use ce_parser_sdk::ce_uast::{NodeId, UastArena};
    use ce_parser_sdk::{FileParser, ParseContext, ParseResult, ParserId};
    use notify::event::{AccessKind, CreateKind, ModifyKind};
    use notify::{Event, EventKind};
    use std::path::PathBuf;

    struct DummyTsParser;
    impl FileParser for DummyTsParser {
        fn id(&self) -> ParserId {
            ParserId("ts")
        }
        fn extensions(&self) -> &'static [&'static str] {
            &["ts"]
        }
        fn parse_to_uast(&self, _ctx: &ParseContext<'_>) -> ParseResult<(UastArena, NodeId)> {
            unreachable!("stub parser only used for path filtering")
        }
    }

    let root = PathBuf::from(if cfg!(windows) {
        r"C:\repo"
    } else {
        "/repo"
    });
    let mut registry = ce_parser_sdk::ParserRegistry::new();
    registry.register_file_parser(DummyTsParser);

    // Access events never trigger rescan.
    let access_ev = Event {
        kind: EventKind::Access(AccessKind::Any),
        paths: vec![root.join("src").join("app.ts")],
        attrs: Default::default(),
    };
    assert!(!watcher::should_trigger_rescan(&access_ev, &root, &registry));

    // .ce/graph.db writes never self-trigger rescan.
    let db_ev = Event {
        kind: EventKind::Modify(ModifyKind::Any),
        paths: vec![root.join(".ce").join("graph.db-wal")],
        attrs: Default::default(),
    };
    assert!(!watcher::should_trigger_rescan(&db_ev, &root, &registry));

    // node_modules and .git are ignored even for .ts files.
    let nm_ev = Event {
        kind: EventKind::Create(CreateKind::File),
        paths: vec![root.join("node_modules").join("pkg").join("index.ts")],
        attrs: Default::default(),
    };
    assert!(!watcher::should_trigger_rescan(&nm_ev, &root, &registry));

    let git_ev = Event {
        kind: EventKind::Modify(ModifyKind::Any),
        paths: vec![root.join(".git").join("index.ts")],
        attrs: Default::default(),
    };
    assert!(!watcher::should_trigger_rescan(&git_ev, &root, &registry));

    // Non-indexed extensions are ignored.
    let txt_ev = Event {
        kind: EventKind::Modify(ModifyKind::Any),
        paths: vec![root.join("notes.txt")],
        attrs: Default::default(),
    };
    assert!(!watcher::should_trigger_rescan(&txt_ev, &root, &registry));

    // Parseable source file inside workspace triggers rescan.
    let src_ev = Event {
        kind: EventKind::Modify(ModifyKind::Any),
        paths: vec![root.join("src").join("app.ts")],
        attrs: Default::default(),
    };
    assert!(watcher::should_trigger_rescan(&src_ev, &root, &registry));
}
