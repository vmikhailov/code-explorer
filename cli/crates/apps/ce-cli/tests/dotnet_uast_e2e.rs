//! End-to-end integration tests for the `.NET` UAST-only pipeline:
//! `ce-parser-dotnet` / `ce-parser-common` -> `(UastArena, NodeId)` -> `ce-semantics`.

use ce_ontology::{NodeKind, RelationshipKind};
use ce_parser_common::CommonPlatform;
use ce_parser_dotnet::DotnetPlatform;
use ce_parser_sdk::{ParseContext as SdkParseContext, ParserRegistry as SdkParserRegistry};
use ce_semantics::dotnet::{
    DotnetSemantics, configs::apply_dotnet_config_uast, csharp_extension_registry,
};
use ce_semantics::{
    ManifestInput, ParsedFile, SemanticFileContext, SemanticsRegistry, find_deepest_owner,
    parse_file_via_uast, resolve_projects_from_uast,
};
use serde_json::Value;

fn build_dotnet_registries() -> (SdkParserRegistry, SemanticsRegistry) {
    let mut sdk = SdkParserRegistry::new();
    sdk.register_platform(&CommonPlatform);
    sdk.register_platform(&DotnetPlatform);

    let mut semantics = SemanticsRegistry::new();
    semantics.register_platform(&DotnetSemantics);

    (sdk, semantics)
}

fn parse_dotnet(path: &str, source: &str) -> ParsedFile {
    let (sdk, semantics) = build_dotnet_registries();
    let parser = sdk
        .get_for_path(path)
        .unwrap_or_else(|| panic!("no .NET parser registered for {path}"));
    let sem = semantics.get_or_default(parser.id());
    let ctx = SdkParseContext::new(path, source).with_registry(&sdk);
    let mut sem_ctx = SemanticFileContext::new(path, source);
    sem_ctx.is_test_file = parser.is_test_file(path);
    parse_file_via_uast(parser.as_ref(), sem.as_ref(), &ctx, &sem_ctx)
        .unwrap_or_else(|e| panic!("failed to parse {path}: {e}"))
}

fn parse_dotnet_with_project(path: &str, source: &str, proj_id: &str, proj_name: &str) -> ParsedFile {
    let (sdk, semantics) = build_dotnet_registries();
    let parser = sdk
        .get_for_path(path)
        .unwrap_or_else(|| panic!("no .NET parser registered for {path}"));
    let sem = semantics.get_or_default(parser.id());
    let ctx = SdkParseContext::new(path, source)
        .with_project_name(proj_name)
        .with_registry(&sdk);
    let mut sem_ctx = SemanticFileContext::new(path, source);
    sem_ctx.project_id = Some(proj_id);
    sem_ctx.project_name = Some(proj_name);
    sem_ctx.is_test_file = parser.is_test_file(path);
    parse_file_via_uast(parser.as_ref(), sem.as_ref(), &ctx, &sem_ctx)
        .unwrap_or_else(|e| panic!("failed to parse {path}: {e}"))
}

const SAMPLE_CS: &str = r#"
using System;
using System.Threading.Tasks;
using Microsoft.AspNetCore.Mvc;
using Microsoft.EntityFrameworkCore;

namespace Acme.Orders.Api;

public record OrderCreatedEvent(Guid OrderId, decimal Total);

public interface IOrderService
{
    Task<Order> GetAsync(int id);
}

public class OrdersDbContext : DbContext
{
    public DbSet<Order> Orders { get; set; }
}

[ApiController]
[Route("api/[controller]")]
public class OrdersController : ControllerBase, IOrderService
{
    private readonly OrdersDbContext _db;

    public OrdersController(OrdersDbContext db)
    {
        _db = db;
    }

    [HttpGet("{id}")]
    public async Task<Order> GetAsync(int id)
    {
        if (id <= 0 || id > 9999)
        {
            return null;
        }
        try
        {
            const int maxRetries = 3;
            var sql = "SELECT * FROM Orders WHERE Id = @id";
            return await _db.Orders.FirstOrDefaultAsync();
        }
        catch (Exception)
        {
        }
    }

    [HttpPost]
    public async Task CreateAsync(Order order)
    {
        _db.Orders.Add(order);
        await _bus.PublishAsync(new OrderCreatedEvent(order.Id, 42));
    }
}
"#;

#[test]
fn extracts_csharp_types_methods_endpoints_ef_sql_and_sig_metrics() {
    let parsed = parse_dotnet_with_project("src/OrdersController.cs", SAMPLE_CS, "ws:p:orders:", "OrdersApi");

    let file_node = parsed
        .nodes
        .iter()
        .find(|n| n.kind == NodeKind::File)
        .expect("File node");
    assert_eq!(
        file_node.prop("namespace"),
        Some(&Value::from("Acme.Orders.Api"))
    );
    assert_eq!(file_node.prop("is_test"), Some(&Value::Bool(false)));
    assert!(
        !parsed.nodes.iter().any(|n| n.kind == NodeKind::Package),
        "C# namespace declarations must NOT be emitted as NodeKind::Package"
    );

    assert!(parsed
        .nodes
        .iter()
        .any(|n| n.kind == NodeKind::Type && n.name == "OrdersController"));
    assert!(parsed
        .nodes
        .iter()
        .any(|n| n.kind == NodeKind::Type && n.name == "IOrderService"));
    assert!(parsed
        .nodes
        .iter()
        .any(|n| n.kind == NodeKind::Type && n.name == "OrderCreatedEvent"));

    let get_fn = parsed
        .nodes
        .iter()
        .find(|n| {
            n.kind == NodeKind::Function
                && n.name == "GetAsync"
                && n.prop("is_async") == Some(&Value::Bool(true))
        })
        .expect("GetAsync method");
    assert_eq!(get_fn.prop("visibility"), Some(&Value::from("public")));
    assert_eq!(get_fn.prop("is_async"), Some(&Value::Bool(true)));
    assert_eq!(get_fn.prop("is_static"), Some(&Value::Bool(false)));
    assert_eq!(get_fn.prop("has_empty_catch"), Some(&Value::Bool(true)));
    assert_eq!(get_fn.prop("parameter_count"), Some(&Value::from(1)));
    assert_eq!(
        get_fn.prop("namespace"),
        Some(&Value::from("Acme.Orders.Api"))
    );
    assert_eq!(get_fn.prop("magic_number_count"), Some(&Value::from(1)));
    let cc = get_fn
        .prop("cyclomatic_complexity")
        .and_then(|v| v.as_u64())
        .unwrap_or(0);
    assert!(cc >= 4, "expected cyclomatic_complexity >= 4, got {cc}");

    assert!(parsed
        .nodes
        .iter()
        .any(|n| n.kind == NodeKind::Endpoint && n.name == "GET:/api/Orders/{id}"));
    assert!(parsed
        .nodes
        .iter()
        .any(|n| n.kind == NodeKind::Endpoint && n.name == "POST:/api/Orders"));
    assert!(parsed
        .edges
        .iter()
        .any(|e| e.kind == RelationshipKind::Exposes));

    assert!(parsed
        .nodes
        .iter()
        .any(|n| n.kind == NodeKind::Table && n.name == "Order"));
    assert!(parsed
        .nodes
        .iter()
        .any(|n| n.kind == NodeKind::Table && n.name == "Orders"));
    assert!(parsed.nodes.iter().any(|n| n.kind == NodeKind::Query));
    assert!(parsed
        .edges
        .iter()
        .any(|e| e.kind == RelationshipKind::ReadsFrom));
    assert!(parsed
        .edges
        .iter()
        .any(|e| e.kind == RelationshipKind::WritesTo));

    assert!(parsed
        .unresolved_refs
        .iter()
        .any(|r| r.kind == RelationshipKind::DependsOn
            && r.target_name == "Microsoft.AspNetCore.Mvc"));
    assert!(parsed
        .unresolved_refs
        .iter()
        .any(|r| r.kind == RelationshipKind::InheritsFrom && r.target_name == "ControllerBase"));
    assert!(parsed
        .unresolved_refs
        .iter()
        .any(|r| r.kind == RelationshipKind::Implements && r.target_name == "IOrderService"));
    assert!(parsed
        .unresolved_refs
        .iter()
        .any(|r| r.kind == RelationshipKind::Calls && r.target_name == "FirstOrDefaultAsync"));
    assert!(parsed
        .unresolved_refs
        .iter()
        .any(|r| r.kind == RelationshipKind::Publishes && r.target_name == "PublishAsync"));
}

#[test]
fn extracts_minimal_api_endpoints_from_top_level_statements() {
    let src = r#"
var app = WebApplication.CreateBuilder(args).Build();
app.MapGet("/health", () => "ok");
app.MapPost("/api/items", CreateItem);
app.Run();
"#;
    let parsed = parse_dotnet_with_project("Program.cs", src, "ws:p:web:", "Web");
    assert!(parsed
        .nodes
        .iter()
        .any(|n| n.kind == NodeKind::Endpoint && n.name == "GET:/health"));
    assert!(parsed
        .nodes
        .iter()
        .any(|n| n.kind == NodeKind::Endpoint && n.name == "POST:/api/items"));
}

#[test]
fn parses_realistic_csharp_parser_service_file() {
    let source = r#"
namespace CodeExplorer.Parsers.CSharp;

public sealed class CSharpFileParser : IParser
{
    public bool CanParse(string filePath) => filePath.EndsWith(".cs");
    public void EnrichFileSignals(string content) => Validate(content);
    private static void Validate(string content) { }
}
"#;
    let parsed = parse_dotnet("src/Parsers/CSharpFileParser.cs", source);

    assert!(parsed
        .nodes
        .iter()
        .any(|n| n.kind == NodeKind::Type && n.name == "CSharpFileParser"));
    assert!(parsed
        .nodes
        .iter()
        .any(|n| n.kind == NodeKind::Function && n.name == "EnrichFileSignals"));
    assert!(parsed
        .nodes
        .iter()
        .any(|n| n.kind == NodeKind::Function && n.name == "CanParse"));
    assert!(parsed.edges.len() >= 4);
}

#[test]
fn extracts_parameters_scopes_and_call_literals() {
    let src = r#"
namespace Acme.Core;

public class Worker
{
    public void Process(string tenantId, int retries)
    {
        for (int i = 0; i < retries; i++)
        {
            if (i > 0)
            {
                Console.WriteLine("retrying");
                var key = tenantId.Replace("-", "_");
                Dispatch("order-sync", 42);
            }
        }

        try
        {
            _bus.Publish(tenantId);
            DoWork();
        }
        catch (InvalidOperationException)
        {
        }
        catch (TimeoutException)
        {
            // ignored: transient timeout
        }

        switch (retries)
        {
            default:
                break;
        }
    }
}
"#;
    let parsed = parse_dotnet("src/Worker.cs", src);

    assert!(parsed
        .fn_params
        .iter()
        .any(|p| p.name == "tenantId" && p.data_type == "string" && p.index == 0));
    assert!(parsed
        .call_slices
        .iter()
        .any(|s| s.callee == "_bus.Publish" && s.arg_index == 0));

    let scopes: Vec<_> = parsed
        .nodes
        .iter()
        .filter(|n| n.kind == NodeKind::Scope)
        .collect();
    assert!(scopes.iter().any(|s| s.prop("kind") == Some(&Value::from("loop"))));
    assert!(scopes.iter().any(|s| s.prop("kind") == Some(&Value::from("branch"))));
    assert!(scopes.iter().any(|s| s.prop("kind") == Some(&Value::from("try"))));
    assert!(scopes.iter().any(|s| s.name == "switch"));

    let catches: Vec<_> = scopes
        .iter()
        .filter(|s| s.prop("kind") == Some(&Value::from("catch")))
        .collect();
    assert_eq!(catches.len(), 2);

    let silent_catch = catches
        .iter()
        .find(|c| c.prop("exception_type") == Some(&Value::from("InvalidOperationException")))
        .expect("InvalidOperationException catch");
    assert_eq!(silent_catch.prop("is_empty"), Some(&Value::Bool(true)));
    assert_eq!(silent_catch.prop("has_comment"), Some(&Value::Bool(false)));
    assert_eq!(silent_catch.prop("scope_kind"), Some(&Value::from("catch")));

    let commented_catch = catches
        .iter()
        .find(|c| c.prop("exception_type") == Some(&Value::from("TimeoutException")))
        .expect("TimeoutException catch");
    assert_eq!(commented_catch.prop("is_empty"), Some(&Value::Bool(true)));
    assert_eq!(commented_catch.prop("has_comment"), Some(&Value::Bool(true)));

    let lits: Vec<_> = parsed
        .nodes
        .iter()
        .filter(|n| n.kind == NodeKind::CallLiteral)
        .collect();
    let biz_lit = lits
        .iter()
        .find(|l| l.prop("value") == Some(&Value::from("order-sync")))
        .expect("order-sync business literal");
    assert_eq!(biz_lit.prop("role"), Some(&Value::from("Business")));
    assert_eq!(biz_lit.prop("callee"), Some(&Value::from("Dispatch")));
    assert!(parsed
        .edges
        .iter()
        .any(|e| e.kind == RelationshipKind::PassesLiteral && e.to_id == biz_lit.id));

    let log_lit = lits
        .iter()
        .find(|l| l.prop("value") == Some(&Value::from("retrying")))
        .expect("retrying logging literal");
    assert_eq!(log_lit.prop("role"), Some(&Value::from("Logging")));

    let fmt_lit = lits
        .iter()
        .find(|l| l.prop("value") == Some(&Value::from("_")))
        .expect("formatting literal");
    assert_eq!(fmt_lit.prop("role"), Some(&Value::from("Formatting")));

    assert!(!lits.iter().any(|l| l.prop("value") == Some(&Value::from("42"))));
}

#[test]
fn sets_is_test_from_path_and_attributes() {
    let src = r#"
namespace Acme.Tests;

public class OrderTests
{
    [Fact]
    public void Should_Work()
    {
        var sql = "SELECT * FROM FakeTestTable";
    }
}
"#;

    let parsed = parse_dotnet("cli/tests/Acme.Tests/OrderTests.cs", src);
    let file_node = parsed.nodes.iter().find(|n| n.kind == NodeKind::File).unwrap();
    let type_node = parsed.nodes.iter().find(|n| n.kind == NodeKind::Type).unwrap();
    let fn_node = parsed.nodes.iter().find(|n| n.kind == NodeKind::Function).unwrap();
    assert_eq!(file_node.prop("is_test"), Some(&Value::Bool(true)));
    assert_eq!(type_node.prop("is_test"), Some(&Value::Bool(true)));
    assert_eq!(fn_node.prop("is_test"), Some(&Value::Bool(true)));
    assert!(
        !parsed.nodes.iter().any(|n| n.kind == NodeKind::Table),
        "test files must not pollute Table nodes"
    );

    let parsed_src = parse_dotnet("src/InlineHelper.cs", src);
    let file_src = parsed_src.nodes.iter().find(|n| n.kind == NodeKind::File).unwrap();
    let fn_src = parsed_src.nodes.iter().find(|n| n.kind == NodeKind::Function).unwrap();
    assert_eq!(file_src.prop("is_test"), Some(&Value::Bool(false)));
    assert_eq!(fn_src.prop("is_test"), Some(&Value::Bool(true)));
}

#[test]
fn tightens_table_extraction_against_false_positives() {
    let src = r#"
namespace Acme.Service;

public class GraphProcessor
{
    public void Run()
    {
        graph.Nodes.Add(node);
        result.Errors.Remove(err);
        cache.Items.FirstOrDefault();

        var msg = "Failed to UPDATE the cache FROM memory";
        var cypher = "MATCH (n:Function)-[:CALLS]->(m) RETURN n.name";
        var locked = "SELECT id FROM invoices FOR UPDATE SKIP LOCKED FETCH NEXT ROWS ONLY";
        var ddl = "CREATE TABLE IF NOT EXISTS audit_log (id INTEGER PRIMARY KEY)";
    }
}
"#;
    let parsed = parse_dotnet("src/GraphProcessor.cs", src);
    let table_names: Vec<&str> = parsed
        .nodes
        .iter()
        .filter(|n| n.kind == NodeKind::Table)
        .map(|n| n.name.as_str())
        .collect();

    assert!(table_names.contains(&"invoices"), "expected invoices in {table_names:?}");
    assert!(table_names.contains(&"audit_log"), "expected audit_log in {table_names:?}");
    assert!(!table_names.contains(&"Nodes"), "unexpected Nodes in {table_names:?}");
    assert!(!table_names.contains(&"Errors"), "unexpected Errors in {table_names:?}");
    assert!(!table_names.contains(&"Items"), "unexpected Items in {table_names:?}");
    assert!(!table_names.contains(&"SKIP"), "unexpected SKIP in {table_names:?}");
    assert!(!table_names.contains(&"LOCKED"), "unexpected LOCKED in {table_names:?}");
    assert!(!table_names.contains(&"FETCH"), "unexpected FETCH in {table_names:?}");
    assert!(!table_names.contains(&"the"), "unexpected 'the' in {table_names:?}");
}

#[test]
fn extracts_masstransit_and_mediatr_messaging_and_handlers() {
    let src = r#"
using System.Threading.Tasks;
using MassTransit;
using MediatR;

namespace Acme.Messaging;

public record OrderPlacedEvent(int OrderId);
public record CreateInvoiceCommand(int OrderId);

public class OrderPlacedConsumer : IConsumer<OrderPlacedEvent>
{
    private readonly IBus _bus;
    private readonly IMediator _mediator;

    public OrderPlacedConsumer(IBus bus, IMediator mediator)
    {
        _bus = bus;
        _mediator = mediator;
    }

    public async Task Consume(ConsumeContext<OrderPlacedEvent> context)
    {
        await _bus.PublishAsync("order-fulfilled");
        await _mediator.Send("create-invoice");
    }
}

public class CreateInvoiceHandler : IRequestHandler<CreateInvoiceCommand>
{
    public Task Handle(CreateInvoiceCommand request) => Task.CompletedTask;
}
"#;
    let parsed = parse_dotnet("src/OrderPlacedConsumer.cs", src);

    assert!(parsed
        .nodes
        .iter()
        .any(|n| n.kind == NodeKind::Topic && n.name == "OrderPlacedEvent"));
    // MediatR is an in-process mediator (SIG-RS-B-009) and emits `Message`, not broker `Topic`.
    assert!(parsed
        .nodes
        .iter()
        .any(|n| n.kind == NodeKind::Message && n.name == "CreateInvoiceCommand"));
    assert!(parsed
        .nodes
        .iter()
        .any(|n| n.kind == NodeKind::Topic && n.name == "order-fulfilled"));
    assert!(parsed
        .nodes
        .iter()
        .any(|n| n.kind == NodeKind::Message && n.name == "create-invoice"));
    assert!(parsed
        .edges
        .iter()
        .any(|e| e.kind == RelationshipKind::Consumes));
    assert!(parsed
        .edges
        .iter()
        .any(|e| e.kind == RelationshipKind::Publishes));
}

#[test]
fn extracts_dapper_npgsql_and_redis_data_stores() {
    let src = r#"
using System.Threading.Tasks;
using Dapper;
using Npgsql;
using StackExchange.Redis;

namespace Acme.Data;

public class LedgerRepository
{
    private readonly NpgsqlConnection _pgConn;
    private readonly IDatabase _redisCache;

    public async Task SyncAsync(int id)
    {
        await _pgConn.QueryAsync("SELECT id, amount FROM ledger_entries WHERE id = @id");
        using var cmd = new NpgsqlCommand("INSERT INTO audit_events (id) VALUES (@id)", _pgConn);
        await cmd.ExecuteNonQueryAsync();
        await _redisCache.StringSetAsync("ledger:latest", "ok");
    }
}
"#;
    let parsed = parse_dotnet("src/LedgerRepository.cs", src);

    assert!(parsed
        .nodes
        .iter()
        .any(|n| n.kind == NodeKind::Database && n.name == "Dapper"));
    assert!(parsed
        .nodes
        .iter()
        .any(|n| n.kind == NodeKind::Database && n.name == "postgres"));
    assert!(parsed
        .nodes
        .iter()
        .any(|n| n.kind == NodeKind::Database && n.name == "redis"));
    assert!(parsed
        .nodes
        .iter()
        .any(|n| n.kind == NodeKind::Table && n.name == "ledger_entries"));
    assert!(parsed
        .nodes
        .iter()
        .any(|n| n.kind == NodeKind::Table && n.name == "audit_events"));
    assert!(parsed
        .edges
        .iter()
        .any(|e| e.kind == RelationshipKind::UsesDb));
    assert!(parsed
        .edges
        .iter()
        .any(|e| e.kind == RelationshipKind::QueriesDb));
}

#[test]
fn extracts_refit_httpclient_and_grpc_external_calls() {
    let src = r#"
using System.Net.Http;
using System.Threading.Tasks;
using Grpc.Net.Client;
using Refit;

namespace Acme.Clients;

public interface IPaymentsApi
{
    [Get("/v1/payments/{id}")]
    Task<string> GetPaymentAsync(string id);
}

public class GatewayClient
{
    private readonly HttpClient _httpClient;

    public async Task CallExternalAsync()
    {
        await _httpClient.GetAsync("https://billing.internal/api/status");
        var channel = GrpcChannel.ForAddress("https://inventory.internal:5001");
    }
}
"#;
    let parsed = parse_dotnet("src/GatewayClient.cs", src);

    assert!(parsed
        .nodes
        .iter()
        .any(|n| n.kind == NodeKind::ExternalService && n.name == "refit:/v1/payments/{id}"));
    assert!(parsed
        .nodes
        .iter()
        .any(|n| n.kind == NodeKind::ExternalService && n.name == "billing.internal"));
    assert!(parsed
        .nodes
        .iter()
        .any(|n| n.kind == NodeKind::ExternalService && n.name == "inventory.internal:5001"));
    assert!(parsed
        .edges
        .iter()
        .any(|e| e.kind == RelationshipKind::ServiceCall));
}

#[test]
fn extracts_hangfire_and_quartz_background_jobs() {
    let src = r#"
using System.Threading.Tasks;
using Hangfire;
using Quartz;

namespace Acme.Jobs;

public class NightlyReportJob : IJob
{
    private readonly IScheduler _scheduler;

    public async Task Execute(IJobExecutionContext context)
    {
        BackgroundJob.Enqueue("send-nightly-summary");
        await _scheduler.ScheduleJob("nightly-report-trigger");
    }
}
"#;
    let parsed = parse_dotnet("src/NightlyReportJob.cs", src);

    // Quartz.NET is a background job scheduler (`:Job` via `JobsPoliciesPass`), not a message broker,
    // so `IJob` subclasses and `ScheduleJob` must NOT pollute `:Topic`; Hangfire queue topics remain.
    assert!(!parsed
        .nodes
        .iter()
        .any(|n| n.kind == NodeKind::Topic && n.name == "NightlyReportJob"));
    assert!(parsed
        .nodes
        .iter()
        .any(|n| n.kind == NodeKind::Topic && n.name == "send-nightly-summary"));
    assert!(parsed
        .edges
        .iter()
        .any(|e| e.kind == RelationshipKind::Publishes));
    assert!(parsed
        .unresolved_refs
        .iter()
        .any(|r| r.kind == RelationshipKind::Implements && r.target_name == "IJob"));
}

#[test]
fn extracts_aws_and_azure_cloud_sdk_calls_and_functions() {
    let src = r#"
using System.Threading.Tasks;
using Amazon.S3;
using Amazon.SQS;
using Amazon.DynamoDBv2;
using Azure.Messaging.ServiceBus;
using Microsoft.Azure.Functions.Worker;

namespace Acme.Cloud;

public class CloudWorker
{
    private readonly IAmazonS3 _s3Client;
    private readonly IAmazonSQS _sqsClient;
    private readonly IAmazonDynamoDB _dynamoClient;
    private readonly ServiceBusClient _serviceBusClient;

    [Function("ProcessUploads")]
    public async Task RunAsync()
    {
        await _s3Client.PutObjectAsync("uploads-bucket");
        await _sqsClient.SendMessageAsync("upload-events-queue");
        await _dynamoClient.PutItemAsync("uploads-table");
        var sender = _serviceBusClient.CreateSender("orders-topic");
    }
}
"#;
    let parsed = parse_dotnet("src/CloudWorker.cs", src);

    assert!(parsed
        .nodes
        .iter()
        .any(|n| n.kind == NodeKind::Endpoint && n.name == "ALL:/azure-func/ProcessUploads"));
    assert!(parsed
        .nodes
        .iter()
        .any(|n| n.kind == NodeKind::Database && n.name == "aws:dynamodb"));
    assert!(parsed
        .nodes
        .iter()
        .any(|n| n.kind == NodeKind::Topic && n.name == "upload-events-queue"));
    assert!(parsed
        .nodes
        .iter()
        .any(|n| n.kind == NodeKind::Topic && n.name == "orders-topic"));
    assert!(parsed
        .nodes
        .iter()
        .any(|n| n.kind == NodeKind::CloudResource && n.name == "aws:s3"));
}

#[test]
fn csharp_extension_registry_covers_all_ported_libraries() {
    let reg = csharp_extension_registry();
    assert!(
        reg.len() >= 40,
        "expected >= 40 C# semantic extensions, got {}",
        reg.len()
    );
}

#[test]
fn parses_blazor_razor_page_inject_components_and_spliced_csharp_code_block() {
    let src = r#"
@page "/orders/{id}"
@using Acme.Services
@inject IOrderService OrderService

<OrderHeader Title="Orders" />
<OrderGrid Items="@_orders" />

@code {
    private async Task LoadOrdersAsync()
    {
        await OrderService.GetAllAsync();
    }
}
"#;
    let pf = parse_dotnet("Pages/Orders.razor", src);

    assert!(pf.nodes.iter().any(|n| n.kind == NodeKind::Type && n.name == "Orders"));
    assert!(pf.nodes.iter().any(|n| n.kind == NodeKind::Endpoint && n.name == "GET /orders/{id}"));
    assert!(pf.nodes.iter().any(|n| n.kind == NodeKind::Function && n.name == "LoadOrdersAsync"));
    assert!(pf
        .unresolved_refs
        .iter()
        .any(|r| r.kind == RelationshipKind::DependsOn && r.target_name == "Acme.Services"));
    assert!(pf
        .unresolved_refs
        .iter()
        .any(|r| r.kind == RelationshipKind::DependsOn && r.target_name == "IOrderService"));
    assert!(pf
        .unresolved_refs
        .iter()
        .any(|r| r.kind == RelationshipKind::Renders && r.target_name == "OrderHeader"));
    assert!(pf
        .unresolved_refs
        .iter()
        .any(|r| r.kind == RelationshipKind::Renders && r.target_name == "OrderGrid"));
}

#[test]
fn parses_xaml_class_datatype_controls_and_commands() {
    let src = r#"
<Window x:Class="Acme.Desktop.OrdersWindow"
        xmlns="https://github.com/avaloniaui"
        xmlns:x="http://schemas.microsoft.com/winfx/2006/xaml"
        xmlns:vm="clr-namespace:Acme.Desktop.ViewModels"
        xmlns:controls="clr-namespace:Acme.Desktop.Controls"
        x:DataType="vm:OrdersViewModel">
  <StackPanel>
    <controls:OrderCard />
    <Button Click="OnRefreshClick" Command="{Binding SaveOrderCommand}" />
  </StackPanel>
</Window>
"#;
    let pf = parse_dotnet("Views/OrdersWindow.axaml", src);

    assert!(pf.nodes.iter().any(|n| n.kind == NodeKind::Type && n.name == "OrdersWindow"));
    assert!(pf
        .unresolved_refs
        .iter()
        .any(|r| r.kind == RelationshipKind::DependsOn && r.target_name == "Acme.Desktop.OrdersWindow"));
    assert!(pf
        .unresolved_refs
        .iter()
        .any(|r| r.kind == RelationshipKind::DependsOn && r.target_name == "OrdersViewModel"));
    assert!(pf
        .unresolved_refs
        .iter()
        .any(|r| r.kind == RelationshipKind::DependsOn && r.target_name == "Acme.Desktop.ViewModels"));
    assert!(pf
        .unresolved_refs
        .iter()
        .any(|r| r.kind == RelationshipKind::Renders && r.target_name == "OrderCard"));
    assert!(pf
        .unresolved_refs
        .iter()
        .any(|r| r.kind == RelationshipKind::Calls && r.target_name == "OnRefreshClick"));
    assert!(pf
        .unresolved_refs
        .iter()
        .any(|r| r.kind == RelationshipKind::Calls && r.target_name == "SaveOrderCommand"));
}

#[test]
fn parses_fsharp_module_types_routes_and_entrypoint() {
    let src = r#"
module Acme.Orders

open System.Net.Http
open Giraffe

type OrderStatus =
    | Pending
    | Paid

type Order = { Id: string; Amount: decimal }

type OrderService() =
    interface IOrderService with
        member _.GetOrder id = id

let fetchRemote (client: HttpClient) =
    client.GetAsync("https://inventory.internal:5002/stock")

let webApp =
    choose [
        route "/api/orders" >=> text "ok"
    ]

[<EntryPoint>]
let main argv =
    0
"#;
    let pf = parse_dotnet("src/Orders.fs", src);

    assert!(pf.nodes.iter().any(|n| n.kind == NodeKind::Type && n.name == "OrderStatus"));
    assert!(pf.nodes.iter().any(|n| n.kind == NodeKind::Type && n.name == "Order"));
    assert!(pf.nodes.iter().any(|n| n.kind == NodeKind::Type && n.name == "OrderService"));
    assert!(pf.nodes.iter().any(|n| n.kind == NodeKind::Function && n.name == "fetchRemote"));
    assert!(pf.nodes.iter().any(|n| n.kind == NodeKind::EntryPoint && n.name == "main"));
    assert!(pf.nodes.iter().any(|n| n.kind == NodeKind::Endpoint && n.name == "ANY /api/orders"));
    assert!(pf.nodes.iter().any(|n| n.kind == NodeKind::ExternalService && n.name == "inventory.internal:5002"));
    assert!(pf
        .unresolved_refs
        .iter()
        .any(|r| r.kind == RelationshipKind::DependsOn && r.target_name == "System.Net.Http"));
}

#[test]
fn parses_vbnet_classes_inheritance_routes_and_http() {
    let src = r#"
Imports System.Net.Http

Namespace Acme.Legacy
    Public Class OrdersController
        Inherits ControllerBase
        Implements IOrderApi

        Public Property ApiUrl As String

        <HttpGet("/api/legacy/orders")>
        Public Function GetOrders() As String
            Dim url = "https://erp.internal:9000/orders"
            Return url
        End Function
    End Class
End Namespace
"#;
    let pf = parse_dotnet("Controllers/OrdersController.vb", src);

    assert!(pf.nodes.iter().any(|n| n.kind == NodeKind::Type && n.name == "OrdersController"));
    assert!(pf.nodes.iter().any(|n| n.kind == NodeKind::Member && n.name == "ApiUrl"));
    assert!(pf.nodes.iter().any(|n| n.kind == NodeKind::Function && n.name == "GetOrders"));
    assert!(pf.nodes.iter().any(|n| n.kind == NodeKind::Endpoint && n.name == "GET /api/legacy/orders"));
    assert!(pf.nodes.iter().any(|n| n.kind == NodeKind::ExternalService && n.name == "erp.internal:9000"));
    assert!(pf
        .unresolved_refs
        .iter()
        .any(|r| r.kind == RelationshipKind::DependsOn && r.target_name == "System.Net.Http"));
    assert!(pf
        .unresolved_refs
        .iter()
        .any(|r| r.kind == RelationshipKind::InheritsFrom && r.target_name == "ControllerBase"));
    assert!(pf.unresolved_refs.iter().any(|r| {
        matches!(
            r.kind,
            RelationshipKind::Implements | RelationshipKind::InheritsFrom
        ) && r.target_name == "IOrderApi"
    }));
}

#[test]
fn parses_bicep_azure_resources_semantic_stores_modules_and_depends_on() {
    let src = r#"
param location string = 'westeurope'
var prefix = 'prod'

type EnvConfig = {
  tier: string
}

func makeName(base string) string => '${prefix}-${base}'

resource pgServer 'Microsoft.DBforPostgreSQL/flexibleServers@2023-03-01-preview' = {
  name: makeName('pg')
  location: location
}

resource ordersTopic 'Microsoft.ServiceBus/namespaces/topics@2022-10-01-preview' = {
  name: makeName('orders')
  dependsOn: [
    pgServer
  ]
}

module network './modules/vnet.bicep' = {
  name: 'vnet-deploy'
}

output serverId string = pgServer.id
"#;
    let pf = parse_dotnet("infra/main.bicep", src);

    assert!(pf.nodes.iter().any(|n| n.kind == NodeKind::Cloud && n.name == "Azure"));
    assert!(pf.nodes.iter().any(|n| n.kind == NodeKind::CloudResource && n.name == "pgServer"));
    assert!(pf.nodes.iter().any(|n| n.kind == NodeKind::Database && n.name == "pgServer"));
    assert!(pf.nodes.iter().any(|n| n.kind == NodeKind::CloudResource && n.name == "ordersTopic"));
    assert!(pf.nodes.iter().any(|n| n.kind == NodeKind::Topic && n.name == "ordersTopic"));
    assert!(pf.nodes.iter().any(|n| n.kind == NodeKind::Module && n.name == "network"));
    assert!(pf.nodes.iter().any(|n| n.kind == NodeKind::Member && n.name == "location"));
    assert!(pf.nodes.iter().any(|n| n.kind == NodeKind::Type && n.name == "EnvConfig"));
    assert!(pf.nodes.iter().any(|n| n.kind == NodeKind::Function && n.name == "makeName"));
    assert!(pf
        .unresolved_refs
        .iter()
        .any(|r| r.kind == RelationshipKind::DependsOn && r.target_name == "./modules/vnet.bicep"));
}

#[test]
fn resolves_dotnet_projects_with_cpm_directory_props_and_sln_via_uast() {
    let mut sdk = SdkParserRegistry::new();
    sdk.register_platform(&CommonPlatform);
    sdk.register_platform(&DotnetPlatform);

    let sln_src = r#"
Microsoft Visual Studio Solution File, Format Version 12.00
Project("{FAE04EC0-301F-11D3-BF4B-00C04F79EFBC}") = "Orders.Api", "src\Orders.Api\Orders.Api.csproj", "{11111111-1111-1111-1111-111111111111}"
EndProject
Project("{FAE04EC0-301F-11D3-BF4B-00C04F79EFBC}") = "Orders.Tests", "tests\Orders.Tests\Orders.Tests.csproj", "{22222222-2222-2222-2222-222222222222}"
EndProject
"#;
    let build_props = r#"
<Project>
  <PropertyGroup>
    <TargetFramework>net9.0</TargetFramework>
    <Nullable>enable</Nullable>
  </PropertyGroup>
</Project>
"#;
    let pkg_props = r#"
<Project>
  <ItemGroup>
    <PackageVersion Include="Dapper" Version="2.1.35" />
    <PackageVersion Include="xunit" Version="2.9.0" />
  </ItemGroup>
</Project>
"#;
    let api_csproj = r#"
<Project Sdk="Microsoft.NET.Sdk.Web">
  <ItemGroup>
    <PackageReference Include="Dapper" />
  </ItemGroup>
</Project>
"#;
    let test_csproj = r#"
<Project Sdk="Microsoft.NET.Sdk">
  <PropertyGroup>
    <IsTestProject>true</IsTestProject>
  </PropertyGroup>
  <ItemGroup>
    <PackageReference Include="xunit" />
    <ProjectReference Include="..\..\src\Orders.Api\Orders.Api.csproj" />
  </ItemGroup>
</Project>
"#;

    let raw_manifests: &[(&str, &str)] = &[
        ("Acme.sln", sln_src),
        ("Directory.Build.props", build_props),
        ("Directory.Packages.props", pkg_props),
        ("src/Orders.Api/Orders.Api.csproj", api_csproj),
        ("tests/Orders.Tests/Orders.Tests.csproj", test_csproj),
    ];

    let parsed_arenas: Vec<_> = raw_manifests
        .iter()
        .map(|&(path, src)| {
            let parser = sdk
                .match_manifest_parser(path)
                .unwrap_or_else(|| panic!("no manifest parser for {path}"));
            let ctx = SdkParseContext::new(path, src).with_registry(&sdk);
            let (arena, root) = parser
                .parse_manifest_to_uast(&ctx)
                .unwrap_or_else(|e| panic!("manifest parse failed for {path}: {e}"));
            (path, src, arena, root)
        })
        .collect();

    let inputs: Vec<ManifestInput<'_>> = parsed_arenas
        .iter()
        .map(|(path, src, arena, root)| ManifestInput {
            rel_path: path,
            source: src,
            arena,
            root: *root,
        })
        .collect();

    let resolved = resolve_projects_from_uast(&inputs);
    assert_eq!(resolved.workspaces.len(), 1);
    assert_eq!(resolved.projects.len(), 2);

    let api = resolved
        .projects
        .iter()
        .find(|p| p.name == "Orders.Api")
        .expect("Orders.Api project");
    assert_eq!(api.properties.get("TargetFramework").map(String::as_str), Some("net9.0"));
    assert_eq!(api.properties.get("Nullable").map(String::as_str), Some("enable"));
    assert!(
        api.dependencies
            .iter()
            .any(|d| d.name == "Dapper" && d.version.as_deref() == Some("2.1.35")),
        "CPM version should flow from Directory.Packages.props into Orders.Api: {:?}",
        api.dependencies
    );
    assert!(!api.is_test);

    let tests_proj = resolved
        .projects
        .iter()
        .find(|p| p.name == "Orders.Tests")
        .expect("Orders.Tests project");
    assert!(tests_proj.is_test);
    assert!(
        tests_proj
            .dependencies
            .iter()
            .any(|d| d.name == "xunit" && d.version.as_deref() == Some("2.9.0"))
    );

    let owner_idx =
        find_deepest_owner(&resolved.projects, "src/Orders.Api/Controllers/OrdersController.cs")
            .expect("deepest owner");
    assert_eq!(resolved.projects[owner_idx].name, "Orders.Api");
}

#[test]
fn extracts_dotnet_appsettings_and_web_config_from_common_uast() {
    let mut sdk = SdkParserRegistry::new();
    sdk.register_platform(&CommonPlatform);

    let appsettings_src = r#"{
  "ConnectionStrings": {
    "OrdersDb": "Host=pg.internal;Database=orders;Username=app"
  },
  "BillingApi": {
    "BaseUrl": "https://billing.internal:8443/v1"
  }
}"#;
    let json_parser = sdk
        .get_file_parser(ce_parser_common::json::ID)
        .expect("json parser");
    let (j_arena, j_root) = json_parser
        .parse_to_uast(&SdkParseContext::new("src/appsettings.json", appsettings_src))
        .expect("json UAST");
    let mut pf = ParsedFile::new("src/appsettings.json", "json");
    apply_dotnet_config_uast(&j_arena, j_root, appsettings_src, "src/appsettings.json", &mut pf);

    assert!(pf.nodes.iter().any(|n| n.kind == NodeKind::Database && n.name == "OrdersDb"));
    assert!(pf.nodes.iter().any(|n| n.kind == NodeKind::ExternalService && n.name == "billing.internal:8443"));

    let web_cfg = r#"<configuration>
  <connectionStrings>
    <add name="LegacySql" connectionString="Server=sql.internal;Database=legacy;" />
  </connectionStrings>
  <appSettings>
    <add key="ErpUrl" value="https://erp.internal/api" />
  </appSettings>
</configuration>"#;
    let xml_parser = sdk
        .get_file_parser(ce_parser_common::xml::ID)
        .expect("xml parser");
    let (x_arena, x_root) = xml_parser
        .parse_to_uast(&SdkParseContext::new("src/web.config", web_cfg))
        .expect("xml UAST");
    let mut pf_xml = ParsedFile::new("src/web.config", "xml");
    apply_dotnet_config_uast(&x_arena, x_root, web_cfg, "src/web.config", &mut pf_xml);

    assert!(pf_xml.nodes.iter().any(|n| n.kind == NodeKind::Database && n.name == "LegacySql"));
    assert!(pf_xml.nodes.iter().any(|n| n.kind == NodeKind::ExternalService && n.name == "erp.internal"));
}
