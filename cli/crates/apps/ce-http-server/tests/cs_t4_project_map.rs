//! Tier 4 ProjectMap & DomainMap Identity tests ported from C#:
//! - `ProjectMapBuilderTests.cs` (18 tests)
//! - `DomainMapServiceIdentityTests.cs` (5 tests)
//! - `ProjectMapRemainingItemsTests.cs` (4 tests)

use ce_http_server::project_map::build_project_map_json;
use ce_http_server::routes::ServerContext;
use ce_http_server::topology::{
    clean_project_name_to_domain, load_explicit_domain_overrides, try_get_explicit_domain,
};
use ce_http_server::views::build_domain_architecture_dto;
use ce_ontology::{NodeKind, RelationshipKind};
use ce_parser_sdk::ParserRegistry;
use ce_storage::{IndexedEdgeRecord, IndexedGraphWriter, IndexedNodeRecord};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

static TEST_SEQ: AtomicU64 = AtomicU64::new(1);

struct PmWorkspace {
    root: PathBuf,
    db_path: PathBuf,
}

impl PmWorkspace {
    fn new(tag: &str) -> Self {
        let seq = TEST_SEQ.fetch_add(1, Ordering::Relaxed);
        let root = std::env::temp_dir().join(format!(
            "ce_http_pm_{tag}_{}_{seq}",
            std::process::id()
        ));
        let ce_dir = root.join(".ce");
        std::fs::create_dir_all(&ce_dir).expect("create temp .ce dir");
        let db_path = ce_dir.join("graph.db");
        Self { root, db_path }
    }

    fn write_graph(&self, nodes: &[SeedNode], edges: &[SeedEdge]) {
        let mut nid_map: HashMap<&str, i64> = HashMap::new();
        let mut n_recs = Vec::with_capacity(nodes.len());
        for (idx, n) in nodes.iter().enumerate() {
            let nid = (idx + 1) as i64;
            nid_map.insert(n.id.as_str(), nid);
            n_recs.push(IndexedNodeRecord {
                nid,
                id: &n.id,
                kind: n.kind,
                name: &n.name,
                path: n.path.as_deref(),
                file_path: n.file_path.as_deref(),
                properties_json: serde_json::to_string(&n.props).expect("props json"),
            });
        }
        let e_recs: Vec<IndexedEdgeRecord> = edges
            .iter()
            .map(|e| IndexedEdgeRecord {
                from_nid: *nid_map.get(e.from_id.as_str()).expect("from_nid"),
                to_nid: *nid_map.get(e.to_id.as_str()).expect("to_nid"),
                kind: e.kind,
                properties_json: None,
            })
            .collect();
        IndexedGraphWriter::write_atomic(&self.db_path, &self.root, &n_recs, &e_recs, &[], &[], false)
            .expect("write seeded graph");
    }

    fn ctx(&self) -> ServerContext {
        ServerContext {
            workspace_root: self.root.clone(),
            db_path: Some(self.db_path.clone()),
            version: "2.0.0-test".to_owned(),
            parsers: Arc::new(ParserRegistry::new()),
        }
    }
}

impl Drop for PmWorkspace {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

struct SeedNode {
    id: String,
    kind: NodeKind,
    name: String,
    path: Option<String>,
    file_path: Option<String>,
    props: Value,
}

struct SeedEdge {
    from_id: String,
    to_id: String,
    kind: RelationshipKind,
}

fn node(id: &str, kind: NodeKind, name: &str, path: &str, props: Value) -> SeedNode {
    SeedNode {
        id: id.to_owned(),
        kind,
        name: name.to_owned(),
        path: if path.is_empty() { None } else { Some(path.to_owned()) },
        file_path: if path.is_empty() { None } else { Some(path.to_owned()) },
        props,
    }
}

fn edge(from: &str, to: &str, kind: RelationshipKind) -> SeedEdge {
    SeedEdge {
        from_id: from.to_owned(),
        to_id: to.to_owned(),
        kind,
    }
}

fn find_node<'a>(dto: &'a Value, name: &str) -> Option<&'a Value> {
    dto["nodes"]
        .as_array()?
        .iter()
        .find(|n| n["name"].as_str() == Some(name))
}

#[test]
fn partition_groups_files_by_top_level_folders_into_modules() {
    let ws = PmWorkspace::new("pm_folders");
    let nodes = vec![
        node("ws:p:app", NodeKind::Project, "ShopApi", "apps/shop", json!({ "role": "Service", "file_count": 4 })),
        node("ws:f:1", NodeKind::File, "OrderCtrl.cs", "apps/shop/Controllers/OrderCtrl.cs", json!({ "line_count": 60 })),
        node("ws:f:2", NodeKind::File, "OrderSvc.cs", "apps/shop/Services/OrderSvc.cs", json!({ "line_count": 80 })),
        node("ws:f:3", NodeKind::File, "OrderRepo.cs", "apps/shop/Repositories/OrderRepo.cs", json!({ "line_count": 50 })),
        node("ws:f:4", NodeKind::File, "Order.cs", "apps/shop/Models/Order.cs", json!({ "line_count": 30 })),
    ];
    ws.write_graph(&nodes, &[]);

    let dto = build_project_map_json(&ws.ctx(), Some("ShopApi")).expect("project map");
    assert_eq!(dto["metadata"]["granularity"], "module");
    assert_eq!(dto["metadata"]["module_count"], "4");
    for mod_name in ["Controllers", "Services", "Repositories", "Models"] {
        assert!(find_node(&dto, mod_name).is_some(), "Missing folder module {mod_name}");
    }
}

#[test]
fn partition_drills_through_single_src_container_into_subfolders() {
    let ws = PmWorkspace::new("pm_drill_src");
    let nodes = vec![
        node("ws:p:web", NodeKind::Project, "WebApp", "apps/web", json!({ "role": "App" })),
        node("ws:f:1", NodeKind::File, "api.ts", "apps/web/src/controllers/api.ts", json!({ "line_count": 40 })),
        node("ws:f:2", NodeKind::File, "core.ts", "apps/web/src/services/core.ts", json!({ "line_count": 50 })),
        node("ws:f:3", NodeKind::File, "types.ts", "apps/web/src/models/types.ts", json!({ "line_count": 20 })),
    ];
    ws.write_graph(&nodes, &[]);

    let dto = build_project_map_json(&ws.ctx(), Some("WebApp")).expect("project map");
    assert_eq!(dto["metadata"]["source_root"], "apps/web/src");
    assert!(find_node(&dto, "controllers").is_some());
    assert!(find_node(&dto, "services").is_some());
    assert!(find_node(&dto, "models").is_some());
    assert!(find_node(&dto, "src").is_none());
}

#[test]
fn partition_uses_file_granularity_when_all_files_are_at_root() {
    let ws = PmWorkspace::new("pm_flat_files");
    let nodes = vec![
        node("ws:p:cli", NodeKind::Project, "TinyCli", "tools/tiny", json!({ "role": "CliTool" })),
        node("ws:f:1", NodeKind::File, "index.ts", "tools/tiny/index.ts", json!({ "line_count": 25 })),
        node("ws:f:2", NodeKind::File, "runner.ts", "tools/tiny/runner.ts", json!({ "line_count": 45 })),
    ];
    ws.write_graph(&nodes, &[]);

    let dto = build_project_map_json(&ws.ctx(), Some("TinyCli")).expect("project map");
    assert_eq!(dto["metadata"]["granularity"], "file");
    assert!(find_node(&dto, "index.ts").is_some());
    assert!(find_node(&dto, "runner.ts").is_some());
}

#[test]
fn partition_places_root_files_alongside_folders_into_root_module() {
    let ws = PmWorkspace::new("pm_root_bucket");
    let nodes = vec![
        node("ws:p:api", NodeKind::Project, "Api", "svc", json!({ "role": "Service" })),
        node("ws:f:0", NodeKind::File, "Program.cs", "svc/Program.cs", json!({ "line_count": 20 })),
        node("ws:f:1", NodeKind::File, "HomeCtrl.cs", "svc/Controllers/HomeCtrl.cs", json!({ "line_count": 40 })),
        node("ws:f:2", NodeKind::File, "CoreSvc.cs", "svc/Services/CoreSvc.cs", json!({ "line_count": 50 })),
    ];
    ws.write_graph(&nodes, &[]);

    let dto = build_project_map_json(&ws.ctx(), Some("Api")).expect("project map");
    assert_eq!(dto["metadata"]["granularity"], "module");
    assert!(find_node(&dto, "(root)").is_some());
    assert!(find_node(&dto, "Controllers").is_some());
}

#[test]
fn partition_excludes_test_files_and_tracks_excluded_count() {
    let ws = PmWorkspace::new("pm_excl_tests");
    let nodes = vec![
        node("ws:p:api", NodeKind::Project, "Orders", "orders", json!({ "role": "Service" })),
        node("ws:f:1", NodeKind::File, "Orders.cs", "orders/Services/Orders.cs", json!({ "line_count": 40 })),
        node("ws:f:t1", NodeKind::File, "OrdersTests.cs", "orders/tests/OrdersTests.cs", json!({ "is_test": "true", "line_count": 30 })),
        node("ws:f:t2", NodeKind::File, "Orders.spec.ts", "orders/Services/Orders.spec.ts", json!({ "is_test": "true", "line_count": 25 })),
    ];
    ws.write_graph(&nodes, &[]);

    let dto = build_project_map_json(&ws.ctx(), Some("Orders")).expect("project map");
    let excl: usize = dto["metadata"]["test_files_excluded"]
        .as_str()
        .unwrap_or("0")
        .parse()
        .unwrap_or(0);
    assert!(excl >= 2, "Expected >= 2 test files excluded, got {excl}");
    assert!(find_node(&dto, "tests").is_none());
}

#[test]
fn partition_excludes_build_scripts_when_build_orchestrator_or_subprojects() {
    let ws = PmWorkspace::new("pm_build_orch");
    let nodes = vec![
        node("ws:p:mono", NodeKind::Project, "Monorepo", "mono", json!({ "role": "Service", "is_build_orchestrator": "true" })),
        node("ws:f:mk", NodeKind::File, "Makefile", "mono/Makefile", json!({ "line_count": 15 })),
        node("ws:f:app", NodeKind::File, "App.ts", "mono/app/App.ts", json!({ "line_count": 40 })),
    ];
    ws.write_graph(&nodes, &[]);

    let dto = build_project_map_json(&ws.ctx(), Some("Monorepo")).expect("project map");
    assert!(find_node(&dto, "app").is_some());
    assert!(find_node(&dto, "(root)").is_none(), "Makefile should be excluded");
}

#[test]
fn build_lifts_symbol_edges_across_modules_and_excludes_self_loops() {
    let ws = PmWorkspace::new("pm_lift_edges");
    let nodes = vec![
        node("ws:p:app", NodeKind::Project, "App", "app", json!({ "role": "Service" })),
        node("ws:f:1", NodeKind::File, "Api.cs", "app/Controllers/Api.cs", json!({ "line_count": 30 })),
        node("ws:f:2", NodeKind::File, "SvcA.cs", "app/Services/SvcA.cs", json!({ "line_count": 40 })),
        node("ws:f:3", NodeKind::File, "SvcB.cs", "app/Services/SvcB.cs", json!({ "line_count": 40 })),
    ];
    let edges = vec![
        edge("ws:f:1", "ws:f:2", RelationshipKind::Calls),
        edge("ws:f:2", "ws:f:3", RelationshipKind::Calls), // same folder -> self-loop excluded
    ];
    ws.write_graph(&nodes, &edges);

    let dto = build_project_map_json(&ws.ctx(), Some("App")).expect("project map");
    let edges_arr = dto["edges"].as_array().expect("edges");
    assert_eq!(edges_arr.len(), 1, "Only cross-module edge must survive");
    assert_eq!(edges_arr[0]["source"], "pm:mod:Controllers");
    assert_eq!(edges_arr[0]["target"], "pm:mod:Services");
}

#[test]
fn build_links_resources_and_marks_touches_data() {
    let ws = PmWorkspace::new("pm_res_links");
    let nodes = vec![
        node("ws:p:app", NodeKind::Project, "App", "app", json!({ "role": "Service" })),
        node("ws:f:1", NodeKind::File, "Api.cs", "app/Controllers/Api.cs", json!({ "line_count": 20 })),
        node("ws:f:2", NodeKind::File, "Store.cs", "app/Persistence/Store.cs", json!({ "line_count": 30 })),
        node("ws:db:pg", NodeKind::Database, "MainDb", "", json!({ "engine": "Postgres" })),
    ];
    let edges = vec![
        edge("ws:f:1", "ws:f:2", RelationshipKind::Calls),
        edge("ws:f:2", "ws:db:pg", RelationshipKind::UsesDb),
    ];
    ws.write_graph(&nodes, &edges);

    let dto = build_project_map_json(&ws.ctx(), Some("App")).expect("project map");
    assert_eq!(dto["metadata"]["resource_count"], "1");
    let pers = find_node(&dto, "Persistence").expect("Persistence module");
    assert_eq!(pers["properties"]["touches_data"], "true");
    assert_eq!(pers["properties"]["tier"], "3");
    assert!(
        dto["edges"]
            .as_array()
            .expect("edges")
            .iter()
            .any(|e| e["category"] == "resource" && e["target"] == "ws:db:pg")
    );
}

#[test]
fn build_applies_entry_points_and_assigns_tier_1() {
    let ws = PmWorkspace::new("pm_tiers");
    let nodes = vec![
        node("ws:p:app", NodeKind::Project, "App", "app", json!({ "role": "Service" })),
        node("ws:f:1", NodeKind::File, "Ctrl.cs", "app/Handlers/Ctrl.cs", json!({ "line_count": 20 })),
        node("ws:f:2", NodeKind::File, "Dom.cs", "app/Domain/Dom.cs", json!({ "line_count": 30 })),
        node("ws:f:3", NodeKind::File, "Repo.cs", "app/Repos/Repo.cs", json!({ "line_count": 25 })),
        node("ws:f:4", NodeKind::File, "Dto.cs", "app/Shared/Dto.cs", json!({ "line_count": 15 })),
        node("ws:ep:1", NodeKind::Endpoint, "GET /items", "app/Handlers/Ctrl.cs", json!({ "http_method": "GET" })),
    ];
    let edges = vec![
        edge("ws:f:1", "ws:f:2", RelationshipKind::Calls),
        edge("ws:f:2", "ws:f:3", RelationshipKind::Calls),
        edge("ws:f:2", "ws:f:4", RelationshipKind::Calls),
        edge("ws:f:3", "ws:f:4", RelationshipKind::Calls),
    ];
    ws.write_graph(&nodes, &edges);

    let dto = build_project_map_json(&ws.ctx(), Some("App")).expect("project map");
    assert_eq!(find_node(&dto, "Handlers").expect("Handlers")["properties"]["tier"], "1");
    assert_eq!(find_node(&dto, "Domain").expect("Domain")["properties"]["tier"], "2");
    assert_eq!(find_node(&dto, "Repos").expect("Repos")["properties"]["tier"], "3");
    assert_eq!(find_node(&dto, "Shared").expect("Shared")["properties"]["tier"], "4");
}

#[test]
fn build_detects_circular_module_dependencies_via_tarjan_sccs() {
    let ws = PmWorkspace::new("pm_cycles");
    let nodes = vec![
        node("ws:p:app", NodeKind::Project, "App", "app", json!({ "role": "Service" })),
        node("ws:f:a", NodeKind::File, "A.cs", "app/ModA/A.cs", json!({ "line_count": 10 })),
        node("ws:f:b", NodeKind::File, "B.cs", "app/ModB/B.cs", json!({ "line_count": 10 })),
        node("ws:f:c", NodeKind::File, "C.cs", "app/ModC/C.cs", json!({ "line_count": 10 })),
    ];
    let edges = vec![
        edge("ws:f:a", "ws:f:b", RelationshipKind::Calls),
        edge("ws:f:b", "ws:f:c", RelationshipKind::Calls),
        edge("ws:f:c", "ws:f:a", RelationshipKind::Calls),
    ];
    ws.write_graph(&nodes, &edges);

    let dto = build_project_map_json(&ws.ctx(), Some("App")).expect("project map");
    assert_eq!(dto["metadata"]["cycle_count"], "1");
    assert!(
        dto["edges"]
            .as_array()
            .expect("edges")
            .iter()
            .all(|e| e["properties"]["is_circular"] == "true")
    );
}

#[test]
fn build_computes_fan_in_fan_out_and_instability_metrics() {
    let ws = PmWorkspace::new("pm_metrics");
    let nodes = vec![
        node("ws:p:app", NodeKind::Project, "App", "app", json!({ "role": "Service" })),
        node("ws:f:a", NodeKind::File, "A.cs", "app/Alpha/A.cs", json!({ "line_count": 10 })),
        node("ws:f:b", NodeKind::File, "B.cs", "app/Beta/B.cs", json!({ "line_count": 10 })),
        node("ws:f:c", NodeKind::File, "C.cs", "app/Gamma/C.cs", json!({ "line_count": 10 })),
    ];
    let edges = vec![
        edge("ws:f:a", "ws:f:b", RelationshipKind::Calls),
        edge("ws:f:a", "ws:f:c", RelationshipKind::Calls),
        edge("ws:f:b", "ws:f:c", RelationshipKind::Calls),
    ];
    ws.write_graph(&nodes, &edges);

    let dto = build_project_map_json(&ws.ctx(), Some("App")).expect("project map");
    let beta = find_node(&dto, "Beta").expect("Beta");
    assert_eq!(beta["properties"]["fan_in"], "1");
    assert_eq!(beta["properties"]["fan_out"], "1");
    assert_eq!(beta["properties"]["instability"], "0.50");
}

#[test]
fn class_map_builds_type_modules_with_methods_and_implemented_interfaces() {
    let ws = PmWorkspace::new("pm_class_map");
    let nodes = vec![
        node("ws:p:app", NodeKind::Project, "App", "app", json!({ "role": "Service" })),
        node("ws:f:1", NodeKind::File, "Ctrl.cs", "app/Ctrl.cs", json!({ "line_count": 30 })),
        node("ws:f:2", NodeKind::File, "Svc.cs", "app/Svc.cs", json!({ "line_count": 40 })),
        node("ws:f:3", NodeKind::File, "ISvc.cs", "app/ISvc.cs", json!({ "line_count": 10 })),
        node("ws:t:ctrl", NodeKind::Type, "OrderController", "app/Ctrl.cs", json!({ "type_kind": "class", "start_line": 5 })),
        node("ws:t:svc", NodeKind::Type, "OrderService", "app/Svc.cs", json!({ "type_kind": "class", "start_line": 5 })),
        node("ws:t:isvc", NodeKind::Type, "IOrderService", "app/ISvc.cs", json!({ "type_kind": "interface", "start_line": 1 })),
        node("ws:fn:1", NodeKind::Function, "PostOrder", "app/Ctrl.cs", json!({ "start_line": 10 })),
        node("ws:fn:2", NodeKind::Function, "ProcessOrder", "app/Svc.cs", json!({ "start_line": 10 })),
        node("ws:ep:1", NodeKind::Endpoint, "POST /orders", "app/Ctrl.cs", json!({})),
    ];
    let edges = vec![
        edge("ws:t:ctrl", "ws:fn:1", RelationshipKind::Defines),
        edge("ws:t:svc", "ws:fn:2", RelationshipKind::Defines),
        edge("ws:t:svc", "ws:t:isvc", RelationshipKind::Implements),
        edge("ws:fn:1", "ws:fn:2", RelationshipKind::Calls),
    ];
    ws.write_graph(&nodes, &edges);

    let dto = build_project_map_json(&ws.ctx(), Some("App")).expect("class map");
    assert_eq!(dto["metadata"]["granularity"], "class");
    let svc = find_node(&dto, "OrderService").expect("OrderService");
    assert!(svc["properties"]["interfaces"].as_str().unwrap_or("").contains("IOrderService"));
}

#[test]
fn class_map_excludes_test_types_and_constructors() {
    let ws = PmWorkspace::new("pm_class_excl");
    let nodes = vec![
        node("ws:p:app", NodeKind::Project, "App", "app", json!({ "role": "Service" })),
        node("ws:f:1", NodeKind::File, "Svc.cs", "app/Svc.cs", json!({ "line_count": 30 })),
        node("ws:t:svc", NodeKind::Type, "OrderService", "app/Svc.cs", json!({ "type_kind": "class" })),
        node("ws:t:tst", NodeKind::Type, "OrderServiceTests", "app/Svc.Tests.cs", json!({ "type_kind": "class", "is_test": "true" })),
        node("ws:fn:ctor", NodeKind::Function, ".ctor", "app/Svc.cs", json!({ "start_line": 5 })),
        node("ws:fn:run", NodeKind::Function, "Execute", "app/Svc.cs", json!({ "start_line": 12 })),
    ];
    let edges = vec![
        edge("ws:t:svc", "ws:fn:ctor", RelationshipKind::Defines),
        edge("ws:t:svc", "ws:fn:run", RelationshipKind::Defines),
    ];
    ws.write_graph(&nodes, &edges);

    let dto = build_project_map_json(&ws.ctx(), Some("App")).expect("class map");
    assert!(find_node(&dto, "OrderServiceTests").is_none());
    let svc = find_node(&dto, "OrderService").expect("OrderService");
    assert!(!svc["properties"]["methods"].as_str().unwrap_or("").contains(".ctor"));
}

#[test]
fn class_map_assigns_bfs_depth_and_tier_from_entrypoint_roots() {
    let ws = PmWorkspace::new("pm_class_bfs");
    let nodes = vec![
        node("ws:p:app", NodeKind::Project, "App", "app", json!({ "role": "Service" })),
        node("ws:f:1", NodeKind::File, "Ctrl.cs", "app/Ctrl.cs", json!({ "line_count": 20 })),
        node("ws:f:2", NodeKind::File, "Svc.cs", "app/Svc.cs", json!({ "line_count": 20 })),
        node("ws:t:ctrl", NodeKind::Type, "ApiController", "app/Ctrl.cs", json!({ "type_kind": "class" })),
        node("ws:t:svc", NodeKind::Type, "WorkerService", "app/Svc.cs", json!({ "type_kind": "class" })),
        node("ws:fn:c", NodeKind::Function, "Handle", "app/Ctrl.cs", json!({ "start_line": 5 })),
        node("ws:fn:s", NodeKind::Function, "Run", "app/Svc.cs", json!({ "start_line": 5 })),
        node("ws:ep:1", NodeKind::Endpoint, "GET /ping", "app/Ctrl.cs", json!({})),
    ];
    let edges = vec![
        edge("ws:t:ctrl", "ws:fn:c", RelationshipKind::Defines),
        edge("ws:t:svc", "ws:fn:s", RelationshipKind::Defines),
        edge("ws:fn:c", "ws:fn:s", RelationshipKind::Calls),
    ];
    ws.write_graph(&nodes, &edges);

    let dto = build_project_map_json(&ws.ctx(), Some("App")).expect("bfs");
    let ctrl = find_node(&dto, "ApiController").expect("ApiController");
    assert_eq!(ctrl["properties"]["tier"], "1");
}

#[test]
fn build_respects_excluded_subpaths_on_project_node() {
    let ws = PmWorkspace::new("pm_excl_subpaths");
    let nodes = vec![
        node("ws:p:app", NodeKind::Project, "App", "app", json!({ "role": "Service", "excluded_subpaths": ["vendor"] })),
        node("ws:f:1", NodeKind::File, "Core.ts", "app/core/Core.ts", json!({ "line_count": 20 })),
        node("ws:f:2", NodeKind::File, "Gen.ts", "app/vendor/Gen.ts", json!({ "line_count": 20 })),
    ];
    ws.write_graph(&nodes, &[]);

    let dto = build_project_map_json(&ws.ctx(), Some("App")).expect("excluded subpaths");
    assert!(find_node(&dto, "core").is_some());
    assert!(find_node(&dto, "vendor").is_none());
}

#[test]
fn build_handles_build_orchestrator_with_subprojects() {
    let ws = PmWorkspace::new("pm_orch_sub");
    let nodes = vec![
        node("ws:p:root", NodeKind::Project, "RootOrch", ".", json!({ "is_build_orchestrator": "true" })),
        node("ws:p:sub1", NodeKind::Project, "SubA", "packages/suba", json!({ "role": "Library" })),
        node("ws:f:s1", NodeKind::File, "index.ts", "packages/suba/index.ts", json!({ "line_count": 30 })),
    ];
    let edges = vec![edge("ws:p:root", "ws:p:sub1", RelationshipKind::Contains)];
    ws.write_graph(&nodes, &edges);

    let dto = build_project_map_json(&ws.ctx(), Some("RootOrch")).expect("orch");
    assert!(dto["nodes"].as_array().expect("nodes").len() >= 1);
}

#[test]
fn build_selects_requested_scope_among_multiple_projects() {
    let ws = PmWorkspace::new("pm_scope_sel");
    let nodes = vec![
        node("ws:p:ord", NodeKind::Project, "Orders", "orders", json!({ "role": "Service" })),
        node("ws:p:bil", NodeKind::Project, "Billing", "billing", json!({ "role": "Service" })),
        node("ws:f:o", NodeKind::File, "O.cs", "orders/O.cs", json!({ "line_count": 10 })),
        node("ws:f:b", NodeKind::File, "B.cs", "billing/B.cs", json!({ "line_count": 10 })),
    ];
    ws.write_graph(&nodes, &[]);

    let dto = build_project_map_json(&ws.ctx(), Some("Billing")).expect("billing scope");
    assert_eq!(dto["metadata"]["project_name"], "Billing");
}

#[test]
fn build_defaults_to_runnable_project_over_library_when_scope_omitted() {
    let ws = PmWorkspace::new("pm_default_runnable");
    let nodes = vec![
        node("ws:p:lib", NodeKind::Project, "CommonLib", "lib", json!({ "role": "Library", "file_count": 50 })),
        node("ws:p:svc", NodeKind::Project, "OrdersApi", "api", json!({ "role": "Service", "file_count": 5 })),
        node("ws:f:l", NodeKind::File, "L.cs", "lib/L.cs", json!({ "line_count": 100 })),
        node("ws:f:s", NodeKind::File, "S.cs", "api/S.cs", json!({ "line_count": 20 })),
    ];
    ws.write_graph(&nodes, &[]);

    let dto = build_project_map_json(&ws.ctx(), None).expect("default runnable");
    assert_eq!(dto["metadata"]["project_name"], "OrdersApi");
}

#[test]
fn explicit_domain_override_reads_services_and_projects_arrays_from_domains_json() {
    let ws = PmWorkspace::new("dom_ov");
    std::fs::write(
        ws.root.join(".ce").join("domains.json"),
        serde_json::to_string(&json!({
            "domains": [
                { "name": "Checkout", "services": ["orders-api"], "projects": ["Billing.Svc"] }
            ],
            "overrides": { "payments-worker": "Payments" }
        }))
        .expect("json"),
    )
    .expect("write domains.json");

    let map = load_explicit_domain_overrides(&ws.root);
    assert_eq!(try_get_explicit_domain("orders-api", None, &map).as_deref(), Some("Checkout"));
    assert_eq!(try_get_explicit_domain("Billing.Svc", None, &map).as_deref(), Some("Checkout"));
    assert_eq!(try_get_explicit_domain("payments-worker", None, &map).as_deref(), Some("Payments"));
}

#[test]
fn explicit_domain_override_ignores_retired_codeexplorer_domains_json() {
    let ws = PmWorkspace::new("dom_legacy");
    let legacy_dir = ws.root.join(".codeexplorer");
    std::fs::create_dir_all(&legacy_dir).expect("mkdir .codeexplorer");
    std::fs::write(
        legacy_dir.join("domains.json"),
        r#"{"domains":[{"name":"Fulfillment","services":["shipping-svc"]}],"overrides":{}}"#,
    )
    .expect("write legacy domains.json");

    let map = load_explicit_domain_overrides(&ws.root);
    assert_eq!(try_get_explicit_domain("shipping-svc", None, &map), None);
}

#[test]
fn clean_project_name_to_domain_normalizes_service_suffixes_and_prefixes() {
    assert_eq!(clean_project_name_to_domain("Company.Services.Ordering.Api"), "ordering");
    assert_eq!(clean_project_name_to_domain("service-payments"), "payments");
    assert_eq!(clean_project_name_to_domain("srv-billing"), "billing");
    assert_eq!(clean_project_name_to_domain("checkout-bff"), "checkout-bff");
}

#[test]
fn build_domain_architecture_excludes_test_and_docs_projects() {
    let ws = PmWorkspace::new("dom_excl_tests");
    let nodes = vec![
        node("ws:svc:ord", NodeKind::Service, "orders", "services/orders", json!({})),
        node("ws:ts:ord", NodeKind::TestSuite, "Orders.Tests", "tests/orders", json!({})),
        node("ws:p:doc", NodeKind::Project, "telemetry-docs", "docs/telemetry", json!({ "role": "Docs" })),
    ];
    ws.write_graph(&nodes, &[]);

    let arch = build_domain_architecture_dto(&ws.ctx(), false).expect("arch");
    let names: Vec<&str> = arch["nodes"]
        .as_array()
        .expect("nodes")
        .iter()
        .filter_map(|d| d["name"].as_str())
        .collect();
    assert!(names.iter().any(|n| n.eq_ignore_ascii_case("Orders")));
    assert!(!names.iter().any(|n| n.to_ascii_lowercase().contains("test")));
    assert!(!names.iter().any(|n| n.to_ascii_lowercase().contains("doc")));
}

#[test]
fn build_domain_architecture_keeps_architectural_subsystem_library() {
    let ws = PmWorkspace::new("dom_arch_sub");
    let nodes = vec![
        node("ws:p:gw", NodeKind::Project, "ApiGateway", "gateway", json!({ "role": "Library", "architectural_subsystem": "true" })),
        node("ws:svc:ord", NodeKind::Service, "Orders", "services/orders", json!({})),
    ];
    ws.write_graph(&nodes, &[]);

    let arch = build_domain_architecture_dto(&ws.ctx(), false).expect("domain arch");
    let mut all_names: Vec<&str> = Vec::new();
    for n in arch["nodes"].as_array().expect("nodes") {
        if let Some(nm) = n["name"].as_str() {
            all_names.push(nm);
        }
        if let Some(projs) = n["projects"].as_array() {
            for p in projs {
                if let Some(pn) = p["name"].as_str() {
                    all_names.push(pn);
                }
            }
        }
    }
    assert!(all_names.iter().any(|n| n.eq_ignore_ascii_case("Orders")), "got {all_names:?}");
    assert!(all_names.iter().any(|n| n.eq_ignore_ascii_case("ApiGateway")), "got {all_names:?}");
}

#[test]
fn build_domain_architecture_excludes_workspace_aggregators() {
    let ws = PmWorkspace::new("dom_arch_ws_agg");
    let nodes = vec![
        node(
            "proj:rust:cli:cli",
            NodeKind::Project,
            "cli",
            "cli/Cargo.toml",
            json!({ "role": "Project", "primary_role": "Project", "project_type": "workspace", "is_aggregator": true }),
        ),
        node(
            "proj:dotnet:bitwarden-server",
            NodeKind::Project,
            "bitwarden-server",
            "bitwarden-server.slnx",
            json!({ "role": "Project", "project_type": "workspace", "is_aggregator": true }),
        ),
        node(
            "proj:rust:cli/crates/apps/ce-cli:ce-cli",
            NodeKind::Project,
            "ce-cli",
            "cli/crates/apps/ce-cli/Cargo.toml",
            json!({ "role": "CliTool", "project_type": "rust" }),
        ),
        node(
            "ws:cli:ce-cli",
            NodeKind::CliTool,
            "ce-cli",
            "cli/crates/apps/ce-cli",
            json!({ "project_id": "proj:rust:cli/crates/apps/ce-cli:ce-cli", "project_type": "rust" }),
        ),
        node(
            "ws:app:code-explorer-vscode",
            NodeKind::App,
            "code-explorer-vscode",
            "vscode-extension",
            json!({ "project_type": "typescript" }),
        ),
    ];
    ws.write_graph(&nodes, &[]);

    let arch = build_domain_architecture_dto(&ws.ctx(), true).expect("domain arch");
    let names: Vec<&str> = arch["nodes"]
        .as_array()
        .expect("nodes")
        .iter()
        .filter_map(|n| n["name"].as_str())
        .collect();
    assert!(names.iter().any(|n| *n == "ce-cli"), "expected ce-cli in {names:?}");
    assert!(
        names.iter().any(|n| *n == "code-explorer-vscode"),
        "expected code-explorer-vscode in {names:?}"
    );
    assert!(
        !names.iter().any(|n| n.eq_ignore_ascii_case("cli")),
        "Cargo workspace aggregator `cli` must not appear as a Service in {names:?}"
    );
    assert!(
        !names.iter().any(|n| n.eq_ignore_ascii_case("bitwarden-server")),
        ".NET solution aggregator `bitwarden-server` must not appear as a Service in {names:?}"
    );
}

#[test]
fn remaining_project_map_metadata_includes_four_tier_legend_and_counts() {
    let ws = PmWorkspace::new("pm_rem_meta");
    let nodes = vec![
        node("ws:p:app", NodeKind::Project, "App", "app", json!({ "role": "Service" })),
        node("ws:f:1", NodeKind::File, "A.cs", "app/A/A.cs", json!({ "line_count": 10 })),
        node("ws:f:2", NodeKind::File, "B.cs", "app/B/B.cs", json!({ "line_count": 10 })),
    ];
    ws.write_graph(&nodes, &[]);

    let dto = build_project_map_json(&ws.ctx(), Some("App")).expect("pm");
    let tiers_raw = dto["metadata"]["tiers"].as_str().expect("tiers json string");
    let tiers: Value = serde_json::from_str(tiers_raw).expect("valid tiers JSON");
    assert!(tiers.as_array().expect("tiers array").len() >= 4);
}

#[test]
fn remaining_project_map_handles_python_or_ts_free_functions_as_file_modules() {
    let ws = PmWorkspace::new("pm_rem_free_fn");
    let nodes = vec![
        node("ws:p:py", NodeKind::Project, "WorkerPy", "worker", json!({ "role": "Worker", "language": "Python" })),
        node("ws:f:1", NodeKind::File, "handlers.py", "worker/handlers.py", json!({ "line_count": 30 })),
        node("ws:f:2", NodeKind::File, "db.py", "worker/db.py", json!({ "line_count": 25 })),
        node("ws:fn:1", NodeKind::Function, "handle_job", "worker/handlers.py", json!({ "start_line": 3 })),
        node("ws:fn:2", NodeKind::Function, "save_row", "worker/db.py", json!({ "start_line": 4 })),
    ];
    let edges = vec![edge("ws:fn:1", "ws:fn:2", RelationshipKind::Calls)];
    ws.write_graph(&nodes, &edges);

    let dto = build_project_map_json(&ws.ctx(), Some("WorkerPy")).expect("free functions");
    assert!(dto["nodes"].as_array().expect("nodes").len() >= 2);
}

#[test]
fn remaining_project_map_empty_project_returns_empty_modules_without_error() {
    let ws = PmWorkspace::new("pm_rem_empty");
    let nodes = vec![node("ws:p:e", NodeKind::Project, "EmptyProj", "empty", json!({ "role": "Service" }))];
    ws.write_graph(&nodes, &[]);

    let dto = build_project_map_json(&ws.ctx(), Some("EmptyProj")).expect("empty project ok");
    assert_eq!(dto["metadata"]["module_count"], "0");
    assert_eq!(dto["nodes"].as_array().expect("nodes").len(), 0);
}

#[test]
fn remaining_project_map_deduplicates_multi_edge_kinds_and_caps_samples() {
    let ws = PmWorkspace::new("pm_rem_samples");
    let nodes = vec![
        node("ws:p:app", NodeKind::Project, "App", "app", json!({ "role": "Service" })),
        node("ws:f:a1", NodeKind::File, "A1.ts", "app/ModA/A1.ts", json!({ "line_count": 20 })),
        node("ws:f:a2", NodeKind::File, "A2.ts", "app/ModA/A2.ts", json!({ "line_count": 20 })),
        node("ws:f:a3", NodeKind::File, "A3.ts", "app/ModA/A3.ts", json!({ "line_count": 20 })),
        node("ws:f:a4", NodeKind::File, "A4.ts", "app/ModA/A4.ts", json!({ "line_count": 20 })),
        node("ws:f:a5", NodeKind::File, "A5.ts", "app/ModA/A5.ts", json!({ "line_count": 20 })),
        node("ws:f:a6", NodeKind::File, "A6.ts", "app/ModA/A6.ts", json!({ "line_count": 20 })),
        node("ws:f:b1", NodeKind::File, "B1.ts", "app/ModB/B1.ts", json!({ "line_count": 20 })),
    ];
    let edges = vec![
        edge("ws:f:a1", "ws:f:b1", RelationshipKind::Calls),
        edge("ws:f:a2", "ws:f:b1", RelationshipKind::Calls),
        edge("ws:f:a3", "ws:f:b1", RelationshipKind::Calls),
        edge("ws:f:a4", "ws:f:b1", RelationshipKind::UsesType),
        edge("ws:f:a5", "ws:f:b1", RelationshipKind::Calls),
        edge("ws:f:a6", "ws:f:b1", RelationshipKind::Calls),
    ];
    ws.write_graph(&nodes, &edges);

    let dto = build_project_map_json(&ws.ctx(), Some("App")).expect("samples");
    let edges_arr = dto["edges"].as_array().expect("edges");
    assert_eq!(edges_arr.len(), 1);
    assert_eq!(edges_arr[0]["properties"]["call_count"], "6");
    let samples: Vec<Value> = serde_json::from_str(
        edges_arr[0]["properties"]["samples"].as_str().expect("samples json"),
    )
    .expect("parse samples");
    assert!(samples.len() <= 5, "Samples must be capped at 5");
}
