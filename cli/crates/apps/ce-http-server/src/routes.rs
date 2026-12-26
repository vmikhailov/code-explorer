//! REST API route dispatcher mirroring C# `CodeExplorer.Server` (`/api/*`).

use crate::http::{HttpRequest, HttpResponse};
use crate::views::ViewQueryOptions;
use ce_analysis::{AnalysisService, ContextPackRequest};
use ce_gates::{FileGateRepository, GateExecutionEngine};
use ce_ontology::NodeKind;
use ce_parser_sdk::ParserRegistry;
use ce_server::{load_context_gate_rules, resolve_workspace};
use ce_storage::GraphStore;
use serde_json::{Map, Value, json};
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;

/// Shared server configuration & workspace context.
#[derive(Clone)]
pub struct ServerContext {
    pub workspace_root: PathBuf,
    pub db_path: Option<PathBuf>,
    pub version: String,
    pub parsers: Arc<ParserRegistry>,
}

impl ServerContext {
    pub fn workspace_root_str(&self) -> String {
        self.workspace_root.to_string_lossy().replace('\\', "/")
    }

    pub fn workspace_root_native_str(&self) -> String {
        self.workspace_root.to_string_lossy().into_owned()
    }

    pub fn resolved_db_path_str(&self) -> String {
        resolve_workspace(self.db_path.as_deref(), Some(&self.workspace_root))
            .map(|p| p.db_path.to_string_lossy().replace('\\', "/"))
            .unwrap_or_default()
    }

    pub fn resolved_db_path_native_str(&self) -> String {
        resolve_workspace(self.db_path.as_deref(), Some(&self.workspace_root))
            .map(|p| p.db_path.to_string_lossy().into_owned())
            .unwrap_or_default()
    }

    pub fn open_store(&self) -> Result<GraphStore, String> {
        let paths = resolve_workspace(self.db_path.as_deref(), Some(&self.workspace_root))?;
        GraphStore::open_read_only(&paths.db_path)
            .map_err(|e| format!("Failed to open {}: {e}", paths.db_path.display()))
    }
}

/// Dispatches an HTTP REST request across all 33 CodeExplorer API routes.
pub fn dispatch_http(req: &HttpRequest, ctx: &ServerContext) -> HttpResponse {
    if req.method == "OPTIONS" {
        return HttpResponse::no_content();
    }

    let path = req.path.trim_end_matches('/');
    let path = if path.is_empty() { "/" } else { path };

    if req.method == "GET" {
        return dispatch_get(req, ctx, path);
    }
    if req.method == "POST" {
        return dispatch_post(req, ctx, path);
    }
    HttpResponse::not_found(format!("Unknown endpoint: {} {}", req.method, req.path))
}

fn dispatch_get(req: &HttpRequest, ctx: &ServerContext, path: &str) -> HttpResponse {
    if path == "/" {
        return HttpResponse::ok_json(&json!({
            "service": "CodeExplorer API Server",
            "version": ctx.version,
            "wsEndpoint": "/ws",
            "workspace": ctx.workspace_root_str()
        }));
    }
    if path == "/api/status" {
        return handle_status(ctx);
    }
    if path == "/api/metadata" {
        return handle_metadata(ctx);
    }
    if path == "/api/projects" {
        return handle_projects(ctx);
    }
    if path == "/api/nodes" {
        return match crate::evidence::build_nodes_response(req, ctx) {
            Ok(v) => HttpResponse::ok_json(&v),
            Err(e) => HttpResponse::server_error(e),
        };
    }
    if path == "/api/nodes/usages" {
        return match crate::evidence::build_node_usages_response(req, ctx) {
            Ok(v) => HttpResponse::ok_json(&v),
            Err(e) => HttpResponse::bad_request(e),
        };
    }
    if path == "/api/view" {
        return handle_view(req, ctx);
    }
    if path == "/api/architecture" {
        let incl = req.query_bool("includeLibraries").unwrap_or(false);
        let limits = crate::views::GraphSizeLimits::resolve(
            req.query_opt_usize("maxNodes"),
            req.query_opt_usize("maxEdges"),
            req.query_bool("force").unwrap_or(false),
        );
        return match crate::views::build_tiers_or_c1_dto_with_limits(ctx, incl, true, limits) {
            Ok(v) => HttpResponse::ok_json(&v),
            Err(e) => HttpResponse::server_error(e),
        };
    }
    if path == "/api/domain/architecture" {
        let incl = req.query_bool("includeLibraries").unwrap_or(false);
        return match crate::views::build_domain_architecture_dto(ctx, incl) {
            Ok(v) => HttpResponse::ok_json(&v),
            Err(e) => HttpResponse::server_error(e),
        };
    }
    if path == "/api/architecture/edge-evidence"
        || path == "/api/architecture/node-evidence"
        || path == "/api/database/evidence"
    {
        return match crate::evidence::dispatch_evidence_route(req, ctx) {
            Ok(v) => HttpResponse::ok_json(&v),
            Err((400, e)) => HttpResponse::bad_request(e),
            Err((_, e)) => HttpResponse::server_error(e),
        };
    }
    if path == "/api/dependencies" {
        return match crate::views_project::build_service_flow_dto(ctx, req.query_param("project")) {
            Ok(v) => HttpResponse::ok_json(&v),
            Err(e) => HttpResponse::server_error(e),
        };
    }
    if path == "/api/clusters" {
        return handle_clusters(req, ctx);
    }
    if path == "/api/diagram" {
        return handle_diagram(req, ctx);
    }
    if path == "/api/trace/flow" {
        return handle_trace_flow(req, ctx);
    }
    if path == "/api/context" {
        return handle_context(req, ctx);
    }
    if path == "/api/ontology" {
        return match crate::ontology_api::build_ontology_schema_response(ctx) {
            Ok(v) => HttpResponse::ok_json(&v),
            Err(e) => HttpResponse::server_error(e),
        };
    }
    if path == "/api/ontology/bounded-contexts" {
        return match crate::ontology_api::build_bounded_contexts_dto(ctx) {
            Ok(v) => HttpResponse::ok_json(&v),
            Err(e) => HttpResponse::server_error(e),
        };
    }
    if path == "/api/ontology/layers" {
        return HttpResponse::ok_json(&crate::ontology_api::build_ontology_layers_dto(ctx));
    }
    if path == "/api/ontology/services" {
        return match crate::ontology_api::build_ontology_services_list(ctx) {
            Ok(v) => HttpResponse::ok_json(&v),
            Err(e) => HttpResponse::server_error(e),
        };
    }
    if path == "/api/catalog/databases" {
        return match crate::ontology_api::build_catalog_dto(ctx, true) {
            Ok(v) => HttpResponse::ok_json(&v),
            Err(e) => HttpResponse::server_error(e),
        };
    }
    if path == "/api/catalog/entrypoints" {
        return match crate::ontology_api::build_catalog_dto(ctx, false) {
            Ok(v) => HttpResponse::ok_json(&v),
            Err(e) => HttpResponse::server_error(e),
        };
    }
    if path == "/api/database/upgrade" {
        return handle_database_upgrade(ctx);
    }
    if path == "/api/gates" {
        return if req.query_bool("evaluate") == Some(true) || req.query_param("gateId").is_some() {
            handle_gates_check(req, ctx)
        } else {
            HttpResponse::ok_json(&list_gates_json(ctx))
        };
    }
    if path == "/api/gates/check" {
        return handle_gates_check(req, ctx);
    }
    if let Some(service) = path.strip_prefix("/api/contracts/") {
        let direction = req.query_param("direction").unwrap_or("all");
        return match crate::ontology_api::build_service_contracts_dto(ctx, service, direction) {
            Ok(v) => HttpResponse::ok_json(&v),
            Err(e) => HttpResponse::server_error(e),
        };
    }
    if let Some(service) = path.strip_prefix("/api/ontology/services/") {
        return match crate::ontology_api::build_service_capabilities_dto(ctx, service) {
            Ok(v) => HttpResponse::ok_json(&v),
            Err(e) => HttpResponse::server_error(e),
        };
    }
    HttpResponse::not_found(format!("Unknown endpoint: {} {}", req.method, req.path))
}

fn dispatch_post(req: &HttpRequest, ctx: &ServerContext, path: &str) -> HttpResponse {
    if path == "/api/database/upgrade" {
        return handle_database_upgrade(ctx);
    }
    if path == "/api/scan" {
        return handle_scan_trigger(req, ctx);
    }
    if path == "/api/gates/check" {
        return handle_gates_check(req, ctx);
    }
    if path == "/api/gates/init"
        || path == "/api/gates/ratchet"
        || path == "/api/gates/save"
        || path == "/api/gates/test"
    {
        return handle_gate_mutation(req, ctx);
    }
    HttpResponse::not_found(format!("Unknown endpoint: {} {}", req.method, req.path))
}

fn handle_database_upgrade(ctx: &ServerContext) -> HttpResponse {
    match ctx.open_store() {
        Ok(store) => {
            let ver = store.schema_version();
            HttpResponse::ok_json(&json!({
                "upgraded": true,
                "fromVersion": ver,
                "currentVersion": ce_storage::CURRENT_SCHEMA_VERSION,
                "message": format!("Database schema is up to date (v{ver}).")
            }))
        }
        Err(e) => HttpResponse::server_error(e),
    }
}

fn handle_scan_trigger(req: &HttpRequest, ctx: &ServerContext) -> HttpResponse {
    let body: Value = serde_json::from_slice(&req.body).unwrap_or(Value::Null);
    let clear = body
        .get("clear")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let started = crate::mutations::start_workspace_scan_background(Arc::new(ctx.clone()), clear);
    let progress = crate::mutations::current_workspace_scan_progress(&ctx.workspace_root);
    HttpResponse::ok_json(&json!({
        "success": true,
        "started": started,
        "isScanning": true,
        "scanProgress": progress
    }))
}

fn handle_status(ctx: &ServerContext) -> HttpResponse {
    if let Some(progress) = crate::mutations::current_workspace_scan_progress(&ctx.workspace_root) {
        let is_migrating = progress
            .get("isMigrating")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        return HttpResponse::ok_json(&json!({
            "status": if is_migrating { "migrating" } else { "scanning" },
            "version": ctx.version,
            "workspace": ctx.workspace_root_str(),
            "nodes": "[{\"cnt\":0}]",
            "edges": "[{\"cnt\":0}]",
            "isScanning": true,
            "isMigrating": is_migrating,
            "scanProgress": progress
        }));
    }

    match ctx
        .open_store()
        .and_then(|s| s.get_graph_counts().map_err(|e| e.to_string()))
    {
        Ok((nodes, edges)) => HttpResponse::ok_json(&json!({
            "status": "ok",
            "version": ctx.version,
            "workspace": ctx.workspace_root_str(),
            "nodes": format!("[{{\"cnt\":{nodes}}}]"),
            "edges": format!("[{{\"cnt\":{edges}}}]"),
            "isScanning": false,
            "isMigrating": false
        })),
        Err(e) => HttpResponse::server_error(e),
    }
}

fn handle_metadata(ctx: &ServerContext) -> HttpResponse {
    let store = match ctx.open_store() {
        Ok(s) => s,
        Err(e) => return HttpResponse::server_error(e),
    };
    let (_nodes, edges) = store.get_graph_counts().unwrap_or((0, 0));
    let tax = store.get_taxonomy().ok();
    let mut node_counts = Map::new();
    let mut rel_counts = Map::new();
    let mut l1 = 0u64;
    let mut l2 = 0u64;
    let mut l3 = 0u64;
    let mut l4 = 0u64;
    if let Some(t) = tax {
        for nk in t.node_kinds {
            let kind = NodeKind::from_label(&nk.kind);
            if kind.is_some_and(NodeKind::is_system_node) {
                continue;
            }
            match kind {
                Some(
                    NodeKind::Workspace
                    | NodeKind::Folder
                    | NodeKind::File
                    | NodeKind::GitSettings
                    | NodeKind::ScanIssue,
                ) => l1 += nk.count,
                Some(
                    NodeKind::Project
                    | NodeKind::Package
                    | NodeKind::Module
                    | NodeKind::EntryPoint,
                ) => l2 += nk.count,
                Some(
                    NodeKind::Type
                    | NodeKind::Function
                    | NodeKind::Member
                    | NodeKind::Parameter
                    | NodeKind::Scope
                    | NodeKind::CallArgument
                    | NodeKind::CallLiteral,
                ) => l3 += nk.count,
                _ => l4 += nk.count,
            }
            node_counts.insert(nk.kind, json!(nk.count));
        }
        for rk in t.relationship_kinds {
            rel_counts.insert(rk.kind, json!(rk.count));
        }
    }
    HttpResponse::ok_json(&json!({
        "version": ctx.version,
        "nodeCounts": node_counts,
        "relationshipCounts": rel_counts,
        "layerCounts": {
            "1": l1,
            "2": l2,
            "3": l3,
            "4": l4,
            "5": edges
        },
        "totalNodes": l1 + l2 + l3 + l4,
        "totalEdges": edges,
        "isSchemaOutdated": store.schema_version() < ce_storage::CURRENT_SCHEMA_VERSION,
        "schemaVersion": store.schema_version(),
        "currentSchemaVersion": ce_storage::CURRENT_SCHEMA_VERSION
    }))
}

fn handle_projects(ctx: &ServerContext) -> HttpResponse {
    let store = match ctx.open_store() {
        Ok(s) => s,
        Err(e) => return HttpResponse::server_error(e),
    };
    let sql = format!(
        "SELECT DISTINCT coalesce(name, id) FROM nodes WHERE kind = {} ORDER BY lower(coalesce(name, id)) ASC LIMIT 5000;",
        NodeKind::Project.id()
    );
    match store.execute_sql(&sql, &BTreeMap::new()) {
        Ok(res) => {
            let names: Vec<String> = res
                .rows
                .into_iter()
                .filter_map(|r| r.first().and_then(Value::as_str).map(str::to_owned))
                .collect();
            HttpResponse::ok_json(&json!(names))
        }
        Err(e) => HttpResponse::server_error(e.to_string()),
    }
}

fn handle_view(req: &HttpRequest, ctx: &ServerContext) -> HttpResponse {
    let view = req
        .query_param("view")
        .or_else(|| req.query_param("type"))
        .unwrap_or("systemcontext");
    let scope = req
        .query_param("scope")
        .or_else(|| req.query_param("project"))
        .or_else(|| req.query_param("service"))
        .or_else(|| req.query_param("target"));
    let include_libs = req
        .query_bool("includeLibraries")
        .unwrap_or_else(|| crate::views::default_include_libraries(view, false));
    let shared_databases_only = req.query_bool("sharedDatabasesOnly").unwrap_or(false);
    let clustered = req.query_bool("clustered");
    let cluster_mode = req
        .query_param("clusterMode")
        .and_then(crate::cluster_projector::ClusterMode::parse);
    let expanded_clusters: Vec<String> = req
        .query_param("expanded")
        .map(|s| {
            s.split(',')
                .map(str::trim)
                .filter(|x| !x.is_empty())
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default();

    let max_nodes = req.query_opt_usize("maxNodes");
    let max_edges = req.query_opt_usize("maxEdges");
    let force = req.query_bool("force").unwrap_or(false);
    let hidden_types: Vec<String> = req
        .query_param("hideTypes")
        .map(|s| {
            s.split(',')
                .map(str::trim)
                .filter(|x| !x.is_empty())
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default();
    let grouped_types: Vec<String> = req
        .query_param("groupTypes")
        .map(|s| {
            s.split(',')
                .map(str::trim)
                .filter(|x| !x.is_empty())
                .map(str::to_owned)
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
    match crate::views::build_view_graph_with_opts(ctx, &opts) {
        Ok(graph) => HttpResponse::ok_json(&graph),
        Err(e) => HttpResponse::server_error(e),
    }
}

pub fn build_view_graph(
    ctx: &ServerContext,
    view: &str,
    scope: Option<&str>,
    include_libs: bool,
) -> Result<Value, String> {
    crate::views::build_view_graph_dto(ctx, view, scope, include_libs)
}

pub fn build_ontology_layers_json(ctx: &ServerContext) -> Value {
    crate::ontology_api::build_ontology_layers_dto(ctx)
}

fn handle_clusters(req: &HttpRequest, ctx: &ServerContext) -> HttpResponse {
    let store = match ctx.open_store() {
        Ok(s) => s,
        Err(e) => return HttpResponse::server_error(e),
    };
    let resolution = req.query_f64("resolution", 1.0).clamp(0.1, 10.0);
    let hub = req.query_f64("hubThreshold", 0.15).clamp(0.0, 1.0);
    let svc = AnalysisService::new(&store);
    match svc.partition_workspace_clusters(req.query_param("cluster"), resolution, hub, None) {
        Ok(rep) => {
            let clusters: Vec<Value> = rep
                .clusters
                .iter()
                .map(|c| {
                    let members: Vec<Value> = c
                        .members
                        .iter()
                        .map(|m| {
                            json!({
                                "id": format!("repo:{}", m.to_ascii_lowercase()),
                                "name": m,
                                "rootPath": m,
                                "primaryLanguage": "",
                                "languages": [],
                                "memberProjectCount": 1,
                                "memberProjects": [m],
                                "isLibraryOnly": false,
                                "isTestOnly": false
                            })
                        })
                        .collect();
                    json!({
                        "clusterId": c.id,
                        "name": c.name,
                        "displayName": crate::ontology_api::humanize_title(&c.name),
                        "kind": 0,
                        "unitCount": c.unit_count,
                        "projectCount": c.members.len(),
                        "internalWeight": c.internal_weight,
                        "languages": [],
                        "members": members,
                        "subClusters": null
                    })
                })
                .collect();
            HttpResponse::ok_json(&json!({
                "rawProjectCount": rep.raw_project_count,
                "coarsenedUnitCount": rep.coarsened_unit_count,
                "resolution": rep.resolution,
                "hubThreshold": rep.hub_threshold,
                "elapsedMs": 1.0,
                "platformHubs": rep.platform_hubs,
                "sharedLibraries": null,
                "clusters": clusters,
                "standaloneUnits": rep.standalone_units,
                "boundaryEdges": rep.boundary_edges
            }))
        }
        Err(e) => HttpResponse::server_error(e.to_string()),
    }
}

fn handle_diagram(req: &HttpRequest, ctx: &ServerContext) -> HttpResponse {
    let dtype = req.query_param("type").unwrap_or("architecture");
    let project = req.query_param("project");
    let incl = req.query_bool("includeLibraries").unwrap_or(false);
    match crate::views_project::export_mermaid_diagram(ctx, dtype, project, incl) {
        Ok(text) => HttpResponse::ok_text(text),
        Err(e) => HttpResponse::server_error(e),
    }
}

fn handle_trace_flow(req: &HttpRequest, ctx: &ServerContext) -> HttpResponse {
    let from = req
        .query_param("from")
        .or_else(|| req.query_param("service"))
        .unwrap_or("");
    let to = req
        .query_param("to")
        .or_else(|| req.query_param("entryPoint"))
        .unwrap_or("");
    let depth = req.query_usize("maxDepth", 5).clamp(1, 10);
    let store = match ctx.open_store() {
        Ok(s) => s,
        Err(e) => return HttpResponse::server_error(e),
    };
    let svc = AnalysisService::new(&store);
    match svc.call_chain(from, to, depth) {
        Ok(report) => HttpResponse::ok_json(&serde_json::to_value(report).unwrap_or(Value::Null)),
        Err(e) => HttpResponse::server_error(e.to_string()),
    }
}

fn handle_context(req: &HttpRequest, ctx: &ServerContext) -> HttpResponse {
    let query = req
        .query_param("query")
        .or_else(|| req.query_param("q"))
        .unwrap_or("");
    if query.is_empty() {
        return HttpResponse::bad_request("Missing 'query' parameter.");
    }
    let store = match ctx.open_store() {
        Ok(s) => s,
        Err(e) => return HttpResponse::server_error(e),
    };
    let mut req = ContextPackRequest::new(query);
    req.include_gates = true;
    req.gate_rules = load_context_gate_rules(&ctx.workspace_root);
    let svc = AnalysisService::new(&store);
    match svc.build_task_context_pack(&req) {
        Ok(pack) => HttpResponse::ok_json(&serde_json::to_value(pack).unwrap_or(Value::Null)),
        Err(e) => HttpResponse::server_error(e.to_string()),
    }
}

pub fn list_gates_json(ctx: &ServerContext) -> Value {
    let repo = FileGateRepository::new(&ctx.workspace_root);
    let gates = repo.get_all_gates().unwrap_or_default();
    let items: Vec<Value> = gates
        .into_iter()
        .map(|g| {
            let mut obj = json!({
                "id": g.id,
                "name": g.name,
                "category": g.category.as_str(),
                "platform": g.platform,
                "scope": g.scope.as_str(),
                "dimension": g.dimension.as_str(),
                "severity": g.severity.as_str(),
                "description": g.description,
                "remediation": g.remediation,
                "message": g.message,
                "target": g.target,
                "query": g.query,
                "source": g.source,
                "ratchetEnabled": g.ratchet.enabled,
                "baselinePath": g.ratchet.baseline,
                "status": "Pending",
                "totalViolations": 0,
                "newViolationsCount": 0,
                "toleratedViolationsCount": 0,
                "baselineCount": 0,
                "canRatchetDown": false,
                "durationMs": 0,
                "violations": []
            });
            if let Some(ref th) = g.thresholds
                && (th.warning.is_some() || th.error.is_some())
            {
                let mut th_obj = Map::new();
                if let Some(w) = th.warning {
                    th_obj.insert("warning".into(), json!(w));
                }
                if let Some(e) = th.error {
                    th_obj.insert("error".into(), json!(e));
                }
                obj["thresholds"] = Value::Object(th_obj);
            }
            obj
        })
        .collect();
    json!({
        "totalGates": items.len(),
        "passedCount": 0,
        "failedCount": 0,
        "warningCount": 0,
        "newViolationsCount": 0,
        "toleratedViolationsCount": 0,
        "ratchetOpportunities": 0,
        "isSuccess": true,
        "totalDurationMs": 0,
        "gates": items
    })
}

fn handle_gates_check(req: &HttpRequest, ctx: &ServerContext) -> HttpResponse {
    let body = req.body_json();
    let gate_id = req
        .query_param("gateId")
        .or_else(|| req.query_param("gate_id"))
        .or_else(|| {
            body.as_ref().and_then(|v| {
                v.get("gateId")
                    .or_else(|| v.get("gate_id"))
                    .and_then(Value::as_str)
            })
        });
    let include_tol = req
        .query_bool("includeTolerated")
        .or_else(|| {
            body.as_ref()
                .and_then(|v| v.get("includeTolerated").and_then(Value::as_bool))
        })
        .unwrap_or(true);
    let limit = req.query_usize("limit", 100).clamp(1, 500);
    match handle_gates_check_json(ctx, gate_id, include_tol, limit) {
        Ok(v) => HttpResponse::ok_json(&v),
        Err(e) => HttpResponse::server_error(e),
    }
}

pub fn handle_gates_check_json(
    ctx: &ServerContext,
    gate_id: Option<&str>,
    include_tolerated: bool,
    limit: usize,
) -> Result<Value, String> {
    let store = ctx.open_store()?;
    let engine = GateExecutionEngine::new(&store, &ctx.workspace_root);

    let report = if let Some(id) = gate_id.filter(|s| !s.trim().is_empty()) {
        let gate = engine
            .repository()
            .get_gate_by_id(id)
            .map_err(|e| e.to_string())?
            .ok_or_else(|| format!("Gate '{id}' not found."))?;
        engine
            .check_suite(Some(std::slice::from_ref(&gate)), None)
            .map_err(|e| e.to_string())?
    } else {
        let all = engine.repository().get_all_gates().unwrap_or_default();
        engine
            .check_suite(Some(&all), None)
            .map_err(|e| e.to_string())?
    };

    let mut ratchet_opportunities = 0usize;
    let gates: Vec<Value> = report
        .results
        .iter()
        .map(|r| {
            let status_str = match r.status {
                ce_gates::GateCheckStatus::Passed => "Passed",
                ce_gates::GateCheckStatus::PassedTolerated => "PassedTolerated",
                ce_gates::GateCheckStatus::Warning => "Warning",
                ce_gates::GateCheckStatus::FailedNew => "FailedNew",
                ce_gates::GateCheckStatus::Error => "Error",
            };
            let can_ratchet_down = r.baseline_count > r.violations.len();
            if can_ratchet_down {
                ratchet_opportunities += 1;
            }

            let tol_fps: std::collections::HashSet<&str> = r
                .tolerated_violations
                .iter()
                .map(|v| v.fingerprint.as_str())
                .collect();
            let v_iter: Box<dyn Iterator<Item = &ce_gates::GateViolation>> = if include_tolerated {
                Box::new(r.violations.iter())
            } else {
                Box::new(r.new_violations.iter())
            };
            let violations: Vec<Value> = v_iter
                .take(limit)
                .map(|v| format_violation_dto(v, tol_fps.contains(v.fingerprint.as_str())))
                .collect();

            let mut gobj = json!({
                "id": r.gate.id,
                "name": r.gate.name,
                "category": r.gate.category.as_str(),
                "platform": r.gate.platform,
                "scope": r.gate.scope.as_str(),
                "dimension": r.gate.dimension.as_str(),
                "severity": r.gate.severity.as_str(),
                "query": r.gate.query,
                "source": r.gate.source,
                "ratchetEnabled": r.gate.ratchet.enabled,
                "status": status_str,
                "totalViolations": r.violations.len(),
                "newViolationsCount": r.new_violations.len(),
                "toleratedViolationsCount": r.tolerated_violations.len(),
                "baselineCount": r.baseline_count,
                "canRatchetDown": can_ratchet_down,
                "durationMs": r.duration_ms,
                "violations": violations
            });
            if let Some(ref d) = r.gate.description {
                gobj["description"] = json!(d);
            }
            if let Some(ref rem) = r.gate.remediation {
                gobj["remediation"] = json!(rem);
            }
            if let Some(ref msg) = r.gate.message {
                gobj["message"] = json!(msg);
            }
            if let Some(ref tgt) = r.gate.target {
                gobj["target"] = json!(tgt);
            }
            if let Some(ref th) = r.gate.thresholds
                && (th.warning.is_some() || th.error.is_some())
            {
                let mut th_obj = Map::new();
                if let Some(w) = th.warning {
                    th_obj.insert("warning".into(), json!(w));
                }
                if let Some(e) = th.error {
                    th_obj.insert("error".into(), json!(e));
                }
                gobj["thresholds"] = Value::Object(th_obj);
            }
            if let Some(ref bp) = r.gate.ratchet.baseline {
                gobj["baselinePath"] = json!(bp);
            }
            if let Some(ref em) = r.error_message {
                gobj["errorMessage"] = json!(em);
            }
            gobj
        })
        .collect();

    Ok(json!({
        "isSuccess": report.is_success,
        "totalGates": report.total_gates,
        "passedCount": report.passed_count,
        "warningCount": report.warning_count,
        "failedCount": report.failed_count,
        "newViolationsCount": report.new_violations_count,
        "toleratedViolationsCount": report.tolerated_violations_count,
        "ratchetOpportunities": ratchet_opportunities,
        "totalDurationMs": report.total_duration_ms,
        "gates": gates
    }))
}

pub fn handle_test_gate_json(ctx: &ServerContext, body: &Value) -> Result<Value, String> {
    let query = body
        .get("query")
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
        .ok_or_else(|| "Missing 'query' field in body.".to_owned())?;
    let gate_id = body
        .get("gateId")
        .and_then(Value::as_str)
        .unwrap_or("TEST_GATE");
    let msg_tmpl = body.get("message").and_then(Value::as_str);
    let tgt_tmpl = body.get("target").and_then(Value::as_str);

    let mut cypher_params = BTreeMap::new();
    if let Some(obj) = body.get("parameters").and_then(Value::as_object) {
        for (k, v) in obj {
            cypher_params.insert(k.clone(), v.clone());
        }
    }

    let start = std::time::Instant::now();
    let store = ctx.open_store()?;
    let res = match store.execute_cypher(query, &cypher_params) {
        Ok(r) => r,
        Err(e) => {
            return Ok(json!({
                "success": false,
                "durationMs": start.elapsed().as_millis() as u64,
                "violationsCount": 0,
                "violations": [],
                "projectedColumns": [],
                "missingColumns": [],
                "error": e.to_string()
            }));
        }
    };
    let duration_ms = start.elapsed().as_millis() as u64;
    let parsed = ce_gates::parse_violations(gate_id, &res.columns, &res.rows, msg_tmpl, tgt_tmpl);
    let v_dtos: Vec<Value> = parsed
        .iter()
        .take(50)
        .map(|v| format_violation_dto(v, false))
        .collect();

    let has_graph_node = res.rows.first().is_some_and(|row| {
        row.iter().any(|val| {
            val.as_object()
                .is_some_and(|obj| obj.contains_key("id") && obj.contains_key("properties"))
        })
    });
    let mut missing_columns: Vec<&'static str> = Vec::new();
    if !res.rows.is_empty() && !res.columns.is_empty() && !has_graph_node {
        let mut required = vec!["file", "line", "symbol"];
        if tgt_tmpl.is_none_or(|s| s.trim().is_empty()) {
            required.push("target");
        }
        if msg_tmpl.is_none_or(|s| s.trim().is_empty()) {
            required.push("message");
        }
        for req_col in required {
            if !res
                .columns
                .iter()
                .any(|c| c.eq_ignore_ascii_case(req_col))
            {
                missing_columns.push(req_col);
            }
        }
    }

    Ok(json!({
        "success": true,
        "durationMs": duration_ms,
        "violationsCount": parsed.len(),
        "violations": v_dtos,
        "projectedColumns": res.columns,
        "missingColumns": missing_columns
    }))
}

fn format_violation_dto(v: &ce_gates::GateViolation, is_tolerated: bool) -> Value {
    let mut obj = json!({
        "gateId": v.gate_id,
        "file": v.file,
        "line": v.line,
        "column": v.column,
        "symbol": v.symbol,
        "message": v.message,
        "fingerprint": v.fingerprint,
        "isTolerated": is_tolerated
    });
    if let Some(ref t) = v.target {
        obj["target"] = json!(t);
    }
    if let Some(ref nid) = v.node_id {
        obj["nodeId"] = json!(nid);
    }
    if let Some(ref tnid) = v.target_node_id {
        obj["targetNodeId"] = json!(tnid);
    }
    obj
}

fn handle_gate_mutation(req: &HttpRequest, ctx: &ServerContext) -> HttpResponse {
    let body = req.body_json().unwrap_or(Value::Null);
    let action = req.path.trim_end_matches('/').rsplit('/').next().unwrap_or("");
    match action {
        "test" => match handle_test_gate_json(ctx, &body) {
            Ok(v) => HttpResponse::ok_json(&v),
            Err(e) => HttpResponse::bad_request(e),
        },
        "save" => match crate::mutations::save_gate_yaml(ctx, &body) {
            Ok(v) => HttpResponse::ok_json(&v),
            Err(e) => HttpResponse::bad_request(e),
        },
        "ratchet" => {
            let gate_id = body
                .get("gateId")
                .or_else(|| body.get("gate_id"))
                .and_then(Value::as_str);
            let update_all = body
                .get("updateAll")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            match crate::mutations::ratchet_gates_with_all(ctx, gate_id, update_all) {
                Ok(v) => HttpResponse::ok_json(&v),
                Err(e) => HttpResponse::server_error(e),
            }
        }
        "init" => {
            let overwrite = body
                .get("overwrite")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            match crate::mutations::init_gates_dir(ctx, overwrite) {
                Ok(v) => HttpResponse::ok_json(&v),
                Err(e) => HttpResponse::server_error(e),
            }
        }
        _ => HttpResponse::ok_json(&json!({ "success": true, "endpoint": req.path })),
    }
}
