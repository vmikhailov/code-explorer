//! Extended CLI commands delegating directly to `CodeExplorerDispatcher` so CLI and MCP
//! share a single implementation with 100% behavioral parity.

use ce_analysis::AnalysisService;
use ce_server::{CodeExplorerDispatcher, ToolDispatcher, resolve_workspace};
use ce_storage::GraphStore;
use serde_json::{Map, Value, json};
use std::io::IsTerminal;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use crate::cli::OutputFormat;

fn invoke_mcp_tool(
    tool_name: &str,
    args: Map<String, Value>,
    dir: Option<&Path>,
    db: Option<&Path>,
    format: OutputFormat,
    hint: Option<&str>,
) -> Result<ExitCode, String> {
    let resolved_db: Option<PathBuf> = db.map(Path::to_path_buf).or_else(|| {
        ce_storage::custom_ce_data_dir_override().map(|custom| {
            if custom.is_absolute() {
                custom.join(ce_storage::GRAPH_DB_FILE)
            } else {
                let base = dir
                    .map(Path::to_path_buf)
                    .or_else(|| std::env::current_dir().ok())
                    .unwrap_or_else(|| PathBuf::from("."));
                base.join(custom).join(ce_storage::GRAPH_DB_FILE)
            }
        })
    });
    let resolved_dir: Option<PathBuf> = dir.map(Path::to_path_buf).or_else(|| {
        if resolved_db.is_none() {
            std::env::current_dir().ok()
        } else {
            None
        }
    });
    let dispatcher = CodeExplorerDispatcher::new(
        resolved_dir,
        resolved_db,
        std::sync::Arc::new(ce_parser_sdk::ParserRegistry::new()),
    );
    let result = dispatcher.call_tool(tool_name, &Value::Object(args));
    let mut symbol_not_found = false;
    for block in &result.content {
        let ce_server::ContentBlock::Text { text } = block;
        if result.is_error {
            eprintln!("{text}");
        } else {
            if matches!(tool_name, "get_callers" | "analyze_code_impact")
                && let Ok(v) = serde_yaml::from_str::<Value>(text)
                && v.get("status").and_then(Value::as_str) == Some("symbol_not_found")
            {
                symbol_not_found = true;
            }
            let rendered =
                crate::human_fmt::format_mcp_payload(text, hint.unwrap_or(tool_name), format);
            crate::human_fmt::write_stdout_safe(&rendered)?;
        }
    }
    if result.is_error {
        Ok(ExitCode::FAILURE)
    } else if symbol_not_found {
        Ok(ExitCode::from(2))
    } else {
        Ok(ExitCode::SUCCESS)
    }
}

pub fn cmd_clusters(
    cluster: Option<&str>,
    hub_threshold: f64,
    format: OutputFormat,
    dir: Option<&Path>,
    db: Option<&Path>,
) -> Result<ExitCode, String> {
    let mut args = Map::new();
    if let Some(c) = cluster {
        args.insert("clusterName".into(), json!(c));
    }
    args.insert("hubThreshold".into(), json!(hub_threshold));
    invoke_mcp_tool("get_workspace_clusters", args, dir, db, format, None)
}

pub fn cmd_contracts(
    service: &str,
    direction: &str,
    entry_point: Option<&str>,
    max_depth: usize,
    format: OutputFormat,
    dir: Option<&Path>,
    db: Option<&Path>,
) -> Result<ExitCode, String> {
    let mut args = Map::new();
    args.insert("serviceName".into(), json!(service));
    args.insert("direction".into(), json!(direction));
    if let Some(ep) = entry_point {
        args.insert("entryPoint".into(), json!(ep));
    }
    args.insert("maxDepth".into(), json!(max_depth));
    invoke_mcp_tool("get_service_contracts", args, dir, db, format, None)
}

pub fn cmd_outline(
    path: &str,
    format: OutputFormat,
    dir: Option<&Path>,
    db: Option<&Path>,
) -> Result<ExitCode, String> {
    let mut args = Map::new();
    args.insert("filePath".into(), json!(path));
    invoke_mcp_tool("get_file_outline", args, dir, db, format, None)
}

pub fn cmd_snippets(
    ranges: &[String],
    nodes_yaml: Option<&str>,
    dir: Option<&Path>,
) -> Result<ExitCode, String> {
    let yaml_payload = if let Some(raw) = nodes_yaml {
        raw.to_owned()
    } else {
        let mut items = Vec::with_capacity(ranges.len());
        for spec in ranges {
            let (file_path, start, end) = parse_range_spec(spec)?;
            items.push(json!({
                "file_path": file_path,
                "start_line": start,
                "end_line": end
            }));
        }
        serde_yaml::to_string(&items).map_err(|e| format!("Failed to encode snippet specs: {e}"))?
    };
    let mut args = Map::new();
    args.insert("nodes".into(), json!(yaml_payload));
    invoke_mcp_tool("fetch_code_snippets", args, dir, None, OutputFormat::Text, None)
}

#[allow(clippy::too_many_arguments)]
pub fn cmd_callers(
    target: &str,
    method: Option<&str>,
    file: Option<&str>,
    project: Option<&str>,
    all: bool,
    include_tests: bool,
    format: OutputFormat,
    dir: Option<&Path>,
    db: Option<&Path>,
) -> Result<ExitCode, String> {
    let mut args = Map::new();
    args.insert("target".into(), json!(target));
    args.insert("includeTests".into(), json!(include_tests));
    if let Some(m) = method {
        args.insert("methodName".into(), json!(m));
    }
    if let Some(f) = file {
        args.insert("file".into(), json!(f));
    }
    if let Some(p) = project {
        args.insert("project".into(), json!(p));
    }
    if all {
        args.insert("all".into(), json!(true));
    }
    invoke_mcp_tool("get_callers", args, dir, db, format, None)
}

pub fn cmd_trace(
    start: &str,
    end: &str,
    max_depth: usize,
    format: OutputFormat,
    dir: Option<&Path>,
    db: Option<&Path>,
) -> Result<ExitCode, String> {
    let mut args = Map::new();
    args.insert("startFunction".into(), json!(start));
    args.insert("endFunction".into(), json!(end));
    args.insert("maxDepth".into(), json!(max_depth));
    invoke_mcp_tool("get_call_chain", args, dir, db, format, None)
}

#[allow(clippy::too_many_arguments)]
pub fn cmd_impact(
    symbol: &str,
    file: Option<&str>,
    project: Option<&str>,
    all: bool,
    format: OutputFormat,
    dir: Option<&Path>,
    db: Option<&Path>,
) -> Result<ExitCode, String> {
    let mut args = Map::new();
    args.insert("symbolName".into(), json!(symbol));
    if let Some(f) = file {
        args.insert("file".into(), json!(f));
    }
    if let Some(p) = project {
        args.insert("project".into(), json!(p));
    }
    if all {
        args.insert("all".into(), json!(true));
    }
    invoke_mcp_tool("analyze_code_impact", args, dir, db, format, None)
}

pub fn cmd_lineage(
    table: &str,
    format: OutputFormat,
    dir: Option<&Path>,
    db: Option<&Path>,
) -> Result<ExitCode, String> {
    let mut args = Map::new();
    args.insert("tableName".into(), json!(table));
    invoke_mcp_tool("inspect_data_lineage", args, dir, db, format, None)
}

#[allow(clippy::too_many_arguments)]
pub fn cmd_test(
    subcommand: Option<&str>,
    files: &[String],
    git: bool,
    git_base: Option<&str>,
    symbol: Option<&str>,
    max_depth: Option<usize>,
    project: Option<&str>,
    path_prefix: Option<&str>,
    coverage_status: Option<&str>,
    uncovered_only: bool,
    covered_only: bool,
    threshold: Option<f64>,
    limit: Option<usize>,
    format: &str,
    dir: Option<&Path>,
    db: Option<&Path>,
) -> Result<ExitCode, String> {
    let is_coverage = subcommand.is_some_and(|s| s.eq_ignore_ascii_case("coverage"))
        || uncovered_only
        || covered_only
        || threshold.is_some();
    if is_coverage {
        let out_fmt = if format.eq_ignore_ascii_case("json") {
            OutputFormat::Json
        } else if format.eq_ignore_ascii_case("yaml") || format.eq_ignore_ascii_case("yml") {
            OutputFormat::Yaml
        } else {
            OutputFormat::Text
        };
        return cmd_coverage(
            project,
            path_prefix,
            coverage_status,
            limit.unwrap_or(100),
            uncovered_only,
            covered_only,
            threshold,
            out_fmt,
            dir,
            db,
        );
    }

    let mut effective_files: Vec<String> = Vec::new();
    if let Some(sub) = subcommand
        && !sub.eq_ignore_ascii_case("impact")
    {
        for part in sub.split(',') {
            let trimmed = part.trim();
            if !trimmed.is_empty() {
                effective_files.push(trimmed.to_owned());
            }
        }
    }
    for entry in files {
        for part in entry.split(',') {
            let trimmed = part.trim();
            if !trimmed.is_empty() {
                effective_files.push(trimmed.to_owned());
            }
        }
    }
    if git || git_base.is_some() {
        let mut cmd = std::process::Command::new("git");
        if let Some(d) = dir {
            cmd.current_dir(d);
        }
        cmd.arg("diff").arg("--name-only");
        if let Some(base) = git_base {
            cmd.arg(base);
        } else {
            cmd.arg("HEAD");
        }
        if let Ok(output) = cmd.output()
            && output.status.success()
        {
            let stdout = String::from_utf8_lossy(&output.stdout);
            for line in stdout.lines() {
                let trimmed = line.trim();
                if !trimmed.is_empty() && !effective_files.iter().any(|f| f == trimmed) {
                    effective_files.push(trimmed.to_owned());
                }
            }
        }
    }

    let mut args = Map::new();
    if !effective_files.is_empty() {
        args.insert("filePaths".into(), json!(effective_files));
    }
    if let Some(s) = symbol {
        args.insert("symbolName".into(), json!(s));
    }
    if let Some(md) = max_depth {
        args.insert("maxDepth".into(), json!(md));
    }
    if let Some(p) = project {
        args.insert("projectName".into(), json!(p));
    }
    if let Some(pp) = path_prefix {
        args.insert("pathPrefix".into(), json!(pp));
    }
    if let Some(cs) = coverage_status {
        args.insert("coverageStatus".into(), json!(cs));
    }
    if let Some(l) = limit {
        args.insert("limit".into(), json!(l));
    }
    let out_fmt = if format.eq_ignore_ascii_case("json") {
        OutputFormat::Json
    } else if format.eq_ignore_ascii_case("yaml") || format.eq_ignore_ascii_case("yml") {
        OutputFormat::Yaml
    } else {
        OutputFormat::Text
    };
    invoke_mcp_tool("get_affected_tests", args, dir, db, out_fmt, None)
}

#[allow(clippy::too_many_arguments)]
pub fn cmd_coverage(
    project: Option<&str>,
    path_prefix: Option<&str>,
    status: Option<&str>,
    limit: usize,
    uncovered_only: bool,
    covered_only: bool,
    threshold: Option<f64>,
    format: OutputFormat,
    dir: Option<&Path>,
    db: Option<&Path>,
) -> Result<ExitCode, String> {
    let effective_status = if uncovered_only {
        Some("uncovered")
    } else if covered_only {
        Some("covered")
    } else {
        status
    };
    let paths = resolve_workspace(db, dir)?;
    let store = GraphStore::open_read_only(&paths.db_path)
        .map_err(|e| format!("Failed to open {}: {e}", paths.db_path.display()))?;
    let svc = AnalysisService::new(&store);
    let report = svc
        .static_test_coverage(project, path_prefix, effective_status, limit)
        .map_err(|e| e.to_string())?;
    crate::human_fmt::print_output(&report, format, None)?;

    if let Some(min_pct) = threshold
        && report.method_coverage_percentage < min_pct
    {
        eprintln!(
            "Coverage {:.1}% is below threshold {:.1}%.",
            report.method_coverage_percentage, min_pct
        );
        return Ok(ExitCode::FAILURE);
    }
    Ok(ExitCode::SUCCESS)
}

#[allow(clippy::too_many_arguments)]
pub fn cmd_domain(
    action: &str,
    target: Option<&str>,
    domain: Option<&str>,
    context: Option<&str>,
    display_name: Option<&str>,
    description: Option<&str>,
    icon: Option<&str>,
    color: Option<&str>,
    reassign_to: Option<&str>,
    format: OutputFormat,
    root: Option<&Path>,
    db: Option<&Path>,
) -> Result<ExitCode, String> {
    let ws_root = match root {
        Some(r) => r.to_path_buf(),
        None => resolve_workspace(db, None)
            .map(|p| p.root)
            .or_else(|_| std::env::current_dir().map_err(|e| e.to_string()))?,
    };
    match action.to_ascii_lowercase().as_str() {
        "list" | "ls" => {
            let cfg = ce_http_server::mutations::load_domains_config(&ws_root);
            crate::human_fmt::print_output(&cfg, format, None)?;
            Ok(ExitCode::SUCCESS)
        }
        "add" | "upsert" => {
            let name = target
                .or(domain)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| "Usage: ce domain add <name> [--display ...] [--desc ...]".to_owned())?;
            let payload = json!({
                "name": name,
                "displayName": display_name.unwrap_or(name),
                "description": description.unwrap_or(""),
                "icon": icon.unwrap_or(""),
                "color": color.unwrap_or("#6366f1"),
            });
            let res = ce_http_server::mutations::mutate_domains_config(
                &ws_root,
                "ADD_DOMAIN",
                &payload,
            )?;
            println!(
                "✓ {}",
                res.get("message").and_then(Value::as_str).unwrap_or("Domain saved.")
            );
            Ok(ExitCode::SUCCESS)
        }
        "remove" | "delete" | "rm" => {
            let name = target
                .or(domain)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| "Usage: ce domain remove <name> [--reassign <target>]".to_owned())?;
            if let Some(new_dom) = reassign_to.map(str::trim).filter(|s| !s.is_empty()) {
                let cfg = ce_http_server::mutations::load_domains_config(&ws_root);
                if let Some(overrides) = cfg.get("overrides").and_then(Value::as_object) {
                    let matching_svcs: Vec<String> = overrides
                        .iter()
                        .filter(|(_, v)| {
                            v.as_str()
                                .is_some_and(|d| d.eq_ignore_ascii_case(name))
                        })
                        .map(|(k, _)| k.clone())
                        .collect();
                    for svc in matching_svcs {
                        let _ = ce_http_server::mutations::mutate_domains_config(
                            &ws_root,
                            "SET_DOMAIN_OVERRIDE",
                            &json!({ "serviceName": svc, "domain": new_dom }),
                        )?;
                    }
                }
            }
            let res = ce_http_server::mutations::mutate_domains_config(
                &ws_root,
                "DELETE_DOMAIN",
                &json!({ "name": name }),
            )?;
            println!(
                "✓ {}",
                res.get("message").and_then(Value::as_str).unwrap_or("Domain removed.")
            );
            Ok(ExitCode::SUCCESS)
        }
        "assign" => {
            let svc = target
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| "Usage: ce domain assign <service> --domain <domain>".to_owned())?;
            let dom = domain
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| "Target --domain is required for 'assign'.".to_owned())?;
            let res = ce_http_server::mutations::mutate_domains_config(
                &ws_root,
                "SET_DOMAIN_OVERRIDE",
                &json!({
                    "serviceName": svc,
                    "domain": dom,
                    "boundedContext": context,
                }),
            )?;
            println!(
                "✓ {}",
                res.get("message")
                    .and_then(Value::as_str)
                    .unwrap_or("Service assigned.")
            );
            Ok(ExitCode::SUCCESS)
        }
        "unassign" => {
            let svc = target
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| "Usage: ce domain unassign <service>".to_owned())?;
            let res = ce_http_server::mutations::mutate_domains_config(
                &ws_root,
                "SET_DOMAIN_OVERRIDE",
                &json!({
                    "serviceName": svc,
                    "removeOverride": true,
                }),
            )?;
            println!(
                "✓ {}",
                res.get("message")
                    .and_then(Value::as_str)
                    .unwrap_or("Service unassigned.")
            );
            Ok(ExitCode::SUCCESS)
        }
        other => Err(format!(
            "Unknown domain action '{other}'. Expected: list, add, remove, assign, or unassign."
        )),
    }
}

pub fn cmd_status(
    format: OutputFormat,
    dir: Option<&Path>,
    db: Option<&Path>,
) -> Result<ExitCode, String> {
    let mut args = Map::new();
    args.insert("statusOnly".into(), json!(true));
    invoke_mcp_tool("get_taxonomy", args, dir, db, format, Some("status"))
}

pub fn cmd_clear(dir: Option<&Path>, db: Option<&Path>) -> Result<ExitCode, String> {
    match resolve_workspace(db, dir) {
        Ok(paths) => {
            if paths.db_path.exists() {
                std::fs::remove_file(&paths.db_path)
                    .map_err(|e| format!("Failed to remove {}: {e}", paths.db_path.display()))?;
                for suffix in ["-wal", "-shm"] {
                    let sidecar =
                        std::path::PathBuf::from(format!("{}{suffix}", paths.db_path.display()));
                    if sidecar.exists() {
                        let _ = std::fs::remove_file(sidecar);
                    }
                }
                println!("Cleared graph database: {}", paths.db_path.display());
            } else {
                println!("No graph database found at {}", paths.db_path.display());
            }
            Ok(ExitCode::SUCCESS)
        }
        Err(_) => {
            let target = if let Some(p) = db {
                p.to_path_buf()
            } else {
                let root = match dir {
                    Some(d) => d.to_path_buf(),
                    None => {
                        std::env::current_dir().map_err(|e| format!("Failed to read cwd: {e}"))?
                    }
                };
                ce_storage::resolve_ce_data_dir(&root).join(ce_storage::GRAPH_DB_FILE)
            };
            println!("No graph database found at {}", target.display());
            Ok(ExitCode::SUCCESS)
        }
    }
}

pub fn cmd_gate_list(
    workspace: Option<&Path>,
    category: Option<&str>,
    platform: Option<&str>,
    format: OutputFormat,
) -> Result<ExitCode, String> {
    let mut args = Map::new();
    args.insert("listOnly".into(), json!(true));
    if let Some(c) = category {
        args.insert("category".into(), json!(c));
    }
    if let Some(p) = platform {
        args.insert("platform".into(), json!(p));
    }
    invoke_mcp_tool("check_semantic_gates", args, workspace, None, format, None)
}

pub fn cmd_gate_anomalies(
    mode: &str,
    project: &str,
    limit: usize,
    format: OutputFormat,
    workspace: Option<&Path>,
    db: Option<&Path>,
) -> Result<ExitCode, String> {
    let mut args = Map::new();
    args.insert("anomalies".into(), json!(mode));
    args.insert("projectName".into(), json!(project));
    args.insert("limit".into(), json!(limit));
    invoke_mcp_tool("check_semantic_gates", args, workspace, db, format, None)
}

pub fn cmd_gate_ratchet(
    update: bool,
    gate: Option<&str>,
    workspace: Option<&Path>,
    db: Option<&Path>,
) -> Result<ExitCode, String> {
    let paths = resolve_workspace(db, workspace)?;
    if !update {
        println!("Dry-run: pass --update (-u) to write updated baselines in {}", paths.root.display());
        return Ok(ExitCode::SUCCESS);
    }
    let ctx = ce_http_server::routes::ServerContext {
        workspace_root: paths.root,
        db_path: Some(paths.db_path),
        version: env!("CARGO_PKG_VERSION").to_owned(),
        parsers: std::sync::Arc::new(ce_parser_sdk::ParserRegistry::new()),
    };
    let res = ce_http_server::mutations::ratchet_gates(&ctx, gate)?;
    let count = res
        .get("updatedGatesCount")
        .or_else(|| res.get("updatedCount"))
        .and_then(Value::as_u64)
        .unwrap_or(0);
    println!("Successfully ratcheted down and updated baselines for {count} gate(s).");
    Ok(ExitCode::SUCCESS)
}

#[allow(clippy::too_many_arguments)]
pub fn prepare_gate_workspace(
    workspace: Option<&Path>,
    db: Option<&Path>,
    gates_dir: Option<&Path>,
    platform: Option<&str>,
    init: bool,
    scan: bool,
    clear: bool,
    quiet_logs: bool,
) -> Result<(), String> {
    if !init && !scan && !clear {
        return Ok(());
    }

    let raw_target = match workspace {
        Some(w) => w.to_path_buf(),
        None => std::env::current_dir().map_err(|e| format!("Failed to read cwd: {e}"))?,
    };
    let target_dir = crate::workspace_init::clean_abs_path(&raw_target);

    let (ws_root, db_path) = if let Some(explicit_db) = db {
        let root = crate::workspace_init::find_nearest_workspace(&target_dir)
            .unwrap_or_else(|| target_dir.clone());
        (root, explicit_db.to_path_buf())
    } else if ce_storage::custom_ce_data_dir_override().is_some() {
        let ce_dir = ce_storage::resolve_ce_data_dir(&target_dir);
        std::fs::create_dir_all(&ce_dir).map_err(|e| {
            format!("Failed to create custom data directory '{}': {e}", ce_dir.display())
        })?;
        (target_dir.clone(), ce_dir.join(ce_storage::GRAPH_DB_FILE))
    } else if let Some(found) = crate::workspace_init::find_nearest_workspace(&target_dir) {
        let db_p = ce_storage::resolve_ce_data_dir(&found).join(ce_storage::GRAPH_DB_FILE);
        (found, db_p)
    } else if init {
        let ws_name = target_dir
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("workspace")
            .to_owned();
        let ws = crate::workspace_init::initialize_workspace(&target_dir, &ws_name)?;
        if !quiet_logs {
            eprintln!("Initialized new CodeExplorer workspace at '{}'", ws.root.display());
        }
        (ws.root, ws.db_path)
    } else {
        return Err(format!(
            "No CodeExplorer workspace (.ce) found in '{}'. Run 'ce init' first or pass '--init'.",
            target_dir.display()
        ));
    };

    if init {
        if !db_path.exists() {
            let ws_name = ws_root
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("workspace");
            ce_indexing::init_empty_workspace_db(&db_path, &ws_root, ws_name).map_err(|e| {
                format!("Failed to initialize database '{}': {e}", db_path.display())
            })?;
        }
        if gates_dir.is_none() {
            let gates_root = ce_storage::resolve_ce_data_dir(&ws_root).join("gates");
            let has_gate_files = gates_root.is_dir()
                && std::fs::read_dir(&gates_root)
                    .ok()
                    .into_iter()
                    .flatten()
                    .flatten()
                    .any(|e| {
                        e.path()
                            .extension()
                            .and_then(|x| x.to_str())
                            .is_some_and(|x| {
                                x.eq_ignore_ascii_case("yaml") || x.eq_ignore_ascii_case("yml")
                            })
                    });
            if !has_gate_files {
                ce_gates::init_starter_gates(&ws_root, platform, false)
                    .map_err(|e| format!("Failed to initialize starter gates: {e}"))?;
            }
        }
    }

    if clear && db_path.exists() {
        if let Err(e) = std::fs::remove_file(&db_path)
            && e.kind() != std::io::ErrorKind::NotFound
        {
            return Err(format!(
                "Failed to remove existing database '{}': {e}",
                db_path.display()
            ));
        }
        let _ = std::fs::remove_file(format!("{}-wal", db_path.display()));
        let _ = std::fs::remove_file(format!("{}-shm", db_path.display()));
    }

    if scan || clear {
        let mut v2_opts = if clear {
            ce_indexing::IndexOptions::from_workspace_settings(&ws_root, &db_path)
        } else {
            ce_indexing::IndexOptions::for_existing_db(&ws_root, &db_path)
        }
        .with_clear(clear);
        if !quiet_logs {
            v2_opts = v2_opts.with_progress(std::sync::Arc::new(|msg| {
                eprintln!("[{}] info: {msg}", crate::workspace_init::format_local_hms());
            }));
        }
        let sdk_registry = crate::platform_wiring::build_sdk_registry();
        let v2_semantics = ce_indexing::SemanticsRegistry::with_all_platforms();
        ce_indexing::IndexerV2::new(&sdk_registry, &v2_semantics)
            .scan(&v2_opts)
            .map_err(|e| format!("Gate pre-scan failed: {e}"))?;
    }

    Ok(())
}

#[derive(Copy, Clone)]
enum StatusColor {
    Green,
    Yellow,
    Red,
    Cyan,
}

#[cfg(windows)]
fn print_colored_status(text: &str, color: StatusColor, enabled: bool) {
    use std::io::Write;

    if !enabled {
        crate::human_fmt::write_stdout_raw_best_effort(text);
        return;
    }

    const STD_OUTPUT_HANDLE: u32 = (-11i32) as u32;
    const FOREGROUND_BLUE: u16 = 0x0001;
    const FOREGROUND_GREEN: u16 = 0x0002;
    const FOREGROUND_RED: u16 = 0x0004;
    const FOREGROUND_INTENSITY: u16 = 0x0008;

    #[repr(C)]
    #[derive(Default)]
    struct Coord {
        x: i16,
        y: i16,
    }
    #[repr(C)]
    #[derive(Default)]
    struct SmallRect {
        left: i16,
        top: i16,
        right: i16,
        bottom: i16,
    }
    #[repr(C)]
    #[derive(Default)]
    struct ConsoleScreenBufferInfo {
        size: Coord,
        cursor_pos: Coord,
        attributes: u16,
        window: SmallRect,
        max_window_size: Coord,
    }

    unsafe extern "system" {
        fn GetStdHandle(n_std_handle: u32) -> *mut std::ffi::c_void;
        fn GetConsoleScreenBufferInfo(
            h_console_output: *mut std::ffi::c_void,
            lp_console_screen_buffer_info: *mut ConsoleScreenBufferInfo,
        ) -> i32;
        fn SetConsoleTextAttribute(h_console_output: *mut std::ffi::c_void, w_attributes: u16)
            -> i32;
    }

    let fg = match color {
        StatusColor::Green => FOREGROUND_GREEN | FOREGROUND_INTENSITY,
        StatusColor::Yellow => FOREGROUND_RED | FOREGROUND_GREEN | FOREGROUND_INTENSITY,
        StatusColor::Red => FOREGROUND_RED | FOREGROUND_INTENSITY,
        StatusColor::Cyan => FOREGROUND_GREEN | FOREGROUND_BLUE | FOREGROUND_INTENSITY,
    };

    let mut out = std::io::stdout();
    let _ = out.flush();
    // SAFETY: Standard Win32 console attribute query/restore on stdout handle; preserves background bits.
    let applied = unsafe {
        let handle = GetStdHandle(STD_OUTPUT_HANDLE);
        let mut info = ConsoleScreenBufferInfo::default();
        if !handle.is_null()
            && handle as isize != -1
            && GetConsoleScreenBufferInfo(handle, &mut info) != 0
        {
            let bg = info.attributes & 0x00F0;
            SetConsoleTextAttribute(handle, bg | fg);
            let _ = out.write_all(text.as_bytes());
            let _ = out.flush();
            SetConsoleTextAttribute(handle, info.attributes);
            true
        } else {
            false
        }
    };
    if !applied {
        crate::human_fmt::write_stdout_raw_best_effort(text);
    }
}

#[cfg(not(windows))]
fn print_colored_status(text: &str, color: StatusColor, enabled: bool) {
    if !enabled {
        crate::human_fmt::write_stdout_raw_best_effort(text);
        return;
    }
    let code = match color {
        StatusColor::Green => "92",
        StatusColor::Yellow => "93",
        StatusColor::Red => "91",
        StatusColor::Cyan => "96",
    };
    // Reset foreground only (`39m`) so terminal background is never altered.
    crate::human_fmt::write_stdout_raw_best_effort(&format!("\x1b[{code}m{text}\x1b[39m"));
}

fn use_ansi_colors() -> bool {
    std::io::stdout().is_terminal() && std::env::var_os("NO_COLOR").is_none()
}

pub fn print_gate_report_table(report: &ce_gates::GateCheckReport) {
    struct GateTableRow<'a> {
        status: &'static str,
        color: StatusColor,
        id: &'a str,
        category: &'a str,
        platform: &'a str,
        scope: &'a str,
        viols: String,
        name: &'a str,
    }

    let color = use_ansi_colors();
    let rows: Vec<GateTableRow<'_>> = report
        .results
        .iter()
        .map(|r| {
            let (status, st_color) = if r.status.is_failed() {
                ("[FAIL]", StatusColor::Red)
            } else if !r.tolerated_violations.is_empty() && r.new_violations.is_empty() {
                ("[TOLERATED]", StatusColor::Yellow)
            } else {
                match r.status.badge() {
                    "WARN" => ("[WARN]", StatusColor::Yellow),
                    _ => ("[PASS]", StatusColor::Green),
                }
            };
            let viols = if !r.new_violations.is_empty() {
                format!("{} new", r.new_violations.len())
            } else if !r.tolerated_violations.is_empty() {
                format!("{} tol", r.tolerated_violations.len())
            } else {
                "0".to_owned()
            };
            GateTableRow {
                status,
                color: st_color,
                id: r.gate.id.as_str(),
                category: r.gate.category.as_str(),
                platform: r.gate.platform.as_str(),
                scope: r.gate.scope.as_str(),
                viols,
                name: r.gate.name.as_str(),
            }
        })
        .collect();

    let mut w_status = "STATUS".len();
    let mut w_id = "ID".len();
    let mut w_cat = "CATEGORY".len();
    let mut w_plat = "PLATFORM".len();
    let mut w_scope = "SCOPE".len();
    let mut w_viols = "VIOLATIONS".len();
    let mut w_name = "NAME".len();
    for row in &rows {
        w_status = w_status.max(row.status.len());
        w_id = w_id.max(row.id.len());
        w_cat = w_cat.max(row.category.len());
        w_plat = w_plat.max(row.platform.len());
        w_scope = w_scope.max(row.scope.len());
        w_viols = w_viols.max(row.viols.len());
        w_name = w_name.max(row.name.chars().count());
    }
    let rule_len = w_status + w_id + w_cat + w_plat + w_scope + w_viols + w_name + 12;

    crate::human_fmt::write_stdout_line_best_effort("\n--- Semantic Invariant Gates Evaluation ---\n");
    crate::human_fmt::write_stdout_line_best_effort(&format!(
        "{:<w_status$}  {:<w_id$}  {:<w_cat$}  {:<w_plat$}  {:<w_scope$}  {:<w_viols$}  NAME",
        "STATUS", "ID", "CATEGORY", "PLATFORM", "SCOPE", "VIOLATIONS"
    ));
    crate::human_fmt::write_stdout_line_best_effort(&"-".repeat(rule_len));
    for row in &rows {
        let padded_status = format!("{:<w_status$}  ", row.status);
        print_colored_status(&padded_status, row.color, color);
        crate::human_fmt::write_stdout_line_best_effort(&format!(
            "{:<w_id$}  {:<w_cat$}  {:<w_plat$}  {:<w_scope$}  {:<w_viols$}  {}",
            row.id, row.category, row.platform, row.scope, row.viols, row.name
        ));
    }
    crate::human_fmt::write_stdout_line_best_effort(&"-".repeat(rule_len));
    crate::human_fmt::write_stdout_line_best_effort(&format!(
        "Total: {} gates | Passed: {} | Warnings: {} | Failed: {} | Duration: {}ms\n",
        report.total_gates,
        report.passed_count,
        report.warning_count,
        report.failed_count,
        report.total_duration_ms
    ));
    if report.ratchet_opportunities > 0 {
        let msg = format!(
            "{} gate(s) have fewer violations than allowed by baseline.\n   Run 'ce gate ratchet --update' to lock down resolved technical debt.\n",
            report.ratchet_opportunities
        );
        print_colored_status(&msg, StatusColor::Cyan, color);
    }
    if report.is_success {
        print_colored_status(
            "All architectural semantic gates passed successfully.\n",
            StatusColor::Green,
            color,
        );
    } else {
        crate::human_fmt::write_stdout_line_best_effort(
            "Tip: Run 'ce gate details' to view failure details and remediation.",
        );
    }
}

pub fn print_gate_report_details(
    report: &ce_gates::GateCheckReport,
    include_tolerated: bool,
    offset: usize,
    limit: usize,
) {
    crate::human_fmt::write_stdout_line_best_effort("\n--- Semantic Invariant Gate Details ---\n");
    let mut printed_any = false;
    for r in &report.results {
        let has_new = !r.new_violations.is_empty();
        let has_tol = include_tolerated && !r.tolerated_violations.is_empty();
        if !r.status.is_failed() && !has_new && !has_tol && r.error_message.is_none() {
            continue;
        }
        printed_any = true;
        print_single_gate_details_inner(r, include_tolerated, offset, limit);
    }
    if !printed_any {
        crate::human_fmt::write_stdout_line_best_effort("No gate violations found.");
    }
}

pub fn print_single_gate_summary(res: &ce_gates::GateCheckResult) {
    let color = use_ansi_colors();
    let (badge, status_color) = if res.status.is_failed() {
        ("[FAIL]", StatusColor::Red)
    } else if res.status == ce_gates::GateCheckStatus::Warning {
        ("[WARN]", StatusColor::Yellow)
    } else if !res.tolerated_violations.is_empty() {
        ("[TOLERATED]", StatusColor::Yellow)
    } else {
        ("[PASS]", StatusColor::Green)
    };
    print_colored_status(badge, status_color, color);
    crate::human_fmt::write_stdout_line_best_effort(&format!(
        " {} [{}/{}] - {} ({}ms)",
        res.gate.id,
        res.gate.category.as_str(),
        res.gate.platform,
        res.gate.name,
        res.duration_ms
    ));
    crate::human_fmt::write_stdout_line_best_effort(&format!(
        "  Violations: {} new | {} tolerated | baseline: {}",
        res.new_violations.len(),
        res.tolerated_violations.len(),
        res.baseline_count
    ));
    if !res.new_violations.is_empty() || res.status.is_failed() {
        crate::human_fmt::write_stdout_line_best_effort(&format!(
            "Tip: Run 'ce gate details -g {}' to view violation details and remediation.",
            res.gate.id
        ));
    }
}

pub fn print_single_gate_details(
    res: &ce_gates::GateCheckResult,
    include_tolerated: bool,
    offset: usize,
    limit: usize,
) {
    crate::human_fmt::write_stdout_line_best_effort("\n--- Semantic Invariant Gate Details ---\n");
    print_single_gate_details_inner(res, include_tolerated, offset, limit);
}

fn print_single_gate_details_inner(
    res: &ce_gates::GateCheckResult,
    include_tolerated: bool,
    offset: usize,
    limit: usize,
) {
    let color = use_ansi_colors();
    let (badge, status_color) = if res.status.is_failed() {
        ("[FAIL]", StatusColor::Red)
    } else if res.status == ce_gates::GateCheckStatus::Warning {
        ("[WARN]", StatusColor::Yellow)
    } else if !res.tolerated_violations.is_empty() {
        ("[TOLERATED]", StatusColor::Yellow)
    } else {
        ("[PASS]", StatusColor::Green)
    };
    print_colored_status(badge, status_color, color);
    crate::human_fmt::write_stdout_line_best_effort(&format!(
        " {} [{}/{}] - {} ({}ms)",
        res.gate.id,
        res.gate.category.as_str(),
        res.gate.platform,
        res.gate.name,
        res.duration_ms
    ));
    if let Some(ref desc) = res.gate.description {
        crate::human_fmt::write_stdout_line_best_effort(&format!("  Rule: {desc}"));
    }
    if let Some(ref rem) = res.gate.remediation {
        crate::human_fmt::write_stdout_line_best_effort(&format!("  Remediation: {rem}"));
    }
    if let Some(ref err) = res.error_message {
        crate::human_fmt::write_stdout_line_best_effort(&format!("  Error: {err}"));
    }
    crate::human_fmt::write_stdout_line_best_effort(&format!(
        "  Violations ({} new, {} tolerated, baseline: {})",
        res.new_violations.len(),
        res.tolerated_violations.len(),
        res.baseline_count
    ));
    for v in res.new_violations.iter().skip(offset).take(limit) {
        let sym = v.symbol.as_deref().unwrap_or("");
        let tgt = v.target.as_deref().unwrap_or("");
        let msg = v.message.as_deref().unwrap_or("");
        if tgt.is_empty() {
            crate::human_fmt::write_stdout_line_best_effort(&format!(
                "  - {} ({sym}): {msg}",
                v.location()
            ));
        } else {
            crate::human_fmt::write_stdout_line_best_effort(&format!(
                "  - {} ({sym} -> {tgt}): {msg}",
                v.location()
            ));
        }
    }
    if include_tolerated {
        for v in res.tolerated_violations.iter().skip(offset).take(limit) {
            let sym = v.symbol.as_deref().unwrap_or("");
            let tgt = v.target.as_deref().unwrap_or("");
            let msg = v.message.as_deref().unwrap_or("");
            if tgt.is_empty() {
                crate::human_fmt::write_stdout_line_best_effort(&format!(
                    "  ~ [tol] {} ({sym}): {msg}",
                    v.location()
                ));
            } else {
                crate::human_fmt::write_stdout_line_best_effort(&format!(
                    "  ~ [tol] {} ({sym} -> {tgt}): {msg}",
                    v.location()
                ));
            }
        }
    }
}

pub fn print_gate_report_markdown(report: &ce_gates::GateCheckReport) {
    let mut buf = String::from(
        "| Status | ID | Category | Platform | Scope | Violations | Name |\n|---|---|---|---|---|---|---|\n",
    );
    for r in &report.results {
        let viols = if !r.new_violations.is_empty() {
            format!("{} new", r.new_violations.len())
        } else if !r.tolerated_violations.is_empty() {
            format!("{} tol", r.tolerated_violations.len())
        } else {
            "0".to_owned()
        };
        buf.push_str(&format!(
            "| {} | {} | {} | {} | {} | {} | {} |\n",
            r.status.badge(),
            r.gate.id,
            r.gate.category.as_str(),
            r.gate.platform,
            r.gate.scope.as_str(),
            viols,
            r.gate.name
        ));
    }
    crate::human_fmt::write_stdout_raw_best_effort(&buf);
}

pub fn print_gate_report_github(report: &ce_gates::GateCheckReport) {
    let mut buf = String::new();
    for r in &report.results {
        let level = if r.status.is_failed() { "error" } else { "warning" };
        for v in &r.new_violations {
            let msg = v.message.as_deref().unwrap_or("");
            let full_msg = match v.symbol.as_deref().filter(|s| !s.is_empty()) {
                Some(sym) => format!("{sym}: {msg}"),
                None => msg.to_owned(),
            };
            buf.push_str(&format!(
                "::{level} file={},line={},col={},title={}::{full_msg}\n",
                v.file.as_deref().unwrap_or(""),
                v.line.max(1),
                v.column.max(1),
                r.gate.id,
            ));
        }
    }
    crate::human_fmt::write_stdout_raw_best_effort(&buf);
}

pub fn print_gate_report_sarif(report: &ce_gates::GateCheckReport) -> Result<(), String> {
    let mut rules = Vec::new();
    let mut results = Vec::new();
    for r in &report.results {
        rules.push(json!({
            "id": r.gate.id,
            "name": r.gate.name,
            "shortDescription": { "text": r.gate.name },
            "fullDescription": { "text": r.gate.description.as_deref().unwrap_or(&r.gate.name) },
            "defaultConfiguration": {
                "level": if r.status.is_failed() { "error" } else { "warning" }
            }
        }));
        for v in &r.new_violations {
            results.push(json!({
                "ruleId": r.gate.id,
                "level": if r.status.is_failed() { "error" } else { "warning" },
                "message": { "text": v.message },
                "partialFingerprints": {
                    "codeExplorerViolationHash/v1": v.fingerprint
                },
                "locations": [{
                    "physicalLocation": {
                        "artifactLocation": { "uri": v.file.as_deref().unwrap_or("") },
                        "region": {
                            "startLine": v.line.max(1),
                            "startColumn": v.column.max(1)
                        }
                    }
                }]
            }));
        }
    }
    let sarif = json!({
        "version": "2.1.0",
        "$schema": "https://json.schemastore.org/sarif-2.1.0.json",
        "runs": [{
            "tool": {
                "driver": {
                    "name": "CodeExplorer",
                    "version": env!("CARGO_PKG_VERSION"),
                    "rules": rules
                }
            },
            "results": results
        }]
    });
    let text = serde_json::to_string_pretty(&sarif).map_err(|e| e.to_string())?;
    crate::human_fmt::write_stdout_safe(&text)?;
    Ok(())
}

fn parse_range_spec(spec: &str) -> Result<(String, usize, usize), String> {
    let (file, range) = spec
        .rsplit_once(':')
        .ok_or_else(|| format!("Invalid snippet range '{spec}' (expected file:start-end)"))?;
    let (start_s, end_s) = range
        .split_once('-')
        .unwrap_or((range, range));
    let start: usize = start_s
        .parse()
        .map_err(|_| format!("Invalid start line in '{spec}'"))?;
    let end: usize = end_s
        .parse()
        .map_err(|_| format!("Invalid end line in '{spec}'"))?;
    Ok((file.to_owned(), start, end))
}
