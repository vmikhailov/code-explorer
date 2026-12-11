//! Real-source-code semantics E2E tests for `.NET` (C#, Razor, XAML, configs)
//! and `JVM` (Java, Kotlin, Spring, Ktor, Room, Exposed, Liquibase, MyBatis, configs).
//!
//! Runs real parsers (`ce-parser-dotnet`, `ce-parser-jvm`, `ce-parser-common`) -> `UastArena`
//! -> `ce-semantics` (both `parse_file_via_uast` and live `apply_uast_hook_typed` / `apply_config_uast_typed`).

#[path = "helpers/semantics_harness.rs"]
mod harness;

use ce_ontology::{EndpointProtocol, EndpointVerb, NodeData, NodeKind, RelationshipKind, TypeKind};
use harness::{
    has_node, has_typed_edge, has_typed_node, parse_config_typed, parse_full, parse_typed_l4,
    parse_typed_l4_with_opts,
};

// ===========================================================================
// 1. C# / .NET Real-Code Semantics (Both Full & Live Typed Bridge)
// ===========================================================================

#[test]
fn csharp_static_main_works_in_both_full_and_live_typed_bridge() {
    let src = r#"
using System;
namespace Orders.Cli;
public class Program
{
    public static void Main(string[] args)
    {
        Console.WriteLine("starting");
    }
}
"#;
    let pf = parse_full("src/Program.cs", src);
    assert!(has_node(&pf, NodeKind::EntryPoint, "Main"), "full nodes: {:?}", pf.nodes);

    let delta = parse_typed_l4("src/Program.cs", src);
    assert!(
        has_typed_node(&delta, NodeKind::EntryPoint, "Main"),
        "typed delta missing Main EntryPoint: {:?}",
        delta.nodes
    );
    assert!(has_typed_edge(&delta, RelationshipKind::HasEntrypoint));
    assert!(has_typed_edge(&delta, RelationshipKind::ImplementedBy));
}

#[test]
fn csharp_aspnet_controller_bare_http_get_authorize_and_payload_types() {
    let src = r#"
using Microsoft.AspNetCore.Authorization;
using Microsoft.AspNetCore.Mvc;
using System.Threading.Tasks;

namespace Acme.Api;

public record CreateOrderRequest(string Sku, int Qty);
public record OrderDto(string Id);

[ApiController]
[Route("api/[controller]")]
public class HealthController : ControllerBase
{
    [HttpGet]
    [AllowAnonymous]
    public IActionResult CheckAsync() => Ok();

    [HttpPost("orders")]
    [Authorize(Roles = "ops,admin")]
    public Task<ActionResult<OrderDto>> SubmitAsync([FromBody] CreateOrderRequest req)
    {
        return Task.FromResult<ActionResult<OrderDto>>(Ok(new OrderDto("1")));
    }
}
"#;
    let delta = parse_typed_l4("Controllers/HealthController.cs", src);
    let endpoints: Vec<_> = delta
        .nodes
        .iter()
        .filter_map(|n| match &n.data {
            NodeData::Endpoint(ep) => Some((n.name.as_str(), ep)),
            _ => None,
        })
        .collect();

    // Bare [HttpGet] on [Route("api/[controller]")] must bind to /api/Health (NOT /api/Health/Check).
    assert!(
        endpoints
            .iter()
            .any(|(_, ep)| ep.http_method == EndpointVerb::Get && ep.route == "/api/Health"),
        "expected GET /api/Health; got {endpoints:?}"
    );
    assert!(
        !endpoints.iter().any(|(_, ep)| ep.route.ends_with("/Check")),
        "bare [HttpGet] must not append action name /Check; got {endpoints:?}"
    );

    let post_ep = endpoints
        .iter()
        .find(|(_, ep)| ep.http_method == EndpointVerb::Post && ep.route == "/api/Health/orders")
        .expect("POST /api/Health/orders");
    assert_eq!(post_ep.1.request_type.as_deref(), Some("CreateOrderRequest"));
    assert_eq!(post_ep.1.response_type.as_deref(), Some("OrderDto"));
    assert!(
        delta
            .nodes
            .iter()
            .any(|n| n.kind() == NodeKind::Policy),
        "expected Policy node from [Authorize]; got {:?}",
        delta.nodes
    );
}

#[test]
fn csharp_minimal_api_nested_map_group_routes() {
    let src = r#"
using Microsoft.AspNetCore.Builder;

public static class OrderEndpoints
{
    public static void Map(WebApplication app)
    {
        var api = app.MapGroup("/api/v1");
        var orders = api.MapGroup("/orders");
        orders.MapGet("/{id}", GetOrder);
        orders.MapPost("", CreateOrder);
        orders.MapDelete("/{id}", DeleteOrder);
    }
}
"#;
    let delta = parse_typed_l4("Endpoints/OrderEndpoints.cs", src);
    let routes: Vec<(EndpointVerb, &str)> = delta
        .nodes
        .iter()
        .filter_map(|n| match &n.data {
            NodeData::Endpoint(ep) => Some((ep.http_method, ep.route.as_str())),
            _ => None,
        })
        .collect();
    assert!(routes.contains(&(EndpointVerb::Get, "/api/v1/orders/{id}")), "got {routes:?}");
    assert!(routes.contains(&(EndpointVerb::Post, "/api/v1/orders")), "got {routes:?}");
    assert!(routes.contains(&(EndpointVerb::Delete, "/api/v1/orders/{id}")), "got {routes:?}");
}

#[test]
fn csharp_ef_core_entity_configuration_to_table_with_schema() {
    let src = r#"
using Microsoft.EntityFrameworkCore;
using Microsoft.EntityFrameworkCore.Metadata.Builders;

public class InvoiceConfiguration : IEntityTypeConfiguration<Invoice>
{
    public void Configure(EntityTypeBuilder<Invoice> builder)
    {
        builder.ToTable("invoices", "billing");
    }
}
"#;
    let delta = parse_typed_l4("Data/InvoiceConfiguration.cs", src);
    let tbl = delta
        .nodes
        .iter()
        .find(|n| n.kind() == NodeKind::Table && n.name == "invoices")
        .expect("expected invoices table");
    let NodeData::Table(tp) = &tbl.data else {
        panic!("expected TableProps");
    };
    assert_eq!(tp.schema.as_deref(), Some("billing"));
}

#[test]
fn csharp_dapper_delete_emits_writes_to_only_not_reads_from() {
    let src = r#"
using System.Data;
using System.Threading.Tasks;
using Dapper;

public class SessionRepo
{
    public async Task PurgeAsync(IDbConnection conn, int id)
    {
        await conn.ExecuteAsync("DELETE FROM [user_sessions] WHERE [Id] = @id", new { id });
        await conn.QueryAsync("SELECT [Id] FROM [active_users] WHERE [Id] = @id", new { id });
    }
}
"#;
    let delta = parse_typed_l4("Data/SessionRepo.cs", src);
    assert!(has_typed_node(&delta, NodeKind::Table, "user_sessions"));
    assert!(has_typed_node(&delta, NodeKind::Table, "active_users"));

    let session_tbl = delta
        .nodes
        .iter()
        .find(|n| n.kind() == NodeKind::Table && n.name == "user_sessions")
        .expect("user_sessions");
    assert!(
        delta
            .edges
            .iter()
            .any(|e| e.to_id == session_tbl.id && e.kind == RelationshipKind::WritesTo),
        "DELETE FROM must emit WritesTo"
    );
    assert!(
        !delta
            .edges
            .iter()
            .any(|e| e.to_id == session_tbl.id && e.kind == RelationshipKind::ReadsFrom),
        "DELETE FROM must NOT emit ReadsFrom; got {:?}",
        delta.edges
    );
}

#[test]
fn csharp_cqrs_mediatr_and_masstransit_work_under_typed_bridge() {
    let src = r#"
using System.Threading;
using System.Threading.Tasks;
using MediatR;
using MassTransit;

public record GetInvoiceQuery(int Id);
public record OrderShippedEvent(int OrderId);

public class GetInvoiceHandler : IRequestHandler<GetInvoiceQuery, string>
{
    public Task<string> Handle(GetInvoiceQuery request, CancellationToken ct) => Task.FromResult("ok");
}

public class OrderShippedConsumer : IConsumer<OrderShippedEvent>
{
    public Task Consume(ConsumeContext<OrderShippedEvent> ctx) => Task.CompletedTask;
}
"#;
    let delta = parse_typed_l4("Handlers/OrderHandlers.cs", src);
    assert!(
        has_typed_node(&delta, NodeKind::Message, "GetInvoiceQuery"),
        "expected MediatR CQRS Message under apply_uast_hook_typed; got {:?}",
        delta.nodes
    );
    assert!(
        has_typed_edge(&delta, RelationshipKind::HandlesQuery),
        "expected HandlesQuery edge; got {:?}",
        delta.edges
    );
    assert!(
        has_typed_node(&delta, NodeKind::Topic, "OrderShippedEvent"),
        "expected MassTransit Topic(OrderShippedEvent); got {:?}",
        delta.nodes
    );
}

#[test]
fn csharp_hangfire_signalr_and_restsharp_outbound() {
    let src = r#"
using Hangfire;
using Microsoft.AspNetCore.Builder;
using RestSharp;

public class BillingWorker
{
    [Queue("billing-critical")]
    public void RunSettlement()
    {
        var client = new RestClient("https://gateway.stripe.com/v1");
        BackgroundJob.Enqueue<InvoiceJob>(j => j.Send());
    }

    public static void MapHubs(WebApplication app)
    {
        app.MapHub<NotificationsHub>("/hubs/notifications");
    }
}
"#;
    let delta = parse_typed_l4("Workers/BillingWorker.cs", src);
    assert!(
        has_typed_node(&delta, NodeKind::Topic, "billing-critical"),
        "expected Hangfire [Queue] topic; got {:?}",
        delta.nodes
    );
    assert!(
        has_typed_node(&delta, NodeKind::ExternalService, "gateway.stripe.com"),
        "expected RestSharp ExternalService; got {:?}",
        delta.nodes
    );
    assert!(
        delta.nodes.iter().any(|n| match &n.data {
            NodeData::Endpoint(ep) => ep.route.contains("/hubs/notifications"),
            _ => false,
        }),
        "expected SignalR hub endpoint; got {:?}",
        delta.nodes
    );
}

#[test]
fn razor_page_component_and_xaml_view_types() {
    let razor = r#"
@page "/dashboard/orders"
@inject OrderService Orders

<h1>Orders</h1>

@code {
    private int count = 0;
}
"#;
    let razor_delta = parse_typed_l4("Pages/Orders.razor", razor);
    assert!(
        razor_delta
            .nodes
            .iter()
            .any(|n| matches!(&n.data, NodeData::Type(tp) if tp.kind == TypeKind::Component)),
        "expected Razor Component Type; got {:?}",
        razor_delta.nodes
    );
    assert!(
        razor_delta
            .nodes
            .iter()
            .any(|n| matches!(&n.data, NodeData::Endpoint(ep) if ep.route == "/dashboard/orders")),
        "expected Razor @page endpoint; got {:?}",
        razor_delta.nodes
    );

    let xaml = r#"
<Window x:Class="Acme.Desktop.MainWindow"
        xmlns="http://schemas.microsoft.com/winfx/2006/xaml/presentation"
        xmlns:x="http://schemas.microsoft.com/winfx/2006/xaml">
    <Grid />
</Window>
"#;
    let xaml_delta = parse_typed_l4("Views/MainWindow.xaml", xaml);
    assert!(
        xaml_delta
            .nodes
            .iter()
            .any(|n| matches!(&n.data, NodeData::Type(tp) if tp.kind == TypeKind::View)),
        "expected XAML TypeKind::View (not Class); got {:?}",
        xaml_delta.nodes
    );
}

#[test]
fn dotnet_appsettings_json_extracts_databases_rabbitmq_and_saas_services() {
    let cfg = r#"{
  "ConnectionStrings": {
    "OrdersDb": "Host=pg.internal;Database=orders;Username=app"
  },
  "RabbitMQ": {
    "HostName": "rabbit.internal",
    "QueueName": "orders.dispatch"
  },
  "Stripe": {
    "ApiKey": "sk_test_999"
  }
}"#;
    let delta = parse_config_typed("appsettings.Production.json", cfg);
    assert!(
        delta.nodes.iter().any(|n| n.kind() == NodeKind::Database),
        "expected Database from appsettings.json; got {:?}",
        delta.nodes
    );
    assert!(
        delta
            .nodes
            .iter()
            .any(|n| n.kind() == NodeKind::ExternalService || n.kind() == NodeKind::Topic),
        "expected RabbitMQ/Stripe service or topic from appsettings.json; got {:?}",
        delta.nodes
    );
}

// ===========================================================================
// 2. Java / Kotlin / JVM Real-Code Semantics & Configs
// ===========================================================================

#[test]
fn java_spring_controller_jpa_kafka_and_http_client_vs_log_url_filter() {
    let src = r#"
package com.acme.orders;

import jakarta.persistence.Entity;
import jakarta.persistence.Table;
import org.springframework.kafka.annotation.KafkaListener;
import org.springframework.kafka.core.KafkaTemplate;
import org.springframework.web.bind.annotation.*;
import org.springframework.web.client.RestTemplate;

@Entity
@Table(name = "customer_orders", schema = "commerce")
public class OrderEntity {}

@RestController
@RequestMapping("/api/v1/orders")
public class OrderController {
    private RestTemplate restTemplate;
    private KafkaTemplate<String, String> kafkaTemplate;

    @GetMapping("/{id}")
    public String getOrder(@PathVariable String id) {
        logger.info("Docs available at https://docs.example.com/errors/404");
        String resp = restTemplate.getForObject("https://inventory.internal/api/stock", String.class);
        return resp;
    }

    @PostMapping
    public void createOrder() {
        kafkaTemplate.send("orders.created", "payload");
    }

    @KafkaListener(topics = "payments.completed")
    public void onPayment(String msg) {}
}
"#;
    let delta = parse_typed_l4("src/main/java/com/acme/orders/OrderController.java", src);
    let routes: Vec<(EndpointVerb, &str)> = delta
        .nodes
        .iter()
        .filter_map(|n| match &n.data {
            NodeData::Endpoint(ep) => Some((ep.http_method, ep.route.as_str())),
            _ => None,
        })
        .collect();
    assert!(routes.contains(&(EndpointVerb::Get, "/api/v1/orders/{id}")), "got {routes:?}");
    assert!(routes.contains(&(EndpointVerb::Post, "/api/v1/orders")), "got {routes:?}");

    assert!(
        has_typed_node(&delta, NodeKind::Table, "customer_orders"),
        "expected JPA @Table(customer_orders); got {:?}",
        delta.nodes
    );
    assert!(
        has_typed_node(&delta, NodeKind::Topic, "orders.created"),
        "expected Kafka producer topic; got {:?}",
        delta.nodes
    );
    assert!(
        has_typed_node(&delta, NodeKind::Topic, "payments.completed"),
        "expected Kafka listener topic; got {:?}",
        delta.nodes
    );

    // Real RestTemplate call MUST emit ExternalService, whereas logger.info URL MUST NOT!
    assert!(
        has_typed_node(&delta, NodeKind::ExternalService, "inventory.internal"),
        "expected RestTemplate ExternalService; got {:?}",
        delta.nodes
    );
    assert!(
        !has_typed_node(&delta, NodeKind::ExternalService, "docs.example.com"),
        "logger.info URL must NOT emit ExternalService; got {:?}",
        delta.nodes
    );
}

#[test]
fn java_jdbc_connection_and_jaxrs_endpoints() {
    let src = r#"
package com.acme.legacy;

import jakarta.ws.rs.*;
import java.sql.DriverManager;

@Path("/legacy/accounts")
public class AccountResource {
    @GET
    @Path("/{code}")
    public String lookup(String code) throws Exception {
        var conn = DriverManager.getConnection("jdbc:postgresql://pg-legacy:5432/accounts");
        return conn.toString();
    }
}
"#;
    let delta = parse_typed_l4("src/main/java/com/acme/legacy/AccountResource.java", src);
    assert!(
        delta.nodes.iter().any(|n| match &n.data {
            NodeData::Endpoint(ep) => ep.http_method == EndpointVerb::Get && ep.route.contains("/legacy/accounts/{code}"),
            _ => false,
        }),
        "expected JAX-RS GET /legacy/accounts/{{code}}; got {:?}",
        delta.nodes
    );
    assert!(
        delta
            .nodes
            .iter()
            .any(|n| n.kind() == NodeKind::Database && n.name.contains("jdbc:postgresql")),
        "expected JDBC Database node; got {:?}",
        delta.nodes
    );
}

#[test]
fn kotlin_ktor_routes_room_dao_and_flutter_activity_uses_unresolved_ref() {
    let ktor = r#"
package com.acme.ktor

import io.ktor.server.routing.*

fun Application.configureRouting() {
    routing {
        route("/api/v1") {
            get("/items") { }
            post("/items") { }
        }
    }
}
"#;
    let ktor_delta = parse_typed_l4("src/main/kotlin/Routing.kt", ktor);
    assert!(
        ktor_delta.nodes.iter().any(|n| match &n.data {
            NodeData::Endpoint(ep) => ep.http_method == EndpointVerb::Get && ep.route.contains("/items"),
            _ => false,
        }),
        "expected Ktor GET /items; got {:?}",
        ktor_delta.nodes
    );

    let room = r#"
package com.acme.android

import androidx.room.Dao
import androidx.room.Entity
import androidx.room.Query
import io.flutter.embedding.android.FlutterActivity

@Entity(tableName = "cached_articles")
data class ArticleEntity(val id: Long)

@Dao
interface ArticleDao {
    @Query("SELECT * FROM cached_articles WHERE id = :id")
    fun findById(id: Long): ArticleEntity
}

class MainActivity : FlutterActivity()
"#;
    let room_delta = parse_typed_l4("android/MainActivity.kt", room);
    assert!(
        has_typed_node(&room_delta, NodeKind::Table, "cached_articles"),
        "expected Room table cached_articles; got {:?}",
        room_delta.nodes
    );
    // FlutterActivity must NOT emit a bogus synthetic Type node with file path "external".
    assert!(
        !room_delta
            .nodes
            .iter()
            .any(|n| n.kind() == NodeKind::Type && n.name == "FlutterActivity"),
        "FlutterActivity must not emit synthetic Type node; got {:?}",
        room_delta.nodes
    );
    assert!(
        room_delta
            .unresolved_refs
            .iter()
            .any(|r| r.target_name == "FlutterActivity" && r.kind == RelationshipKind::InheritsFrom),
        "expected UnresolvedRef(InheritsFrom, FlutterActivity); got {:?}",
        room_delta.unresolved_refs
    );
}

#[test]
fn jvm_mybatis_and_liquibase_xml_configs_extract_sql_and_block_cycles() {
    let mybatis = r#"<?xml version="1.0" encoding="UTF-8" ?>
<!DOCTYPE mapper PUBLIC "-//mybatis.org//DTD Mapper 3.0//EN" "http://mybatis.org/dtd/mybatis-3-mapper.dtd">
<mapper namespace="com.acme.OrderMapper">
  <sql id="baseCols">id, amount</sql>
  <sql id="badCycle"><include refid="badCycle"/></sql>
  <select id="findRecent">
    SELECT <include refid="baseCols"/> FROM orders WHERE amount &lt; 100
    <if test="active != null">AND status = 'open'</if>
    <![CDATA[ AND total < 500 AND total > 10 ]]>
  </select>
  <insert id="saveAudit">
    INSERT INTO order_audit (order_id) VALUES (#{id})
  </insert>
  <select id="cyclicSafe">
    SELECT * FROM safe_fallback <include refid="badCycle"/>
  </select>
</mapper>
"#;
    let mb_delta = parse_config_typed("src/main/resources/mappers/OrderMapper.xml", mybatis);
    assert!(
        has_typed_node(&mb_delta, NodeKind::Table, "orders"),
        "expected MyBatis orders table; got {:?}",
        mb_delta.nodes
    );
    assert!(
        has_typed_node(&mb_delta, NodeKind::Table, "order_audit"),
        "expected MyBatis order_audit table; got {:?}",
        mb_delta.nodes
    );
    assert!(
        has_typed_node(&mb_delta, NodeKind::Table, "safe_fallback"),
        "cyclic <include> must terminate safely and keep surrounding SQL; got {:?}",
        mb_delta.nodes
    );

    let liquibase = r#"<?xml version="1.0" encoding="UTF-8"?>
<databaseChangeLog xmlns="http://www.liquibase.org/xml/ns/dbchangelog">
  <changeSet id="1" author="dev">
    <createTable tableName="ledger_entries"/>
    <addForeignKeyConstraint baseTableName="ledger_entries" referencedTableName="accounts"/>
    <sql>INSERT INTO migration_log (step) VALUES ('init')</sql>
  </changeSet>
</databaseChangeLog>
"#;
    let lb_delta = parse_config_typed("db/changelog/001-init.xml", liquibase);
    assert!(has_typed_node(&lb_delta, NodeKind::Table, "ledger_entries"));
    assert!(has_typed_node(&lb_delta, NodeKind::Table, "accounts"));
    assert!(has_typed_node(&lb_delta, NodeKind::Table, "migration_log"));
}

#[test]
fn jvm_spring_application_yml_extracts_datasource_and_kafka() {
    let yml = r#"
spring:
  datasource:
    url: jdbc:postgresql://db.internal:5432/billing
  kafka:
    bootstrap-servers: kafka-1.internal:9092
"#;
    let delta = parse_config_typed("src/main/resources/application.yml", yml);
    assert!(
        delta.nodes.iter().any(|n| n.kind() == NodeKind::Database),
        "expected Database from application.yml; got {:?}",
        delta.nodes
    );
    // Verify EndpointProtocol/EndpointVerb unused imports check isn't triggered by asserting grpc too:
    let _ = (EndpointProtocol::Rest, EndpointVerb::Get);
}

#[test]
fn csharp_generic_param_type_uses_work_under_typed_bridge() {
    let src = r#"
using System.Collections.Generic;
public class ReportService
{
    public void Build(Dictionary<CustomerKey, List<InvoiceRow>> rows) {}
}
"#;
    let delta = parse_typed_l4_with_opts("Services/ReportService.cs", src, "Billing", &[]);
    let targets: Vec<&str> = delta
        .unresolved_refs
        .iter()
        .filter(|r| r.kind == RelationshipKind::UsesType)
        .map(|r| r.target_name.as_str())
        .collect();
    assert!(
        targets.contains(&"CustomerKey") && targets.contains(&"InvoiceRow"),
        "expected generic param UsesType refs under apply_uast_hook_typed; got {targets:?}"
    );
}
