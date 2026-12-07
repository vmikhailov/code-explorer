
//! Declarative library & cloud SDK semantic extensions for TypeScript & JavaScript.
//!
//! Ports the ~55 non-framework library parsers from `CodeExplorer.Parsers.TypeScript/Libraries/`
//! into a single `LazyLock`-cached [`ExtensionRegistry`] covering:
//! - ORMs & relational databases (TypeORM, Sequelize, Prisma, Drizzle, Knex, MikroORM, Kysely, pg, mysql2, sqlite3)
//! - NoSQL, KV, search & analytics (Redis, MongoDB, Mongoose, BigQuery, ClickHouse, Elasticsearch, InfluxDB, Neo4j, Supabase, Firebase)
//! - Cloud SDKs (Cloudflare Workers D1/KV/R2/Queues/Service Bindings, GCP, AWS SDK, Azure SDK)
//! - Messaging, queues & workflows (BullMQ, Bull, RabbitMQ, KafkaJS, NATS, MQTT, Temporal, Inngest, Agenda/Trigger/Mastra, Socket.IO, SignalR, Encore/SST)
//! - HTTP, RPC & external clients (Axios, Fetch, Undici, Got/Ky, Request/Superagent, Urllib, Angular HttpClient, GraphQL Client, gRPC, Stripe, AI SDKs, Auth/OIDC, TanStack Query/SWR)
//! - HTTP server route rules (Express, Fastify, Hono, Koa, Elysia/H3/Nitro/Adonis)

mod catalog_1;
mod catalog_2;
mod catalog_3;

use std::sync::LazyLock;

use ce_parsers_shared::{
    DataStoreRule, DeclarativeExtension, ExtensionRegistry, HttpRouteRule, MessagingRule,
    OutboundHttpRule, SqlSinkRule,
};

static TS_EXTENSION_REGISTRY: LazyLock<ExtensionRegistry> = LazyLock::new(build_ts_extensions);

/// Returns the lazily initialized, O(1)-indexed TypeScript/JavaScript semantic extension registry.
#[inline]
pub fn ts_extension_registry() -> &'static ExtensionRegistry {
    &TS_EXTENSION_REGISTRY
}

fn build_ts_extensions() -> ExtensionRegistry {
    let mut specs = Vec::new();
    specs.extend(catalog_1::specs());
    specs.extend(catalog_2::specs());
    specs.extend(catalog_3::specs());
    ExtensionRegistry::new(specs)
}

#[cfg(test)]
mod tests;
