//! Concrete MCP `ToolDispatcher` backed by `ce-storage`, `ce-analysis`, `ce-gates`, and `ce-ontology`.

use crate::handlers_extended;
use crate::protocol::CallToolResult;
use crate::server::ToolDispatcher;
use crate::workspace::{WorkspacePaths, resolve_workspace};
use ce_analysis::{AnalysisService, DependencyScope, OutputFormat, format_report};
use ce_blueprint::{
    ExtractOptions, RearchitectSpec, blueprint_status, dump_blueprint_structure, extract_blueprint,
    load_blueprint_file, next_work_unit, rearchitect_blueprint, save_blueprint_file,
    verify_blueprint,
};
use ce_gates::{
    FileGateRepository, GateCategory, GateCheckReport, GateCheckResult, GateExecutionEngine,
    GateFilter, InvariantDimension, InvariantScope,
};
use ce_indexer_v2::{IndexOptions, IndexerV2, SemanticsRegistry};
use ce_intent::{TaskContextRequest, get_task_context};
use ce_ontology::{ArchitectureViewKind, DiagramFormat, DiagramType, NodeKind};
use ce_parser_sdk::ParserRegistry;
use ce_storage::GraphStore;
use serde::Serialize;
use serde_json::{Map, Value, json};
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;

/// Production MCP tool dispatcher for CodeExplorer.
#[derive(Clone)]
pub struct CodeExplorerDispatcher {
    default_workspace: Option<PathBuf>,
    default_db: Option<PathBuf>,
    registry: Arc<ParserRegistry>,
}

impl Default for CodeExplorerDispatcher {
    fn default() -> Self {
        Self {
            default_workspace: None,
            default_db: None,
            registry: Arc::new(ParserRegistry::new()),
        }
    }
}

impl CodeExplorerDispatcher {
    pub fn new(
        default_workspace: Option<PathBuf>,
        default_db: Option<PathBuf>,
        registry: Arc<ParserRegistry>,
    ) -> Self {
        Self {
            default_workspace,
            default_db,
            registry,
        }
    }

    fn resolve(&self, args: &Value) -> Result<WorkspacePaths, String> {
        let explicit_ws = str_arg(args, "workspacePath").map(PathBuf::from);
        let ws = explicit_ws.as_deref().or(self.default_workspace.as_deref());
        let db = if explicit_ws.is_some() {
            None
        } else {
            self.default_db.as_deref()
        };
        resolve_workspace(db, ws)
    }

    fn open_store(&self, args: &Value) -> Result<(WorkspacePaths, GraphStore), String> {
        let paths = self.resolve(args)?;
        let store = GraphStore::open_read_only(&paths.db_path)
            .map_err(|e| format!("Failed to open {}: {e}", paths.db_path.display()))?;
        Ok((paths, store))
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

        let (_, store) = match self.open_store(args) {
            Ok(v) => v,
            Err(e) => return CallToolResult::error(e),
        };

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

        let fmt = parse_format(raw_format);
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

        let (_, store) = match self.open_store(args) {
            Ok(v) => v,
            Err(e) => return CallToolResult::error(e),
        };

        let svc = AnalysisService::new(&store);
        match svc.project_dependencies(project_filter, scope, limit) {
            Ok(report) => format_analysis(&report, OutputFormat::Yaml),
            Err(e) => CallToolResult::error(e.to_string()),
        }
    }

    fn handle_find_symbol(&self, args: &Value) -> CallToolResult {
        let Some(name) = str_arg(args, "name") else {
            return CallToolResult::error("Missing 'name' argument.");
        };
        let kind_filter = str_arg(args, "symbolType");
        let project_filter = str_arg(args, "projectFilter");
        let mode = str_arg(args, "matchMode").or_else(|| str_arg(args, "mode"));
        let limit = usize_arg(args, "limit", 50, 1, 500);

        let (_, store) = match self.open_store(args) {
            Ok(v) => v,
            Err(e) => return CallToolResult::error(e),
        };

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

        let (_, store) = match self.open_store(args) {
            Ok(v) => v,
            Err(e) => return CallToolResult::error(e),
        };

        let svc = AnalysisService::new(&store);
        match svc.call_chain(start, end, max_depth) {
            Ok(report) => format_analysis(&report, OutputFormat::Yaml),
            Err(e) => CallToolResult::error(e.to_string()),
        }
    }

    fn handle_get_callers(&self, args: &Value) -> CallToolResult {
        let Some(target) = str_arg(args, "target") else {
            return CallToolResult::error("Missing 'target' argument.");
        };
        let effective_target = match str_arg(args, "methodName") {
            Some(method) if !target.contains('.') => format!("{target}.{method}"),
            _ => target.to_owned(),
        };
        let include_tests = bool_arg(args, "includeTests", false);
        let limit = usize_arg(args, "limit", 100, 1, 500);

        let (_, store) = match self.open_store(args) {
            Ok(v) => v,
            Err(e) => return CallToolResult::error(e),
        };

        let svc = AnalysisService::new(&store);
        match svc.callers(&effective_target, include_tests, limit) {
            Ok(report) => format_analysis(&report, OutputFormat::Yaml),
            Err(e) => CallToolResult::error(e.to_string()),
        }
    }

    fn handle_analyze_code_impact(&self, args: &Value) -> CallToolResult {
        let Some(symbol) = str_arg(args, "symbolName") else {
            return CallToolResult::error("Missing 'symbolName' argument.");
        };
        let max_depth = usize_arg(args, "maxDepth", 5, 1, 10);
        let limit = usize_arg(args, "limit", 100, 1, 500);

        let (_, store) = match self.open_store(args) {
            Ok(v) => v,
            Err(e) => return CallToolResult::error(e),
        };

        let svc = AnalysisService::new(&store);
        match svc.analyze_code_impact(symbol, max_depth, limit) {
            Ok(report) => format_analysis(&report, OutputFormat::Yaml),
            Err(e) => CallToolResult::error(e.to_string()),
        }
    }

    fn handle_inspect_data_lineage(&self, args: &Value) -> CallToolResult {
        let Some(table_name) = str_arg(args, "tableName") else {
            return CallToolResult::error("Missing 'tableName' argument.");
        };

        let (_, store) = match self.open_store(args) {
            Ok(v) => v,
            Err(e) => return CallToolResult::error(e),
        };

        let svc = AnalysisService::new(&store);
        match svc.inspect_data_lineage(table_name) {
            Ok(report) => format_analysis(&report, OutputFormat::Yaml),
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

        let (_, store) = match self.open_store(args) {
            Ok(v) => v,
            Err(e) => return CallToolResult::error(e),
        };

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
                    let concrete: Vec<&'static str> = kind
                        .expand_concrete()
                        .iter()
                        .map(|k| k.label())
                        .collect();
                    let payload = json!({
                        "kind": kind.label(),
                        "id": kind.id(),
                        "is_abstract": kind.is_abstract(),
                        "concrete_kinds": concrete,
                    });
                    format_yaml(&payload)
                }
                None => CallToolResult::error(format!("Unknown ontology node kind: '{kind_str}'")),
            };
        }

        let status_only = bool_arg(args, "statusOnly", false);

        let (paths, store) = match self.open_store(args) {
            Ok(v) => v,
            Err(e) => return CallToolResult::error(e),
        };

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
            if let Ok(tax) = store.get_taxonomy() {
                for nk in tax.node_kinds {
                    node_counts.insert(nk.kind, json!(nk.count));
                }
            }
            let custom_queries_count = [".codeexplorer/queries", ".ce/queries"]
                .iter()
                .filter_map(|d| std::fs::read_dir(paths.root.join(d)).ok())
                .flatten()
                .flatten()
                .filter(|e| e.path().extension().and_then(|x| x.to_str()) == Some("cypher"))
                .count();
            let status = json!({
                "status": "ready",
                "workspacePath": paths.root.display().to_string(),
                "dbPath": paths.db_path.display().to_string(),
                "databaseSizeMb": db_size_mb,
                "projects": projects,
                "nodeCounts": node_counts,
                "customQueriesCount": custom_queries_count,
            });
            return format_yaml(&status);
        }

        match store.get_taxonomy() {
            Ok(tax) => {
                let mut nodes = Map::new();
                for nk in tax.node_kinds {
                    nodes.insert(
                        nk.kind,
                        json!({
                            "count": nk.count,
                            "properties": nk.sample_properties,
                        }),
                    );
                }
                let mut relationships = Map::new();
                for rk in tax.relationship_kinds {
                    relationships.insert(rk.kind, json!(rk.count));
                }
                let compact = json!({
                    "nodes": nodes,
                    "relationships": relationships,
                    "common_properties": ["id", "name", "path", "file_path", "start_line", "end_line"],
                    "relationship_properties": ["line", "http_method", "url"],
                    "semantics": {
                        "total_nodes": tax.total_nodes,
                        "total_edges": tax.total_edges,
                    }
                });
                format_yaml(&compact)
            }
            Err(e) => CallToolResult::error(e.to_string()),
        }
    }

    fn handle_execute_cypher(&self, args: &Value) -> CallToolResult {
        if bool_arg(args, "listSaved", false) {
            let paths = match self.resolve(args) {
                Ok(p) => p,
                Err(e) => return CallToolResult::error(e),
            };
            return handlers_extended::list_saved_queries(&paths);
        }

        let (paths, store) = match self.open_store(args) {
            Ok(v) => v,
            Err(e) => return CallToolResult::error(e),
        };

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
            Ok(res) => {
                if res.rows.len() <= 3 {
                    let rows: Vec<Map<String, Value>> = res
                        .rows
                        .iter()
                        .map(|row| {
                            let mut m = Map::with_capacity(res.columns.len());
                            for (col, val) in res.columns.iter().zip(row.iter()) {
                                m.insert(col.clone(), val.clone());
                            }
                            m
                        })
                        .collect();
                    format_yaml(&rows)
                } else {
                    let payload = json!({
                        "columns": res.columns,
                        "rows": res.rows,
                    });
                    format_yaml(&payload)
                }
            }
            Err(e) => CallToolResult::error(e.to_string()),
        }
    }

    fn handle_check_semantic_gates(&self, args: &Value) -> CallToolResult {
        let list_only = bool_arg(args, "listOnly", false);
        let gate_id = str_arg(args, "gateId");
        let include_tolerated = bool_arg(args, "includeTolerated", false);
        let limit = usize_arg(args, "limit", 50, 1, 500);
        let file_filter = str_arg(args, "fileFilter");

        if let Some(anomalies_mode) = str_arg(args, "anomalies") {
            let (_, store) = match self.open_store(args) {
                Ok(v) => v,
                Err(e) => return CallToolResult::error(e),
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
            let paths = match self.resolve(args) {
                Ok(p) => p,
                Err(e) => return CallToolResult::error(e),
            };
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

        let (paths, store) = match self.open_store(args) {
            Ok(v) => v,
            Err(e) => return CallToolResult::error(e),
        };

        if let Some(id) = gate_id {
            let engine = GateExecutionEngine::new(&store, &paths.root);
            let gate = match engine.repository().get_gate_by_id(id) {
                Ok(Some(g)) => g,
                Ok(None) => return CallToolResult::error(format!("Gate '{id}' not found.")),
                Err(e) => return CallToolResult::error(e.to_string()),
            };
            let res = engine.check_gate(&gate);
            let summary = format_single_gate_result(&res, include_tolerated, limit, file_filter);
            return format_yaml(&summary);
        }

        match GateExecutionEngine::check_all_filtered(&store, &paths.root, &filter) {
            Ok(report) => {
                let mut summary =
                    format_gate_report(&report, include_tolerated, limit, file_filter);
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
        let root = str_arg(args, "workspacePath")
            .map(PathBuf::from)
            .or_else(|| self.default_workspace.clone())
            .or_else(|| std::env::current_dir().ok());

        let Some(mut root) = root else {
            return CallToolResult::error("Could not determine workspace root directory.");
        };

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
        let opts = IndexOptions::new(&root, out_db);
        let semantics = SemanticsRegistry::with_all_platforms();
        let indexer = IndexerV2::new(self.registry.as_ref(), &semantics);
        match indexer.scan(&opts) {
            Ok(stats) => format_yaml(&stats),
            Err(e) => CallToolResult::error(format!("Scan failed: {e}")),
        }
    }

    fn handle_get_task_context(&self, args: &Value) -> CallToolResult {
        let Some(query) = str_arg(args, "query") else {
            return CallToolResult::error("Missing 'query' argument.");
        };

        let (paths, store) = match self.open_store(args) {
            Ok(v) => v,
            Err(e) => return CallToolResult::error(e),
        };

        let mut req = TaskContextRequest::new(query);
        req.workspace_root = Some(paths.root.clone());
        if let Some(proj) = str_arg(args, "projectFilter") {
            req.project_filter = Some(proj.to_owned());
        }
        if let Some(max_anchors) = args.get("maxAnchors").and_then(Value::as_u64) {
            req.max_symbols = (max_anchors as usize).clamp(3, 50);
        }
        req.include_tests = bool_arg(args, "includeTests", false);

        match get_task_context(&store, &req) {
            Ok(mut bundle) => {
                bundle.guardrails = collect_task_guardrails(&paths.root, &bundle.files);
                format_yaml(&bundle)
            }
            Err(e) => CallToolResult::error(e.to_string()),
        }
    }
    fn handle_fetch_code_snippets(&self, args: &Value) -> CallToolResult {
        let Some(nodes_yaml) = str_arg(args, "nodes") else {
            return CallToolResult::error("Missing 'nodes' argument.");
        };
        let paths = match self.resolve(args) {
            Ok(p) => p,
            Err(e) => return CallToolResult::error(e),
        };
        handlers_extended::fetch_code_snippets(&paths, nodes_yaml)
    }

    fn handle_get_file_outline(&self, args: &Value) -> CallToolResult {
        let Some(file_path) = str_arg(args, "filePath") else {
            return CallToolResult::error("Missing 'filePath' argument.");
        };
        let (paths, store) = match self.open_store(args) {
            Ok(v) => v,
            Err(e) => return CallToolResult::error(e),
        };
        handlers_extended::get_file_outline(&store, &paths, file_path)
    }

    fn handle_get_service_contracts(&self, args: &Value) -> CallToolResult {
        let Some(service_name) = str_arg(args, "serviceName") else {
            return CallToolResult::error("Missing 'serviceName' argument.");
        };
        let direction = str_arg(args, "direction").unwrap_or("all");
        let entry_point = str_arg(args, "entryPoint");
        let max_depth = usize_arg(args, "maxDepth", 3, 1, 10);
        let (_, store) = match self.open_store(args) {
            Ok(v) => v,
            Err(e) => return CallToolResult::error(e),
        };
        handlers_extended::get_service_contracts(&store, service_name, direction, entry_point, max_depth)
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
        let (paths, store) = match self.open_store(args) {
            Ok(v) => v,
            Err(e) => return CallToolResult::error(e),
        };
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

    fn resolve_blueprint_file(&self, args: &Value) -> Result<PathBuf, String> {
        if let Some(bp_arg) = str_arg(args, "blueprintPath") {
            let p = PathBuf::from(bp_arg);
            if p.is_file() {
                return Ok(p);
            }
            let cand = p.join(".codeexplorer").join("blueprint.yaml");
            if cand.is_file() {
                return Ok(cand);
            }
            return Err(format!("Blueprint file not found at '{}'", p.display()));
        }
        if let Some(tgt) = str_arg(args, "targetWorkspacePath") {
            let cand = PathBuf::from(tgt).join(".codeexplorer").join("blueprint.yaml");
            if cand.is_file() {
                return Ok(cand);
            }
        }
        let paths = self.resolve(args)?;
        let cand = paths.root.join(".codeexplorer").join("blueprint.yaml");
        if cand.is_file() {
            Ok(cand)
        } else {
            Err(format!(
                "No blueprint.yaml found at '{}'. Run action='extract' first.",
                cand.display()
            ))
        }
    }

    fn handle_manage_service_blueprint(&self, args: &Value) -> CallToolResult {
        let Some(action) = str_arg(args, "action") else {
            return CallToolResult::error("Missing required 'action' argument.");
        };

        match action {
            "extract" => {
                let (paths, store) = match self.open_store(args) {
                    Ok(v) => v,
                    Err(e) => return CallToolResult::error(e),
                };
                let opts = ExtractOptions {
                    target_language: str_arg(args, "targetLanguage").map(str::to_owned),
                    ..ExtractOptions::default()
                };
                let bp = match extract_blueprint(&store, &opts) {
                    Ok(b) => b,
                    Err(e) => return CallToolResult::error(e.to_string()),
                };
                let out_path = str_arg(args, "blueprintPath").map_or_else(
                    || paths.root.join(".codeexplorer").join("blueprint.yaml"),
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
                    Ok(p) => p,
                    Err(e) => return CallToolResult::error(e),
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
                    Ok(p) => p,
                    Err(e) => return CallToolResult::error(e),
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
                    Ok(p) => p,
                    Err(e) => return CallToolResult::error(e),
                };
                match load_blueprint_file(&bp_path) {
                    Ok(bp) => format_yaml(&blueprint_status(&bp)),
                    Err(e) => CallToolResult::error(e.to_string()),
                }
            }
            "next" => {
                let bp_path = match self.resolve_blueprint_file(args) {
                    Ok(p) => p,
                    Err(e) => return CallToolResult::error(e),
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
                    Ok(p) => p,
                    Err(e) => return CallToolResult::error(e),
                };
                let mut bp = match load_blueprint_file(&bp_path) {
                    Ok(b) => b,
                    Err(e) => return CallToolResult::error(e.to_string()),
                };
                let tgt_dir = str_arg(args, "targetWorkspacePath")
                    .map(PathBuf::from)
                    .or_else(|| {
                        bp_path.parent().and_then(|p| {
                            if p.file_name().is_some_and(|n| n == ".codeexplorer") {
                                p.parent().map(std::path::Path::to_path_buf)
                            } else {
                                Some(p.to_path_buf())
                            }
                        })
                    });

                let Some(target_root) = tgt_dir else {
                    return CallToolResult::error("Could not determine target workspace directory.");
                };
                let target_db = target_root.join(".codeexplorer").join("graph.db");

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
}

impl ToolDispatcher for CodeExplorerDispatcher {
    fn call_tool(&self, name: &str, args: &Value) -> CallToolResult {
        match name {
            "get_architecture_map" => self.handle_get_architecture_map(args),
            "get_project_dependencies" => self.handle_get_project_dependencies(args),
            "get_service_contracts" => self.handle_get_service_contracts(args),
            "get_file_outline" => self.handle_get_file_outline(args),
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

fn parse_format(s: Option<&str>) -> OutputFormat {
    match s {
        Some(v) => OutputFormat::parse(v),
        None => OutputFormat::Yaml,
    }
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
    limit: usize,
    file_filter: Option<&str>,
) -> Value {
    let matches_file = |file: &str| match file_filter {
        Some(f) => file.to_ascii_lowercase().contains(&f.to_ascii_lowercase()),
        None => true,
    };

    let new_v: Vec<Value> = res
        .new_violations
        .iter()
        .filter(|v| matches_file(&v.location()))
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
            .filter(|v| matches_file(&v.location()))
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
    limit: usize,
    file_filter: Option<&str>,
) -> Value {
    let gates: Vec<Value> = report
        .results
        .iter()
        .map(|r| format_single_gate_result(r, include_tolerated, limit, file_filter))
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

fn collect_task_guardrails(
    workspace_root: & std::path::Path,
    files: &[ce_intent::RankedFile],
) -> Vec<ce_intent::TaskGuardrailEntry> {
    let repo = FileGateRepository::new(workspace_root);
    let Ok(gates) = repo.get_all_gates() else {
        return Vec::new();
    };
    let file_set: std::collections::HashSet<&str> =
        files.iter().map(|f| f.file_path.as_str()).collect();
    let mut out = Vec::new();
    for gate in gates {
        let debt = repo
            .load_baseline(&gate)
            .ok()
            .flatten()
            .map(|b| {
                b.entries
                    .iter()
                    .filter(|e| {
                        e.file
                            .as_deref()
                            .is_some_and(|fp| file_set.contains(fp))
                    })
                    .count()
            })
            .unwrap_or(0);
        out.push(ce_intent::TaskGuardrailEntry {
            gate_id: gate.id,
            name: gate.name,
            severity: gate.severity.as_str().to_owned(),
            baseline_debt_on_files: debt,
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
