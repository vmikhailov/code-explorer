//! Tier-2 library expansion tests ported from:
//! - `Phase1LibraryExpansionTests.cs` (6)
//! - `Phase2LibraryExpansionTests.cs` (4)
//! - `Phase3To5LibraryExpansionTests.cs` (3)
//! - `Wave2LibraryExpansionTests.cs` (5)

use std::sync::LazyLock;

use ce_indexing::SemanticsRegistry;
use ce_ontology::{NodeKind, RelationshipKind};
use ce_parser_common::CommonPlatform;
use ce_parser_dotnet::DotnetPlatform;
use ce_parser_go::GoPlatform;
use ce_parser_js::JsPlatform;
use ce_parser_jvm::JvmPlatform;
use ce_parser_python::PythonPlatform;
use ce_parser_sdk::{ParseContext as SdkParseContext, ParserRegistry};
use ce_semantics::dotnet::DotnetSemantics;
use ce_semantics::go::GoSemantics;
use ce_semantics::js::JsSemantics;
use ce_semantics::jvm::JvmSemantics;
use ce_semantics::python::PythonSemantics;
use ce_semantics::{
    SemanticFileContext, SemanticsRegistry as CeSemanticsRegistry, parse_file_via_uast,
};

struct SharedEnv {
    parsers: ParserRegistry,
    _semantics: SemanticsRegistry,
    ce_sem: CeSemanticsRegistry,
}

static ENV: LazyLock<SharedEnv> = LazyLock::new(|| {
    let mut parsers = ParserRegistry::new();
    parsers.register_platform(&CommonPlatform);
    parsers.register_platform(&DotnetPlatform);
    parsers.register_platform(&JsPlatform);
    parsers.register_platform(&PythonPlatform);
    parsers.register_platform(&GoPlatform);
    parsers.register_platform(&JvmPlatform);
    let _semantics = SemanticsRegistry::with_all_platforms();
    let mut ce_sem = CeSemanticsRegistry::new();
    ce_sem.register_platform(&DotnetSemantics);
    ce_sem.register_platform(&JsSemantics);
    ce_sem.register_platform(&PythonSemantics);
    ce_sem.register_platform(&GoSemantics);
    ce_sem.register_platform(&JvmSemantics);
    SharedEnv {
        parsers,
        _semantics,
        ce_sem,
    }
});

fn parse_via_uast(rel_path: &str, code: &str) -> ce_semantics::ParsedFile {
    let env = &*ENV;
    let parser = env
        .parsers
        .get_for_path(rel_path)
        .unwrap_or_else(|| panic!("no parser for {rel_path}"));
    let ctx = SdkParseContext::new(rel_path, code).with_registry(&env.parsers);
    let sem_ctx = SemanticFileContext::new(rel_path, code);
    let sem = env.ce_sem.get_or_default(parser.id());
    parse_file_via_uast(parser.as_ref(), sem.as_ref(), &ctx, &sem_ctx).expect("parse via uast")
}

fn node_matches_target(n: &ce_semantics::ExtractedNode, target_sub: &str) -> bool {
    if n.name.contains(target_sub) {
        return true;
    }
    if n.kind == NodeKind::Topic
        && let Some(broker) = n.prop("broker").and_then(|v| v.as_str())
    {
        let qualified = format!("{broker}:{}", n.name);
        if qualified.contains(target_sub) {
            return true;
        }
    }
    if let Some(route) = n.prop("route").and_then(|v| v.as_str())
        && route.contains(target_sub)
    {
        return true;
    }
    false
}

fn has_ref(parsed: &ce_semantics::ParsedFile, kind: RelationshipKind, target_sub: &str) -> bool {
    let matches_edge_kind = |k: RelationshipKind| -> bool {
        if k == kind {
            return true;
        }
        match kind {
            RelationshipKind::PublishesTo => k == RelationshipKind::Publishes,
            RelationshipKind::SubscribesTo => k == RelationshipKind::Consumes,
            RelationshipKind::Calls | RelationshipKind::DependsOn => {
                k == RelationshipKind::ServiceCall || k == RelationshipKind::Calls
            }
            RelationshipKind::UsesDb => {
                matches!(
                    k,
                    RelationshipKind::UsesDb
                        | RelationshipKind::QueriesDb
                        | RelationshipKind::ReadsFrom
                        | RelationshipKind::WritesTo
                )
            }
            _ => false,
        }
    };

    parsed
        .unresolved_refs
        .iter()
        .any(|r| matches_edge_kind(r.kind) && r.target_name.contains(target_sub))
        || parsed.edges.iter().any(|e| {
            matches_edge_kind(e.kind)
                && parsed
                    .nodes
                    .iter()
                    .find(|n| n.id == e.to_id)
                    .is_some_and(|n| node_matches_target(n, target_sub))
        })
        || (kind == RelationshipKind::Exposes
            && parsed
                .nodes
                .iter()
                .any(|n| n.kind == NodeKind::Endpoint && node_matches_target(n, target_sub)))
        || ((kind == RelationshipKind::PublishesTo || kind == RelationshipKind::SubscribesTo)
            && parsed
                .nodes
                .iter()
                .any(|n| n.kind == NodeKind::Topic && node_matches_target(n, target_sub)))
        || (kind == RelationshipKind::UsesDb
            && parsed.nodes.iter().any(|n| {
                matches!(
                    n.kind,
                    NodeKind::Database | NodeKind::DataSet | NodeKind::Table
                ) && node_matches_target(n, target_sub)
            }))
}

// ============================================================================
// Phase1LibraryExpansionTests.cs (6)
// ============================================================================

#[test]
fn python_celery_and_dramatiq_emit_publishes_to_and_subscribes_to() {
    let code = r#"from celery import shared_task
import dramatiq

@shared_task
def send_invoice_email(order_id: int):
    pass

@dramatiq.actor
def process_refund(refund_id: str):
    pass

def checkout():
    send_invoice_email.delay(42)
    process_refund.send("ref_1")
"#;
    let parsed = parse_via_uast("tasks.py", code);
    assert!(
        has_ref(&parsed, RelationshipKind::SubscribesTo, "celery:send_invoice_email"),
        "refs: {:?}",
        parsed.unresolved_refs
    );
    assert!(has_ref(
        &parsed,
        RelationshipKind::PublishesTo,
        "celery:send_invoice_email"
    ));
    assert!(has_ref(
        &parsed,
        RelationshipKind::SubscribesTo,
        "dramatiq:process_refund"
    ));
    assert!(has_ref(
        &parsed,
        RelationshipKind::PublishesTo,
        "dramatiq:process_refund"
    ));
}

#[test]
fn python_rq_and_redis_streams_emit_publishes_to_and_subscribes_to() {
    let code = r#"import rq

def dispatch_events(queue, redis_client):
    queue.enqueue("sync_inventory")
    redis_client.xadd("orders-stream", {"id": "1"})
    redis_client.xread({"orders-stream": "0-0"})
"#;
    let parsed = parse_via_uast("streams.py", code);
    assert!(
        has_ref(&parsed, RelationshipKind::PublishesTo, "rq:sync_inventory"),
        "refs: {:?}",
        parsed.unresolved_refs
    );
    assert!(has_ref(
        &parsed,
        RelationshipKind::PublishesTo,
        "redis-stream:orders-stream"
    ));
    assert!(has_ref(
        &parsed,
        RelationshipKind::SubscribesTo,
        "redis-stream:orders-stream"
    ));
}

#[test]
fn csharp_hangfire_quartz_wolverine_cap_and_masstransit_saga_emit_edges() {
    let code = r#"using Hangfire;
using Quartz;
using Wolverine;
using DotNetCore.CAP;
using MassTransit;

public record OrderPlaced(string Id);

public class InvoiceJob : IJob
{
    [Queue("billing")]
    public void ExecuteJob()
    {
        BackgroundJob.Enqueue<InvoiceJob>(x => x.ExecuteJob());
    }
}

public class OrderHandler
{
    public void Handle(OrderPlaced cmd, IMessageBus bus, ICapPublisher capPublisher)
    {
        bus.PublishAsync(new OrderPlaced("1"));
        capPublisher.Publish("orders.created", cmd);
    }

    [CapSubscribe("orders.created")]
    public void OnOrderCreated(OrderPlaced evt) { }
}

public class OrderStateMachine : MassTransitStateMachine<OrderState>
{
    public Event<OrderPlaced> OrderPlacedEvent { get; private set; }
}
"#;
    let parsed = parse_via_uast("Messaging.cs", code);
    assert!(
        has_ref(&parsed, RelationshipKind::SubscribesTo, "hangfire:billing"),
        "refs: {:?}",
        parsed.unresolved_refs
    );
    assert!(
        has_ref(&parsed, RelationshipKind::PublishesTo, "hangfire:InvoiceJob"),
        "refs: {:?}",
        parsed.unresolved_refs
    );
    assert!(
        has_ref(&parsed, RelationshipKind::Implements, "IJob"),
        "Quartz IJob should be captured as Implements(IJob) for JobsPoliciesPass, not a Topic: {:?}",
        parsed.unresolved_refs
    );
    assert!(
        has_ref(&parsed, RelationshipKind::SubscribesTo, "wolverine:OrderPlaced"),
        "refs: {:?}",
        parsed.unresolved_refs
    );
    assert!(
        has_ref(&parsed, RelationshipKind::PublishesTo, "wolverine:OrderPlaced"),
        "refs: {:?}",
        parsed.unresolved_refs
    );
    assert!(
        has_ref(&parsed, RelationshipKind::SubscribesTo, "cap:orders.created"),
        "refs: {:?}",
        parsed.unresolved_refs
    );
    assert!(
        has_ref(&parsed, RelationshipKind::PublishesTo, "cap:orders.created"),
        "refs: {:?}",
        parsed.unresolved_refs
    );
    assert!(
        has_ref(&parsed, RelationshipKind::SubscribesTo, "masstransit:OrderPlaced"),
        "refs: {:?}",
        parsed.unresolved_refs
    );
}

#[test]
fn typescript_inngest_and_bull_legacy_emit_edges() {
    let code = r#"import { Inngest } from "inngest";
import Queue from "bull";

export const syncUser = inngest.createFunction(
  { id: "sync-user" },
  { event: "app/user.created" },
  async ({ step }) => {
    await inngest.send({ name: "app/user.synced" });
  }
);

emailQueue.process("welcome-email", async (job) => {});
"#;
    let parsed = parse_via_uast("jobs.ts", code);
    assert!(
        has_ref(&parsed, RelationshipKind::SubscribesTo, "inngest:app/user.created"),
        "refs: {:?}",
        parsed.unresolved_refs
    );
    assert!(has_ref(
        &parsed,
        RelationshipKind::PublishesTo,
        "inngest:app/user.synced"
    ));
    assert!(has_ref(
        &parsed,
        RelationshipKind::SubscribesTo,
        "bull:welcome-email"
    ));
}

#[test]
fn go_watermill_and_asynq_emit_edges() {
    let code = r#"package worker

import (
    "github.com/ThreeDotsLabs/watermill/message"
    "github.com/hibiken/asynq"
)

func setup(router *message.Router, mux *asynq.ServeMux) {
    router.AddHandler("order_handler", "orders.incoming", sub, "orders.processed", pub, handleOrder)
    task := asynq.NewTask("email:deliver", payload)
    mux.HandleFunc("email:deliver", handleEmail)
}
"#;
    let parsed = parse_via_uast("worker.go", code);
    assert!(
        has_ref(&parsed, RelationshipKind::SubscribesTo, "watermill:orders.incoming"),
        "refs: {:?}",
        parsed.unresolved_refs
    );
    assert!(has_ref(
        &parsed,
        RelationshipKind::PublishesTo,
        "watermill:orders.processed"
    ));
    assert!(has_ref(
        &parsed,
        RelationshipKind::PublishesTo,
        "asynq:email:deliver"
    ));
    assert!(has_ref(
        &parsed,
        RelationshipKind::SubscribesTo,
        "asynq:email:deliver"
    ));
}

#[test]
fn java_camel_pulsar_and_axon_emit_edges() {
    let code = r#"package com.example;

import org.apache.camel.Consume;
import org.springframework.pulsar.annotation.PulsarListener;
import org.axonframework.commandhandling.CommandHandler;

public class MessagingRoutes {
    @Consume("jms:queue:orders")
    public void onCamelOrder(String body) {
        producerTemplate.sendBody("jms:queue:audit", body);
    }

    @PulsarListener(topics = "persistent://public/default/payments")
    public void onPayment(String msg) {
        pulsarTemplate.send("persistent://public/default/receipts", msg);
    }

    @CommandHandler
    public void handle(CreateOrderCommand cmd) {
        eventGateway.publish(new OrderCreatedEvent());
    }
}
"#;
    let parsed = parse_via_uast("MessagingRoutes.java", code);
    assert!(
        has_ref(&parsed, RelationshipKind::SubscribesTo, "camel:jms:queue:orders"),
        "refs: {:?}",
        parsed.unresolved_refs
    );
    assert!(has_ref(
        &parsed,
        RelationshipKind::PublishesTo,
        "camel:jms:queue:audit"
    ));
    assert!(has_ref(
        &parsed,
        RelationshipKind::SubscribesTo,
        "pulsar:persistent://public/default/payments"
    ));
    assert!(has_ref(
        &parsed,
        RelationshipKind::PublishesTo,
        "pulsar:persistent://public/default/receipts"
    ));
    assert!(has_ref(&parsed, RelationshipKind::SubscribesTo, "axon:"));
    assert!(has_ref(
        &parsed,
        RelationshipKind::PublishesTo,
        "axon:OrderCreatedEvent"
    ));
}

// ============================================================================
// Phase2LibraryExpansionTests.cs (4)
// ============================================================================

#[test]
fn typescript_hono_trpc_remix_and_graphql_yoga_create_endpoints_and_calls() {
    let code = r#"import { Hono } from "hono";
import { initTRPC } from "@trpc/server";
import { json } from "@remix-run/node";
import { createYoga } from "graphql-yoga";

const app = new Hono();
app.get("/api/health", handleHealth);

export const appRouter = router({
  getUser: publicProcedure.query(() => null),
});

export async function loader() {
  trpc.user.byId.useQuery("1");
  return json({});
}

const yoga = createYoga({});
"#;
    let parsed = parse_via_uast("routes.ts", code);
    assert!(has_ref(&parsed, RelationshipKind::Exposes, "/api/health"));
    assert!(has_ref(&parsed, RelationshipKind::Exposes, "/trpc/getUser"));
    assert!(has_ref(&parsed, RelationshipKind::Exposes, "/loader"));
    assert!(has_ref(&parsed, RelationshipKind::Exposes, "GRAPHQL:/graphql"));
    assert!(has_ref(&parsed, RelationshipKind::Calls, "trpc:user.byId"));
}

#[test]
fn python_litestar_and_strawberry_graphql_create_endpoints() {
    let code = r#"from litestar import get
import strawberry

@get("/books")
async def list_books() -> list[str]:
    return []

@strawberry.type
class Query:
    @strawberry.field
    def current_user(self) -> str:
        return "alice"
"#;
    let parsed = parse_via_uast("api.py", code);
    assert!(has_ref(&parsed, RelationshipKind::Exposes, "/books"));
    assert!(has_ref(
        &parsed,
        RelationshipKind::Exposes,
        "GRAPHQL:FIELD:current_user"
    ));
    assert!(has_ref(&parsed, RelationshipKind::Triggers, "list_books"));
}

#[test]
fn go_gozero_gqlgen_and_centrifuge_emit_endpoints_and_messages() {
    let code = r#"package main

import (
    "github.com/zeromicro/go-zero/zrpc"
    "github.com/99designs/gqlgen/graphql/handler"
    "github.com/centrifugal/centrifuge"
)

func boot(node *centrifuge.Node) {
    srv := handler.NewDefaultServer(schema)
    cli := zrpc.MustNewClient(conf)
    node.Publish("chat:general", data)
}
"#;
    let parsed = parse_via_uast("main.go", code);
    assert!(has_ref(&parsed, RelationshipKind::Exposes, "GRAPHQL /graphql"));
    assert!(has_ref(&parsed, RelationshipKind::ServiceCall, "zrpc"));
    assert!(has_ref(
        &parsed,
        RelationshipKind::PublishesTo,
        "ws:chat:general"
    ));
}

#[test]
fn csharp_azure_functions_and_java_openfeign_emit_nodes_and_edges() {
    let cs_code = r#"using Microsoft.Azure.Functions.Worker;

public class OrderFunctions
{
    [Function("ProcessOrder")]
    public void Run([ServiceBusTrigger("orders-queue")] string msg)
    {
    }
}
"#;
    let cs = parse_via_uast("OrderFunctions.cs", cs_code);
    assert!(
        has_ref(&cs, RelationshipKind::Exposes, "/azure-func/ProcessOrder"),
        "nodes: {:?}, refs: {:?}",
        cs.nodes,
        cs.unresolved_refs
    );
    assert!(
        has_ref(&cs, RelationshipKind::SubscribesTo, "servicebus:orders-queue"),
        "refs: {:?}",
        cs.unresolved_refs
    );

    let java_code = r#"package com.example;
import org.springframework.cloud.openfeign.FeignClient;

@FeignClient(name = "billing-service", path = "/v1/invoices")
public interface BillingClient {
}
"#;
    let java = parse_via_uast("BillingClient.java", java_code);
    assert!(java.nodes.iter().any(|n| {
        n.kind == NodeKind::ExternalService && n.name.contains("billing-service")
    }));
}

// ============================================================================
// Phase3To5LibraryExpansionTests.cs (3)
// ============================================================================

#[test]
fn phase3_orms_and_sql_mappers_emit_database_references() {
    let py = parse_via_uast(
        "models.py",
        r#"from tortoise import models
import motor.motor_asyncio

class Account(models.Model):
    pass

async def load_data(db):
    await Account.filter(active=True)
    await db.users.find_one({"id": 1})
"#,
    );
    assert!(has_ref(&py, RelationshipKind::PersistedIn, "accounts"));
    assert!(has_ref(&py, RelationshipKind::UsesDb, "mongodb"));

    let go = parse_via_uast(
        "repo.go",
        r#"package repo

import (
    "github.com/jmoiron/sqlx"
    "github.com/uptrace/bun"
)

func query(db *sqlx.DB, bunDb *bun.DB) {
    db.Select(&users, "SELECT * FROM accounts")
    bunDb.NewSelect()
}
"#,
    );
    assert!(has_ref(&go, RelationshipKind::DependsOn, "accounts"));
    assert!(has_ref(&go, RelationshipKind::UsesDb, "bun:sql"));

    let cs = parse_via_uast(
        "OrderRepo.cs",
        r#"using Marten;

public class OrderRepo
{
    public void Save(IDocumentSession session)
    {
        session.Store(new object());
        session.Events.Append("stream-1", new object());
    }
}
"#,
    );
    assert!(
        has_ref(&cs, RelationshipKind::UsesDb, "marten:postgres"),
        "cs nodes: {:?}, refs: {:?}",
        cs.nodes,
        cs.unresolved_refs
    );
    // Marten `session.Events.Append` writes to PostgreSQL (`mt_events`) and must not emit
    // method names like `"Append"` as bogus message-broker Topic nodes.
    assert!(
        !has_ref(&cs, RelationshipKind::PublishesTo, "marten-events:Append"),
        "cs refs should not emit method name as Topic: {:?}",
        cs.unresolved_refs
    );

    let ts = parse_via_uast(
        "repo.ts",
        r#"import { Kysely } from "kysely";
import { EntityManager } from "@mikro-orm/core";

export async function fetchInvoices(db: Kysely<any>, em: EntityManager) {
    await db.selectFrom("invoices").execute();
    await em.find("Customer", {});
}
"#,
    );
    assert!(has_ref(&ts, RelationshipKind::UsesDb, "invoices"));
    assert!(has_ref(&ts, RelationshipKind::UsesDb, "mikro-orm"));
}

#[test]
fn phase4_cloud_sdks_resilience_and_observability_emit_edges() {
    let cs = parse_via_uast(
        "CloudWorker.cs",
        r#"using Amazon.S3;
using Polly;
using OpenTelemetry;

public class CloudWorker
{
    public void Execute(IAmazonS3 s3, ActivitySource source)
    {
        s3.PutObjectAsync(null);
        policy.WaitAndRetryAsync(3);
        source.StartActivity("op");
    }
}
"#,
    );
    assert!(
        has_ref(&cs, RelationshipKind::DependsOn, "aws:s3"),
        "cs refs: {:?}",
        cs.unresolved_refs
    );
    assert!(
        cs.nodes
            .iter()
            .any(|n| n.kind == NodeKind::Policy && n.name == "polly:WaitAndRetryAsync")
            && cs
                .edges
                .iter()
                .any(|e| e.kind == RelationshipKind::GuardedBy),
        "expected Polly Policy + GuardedBy edge, got nodes={:?}, edges={:?}",
        cs.nodes,
        cs.edges
    );
    assert!(
        cs.nodes
            .iter()
            .any(|n| n.kind == NodeKind::Telemetry && n.name == "otel:StartActivity")
            && cs
                .edges
                .iter()
                .any(|e| e.kind == RelationshipKind::EmitsTelemetry),
        "expected OpenTelemetry Telemetry + EmitsTelemetry edge, got nodes={:?}, edges={:?}",
        cs.nodes,
        cs.edges
    );

    let py = parse_via_uast(
        "cloud.py",
        r#"import boto3

def upload(sqs_client):
    s3 = boto3.client("s3")
    sqs_client.send_message(QueueUrl="q", MessageBody="hi")
"#,
    );
    assert!(has_ref(&py, RelationshipKind::DependsOn, "aws:s3"));
    assert!(has_ref(&py, RelationshipKind::PublishesTo, "aws-sqs:q"));

    let go = parse_via_uast(
        "cloud.go",
        r#"package cloud

import "github.com/aws/aws-sdk-go-v2/service/s3"

func put(client *s3.Client) {
    client.PutObject(ctx, nil)
}
"#,
    );
    assert!(has_ref(&go, RelationshipKind::DependsOn, "aws:s3"));
}

#[test]
fn phase5_temporal_and_ai_sdks_emit_workflow_and_llm_edges() {
    let ts = parse_via_uast(
        "workflow.ts",
        r#"import { proxyActivities, executeChild } from "@temporalio/workflow";
import { generateText } from "ai";

export async function orderWorkflow() {
    const acts = proxyActivities();
    await executeChild("paymentWorkflow");
    await generateText({ model: "gpt-4o", prompt: "hi" });
}
"#,
    );
    assert!(has_ref(
        &ts,
        RelationshipKind::PublishesTo,
        "temporal:activities"
    ));
    assert!(has_ref(
        &ts,
        RelationshipKind::PublishesTo,
        "temporal:paymentWorkflow"
    ));
    assert!(has_ref(&ts, RelationshipKind::Calls, "llm:generateText"));

    let py = parse_via_uast(
        "workflow.py",
        r#"from temporalio import activity, workflow
import openai

@activity.defn
async def charge_card() -> None:
    pass

async def run_agent(client):
    await workflow.execute_activity(charge_card)
    await client.chat.completions.create(model="gpt-4o")
"#,
    );
    assert!(has_ref(
        &py,
        RelationshipKind::SubscribesTo,
        "temporal:charge_card"
    ));
    assert!(has_ref(
        &py,
        RelationshipKind::PublishesTo,
        "temporal:charge_card"
    ));
    assert!(has_ref(&py, RelationshipKind::Calls, "llm:openai"));

    let go = parse_via_uast(
        "workflow.go",
        r#"package wf

import "go.temporal.io/sdk/workflow"

func Run(ctx workflow.Context, w Worker) {
    w.RegisterActivity(ChargeCard)
    workflow.ExecuteActivity(ctx, ChargeCard)
}
"#,
    );
    assert!(has_ref(
        &go,
        RelationshipKind::SubscribesTo,
        "temporal:ChargeCard"
    ));
    assert!(has_ref(
        &go,
        RelationshipKind::PublishesTo,
        "temporal:ChargeCard"
    ));
}

// ============================================================================
// Wave2LibraryExpansionTests.cs (5)
// ============================================================================

#[test]
fn wave2_phase1_messaging_and_orchestration_emit_broker_references() {
    let cs = parse_via_uast(
        "OrderPlacedHandler.cs",
        r#"using NServiceBus;
using Dapr.Client;

public class OrderPlacedHandler : IHandleMessages<OrderPlaced>
{
    public async Task Handle(OrderPlaced message, DaprClient dapr)
    {
        await dapr.PublishEventAsync("orders.confirmed", message);
    }
}
"#,
    );
    assert!(
        has_ref(&cs, RelationshipKind::SubscribesTo, "OrderPlaced"),
        "cs refs: {:?}",
        cs.unresolved_refs
    );
    assert!(
        has_ref(&cs, RelationshipKind::PublishesTo, "orders.confirmed"),
        "cs refs: {:?}",
        cs.unresolved_refs
    );

    let java = parse_via_uast(
        "OrderVerticle.java",
        r#"import io.vertx.core.Vertx;
import io.vertx.ext.web.Router;

public class OrderVerticle {
    public void start(Vertx vertx, Router router) {
        router.get("/api/vertx/orders");
        vertx.eventBus().publish("orders.created", "payload");
    }
}
"#,
    );
    assert!(has_ref(
        &java,
        RelationshipKind::Exposes,
        "/api/vertx/orders"
    ));
    assert!(has_ref(
        &java,
        RelationshipKind::PublishesTo,
        "orders.created"
    ));

    let py = parse_via_uast(
        "stream_app.py",
        r#"from faststream import FastStream

@broker.subscriber("payments.in")
async def handle_payment(msg):
    await broker.publish(msg, "payments.out")
"#,
    );
    assert!(has_ref(&py, RelationshipKind::SubscribesTo, "payments.in"));
    assert!(has_ref(&py, RelationshipKind::PublishesTo, "payments.out"));

    let go = parse_via_uast(
        "dapr_app.go",
        r#"package main
import "github.com/dapr/go-sdk/client"

func publishOrder(c client.Client) {
    c.PublishEvent(ctx, "pubsub", "orders.shipped", data)
    c.SaveState(ctx, "statestore", "key", data, nil)
}
"#,
    );
    assert!(has_ref(&go, RelationshipKind::PublishesTo, "orders.shipped"));
    assert!(has_ref(&go, RelationshipKind::UsesDb, "dapr_state_store"));
}

#[test]
fn wave2_phase2_web_routers_gateways_and_meta_frameworks_emit_endpoints() {
    let cs = parse_via_uast(
        "CreateInvoiceEndpoint.cs",
        r#"using FastEndpoints;
using Carter;

public class CreateInvoiceEndpoint : EndpointWithoutRequest
{
    public override void Configure()
    {
        Post("/api/invoices/create");
    }
    public void AddRoutes(IEndpointRouteBuilder app)
    {
        app.MapGet("/api/invoices/list", () => {});
    }
}
"#,
    );
    assert!(
        has_ref(&cs, RelationshipKind::Exposes, "POST:/api/invoices/create"),
        "cs nodes: {:?}, refs: {:?}",
        cs.nodes,
        cs.unresolved_refs
    );
    assert!(
        has_ref(&cs, RelationshipKind::Exposes, "GET:/api/invoices/list"),
        "cs nodes: {:?}, refs: {:?}",
        cs.nodes,
        cs.unresolved_refs
    );

    let kt = parse_via_uast(
        "BillingService.kt",
        r#"import org.http4k.core.Method.GET
import org.http4k.routing.bind
import org.http4k.routing.routes
import io.grpc.kotlin.AbstractCoroutineServerImpl

class BillingService : BillingGrpcKt.BillingCoroutineImplBase() {
    val app = routes("/api/http4k/ping" bind GET to { Response(OK) })
}
"#,
    );
    assert!(has_ref(&kt, RelationshipKind::Exposes, "GET:/api/http4k/ping"));
    assert!(has_ref(&kt, RelationshipKind::Exposes, "GRPC:/Billing"));

    let ts = parse_via_uast(
        "worker.ts",
        r#"import { Hono } from '@cloudflare/workers-types';
import useSWR from 'swr';

export default {
    async fetch(req, env) {
        await env.DB.prepare("SELECT * FROM users");
        await env.QUEUE.send({ id: 1 });
    }
};

export function useProfile() {
    return useSWR('/api/v1/profile');
}
"#,
    );
    assert!(has_ref(&ts, RelationshipKind::UsesDb, "cloudflare_d1"));
    assert!(has_ref(
        &ts,
        RelationshipKind::PublishesTo,
        "cloudflare-worker-queue"
    ));
    assert!(has_ref(&ts, RelationshipKind::Calls, "/api/v1/profile"));

    let go = parse_via_uast(
        "router.go",
        r#"package main
import "github.com/gorilla/mux"

func setupRouter(r *mux.Router) {
    r.HandleFunc("/api/v2/customers", handleCustomers)
}
"#,
    );
    assert!(has_ref(
        &go,
        RelationshipKind::Exposes,
        "ALL:/api/v2/customers"
    ));
}

#[test]
fn wave2_phase3_databases_baas_and_vector_stores_emit_table_references() {
    let cs = parse_via_uast(
        "CosmosRepo.cs",
        r#"using Azure.Messaging.ServiceBus;
using Microsoft.Azure.Cosmos;

public class CosmosRepo
{
    public void Run(ServiceBusClient sb, CosmosClient cosmos)
    {
        sb.CreateSender("billing-events");
        cosmos.GetContainer("BillingDb", "Invoices");
    }
}
"#,
    );
    assert!(
        has_ref(&cs, RelationshipKind::PublishesTo, "billing-events"),
        "cs refs: {:?}",
        cs.unresolved_refs
    );
    assert!(
        has_ref(&cs, RelationshipKind::UsesDb, "Invoices"),
        "cs nodes: {:?}, refs: {:?}",
        cs.nodes,
        cs.unresolved_refs
    );

    let java = parse_via_uast(
        "LedgerDao.java",
        r#"import org.jooq.DSLContext;
import org.redisson.api.RedissonClient;

public class LedgerDao {
    public void query(DSLContext dsl, RedissonClient redisson) {
        dsl.selectFrom("ledger_entries");
        redisson.getMap("session_cache");
    }
}
"#,
    );
    assert!(has_ref(&java, RelationshipKind::UsesDb, "ledger_entries"));
    assert!(has_ref(&java, RelationshipKind::UsesDb, "session_cache"));

    let ts = parse_via_uast(
        "supabaseRepo.ts",
        r#"import { createClient } from '@supabase/supabase-js';

export async function loadSubscriptions(supabase) {
    return await supabase.from('subscriptions').select('*');
}
"#,
    );
    assert!(has_ref(&ts, RelationshipKind::UsesDb, "subscriptions"));

    let py = parse_via_uast(
        "vector_repo.py",
        r#"from qdrant_client import QdrantClient

def search_embeddings(client: QdrantClient):
    client.search("document_embeddings", [0.1, 0.2])
"#,
    );
    assert!(has_ref(&py, RelationshipKind::UsesDb, "document_embeddings"));
}

#[test]
fn wave2_phase4_ai_agents_di_containers_and_observability_emit_semantic_references() {
    let cs = parse_via_uast(
        "OrderAgent.cs",
        r#"using Microsoft.SemanticKernel;

public class OrderAgent
{
    public async Task AskAsync(Kernel kernel)
    {
        await kernel.InvokePromptAsync("Summarize order");
    }
}
"#,
    );
    assert!(
        has_ref(&cs, RelationshipKind::Calls, "llm:semantic-kernel"),
        "cs refs: {:?}",
        cs.unresolved_refs
    );

    let kt = parse_via_uast(
        "AppModule.kt",
        r#"import dagger.Binds
import io.mockk.mockk

abstract class AppModule {
    @Binds
    abstract fun bindRepo(impl: SqlUserRepository): UserRepository

    val mockSvc = mockk<PaymentGateway>()
}
"#,
    );
    assert!(has_ref(
        &kt,
        RelationshipKind::DependsOn,
        "SqlUserRepository"
    ));
    assert!(has_ref(&kt, RelationshipKind::Calls, "PaymentGateway"));

    let go = parse_via_uast(
        "boot.go",
        r#"package main
import (
    "go.uber.org/fx"
    "github.com/casbin/casbin/v2"
    "github.com/prometheus/client_golang/prometheus/promhttp"
)

func boot(e *casbin.Enforcer) {
    fx.Provide(NewOrderService)
    e.Enforce("alice", "orders", "read")
    promhttp.Handler()
}
"#,
    );
    assert!(has_ref(&go, RelationshipKind::DependsOn, "NewOrderService"));
    assert!(has_ref(&go, RelationshipKind::UsesDb, "casbin_rule"));
    assert!(has_ref(&go, RelationshipKind::Exposes, "GET:/metrics"));
}

#[test]
fn wave2_fused_declarative_enterprise_order_service_emits_all_semantic_edges() {
    let cs_workload = r#"using FastEndpoints;
using Carter;
using Dapr.Client;
using Azure.Messaging.ServiceBus;
using Microsoft.Azure.Cosmos;
using Microsoft.SemanticKernel;

public class EnterpriseOrderService : EndpointWithoutRequest, IHandleMessages<OrderPlaced>
{
    public override void Configure()
    {
        Post("/api/orders/create");
        Get("/api/orders/status");
    }

    public void AddRoutes(IEndpointRouteBuilder app)
    {
        app.MapGet("/api/orders/list", () => {});
        app.MapPost("/api/orders/archive", () => {});
        app.MapReverseProxy();
    }

    public async Task ProcessOrderAsync(
        OrderPlaced msg,
        DaprClient dapr,
        ServiceBusClient sb,
        CosmosClient cosmos,
        Kernel kernel,
        IBus rebus)
    {
        await dapr.PublishEventAsync("orders.confirmed", msg);
        sb.CreateSender("billing-events");
        cosmos.GetContainer("BillingDb", "Invoices");
        await kernel.InvokePromptAsync("Summarize order risk");
        await rebus.Publish("orders.audit");
    }
}
"#;
    let cs = parse_via_uast("EnterpriseOrderService.cs", cs_workload);
    for expected in [
        "POST:/api/orders/create",
        "GET:/api/orders/status",
        "GET:/api/orders/list",
        "POST:/api/orders/archive",
    ] {
        assert!(
            has_ref(&cs, RelationshipKind::Exposes, expected),
            "missing Exposes `{expected}`: nodes={:?}, refs={:?}",
            cs.nodes,
            cs.unresolved_refs
        );
    }
    assert!(has_ref(&cs, RelationshipKind::SubscribesTo, "OrderPlaced"));
    assert!(has_ref(&cs, RelationshipKind::PublishesTo, "orders.confirmed"));
    assert!(has_ref(&cs, RelationshipKind::PublishesTo, "billing-events"));
    assert!(has_ref(&cs, RelationshipKind::UsesDb, "Invoices"));
    assert!(has_ref(&cs, RelationshipKind::Calls, "llm:semantic-kernel"));
    assert!(has_ref(&cs, RelationshipKind::PublishesTo, "orders.audit"));
    assert!(has_ref(&cs, RelationshipKind::Calls, "yarp:reverse-proxy"));
}
