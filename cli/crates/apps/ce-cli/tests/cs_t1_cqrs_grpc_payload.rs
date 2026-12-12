//! Port of:
//! - `CqrsPipelineTracingTests.cs` (2 tests)
//! - `GrpcCommunicationDetectionTests.cs` (4 tests)
//! - `PayloadAndProtocolExtractionTests.cs` (6 tests)
//! Total: 12 behavioral tests.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::LazyLock;
use std::sync::atomic::{AtomicU64, Ordering};

use ce_indexing::{IndexOptions, IndexerV2, SemanticsRegistry};
use ce_parser_common::CommonPlatform;
use ce_parser_dotnet::DotnetPlatform;
use ce_parser_infra::InfraPlatform;
use ce_parser_js::JsPlatform;
use ce_parser_jvm::JvmPlatform;
use ce_parser_sdk::ParserRegistry;
use ce_storage::GraphStore;

struct SharedEnv {
    parsers: ParserRegistry,
    semantics: SemanticsRegistry,
}

static ENV: LazyLock<SharedEnv> = LazyLock::new(|| {
    let mut parsers = ParserRegistry::new();
    parsers.register_platform(&CommonPlatform);
    parsers.register_platform(&InfraPlatform);
    parsers.register_platform(&DotnetPlatform);
    parsers.register_platform(&JsPlatform);
    parsers.register_platform(&JvmPlatform);
    let semantics = SemanticsRegistry::with_all_platforms();
    SharedEnv { parsers, semantics }
});

static NEXT_ID: AtomicU64 = AtomicU64::new(1);

struct TempWorkspace {
    root: PathBuf,
    db: PathBuf,
}

impl TempWorkspace {
    fn new(tag: &str) -> Self {
        let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
        let base = std::env::temp_dir().join(format!(
            "ce2_t1_cgp_{tag}_{}_{}",
            std::process::id(),
            id
        ));
        std::fs::create_dir_all(&base).expect("create temp ws");
        let db = base.join(".ce_test_graph.db");
        Self { root: base, db }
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
        let mut opts = IndexOptions::new(&self.root, &self.db);
        opts.clear = true;
        IndexerV2::new(&env.parsers, &env.semantics)
            .scan(&opts)
            .unwrap_or_else(|e| panic!("scan failed for {}: {e}", self.root.display()));
        GraphStore::open_read_only(&self.db).expect("open db")
    }
}

impl Drop for TempWorkspace {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

fn str_cell(val: &serde_json::Value) -> String {
    match val {
        serde_json::Value::String(s) => s.clone(),
        serde_json::Value::Null => String::new(),
        other => other.to_string(),
    }
}

fn query_rows(store: &GraphStore, cypher: &str) -> Vec<Vec<String>> {
    let empty = BTreeMap::new();
    store
        .execute_cypher(cypher, &empty)
        .unwrap_or_else(|e| panic!("cypher failed: {cypher}: {e}"))
        .rows
        .iter()
        .map(|r| r.iter().map(str_cell).collect())
        .collect()
}

// ============================================================================
// 1. CqrsPipelineTracingTests (2 tests)
// ============================================================================

#[test]
fn test_csharp_mediatr_pipeline_tracing() {
    let ws = TempWorkspace::new("cqrs_mediatr");
    ws.write(
        "CqrsApp/CqrsApp.csproj",
        r#"<Project Sdk="Microsoft.NET.Sdk"><ItemGroup><PackageReference Include="MediatR" Version="12.0.0" /></ItemGroup></Project>"#,
    );
    ws.write(
        "CqrsApp/OrderHandlers.cs",
        r#"
using System.Threading;
using System.Threading.Tasks;
using MediatR;

public record CreateOrderCommand(string CustomerId) : IRequest<string>;
public record OrderCreatedEvent(string OrderId) : INotification;

public class CreateOrderCommandHandler : IRequestHandler<CreateOrderCommand, string>
{
    private readonly IMediator _mediator;
    public CreateOrderCommandHandler(IMediator mediator) => _mediator = mediator;

    public async Task<string> Handle(CreateOrderCommand request, CancellationToken cancellationToken)
    {
        await _mediator.Publish(new OrderCreatedEvent("order-123"));
        return "order-123";
    }
}

public class OrderCreatedEventHandler : INotificationHandler<OrderCreatedEvent>
{
    public async Task Handle(OrderCreatedEvent notification, CancellationToken cancellationToken)
    {
    }
}
"#,
    );

    let store = ws.scan();
    let rows = query_rows(
        &store,
        "MATCH (pub)-[:PUBLISHES_TO]->(topic:Topic)<-[:SUBSCRIBES_TO|HANDLES_EVENT|HANDLES_COMMAND]-(sub) \
         RETURN pub.name, topic.name, topic.broker_type, sub.name",
    );
    let alt_rows = query_rows(
        &store,
        "MATCH (pub)-[:PUBLISHES_TO]->(msg:Message)<-[:HANDLES_EVENT|HANDLES_COMMAND|SUBSCRIBES_TO]-(sub) \
         RETURN pub.name, msg.name, 'mediatr', sub.name",
    );
    let combined: Vec<_> = rows.into_iter().chain(alt_rows).collect();
    assert!(
        combined.iter().any(|r| r[1].contains("OrderCreatedEvent")),
        "MediatR pipeline should trace OrderCreatedEvent from publisher to subscriber, got: {combined:?}"
    );
}

#[test]
fn test_java_spring_events_pipeline_tracing() {
    let ws = TempWorkspace::new("cqrs_spring");
    ws.write("SpringApp/pom.xml", "<project></project>");
    ws.write(
        "SpringApp/OrderServices.java",
        r#"
package com.example;
import org.springframework.context.ApplicationEventPublisher;
import org.springframework.context.event.EventListener;
import org.springframework.stereotype.Service;

class OrderCreatedEvent {
    public String orderId;
}

@Service
public class OrderService {
    private ApplicationEventPublisher publisher;
    public void createOrder() {
        publisher.publishEvent(new OrderCreatedEvent());
    }
}

@Service
public class EmailNotificationService {
    @EventListener
    public void onOrderCreated(OrderCreatedEvent event) {
    }
}
"#,
    );

    let store = ws.scan();
    let rows = query_rows(
        &store,
        "MATCH (pub)-[:PUBLISHES_TO]->(topic:Topic)<-[:SUBSCRIBES_TO]-(sub) \
         RETURN pub.name, topic.name, topic.broker_type, sub.name",
    );
    assert!(
        rows.iter()
            .any(|r| r[1] == "OrderCreatedEvent" && r[2].eq_ignore_ascii_case("spring")),
        "Spring Events pipeline should trace OrderCreatedEvent with broker 'spring' from publisher to @EventListener subscriber, got: {rows:?}"
    );
}

// ============================================================================
// 2. GrpcCommunicationDetectionTests (4 tests)
// ============================================================================

#[test]
fn test_csharp_grpc_server_detects_endpoint_and_ignores_extensions() {
    let ws1 = TempWorkspace::new("grpc_srv");
    ws1.write("Basket.API.csproj", r#"<Project Sdk="Microsoft.NET.Sdk.Web"></Project>"#);
    ws1.write(
        "BasketService.cs",
        r#"
using System.Threading.Tasks;
using Grpc.Core;

namespace eShop.Basket.API.Grpc;

public class BasketService : Basket.BasketBase
{
    public override async Task<CustomerBasketResponse> GetBasket(GetBasketRequest request, ServerCallContext context)
    {
        return new CustomerBasketResponse();
    }

    public override async Task<CustomerBasketResponse> UpdateBasket(UpdateBasketRequest request, ServerCallContext context)
    {
        return new CustomerBasketResponse();
    }
}
"#,
    );
    let store1 = ws1.scan();
    let eps = query_rows(
        &store1,
        "MATCH (e:Endpoint) RETURN e.name, e.route, e.protocol",
    );
    assert_eq!(eps.len(), 2, "Expected 2 gRPC endpoints, got: {eps:?}");
    assert!(
        eps.iter().any(|r| r[0] == "RPC:/BasketService/GetBasket"
            && r[1] == "/BasketService/GetBasket"
            && r[2].eq_ignore_ascii_case("gRPC")),
        "missing GetBasket gRPC endpoint, got: {eps:?}"
    );
    assert!(
        eps.iter().any(|r| r[0] == "RPC:/BasketService/UpdateBasket"
            && r[1] == "/BasketService/UpdateBasket"
            && r[2].eq_ignore_ascii_case("gRPC")),
        "missing UpdateBasket gRPC endpoint, got: {eps:?}"
    );

    let ws2 = TempWorkspace::new("grpc_ext_ignore");
    ws2.write("Basket.API.csproj", r#"<Project Sdk="Microsoft.NET.Sdk.Web"></Project>"#);
    ws2.write(
        "ServerCallContextIdentityExtensions.cs",
        r#"
using Grpc.Core;

namespace eShop.Basket.API.Extensions;

internal static class ServerCallContextIdentityExtensions
{
    public static string? GetUserIdentity(this ServerCallContext context) => "test-user";
    public static string? GetUserName(this ServerCallContext context) => "test-name";
}
"#,
    );
    let store2 = ws2.scan();
    let ext_eps = query_rows(&store2, "MATCH (e:Endpoint) RETURN e.name");
    assert!(
        ext_eps.is_empty(),
        "Extension methods on ServerCallContext must not be treated as gRPC endpoints, got: {ext_eps:?}"
    );
}

#[test]
fn test_csharp_grpc_client_detects_invocations() {
    let ws1 = TempWorkspace::new("grpc_client_di");
    ws1.write("WebApp.csproj", r#"<Project Sdk="Microsoft.NET.Sdk.Web"></Project>"#);
    ws1.write(
        "BasketService.cs",
        r#"
using eShop.Basket.API.Grpc;
using GrpcBasketClient = eShop.Basket.API.Grpc.Basket.BasketClient;

namespace eShop.WebApp.Services;

public class BasketService(GrpcBasketClient basketClient)
{
    public async Task GetBasketAsync()
    {
        await basketClient.GetBasketAsync(new());
        await basketClient.DeleteBasketAsync(new DeleteBasketRequest());
        await basketClient.UpdateBasketAsync(new UpdateBasketRequest());
    }
}
"#,
    );
    let store1 = ws1.scan();
    let ext1 = query_rows(
        &store1,
        "MATCH (e:ExternalService) RETURN e.protocol, e.service_name, e.target",
    );
    assert!(!ext1.is_empty(), "Expected gRPC client ExternalService nodes");
    for method in ["/GetBasket", "/DeleteBasket", "/UpdateBasket"] {
        assert!(
            ext1.iter().any(|r| r[0].eq_ignore_ascii_case("grpc")
                && r[1].eq_ignore_ascii_case("basket")
                && r[2].contains(method)),
            "Expected grpc basket {method} in {ext1:?}"
        );
    }

    let ws2 = TempWorkspace::new("grpc_client_factory");
    ws2.write("ClientApp.csproj", r#"<Project Sdk="Microsoft.NET.Sdk"></Project>"#);
    ws2.write(
        "BasketService.cs",
        r#"
using eShop.ClientApp.BasketGrpcClient;
using Grpc.Core;
using Grpc.Net.Client;

namespace eShop.ClientApp.Services.Basket;

public class BasketService
{
    private BasketGrpcClient.Basket.BasketClient _basketClient;

    private BasketGrpcClient.Basket.BasketClient GetBasketClient() => _basketClient;

    public async Task GetBasketAsync()
    {
        await GetBasketClient().GetBasketAsync(new GetBasketRequest());
        await GetBasketClient().UpdateBasketAsync(new UpdateBasketRequest());
        await GetBasketClient().DeleteBasketAsync(new DeleteBasketRequest());
    }
}
"#,
    );
    let store2 = ws2.scan();
    let ext2 = query_rows(
        &store2,
        "MATCH (e:ExternalService) RETURN e.protocol, e.service_name, e.target",
    );
    assert!(!ext2.is_empty(), "Expected factory gRPC ExternalService nodes");
    for method in ["/GetBasket", "/UpdateBasket", "/DeleteBasket"] {
        assert!(
            ext2.iter().any(|r| r[0].eq_ignore_ascii_case("grpc")
                && r[1].eq_ignore_ascii_case("basket")
                && r[2].contains(method)),
            "Expected factory grpc basket {method} in {ext2:?}"
        );
    }
}

#[test]
fn test_csharp_grpc_late_binding_resolves_calls_endpoint_and_service_call() {
    let ws = TempWorkspace::new("grpc_lb");
    ws.write("Basket.API/Basket.API.csproj", r#"<Project Sdk="Microsoft.NET.Sdk.Web"></Project>"#);
    ws.write(
        "Basket.API/BasketService.cs",
        r#"
using System.Threading.Tasks;
using Grpc.Core;

namespace eShop.Basket.API.Grpc;

public class BasketService : Basket.BasketBase
{
    public override async Task<CustomerBasketResponse> GetBasket(GetBasketRequest request, ServerCallContext context)
    {
        return new CustomerBasketResponse();
    }
}
"#,
    );
    ws.write("WebApp/WebApp.csproj", r#"<Project Sdk="Microsoft.NET.Sdk.Web"></Project>"#);
    ws.write(
        "WebApp/BasketService.cs",
        r#"
using eShop.Basket.API.Grpc;
using GrpcBasketClient = eShop.Basket.API.Grpc.Basket.BasketClient;

namespace eShop.WebApp.Services;

public class BasketService(GrpcBasketClient basketClient)
{
    public async Task<CustomerBasketResponse> GetBasketAsync()
    {
        return await basketClient.GetBasketAsync(new());
    }
}
"#,
    );
    let store = ws.scan();
    let rows = query_rows(
        &store,
        "MATCH (s)-[:CALLS_ENDPOINT]->(ep:Endpoint) RETURN s.name, ep.route",
    );
    assert!(
        rows.iter().any(|r| r[1] == "/BasketService/GetBasket"),
        "grpc://basket/GetBasket must late-bind to /BasketService/GetBasket, got: {rows:?}"
    );
}

#[test]
fn test_csharp_parser_classifies_maui_and_conditional_output_type() {
    let ws = TempWorkspace::new("maui_csproj");
    ws.write(
        "src/ClientApp/ClientApp.csproj",
        r#"<Project Sdk="Microsoft.NET.Sdk">
  <PropertyGroup>
    <TargetFrameworks>net10.0-android;net10.0-ios;net10.0</TargetFrameworks>
    <OutputType Condition="'$(TargetFramework)' != 'net10.0'">Exe</OutputType>
    <UseMaui>true</UseMaui>
    <SingleProject>true</SingleProject>
  </PropertyGroup>
</Project>"#,
    );
    ws.write("src/ClientApp/MainPage.cs", "public class MainPage {}\n");

    let store = ws.scan();
    let rows = query_rows(
        &store,
        "MATCH (p:Project {name: 'ClientApp'}) RETURN p.role, p.is_library",
    );
    assert_eq!(rows.len(), 1, "Expected ClientApp project, got: {rows:?}");
    let role = &rows[0][0];
    let is_lib = &rows[0][1];
    assert!(
        role.eq_ignore_ascii_case("FrontendApp") || role.eq_ignore_ascii_case("App"),
        "MAUI project with conditional OutputType=Exe must classify as FrontendApp/App, got role={role}"
    );
    assert_ne!(is_lib, "true", "MAUI app must not be a library");
}

// ============================================================================
// 3. PayloadAndProtocolExtractionTests (6 tests)
// ============================================================================

#[test]
fn test_csharp_aspnetcore_payload_and_protocol_extraction() {
    let ws = TempWorkspace::new("payload_aspnetcore");
    ws.write(
        "Services/RideService/RideService.csproj",
        r#"<Project Sdk="Microsoft.NET.Sdk.Web"/>"#,
    );
    ws.write(
        "Services/RideService/RideController.cs",
        r#"
using Microsoft.AspNetCore.Mvc;
using System.Threading.Tasks;

namespace Lightning.Services.Ride;

public record StartRideRequest(string UserId, string PickupLocation);
public record RideDto(string RideId, string Status);

[ApiController]
[Route("api/[controller]")]
public class RideController : ControllerBase
{
    [HttpPost("start")]
    public async Task<ActionResult<RideDto>> StartRide([FromBody] StartRideRequest request)
    {
        return Ok(new RideDto("123", "Started"));
    }
}
"#,
    );

    let store = ws.scan();
    let rows = query_rows(
        &store,
        "MATCH (ep:Endpoint) RETURN ep.name, ep.http_method, ep.protocol, ep.request_type, ep.response_type",
    );
    assert!(
        rows.iter().any(|r| r[1] == "POST"
            && r[2] == "REST"
            && r[3].contains("StartRideRequest")
            && r[4].contains("RideDto")),
        "Expected POST REST endpoint with StartRideRequest & RideDto payload types, got: {rows:?}"
    );
}

#[test]
fn test_csharp_hotchocolate_graphql_extraction() {
    let ws = TempWorkspace::new("payload_hotchocolate");
    ws.write(
        "Gateways/GraphQlGateway/GraphQlGateway.csproj",
        r#"<Project Sdk="Microsoft.NET.Sdk"/>"#,
    );
    ws.write(
        "Gateways/GraphQlGateway/RideMutations.cs",
        r#"
using HotChocolate;
using HotChocolate.Types;
using System.Threading.Tasks;

namespace Lightning.Gateways.GraphQL;

public record StartRideInput(string UserId, string Pickup);
public record RidePayload(string RideId, string Status);

[ExtendObjectType("Mutation")]
public class RideMutations
{
    [Mutation]
    public async Task<RidePayload> StartRideAsync(StartRideInput input)
    {
        return new RidePayload("123", "Started");
    }
}
"#,
    );

    let store = ws.scan();
    let rows = query_rows(
        &store,
        "MATCH (ep:Endpoint) RETURN ep.name, ep.protocol, ep.operation_type, ep.request_type, ep.response_type",
    );
    assert!(
        rows.iter().any(|r| r[1].eq_ignore_ascii_case("GraphQL")
            && r[2].eq_ignore_ascii_case("Mutation")
            && r[3].contains("StartRideInput")
            && r[4].contains("RidePayload")),
        "Expected HotChocolate GraphQL Mutation endpoint with StartRideInput & RidePayload, got: {rows:?}"
    );
}

#[test]
fn test_csharp_grpc_extraction() {
    let ws = TempWorkspace::new("payload_grpc");
    ws.write(
        "Services/OrderGrpc/OrderGrpc.csproj",
        r#"<Project Sdk="Microsoft.NET.Sdk"/>"#,
    );
    ws.write(
        "Services/OrderGrpc/OrderGrpcService.cs",
        r#"
using Grpc.Core;
using System.Threading.Tasks;

namespace Lightning.Services.Order;

public class CreateOrderRequest { public string ItemId { get; set; } }
public class OrderResponse { public string OrderId { get; set; } }

public class OrderGrpcService : OrderServiceBase
{
    public override async Task<OrderResponse> CreateOrder(CreateOrderRequest request, ServerCallContext context)
    {
        return new OrderResponse { OrderId = "order-1" };
    }
}
"#,
    );

    let store = ws.scan();
    let rows = query_rows(
        &store,
        "MATCH (ep:Endpoint) RETURN ep.name, ep.protocol, ep.operation_type, ep.request_type, ep.response_type",
    );
    assert!(
        rows.iter().any(|r| r[1].eq_ignore_ascii_case("gRPC")
            && r[2].eq_ignore_ascii_case("Unary")
            && r[3].contains("CreateOrderRequest")
            && r[4].contains("OrderResponse")),
        "Expected gRPC Unary endpoint with CreateOrderRequest & OrderResponse, got: {rows:?}"
    );
}

#[test]
fn test_java_spring_payload_and_graphql_extraction() {
    let ws = TempWorkspace::new("payload_java");
    ws.write(
        "RideServiceJava/pom.xml",
        "<project><modelVersion>4.0.0</modelVersion><artifactId>ride-service</artifactId></project>",
    );
    ws.write(
        "RideServiceJava/RideController.java",
        r#"
package com.lightning.ride;
import org.springframework.web.bind.annotation.*;
import org.springframework.http.ResponseEntity;

@RestController
@RequestMapping("/api/rides")
public class RideController {
    @PostMapping("/start")
    public ResponseEntity<RideDto> startRide(@RequestBody StartRideRequest request) {
        return ResponseEntity.ok(new RideDto());
    }
}
"#,
    );
    ws.write(
        "RideServiceJava/RideGraphQlController.java",
        r#"
package com.lightning.ride;
import org.springframework.graphql.data.method.annotation.*;

@Controller
public class RideGraphQlController {
    @MutationMapping
    public RideDto startRideMutation(@Argument StartRideRequest request) {
        return new RideDto();
    }
}
"#,
    );

    let store = ws.scan();
    let rows = query_rows(
        &store,
        "MATCH (ep:Endpoint) RETURN ep.name, ep.protocol, ep.request_type, ep.response_type",
    );
    assert!(
        rows.iter().any(|r| r[1].eq_ignore_ascii_case("REST")
            && r[2].contains("StartRideRequest")
            && r[3].contains("RideDto")),
        "Expected Java REST endpoint with StartRideRequest & RideDto, got: {rows:?}"
    );
    assert!(
        rows.iter().any(|r| r[1].eq_ignore_ascii_case("GraphQL")
            && r[2].contains("StartRideRequest")
            && r[3].contains("RideDto")),
        "Expected Java GraphQL endpoint with StartRideRequest & RideDto, got: {rows:?}"
    );
}

#[test]
fn test_typescript_nestjs_payload_graphql_and_grpc_extraction() {
    let ws = TempWorkspace::new("payload_ts_nest");
    ws.write("NestGateway/package.json", r#"{"name":"nest-gateway"}"#);
    ws.write(
        "NestGateway/rides.controller.ts",
        r#"
import { Controller, Post, Body } from '@nestjs/common';
import { Resolver, Mutation } from '@nestjs/graphql';
import { GrpcMethod } from '@nestjs/microservices';

class StartRideDto { userId: string; }
class RideResultDto { rideId: string; }

@Controller('rides')
export class RidesController {
    @Post('start')
    async startRide(@Body() dto: StartRideDto): Promise<RideResultDto> {
        return { rideId: '123' };
    }
}

@Resolver('Ride')
export class RidesResolver {
    @Mutation()
    async createRide(@Body() dto: StartRideDto): Promise<RideResultDto> {
        return { rideId: '123' };
    }
}

export class RidesGrpcService {
    @GrpcMethod('RidesService', 'StartRide')
    startRide(dto: StartRideDto): RideResultDto {
        return { rideId: '123' };
    }
}
"#,
    );

    let store = ws.scan();
    let rows = query_rows(
        &store,
        "MATCH (ep:Endpoint) RETURN ep.name, ep.protocol, ep.request_type, ep.response_type ORDER BY ep.protocol",
    );
    assert!(rows.iter().any(|r| r[1].eq_ignore_ascii_case("REST")), "got: {rows:?}");
    assert!(rows.iter().any(|r| r[1].eq_ignore_ascii_case("GraphQL")), "got: {rows:?}");
    assert!(rows.iter().any(|r| r[1].eq_ignore_ascii_case("gRPC")), "got: {rows:?}");
    assert!(rows.iter().any(|r| r[2].contains("StartRideDto")), "got: {rows:?}");
    assert!(rows.iter().any(|r| r[3].contains("RideResultDto")), "got: {rows:?}");
}

#[test]
fn test_csharp_aspnetcore_minimal_api_fluent_route_extraction() {
    let ws = TempWorkspace::new("minimal_api_fluent");
    ws.write(
        "Services/DirectiveService/DirectiveService.csproj",
        r#"<Project Sdk="Microsoft.NET.Sdk.Web"/>"#,
    );
    ws.write(
        "Services/DirectiveService/DirectivesEndpoints.cs",
        r#"
using Microsoft.AspNetCore.Builder;
using Microsoft.AspNetCore.Routing;
using Microsoft.AspNetCore.Http;

namespace Directives;

public static class DirectivesEndpoints
{
    public static void MapDirectives(this IEndpointRouteBuilder app)
    {
        var group = app.MapGroup("/directives").WithTags("Directives").RequireAuthorization();
        group.MapGet(string.Empty, DirectivesHandlers.GetAll);
        group.MapPost("/create", DirectivesHandlers.Create);
    }
}

public static class DirectivesHandlers
{
    public static IResult GetAll() => Results.Ok();
    public static IResult Create() => Results.Ok();
}
"#,
    );

    let store = ws.scan();
    let routes = query_rows(&store, "MATCH (ep:Endpoint) RETURN ep.name, ep.route ORDER BY ep.route");
    assert!(
        routes.iter().any(|r| r[1] == "/directives"),
        "Expected /directives endpoint from MapGroup + MapGet(string.Empty), got: {routes:?}"
    );
    assert!(
        routes.iter().any(|r| r[1] == "/directives/create"),
        "Expected /directives/create endpoint from MapGroup + MapPost, got: {routes:?}"
    );

    let triggers = query_rows(
        &store,
        "MATCH (ep:Endpoint)-[:TRIGGERS]->(fn:Function) RETURN ep.name, fn.name",
    );
    assert!(
        triggers.iter().any(|r| r[1].ends_with("GetAll")),
        "Expected TRIGGERS edge to GetAll, got: {triggers:?}"
    );
}
