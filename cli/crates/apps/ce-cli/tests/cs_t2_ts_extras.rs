//! Ported from:
//! - `TypeScriptCloudSdkTests.cs` (3)
//! - `TypeScriptDestructuredFunctionTypeTests.cs` (2)
//! - `TypeScriptImportCallResolutionTests.cs` (3)
//! - `TypeScriptOlapDatabaseTests.cs` (2)
//! - `TypeScriptTestingFrameworkTests.cs` (6)
//! Total: 16 behavioral tests.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::LazyLock;
use std::sync::atomic::{AtomicU64, Ordering};

use ce_indexing::{IndexOptions, IndexerV2, SemanticsRegistry};
use ce_parser_common::CommonPlatform;
use ce_parser_js::JsPlatform;
use ce_parser_js::files::typescript::TypeScriptParser;
use ce_parser_sdk::{FileParser, ParseContext as SdkParseContext, ParserRegistry};
use ce_semantics::js::ts_extension_registry;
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
            "ce2_t2_ts_extras_{tag}_{}_{}",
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

// ============================================================================
// 1-3: TypeScriptCloudSdkTests (3)
// ============================================================================

#[test]
fn test_stripe_payment_intents_and_charges_and_sessions() {
    let ws = TempWorkspace::new("stripe_sdk");
    ws.write(
        "package.json",
        r#"{"name": "billing-svc", "dependencies": {"stripe": "^14.0.0"}}"#,
    );
    ws.write(
        "cloud.ts",
        r#"
import Stripe from 'stripe';

const stripe = new Stripe('sk_test_123');

export async function processPayments() {
    const payment = await stripe.paymentIntents.create({
        amount: 2500,
        currency: 'usd'
    });

    const charge = await stripe.charges.create({
        amount: 1500,
        currency: 'usd',
        source: 'tok_visa'
    });

    const session = await stripe.checkout.sessions.create({
        mode: 'payment'
    });
}
"#,
    );

    let store = ws.scan();
    let calls = query_pairs(
        &store,
        "MATCH (caller)-[r:SERVICE_CALL|CALLS_ENDPOINT]->(es:ExternalService) RETURN lower(es.name), coalesce(r.url, coalesce(es.target, ''))",
    );
    assert!(
        !calls.is_empty(),
        "expected Stripe ExternalService calls; got {calls:?}"
    );
    assert!(
        calls
            .iter()
            .any(|(host, url)| host == "api.stripe.com" && url.contains("/v1/payment_intents")),
        "expected api.stripe.com /v1/payment_intents; got {calls:?}"
    );
    assert!(
        calls
            .iter()
            .any(|(host, url)| host == "api.stripe.com" && url.contains("/v1/charges")),
        "expected api.stripe.com /v1/charges; got {calls:?}"
    );
    assert!(
        calls
            .iter()
            .any(|(host, url)| host == "api.stripe.com" && url.contains("/v1/checkout/sessions")),
        "expected api.stripe.com /v1/checkout/sessions; got {calls:?}"
    );
}

#[test]
fn test_aws_sdk_sqs_s3_dynamodb() {
    let ws = TempWorkspace::new("aws_sdk");
    ws.write(
        "package.json",
        r#"{"name": "aws-worker", "dependencies": {"@aws-sdk/client-sqs": "^3.0.0", "@aws-sdk/client-s3": "^3.0.0", "@aws-sdk/client-dynamodb": "^3.0.0"}}"#,
    );
    ws.write(
        "cloud.ts",
        r#"
import { SQSClient, SendMessageCommand } from '@aws-sdk/client-sqs';
import { S3Client, PutObjectCommand } from '@aws-sdk/client-s3';
import { DynamoDBClient, PutItemCommand } from '@aws-sdk/client-dynamodb';

const sqs = new SQSClient({});
const s3 = new S3Client({});
const dynamo = new DynamoDBClient({});

export async function executeAwsOps() {
    await sqs.send(new SendMessageCommand({
        QueueUrl: 'https://sqs.us-east-1.amazonaws.com/123456789012/order-events',
        MessageBody: '{}'
    }));

    await s3.send(new PutObjectCommand({
        Bucket: 'asset-storage-bucket',
        Key: 'document.pdf',
        Body: 'data'
    }));

    await dynamo.send(new PutItemCommand({
        TableName: 'UserAccountsTable',
        Item: {}
    }));
}
"#,
    );

    let store = ws.scan();
    let pubs = query_strings(
        &store,
        "MATCH ()-[:PUBLISHES_TO]->(t:Topic) RETURN t.name",
    );
    assert!(
        pubs.iter().any(|t| t == "order-events"),
        "expected SQS PUBLISHES_TO order-events; got {pubs:?}"
    );

    let deps = query_strings(
        &store,
        "MATCH ()-[:DEPENDS_ON|USES_DB|WRITES_TO|READS_FROM|QUERIES_DB]->(n) RETURN n.name",
    );
    assert!(
        deps.iter().any(|n| n.contains("asset-storage-bucket")),
        "expected S3 bucket dependency asset-storage-bucket; got {deps:?}"
    );

    let queries = query_strings(&store, "MATCH (q:Query) RETURN q.name");
    assert!(
        queries.iter().any(|q| q.contains("UserAccountsTable")),
        "expected DynamoDB Query containing UserAccountsTable; got {queries:?}"
    );
    let table_refs = query_strings(
        &store,
        "MATCH ()-[:DEPENDS_ON|WRITES_TO|READS_FROM|USES_DB]->(t) WHERE t.name = 'UserAccountsTable' RETURN t.name",
    );
    assert!(
        !table_refs.is_empty(),
        "expected DynamoDB edge to UserAccountsTable; queries={queries:?}, deps={deps:?}"
    );
}

#[test]
fn test_azure_sdk_service_bus_blob_cosmos() {
    let ws = TempWorkspace::new("azure_sdk");
    ws.write(
        "package.json",
        r#"{"name": "azure-worker", "dependencies": {"@azure/service-bus": "^7.0.0", "@azure/storage-blob": "^12.0.0", "@azure/cosmos": "^4.0.0"}}"#,
    );
    ws.write(
        "cloud.ts",
        r#"
import { ServiceBusClient } from '@azure/service-bus';
import { BlobServiceClient } from '@azure/storage-blob';
import { CosmosClient } from '@azure/cosmos';

const sbClient = new ServiceBusClient('conn');
const blobClient = BlobServiceClient.fromConnectionString('conn');
const cosmosClient = new CosmosClient({ endpoint: 'url', key: 'key' });

export async function executeAzureOps() {
    const sender = sbClient.createSender('notification-queue');
    const receiver = sbClient.createReceiver('incoming-queue');

    const container = blobClient.getContainerClient('invoice-pdfs');

    const db = cosmosClient.database('warehouse_db');
    const cosmosContainer = db.container('product_catalog');
}
"#,
    );

    let store = ws.scan();
    let pubs = query_strings(
        &store,
        "MATCH ()-[:PUBLISHES_TO]->(t:Topic) RETURN t.name",
    );
    assert!(
        pubs.iter().any(|t| t == "notification-queue"),
        "expected Azure Service Bus PUBLISHES_TO notification-queue; got {pubs:?}"
    );

    let subs = query_strings(
        &store,
        "MATCH ()-[:SUBSCRIBES_TO]->(t:Topic) RETURN t.name",
    );
    assert!(
        subs.iter().any(|t| t == "incoming-queue"),
        "expected Azure Service Bus SUBSCRIBES_TO incoming-queue; got {subs:?}"
    );

    let deps = query_strings(
        &store,
        "MATCH ()-[:DEPENDS_ON|USES_DB|WRITES_TO|READS_FROM|QUERIES_DB]->(n) RETURN n.name",
    );
    assert!(
        deps.iter().any(|n| n.contains("invoice-pdfs")),
        "expected Azure Blob container dependency invoice-pdfs; got {deps:?}"
    );

    let queries = query_strings(&store, "MATCH (q:Query) RETURN q.name");
    assert!(
        queries.iter().any(|q| q.contains("product_catalog")),
        "expected CosmosDB Query containing product_catalog; got {queries:?}"
    );
    let cosmos_refs = query_strings(
        &store,
        "MATCH ()-[:DEPENDS_ON|WRITES_TO|READS_FROM|USES_DB]->(t) WHERE t.name = 'product_catalog' RETURN t.name",
    );
    assert!(
        !cosmos_refs.is_empty(),
        "expected CosmosDB edge to product_catalog; queries={queries:?}, deps={deps:?}"
    );
}

// ============================================================================
// 4-5: TypeScriptDestructuredFunctionTypeTests (2)
// ============================================================================

#[test]
fn parse_document_tsx_interface_with_untyped_destructured_function_type_produces_zero_diagnostics() {
    let tsx_source = r#"
import React, { useEffect, useState } from 'react';

interface DatatableProps {
  keyAccessor?: string;
  hasToolbar?: boolean;
  renderTopToolbar?: React.ReactNode | (({ table }) => React.ReactNode);
  columns?: any;
}

export const DataTable = (props: DatatableProps) => {
  const [data, setData] = useState([]);
  useEffect(() => {
    setData([]);
  }, []);
  return <div>{data.length}</div>;
};
"#;

    let ctx = SdkParseContext::new("src/DataTable.tsx", tsx_source);
    let (_arena, _) = TypeScriptParser
        .parse_to_uast(&ctx)
        .expect("parse DataTable.tsx");

    let ws = TempWorkspace::new("tsx_destructured_fn_type");
    ws.write("package.json", r#"{"name": "ui-app", "dependencies": {"react": "^18.0.0"}}"#);
    ws.write("src/DataTable.tsx", tsx_source);
    let store = ws.scan();

    let issues = query_strings(&store, "MATCH (i:ScanIssue) RETURN i.message");
    assert!(
        issues.is_empty(),
        "expected zero ScanIssue nodes; got {issues:?}"
    );

    let types = query_strings(&store, "MATCH (t:Type) RETURN t.name");
    assert!(
        types.iter().any(|t| t == "DatatableProps"),
        "expected DatatableProps Type; got {types:?}"
    );

    let members = query_strings(&store, "MATCH (m:Member) RETURN m.name");
    assert!(
        members.iter().any(|m| m == "renderTopToolbar"),
        "expected renderTopToolbar Member; got {members:?}"
    );
}

#[test]
fn index_workspace_genuine_syntax_error_in_tsx_records_single_scan_issue_without_duplication() {
    let ws = TempWorkspace::new("tsx_syntax_error");
    ws.write(
        "package.json",
        r#"{"name": "broken-tsx-app", "version": "1.0.0"}"#,
    );
    ws.write(
        "src/Broken.tsx",
        r#"export function BrokenComponent( {
  return <div>unclosed params;
}
"#,
    );

    let store = ws.scan();
    let rows = query_rows(
        &store,
        "MATCH (i:ScanIssue) RETURN i.id, i.path, i.message",
    );
    assert_eq!(
        rows.len(),
        1,
        "expected single ScanIssue without duplication; got {rows:?}"
    );
}

// ============================================================================
// 6-8: TypeScriptImportCallResolutionTests (3)
// ============================================================================

#[test]
fn test_typescript_calls_resolved_through_imports_not_ambiguous_function_name() {
    let ws = TempWorkspace::new("ts_import_calls");
    ws.write("package.json", r#"{"name": "root", "private": true}"#);
    ws.write(
        "pnpm-workspace.yaml",
        "packages:\n  - 'libs/*'\n  - 'apps/*'\n",
    );

    ws.write(
        "libs/text/package.json",
        r#"{"name": "@repro/text", "version": "1.0.0", "main": "src/index.ts"}"#,
    );
    ws.write(
        "libs/text/src/index.ts",
        "export function pluralize(n: number, one: string, many: string): string { return n === 1 ? one : many; }\n",
    );

    ws.write(
        "apps/admin/package.json",
        r#"{"name": "admin", "version": "1.0.0"}"#,
    );
    ws.write(
        "apps/admin/src/plural.ts",
        "export function pluralize(n: number, one: string, many: string): string { return n === 1 ? one : many; }\n",
    );
    ws.write(
        "apps/admin/src/local.ts",
        "import { pluralize } from \"./plural\";\nexport function usersLabel(n: number) { return pluralize(n, \"user\", \"users\"); }\n",
    );

    ws.write(
        "apps/web/package.json",
        r#"{"name": "web", "version": "1.0.0", "dependencies": { "@repro/text": "workspace:*" }}"#,
    );
    ws.write(
        "apps/web/src/page.ts",
        "import { pluralize } from \"@repro/text\";\nexport function itemsLabel(n: number) { return pluralize(n, \"item\", \"items\"); }\n",
    );

    let store = ws.scan();
    let rows = query_pairs(
        &store,
        "MATCH (t:Function)<-[:CALLS]-(d:Function) WHERE t.name = 'pluralize' RETURN coalesce(t.file_path, t.symbol), d.name",
    );
    assert_eq!(
        rows.len(),
        2,
        "both usersLabel and itemsLabel must have CALLS to pluralize; got {rows:?}"
    );
    let users_row = rows.iter().find(|(_, caller)| caller == "usersLabel");
    assert!(
        users_row.is_some_and(|(def, _)| def.contains("apps/admin/src/plural.ts")),
        "usersLabel must resolve to apps/admin/src/plural.ts; got {rows:?}"
    );
    let items_row = rows.iter().find(|(_, caller)| caller == "itemsLabel");
    assert!(
        items_row.is_some_and(|(def, _)| def.contains("libs/text/src/index.ts")),
        "itemsLabel must resolve to libs/text/src/index.ts; got {rows:?}"
    );
}

#[test]
fn test_commonjs_require_barrel_reexports_callbacks_and_entrypoint_reachability() {
    let ws = TempWorkspace::new("cjs_reachability");
    ws.write(
        "package.json",
        r#"{
  "name": "reachability-pkg",
  "main": "src/index.js",
  "scripts": {
    "postinstall": "node src/setup.js"
  }
}"#,
    );
    ws.write(
        "src/utils/math.js",
        r#"
function internalCompute(x) {
    return x * 2;
}
function callbackWorker(item) {
    return internalCompute(item);
}
exports.publicCompute = internalCompute;
exports.callbackWorker = callbackWorker;
"#,
    );
    ws.write("src/utils/index.js", "module.exports = require('./math');\n");
    ws.write(
        "src/shared.js",
        r#"
function safeHelper() {
    return 42;
}
function directHelper() {
    return 99;
}
module.exports = { safeHelper, directHelper };
"#,
    );
    ws.write(
        "src/unrelated.js",
        r#"
function onItem(x) {
    return x;
}
function unrelatedGlobalCb(x) {
    return x;
}
"#,
    );
    ws.write(
        "src/index.js",
        r#"
const shared = require('./shared');
const { publicCompute: calc, callbackWorker } = require('./utils');

function runApp(items) {
    shared.safeHelper();
    require('./shared').directHelper();
    items.map(callbackWorker);
    items.forEach(unrelatedGlobalCb);
    return calc(10);
}

module.exports = { runApp };
"#,
    );
    ws.write(
        "src/setup.js",
        r#"
const { runApp } = require('./index');

function bootstrap() {
    return runApp([1, 2, 3]);
}

(() => {
    bootstrap();
})();
"#,
    );

    let store = ws.scan();
    let callees = query_strings(
        &store,
        "MATCH (f:Function {name: 'runApp'})-[:CALLS]->(target:Function) RETURN target.name",
    );

    assert!(
        callees.iter().any(|c| c == "safeHelper"),
        "CommonJS `shared.safeHelper()` should resolve to safeHelper; got {callees:?}"
    );
    assert!(
        callees.iter().any(|c| c == "directHelper"),
        "Chained `require('./shared').directHelper()` should resolve to directHelper; got {callees:?}"
    );
    assert!(
        callees.iter().any(|c| c == "internalCompute"),
        "Aliased destructuring + CJS barrel re-export + export alias should resolve to internalCompute; got {callees:?}"
    );
    assert!(
        callees.iter().any(|c| c == "callbackWorker"),
        "Higher-order callback argument imported from ./utils should be resolved; got {callees:?}"
    );
    assert!(
        !callees.iter().any(|c| c == "unrelatedGlobalCb"),
        "Callback argument must not fall back to unimported functions in other files; got {callees:?}"
    );

    let ep_chain = query_pairs(
        &store,
        "MATCH (ep:EntryPoint)-[:TRIGGERS]->(m:Function {name: '<module_init>'})-[:CALLS]->(b:Function {name: 'bootstrap'}) RETURN ep.name, m.file_path",
    );
    assert!(
        !ep_chain.is_empty(),
        "EntryPoint must trigger <module_init> which calls bootstrap; got {ep_chain:?}"
    );
}

#[test]
fn test_tree_sitter_typescript_and_tsx_grammar_fixes_produce_zero_diagnostics() {
    let ts_source = concat!(
        r#"import { styled } from '@linaria/react';

const actual = jest.requireActual<typeof import('twenty-shared/utils')>(
    'twenty-shared/utils',
);

abstract class BaseField {
    readonly kind: string = 'base';
}

abstract class DerivedField extends BaseField {
    abstract override readonly kind: string;
}

function checkUnique(unique: string[], unknown: string[], never: string[], a: string, b: string) {
    for (let i = 0; i < unique.length && i < unknown.length && i < never.length; i += 75) {
        if (unique[i] === `${a}` + "\0") return `${a}` + "\0" + `${b}`;
    }
    return `${a}` + "\0";
}
"#,
        "const pairKey = `${'a'}\0${'b'}`;\n"
    );

    let tsx_source = r#"import React from 'react';
import { styled } from '@linaria/react';

const StyledCell = styled.div<{ $isDimmed?: boolean; $width?: number }>`
    opacity: ${({ $isDimmed }) => ($isDimmed ? 0.5 : 1)};
`;

export const LicenseEmail = ({ baseUrl, licenseKey, activationKey }: { baseUrl: string; licenseKey: string; activationKey: string }) => (
    <a href={`${baseUrl}?&licenseKey=${licenseKey}&activationKey=${activationKey}`}>
        Activate &amp; Continue & Verify
    </a>
);
"#;

    let (_ts_arena, _) = TypeScriptParser
        .parse_to_uast(&SdkParseContext::new("sample.ts", ts_source))
        .expect("TypeScript <typeof import(...)> and abstract override readonly must parse");

    let (_tsx_arena, _) = TypeScriptParser
        .parse_to_uast(&SdkParseContext::new("sample.tsx", tsx_source))
        .expect("TSX generic tagged template and bare '&' in JSX text must parse");

    let ws = TempWorkspace::new("ts_tsx_grammar_fixes");
    ws.write("package.json", r#"{"name": "grammar-check"}"#);
    ws.write("sample.ts", ts_source);
    ws.write("sample.tsx", tsx_source);
    let store = ws.scan();
    let issues = query_strings(&store, "MATCH (i:ScanIssue) RETURN i.message");
    assert!(
        issues.is_empty(),
        "expected zero ScanIssue diagnostics for sample.ts and sample.tsx; got {issues:?}"
    );
}

// ============================================================================
// 9-10: TypeScriptOlapDatabaseTests (2)
// ============================================================================

#[test]
fn test_clickhouse_query_and_command_and_insert() {
    let ws = TempWorkspace::new("clickhouse_olap");
    ws.write(
        "package.json",
        r#"{"name": "analytics-svc", "dependencies": {"@clickhouse/client": "^1.0.0"}}"#,
    );
    ws.write(
        "database.ts",
        r#"
import { createClient } from '@clickhouse/client';

const client = createClient({
    url: 'http://localhost:8123',
    database: 'analytics'
});

export async function processAnalytics() {
    // 1. SELECT query via options object
    const resultSet = await client.query({
        query: 'SELECT event_id, event_name FROM analytics.events WHERE status = 1',
        format: 'JSONEachRow'
    });

    // 2. Command statement (ALTER TABLE)
    await client.command({
        query: 'ALTER TABLE analytics.events DELETE WHERE event_id = 42'
    });

    // 3. Direct table insert
    await client.insert({
        table: 'user_metrics',
        values: [{ user_id: 1, metric: 99 }]
    });

    // 4. Direct SQL string query
    await client.query('SELECT * FROM realtime_feed');
}
"#,
    );

    let store = ws.scan();
    let queries = query_pairs(
        &store,
        "MATCH (q:Query) RETURN q.name, coalesce(q.query_text, '')",
    );
    assert!(!queries.is_empty(), "expected ClickHouse Query nodes");

    let table_edges = query_pairs(
        &store,
        "MATCH (q:Query)-[r:READS_FROM|WRITES_TO|DEPENDS_ON]->(t:Table) RETURN q.name, t.name",
    );
    assert!(
        queries.iter().any(|(n, qt)| n.contains("events") || qt.contains("analytics.events")),
        "expected SELECT events query; got queries={queries:?}, table_edges={table_edges:?}"
    );
    assert!(
        table_edges.iter().any(|(_, t)| t == "events"),
        "expected edge to table 'events'; got {table_edges:?}"
    );
    assert!(
        queries.iter().any(|(n, qt)| qt.contains("ALTER TABLE") || n.contains("ALTER"))
            || table_edges.iter().any(|(qn, t)| qn.contains("ALTER") && t == "events"),
        "expected ALTER TABLE query; got queries={queries:?}, table_edges={table_edges:?}"
    );
    assert!(
        queries.iter().any(|(n, _)| n.contains("user_metrics"))
            && table_edges.iter().any(|(_, t)| t == "user_metrics"),
        "expected insert query and edge to 'user_metrics'; got queries={queries:?}, table_edges={table_edges:?}"
    );
    assert!(
        queries.iter().any(|(n, qt)| n.contains("realtime_feed") || qt.contains("realtime_feed"))
            && table_edges.iter().any(|(_, t)| t == "realtime_feed"),
        "expected realtime_feed query and edge; got queries={queries:?}, table_edges={table_edges:?}"
    );
}

#[test]
fn test_bigquery_query_and_job_and_table_insert() {
    let ws = TempWorkspace::new("bigquery_olap");
    ws.write(
        "package.json",
        r#"{"name": "warehouse-svc", "dependencies": {"@google-cloud/bigquery": "^7.0.0"}}"#,
    );
    ws.write(
        "database.ts",
        r#"
import { BigQuery } from '@google-cloud/bigquery';

const bigquery = new BigQuery();

export async function analyzeData() {
    // 1. Direct query with backticks
    const [rows] = await bigquery.query('SELECT user_id, amount FROM `finance.transactions` WHERE amount > 100');

    // 2. createQueryJob with options object
    const [job] = await bigquery.createQueryJob({
        query: 'SELECT order_id, total FROM `store_orders` WHERE created_at > "2026-01-01"'
    });

    // 3. Dataset and table insert
    const dataset = bigquery.dataset('analytics_warehouse');
    const table = dataset.table('click_logs');
    await table.insert([{ click_id: 1, url: 'https://example.com' }]);
}
"#,
    );

    let store = ws.scan();
    let queries = query_pairs(
        &store,
        "MATCH (q:Query) RETURN q.name, coalesce(q.query_text, '')",
    );
    assert!(!queries.is_empty(), "expected BigQuery Query nodes");

    let table_edges = query_pairs(
        &store,
        "MATCH (q:Query)-[:READS_FROM|WRITES_TO|DEPENDS_ON]->(t:Table) RETURN q.name, t.name",
    );
    assert!(
        queries.iter().any(|(n, qt)| n.contains("transactions") || qt.contains("transactions"))
            && table_edges.iter().any(|(_, t)| t == "transactions"),
        "expected transactions query and edge; got queries={queries:?}, table_edges={table_edges:?}"
    );
    assert!(
        queries.iter().any(|(n, qt)| n.contains("store_orders") || qt.contains("store_orders"))
            && table_edges.iter().any(|(_, t)| t == "store_orders"),
        "expected store_orders query and edge; got queries={queries:?}, table_edges={table_edges:?}"
    );
    assert!(
        queries.iter().any(|(n, _)| n.contains("click_logs"))
            && table_edges.iter().any(|(_, t)| t == "click_logs"),
        "expected click_logs insert query and edge; got queries={queries:?}, table_edges={table_edges:?}"
    );
}

// ============================================================================
// 11-16: TypeScriptTestingFrameworkTests (6)
// ============================================================================

#[test]
fn test_jest_suites_and_tests() {
    let ws = TempWorkspace::new("jest_fw");
    ws.write(
        "package.json",
        r#"{"name": "jest-tests", "devDependencies": {"jest": "^29.0.0"}}"#,
    );
    ws.write(
        "auth.test.ts",
        r#"
jest.mock("./services/auth.service");

describe("Auth Module", () => {
    it("should login successfully", () => {
        expect(true).toBe(true);
    });

    test("should handle invalid credentials", () => {
        expect(false).toBe(false);
    });
});
"#,
    );

    let store = ws.scan();
    let funcs = query_rows(
        &store,
        "MATCH (f:Function) RETURN f.name, coalesce(f.is_test, false), coalesce(f.test_framework, '')",
    );

    assert!(
        funcs.iter().any(|r| {
            str_cell(&r[0]) == "Jest:Suite:Auth Module"
                && bool_cell(&r[1])
                && str_cell(&r[2]) == "jest"
        }),
        "expected Jest:Suite:Auth Module with is_test=true and test_framework=jest; got {funcs:?}"
    );
    assert!(
        funcs.iter().any(|r| {
            str_cell(&r[0]) == "Jest:Test:should login successfully" && bool_cell(&r[1])
        }),
        "expected Jest:Test:should login successfully; got {funcs:?}"
    );
    assert!(
        funcs.iter().any(|r| {
            str_cell(&r[0]) == "Jest:Test:should handle invalid credentials" && bool_cell(&r[1])
        }),
        "expected Jest:Test:should handle invalid credentials; got {funcs:?}"
    );

    // Also verify jest.mock("./services/auth.service") dependency if services/auth.service exists
    let ws_dep = TempWorkspace::new("jest_fw_dep");
    ws_dep.write(
        "package.json",
        r#"{"name": "jest-tests", "devDependencies": {"jest": "^29.0.0"}}"#,
    );
    ws_dep.write("services/auth.service.ts", "export function login() { return true; }\n");
    ws_dep.write(
        "auth.test.ts",
        r#"
jest.mock("./services/auth.service");
describe("Auth Module", () => {
    it("should login successfully", () => {});
});
"#,
    );
    let dep_store = ws_dep.scan();
    let deps = query_pairs(
        &dep_store,
        "MATCH (a:File)-[:DEPENDS_ON]->(b:File) RETURN a.path, b.path",
    );
    assert!(
        deps.iter().any(|(a, b)| a.ends_with("auth.test.ts") && b.ends_with("auth.service.ts")),
        "expected auth.test.ts DEPENDS_ON auth.service.ts from jest.mock; got {deps:?}"
    );
}

#[test]
fn test_vitest_suites_and_tests() {
    let ws = TempWorkspace::new("vitest_fw");
    ws.write(
        "package.json",
        r#"{"name": "vitest-tests", "devDependencies": {"vitest": "^1.0.0"}}"#,
    );
    ws.write("services/user.service.ts", "export function getUser() {}\n");
    ws.write(
        "user.spec.ts",
        r#"
import { describe, test, it, expect, vi } from 'vitest';

vi.mock("./services/user.service");

describe("User Controller", () => {
    test("fetches user by ID", () => {
        expect(1).toBe(1);
    });

    it("updates user email", () => {
        expect(true).toBe(true);
    });
});
"#,
    );

    let store = ws.scan();
    let funcs = query_rows(
        &store,
        "MATCH (f:Function) RETURN f.name, coalesce(f.is_test, false), coalesce(f.test_framework, '')",
    );

    assert!(
        funcs.iter().any(|r| {
            str_cell(&r[0]) == "Vitest:Suite:User Controller"
                && bool_cell(&r[1])
                && str_cell(&r[2]) == "vitest"
        }),
        "expected Vitest:Suite:User Controller; got {funcs:?}"
    );
    assert!(
        funcs
            .iter()
            .any(|r| str_cell(&r[0]) == "Vitest:Test:fetches user by ID" && bool_cell(&r[1])),
        "expected Vitest:Test:fetches user by ID; got {funcs:?}"
    );

    let deps = query_pairs(
        &store,
        "MATCH (a:File)-[:DEPENDS_ON]->(b:File) RETURN a.path, b.path",
    );
    assert!(
        deps.iter().any(|(a, b)| a.ends_with("user.spec.ts") && b.ends_with("user.service.ts")),
        "expected user.spec.ts DEPENDS_ON user.service.ts from vi.mock; got {deps:?}"
    );
}

#[test]
fn test_mocha_suites_and_tests() {
    let ws = TempWorkspace::new("mocha_fw");
    ws.write(
        "package.json",
        r#"{"name": "mocha-tests", "devDependencies": {"mocha": "^10.0.0"}}"#,
    );
    ws.write(
        "payment.test.ts",
        r#"
import 'mocha';

describe("Mocha Payment Suite", () => {
    context("when balance is sufficient", () => {
        it("deducts funds", () => {
        });

        specify("sends receipt email", () => {
        });
    });
});
"#,
    );

    let store = ws.scan();
    let funcs = query_rows(
        &store,
        "MATCH (f:Function) RETURN f.name, coalesce(f.is_test, false), coalesce(f.test_framework, '')",
    );

    assert!(
        funcs.iter().any(|r| {
            str_cell(&r[0]) == "Mocha:Suite:Mocha Payment Suite"
                && bool_cell(&r[1])
                && str_cell(&r[2]) == "mocha"
        }),
        "expected Mocha:Suite:Mocha Payment Suite; got {funcs:?}"
    );
    assert!(
        funcs
            .iter()
            .any(|r| str_cell(&r[0]) == "Mocha:Suite:when balance is sufficient"),
        "expected Mocha:Suite:when balance is sufficient; got {funcs:?}"
    );
    assert!(
        funcs
            .iter()
            .any(|r| str_cell(&r[0]) == "Mocha:Test:sends receipt email" && bool_cell(&r[1])),
        "expected Mocha:Test:sends receipt email; got {funcs:?}"
    );
}

#[test]
fn test_cypress_navigation_and_requests() {
    let ws = TempWorkspace::new("cypress_fw");
    ws.write(
        "package.json",
        r#"{"name": "cypress-e2e", "devDependencies": {"cypress": "^13.0.0"}}"#,
    );
    ws.write(
        "checkout.cy.ts",
        r#"
describe("Checkout Workflow", () => {
    it("completes order", () => {
        cy.visit("https://shop.example.com/checkout");
        cy.request("POST", "https://api.example.com/v1/orders");
    });
});
"#,
    );

    let store = ws.scan();
    let funcs = query_rows(
        &store,
        "MATCH (f:Function) RETURN f.name, coalesce(f.test_framework, '')",
    );
    assert!(
        funcs.iter().any(|r| {
            str_cell(&r[0]) == "Cypress:Suite:Checkout Workflow" && str_cell(&r[1]) == "cypress"
        }),
        "expected Cypress:Suite:Checkout Workflow; got {funcs:?}"
    );
    assert!(
        funcs
            .iter()
            .any(|r| str_cell(&r[0]) == "Cypress:Test:completes order"),
        "expected Cypress:Test:completes order; got {funcs:?}"
    );

    let calls = query_pairs(
        &store,
        "MATCH ()-[r:SERVICE_CALL|CALLS_ENDPOINT]->(es:ExternalService) RETURN lower(es.name), coalesce(r.url, coalesce(es.target, ''))",
    );
    assert!(
        calls
            .iter()
            .any(|(h, u)| h == "shop.example.com" && u.contains("shop.example.com/checkout")),
        "expected ExternalService call to shop.example.com/checkout; got {calls:?}"
    );
    assert!(
        calls
            .iter()
            .any(|(h, u)| h == "api.example.com" && u.contains("api.example.com/v1/orders")),
        "expected ExternalService call to api.example.com/v1/orders; got {calls:?}"
    );
}

#[test]
fn test_playwright_suites_navigation_and_api() {
    let ws = TempWorkspace::new("playwright_fw");
    ws.write(
        "package.json",
        r#"{"name": "pw-e2e", "devDependencies": {"@playwright/test": "^1.40.0"}}"#,
    );
    ws.write(
        "admin.spec.ts",
        r#"
import { test, expect } from '@playwright/test';

test.describe("Admin Portal", () => {
    test("navigates and verifies telemetry", async ({ page, request }) => {
        await page.goto("https://portal.example.com/dashboard");
        await request.get("https://api.example.com/health");
    });
});
"#,
    );

    let store = ws.scan();
    let funcs = query_rows(
        &store,
        "MATCH (f:Function) RETURN f.name, coalesce(f.test_framework, '')",
    );
    assert!(
        funcs.iter().any(|r| {
            str_cell(&r[0]) == "Playwright:Suite:Admin Portal" && str_cell(&r[1]) == "playwright"
        }),
        "expected Playwright:Suite:Admin Portal; got {funcs:?}"
    );
    assert!(
        funcs
            .iter()
            .any(|r| str_cell(&r[0]) == "Playwright:Test:navigates and verifies telemetry"),
        "expected Playwright:Test:navigates and verifies telemetry; got {funcs:?}"
    );

    let calls = query_pairs(
        &store,
        "MATCH ()-[r:SERVICE_CALL|CALLS_ENDPOINT]->(es:ExternalService) RETURN lower(es.name), coalesce(r.url, coalesce(es.target, ''))",
    );
    assert!(
        calls
            .iter()
            .any(|(h, u)| h == "portal.example.com" && u.contains("portal.example.com/dashboard")),
        "expected ExternalService call to portal.example.com/dashboard; got {calls:?}"
    );
    assert!(
        calls
            .iter()
            .any(|(h, u)| h == "api.example.com" && u.contains("api.example.com/health")),
        "expected ExternalService call to api.example.com/health; got {calls:?}"
    );
}

#[test]
fn test_typescript_parser_packages_include_test_frameworks() {
    let reg = ts_extension_registry();
    let test_ext = reg
        .extensions()
        .iter()
        .find(|e| e.id == "js-test-build")
        .expect("js-test-build extension in TS ExtensionRegistry");

    for pkg in ["jest", "vitest", "mocha", "cypress", "playwright"] {
        assert!(
            ce_semantics::SemanticContext::single_import_matches_patterns(
                pkg,
                test_ext.supported_patterns
            ),
            "expected js-test-build patterns to match {pkg}; patterns={:?}",
            test_ext.supported_patterns
        );

        let ws = TempWorkspace::new(&format!("pkg_role_{pkg}"));
        ws.write(
            "package.json",
            &format!(r#"{{"name": "suite-{pkg}", "devDependencies": {{"{pkg}": "^1.0.0"}}}}"#),
        );
        ws.write("index.test.ts", "describe('suite', () => { it('works', () => {}); });\n");
        let store = ws.scan();
        let labels = query_strings(
            &store,
            "MATCH (n) WHERE labels(n)[0] IN ['Service','App','Worker','CliTool','Library','SharedLibrary','TestSuite'] RETURN labels(n)[0]",
        );
        assert!(
            labels.iter().any(|l| l == "TestSuite"),
            "expected package with {pkg} and test file to classify as TestSuite; got {labels:?}"
        );
    }
}
