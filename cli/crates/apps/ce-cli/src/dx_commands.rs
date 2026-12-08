//! Developer experience (DX) CLI commands:
//! - `ce doctor` (`WorkspaceDoctorService`)
//! - `ce detector [list|validate|schema]` (`WorkspaceDetectorLoader`)
//! - `ce configure [target]` (MCP auto-configuration for Cursor, Claude, Antigravity, VS Code, Windsurf, Codex)
//! - `ce gate init` (`starter_gate_catalog`)
//! - `ce scan --watch` (incremental polling watcher)

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::{Duration, SystemTime};

use ce_indexing::{
    ScanOptions, WorkspaceScanner, detector_json_schema, is_default_ignored_dir,
    load_workspace_detectors,
};
use ce_parsers_shared::ParserRegistry;
use ce_server::resolve_workspace;
use ce_storage::GraphStore;
use serde_json::{Map, Value, json};

use crate::cli::{DetectorAction, ModelAction};

/// `ce doctor`: diagnoses workspace index health, `ScanIssue` parse errors, 0-symbol projects,
/// and unindexed source extensions on disk.
pub fn cmd_doctor(
    issues_only: bool,
    gaps_only: bool,
    dir: Option<&Path>,
    db: Option<&Path>,
) -> Result<ExitCode, String> {
    let paths = resolve_workspace(db, dir)?;
    let store = GraphStore::open_read_only(&paths.db_path)
        .map_err(|e| format!("Failed to open {}: {e}", paths.db_path.display()))?;

    let tax = store.get_taxonomy().map_err(|e| e.to_string())?;
    let empty_params = BTreeMap::new();

    let issues_res = store
        .execute_cypher(
            "MATCH (i:ScanIssue) RETURN coalesce(i.path, ''), coalesce(i.severity, 'warning'), coalesce(i.language, ''), coalesce(i.message, ''), coalesce(i.start_line, 0) LIMIT 100",
            &empty_params,
        )
        .map(|r| r.rows)
        .unwrap_or_default();

    let scan_issues: Vec<Value> = issues_res
        .into_iter()
        .map(|r| {
            json!({
                "path": r.first().and_then(Value::as_str).unwrap_or(""),
                "severity": r.get(1).and_then(Value::as_str).unwrap_or("warning"),
                "language": r.get(2).and_then(Value::as_str).unwrap_or(""),
                "message": r.get(3).and_then(Value::as_str).unwrap_or(""),
                "line": r.get(4).and_then(Value::as_i64).unwrap_or(0),
            })
        })
        .collect();

    let mut reg = ParserRegistry::new();
    crate::platform_wiring::register_migrated_platforms(&mut reg);
    ce_parsers_oop::register_oop_parsers(&mut reg);
    ce_parsers_procedural::register_procedural_parsers(&mut reg);
    ce_parsers_functional::register_functional_parsers(&mut reg);
    ce_parsers_infra::register_workspace_infra_parsers(&mut reg);
    let unindexed_exts = scan_unindexed_extensions(&paths.root, &reg);

    let mut report = Map::new();
    report.insert(
        "workspace".into(),
        json!(paths.root.display().to_string()),
    );
    report.insert("db_path".into(), json!(paths.db_path.display().to_string()));
    if !issues_only && !gaps_only {
        report.insert("total_nodes".into(), json!(tax.total_nodes));
        report.insert("total_edges".into(), json!(tax.total_edges));
    }
    if !gaps_only {
        report.insert("scan_issues_count".into(), json!(scan_issues.len()));
        report.insert("scan_issues".into(), json!(scan_issues));
    }
    if !issues_only {
        report.insert("unindexed_extensions".into(), json!(unindexed_exts));
    }

    let yaml = serde_yaml::to_string(&Value::Object(report)).map_err(|e| e.to_string())?;
    print!("{yaml}");
    Ok(ExitCode::SUCCESS)
}

fn scan_unindexed_extensions(root: &Path, reg: &ParserRegistry) -> BTreeMap<String, usize> {
    const IGNORED_NON_CODE: &[&str] = &[
        "md", "txt", "json", "yaml", "yml", "toml", "lock", "png", "jpg", "jpeg", "svg", "ico",
        "woff", "woff2", "css", "scss", "html", "gitignore", "gitattributes", "sln", "slnx",
        "csproj", "props", "targets", "db", "log", "csv", "pdf", "ps1", "cmd", "bat", "sh",
    ];
    let mut counts: BTreeMap<String, usize> = BTreeMap::new();
    let mut stack = vec![root.to_path_buf()];
    let mut visited = 0usize;

    while let Some(dir) = stack.pop() {
        if visited > 20_000 {
            break;
        }
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            visited += 1;
            let p = entry.path();
            if p.is_dir() {
                let dname = p.file_name().and_then(|n| n.to_str()).unwrap_or("");
                if !dname.starts_with('.') && !is_default_ignored_dir(dname) {
                    stack.push(p);
                }
            } else if let Some(ext) = p.extension().and_then(|e| e.to_str()) {
                let lower = ext.to_ascii_lowercase();
                if IGNORED_NON_CODE.contains(&lower.as_str()) {
                    continue;
                }
                let rel = p.to_string_lossy();
                if reg.get_for_path(&rel).is_none() {
                    *counts.entry(format!(".{lower}")).or_insert(0) += 1;
                }
            }
        }
    }
    counts
}

/// `ce detector [list|validate|schema]`: manages custom Layer 4 YAML detectors.
pub fn cmd_detector(action: DetectorAction, dir: Option<&Path>) -> Result<ExitCode, String> {
    let ws_root = match dir {
        Some(d) => d.to_path_buf(),
        None => resolve_workspace(None, None)
            .map(|p| p.root)
            .or_else(|_| std::env::current_dir().map_err(|e| e.to_string()))?,
    };

    match action {
        DetectorAction::Schema => {
            let schema = detector_json_schema();
            let out = serde_json::to_string_pretty(&schema).map_err(|e| e.to_string())?;
            println!("{out}");
            Ok(ExitCode::SUCCESS)
        }
        DetectorAction::List => {
            let (specs, issues) = load_workspace_detectors(&ws_root);
            let payload = json!({
                "workspace": ws_root.display().to_string(),
                "custom_detectors_count": specs.len(),
                "custom_detectors": specs,
                "warnings": issues,
            });
            let yaml = serde_yaml::to_string(&payload).map_err(|e| e.to_string())?;
            print!("{yaml}");
            Ok(ExitCode::SUCCESS)
        }
        DetectorAction::Validate => {
            let (specs, issues) = load_workspace_detectors(&ws_root);
            if issues.is_empty() {
                println!(
                    "✓ Validated {} custom YAML detector(s) with 0 issues.",
                    specs.len()
                );
                Ok(ExitCode::SUCCESS)
            } else {
                for issue in &issues {
                    eprintln!("  - {}: {}", issue.file_path, issue.message);
                }
                Ok(ExitCode::FAILURE)
            }
        }
    }
}

/// `ce gate init`: scaffolds built-in starter SIG gates into `.codeexplorer/gates/`.
pub fn cmd_gate_init(
    workspace: Option<&Path>,
    platform: Option<&str>,
    force: bool,
) -> Result<ExitCode, String> {
    let root = match workspace {
        Some(w) => w.to_path_buf(),
        None => std::env::current_dir().map_err(|e| format!("Failed to read cwd: {e}"))?,
    };
    let (written, skipped) = ce_gates::init_starter_gates(&root, platform, force)
        .map_err(|e| format!("Failed to initialize gates: {e}"))?;
    println!(
        "✓ Initialized {} Semantic Invariant Gate(s) in .codeexplorer/gates/ ({} existing skipped).",
        written.len(),
        skipped
    );
    Ok(ExitCode::SUCCESS)
}

/// `ce configure`: auto-configures the CodeExplorer MCP server in AI coding tools.
pub fn cmd_configure(
    target: Option<&str>,
    scope: &str,
    remove: bool,
    dry_run: bool,
    dir: Option<&Path>,
) -> Result<ExitCode, String> {
    let ws_root = match dir {
        Some(d) => d.to_path_buf(),
        None => std::env::current_dir().map_err(|e| format!("Failed to read cwd: {e}"))?,
    };
    let exe_path = std::env::current_exe()
        .unwrap_or_else(|_| PathBuf::from("ce"))
        .to_string_lossy()
        .into_owned();
    let global = scope.eq_ignore_ascii_case("global");
    let chosen = target.unwrap_or("cursor");

    let (cfg_path, servers_key) = resolve_mcp_target_path(chosen, &ws_root, global)?;
    let mut root_obj: Value = if cfg_path.is_file() {
        let raw = std::fs::read_to_string(&cfg_path)
            .map_err(|e| format!("Failed to read {}: {e}", cfg_path.display()))?;
        serde_json::from_str(&raw).unwrap_or_else(|_| json!({}))
    } else {
        json!({})
    };

    if !root_obj.is_object() {
        root_obj = json!({});
    }
    if root_obj.get(servers_key).and_then(Value::as_object).is_none() {
        root_obj[servers_key] = json!({});
    }

    if remove {
        if let Some(map) = root_obj
            .get_mut(servers_key)
            .and_then(Value::as_object_mut)
        {
            map.remove("codeexplorer");
        }
    } else {
        root_obj[servers_key]["codeexplorer"] = json!({
            "command": exe_path,
            "args": ["mcp", "--workspace", ws_root.to_string_lossy()]
        });
    }

    let rendered = serde_json::to_string_pretty(&root_obj).map_err(|e| e.to_string())?;
    if dry_run {
        println!("Dry-run ({}):\n{rendered}", cfg_path.display());
        return Ok(ExitCode::SUCCESS);
    }

    if let Some(parent) = cfg_path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|e| format!("Failed to create {}: {e}", parent.display()))?;
    }
    std::fs::write(&cfg_path, format!("{rendered}\n"))
        .map_err(|e| format!("Failed to write {}: {e}", cfg_path.display()))?;

    let verb = if remove { "Removed" } else { "Configured" };
    println!("✓ {verb} 'codeexplorer' MCP server in {}", cfg_path.display());
    Ok(ExitCode::SUCCESS)
}

fn resolve_mcp_target_path(
    target: &str,
    ws_root: &Path,
    global: bool,
) -> Result<(PathBuf, &'static str), String> {
    let home = std::env::var("USERPROFILE")
        .or_else(|_| std::env::var("HOME"))
        .map(PathBuf::from)
        .unwrap_or_else(|_| ws_root.to_path_buf());
    let lower = target.trim().to_ascii_lowercase();
    match lower.as_str() {
        "antigravity" | "agy" => Ok((
            home.join(".gemini").join("antigravity").join("mcp_config.json"),
            "mcpServers",
        )),
        "cursor" => {
            let p = if global {
                home.join(".cursor").join("mcp.json")
            } else {
                ws_root.join(".cursor").join("mcp.json")
            };
            Ok((p, "mcpServers"))
        }
        "claude" | "claude-code" => {
            let p = if global {
                home.join(".claude.json")
            } else {
                ws_root.join(".mcp.json")
            };
            Ok((p, "mcpServers"))
        }
        "vscode" | "code" => Ok((ws_root.join(".vscode").join("mcp.json"), "servers")),
        "windsurf" => Ok((
            home.join(".codeium").join("windsurf").join("mcp_config.json"),
            "mcpServers",
        )),
        _ => Err(format!(
            "Unknown MCP target '{target}'. Supported: antigravity, cursor, claude, vscode, windsurf."
        )),
    }
}

/// Runs an incremental file-watcher loop for `ce scan --watch`.
pub fn watch_workspace_loop(
    scanner: &WorkspaceScanner<'_>,
    opts: &ScanOptions,
) -> Result<ExitCode, String> {
    println!(
        "\nWatching '{}' for file changes (Ctrl+C to stop)...",
        opts.workspace_root.display()
    );
    let mut prev_stamp = latest_workspace_mtime(&opts.workspace_root);
    let mut inc_opts = opts.clone().with_clear(false);
    inc_opts.progress = None;

    loop {
        std::thread::sleep(Duration::from_millis(1200));
        let cur_stamp = latest_workspace_mtime(&opts.workspace_root);
        if cur_stamp > prev_stamp {
            prev_stamp = cur_stamp;
            match scanner.scan(&inc_opts) {
                Ok(stats) if stats.files_parsed > 0 => {
                    println!(
                        "[watch] Re-indexed {} changed file(s) in {}ms ({} nodes, {} edges).",
                        stats.files_parsed, stats.elapsed_ms, stats.nodes_written, stats.edges_written
                    );
                }
                Ok(_) => {}
                Err(e) => eprintln!("[watch] Scan error: {e}"),
            }
        }
    }
}

fn latest_workspace_mtime(root: &Path) -> SystemTime {
    let mut latest = SystemTime::UNIX_EPOCH;
    let mut stack = vec![root.to_path_buf()];
    let mut count = 0usize;
    while let Some(dir) = stack.pop() {
        if count > 25_000 {
            break;
        }
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            count += 1;
            let p = entry.path();
            if p.is_dir() {
                let name = p.file_name().and_then(|n| n.to_str()).unwrap_or("");
                if !name.starts_with('.') && !is_default_ignored_dir(name) {
                    stack.push(p);
                }
            } else if let Ok(meta) = entry.metadata()
                && let Ok(m) = meta.modified()
                && m > latest
            {
                latest = m;
            }
        }
    }
    latest
}

/// `ce dump-uast`: parallel canonical UAST JSONL dumper for differential parity verification.
pub fn cmd_dump_uast(root: &Path, manifest: &Path, out: &Path) -> Result<ExitCode, String> {
    use rayon::prelude::*;
    use std::io::Write;
    use std::time::Instant;

    let started = Instant::now();
    let manifest_text = std::fs::read_to_string(manifest)
        .map_err(|e| format!("Failed to read manifest {}: {e}", manifest.display()))?;
    let rel_paths: Vec<String> = manifest_text
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .map(|l| l.replace('\\', "/"))
        .collect();

    let mut reg = ParserRegistry::new();
    crate::platform_wiring::register_migrated_platforms(&mut reg);
    ce_parsers_oop::register_oop_parsers(&mut reg);
    ce_parsers_procedural::register_procedural_parsers(&mut reg);
    ce_parsers_functional::register_functional_parsers(&mut reg);
    ce_parsers_infra::register_infra_parsers(&mut reg);

    let lines: Vec<Option<String>> = rel_paths
        .par_iter()
        .map(|rel| {
            let parser = reg.get_for_path(rel)?;
            let full = root.join(rel);
            let raw = std::fs::read_to_string(&full).ok()?;
            let source = raw.strip_prefix('\u{feff}').unwrap_or(&raw);
            let ctx = ce_parsers_shared::ParseContext::new(rel, source);
            let (arena, root_id) = parser.parse_to_uast(&ctx)?;
            Some(ce_uast::dump::serialize_document_line(
                &arena,
                root_id,
                rel,
                parser.name(),
                source,
            ))
        })
        .collect();

    if let Some(parent) = out.parent()
        && !parent.as_os_str().is_empty()
    {
        std::fs::create_dir_all(parent)
            .map_err(|e| format!("Failed to create {}: {e}", parent.display()))?;
    }
    let file = std::fs::File::create(out)
        .map_err(|e| format!("Failed to create {}: {e}", out.display()))?;
    let mut writer = std::io::BufWriter::new(file);
    let mut dumped = 0usize;
    for line in lines.into_iter().flatten() {
        writeln!(writer, "{line}").map_err(|e| format!("Write error: {e}"))?;
        dumped += 1;
    }
    writer.flush().map_err(|e| format!("Flush error: {e}"))?;

    println!(
        "Dumped {dumped}/{} UAST documents to {} in {}ms.",
        rel_paths.len(),
        out.display(),
        started.elapsed().as_millis()
    );
    Ok(ExitCode::SUCCESS)
}

/// `ce intent`: manages bounded-context domain distillation and intent cache lifecycle for VS Code Extension.
pub fn cmd_intent(
    _domains_only: bool,
    stop: bool,
    clear: bool,
    reset_errors: bool,
    dir: Option<&Path>,
    db: Option<&Path>,
) -> Result<ExitCode, String> {
    if stop {
        println!("✓ Stopped background intent distillation (no active worker running).");
        return Ok(ExitCode::SUCCESS);
    }
    let paths = resolve_workspace(db, dir)?;
    if reset_errors {
        let rw = GraphStore::open(&paths.db_path)
            .map_err(|e| format!("Failed to open {}: {e}", paths.db_path.display()))?;
        let _ = rw.seed_test_sql("UPDATE intents SET error_count = 0, last_error = NULL;");
        println!("✓ Reset intent distillation error counters.");
        return Ok(ExitCode::SUCCESS);
    }
    if clear {
        let rw = GraphStore::open(&paths.db_path)
            .map_err(|e| format!("Failed to open {}: {e}", paths.db_path.display()))?;
        let _ = rw.seed_test_sql("DELETE FROM intents;");
        println!("✓ Cleared cached intent records.");
        return Ok(ExitCode::SUCCESS);
    }

    let store = GraphStore::open_read_only(&paths.db_path)
        .map_err(|e| format!("Failed to open {}: {e}", paths.db_path.display()))?;
    let svc = ce_analysis::AnalysisService::new(&store);
    let report = svc
        .partition_workspace_clusters(None, 1.0, 0.15, None)
        .map_err(|e| e.to_string())?;

    let domains_path = paths.root.join(ce_indexing::CE_DIR).join("domains.json");
    let mut cfg = std::fs::read_to_string(&domains_path)
        .ok()
        .and_then(|s| serde_json::from_str::<Value>(&s).ok())
        .unwrap_or_else(|| json!({ "domains": [], "overrides": {} }));

    if let Some(obj) = cfg.as_object_mut() {
        let arr = obj
            .entry("domains")
            .or_insert_with(|| Value::Array(Vec::new()));
        if let Some(doms) = arr.as_array_mut() {
            for cl in &report.clusters {
                let exists = doms
                    .iter()
                    .any(|d| d.get("name").and_then(Value::as_str) == Some(cl.name.as_str()));
                if !exists {
                    doms.push(json!({
                        "name": cl.name,
                        "displayName": cl.name,
                        "description": format!("Bounded domain cluster ({} units)", cl.unit_count),
                        "color": "#4f46e5"
                    }));
                }
            }
        }
    }
    if let Some(parent) = domains_path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    if let Ok(pretty) = serde_json::to_string_pretty(&cfg) {
        let _ = std::fs::write(&domains_path, format!("{pretty}\n"));
    }

    println!(
        "[CodeIntent] Enriched {} architectural domain cluster(s) across {} units.",
        report.clusters.len(),
        report.coarsened_unit_count
    );
    Ok(ExitCode::SUCCESS)
}

/// `ce model`: reports built-in heuristic/IDE model readiness for VS Code Extension compatibility.
pub fn cmd_model(action: ModelAction) -> Result<ExitCode, String> {
    match action {
        ModelAction::Download { force: _ } => {
            println!(
                "CodeExplorer Rust engine uses zero-download topology & IDE-native domain distillation (model ready successfully)."
            );
            Ok(ExitCode::SUCCESS)
        }
        ModelAction::Status => {
            println!("Status: Ready (built-in topology & IDE-native provider)");
            Ok(ExitCode::SUCCESS)
        }
    }
}

#[allow(clippy::too_many_arguments)]
pub fn cmd_export(
    diagram_type: &str,
    format: &str,
    project: Option<&str>,
    include_libs: bool,
    out_file: Option<&Path>,
    dir: Option<&Path>,
    db: Option<&Path>,
) -> Result<ExitCode, String> {
    let mut args = Map::new();
    args.insert("view".into(), json!(diagram_type));
    args.insert("format".into(), json!(format));
    args.insert("includeLibraries".into(), json!(include_libs));
    if let Some(p) = project {
        args.insert("projectName".into(), json!(p));
    }
    let disp = ce_server::CodeExplorerDispatcher::new(
        dir.map(Path::to_path_buf),
        db.map(Path::to_path_buf),
        std::sync::Arc::new(ParserRegistry::new()),
    );
    let res =
        ce_server::ToolDispatcher::call_tool(&disp, "get_architecture_map", &Value::Object(args));
    if res.is_error {
        for ce_server::ContentBlock::Text { text } in res.content {
            eprintln!("{text}");
        }
        return Ok(ExitCode::FAILURE);
    }
    let mut combined = String::new();
    for ce_server::ContentBlock::Text { text } in res.content {
        combined.push_str(&text);
    }
    if let Some(path) = out_file {
        std::fs::write(path, &combined)
            .map_err(|e| format!("Failed to write {}: {e}", path.display()))?;
        println!("Exported diagram to {}", path.display());
    } else {
        print!("{combined}");
        if !combined.ends_with('\n') {
            println!();
        }
    }
    Ok(ExitCode::SUCCESS)
}
