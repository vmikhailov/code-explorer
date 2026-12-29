//! Concrete MCP `ToolDispatcher` backed by `ce-storage`, `ce-analysis`, `ce-gates`, and `ce-ontology`.

use crate::handlers_extended;
use crate::protocol::CallToolResult;
use crate::server::ToolDispatcher;
use crate::watcher::{McpWatcherGuard, spawn_mcp_watcher};
use crate::workspace::{
    WorkspacePaths, convert_file_uri_to_path, find_workspace_in_dir, resolve_workspace,
};
use ce_analysis::{
    AnalysisService, ContextGateRule, ContextPackRequest, DependencyScope, OutputFormat,
    format_report,
};
use ce_blueprint::{
    ExtractOptions, RearchitectSpec, blueprint_status, dump_blueprint_structure, extract_blueprint,
    load_blueprint_file, next_work_unit, rearchitect_blueprint, save_blueprint_file,
    verify_blueprint,
};
use ce_gates::{
    FileGateRepository, GateCategory, GateCheckReport, GateCheckResult, GateExecutionEngine,
    GateFilter, InvariantDimension, InvariantScope,
};
use ce_indexing::{IndexOptions, IndexStats, IndexerV2, SemanticsRegistry};
use ce_ontology::{ArchitectureViewKind, DiagramFormat, DiagramType, NodeKind};
use ce_parser_sdk::ParserRegistry;
use ce_storage::GraphStore;
use serde::Serialize;
use serde_json::{Map, Value, json};
use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, RwLock};

/// Production MCP tool dispatcher for CodeExplorer.
#[derive(Clone)]
pub struct CodeExplorerDispatcher {
    default_workspace: Option<PathBuf>,
    default_db: Option<PathBuf>,
    registry: Arc<ParserRegistry>,
    client_roots: Arc<RwLock<Vec<String>>>,
    sticky_workspace: Arc<RwLock<Option<PathBuf>>>,
    watcher_target: Arc<RwLock<Option<WorkspacePaths>>>,
    scan_lock: Arc<Mutex<()>>,
}

impl Default for CodeExplorerDispatcher {
    fn default() -> Self {
        Self {
            default_workspace: None,
            default_db: None,
            registry: Arc::new(ParserRegistry::new()),
            client_roots: Arc::new(RwLock::new(Vec::new())),
            sticky_workspace: Arc::new(RwLock::new(None)),
            watcher_target: Arc::new(RwLock::new(None)),
            scan_lock: Arc::new(Mutex::new(())),
        }
    }
}

macro_rules! require_store {
    ($self:expr, $args:expr) => {
        match $self.open_store_or_standby($args) {
            Ok(Some(v)) => v,
            Ok(None) => return CallToolResult::text(crate::toon_yaml::STANDBY_MESSAGE_YAML),
            Err(err_res) => return err_res,
        }
    };
}

macro_rules! require_paths {
    ($self:expr, $args:expr) => {
        match $self.resolve_or_standby($args) {
            Ok(Some(p)) => p,
            Ok(None) => return CallToolResult::text(crate::toon_yaml::STANDBY_MESSAGE_YAML),
            Err(err_res) => return err_res,
        }
    };
}

impl CodeExplorerDispatcher {
    pub fn new(
        default_workspace: Option<PathBuf>,
        default_db: Option<PathBuf>,
        registry: Arc<ParserRegistry>,
    ) -> Self {
        let initial_target = if default_workspace.is_some() || default_db.is_some() {
            resolve_workspace(default_db.as_deref(), default_workspace.as_deref()).ok()
        } else {
            None
        };
        Self {
            default_workspace,
            default_db,
            registry,
            client_roots: Arc::new(RwLock::new(Vec::new())),
            sticky_workspace: Arc::new(RwLock::new(None)),
            watcher_target: Arc::new(RwLock::new(initial_target)),
            scan_lock: Arc::new(Mutex::new(())),
        }
    }

    /// Starts the background OS file watcher that incrementally refreshes `.ce/graph.db`
    /// whenever source or manifest files change in the active workspace.
    ///
    /// Drop the returned [`McpWatcherGuard`] to shut the watcher down cleanly.
    pub fn start_background_watcher(&self) -> McpWatcherGuard {
        spawn_mcp_watcher(self.clone())
    }

    pub(crate) fn has_file_parsers(&self) -> bool {
        !self.registry.all_file_parsers().is_empty()
    }

    pub(crate) fn parser_registry(&self) -> &ParserRegistry {
        self.registry.as_ref()
    }

    pub(crate) fn current_watch_target(&self) -> Option<WorkspacePaths> {
        self.watcher_target.read().ok().and_then(|g| g.clone())
    }

    fn set_watch_target(&self, paths: &WorkspacePaths) {
        if let Ok(mut guard) = self.watcher_target.write() {
            let changed = match guard.as_ref() {
                Some(cur) => cur.root != paths.root || cur.db_path != paths.db_path,
                None => true,
            };
            if changed {
                *guard = Some(paths.clone());
            }
        }
    }

    /// Serialized incremental refresh of `paths.db_path` against `paths.root`.
    /// No-op when the workspace has no changes (~30–50ms cache hit) or when no parsers are registered.
    pub(crate) fn refresh_workspace_if_needed(
        &self,
        paths: &WorkspacePaths,
    ) -> Result<Option<IndexStats>, String> {
        if !self.has_file_parsers() || !paths.root.is_dir() {
            return Ok(None);
        }
        let _guard = self
            .scan_lock
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let mut opts = IndexOptions::for_existing_db(&paths.root, &paths.db_path);
        opts.clear = false;
        opts.progress = None;
        let semantics = SemanticsRegistry::with_all_platforms();
        let indexer = IndexerV2::new(self.registry.as_ref(), &semantics);
        indexer
            .scan(&opts)
            .map(Some)
            .map_err(|e| format!("Incremental refresh failed: {e}"))
    }

    /// Updates MCP client root URIs (e.g. from `initialize` or `roots/list`).
    pub fn set_client_roots(&self, roots: Vec<String>) {
        if let Ok(mut guard) = self.client_roots.write() {
            *guard = roots.clone();
        }
        if self.default_workspace.is_none() && self.default_db.is_none() {
            let mut indexed: Vec<WorkspacePaths> = Vec::new();
            let mut seen_roots: HashSet<String> = HashSet::new();
            for raw_uri in &roots {
                let Some(local) = convert_file_uri_to_path(raw_uri) else {
                    continue;
                };
                if !local.is_dir() {
                    continue;
                }
                if let Some(ws) = find_workspace_in_dir(&local) {
                    let norm = std::fs::canonicalize(&ws.root)
                        .unwrap_or_else(|_| ws.root.clone())
                        .to_string_lossy()
                        .to_ascii_lowercase();
                    if seen_roots.insert(norm) {
                        indexed.push(ws);
                    }
                }
            }
            if indexed.len() == 1
                && let Some(ws) = indexed.into_iter().next()
            {
                self.set_watch_target(&ws);
            }
        }
    }

    fn resolve_or_standby(&self, args: &Value) -> Result<Option<WorkspacePaths>, CallToolResult> {
        if let Some(ws_raw) = str_arg(args, "workspacePath") {
            if ws_raw.contains("${") {
                return Err(CallToolResult::error(format!(
                    "Unexpanded placeholder '{ws_raw}' cannot be used as 'workspacePath'."
                )));
            }
            let ws_path = PathBuf::from(ws_raw);
            let resolved = if self.default_workspace.is_none() && self.default_db.is_none() {
                find_workspace_in_dir(&ws_path).ok_or_else(|| {
                    format!("No indexed CodeExplorer workspace found at '{ws_raw}'.")
                })
            } else {
                resolve_workspace(None, Some(&ws_path))
            };
            return match resolved {
                Ok(paths) => {
                    if let Ok(mut guard) = self.sticky_workspace.write() {
                        *guard = Some(paths.root.clone());
                    }
                    self.set_watch_target(&paths);
                    Ok(Some(paths))
                }
                Err(msg) => Err(CallToolResult::error(msg)),
            };
        }

        if self.default_workspace.is_some() || self.default_db.is_some() {
            return resolve_workspace(self.default_db.as_deref(), self.default_workspace.as_deref())
                .map(|paths| {
                    self.set_watch_target(&paths);
                    Some(paths)
                })
                .map_err(CallToolResult::error);
        }

        // Standby mode: check live MCP client roots first.
        let roots_snapshot = self
            .client_roots
            .read()
            .map(|g| g.clone())
            .unwrap_or_default();
        if !roots_snapshot.is_empty() {
            let mut indexed: Vec<WorkspacePaths> = Vec::new();
            let mut seen_roots: HashSet<String> = HashSet::new();
            for raw_uri in &roots_snapshot {
                let Some(local) = convert_file_uri_to_path(raw_uri) else {
                    continue;
                };
                if !local.is_dir() {
                    continue;
                }
                if let Some(ws) = find_workspace_in_dir(&local) {
                    let norm = std::fs::canonicalize(&ws.root)
                        .unwrap_or_else(|_| ws.root.clone())
                        .to_string_lossy()
                        .to_ascii_lowercase();
                    if seen_roots.insert(norm) {
                        indexed.push(ws);
                    }
                }
            }
            if indexed.len() == 1 {
                let ws = indexed.into_iter().next();
                if let Some(ref paths) = ws {
                    self.set_watch_target(paths);
                }
                return Ok(ws);
            }
            if indexed.len() > 1 {
                let names: Vec<String> = indexed
                    .iter()
                    .map(|w| w.root.display().to_string())
                    .collect();
                return Err(CallToolResult::error(format!(
                    "Multiple indexed CodeExplorer workspaces are open in client roots ({}). Specify 'workspacePath' on the tool call to select one.",
                    names.join(", ")
                )));
            }
        }

        // Fall back to sticky workspace bound earlier in this session.
        let sticky_opt = self
            .sticky_workspace
            .read()
            .ok()
            .and_then(|g| g.clone());
        if let Some(sticky) = sticky_opt
            && sticky.is_dir()
            && let Some(ws) = find_workspace_in_dir(&sticky)
        {
            return Ok(Some(ws));
        }

        Ok(None)
    }

    fn open_store_or_standby(
        &self,
        args: &Value,
    ) -> Result<Option<(WorkspacePaths, GraphStore)>, CallToolResult> {
        let Some(paths) = self.resolve_or_standby(args)? else {
            return Ok(None);
        };
        let store = GraphStore::open_read_only(&paths.db_path)
            .map_err(|e| CallToolResult::error(format!("Failed to open {}: {e}", paths.db_path.display())))?;
        Ok(Some((paths, store)))
    }

    fn resolve_scan_root(&self, args: &Value) -> Result<Option<PathBuf>, CallToolResult> {
        if let Some(ws_raw) = str_arg(args, "workspacePath") {
            if ws_raw.contains("${") {
                return Err(CallToolResult::error(format!(
                    "Unexpanded placeholder '{ws_raw}' cannot be used as 'workspacePath'."
                )));
            }
            return Ok(Some(PathBuf::from(ws_raw)));
        }
        if let Some(ref ws) = self.default_workspace {
            return Ok(Some(ws.clone()));
        }
        let roots_snapshot = self
            .client_roots
            .read()
            .map(|g| g.clone())
            .unwrap_or_default();
        let valid_roots: Vec<PathBuf> = roots_snapshot
            .iter()
            .filter_map(|raw_uri| convert_file_uri_to_path(raw_uri))
            .filter(|p| p.is_dir())
            .collect();
        if valid_roots.len() == 1 {
            return Ok(valid_roots.into_iter().next());
        }
        if valid_roots.len() > 1 {
            let names: Vec<String> = valid_roots.iter().map(|p| p.display().to_string()).collect();
            return Err(CallToolResult::error(format!(
                "Multiple client roots are open ({}). Specify 'workspacePath' to choose which workspace to scan.",
                names.join(", ")
            )));
        }
        let sticky_opt = self
            .sticky_workspace
            .read()
            .ok()
            .and_then(|g| g.clone());
        if let Some(sticky) = sticky_opt
            && sticky.is_dir()
        {
            return Ok(Some(sticky));
        }
        Ok(None)
    }

    fn handle_get_architecture_map(&self, args: &Value) -> CallToolResult {
        let project_filter = str_arg(args, "projectName");
        let raw_format = str_arg(args, "format");
        let raw_view = str_arg(args, "view");
        let norm_view = raw_view.map(|s| s.trim().to_ascii_lowercase());
        let is_class_map = matches!(
            norm_view.as_deref(),
            Some("class-map" | "class_map" | "classes")
        );
        let view_kind = resolve_architecture_view_kind(norm_view.as_deref());
        let include_libraries = bool_arg(args, "includeLibraries", false);

        let (_, store) = require_store!(self, args);

        let svc = AnalysisService::new(&store);
        if let Some(diag_fmt) = DiagramFormat::from_opt(raw_format) {
            if is_class_map {
                return match svc.export_class_map_mermaid(project_filter) {
                    Ok(dsl) => CallToolResult::text(dsl),
                    Err(e) => CallToolResult::error(e.to_string()),
                };
            }
            if diag_fmt == DiagramFormat::Mermaid {
                match view_kind {
                    ArchitectureViewKind::DatabaseMap => {
                        return match svc.export_database_map_mermaid() {
                            Ok(dsl) => CallToolResult::text(dsl),
                            Err(e) => CallToolResult::error(e.to_string()),
                        };
                    }
                    ArchitectureViewKind::Tiers => {
                        return match svc.export_layers_mermaid(project_filter, include_libraries) {
                            Ok(dsl) => CallToolResult::text(dsl),
                            Err(e) => CallToolResult::error(e.to_string()),
                        };
                    }
                    ArchitectureViewKind::ProjectMap => {
                        return match svc.export_project_map_mermaid(project_filter) {
                            Ok(dsl) => CallToolResult::text(dsl),
                            Err(e) => CallToolResult::error(e.to_string()),
                        };
                    }
                    _ => {}
                }
            }
            let diag_type = if view_kind == ArchitectureViewKind::Clusters {
                DiagramType::BoundedContexts
            } else {
                DiagramType::from_opt(raw_view)
            };
            return match svc.export_diagram(diag_fmt, diag_type, project_filter, include_libraries)
            {
                Ok(dsl) => CallToolResult::text(dsl),
                Err(e) => CallToolResult::error(e.to_string()),
            };
        }

        let fmt = OutputFormat::Yaml;
        if is_class_map {
            return match svc.build_class_map_view(project_filter) {
                Ok(val) => format_analysis(&val, fmt),
                Err(e) => CallToolResult::error(e.to_string()),
            };
        }

        if view_kind == ArchitectureViewKind::Overview && !include_libraries {
            return match svc.architecture_map(project_filter) {
                Ok(report) => format_analysis(&report, fmt),
                Err(e) => CallToolResult::error(e.to_string()),
            };
        }

        match svc.architecture_view(view_kind, project_filter, include_libraries) {
            Ok(val) => format_analysis(&val, fmt),
            Err(e) => CallToolResult::error(e.to_string()),
        }
    }

    fn handle_get_project_dependencies(&self, args: &Value) -> CallToolResult {
        let project_filter = str_arg(args, "projectFilter");
        let scope = DependencyScope::parse(str_arg(args, "type").unwrap_or("all"));
        let limit = usize_arg(args, "limit", 50, 1, 500);

        let (_, store) = require_store!(self, args);

        let svc = AnalysisService::new(&store);
        match svc.project_dependencies(project_filter, scope, limit) {
            Ok(report) => format_analysis(&report, OutputFormat::Yaml),
            Err(e) => CallToolResult::error(e.to_string()),
        }
    }

    fn handle_graph_grep(&self, args: &Value) -> CallToolResult {
        let Some(query) = str_arg(args, "query") else {
            return CallToolResult::error("Missing 'query' argument.");
        };
        let view = match str_arg(args, "view") {
            Some(v) => match ce_storage::GraphGrepView::parse(v) {
                Ok(parsed) => parsed,
                Err(e) => return CallToolResult::error(e),
            },
            None => ce_storage::GraphGrepView::Files,
        };
        let kind = match str_arg(args, "kind") {
            Some(k) => match ce_storage::GraphGrepKind::parse(k) {
                Ok(parsed) => parsed,
                Err(e) => return CallToolResult::error(e),
            },
            None => ce_storage::GraphGrepKind::Any,
        };
        let scope = match str_arg(args, "scope") {
            Some(s) => match ce_storage::GraphGrepScope::parse(s) {
                Ok(parsed) => parsed,
                Err(e) => return CallToolResult::error(e),
            },
            None => ce_storage::GraphGrepScope::Production,
        };
        let path_prefix = str_arg(args, "pathPrefix").map(ToOwned::to_owned);
        let limit = usize_arg(args, "limit", 100, 1, 500);

        let paths = match self.resolve_or_standby(args) {
            Ok(Some(p)) => p,
            Ok(None) => return CallToolResult::text(crate::toon_yaml::STANDBY_MESSAGE_YAML),
            Err(err) => return err,
        };

        let index_fresh = self.refresh_workspace_if_needed(&paths).is_ok();
        let store = match GraphStore::open_read_only(&paths.db_path) {
            Ok(s) => s,
            Err(e) => return CallToolResult::error(format!("Failed to open graph DB: {e}")),
        };

        let req = ce_storage::GraphGrepRequest {
            query: query.to_owned(),
            view,
            kind,
            scope,
            path_prefix,
            limit,
        };
        let resp = match store.graph_grep(&req) {
            Ok(r) => r,
            Err(e) => return CallToolResult::error(e.to_string()),
        };

        // Lazily load `.ce/gates/*.yaml` scope metadata ONLY when there are shown hits (zero Cypher execution).
        let gate_hints = if !resp.files.is_empty() || !resp.symbols.is_empty() {
            load_lazy_gate_badge_hints(&paths.root)
        } else {
            Vec::new()
        };

        CallToolResult::text(format_graph_grep_wire(&resp, index_fresh, &gate_hints))
    }

    fn handle_find_symbol(&self, args: &Value) -> CallToolResult {
        let Some(name) = str_arg(args, "name") else {
            return CallToolResult::error("Missing 'name' argument.");
        };
        let kind_filter = str_arg(args, "symbolType");
        let project_filter = str_arg(args, "projectFilter");
        let mode = str_arg(args, "matchMode").or_else(|| str_arg(args, "mode"));
        let limit = usize_arg(args, "limit", 50, 1, 500);

        let (_, store) = require_store!(self, args);

        let svc = AnalysisService::new(&store);
        match svc.find_symbol_with_mode(name, kind_filter, project_filter, mode, limit) {
            Ok(report) => format_analysis(&report, OutputFormat::Yaml),
            Err(e) => CallToolResult::error(e.to_string()),
        }
    }

    fn handle_get_call_chain(&self, args: &Value) -> CallToolResult {
        let Some(start) = str_arg(args, "startFunction") else {
            return CallToolResult::error("Missing 'startFunction' argument.");
        };
        let Some(end) = str_arg(args, "endFunction") else {
            return CallToolResult::error("Missing 'endFunction' argument.");
        };
        let max_depth = usize_arg(args, "maxDepth", 5, 1, 10);

        let (_, store) = require_store!(self, args);

        let svc = AnalysisService::new(&store);
        match svc.call_chain(start, end, max_depth) {
            Ok(report) => format_analysis(&report, OutputFormat::Yaml),
            Err(e) => CallToolResult::error(e.to_string()),
        }
    }

    fn handle_get_callers(&self, args: &Value) -> CallToolResult {
        let Some(target) = str_arg(args, "target")
            .or_else(|| str_arg(args, "name"))
            .or_else(|| str_arg(args, "symbol"))
        else {
            return CallToolResult::error("Missing 'target' argument.");
        };
        let effective_target = match str_arg(args, "methodName") {
            Some(method) if !target.contains('.') => format!("{target}.{method}"),
            _ => target.to_owned(),
        };
        let include_tests = bool_arg(args, "includeTests", false);
        let file = str_arg(args, "file");
        let project = str_arg(args, "project");
        let allow_all = bool_arg(args, "all", false);
        let limit = usize_arg(args, "limit", 100, 1, 500);

        let paths = match self.resolve_or_standby(args) {
            Ok(Some(p)) => p,
            Ok(None) => return CallToolResult::text(crate::toon_yaml::STANDBY_MESSAGE_YAML),
            Err(err) => return err,
        };
        let index_fresh = self.refresh_workspace_if_needed(&paths).is_ok();
        let store = match GraphStore::open_read_only(&paths.db_path) {
            Ok(s) => s,
            Err(e) => return CallToolResult::error(format!("Failed to open graph DB: {e}")),
        };

        let svc = AnalysisService::new(&store);
        match svc.callers_scoped(&effective_target, file, project, allow_all, include_tests, limit) {
            Ok(report) => {
                let truncated = report.more_callers > 0;
                let shown = report.callers.len();
                let header = format!(
                    "# STATUS: total_count={} shown={} truncated={} exhaustive={} index_fresh={}\n",
                    report.total_callers, shown, truncated, !truncated, index_fresh
                );
                match format_report(&report, OutputFormat::Yaml) {
                    Ok(body) => CallToolResult::text(format!("{header}{body}")),
                    Err(e) => CallToolResult::error(e.to_string()),
                }
            }
            Err(e) => CallToolResult::error(e.to_string()),
        }
    }

    fn handle_analyze_code_impact(&self, args: &Value) -> CallToolResult {
        let Some(symbol) = str_arg(args, "symbolName")
            .or_else(|| str_arg(args, "symbol"))
            .or_else(|| str_arg(args, "name"))
        else {
            return CallToolResult::error("Missing 'symbolName' argument.");
        };
        let file = str_arg(args, "file");
        let project = str_arg(args, "project");
        let allow_all = bool_arg(args, "all", false);
        let max_depth = usize_arg(args, "maxDepth", 5, 1, 10);
        let limit = usize_arg(args, "limit", 100, 1, 500);

        let (_, store) = require_store!(self, args);

        let svc = AnalysisService::new(&store);
        match svc.analyze_code_impact_scoped(symbol, file, project, allow_all, max_depth, limit) {
            Ok(report) => format_analysis(&report, OutputFormat::Yaml),
            Err(e) => CallToolResult::error(e.to_string()),
        }
    }

    fn handle_inspect_data_lineage(&self, args: &Value) -> CallToolResult {
        let Some(table_name) = str_arg(args, "tableName") else {
            return CallToolResult::error("Missing 'tableName' argument.");
        };

        let paths = match self.resolve_or_standby(args) {
            Ok(Some(p)) => p,
            Ok(None) => return CallToolResult::text(crate::toon_yaml::STANDBY_MESSAGE_YAML),
            Err(err) => return err,
        };
        let index_fresh = self.refresh_workspace_if_needed(&paths).is_ok();
        let store = match GraphStore::open_read_only(&paths.db_path) {
            Ok(s) => s,
            Err(e) => return CallToolResult::error(format!("Failed to open graph DB: {e}")),
        };

        let svc = AnalysisService::new(&store);
        match svc.inspect_data_lineage(table_name) {
            Ok(report) => {
                let total_writers: usize = report.tables.iter().map(|t| t.writers.len()).sum();
                let total_readers: usize = report.tables.iter().map(|t| t.readers.len()).sum();
                let header = format!(
                    "# STATUS: tables_matched={} total_writers={} total_readers={} truncated=false exhaustive=true index_fresh={}\n",
                    report.tables_matched, total_writers, total_readers, index_fresh
                );
                match format_report(&report, OutputFormat::Yaml) {
                    Ok(body) => CallToolResult::text(format!("{header}{body}")),
                    Err(e) => CallToolResult::error(e.to_string()),
                }
            }
            Err(e) => CallToolResult::error(e.to_string()),
        }
    }

    fn handle_get_affected_tests(&self, args: &Value) -> CallToolResult {
        let mut owned_files: Vec<String> = Vec::new();
        if let Some(fp) = str_arg(args, "filePath") {
            owned_files.push(fp.to_owned());
        }
        if let Some(arr) = args.get("filePaths").and_then(Value::as_array) {
            for item in arr {
                if let Some(s) = item.as_str().filter(|s| !s.trim().is_empty()) {
                    owned_files.push(s.to_owned());
                }
            }
        }
        if let Some(diff) = str_arg(args, "gitDiff") {
            owned_files.extend(handlers_extended::extract_paths_from_git_diff(diff));
        }
        let mut symbols: Vec<&str> = Vec::new();
        if let Some(sym) = str_arg(args, "symbolName") {
            symbols.push(sym);
        }

        let (_, store) = require_store!(self, args);

        // Static coverage mode when projectName / pathPrefix / coverageStatus is provided without change selectors.
        if owned_files.is_empty() && symbols.is_empty() {
            let project_name = str_arg(args, "projectName");
            let path_prefix = str_arg(args, "pathPrefix");
            let coverage_status = str_arg(args, "coverageStatus");
            if project_name.is_none() && path_prefix.is_none() && coverage_status.is_none() {
                return CallToolResult::error(
                    "Provide at least one of 'filePath', 'filePaths', 'gitDiff', 'symbolName', or coverage filters ('projectName', 'pathPrefix', 'coverageStatus').",
                );
            }
            let limit = usize_arg(args, "limit", 100, 1, 500);
            let svc = AnalysisService::new(&store);
            return match svc.static_test_coverage(project_name, path_prefix, coverage_status, limit)
            {
                Ok(report) => format_analysis(&report, OutputFormat::Yaml),
                Err(e) => CallToolResult::error(e.to_string()),
            };
        }

        let files: Vec<&str> = owned_files.iter().map(String::as_str).collect();
        let max_depth = usize_arg(args, "maxDepth", 6, 1, 12);
        let svc = AnalysisService::new(&store);
        match svc.affected_tests(&files, &symbols, max_depth) {
            Ok(report) => format_analysis(&report, OutputFormat::Yaml),
            Err(e) => CallToolResult::error(e.to_string()),
        }
    }

    fn handle_get_taxonomy(&self, args: &Value) -> CallToolResult {
        if let Some(kind_str) = str_arg(args, "kind") {
            return match NodeKind::from_label(kind_str) {
                Some(kind) => {
                    let payload = crate::taxonomy_meta::build_kind_definition_payload(kind);
                    format_yaml(&payload)
                }
                None => CallToolResult::error(format!("Unknown ontology node kind: '{kind_str}'")),
            };
        }

        let status_only = bool_arg(args, "statusOnly", false);

        let (paths, store) = require_store!(self, args);

        if status_only {
            let db_bytes = std::fs::metadata(&paths.db_path)
                .map(|m| m.len())
                .unwrap_or(0);
            let db_size_mb = ((db_bytes as f64) / (1024.0 * 1024.0) * 100.0).round() / 100.0;
            let empty_params = BTreeMap::new();
            let projects: Vec<Value> = store
                .execute_cypher(
                    "MATCH (p:Project) RETURN p.name, p.language, p.path ORDER BY p.name LIMIT 500",
                    &empty_params,
                )
                .map(|r| {
                    r.rows
                        .into_iter()
                        .map(|row| {
                            let lang = row.get(1).and_then(Value::as_str).unwrap_or("");
                            json!({
                                "name": row.first().and_then(Value::as_str).unwrap_or(""),
                                "language": lang,
                                "type": lang,
                                "path": row.get(2).and_then(Value::as_str).unwrap_or(""),
                            })
                        })
                        .collect()
                })
                .unwrap_or_default();
            let mut node_counts = Map::new();
            let mut total_nodes = 0u64;
            if let Ok((tot, counts)) = store.get_node_kind_counts() {
                total_nodes = tot;
                for (kind, _, count) in counts {
                    node_counts.insert(kind, json!(count));
                }
            }
            let total_edges = store.get_graph_counts().map(|(_, e)| e).unwrap_or(0);
            let workspace_name = store
                .get_metadata("workspace_name")
                .ok()
                .flatten()
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| {
                    paths
                        .root
                        .file_name()
                        .and_then(|n| n.to_str())
                        .unwrap_or("workspace")
                        .to_owned()
                });
            let last_updated = store
                .get_metadata("last_updated_utc")
                .ok()
                .flatten()
                .or_else(|| store.get_metadata("indexed_at_utc").ok().flatten())
                .unwrap_or_default();
            let custom_queries_count = std::fs::read_dir(
                ce_storage::resolve_ce_data_dir(&paths.root).join("queries"),
            )
            .ok()
            .into_iter()
            .flatten()
            .flatten()
            .filter(|e| e.path().extension().and_then(|x| x.to_str()) == Some("cypher"))
            .count();
            let status = json!({
                "status": "ready",
                "workspaceName": workspace_name,
                "workspacePath": paths.root.display().to_string(),
                "dbPath": paths.db_path.display().to_string(),
                "databaseSizeBytes": db_bytes,
                "databaseSizeMb": db_size_mb,
                "schemaVersion": store.schema_version(),
                "lastUpdated": last_updated,
                "totalNodes": total_nodes,
                "totalEdges": total_edges,
                "projects": projects,
                "nodeCounts": node_counts,
                "customQueriesCount": custom_queries_count,
            });
            return format_yaml(&status);
        }

        match store.get_taxonomy() {
            Ok(tax) => CallToolResult::text(crate::taxonomy_meta::format_taxonomy_yaml(&tax)),
            Err(e) => CallToolResult::error(e.to_string()),
        }
    }

    fn handle_execute_cypher(&self, args: &Value) -> CallToolResult {
        if bool_arg(args, "listSaved", false) {
            let paths = require_paths!(self, args);
            return handlers_extended::list_saved_queries(&paths);
        }

        let (paths, store) = require_store!(self, args);

        let query_owned = if let Some(saved) = str_arg(args, "savedQuery") {
            match handlers_extended::load_saved_query(&paths, saved) {
                Ok(q) => q,
                Err(e) => return CallToolResult::error(e),
            }
        } else if let Some(q) = str_arg(args, "query") {
            q.to_owned()
        } else {
            return CallToolResult::error(
                "Provide 'query', 'savedQuery', or set 'listSaved: true'.",
            );
        };

        let parsed_params = handlers_extended::parse_cypher_parameters(args.get("parameters"));
        let mut params = BTreeMap::new();
        for (k, v) in parsed_params {
            params.insert(k, v);
        }

        match store.execute_cypher(&query_owned, &params) {
            Ok(res) => CallToolResult::text(crate::toon_yaml::serialize_cypher_result_yaml(&res)),
            Err(e) => CallToolResult::error(e.to_string()),
        }
    }

    fn handle_check_semantic_gates(&self, args: &Value) -> CallToolResult {
        let list_only = bool_arg(args, "listOnly", false);
        let gate_id = str_arg(args, "gateId");
        let include_tolerated = bool_arg(args, "includeTolerated", false);
        let limit = usize_arg(args, "limit", 50, 1, 500);
        let offset = usize_arg(args, "offset", 0, 0, 100_000);
        let project_filter = str_arg(args, "projectFilter")
            .or_else(|| str_arg(args, "projectName"))
            .or_else(|| str_arg(args, "project"));
        let file_filter = str_arg(args, "fileFilter");
        let symbol_filter = str_arg(args, "symbolFilter");
        let target_filter = str_arg(args, "targetFilter");
        let auto_scan = bool_arg(args, "autoScan", true);

        if let Some(anomalies_mode) = str_arg(args, "anomalies") {
            let paths = require_paths!(self, args);
            if auto_scan {
                let _ = self.refresh_workspace_if_needed(&paths);
            }
            let store = match GraphStore::open_read_only(&paths.db_path) {
                Ok(s) => s,
                Err(e) => {
                    return CallToolResult::error(format!(
                        "Failed to open {}: {e}",
                        paths.db_path.display()
                    ));
                }
            };
            return handlers_extended::check_structural_anomalies(
                &store,
                anomalies_mode,
                str_arg(args, "projectName"),
                limit,
            );
        }

        let filter = GateFilter {
            scope: str_arg(args, "scope").map(InvariantScope::from_lenient),
            dimension: str_arg(args, "dimension").map(InvariantDimension::from_lenient),
            category: str_arg(args, "category").map(GateCategory::from_lenient),
            platform: str_arg(args, "platform").map(ToOwned::to_owned),
        };

        if list_only {
            let paths = require_paths!(self, args);
            let repo = FileGateRepository::new(&paths.root);
            return match repo.get_all_gates() {
                Ok(gates) => {
                    let listed: Vec<Value> = gates
                        .into_iter()
                        .filter(|g| filter.matches(g))
                        .map(|g| {
                            let coord = format!(
                                "[{}, {}]",
                                g.scope.as_str().chars().next().unwrap_or('M'),
                                g.dimension.as_str().chars().next().unwrap_or('R')
                            );
                            json!({
                                "id": g.id,
                                "category": g.category.as_str(),
                                "platform": g.platform,
                                "scope": g.scope.as_str(),
                                "dimension": g.dimension.as_str(),
                                "coordinate": coord,
                                "name": g.name,
                                "severity": g.severity,
                                "description": g.description,
                                "remediation": g.remediation,
                            })
                        })
                        .collect();
                    format_yaml(&json!({
                        "totalGates": listed.len(),
                        "gates": listed,
                    }))
                }
                Err(e) => CallToolResult::error(e.to_string()),
            };
        }

        let paths = require_paths!(self, args);
        if auto_scan {
            let _ = self.refresh_workspace_if_needed(&paths);
        }
        let store = match GraphStore::open_read_only(&paths.db_path) {
            Ok(s) => s,
            Err(e) => {
                return CallToolResult::error(format!(
                    "Failed to open {}: {e}",
                    paths.db_path.display()
                ));
            }
        };
        let project_scope = project_filter
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|p| ce_gates::ProjectViolationScope::resolve(&store, p));
        let violation_filter = ce_gates::ViolationScopeFilter {
            project: project_scope.as_ref(),
            file: file_filter,
            symbol: symbol_filter,
            target: target_filter,
        };

        if let Some(id) = gate_id {
            let engine = GateExecutionEngine::new(&store, &paths.root);
            let gate = match engine.repository().get_gate_by_id(id) {
                Ok(Some(g)) => g,
                Ok(None) => return CallToolResult::error(format!("Gate '{id}' not found.")),
                Err(e) => return CallToolResult::error(e.to_string()),
            };
            let mut res = engine.check_gate(&gate);
            ce_gates::filter_gate_result(&mut res, &violation_filter);
            let summary = format_single_gate_result(&res, include_tolerated, offset, limit);
            return format_yaml(&summary);
        }

        match GateExecutionEngine::check_all_filtered(&store, &paths.root, &filter) {
            Ok(raw_report) => {
                let report = ce_gates::filter_gate_report(raw_report, &violation_filter);
                let mut summary = format_gate_report(&report, include_tolerated, offset, limit);
                if let Some(gb) = str_arg(args, "groupBy") {
                    let grouped =
                        ce_gates::group_report_violations(&report, gb, include_tolerated);
                    summary["grouped_by"] = json!(gb);
                    summary["groups"] = json!(grouped);
                }
                format_yaml(&summary)
            }
            Err(e) => CallToolResult::error(e.to_string()),
        }
    }

    fn handle_scan_workspace(&self, args: &Value) -> CallToolResult {
        let base_root = match self.resolve_scan_root(args) {
            Ok(Some(p)) => p,
            Ok(None) => return CallToolResult::text(crate::toon_yaml::STANDBY_MESSAGE_YAML),
            Err(err) => return err,
        };
        let mut root = base_root.clone();

        if let Some(sub) = str_arg(args, "path") {
            let sub_path = PathBuf::from(sub);
            root = if sub_path.is_absolute() {
                sub_path
            } else {
                root.join(sub_path)
            };
        }

        let out_db = str_arg(args, "outputDb")
            .map(PathBuf::from)
            .unwrap_or_else(|| {
                ce_storage::resolve_ce_data_dir(&root).join(ce_storage::GRAPH_DB_FILE)
            });
        let clear = bool_arg(args, "clear", false);
        let mut opts = if clear {
            IndexOptions::from_workspace_settings(&root, &out_db)
        } else {
            IndexOptions::for_existing_db(&root, &out_db)
        };
        opts.clear = clear;
        if let Some(raw_ki) = str_arg(args, "keyIndex") {
            match ce_indexing::KeyIndexMode::parse(raw_ki) {
                Ok(mode) => opts.parsing.key_index = mode,
                Err(e) => return CallToolResult::error(e),
            }
        }
        opts.progress = None;
        let _guard = self
            .scan_lock
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let semantics = SemanticsRegistry::with_all_platforms();
        let indexer = IndexerV2::new(self.registry.as_ref(), &semantics);
        match indexer.scan(&opts) {
            Ok(stats) => {
                if let Ok(mut guard) = self.sticky_workspace.write() {
                    *guard = Some(base_root.clone());
                }
                self.set_watch_target(&WorkspacePaths {
                    root: base_root,
                    db_path: out_db,
                });
                format_yaml(&stats)
            }
            Err(e) => CallToolResult::error(format!("Scan failed: {e}")),
        }
    }

    fn handle_get_task_context(&self, args: &Value) -> CallToolResult {
        let Some(query) = str_arg(args, "query") else {
            return CallToolResult::error("Missing 'query' argument.");
        };

        let (paths, store) = require_store!(self, args);

        let mut req = ContextPackRequest::new(query);
        if let Some(max_anchors) = args.get("maxAnchors").and_then(Value::as_u64) {
            req.max_anchors = (max_anchors as usize).clamp(3, 15);
        }
        req.include_gates = bool_arg(args, "includeGates", true);
        if req.include_gates {
            req.gate_rules = load_context_gate_rules(&paths.root);
        }
        let project_filter = str_arg(args, "projectFilter");
        let include_tests = bool_arg(args, "includeTests", false);

        let svc = AnalysisService::new(&store);
        match svc.build_task_context_pack_filtered(&req, project_filter, include_tests) {
            Ok(pack) => format_yaml(&pack),
            Err(e) => CallToolResult::error(e.to_string()),
        }
    }
    fn handle_fetch_code_snippets(&self, args: &Value) -> CallToolResult {
        let Some(nodes_yaml) = str_arg(args, "nodes") else {
            return CallToolResult::error("Missing 'nodes' argument.");
        };
        let paths = require_paths!(self, args);
        handlers_extended::fetch_code_snippets(&paths, self.registry.as_ref(), nodes_yaml)
    }

    fn handle_get_file_outline(&self, args: &Value) -> CallToolResult {
        let Some(file_path) = str_arg(args, "filePath") else {
            return CallToolResult::error("Missing 'filePath' argument.");
        };
        let (paths, store) = require_store!(self, args);
        handlers_extended::get_file_outline(&store, &paths, file_path)
    }

    fn handle_get_service_contracts(&self, args: &Value) -> CallToolResult {
        let Some(service_name) = str_arg(args, "serviceName") else {
            return CallToolResult::error("Missing 'serviceName' argument.");
        };
        let direction = str_arg(args, "direction").unwrap_or("all");
        let entry_point = str_arg(args, "entryPoint");
        let max_depth = usize_arg(args, "maxDepth", 3, 1, 10);
        let (_, store) = require_store!(self, args);
        handlers_extended::get_service_contracts_with_registry(
            &store,
            self.registry.as_ref(),
            service_name,
            direction,
            entry_point,
            max_depth,
        )
    }

    fn handle_get_workspace_clusters(&self, args: &Value) -> CallToolResult {
        let cluster_name = str_arg(args, "clusterName");
        let seeds: Vec<String> = args
            .get("seeds")
            .and_then(Value::as_array)
            .map(|arr| {
                arr.iter()
                    .filter_map(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_owned)
                    .collect()
            })
            .unwrap_or_default();
        let resolution = args
            .get("resolution")
            .and_then(Value::as_f64)
            .unwrap_or(1.0)
            .clamp(0.1, 5.0);
        let hub_threshold = args
            .get("hubThreshold")
            .and_then(Value::as_f64)
            .unwrap_or(0.15)
            .clamp(0.0, 1.0);
        let max_units = usize_arg(args, "maxUnits", 10, 1, 100);
        let (paths, store) = require_store!(self, args);
        handlers_extended::get_workspace_clusters(
            &store,
            Some(&paths.root),
            cluster_name,
            &seeds,
            resolution,
            hub_threshold,
            max_units,
        )
    }

    fn resolve_blueprint_file(&self, args: &Value) -> Result<Option<PathBuf>, CallToolResult> {
        if let Some(bp_arg) = str_arg(args, "blueprintPath") {
            let p = PathBuf::from(bp_arg);
            if p.is_file() {
                return Ok(Some(p));
            }
            let cand = ce_storage::resolve_ce_data_dir(&p).join("blueprint.yaml");
            if cand.is_file() {
                return Ok(Some(cand));
            }
            return Err(CallToolResult::error(format!(
                "Blueprint file not found at '{}'",
                p.display()
            )));
        }
        if let Some(tgt) = str_arg(args, "targetWorkspacePath") {
            let cand =
                ce_storage::resolve_ce_data_dir(std::path::Path::new(tgt)).join("blueprint.yaml");
            if cand.is_file() {
                return Ok(Some(cand));
            }
        }
        let Some(paths) = self.resolve_or_standby(args)? else {
            return Ok(None);
        };
        let cand = ce_storage::resolve_ce_data_dir(&paths.root).join("blueprint.yaml");
        if cand.is_file() {
            Ok(Some(cand))
        } else {
            Err(CallToolResult::error(format!(
                "No blueprint.yaml found at '{}'. Run action='extract' first.",
                cand.display()
            )))
        }
    }

    fn handle_manage_service_blueprint(&self, args: &Value) -> CallToolResult {
        let Some(action) = str_arg(args, "action") else {
            return CallToolResult::error("Missing required 'action' argument.");
        };

        match action {
            "extract" => {
                let (paths, store) = require_store!(self, args);
                let opts = ExtractOptions {
                    target_language: str_arg(args, "targetLanguage").map(str::to_owned),
                    ..ExtractOptions::default()
                };
                let bp = match extract_blueprint(&store, &opts) {
                    Ok(b) => b,
                    Err(e) => return CallToolResult::error(e.to_string()),
                };
                let out_path = str_arg(args, "blueprintPath").map_or_else(
                    || ce_storage::resolve_ce_data_dir(&paths.root).join("blueprint.yaml"),
                    PathBuf::from,
                );
                if let Err(e) = save_blueprint_file(&bp, &out_path) {
                    return CallToolResult::error(e.to_string());
                }
                format_yaml(&json!({
                    "blueprint_path": out_path.display().to_string(),
                    "source_workspace": bp.source.workspace_name,
                    "target_language": bp.target.language,
                    "modules": bp.modules.len(),
                    "spine_concepts": bp.spine.len(),
                    "endpoints": bp.contracts.endpoints.len(),
                    "public_symbols": bp.contracts.public_symbols.len(),
                    "work_units": bp.units.len(),
                    "next_unit": bp.units.first().map(|u| &u.id),
                }))
            }
            "rearchitect" => {
                let bp_path = match self.resolve_blueprint_file(args) {
                    Ok(Some(p)) => p,
                    Ok(None) => return CallToolResult::text(crate::toon_yaml::STANDBY_MESSAGE_YAML),
                    Err(e) => return e,
                };
                let mut bp = match load_blueprint_file(&bp_path) {
                    Ok(b) => b,
                    Err(e) => return CallToolResult::error(e.to_string()),
                };
                let raw_spec = if let Some(inline) = str_arg(args, "specYaml") {
                    inline.to_owned()
                } else if let Some(sp) = str_arg(args, "specPath") {
                    match std::fs::read_to_string(sp) {
                        Ok(s) => s,
                        Err(e) => return CallToolResult::error(format!("Failed to read specPath: {e}")),
                    }
                } else {
                    return CallToolResult::error(
                        "action='rearchitect' requires either 'specYaml' or 'specPath'.",
                    );
                };
                let mut spec: RearchitectSpec = match serde_yaml::from_str(&raw_spec) {
                    Ok(s) => s,
                    Err(e) => return CallToolResult::error(format!("Invalid rearchitect YAML: {e}")),
                };
                if let Some(tl) = str_arg(args, "targetLanguage") {
                    spec.target_language = Some(tl.to_owned());
                }
                if let Err(e) = rearchitect_blueprint(&mut bp, &spec) {
                    return CallToolResult::error(e.to_string());
                }
                if let Err(e) = save_blueprint_file(&bp, &bp_path) {
                    return CallToolResult::error(e.to_string());
                }
                format_yaml(&blueprint_status(&bp))
            }
            "dump" => {
                let Some(tgt_raw) = str_arg(args, "targetWorkspacePath") else {
                    return CallToolResult::error(
                        "action='dump' requires 'targetWorkspacePath'.",
                    );
                };
                let bp_path = match self.resolve_blueprint_file(args) {
                    Ok(Some(p)) => p,
                    Ok(None) => return CallToolResult::text(crate::toon_yaml::STANDBY_MESSAGE_YAML),
                    Err(e) => return e,
                };
                let mut bp = match load_blueprint_file(&bp_path) {
                    Ok(b) => b,
                    Err(e) => return CallToolResult::error(e.to_string()),
                };
                let overwrite = bool_arg(args, "overwrite", false);
                match dump_blueprint_structure(&mut bp, &PathBuf::from(tgt_raw), overwrite) {
                    Ok(summary) => format_yaml(&summary),
                    Err(e) => CallToolResult::error(e.to_string()),
                }
            }
            "status" => {
                let bp_path = match self.resolve_blueprint_file(args) {
                    Ok(Some(p)) => p,
                    Ok(None) => return CallToolResult::text(crate::toon_yaml::STANDBY_MESSAGE_YAML),
                    Err(e) => return e,
                };
                match load_blueprint_file(&bp_path) {
                    Ok(bp) => format_yaml(&blueprint_status(&bp)),
                    Err(e) => CallToolResult::error(e.to_string()),
                }
            }
            "next" => {
                let bp_path = match self.resolve_blueprint_file(args) {
                    Ok(Some(p)) => p,
                    Ok(None) => return CallToolResult::text(crate::toon_yaml::STANDBY_MESSAGE_YAML),
                    Err(e) => return e,
                };
                match load_blueprint_file(&bp_path) {
                    Ok(bp) => {
                        if let Some(brief) = next_work_unit(&bp) {
                            format_yaml(&brief)
                        } else {
                            format_yaml(&json!({
                                "status": "complete",
                                "message": "All active WorkUnits in blueprint are verified."
                            }))
                        }
                    }
                    Err(e) => CallToolResult::error(e.to_string()),
                }
            }
            "verify" => {
                let bp_path = match self.resolve_blueprint_file(args) {
                    Ok(Some(p)) => p,
                    Ok(None) => return CallToolResult::text(crate::toon_yaml::STANDBY_MESSAGE_YAML),
                    Err(e) => return e,
                };
                let mut bp = match load_blueprint_file(&bp_path) {
                    Ok(b) => b,
                    Err(e) => return CallToolResult::error(e.to_string()),
                };
                let tgt_dir = str_arg(args, "targetWorkspacePath")
                    .map(PathBuf::from)
                    .or_else(|| {
                        bp_path.parent().and_then(|p| {
                            if p.file_name().is_some_and(|n| n.eq_ignore_ascii_case(ce_storage::CE_DIR)) {
                                p.parent().map(std::path::Path::to_path_buf)
                            } else {
                                Some(p.to_path_buf())
                            }
                        })
                    });

                let Some(target_root) = tgt_dir else {
                    return CallToolResult::error("Could not determine target workspace directory.");
                };
                let target_db =
                    ce_storage::resolve_ce_data_dir(&target_root).join(ce_storage::GRAPH_DB_FILE);

                if bool_arg(args, "scan", false) {
                    let opts = IndexOptions::new(&target_root, &target_db).with_clear(true);
                    let semantics = SemanticsRegistry::with_all_platforms();
                    let indexer = IndexerV2::new(self.registry.as_ref(), &semantics);
                    if let Err(e) = indexer.scan(&opts) {
                        return CallToolResult::error(format!("Target scan failed: {e}"));
                    }
                }

                let store = match GraphStore::open_read_only(&target_db) {
                    Ok(s) => s,
                    Err(e) => {
                        return CallToolResult::error(format!(
                            "Failed to open target graph '{}' (pass scan=true to index first): {e}",
                            target_db.display()
                        ));
                    }
                };

                let unit_id = str_arg(args, "unitId");
                match verify_blueprint(&mut bp, &store, Some(&target_root), unit_id) {
                    Ok(report) => {
                        let _ = save_blueprint_file(&bp, &bp_path);
                        format_yaml(&report)
                    }
                    Err(e) => CallToolResult::error(e.to_string()),
                }
            }
            other => CallToolResult::error(format!(
                "Unsupported blueprint action '{other}'. Expected extract | rearchitect | dump | status | next | verify."
            )),
        }
    }

    fn handle_get_evidence(&self, args: &Value) -> CallToolResult {
        let Some(mode) = str_arg(args, "mode") else {
            return CallToolResult::error(
                "Parameter 'mode' is required ('edge', 'node', or 'database').",
            );
        };
        let (_, store) = require_store!(self, args);
        let limit = usize_arg(args, "limit", 50, 1, 200);
        let as_yaml = str_arg(args, "format")
            .is_some_and(|f| f.eq_ignore_ascii_case("yaml") || f.eq_ignore_ascii_case("yml"));

        match mode.to_ascii_lowercase().as_str() {
            "edge" => {
                let Some(src) = str_arg(args, "sourceId") else {
                    return CallToolResult::error(
                        "Parameter 'sourceId' is required for mode='edge'.",
                    );
                };
                let Some(tgt) = str_arg(args, "targetId") else {
                    return CallToolResult::error(
                        "Parameter 'targetId' is required for mode='edge'.",
                    );
                };
                let edge_kind = str_arg(args, "edgeKind");
                match ce_analysis::get_edge_evidence(
                    &store,
                    &[src.to_owned()],
                    &[tgt.to_owned()],
                    edge_kind,
                    limit,
                ) {
                    Ok(report) => {
                        if as_yaml {
                            format_yaml(&report)
                        } else {
                            CallToolResult::text(ce_analysis::format_edge_evidence_text(&report))
                        }
                    }
                    Err(e) => CallToolResult::error(format!("Edge evidence lookup failed: {e}")),
                }
            }
            "node" => {
                let Some(node_id) = str_arg(args, "nodeId") else {
                    return CallToolResult::error(
                        "Parameter 'nodeId' is required for mode='node'.",
                    );
                };
                let node_kind = str_arg(args, "nodeKind");
                match ce_analysis::get_node_evidence(
                    &store,
                    &[node_id.to_owned()],
                    node_kind,
                    limit,
                ) {
                    Ok(report) => {
                        if as_yaml {
                            format_yaml(&report)
                        } else {
                            CallToolResult::text(ce_analysis::format_node_evidence_text(&report))
                        }
                    }
                    Err(e) => CallToolResult::error(format!("Node evidence lookup failed: {e}")),
                }
            }
            "database" | "db" => {
                let Some(db_id) = str_arg(args, "nodeId").or_else(|| str_arg(args, "targetId"))
                else {
                    return CallToolResult::error(
                        "Parameter 'nodeId' (database name or ID) is required for mode='database'.",
                    );
                };
                let service = str_arg(args, "service").or_else(|| str_arg(args, "sourceId"));
                match ce_analysis::get_database_evidence(&store, db_id, service, limit) {
                    Ok(report) => {
                        if as_yaml {
                            format_yaml(&report)
                        } else {
                            CallToolResult::text(ce_analysis::format_database_evidence_text(&report))
                        }
                    }
                    Err(e) => {
                        CallToolResult::error(format!("Database evidence lookup failed: {e}"))
                    }
                }
            }
            other => CallToolResult::error(format!(
                "Unsupported mode '{other}'. Expected: 'edge', 'node', or 'database'."
            )),
        }
    }

    fn handle_run_architecture_xray(&self, args: &Value) -> CallToolResult {
        let (paths, store) = require_store!(self, args);
        let limit = usize_arg(args, "limit", 10, 1, 50);
        let emit_gates = bool_arg(args, "emitGates", false);
        let project_filter = str_arg(args, "projectFilter")
            .or_else(|| str_arg(args, "projectName"))
            .or_else(|| str_arg(args, "project"))
            .map(ToOwned::to_owned);

        let svc = AnalysisService::new(&store);
        let opts = ce_analysis::xray::XrayOptions {
            limit_per_section: limit,
            project_filter,
        };
        let report = match svc.run_xray(&opts) {
            Ok(r) => r,
            Err(e) => return CallToolResult::error(format!("X-Ray analysis failed: {e}")),
        };

        if emit_gates {
            let gates = report.discovered_gates();
            let ce_dir = ce_storage::resolve_ce_data_dir(&paths.root);
            let out_dir = ce_dir.join("gates").join("discovered");
            if let Err(e) = std::fs::create_dir_all(&out_dir) {
                return CallToolResult::error(format!(
                    "Failed to create {}: {e}",
                    out_dir.display()
                ));
            }
            for spec in &gates {
                let fname = format!("{}.yaml", spec.id.to_ascii_lowercase());
                let dest = out_dir.join(fname);
                let baseline_file = format!("baselines/{}.json", spec.id);
                let indented_query = spec
                    .query
                    .lines()
                    .map(|l| format!("  {l}"))
                    .collect::<Vec<_>>()
                    .join("\n");
                let yaml = format!(
                    "id: {id}\ncategory: Architectural\nplatform: agnostic\nscope: Module\ndimension: {dim}\nname: {name:?}\nseverity: Error\ndescription: {desc:?}\nremediation: {rem:?}\ntarget: {target:?}\nmessage: {msg:?}\nthresholds:\n  warning: 1\n  error: 1\nquery: |\n{indented_query}\nratchet:\n  enabled: true\n  baseline: {baseline_file}\n",
                    id = spec.id,
                    dim = spec.dimension,
                    name = spec.name,
                    desc = spec.description,
                    rem = spec.remediation,
                    target = spec.target,
                    msg = spec.message,
                );
                if let Err(e) = std::fs::write(&dest, yaml) {
                    return CallToolResult::error(format!(
                        "Failed to write {}: {e}",
                        dest.display()
                    ));
                }
            }
        }

        format_yaml(&report)
    }

    fn handle_diagnose_workspace(&self, args: &Value) -> CallToolResult {
        let (paths, store) = require_store!(self, args);
        let issues_only = bool_arg(args, "issuesOnly", false);
        let gaps_only = bool_arg(args, "gapsOnly", false);

        let mut report = Map::new();
        report.insert("workspace".into(), json!(paths.root.display().to_string()));
        report.insert("db_path".into(), json!(paths.db_path.display().to_string()));

        if !issues_only && !gaps_only {
            match store.get_graph_counts() {
                Ok((total_nodes, total_edges)) => {
                    report.insert("total_nodes".into(), json!(total_nodes));
                    report.insert("total_edges".into(), json!(total_edges));
                }
                Err(e) => return CallToolResult::error(e.to_string()),
            }
        }

        if !gaps_only {
            let empty_params = BTreeMap::new();
            let total_issues_count = store
                .execute_cypher("MATCH (i:ScanIssue) RETURN count(i)", &empty_params)
                .ok()
                .and_then(|r| {
                    r.rows
                        .first()
                        .and_then(|row| row.first())
                        .and_then(Value::as_u64)
                })
                .unwrap_or(0) as usize;

            let scan_issues: Vec<Value> = if total_issues_count > 0 {
                store
                    .execute_cypher(
                        "MATCH (i:ScanIssue) OPTIONAL MATCH (f:File)-[:CONTAINS]->(i) RETURN coalesce(i.path, i.file_path, ''), coalesce(i.severity, 'warning'), coalesce(f.language, ''), coalesce(i.message, ''), coalesce(i.line, 0) ORDER BY coalesce(i.path, i.file_path, ''), coalesce(i.line, 0) LIMIT 100",
                        &empty_params,
                    )
                    .map(|r| r.rows)
                    .unwrap_or_default()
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
                    .collect()
            } else {
                Vec::new()
            };

            report.insert(
                "scan_issues_count".into(),
                json!(total_issues_count.max(scan_issues.len())),
            );
            report.insert("scan_issues".into(), json!(scan_issues));
        }

        if !issues_only {
            let unindexed_exts = ce_indexing::scan_unindexed_extensions(&paths.root, &self.registry);
            report.insert("unindexed_extensions".into(), json!(unindexed_exts));
        }

        format_yaml(&Value::Object(report))
    }
}

impl ToolDispatcher for CodeExplorerDispatcher {
    fn set_client_roots(&self, roots: Vec<String>) {
        CodeExplorerDispatcher::set_client_roots(self, roots);
    }

    fn call_tool(&self, name: &str, args: &Value) -> CallToolResult {
        match name {
            "get_architecture_map" => self.handle_get_architecture_map(args),
            "get_project_dependencies" => self.handle_get_project_dependencies(args),
            "get_service_contracts" => self.handle_get_service_contracts(args),
            "get_file_outline" => self.handle_get_file_outline(args),
            "graph_grep" => self.handle_graph_grep(args),
            "find_symbol" => self.handle_find_symbol(args),
            "get_call_chain" => self.handle_get_call_chain(args),
            "get_callers" => self.handle_get_callers(args),
            "analyze_code_impact" => self.handle_analyze_code_impact(args),
            "get_affected_tests" => self.handle_get_affected_tests(args),
            "inspect_data_lineage" => self.handle_inspect_data_lineage(args),
            "execute_custom_read_cypher" => self.handle_execute_cypher(args),
            "get_taxonomy" => self.handle_get_taxonomy(args),
            "fetch_code_snippets" => self.handle_fetch_code_snippets(args),
            "scan_workspace" => self.handle_scan_workspace(args),
            "check_semantic_gates" => self.handle_check_semantic_gates(args),
            "get_task_context" => self.handle_get_task_context(args),
            "get_workspace_clusters" => self.handle_get_workspace_clusters(args),
            "manage_service_blueprint" => self.handle_manage_service_blueprint(args),
            "get_evidence" => self.handle_get_evidence(args),
            "run_architecture_xray" => self.handle_run_architecture_xray(args),
            "diagnose_workspace" => self.handle_diagnose_workspace(args),
            _ => CallToolResult::error(format!("Unknown tool: {name}")),
        }
    }
}

fn str_arg<'a>(args: &'a Value, key: &str) -> Option<&'a str> {
    args.get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

fn bool_arg(args: &Value, key: &str, default: bool) -> bool {
    args.get(key).and_then(Value::as_bool).unwrap_or(default)
}

fn usize_arg(args: &Value, key: &str, default: usize, min: usize, max: usize) -> usize {
    args.get(key)
        .and_then(Value::as_u64)
        .map(|n| (n as usize).clamp(min, max))
        .unwrap_or(default)
}

fn format_analysis<T: Serialize>(value: &T, format: OutputFormat) -> CallToolResult {
    match format_report(value, format) {
        Ok(s) => CallToolResult::text(s),
        Err(e) => CallToolResult::error(e.to_string()),
    }
}

fn format_yaml<T: Serialize>(value: &T) -> CallToolResult {
    match serde_yaml::to_string(value) {
        Ok(s) => CallToolResult::text(s),
        Err(e) => CallToolResult::error(format!("YAML serialization error: {e}")),
    }
}

fn format_single_gate_result(
    res: &GateCheckResult,
    include_tolerated: bool,
    offset: usize,
    limit: usize,
) -> Value {
    let new_v: Vec<Value> = res
        .new_violations
        .iter()
        .skip(offset)
        .take(limit)
        .map(|v| {
            json!({
                "location": v.location(),
                "symbol": v.symbol,
                "message": v.message,
                "fingerprint": v.fingerprint,
            })
        })
        .collect();

    let mut obj = json!({
        "id": res.gate.id,
        "name": res.gate.name,
        "status": res.status.badge(),
        "duration_ms": res.duration_ms,
        "baseline_count": res.baseline_count,
        "new_violations_count": res.new_violations.len(),
        "tolerated_violations_count": res.tolerated_violations.len(),
    });

    if let Some(ref err) = res.error_message {
        obj["error"] = Value::String(err.clone());
    }
    if !new_v.is_empty() {
        obj["new_violations"] = Value::Array(new_v);
    }
    if include_tolerated && !res.tolerated_violations.is_empty() {
        let tol_v: Vec<Value> = res
            .tolerated_violations
            .iter()
            .skip(offset)
            .take(limit)
            .map(|v| {
                json!({
                    "location": v.location(),
                    "symbol": v.symbol,
                    "message": v.message,
                })
            })
            .collect();
        obj["tolerated_violations"] = Value::Array(tol_v);
    }
    obj
}

fn format_gate_report(
    report: &GateCheckReport,
    include_tolerated: bool,
    offset: usize,
    limit: usize,
) -> Value {
    let gates: Vec<Value> = report
        .results
        .iter()
        .map(|r| format_single_gate_result(r, include_tolerated, offset, limit))
        .collect();
    json!({
        "is_success": report.is_success,
        "total_gates": report.total_gates,
        "passed": report.passed_count,
        "warnings": report.warning_count,
        "failed": report.failed_count,
        "new_violations": report.new_violations_count,
        "tolerated_violations": report.tolerated_violations_count,
        "ratchet_opportunities": report.ratchet_opportunities,
        "total_duration_ms": report.total_duration_ms,
        "gates": gates,
    })
}

/// Loads active workspace SIG rules and their tolerated baseline traps for fast
/// zero-Cypher guardrail annotation in `AnalysisService::build_task_context_pack`.
pub fn load_context_gate_rules(workspace_root: &std::path::Path) -> Vec<ContextGateRule> {
    let repo = FileGateRepository::new(workspace_root);
    let Ok(gates) = repo.get_all_gates() else {
        return Vec::new();
    };
    let mut out = Vec::with_capacity(gates.len());
    for gate in gates {
        let mut baseline_keys = BTreeSet::new();
        if let Ok(Some(baseline)) = repo.load_baseline(&gate) {
            for entry in baseline.entries {
                let file = entry.file.as_deref().unwrap_or("").replace('\\', "/");
                let sym = entry.symbol.as_deref().unwrap_or("");
                let target = entry.target.as_deref().unwrap_or("");
                if !file.is_empty() {
                    baseline_keys.insert(format!("{file}|{sym}|{target}"));
                }
            }
        }
        out.push(ContextGateRule {
            id: gate.id,
            name: gate.name,
            remediation: gate.remediation.unwrap_or_default(),
            query: String::new(),
            baseline_keys,
        });
    }
    out
}

fn resolve_architecture_view_kind(norm_view: Option<&str>) -> ArchitectureViewKind {
    match norm_view {
        Some("bounded-context" | "bounded_context" | "contexts") => {
            ArchitectureViewKind::BoundedContexts
        }
        Some("services" | "service") => ArchitectureViewKind::ServiceFlow,
        Some("database" | "db") => ArchitectureViewKind::DatabaseMap,
        other => ArchitectureViewKind::from_opt(other),
    }
}

struct GateBadgeHint {
    id: String,
    target_lower: Option<String>,
    query_lower: String,
    baseline_files: HashSet<String>,
}

fn load_lazy_gate_badge_hints(workspace_root: &std::path::Path) -> Vec<GateBadgeHint> {
    let repo = FileGateRepository::new(workspace_root);
    let Ok(gates) = repo.get_all_gates() else {
        return Vec::new();
    };
    let mut out = Vec::with_capacity(gates.len());
    for gate in gates {
        let mut baseline_files = HashSet::new();
        if let Ok(Some(baseline)) = repo.load_baseline(&gate) {
            for entry in baseline.entries {
                if let Some(f) = entry.file {
                    let norm = f.replace('\\', "/").to_ascii_lowercase();
                    if !norm.is_empty() {
                        baseline_files.insert(norm);
                    }
                }
            }
        }
        out.push(GateBadgeHint {
            id: gate.id,
            target_lower: gate
                .target
                .map(|t| t.trim().to_ascii_lowercase())
                .filter(|t| !t.is_empty()),
            query_lower: gate.query.to_ascii_lowercase(),
            baseline_files,
        });
    }
    out
}

fn matching_gate_ids_for_file(
    hints: &[GateBadgeHint],
    file_path: &str,
    project: Option<&str>,
    layer: Option<&str>,
    writes: &[String],
    queues: &[String],
) -> Vec<String> {
    if hints.is_empty() {
        return Vec::new();
    }
    let path_low = file_path.replace('\\', "/").to_ascii_lowercase();
    let proj_low = project.map(str::to_ascii_lowercase);
    let mut matched = Vec::new();
    for g in hints {
        if matched.len() >= 3 {
            break;
        }
        let hit = g.baseline_files.contains(&path_low)
            || g.target_lower.as_deref().is_some_and(|t| {
                path_low.contains(t)
                    || proj_low.as_deref().is_some_and(|p| p.contains(t))
            })
            || (!writes.is_empty()
                && g.query_lower.contains("writes_to")
                && writes
                    .iter()
                    .any(|w| w.len() >= 3 && g.query_lower.contains(&w.to_ascii_lowercase())))
            || (!queues.is_empty()
                && (g.query_lower.contains("publishes_to") || g.query_lower.contains("subscribes_to"))
                && queues.iter().any(|q| {
                    let raw = q
                        .strip_prefix("pub:")
                        .or_else(|| q.strip_prefix("sub:"))
                        .unwrap_or(q);
                    raw.len() >= 3 && g.query_lower.contains(&raw.to_ascii_lowercase())
                }))
            || (layer == Some("controller")
                && (g.query_lower.contains("controller") || g.query_lower.contains("endpoint"))
                && g.query_lower.contains("writes_to")
                && !writes.is_empty());
        if hit {
            matched.push(g.id.clone());
        }
    }
    matched
}

fn format_arch_badge(
    layer: Option<&str>,
    writes: &[String],
    queues: &[String],
    gates: &[String],
) -> String {
    let mut parts: Vec<String> = Vec::new();
    if let Some(l) = layer {
        parts.push(format!("layer={l}"));
    }
    if !writes.is_empty() {
        let top: Vec<&str> = writes.iter().take(3).map(String::as_str).collect();
        parts.push(format!("writes={}", top.join(",")));
    }
    if !queues.is_empty() {
        let top: Vec<&str> = queues.iter().take(2).map(String::as_str).collect();
        parts.push(format!("queues={}", top.join(",")));
    }
    if !gates.is_empty() {
        parts.push(format!("gates={}", gates.join(",")));
    }
    if parts.is_empty() {
        "-".to_owned()
    } else {
        parts.join(" ")
    }
}

fn format_graph_grep_wire(
    resp: &ce_storage::GraphGrepResponse,
    index_fresh: bool,
    gate_hints: &[GateBadgeHint],
) -> String {
    let mut out = String::with_capacity(512);
    let count_label = match resp.view {
        ce_storage::GraphGrepView::Files => "total_files",
        ce_storage::GraphGrepView::Symbols => "total_symbols",
    };
    out.push_str(&format!(
        "GRAPH_GREP query=\"{}\" view={} scope={}\n",
        resp.query.replace('"', "\\\""),
        resp.view.as_str(),
        resp.scope.as_str(),
    ));
    out.push_str(&format!(
        "STATUS: {count_label}={} shown={} exhaustive={} index_fresh={} key_index={} elapsed_ms={}",
        resp.total_matches,
        resp.shown,
        resp.exhaustive,
        index_fresh,
        resp.key_index_mode,
        resp.elapsed_ms,
    ));
    if resp.omitted > 0 {
        out.push_str(&format!(
            " omitted={} hint=\"narrow with pathPrefix, kind, or add a second key term\"",
            resp.omitted
        ));
    }
    out.push('\n');
    if let Some(ref note) = resp.note {
        out.push_str(&format!("NOTE: {note}\n"));
    }

    match resp.view {
        ce_storage::GraphGrepView::Files => {
            if !resp.files.is_empty() {
                out.push_str("\nFILE | MATCHED_KEYS | ARCH_BADGE\n");
                for f in &resp.files {
                    let gates = matching_gate_ids_for_file(
                        gate_hints,
                        &f.file_path,
                        f.project.as_deref(),
                        f.layer.as_deref(),
                        &f.writes,
                        &f.queues,
                    );
                    let badge = format_arch_badge(
                        f.layer.as_deref(),
                        &f.writes,
                        &f.queues,
                        &gates,
                    );
                    out.push_str(&format!(
                        "{} | {} | {}\n",
                        f.file_path,
                        f.matched_keys.join(", "),
                        badge,
                    ));
                }
            }
        }
        ce_storage::GraphGrepView::Symbols => {
            if !resp.symbols.is_empty() {
                out.push_str("\nLOCATION | SYMBOL (KIND) | ARCH_BADGE\n");
                for s in &resp.symbols {
                    let gates = matching_gate_ids_for_file(
                        gate_hints,
                        &s.file_path,
                        s.project.as_deref(),
                        s.layer.as_deref(),
                        &s.writes,
                        &s.queues,
                    );
                    let badge = format_arch_badge(
                        s.layer.as_deref(),
                        &s.writes,
                        &s.queues,
                        &gates,
                    );
                    let loc = if s.line > 0 {
                        format!("{}:{}", s.file_path, s.line)
                    } else {
                        s.file_path.clone()
                    };
                    out.push_str(&format!(
                        "{loc} | {} ({}) | {badge}\n",
                        s.symbol_name, s.symbol_kind
                    ));
                }
            }
        }
    }
    out
}
