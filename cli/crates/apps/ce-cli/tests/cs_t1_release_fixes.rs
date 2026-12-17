//! Port of:
//! - `ReleaseV130ImprovementsTests.cs` (3 tests)
//! - `ReleaseV14613BugFixTests.cs` (4 tests)
//! - `ReleaseV14614BugFixTests.cs` (2 tests)
//! - `ReleaseV14617BugFixTests.cs` (4 tests)
//! Total: 13 behavioral tests.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::LazyLock;
use std::sync::atomic::{AtomicU64, Ordering};

use ce_http_server::topology::{build_base_architecture_topology, build_domain_architecture};
use ce_indexing::{IndexOptions, IndexerV2, SemanticsRegistry};
use ce_ontology::{NodeKind, RelationshipKind};
use ce_parser_common::CommonPlatform;
use ce_parser_dotnet::DotnetPlatform;
use ce_parser_infra::InfraPlatform;
use ce_parser_sdk::ParserRegistry;
use ce_storage::GraphStore;
use ce_storage::security::validate_read_only_cypher;

struct SharedEnv {
    parsers: ParserRegistry,
    semantics: SemanticsRegistry,
}

static ENV: LazyLock<SharedEnv> = LazyLock::new(|| {
    let mut parsers = ParserRegistry::new();
    parsers.register_platform(&CommonPlatform);
    parsers.register_platform(&InfraPlatform);
    parsers.register_platform(&DotnetPlatform);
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
            "ce2_t1_relfixes_{tag}_{}_{}",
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

// ============================================================================
// 1. ReleaseV130ImprovementsTests (3 tests)
// ============================================================================

#[test]
fn test_cypher_security_allows_forbidden_words_in_string_literals() {
    assert!(
        validate_read_only_cypher(
            "MATCH (q:Query) WHERE q.name = 'DELETE Query' RETURN count(q)"
        )
        .is_ok()
    );
    assert!(
        validate_read_only_cypher(
            "MATCH (q:Query) WHERE q.name = \"CREATE Index\" RETURN q"
        )
        .is_ok()
    );
    assert!(
        validate_read_only_cypher("MATCH (n) WHERE n.action = 'drop table' RETURN n").is_ok()
    );
    assert!(
        validate_read_only_cypher("MATCH (n) WHERE n.mode = 'set default' RETURN n").is_ok()
    );
}

#[test]
fn test_cypher_security_blocks_real_mutations() {
    assert!(validate_read_only_cypher("MATCH (n) DELETE n").is_err());
    assert!(validate_read_only_cypher("MATCH (n) DETACH DELETE n").is_err());
    assert!(validate_read_only_cypher("CREATE (n:Test)").is_err());
    assert!(validate_read_only_cypher("MATCH (n) SET n.name = 'test'").is_err());
}

#[test]
fn test_orleans_and_mongo_and_efcore_indexing() {
    let ws = TempWorkspace::new("v130_orleans_mongo_ef");
    ws.write(
        "SampleApp/SampleApp.csproj",
        r#"<Project Sdk="Microsoft.NET.Sdk"></Project>"#,
    );
    ws.write(
        "SampleApp/Services.cs",
        r#"
using System;
using System.Threading.Tasks;
using Microsoft.AspNetCore.Mvc;
using Microsoft.EntityFrameworkCore;
using MongoDB.Driver;
using Orleans;

namespace SampleApp;

public interface IGameSessionGrain : IGrainWithGuidKey
{
    Task ConnectAsync();
}

public class GameSessionGrain : Grain, IGameSessionGrain
{
    public Task ConnectAsync() => Task.CompletedTask;
}

public class GameLauncher
{
    private readonly IGrainFactory _factory;
    public GameLauncher(IGrainFactory factory) => _factory = factory;
    public void Launch(Guid id) => _factory.GetGrain<IGameSessionGrain>(id);
}

public class GenericRepository<TEntity> where TEntity : class
{
    protected DbSet<TEntity> DbSet { get; set; }
}

public class AppDbContext : DbContext
{
    public DbSet<Order> Orders { get; set; }
}
public class Order { public int Id { get; set; } }

public class MongoRepo
{
    public void Setup(IMongoDatabase db)
    {
        var col = db.GetCollection<Order>("orders_collection");
    }
}

[ApiController]
[Route("api/[controller]")]
public class GameController : ControllerBase
{
    [HttpPost("connect")]
    public Task SessionConnectAsync() => Task.CompletedTask;

    public Task PlayAsync() => Task.CompletedTask;
}
"#,
    );

    let store = ws.scan();
    let eps = query_strings(&store, "MATCH (e:Endpoint) RETURN e.name");
    assert!(
        eps.iter().any(|e| e.contains("GameSessionGrain")),
        "Orleans Grain GameSessionGrain should be detected as Endpoint, got: {eps:?}"
    );
    assert!(
        !eps.iter().any(|e| e == "GET:/api/Game"),
        "Phantom GET:/api/Game endpoint should NOT exist, got: {eps:?}"
    );
    assert!(
        eps.iter().any(|e| e.contains("connect")),
        "Endpoint for 'connect' should exist, got: {eps:?}"
    );

    let tables = query_strings(&store, "MATCH (t:Table) RETURN t.name");
    assert!(
        !tables.iter().any(|t| t == "DbSet" || t == "IDbSet"),
        "Generic DbSet<TEntity> must NOT create Table named DbSet, got: {tables:?}"
    );
    assert!(
        tables.iter().any(|t| t == "Orders"),
        "Real Table 'Orders' should exist, got: {tables:?}"
    );
    assert!(
        tables.iter().any(|t| t == "orders_collection"),
        "MongoDB table 'orders_collection' should exist, got: {tables:?}"
    );
}

// ============================================================================
// 2. ReleaseV14613BugFixTests (4 tests)
// ============================================================================

#[test]
fn syntax_enricher_detect_declared_schema_does_not_guess_from_file_name_or_type() {
    let ws = TempWorkspace::new("v14613_no_guess_schema");
    ws.write("CustomersApp.csproj", r#"<Project Sdk="Microsoft.NET.Sdk"></Project>"#);
    ws.write("ICustomersDbContext.cs", "public interface ICustomersDbContext {}\n");
    ws.write(
        "CustomersReadDbContext.cs",
        "using Microsoft.EntityFrameworkCore;\npublic class CustomersReadDbContext : DbContext {}\n",
    );
    ws.write("ICustomerDbContext.cs", "public interface ICustomerDbContext {}\n");
    ws.write(
        "CustomersWriteDbContext.cs",
        "using Microsoft.EntityFrameworkCore;\npublic class CustomersWriteDbContext : DbContext {}\n",
    );

    let store = ws.scan();
    let schemas = query_strings(&store, "MATCH (s:DbSchema) RETURN s.name");
    assert!(
        !schemas
            .iter()
            .any(|s| s.eq_ignore_ascii_case("customers") || s.eq_ignore_ascii_case("customer")),
        "Declared schema must not be guessed from DbContext filename or type name, got: {schemas:?}"
    );
}

#[test]
fn configuration_parser_infer_and_create_service_from_connection_string_detects_postgresql_not_sqlserver() {
    let ws = TempWorkspace::new("v14613_pg_connstr");
    ws.write("Customers.csproj", r#"<Project Sdk="Microsoft.NET.Sdk.Web"></Project>"#);
    ws.write(
        "appsettings.development.json",
        r#"{
  "PostgresOptions": {
    "ConnectionString": "Server=localhost;Port=5432;Database=customers;User Id=postgres;Password=postgres;Include Error Detail=true"
  }
}"#,
    );

    let store = ws.scan();
    let empty = BTreeMap::new();
    let dbs: Vec<(String, String, String)> = store
        .execute_cypher(
            "MATCH (d:Database) RETURN d.name, coalesce(d.engine, ''), coalesce(d.category, '')",
            &empty,
        )
        .expect("query Database")
        .rows
        .iter()
        .map(|r| (str_cell(&r[0]), str_cell(&r[1]), str_cell(&r[2])))
        .collect();
    assert!(
        dbs.iter().any(|(n, eng, cat)| n == "customers"
            && eng.eq_ignore_ascii_case("PostgreSQL")
            && cat.eq_ignore_ascii_case("relational")),
        "Port=5432 + User Id=postgres must detect PostgreSQL (customers), not SQL Server, got: {dbs:?}"
    );
}

#[test]
fn post_index_analyzer_canonicalize_database_unifies_config_and_ast_nodes() {
    let ws = TempWorkspace::new("v14613_unify_cfg_ast");
    {
        let store = GraphStore::open(&ws.db).expect("open writable store");
        let proj_k = NodeKind::Project.id();
        let db_k = NodeKind::Database.id();
        let uses_db_k = RelationshipKind::UsesDb.id();
        store
            .seed_test_sql(&format!(
                "INSERT INTO nodes (nid, id, kind, name, path, file_path, properties) VALUES
                  (1, 'ws:p:app', {proj_k}, 'App', 'app', 'app', jsonb('{{\"role\":\"Service\",\"is_library\":\"false\"}}')),
                  (2, 'ws:db:pg_cfg', {db_k}, 'customers', '', '', jsonb('{{\"engine\":\"PostgreSQL\",\"db_type\":\"relational\"}}')),
                  (3, 'ws:db:pg_ast', {db_k}, 'PostgreSQL.customers', '', '', jsonb('{{\"engine\":\"PostgreSQL\",\"db_type\":\"relational\"}}')),
                  (4, 'ws:db:mg_cfg', {db_k}, 'customers', '', '', jsonb('{{\"engine\":\"MongoDB\",\"db_type\":\"document\"}}')),
                  (5, 'ws:db:mg_ast', {db_k}, 'MongoDB.customers', '', '', jsonb('{{\"engine\":\"MongoDB\",\"db_type\":\"document\"}}'));
                 INSERT INTO edges (from_id, to_id, kind, properties) VALUES
                  (1, 2, {uses_db_k}, jsonb('{{}}')),
                  (1, 3, {uses_db_k}, jsonb('{{}}')),
                  (1, 4, {uses_db_k}, jsonb('{{}}')),
                  (1, 5, {uses_db_k}, jsonb('{{}}'));"
            ))
            .expect("seed cfg + ast dbs");
    }
    let store = GraphStore::open_read_only(&ws.db).expect("open read-only");
    let arch = build_base_architecture_topology(&store, &ws.root, true, true, false)
        .expect("build_base_architecture_topology");
    let pg_nodes: Vec<_> = arch
        .nodes
        .iter()
        .filter(|n| n.kind == "Database" && n.name == "PostgreSQL.customers")
        .collect();
    assert_eq!(pg_nodes.len(), 1, "Config and AST PostgreSQL.customers must unify into 1 node, got: {:?}", arch.nodes);

    let mongo_nodes: Vec<_> = arch
        .nodes
        .iter()
        .filter(|n| n.kind == "Database" && n.name == "MongoDB.customers")
        .collect();
    assert_eq!(mongo_nodes.len(), 1, "Config and AST MongoDB.customers must unify into 1 node, got: {:?}", arch.nodes);
}

#[test]
fn post_index_analyzer_resolve_database_consolidations_merges_singular_plural_and_generic_concrete() {
    let ws = TempWorkspace::new("v14613_consolidate");
    {
        let store = GraphStore::open(&ws.db).expect("open writable store");
        let proj_k = NodeKind::Project.id();
        let db_k = NodeKind::Database.id();
        let uses_db_k = RelationshipKind::UsesDb.id();
        store
            .seed_test_sql(&format!(
                "INSERT INTO nodes (nid, id, kind, name, path, file_path, properties) VALUES
                  (1, 'ws:p:app', {proj_k}, 'App', 'app', 'app', jsonb('{{\"role\":\"Service\",\"is_library\":\"false\"}}')),
                  (2, 'pg:customer', {db_k}, 'PostgreSQL.customer', '', '', jsonb('{{\"engine\":\"PostgreSQL\",\"schema\":\"customer\",\"db_type\":\"relational\"}}')),
                  (3, 'pg:customers', {db_k}, 'PostgreSQL.customers', '', '', jsonb('{{\"engine\":\"PostgreSQL\",\"schema\":\"customers\",\"db_type\":\"relational\"}}')),
                  (4, 'mongo:generic', {db_k}, 'MongoDB', '', '', jsonb('{{\"engine\":\"MongoDB\",\"db_type\":\"document\"}}')),
                  (5, 'mongo:customers', {db_k}, 'MongoDB.customers', '', '', jsonb('{{\"engine\":\"MongoDB\",\"schema\":\"customers\",\"db_type\":\"document\"}}'));
                 INSERT INTO edges (from_id, to_id, kind, properties) VALUES
                  (1, 2, {uses_db_k}, jsonb('{{}}')),
                  (1, 3, {uses_db_k}, jsonb('{{}}')),
                  (1, 4, {uses_db_k}, jsonb('{{}}')),
                  (1, 5, {uses_db_k}, jsonb('{{}}'));"
            ))
            .expect("seed consolidation candidates");
    }
    let store = GraphStore::open_read_only(&ws.db).expect("open read-only");
    let arch = build_base_architecture_topology(&store, &ws.root, true, true, false)
        .expect("build_base_architecture_topology");
    let db_names: Vec<&str> = arch
        .nodes
        .iter()
        .filter(|n| n.kind == "Database")
        .map(|n| n.name.as_str())
        .collect();
    assert!(db_names.contains(&"PostgreSQL.customers"), "got: {db_names:?}");
    assert!(!db_names.contains(&"PostgreSQL.customer"), "singular PostgreSQL.customer must merge into PostgreSQL.customers, got: {db_names:?}");
    assert!(db_names.contains(&"MongoDB.customers"), "got: {db_names:?}");
    assert!(!db_names.contains(&"MongoDB"), "generic MongoDB must merge into MongoDB.customers, got: {db_names:?}");
}

// ============================================================================
// 3. ReleaseV14614BugFixTests (2 tests)
// ============================================================================

#[test]
fn configuration_parser_stamps_from_config_and_config_key() {
    let ws = TempWorkspace::new("v14614_cfg_stamp");
    ws.write("Customers.csproj", r#"<Project Sdk="Microsoft.NET.Sdk.Web"></Project>"#);
    ws.write(
        "appsettings.development.json",
        r#"{
  "PostgresOptions": {
    "ConnectionString": "Server=localhost;Port=5432;Database=customers;User Id=postgres;Password=postgres;"
  }
}"#,
    );

    let store = ws.scan();
    let empty = BTreeMap::new();
    let rows = store
        .execute_cypher(
            "MATCH (d:Database) RETURN d.name, coalesce(d.connection_name, '')",
            &empty,
        )
        .expect("query Database")
        .rows;
    assert!(!rows.is_empty(), "Expected Database node from config");
    assert!(
        rows.iter().any(|r| str_cell(&r[0]) == "customers"
            && str_cell(&r[1]).contains("PostgresOptions")),
        "Expected config Database 'customers' to stamp config key in connection_name, got: {rows:?}"
    );
}

#[test]
fn is_aspire_orchestrator_detects_apphost() {
    // 1. Metadata-based exclusion via framework/project_type/role (zero name-suffix heuristics).
    let ws = TempWorkspace::new("v14614_aspire");
    {
        let store = GraphStore::open(&ws.db).expect("open writable store");
        let proj_k = NodeKind::Project.id();
        store
            .seed_test_sql(&format!(
                "INSERT INTO nodes (nid, id, kind, name, path, file_path, properties) VALUES
                  (1, 'ws:p:1', {proj_k}, 'FoodDelivery.AppHost', 'src/FoodDelivery.AppHost', 'src/FoodDelivery.AppHost', jsonb('{{\"role\":\"App\",\"project_type\":\"aspire\",\"is_library\":\"false\"}}')),
                  (2, 'ws:p:2', {proj_k}, 'Orchestrator', 'src/Orchestrator', 'src/Orchestrator', jsonb('{{\"role\":\"BuildOrchestrator\",\"is_library\":\"false\"}}')),
                  (3, 'ws:p:3', {proj_k}, 'CustomerService', 'src/CustomerService', 'src/CustomerService', jsonb('{{\"role\":\"App\",\"is_library\":\"false\"}}'));"
            ))
            .expect("seed apphost");
    }
    let store = GraphStore::open_read_only(&ws.db).expect("open read-only");
    let dom = build_domain_architecture(&store, &ws.root, true)
        .expect("build_domain_architecture");
    assert!(
        !dom.nodes.iter().any(|e| e.name.contains("FoodDelivery.AppHost")),
        "Aspire project_type orchestrator must be excluded from domain architecture nodes"
    );
    assert!(
        !dom.nodes.iter().any(|e| e.name == "Orchestrator"),
        "BuildOrchestrator role must be excluded from domain architecture nodes"
    );

    let customer_svc = dom
        .nodes
        .iter()
        .find(|e| e.name == "CustomerService")
        .expect("CustomerService");
    assert_eq!(customer_svc.zone, "ingress");

    // 2. End-to-end csproj SDK detection: Aspire.AppHost.Sdk stamps project_type = "aspire"
    //    regardless of project name, excluding it from domain architecture nodes.
    let ws2 = TempWorkspace::new("v14614_aspire_e2e");
    ws2.write(
        "src/LocalDev/LocalDev.csproj",
        r#"<Project Sdk="Aspire.AppHost.Sdk/9.0.0"><PropertyGroup><OutputType>Exe</OutputType></PropertyGroup></Project>"#,
    );
    ws2.write(
        "src/LocalDev/Program.cs",
        "var builder = DistributedApplication.CreateBuilder(args); builder.Build().Run();",
    );
    ws2.write(
        "src/Orders/Orders.csproj",
        r#"<Project Sdk="Microsoft.NET.Sdk.Web"><PropertyGroup><TargetFramework>net9.0</TargetFramework></PropertyGroup></Project>"#,
    );
    ws2.write(
        "src/Orders/Program.cs",
        "var app = WebApplication.CreateBuilder(args).Build(); app.MapGet(\"/orders\", () => \"ok\"); app.Run();",
    );
    let store2 = ws2.scan();
    let dom2 = build_domain_architecture(&store2, &ws2.root, true)
        .expect("build_domain_architecture e2e");
    assert!(
        !dom2.nodes.iter().any(|e| e.name.contains("LocalDev")),
        "Aspire.AppHost.Sdk project must be excluded from domain architecture nodes: {:?}",
        dom2.nodes.iter().map(|n| &n.name).collect::<Vec<_>>()
    );
    assert!(
        dom2.nodes.iter().any(|e| e.name.contains("Orders")),
        "Web API project must remain in domain architecture nodes: {:?}",
        dom2.nodes.iter().map(|n| &n.name).collect::<Vec<_>>()
    );
}

// ============================================================================
// 4. ReleaseV14617BugFixTests (4 tests)
// ============================================================================

#[test]
fn resource_reconciliation_strip_database_suffix_strips_expected_suffixes() {
    let cases = [
        ("orderingdb", "PostgreSQL.ordering"),
        ("catalogdb", "PostgreSQL.catalog"),
        ("identitydb", "PostgreSQL.identity"),
        ("webhooksdb", "PostgreSQL.webhooks"),
        ("OrderingDB", "PostgreSQL.ordering"),
        ("customers_db", "PostgreSQL.customers"),
        ("orders-db", "PostgreSQL.orders"),
        ("app_database", "PostgreSQL.app"),
    ];
    for (raw_db, expected) in cases {
        let ws = TempWorkspace::new("v14617_strip_suf");
        {
            let store = GraphStore::open(&ws.db).expect("open writable store");
            let proj_k = NodeKind::Project.id();
            let db_k = NodeKind::Database.id();
            let uses_db_k = RelationshipKind::UsesDb.id();
            store
                .seed_test_sql(&format!(
                    "INSERT INTO nodes (nid, id, kind, name, path, file_path, properties) VALUES
                      (1, 'ws:p:app', {proj_k}, 'App', 'app', 'app', jsonb('{{\"role\":\"Service\",\"is_library\":\"false\"}}')),
                      (2, 'ws:db:1', {db_k}, '{raw_db}', '', '', jsonb('{{\"engine\":\"PostgreSQL\",\"db_type\":\"relational\"}}'));
                     INSERT INTO edges (from_id, to_id, kind, properties) VALUES (1, 2, {uses_db_k}, jsonb('{{}}'));"
                ))
                .expect("seed db suffix");
        }
        let store = GraphStore::open_read_only(&ws.db).expect("open read-only");
        let arch = build_base_architecture_topology(&store, &ws.root, true, true, false)
            .expect("build_base_architecture_topology");
        let db = arch
            .nodes
            .iter()
            .find(|n| n.kind == "Database")
            .expect("Database node");
        assert_eq!(
            db.name, expected,
            "raw database '{raw_db}' should strip db suffix and canonicalize to '{expected}', got '{}'",
            db.name
        );
    }

    // Engine names 'mongodb' / 'cosmosdb' must NOT be stripped to 'mongo' / 'cosmos'
    let ws = TempWorkspace::new("v14617_preserve_engine");
    {
        let store = GraphStore::open(&ws.db).expect("open writable store");
        let proj_k = NodeKind::Project.id();
        let db_k = NodeKind::Database.id();
        let uses_db_k = RelationshipKind::UsesDb.id();
        store
            .seed_test_sql(&format!(
                "INSERT INTO nodes (nid, id, kind, name, path, file_path, properties) VALUES
                  (1, 'ws:p:app', {proj_k}, 'App', 'app', 'app', jsonb('{{\"role\":\"Service\",\"is_library\":\"false\"}}')),
                  (2, 'ws:db:m', {db_k}, 'mongodb', '', '', jsonb('{{\"db_type\":\"document\"}}'));
                 INSERT INTO edges (from_id, to_id, kind, properties) VALUES (1, 2, {uses_db_k}, jsonb('{{}}'));"
            ))
            .expect("seed mongodb");
    }
    let store = GraphStore::open_read_only(&ws.db).expect("open read-only");
    let arch = build_base_architecture_topology(&store, &ws.root, true, true, false)
        .expect("build_base_architecture_topology");
    assert!(arch.nodes.iter().any(|n| n.kind == "Database" && n.name == "MongoDB"));
}

#[test]
fn canonicalize_database_orderingdb_and_schema_ordering_produces_identical_postgresql_ordering() {
    let ws = TempWorkspace::new("v14617_ordering_unify");
    {
        let store = GraphStore::open(&ws.db).expect("open writable store");
        let proj_k = NodeKind::Project.id();
        let db_k = NodeKind::Database.id();
        let uses_db_k = RelationshipKind::UsesDb.id();
        store
            .seed_test_sql(&format!(
                "INSERT INTO nodes (nid, id, kind, name, path, file_path, properties) VALUES
                  (1, 'ws:p:app', {proj_k}, 'Ordering.API', 'Ordering.API', 'Ordering.API', jsonb('{{\"role\":\"Service\",\"is_library\":\"false\"}}')),
                  (2, 'ws:project:Ordering.API:db:OrderingDB', {db_k}, 'OrderingDB', '', '', jsonb('{{\"engine\":\"PostgreSQL\",\"db_type\":\"relational\"}}')),
                  (3, 'ws:file:OrderingContext.cs:db:ordering', {db_k}, 'PostgreSQL.ordering', '', '', jsonb('{{\"engine\":\"PostgreSQL\",\"schema\":\"ordering\",\"db_type\":\"relational\"}}'));
                 INSERT INTO edges (from_id, to_id, kind, properties) VALUES
                  (1, 2, {uses_db_k}, jsonb('{{}}')),
                  (1, 3, {uses_db_k}, jsonb('{{}}'));"
            ))
            .expect("seed orderingdb + ordering");
    }
    let store = GraphStore::open_read_only(&ws.db).expect("open read-only");
    let arch = build_base_architecture_topology(&store, &ws.root, true, true, false)
        .expect("build_base_architecture_topology");
    let db_nodes: Vec<_> = arch.nodes.iter().filter(|n| n.kind == "Database").collect();
    assert_eq!(
        db_nodes.len(),
        1,
        "OrderingDB and PostgreSQL.ordering must unify into 1 canonical node, got: {:?}",
        db_nodes.iter().map(|d| (&d.id, &d.name)).collect::<Vec<_>>()
    );
    assert_eq!(db_nodes[0].name, "PostgreSQL.ordering");
    assert_eq!(db_nodes[0].id, "ws:db:relational:postgresql:ordering");
}

#[test]
fn resolve_database_consolidations_merges_stem_and_stemdb_candidates() {
    let ws = TempWorkspace::new("v14617_stem_stemdb");
    {
        let store = GraphStore::open(&ws.db).expect("open writable store");
        let proj_k = NodeKind::Project.id();
        let db_k = NodeKind::Database.id();
        let uses_db_k = RelationshipKind::UsesDb.id();
        store
            .seed_test_sql(&format!(
                "INSERT INTO nodes (nid, id, kind, name, path, file_path, properties) VALUES
                  (1, 'ws:p:app', {proj_k}, 'App', 'app', 'app', jsonb('{{\"role\":\"Service\",\"is_library\":\"false\"}}')),
                  (2, 'pg:ordering', {db_k}, 'PostgreSQL.ordering', '', '', jsonb('{{\"engine\":\"PostgreSQL\",\"schema\":\"ordering\",\"db_type\":\"relational\"}}')),
                  (3, 'pg:orderingdb', {db_k}, 'PostgreSQL.orderingdb', '', '', jsonb('{{\"engine\":\"PostgreSQL\",\"schema\":\"orderingdb\",\"db_type\":\"relational\"}}')),
                  (4, 'pg:catalog', {db_k}, 'PostgreSQL.catalog', '', '', jsonb('{{\"engine\":\"PostgreSQL\",\"schema\":\"catalog\",\"db_type\":\"relational\"}}')),
                  (5, 'pg:catalogdb', {db_k}, 'PostgreSQL.catalogdb', '', '', jsonb('{{\"engine\":\"PostgreSQL\",\"schema\":\"catalogdb\",\"db_type\":\"relational\"}}')),
                  (6, 'pg:generic', {db_k}, 'PostgreSQL', '', '', jsonb('{{\"engine\":\"PostgreSQL\",\"db_type\":\"relational\"}}'));
                 INSERT INTO edges (from_id, to_id, kind, properties) VALUES
                  (1, 2, {uses_db_k}, jsonb('{{}}')),
                  (1, 3, {uses_db_k}, jsonb('{{}}')),
                  (1, 4, {uses_db_k}, jsonb('{{}}')),
                  (1, 5, {uses_db_k}, jsonb('{{}}')),
                  (1, 6, {uses_db_k}, jsonb('{{}}'));"
            ))
            .expect("seed stem + stemdb");
    }
    let store = GraphStore::open_read_only(&ws.db).expect("open read-only");
    let arch = build_base_architecture_topology(&store, &ws.root, true, true, false)
        .expect("build_base_architecture_topology");
    let db_names: Vec<&str> = arch
        .nodes
        .iter()
        .filter(|n| n.kind == "Database")
        .map(|n| n.name.as_str())
        .collect();
    assert!(db_names.contains(&"PostgreSQL.ordering"), "got: {db_names:?}");
    assert!(db_names.contains(&"PostgreSQL.catalog"), "got: {db_names:?}");
    assert!(!db_names.contains(&"PostgreSQL.orderingdb"), "PostgreSQL.orderingdb must merge into PostgreSQL.ordering, got: {db_names:?}");
    assert!(!db_names.contains(&"PostgreSQL.catalogdb"), "PostgreSQL.catalogdb must merge into PostgreSQL.catalog, got: {db_names:?}");
    assert!(!db_names.contains(&"PostgreSQL"), "generic PostgreSQL must merge into concrete schema, got: {db_names:?}");
}

#[test]
fn canonicalize_databases_orderingdb_config_and_efcore_schema_consolidates_to_one_database_node() {
    let ws = TempWorkspace::new("v14617_e2e_ordering");
    ws.write(
        "src/Ordering.Infrastructure/Ordering.Infrastructure.csproj",
        r#"<Project Sdk="Microsoft.NET.Sdk"><ItemGroup><PackageReference Include="Npgsql.EntityFrameworkCore.PostgreSQL" Version="8.0.0" /></ItemGroup></Project>"#,
    );
    ws.write(
        "src/Ordering.Infrastructure/OrderingContext.cs",
        r#"
using Microsoft.EntityFrameworkCore;
namespace Ordering.Infrastructure;
public class OrderingContext : DbContext
{
    public DbSet<Order> Orders { get; set; }
    protected override void OnModelCreating(ModelBuilder modelBuilder)
    {
        modelBuilder.HasDefaultSchema("ordering");
    }
}
public class Order { public int Id { get; set; } }
"#,
    );
    ws.write(
        "src/Ordering.API/Ordering.API.csproj",
        r#"<Project Sdk="Microsoft.NET.Sdk.Web"><ItemGroup><ProjectReference Include="..\Ordering.Infrastructure\Ordering.Infrastructure.csproj" /></ItemGroup></Project>"#,
    );
    ws.write(
        "src/Ordering.API/appsettings.json",
        r#"{
  "ConnectionStrings": {
    "OrderingDB": "Host=localhost;Database=OrderingDB;Username=postgres;Password=postgres"
  }
}"#,
    );

    let store = ws.scan();
    let arch = build_base_architecture_topology(&store, &ws.root, true, true, false)
        .expect("build_base_architecture_topology");
    let db_nodes: Vec<_> = arch.nodes.iter().filter(|n| n.kind == "Database").collect();
    assert_eq!(
        db_nodes.len(),
        1,
        "OrderingDB config and EF Core HasDefaultSchema('ordering') must consolidate to 1 Database node, got: {:?}",
        db_nodes.iter().map(|d| (&d.id, &d.name)).collect::<Vec<_>>()
    );
    assert_eq!(db_nodes[0].name, "PostgreSQL.ordering");
    assert_eq!(db_nodes[0].id, "ws:db:relational:postgresql:ordering");
}
