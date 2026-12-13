//! Gate mutations, domain configuration persistence, and live WebSocket scan execution.

use crate::evidence::strip_ui_prefix;
use crate::routes::{ServerContext, handle_gates_check_json, list_gates_json};
use ce_gates::{
    FileGateRepository, GateCategory, GateCheckStatus, GateExecutionEngine, GateFilter,
    GateRatchetSettings, GateSeverity, GateThresholdSettings, InvariantDimension, InvariantScope,
    SemanticGate,
};
use ce_indexing::{IndexOptions, IndexStats, IndexerV2, SemanticsRegistry};
use serde_json::{Map, Value, json};
use std::path::{Component, Path, PathBuf};

const STARTER_EXAMPLE_GATE_YAML: &str = r#"# Example Semantic Invariant Gate
# Rename this file to `.yaml` (removing `.example`) to activate it in `ce gate check` and VS Code.
id: SIG-CUSTOM-001
name: No Direct SQL Queries in Controllers
category: Architectural
platform: agnostic
scope: Method
dimension: Boundaries
severity: Warning
description: HTTP controllers should delegate persistence to services/repositories instead of executing raw SQL.
message: "Controller method '{fn.name}' directly executes SQL query '{q.name}'."
query: |
  MATCH (fn:Function)-[:PRODUCES]->(q:Query)
  WHERE fn.file_path CONTAINS 'Controller'
  RETURN fn, q
ratchet:
  enabled: true
"#;

/// Saves a gate YAML definition via `FileGateRepository`, returning `SaveGateResponseDto`.
pub fn save_gate_yaml(ctx: &ServerContext, body: &Value) -> Result<Value, String> {
    let gate_obj = body.get("gate").unwrap_or(body);
    let gate_id = gate_obj
        .get("id")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| "Missing 'gate.id' field.".to_owned())?;
    if gate_id.contains('/') || gate_id.contains('\\') || gate_id.contains("..") {
        return Err(format!("Invalid gate id '{gate_id}'."));
    }
    let query = gate_obj
        .get("query")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| "Missing 'gate.query' field.".to_owned())?;

    let thresholds = gate_obj.get("thresholds").and_then(|t| {
        let warning = t.get("warning").and_then(Value::as_i64).map(|n| n as i32);
        let error = t.get("error").and_then(Value::as_i64).map(|n| n as i32);
        if warning.is_some() || error.is_some() {
            Some(GateThresholdSettings { warning, error })
        } else {
            None
        }
    });

    let gate = SemanticGate {
        id: gate_id.to_owned(),
        category: GateCategory::from_lenient(
            gate_obj
                .get("category")
                .and_then(Value::as_str)
                .unwrap_or("Architectural"),
        ),
        platform: gate_obj
            .get("platform")
            .and_then(Value::as_str)
            .unwrap_or("agnostic")
            .to_owned(),
        scope: InvariantScope::from_lenient(
            gate_obj
                .get("scope")
                .and_then(Value::as_str)
                .unwrap_or("Module"),
        ),
        dimension: InvariantDimension::from_lenient(
            gate_obj
                .get("dimension")
                .and_then(Value::as_str)
                .unwrap_or("Boundaries"),
        ),
        name: gate_obj
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or(gate_id)
            .to_owned(),
        severity: GateSeverity::from_lenient(
            gate_obj
                .get("severity")
                .and_then(Value::as_str)
                .unwrap_or("Error"),
        ),
        description: gate_obj
            .get("description")
            .and_then(Value::as_str)
            .map(str::to_owned),
        remediation: gate_obj
            .get("remediation")
            .and_then(Value::as_str)
            .map(str::to_owned),
        message: gate_obj
            .get("message")
            .and_then(Value::as_str)
            .map(str::to_owned),
        target: gate_obj
            .get("target")
            .and_then(Value::as_str)
            .map(str::to_owned),
        thresholds,
        query: query.to_owned(),
        ratchet: GateRatchetSettings {
            enabled: gate_obj
                .get("ratchetEnabled")
                .and_then(Value::as_bool)
                .unwrap_or(true),
            baseline: match gate_obj
                .get("baselinePath")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                Some(bp) => {
                    validate_safe_relative_ce_path(bp, "baselinePath")?;
                    Some(bp.to_owned())
                }
                None => None,
            },
        },
        parameters: Default::default(),
        source: match gate_obj
            .get("source")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            Some(src) if src.eq_ignore_ascii_case("BuiltIn") || src.eq_ignore_ascii_case("Workspace") => {
                src.to_owned()
            }
            Some(src) => {
                validate_gate_target_path(&ctx.workspace_root, Path::new(src))?;
                src.to_owned()
            }
            None => "Workspace".to_owned(),
        },
    };

    let target_path = match body
        .get("targetPath")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        Some(tp) => {
            let p = Path::new(tp);
            validate_gate_target_path(&ctx.workspace_root, p)?;
            Some(p)
        }
        None => None,
    };
    let repo = FileGateRepository::new(&ctx.workspace_root);
    let rel_path = repo
        .save_gate(&gate, target_path)
        .map_err(|e| e.to_string())?;
    let suite = handle_gates_check_json(ctx, Some(gate_id), true, 100)
        .unwrap_or_else(|_| list_gates_json(ctx));
    let mut saved_gate_item = suite
        .get("gates")
        .and_then(Value::as_array)
        .and_then(|arr| {
            arr.iter()
                .find(|g| {
                    g.get("id")
                        .and_then(Value::as_str)
                        .is_some_and(|id| id.eq_ignore_ascii_case(gate_id))
                })
                .cloned()
        })
        .unwrap_or_else(|| gate_obj.clone());
    if let Some(obj) = saved_gate_item.as_object_mut() {
        obj.insert("source".to_owned(), json!(rel_path));
    }

    Ok(json!({
        "success": true,
        "message": format!("Gate '{gate_id}' saved successfully to '{rel_path}'."),
        "filePath": rel_path,
        "gate": saved_gate_item,
        "suite": suite
    }))
}

/// Evaluates gates and writes updated canonical `GateBaseline` JSON files via `FileGateRepository`.
/// Backward-compatible 2-arg entrypoint used by `ce-cli` (updates all ratchet-enabled gates when `gate_id` is `None`).
pub fn ratchet_gates(ctx: &ServerContext, gate_id: Option<&str>) -> Result<Value, String> {
    ratchet_gates_with_all(ctx, gate_id, true)
}

/// Evaluates gates and writes updated canonical `GateBaseline` JSON files, honoring `update_all` per C# protocol.
pub fn ratchet_gates_with_all(
    ctx: &ServerContext,
    gate_id: Option<&str>,
    update_all: bool,
) -> Result<Value, String> {
    let store = ctx.open_store()?;
    let engine = GateExecutionEngine::new(&store, &ctx.workspace_root);

    let results = if let Some(id) = gate_id.filter(|s| !s.trim().is_empty()) {
        let gate = engine
            .repository()
            .get_gate_by_id(id)
            .map_err(|e| e.to_string())?
            .ok_or_else(|| format!("Gate '{id}' not found."))?;
        vec![engine.check_gate(&gate)]
    } else {
        GateExecutionEngine::check_all_filtered(&store, &ctx.workspace_root, &GateFilter::default())
            .map_err(|e| e.to_string())?
            .results
    };

    let explicit_gate = gate_id.is_some_and(|s| !s.trim().is_empty());
    let mut updated_count = 0usize;
    for res in results {
        if res.status == GateCheckStatus::Error || !res.gate.ratchet.enabled {
            continue;
        }
        let can_ratchet_down = res.baseline_count > res.violations.len();
        let should_update =
            explicit_gate || update_all || can_ratchet_down || !res.new_violations.is_empty();
        if !should_update {
            continue;
        }

        let mut current_violations =
            Vec::with_capacity(res.new_violations.len() + res.tolerated_violations.len());
        current_violations.extend(res.tolerated_violations.iter().cloned());
        current_violations.extend(res.new_violations.iter().cloned());

        let existing = engine
            .repository()
            .load_baseline(&res.gate)
            .map_err(|e| e.to_string())?;
        let new_baseline = ce_gates::RatchetService::create_updated_baseline(
            &res.gate,
            &current_violations,
            existing.as_ref(),
        );
        engine
            .repository()
            .save_baseline(&new_baseline, &res.gate)
            .map_err(|e| e.to_string())?;
        updated_count += 1;
    }

    let scoped_gate_id = gate_id.filter(|s| !s.trim().is_empty());
    let suite = handle_gates_check_json(ctx, scoped_gate_id, true, 100)
        .unwrap_or_else(|_| list_gates_json(ctx));
    Ok(json!({
        "success": true,
        "updatedGatesCount": updated_count,
        "message": if updated_count > 0 {
            format!("Updated baseline for {updated_count} gate(s).")
        } else {
            "Baselines are already up to date.".to_owned()
        },
        "suite": suite
    }))
}

/// Initializes `.ce/gates/` with `example-gate.yaml.example` + starter catalog,
/// returning `RatchetGatesResponseDto` (`{ success, updatedGatesCount, message, suite }`).
pub fn init_gates_dir(ctx: &ServerContext, overwrite: bool) -> Result<Value, String> {
    let gates_dir = ce_storage::resolve_ce_data_dir(&ctx.workspace_root).join("gates");
    std::fs::create_dir_all(&gates_dir)
        .map_err(|e| format!("Failed to create {}: {e}", gates_dir.display()))?;

    let example_path = gates_dir.join("example-gate.yaml.example");
    let mut created = 0usize;
    if overwrite || !example_path.exists() {
        std::fs::write(&example_path, STARTER_EXAMPLE_GATE_YAML)
            .map_err(|e| format!("Failed to write {}: {e}", example_path.display()))?;
        created += 1;
    }
    let (written, _) = ce_gates::init_starter_gates(&ctx.workspace_root, None, overwrite)
        .map_err(|e| e.to_string())?;
    let total_created = created + written.len();
    let suite = list_gates_json(ctx);

    Ok(json!({
        "success": true,
        "updatedGatesCount": total_created,
        "message": if total_created > 0 {
            "Initialized .ce/gates/ with starter template (example-gate.yaml.example)."
        } else {
            ".ce/gates/ starter template already exists."
        },
        "suite": suite
    }))
}

/// Loads `.ce/domains.json` if present, otherwise returns an empty domain config.
pub fn load_domains_config(workspace_root: &Path) -> Value {
    let path = domains_config_path(workspace_root);
    if let Ok(raw) = std::fs::read_to_string(&path)
        && let Ok(val) = serde_json::from_str::<Value>(&raw)
    {
        return val;
    }
    json!({
        "domains": [],
        "overrides": {}
    })
}

fn validate_safe_relative_ce_path(raw: &str, field: &str) -> Result<(), String> {
    let p = Path::new(raw);
    if p.is_absolute()
        || p.components()
            .any(|c| matches!(c, Component::ParentDir | Component::Prefix(_) | Component::RootDir))
    {
        return Err(format!(
            "Refusing unsafe '{field}' path escaping workspace data directory: '{raw}'"
        ));
    }
    Ok(())
}

fn validate_gate_target_path(workspace_root: &Path, candidate: &Path) -> Result<(), String> {
    if candidate
        .components()
        .any(|c| matches!(c, Component::ParentDir))
    {
        return Err(format!(
            "Refusing gate path containing parent traversal '..': {}",
            candidate.display()
        ));
    }
    let gates_dir = ce_storage::resolve_ce_data_dir(workspace_root).join("gates");
    let resolved = if candidate.is_absolute() {
        candidate.to_path_buf()
    } else {
        workspace_root.join(candidate)
    };
    let is_yaml = resolved
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("yaml") || e.eq_ignore_ascii_case("yml"));
    let within_gates = {
        #[cfg(windows)]
        {
            let mut r_it = resolved.components();
            gates_dir.components().all(|g_c| {
                r_it.next().is_some_and(|r_c| match (g_c, r_c) {
                    (Component::Normal(a), Component::Normal(b)) => a
                        .to_string_lossy()
                        .eq_ignore_ascii_case(&b.to_string_lossy()),
                    (a, b) => a == b,
                })
            })
        }
        #[cfg(not(windows))]
        {
            resolved.starts_with(&gates_dir)
        }
    };
    if !is_yaml || !within_gates {
        return Err(format!(
            "Refusing to write gate outside workspace gates directory: {}",
            candidate.display()
        ));
    }
    Ok(())
}

/// Mutates `.ce/domains.json`, returning `DomainMutationResponseDto` (`{ success, message }`).
pub fn mutate_domains_config(
    workspace_root: &Path,
    action: &str,
    payload: &Value,
) -> Result<Value, String> {
    let path = domains_config_path(workspace_root);
    let mut cfg = load_domains_config(workspace_root);
    if !cfg.is_object() {
        cfg = json!({ "domains": [], "overrides": {} });
    }
    let Some(obj) = cfg.as_object_mut() else {
        return Err("Invalid domains config object".to_owned());
    };

    let message = match action {
        "ADD_DOMAIN_REQUEST" | "ADD_DOMAIN" => {
            let name = payload
                .get("name")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| "Domain 'name' is required.".to_owned())?;
            let domains = obj
                .entry("domains")
                .or_insert_with(|| Value::Array(Vec::new()));
            if let Some(arr) = domains.as_array_mut() {
                arr.retain(|d| {
                    !d.get("name")
                        .and_then(Value::as_str)
                        .is_some_and(|n| n.eq_ignore_ascii_case(name))
                });
                arr.push(json!({
                    "name": name,
                    "displayName": payload.get("displayName").and_then(Value::as_str).unwrap_or(name),
                    "description": payload.get("description").and_then(Value::as_str).unwrap_or(""),
                    "icon": payload.get("icon").and_then(Value::as_str).unwrap_or(""),
                    "color": payload.get("color").and_then(Value::as_str).unwrap_or("#6366f1")
                }));
            }
            format!("Domain '{name}' added/updated.")
        }
        "DELETE_DOMAIN_REQUEST" | "DELETE_DOMAIN" => {
            let name = payload
                .get("name")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| "Domain 'name' is required.".to_owned())?;
            let reassign_to = payload
                .get("reassignTo")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty());
            if let Some(arr) = obj.get_mut("domains").and_then(Value::as_array_mut) {
                arr.retain(|d| {
                    !d.get("name")
                        .and_then(Value::as_str)
                        .is_some_and(|n| n.eq_ignore_ascii_case(name))
                });
            }
            if let Some(ov_map) = obj.get_mut("overrides").and_then(Value::as_object_mut) {
                if let Some(target_dom) = reassign_to {
                    for val in ov_map.values_mut() {
                        if val
                            .as_str()
                            .is_some_and(|d| d.eq_ignore_ascii_case(name))
                        {
                            *val = Value::String(target_dom.to_owned());
                        }
                    }
                } else {
                    ov_map.retain(|_, val| {
                        !val.as_str()
                            .is_some_and(|d| d.eq_ignore_ascii_case(name))
                    });
                }
            }
            format!("Domain '{name}' removed.")
        }
        "SET_DOMAIN_OVERRIDE_REQUEST" | "SET_DOMAIN_OVERRIDE" => {
            let raw_svc = payload
                .get("serviceName")
                .or_else(|| payload.get("project"))
                .or_else(|| payload.get("nodeId"))
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| "'serviceName' is required.".to_owned())?;
            let clean_svc = strip_ui_prefix(raw_svc);
            let remove = payload
                .get("removeOverride")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let domain = payload
                .get("domain")
                .and_then(Value::as_str)
                .map(str::trim)
                .unwrap_or("");
            if !remove && domain.is_empty() {
                return Err("'domain' is required when setting override.".to_owned());
            }
            let overrides = obj
                .entry("overrides")
                .or_insert_with(|| Value::Object(Map::new()));
            if let Some(map) = overrides.as_object_mut() {
                if remove {
                    map.remove(raw_svc);
                    map.remove(&clean_svc);
                    map.remove(&clean_svc.to_ascii_lowercase());
                    format!("Override removed for service '{raw_svc}'.")
                } else {
                    map.insert(raw_svc.to_owned(), Value::String(domain.to_owned()));
                    map.insert(clean_svc.clone(), Value::String(domain.to_owned()));
                    map.insert(
                        clean_svc.to_ascii_lowercase(),
                        Value::String(domain.to_owned()),
                    );
                    format!("Service '{raw_svc}' assigned to domain '{domain}'.")
                }
            } else {
                "Updated domain override.".to_owned()
            }
        }
        _ => return Err(format!("Unsupported domain mutation: {action}")),
    };

    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|e| format!("Failed to create {}: {e}", parent.display()))?;
    }
    let text = serde_json::to_string_pretty(&cfg)
        .map_err(|e| format!("Failed to serialize domains config: {e}"))?;
    std::fs::write(&path, text)
        .map_err(|e| format!("Failed to write {}: {e}", path.display()))?;

    Ok(json!({
        "success": true,
        "message": message
    }))
}

/// Tracks active in-flight workspace scans so `HANDSHAKE_RESPONSE` and `/api/status`
/// can report live `isScanning` and latest `scanProgress` accurately.
fn active_scans() -> &'static std::sync::Mutex<std::collections::HashMap<PathBuf, Value>> {
    static ACTIVE: std::sync::OnceLock<std::sync::Mutex<std::collections::HashMap<PathBuf, Value>>> =
        std::sync::OnceLock::new();
    ACTIVE.get_or_init(|| std::sync::Mutex::new(std::collections::HashMap::new()))
}

struct ActiveScanGuard {
    key: PathBuf,
}

impl ActiveScanGuard {
    fn acquire(workspace_root: &Path, initial: Value) -> Self {
        let key = workspace_root.to_path_buf();
        if let Ok(mut map) = active_scans().lock() {
            map.insert(key.clone(), initial);
        }
        Self { key }
    }

    fn update(&self, payload: Value) {
        if let Ok(mut map) = active_scans().lock() {
            map.insert(self.key.clone(), payload);
        }
    }
}

impl Drop for ActiveScanGuard {
    fn drop(&mut self) {
        if let Ok(mut map) = active_scans().lock() {
            map.remove(&self.key);
        }
    }
}

/// Returns the latest `SCAN_PROGRESS_EVENT` payload if a scan is currently running
/// for `workspace_root`, or `None` when idle.
pub fn current_workspace_scan_progress(workspace_root: &Path) -> Option<Value> {
    active_scans()
        .lock()
        .ok()
        .and_then(|map| map.get(workspace_root).cloned())
}

/// Converts a structured [`ce_indexing::ProgressEvent`] into the VS Code WebSocket
/// `SCAN_PROGRESS_EVENT` JSON payload.
pub fn progress_event_to_ws_payload(ev: &ce_indexing::ProgressEvent) -> Value {
    let pct_int = ev.percentage.round().clamp(0.0, 100.0) as u32;
    let mut obj = json!({
        "phase": ev.phase.ws_phase(),
        "stage": ev.phase,
        "tag": ev.tag,
        "percentage": pct_int,
        "currentFile": ev.display_detail(),
        "message": ev.message,
        "totalFiles": ev.total,
        "processedFiles": ev.processed
    });
    if let Some(item) = &ev.current_item
        && let Some(map) = obj.as_object_mut()
    {
        map.insert("currentItem".to_owned(), json!(item));
    }
    obj
}

/// Runs a workspace scan via `ce-indexing`, streaming structured [`ce_indexing::ProgressEvent`]s
/// in real time to `on_event` at the requested [`ce_indexing::ProgressDetail`] granularity.
pub fn run_workspace_scan_streaming(
    ctx: &ServerContext,
    clear: bool,
    detail: ce_indexing::ProgressDetail,
    on_event: ce_indexing::ProgressEventSink,
) -> Result<IndexStats, String> {
    let db_path = ctx.db_path.clone().unwrap_or_else(|| {
        ce_storage::resolve_ce_data_dir(&ctx.workspace_root).join(ce_storage::GRAPH_DB_FILE)
    });
    if clear && db_path.exists() {
        let _ = std::fs::remove_file(&db_path);
    }

    let guard = std::sync::Arc::new(ActiveScanGuard::acquire(
        &ctx.workspace_root,
        json!({
            "phase": "Starting",
            "percentage": 0,
            "currentFile": ctx.workspace_root_str(),
            "totalFiles": 0,
            "processedFiles": 0
        }),
    ));
    let guard_cb = std::sync::Arc::clone(&guard);

    let opts = IndexOptions::new(&ctx.workspace_root, db_path)
        .with_clear(clear)
        .with_progress_detail(detail)
        .with_progress_events(std::sync::Arc::new(move |ev| {
            guard_cb.update(progress_event_to_ws_payload(ev));
            on_event(ev);
        }));

    let semantics = SemanticsRegistry::with_all_platforms();
    let indexer = IndexerV2::new(ctx.parsers.as_ref(), &semantics);
    indexer.scan(&opts).map_err(|e| format!("Scan failed: {e}"))
}

/// Runs a workspace scan via `ce-indexing` while capturing phase progress messages in order.
pub fn run_workspace_scan_with_logs(
    ctx: &ServerContext,
    clear: bool,
) -> Result<(IndexStats, Vec<String>), String> {
    let logs = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let logs_cb = std::sync::Arc::clone(&logs);
    let stats = run_workspace_scan_streaming(
        ctx,
        clear,
        ce_indexing::ProgressDetail::Standard,
        std::sync::Arc::new(move |ev| {
            if let Ok(mut guard) = logs_cb.lock() {
                guard.push(ev.format_cli_line());
            }
        }),
    )?;
    let captured = logs.lock().map(|g| g.clone()).unwrap_or_default();
    Ok((stats, captured))
}

fn domains_config_path(workspace_root: &Path) -> PathBuf {
    ce_storage::resolve_ce_data_dir(workspace_root).join("domains.json")
}
