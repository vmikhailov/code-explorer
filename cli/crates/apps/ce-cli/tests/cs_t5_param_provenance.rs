//! Tier-5 parameter nature catalog, backward parameter slicing, and provenance tests
//! ported from `code-explorer-cs/cli/tests/CodeExplorer.Tests/ParameterNatureProvenanceTests.cs` (12 tests).

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::LazyLock;

use ce_indexing::{IndexOptions, IndexerV2, SemanticsRegistry};
use ce_ontology::{CallLiteralRole, ParameterNature};
use ce_parser_common::CommonPlatform;
use ce_parser_dotnet::DotnetPlatform;
use ce_parser_js::JsPlatform;
use ce_parser_jvm::JvmPlatform;
use ce_parser_sdk::{ParseContext, ParserRegistry};
use ce_semantics::dotnet::profiles::CSHARP_SEMANTIC_PROFILE;
use ce_semantics::js::profiles::TYPESCRIPT_SEMANTIC_PROFILE;
use ce_semantics::jvm::profiles::JAVA_SEMANTIC_PROFILE;
use ce_semantics::uast_extractor::arg_collector::UastValueEnv;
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
    parsers.register_platform(&JvmPlatform);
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
            "ce2_t5_param_prov_{tag}_{}_{}",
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

fn query_rows(store: &GraphStore, cypher: &str) -> Vec<Vec<serde_json::Value>> {
    let empty = BTreeMap::new();
    store
        .execute_cypher(cypher, &empty)
        .unwrap_or_else(|e| panic!("cypher failed: {cypher}: {e}"))
        .rows
}

// ============================================================================
// 1. Catalog_Resolves_Database_Methods_As_SqlQuery
// ============================================================================
#[test]
fn catalog_resolves_database_methods_as_sql_query() {
    for callee in [
        "Query",
        "QueryAsync",
        "Execute",
        "ExecuteAsync",
        "ExecuteSqlRaw",
        "FromSqlRaw",
        "FromSql",
        "conn.ExecuteReader",
    ] {
        assert_eq!(
            CSHARP_SEMANTIC_PROFILE.resolve_parameter_nature(callee, 0),
            Some(ParameterNature::SqlQuery),
            "callee {callee} must resolve to SqlQuery"
        );
    }
    assert_eq!(
        TYPESCRIPT_SEMANTIC_PROFILE.resolve_parameter_nature("db.raw", 0),
        Some(ParameterNature::SqlQuery)
    );
    assert_eq!(
        JAVA_SEMANTIC_PROFILE.resolve_parameter_nature("client.prepareStatement", 0),
        Some(ParameterNature::SqlQuery)
    );
}

// ============================================================================
// 2. Catalog_Resolves_Http_Methods_As_UrlOrRoute
// ============================================================================
#[test]
fn catalog_resolves_http_methods_as_url_or_route() {
    for callee in ["GetAsync", "PostAsync", "client.GetStringAsync"] {
        assert_eq!(
            CSHARP_SEMANTIC_PROFILE.resolve_parameter_nature(callee, 0),
            Some(ParameterNature::UrlOrRoute),
            "callee {callee} must resolve to UrlOrRoute"
        );
    }
    for callee in ["fetch", "axios.get"] {
        assert_eq!(
            TYPESCRIPT_SEMANTIC_PROFILE.resolve_parameter_nature(callee, 0),
            Some(ParameterNature::UrlOrRoute),
            "callee {callee} must resolve to UrlOrRoute"
        );
    }
}

// ============================================================================
// 3. Catalog_Resolves_Connection_Methods_As_ConnectionString
// ============================================================================
#[test]
fn catalog_resolves_connection_methods_as_connection_string() {
    for callee in ["SqlConnection", "NpgsqlConnection", "UseSqlServer"] {
        assert_eq!(
            CSHARP_SEMANTIC_PROFILE.resolve_parameter_nature(callee, 0),
            Some(ParameterNature::ConnectionString),
            "callee {callee} must resolve to ConnectionString"
        );
    }
    assert_eq!(
        TYPESCRIPT_SEMANTIC_PROFILE.resolve_parameter_nature("createPool", 0),
        Some(ParameterNature::ConnectionString)
    );
}

// ============================================================================
// 4. Catalog_Resolves_File_Methods_As_FilePath
// ============================================================================
#[test]
fn catalog_resolves_file_methods_as_file_path() {
    for callee in ["ReadAllText", "File.WriteAllLines"] {
        assert_eq!(
            CSHARP_SEMANTIC_PROFILE.resolve_parameter_nature(callee, 0),
            Some(ParameterNature::FilePath),
            "callee {callee} must resolve to FilePath"
        );
    }
    assert_eq!(
        TYPESCRIPT_SEMANTIC_PROFILE.resolve_parameter_nature("readFile", 0),
        Some(ParameterNature::FilePath)
    );
}

// ============================================================================
// 5. ClassifyByName_Detects_Nature_From_Identifier
// ============================================================================
#[test]
fn classify_by_name_detects_nature_from_identifier() {
    let ws = TempWorkspace::new("param_name_nature");
    ws.write(
        "package.json",
        r#"{"name": "param-nature-app", "dependencies": {"pg": "^8.11.0", "axios": "^1.0.0"}}"#,
    );
    ws.write(
        "src/svc.ts",
        r#"
export function run(
    sqlQuery: string,
    dbQuery: string,
    selectStmt: string,
    connectionString: string,
    apiUrl: string,
    userProfileRoute: string,
    configFilePath: string,
    eventTopic: string,
    authSecret: string,
    userName: string
) {}
"#,
    );
    let store = ws.scan();
    let rows = query_rows(
        &store,
        "MATCH (:Function {name: 'run'})-[:HAS_PARAMETER]->(p:Parameter) RETURN p.name, p.nature",
    );
    let by_name: BTreeMap<String, String> = rows
        .into_iter()
        .map(|r| (str_cell(&r[0]), str_cell(&r[1])))
        .collect();
    assert_eq!(by_name.get("sqlQuery").map(String::as_str), Some("SqlQuery"));
    assert_eq!(by_name.get("dbQuery").map(String::as_str), Some("SqlQuery"));
    assert_eq!(by_name.get("selectStmt").map(String::as_str), Some("SqlQuery"));
    assert_eq!(
        by_name.get("connectionString").map(String::as_str),
        Some("ConnectionString")
    );
    assert_eq!(by_name.get("apiUrl").map(String::as_str), Some("UrlOrRoute"));
    assert_eq!(
        by_name.get("userProfileRoute").map(String::as_str),
        Some("UrlOrRoute")
    );
    assert_eq!(
        by_name.get("configFilePath").map(String::as_str),
        Some("FilePath")
    );
    assert_eq!(
        by_name.get("eventTopic").map(String::as_str),
        Some("TopicOrQueue")
    );
    assert_eq!(
        by_name.get("authSecret").map(String::as_str),
        Some("SecretOrHeader")
    );
    assert!(by_name.get("userName").is_none_or(|v| v.is_empty()));
}

// ============================================================================
// 6. BackwardParameterSlicer_Traces_Literal_CallArgument
// ============================================================================
#[test]
fn backward_parameter_slicer_traces_literal_call_argument() {
    let cs_code = r#"
class Repo {
    void Run(dynamic db) {
        db.Query("SELECT id, name FROM users");
    }
}
"#;
    let (arena, root) = parse_uast("Repo.cs", cs_code);
    let env = UastValueEnv::build(&arena, root, cs_code);
    let mut resolved = None;
    arena.walk_preorder_pruning(root, |id| {
        if let Some(n) = arena.get(id)
            && let NodePayload::CallExpression { method, arguments, .. } = &n.payload
            && method.as_trimmed(cs_code) == "Query"
            && let Some(&first_arg) = arena.children_of(*arguments).first()
            && let Some(an) = arena.get(first_arg)
        {
            let expr = match &an.payload {
                NodePayload::Argument { expression: Some(e), .. } => *e,
                _ => first_arg,
            };
            resolved = env.resolve_string(&arena, expr, cs_code);
        }
        true
    });
    assert_eq!(
        CSHARP_SEMANTIC_PROFILE.resolve_parameter_nature("Query", 0),
        Some(ParameterNature::SqlQuery)
    );
    assert_eq!(resolved.as_deref(), Some("SELECT id, name FROM users"));
}

// ============================================================================
// 7. BackwardParameterSlicer_Traces_ReachingDefinition_Variable
// ============================================================================
#[test]
fn backward_parameter_slicer_traces_reaching_definition_variable() {
    let cs_code = r#"
class Repo {
    void Run(dynamic db) {
        var mySql = "SELECT COUNT(*) FROM orders";
        db.ExecuteAsync(mySql);
    }
}
"#;
    let (arena, root) = parse_uast("Repo.cs", cs_code);
    let env = UastValueEnv::build(&arena, root, cs_code);
    let mut fn_body = None;
    let mut arg_expr = None;
    arena.walk_preorder_pruning(root, |id| {
        if let Some(n) = arena.get(id) {
            match &n.payload {
                NodePayload::FunctionDeclaration { body, .. } => fn_body = *body,
                NodePayload::CallExpression { method, arguments, .. }
                    if method.as_trimmed(cs_code) == "ExecuteAsync" =>
                {
                    if let Some(&first) = arena.children_of(*arguments).first()
                        && let Some(an) = arena.get(first)
                    {
                        arg_expr = match &an.payload {
                            NodePayload::Argument { expression, .. } => *expression,
                            _ => Some(first),
                        };
                    }
                }
                _ => {}
            }
        }
        true
    });
    let scoped = env.with_function_body(&arena, fn_body.expect("body"), cs_code);
    assert_eq!(
        CSHARP_SEMANTIC_PROFILE.resolve_parameter_nature("ExecuteAsync", 0),
        Some(ParameterNature::SqlQuery)
    );
    assert_eq!(
        scoped.resolve_string(&arena, arg_expr.expect("arg"), cs_code).as_deref(),
        Some("SELECT COUNT(*) FROM orders")
    );
}

// ============================================================================
// 8. CallLiteralNode_Maintains_Assigned_Nature
// ============================================================================
#[test]
fn call_literal_node_maintains_assigned_role_and_nature() {
    let role = ce_semantics::classify_call_literal_role_generic("QueryAsync", "SELECT * FROM accounts", false);
    assert_eq!(role, CallLiteralRole::QueryBuilder);
    assert_eq!(
        CSHARP_SEMANTIC_PROFILE.resolve_parameter_nature("QueryAsync", 0),
        Some(ParameterNature::SqlQuery)
    );
}

// ============================================================================
// 9. Catalog_ObjectPropertyRoles_Distinguishes_DbQuery_From_UiText
// ============================================================================
#[test]
fn catalog_object_property_roles_distinguishes_db_query_from_ui_text() {
    assert_eq!(
        TYPESCRIPT_SEMANTIC_PROFILE.resolve_object_property_nature("client.query", "text"),
        Some(ParameterNature::SqlQuery)
    );
    assert_eq!(
        TYPESCRIPT_SEMANTIC_PROFILE.resolve_object_property_nature("button.setOptions", "text"),
        None
    );
    assert_eq!(
        TYPESCRIPT_SEMANTIC_PROFILE.resolve_object_property_nature("axios.request", "url"),
        Some(ParameterNature::UrlOrRoute)
    );
    assert_eq!(
        TYPESCRIPT_SEMANTIC_PROFILE.resolve_object_property_nature("axios.create", "baseURL"),
        Some(ParameterNature::UrlOrRoute)
    );
    assert_eq!(
        TYPESCRIPT_SEMANTIC_PROFILE.resolve_object_property_nature("svg.render", "path"),
        None
    );
    assert_eq!(
        TYPESCRIPT_SEMANTIC_PROFILE.resolve_object_property_nature("http.request", "path"),
        Some(ParameterNature::UrlOrRoute)
    );
    assert_eq!(
        TYPESCRIPT_SEMANTIC_PROFILE.resolve_object_property_nature("broker.send", "routingKey"),
        Some(ParameterNature::TopicOrQueue)
    );
}

// ============================================================================
// 10. ConstantValueClassifier_Classifies_4D_SemanticValues
// ============================================================================
#[test]
fn constant_value_classifier_classifies_4d_semantic_values() {
    let ws = TempWorkspace::new("val_kind_4d");
    ws.write(
        "package.json",
        r#"{"name": "cls-4d", "dependencies": {"pg": "^8.11.0", "axios": "^1.0.0"}}"#,
    );
    ws.write(
        "src/ops.ts",
        r#"
import axios from 'axios';
import { Pool } from 'pg';
const pool = new Pool();
export async function runAll() {
    await pool.query("/* comment */ SELECT id FROM orders");
    await axios.post("https://api.stripe.com/v1/charges");
}
"#,
    );
    let store = ws.scan();
    let rows = query_rows(
        &store,
        "MATCH (arg:CallArgument) RETURN arg.expression AS expr, arg.value_kind AS vkind",
    );
    assert!(
        rows.iter().any(|r| str_cell(&r[1]) == "SqlDml"),
        "expected CallArgument value_kind == 'SqlDml', got: {rows:?}"
    );
    assert!(
        rows.iter().any(|r| str_cell(&r[1]) == "UrlPublicDomain"),
        "expected CallArgument value_kind == 'UrlPublicDomain', got: {rows:?}"
    );
}

// ============================================================================
// 11. GraphIndexing_InterproceduralSqlWrappers_ColorsParameters_FlowsTo_And_GroundsTablesDownward
// ============================================================================
#[test]
fn graph_indexing_interprocedural_sql_wrappers_colors_parameters_flows_to_and_grounds_tables() {
    let ws = TempWorkspace::new("interproc_sql");
    ws.write(
        "BillingService/BillingService.csproj",
        r#"<Project Sdk="Microsoft.NET.Sdk.Web">
  <PropertyGroup><TargetFramework>net10.0</TargetFramework></PropertyGroup>
  <ItemGroup>
    <PackageReference Include="Dapper" Version="2.1.35" />
    <PackageReference Include="Npgsql" Version="8.0.0" />
  </ItemGroup>
</Project>"#,
    );
    ws.write(
        "BillingService/OrderRepository.cs",
        r#"
using System.Data;
using System.Threading.Tasks;
using Dapper;

namespace BillingService;

public interface IOrderRepository
{
    Task QueryReadOnlyAsync(string rawSql);
    Task FindAllFromTableAsync(string tableName);
}

public class OrderRepository : IOrderRepository
{
    private readonly IDbConnection _conn;
    public OrderRepository(IDbConnection conn) => _conn = conn;

    public async Task QueryReadOnlyAsync(string rawSql)
    {
        await _conn.QueryAsync(rawSql);
    }

    public async Task FindAllFromTableAsync(string tableName)
    {
        await _conn.QueryAsync("SELECT * FROM " + tableName);
    }
}
"#,
    );
    ws.write(
        "BillingService/OrderAppService.cs",
        r#"
using System.Threading.Tasks;
using Microsoft.Extensions.Logging;

namespace BillingService;

public class OrderAppService
{
    private const string OpenOrdersSql = "SELECT id, total FROM customer_orders WHERE status = 'OPEN'";
    private readonly IOrderRepository _repo;
    private readonly ILogger<OrderAppService> _logger;

    public OrderAppService(IOrderRepository repo, ILogger<OrderAppService> logger)
    {
        _repo = repo;
        _logger = logger;
    }

    public async Task LoadDashboardAsync()
    {
        _logger.LogInformation("Select item from menu to update account");
        await _repo.QueryReadOnlyAsync(OpenOrdersSql);
        await _repo.FindAllFromTableAsync("billing_invoices");
    }
}
"#,
    );

    let store = ws.scan();

    // 1. Colored :Parameter nodes exist for rawSql & tableName
    let param_rows = query_rows(
        &store,
        "MATCH (fn:Function)-[:HAS_PARAMETER]->(p:Parameter) RETURN fn.name AS fnName, p.name AS paramName, p.nature AS nature",
    );
    assert!(
        param_rows
            .iter()
            .any(|r| str_cell(&r[1]) == "rawSql" && str_cell(&r[2]) == "SqlQuery"),
        "rawSql parameter must be colored SqlQuery: {param_rows:?}"
    );
    assert!(
        param_rows
            .iter()
            .any(|r| str_cell(&r[1]) == "tableName" && str_cell(&r[2]) == "SqlQuery"),
        "tableName parameter must be colored SqlQuery: {param_rows:?}"
    );

    // 2. Zero CallArgument noise on LogInformation
    let noise = query_rows(
        &store,
        "MATCH (arg:CallArgument) WHERE arg.expression CONTAINS 'Select item from menu' RETURN arg.id",
    );
    assert!(noise.is_empty(), "LogInformation must not emit CallArgument noise: {noise:?}");

    // 3. Interprocedural FLOWS_TO chain from LoadDashboardAsync's CallArgument to sink
    let flow_rows = query_rows(
        &store,
        "MATCH (caller:Function {name: 'LoadDashboardAsync'})-[:PASSES_ARGUMENT]->(arg:CallArgument)-[:FLOWS_TO*1..3]->(sink) \
         WHERE arg.expression CONTAINS 'OpenOrdersSql' \
         RETURN arg.id",
    );
    assert!(!flow_rows.is_empty(), "expected interprocedural FLOWS_TO chain from LoadDashboardAsync");

    // 4. Downward Table -[:TARGETED_BY]-> CallArgument for BOTH customer_orders AND billing_invoices
    let target_rows = query_rows(
        &store,
        "MATCH (tbl:Table)-[:TARGETED_BY]->(arg:CallArgument)<-[:PASSES_ARGUMENT]-(fn:Function {name: 'LoadDashboardAsync'}) \
         RETURN tbl.name AS tableName",
    );
    let tbls: Vec<String> = target_rows.iter().map(|r| str_cell(&r[0])).collect();
    assert!(tbls.iter().any(|t| t == "customer_orders"), "expected customer_orders TARGETED_BY: {tbls:?}");
    assert!(tbls.iter().any(|t| t == "billing_invoices"), "expected billing_invoices TARGETED_BY: {tbls:?}");
}

// ============================================================================
// 12. GraphIndexing_TypeScriptOptionsObject_And_CompositeEnvUrl_PreservesProvenanceAndLayerHierarchy
// ============================================================================
#[test]
fn graph_indexing_ts_options_object_and_composite_env_url_preserves_provenance() {
    let ws = TempWorkspace::new("ts_opts_composite");
    ws.write(
        "package.json",
        r#"{"name": "ledger-service", "dependencies": {"pg": "^8.11.0", "axios": "^1.6.0"}}"#,
    );
    ws.write(
        "ledgerClient.ts",
        r#"
import axios from 'axios';
import { Pool } from 'pg';

const pool = new Pool();

export async function syncLedgerEntries() {
    const baseUrl = process.env.PAYMENTS_API_URL;
    await axios.get(baseUrl + '/v1/charges/settle');
    await pool.query({ text: 'SELECT id, amount FROM ledger_entries WHERE settled = false' });
}
"#,
    );

    let store = ws.scan();

    // 1. Options object property_key = 'text' grounded to Table('ledger_entries')
    let opt_rows = query_rows(
        &store,
        "MATCH (tbl:Table {name: 'ledger_entries'})-[:TARGETED_BY]->(arg:CallArgument) \
         RETURN arg.property_key AS propKey, arg.nature AS nature, arg.value_kind AS vkind",
    );
    assert_eq!(opt_rows.len(), 1, "expected 1 TARGETED_BY CallArgument on ledger_entries: {opt_rows:?}");
    assert_eq!(str_cell(&opt_rows[0][0]), "text");
    assert_eq!(str_cell(&opt_rows[0][1]), "SqlQuery");
    assert_eq!(str_cell(&opt_rows[0][2]), "SqlDml");

    // 2. Composite URL slices: CompositeBase (ConfigOrEnv) + CompositeSuffix (InternalConstant, UrlRelativeRoute)
    let url_rows = query_rows(
        &store,
        "MATCH (:Function {name: 'syncLedgerEntries'})-[:PASSES_ARGUMENT]->(arg:CallArgument {nature: 'UrlOrRoute'}) \
         RETURN arg.expression_role AS role, arg.provenance AS prov, arg.origin_symbol AS sym, arg.resolved_value AS val, arg.value_kind AS vkind",
    );
    assert!(
        url_rows.iter().any(|r| {
            str_cell(&r[0]) == "CompositeBase"
                && str_cell(&r[1]) == "ConfigOrEnv"
                && str_cell(&r[2]) == "PAYMENTS_API_URL"
        }),
        "expected CompositeBase ConfigOrEnv PAYMENTS_API_URL, got: {url_rows:?}"
    );
    assert!(
        url_rows.iter().any(|r| {
            str_cell(&r[0]) == "CompositeSuffix"
                && str_cell(&r[1]) == "InternalConstant"
                && str_cell(&r[3]) == "/v1/charges/settle"
                && str_cell(&r[4]) == "UrlRelativeRoute"
        }),
        "expected CompositeSuffix InternalConstant /v1/charges/settle, got: {url_rows:?}"
    );
}
