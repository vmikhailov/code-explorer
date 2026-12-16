//! Wave 5 regression tests for `ce-server`:
//! - `mcp_config.rs`: JSONC preservation, refuse-to-wipe on broken JSON, atomic write, global config omits `${workspaceFolder}`
//! - `toon_yaml.rs`: heterogeneous rows rejected by `uniform_object_fields`, valid YAML quoting on `columns`/`&str`/`@Injectable`/numbers, sequence indent >= 4
//! - `handlers_extended.rs`: parameterized Cypher (injection safe), optional `project_name`, v2 `DECLARED_IN` & `DECLARES`
//! - `workspace.rs` & `dispatcher.rs`: `.codeexplorer` retired, standby `scan_workspace` / `manage_service_blueprint`, `${...}` rejection

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use ce_ontology::{NodeKind, RelationshipKind};
use ce_parser_sdk::ParserRegistry;
use ce_server::handlers_extended::check_structural_anomalies;
use ce_server::mcp_config::{ConfigScope, McpTarget, configure_mcp, generate_mcp_config};
use ce_server::toon_yaml::{
    OrderedValue, STANDBY_MESSAGE_YAML, parse_yaml_or_json, serialize_cypher_result_yaml,
    serialize_toon,
};
use ce_server::{
    CodeExplorerDispatcher, ContentBlock, ToolDispatcher, find_workspace_in_dir,
};
use ce_storage::{GraphStore, QueryResult};
use serde_json::{Value, json};

static COUNTER: AtomicU64 = AtomicU64::new(0);

struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn new(tag: &str) -> Self {
        let id = COUNTER.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "ce_w5_srv_{tag}_{}_{id}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).expect("create temp dir");
        Self { path }
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.path);
    }
}

#[test]
fn mcp_config_preserves_jsonc_siblings_and_refuses_to_wipe_corrupt_json() {
    let ws = TempDir::new("jsonc");
    let vscode_dir = ws.path.join(".vscode");
    std::fs::create_dir_all(&vscode_dir).expect("mkdir .vscode");
    let cfg_path = vscode_dir.join("mcp.json");

    // 1. Valid JSONC with line comments, block comments, trailing comma, and UTF-8 text.
    let jsonc = r#"{
  // User's existing MCP server (комментарий)
  "servers": {
    "github": {
      /* block comment */
      "command": "npx",
      "args": ["-y", "@modelcontextprotocol/server-github"],
    },
  },
}"#;
    std::fs::write(&cfg_path, jsonc).expect("write jsonc");

    let written = configure_mcp(McpTarget::VsCode, &ws.path, ConfigScope::Workspace, None)
        .expect("configure_mcp must parse JSONC without wiping siblings");
    assert_eq!(written, cfg_path);

    let parsed: Value = serde_json::from_str(
        &std::fs::read_to_string(&cfg_path).expect("read updated mcp.json"),
    )
    .expect("valid json");
    assert_eq!(parsed["servers"]["github"]["command"], "npx");
    assert_eq!(parsed["servers"]["codeexplorer"]["command"], "ce");

    // 2. Corrupt JSON must return Err and leave the user's file untouched!
    let corrupt = r#"{ "servers": { "github": { "command": "npx" "#;
    std::fs::write(&cfg_path, corrupt).expect("write corrupt");
    let err = configure_mcp(McpTarget::VsCode, &ws.path, ConfigScope::Workspace, None)
        .expect_err("must refuse to overwrite corrupt MCP config");
    assert!(err.contains("Refusing to overwrite"), "err={err}");
    assert_eq!(
        std::fs::read_to_string(&cfg_path).expect("read untouched file"),
        corrupt
    );
}

#[test]
fn mcp_config_global_only_targets_never_emit_workspace_folder_placeholder() {
    let ws = PathBuf::from("/tmp/sample-ws");
    for target in [McpTarget::Antigravity, McpTarget::Windsurf] {
        let cfg = generate_mcp_config(target, &ws, ConfigScope::Workspace, None);
        assert!(cfg.get("cwd").is_none(), "{target:?} must not emit cwd");
        assert!(cfg.get("env").is_none(), "{target:?} must not emit env");
    }
    let claude_ws = generate_mcp_config(McpTarget::ClaudeDesktop, &ws, ConfigScope::Workspace, None);
    assert!(
        claude_ws.get("env").is_none(),
        "ClaudeDesktop .mcp.json must not emit VS Code ${{workspaceFolder}}"
    );
}

#[test]
fn toon_yaml_handles_heterogeneous_rows_special_quoting_and_deep_sequence_indent() {
    // 1. Heterogeneous object array (row 1 adds a key / nested object) must NOT drop fields.
    let hetero = r#"[{"a":1},{"a":2,"extra":"kept","nested":{"k":"v"}}]"#;
    let toon = serialize_toon(hetero).expect("serialize_toon");
    assert!(toon.contains("extra: kept"), "heterogeneous row lost 'extra':\n{toon}");
    assert!(toon.contains("k: v"), "heterogeneous row lost nested object:\n{toon}");

    // 2. Cypher tabular YAML with `labels(n)[0]`, numeric strings, `&str`, `@Injectable` must be valid YAML.
    let mut rows = Vec::new();
    for i in 0..5 {
        rows.push(vec![
            json!(format!("&str_{i}")),
            json!("@Injectable"),
            json!("12345"),
        ]);
    }
    let qr = QueryResult {
        columns: vec![
            "n.name".to_owned(),
            "labels(n)[0]".to_owned(),
            "code".to_owned(),
        ],
        rows,
    };
    let yaml_out = serialize_cypher_result_yaml(&qr);
    let parsed_yaml: Value =
        serde_yaml::from_str(&yaml_out).unwrap_or_else(|e| panic!("invalid YAML:\n{yaml_out}\nerr={e}"));
    assert_eq!(parsed_yaml["columns"][1], "labels(n)[0]");
    assert_eq!(parsed_yaml["rows"][0][0], "&str_0");
    assert_eq!(parsed_yaml["rows"][0][1], "@Injectable");
    assert_eq!(parsed_yaml["rows"][0][2], "12345");

    // 3. Sequences indented at >= 4 spaces must not be dropped by `parse_yaml_or_json`.
    let nested_yaml = "root:\n  child:\n    - alpha\n    - beta\n";
    let ov = parse_yaml_or_json(nested_yaml);
    let arr = ov
        .get("root")
        .and_then(|r| r.get("child"))
        .and_then(OrderedValue::as_array)
        .expect("nested sequence at indent 4");
    assert_eq!(arr.len(), 2, "parsed={ov:?}");
    assert_eq!(arr[0].as_str(), Some("alpha"));
    assert_eq!(arr[1].as_str(), Some("beta"));
}

#[test]
fn check_structural_anomalies_is_injection_safe_supports_optional_project_and_v2_edges() {
    let store = GraphStore::open_in_memory().expect("in-memory store");
    let proj = NodeKind::Project.id();
    let file = NodeKind::File.id();
    let func = NodeKind::Function.id();
    let scope = NodeKind::Scope.id();
    let contains = RelationshipKind::Contains.id();
    let declared_in = RelationshipKind::DeclaredIn.id();
    let declares = RelationshipKind::Declares.id();

    let sql = format!(
        "INSERT INTO nodes (nid, id, kind, name, path, file_path, properties) VALUES
          (1, 'proj:app', {proj}, 'billing-api', 'billing', 'billing/Cargo.toml', jsonb('{{}}')),
          (2, 'file:svc', {file}, 'svc.rs', 'billing/src/svc.rs', 'billing/src/svc.rs', jsonb('{{}}')),
          (3, 'fn:god', {func}, 'MegaHandler', 'billing/src/svc.rs', 'billing/src/svc.rs', jsonb('{{\"start_line\":1,\"end_line\":450,\"is_test\":false}}')),
          (4, 'scope:catch', {scope}, 'catch', 'billing/src/svc.rs', 'billing/src/svc.rs', jsonb('{{\"scope_kind\":\"catch\",\"is_empty\":true,\"start_line\":42}}'));
         INSERT INTO edges (from_id, to_id, kind, properties) VALUES
          (1, 2, {contains}, jsonb('{{}}')),
          (3, 2, {declared_in}, jsonb('{{}}')),
          (3, 4, {declares}, jsonb('{{}}'));"
    );
    store.seed_test_sql(&sql).expect("seed anomalies graph");

    // 1. Optional project_name = None runs workspace-wide without error and finds v2 god_objects, empty_catches, dead_code.
    let res_all = check_structural_anomalies(&store, "all", None, 50);
    assert!(!res_all.is_error, "res_all={res_all:?}");
    let ContentBlock::Text { text } = &res_all.content[0];
    assert!(text.contains("MegaHandler"), "missing god_object/dead_code: {text}");
    assert!(text.contains("empty_catches"), "missing empty_catches: {text}");

    // 2. Injection payload in `projectName` must match 0 projects safely (never break Cypher or leak rows).
    let inj = check_structural_anomalies(&store, "all", Some(r"nope\' OR 1=1 //"), 50);
    assert!(!inj.is_error, "inj={inj:?}");
    let ContentBlock::Text { text: inj_text } = &inj.content[0];
    assert!(
        !inj_text.contains("MegaHandler"),
        "Cypher injection must not match unrelated project: {inj_text}"
    );
}

#[test]
fn dead_code_anomaly_excludes_ci_action_steps_module_init_and_triggered_entrypoints() {
    let store = GraphStore::open_in_memory().expect("in-memory store");
    let proj = NodeKind::Project.id();
    let file = NodeKind::File.id();
    let func = NodeKind::Function.id();
    let ep = NodeKind::EntryPoint.id();
    let contains = RelationshipKind::Contains.id();
    let declared_in = RelationshipKind::DeclaredIn.id();
    let triggers = RelationshipKind::Triggers.id();

    let sql = format!(
        "INSERT INTO nodes (nid, id, kind, name, path, file_path, properties) VALUES
          (1, 'proj:ci', {proj}, '.github', '.github', '.github', jsonb('{{}}')),
          (2, 'file:action', {file}, 'action.yml', '.github/actions/setup/action.yml', '.github/actions/setup/action.yml', jsonb('{{\"language\":\"ci_pipeline\"}}')),
          (3, 'fn:step', {func}, 'install_deps', '.github/actions/setup/action.yml', '.github/actions/setup/action.yml', jsonb('{{\"language\":\"ci_pipeline\",\"start_line\":12,\"is_test\":false}}')),
          (4, 'file:script', {file}, 'release.py', '.github/scripts/release.py', '.github/scripts/release.py', jsonb('{{\"language\":\"python\"}}')),
          (5, 'fn:init', {func}, '<module_init>', '.github/scripts/release.py', '.github/scripts/release.py', jsonb('{{\"language\":\"python\",\"start_line\":1,\"is_module_init\":true}}')),
          (6, 'fn:main', {func}, 'main', '.github/scripts/release.py', '.github/scripts/release.py', jsonb('{{\"language\":\"python\",\"start_line\":10}}')),
          (7, 'ep:main', {ep}, 'main', '.github/scripts/release.py', '.github/scripts/release.py', jsonb('{{}}')),
          (8, 'fn:dead', {func}, 'stale_helper', '.github/scripts/release.py', '.github/scripts/release.py', jsonb('{{\"language\":\"python\",\"start_line\":40}}'));
         INSERT INTO edges (from_id, to_id, kind, properties) VALUES
          (1, 2, {contains}, jsonb('{{}}')),
          (1, 4, {contains}, jsonb('{{}}')),
          (3, 2, {declared_in}, jsonb('{{}}')),
          (5, 4, {declared_in}, jsonb('{{}}')),
          (6, 4, {declared_in}, jsonb('{{}}')),
          (7, 6, {triggers}, jsonb('{{}}')),
          (8, 4, {declared_in}, jsonb('{{}}'));"
    );
    store.seed_test_sql(&sql).expect("seed ci dead_code graph");

    let res = check_structural_anomalies(&store, "dead_code", Some(".github"), 50);
    assert!(!res.is_error, "res={res:?}");
    let ContentBlock::Text { text } = &res.content[0];
    assert!(
        !text.contains("install_deps"),
        "GitHub action.yml step must not be flagged as dead_code:\n{text}"
    );
    assert!(
        !text.contains("<module_init>"),
        "<module_init> must not be flagged as dead_code:\n{text}"
    );
    assert!(
        !text.contains("symbol: main"),
        "EntryPoint-triggered main must not be flagged as dead_code:\n{text}"
    );
    assert!(
        text.contains("stale_helper"),
        "genuinely unreferenced Python helper must still be flagged as dead_code:\n{text}"
    );
}

#[test]
fn workspace_ignores_legacy_codeexplorer_and_standby_dispatcher_guards_scan_and_blueprint() {
    let legacy_ws = TempDir::new("legacy_only");
    let legacy_dir = legacy_ws.path.join(".codeexplorer");
    std::fs::create_dir_all(&legacy_dir).expect("mkdir .codeexplorer");
    std::fs::write(legacy_dir.join("graph.db"), b"placeholder").expect("write legacy db");
    assert!(
        find_workspace_in_dir(&legacy_ws.path).is_none(),
        "retired .codeexplorer/graph.db must be ignored"
    );

    let dispatcher = CodeExplorerDispatcher::new(None, None, Arc::new(ParserRegistry::new()));
    let scan_standby = dispatcher.call_tool("scan_workspace", &json!({}));
    assert!(!scan_standby.is_error);
    let ContentBlock::Text { text: scan_txt } = &scan_standby.content[0];
    assert_eq!(scan_txt, STANDBY_MESSAGE_YAML);

    let bp_standby =
        dispatcher.call_tool("manage_service_blueprint", &json!({ "action": "status" }));
    assert!(!bp_standby.is_error);
    let ContentBlock::Text { text: bp_txt } = &bp_standby.content[0];
    assert_eq!(bp_txt, STANDBY_MESSAGE_YAML);

    let bad_placeholder = dispatcher.call_tool(
        "get_taxonomy",
        &json!({ "workspacePath": "${workspaceFolder}" }),
    );
    assert!(bad_placeholder.is_error);
}
