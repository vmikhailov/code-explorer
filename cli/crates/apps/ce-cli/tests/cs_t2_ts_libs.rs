//! Ported from `TypeScriptLibraryValidationTests.cs` (all 51 behavioral tests).

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::LazyLock;
use std::sync::atomic::{AtomicU64, Ordering};

use ce_analysis::AnalysisService;
use ce_indexing::{IndexOptions, IndexerV2, SemanticsRegistry};
use ce_ontology::{NodeKind, RelationshipKind};
use ce_parser_common::CommonPlatform;
use ce_parser_js::JsPlatform;
use ce_parser_sdk::ParserRegistry;
use ce_storage::GraphStore;

static NEXT_ID: AtomicU64 = AtomicU64::new(1);

struct SharedEnv {
    parsers: ParserRegistry,
    semantics: SemanticsRegistry,
}

static ENV: LazyLock<SharedEnv> = LazyLock::new(|| {
    let mut parsers = ParserRegistry::new();
    parsers.register_platform(&CommonPlatform);
    parsers.register_platform(&JsPlatform);
    let semantics = SemanticsRegistry::with_all_platforms();
    SharedEnv { parsers, semantics }
});

struct TempWorkspace {
    root: PathBuf,
    db: PathBuf,
}

impl TempWorkspace {
    fn new(tag: &str) -> Self {
        let seq = NEXT_ID.fetch_add(1, Ordering::Relaxed);
        let base = std::env::temp_dir().join(format!(
            "ce2_t2_ts_libs_{tag}_{}_{}",
            std::process::id(),
            seq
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
        self.scan_with_root(&self.root)
    }

    fn scan_with_root(&self, scan_root: &std::path::Path) -> GraphStore {
        let env = &*ENV;
        let mut opts = IndexOptions::new(scan_root, &self.db);
        opts.clear = true;
        IndexerV2::new(&env.parsers, &env.semantics)
            .scan(&opts)
            .unwrap_or_else(|e| panic!("scan failed for {}: {e}", scan_root.display()));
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

fn bool_cell(val: &serde_json::Value) -> bool {
    match val {
        serde_json::Value::Bool(b) => *b,
        serde_json::Value::Number(n) => n.as_i64().unwrap_or(0) != 0,
        serde_json::Value::String(s) => matches!(s.as_str(), "true" | "1"),
        _ => false,
    }
}

fn query_rows(store: &GraphStore, cypher: &str) -> Vec<Vec<serde_json::Value>> {
    let empty = BTreeMap::new();
    store
        .execute_cypher(cypher, &empty)
        .unwrap_or_else(|e| panic!("cypher failed: {cypher}: {e}"))
        .rows
}

fn query_strings(store: &GraphStore, cypher: &str) -> Vec<String> {
    query_rows(store, cypher)
        .iter()
        .map(|r| str_cell(&r[0]))
        .collect()
}

fn query_pairs(store: &GraphStore, cypher: &str) -> Vec<(String, String)> {
    query_rows(store, cypher)
        .iter()
        .map(|r| (str_cell(&r[0]), str_cell(&r[1])))
        .collect()
}

fn query_triples(store: &GraphStore, cypher: &str) -> Vec<(String, String, String)> {
    query_rows(store, cypher)
        .iter()
        .map(|r| (str_cell(&r[0]), str_cell(&r[1]), str_cell(&r[2])))
        .collect()
}

// ============================================================================
// 1-14: Databases & ORMs
// ============================================================================

#[test]
fn test_pg_queries_and_dependencies() {
    let ws = TempWorkspace::new("pg");
    ws.write("package.json", r#"{"name": "pg-app", "dependencies": {"pg": "^8.11.0"}}"#);
    ws.write(
        "index.ts",
        r#"
import { Pool } from 'pg';
const pool = new Pool();
async function getUsers() {
    return await pool.query('SELECT id, email FROM users WHERE active = true');
}
async function insertAudit() {
    return await pool.query('INSERT INTO audit_logs (action) VALUES ($1)', ['login']);
}
"#,
    );

    let store = ws.scan();
    let edges = query_pairs(
        &store,
        "MATCH (q:Query)-[:READS_FROM|WRITES_TO|DEPENDS_ON]->(t:Table) RETURN q.name, t.name",
    );
    assert!(
        edges.iter().any(|(q, t)| q.contains("SELECT") && t == "users"),
        "expected SELECT query -> users; got {edges:?}"
    );
    assert!(
        edges.iter().any(|(q, t)| q.contains("INSERT") && t == "audit_logs"),
        "expected INSERT query -> audit_logs; got {edges:?}"
    );
}

#[test]
fn test_mysql2_query_and_execute() {
    let ws = TempWorkspace::new("mysql2");
    ws.write("package.json", r#"{"name": "mysql-app", "dependencies": {"mysql2": "^3.0.0"}}"#);
    ws.write(
        "index.ts",
        r#"
import mysql from 'mysql2/promise';
async function test() {
    const conn = await mysql.createConnection({});
    await conn.query('SELECT name, balance FROM accounts');
    await conn.execute('UPDATE orders SET status = 1 WHERE id = 5');
}
"#,
    );

    let store = ws.scan();
    let edges = query_pairs(
        &store,
        "MATCH (q:Query)-[:READS_FROM|WRITES_TO|DEPENDS_ON]->(t:Table) RETURN q.name, t.name",
    );
    assert!(
        edges.iter().any(|(q, t)| q.contains("SELECT") && t == "accounts"),
        "expected SELECT -> accounts; got {edges:?}"
    );
    assert!(
        edges.iter().any(|(q, t)| q.contains("UPDATE") && t == "orders"),
        "expected UPDATE -> orders; got {edges:?}"
    );
}

#[test]
fn test_sqlite3_prepare_and_run() {
    let ws = TempWorkspace::new("sqlite3");
    ws.write("package.json", r#"{"name": "sqlite-app", "dependencies": {"sqlite3": "^5.0.0"}}"#);
    ws.write(
        "index.ts",
        r#"
import sqlite3 from 'sqlite3';
const db = new sqlite3.Database(':memory:');
function runOps() {
    db.prepare('SELECT id, title FROM tasks WHERE done = 0');
    db.run('DELETE FROM expired_tokens WHERE exp < datetime()');
}
"#,
    );

    let store = ws.scan();
    let edges = query_pairs(
        &store,
        "MATCH (q:Query)-[:READS_FROM|WRITES_TO|DEPENDS_ON]->(t:Table) RETURN q.name, t.name",
    );
    assert!(
        edges.iter().any(|(q, t)| q.contains("SELECT") && t == "tasks"),
        "expected SELECT -> tasks; got {edges:?}"
    );
    assert!(
        edges.iter().any(|(q, t)| q.contains("DELETE") && t == "expired_tokens"),
        "expected DELETE -> expired_tokens; got {edges:?}"
    );
}

#[test]
fn test_knex_query_builder_and_raw() {
    let ws = TempWorkspace::new("knex");
    ws.write("package.json", r#"{"name": "knex-app", "dependencies": {"knex": "^3.0.0"}}"#);
    ws.write(
        "index.ts",
        r#"
import knex from 'knex';
const k = knex({});
async function getProducts() {
    await k('products').select('*');
    await k.raw('SELECT count(*) FROM system_events');
}
"#,
    );

    let store = ws.scan();
    let tables = query_strings(&store, "MATCH (t:Table) RETURN t.name");
    assert!(
        tables.iter().any(|t| t == "products"),
        "expected products table from k('products'); got {tables:?}"
    );
    let edges = query_pairs(
        &store,
        "MATCH (q:Query)-[:READS_FROM|WRITES_TO|DEPENDS_ON|USES_DB]->(t:Table) RETURN q.name, t.name",
    );
    assert!(
        edges.iter().any(|(q, t)| q.contains("SELECT") && t == "system_events"),
        "expected raw SELECT -> system_events; got {edges:?}"
    );
}

#[test]
fn test_typeorm_find_and_query() {
    let ws = TempWorkspace::new("typeorm");
    ws.write("package.json", r#"{"name": "typeorm-app", "dependencies": {"typeorm": "^0.3.0"}}"#);
    ws.write(
        "index.ts",
        r#"
import { DataSource } from 'typeorm';
const ds = new DataSource({});
async function run() {
    const userRepo = ds.getRepository('User');
    await userRepo.find();
    await ds.query('SELECT * FROM transactions WHERE amount > 1000');
}
"#,
    );

    let store = ws.scan();
    let queries = query_strings(&store, "MATCH (q:Query) RETURN q.name");
    assert!(
        queries.iter().any(|q| q.contains("TypeORM") && q.contains("find")),
        "expected TypeORM find query; got {queries:?}"
    );
    let edges = query_pairs(
        &store,
        "MATCH (q:Query)-[:READS_FROM|WRITES_TO|DEPENDS_ON]->(t:Table) RETURN q.name, t.name",
    );
    assert!(
        edges.iter().any(|(_, t)| t == "transactions"),
        "expected raw query -> transactions; got {edges:?}"
    );
}

#[test]
fn test_sequelize_model_and_query() {
    let ws = TempWorkspace::new("sequelize");
    ws.write("package.json", r#"{"name": "seq-app", "dependencies": {"sequelize": "^6.0.0"}}"#);
    ws.write(
        "index.ts",
        r#"
import { Sequelize } from 'sequelize';
const sequelize = new Sequelize();
async function test() {
    await User.findAll();
    await sequelize.query('SELECT id, hash FROM passwords');
}
"#,
    );

    let store = ws.scan();
    let queries = query_strings(&store, "MATCH (q:Query) RETURN q.name");
    assert!(
        queries.iter().any(|q| q.contains("User.findAll")),
        "expected User.findAll Query; got {queries:?}"
    );
    let edges = query_pairs(
        &store,
        "MATCH (q:Query)-[:READS_FROM|WRITES_TO|DEPENDS_ON]->(t:Table) RETURN q.name, t.name",
    );
    assert!(
        edges.iter().any(|(q, t)| q.contains("SELECT") && t == "passwords"),
        "expected raw SELECT -> passwords; got {edges:?}"
    );
}

#[test]
fn test_prisma_model_operations() {
    let ws = TempWorkspace::new("prisma_models");
    ws.write("package.json", r#"{"name": "prisma-app", "dependencies": {"@prisma/client": "^5.0.0"}}"#);
    ws.write(
        "index.ts",
        r#"
import { PrismaClient } from '@prisma/client';
const prisma = new PrismaClient();
async function main() {
    const users = await prisma.user.findMany({ where: { active: true } });
    const order = await prisma.order.create({ data: { total: 100 } });
}
"#,
    );

    let store = ws.scan();
    let queries = query_strings(&store, "MATCH (q:Query) RETURN q.name");
    assert!(
        queries.iter().any(|q| q.contains("user.findMany")),
        "expected prisma.user.findMany Query; got {queries:?}"
    );
    assert!(
        queries.iter().any(|q| q.contains("order.create")),
        "expected prisma.order.create Query; got {queries:?}"
    );
}

#[test]
fn test_prisma_tagged_template_query_raw() {
    let ws = TempWorkspace::new("prisma_raw");
    ws.write("package.json", r#"{"name": "prisma-raw", "dependencies": {"@prisma/client": "^5.0.0"}}"#);
    ws.write(
        "index.ts",
        r#"
import { PrismaClient } from '@prisma/client';
const prisma = new PrismaClient();
async function queryDb() {
    const res = await prisma.$queryRaw`SELECT * FROM metrics_log WHERE timestamp > NOW()`;
}
"#,
    );

    let store = ws.scan();
    let edges = query_pairs(
        &store,
        "MATCH (q:Query)-[:READS_FROM|WRITES_TO|DEPENDS_ON]->(t:Table) RETURN q.name, t.name",
    );
    assert!(
        edges.iter().any(|(_, t)| t == "metrics_log"),
        "expected $queryRaw -> metrics_log Table; got {edges:?}"
    );
}

#[test]
fn test_drizzle_select_and_insert() {
    let ws = TempWorkspace::new("drizzle");
    ws.write("package.json", r#"{"name": "drizzle-app", "dependencies": {"drizzle-orm": "^0.30.0"}}"#);
    ws.write(
        "index.ts",
        r#"
import { drizzle } from 'drizzle-orm/node-postgres';
const db = drizzle();
async function run() {
    await db.select().from(usersTable);
    await db.insert(ordersTable).values({ amount: 50 });
}
"#,
    );

    let store = ws.scan();
    let edges = query_pairs(
        &store,
        "MATCH (q:Query)-[:READS_FROM|WRITES_TO|DEPENDS_ON|USES_DB]->(t) RETURN q.name, t.name",
    );
    let queries = query_strings(&store, "MATCH (q:Query) RETURN q.name");
    assert!(
        edges.iter().any(|(q, t)| q.contains("usersTable") && t == "usersTable")
            || queries.iter().any(|q| q.contains("usersTable")),
        "expected Drizzle query for usersTable; queries={queries:?}, edges={edges:?}"
    );
    assert!(
        edges.iter().any(|(q, t)| q.contains("ordersTable") && t == "ordersTable")
            || queries.iter().any(|q| q.contains("ordersTable")),
        "expected Drizzle query for ordersTable; queries={queries:?}, edges={edges:?}"
    );
}

#[test]
fn test_drizzle_tagged_template_sql() {
    let ws = TempWorkspace::new("drizzle_sql");
    ws.write("package.json", r#"{"name": "drizzle-sql", "dependencies": {"drizzle-orm": "^0.30.0"}}"#);
    ws.write(
        "index.ts",
        r#"
import { sql } from 'drizzle-orm';
const query = sql`SELECT id, created_at FROM audit_trail WHERE severity = 'high'`;
"#,
    );

    let store = ws.scan();
    let edges = query_pairs(
        &store,
        "MATCH (q:Query)-[:READS_FROM|WRITES_TO|DEPENDS_ON]->(t:Table) RETURN q.name, t.name",
    );
    assert!(
        edges.iter().any(|(_, t)| t == "audit_trail"),
        "expected sql`...` -> audit_trail Table; got {edges:?}"
    );
}

#[test]
fn test_mongodb_find_and_update() {
    let ws = TempWorkspace::new("mongodb");
    ws.write("package.json", r#"{"name": "mongo-app", "dependencies": {"mongodb": "^6.0.0"}}"#);
    ws.write(
        "index.ts",
        r#"
import { MongoClient } from 'mongodb';
const client = new MongoClient('mongodb://localhost:27017');
async function test() {
    const db = client.db('mydb');
    await db.collection('customers').find({ active: true });
    await db.collection('orders').updateOne({ id: 1 }, { $set: { status: 'done' } });
}
"#,
    );

    let store = ws.scan();
    let queries = query_strings(&store, "MATCH (q:Query) RETURN q.name");
    assert!(
        queries.iter().any(|q| q.contains("customers.find")),
        "expected customers.find Query; got {queries:?}"
    );
    assert!(
        queries.iter().any(|q| q.contains("orders.updateOne")),
        "expected orders.updateOne Query; got {queries:?}"
    );
}

#[test]
fn test_elasticsearch_search_and_index() {
    let ws = TempWorkspace::new("elasticsearch");
    ws.write(
        "package.json",
        r#"{"name": "es-app", "dependencies": {"@elastic/elasticsearch": "^8.0.0"}}"#,
    );
    ws.write(
        "index.ts",
        r#"
import { Client } from '@elastic/elasticsearch';
const client = new Client({ node: 'http://localhost:9200' });
async function search() {
    await client.search({ index: 'articles', query: { match_all: {} } });
    await client.index({ index: 'server_logs', document: { message: 'started' } });
}
"#,
    );

    let store = ws.scan();
    let queries = query_strings(&store, "MATCH (q:Query) RETURN q.name");
    assert!(
        queries.iter().any(|q| q == "Elasticsearch: search (articles)"),
        "expected 'Elasticsearch: search (articles)'; got {queries:?}"
    );
    assert!(
        queries.iter().any(|q| q == "Elasticsearch: index (server_logs)"),
        "expected 'Elasticsearch: index (server_logs)'; got {queries:?}"
    );
}

#[test]
fn test_neo4j_run_cypher() {
    let ws = TempWorkspace::new("neo4j");
    ws.write("package.json", r#"{"name": "neo-app", "dependencies": {"neo4j-driver": "^5.0.0"}}"#);
    ws.write(
        "index.ts",
        r#"
import neo4j from 'neo4j-driver';
const driver = neo4j.driver('neo4j://localhost:7687');
const session = driver.session();
async function queryGraph() {
    await session.run('MATCH (p:Person)-[:FRIENDS_WITH]->(f:Person) RETURN p, f');
}
"#,
    );

    let store = ws.scan();
    let queries = query_strings(&store, "MATCH (q:Query) RETURN q.name");
    assert!(
        queries.iter().any(|q| q.contains("Neo4j") && q.contains("MATCH")),
        "expected Neo4j MATCH Query; got {queries:?}"
    );
}

#[test]
fn test_influxdb_query_and_write() {
    let ws = TempWorkspace::new("influxdb");
    ws.write(
        "package.json",
        r#"{"name": "influx-app", "dependencies": {"@influxdata/influxdb-client": "^1.33.0"}}"#,
    );
    ws.write(
        "index.ts",
        r#"
import { InfluxDB, Point } from '@influxdata/influxdb-client';
const client = new InfluxDB({ url: 'http://localhost:8086' });
const queryApi = client.getQueryApi('my-org');
const writeApi = client.getWriteApi('my-org', 'my-bucket');
async function test() {
    await queryApi.queryRows('from(bucket: "telegraf") |> range(start: -1h)', {});
    writeApi.writePoint(new Point('mem'));
}
"#,
    );

    let store = ws.scan();
    let queries = query_strings(&store, "MATCH (q:Query) RETURN q.name");
    assert!(
        queries.iter().any(|q| q.contains("queryRows")),
        "expected InfluxDB queryRows Query; got {queries:?}"
    );
    assert!(
        queries.iter().any(|q| q.contains("writePoint")),
        "expected InfluxDB writePoint Query; got {queries:?}"
    );
}

// ============================================================================
// 15-20: HTTP Server Routes & HTTP Clients (Fastify, Koa, Next.js, Got, Ky)
// ============================================================================

#[test]
fn test_fastify_http_routes() {
    let ws = TempWorkspace::new("fastify_routes");
    ws.write("package.json", r#"{"name": "fastify-app", "dependencies": {"fastify": "^4.0.0"}}"#);
    ws.write(
        "index.ts",
        r#"
import fastify from 'fastify';
const app = fastify();
app.get('/api/v1/health', async (req, reply) => ({ ok: true }));
app.post('/api/v1/users', async (req, reply) => ({ created: true }));
"#,
    );

    let store = ws.scan();
    let eps = query_pairs(
        &store,
        "MATCH (ep:Endpoint) RETURN ep.http_method, ep.route",
    );
    assert_eq!(eps.len(), 2, "expected 2 Fastify endpoints; got {eps:?}");
    assert!(eps.contains(&("GET".to_owned(), "/api/v1/health".to_owned())));
    assert!(eps.contains(&("POST".to_owned(), "/api/v1/users".to_owned())));
}

#[test]
fn test_fastify_route_config_object() {
    let ws = TempWorkspace::new("fastify_route_obj");
    ws.write("package.json", r#"{"name": "fastify-obj", "dependencies": {"fastify": "^4.0.0"}}"#);
    ws.write(
        "index.ts",
        r#"
import fastify from 'fastify';
const server = fastify();
server.route({
    method: 'DELETE',
    url: '/api/v1/items/:id',
    handler: async () => ({ deleted: true })
});
"#,
    );

    let store = ws.scan();
    let eps = query_pairs(
        &store,
        "MATCH (ep:Endpoint) RETURN ep.http_method, ep.route",
    );
    assert_eq!(eps.len(), 1, "expected 1 Fastify route-config endpoint; got {eps:?}");
    assert_eq!(eps[0], ("DELETE".to_owned(), "/api/v1/items/:id".to_owned()));
}

#[test]
fn test_koa_router_routes() {
    let ws = TempWorkspace::new("koa_routes");
    ws.write("package.json", r#"{"name": "koa-app", "dependencies": {"@koa/router": "^12.0.0"}}"#);
    ws.write(
        "index.ts",
        r#"
import Router from '@koa/router';
const router = new Router();
router.get('/users/:id', async ctx => { ctx.body = {}; });
router.post('/checkout', async ctx => { ctx.body = {}; });
"#,
    );

    let store = ws.scan();
    let eps = query_pairs(
        &store,
        "MATCH (ep:Endpoint) RETURN ep.http_method, ep.route",
    );
    assert_eq!(eps.len(), 2, "expected 2 Koa endpoints; got {eps:?}");
    assert!(eps.contains(&("GET".to_owned(), "/users/:id".to_owned())));
    assert!(eps.contains(&("POST".to_owned(), "/checkout".to_owned())));
}

#[test]
fn test_nextjs_app_router_endpoints() {
    // Note: in `ce2`, Next.js App Router endpoints are intentionally scoped to `app/**/route.ts`
    // (tested in `cs_t1_false_positives.rs` so shared helpers outside `app/**/route.ts` do not
    // fabricate phantom endpoints).
    let ws = TempWorkspace::new("nextjs_app_router");
    ws.write("package.json", r#"{"name": "next-app", "dependencies": {"next": "^14.0.0"}}"#);
    ws.write(
        "app/api/health/route.ts",
        r#"
import { NextResponse } from 'next/server';
export async function GET(request: Request) {
    return NextResponse.json({ ok: true });
}
export async function POST(request: Request) {
    return NextResponse.json({ created: true });
}
"#,
    );

    let store = ws.scan();
    let eps = query_pairs(
        &store,
        "MATCH (ep:Endpoint) RETURN ep.http_method, ep.route",
    );
    assert_eq!(eps.len(), 2, "expected 2 Next.js App Router endpoints; got {eps:?}");
    assert!(eps.contains(&("GET".to_owned(), "/api/health".to_owned())));
    assert!(eps.contains(&("POST".to_owned(), "/api/health".to_owned())));
}

#[test]
fn test_got_http_client_calls() {
    let ws = TempWorkspace::new("got_http");
    ws.write("package.json", r#"{"name": "got-app", "dependencies": {"got": "^14.0.0"}}"#);
    ws.write(
        "index.ts",
        r#"
import got from 'got';
async function fetchRemote() {
    const res = await got('https://api.paymentservice.com/v1/charge');
}
"#,
    );

    let store = ws.scan();
    let calls = query_pairs(
        &store,
        "MATCH ()-[r:SERVICE_CALL|CALLS_ENDPOINT]->(es:ExternalService) RETURN lower(es.name), coalesce(r.url, '')",
    );
    assert!(
        calls.iter().any(|(h, _)| h == "api.paymentservice.com"),
        "expected api.paymentservice.com; got {calls:?}"
    );
}

#[test]
fn test_ky_http_client_calls() {
    let ws = TempWorkspace::new("ky_http");
    ws.write("package.json", r#"{"name": "ky-app", "dependencies": {"ky": "^1.0.0"}}"#);
    ws.write(
        "index.ts",
        r#"
import ky from 'ky';
async function fetchRemote() {
    const data = await ky.get('https://inventory.internal.net/items');
}
"#,
    );

    let store = ws.scan();
    let calls = query_pairs(
        &store,
        "MATCH ()-[r:SERVICE_CALL|CALLS_ENDPOINT]->(es:ExternalService) RETURN lower(es.name), coalesce(r.url, '')",
    );
    assert!(
        calls.iter().any(|(h, _)| h == "inventory.internal.net"),
        "expected inventory.internal.net; got {calls:?}"
    );
}

// ============================================================================
// 21-25: Messaging & Express
// ============================================================================

#[test]
fn test_kafkajs_publish_and_subscribe() {
    let ws = TempWorkspace::new("kafkajs");
    ws.write("package.json", r#"{"name": "kafka-app", "dependencies": {"kafkajs": "^2.2.0"}}"#);
    ws.write(
        "index.ts",
        r#"
import { Kafka } from 'kafkajs';
const kafka = new Kafka({ clientId: 'test-app', brokers: ['localhost:9092'] });
const producer = kafka.producer();
const consumer = kafka.consumer({ groupId: 'test-group' });

async function messaging() {
    await producer.send({ topic: 'orders-topic', messages: [{ value: 'order-1' }] });
    await consumer.subscribe({ topic: 'payment-events', fromBeginning: true });
}
"#,
    );

    let store = ws.scan();
    let pubs = query_strings(&store, "MATCH ()-[:PUBLISHES_TO]->(t:Topic) RETURN t.name");
    let subs = query_strings(&store, "MATCH ()-[:SUBSCRIBES_TO]->(t:Topic) RETURN t.name");
    assert!(
        pubs.iter().any(|t| t == "orders-topic" || t == "kafka:orders-topic"),
        "expected Kafka publish orders-topic; got {pubs:?}"
    );
    assert!(
        subs.iter().any(|t| t == "payment-events" || t == "kafka:payment-events"),
        "expected Kafka subscribe payment-events; got {subs:?}"
    );
}

#[test]
fn test_bullmq_worker_and_queue() {
    let ws = TempWorkspace::new("bullmq");
    ws.write("package.json", r#"{"name": "bullmq-app", "dependencies": {"bullmq": "^5.0.0"}}"#);
    ws.write(
        "index.ts",
        r#"
import { Queue, Worker } from 'bullmq';
const emailQueue = new Queue('mail-queue');

async function schedule() {
    await emailQueue.add('send-invoice', { invoiceId: 42 });
}

const worker = new Worker('mail-queue', async job => {
    console.log(job.data);
});
"#,
    );

    let store = ws.scan();
    let pubs = query_strings(&store, "MATCH ()-[:PUBLISHES_TO]->(t:Topic) RETURN t.name");
    let subs = query_strings(&store, "MATCH ()-[:SUBSCRIBES_TO]->(t:Topic) RETURN t.name");
    assert!(
        subs.iter().any(|t| t == "mail-queue" || t == "bullmq:mail-queue"),
        "expected BullMQ worker subscribe mail-queue; got {subs:?}"
    );
    assert!(
        pubs.iter()
            .any(|t| t == "mail-queue" || t == "bullmq:mail-queue" || t.contains("send-invoice")),
        "expected BullMQ queue.add publish; got {pubs:?}"
    );
}

#[test]
fn test_express_extended_http_methods() {
    let ws = TempWorkspace::new("express_methods");
    ws.write("package.json", r#"{"name": "express-app", "dependencies": {"express": "^4.18.0"}}"#);
    ws.write(
        "index.ts",
        r#"
import express from 'express';
const app = express();
app.patch('/api/v1/users/:id', (req, res) => res.json({}));
app.delete('/api/v1/sessions', (req, res) => res.json({}));
"#,
    );

    let store = ws.scan();
    let eps = query_pairs(
        &store,
        "MATCH (ep:Endpoint) RETURN ep.http_method, ep.route",
    );
    assert_eq!(eps.len(), 2, "expected 2 Express endpoints; got {eps:?}");
    assert!(eps.contains(&("PATCH".to_owned(), "/api/v1/users/:id".to_owned())));
    assert!(eps.contains(&("DELETE".to_owned(), "/api/v1/sessions".to_owned())));
}

#[test]
fn test_express_router_extracts_route_handler_references() {
    let ws = TempWorkspace::new("express_router_handlers");
    ws.write("package.json", r#"{"name": "express-router", "dependencies": {"express": "^4.18.0"}}"#);
    ws.write(
        "controllers/auth.controller.ts",
        "export function getAuthData() {}\nexport function updateAuthData() {}\n",
    );
    ws.write(
        "middlewares/auth.middleware.ts",
        "export function authMiddleware() {}\n",
    );
    ws.write(
        "auth.router.ts",
        r#"
import { Router } from 'express';
import { getAuthData, updateAuthData } from './controllers/auth.controller';
import { authMiddleware } from './middlewares/auth.middleware';

const router = Router();
router.get('/:network', getAuthData);
router.post('/:network', authMiddleware, updateAuthData);
export default router;
"#,
    );

    let store = ws.scan();
    let triggers = query_pairs(
        &store,
        "MATCH (ep:Endpoint)-[:TRIGGERS]->(fn:Function) RETURN ep.http_method, fn.name",
    );
    assert!(
        triggers.contains(&("GET".to_owned(), "getAuthData".to_owned())),
        "expected GET endpoint -> TRIGGERS getAuthData; got {triggers:?}"
    );
    assert!(
        triggers.contains(&("POST".to_owned(), "updateAuthData".to_owned())),
        "expected POST endpoint -> TRIGGERS updateAuthData; got {triggers:?}"
    );
    assert!(
        triggers.contains(&("POST".to_owned(), "authMiddleware".to_owned())),
        "expected POST endpoint -> TRIGGERS authMiddleware; got {triggers:?}"
    );

    let calls = query_strings(
        &store,
        "MATCH (:Function {name: '<module_init>'})-[:CALLS]->(fn:Function) RETURN fn.name",
    );
    assert!(
        calls.iter().any(|c| c == "getAuthData")
            && calls.iter().any(|c| c == "updateAuthData")
            && calls.iter().any(|c| c == "authMiddleware"),
        "expected <module_init> CALLS handler/middleware functions; got {calls:?}"
    );
}

#[test]
fn test_express_factory_init_mount_cross_file_resolves_prefix() {
    let ws = TempWorkspace::new("express_mount_prefix");
    ws.write(
        "package.json",
        r#"{"name": "express-mount-service", "dependencies": {"express": "^4.18.0"}}"#,
    );
    ws.write(
        "src/server.js",
        r#"
import express from 'express';
import { serve_data } from './serve_data.js';

const app = express();

export function start(options) {
    app.use('/data/', serve_data.init(options, null, null));
}
"#,
    );
    ws.write(
        "src/serve_data.js",
        r#"
import express from 'express';

const router = express.Router();

export const serve_data = {
    init(options, serving, opts) {
        router.get('/:id/:z/:x/:y.:format', (req, res) => res.json({}));
        return router;
    },
};

export default serve_data;
"#,
    );

    let store = ws.scan();
    let eps = query_pairs(
        &store,
        "MATCH (ep:Endpoint) RETURN ep.http_method, ep.route",
    );
    assert_eq!(eps.len(), 1, "expected 1 mounted Express endpoint; got {eps:?}");
    assert_eq!(
        eps[0],
        ("GET".to_owned(), "/data/:id/:z/:x/:y.:format".to_owned())
    );
}

// ============================================================================
// 26-31: NestJS & CommonJS
// ============================================================================

#[test]
fn test_nestjs_app_get_config_service_not_treated_as_express_endpoint() {
    let ws = TempWorkspace::new("nest_app_get");
    ws.write(
        "package.json",
        r#"{"name": "nest-cfg", "dependencies": {"@nestjs/core": "^10.0.0"}}"#,
    );
    ws.write(
        "main.ts",
        r#"
import { NestFactory } from '@nestjs/core';
import { AppModule } from './app.module';

async function bootstrap() {
  const app = await NestFactory.create(AppModule);
  app.setGlobalPrefix('api/v1');
  const configService = app.get(ConfigService);
  await app.listen(3000);
}
"#,
    );

    let store = ws.scan();
    let eps = query_strings(&store, "MATCH (ep:Endpoint) RETURN ep.route");
    assert!(
        eps.is_empty(),
        "app.get(ConfigService) must NOT become an Endpoint; got {eps:?}"
    );
}

#[test]
fn test_nestjs_controller_and_route_prefixes() {
    let ws = TempWorkspace::new("nest_ctrl");
    ws.write(
        "package.json",
        r#"{"name": "nest-ctrl", "dependencies": {"@nestjs/common": "^10.0.0"}}"#,
    );
    ws.write(
        "users.controller.ts",
        r#"
import { Controller, Get, Post } from '@nestjs/common';

@Controller('users')
export class UsersController {
    @Get('all')
    getUsers() {}

    @Post('create')
    createUser() {}
}
"#,
    );

    let store = ws.scan();
    let eps = query_pairs(
        &store,
        "MATCH (ep:Endpoint) RETURN ep.http_method, ep.route",
    );
    assert_eq!(eps.len(), 2, "expected 2 NestJS endpoints; got {eps:?}");
    assert!(eps.contains(&("GET".to_owned(), "/users/all".to_owned())));
    assert!(eps.contains(&("POST".to_owned(), "/users/create".to_owned())));
}

#[test]
fn test_nestjs_destructured_route_prefix() {
    let ws = TempWorkspace::new("nest_destructured");
    ws.write(
        "package.json",
        r#"{"name": "integration-service-helper-nest", "dependencies": {"@nestjs/common": "^10.0.0"}}"#,
    );
    ws.write(
        "config.ts",
        r#"
export const HTTP_API_PREFIX_CONFIG = {
  API_GLOBAL_PREFIX: 'api/v1',
  SMART_CPA: {
    GLOBAL_PREFIX: 'smart-cpa',
    START_PREFIX: 'campaigns/start',
    STOP_PREFIX: 'campaigns/stop',
    UPDATE_PREFIX: 'campaigns/update',
  },
};
"#,
    );
    ws.write(
        "smart-cpa.controller.ts",
        r#"
import { Controller, Post } from '@nestjs/common';
import { HTTP_API_PREFIX_CONFIG } from './config';

const { GLOBAL_PREFIX, START_PREFIX, STOP_PREFIX, UPDATE_PREFIX } =
  HTTP_API_PREFIX_CONFIG.SMART_CPA;

@Controller(GLOBAL_PREFIX)
export class SmartCpaController {
  @Post(START_PREFIX)
  async start() {}

  @Post(STOP_PREFIX)
  async stop() {}

  @Post(UPDATE_PREFIX)
  async update() {}
}
"#,
    );

    let store = ws.scan();
    let eps = query_pairs(
        &store,
        "MATCH (ep:Endpoint) RETURN ep.http_method, ep.route",
    );
    assert!(
        !eps.iter().any(|(m, r)| m == "GET" && r == "/smart-cpa"),
        "@Controller decorator must not become GET Endpoint; got {eps:?}"
    );
    assert!(
        eps.iter().any(|(_, r)| r == "/smart-cpa/campaigns/start"),
        "expected /smart-cpa/campaigns/start; got {eps:?}"
    );
    assert!(
        eps.iter().any(|(_, r)| r == "/smart-cpa/campaigns/stop"),
        "expected /smart-cpa/campaigns/stop; got {eps:?}"
    );
    assert!(
        eps.iter().any(|(_, r)| r == "/smart-cpa/campaigns/update"),
        "expected /smart-cpa/campaigns/update; got {eps:?}"
    );
}

#[test]
fn test_nestjs_multiple_controllers_destructured_and_inter_service_linking() {
    let ws = TempWorkspace::new("nest_multi_ctrl");
    ws.write(
        "package.json",
        r#"{"name": "monorepo", "private": true, "workspaces": ["services/*"]}"#,
    );
    ws.write(
        "services/integration-service-helper-nest/package.json",
        r#"{"name": "integration-service-helper-nest", "dependencies": {"@nestjs/core": "^10.0.0", "@nestjs/common": "^10.0.0"}}"#,
    );
    ws.write(
        "services/integration-service-helper-nest/src/main.ts",
        r#"
import { NestFactory } from '@nestjs/core';
async function bootstrap() {
  const app = await NestFactory.create({});
  app.setGlobalPrefix('api/v1');
  await app.listen(3000);
}
bootstrap();
"#,
    );
    ws.write(
        "services/integration-service-helper-nest/src/config.ts",
        r#"
export const HTTP_API_PREFIX_CONFIG = {
  API_GLOBAL_PREFIX: 'api/v1',
  OTHER: {
    GLOBAL_PREFIX: 'other',
    START_PREFIX: 'start',
  },
  SMART_CPA: {
    GLOBAL_PREFIX: 'smart-cpa',
    START_PREFIX: 'campaigns/start',
    STOP_PREFIX: 'campaigns/stop',
    UPDATE_PREFIX: 'campaigns/update',
  },
};
"#,
    );
    ws.write(
        "services/integration-service-helper-nest/src/other.controller.ts",
        r#"
import { Controller, Post } from '@nestjs/common';
import { HTTP_API_PREFIX_CONFIG } from './config';

const { GLOBAL_PREFIX, START_PREFIX } = HTTP_API_PREFIX_CONFIG.OTHER;

@Controller(GLOBAL_PREFIX)
export class OtherController {
  @Post(START_PREFIX)
  async start() {}
}
"#,
    );
    ws.write(
        "services/integration-service-helper-nest/src/smart-cpa.controller.ts",
        r#"
import { Controller, Post } from '@nestjs/common';
import { HTTP_API_PREFIX_CONFIG } from './config';

const { GLOBAL_PREFIX, START_PREFIX, STOP_PREFIX, UPDATE_PREFIX } =
  HTTP_API_PREFIX_CONFIG.SMART_CPA;

@Controller(GLOBAL_PREFIX)
export class SmartCpaController {
  @Post(START_PREFIX)
  async start() {}

  @Post(STOP_PREFIX)
  async stop() {}

  @Post(UPDATE_PREFIX)
  async update() {}
}
"#,
    );
    ws.write(
        "services/bundle/package.json",
        r#"{"name": "bundle", "dependencies": {"axios": "^1.6.0"}}"#,
    );
    ws.write(
        "services/bundle/src/caller.ts",
        r#"
import axios from 'axios';
export async function triggerSmartCpa() {
  return axios.post('http://id_helper_nest/api/v1/smart-cpa/campaigns/start', {});
}
"#,
    );

    let store = ws.scan();
    let eps = query_pairs(
        &store,
        "MATCH (ep:Endpoint) RETURN ep.http_method, ep.route",
    );
    assert!(
        eps.contains(&("POST".to_owned(), "/api/v1/other/start".to_owned())),
        "expected /api/v1/other/start; got {eps:?}"
    );
    assert!(
        eps.contains(&(
            "POST".to_owned(),
            "/api/v1/smart-cpa/campaigns/start".to_owned()
        )),
        "expected /api/v1/smart-cpa/campaigns/start; got {eps:?}"
    );
    assert!(
        eps.contains(&(
            "POST".to_owned(),
            "/api/v1/smart-cpa/campaigns/stop".to_owned()
        )),
        "expected /api/v1/smart-cpa/campaigns/stop; got {eps:?}"
    );
    assert!(
        eps.contains(&(
            "POST".to_owned(),
            "/api/v1/smart-cpa/campaigns/update".to_owned()
        )),
        "expected /api/v1/smart-cpa/campaigns/update; got {eps:?}"
    );

    let linked = query_pairs(
        &store,
        "MATCH (fn:Function {name: 'triggerSmartCpa'})-[:CALLS_ENDPOINT]->(ep:Endpoint) RETURN ep.http_method, ep.route",
    );
    assert!(
        linked.iter().any(|(_, r)| r == "/api/v1/smart-cpa/campaigns/start"),
        "expected id_helper_nest ExternalService to link to integration-service-helper-nest Endpoint; got {linked:?}"
    );
}

#[test]
fn test_nestjs_version_decorator() {
    let ws = TempWorkspace::new("nest_version");
    ws.write(
        "package.json",
        r#"{"name": "nest-ver", "dependencies": {"@nestjs/common": "^10.0.0"}}"#,
    );
    ws.write(
        "rules.controller.ts",
        r#"
import { Controller, Get, Post, Version } from '@nestjs/common';

@Controller('kv')
export class TrafficRoutingRulesController {
    @Version('1')
    @Post('/form-full-rule')
    formFullRule() {}

    @Version(['1', '2'])
    @Get('/rules')
    getRules() {}
}
"#,
    );

    let store = ws.scan();
    let eps = query_pairs(
        &store,
        "MATCH (ep:Endpoint) RETURN ep.http_method, ep.route",
    );
    assert!(
        eps.contains(&("POST".to_owned(), "/v1/kv/form-full-rule".to_owned())),
        "expected POST /v1/kv/form-full-rule; got {eps:?}"
    );
    assert!(
        eps.contains(&("GET".to_owned(), "/v1/kv/rules".to_owned())),
        "expected GET /v1/kv/rules; got {eps:?}"
    );
}

#[test]
fn test_typescript_commonjs_require() {
    let ws = TempWorkspace::new("ts_cjs_require");
    ws.write("package.json", r#"{"name": "cjs-pg", "dependencies": {"pg": "^8.11.0"}}"#);
    ws.write(
        "index.ts",
        r#"
const { Pool } = require('pg');
const pool = new Pool();
async function test() {
    await pool.query('SELECT * FROM accounts WHERE status = 1');
}
"#,
    );

    let store = ws.scan();
    let edges = query_pairs(
        &store,
        "MATCH (q:Query)-[:READS_FROM|WRITES_TO|DEPENDS_ON]->(t:Table) RETURN q.name, t.name",
    );
    assert!(
        edges.iter().any(|(_, t)| t == "accounts"),
        "expected CommonJS require('pg') query -> accounts Table; got {edges:?}"
    );
}

// ============================================================================
// 32-38: Angular HttpClient, OIDC, SignalR, Apollo Client, Template Tracing
// ============================================================================

#[test]
fn test_angular_http_client_direct_calls() {
    let ws = TempWorkspace::new("ng_http_direct");
    ws.write(
        "package.json",
        r#"{"name": "ng-direct", "dependencies": {"@angular/core": "^18.0.0", "@angular/common": "^18.0.0"}}"#,
    );
    ws.write(
        "games.component.ts",
        r#"
import { Component } from '@angular/core';
import { HttpClient } from '@angular/common/http';

@Component({
  selector: 'app-games',
  template: '<div>Games</div>'
})
export class GamesComponent {
  constructor(private httpClient: HttpClient) {}

  loadGames() {
    this.httpClient.get<any>('http://localhost:8060/api/v1/games').subscribe();
    this.httpClient.post<any>('/api/v1/profiles', { name: 'Player1' }).subscribe();
  }
}
"#,
    );

    let store = ws.scan();
    let calls = query_pairs(
        &store,
        "MATCH (fn:Function)-[r:SERVICE_CALL|CALLS_ENDPOINT]->(es:ExternalService) RETURN lower(es.name), coalesce(r.url, coalesce(es.target, ''))",
    );
    assert_eq!(calls.len(), 2, "expected 2 Angular HttpClient calls; got {calls:?}");
    assert!(
        calls
            .iter()
            .any(|(h, u)| h == "localhost" && u.contains("/api/v1/games")),
        "expected localhost /api/v1/games; got {calls:?}"
    );
    assert!(
        calls.iter().any(|(h, u)| h.contains("/api/v1/profiles") || u.contains("/api/v1/profiles")),
        "expected /api/v1/profiles; got {calls:?}"
    );
}

#[test]
fn test_angular_http_client_environment_and_getter_functions() {
    let ws = TempWorkspace::new("ng_http_getters");
    ws.write(
        "package.json",
        r#"{"name": "ng-getters", "dependencies": {"@angular/core": "^18.0.0", "@angular/common": "^18.0.0"}}"#,
    );
    ws.write(
        "environment.ts",
        r#"
export const environment = {
  production: false,
  players: 'http://localhost:8050/api/v1/profiles',
  tournament: 'http://localhost:8060/api/v1/tournaments',
  games: 'http://localhost:8060/api/v1/games',
  genres: 'http://localhost:8060/api/v1/genres',
  users: 'https://localhost:8020/identity/api/v1/users',
  identity: 'https://localhost:8020/identity'
};
"#,
    );
    ws.write(
        "urlConstructor.ts",
        r#"
import { environment as env } from './environment';

export const getGamesListUrl = () => env.games;
export const getPlayerUrl = () => env.players;
export const getUsersFromIdentityUrl = () => env.users;
export const getIdentityUrl = () => env.identity;
"#,
    );
    ws.write(
        "admin.component.ts",
        r#"
import { Component, OnInit } from '@angular/core';
import { HttpClient } from '@angular/common/http';
import { getGamesListUrl, getPlayerUrl, getUsersFromIdentityUrl } from './urlConstructor';

@Component({
  selector: 'app-admin',
  template: '<div>Admin</div>'
})
export class AdminComponent implements OnInit {
  constructor(private httpClient: HttpClient) {}

  ngOnInit() {
    this.httpClient.get<any>(getGamesListUrl()).subscribe();
    this.httpClient.post<any>(getPlayerUrl(), { name: 'NewPlayer' }).subscribe();
    this.httpClient.get<any>(getUsersFromIdentityUrl()).subscribe();
  }
}
"#,
    );

    let store = ws.scan();
    let calls = query_pairs(
        &store,
        "MATCH ()-[r:SERVICE_CALL|CALLS_ENDPOINT]->(es:ExternalService) RETURN lower(es.name), coalesce(r.url, coalesce(es.target, ''))",
    );
    assert!(
        calls.iter().any(|(_, u)| u.contains("/api/v1/games")),
        "expected /api/v1/games; got {calls:?}"
    );
    assert!(
        calls.iter().any(|(_, u)| u.contains("/api/v1/profiles")),
        "expected /api/v1/profiles; got {calls:?}"
    );
    assert!(
        calls.iter().any(|(_, u)| u.ends_with("/api/v1/users")),
        "expected /api/v1/users; got {calls:?}"
    );
}

#[test]
fn test_angular_http_client_heuristic_getter_resolution() {
    let ws = TempWorkspace::new("ng_heuristic_getters");
    ws.write(
        "package.json",
        r#"{"name": "ng-heuristic", "dependencies": {"@angular/core": "^18.0.0", "@angular/common": "^18.0.0"}}"#,
    );
    ws.write(
        "environment.ts",
        r#"
export const environment = {
  games: 'http://localhost:8060/api/v1/games',
  players: 'http://localhost:8050/api/v1/profiles'
};
"#,
    );
    ws.write(
        "test.component.ts",
        r#"
import { Component } from '@angular/core';
import { HttpClient } from '@angular/common/http';

@Component({ selector: 'app-test', template: '' })
export class TestComponent {
  constructor(private httpClient: HttpClient) {}

  fetch() {
    this.httpClient.get(getGamesListUrl()).subscribe();
    this.httpClient.post(getPlayerUrl(), {}).subscribe();
  }
}
"#,
    );

    let store = ws.scan();
    let calls = query_pairs(
        &store,
        "MATCH ()-[r:SERVICE_CALL|CALLS_ENDPOINT]->(es:ExternalService) RETURN lower(es.name), coalesce(r.url, coalesce(es.target, ''))",
    );
    assert!(
        calls.iter().any(|(_, u)| u.contains("/api/v1/games")),
        "expected heuristic getter -> /api/v1/games; got {calls:?}"
    );
    assert!(
        calls.iter().any(|(_, u)| u.contains("/api/v1/profiles")),
        "expected heuristic getter -> /api/v1/profiles; got {calls:?}"
    );
}

#[test]
fn test_typescript_angular_oidc() {
    let ws = TempWorkspace::new("ng_oidc");
    ws.write(
        "package.json",
        r#"{"name": "ng-oidc", "dependencies": {"@angular/core": "^18.0.0", "angular-oauth2-oidc": "^17.0.0"}}"#,
    );
    ws.write(
        "auth.config.ts",
        r#"
import { AuthConfig } from 'angular-oauth2-oidc';

export const authCodeFlowConfig: AuthConfig = {
  issuer: 'https://localhost:8020/identity',
  redirectUri: 'http://localhost:4200/index.html',
  clientId: 'admin-application',
  responseType: 'code',
  scope: 'openid profile email roles',
  showDebugInformation: true
};
"#,
    );
    ws.write(
        "auth.service.ts",
        r#"
import { Injectable } from '@angular/core';
import { OAuthService } from 'angular-oauth2-oidc';

@Injectable({ providedIn: 'root' })
export class AuthService {
  constructor(private oauthService: OAuthService) {}

  public async init() {
    await this.oauthService.loadDiscoveryDocumentAndTryLogin();
  }
}
"#,
    );

    let store = ws.scan();
    let calls = query_pairs(
        &store,
        "MATCH ()-[r:SERVICE_CALL|CALLS_ENDPOINT]->(es:ExternalService) RETURN lower(es.name), coalesce(r.url, coalesce(es.target, ''))",
    );
    assert!(
        calls
            .iter()
            .any(|(h, u)| h == "localhost" && u.contains(".well-known/openid-configuration")),
        "expected OIDC discovery ExternalService on localhost; got {calls:?}"
    );
}

#[test]
fn test_typescript_signalr() {
    let ws = TempWorkspace::new("ts_signalr");
    ws.write(
        "package.json",
        r#"{"name": "signalr-fe", "dependencies": {"@microsoft/signalr": "^8.0.0"}}"#,
    );
    ws.write(
        "realtime.service.ts",
        r#"
import * as signalR from '@microsoft/signalr';

export class RealtimeService {
  private hubConnection: signalR.HubConnection;

  public start() {
    this.hubConnection = new signalR.HubConnectionBuilder()
      .withUrl('http://localhost:8060/hub/games')
      .build();
  }
}
"#,
    );

    let store = ws.scan();
    let calls = query_triples(
        &store,
        "MATCH ()-[r:SERVICE_CALL|CALLS_ENDPOINT]->(es:ExternalService) RETURN lower(coalesce(es.protocol, coalesce(es.scheme, ''))), lower(es.name), coalesce(r.url, coalesce(es.target, ''))",
    );
    assert!(
        calls.iter().any(|(scheme, _, url)| {
            (scheme == "ws" || scheme == "websocket" || scheme == "http") && url.contains("/hub/games")
        }),
        "expected SignalR ExternalService with /hub/games; got {calls:?}"
    );
    assert!(
        calls.iter().any(|(scheme, _, _)| scheme == "ws" || scheme == "websocket"),
        "expected SignalR protocol 'ws'/'websocket'; got {calls:?}"
    );
}

#[test]
fn test_typescript_graphql_client_external_service() {
    let ws = TempWorkspace::new("ts_apollo_es");
    ws.write(
        "package.json",
        r#"{"name": "gql-fe", "dependencies": {"@apollo/client": "^3.8.0"}}"#,
    );
    ws.write(
        "apollo.ts",
        r#"
import { ApolloClient, InMemoryCache } from '@apollo/client';

const client = new ApolloClient({
  uri: 'http://localhost:8060/graphql',
  cache: new InMemoryCache()
});
"#,
    );

    let store = ws.scan();
    let calls = query_pairs(
        &store,
        "MATCH ()-[r:SERVICE_CALL|CALLS_ENDPOINT]->(es:ExternalService) RETURN lower(es.name), coalesce(r.url, coalesce(es.target, ''))",
    );
    assert!(
        calls.iter().any(|(_, u)| u.contains("/graphql")),
        "expected GraphQL ExternalService /graphql; got {calls:?}"
    );
}

#[test]
fn test_typescript_template_string_variable_trace_and_canonical_ids() {
    let ws = TempWorkspace::new("ts_template_trace");
    ws.write("package.json", r#"{"name": "cf-client"}"#);
    ws.write(
        "cfApi.ts",
        r#"
export const CLOUDFLARE_API_BASE_URL = 'https://api.cloudflare.com/client/v4';

export class CloudflareApiClient {
  private readonly baseUrl = CLOUDFLARE_API_BASE_URL;

  async executeQuery(id: string) {
    const url = `${this.baseUrl}/accounts/12345/d1/database/${id}/query`;
    await fetch(url);
  }

  async putKv(key: string) {
    const url = `${this.baseUrl}/accounts/12345/storage/kv/values/${key}`;
    await fetch(url);
  }
}

export class TelemetryReporter {
  public static DEFAULT_HUB_URL = 'https://hub.at-systems.biz';
  public static getHubUrl(env?: any): string {
    return env?.HUB_INGEST_URL || TelemetryReporter.DEFAULT_HUB_URL;
  }

  static async report(env?: any) {
    const hubUrl = TelemetryReporter.getHubUrl(env);
    await fetch(`${hubUrl}/impression/push`);
  }
}

export async function executeImport(options: any = {}) {
  const domain = options.domain || 'at-systems.pro';
  const apiUrl = options.apiUrl || `https://bundles.${domain}`;
  await fetchTrafficBacks(apiUrl);
}

export async function fetchTrafficBacks(baseUrl: string) {
  const url = `${baseUrl.replace(/\/+$/, '')}/api/trafficbacks/`;
  await fetch(url);
}
"#,
    );

    let store = ws.scan();
    let svcs = query_triples(
        &store,
        "MATCH (es:ExternalService) RETURN es.id, lower(es.name), lower(coalesce(es.scheme, ''))",
    );
    for (id, _, _) in &svcs {
        let trailing_digits = id.rsplit(':').next().is_some_and(|s| !s.is_empty() && s.chars().all(|c| c.is_ascii_digit()));
        assert!(
            !trailing_digits,
            "ExternalService ID should be canonical and not end with row number: {id}"
        );
    }

    assert!(
        svcs.iter().any(|(id, n, s)| {
            n == "api.cloudflare.com" && (s == "https" || id.starts_with("ws:es:https:"))
        }),
        "expected api.cloudflare.com https; got {svcs:?}"
    );
    assert!(
        svcs.iter().any(|(id, n, s)| {
            n == "hub.at-systems.biz" && (s == "https" || id.starts_with("ws:es:https:"))
        }),
        "expected hub.at-systems.biz https; got {svcs:?}"
    );
    assert!(
        svcs.iter().any(|(id, n, s)| {
            (n == "bundles" || n.starts_with("bundles."))
                && (s == "https" || id.starts_with("ws:es:https:"))
        }),
        "expected bundles https; got {svcs:?}"
    );
}

// ============================================================================
// 39-47: Physical Filtering, Axios BaseURL, Layer5, CallChain, Monorepo Names
// ============================================================================

#[test]
fn test_physical_parser_skips_scratch_and_debug_files() {
    let ws = TempWorkspace::new("skip_scratch");
    ws.write("package.json", r#"{"name": "scratch-test"}"#);
    ws.write("scratch_debug.ts", "export const x = 1;\n");
    ws.write("temp_worker.ts", "export const y = 2;\n");
    ws.write("feature_debug.ts", "export const z = 3;\n");
    ws.write("worker.scratch.ts", "export const w = 4;\n");
    ws.write("main.ts", "export const real = 5;\n");

    let store = ws.scan();
    let files = query_strings(&store, "MATCH (f:File) RETURN f.path");
    assert!(
        files.iter().any(|f| f.ends_with("main.ts")),
        "expected main.ts; got {files:?}"
    );
    for skipped in [
        "scratch_debug.ts",
        "temp_worker.ts",
        "feature_debug.ts",
        "worker.scratch.ts",
    ] {
        assert!(
            !files.iter().any(|f| f.ends_with(skipped)),
            "scratch/debug file {skipped} must be skipped; got {files:?}"
        );
    }
}

#[test]
fn test_axios_base_url_resolution_from_class_and_direct_function_calls_endpoint() {
    let ws = TempWorkspace::new("axios_class_baseurl");
    ws.write(
        "package.json",
        r#"{"name": "monorepo", "private": true, "workspaces": ["services/*"]}"#,
    );
    ws.write(
        "services/integration-service-helper-nest/package.json",
        r#"{"name": "integration-service-helper-nest", "dependencies": {"@nestjs/common": "^10.0.0"}}"#,
    );
    ws.write(
        "services/integration-service-helper-nest/src/smart-cpa.controller.ts",
        r#"
import { Controller, Post } from '@nestjs/common';
@Controller('/api/v1/smart-cpa')
export class SmartCpaController {
  @Post('/campaigns/start')
  async start() {}
}
"#,
    );
    ws.write(
        "services/listener/package.json",
        r#"{"name": "listener", "dependencies": {"axios": "^1.6.0"}}"#,
    );
    ws.write(
        "services/listener/src/id-helper.service.ts",
        r#"
import axios from 'axios';

export class IdHelperService {
  private readonly _baseUrl: string;
  private client: any;

  constructor(private readonly config: any) {
    this._baseUrl = config.get('ID_HELPER_NEST');
    this.client = axios.create({ baseURL: this._baseUrl });
  }

  async startCampaign(data: any) {
    return this.client.post('/api/v1/smart-cpa/campaigns/start', data);
  }
}
"#,
    );

    let store = ws.scan();
    let calls = query_pairs(
        &store,
        "MATCH (fn:Function {name: 'startCampaign'})-[r:SERVICE_CALL]->(es:ExternalService) RETURN lower(es.name), coalesce(r.url, coalesce(es.target, ''))",
    );
    assert!(
        calls.iter().any(|(svc, path)| {
            svc.contains("id_helper_nest") && path.contains("/api/v1/smart-cpa/campaigns/start")
        }),
        "expected id_helper_nest ExternalService from startCampaign; got {calls:?}"
    );

    let ep_links = query_strings(
        &store,
        "MATCH (fn:Function {name: 'startCampaign'})-[:CALLS_ENDPOINT]->(ep:Endpoint) RETURN ep.route",
    );
    assert!(
        ep_links.iter().any(|r| r == "/api/v1/smart-cpa/campaigns/start"),
        "expected LateBinding CALLS_ENDPOINT from startCampaign; got {ep_links:?}"
    );
}

#[test]
fn test_layer5_indexed_binding_empty_scope_id_does_not_throw() {
    let ws = TempWorkspace::new("empty_scope_id");
    ws.write("package.json", r#"{"name": "anon-scope"}"#);
    ws.write(
        "test.ts",
        r#"
export function testCaller(myService: any) {
    return (() => myService.doWork())();
}
"#,
    );
    let store = ws.scan();
    let funcs = query_strings(&store, "MATCH (f:Function) RETURN f.name");
    assert!(
        funcs.iter().any(|f| f == "testCaller"),
        "expected testCaller without panic on anonymous scope; got {funcs:?}"
    );
}

#[test]
fn test_get_call_chain_resolves_short_function_names() {
    let ws = TempWorkspace::new("callchain_short");
    let store = GraphStore::open(&ws.db).expect("open writable store");
    let fn_k = NodeKind::Function.id();
    let calls_k = RelationshipKind::Calls.id();
    store
        .seed_test_sql(&format!(
            "INSERT INTO nodes (nid, id, kind, name, path, file_path, properties) VALUES
              (1, 'ws:sym:links.ts:Function:getWeightedPayoutToPostbackLinks:10', {fn_k}, 'getWeightedPayoutToPostbackLinks', 'links.ts', 'links.ts', jsonb('{{\"symbol\":\"ws:sym:links.ts:Function:getWeightedPayoutToPostbackLinks:10\",\"start_line\":10,\"end_line\":20}}')),
              (2, 'ws:sym:links.ts:Function:getPostbackLink:30', {fn_k}, 'getPostbackLink', 'links.ts', 'links.ts', jsonb('{{\"symbol\":\"ws:sym:links.ts:Function:getPostbackLink:30\",\"start_line\":30,\"end_line\":40}}'));
             INSERT INTO edges (from_id, to_id, kind, properties) VALUES
              (1, 2, {calls_k}, jsonb('{{}}'));"
        ))
        .expect("seed call chain nodes");
    drop(store);

    let ro = GraphStore::open_read_only(&ws.db).expect("reopen ro");
    let report = AnalysisService::new(&ro)
        .call_chain("getWeightedPayoutToPostbackLinks", "getPostbackLink", 5)
        .expect("call_chain");
    assert!(
        report.chains_found > 0,
        "expected call chain between short function names; got {report:?}"
    );
}

#[test]
fn test_set_global_prefix_resolves_template_string_with_local_constant() {
    let ws = TempWorkspace::new("nest_global_prefix");
    ws.write("package.json", r#"{"name": "adsterra-integration", "dependencies": {"@nestjs/core": "^10.0.0", "@nestjs/common": "^10.0.0"}}"#);
    ws.write(
        "src/main.ts",
        r#"
import { NestFactory } from '@nestjs/core';
import { AppModule } from './app.module';

async function bootstrap() {
  const app = await NestFactory.create(AppModule);
  const apiVersion = 'v1';
  app.setGlobalPrefix(`api/${apiVersion}`);
  await app.listen(3000);
}
bootstrap();
"#,
    );
    ws.write(
        "src/campaigns.controller.ts",
        r#"
import { Controller, Post } from '@nestjs/common';

@Controller('campaigns/min-bid')
export class CampaignsController {
  @Post()
  async updateMinBid() {}
}
"#,
    );

    let store = ws.scan();
    let eps = query_pairs(
        &store,
        "MATCH (ep:Endpoint) RETURN ep.name, ep.route",
    );
    assert_eq!(eps.len(), 1, "expected 1 endpoint; got {eps:?}");
    assert_eq!(eps[0].1, "/api/v1/campaigns/min-bid");
    assert!(!eps[0].1.contains("${apiVersion}"));
    assert_eq!(eps[0].0, "POST:/api/v1/campaigns/min-bid");
}

#[test]
fn test_layer2_copied_manifest_name_aligns_with_repository_folder() {
    let ws = TempWorkspace::new("copied_manifest_align");
    ws.write(
        "integration-service-adsterra-sc-nest/package.json",
        r#"{"name": "integration-service-adsterra-nest"}"#,
    );
    ws.write(
        "integration-service-adsterra-sc-nest/index.ts",
        "export const ok = true;\n",
    );

    let store = ws.scan();
    let projects = query_strings(&store, "MATCH (p:Project) RETURN p.name");
    assert_eq!(projects.len(), 1, "expected 1 Project; got {projects:?}");
    assert_eq!(projects[0], "integration-service-adsterra-sc-nest");
}

#[test]
fn test_adsterra_single_repo_scan_project_and_endpoints() {
    let ws = TempWorkspace::new("adsterra_single");
    let repo_dir = ws.root.join("adsterra-sc-nest");
    std::fs::create_dir_all(repo_dir.join("src")).expect("mkdir");
    ws.write(
        "adsterra-sc-nest/package.json",
        r#"{"name": "integration-service-adsterra-nest", "dependencies": {"@nestjs/core": "^10.0.0", "@nestjs/common": "^10.0.0"}}"#,
    );
    ws.write(
        "adsterra-sc-nest/src/main.ts",
        r#"
import { NestFactory } from '@nestjs/core';
import { AppModule } from './app.module';

async function bootstrap() {
  const app = await NestFactory.create(AppModule);
  const apiVersion = 'v1';
  app.setGlobalPrefix(`api/${apiVersion}`);
  await app.listen(3000);
}
bootstrap();
"#,
    );
    ws.write(
        "adsterra-sc-nest/src/campaigns.controller.ts",
        r#"
import { Controller, Post } from '@nestjs/common';

@Controller('campaigns/min-bid')
export class CampaignsController {
  @Post()
  async updateMinBid() {}
}
"#,
    );

    let store = ws.scan_with_root(&repo_dir);
    let projects = query_strings(&store, "MATCH (p:Project) RETURN p.name");
    assert_eq!(projects.len(), 1, "expected 1 Project; got {projects:?}");
    assert_eq!(projects[0], "adsterra-sc-nest");

    let eps = query_pairs(&store, "MATCH (ep:Endpoint) RETURN ep.id, ep.route");
    assert_eq!(eps.len(), 1, "expected 1 Endpoint; got {eps:?}");
    assert_eq!(eps[0].1, "/api/v1/campaigns/min-bid");
    assert!(eps[0].0.contains("adsterra-sc-nest"));
    assert!(!eps[0].0.contains("integration-service-adsterra-nest"));
}

#[test]
fn test_adsterra_nested_project_folder_aligns_name_and_endpoints() {
    let ws = TempWorkspace::new("adsterra_nested");
    ws.write(
        "services/adsterra-sc-nest/package.json",
        r#"{"name": "integration-service-adsterra-nest", "dependencies": {"@nestjs/core": "^10.0.0", "@nestjs/common": "^10.0.0"}}"#,
    );
    ws.write(
        "services/adsterra-sc-nest/src/main.ts",
        r#"
import { NestFactory } from '@nestjs/core';
import { AppModule } from './app.module';

async function bootstrap() {
  const app = await NestFactory.create(AppModule);
  const apiVersion = process.env.API_VERSION || 'v1';
  app.setGlobalPrefix(`api/${apiVersion}`);
  await app.listen(3000);
}
bootstrap();
"#,
    );
    ws.write(
        "services/adsterra-sc-nest/src/campaigns.controller.ts",
        r#"
import { Controller, Post } from '@nestjs/common';

@Controller('campaigns/min-bid')
export class CampaignsController {
  @Post()
  async updateMinBid() {}
}
"#,
    );

    let store = ws.scan();
    let projects = query_strings(&store, "MATCH (p:Project) RETURN p.name");
    assert_eq!(projects.len(), 1, "expected 1 Project; got {projects:?}");
    assert_eq!(projects[0], "adsterra-sc-nest");

    let eps = query_pairs(&store, "MATCH (ep:Endpoint) RETURN ep.id, ep.route");
    assert_eq!(eps.len(), 1, "expected 1 Endpoint; got {eps:?}");
    assert_eq!(eps[0].1, "/api/v1/campaigns/min-bid");
    assert!(eps[0].0.contains("adsterra-sc-nest"));
}

#[test]
fn test_adsterra_double_quote_or_unexpanded_resolves_to_v1() {
    let ws = TempWorkspace::new("adsterra_unexpanded");
    ws.write(
        "package.json",
        r#"{"name": "adsterra-sc-nest", "dependencies": {"@nestjs/core": "^10.0.0", "@nestjs/common": "^10.0.0"}}"#,
    );
    ws.write(
        "src/main.ts",
        r#"
import { NestFactory } from '@nestjs/core';
import { AppModule } from './app.module';

async function bootstrap() {
  const app = await NestFactory.create(AppModule);
  app.setGlobalPrefix('api/${apiVersion}');
  await app.listen(3000);
}
bootstrap();
"#,
    );
    ws.write(
        "src/campaigns.controller.ts",
        r#"
import { Controller, Post } from '@nestjs/common';

@Controller('campaigns/min-bid')
export class CampaignsController {
  @Post()
  async updateMinBid() {}
}
"#,
    );

    let store = ws.scan();
    let eps = query_strings(&store, "MATCH (ep:Endpoint) RETURN ep.route");
    assert_eq!(eps.len(), 1, "expected 1 Endpoint; got {eps:?}");
    assert_eq!(eps[0], "/api/v1/campaigns/min-bid");
    assert!(!eps[0].contains("${apiVersion}"));
}

// ============================================================================
// 48-51: RxResource Caller Provenance, CallLiteral Roles, Export Const Fetch
// ============================================================================

#[test]
fn test_angular_rx_resource_arrow_function_caller_provenance() {
    let ws = TempWorkspace::new("ng_rx_resource");
    ws.write(
        "package.json",
        r#"{"name": "tracker-app", "dependencies": {"@angular/core": "^19.0.0", "@angular/common": "^19.0.0"}}"#,
    );
    ws.write(
        "tracker.service.ts",
        r#"
import { HttpClient } from '@angular/common/http';
import { rxResource } from '@angular/core';

export class TrackerApiService {
  constructor(private http: HttpClient) {}

  readonly cpmStats = rxResource({
    loader: () => this.http.get('https://bff.at-systems.biz/cpm-stats')
  });
}
"#,
    );

    let store = ws.scan();
    let funcs = query_strings(&store, "MATCH (f:Function) RETURN f.name");
    assert!(
        funcs.iter().any(|f| f == "cpmStats.loader" || f == "loader"),
        "expected loader function for rxResource; got {funcs:?}"
    );

    let callers = query_triples(
        &store,
        "MATCH (caller:Function)-[:SERVICE_CALL]->(es:ExternalService) RETURN caller.name, lower(es.name), coalesce(es.target, '')",
    );
    assert!(
        callers.iter().any(|(c, name, target)| {
            (c == "cpmStats.loader" || c == "loader")
                && name.contains("bff.at-systems.biz")
                && target.contains("cpm-stats")
        }),
        "expected loader function to be caller of bff.at-systems.biz/cpm-stats; got {callers:?}"
    );
}

#[test]
fn test_call_literal_excludes_decorators_loggers_config_and_query_builders() {
    let ws = TempWorkspace::new("call_literal_roles");
    ws.write(
        "package.json",
        r#"{"name": "lit-roles", "dependencies": {"@nestjs/common": "^10.0.0"}}"#,
    );
    ws.write(
        "campaigns.controller.ts",
        r#"
import { Controller, Get, Param } from '@nestjs/common';

@Controller('campaigns')
export class CampaignsController {
  @Get(':id')
  async getCampaign(@Param('id') id: string) {
    logger.info('fetching campaign');
    config.getOrThrow('DATABASE_URL');
    dataSource.createQueryBuilder('c');
    orderService.processOrder('HARDCODED_BUSINESS_STATUS');
  }
}
"#,
    );

    let store = ws.scan();
    let lits = query_rows(
        &store,
        "MATCH (l:CallLiteral) RETURN l.value, l.role, coalesce(l.is_decorator, false), coalesce(l.callee, '')",
    );

    let find_lit = |val: &str| {
        lits.iter()
            .find(|r| str_cell(&r[0]) == val)
            .unwrap_or_else(|| panic!("expected CallLiteral '{val}'; got {lits:?}"))
    };

    let ctrl = find_lit("campaigns");
    assert_eq!(str_cell(&ctrl[1]), "Routing");
    assert!(bool_cell(&ctrl[2]));

    let get_lit = find_lit(":id");
    assert_eq!(str_cell(&get_lit[1]), "Routing");
    assert!(bool_cell(&get_lit[2]));

    let param_lit = find_lit("id");
    assert_eq!(str_cell(&param_lit[1]), "ParamBinding");
    assert!(bool_cell(&param_lit[2]));

    assert_eq!(str_cell(&find_lit("fetching campaign")[1]), "Logging");
    assert_eq!(str_cell(&find_lit("DATABASE_URL")[1]), "Config");
    assert_eq!(str_cell(&find_lit("c")[1]), "QueryBuilder");

    let business: Vec<_> = lits
        .iter()
        .filter(|r| str_cell(&r[1]) == "Business")
        .collect();
    assert_eq!(
        business.len(),
        1,
        "expected 1 Business CallLiteral; got {business:?}"
    );
    assert_eq!(str_cell(&business[0][0]), "HARDCODED_BUSINESS_STATUS");
    assert!(str_cell(&business[0][3]).contains("processOrder"));
}

#[test]
fn test_semantic_classification_form_access_storage_web_api_test_id_state() {
    let ws = TempWorkspace::new("sem_lit_roles");
    ws.write("package.json", r#"{"name": "sem-roles"}"#);
    ws.write(
        "sample.component.ts",
        r#"
export class SampleComponent {
  private count = signal('default_state');

  submit() {
    const email = this.form.get('email');
    const token = localStorage.getItem('auth_token');
    window.open('https://example.com/help');
    const el = menuTestId('navbar_menu_id');
    this.orderService.doWork('VALID_BUSINESS_ID');
  }
}
"#,
    );

    let store = ws.scan();
    let lits = query_rows(
        &store,
        "MATCH (l:CallLiteral) RETURN l.value, l.role",
    );
    let role_of = |val: &str| -> String {
        lits.iter()
            .find(|r| str_cell(&r[0]) == val)
            .map(|r| str_cell(&r[1]))
            .unwrap_or_else(|| panic!("expected CallLiteral '{val}'; got {lits:?}"))
    };

    assert_eq!(role_of("email"), "FormAccess");
    assert_eq!(role_of("auth_token"), "Storage");
    assert_eq!(role_of("https://example.com/help"), "WebAPI");
    assert_eq!(role_of("navbar_menu_id"), "TestIdentifier");
    assert_eq!(role_of("default_state"), "State");

    let business: Vec<_> = lits
        .iter()
        .filter(|r| str_cell(&r[1]) == "Business")
        .collect();
    assert_eq!(
        business.len(),
        1,
        "expected 1 Business CallLiteral; got {business:?}"
    );
    assert_eq!(str_cell(&business[0][0]), "VALID_BUSINESS_ID");
}

#[test]
fn test_export_const_resolved_in_fetch_call() {
    let ws = TempWorkspace::new("export_const_fetch");
    ws.write("package.json", r#"{"name": "const-fetch"}"#);
    ws.write(
        "index.ts",
        r#"
export const DEFAULT_CATALOG_URL = 'http://localhost:3000';

export async function importScenarios() {
  const response = await fetch(`${DEFAULT_CATALOG_URL}/api/v1/config/scenarios`);
  return response.json();
}
"#,
    );

    let store = ws.scan();
    let calls = query_pairs(
        &store,
        "MATCH (fn:Function)-[r:SERVICE_CALL]->(es:ExternalService) RETURN lower(es.name), coalesce(r.url, coalesce(es.target, ''))",
    );
    assert_eq!(calls.len(), 1, "expected 1 ExternalService; got {calls:?}");
    assert_eq!(calls[0].0, "localhost");
    assert!(
        calls[0].1.contains("/api/v1/config/scenarios"),
        "expected /api/v1/config/scenarios; got {:?}",
        calls[0]
    );
}
