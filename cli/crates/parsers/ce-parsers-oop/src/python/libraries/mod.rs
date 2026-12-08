
//! Declarative library, ORM, messaging, HTTP client, AI & cloud SDK semantic extensions for Python.
//!
//! Ports all library parsers from `CodeExplorer.Parsers.Python/Libraries/` into a single
//! `LazyLock`-cached [`ExtensionRegistry`] covering:
//! - Web / RPC: FastAPI, Flask, Django, DRF, Starlette, Sanic, Tornado, aiohttp server,
//!   Litestar, Quart, Falcon, Django-Ninja/BlackSheep/Robyn, Strawberry/Graphene GraphQL, gRPC.
//! - ORM / DB / Cache / Analytics / Vector DB: SQLAlchemy, Django ORM, Tortoise ORM, Peewee,
//!   SQLModel, Beanie/MongoEngine/PyMongo/Motor, psycopg2/psycopg3/asyncpg, pymysql/mysql-connector/aiomysql,
//!   sqlite3/aiosqlite, redis-py/aioredis, DuckDB, ClickHouse, BigQuery, Snowflake, Elasticsearch,
//!   Neo4j, CouchDB, ChromaDB, Pinecone, Qdrant/Milvus/Weaviate, Piccolo/Prisma/Alembic.
//! - Messaging / Jobs / Workflows / Orchestration: Celery, Dramatiq, RQ & Redis Streams,
//!   Huey/Taskiq/Faust/NATS/Socket.IO, FastStream, APScheduler/Prefect/Airflow/Dagster,
//!   Temporal, Pika/aio-pika/Kombu (RabbitMQ), kafka-python/aiokafka/confluent-kafka.
//! - HTTP Clients: requests, httpx, aiohttp client, urllib3.
//! - Cloud SDKs & AI / CLI: boto3 (AWS), google-cloud-* (GCP), azure-* (Azure),
//!   OpenAI/Anthropic/LangChain/LlamaIndex/Pydantic AI/CrewAI/AutoGen, Pydantic, Typer/Click.

mod catalog_1;
mod catalog_2;
mod structural;

use std::sync::LazyLock;

use ce_parsers_shared::{
    DataStoreRule, DeclarativeExtension, ExtensionRegistry, HttpRouteRule, MessagingRule,
    OutboundHttpRule, SqlSinkRule,
};

static PYTHON_EXTENSION_REGISTRY: LazyLock<ExtensionRegistry> =
    LazyLock::new(build_python_extensions);

/// Returns the lazily initialized, O(1)-indexed Python semantic extension registry.
#[inline]
pub fn python_extension_registry() -> &'static ExtensionRegistry {
    &PYTHON_EXTENSION_REGISTRY
}

fn build_python_extensions() -> ExtensionRegistry {
    let mut specs = Vec::new();
    specs.extend(catalog_1::specs());
    specs.extend(catalog_2::specs());
    specs.extend(structural::specs());
    ExtensionRegistry::new(specs)
}
