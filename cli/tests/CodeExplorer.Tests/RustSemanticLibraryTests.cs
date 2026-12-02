using System.Threading.Channels;
using CodeExplorer.Core.Common.Nodes;
using CodeExplorer.Core.Common.Nodes.Layer3_Syntactic;
using CodeExplorer.Core.Common.Nodes.Layer4_Semantic;
using CodeExplorer.Core.Parser.Layers;
using CodeExplorer.Parsers.Rust;
using NUnit.Framework;

namespace CodeExplorer.Tests;

[TestFixture]
public class RustSemanticLibraryTests
{
    private static async Task<IOntologyNode> ParseRustSnippetAsync(string code, string? fileName = null)
    {
        var tempDir = Path.Combine(Path.GetTempPath(), "ce_rust_lib_" + Guid.NewGuid().ToString("N"));
        Directory.CreateDirectory(tempDir);
        var filePath = Path.Combine(tempDir, fileName ?? "main.rs");
        await File.WriteAllTextAsync(filePath, code);

        var channel = Channel.CreateUnbounded<Func<Task>>();
        await using var client = new InMemoryGraphRepository();
        var ctx = new SemanticParseContext(tempDir);
        var parser = new RustFileParser();

        using var syntaxTree = await parser.ParseAsync(filePath, "parent-id", ctx.WorkspaceId, ctx.AbsoluteWorkspacePath);
        Layer3SyntacticParser.ProcessVisitor(syntaxTree, ctx.WorkspaceId, ctx.AbsoluteWorkspacePath);

        try
        {
            Directory.Delete(tempDir, true);
        }
        catch { }

        return syntaxTree.FileNode!;
    }

    private static List<T> FindNodes<T>(IEnumerable<IOntologyNode> nodes) where T : IOntologyNode
    {
        var result = new List<T>();
        foreach (var node in nodes)
        {
            if (node is T match)
                result.Add(match);
            if (node.Children.Count > 0)
                result.AddRange(FindNodes<T>(node.Children));
        }
        return result;
    }

    [Test]
    public async Task Axum_RouterRoutesAndHandlers_ExtractsEndpointsAndTriggers()
    {
        var code = """
            use axum::{routing::{get, post, delete}, Router};

            async fn list_users() {}
            async fn create_user() {}
            async fn delete_user() {}

            pub fn app() -> Router {
                Router::new()
                    .route("/users", get(list_users))
                    .route("/users", post(create_user))
                    .route("/users/:id", delete(delete_user))
            }
            """;

        var root = await ParseRustSnippetAsync(code);
        var endpoints = FindNodes<EndpointNode>(root.Children);

        endpoints.Should().HaveCount(3);
        var getEp = endpoints.FirstOrDefault(e => e.HttpMethod == "GET" && e.RouteTemplate == "/users");
        getEp.Should().NotBeNull();
        getEp!.References.Any(r => r.Kind == RelationshipKind.Triggers && r.TargetName == "list_users").Should().BeTrue();

        var postEp = endpoints.FirstOrDefault(e => e.HttpMethod == "POST" && e.RouteTemplate == "/users");
        postEp.Should().NotBeNull();
        postEp!.References.Any(r => r.Kind == RelationshipKind.Triggers && r.TargetName == "create_user").Should().BeTrue();

        var deleteEp = endpoints.FirstOrDefault(e => e.HttpMethod == "DELETE" && e.RouteTemplate == "/users/:id");
        deleteEp.Should().NotBeNull();
        deleteEp!.References.Any(r => r.Kind == RelationshipKind.Triggers && r.TargetName == "delete_user").Should().BeTrue();
    }

    [Test]
    public async Task ActixWeb_Attributes_ExtractsEndpoints()
    {
        var code = """
            use actix_web::{get, post, HttpResponse, Responder};

            #[get("/api/items")]
            async fn get_items() -> impl Responder {
                HttpResponse::Ok()
            }

            #[post("/api/items")]
            async fn create_item() -> impl Responder {
                HttpResponse::Created()
            }
            """;

        var root = await ParseRustSnippetAsync(code);
        var endpoints = FindNodes<EndpointNode>(root.Children);

        endpoints.Should().HaveCount(2);
        endpoints.Any(e => e.HttpMethod == "GET" && e.RouteTemplate == "/api/items").Should().BeTrue();
        endpoints.Any(e => e.HttpMethod == "POST" && e.RouteTemplate == "/api/items").Should().BeTrue();
    }

    [Test]
    public async Task Rocket_Attributes_ExtractsEndpoints()
    {
        var code = """
            #[get("/rockets")]
            fn list_rockets() -> &'static str {
                "rockets"
            }

            #[post("/rockets")]
            fn launch_rocket() -> &'static str {
                "launched"
            }
            """;

        var root = await ParseRustSnippetAsync(code);
        var endpoints = FindNodes<EndpointNode>(root.Children);

        endpoints.Should().HaveCount(2);
        endpoints.Any(e => e.HttpMethod == "GET" && e.RouteTemplate == "/rockets").Should().BeTrue();
        endpoints.Any(e => e.HttpMethod == "POST" && e.RouteTemplate == "/rockets").Should().BeTrue();
    }

    [Test]
    public async Task Tonic_ServerAndClient_ExtractsGrpcEndpointAndClient()
    {
        var code = """
            use tonic::{Request, Response, Status};

            #[tonic::async_trait]
            impl Greeter for MyGreeter {
                async fn say_hello(&self, request: Request<HelloRequest>) -> Result<Response<HelloReply>, Status> {
                    Ok(Response::new(HelloReply::default()))
                }
            }

            pub async fn client_call() -> Result<(), Box<dyn std::error::Error>> {
                let mut client = GreeterClient::connect("http://127.0.0.1:50051").await?;
                Ok(())
            }
            """;

        var root = await ParseRustSnippetAsync(code);
        var endpoints = FindNodes<EndpointNode>(root.Children);
        var externalServices = FindNodes<ExternalServiceNode>(root.Children);

        endpoints.Any(e => e.Protocol == "gRPC" && e.Name.Contains("say_hello")).Should().BeTrue();
        externalServices.Any(es => es.DomainOrService.Contains("127.0.0.1") || es.Name.Contains("GreeterClient")).Should().BeTrue();
    }

    [Test]
    public async Task Reqwest_OutboundClientCalls_ExtractsExternalServices()
    {
        var code = """
            pub async fn fetch_data() -> Result<(), reqwest::Error> {
                let client = reqwest::Client::new();
                let res = client.get("https://api.stripe.com/v1/charges")
                    .send()
                    .await?;

                let res2 = reqwest::get("https://api.github.com/repos").await?;
                Ok(())
            }
            """;

        var root = await ParseRustSnippetAsync(code);
        var externalServices = FindNodes<ExternalServiceNode>(root.Children);

        externalServices.Should().HaveCountGreaterThanOrEqualTo(2);
        externalServices.Any(es => es.DomainOrService == "api.stripe.com" || es.Name.Contains("api.stripe.com")).Should().BeTrue();
        externalServices.Any(es => es.DomainOrService == "api.github.com" || es.Name.Contains("api.github.com")).Should().BeTrue();
    }

    [Test]
    public async Task Hyper_RequestBuilder_ExtractsExternalService()
    {
        var code = """
            use hyper::Request;

            pub fn build_request() {
                let req = Request::builder()
                    .uri("https://example.com/api/v1/health")
                    .body(())
                    .unwrap();
            }
            """;

        var root = await ParseRustSnippetAsync(code);
        var externalServices = FindNodes<ExternalServiceNode>(root.Children);

        externalServices.Any(es => es.DomainOrService == "example.com" || es.Name.Contains("example.com")).Should().BeTrue();
    }

    [Test]
    public async Task Sqlx_QueryMacrosAndCalls_ExtractsQueryAndTableNodes()
    {
        var code = """
            pub async fn get_user(pool: &PgPool, user_id: i64) {
                let user = sqlx::query!(
                    "SELECT id, name, email FROM users WHERE id = $1 AND active = true",
                    user_id
                ).fetch_one(pool).await;

                let _ = sqlx::query("INSERT INTO orders (user_id, total) VALUES ($1, $2)")
                    .execute(pool).await;
            }
            """;

        var root = await ParseRustSnippetAsync(code);
        var queries = FindNodes<QueryNode>(root.Children);
        var tables = FindNodes<TableNode>(root.Children);

        queries.Should().NotBeEmpty();
        queries.Any(q => q.QueryText.Contains("SELECT") && q.QueryText.Contains("users")).Should().BeTrue();

        tables.Any(t => t.Name == "users").Should().BeTrue();
        tables.Any(t => t.Name == "orders").Should().BeTrue();
    }

    [Test]
    public async Task SeaOrm_DeriveEntityModel_ExtractsTableNode()
    {
        var code = """
            use sea_orm::entity::prelude::*;

            #[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
            #[sea_orm(table_name = "customers", schema_name = "sales")]
            pub struct Model {
                #[sea_orm(primary_key)]
                pub id: i32,
                pub name: String,
            }
            """;

        var root = await ParseRustSnippetAsync(code);
        var tables = FindNodes<TableNode>(root.Children);

        tables.Should().NotBeEmpty();
        var customerTable = tables.FirstOrDefault(t => t.Name == "customers");
        customerTable.Should().NotBeNull();
        customerTable!.Schema.Should().Be("sales");
    }

    [Test]
    public async Task Diesel_TableMacro_ExtractsTableNode()
    {
        var code = """
            table! {
                orders (id) {
                    id -> Integer,
                    amount -> Double,
                }
            }
            """;

        var root = await ParseRustSnippetAsync(code);
        var tables = FindNodes<TableNode>(root.Children);

        tables.Should().NotBeEmpty();
        tables.Any(t => t.Name == "orders").Should().BeTrue();
    }

    [Test]
    public async Task RdKafka_ProducerAndConsumer_ExtractsTopicNodes()
    {
        var code = """
            pub async fn send_event(producer: &FutureProducer) {
                let record = FutureRecord::to("order-events")
                    .payload("test");
                let _ = producer.send(record, 0).await;
            }

            pub fn setup_consumer(consumer: &StreamConsumer) {
                consumer.subscribe(&["order-events"]).unwrap();
            }
            """;

        var root = await ParseRustSnippetAsync(code);
        var topics = FindNodes<TopicNode>(root.Children);

        topics.Should().NotBeEmpty();
        var orderEvents = topics.FirstOrDefault(t => t.Name == "order-events");
        orderEvents.Should().NotBeNull();
        orderEvents!.BrokerType.Should().Be(BrokerType.Kafka);
    }

    [Test]
    public async Task Lapin_BasicPublishAndConsume_ExtractsTopicNodes()
    {
        var code = """
            pub async fn publish(channel: &Channel) {
                channel.basic_publish(
                    "exchange",
                    "orders.created",
                    BasicPublishOptions::default(),
                    b"payload",
                    BasicProperties::default(),
                ).await.unwrap();
            }
            """;

        var root = await ParseRustSnippetAsync(code);
        var topics = FindNodes<TopicNode>(root.Children);

        topics.Should().NotBeEmpty();
        var topic = topics.FirstOrDefault(t => t.Name == "orders.created");
        topic.Should().NotBeNull();
        topic!.BrokerType.Should().Be(BrokerType.RabbitMq);
    }

    [Test]
    public async Task AsyncNats_PublishAndSubscribe_ExtractsTopicNodes()
    {
        var code = """
            pub async fn publish_event(client: &async_nats::Client) {
                client.publish("telemetry.v1", "payload".into()).await.unwrap();
            }
            """;

        var root = await ParseRustSnippetAsync(code);
        var topics = FindNodes<TopicNode>(root.Children);

        topics.Should().NotBeEmpty();
        var topic = topics.FirstOrDefault(t => t.Name == "telemetry.v1");
        topic.Should().NotBeNull();
        topic!.BrokerType.Should().Be(BrokerType.Nats);
    }

    [Test]
    public async Task AwsSdkRust_SqsReceiveMessage_ExtractsTopicWithSubscribesTo()
    {
        var code = """
            pub async fn consume_messages(sqs_client: &aws_sdk_sqs::Client, config: &Config) {
                let queue_url = &config.requests_queue_url;
                let resp = sqs_client
                    .receive_message()
                    .queue_url(queue_url)
                    .max_number_of_messages(10)
                    .send()
                    .await
                    .unwrap();
            }
            """;

        var root = await ParseRustSnippetAsync(code);
        var topics = FindNodes<TopicNode>(root.Children);

        topics.Should().NotBeEmpty();
        var topic = topics.FirstOrDefault(t => t.BrokerType == BrokerType.Sqs);
        topic.Should().NotBeNull();
        topic!.Name.Should().Be("requests-queue");
        topic.MessagingDirection.Should().Be(OntologyConstants.EvidenceKinds.Subscribe);

        var allRefs = root.References.Concat(FindNodes<FunctionNode>(root.Children).SelectMany(f => f.References)).ToList();
        allRefs.Any(r => r.Kind == RelationshipKind.SubscribesTo && r.TargetName.Contains(topic.Name)).Should().BeTrue();
        allRefs.Any(r => r.Kind == RelationshipKind.PublishesTo && r.TargetName.Contains(topic.Name)).Should().BeFalse();
    }

    [Test]
    public async Task AwsSdkRust_UnresolvableQueueParameter_DoesNotCreatePlaceholderTopic()
    {
        var code = """
            pub async fn consume_messages(sqs_client: &aws_sdk_sqs::Client, queue_url: &str) {
                let resp = sqs_client.receive_message().queue_url(queue_url).send().await.unwrap();
            }
            """;

        var root = await ParseRustSnippetAsync(code);

        FindNodes<TopicNode>(root.Children).Should().BeEmpty();
    }

    [Test]
    public async Task AwsSdkRust_LocalSendMessageHelper_IsNotTreatedAsSqsSend()
    {
        var code = """
            async fn send_message(results_topic_arn: String, message: String, sns_client: &SNSClient) -> Result<()> {
                sns_client.publish().topic_arn(results_topic_arn).message(message).send().await?;
                Ok(())
            }

            pub async fn send_results_to_sns(config: &Config, sns_client: &SNSClient, event: String) -> Result<()> {
                send_message(config.results_topic_arn.clone(), event, sns_client).await?;
                Ok(())
            }

            pub async fn notify(&self, event: Event) {
                self.publish(event).await;
            }
            """;

        var root = await ParseRustSnippetAsync(code);
        var topics = FindNodes<TopicNode>(root.Children);

        topics.Should().ContainSingle();
        topics[0].BrokerType.Should().Be(BrokerType.Sns);
        topics[0].Name.Should().Be("results-topic");
        topics[0].MessagingDirection.Should().Be(OntologyConstants.EvidenceKinds.Publish);
    }

    [Test]
    public async Task AwsSdkRust_GenericFieldPath_ResolvesThroughStructFieldInitializer()
    {
        var code = """
            struct PublishTargets { topic_arn: String }
            struct Publisher { sns: SNSClient, publish: PublishTargets }

            fn build(config: &Config, sns: SNSClient) -> Publisher {
                let publish = PublishTargets { topic_arn: config.results_topic_arn.clone() };
                Publisher { sns, publish }
            }

            impl Publisher {
                async fn publish_message(&self, payload: String) -> Result<()> {
                    self.sns.publish().topic_arn(&self.publish.topic_arn).message(payload).send().await?;
                    Ok(())
                }
            }
            """;

        var root = await ParseRustSnippetAsync(code);
        var topics = FindNodes<TopicNode>(root.Children);

        topics.Should().ContainSingle();
        topics[0].Name.Should().Be("results-topic");
    }

    [Test]
    public void RustModuleReachability_ExpandsNestedUseTrees()
    {
        var paths = RustModuleReachability.ExpandUseTree("iris_mpc::{server::server_main, services::{aws::clients::AwsClients as Clients, processors::*}}")
            .Select(p => string.Join("::", p))
            .ToList();

        paths.Should().BeEquivalentTo(
            "iris_mpc::server::server_main",
            "iris_mpc::services::aws::clients::AwsClients",
            "iris_mpc::services::processors");
    }

    [Test]
    public async Task AwsSdkRust_SnsPublish_ExtractsTopicWithPublishesTo()
    {
        var code = """
            pub async fn publish_result(sns_client: &aws_sdk_sns::Client, results_topic_arn: &str) {
                sns_client
                    .publish()
                    .topic_arn(results_topic_arn)
                    .message("result_payload")
                    .send()
                    .await
                    .unwrap();
            }
            """;

        var root = await ParseRustSnippetAsync(code);
        var topics = FindNodes<TopicNode>(root.Children);

        topics.Should().NotBeEmpty();
        var topic = topics.FirstOrDefault(t => t.BrokerType == BrokerType.Sns);
        topic.Should().NotBeNull();

        var allRefs = root.References.Concat(FindNodes<FunctionNode>(root.Children).SelectMany(f => f.References)).ToList();
        allRefs.Any(r => r.Kind == RelationshipKind.PublishesTo && r.TargetName.Contains(topic!.Name)).Should().BeTrue();
    }

    [Test]
    public async Task Sqlx_PgPoolOptionsNew_DoesNotThrowUnsupportedDatabaseNodeType()
    {
        var code = """
            use sqlx::postgres::PgPoolOptions;

            pub async fn init_db(url: &str) {
                let pool = PgPoolOptions::new()
                    .max_connections(5)
                    .connect(url)
                    .await
                    .unwrap();

                sqlx::query_as::<_, User>("SELECT id, name FROM users WHERE id = $1")
                    .bind(1)
                    .fetch_one(&pool)
                    .await
                    .unwrap();
            }
            """;

        var act = async () => await ParseRustSnippetAsync(code);
        await act.Should().NotThrowAsync();
        var root = await ParseRustSnippetAsync(code);
        var queries = FindNodes<QueryNode>(root.Children);
        queries.Should().NotBeEmpty();
        queries.Any(q => q.QueryText.Contains("SELECT id, name FROM users")).Should().BeTrue();
    }

    [Test]
    public async Task Axum_ChainedMethods_QualifiedDelete_And_HandlerIsolation()
    {
        var code = """
            use axum::{Router, routing::{self, get, patch, post}};

            pub fn build_router() -> Router {
                Router::new()
                    .route("/api/v1/auth/sessions/{session_id}", routing::delete(revoke_session))
                    .route("/api/v1/items", get(list_items).post(create_item))
                    .route("/api/v1/items/{id}", patch(update_item).delete(delete_item))
                    .route("/api/v1/auth/password", post(change_password))
                    .route("/api/v1/auth/password-reset", post(complete_password_reset))
            }

            async fn revoke_session() {}
            async fn list_items() {}
            async fn create_item() {}
            async fn update_item() {}
            async fn delete_item() {}
            async fn change_password() {}
            async fn complete_password_reset() {}
            """;

        var root = await ParseRustSnippetAsync(code);
        var endpoints = FindNodes<EndpointNode>(root.Children);

        endpoints.Should().HaveCount(7);
        endpoints.Should().Contain(e => e.HttpMethod == "DELETE" && e.RouteTemplate == "/api/v1/auth/sessions/{session_id}");
        endpoints.Should().NotContain(e => e.HttpMethod == "GET" && e.RouteTemplate == "/api/v1/auth/sessions/{session_id}");
        endpoints.Should().Contain(e => e.HttpMethod == "GET" && e.RouteTemplate == "/api/v1/items");
        endpoints.Should().Contain(e => e.HttpMethod == "POST" && e.RouteTemplate == "/api/v1/items");
        endpoints.Should().Contain(e => e.HttpMethod == "PATCH" && e.RouteTemplate == "/api/v1/items/{id}");
        endpoints.Should().Contain(e => e.HttpMethod == "DELETE" && e.RouteTemplate == "/api/v1/items/{id}");

        var pwdEp = endpoints.Single(e => e.HttpMethod == "POST" && e.RouteTemplate == "/api/v1/auth/password");
        pwdEp.References.Should().Contain(r => r.Kind == RelationshipKind.Triggers && r.TargetName == "change_password");
        pwdEp.References.Should().NotContain(r => r.TargetName == "complete_password_reset");

        var resetEp = endpoints.Single(e => e.HttpMethod == "POST" && e.RouteTemplate == "/api/v1/auth/password-reset");
        resetEp.References.Should().Contain(r => r.Kind == RelationshipKind.Triggers && r.TargetName == "complete_password_reset");
        resetEp.References.Should().NotContain(r => r.TargetName == "change_password");
    }
}
