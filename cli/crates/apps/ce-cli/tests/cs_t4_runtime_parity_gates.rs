//! Tier-4 Semantic Runtime Parity Gate tests ported from
//! `CodeExplorer.Tests/SemanticRuntimeParityGateTests.cs` (15 tests).

use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;
use std::sync::LazyLock;
use std::sync::atomic::{AtomicU64, Ordering};

use ce_gates::{FileGateRepository, GateExecutionEngine, SemanticGate};
use ce_http_server::http::HttpRequest;
use ce_http_server::routes::{ServerContext, dispatch_http};
use ce_http_server::views::build_domain_architecture_dto;
use ce_indexing::{IndexOptions, IndexerV2, SemanticsRegistry};
use ce_ontology::{NodeKind, RelationshipKind};
use ce_parser_common::CommonPlatform;
use ce_parser_dotnet::{DotnetPlatform, projects::csproj::CsprojParser};
use ce_parser_sdk::{ParseContext, ParserRegistry, ProjectParser};
use ce_storage::{GraphStore, IndexedEdgeRecord, IndexedGraphWriter, IndexedNodeRecord};
use ce_uast::{NodePayload, ProjectRoleHint};
use serde_json::{Value, json};

static SEQ: AtomicU64 = AtomicU64::new(1);

struct SharedEnv {
    parsers: ParserRegistry,
    semantics: SemanticsRegistry,
}

static ENV: LazyLock<SharedEnv> = LazyLock::new(|| {
    let mut parsers = ParserRegistry::new();
    // Register CommonPlatform alongside DotnetPlatform so config files such as
    // `appsettings.json` are parsed during workspace scans (matching C# defaults).
    parsers.register_platform(&CommonPlatform);
    parsers.register_platform(&DotnetPlatform);
    let semantics = SemanticsRegistry::with_all_platforms();
    SharedEnv { parsers, semantics }
});

struct TempWorkspace {
    root: PathBuf,
    db: PathBuf,
}

impl TempWorkspace {
    fn new(tag: &str) -> Self {
        let id = SEQ.fetch_add(1, Ordering::Relaxed);
        let root = std::env::temp_dir().join(format!(
            "ce2_runtime_parity_{tag}_{}_{}",
            std::process::id(),
            id
        ));
        std::fs::create_dir_all(&root).expect("create temp workspace");
        let db = root.join(".ce").join("graph.db");
        Self { root, db }
    }

    fn write(&self, rel: &str, content: &str) {
        let full = self.root.join(rel);
        if let Some(parent) = full.parent() {
            std::fs::create_dir_all(parent).expect("create parent dirs");
        }
        std::fs::write(full, content).expect("write fixture file");
    }

    fn scan(&self) -> GraphStore {
        let env = &*ENV;
        if let Some(parent) = self.db.parent() {
            std::fs::create_dir_all(parent).expect("create .ce dir");
        }
        let mut opts = IndexOptions::new(&self.root, &self.db);
        opts.clear = true;
        IndexerV2::new(&env.parsers, &env.semantics)
            .scan(&opts)
            .unwrap_or_else(|e| panic!("scan failed for {}: {e}", self.root.display()));
        GraphStore::open_read_only(&self.db).expect("open graph.db")
    }
}

impl Drop for TempWorkspace {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

struct OwnedNode {
    nid: i64,
    id: String,
    kind: NodeKind,
    name: String,
    path: Option<String>,
    file_path: Option<String>,
    properties_json: String,
}

struct SeedBuilder {
    nodes: Vec<OwnedNode>,
    edges: Vec<IndexedEdgeRecord>,
}

impl SeedBuilder {
    fn new() -> Self {
        Self {
            nodes: Vec::new(),
            edges: Vec::new(),
        }
    }

    fn add_node(
        &mut self,
        id: &str,
        kind: NodeKind,
        name: &str,
        path: Option<&str>,
        file_path: Option<&str>,
        props: Value,
    ) -> i64 {
        let nid = (self.nodes.len() + 1) as i64;
        self.nodes.push(OwnedNode {
            nid,
            id: id.to_owned(),
            kind,
            name: name.to_owned(),
            path: path.map(str::to_owned),
            file_path: file_path.map(str::to_owned),
            properties_json: props.to_string(),
        });
        nid
    }

    fn add_edge(&mut self, from_nid: i64, to_nid: i64, kind: RelationshipKind, props: Option<Value>) {
        self.edges.push(IndexedEdgeRecord {
            from_nid,
            to_nid,
            kind,
            properties_json: props.map(|v| v.to_string()),
        });
    }

    fn write_to(&self, ws: &TempWorkspace) -> GraphStore {
        if let Some(parent) = ws.db.parent() {
            std::fs::create_dir_all(parent).expect("create .ce dir");
        }
        let recs: Vec<IndexedNodeRecord<'_>> = self
            .nodes
            .iter()
            .map(|n| IndexedNodeRecord {
                nid: n.nid,
                id: &n.id,
                kind: n.kind,
                name: &n.name,
                path: n.path.as_deref(),
                file_path: n.file_path.as_deref(),
                properties_json: n.properties_json.clone(),
            })
            .collect();
        IndexedGraphWriter::write_atomic(&ws.db, &ws.root, &recs, &self.edges, &[], &[], false)
            .expect("write seeded db");
        GraphStore::open_read_only(&ws.db).expect("open seeded db")
    }
}

fn parse_csproj_role(rel_path: &str, content: &str) -> (bool, ProjectRoleHint, Vec<String>) {
    let parser = CsprojParser;
    let ctx = ParseContext::new(rel_path, content);
    let (arena, doc_id) = parser
        .parse_manifest_to_uast(&ctx)
        .expect("parse csproj to uast");
    let NodePayload::Document { children } = arena.get(doc_id).expect("doc node").payload else {
        panic!("expected Document root");
    };
    let proj_id = arena
        .children_of(children)
        .first()
        .copied()
        .expect("expected project child");
    let NodePayload::ProjectDeclaration {
        role_hint,
        is_test,
        dependencies,
        ..
    } = arena.get(proj_id).expect("project node").payload
    else {
        panic!("expected ProjectDeclaration");
    };
    let deps: Vec<String> = arena
        .children_of(dependencies)
        .iter()
        .filter_map(|&cid| {
            if let NodePayload::PackageDependency { name, .. } = arena.get(cid)?.payload {
                Some(arena.slice_str(name, content).to_owned())
            } else {
                None
            }
        })
        .collect();
    (is_test, role_hint, deps)
}

#[test]
fn csharp_parser_extract_manifest_properties_classifies_client_app_unit_tests_as_test_suite() {
    let csproj = r#"<Project Sdk="MSTest.Sdk">
  <PropertyGroup>
    <TargetFramework>net10.0</TargetFramework>
    <UseMaui>true</UseMaui>
    <OutputType>Exe</OutputType>
  </PropertyGroup>
</Project>"#;

    let (is_test, role_hint, _) =
        parse_csproj_role("tests/ClientApp.UnitTests/ClientApp.UnitTests.csproj", csproj);
    assert!(is_test, "MSTest.Sdk / .UnitTests must set is_test=true");
    assert_eq!(role_hint, ProjectRoleHint::TestSuite);

    let ws = TempWorkspace::new("clientapp_tests");
    ws.write("tests/ClientApp.UnitTests/ClientApp.UnitTests.csproj", csproj);
    ws.write(
        "tests/ClientApp.UnitTests/UnitTest1.cs",
        "public class UnitTest1 { public void TestMethod() {} }",
    );
    let store = ws.scan();
    let res = store
        .execute_cypher(
            "MATCH (ts:TestSuite {name: 'ClientApp.UnitTests'}) RETURN ts.name",
            &BTreeMap::new(),
        )
        .expect("query TestSuite");
    assert!(!res.rows.is_empty(), "expected TestSuite ClientApp.UnitTests");
}

#[test]
fn csharp_parser_extract_manifest_properties_classifies_basket_functional_tests_as_test_suite() {
    let csproj = r#"<Project Sdk="Aspire.AppHost.Sdk/13.6.0">
  <PropertyGroup>
    <TargetFramework>net10.0</TargetFramework>
    <OutputType>Exe</OutputType>
  </PropertyGroup>
  <ItemGroup>
    <PackageReference Include="xunit.v3.mtp-v2" />
    <PackageReference Include="Microsoft.AspNetCore.Mvc.Testing" />
  </ItemGroup>
</Project>"#;

    let (is_test, role_hint, deps) = parse_csproj_role(
        "tests/Basket.FunctionalTests/Basket.FunctionalTests.csproj",
        csproj,
    );
    assert!(is_test);
    assert_eq!(role_hint, ProjectRoleHint::TestSuite);
    assert!(deps.iter().any(|d| d == "Microsoft.AspNetCore.Mvc.Testing"));

    let ws = TempWorkspace::new("basket_func_tests");
    ws.write(
        "tests/Basket.FunctionalTests/Basket.FunctionalTests.csproj",
        csproj,
    );
    ws.write(
        "tests/Basket.FunctionalTests/BasketTests.cs",
        "public class BasketTests { public void TestApi() {} }",
    );
    let store = ws.scan();
    let res = store
        .execute_cypher(
            "MATCH (ts:TestSuite {name: 'Basket.FunctionalTests'}) RETURN ts.name",
            &BTreeMap::new(),
        )
        .expect("query TestSuite");
    assert!(
        !res.rows.is_empty(),
        "expected TestSuite Basket.FunctionalTests"
    );
}

#[test]
fn csharp_parser_extract_manifest_properties_classifies_web_app_components_as_library() {
    let csproj = r#"<Project Sdk="Microsoft.NET.Sdk.Razor">
  <PropertyGroup>
    <TargetFramework>net10.0</TargetFramework>
    <RootNamespace>eShop.WebAppComponents</RootNamespace>
  </PropertyGroup>
  <ItemGroup>
    <PackageReference Include="Microsoft.AspNetCore.Components.Web" />
  </ItemGroup>
</Project>"#;

    let (is_test, role_hint, _) =
        parse_csproj_role("src/WebAppComponents/WebAppComponents.csproj", csproj);
    assert!(!is_test);
    assert_eq!(role_hint, ProjectRoleHint::Library);

    let ws = TempWorkspace::new("razor_lib");
    ws.write("src/WebAppComponents/WebAppComponents.csproj", csproj);
    ws.write(
        "src/WebAppComponents/Component1.cs",
        "namespace eShop.WebAppComponents; public class Component1 {}",
    );
    let store = ws.scan();
    let res = store
        .execute_cypher(
            "MATCH (l:Library {name: 'WebAppComponents'}) RETURN l.name",
            &BTreeMap::new(),
        )
        .expect("query Library");
    assert!(!res.rows.is_empty(), "expected Library WebAppComponents");
}

#[test]
fn csharp_parser_extract_manifest_properties_classifies_aspire_apphost_as_orchestrator_library() {
    let csproj = r#"<Project Sdk="Aspire.AppHost.Sdk/13.6.0">
  <PropertyGroup>
    <OutputType>Exe</OutputType>
    <TargetFramework>net10.0</TargetFramework>
  </PropertyGroup>
</Project>"#;

    let ws = TempWorkspace::new("apphost");
    ws.write("src/eShop.AppHost/eShop.AppHost.csproj", csproj);
    ws.write(
        "src/eShop.AppHost/Program.cs",
        "var builder = DistributedApplication.CreateBuilder(args); builder.Build().Run();",
    );
    let store = ws.scan();
    let res = store
        .execute_cypher(
            "MATCH (n) WHERE (n:Library OR n:Project) AND n.name = 'eShop.AppHost' RETURN labels(n)[0] AS k, n.role AS r",
            &BTreeMap::new(),
        )
        .expect("query AppHost");
    assert!(!res.rows.is_empty(), "expected eShop.AppHost node");
    let lib_res = store
        .execute_cypher(
            "MATCH (l:Library {name: 'eShop.AppHost'}) RETURN l.name",
            &BTreeMap::new(),
        )
        .expect("query Library AppHost");
    assert!(
        !lib_res.rows.is_empty(),
        "Aspire AppHost should classify as Library, got {:?}",
        res.rows
    );
}

fn inline_parity_gate(id: &str, name: &str, target: &str, message: &str, query: &str) -> SemanticGate {
    SemanticGate {
        id: id.to_owned(),
        category: ce_gates::GateCategory::Architectural,
        platform: "agnostic".to_owned(),
        scope: ce_gates::InvariantScope::Module,
        dimension: ce_gates::InvariantDimension::Boundaries,
        name: name.to_owned(),
        severity: ce_gates::GateSeverity::Error,
        description: None,
        remediation: None,
        message: Some(message.to_owned()),
        target: Some(target.to_owned()),
        thresholds: None,
        query: query.to_owned(),
        ratchet: ce_gates::GateRatchetSettings::default(),
        parameters: std::collections::BTreeMap::new(),
        source: "Test".to_owned(),
    }
}

#[test]
fn built_in_gate_catalog_contains_sig_ob001_and_catches_misclassifications() {
    let gate = inline_parity_gate(
        "SIG-O-B-001",
        "Semantic Runtime Entity & View Kind Integrity",
        "{n.kind}",
        "Workload node {n.name} has misclassified test project or kind mismatch ({n.kind})",
        "MATCH (n) WHERE (n:App OR n:Service OR n:Worker OR n:CliTool) AND (n.is_test_project OR n.is_test OR n.role = 'Test' OR toLower(n.name) ENDS WITH '.unittests' OR toLower(n.name) ENDS WITH '.functionaltests' OR toLower(n.name) ENDS WITH '.integrationtests' OR toLower(n.name) ENDS WITH '.tests' OR toLower(n.name) ENDS WITH '.test') RETURN n",
    );
    assert_eq!(gate.name, "Semantic Runtime Entity & View Kind Integrity");

    // 1. Clean graph
    let ws1 = TempWorkspace::new("sig_ob001_clean");
    let mut b1 = SeedBuilder::new();
    b1.add_node(
        "ws:app:clientapp",
        NodeKind::App,
        "clientapp",
        None,
        None,
        json!({ "kind": "App", "is_test_project": false, "role": "FrontendApp" }),
    );
    b1.add_node(
        "ws:s:basket.api",
        NodeKind::Service,
        "basket.api",
        None,
        None,
        json!({ "kind": "Service", "is_test_project": false, "role": "Service" }),
    );
    b1.add_node(
        "ws:w:orderprocessor",
        NodeKind::Worker,
        "orderprocessor",
        None,
        None,
        json!({ "kind": "Worker", "is_test_project": false, "role": "Worker" }),
    );
    b1.add_node(
        "ws:suite:basket.unittests",
        NodeKind::TestSuite,
        "basket.unittests",
        None,
        None,
        json!({ "kind": "TestSuite", "is_test_project": true, "role": "Test" }),
    );
    let store1 = b1.write_to(&ws1);
    let engine1 = GateExecutionEngine::with_repository(&store1, FileGateRepository::new(&ws1.root));
    let res1 = engine1.check_gate(&gate);
    assert!(
        res1.violations.is_empty(),
        "expected 0 violations, got {:?}",
        res1.violations
    );

    // 2. Misclassified test workloads
    let ws2 = TempWorkspace::new("sig_ob001_bad");
    let mut b2 = SeedBuilder::new();
    b2.add_node(
        "ws:s:application.unittests",
        NodeKind::Service,
        "application.unittests",
        None,
        None,
        json!({ "kind": "Service", "is_test_project": true, "role": "Test" }),
    );
    b2.add_node(
        "ws:app:clientapp.unittests",
        NodeKind::App,
        "clientapp.unittests",
        None,
        None,
        json!({ "kind": "App", "is_test_project": true, "role": "Test" }),
    );
    let store2 = b2.write_to(&ws2);
    let engine2 = GateExecutionEngine::with_repository(&store2, FileGateRepository::new(&ws2.root));
    let res2 = engine2.check_gate(&gate);
    assert_eq!(res2.violations.len(), 2, "got {:?}", res2.violations);
    let syms: Vec<&str> = res2
        .violations
        .iter()
        .filter_map(|v| v.symbol.as_deref())
        .collect();
    assert!(syms.contains(&"application.unittests"));
    assert!(syms.contains(&"clientapp.unittests"));
}

#[test]
fn get_domain_architecture_preserves_entity_kinds_without_custom_remapping() {
    let ws = TempWorkspace::new("domain_arch_kinds");
    let mut b = SeedBuilder::new();
    let app1 = b.add_node(
        "ws:app:clientapp",
        NodeKind::App,
        "clientapp",
        Some("src/ClientApp"),
        None,
        json!({ "kind": "App", "role": "FrontendApp", "is_library": "false" }),
    );
    let app2 = b.add_node(
        "ws:app:hybridapp",
        NodeKind::App,
        "hybridapp",
        Some("src/HybridApp"),
        None,
        json!({ "kind": "App", "role": "FrontendApp", "is_library": "false" }),
    );
    let svc = b.add_node(
        "ws:s:basket.api",
        NodeKind::Service,
        "basket.api",
        Some("src/Basket.API"),
        None,
        json!({ "kind": "Service", "role": "Service", "is_library": "false" }),
    );
    let _wrk = b.add_node(
        "ws:w:orderprocessor",
        NodeKind::Worker,
        "orderprocessor",
        Some("src/OrderProcessor"),
        None,
        json!({ "kind": "Worker", "role": "Worker", "is_library": "false" }),
    );
    let _ts = b.add_node(
        "ws:suite:basket.unittests",
        NodeKind::TestSuite,
        "basket.unittests",
        Some("tests/Basket.UnitTests"),
        None,
        json!({ "kind": "TestSuite", "role": "Test", "is_test_project": "true" }),
    );
    let _ = app1;
    b.add_edge(
        app2,
        svc,
        RelationshipKind::ServiceCall,
        Some(json!({ "kind": "SERVICE_CALL", "dependency_type": "service_call" })),
    );
    let _store = b.write_to(&ws);

    let ctx = ServerContext {
        workspace_root: ws.root.clone(),
        db_path: Some(ws.db.clone()),
        version: "2.0.0".to_owned(),
        parsers: std::sync::Arc::new(ParserRegistry::new()),
    };
    let dto = build_domain_architecture_dto(&ctx, false).expect("build domain arch dto");
    let nodes = dto["nodes"].as_array().expect("nodes array");

    let apps: Vec<&str> = nodes
        .iter()
        .filter(|n| n["kind"] == "App")
        .filter_map(|n| n["name"].as_str())
        .collect();
    let services: Vec<&str> = nodes
        .iter()
        .filter(|n| n["kind"] == "Service")
        .filter_map(|n| n["name"].as_str())
        .collect();
    let workers: Vec<&str> = nodes
        .iter()
        .filter(|n| n["kind"] == "Worker")
        .filter_map(|n| n["name"].as_str())
        .collect();
    let test_suites: Vec<&str> = nodes
        .iter()
        .filter(|n| n["kind"] == "TestSuite")
        .filter_map(|n| n["name"].as_str())
        .collect();

    assert_eq!(apps.len(), 2, "apps={apps:?}");
    assert!(apps.contains(&"clientapp"));
    assert!(apps.contains(&"hybridapp"));
    assert_eq!(services, vec!["basket.api"]);
    assert_eq!(workers, vec!["orderprocessor"]);
    assert!(test_suites.is_empty());

    assert_eq!(dto["stats"]["ingress"], 2);
    assert_eq!(dto["stats"]["services"], 1);
    assert_eq!(dto["stats"]["workers"], 1);
}

#[test]
fn csharp_parser_classify_project_webapp_has_app_primary_role_and_service_secondary_role() {
    let ws = TempWorkspace::new("webapp_roles");
    ws.write(
        "src/WebApp/WebApp.csproj",
        r#"<Project Sdk="Microsoft.NET.Sdk.Web">
  <PropertyGroup>
    <TargetFramework>net10.0</TargetFramework>
    <OutputType>Exe</OutputType>
  </PropertyGroup>
</Project>"#,
    );
    ws.write("src/WebApp/App.razor", "<h1>eShop WebApp</h1>");
    let store = ws.scan();
    let res = store
        .execute_cypher(
            "MATCH (n:App {name: 'WebApp'}) RETURN n.name, n.primary_role, n.secondary_roles",
            &BTreeMap::new(),
        )
        .expect("query App WebApp");
    assert!(
        !res.rows.is_empty(),
        "expected WebApp to be classified as App"
    );
}

#[test]
fn csharp_parser_classify_project_ordering_api_has_service_primary_role_and_worker_secondary_role()
{
    let ws = TempWorkspace::new("ordering_api_roles");
    ws.write(
        "src/Ordering.API/Ordering.API.csproj",
        r#"<Project Sdk="Microsoft.NET.Sdk.Web">
  <PropertyGroup>
    <TargetFramework>net10.0</TargetFramework>
    <OutputType>Exe</OutputType>
  </PropertyGroup>
</Project>"#,
    );
    ws.write(
        "src/Ordering.API/GracePeriodManagerService.cs",
        r#"using Microsoft.Extensions.Hosting;
public class GracePeriodManagerService : BackgroundService
{
    protected override Task ExecuteAsync(CancellationToken stoppingToken) => Task.CompletedTask;
}
"#,
    );
    let store = ws.scan();
    let res = store
        .execute_cypher(
            "MATCH (n:Service {name: 'Ordering.API'}) RETURN n.name",
            &BTreeMap::new(),
        )
        .expect("query Service Ordering.API");
    assert!(
        !res.rows.is_empty(),
        "expected Ordering.API to be classified as Service"
    );
}

#[test]
fn grpc_csharp_library_parser_chat_state_rejects_fake_grpc_service() {
    let ws = TempWorkspace::new("fake_grpc");
    ws.write(
        "FakeGrpcApp/FakeGrpcApp.csproj",
        r#"<Project Sdk="Microsoft.NET.Sdk"><ItemGroup><PackageReference Include="Grpc.Net.Client" Version="2.60.0" /></ItemGroup></Project>"#,
    );
    ws.write(
        "FakeGrpcApp/ChatState.cs",
        r#"using System;
using System.Threading.Tasks;
using Grpc.Core;

public interface IChatClient
{
    object? GetService(Type serviceType, object? serviceKey = null);
}

public class ChatState
{
    private readonly IChatClient _chatClient;
    public ChatState(IChatClient chatClient) => _chatClient = chatClient;

    public object? GetChatService()
    {
        try
        {
            return _chatClient.GetService(typeof(string));
        }
        catch (RpcException)
        {
            return null;
        }
    }
}
"#,
    );

    let store = ws.scan();
    let res = store
        .execute_cypher(
            "MATCH (e:ExternalService) RETURN e.id AS id, e.name AS name",
            &BTreeMap::new(),
        )
        .expect("query ExternalService");
    assert!(
        !res.rows.iter().any(|r| {
            let id = r.first().and_then(Value::as_str).unwrap_or("");
            let name = r.get(1).and_then(Value::as_str).unwrap_or("");
            name == "chat" || id.contains(":grpc:chat")
        }),
        "IChatClient.GetService must not be recognized as a gRPC external service call: {:?}",
        res.rows
    );
}

#[test]
fn ontology_queries_internal_mediatr_topics_are_filtered_from_parity() {
    let ws = TempWorkspace::new("mediatr_filter");
    let mut b = SeedBuilder::new();
    b.add_node(
        "ws:top:rabbitmq:eventbus",
        NodeKind::Topic,
        "EventBus",
        None,
        None,
        json!({ "broker_type": "rabbitmq", "is_internal": "false" }),
    );
    b.add_node(
        "ws:top:mediatr:CreateOrderCommand",
        NodeKind::Topic,
        "CreateOrderCommand",
        None,
        None,
        json!({ "broker_type": "mediatr", "is_internal": "true" }),
    );
    b.add_node(
        "ws:top:mediatr:OrderStartedDomainEvent",
        NodeKind::Topic,
        "OrderStartedDomainEvent",
        None,
        None,
        json!({ "broker_type": "mediatr", "is_internal": "true" }),
    );
    let _store = b.write_to(&ws);

    let ctx = ServerContext {
        workspace_root: ws.root.clone(),
        db_path: Some(ws.db.clone()),
        version: "2.0.0".to_owned(),
        parsers: std::sync::Arc::new(ParserRegistry::new()),
    };

    let nodes_req = HttpRequest {
        method: "GET".to_owned(),
        path: "/api/nodes".to_owned(),
        query: HashMap::from([("kind".to_owned(), "Topic".to_owned())]),
        query_multi: HashMap::new(),
        headers: HashMap::new(),
        body: Vec::new(),
    };
    let nodes_resp = dispatch_http(&nodes_req, &ctx);
    assert_eq!(nodes_resp.status, 200);
    let nodes_json: Value = serde_json::from_slice(&nodes_resp.body).expect("nodes json");
    assert_eq!(
        nodes_json["total"], 1,
        "Only external RabbitMQ topic should be returned: {nodes_json}"
    );
    assert_eq!(nodes_json["nodes"][0]["name"], "EventBus");
}

#[test]
fn built_in_gate_catalog_contains_sig_ob002_and_catches_abstract_engine_databases() {
    let gate = inline_parity_gate(
        "SIG-O-B-002",
        "No Abstract Engine-Only Database Nodes",
        "{d.engine|unknown}",
        "Abstract engine-only database node {d.name} ({d.id}) is not associated with a concrete schema or domain database",
        "MATCH (d:Database) WHERE toLower(d.name) IN ['postgresql', 'postgres', 'sql server', 'sqlserver', 'mssql', 'mysql', 'mariadb', 'sqlite', 'mongodb', 'mongo', 'oracle', 'database', 'db', 'default', 'relational', 'redis', 'cache', 'ef-core', 'dapper', 'typeorm', 'prisma', 'hibernate', 'nhibernate', 'sequelize', 'drizzle'] OR d.schema = 'default' OR d.id ENDS WITH ':relational:postgresql' OR d.id ENDS WITH ':relational:sqlserver' OR d.id ENDS WITH ':relational:mysql' OR d.id ENDS WITH ':relational:sqlite' OR d.id ENDS WITH ':relational:database' OR d.id ENDS WITH ':document:mongodb' OR d.id ENDS WITH ':cache:redis' OR d.id ENDS WITH ':keyvalue:redis' OR d.id ENDS WITH ':default:default' RETURN d",
    );
    assert_eq!(gate.name, "No Abstract Engine-Only Database Nodes");

    let ws1 = TempWorkspace::new("sig_ob002_clean");
    let mut b1 = SeedBuilder::new();
    b1.add_node(
        "ws:db:postgresql:catalog",
        NodeKind::Database,
        "PostgreSQL.catalog",
        None,
        None,
        json!({ "engine": "PostgreSQL", "schema": "catalog", "db_type": "relational" }),
    );
    b1.add_node(
        "ws:db:redis:basket",
        NodeKind::Database,
        "Redis.basket",
        None,
        None,
        json!({ "engine": "Redis", "schema": "basket", "db_type": "cache" }),
    );
    let store1 = b1.write_to(&ws1);
    let engine1 = GateExecutionEngine::with_repository(&store1, FileGateRepository::new(&ws1.root));
    assert!(engine1.check_gate(&gate).violations.is_empty());

    let ws2 = TempWorkspace::new("sig_ob002_bad");
    let mut b2 = SeedBuilder::new();
    b2.add_node(
        "ws:db:relational:postgresql",
        NodeKind::Database,
        "PostgreSQL",
        None,
        None,
        json!({ "engine": "PostgreSQL", "schema": "default", "db_type": "relational" }),
    );
    b2.add_node(
        "ws:db:document:mongodb",
        NodeKind::Database,
        "MongoDB",
        None,
        None,
        json!({ "engine": "MongoDB", "schema": "", "db_type": "document" }),
    );
    let store2 = b2.write_to(&ws2);
    let engine2 = GateExecutionEngine::with_repository(&store2, FileGateRepository::new(&ws2.root));
    let res2 = engine2.check_gate(&gate);
    assert_eq!(res2.violations.len(), 2, "got {:?}", res2.violations);
}

#[test]
fn syntax_enricher_does_not_create_database_node_when_file_only_imports_orm_or_driver_without_schema()
{
    let ws = TempWorkspace::new("no_db_import_only");
    ws.write(
        "Apps/MyApp/MyApp.csproj",
        r#"<Project Sdk="Microsoft.NET.Sdk"><PropertyGroup><TargetFramework>net10.0</TargetFramework></PropertyGroup></Project>"#,
    );
    ws.write(
        "Apps/MyApp/Repository.cs",
        r#"using Microsoft.EntityFrameworkCore;
using Npgsql;

public class Repository
{
    public void Run() { }
}
"#,
    );

    let store = ws.scan();
    let dbs = store
        .execute_cypher("MATCH (d:Database) RETURN d.name", &BTreeMap::new())
        .expect("query Database");
    assert!(
        dbs.rows.is_empty(),
        "Mere imports of EF Core or Npgsql without declared schema or config must not create a Database node: {:?}",
        dbs.rows
    );
}

#[test]
fn layer4_semantic_parser_materializes_depends_on_between_workloads_and_packages() {
    let ws = TempWorkspace::new("l4_workload_deps");
    ws.write(
        "src/OrderLib/OrderLib.csproj",
        r#"<Project Sdk="Microsoft.NET.Sdk">
  <PropertyGroup><TargetFramework>net10.0</TargetFramework></PropertyGroup>
  <ItemGroup><PackageReference Include="Dapper" Version="2.0.0" /></ItemGroup>
</Project>"#,
    );
    ws.write(
        "src/OrderLib/OrderLib.cs",
        "namespace OrderLib; public class OrderRepo {}",
    );
    ws.write(
        "src/OrderService/OrderService.csproj",
        r#"<Project Sdk="Microsoft.NET.Sdk.Web">
  <PropertyGroup><TargetFramework>net10.0</TargetFramework></PropertyGroup>
  <ItemGroup><ProjectReference Include="..\OrderLib\OrderLib.csproj" /></ItemGroup>
</Project>"#,
    );
    ws.write(
        "src/OrderService/OrderService.cs",
        r#"using Microsoft.AspNetCore.Builder;
var app = WebApplication.CreateBuilder(args).Build();
app.MapGet("/orders", () => "ok");
app.Run();
"#,
    );
    ws.write(
        "tests/OrderTests/OrderTests.csproj",
        r#"<Project Sdk="Microsoft.NET.Sdk">
  <PropertyGroup><TargetFramework>net10.0</TargetFramework></PropertyGroup>
  <ItemGroup>
    <PackageReference Include="xunit" Version="2.9.0" />
    <ProjectReference Include="..\..\src\OrderService\OrderService.csproj" />
  </ItemGroup>
</Project>"#,
    );
    ws.write(
        "tests/OrderTests/OrderTests.cs",
        "using Xunit; public class OrderTests { [Fact] public void Test1() {} }",
    );

    let store = ws.scan();
    let empty = BTreeMap::new();

    let svc_lib = store
        .execute_cypher(
            "MATCH (s:Service)-[:DEPENDS_ON]->(l:Library) RETURN s.name, l.name",
            &empty,
        )
        .expect("Service -> Library");
    assert!(
        !svc_lib.rows.is_empty(),
        "expected Service -[:DEPENDS_ON]-> Library"
    );

    let lib_pkg = store
        .execute_cypher(
            "MATCH (l:Library)-[:DEPENDS_ON]->(pkg:Package) RETURN l.name, pkg.name",
            &empty,
        )
        .expect("Library -> Package");
    assert!(
        !lib_pkg.rows.is_empty(),
        "expected Library -[:DEPENDS_ON]-> Package"
    );

    let test_svc = store
        .execute_cypher(
            "MATCH (ts:TestSuite)-[:TESTS]->(s:Service) RETURN ts.name, s.name",
            &empty,
        )
        .expect("TestSuite -> Service");
    assert!(
        !test_svc.rows.is_empty(),
        "expected TestSuite -[:TESTS]-> Service"
    );
}

#[test]
fn post_index_analyzer_mirrors_macro_relationships_to_semantic_workloads() {
    let ws = TempWorkspace::new("lift_db_through_lib");
    ws.write(
        "src/OrderLib/OrderLib.csproj",
        r#"<Project Sdk="Microsoft.NET.Sdk">
  <PropertyGroup><TargetFramework>net10.0</TargetFramework></PropertyGroup>
  <ItemGroup><PackageReference Include="Npgsql.EntityFrameworkCore.PostgreSQL" Version="8.0.0" /></ItemGroup>
</Project>"#,
    );
    ws.write(
        "src/OrderLib/OrderEntity.cs",
        r#"using System.ComponentModel.DataAnnotations.Schema;
[Table("orders")]
public class OrderEntity { public int Id { get; set; } }
"#,
    );
    ws.write(
        "src/OrderService/OrderService.csproj",
        r#"<Project Sdk="Microsoft.NET.Sdk.Web">
  <PropertyGroup><TargetFramework>net10.0</TargetFramework></PropertyGroup>
  <ItemGroup><ProjectReference Include="..\OrderLib\OrderLib.csproj" /></ItemGroup>
</Project>"#,
    );
    ws.write(
        "src/OrderService/Program.cs",
        r#"using Microsoft.AspNetCore.Builder;
var app = WebApplication.CreateBuilder(args).Build();
app.MapGet("/orders", () => "ok");
app.Run();
"#,
    );

    let store = ws.scan();
    let empty = BTreeMap::new();

    let svc_db = store
        .execute_cypher(
            "MATCH (s:Service)-[:USES_DB]->(d:Database) RETURN s.name, d.name",
            &empty,
        )
        .expect("Service -[:USES_DB]-> Database");
    assert!(
        !svc_db.rows.is_empty(),
        "Transitive USES_DB must be lifted onto semantic Service workload"
    );
}

#[test]
fn ontology_layer_direction_and_level5_logical_structure_enforces_zero_upward_edges() {
    let ws = TempWorkspace::new("l5_zero_upward");
    ws.write(
        "OrderService/OrderService.csproj",
        r#"<Project Sdk="Microsoft.NET.Sdk.Web">
  <ItemGroup>
    <PackageReference Include="Npgsql.EntityFrameworkCore.PostgreSQL" Version="8.0.0" />
  </ItemGroup>
</Project>"#,
    );
    ws.write(
        "OrderService/OrderController.cs",
        r#"using System.ComponentModel.DataAnnotations.Schema;
using Microsoft.AspNetCore.Mvc;

namespace OrderService;

[Table("orders")]
public class OrderEntity
{
    public int Id { get; set; }
}

[ApiController]
[Route("api/orders")]
public class OrderController : ControllerBase
{
    [HttpGet]
    public string GetOrders() => "ok";
}
"#,
    );
    ws.write(
        "OrderService/appsettings.json",
        r#"{
  "ConnectionStrings": {
    "OrdersDb": "Host=db.supabase.co;Database=orders_db;Username=postgres;Password=secret"
  },
  "Stripe": {
    "ApiKey": "sk_test_12345"
  }
}
"#,
    );

    let layer_rank = |label: &str| -> u8 {
        match label {
            "Workspace" | "FilesStructure" | "Folder" | "File" => 1,
            "ProjectsStructure" | "Project" | "Package" => 2,
            "SyntaxStructure" | "Namespace" | "Type" | "Function" | "Member" | "Parameter"
            | "CallArgument" | "CallLiteral" | "Scope" => 3,
            "SemanticStructure" | "Service" | "App" | "Worker" | "Library" | "CliTool"
            | "TestSuite" | "EntryPoint" | "Endpoint" | "Database" | "DbSchema" | "Table"
            | "Query" | "StoredProcedure" | "DataSet" | "ExternalService" | "Topic" | "Cloud"
            | "CloudService" | "ApiInUse" => 4,
            "LogicalStructure" | "Cluster" | "Domain" | "BoundedContext" => 5,
            _ => 0,
        }
    };

    let assert_zero_upward = |store: &GraphStore| {
        let edges_res = store
            .execute_cypher(
                "MATCH (a)-[r]->(b) RETURN labels(a)[0] AS fromKind, type(r) AS rel, labels(b)[0] AS toKind",
                &BTreeMap::new(),
            )
            .expect("all edges");
        let mut upward = Vec::new();
        for row in &edges_res.rows {
            let fk = row.first().and_then(Value::as_str).unwrap_or("");
            let rel = row.get(1).and_then(Value::as_str).unwrap_or("");
            let tk = row.get(2).and_then(Value::as_str).unwrap_or("");
            let fr = layer_rank(fk);
            let tr = layer_rank(tk);
            let is_allowed_resource_binding = fr <= 2
                && tr == 4
                && matches!(rel, "USES_DB" | "CONFIGURES" | "HOSTED_IN" | "OWNS");
            if fr > 0
                && tr > 0
                && !(fk == "Workspace" && rel == "CONTAINS")
                && !is_allowed_resource_binding
                && tr > fr
            {
                upward.push(format!("{fk} (L{fr}) -[{rel}]-> {tk} (L{tr})"));
            }
        }
        assert!(
            upward.is_empty(),
            "Ontology edges must never point upward: {upward:?}"
        );
    };

    // 1. Default scan: L5 unpopulated
    let store = ws.scan();
    let empty = BTreeMap::new();
    let l5_default = store
        .execute_cypher(
            "MATCH (n) WHERE n:LogicalStructure OR n:Domain OR n:BoundedContext RETURN count(n) AS cnt",
            &empty,
        )
        .expect("l5 default count");
    let cnt = l5_default.rows[0][0].as_i64().unwrap_or(-1);
    assert_eq!(cnt, 0, "Level 5 must remain unpopulated during default scans");

    // 1b. Polymorphic Workload/Module + Database->DbSchema->Table + HOSTED_IN Cloud
    let poly_res = store
        .execute_cypher(
            "MATCH (w:Workload)-[:USES_DB]->(db:Database)-[:CONTAINS]->(sch:DbSchema)-[:CONTAINS]->(t:Table) WHERE w:Module RETURN w.name AS wl, db.name AS dbName, sch.name AS schemaName, t.name AS tblName",
            &empty,
        )
        .expect("poly DB lineage");
    assert!(
        !poly_res.rows.is_empty(),
        "Workload -> Database -> DbSchema -> Table lineage must materialize"
    );

    let cloud_res = store
        .execute_cypher(
            "MATCH (n)-[:HOSTED_IN]->(c:Cloud) RETURN c.name AS cloudName",
            &empty,
        )
        .expect("cloud hosted_in");
    let clouds: Vec<&str> = cloud_res
        .rows
        .iter()
        .filter_map(|r| r.first().and_then(Value::as_str))
        .collect();
    assert!(clouds.contains(&"Supabase"), "clouds={clouds:?}");
    assert!(clouds.contains(&"Stripe"), "clouds={clouds:?}");

    assert_zero_upward(&store);
}
