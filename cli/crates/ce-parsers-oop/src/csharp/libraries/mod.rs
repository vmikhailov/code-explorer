
//! Declarative library, framework & cloud SDK semantic extensions for C# / .NET.
//!
//! Ports all framework and library parsers from `CodeExplorer.Parsers.CSharp/Libraries/`
//! into a single `LazyLock`-cached [`ExtensionRegistry`] covering:
//! - **Web / RPC / Realtime**: ASP.NET Core MVC & Minimal API, Carter, FastEndpoints, Nancy,
//!   Ocelot, YARP, gRPC (`Grpc.AspNetCore` / `Grpc.Net.Client`), SignalR, HotChocolate / GraphQL,
//!   Refit / RestEase, RestSharp, Flurl, `HttpClient`, WCF / CoreWCF, Stripe
//! - **ORM / DB / Cache / Search**: Entity Framework Core, Dapper, NHibernate, Marten, RepoDB,
//!   SqlKata, Linq2Db, ADO.NET (`Microsoft.Data.SqlClient`, `System.Data.SqlClient`, `Npgsql`,
//!   `MySqlConnector`/`MySql.Data`, `Microsoft.Data.Sqlite`, `Oracle.ManagedDataAccess`),
//!   MongoDB.Driver, StackExchange.Redis, FusionCache / DistributedCache,
//!   Elasticsearch.Net / NEST / OpenSearch, Couchbase, CosmosDB, ClickHouse, RavenDB,
//!   Cassandra, Neo4j.Driver
//! - **Messaging / Background Jobs / Workflows / Actors**: MassTransit (+ Saga), MediatR,
//!   Wolverine, NServiceBus, Rebus, Paramore.Brighter / Darker, CAP, EventBus / RabbitMQ.Client,
//!   Confluent.Kafka, KafkaFlow, NATS.Client, Azure.Messaging.ServiceBus / EventHubs,
//!   AWS SQS / SNS, Hangfire, Quartz.NET, Temporalio, Dapr, Orleans, Akka.NET / Proto.Actor,
//!   Elsa / WorkflowCore, Coravel / TickerQ
//! - **Cloud / Auth / Observability / DI / AI / Testing**: Azure SDK (Blob / KeyVault / Functions /
//!   CosmosDB), AWS SDK (S3 / DynamoDB / Lambda / SQS / SNS), Google.Cloud, Polly / Resilience,
//!   OpenTelemetry, Serilog / NLog, AutoMapper / Mapster, FluentValidation,
//!   Duende.IdentityServer / OpenIddict / Casbin, SemanticKernel / Microsoft.Extensions.AI,
//!   xUnit / NUnit / MSTest

mod catalog_1;
mod catalog_1b;
mod catalog_2;

use std::sync::LazyLock;

use ce_parsers_shared::{
    BaseTypeRule, BaseTypeTarget, DataStoreRule, DeclarativeExtension, DecoratorAction,
    DecoratorRule, EntitySetRule, ExtensionRegistry, HttpRouteRule, MessagingRule,
    MethodConventionRule, OutboundHttpRule, SqlSinkRule,
};

static CSHARP_EXTENSION_REGISTRY: LazyLock<ExtensionRegistry> =
    LazyLock::new(build_csharp_extensions);

/// Returns the lazily initialized, O(1)-indexed C# / .NET semantic extension registry.
#[inline]
pub fn csharp_extension_registry() -> &'static ExtensionRegistry {
    &CSHARP_EXTENSION_REGISTRY
}

fn build_csharp_extensions() -> ExtensionRegistry {
    let mut specs = Vec::new();
    specs.extend(catalog_1::specs());
    specs.extend(catalog_1b::specs());
    specs.extend(catalog_2::specs());
    ExtensionRegistry::new(specs)
}
