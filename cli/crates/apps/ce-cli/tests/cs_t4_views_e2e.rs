//! Tier-4 Indexing-backed E2E companion tests for Architecture Views & ProjectMap,
//! ported from `ArchitectureViewEngineTests.cs` & `ProjectMapBuilderTests.cs` (5 E2E tests).

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::LazyLock;
use std::sync::atomic::{AtomicU64, Ordering};

use ce_http_server::http::HttpRequest;
use ce_http_server::routes::{ServerContext, dispatch_http};
use ce_http_server::views::{build_domain_architecture_dto, build_view_graph_dto};
use ce_indexing::{IndexOptions, IndexerV2, SemanticsRegistry};
use ce_parser_dotnet::DotnetPlatform;
use ce_parser_js::JsPlatform;
use ce_parser_sdk::ParserRegistry;
use serde_json::Value;

static SEQ: AtomicU64 = AtomicU64::new(1);

struct SharedEnv {
    parsers: ParserRegistry,
    semantics: SemanticsRegistry,
}

static ENV: LazyLock<SharedEnv> = LazyLock::new(|| {
    let mut parsers = ParserRegistry::new();
    parsers.register_platform(&DotnetPlatform);
    parsers.register_platform(&JsPlatform);
    let semantics = SemanticsRegistry::with_all_platforms();
    SharedEnv { parsers, semantics }
});

struct TempWorkspace {
    root: PathBuf,
    db: PathBuf,
}

impl TempWorkspace {
    fn new_architecture(tag: &str) -> Self {
        let id = SEQ.fetch_add(1, Ordering::Relaxed);
        let root = std::env::temp_dir().join(format!(
            "ce2_views_e2e_{tag}_{}_{}",
            std::process::id(),
            id
        ));

        let order_dir = root.join("services/order-service");
        let pay_dir = root.join("services/payment-service");
        let lib_dir = root.join("libs/common-dto");
        let test_dir = root.join("tests/order-service.tests");
        std::fs::create_dir_all(order_dir.join("Controllers")).unwrap();
        std::fs::create_dir_all(order_dir.join("Services")).unwrap();
        std::fs::create_dir_all(order_dir.join("Repositories")).unwrap();
        std::fs::create_dir_all(&pay_dir).unwrap();
        std::fs::create_dir_all(&lib_dir).unwrap();
        std::fs::create_dir_all(&test_dir).unwrap();

        std::fs::write(
            lib_dir.join("common-dto.csproj"),
            r#"<Project Sdk="Microsoft.NET.Sdk">
  <PropertyGroup><TargetFramework>net10.0</TargetFramework></PropertyGroup>
  <ItemGroup><PackageReference Include="Npgsql.EntityFrameworkCore.PostgreSQL" Version="8.0.0" /></ItemGroup>
</Project>
"#,
        )
        .unwrap();
        std::fs::write(
            lib_dir.join("Order.cs"),
            r#"using System.ComponentModel.DataAnnotations.Schema;
namespace CommonDto;
[Table("orders")]
public class Order { public int Id { get; set; } public decimal Total { get; set; } }
"#,
        )
        .unwrap();

        std::fs::write(
            pay_dir.join("payment-service.csproj"),
            r#"<Project Sdk="Microsoft.NET.Sdk.Web">
  <PropertyGroup><TargetFramework>net10.0</TargetFramework></PropertyGroup>
</Project>
"#,
        )
        .unwrap();
        std::fs::write(
            pay_dir.join("PaymentController.cs"),
            r#"using Microsoft.AspNetCore.Mvc;
using System.Net.Http;
using System.Threading.Tasks;

namespace PaymentService;

[ApiController]
[Route("api/payments")]
public class PaymentController : ControllerBase
{
    private readonly HttpClient _http;
    public PaymentController(HttpClient http) => _http = http;

    [HttpPost("charge")]
    public async Task<string> Charge()
    {
        return await _http.GetStringAsync("https://api.stripe.com/v1/charges");
    }
}
"#,
        )
        .unwrap();

        std::fs::write(
            order_dir.join("order-service.csproj"),
            r#"<Project Sdk="Microsoft.NET.Sdk.Web">
  <PropertyGroup><TargetFramework>net10.0</TargetFramework></PropertyGroup>
  <ItemGroup>
    <ProjectReference Include="..\..\libs\common-dto\common-dto.csproj" />
  </ItemGroup>
</Project>
"#,
        )
        .unwrap();
        std::fs::write(
            order_dir.join("Controllers/OrderController.cs"),
            r#"using Microsoft.AspNetCore.Mvc;
using System.Threading.Tasks;
using OrderService.Services;

namespace OrderService.Controllers;

[ApiController]
[Route("api/orders")]
public class OrderController : ControllerBase
{
    private readonly IOrderAppService _svc;
    public OrderController(IOrderAppService svc) => _svc = svc;

    [HttpPost]
    public Task<string> CreateOrder() => _svc.PlaceOrderAsync();
}
"#,
        )
        .unwrap();
        std::fs::write(
            order_dir.join("Services/OrderAppService.cs"),
            r#"using System.Net.Http;
using System.Threading.Tasks;
using OrderService.Repositories;

namespace OrderService.Services;

public interface IOrderAppService { Task<string> PlaceOrderAsync(); }

public class OrderAppService : IOrderAppService
{
    private readonly OrderRepo _repo;
    private readonly HttpClient _http;
    public OrderAppService(OrderRepo repo, HttpClient http) { _repo = repo; _http = http; }

    public async Task<string> PlaceOrderAsync()
    {
        _repo.Save();
        return await _http.GetStringAsync("http://payment-service/api/payments/charge");
    }
}
"#,
        )
        .unwrap();
        std::fs::write(
            order_dir.join("Repositories/OrderRepo.cs"),
            r#"namespace OrderService.Repositories;
public class OrderRepo
{
    public void Save() {}
}
"#,
        )
        .unwrap();

        std::fs::write(
            test_dir.join("order-service.tests.csproj"),
            r#"<Project Sdk="Microsoft.NET.Sdk">
  <PropertyGroup><TargetFramework>net10.0</TargetFramework></PropertyGroup>
  <ItemGroup>
    <PackageReference Include="xunit" Version="2.9.0" />
    <ProjectReference Include="..\..\services\order-service\order-service.csproj" />
  </ItemGroup>
</Project>
"#,
        )
        .unwrap();
        std::fs::write(
            test_dir.join("OrderTests.cs"),
            r#"using Xunit;
public class OrderTests { [Fact] public void ShouldPlaceOrder() {} }
"#,
        )
        .unwrap();

        let db = root.join(".ce").join("graph.db");
        std::fs::create_dir_all(db.parent().unwrap()).unwrap();
        let env = &*ENV;
        let mut opts = IndexOptions::new(&root, &db);
        opts.clear = true;
        IndexerV2::new(&env.parsers, &env.semantics)
            .scan(&opts)
            .expect("scan architecture workspace");

        Self { root, db }
    }

    fn ctx(&self) -> ServerContext {
        ServerContext {
            workspace_root: self.root.clone(),
            db_path: Some(self.db.clone()),
            version: "2.0.0".to_owned(),
            parsers: std::sync::Arc::new(ParserRegistry::new()),
        }
    }
}

impl Drop for TempWorkspace {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

fn node_names(graph: &Value) -> Vec<String> {
    graph["nodes"]
        .as_array()
        .expect("nodes array")
        .iter()
        .filter_map(|n| n["name"].as_str().map(str::to_owned))
        .collect()
}

#[test]
fn e2e_c1_system_context_view_excludes_libraries_by_default_and_includes_when_requested() {
    let ws = TempWorkspace::new_architecture("c1");
    let ctx = ws.ctx();

    let c1_default = build_view_graph_dto(&ctx, "c1", None, false).expect("c1 default");
    let names_default = node_names(&c1_default);
    assert!(
        names_default.iter().any(|n| n == "order-service"),
        "names={names_default:?}"
    );
    assert!(
        names_default.iter().any(|n| n == "payment-service"),
        "names={names_default:?}"
    );
    assert!(
        names_default.iter().any(|n| n.contains("stripe")),
        "expected api.stripe.com in {names_default:?}"
    );
    assert!(
        !names_default.iter().any(|n| n == "common-dto"),
        "libraries must be excluded by default: {names_default:?}"
    );

    let c1_with_libs = build_view_graph_dto(&ctx, "c1", None, true).expect("c1 includeLibs");
    let names_with_libs = node_names(&c1_with_libs);
    assert!(
        names_with_libs.iter().any(|n| n == "common-dto"),
        "expected common-dto when includeLibraries=true: {names_with_libs:?}"
    );
}

#[test]
fn e2e_c2_service_flow_view_returns_neighborhood_for_scoped_service() {
    let ws = TempWorkspace::new_architecture("c2");
    let ctx = ws.ctx();

    let c2 = build_view_graph_dto(&ctx, "c2", Some("order-service"), false).expect("c2");
    assert_eq!(c2["metadata"]["level"], "C2");
    let nodes = c2["nodes"].as_array().expect("nodes array");
    assert!(
        nodes.iter().any(|n| n["name"] == "order-service"
            && n["properties"]["column"] == "center"),
        "expected centered order-service in {c2}"
    );
}

#[test]
fn e2e_c3_component_view_returns_internal_components_excluding_tests() {
    let ws = TempWorkspace::new_architecture("c3");
    let ctx = ws.ctx();

    let c3 =
        build_view_graph_dto(&ctx, "c3-components", Some("order-service"), false).expect("c3");
    let names = node_names(&c3);
    assert!(
        names.iter().any(|n| n.contains("OrderController") || n.contains("OrderAppService")),
        "expected internal components in {names:?}"
    );
    assert!(
        !names.iter().any(|n| n == "OrderTests"),
        "test classes must not appear in order-service components: {names:?}"
    );
}

#[test]
fn e2e_project_map_and_class_map_views_on_indexed_solution() {
    let ws = TempWorkspace::new_architecture("proj_map");
    let ctx = ws.ctx();

    let pm =
        build_view_graph_dto(&ctx, "project-map", Some("order-service"), false).expect("project-map");
    let pm_nodes = pm["nodes"].as_array().expect("pm nodes");
    assert!(!pm_nodes.is_empty(), "expected non-empty project-map");

    let cm =
        build_view_graph_dto(&ctx, "class-map", Some("order-service"), false).expect("class-map");
    let cm_names = node_names(&cm);
    assert!(
        cm_names
            .iter()
            .any(|n| n == "OrderController" || n == "OrderAppService" || n == "OrderRepo"),
        "expected class-map nodes in {cm_names:?}"
    );
}

#[test]
fn e2e_ontology_layers_schema_domain_and_services_on_indexed_workspace() {
    let ws = TempWorkspace::new_architecture("ontology_api");
    let ctx = ws.ctx();

    let get_json = |path: &str| -> Value {
        let req = HttpRequest {
            method: "GET".to_owned(),
            path: path.to_owned(),
            query: HashMap::new(),
            query_multi: HashMap::new(),
            headers: HashMap::new(),
            body: Vec::new(),
        };
        let resp = dispatch_http(&req, &ctx);
        assert_eq!(resp.status, 200, "GET {path} failed: {}", resp.status);
        serde_json::from_slice(&resp.body).expect("json body")
    };

    let layers = get_json("/api/ontology/layers");
    assert_eq!(layers["layers"].as_array().unwrap().len(), 5);
    for layer in layers["layers"].as_array().unwrap() {
        for cat in layer["categories"].as_array().unwrap() {
            let kind = cat["kind"].as_str().unwrap_or("");
            assert_ne!(kind, "Counter");
            assert!(!kind.ends_with("Structure"));
        }
    }

    let meta = get_json("/api/metadata");
    assert!(meta["totalNodes"].as_u64().unwrap_or(0) > 0);
    assert!(meta["nodeCounts"].get("Counter").is_none());

    let onto = get_json("/api/ontology");
    assert_eq!(onto["schema"]["schemaVersion"], "2.0");
    assert!(onto["workspace"]["totalNodes"].as_u64().unwrap_or(0) > 0);

    let dom = build_domain_architecture_dto(&ctx, false).expect("domain arch");
    let dom_names = node_names(&dom);
    assert!(dom_names.iter().any(|n| n == "order-service"), "{dom_names:?}");
    assert!(!dom_names.iter().any(|n| n == "common-dto"), "{dom_names:?}");
    assert!(
        !dom_names.iter().any(|n| n == "order-service.tests"),
        "{dom_names:?}"
    );

    let svcs = get_json("/api/ontology/services");
    assert!(!svcs.as_array().unwrap().is_empty());

    let caps = get_json("/api/ontology/services/payment-service");
    assert!(!caps["groups"].as_array().unwrap().is_empty());
}
