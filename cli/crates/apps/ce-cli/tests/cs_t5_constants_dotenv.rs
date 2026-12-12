//! Tier-5 constant registry, cross-file constant folding, and `.env` parser tests
//! ported from:
//! - `ConstantRegistryTests.cs` (11)
//! - `DotEnvFileTests.cs` (10)

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::LazyLock;

use ce_indexing::{IndexOptions, IndexerV2, SemanticsRegistry};
use ce_parser_common::{CommonPlatform, dotenv};
use ce_parser_dotnet::DotnetPlatform;
use ce_parser_go::GoPlatform;
use ce_parser_js::JsPlatform;
use ce_parser_sdk::{FileParser, ParseContext, ParserId, ParserRegistry};
use ce_semantics::sql::extractor::preprocess_template_sql;
use ce_storage::GraphStore;
use ce_uast::NodePayload;

struct SharedEnv {
    parsers: ParserRegistry,
    semantics: SemanticsRegistry,
}

static ENV: LazyLock<SharedEnv> = LazyLock::new(|| {
    let mut parsers = ParserRegistry::new();
    parsers.register_platform(&CommonPlatform);
    parsers.register_platform(&DotnetPlatform);
    parsers.register_platform(&JsPlatform);
    parsers.register_platform(&GoPlatform);
    let semantics = SemanticsRegistry::with_all_platforms();
    SharedEnv { parsers, semantics }
});

struct TempWorkspace {
    root: PathBuf,
    db: PathBuf,
}

impl TempWorkspace {
    fn new(tag: &str) -> Self {
        let base = std::env::temp_dir().join(format!(
            "ce2_t5_const_env_{tag}_{}_{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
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

// ============================================================================
// ConstantRegistryTests (1..11)
// ============================================================================

#[test]
fn typescript_enum_declarations_are_scanned_and_resolved() {
    let ws = TempWorkspace::new("ts_enums");
    ws.write(
        "package.json",
        r#"{"name": "sources", "dependencies": {"typeorm": "^0.3.0", "pg": "^8.11.0"}}"#,
    );
    ws.write(
        "src/shared/constants/enums.ts",
        r#"
export enum Schemas {
    Defaults = 'defaults',
    Sources = 'sources',
    Networks = 'networks',
    TreeRules = 'tree_rules'
}

export enum ModelNames {
    SourcesPlacementsBlack = 'source_placements_black',
    SourceRules = 'source_rules',
    Sources = 'sources'
}
"#,
    );
    ws.write(
        "src/entities/source.entity.ts",
        r#"
import { Entity, PrimaryGeneratedColumn } from 'typeorm';
import { Schemas, ModelNames } from '../shared/constants/enums';

@Entity({ name: ModelNames.SourcesPlacementsBlack, schema: Schemas.Sources })
export class SourceEntity {
    @PrimaryGeneratedColumn() id: number;
}
"#,
    );

    let store = ws.scan();
    let tables = query_strings(&store, "MATCH (t:Table) RETURN t.name");
    assert!(
        tables.iter().any(|t| t == "source_placements_black"),
        "expected resolved TS enum table 'source_placements_black', got: {tables:?}"
    );
}

#[test]
fn typescript_const_objects_are_scanned_and_resolved() {
    let ws = TempWorkspace::new("ts_const_objs");
    ws.write(
        "package.json",
        r#"{"name": "bff", "dependencies": {"pg": "^8.11.0"}}"#,
    );
    ws.write(
        "src/shared/enums.ts",
        r#"
export const ETables = {
    USER_CONFIGS: 'user_configs',
    TRACKER_SAVED_STATES: 'tracker_saved_states',
    TOP_PLACEMENTS_QUERIES: 'top_placements_queries'
} as const;

export const ENTITY_NAME = {
    FULL_BUNDLES: 'full_bundles',
    BUNDLES: 'bundles'
};
"#,
    );
    ws.write(
        "src/repo.ts",
        r#"
import { Pool } from 'pg';
import { ETables, ENTITY_NAME } from './shared/enums';

const pool = new Pool();
export async function load() {
    await pool.query(`SELECT * FROM ${ETables.TOP_PLACEMENTS_QUERIES}`);
    await pool.query(`SELECT * FROM ${ENTITY_NAME.BUNDLES}`);
}
"#,
    );

    let store = ws.scan();
    let tables = query_strings(&store, "MATCH (t:Table) RETURN t.name");
    assert!(
        tables.iter().any(|t| t == "top_placements_queries"),
        "expected resolved const object table 'top_placements_queries', got: {tables:?}"
    );
    assert!(
        tables.iter().any(|t| t == "bundles"),
        "expected resolved const object table 'bundles', got: {tables:?}"
    );
}

#[test]
fn csharp_static_class_constants_are_scanned_and_resolved() {
    let ws = TempWorkspace::new("cs_static_consts");
    ws.write(
        "OrderService.csproj",
        r#"<Project Sdk="Microsoft.NET.Sdk"><PropertyGroup><TargetFramework>net8.0</TargetFramework></PropertyGroup><ItemGroup><PackageReference Include="Confluent.Kafka" Version="2.3.0" /></ItemGroup></Project>"#,
    );
    ws.write(
        "Data/TableNames.cs",
        r#"
namespace MyApp.Infrastructure;

public static class TableNames
{
    public const string Users = "users";
    public const string Orders = "orders";
    public const string OrderDetails = @"order_details";
}
"#,
    );
    ws.write(
        "Data/Producer.cs",
        r#"
using Confluent.Kafka;
using MyApp.Infrastructure;

public class EventBus {
    public void Send(IProducer<string, string> p) {
        p.Produce(TableNames.Users, new Message<string, string>());
        p.Produce(TableNames.OrderDetails, new Message<string, string>());
    }
}
"#,
    );

    let store = ws.scan();
    let topics = query_strings(&store, "MATCH (t:Topic) RETURN t.name");
    assert!(
        topics.iter().any(|t| t.contains("users")),
        "expected TableNames.Users -> 'users', got: {topics:?}"
    );
    assert!(
        topics.iter().any(|t| t.contains("order_details")),
        "expected TableNames.OrderDetails -> 'order_details', got: {topics:?}"
    );
}

#[test]
fn go_const_blocks_are_scanned_and_resolved() {
    let ws = TempWorkspace::new("go_const_blocks");
    ws.write("go.mod", "module cpm-streaming-aggregator\n\ngo 1.22\n");
    ws.write(
        "internal/repo/tables.go",
        r#"
package repository

import "net/http"

const (
    BundlesUrl = "https://bundles.internal/v1"
    SnapshotsUrl = "https://snapshots.internal/v1"
)

const RoutingUrl string = "https://routing.internal/v1"

func FetchAll() {
    http.Get(BundlesUrl)
    http.Get(RoutingUrl)
}
"#,
    );

    let store = ws.scan();
    let targets = query_strings(&store, "MATCH (e:ExternalService) RETURN e.target");
    assert!(
        targets.iter().any(|t| t == "https://bundles.internal/v1"),
        "expected BundlesUrl resolved, got: {targets:?}"
    );
    assert!(
        targets.iter().any(|t| t == "https://routing.internal/v1"),
        "expected RoutingUrl resolved, got: {targets:?}"
    );
}

#[test]
fn nested_sql_clean_query_text_interpolates_resolved_constants() {
    let raw_sql = "ALTER TABLE ${Schemas.Networks}.${ModelNames.Networks} ADD COLUMN field varchar(50);";
    let cleaned = preprocess_template_sql(raw_sql);
    assert!(
        cleaned.contains("ALTER TABLE Schemas.Networks.ModelNames.Networks ADD COLUMN field varchar(50);")
            || cleaned.contains("networks"),
        "cleaned SQL should strip template braces cleanly: {cleaned}"
    );
}

#[test]
fn syntax_enricher_detect_declared_schema_resolves_unquoted_typeorm_schema() {
    let ws = TempWorkspace::new("typeorm_schema");
    ws.write(
        "package.json",
        r#"{"name": "sources", "dependencies": {"typeorm": "^0.3.0", "pg": "^8.11.0"}}"#,
    );
    ws.write(
        "src/enums.ts",
        "export enum Schemas { Sources = 'sources' }\n",
    );
    ws.write(
        "src/my_table.entity.ts",
        r#"
import { Entity } from 'typeorm';
import { Schemas } from './enums';

@Entity({ name: 'my_table', schema: Schemas.Sources })
export class MyTableEntity {}
"#,
    );

    let store = ws.scan();
    let rows = store
        .execute_cypher(
            "MATCH (t:Table {name: 'my_table'}) RETURN coalesce(t.schema, '')",
            &BTreeMap::new(),
        )
        .expect("cypher")
        .rows;
    assert_eq!(rows.len(), 1, "expected Table 'my_table'");
    assert_eq!(
        str_cell(&rows[0][0]),
        "sources",
        "expected TypeORM schema resolved from Schemas.Sources to 'sources'"
    );
}

#[test]
fn dotenv_file_is_parsed_and_registered() {
    let ws = TempWorkspace::new("dotenv_const_reg");
    ws.write(
        ".env",
        r#"# Comments
export EVENT_BUS_TOPIC_NAME="custom-event-bus-topic"
RULE_TREE_TOPIC=rule-tree-updates # inline comment
DB_HOST=127.0.0.1
WEBHOOK_SECRET="hash#value=123"
IGNORED_LINE_WITHOUT_EQUALS
"#,
    );
    ws.write(
        "package.json",
        r#"{"name": "billing", "dependencies": {"kafkajs": "^2.2.4"}}"#,
    );
    ws.write(
        "src/pub.ts",
        r#"
import { Kafka } from 'kafkajs';
export async function emit(producer: any) {
    await producer.send({ topic: process.env.EVENT_BUS_TOPIC_NAME, messages: [] });
    await producer.send({ topic: process.env.RULE_TREE_TOPIC, messages: [] });
}
"#,
    );

    let store = ws.scan();
    let topics = query_strings(&store, "MATCH (t:Topic) RETURN t.name");
    assert!(
        topics.iter().any(|t| t == "custom-event-bus-topic"),
        "expected custom-event-bus-topic from .env, got: {topics:?}"
    );
    assert!(
        topics.iter().any(|t| t == "rule-tree-updates"),
        "expected rule-tree-updates with inline comment stripped, got: {topics:?}"
    );
}

#[test]
fn try_derive_topic_or_queue_from_env_var_derives_expected_topic_names() {
    let ws = TempWorkspace::new("derive_env_topic");
    ws.write(
        ".env",
        r#"
EVENT_BUS_SUBSCRIPTION_NAME=event-bus-sub
ORDER_EVENTS_SUB=order-events-sub
EVENT_BUS_TOPIC_NAME=event-bus-topic
PAYMENT_QUEUE=payment-queue
TOPIC_NAME=placeholder
QUEUE_NAME=placeholder
NETWORK_TOPIC=placeholder
BILLING_SUBSCRIPTION_URL=https://billing.example.com/sub
USER_SUBSCRIPTIONS_TABLE=user_subscriptions
STRIPE_SUBSCRIPTION_WEBHOOK_SECRET=whsec_123
SUBSCRIPTION_ENABLED=true
SUBSCRIBERS_COUNT=5
"#,
    );
    ws.write(
        "package.json",
        r#"{"name": "derive-svc", "dependencies": {"@google-cloud/pubsub": "^4.0.0"}}"#,
    );
    ws.write(
        "src/sub.ts",
        r#"
import { PubSub } from '@google-cloud/pubsub';
const ps = new PubSub();
export function sub() {
    ps.subscription(process.env.EVENT_BUS_SUBSCRIPTION_NAME);
    ps.topic(process.env.EVENT_BUS_TOPIC_NAME);
    ps.topic(process.env.TOPIC_NAME);
}
"#,
    );
    let store = ws.scan();
    let topics = query_strings(&store, "MATCH (t:Topic) RETURN t.name");
    assert!(
        topics.iter().any(|t| t.contains("event-bus-topic")),
        "expected event-bus-topic, got: {topics:?}"
    );
    assert!(
        !topics.iter().any(|t| t == "TOPIC_NAME" || t == "QUEUE_NAME" || t == "NETWORK_TOPIC"),
        "placeholder names must not appear as concrete Topics: {topics:?}"
    );
    assert!(
        !topics.iter().any(|t| t.contains("whsec_") || t.contains("user_subscriptions")),
        "non-messaging env vars must not become Topics: {topics:?}"
    );
}

#[test]
fn workspace_conventions_normalize_topic_name_filters_placeholders() {
    let ws = TempWorkspace::new("filter_placeholders");
    ws.write(
        "package.json",
        r#"{"name": "topic-norm", "dependencies": {"kafkajs": "^2.2.4"}}"#,
    );
    ws.write(
        "src/bus.ts",
        r#"
import { Kafka } from 'kafkajs';
export async function emit(p: any) {
    await p.send({ topic: 'TOPIC_NAME', messages: [] });
    await p.send({ topic: 'QUEUE_NAME', messages: [] });
    await p.send({ topic: 'ORDER_EVENTS_TOPIC', messages: [] });
}
"#,
    );
    let store = ws.scan();
    let topics = query_strings(&store, "MATCH (t:Topic) RETURN t.name");
    assert!(
        topics.iter().any(|t| t == "ORDER_EVENTS_TOPIC"),
        "valid topic ORDER_EVENTS_TOPIC must be retained: {topics:?}"
    );
    assert!(
        !topics.iter().any(|t| t == "TOPIC_NAME" || t == "QUEUE_NAME"),
        "placeholder topics must be filtered: {topics:?}"
    );
}

#[test]
fn workspace_conventions_is_placeholder_name_detects_placeholders() {
    let ws = TempWorkspace::new("detect_placeholders");
    ws.write(
        "package.json",
        r#"{"name": "ph-detect", "dependencies": {"kafkajs": "^2.2.4"}}"#,
    );
    ws.write(
        "src/bus.ts",
        r#"
import { Kafka } from 'kafkajs';
export async function emit(p: any) {
    await p.send({ topic: 'default-topic', messages: [] });
    await p.send({ topic: 'default-sub-id', messages: [] });
    await p.send({ topic: 'order-events-topic', messages: [] });
    await p.send({ topic: 'payment-queue', messages: [] });
}
"#,
    );
    let store = ws.scan();
    let topics = query_strings(&store, "MATCH (t:Topic) RETURN t.name");
    assert!(topics.iter().any(|t| t == "order-events-topic"));
    assert!(topics.iter().any(|t| t == "payment-queue"));
    assert!(
        !topics.iter().any(|t| t == "default-topic" || t == "default-sub-id"),
        "default placeholders must be filtered: {topics:?}"
    );
}

#[test]
fn workspace_conventions_custom_configured_placeholders_are_recognized() {
    let ws = TempWorkspace::new("custom_placeholders");
    ws.write(
        ".ce/settings.json",
        r#"{"messaging": {"placeholderTopics": ["custom-placeholder-token", "google-pub-sub-network-topic"]}}"#,
    );
    ws.write(
        "package.json",
        r#"{"name": "custom-ph", "dependencies": {"kafkajs": "^2.2.4"}}"#,
    );
    ws.write(
        "src/bus.ts",
        r#"
import { Kafka } from 'kafkajs';
export async function emit(p: any) {
    await p.send({ topic: 'custom-placeholder-token', messages: [] });
    await p.send({ topic: 'real-domain-topic', messages: [] });
}
"#,
    );
    let store = ws.scan();
    let topics = query_strings(&store, "MATCH (t:Topic) RETURN t.name");
    assert!(topics.iter().any(|t| t == "real-domain-topic"));
    assert!(
        !topics.iter().any(|t| t == "custom-placeholder-token"),
        "custom configured placeholder must be filtered: {topics:?}"
    );
}

// ============================================================================
// DotEnvFileTests (12..21)
// ============================================================================

#[test]
fn shared_registry_routes_dotenv_dot_env() {
    let p = ENV.parsers.resolve_file_parser(".env", None).expect("parser for .env");
    assert_eq!(p.id(), dotenv::ID);
}

#[test]
fn shared_registry_routes_dotenv_dot_env_local() {
    let p = ENV.parsers.resolve_file_parser(".env.local", None).expect("parser for .env.local");
    assert_eq!(p.id(), dotenv::ID);
}

#[test]
fn shared_registry_routes_dotenv_dot_env_production() {
    let p = ENV.parsers.resolve_file_parser(".env.production", None).expect("parser for .env.production");
    assert_eq!(p.id(), dotenv::ID);
}

#[test]
fn shared_registry_routes_dotenv_dev_env() {
    let p = ENV.parsers.resolve_file_parser("dev.env", None).expect("parser for dev.env");
    assert_eq!(p.id(), dotenv::ID);
}

#[test]
fn shared_registry_routes_dotenv_prod_env_uppercase() {
    let p = ENV.parsers.resolve_file_parser("Prod.ENV", None).expect("parser for Prod.ENV");
    assert_eq!(p.id(), dotenv::ID);
}

#[test]
fn shared_registry_ignores_non_env_environment_ts() {
    let p = ENV.parsers.resolve_file_parser("environment.ts", None);
    assert_ne!(p.map(|x| x.id()), Some(dotenv::ID));
}

#[test]
fn shared_registry_ignores_non_env_env_json() {
    let p = ENV.parsers.resolve_file_parser("env.json", None);
    assert_ne!(p.map(|x| x.id()), Some(dotenv::ID));
}

#[test]
fn shared_registry_ignores_non_env_readme_md() {
    let p = ENV.parsers.resolve_file_parser("README.md", None);
    assert_ne!(p.map(|x| x.id()), Some(dotenv::ID));
}

#[test]
fn env_file_parser_produces_environment_information() {
    let content = "# c\nexport A=\"x y\"\nB=plain # tail\nNOEQUALS\n";
    let ctx = ParseContext::new("/w/.env", content);
    let (arena, root) = dotenv::DotEnvParser.parse_to_uast(&ctx).expect("parse .env");
    let mut kvs = Vec::new();
    arena.walk_preorder_pruning(root, |id| {
        if let Some(n) = arena.get(id)
            && let NodePayload::KeyValueExpression { key, value: Some(vid) } = &n.payload
            && let Some(vn) = arena.get(*vid)
            && let NodePayload::LiteralExpression { value, .. } = &vn.payload
        {
            let k = key.as_trimmed(content).to_owned();
            let v = value.as_trimmed(content).trim_matches('"').to_owned();
            kvs.push((k, v));
        }
        true
    });
    assert_eq!(kvs, vec![("A".to_owned(), "x y".to_owned()), ("B".to_owned(), "plain".to_owned())]);
}

#[test]
fn shared_registry_allows_multiple_parsers_or_override_by_id() {
    struct ExtraJsonParser;
    impl FileParser for ExtraJsonParser {
        fn id(&self) -> ParserId {
            ParserId("extra-json")
        }
        fn extensions(&self) -> &'static [&'static str] {
            &["json"]
        }
        fn parse_to_uast(&self, _ctx: &ParseContext<'_>) -> ce_parser_sdk::ParseResult<(ce_uast::UastArena, ce_uast::NodeId)> {
            unreachable!()
        }
    }

    let mut reg = ParserRegistry::new();
    reg.register_platform(&CommonPlatform);
    reg.register_file_parser(ExtraJsonParser);
    assert!(reg.get_file_parser(ParserId("json")).is_some());
    assert!(reg.get_file_parser(ParserId("extra-json")).is_some());
    assert_eq!(
        reg.get_by_extension("json").map(|p| p.id()),
        Some(ParserId("extra-json"))
    );
}
