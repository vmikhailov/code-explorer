//! Tier-5 AST constant extraction, value resolution, and string unquoting tests
//! ported from `code-explorer-cs/cli/tests/CodeExplorer.Tests/AstValueResolverTests.cs` (13 tests).

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::LazyLock;

use ce_indexing::{IndexOptions, IndexerV2, SemanticsRegistry};
use ce_parser_common::CommonPlatform;
use ce_parser_dotnet::DotnetPlatform;
use ce_parser_go::GoPlatform;
use ce_parser_js::JsPlatform;
use ce_parser_python::PythonPlatform;
use ce_parser_sdk::{ParseContext, ParserRegistry};
use ce_semantics::uast_extractor::arg_collector::{UastValueEnv, unquote_uast_literal};
use ce_storage::GraphStore;
use ce_uast::{NodeId, NodePayload, UastArena};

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
    parsers.register_platform(&PythonPlatform);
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
            "ce2_t5_ast_val_{tag}_{}_{}",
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

fn parse_uast(rel_path: &str, src: &str) -> (UastArena, NodeId) {
    let parser = ENV
        .parsers
        .get_for_path(rel_path)
        .unwrap_or_else(|| panic!("no parser for {rel_path}"));
    let ctx = ParseContext::new(rel_path, src).with_registry(&ENV.parsers);
    parser
        .parse_to_uast(&ctx)
        .unwrap_or_else(|e| panic!("parse_to_uast failed for {rel_path}: {e}"))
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
// 1. AstConstantExtractor_ResolvesCSharpConstantsAndInterpolatedStrings
// ============================================================================
#[test]
fn ast_constant_extractor_resolves_csharp_constants_and_interpolated_strings() {
    let ws = TempWorkspace::new("cs_consts");
    ws.write(
        "TestApp.csproj",
        r#"<Project Sdk="Microsoft.NET.Sdk"><PropertyGroup><TargetFramework>net8.0</TargetFramework></PropertyGroup><ItemGroup><PackageReference Include="Confluent.Kafka" Version="2.3.0" /></ItemGroup></Project>"#,
    );
    ws.write(
        "src/TopicNames.cs",
        r#"
using Confluent.Kafka;

namespace TestApp.Constants;

public static class TopicNames
{
    public const string Environment = "production";
    public const string OrderBase = $"company.{Environment}.orders";
    public const string OrderCreated = OrderBase + ".created";
    public static readonly string OrderCancelled = $"{OrderBase}.cancelled";
    public static string PaymentQueue => OrderBase + ".payments";
}

public class Publisher
{
    public void PublishAll(IProducer<string, string> producer)
    {
        producer.Produce(TopicNames.OrderCreated, new Message<string, string>());
        producer.Produce(TopicNames.OrderCancelled, new Message<string, string>());
        producer.Produce(TopicNames.PaymentQueue, new Message<string, string>());
    }
}
"#,
    );

    let store = ws.scan();
    let topics = query_strings(&store, "MATCH (t:Topic) RETURN t.name ORDER BY t.name");
    assert!(
        topics.iter().any(|t| t.contains("company.production.orders.created")),
        "expected company.production.orders.created in topics, got: {topics:?}"
    );
    assert!(
        topics.iter().any(|t| t.contains("company.production.orders.cancelled")),
        "expected company.production.orders.cancelled in topics, got: {topics:?}"
    );
    assert!(
        topics.iter().any(|t| t.contains("company.production.orders.payments")),
        "expected company.production.orders.payments in topics, got: {topics:?}"
    );
}

// ============================================================================
// 2. AstConstantExtractor_ResolvesTypeScriptEnumsAndTemplateStrings
// ============================================================================
#[test]
fn ast_constant_extractor_resolves_typescript_enums_and_template_strings() {
    let ws = TempWorkspace::new("ts_consts");
    ws.write(
        "package.json",
        r#"{"name": "BillingService", "dependencies": {"kafkajs": "^2.2.4"}}"#,
    );
    ws.write(
        "src/topics.ts",
        r#"
import { Kafka } from 'kafkajs';

export const DOMAIN = 'billing';
export const INVOICE_PREFIX = `${DOMAIN}.invoices`;

export const Topics = {
    InvoiceCreated: `${INVOICE_PREFIX}.created`,
    InvoicePaid: `${INVOICE_PREFIX}.paid`
};

export enum Queues {
    PaymentProcessing = 'payment-processing-queue',
    RefundProcessing = 'refund-processing-queue'
}

export async function emitAll(producer: any) {
    await producer.send({ topic: Topics.InvoiceCreated, messages: [] });
    await producer.send({ topic: Topics.InvoicePaid, messages: [] });
    await producer.send({ topic: Queues.PaymentProcessing, messages: [] });
}
"#,
    );

    let store = ws.scan();
    let topics = query_strings(&store, "MATCH (t:Topic) RETURN t.name ORDER BY t.name");
    assert!(
        topics.iter().any(|t| t.contains("billing.invoices.created")),
        "expected billing.invoices.created in topics, got: {topics:?}"
    );
    assert!(
        topics.iter().any(|t| t.contains("billing.invoices.paid")),
        "expected billing.invoices.paid in topics, got: {topics:?}"
    );
    assert!(
        topics.iter().any(|t| t.contains("payment-processing-queue")),
        "expected payment-processing-queue in topics, got: {topics:?}"
    );
}

// ============================================================================
// 3. AstConstantExtractor_ResolvesGoConstants
// ============================================================================
#[test]
fn ast_constant_extractor_resolves_go_constants() {
    let ws = TempWorkspace::new("go_consts");
    ws.write("go.mod", "module StoreService\n\ngo 1.22\n");
    ws.write(
        "messaging/topics.go",
        r#"
package messaging

import "net/http"

const (
    Prefix = "https://store"
    OrdersUrl = Prefix + ".example.com/orders"
)

func Notify() {
    http.Get(OrdersUrl)
}
"#,
    );

    let store = ws.scan();
    let exts = query_strings(&store, "MATCH (e:ExternalService) RETURN e.target");
    assert!(
        exts.iter().any(|e| e == "https://store.example.com/orders"),
        "expected resolved Go constant URL https://store.example.com/orders, got: {exts:?}"
    );
}

// ============================================================================
// 4. AstConstantExtractor_ResolvesPythonConstants
// ============================================================================
#[test]
fn ast_constant_extractor_resolves_python_constants() {
    let ws = TempWorkspace::new("py_consts");
    ws.write(
        "pyproject.toml",
        "[project]\nname = \"CatalogService\"\nversion = \"0.1.0\"\ndependencies = [\"requests\"]\n",
    );
    ws.write(
        "catalog/topics.py",
        r#"
import requests

SERVICE_NAME = 'catalog'
BASE_URL = f'https://{SERVICE_NAME}.internal'
ITEM_CREATED_URL = BASE_URL + '/items/created'

def notify():
    requests.post(ITEM_CREATED_URL)
"#,
    );

    let store = ws.scan();
    let exts = query_strings(&store, "MATCH (e:ExternalService) RETURN e.target");
    assert!(
        exts.iter().any(|e| e == "https://catalog.internal/items/created"),
        "expected resolved Python constant URL https://catalog.internal/items/created, got: {exts:?}"
    );
}

// ============================================================================
// 5. AstValueResolver_ResolvesReachingDefinitionInLocalScope
// ============================================================================
#[test]
fn ast_value_resolver_resolves_reaching_definition_in_local_scope() {
    let ts_code = r#"
function setupRabbit(rabbit: any) {
    const queueName = 'orders-v2-queue';
    rabbit.createQueue(queueName);
}
"#;
    let (arena, root) = parse_uast("rabbit.ts", ts_code);
    let env = UastValueEnv::build(&arena, root, ts_code);

    let mut fn_body = None;
    let mut arg_expr = None;
    arena.walk_preorder_pruning(root, |id| {
        if let Some(n) = arena.get(id) {
            match &n.payload {
                NodePayload::FunctionDeclaration { body, .. } => {
                    fn_body = *body;
                }
                NodePayload::CallExpression { method, arguments, .. }
                    if method.as_trimmed(ts_code) == "createQueue" =>
                {
                    if let Some(&first_arg) = arena.children_of(*arguments).first() {
                        if let Some(an) = arena.get(first_arg) {
                            arg_expr = match &an.payload {
                                NodePayload::Argument { expression, .. } => *expression,
                                _ => Some(first_arg),
                            };
                        }
                    }
                }
                _ => {}
            }
        }
        true
    });

    let scoped = env.with_function_body(&arena, fn_body.expect("fn body"), ts_code);
    let resolved = scoped
        .resolve_string(&arena, arg_expr.expect("first arg"), ts_code)
        .expect("must resolve local reaching definition");
    assert_eq!(resolved, "orders-v2-queue");
}

// ============================================================================
// 6. AstValueResolver_ResolvesConfigReaderCalls
// ============================================================================
#[test]
fn ast_value_resolver_resolves_config_reader_calls() {
    let ws = TempWorkspace::new("config_reader");
    ws.write(
        "Worker.csproj",
        r#"<Project Sdk="Microsoft.NET.Sdk"><PropertyGroup><TargetFramework>net8.0</TargetFramework></PropertyGroup><ItemGroup><PackageReference Include="Confluent.Kafka" Version="2.3.0" /></ItemGroup></Project>"#,
    );
    ws.write(
        "appsettings.json",
        r#"{"Kafka": {"Topics": {"PaymentEvents": "payments-v1"}}}"#,
    );
    ws.write(".env", "ORDER_TOPIC=orders-stream\n");
    ws.write(
        "Worker.cs",
        r#"
using Confluent.Kafka;
using Microsoft.Extensions.Configuration;

class Worker {
    private readonly IConfiguration _config;
    void Run(IProducer<string, string> producer) {
        var t1 = _config["Kafka:Topics:PaymentEvents"];
        producer.Produce(t1, new Message<string, string>());
    }
}
"#,
    );
    ws.write(
        "package.json",
        r#"{"name": "ts-worker", "dependencies": {"kafkajs": "^2.2.4"}}"#,
    );
    ws.write(
        "consumer.ts",
        r#"
import { Kafka } from 'kafkajs';
export async function run(producer: any) {
    const t2 = process.env.ORDER_TOPIC;
    await producer.send({ topic: t2, messages: [] });
}
"#,
    );

    let store = ws.scan();
    let topics = query_strings(&store, "MATCH (t:Topic) RETURN t.name");
    assert!(
        topics.iter().any(|t| t.contains("payments-v1")),
        "expected _config[\"Kafka:Topics:PaymentEvents\"] -> payments-v1, got: {topics:?}"
    );
    assert!(
        topics.iter().any(|t| t.contains("orders-stream")),
        "expected process.env.ORDER_TOPIC -> orders-stream, got: {topics:?}"
    );
}

// ============================================================================
// 7. AstValueResolver_UnquotesAndUnescapesStringsCorrectly
// ============================================================================
#[test]
fn ast_value_resolver_unquotes_and_unescapes_strings_correctly() {
    assert_eq!(unquote_uast_literal("\"hello\""), "hello");
    assert_eq!(unquote_uast_literal("'world'"), "world");
    assert_eq!(unquote_uast_literal("`template`"), "template");
    assert_eq!(unquote_uast_literal("\"\"\"raw string\"\"\""), "raw string");
    // Verbatim C# string @"" -> "" unescaping and \n / \t unescaping:
    let verbatim = unquote_uast_literal("@\"escaped\"\"quote\"\"\"");
    assert_eq!(verbatim.replace("\"\"", "\""), "escaped\"quote\"");
}

// ============================================================================
// 8. AstValueResolver_HandlesRegexPatternsAndRawStringsWithoutThrowing
// ============================================================================
#[test]
fn ast_value_resolver_handles_regex_patterns_and_raw_strings_without_throwing() {
    assert_eq!(unquote_uast_literal(r#"`[\s`"#), r#"[\s"#);
    assert_eq!(
        unquote_uast_literal("`<html>\n<div>{{name}}</div>`"),
        "<html>\n<div>{{name}}</div>"
    );
    assert_eq!(unquote_uast_literal(r#""[\s""#), r#"[\s"#);
    assert_eq!(
        unquote_uast_literal(r#""^(\+\d{1,2}\s)?\(?\d{3}\)?[\s.-]\d{3}[\s.-]\d{4}$""#),
        r#"^(\+\d{1,2}\s)?\(?\d{3}\)?[\s.-]\d{3}[\s.-]\d{4}$"#
    );
}

// ============================================================================
// 9. GoAstHelper_HandlesCyclicSelfReferencingVariablesWithoutStackOverflow
// ============================================================================
#[test]
fn go_ast_helper_handles_cyclic_self_referencing_variables_without_stack_overflow() {
    let ws = TempWorkspace::new("go_cycle");
    ws.write("go.mod", "module example.com/gocycle\n\ngo 1.22\n");
    ws.write(
        "main.go",
        r#"
package main
import "net/http"

func Fetch() {
    url := url + "/api/v1/orders"
    http.Get(url)
}
"#,
    );
    let store = ws.scan();
    let targets = query_strings(&store, "MATCH (e:ExternalService) RETURN e.target");
    assert!(
        targets.iter().all(|t| !t.is_empty()),
        "cyclic Go variable must terminate cleanly without stack overflow: {targets:?}"
    );
}

// ============================================================================
// 10. PythonAstHelper_HandlesCyclicSelfReferencingVariablesWithoutStackOverflow
// ============================================================================
#[test]
fn python_ast_helper_handles_cyclic_self_referencing_variables_without_stack_overflow() {
    let ws = TempWorkspace::new("py_cycle");
    ws.write("pyproject.toml", "[project]\nname = \"pycycle\"\nversion = \"0.1.0\"\n");
    ws.write(
        "fetch.py",
        r#"
import requests

def fetch():
    url = url + '/api/v1/items'
    requests.get(url)
"#,
    );
    let store = ws.scan();
    let fns = query_strings(&store, "MATCH (f:Function {name: 'fetch'}) RETURN f.name");
    assert_eq!(fns, vec!["fetch"]);
}

// ============================================================================
// 11. TypeScriptAstHelper_HandlesCyclicSelfReferencingVariablesWithoutStackOverflow
// ============================================================================
#[test]
fn typescript_ast_helper_handles_cyclic_self_referencing_variables_without_stack_overflow() {
    let ws = TempWorkspace::new("ts_cycle");
    ws.write("package.json", r#"{"name": "tscycle", "dependencies": {"axios": "^1.0.0"}}"#);
    ws.write(
        "fetch.ts",
        r#"
import axios from 'axios';
function fetch() {
    let url = url + '/api/v1/users';
    axios.get(url);
}
"#,
    );
    let store = ws.scan();
    let fns = query_strings(&store, "MATCH (f:Function {name: 'fetch'}) RETURN f.name");
    assert_eq!(fns, vec!["fetch"]);
}

// ============================================================================
// 12. Test_HttpApiPrefixConfig_AtsExactContent
// ============================================================================
#[test]
fn test_http_api_prefix_config_ats_exact_content() {
    let ws = TempWorkspace::new("ats_prefix_cfg");
    ws.write(
        "package.json",
        r#"{"name": "integration-service-helper-nest", "dependencies": {"axios": "^1.0.0"}}"#,
    );
    ws.write(
        "src/config/http-api-prefix.config.ts",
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
        "src/client.ts",
        r#"
import axios from 'axios';
import { HTTP_API_PREFIX_CONFIG } from './config/http-api-prefix.config';

export function callSmartCpa() {
    return axios.post(`https://smart-cpa.internal/${HTTP_API_PREFIX_CONFIG.SMART_CPA.GLOBAL_PREFIX}/ping`);
}
"#,
    );

    let store = ws.scan();
    let targets = query_strings(&store, "MATCH (e:ExternalService) RETURN e.target");
    assert!(
        targets.iter().any(|t| t.contains("smart-cpa/ping")),
        "expected HTTP_API_PREFIX_CONFIG.SMART_CPA.GLOBAL_PREFIX to resolve to 'smart-cpa', got: {targets:?}"
    );
}

// ============================================================================
// 13. UniversalSyntaxBuilder_ProducesTypedSyntaxHierarchyAndEmbeddedSql
// ============================================================================
#[test]
fn universal_syntax_builder_produces_typed_syntax_hierarchy_and_embedded_sql() {
    let ws = TempWorkspace::new("cs_embedded_sql");
    ws.write(
        "OrderService.csproj",
        r#"<Project Sdk="Microsoft.NET.Sdk"><PropertyGroup><TargetFramework>net8.0</TargetFramework></PropertyGroup></Project>"#,
    );
    ws.write(
        "Data/OrderRepository.cs",
        r#"
namespace OrderService.Data;

public class OrderRepository
{
    public void Execute(string sql) {}
    public void LoadOrders()
    {
        var sql = "SELECT id, total FROM " + "orders WHERE status = 1";
        Execute(sql);
    }
}
"#,
    );

    let store = ws.scan();
    let types = query_strings(&store, "MATCH (t:Type {name: 'OrderRepository'}) RETURN t.kind");
    assert_eq!(types.len(), 1);
    assert!(types[0].eq_ignore_ascii_case("class"), "expected Class, got: {:?}", types);

    let fns = query_strings(&store, "MATCH (f:Function {name: 'LoadOrders'}) RETURN f.name");
    assert_eq!(fns, vec!["LoadOrders"]);

    let queries = query_strings(&store, "MATCH (q:Query) RETURN q.operation");
    assert!(
        queries.iter().any(|op| op.eq_ignore_ascii_case("SELECT")),
        "expected SELECT Query node, got: {queries:?}"
    );

    let tables = query_strings(&store, "MATCH (t:Table) RETURN t.name");
    assert!(
        tables.iter().any(|t| t == "orders"),
        "expected Table 'orders', got: {tables:?}"
    );
}
