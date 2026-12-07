    use super::*;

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
        let parser = CSharpParser::new();
        let ctx = ParseContext::new("src/OrdersController.cs", SAMPLE_CS)
            .with_project("ws:p:orders:", "OrdersApi");
        let parsed = parser.parse(&ctx).expect("parse C#");

        // File + Namespace property (NOT emitted as NodeKind::Package)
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

        // Types: record, interface, DbContext, controller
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

        // Method SIG properties on GetAsync
        let get_fn = parsed
            .nodes
            .iter()
            .find(|n| n.kind == NodeKind::Function && n.name == "GetAsync" && n.prop("is_async") == Some(&Value::Bool(true)))
            .expect("GetAsync method");
        assert_eq!(get_fn.prop("visibility"), Some(&Value::from("public")));
        assert_eq!(get_fn.prop("is_async"), Some(&Value::Bool(true)));
        assert_eq!(get_fn.prop("is_static"), Some(&Value::Bool(false)));
        assert_eq!(get_fn.prop("has_empty_catch"), Some(&Value::Bool(true)));
        assert_eq!(get_fn.prop("parameter_count"), Some(&Value::from(1)));
        assert_eq!(get_fn.prop("namespace"), Some(&Value::from("Acme.Orders.Api")));
        // 9999 is a magic number (0 and const 3 are ignored)
        assert_eq!(get_fn.prop("magic_number_count"), Some(&Value::from(1)));
        let cc = get_fn
            .prop("cyclomatic_complexity")
            .and_then(|v| v.as_u64())
            .unwrap_or(0);
        assert!(cc >= 4, "expected cyclomatic_complexity >= 4, got {cc}");

        // ASP.NET Core Endpoints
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

        // EF Core DbSet + SQL Query + Table reads/writes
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

        // Unresolved refs: using imports, inherits, implements, calls, publishes
        assert!(parsed
            .unresolved_refs
            .iter()
            .any(|r| r.kind == RelationshipKind::DependsOn && r.target_name == "Microsoft.AspNetCore.Mvc"));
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
        let parser = CSharpParser::new();
        let ctx = ParseContext::new("Program.cs", src).with_project("ws:p:web:", "Web");
        let parsed = parser.parse(&ctx).expect("parse Minimal API");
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
        let parser = CSharpParser::new();
        let ctx = ParseContext::new("src/Parsers/CSharpFileParser.cs", source);
        let parsed = parser.parse(&ctx).expect("parse CSharpFileParser.cs");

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
        let parser = CSharpParser::new();
        let ctx = ParseContext::new("src/Worker.cs", src);
        let parsed = parser.parse(&ctx).expect("parse Worker.cs");

        // Layer 3 emits FnParamSignal + CallSliceSignal for Layer 5 SemanticArgumentPropagator
        assert!(parsed.fn_params.iter().any(|p| p.name == "tenantId" && p.data_type == "string" && p.index == 0));
        assert!(parsed
            .call_slices
            .iter()
            .any(|s| s.callee == "_bus.Publish" && s.arg_index == 0));

        // Scope nodes: loop, branch (if), try, 2x catch, switch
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

        // CallLiteral nodes + PASSES_LITERAL edges + role classification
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

        // Numeric literals are not emitted as CallLiteral (matching C# Layer3SyntacticAnalyzer).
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
        let parser = CSharpParser::new();

        // 1. Test file path marks File, Type, Function as is_test: true and skips SQL Table extraction
        let ctx_test_path = ParseContext::new("cli/tests/Acme.Tests/OrderTests.cs", src);
        let parsed = parser.parse(&ctx_test_path).expect("parse test file");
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

        // 2. Non-test path with [Fact] still marks the method as is_test: true
        let ctx_src_path = ParseContext::new("src/InlineHelper.cs", src);
        let parsed_src = parser.parse(&ctx_src_path).expect("parse src file with Fact");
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
        // Non-DbContext collection mutations must NOT produce Table nodes
        graph.Nodes.Add(node);
        result.Errors.Remove(err);
        cache.Items.FirstOrDefault();

        // Non-SQL prose, Cypher, and SQL keywords must NOT produce Table nodes
        var msg = "Failed to UPDATE the cache FROM memory";
        var cypher = "MATCH (n:Function)-[:CALLS]->(m) RETURN n.name";
        var locked = "SELECT id FROM invoices FOR UPDATE SKIP LOCKED FETCH NEXT ROWS ONLY";
        var ddl = "CREATE TABLE IF NOT EXISTS audit_log (id INTEGER PRIMARY KEY)";
    }
}
"#;
        let parser = CSharpParser::new();
        let ctx = ParseContext::new("src/GraphProcessor.cs", src);
        let parsed = parser.parse(&ctx).expect("parse GraphProcessor.cs");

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
        let parser = CSharpParser::new();
        let ctx = ParseContext::new("src/OrderPlacedConsumer.cs", src);
        let parsed = parser.parse(&ctx).expect("parse MassTransit/MediatR");

        assert!(parsed
            .nodes
            .iter()
            .any(|n| n.kind == NodeKind::Topic && n.name == "OrderPlacedEvent"));
        assert!(parsed
            .nodes
            .iter()
            .any(|n| n.kind == NodeKind::Topic && n.name == "CreateInvoiceCommand"));
        assert!(parsed
            .nodes
            .iter()
            .any(|n| n.kind == NodeKind::Topic && n.name == "order-fulfilled"));
        assert!(parsed
            .nodes
            .iter()
            .any(|n| n.kind == NodeKind::Topic && n.name == "create-invoice"));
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
        let parser = CSharpParser::new();
        let ctx = ParseContext::new("src/LedgerRepository.cs", src);
        let parsed = parser.parse(&ctx).expect("parse Dapper/Npgsql/Redis");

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
        let parser = CSharpParser::new();
        let ctx = ParseContext::new("src/GatewayClient.cs", src);
        let parsed = parser.parse(&ctx).expect("parse Refit/HttpClient/gRPC");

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
        let parser = CSharpParser::new();
        let ctx = ParseContext::new("src/NightlyReportJob.cs", src);
        let parsed = parser.parse(&ctx).expect("parse Hangfire/Quartz");

        assert!(parsed
            .nodes
            .iter()
            .any(|n| n.kind == NodeKind::Topic && n.name == "NightlyReportJob"));
        assert!(parsed
            .nodes
            .iter()
            .any(|n| n.kind == NodeKind::Topic && n.name == "send-nightly-summary"));
        assert!(parsed
            .nodes
            .iter()
            .any(|n| n.kind == NodeKind::Topic && n.name == "nightly-report-trigger"));
        assert!(parsed
            .edges
            .iter()
            .any(|e| e.kind == RelationshipKind::Publishes));
        assert!(parsed
            .edges
            .iter()
            .any(|e| e.kind == RelationshipKind::Consumes));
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
        let parser = CSharpParser::new();
        let ctx = ParseContext::new("src/CloudWorker.cs", src);
        let parsed = parser.parse(&ctx).expect("parse AWS/Azure SDK");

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
            .any(|n| n.kind == NodeKind::ExternalService));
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
