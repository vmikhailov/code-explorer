//! Port of `ReleaseV1452BugFixTests.cs` (21 behavioral test cases: 11 + 6 + 2 + 2 -> 21 `#[test]` cases).
//!
//! Tests schema identifier validation, rejection of DDL/SQL/camelCase variable
//! placeholders (`responseSchema`, `festivalDescriptionSchema`, `SchemaName`,
//! `DefaultSchemaName`, `table`, `create table ...`) in database/schema
//! materialization and `topology` canonicalization.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::LazyLock;
use std::sync::atomic::{AtomicU64, Ordering};

use ce_http_server::topology::build_base_architecture_topology;
use ce_indexing::{IndexOptions, IndexerV2, SemanticsRegistry};
use ce_ontology::NodeKind;
use ce_parser_common::CommonPlatform;
use ce_parser_dotnet::DotnetPlatform;
use ce_parser_infra::InfraPlatform;
use ce_parser_sdk::ParserRegistry;
use ce_storage::GraphStore;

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
            "ce2_t1_v1452_{tag}_{}_{}",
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

fn check_enricher_schema(schema: &str, expected: bool) {
    let ws = TempWorkspace::new("enricher_schema");
    ws.write(
        "App.csproj",
        r#"<Project Sdk="Microsoft.NET.Sdk"><ItemGroup><PackageReference Include="Npgsql.EntityFrameworkCore.PostgreSQL" Version="8.0.0" /></ItemGroup></Project>"#,
    );
    ws.write(
        "AppDbContext.cs",
        &format!(
            r#"
using Microsoft.EntityFrameworkCore;
public class AppDbContext : DbContext
{{
    public DbSet<Order> Orders {{ get; set; }}
    protected override void OnModelCreating(ModelBuilder modelBuilder)
    {{
        modelBuilder.HasDefaultSchema("{schema}");
    }}
}}
public class Order {{ public int Id {{ get; set; }} }}
"#
        ),
    );
    let store = ws.scan();
    let empty = BTreeMap::new();
    let schemas: Vec<String> = store
        .execute_cypher("MATCH (s:DbSchema) RETURN s.name", &empty)
        .expect("query DbSchema")
        .rows
        .iter()
        .map(|r| str_cell(&r[0]))
        .collect();
    let dbs: Vec<String> = store
        .execute_cypher("MATCH (d:Database) RETURN d.name", &empty)
        .expect("query Database")
        .rows
        .iter()
        .map(|r| str_cell(&r[0]))
        .collect();
    let found = schemas.iter().any(|s| s == schema)
        || dbs.iter().any(|d| d == schema || d.ends_with(&format!(".{schema}")));
    assert_eq!(
        found, expected,
        "schema '{schema}' expected={expected}, got DbSchema={schemas:?}, Database={dbs:?}"
    );
}

fn check_topology_schema_identifier(schema: &str, expected: bool) {
    let ws = TempWorkspace::new("topo_schema");
    let store = GraphStore::open(&ws.db).expect("open writable store");
    let db_k = NodeKind::Database.id();
    let proj_k = NodeKind::Project.id();
    let uses_db_k = ce_ontology::RelationshipKind::UsesDb.id();
    let escaped_schema = schema.replace('\'', "''");
    store
        .seed_test_sql(&format!(
            "INSERT INTO nodes (nid, id, kind, name, path, file_path, properties) VALUES
              (1, 'ws:p:app', {proj_k}, 'App', 'app', 'app', jsonb('{{\"role\":\"Service\",\"is_library\":\"false\"}}')),
              (2, 'ws:db:1', {db_k}, 'PostgreSQL', '', '', jsonb('{{\"engine\":\"PostgreSQL\",\"schema\":\"{escaped_schema}\",\"db_type\":\"relational\"}}'));
             INSERT INTO edges (from_id, to_id, kind, properties) VALUES
              (1, 2, {uses_db_k}, jsonb('{{}}'));"
        ))
        .expect("seed schema db");

    let arch = build_base_architecture_topology(&store, &ws.root, true, true, false)
        .expect("build_base_architecture_topology");
    let db_names: Vec<&str> = arch
        .nodes
        .iter()
        .filter(|n| n.kind == "Database")
        .map(|n| n.name.as_str())
        .collect();
    let has_schema = db_names
        .iter()
        .any(|n| n.eq_ignore_ascii_case(&format!("PostgreSQL.{schema}")));
    assert_eq!(
        has_schema, expected,
        "topology schema identifier '{schema}' expected={expected}, got Database names={db_names:?}"
    );
}

// --- 11 TestCases from SyntaxEnricher_IsValidSchemaName_ValidatesCorrectly ---

#[test]
fn enricher_valid_schema_public() {
    check_enricher_schema("public", true);
}

#[test]
fn enricher_valid_schema_dbo() {
    check_enricher_schema("dbo", true);
}

#[test]
fn enricher_valid_schema_auth() {
    check_enricher_schema("auth", true);
}

#[test]
fn enricher_valid_schema_orders_v1() {
    check_enricher_schema("orders_v1", true);
}

#[test]
fn enricher_rejects_create_table_ddl_schema() {
    check_enricher_schema("create table venue_sources (id int)", false);
}

#[test]
fn enricher_rejects_response_schema_identifier() {
    check_enricher_schema("responseSchema", false);
}

#[test]
fn enricher_rejects_festival_description_schema_identifier() {
    check_enricher_schema("festivalDescriptionSchema", false);
}

#[test]
fn enricher_rejects_select_sql_statement_as_schema() {
    check_enricher_schema("SELECT * FROM users", false);
}

#[test]
fn enricher_rejects_sql_injection_drop_table_as_schema() {
    check_enricher_schema("a; DROP TABLE users;", false);
}

#[test]
fn enricher_rejects_placeholder_schema_name() {
    check_enricher_schema("SchemaName", false);
}

#[test]
fn enricher_rejects_placeholder_default_schema_name() {
    check_enricher_schema("DefaultSchemaName", false);
}

// --- 6 TestCases from PostIndexAnalyzer_IsValidSchemaIdentifier_ValidatesCorrectly ---

#[test]
fn post_index_valid_schema_public() {
    check_topology_schema_identifier("public", true);
}

#[test]
fn post_index_valid_schema_dbo() {
    // Note: PostgreSQL canonicalizes 'dbo' -> 'public' in topology.rs, so verify non-empty PostgreSQL.public
    let ws = TempWorkspace::new("topo_dbo");
    let store = GraphStore::open(&ws.db).expect("open writable store");
    let db_k = NodeKind::Database.id();
    let proj_k = NodeKind::Project.id();
    let uses_db_k = ce_ontology::RelationshipKind::UsesDb.id();
    store
        .seed_test_sql(&format!(
            "INSERT INTO nodes (nid, id, kind, name, path, file_path, properties) VALUES
              (1, 'ws:p:app', {proj_k}, 'App', 'app', 'app', jsonb('{{\"role\":\"Service\",\"is_library\":\"false\"}}')),
              (2, 'ws:db:1', {db_k}, 'SQL Server', '', '', jsonb('{{\"engine\":\"SQL Server\",\"schema\":\"dbo\",\"db_type\":\"relational\"}}'));
             INSERT INTO edges (from_id, to_id, kind, properties) VALUES
              (1, 2, {uses_db_k}, jsonb('{{}}'));"
        ))
        .expect("seed dbo");
    let arch = build_base_architecture_topology(&store, &ws.root, true, true, false)
        .expect("build_base_architecture_topology");
    assert!(
        arch.nodes
            .iter()
            .any(|n| n.kind == "Database" && n.name.eq_ignore_ascii_case("SQL Server.dbo")),
        "SQL Server.dbo must be accepted as valid schema identifier"
    );
}

#[test]
fn post_index_valid_schema_analytics() {
    check_topology_schema_identifier("analytics", true);
}

#[test]
fn post_index_rejects_ddl_schema_identifier() {
    check_topology_schema_identifier("create table venue_sources(id uuid primary key);", false);
}

#[test]
fn post_index_rejects_response_schema_identifier() {
    check_topology_schema_identifier("responseSchema", false);
}

#[test]
fn post_index_rejects_reserved_keyword_table_as_schema() {
    check_topology_schema_identifier("table", false);
}

// --- 2 tests from PostIndexAnalyzer_IsLikelyDatabaseName & CanonicalizeDatabase ---

#[test]
fn post_index_is_likely_database_name_rejects_ddl_in_technology_schema_format() {
    let ws = TempWorkspace::new("reject_ddl_dbname");
    let store = GraphStore::open(&ws.db).expect("open writable store");
    let db_k = NodeKind::Database.id();
    let proj_k = NodeKind::Project.id();
    let uses_db_k = ce_ontology::RelationshipKind::UsesDb.id();
    store
        .seed_test_sql(&format!(
            "INSERT INTO nodes (nid, id, kind, name, path, file_path, properties) VALUES
              (1, 'ws:p:app', {proj_k}, 'App', 'app', 'app', jsonb('{{\"role\":\"Service\",\"is_library\":\"false\"}}')),
              (2, 'ws:db:ddl', {db_k}, 'PostgreSQL.create table venue_sources(id uuid primary key, parser_name text not null);', '', '', jsonb('{{\"engine\":\"PostgreSQL\",\"db_type\":\"relational\"}}')),
              (3, 'ws:db:valid', {db_k}, 'PostgreSQL.public', '', '', jsonb('{{\"engine\":\"PostgreSQL\",\"db_type\":\"relational\"}}'));
             INSERT INTO edges (from_id, to_id, kind, properties) VALUES
              (1, 2, {uses_db_k}, jsonb('{{}}')),
              (1, 3, {uses_db_k}, jsonb('{{}}'));"
        ))
        .expect("seed ddl db name");
    let arch = build_base_architecture_topology(&store, &ws.root, true, true, false)
        .expect("build_base_architecture_topology");
    let db_names: Vec<&str> = arch
        .nodes
        .iter()
        .filter(|n| n.kind == "Database")
        .map(|n| n.name.as_str())
        .collect();
    assert!(
        !db_names.iter().any(|n| n.contains("create table")),
        "DDL string in Technology.Schema format must be rejected, got: {db_names:?}"
    );
    assert!(
        db_names.iter().any(|n| *n == "PostgreSQL.public"),
        "PostgreSQL.public must survive consolidation, got: {db_names:?}"
    );
}

#[test]
fn post_index_is_likely_database_name_accepts_valid_technology_schema_format() {
    let ws = TempWorkspace::new("accept_valid_dbname");
    let store = GraphStore::open(&ws.db).expect("open writable store");
    let db_k = NodeKind::Database.id();
    let proj_k = NodeKind::Project.id();
    let uses_db_k = ce_ontology::RelationshipKind::UsesDb.id();
    store
        .seed_test_sql(&format!(
            "INSERT INTO nodes (nid, id, kind, name, path, file_path, properties) VALUES
              (1, 'ws:p:app', {proj_k}, 'App', 'app', 'app', jsonb('{{\"role\":\"Service\",\"is_library\":\"false\"}}')),
              (2, 'ws:db:valid', {db_k}, 'PostgreSQL.public', '', '', jsonb('{{\"engine\":\"PostgreSQL\",\"db_type\":\"relational\"}}'));
             INSERT INTO edges (from_id, to_id, kind, properties) VALUES
              (1, 2, {uses_db_k}, jsonb('{{}}'));"
        ))
        .expect("seed valid db name");
    let arch = build_base_architecture_topology(&store, &ws.root, true, true, false)
        .expect("build_base_architecture_topology");
    assert!(
        arch.nodes
            .iter()
            .any(|n| n.kind == "Database" && n.name == "PostgreSQL.public"),
        "PostgreSQL.public must be preserved"
    );
}

#[test]
fn post_index_canonicalize_database_ignores_invalid_raw_schema() {
    let ws = TempWorkspace::new("ignore_raw_ddl");
    let store = GraphStore::open(&ws.db).expect("open writable store");
    let db_k = NodeKind::Database.id();
    let proj_k = NodeKind::Project.id();
    let uses_db_k = ce_ontology::RelationshipKind::UsesDb.id();
    store
        .seed_test_sql(&format!(
            "INSERT INTO nodes (nid, id, kind, name, path, file_path, properties) VALUES
              (1, 'ws:p:app', {proj_k}, 'App', 'app', 'app', jsonb('{{\"role\":\"Service\",\"is_library\":\"false\"}}')),
              (2, 'ws:db:raw', {db_k}, 'PostgreSQL', '', '', jsonb('{{\"engine\":\"PostgreSQL\",\"schema\":\"create table venue_sources(id uuid primary key, parser_name text not null);\",\"db_type\":\"relational\"}}'));
             INSERT INTO edges (from_id, to_id, kind, properties) VALUES
              (1, 2, {uses_db_k}, jsonb('{{}}'));"
        ))
        .expect("seed raw ddl schema");
    let arch = build_base_architecture_topology(&store, &ws.root, true, true, false)
        .expect("build_base_architecture_topology");
    let db = arch
        .nodes
        .iter()
        .find(|n| n.kind == "Database")
        .expect("PostgreSQL node");
    assert!(!db.name.contains("create table"));
    assert_eq!(db.name, "PostgreSQL");
}

#[test]
fn post_index_canonicalize_database_strips_non_identifier_schema_characters() {
    let ws = TempWorkspace::new("strip_bad_schema");
    let store = GraphStore::open(&ws.db).expect("open writable store");
    let db_k = NodeKind::Database.id();
    let proj_k = NodeKind::Project.id();
    let uses_db_k = ce_ontology::RelationshipKind::UsesDb.id();
    store
        .seed_test_sql(&format!(
            "INSERT INTO nodes (nid, id, kind, name, path, file_path, properties) VALUES
              (1, 'ws:p:app', {proj_k}, 'App', 'app', 'app', jsonb('{{\"role\":\"Service\",\"is_library\":\"false\"}}')),
              (2, 'ws:db:bad', {db_k}, 'PostgreSQL', '', '', jsonb('{{\"engine\":\"PostgreSQL\",\"schema\":\"SELECT * FROM users\",\"db_type\":\"relational\"}}'));
             INSERT INTO edges (from_id, to_id, kind, properties) VALUES
              (1, 2, {uses_db_k}, jsonb('{{}}'));"
        ))
        .expect("seed select schema");
    let arch = build_base_architecture_topology(&store, &ws.root, true, true, false)
        .expect("build_base_architecture_topology");
    let db = arch
        .nodes
        .iter()
        .find(|n| n.kind == "Database")
        .expect("PostgreSQL node");
    assert_eq!(db.name, "PostgreSQL");
}
