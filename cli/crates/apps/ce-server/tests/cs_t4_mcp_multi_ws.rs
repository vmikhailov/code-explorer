//! Ported from `McpMultiWorkspaceResolutionTests.cs` (4) + `McpConfigurationTests.cs` (4).

use ce_ontology::NodeKind;
use ce_parser_sdk::ParserRegistry;
use ce_server::mcp_config::{
    ConfigScope, McpTarget, configure_mcp, generate_mcp_config, get_config_path,
    resolve_mcp_command, user_home_dir,
};
use ce_server::{
    CodeExplorerDispatcher, ContentBlock, McpServer, ToolDispatcher, resolve_explicit_only,
};
use ce_storage::{CE_DIR, GRAPH_DB_FILE, GraphStore, IndexedGraphWriter, IndexedNodeRecord};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

static NEXT_ID: AtomicU64 = AtomicU64::new(1);
static ENV_LOCK: Mutex<()> = Mutex::new(());

struct TempRoot {
    dir: PathBuf,
}

impl TempRoot {
    fn new(tag: &str) -> Self {
        let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("ce_srv_t4_{tag}_{}_{}", std::process::id(), id));
        std::fs::create_dir_all(&dir).expect("create temp dir");
        Self { dir }
    }

    fn path(&self) -> &Path {
        &self.dir
    }

    fn create_indexed_dir(&self, name: &str) -> PathBuf {
        let ws = self.dir.join(name);
        let ce_dir = ws.join(CE_DIR);
        std::fs::create_dir_all(&ce_dir).expect("create .ce dir");
        std::fs::write(ce_dir.join(GRAPH_DB_FILE), b"").expect("create graph.db placeholder");
        ws
    }

    fn create_seeded_workspace(&self, name: &str, class_name: &str) -> PathBuf {
        let ws = self.dir.join(name);
        let db_path = ws.join(CE_DIR).join(GRAPH_DB_FILE);
        let node_id = format!("urn:ce:type:{name}:{class_name}");
        let rel_path = format!("src/{class_name}.cs");
        let nodes = vec![IndexedNodeRecord {
            nid: 1,
            id: &node_id,
            kind: NodeKind::Type,
            name: class_name,
            path: Some(&rel_path),
            file_path: Some(&rel_path),
            properties_json: r#"{"kind":"Class","start_line":1,"end_line":10}"#.to_owned(),
        }];
        IndexedGraphWriter::write_atomic(&db_path, &ws, &nodes, &[], &[], &[], false)
            .expect("seed workspace graph.db");
        ws
    }
}

impl Drop for TempRoot {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

struct CwdAndEnvGuard {
    prev_cwd: PathBuf,
    prev_ws_env: Option<std::ffi::OsString>,
    prev_ce_env: Option<std::ffi::OsString>,
}

impl CwdAndEnvGuard {
    fn capture() -> Self {
        Self {
            prev_cwd: std::env::current_dir().expect("capture cwd"),
            prev_ws_env: std::env::var_os("WORKSPACE_ROOT"),
            prev_ce_env: std::env::var_os("CE_WORKSPACE"),
        }
    }
}

impl Drop for CwdAndEnvGuard {
    fn drop(&mut self) {
        let _ = std::env::set_current_dir(&self.prev_cwd);
        unsafe {
            match &self.prev_ws_env {
                Some(v) => std::env::set_var("WORKSPACE_ROOT", v),
                None => std::env::remove_var("WORKSPACE_ROOT"),
            }
            match &self.prev_ce_env {
                Some(v) => std::env::set_var("CE_WORKSPACE", v),
                None => std::env::remove_var("CE_WORKSPACE"),
            }
        }
    }
}

fn encode_colon_in_file_uri(path: &Path) -> String {
    let raw = path.to_string_lossy().replace('\\', "/");
    let trimmed = raw.trim_start_matches('/');
    let uri = format!("file:///{trimmed}");
    if let Some(after_scheme) = uri.strip_prefix("file:///")
        && let Some(pos) = after_scheme.find(':')
    {
        return format!(
            "file:///{}%3A{}",
            &after_scheme[..pos],
            &after_scheme[pos + 1..]
        );
    }
    uri
}

fn extract_text(res: &ce_server::CallToolResult) -> String {
    res.content
        .iter()
        .map(|ContentBlock::Text { text }| text.as_str())
        .collect::<Vec<_>>()
        .join("\n")
}

// =========================================================================
// McpMultiWorkspaceResolutionTests.cs (4)
// =========================================================================

#[test]
fn workspace_locator_find_explicit_only_ignores_cwd_and_unexpanded_placeholders() {
    let _lock = ENV_LOCK.lock().expect("lock env");
    let _guard = CwdAndEnvGuard::capture();
    let root = TempRoot::new("explicit_only");
    let cwd_ws = root.create_indexed_dir("cwd-ws");
    let explicit_ws = root.create_indexed_dir("explicit-ws");

    std::env::set_current_dir(&cwd_ws).expect("set cwd");
    unsafe {
        std::env::remove_var("WORKSPACE_ROOT");
        std::env::remove_var("CE_WORKSPACE");
    }

    // Without explicit path or env var, resolve_explicit_only must NOT fall back to CWD.
    assert!(resolve_explicit_only(None).is_none());

    // Unexpanded IDE placeholder '${workspaceFolder}' must also be ignored.
    unsafe {
        std::env::set_var("WORKSPACE_ROOT", "${workspaceFolder}");
    }
    assert!(resolve_explicit_only(None).is_none());
    assert!(resolve_explicit_only(Some(Path::new("${workspaceFolder}"))).is_none());

    // Real WORKSPACE_ROOT env var resolves cleanly.
    unsafe {
        std::env::set_var("WORKSPACE_ROOT", &explicit_ws);
    }
    let from_env = resolve_explicit_only(None).expect("resolve from WORKSPACE_ROOT");
    assert_eq!(
        std::fs::canonicalize(&from_env.root).expect("canon env"),
        std::fs::canonicalize(&explicit_ws).expect("canon explicit")
    );

    // Explicit argument takes precedence over WORKSPACE_ROOT.
    let from_arg = resolve_explicit_only(Some(&cwd_ws)).expect("resolve from explicit arg");
    assert_eq!(
        std::fs::canonicalize(&from_arg.root).expect("canon arg"),
        std::fs::canonicalize(&cwd_ws).expect("canon cwd")
    );
}

#[test]
fn global_mcp_adapters_omit_hardcoded_workspace_root_and_cwd() {
    let root = TempRoot::new("global_adapters");
    let sample_ws = root.path().join("sample-project");

    let ag_global = generate_mcp_config(McpTarget::Antigravity, &sample_ws, ConfigScope::Global, None);
    assert!(ag_global.get("cwd").is_none());
    assert!(ag_global.get("env").is_none());

    let ag_ws = generate_mcp_config(
        McpTarget::Antigravity,
        &sample_ws,
        ConfigScope::Workspace,
        None,
    );
    // Antigravity always uses a global mcp_config.json, so it must never emit `${workspaceFolder}`.
    assert!(ag_ws.get("cwd").is_none());
    assert!(ag_ws.get("env").is_none());

    let cursor_global = generate_mcp_config(McpTarget::Cursor, &sample_ws, ConfigScope::Global, None);
    assert!(cursor_global.get("cwd").is_none());
    assert!(cursor_global.get("env").is_none());

    let claude_global =
        generate_mcp_config(McpTarget::ClaudeDesktop, &sample_ws, ConfigScope::Global, None);
    assert!(claude_global.get("cwd").is_none());
    assert!(claude_global.get("env").is_none());
    assert!(!claude_global["args"].to_string().contains("--root"));
}

#[test]
fn mcp_dispatcher_standby_mode_resolves_client_root_and_switches_workspaces() {
    let root = TempRoot::new("standby_switch");
    let ws_alpha = root.create_seeded_workspace("ws-alpha", "AlphaController");
    let ws_beta = root.create_seeded_workspace("ws-beta", "BetaService");
    let unindexed_dir = root.path().join("unindexed-ws");
    std::fs::create_dir_all(&unindexed_dir).expect("create unindexed dir");

    let dispatcher = CodeExplorerDispatcher::new(None, None, Arc::new(ParserRegistry::new()));

    // 1. Pure Standby Mode (no client roots, no workspacePath) -> returns standby message.
    dispatcher.set_client_roots(Vec::new());
    let standby_res = dispatcher.call_tool("find_symbol", &json!({ "name": "AlphaController" }));
    assert!(!standby_res.is_error);
    assert!(extract_text(&standby_res).contains("status: standby"));

    // 2. Single client root with URL-encoded Windows drive colon (file:///c%3A/...) -> auto-resolves Alpha.
    let encoded_alpha_uri = encode_colon_in_file_uri(&ws_alpha);
    dispatcher.set_client_roots(vec![encoded_alpha_uri]);
    let alpha_from_root =
        dispatcher.call_tool("find_symbol", &json!({ "name": "AlphaController" }));
    assert!(!alpha_from_root.is_error);
    assert!(extract_text(&alpha_from_root).contains("AlphaController"));

    // 3. Explicit workspacePath overrides client root on the same global handler -> switches to Beta.
    let beta_explicit = dispatcher.call_tool(
        "find_symbol",
        &json!({ "name": "BetaService", "workspacePath": ws_beta }),
    );
    assert!(!beta_explicit.is_error);
    assert!(extract_text(&beta_explicit).contains("BetaService"));

    // Ensure Beta symbols do not leak into Alpha when workspacePath is omitted (Alpha root is active).
    let beta_on_alpha_root = dispatcher.call_tool("find_symbol", &json!({ "name": "BetaService" }));
    let beta_text = extract_text(&beta_on_alpha_root);
    assert!(
        !beta_text.contains("urn:ce:type:ws-beta:BetaService") && !beta_text.contains("src/BetaService.cs"),
        "BetaService from ws-beta must not be returned while Alpha root is active; got: {beta_text}"
    );

    // 4. Multiple indexed client roots without explicit workspacePath -> clear disambiguation error.
    let server = McpServer::new(dispatcher.clone());
    let init_req = json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "initialize",
        "params": {
            "roots": [
                { "uri": encode_colon_in_file_uri(&ws_alpha) },
                { "uri": encode_colon_in_file_uri(&ws_beta) }
            ]
        }
    });
    let _ = server.handle_line(&init_req.to_string());
    let ambiguous_res = dispatcher.call_tool("find_symbol", &json!({ "name": "AlphaController" }));
    assert!(ambiguous_res.is_error);
    assert!(extract_text(&ambiguous_res).contains("Multiple indexed CodeExplorer workspaces"));

    // Passing explicit workspacePath disambiguates cleanly even when multiple roots are open.
    let disambiguated_res = dispatcher.call_tool(
        "find_symbol",
        &json!({ "name": "AlphaController", "workspacePath": ws_alpha }),
    );
    assert!(!disambiguated_res.is_error);
    assert!(extract_text(&disambiguated_res).contains("AlphaController"));

    // 5. Explicit unindexed workspacePath -> clear error rather than silently returning another workspace's data.
    let unindexed_res = dispatcher.call_tool(
        "find_symbol",
        &json!({ "name": "AlphaController", "workspacePath": unindexed_dir }),
    );
    assert!(unindexed_res.is_error);
    assert!(extract_text(&unindexed_res).contains("No indexed CodeExplorer workspace"));
}

#[test]
fn mcp_dispatcher_standby_mode_remembers_sticky_workspace_across_calls() {
    let root = TempRoot::new("standby_sticky");
    let ws_alpha = root.create_seeded_workspace("ws-sticky-alpha", "AlphaController");
    let ws_beta = root.create_seeded_workspace("ws-sticky-beta", "BetaService");
    let unindexed_dir = root.path().join("unindexed-sticky-ws");
    std::fs::create_dir_all(&unindexed_dir).expect("create unindexed dir");

    let dispatcher = CodeExplorerDispatcher::new(None, None, Arc::new(ParserRegistry::new()));
    dispatcher.set_client_roots(Vec::new());

    // 1. Before any workspacePath is provided, empty client roots stay in standby.
    let initial_standby = dispatcher.call_tool("find_symbol", &json!({ "name": "AlphaController" }));
    assert!(extract_text(&initial_standby).contains("status: standby"));

    // 2. Passing workspacePath once binds it for subsequent calls in the same session.
    let explicit_alpha = dispatcher.call_tool(
        "find_symbol",
        &json!({ "name": "AlphaController", "workspacePath": ws_alpha }),
    );
    assert!(!explicit_alpha.is_error);
    assert!(extract_text(&explicit_alpha).contains("AlphaController"));

    let sticky_alpha = dispatcher.call_tool("find_symbol", &json!({ "name": "AlphaController" }));
    assert!(!sticky_alpha.is_error);
    assert!(extract_text(&sticky_alpha).contains("AlphaController"));

    // 3. Invalid/unindexed workspacePath fails cleanly without overwriting sticky workspace.
    let unindexed_attempt = dispatcher.call_tool(
        "find_symbol",
        &json!({ "name": "AlphaController", "workspacePath": unindexed_dir }),
    );
    assert!(unindexed_attempt.is_error);

    let still_alpha = dispatcher.call_tool("find_symbol", &json!({ "name": "AlphaController" }));
    assert!(!still_alpha.is_error);
    assert!(extract_text(&still_alpha).contains("AlphaController"));

    // 4. Passing another indexed workspacePath switches sticky binding to the new workspace.
    let explicit_beta = dispatcher.call_tool(
        "find_symbol",
        &json!({ "name": "BetaService", "workspacePath": ws_beta }),
    );
    assert!(!explicit_beta.is_error);
    assert!(extract_text(&explicit_beta).contains("BetaService"));

    let sticky_beta = dispatcher.call_tool("find_symbol", &json!({ "name": "BetaService" }));
    assert!(!sticky_beta.is_error);
    assert!(extract_text(&sticky_beta).contains("BetaService"));

    // Verify GraphStore opened clean read-only store without mutating DB files.
    let store = GraphStore::open_read_only(ws_beta.join(CE_DIR).join(GRAPH_DB_FILE)).expect("open beta");
    assert_eq!(store.get_graph_counts().expect("counts").0, 1);
}

// =========================================================================
// McpConfigurationTests.cs (4)
// =========================================================================

#[test]
fn cursor_adapter_global_path_uses_dot_cursor_in_user_profile_across_all_platforms() {
    let expected = user_home_dir().join(".cursor").join("mcp.json");
    let actual = get_config_path(
        McpTarget::Cursor,
        Path::new("C:\\workspace"),
        ConfigScope::Global,
    );
    assert_eq!(actual, expected);
}

#[test]
fn vscode_adapter_uses_servers_section_key_and_supports_global_scope() {
    assert!(McpTarget::VsCode.supports_global_scope());
    assert_eq!(McpTarget::VsCode.servers_section_key(), "servers");

    let ws_config = generate_mcp_config(
        McpTarget::VsCode,
        Path::new("C:\\workspace"),
        ConfigScope::Workspace,
        None,
    );
    assert_eq!(ws_config["type"], "stdio");
    assert_eq!(ws_config["command"], "ce");
    assert_eq!(ws_config["cwd"], "${workspaceFolder}");
}

#[test]
fn mcp_command_resolver_respects_explicit_command_path_and_workspace_portability() {
    assert_eq!(
        resolve_mcp_command(ConfigScope::Global, Some("  /opt/ce/ce  ")),
        "/opt/ce/ce"
    );
    assert_eq!(resolve_mcp_command(ConfigScope::Workspace, None), "ce");
}

#[test]
fn configure_command_handler_command_path_option_writes_custom_executable_path() {
    let root = TempRoot::new("mcp_cfg");
    let custom_bin = root.path().join("bin").join("ce");
    let custom_bin_str = custom_bin.to_string_lossy().into_owned();

    let written_path = configure_mcp(
        McpTarget::Cursor,
        root.path(),
        ConfigScope::Workspace,
        Some(&custom_bin_str),
    )
    .expect("configure cursor workspace mcp");

    let expected_path = root.path().join(".cursor").join("mcp.json");
    assert_eq!(written_path, expected_path);
    assert!(written_path.is_file());

    let parsed: Value =
        serde_json::from_str(&std::fs::read_to_string(&written_path).expect("read written json"))
            .expect("parse written json");
    assert_eq!(parsed["mcpServers"]["codeexplorer"]["command"], custom_bin_str);
}
