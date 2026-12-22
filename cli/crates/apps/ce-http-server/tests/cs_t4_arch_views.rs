//! Tier 4 Architecture View Engine tests ported from C#:
//! - `ArchitectureViewEngineTests.cs` (24 tests)
//! - `ArchitectureViewV2ProjectionsTests.cs` (2 tests)

use ce_http_server::ontology_api::{
    build_bounded_contexts_dto, build_catalog_dto, build_ontology_layers_dto,
    build_ontology_schema_response, build_ontology_services_list, build_service_capabilities_dto,
    build_service_contracts_dto, serialize_bounded_context_map_mermaid,
};
use ce_http_server::routes::ServerContext;
use ce_http_server::views::{
    ViewQueryOptions, build_domain_architecture_dto, build_view_graph_dto,
    build_view_graph_with_opts,
};
use ce_http_server::views_project::{
    build_call_flow_dto, build_component_view_dto, build_data_flow_dto, build_database_map_dto,
    build_project_dependencies_dto, build_service_flow_dto, export_mermaid_diagram,
};
use ce_ontology::{NodeKind, RelationshipKind};
use ce_parser_sdk::ParserRegistry;
use ce_storage::{GraphStore, IndexedEdgeRecord, IndexedGraphWriter, IndexedNodeRecord};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

static TEST_SEQ: AtomicU64 = AtomicU64::new(1);

struct TestDbWorkspace {
    root: PathBuf,
    db_path: PathBuf,
}

impl TestDbWorkspace {
    fn new(tag: &str) -> Self {
        let seq = TEST_SEQ.fetch_add(1, Ordering::Relaxed);
        let root = std::env::temp_dir().join(format!(
            "ce_http_arch_views_{tag}_{}_{seq}",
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

    fn seed_sql(&self, sql: &str) {
        let store = GraphStore::open(&self.db_path).expect("open seeded graph writable");
        store.seed_test_sql(sql).expect("seed SQL");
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

impl Drop for TestDbWorkspace {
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

fn make_node(id: &str, kind: NodeKind, name: &str, path: &str, props: Value) -> SeedNode {
    SeedNode {
        id: id.to_owned(),
        kind,
        name: name.to_owned(),
        path: if path.is_empty() {
            None
        } else {
            Some(path.to_owned())
        },
        file_path: if path.is_empty() {
            None
        } else {
            Some(path.to_owned())
        },
        props,
    }
}

fn make_edge(from: &str, to: &str, kind: RelationshipKind) -> SeedEdge {
    SeedEdge {
        from_id: from.to_owned(),
        to_id: to.to_owned(),
        kind,
    }
}

fn seed_rich_microservices(ws: &TestDbWorkspace) {
    let nodes = vec![
        make_node(
            "ws:app:web",
            NodeKind::App,
            "WebFrontend",
            "apps/web",
            json!({ "role": "FrontendApp", "framework": "React", "language": "TypeScript" }),
        ),
        make_node(
            "ws:svc:orders",
            NodeKind::Service,
            "orders",
            "services/orders",
            json!({ "role": "Service", "framework": "ASP.NET Core", "language": "C#" }),
        ),
        make_node(
            "ws:svc:billing",
            NodeKind::Service,
            "billing",
            "services/billing",
            json!({ "role": "Service", "framework": "ASP.NET Core", "language": "C#" }),
        ),
        make_node(
            "ws:p:shared",
            NodeKind::Project,
            "Shared.Kernel",
            "libs/shared",
            json!({ "role": "SharedLibrary", "is_library": "true", "language": "C#" }),
        ),
        make_node(
            "ws:db:ordersdb",
            NodeKind::Database,
            "OrdersDb",
            "services/orders/db",
            json!({ "engine": "Postgres", "db_type": "postgresql" }),
        ),
        make_node(
            "ws:tbl:orders",
            NodeKind::Table,
            "orders",
            "services/orders/db",
            json!({ "database": "OrdersDb" }),
        ),
        make_node(
            "ws:top:order_created",
            NodeKind::Topic,
            "order.created",
            "services/orders/events",
            json!({ "broker_type": "kafka" }),
        ),
        make_node(
            "ws:ep:create_order",
            NodeKind::Endpoint,
            "/api/orders",
            "services/orders/OrderController.cs",
            json!({ "protocol": "REST", "http_method": "POST", "route_template": "/api/orders" }),
        ),
        make_node(
            "ws:es:stripe",
            NodeKind::ExternalService,
            "api.stripe.com",
            "services/billing/StripeClient.cs",
            json!({ "protocol": "HTTPS" }),
        ),
        make_node(
            "ws:t:order_ctrl",
            NodeKind::Type,
            "OrderController",
            "services/orders/OrderController.cs",
            json!({ "type_kind": "Class" }),
        ),
        make_node(
            "ws:t:order_svc",
            NodeKind::Type,
            "OrderDomainService",
            "services/orders/OrderDomainService.cs",
            json!({ "type_kind": "Class" }),
        ),
        make_node(
            "ws:t:billing_svc",
            NodeKind::Type,
            "BillingProcessor",
            "services/billing/BillingProcessor.cs",
            json!({ "type_kind": "Class" }),
        ),
        make_node(
            "ws:fn:create_order",
            NodeKind::Function,
            "CreateOrderAsync",
            "services/orders/OrderController.cs",
            json!({ "start_line": 22 }),
        ),
        make_node(
            "ws:fn:save_order",
            NodeKind::Function,
            "SaveOrderAsync",
            "services/orders/OrderDomainService.cs",
            json!({ "start_line": 48 }),
        ),
    ];

    let edges = vec![
        make_edge("ws:app:web", "ws:svc:orders", RelationshipKind::ServiceCall),
        make_edge("ws:svc:orders", "ws:svc:billing", RelationshipKind::ServiceCall),
        make_edge("ws:svc:orders", "ws:p:shared", RelationshipKind::DependsOn),
        make_edge("ws:svc:billing", "ws:p:shared", RelationshipKind::DependsOn),
        make_edge("ws:svc:orders", "ws:db:ordersdb", RelationshipKind::UsesDb),
        make_edge("ws:db:ordersdb", "ws:tbl:orders", RelationshipKind::Contains),
        make_edge("ws:svc:orders", "ws:top:order_created", RelationshipKind::PublishesTo),
        make_edge("ws:svc:billing", "ws:top:order_created", RelationshipKind::SubscribesTo),
        make_edge("ws:svc:orders", "ws:ep:create_order", RelationshipKind::ExposesEndpoint),
        make_edge("ws:ep:create_order", "ws:fn:create_order", RelationshipKind::ExposedBy),
        make_edge("ws:fn:create_order", "ws:fn:save_order", RelationshipKind::Calls),
        make_edge("ws:fn:save_order", "ws:tbl:orders", RelationshipKind::WritesTo),
        make_edge("ws:t:order_ctrl", "ws:t:order_svc", RelationshipKind::Calls),
        make_edge("ws:svc:billing", "ws:es:stripe", RelationshipKind::Calls),
    ];

    ws.write_graph(&nodes, &edges);
}

#[test]
fn get_domain_map_groups_by_layer_and_exposes_cross_domain_edges() {
    let ws = TestDbWorkspace::new("domain_map");
    seed_rich_microservices(&ws);
    let ctx = ws.ctx();

    let without_libs = build_view_graph_dto(&ctx, "domain", None, false).expect("domain map");
    let nodes = without_libs["nodes"].as_array().expect("nodes array");
    let edges = without_libs["edges"].as_array().expect("edges array");
    assert!(!nodes.is_empty(), "DomainMap should include workload/infra nodes");
    assert!(!edges.is_empty(), "DomainMap should preserve cross-domain edges");
    assert!(
        nodes.iter().all(|n| n["name"].as_str() != Some("Shared.Kernel")),
        "Library should be excluded when include_libs=false"
    );

    let with_libs = build_view_graph_dto(&ctx, "domain", None, true).expect("domain map libs");
    assert!(
        with_libs["nodes"].as_array().expect("nodes").len() >= nodes.len(),
        "include_libs=true should not shrink nodes"
    );
}

#[test]
fn get_service_flow_resolves_project_level_dependencies() {
    let ws = TestDbWorkspace::new("service_flow");
    seed_rich_microservices(&ws);
    let flow = build_service_flow_dto(&ws.ctx(), None).expect("service flow");
    let nodes = flow["nodes"].as_array().expect("nodes");
    let edges = flow["edges"].as_array().expect("edges");
    assert!(nodes.iter().any(|n| n["name"] == "orders"));
    assert!(nodes.iter().any(|n| n["name"] == "billing"));
    assert!(!edges.is_empty(), "ServiceFlow should contain service dependencies");
}

#[test]
fn get_service_flow_with_scope_filters_to_service_subgraph() {
    let ws = TestDbWorkspace::new("service_flow_scope");
    seed_rich_microservices(&ws);
    let flow = build_service_flow_dto(&ws.ctx(), Some("orders")).expect("scoped service flow");
    let nodes = flow["nodes"].as_array().expect("nodes");
    assert!(nodes.iter().any(|n| n["name"] == "orders"));
}

#[test]
fn get_component_view_returns_types_and_calls_within_scope() {
    let ws = TestDbWorkspace::new("component_view");
    seed_rich_microservices(&ws);
    let dto = build_component_view_dto(&ws.ctx(), Some("orders")).expect("component view");
    assert_eq!(dto["metadata"]["view"], "Component");
    let names: Vec<&str> = dto["nodes"]
        .as_array()
        .expect("nodes")
        .iter()
        .filter_map(|n| n["name"].as_str())
        .collect();
    assert!(names.contains(&"OrderController"));
    assert!(names.contains(&"OrderDomainService"));
    assert!(!names.contains(&"BillingProcessor"), "Other service types excluded");
    assert!(!dto["edges"].as_array().expect("edges").is_empty());
}

#[test]
fn get_project_dependencies_returns_projects_and_packages_when_requested() {
    let ws = TestDbWorkspace::new("proj_deps");
    let nodes = vec![
        make_node("ws:p:api", NodeKind::Project, "Orders.Api", "src/Orders.Api/Orders.Api.csproj", json!({ "role": "Service", "language": "C#" })),
        make_node("ws:p:core", NodeKind::Project, "Orders.Core", "src/Orders.Core/Orders.Core.csproj", json!({ "role": "Library", "language": "C#" })),
        make_node("ws:pkg:serilog", NodeKind::Package, "Serilog", "", json!({ "version": "3.1.1" })),
    ];
    let edges = vec![
        make_edge("ws:p:api", "ws:p:core", RelationshipKind::DependsOn),
        make_edge("ws:p:api", "ws:pkg:serilog", RelationshipKind::DependsOn),
    ];
    ws.write_graph(&nodes, &edges);

    let no_pkg = build_project_dependencies_dto(&ws.ctx(), None, false).expect("no pkgs");
    let no_pkg_names: Vec<&str> = no_pkg["nodes"].as_array().expect("nodes").iter().filter_map(|n| n["name"].as_str()).collect();
    assert_eq!(no_pkg_names, vec!["Orders.Api", "Orders.Core"]);

    let with_pkg = build_project_dependencies_dto(&ws.ctx(), None, true).expect("with pkgs");
    let with_pkg_names: Vec<&str> = with_pkg["nodes"].as_array().expect("nodes").iter().filter_map(|n| n["name"].as_str()).collect();
    assert!(with_pkg_names.contains(&"Serilog"));
}

#[test]
fn get_project_dependencies_detects_circular_project_cycles() {
    let ws = TestDbWorkspace::new("proj_cycles");
    let nodes = vec![
        make_node("ws:p:a", NodeKind::Project, "ProjA", "src/A/A.csproj", json!({})),
        make_node("ws:p:b", NodeKind::Project, "ProjB", "src/B/B.csproj", json!({})),
        make_node("ws:p:c", NodeKind::Project, "ProjC", "src/C/C.csproj", json!({})),
    ];
    let edges = vec![
        make_edge("ws:p:a", "ws:p:b", RelationshipKind::DependsOn),
        make_edge("ws:p:b", "ws:p:c", RelationshipKind::DependsOn),
        make_edge("ws:p:c", "ws:p:a", RelationshipKind::DependsOn),
    ];
    ws.write_graph(&nodes, &edges);

    let dto = build_project_dependencies_dto(&ws.ctx(), None, false).expect("cycles");
    assert_eq!(dto["metadata"]["cycle_count"], "1");
}

#[test]
fn get_call_flow_traces_multi_hop_call_chain_from_entry_function() {
    let ws = TestDbWorkspace::new("call_flow");
    seed_rich_microservices(&ws);
    let dto = build_call_flow_dto(&ws.ctx(), Some("CreateOrderAsync")).expect("call flow");
    assert_eq!(dto["metadata"]["view"], "CallFlow");
    let names: Vec<&str> = dto["nodes"]
        .as_array()
        .expect("nodes")
        .iter()
        .filter_map(|n| n["name"].as_str())
        .collect();
    assert!(names.contains(&"CreateOrderAsync"));
    assert!(names.contains(&"SaveOrderAsync"));
    assert!(names.contains(&"orders"));
    assert!(!dto["edges"].as_array().expect("edges").is_empty());
}

#[test]
fn get_database_map_shows_tables_databases_and_accessing_services() {
    let ws = TestDbWorkspace::new("db_map");
    let nodes = vec![
        make_node("ws:svc:a", NodeKind::Service, "ServiceA", "svc/a", json!({})),
        make_node("ws:svc:b", NodeKind::Service, "ServiceB", "svc/b", json!({})),
        make_node("ws:db:shared", NodeKind::Database, "SharedDb", "", json!({ "engine": "Postgres" })),
        make_node("ws:db:private", NodeKind::Database, "PrivateDb", "", json!({ "engine": "Postgres" })),
    ];
    let edges = vec![
        make_edge("ws:svc:a", "ws:db:shared", RelationshipKind::UsesDb),
        make_edge("ws:svc:b", "ws:db:shared", RelationshipKind::UsesDb),
        make_edge("ws:svc:a", "ws:db:private", RelationshipKind::UsesDb),
    ];
    ws.write_graph(&nodes, &edges);

    let all = build_database_map_dto(&ws.ctx(), None, false).expect("db map all");
    assert_eq!(all["metadata"]["view"], "DatabaseMap");
    let names: Vec<&str> = all["nodes"].as_array().expect("nodes").iter().filter_map(|n| n["name"].as_str()).collect();
    assert!(names.contains(&"SharedDb"));
    assert!(names.contains(&"PrivateDb"));
}

#[test]
fn get_database_map_shared_only_filters_to_multi_service_databases() {
    let ws = TestDbWorkspace::new("db_map_shared");
    let nodes = vec![
        make_node("ws:svc:a", NodeKind::Service, "ServiceA", "svc/a", json!({})),
        make_node("ws:svc:b", NodeKind::Service, "ServiceB", "svc/b", json!({})),
        make_node("ws:db:shared", NodeKind::Database, "SharedDb", "", json!({ "engine": "Postgres" })),
        make_node("ws:db:private", NodeKind::Database, "PrivateDb", "", json!({ "engine": "Postgres" })),
    ];
    let edges = vec![
        make_edge("ws:svc:a", "ws:db:shared", RelationshipKind::UsesDb),
        make_edge("ws:svc:b", "ws:db:shared", RelationshipKind::UsesDb),
        make_edge("ws:svc:a", "ws:db:private", RelationshipKind::UsesDb),
    ];
    ws.write_graph(&nodes, &edges);

    let shared = build_database_map_dto(&ws.ctx(), None, true).expect("db map shared");
    let names: Vec<&str> = shared["nodes"].as_array().expect("nodes").iter().filter_map(|n| n["name"].as_str()).collect();
    assert!(names.contains(&"SharedDb"));
    assert!(!names.contains(&"PrivateDb"));
}

#[test]
fn get_data_flow_connects_endpoints_services_topics_and_databases() {
    let ws = TestDbWorkspace::new("data_flow");
    seed_rich_microservices(&ws);
    let dto = build_data_flow_dto(&ws.ctx(), None).expect("data flow");
    assert_eq!(dto["metadata"]["view"], "DataFlow");
    let names: Vec<&str> = dto["nodes"].as_array().expect("nodes").iter().filter_map(|n| n["name"].as_str()).collect();
    assert!(names.contains(&"/api/orders"));
    assert!(names.contains(&"order.created"));
    assert!(names.contains(&"OrdersDb"));
    assert!(!dto["edges"].as_array().expect("edges").is_empty());
}

#[test]
fn get_domain_architecture_builds_domains_and_cross_domain_links() {
    let ws = TestDbWorkspace::new("domain_arch");
    seed_rich_microservices(&ws);
    let arch = build_domain_architecture_dto(&ws.ctx(), false).expect("domain architecture");
    let nodes = arch["nodes"].as_array().expect("nodes");
    assert!(nodes.len() >= 2, "Expected multiple domain/service nodes");
    assert!(!arch["edges"].as_array().expect("edges").is_empty());
}

#[test]
fn get_ontology_layers_counts_nodes_and_excludes_internal_topics() {
    let ws = TestDbWorkspace::new("ontology_layers");
    let nodes = vec![
        make_node("ws:f:1", NodeKind::File, "Program.cs", "src/Program.cs", json!({})),
        make_node("ws:p:1", NodeKind::Project, "Orders", "src/Orders.csproj", json!({})),
        make_node("ws:top:ext", NodeKind::Topic, "order.created", "", json!({ "broker_type": "kafka" })),
        make_node("ws:top:int", NodeKind::Topic, "CreateOrderCommand", "", json!({ "broker_type": "mediatr", "is_internal": "true" })),
    ];
    ws.write_graph(&nodes, &[]);

    let layers = build_ontology_layers_dto(&ws.ctx());
    let layer_arr = layers["layers"].as_array().expect("layers array");
    assert_eq!(layer_arr.len(), 5);
    let layer4 = layer_arr.iter().find(|l| l["layerId"] == 4).expect("layer 4");
    let topic_cat = layer4["categories"]
        .as_array()
        .expect("categories")
        .iter()
        .find(|c| c["kind"] == "Topic")
        .expect("Topic category");
    assert_eq!(topic_cat["count"], 1, "Internal mediatr topic must be excluded");
}

#[test]
fn get_ontology_schema_returns_schema_and_excludes_system_nodes() {
    let ws = TestDbWorkspace::new("ontology_schema");
    let nodes = vec![
        make_node("ws:svc:1", NodeKind::Service, "Orders", "services/orders", json!({})),
        make_node("ws:fn:1", NodeKind::Function, "Run", "services/orders/Program.cs", json!({})),
        make_node("ws:sys:cnt", NodeKind::Counter, "files_count", "", json!({})),
        make_node("ws:sys:fs", NodeKind::FilesStructure, "files", "", json!({})),
    ];
    ws.write_graph(&nodes, &[]);

    let schema = build_ontology_schema_response(&ws.ctx()).expect("ontology schema");
    let ws_sec = &schema["workspace"];
    assert_eq!(ws_sec["totalNodes"], 2, "System nodes must be excluded from totalNodes");
    let counts = ws_sec["nodeCounts"].as_object().expect("nodeCounts");
    assert!(!counts.contains_key("Counter"));
    assert!(!counts.contains_key("FilesStructure"));
    assert_eq!(counts.get("Service").and_then(Value::as_u64), Some(1));
}

#[test]
fn get_services_summary_returns_workload_projects_and_excludes_libraries_and_environments() {
    let ws = TestDbWorkspace::new("services_summary");
    let nodes = vec![
        make_node("ws:svc:orders", NodeKind::Service, "orders", "services/orders", json!({ "language": "C#" })),
        make_node("ws:p:billing", NodeKind::Project, "billing", "services/billing/Billing.csproj", json!({ "role": "Service", "language": "C#" })),
        make_node("ws:p:shared", NodeKind::Project, "SharedKernel", "libs/shared", json!({ "role": "SharedLibrary", "is_library": "true" })),
        make_node("ws:ts:orders", NodeKind::TestSuite, "Orders.Tests", "tests/orders", json!({})),
        make_node("ws:svc:env", NodeKind::Service, "environment.prod", "", json!({})),
    ];
    ws.write_graph(&nodes, &[]);

    let list = build_ontology_services_list(&ws.ctx()).expect("services list");
    let arr = list.as_array().expect("services array");
    let names: Vec<&str> = arr.iter().filter_map(|s| s["serviceName"].as_str()).collect();
    assert_eq!(names, vec!["billing", "orders"]);
}

#[test]
fn get_service_capabilities_sorts_items_separates_environment_and_marks_topic_directions() {
    let ws = TestDbWorkspace::new("svc_caps");
    let nodes = vec![
        make_node("ws:svc:orders", NodeKind::Service, "orders", "services/orders", json!({})),
        make_node("ws:svc:billing", NodeKind::Service, "billing", "services/billing", json!({})),
        make_node("ws:svc:env_stripe", NodeKind::Service, "environment.stripe", "", json!({})),
        make_node("ws:ep:zeta", NodeKind::Endpoint, "/api/zeta", "services/orders/Zeta.cs", json!({ "http_method": "GET" })),
        make_node("ws:ep:alpha", NodeKind::Endpoint, "/api/alpha", "services/orders/Alpha.cs", json!({ "http_method": "POST" })),
        make_node("ws:top:pub", NodeKind::Topic, "order.created", "", json!({})),
        make_node("ws:top:sub", NodeKind::Topic, "payment.settled", "", json!({})),
    ];
    let edges = vec![
        make_edge("ws:svc:orders", "ws:ep:zeta", RelationshipKind::ExposesEndpoint),
        make_edge("ws:svc:orders", "ws:ep:alpha", RelationshipKind::ExposesEndpoint),
        make_edge("ws:svc:orders", "ws:svc:billing", RelationshipKind::ServiceCall),
        make_edge("ws:svc:orders", "ws:svc:env_stripe", RelationshipKind::ServiceCall),
        make_edge("ws:svc:orders", "ws:top:pub", RelationshipKind::PublishesTo),
        make_edge("ws:svc:orders", "ws:top:sub", RelationshipKind::SubscribesTo),
    ];
    ws.write_graph(&nodes, &edges);

    let caps = build_service_capabilities_dto(&ws.ctx(), "orders").expect("capabilities");
    let groups = caps["groups"].as_array().expect("groups");

    let eps = groups.iter().find(|g| g["categoryKey"] == "endpoints").expect("endpoints");
    let ep_names: Vec<&str> = eps["items"].as_array().expect("items").iter().filter_map(|i| i["name"].as_str()).collect();
    assert_eq!(ep_names, vec!["/api/alpha", "/api/zeta"], "Endpoints must be sorted alphabetically");

    let svcs = groups.iter().find(|g| g["categoryKey"] == "services").expect("services");
    let svc_names: Vec<&str> = svcs["items"].as_array().expect("items").iter().filter_map(|i| i["name"].as_str()).collect();
    assert_eq!(svc_names, vec!["billing"], "environment.* must not appear in downstream services");

    let exts = groups.iter().find(|g| g["categoryKey"] == "external").expect("external");
    let ext_names: Vec<&str> = exts["items"].as_array().expect("items").iter().filter_map(|i| i["name"].as_str()).collect();
    assert_eq!(ext_names, vec!["environment.stripe"], "environment.* must appear in external APIs");

    let topics = groups.iter().find(|g| g["categoryKey"] == "topics").expect("topics");
    let topic_items = topics["items"].as_array().expect("topic items");
    let pub_item = topic_items.iter().find(|i| i["name"] == "order.created").expect("pub topic");
    let sub_item = topic_items.iter().find(|i| i["name"] == "payment.settled").expect("sub topic");
    assert_eq!(pub_item["details"], "Published topic");
    assert_eq!(sub_item["details"], "Subscribed topic");
}

#[test]
fn get_service_contracts_distinguishes_published_vs_subscribed_topics() {
    let ws = TestDbWorkspace::new("svc_contracts");
    let nodes = vec![
        make_node("ws:svc:orders", NodeKind::Service, "orders", "services/orders", json!({})),
        make_node("ws:ep:post", NodeKind::Endpoint, "POST /orders", "services/orders/Ctrl.cs", json!({})),
        make_node("ws:top:pub", NodeKind::Topic, "order.created", "", json!({})),
        make_node("ws:top:sub", NodeKind::Topic, "inventory.reserved", "", json!({})),
    ];
    let edges = vec![
        make_edge("ws:svc:orders", "ws:ep:post", RelationshipKind::ExposesEndpoint),
        make_edge("ws:svc:orders", "ws:top:pub", RelationshipKind::PublishesTo),
        make_edge("ws:svc:orders", "ws:top:sub", RelationshipKind::SubscribesTo),
    ];
    ws.write_graph(&nodes, &edges);

    let all = build_service_contracts_dto(&ws.ctx(), "orders", "all").expect("all contracts");
    assert_eq!(all["publishedTopics"], json!(["order.created"]));
    assert_eq!(all["subscribedTopics"], json!(["inventory.reserved"]));

    let inbound = build_service_contracts_dto(&ws.ctx(), "orders", "inbound").expect("inbound");
    assert_eq!(inbound["subscribedTopics"], json!(["inventory.reserved"]));
    assert_eq!(inbound["publishedTopics"], json!([]));

    let outbound = build_service_contracts_dto(&ws.ctx(), "orders", "outbound").expect("outbound");
    assert_eq!(outbound["publishedTopics"], json!(["order.created"]));
    assert_eq!(outbound["subscribedTopics"], json!([]));
}

#[test]
fn get_bounded_context_map_aggregates_intents_and_cross_context_interactions() {
    let ws = TestDbWorkspace::new("bc_intents");
    let nodes = vec![
        make_node("ws:p:orders", NodeKind::Project, "Order.Service", "services/orders", json!({ "role": "Service" })),
        make_node("ws:p:billing", NodeKind::Project, "Billing.Service", "services/billing", json!({ "role": "Service" })),
        make_node("ws:top:order_ev", NodeKind::Topic, "OrderPlaced", "", json!({})),
    ];
    let edges = vec![
        make_edge("ws:p:orders", "ws:top:order_ev", RelationshipKind::PublishesTo),
        make_edge("ws:p:billing", "ws:top:order_ev", RelationshipKind::SubscribesTo),
    ];
    ws.write_graph(&nodes, &edges);
    ws.seed_sql(
        "INSERT INTO intents (file_path, workspace_id, file_id, content_hash, last_modified_utc, domain, layer, pattern, operation_type, capability_tag, intent_summary, target_entities, emitted_events, is_pure_domain, error_count) VALUES
         ('services/orders/OrderAggregate.cs', 'ws', 'f1', 'h1', '2026-01-01T00:00:00Z', 'Orders', 'Domain', 'Aggregate', 'Command', 'PlaceOrder', 'Places an order', '[\"Order\",\"OrderLine\"]', '[\"OrderPlaced\"]', 1, 0),
         ('services/billing/InvoiceHandler.cs', 'ws', 'f2', 'h2', '2026-01-01T00:00:00Z', 'Billing', 'Application', 'Handler', 'Event', 'CreateInvoice', 'Creates invoice', '[\"Invoice\"]', '[]', 0, 0);",
    );

    let bc = build_bounded_contexts_dto(&ws.ctx()).expect("bounded contexts");
    assert_eq!(bc["hasIntents"], true);
    assert_eq!(bc["totalIntents"], 2);
    assert_eq!(bc["totalPureDomains"], 1);
    let contexts = bc["contexts"].as_array().expect("contexts");
    assert!(contexts.len() >= 2);
    let ord_ctx = contexts.iter().find(|c| c["id"] == "context:orderservice").expect("orders ctx");
    assert_eq!(ord_ctx["pureDomainCount"], 1);
    assert_eq!(ord_ctx["purityPercentage"], 100);
    let interactions = bc["interactions"].as_array().expect("interactions");
    assert!(
        interactions.iter().any(|i| i["interactionType"] == "Event" && i["label"] == "OrderPlaced"),
        "Expected cross-context OrderPlaced event interaction"
    );
}

#[test]
fn get_bounded_context_map_falls_back_to_ast_projects_when_no_intents() {
    let ws = TestDbWorkspace::new("bc_ast");
    seed_rich_microservices(&ws);
    let bc = build_bounded_contexts_dto(&ws.ctx()).expect("bounded contexts AST");
    assert_eq!(bc["hasIntents"], false);
    assert!(!bc["domains"].as_array().expect("domains").is_empty());
    assert!(!bc["contexts"].as_array().expect("contexts").is_empty());
}

#[test]
fn serialize_bounded_context_map_mermaid_renders_subgraphs_and_interactions() {
    let ws = TestDbWorkspace::new("bc_mermaid");
    seed_rich_microservices(&ws);
    let bc = build_bounded_contexts_dto(&ws.ctx()).expect("bc");
    let mmd = serialize_bounded_context_map_mermaid(&bc);
    assert!(mmd.starts_with("flowchart TB"));
    assert!(mmd.contains("subgraph"));
    assert!(mmd.contains("-->|"));
}

#[test]
fn get_tiers_view_builds_four_tier_architecture_nodes_and_edges() {
    let ws = TestDbWorkspace::new("tiers_view");
    seed_rich_microservices(&ws);
    let dto = build_view_graph_dto(&ws.ctx(), "tiers", None, true).expect("tiers view");
    assert!(dto["nodes"].as_array().expect("nodes").len() >= 3);
    assert!(!dto["edges"].as_array().expect("edges").is_empty());
    assert_eq!(dto["metadata"]["view"], "Tiers");
}

#[test]
fn get_system_context_view_collapses_into_c1_containers() {
    let ws = TestDbWorkspace::new("sys_ctx");
    seed_rich_microservices(&ws);
    let dto = build_view_graph_dto(&ws.ctx(), "system-context", None, false).expect("c1");
    assert!(!dto["nodes"].as_array().expect("nodes").is_empty());
    assert!(!dto["edges"].as_array().expect("edges").is_empty());
}

#[test]
fn get_clustered_domain_map_groups_nodes_into_domain_clusters() {
    let ws = TestDbWorkspace::new("clustered");
    seed_rich_microservices(&ws);
    let dto = build_view_graph_with_opts(
        &ws.ctx(),
        &ViewQueryOptions {
            view: "domain",
            scope: None,
            include_libs: false,
            shared_databases_only: false,
            clustered: Some(true),
            expanded_clusters: Vec::new(),
            ..Default::default()
        },
    )
    .expect("clustered");
    assert!(!dto["nodes"].as_array().expect("nodes").is_empty());
}

#[test]
fn export_mermaid_diagram_supports_architecture_cqrs_and_bounded_contexts() {
    let ws = TestDbWorkspace::new("mermaid");
    seed_rich_microservices(&ws);
    let arch_mmd = export_mermaid_diagram(&ws.ctx(), "architecture", None, false).expect("arch");
    assert!(arch_mmd.contains("flowchart TD"));

    let cqrs_mmd = export_mermaid_diagram(&ws.ctx(), "cqrs", None, false).expect("cqrs");
    assert!(cqrs_mmd.contains("flowchart LR"));

    let bc_mmd = export_mermaid_diagram(&ws.ctx(), "boundedcontexts", None, false).expect("bc");
    assert!(bc_mmd.contains("flowchart TB"));
}

#[test]
fn get_catalog_entrypoints_and_databases_return_typed_items() {
    let ws = TestDbWorkspace::new("catalog");
    seed_rich_microservices(&ws);
    let eps = build_catalog_dto(&ws.ctx(), false).expect("catalog entrypoints");
    assert!(eps["count"].as_u64().unwrap_or(0) >= 1);
    let dbs = build_catalog_dto(&ws.ctx(), true).expect("catalog databases");
    assert!(dbs["count"].as_u64().unwrap_or(0) >= 2);
}

#[test]
fn v2_projection_project_dependencies_matches_csharp_graph_data_shape() {
    let ws = TestDbWorkspace::new("v2_proj_deps");
    seed_rich_microservices(&ws);
    let dto = build_view_graph_with_opts(
        &ws.ctx(),
        &ViewQueryOptions {
            view: "project-dependencies",
            scope: None,
            include_libs: true,
            ..Default::default()
        },
    )
    .expect("v2 project-dependencies");
    assert_eq!(dto["metadata"]["view"], "project-dependencies");
    assert!(dto["nodes"].is_array());
    assert!(dto["edges"].is_array());
}

#[test]
fn v2_projection_context_map_and_database_map_preserve_metadata_and_filtering() {
    let ws = TestDbWorkspace::new("v2_ctx_db");
    seed_rich_microservices(&ws);
    let ctxs = build_view_graph_with_opts(
        &ws.ctx(),
        &ViewQueryOptions {
            view: "contexts",
            ..Default::default()
        },
    )
    .expect("v2 contexts");
    assert!(ctxs["nodes"].is_array());
    assert!(ctxs["edges"].is_array());
    let bc = build_bounded_contexts_dto(&ws.ctx()).expect("bounded contexts");
    assert!(bc["contexts"].is_array());
    assert!(bc["domains"].is_array());

    let db_map = build_view_graph_with_opts(
        &ws.ctx(),
        &ViewQueryOptions {
            view: "database-map",
            shared_databases_only: false,
            ..Default::default()
        },
    )
    .expect("v2 database-map");
    assert_eq!(db_map["metadata"]["view"], "DatabaseMap");
}

#[test]
fn clustered_domain_map_assigns_semantic_cluster_tiers_without_forcing_tier_1() {
    let ws = TestDbWorkspace::new("clustered_tiers");
    seed_rich_microservices(&ws);
    let dto = build_view_graph_with_opts(
        &ws.ctx(),
        &ViewQueryOptions {
            view: "domain",
            scope: None,
            include_libs: true,
            shared_databases_only: false,
            clustered: Some(true),
            expanded_clusters: Vec::new(),
            ..Default::default()
        },
    )
    .expect("clustered with libs");
    let nodes = dto["nodes"].as_array().expect("nodes array");
    for n in nodes {
        let props = &n["properties"];
        if props["is_cluster"] != "true" {
            continue;
        }
        match props["cluster_kind"].as_str().unwrap_or("") {
            "SharedLibraries" => assert_eq!(props["tier"], "5", "SharedLibraries must be tier 5"),
            "FanOutPool" => {
                let t = props["tier"].as_str().unwrap_or("");
                assert!(
                    t == "0" || t == "1" || t == "3",
                    "FanOutPool tier must be 0/1 (if ingress) or 3, got '{t}'"
                );
            }
            _ => {
                if let Some(t) = props["tier"].as_str() {
                    assert!(
                        t == "0" || t == "1",
                        "ServiceCluster explicit tier must only be 0 or 1 (ingress), got '{t}'"
                    );
                }
            }
        }
    }
}

#[test]
fn by_role_l5_retains_single_owner_infra_role_edges_iac_and_subcluster_drilldown() {
    let ws = TestDbWorkspace::new("by_role_l5_fixes");
    let services_props = serde_json::json!({
        "cluster_id": "services",
        "display_name": "Services",
        "cluster_kind": "ServiceCluster",
        "is_sub_cluster": false,
        "unit_count": 2,
        "project_count": 2,
        "sub_cluster_count": 1,
        "is_library": false
    });
    let sub_props = serde_json::json!({
        "cluster_id": "services:eco-rust",
        "display_name": "Services · Rust",
        "cluster_kind": "SubCluster",
        "is_sub_cluster": true,
        "parent_cluster_id": "services",
        "unit_count": 2,
        "project_count": 2,
        "is_library": false
    });
    let libs_props = serde_json::json!({
        "cluster_id": "shared-libraries",
        "display_name": "Shared Libraries",
        "cluster_kind": "SharedLibraries",
        "is_sub_cluster": false,
        "unit_count": 2,
        "project_count": 2,
        "sub_cluster_count": 1,
        "is_library": true
    });
    let sub_lib_props = serde_json::json!({
        "cluster_id": "shared-libraries:eco-rust",
        "display_name": "Shared Libraries · Rust",
        "cluster_kind": "SubCluster",
        "is_sub_cluster": true,
        "parent_cluster_id": "shared-libraries",
        "unit_count": 2,
        "project_count": 2,
        "is_library": true
    });

    let nodes = vec![
        make_node("ws:sys:logical", NodeKind::LogicalStructure, "Logical", "", json!({})),
        make_node("cluster:services", NodeKind::Cluster, "services", "", services_props),
        make_node(
            "subcluster:services:eco-rust",
            NodeKind::Cluster,
            "services:eco-rust",
            "",
            sub_props,
        ),
        make_node(
            "cluster:shared-libraries",
            NodeKind::Cluster,
            "shared-libraries",
            "",
            libs_props,
        ),
        make_node(
            "subcluster:shared-libraries:eco-rust",
            NodeKind::Cluster,
            "shared-libraries:eco-rust",
            "",
            sub_lib_props,
        ),
        make_node(
            "proj:svc-a",
            NodeKind::Project,
            "svc-a",
            "services/svc-a/Cargo.toml",
            json!({ "language": "rust", "role": "Service", "primary_role": "Service" }),
        ),
        make_node(
            "proj:svc-b",
            NodeKind::Project,
            "svc-b",
            "services/svc-b/Cargo.toml",
            json!({ "language": "rust", "role": "Service", "primary_role": "Service" }),
        ),
        make_node("role:svc-a", NodeKind::Service, "svc-a", "", json!({})),
        make_node(
            "proj:lib-a",
            NodeKind::Project,
            "lib-a",
            "libs/lib-a/Cargo.toml",
            json!({ "language": "rust", "role": "Library", "primary_role": "Library" }),
        ),
        make_node(
            "proj:lib-b",
            NodeKind::Project,
            "lib-b",
            "libs/lib-b/Cargo.toml",
            json!({ "language": "rust", "role": "Library", "primary_role": "Library" }),
        ),
        // Standalone App whose SERVICE_CALL lives ONLY on the L4 :App node
        make_node(
            "proj:web-app",
            NodeKind::Project,
            "web-app",
            "apps/web-app/package.json",
            json!({ "language": "typescript", "role": "App", "primary_role": "App" }),
        ),
        make_node("role:web-app", NodeKind::App, "web-app", "", json!({})),
        // Standalone Terraform IaC project
        make_node(
            "proj:infra-tf",
            NodeKind::Project,
            "infra-tf",
            "infra/main.tf",
            json!({ "language": "terraform", "role": "Service", "primary_role": "Service" }),
        ),
        // Databases & Topic touched ONLY by cluster:services
        make_node("db:orders", NodeKind::Database, "orders_db", "", json!({})),
        make_node("db:billing", NodeKind::Database, "billing_db", "", json!({})),
        make_node("topic:events", NodeKind::Topic, "order-events", "", json!({})),
    ];
    let edges = vec![
        make_edge("ws:sys:logical", "cluster:services", RelationshipKind::Contains),
        make_edge("ws:sys:logical", "cluster:shared-libraries", RelationshipKind::Contains),
        make_edge("cluster:services", "subcluster:services:eco-rust", RelationshipKind::Contains),
        make_edge("subcluster:services:eco-rust", "proj:svc-a", RelationshipKind::Contains),
        make_edge("subcluster:services:eco-rust", "proj:svc-b", RelationshipKind::Contains),
        make_edge(
            "cluster:shared-libraries",
            "subcluster:shared-libraries:eco-rust",
            RelationshipKind::Contains,
        ),
        make_edge("subcluster:shared-libraries:eco-rust", "proj:lib-a", RelationshipKind::Contains),
        make_edge("subcluster:shared-libraries:eco-rust", "proj:lib-b", RelationshipKind::Contains),
        make_edge("role:svc-a", "proj:svc-a", RelationshipKind::BelongsTo),
        make_edge("role:web-app", "proj:web-app", RelationshipKind::BelongsTo),
        // Rolled cluster edges
        make_edge("cluster:services", "db:orders", RelationshipKind::UsesDb),
        make_edge("cluster:services", "db:billing", RelationshipKind::UsesDb),
        make_edge("cluster:services", "topic:events", RelationshipKind::PublishesTo),
        make_edge("cluster:services", "cluster:shared-libraries", RelationshipKind::DependsOn),
        make_edge(
            "subcluster:services:eco-rust",
            "subcluster:shared-libraries:eco-rust",
            RelationshipKind::DependsOn,
        ),
        // L4-only call from App -> Service
        make_edge("role:web-app", "role:svc-a", RelationshipKind::ServiceCall),
    ];
    ws.write_graph(&nodes, &edges);

    // 1. Overview (collapsed)
    let overview = build_view_graph_with_opts(
        &ws.ctx(),
        &ViewQueryOptions {
            view: "domain",
            include_libs: true,
            cluster_mode: Some(ce_http_server::cluster_projector::ClusterMode::Role),
            ..Default::default()
        },
    )
    .expect("by role overview");
    let ov_nodes = overview["nodes"].as_array().expect("ov nodes");
    let ov_edges = overview["edges"].as_array().expect("ov edges");
    assert!(
        ov_nodes.iter().any(|n| n["id"] == "cluster:shared:databases"),
        "DBs used only by Services cluster must stay visible (collapsed into Shared Databases)"
    );
    assert!(
        ov_nodes.iter().any(|n| n["id"] == "topic:events"),
        "Topic used only by Services cluster must stay visible"
    );
    assert!(
        ov_nodes.iter().any(|n| n["id"] == "proj:infra-tf"),
        "Standalone Terraform IaC project must stay visible in By Role"
    );
    assert!(
        ov_edges.iter().any(|e| {
            e["source"] == "proj:web-app"
                && e["target"] == "cluster:services"
                && e["category"] == "service_call"
        }),
        "L4 App -> Service SERVICE_CALL edge must not be dropped"
    );
    let dep_edge = ov_edges
        .iter()
        .find(|e| e["source"] == "cluster:services" && e["target"] == "cluster:shared-libraries")
        .expect("Services -> Shared Libraries DEPENDS_ON edge");
    assert_eq!(
        dep_edge["category"], "library",
        "DEPENDS_ON must emit category=library instead of dependency/service_call"
    );

    // 2. Expanded parent cluster (`services`) -> sub-cluster -> collapsed cluster edge resolves
    let exp_parent = build_view_graph_with_opts(
        &ws.ctx(),
        &ViewQueryOptions {
            view: "domain",
            include_libs: true,
            cluster_mode: Some(ce_http_server::cluster_projector::ClusterMode::Role),
            expanded_clusters: vec!["services".into()],
            ..Default::default()
        },
    )
    .expect("expanded parent");
    let ep_edges = exp_parent["edges"].as_array().expect("ep edges");
    assert!(
        ep_edges.iter().any(|e| {
            e["source"] == "subcluster:services:eco-rust"
                && e["target"] == "cluster:shared-libraries"
        }),
        "Sub-cluster edge to collapsed cluster's hidden sub-cluster must resolve to parent cluster"
    );

    // 3. Expanded sub-cluster (`services:eco-rust`) sets parent_cluster_id and preserves incoming L4 edge
    let exp_sub = build_view_graph_with_opts(
        &ws.ctx(),
        &ViewQueryOptions {
            view: "domain",
            include_libs: true,
            cluster_mode: Some(ce_http_server::cluster_projector::ClusterMode::Role),
            expanded_clusters: vec!["services".into(), "services:eco-rust".into()],
            ..Default::default()
        },
    )
    .expect("expanded sub-cluster");
    let es_nodes = exp_sub["nodes"].as_array().expect("es nodes");
    let es_edges = exp_sub["edges"].as_array().expect("es edges");
    let svc_a = es_nodes
        .iter()
        .find(|n| n["id"] == "proj:svc-a")
        .expect("proj:svc-a visible when sub-cluster expanded");
    assert_eq!(svc_a["properties"]["parent_cluster_id"], "services:eco-rust");
    assert_eq!(svc_a["properties"]["clusterId"], "services:eco-rust");
    assert!(
        es_edges
            .iter()
            .any(|e| e["source"] == "proj:web-app" && e["target"] == "proj:svc-a"),
        "Incoming L4 App -> Service edge must resolve to expanded sub-cluster member"
    );
}
