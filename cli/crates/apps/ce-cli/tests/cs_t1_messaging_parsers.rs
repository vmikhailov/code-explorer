//! Port of `MessagingParsersTests.cs` (14 behavioral tests).
//!
//! Tests MassTransit, MediatR, KafkaFlow, EventBus (C#), Go RabbitMQ/GCP PubSub,
//! and TypeScript RabbitMQ/GCP PubSub messaging extraction, constant resolution,
//! and false-positive parameter/type-annotation/URL filtering.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::LazyLock;
use std::sync::atomic::{AtomicU64, Ordering};

use ce_indexing::{IndexOptions, IndexerV2, SemanticsRegistry};
use ce_parser_common::CommonPlatform;
use ce_parser_dotnet::DotnetPlatform;
use ce_parser_go::GoPlatform;
use ce_parser_infra::InfraPlatform;
use ce_parser_js::JsPlatform;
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
    parsers.register_platform(&GoPlatform);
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
            "ce2_t1_msgp_{tag}_{}_{}",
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

fn query_strings(store: &GraphStore, cypher: &str) -> Vec<String> {
    let empty = BTreeMap::new();
    store
        .execute_cypher(cypher, &empty)
        .unwrap_or_else(|e| panic!("cypher failed: {cypher}: {e}"))
        .rows
        .iter()
        .map(|r| str_cell(&r[0]))
        .collect()
}

fn query_pairs(store: &GraphStore, cypher: &str) -> Vec<(String, String)> {
    let empty = BTreeMap::new();
    store
        .execute_cypher(cypher, &empty)
        .unwrap_or_else(|e| panic!("cypher failed: {cypher}: {e}"))
        .rows
        .iter()
        .map(|r| (str_cell(&r[0]), str_cell(&r[1])))
        .collect()
}

#[test]
fn test_masstransit_library_parser_consumer_and_publish() {
    let ws = TempWorkspace::new("masstransit");
    ws.write(
        "OrderSvc.csproj",
        r#"<Project Sdk="Microsoft.NET.Sdk"><ItemGroup><PackageReference Include="MassTransit" Version="8.0.0" /></ItemGroup></Project>"#,
    );
    ws.write(
        "OrderConsumer.cs",
        r#"
using MassTransit;
using System.Threading.Tasks;

namespace MyApp.Consumers;

public record SubmitOrder(string OrderId);
public record OrderSubmitted(string OrderId);

public class SubmitOrderConsumer : IConsumer<SubmitOrder>
{
    public async Task Consume(ConsumeContext<SubmitOrder> context)
    {
        await context.Publish<OrderSubmitted>(new OrderSubmitted(context.Message.OrderId));
    }
}
"#,
    );
    let store = ws.scan();

    let endpoints = query_pairs(
        &store,
        "MATCH (e:Endpoint) RETURN e.name, e.protocol",
    );
    assert!(
        !endpoints.iter().any(|(_, p)| p.eq_ignore_ascii_case("MESSAGE")),
        "Message consumers must not emit duplicate Endpoint(protocol=MESSAGE), got: {endpoints:?}"
    );
    let entrypoints = query_pairs(
        &store,
        "MATCH (ep:EntryPoint) RETURN ep.name, coalesce(ep.kind, '')",
    );
    assert!(
        entrypoints
            .iter()
            .any(|(n, k)| k == "message-consumer" && n.contains("SubmitOrder")),
        "Expected MassTransit message-consumer EntryPoint for SubmitOrder, got: {entrypoints:?}"
    );

    let sub_targets = query_strings(
        &store,
        "MATCH ()-[:SUBSCRIBES_TO|HANDLES_EVENT|HANDLES_COMMAND]->(t) RETURN t.name",
    );
    assert!(
        sub_targets.iter().any(|n| n.contains("SubmitOrder")),
        "Expected SUBSCRIBES_TO for SubmitOrder, got: {sub_targets:?}"
    );

    let pub_targets = query_strings(&store, "MATCH ()-[:PUBLISHES_TO]->(t) RETURN t.name");
    assert!(
        pub_targets.iter().any(|n| n.contains("OrderSubmitted")),
        "Expected PUBLISHES_TO for OrderSubmitted, got: {pub_targets:?}"
    );
}

#[test]
fn test_mediatr_library_parser_request_handler_and_notification_handler() {
    let ws = TempWorkspace::new("mediatr");
    ws.write(
        "UsersSvc.csproj",
        r#"<Project Sdk="Microsoft.NET.Sdk"><ItemGroup><PackageReference Include="MediatR" Version="12.0.0" /></ItemGroup></Project>"#,
    );
    ws.write(
        "CreateUserHandler.cs",
        r#"
using MediatR;
using System.Threading;
using System.Threading.Tasks;

namespace MyApp.Features;

public record CreateUserCommand(string Username) : IRequest<string>;
public record UserCreatedEvent(string Username) : INotification;

public class CreateUserHandler : IRequestHandler<CreateUserCommand, string>
{
    private readonly IMediator _mediator;

    public CreateUserHandler(IMediator mediator) => _mediator = mediator;

    public async Task<string> Handle(CreateUserCommand request, CancellationToken cancellationToken)
    {
        await _mediator.Publish(new UserCreatedEvent(request.Username), cancellationToken);
        return "ok";
    }
}

public class UserCreatedNotificationHandler : INotificationHandler<UserCreatedEvent>
{
    public Task Handle(UserCreatedEvent notification, CancellationToken cancellationToken)
    {
        return Task.CompletedTask;
    }
}
"#,
    );
    let store = ws.scan();

    let types = query_strings(&store, "MATCH (t:Type) RETURN t.name");
    assert!(
        types.iter().any(|t| t == "CreateUserHandler")
            && types.iter().any(|t| t == "UserCreatedNotificationHandler"),
        "Expected MediatR handler Type nodes, got: {types:?}"
    );

    let sub_targets = query_strings(
        &store,
        "MATCH ()-[:SUBSCRIBES_TO|HANDLES_COMMAND|HANDLES_EVENT]->(t) RETURN t.name",
    );
    assert!(
        sub_targets.iter().any(|n| n.contains("CreateUserCommand")),
        "Expected subscription/handler link for CreateUserCommand, got: {sub_targets:?}"
    );
    assert!(
        sub_targets.iter().any(|n| n.contains("UserCreatedEvent")),
        "Expected subscription/handler link for UserCreatedEvent, got: {sub_targets:?}"
    );

    let pub_targets = query_strings(&store, "MATCH ()-[:PUBLISHES_TO]->(t) RETURN t.name");
    assert!(
        pub_targets.iter().any(|n| n.contains("UserCreatedEvent")),
        "Expected PUBLISHES_TO for UserCreatedEvent, got: {pub_targets:?}"
    );

    // MediatR is in-process CQRS: it must emit ZERO `Topic` nodes and represent commands/events
    // strictly as L4 `Message` nodes.
    let topics = query_strings(&store, "MATCH (t:Topic) RETURN t.name");
    assert!(
        topics.is_empty(),
        "MediatR (in-process) must not emit any Topic nodes, got: {topics:?}"
    );
    let messages = query_strings(&store, "MATCH (m:Message) RETURN m.name");
    assert!(
        messages.iter().any(|n| n.contains("CreateUserCommand"))
            && messages.iter().any(|n| n.contains("UserCreatedEvent")),
        "MediatR must emit L4 Message nodes for CreateUserCommand and UserCreatedEvent, got: {messages:?}"
    );
}

#[test]
fn test_kafkaflow_library_parser_consumer_and_produce() {
    let ws = TempWorkspace::new("kafkaflow");
    ws.write(
        "KafkaSvc.csproj",
        r#"<Project Sdk="Microsoft.NET.Sdk"><ItemGroup><PackageReference Include="KafkaFlow" Version="3.0.0" /></ItemGroup></Project>"#,
    );
    ws.write(
        "OrderDirectiveHandler.cs",
        r#"
using KafkaFlow;
using System.Threading.Tasks;

namespace MyApp.Handlers;

public record OrderDirectiveMessage(string DirectiveId);

public class OrderDirectiveHandler : IMessageHandler<OrderDirectiveMessage>
{
    public async Task Handle(IMessageContext context, OrderDirectiveMessage message)
    {
        await Task.CompletedTask;
    }
}
"#,
    );
    let store = ws.scan();

    let endpoints = query_pairs(&store, "MATCH (e:Endpoint) RETURN e.name, e.protocol");
    assert!(
        !endpoints.iter().any(|(_, p)| p.eq_ignore_ascii_case("MESSAGE")),
        "Message consumers must not emit duplicate Endpoint(protocol=MESSAGE), got: {endpoints:?}"
    );
    let entrypoints = query_pairs(
        &store,
        "MATCH (ep:EntryPoint) RETURN ep.name, coalesce(ep.kind, '')",
    );
    assert!(
        entrypoints
            .iter()
            .any(|(n, k)| k == "message-consumer" && n.contains("OrderDirectiveMessage")),
        "Expected KafkaFlow message-consumer EntryPoint for OrderDirectiveMessage, got: {entrypoints:?}"
    );

    let sub_targets = query_strings(
        &store,
        "MATCH ()-[:SUBSCRIBES_TO|HANDLES_EVENT|HANDLES_COMMAND]->(t) RETURN t.name",
    );
    assert!(
        sub_targets.iter().any(|n| n.contains("OrderDirectiveMessage")),
        "Expected SUBSCRIBES_TO for OrderDirectiveMessage, got: {sub_targets:?}"
    );
}

#[test]
fn test_go_rabbitmq_parser_publish_and_consume() {
    let ws = TempWorkspace::new("go_rabbit");
    ws.write(
        "go.mod",
        "module rabbit-svc\n\ngo 1.22\n\nrequire github.com/rabbitmq/amqp091-go v1.9.0\n",
    );
    ws.write(
        "rabbit_service.go",
        r#"
package main

import (
    "context"
    amqp "github.com/rabbitmq/amqp091-go"
)

func RunRabbit(ctx context.Context, ch *amqp.Channel) {
    ch.Publish("", "orders_queue", false, false, amqp.Publishing{})
    ch.Consume("orders_queue", "", true, false, false, false, nil)
    ch.Consume("impression_queue", "", true, false, false, false, nil)
}
"#,
    );
    let store = ws.scan();

    let pubs = query_strings(&store, "MATCH ()-[:PUBLISHES_TO]->(t:Topic) RETURN t.name");
    assert!(
        pubs.iter().any(|n| n == "orders_queue"),
        "Expected PUBLISHES_TO orders_queue, got: {pubs:?}"
    );

    let subs = query_strings(&store, "MATCH ()-[:SUBSCRIBES_TO]->(t:Topic) RETURN t.name");
    assert!(
        subs.iter().any(|n| n == "orders_queue"),
        "Expected SUBSCRIBES_TO orders_queue, got: {subs:?}"
    );
    assert!(
        subs.iter().any(|n| n == "impression_queue"),
        "Expected SUBSCRIBES_TO impression_queue via ch.Consume, got: {subs:?}"
    );
}

#[test]
fn test_go_pubsub_parser_publish_and_subscribe() {
    let ws = TempWorkspace::new("go_pubsub");
    ws.write(
        "go.mod",
        "module pubsub-svc\n\ngo 1.22\n\nrequire cloud.google.com/go/pubsub v1.33.0\n",
    );
    ws.write(
        "pubsub_service.go",
        r#"
package main

import (
    "context"
    "cloud.google.com/go/pubsub"
)

type WorkerDef struct {
    TopicID string
    SubID   string
}

func RunPubSub(ctx context.Context, client *pubsub.Client) {
    topic := client.Topic("events_topic")
    topic.Publish(ctx, &pubsub.Message{Data: []byte("hello")})
    sub := client.Subscription("events_sub")
    _ = sub

    worker := WorkerDef{
        TopicID: "streaming_topic",
        SubID:   "streaming_sub",
    }
    _ = worker
}
"#,
    );
    let store = ws.scan();

    let pubs = query_strings(&store, "MATCH ()-[:PUBLISHES_TO]->(t:Topic) RETURN t.name");
    assert!(
        pubs.iter().any(|n| n == "events_topic"),
        "Expected PUBLISHES_TO events_topic, got: {pubs:?}"
    );

    let subs = query_strings(&store, "MATCH ()-[:SUBSCRIBES_TO]->(t:Topic) RETURN t.name");
    assert!(
        subs.iter().any(|n| n == "events_sub"),
        "Expected SUBSCRIBES_TO events_sub, got: {subs:?}"
    );
    assert!(
        subs.iter().any(|n| n == "streaming_topic"),
        "Expected SUBSCRIBES_TO streaming_topic from WorkerDef, got: {subs:?}"
    );
}

#[test]
fn test_go_pubsub_parser_ensure_subscription_does_not_publish() {
    let ws = TempWorkspace::new("go_pubsub_nopub");
    ws.write(
        "go.mod",
        "module subscriber-svc\n\ngo 1.22\n\nrequire cloud.google.com/go/pubsub v1.33.0\n",
    );
    ws.write(
        "subscriber.go",
        r#"
package main

import (
    "context"
    "cloud.google.com/go/pubsub"
)

func EnsureSubscription(ctx context.Context, client *pubsub.Client) {
    topic := client.Topic("incoming_events")
    sub := client.Subscription("incoming_sub")
    _, _ = client.CreateSubscription(ctx, "incoming_sub", pubsub.SubscriptionConfig{
        Topic: topic,
    })
    _ = sub
}
"#,
    );
    let store = ws.scan();

    let pubs = query_strings(&store, "MATCH ()-[:PUBLISHES_TO]->(t:Topic) RETURN t.name");
    assert!(
        pubs.is_empty(),
        "Expected NO PUBLISHES_TO when .Publish() is never called, got: {pubs:?}"
    );

    let subs = query_strings(&store, "MATCH ()-[:SUBSCRIBES_TO]->(t:Topic) RETURN t.name");
    assert!(
        subs.iter().any(|n| n == "incoming_sub"),
        "Expected SUBSCRIBES_TO incoming_sub, got: {subs:?}"
    );
}

#[test]
fn test_typescript_rabbitmq_wrapper_and_send_listen() {
    let ws = TempWorkspace::new("ts_rabbit");
    ws.write("package.json", r#"{"name": "rabbit-worker"}"#);
    ws.write(
        "rabbit-controller.ts",
        r#"
import { Rabbit } from './rabbit/rabbit';
import { RabbitQueue } from './rabbit/queue.rabbit';

const PA_PARTNER_QUEUE = 'PA_PARTNER_QUEUE';
let paPartnerQueue: RabbitQueue;

export async function rabbitKeepAlive() {
    const rabbit = await Rabbit.connect();
    paPartnerQueue = await rabbit.createQueue(PA_PARTNER_QUEUE);
    paPartnerQueue.listen((msg: string) => {});
}

export async function sendPartner() {
    await paPartnerQueue.send('hello');
}
"#,
    );
    let store = ws.scan();

    let subs = query_strings(&store, "MATCH ()-[:SUBSCRIBES_TO]->(t:Topic) RETURN t.name");
    assert!(
        subs.iter().any(|n| n == "PA_PARTNER_QUEUE"),
        "Expected SUBSCRIBES_TO PA_PARTNER_QUEUE, got: {subs:?}"
    );

    let pubs = query_strings(&store, "MATCH ()-[:PUBLISHES_TO]->(t:Topic) RETURN t.name");
    assert!(
        pubs.iter().any(|n| n == "PA_PARTNER_QUEUE"),
        "Expected PUBLISHES_TO PA_PARTNER_QUEUE via send, got: {pubs:?}"
    );
}

#[test]
fn test_typescript_gcp_pubsub_publish_and_subscribe() {
    let ws = TempWorkspace::new("ts_gcp");
    ws.write(
        "package.json",
        r#"{"name": "pubsub-app", "dependencies": {"@google-cloud/pubsub": "^4.0.0"}}"#,
    );
    ws.write(
        "pubsub-service.ts",
        r#"
import { PubSub, Message } from '@google-cloud/pubsub';

export const EVENT_BUS_TOPIC_NAME = 'event-bus-topic';

export class AppService {
    constructor(private pubSubService: any) {}

    async start() {
        await this.pubSubService.publishMessage({
            topicName: EVENT_BUS_TOPIC_NAME,
            data: { test: true }
        });

        this.pubSubService.subscribeToMessages('event-bus-topic-SUB', (msg: Message) => {});
        this.pubSubService.listenSubscription('CHANGE_DOMAIN_SUBSCRIPTION_NAME', (msg: any) => {});
    }
}
"#,
    );
    let store = ws.scan();

    let pubs = query_strings(&store, "MATCH ()-[:PUBLISHES_TO]->(t:Topic) RETURN t.name");
    assert!(
        pubs.iter()
            .any(|n| n == "event-bus-topic" || n == "EVENT_BUS_TOPIC_NAME"),
        "Expected PUBLISHES_TO event-bus-topic, got: {pubs:?}"
    );

    let subs = query_strings(&store, "MATCH ()-[:SUBSCRIBES_TO]->(t:Topic) RETURN t.name");
    assert!(
        subs.iter().any(|n| n == "event-bus-topic-SUB"),
        "Expected SUBSCRIBES_TO event-bus-topic-SUB, got: {subs:?}"
    );
    assert!(
        subs.iter().any(|n| n == "CHANGE_DOMAIN_SUBSCRIPTION_NAME"),
        "Expected SUBSCRIBES_TO CHANGE_DOMAIN_SUBSCRIPTION_NAME via listenSubscription, got: {subs:?}"
    );
}

#[test]
fn test_typescript_gcp_pubsub_constructor_config_and_field_resolution() {
    let ws = TempWorkspace::new("ts_gcp_cfg");
    ws.write(
        "package.json",
        r#"{"name": "rule-tree-svc", "dependencies": {"@google-cloud/pubsub": "^4.0.0"}}"#,
    );
    ws.write(
        "rule-tree.service.ts",
        r#"
import { PubSub, Topic } from '@google-cloud/pubsub';

export class RuleTreeService {
    private readonly ruleTreeTopic: Topic;
    private readonly topicName: string;

    constructor(
        private readonly pubsub: PubSub,
        private readonly configService: any
    ) {
        this.ruleTreeTopic = this.pubsub.topic(this.configService.getString('RULE_TREE_TOPIC'));
        this.topicName = this.configService.getString('EVENT_BUS_TOPIC_NAME');
    }

    async updateRules(payload: any) {
        await this.ruleTreeTopic.publishMessage({ json: payload });
        const customTopic = this.pubsub.topic(this.topicName);
        await customTopic.publish(Buffer.from(JSON.stringify(payload)));
    }
}
"#,
    );
    let store = ws.scan();

    let topics = query_strings(&store, "MATCH (t:Topic) RETURN t.name");
    assert!(
        !topics
            .iter()
            .any(|n| n.contains(": Topic") || n.contains(": string") || n == "Topic" || n == "string"),
        "Type annotations must never become topic names, got: {topics:?}"
    );

    let pubs = query_strings(&store, "MATCH ()-[:PUBLISHES_TO]->(t:Topic) RETURN t.name");
    assert!(
        pubs.iter()
            .any(|n| n == "RULE_TREE_TOPIC" || n == "rule-tree-topic"),
        "Expected PUBLISHES_TO for RULE_TREE_TOPIC, got: {pubs:?}"
    );
    assert!(
        pubs.iter()
            .any(|n| n == "EVENT_BUS_TOPIC_NAME" || n == "event-bus-topic"),
        "Expected PUBLISHES_TO for EVENT_BUS_TOPIC_NAME, got: {pubs:?}"
    );
}

#[test]
fn test_typescript_rabbitmq_ignores_type_annotations_and_urls() {
    let ws = TempWorkspace::new("ts_rabbit_bogus");
    ws.write(
        "package.json",
        r#"{"name": "legacy-queue-svc", "dependencies": {"amqplib": "^0.10.0"}}"#,
    );
    ws.write(
        "legacy-queue.ts",
        r#"
import { connect } from 'amqplib';

export class LegacyQueueService {
    private readonly queueName: string;

    constructor() {
        this.queueName = 'legacy_orders_queue';
    }

    async send() {
        const client = await connect('amqp://localhost');
        client.sendToQueue('https://wrong-url/queue', Buffer.from('hi'));
        client.sendToQueue(this.queueName, Buffer.from('valid'));
    }
}
"#,
    );
    let store = ws.scan();

    let topics = query_strings(&store, "MATCH (t:Topic) RETURN t.name");
    assert!(
        !topics
            .iter()
            .any(|n| n.contains("http://") || n.contains("https://") || n.contains(": string")),
        "URLs and type annotations must never become queue names, got: {topics:?}"
    );

    let pubs = query_strings(&store, "MATCH ()-[:PUBLISHES_TO]->(t:Topic) RETURN t.name");
    assert!(
        pubs.iter().any(|n| n == "legacy_orders_queue"),
        "Expected PUBLISHES_TO legacy_orders_queue, got: {pubs:?}"
    );
}

#[test]
fn test_typescript_messaging_never_creates_topics_from_method_parameters() {
    let ws = TempWorkspace::new("ts_param_reject");
    ws.write(
        "package.json",
        r#"{"name": "helper-svc", "dependencies": {"amqplib": "^0.10.0"}}"#,
    );
    ws.write(
        "helper.service.ts",
        r#"
import { connect } from 'amqplib';

export class HelperService {
    async setupQueue(queueName: string, options: any) {
        const client = await connect('amqp://localhost');
        client.sendToQueue(queueName, Buffer.from('payload'));
    }
}
"#,
    );
    let store = ws.scan();

    let topics = query_strings(&store, "MATCH (t:Topic) RETURN t.name");
    assert!(
        !topics
            .iter()
            .any(|n| n == "queueName" || n == "queue" || n == "string"),
        "Method parameters must NEVER become queue names, got: {topics:?}"
    );
}

#[test]
fn test_typescript_messaging_resolves_exported_constant_from_shared_file() {
    let ws = TempWorkspace::new("ts_crossfile_const");
    ws.write(
        "package.json",
        r#"{"name": "order-publisher", "dependencies": {"@google-cloud/pubsub": "^4.0.0"}}"#,
    );
    ws.write(
        "shared/topics.ts",
        "export const ORDER_COMPLETED_TOPIC = 'orders-completed-v2';\n",
    );
    ws.write(
        "publisher.ts",
        r#"
import { PubSub } from '@google-cloud/pubsub';
import { ORDER_COMPLETED_TOPIC } from './shared/topics';

export class OrderPublisher {
    constructor(private pubsub: PubSub) {}

    async publish() {
        await this.pubsub.topic(ORDER_COMPLETED_TOPIC).publishMessage({ json: {} });
    }
}
"#,
    );
    let store = ws.scan();

    let pubs = query_strings(&store, "MATCH ()-[:PUBLISHES_TO]->(t:Topic) RETURN t.name");
    assert!(
        pubs.iter().any(|n| n == "orders-completed-v2"),
        "Expected cross-file exported constant to resolve to orders-completed-v2, got: {pubs:?}"
    );
}

#[test]
fn test_eventbus_library_parser_consumer_and_publish() {
    let ws = TempWorkspace::new("eventbus");
    ws.write("EventsApp.csproj", r#"<Project Sdk="Microsoft.NET.Sdk"></Project>"#);
    ws.write(
        "OrderEvents.cs",
        r#"
using System.Threading.Tasks;

namespace MyApp.Events;

public record OrderStartedIntegrationEvent(string OrderId);

public interface IEventBus
{
    Task PublishAsync(object @event);
}

public interface IIntegrationEventHandler<in TIntegrationEvent>
{
    Task Handle(TIntegrationEvent @event);
}

public class OrderStartedIntegrationEventHandler : IIntegrationEventHandler<OrderStartedIntegrationEvent>
{
    private readonly IEventBus _eventBus;

    public OrderStartedIntegrationEventHandler(IEventBus eventBus)
    {
        _eventBus = eventBus;
    }

    public async Task Handle(OrderStartedIntegrationEvent @event)
    {
        var eventMessage = new OrderStartedIntegrationEvent(@event.OrderId);
        await _eventBus.PublishAsync(eventMessage);
    }
}
"#,
    );
    let store = ws.scan();

    let endpoints = query_pairs(&store, "MATCH (e:Endpoint) RETURN e.name, e.protocol");
    assert!(
        !endpoints.iter().any(|(_, p)| p.eq_ignore_ascii_case("MESSAGE")),
        "Message consumers must not emit duplicate Endpoint(protocol=MESSAGE), got: {endpoints:?}"
    );
    let entrypoints = query_pairs(
        &store,
        "MATCH (ep:EntryPoint) RETURN ep.name, coalesce(ep.kind, '')",
    );
    assert!(
        entrypoints
            .iter()
            .any(|(n, k)| k == "message-consumer" && n.contains("OrderStartedIntegrationEvent")),
        "Expected EventBus message-consumer EntryPoint for OrderStartedIntegrationEvent, got: {entrypoints:?}"
    );

    let sub_targets = query_strings(
        &store,
        "MATCH ()-[:SUBSCRIBES_TO|HANDLES_EVENT|HANDLES_COMMAND]->(t) RETURN t.name",
    );
    assert!(
        sub_targets
            .iter()
            .any(|n| n.contains("OrderStartedIntegrationEvent")),
        "Expected SUBSCRIBES_TO for OrderStartedIntegrationEvent, got: {sub_targets:?}"
    );

    let pub_targets = query_strings(&store, "MATCH ()-[:PUBLISHES_TO]->(t) RETURN t.name");
    assert!(
        pub_targets
            .iter()
            .any(|n| n.contains("OrderStartedIntegrationEvent")),
        "Expected PUBLISHES_TO for OrderStartedIntegrationEvent, got: {pub_targets:?}"
    );

    let topics = query_pairs(&store, "MATCH (t:Topic) RETURN t.name, t.broker_type");
    assert!(
        topics
            .iter()
            .any(|(n, b)| n == "OrderStartedIntegrationEvent" && b.eq_ignore_ascii_case("eventbus")),
        "Expected Topic OrderStartedIntegrationEvent with broker_type eventbus, got: {topics:?}"
    );
}

#[test]
fn test_eventbus_library_parser_add_subscription_and_ternary_publish() {
    let ws = TempWorkspace::new("eventbus_ternary");
    ws.write("OrdersApp.csproj", r#"<Project Sdk="Microsoft.NET.Sdk"></Project>"#);
    ws.write(
        "OrderProcessor.cs",
        r#"
using System.Threading.Tasks;

namespace MyApp.Events;

public class IntegrationEvent
{
    public string Id { get; set; } = "";
}

public class OrderPaymentSucceededIntegrationEvent : IntegrationEvent
{
    public string OrderId { get; set; }
    public OrderPaymentSucceededIntegrationEvent(string orderId) => OrderId = orderId;
}

public class OrderPaymentFailedIntegrationEvent : IntegrationEvent
{
    public string OrderId { get; set; }
    public OrderPaymentFailedIntegrationEvent(string orderId) => OrderId = orderId;
}

public class OrderStockConfirmedIntegrationEvent : IntegrationEvent
{
    public string OrderId { get; set; }
    public OrderStockConfirmedIntegrationEvent(string orderId) => OrderId = orderId;
}

public interface IIntegrationEventHandler<in TIntegrationEvent>
{
    Task Handle(TIntegrationEvent @event);
}

public interface IEventBus
{
    Task PublishAsync(object @event);
}

public interface IEventBusBuilder
{
    IEventBusBuilder AddSubscription<T, TH>();
}

public class OrderStatusChangedToStockConfirmedIntegrationEventHandler : IIntegrationEventHandler<OrderStatusChangedToStockConfirmedIntegrationEvent>
{
    private readonly IEventBus _eventBus;

    public OrderStatusChangedToStockConfirmedIntegrationEventHandler(IEventBus eventBus)
    {
        _eventBus = eventBus;
    }

    public void Configure(IEventBusBuilder builder)
    {
        builder.AddSubscription<OrderStockConfirmedIntegrationEvent, OrderStatusChangedToStockConfirmedIntegrationEventHandler>();
    }

    public async Task Handle(OrderStatusChangedToStockConfirmedIntegrationEvent @event)
    {
        IntegrationEvent orderPaymentIntegrationEvent;

        if (true)
        {
            orderPaymentIntegrationEvent = new OrderPaymentSucceededIntegrationEvent(@event.OrderId);
        }
        else
        {
            orderPaymentIntegrationEvent = new OrderPaymentFailedIntegrationEvent(@event.OrderId);
        }

        await _eventBus.PublishAsync(orderPaymentIntegrationEvent);
    }
}
"#,
    );
    let store = ws.scan();

    let sub_targets = query_strings(
        &store,
        "MATCH ()-[:SUBSCRIBES_TO|HANDLES_EVENT|HANDLES_COMMAND]->(t) RETURN t.name",
    );
    assert!(
        sub_targets
            .iter()
            .any(|n| n.contains("OrderStockConfirmedIntegrationEvent")),
        "Expected AddSubscription to emit SUBSCRIBES_TO OrderStockConfirmedIntegrationEvent, got: {sub_targets:?}"
    );

    let pub_targets = query_strings(&store, "MATCH ()-[:PUBLISHES_TO]->(t) RETURN t.name");
    assert!(
        pub_targets
            .iter()
            .any(|n| n.contains("OrderPaymentSucceededIntegrationEvent")),
        "Expected success branch to emit PUBLISHES_TO OrderPaymentSucceededIntegrationEvent, got: {pub_targets:?}"
    );
    assert!(
        pub_targets
            .iter()
            .any(|n| n.contains("OrderPaymentFailedIntegrationEvent")),
        "Expected failure branch to emit PUBLISHES_TO OrderPaymentFailedIntegrationEvent, got: {pub_targets:?}"
    );
}
