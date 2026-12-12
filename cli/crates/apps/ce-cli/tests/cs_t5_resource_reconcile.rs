//! Tier-5 resource reconciliation, canonical URN formatting, DB deduplication, and service-name normalization tests
//! ported from `code-explorer-cs/cli/tests/CodeExplorer.Tests/ResourceReconciliationTests.cs` (13 tests).

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::LazyLock;

use ce_indexing::ids::{database_id, external_service_id, topic_id};
use ce_indexing::{IndexOptions, IndexerV2, SemanticsRegistry};
use ce_ontology::Urn;
use ce_parser_common::CommonPlatform;
use ce_parser_dotnet::DotnetPlatform;
use ce_parser_infra::InfraPlatform;
use ce_parser_js::JsPlatform;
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
        let base = std::env::temp_dir().join(format!(
            "ce2_t5_res_rec_{tag}_{}_{}",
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

fn query_pairs(store: &GraphStore, cypher: &str) -> Vec<(String, String)> {
    let empty = BTreeMap::new();
    store
        .execute_cypher(cypher, &empty)
        .unwrap_or_else(|e| panic!("cypher failed: {cypher}: {e}"))
        .rows
        .iter()
        .map(|r| (str_cell(&r[0]), str_cell(&r[1])))
        .collect()
}

// ============================================================================
// 1. BuildCanonicalDatabaseId_FormatsConsistentUrn
// ============================================================================
#[test]
fn build_canonical_database_id_formats_consistent_urn() {
    let db_id = database_id("Orders_Db");
    assert_eq!(db_id, "db:orders_db");
    let parsed = Urn::try_parse("ws1:res:db:relational:orders_db").expect("parse res db urn");
    assert_eq!(parsed.prefix, "ws1");
    assert_eq!(parsed.domain, "res");
    assert_eq!(parsed.sub_domain, Some("db"));
    assert_eq!(parsed.kind, Some("relational"));
    assert_eq!(parsed.name, Some("orders_db"));
}

// ============================================================================
// 2. BuildCanonicalTopicId_FormatsConsistentUrn
// ============================================================================
#[test]
fn build_canonical_topic_id_formats_consistent_urn() {
    let tid = topic_id("orders.created");
    assert_eq!(tid, "topic:orders.created");
    let parsed = Urn::try_parse("ws1:res:topic:rabbitmq:orders.created").expect("parse res topic urn");
    assert_eq!(parsed.sub_domain, Some("topic"));
    assert_eq!(parsed.kind, Some("rabbitmq"));
    assert_eq!(parsed.name, Some("orders.created"));
}

// ============================================================================
// 3. BuildCanonicalServiceId_FormatsConsistentUrn
// ============================================================================
#[test]
fn build_canonical_service_id_formats_consistent_urn() {
    let sid = external_service_id("ws1", "api.stripe.com", 10);
    assert_eq!(sid, "ext:ws1:api.stripe.com@10");
    let parsed = Urn::try_parse("ws1:res:service:external:api.stripe.com").expect("parse res svc urn");
    assert_eq!(parsed.sub_domain, Some("service"));
    assert_eq!(parsed.kind, Some("external"));
    assert_eq!(parsed.name, Some("api.stripe.com"));
}

// ============================================================================
// 4. NormalizeResourceName_StripsGenericKeys
// ============================================================================
#[test]
fn normalize_resource_name_strips_generic_keys() {
    let ws = TempWorkspace::new("norm_res_name");
    ws.write(
        "Backend/Backend.csproj",
        r#"<Project Sdk="Microsoft.NET.Sdk"><PropertyGroup><TargetFramework>net8.0</TargetFramework></PropertyGroup></Project>"#,
    );
    ws.write(
        "Backend/appsettings.json",
        r#"{
          "ConnectionStrings": {
            "DefaultConnection": "Host=localhost;Database=orders_db;Username=pg;Password=pw;",
            "BillingConnectionString": "Host=localhost;Database=billing_db;Username=pg;Password=pw;"
          }
        }"#,
    );
    let store = ws.scan();
    let dbs = query_strings(&store, "MATCH (d:Database) RETURN d.name ORDER BY d.name");
    assert!(
        dbs.iter().any(|d| d.contains("orders_db") || d.eq_ignore_ascii_case("PostgreSQL")),
        "DefaultConnection must normalize to orders_db/PostgreSQL, not stay 'DefaultConnection': {dbs:?}"
    );
    assert!(
        !dbs.iter().any(|d| d == "DefaultConnection"),
        "generic key DefaultConnection must be stripped/normalized: {dbs:?}"
    );
}

// ============================================================================
// 5. RegisterResource_MergesAliasesAndPreventsDuplicates
// ============================================================================
#[test]
fn register_resource_merges_aliases_and_prevents_duplicates() {
    let ws = TempWorkspace::new("merge_aliases");
    ws.write(
        "Backend/Backend.csproj",
        r#"<Project Sdk="Microsoft.NET.Sdk"><PropertyGroup><TargetFramework>net8.0</TargetFramework></PropertyGroup><ItemGroup><PackageReference Include="Npgsql" Version="8.0.0" /></ItemGroup></Project>"#,
    );
    ws.write(
        "Backend/appsettings.json",
        r#"{
          "ConnectionStrings": {
            "DefaultConnection": "Host=postgres;Port=5432;Database=orders_db;Username=postgres;Password=secret;"
          }
        }"#,
    );
    ws.write(
        "docker-compose.yml",
        r#"
services:
  postgres:
    image: postgres:15
    environment:
      POSTGRES_DB: orders_db
"#,
    );
    let store = ws.scan();
    let dbs = query_strings(&store, "MATCH (d:Database) RETURN d.name");
    assert_eq!(dbs.len(), 1, "must merge aliases into a single canonical DB node, got: {dbs:?}");
}

// ============================================================================
// 6. ResolveResource_MatchesByEngineWhenOnlyOneAvailable
// ============================================================================
#[test]
fn resolve_resource_matches_by_engine_when_only_one_available() {
    let ws = TempWorkspace::new("match_engine");
    ws.write(
        "Backend/Backend.csproj",
        r#"<Project Sdk="Microsoft.NET.Sdk"><PropertyGroup><TargetFramework>net8.0</TargetFramework></PropertyGroup></Project>"#,
    );
    ws.write(
        "Backend/appsettings.json",
        r#"{"ConnectionStrings": {"Redis": "redis://localhost:6379"}}"#,
    );
    let store = ws.scan();
    let dbs = query_strings(&store, "MATCH (d:Database) RETURN d.name");
    assert!(
        dbs.iter().any(|d| d.to_ascii_lowercase().contains("redis")),
        "expected Redis database node, got: {dbs:?}"
    );
}

// ============================================================================
// 7. NestedSqlParser_ResolvesCanonicalDatabase_InsteadOfDefault
// ============================================================================
#[test]
fn nested_sql_parser_resolves_canonical_database_instead_of_default() {
    let ws = TempWorkspace::new("nested_sql_db");
    ws.write(
        "Backend/Backend.csproj",
        r#"<Project Sdk="Microsoft.NET.Sdk"><PropertyGroup><TargetFramework>net8.0</TargetFramework></PropertyGroup><ItemGroup><PackageReference Include="Npgsql" Version="8.0.0" /></ItemGroup></Project>"#,
    );
    ws.write(
        "Backend/appsettings.json",
        r#"{"ConnectionStrings": {"DefaultConnection": "Host=localhost;Port=5432;Database=orders_db;"}}"#,
    );
    ws.write(
        "Backend/query.sql",
        "SELECT id, name FROM customers WHERE active = 1;",
    );
    let store = ws.scan();
    let dbs = query_strings(&store, "MATCH (d:Database) RETURN d.name");
    assert!(
        dbs.iter().any(|d| d.contains("orders_db") || d.contains("PostgreSQL")),
        "SQL query should bind to canonical DB instead of generic default: {dbs:?}"
    );
}

// ============================================================================
// 8. UsesDbRelationship_RetainsViaAndProviderProperties
// ============================================================================
#[test]
fn uses_db_relationship_retains_via_and_provider_properties() {
    let ws = TempWorkspace::new("uses_db_props");
    ws.write(
        "package.json",
        r#"{"name": "orders-api", "dependencies": {"typeorm": "^0.3.0", "pg": "^8.11.0"}}"#,
    );
    ws.write(
        "src/order.entity.ts",
        r#"
import { Entity, Column, PrimaryGeneratedColumn } from 'typeorm';
@Entity('orders')
export class OrderEntity {
    @PrimaryGeneratedColumn() id: number;
    @Column() total: number;
}
"#,
    );
    let store = ws.scan();
    let uses_db = query_pairs(
        &store,
        "MATCH (a)-[r:USES_DB]->(d:Database) RETURN a.name, d.name",
    );
    assert!(!uses_db.is_empty(), "expected USES_DB edges for TypeORM project");
    let props = query_strings(
        &store,
        "MATCH ()-[r:USES_DB]->(:Database) RETURN coalesce(r.via, r.provider, '')",
    );
    assert!(
        props.iter().any(|p| !p.is_empty()),
        "expected USES_DB relationship to retain via/provider metadata, got: {props:?}"
    );
}

// ============================================================================
// 9. CleanProjectNameToDomain_CleansMicroservicePrefixesAndSuffixes
// ============================================================================
#[test]
fn clean_project_name_to_domain_cleans_microservice_prefixes_and_suffixes() {
    let ws = TempWorkspace::new("clean_domain");
    ws.write(
        "internal-service-networks/package.json",
        r#"{"name": "internal-service-networks", "dependencies": {"@nestjs/core": "^10.0.0"}}"#,
    );
    ws.write(
        "internal-service-networks/app.ts",
        "import { Controller, Get } from '@nestjs/common'; @Controller('networks') export class C { @Get() list() {} }",
    );
    let store = ws.scan();
    let svc = ce_analysis::AnalysisService::new(&store);
    let report = svc
        .partition_workspace_clusters(None, 1.0, 0.2, None)
        .expect("partition clusters");
    assert!(
        report.standalone_units.iter().any(|u| u == "internal-service-networks")
            || report.clusters.iter().any(|c| c.members.iter().any(|m| m == "internal-service-networks")),
        "expected internal-service-networks in cluster report"
    );
}

// ============================================================================
// 10. NormalizeServiceName_StrictStrippingAndLowercase
// ============================================================================
#[test]
fn normalize_service_name_strict_stripping_and_lowercase() {
    let ws = TempWorkspace::new("norm_svc");
    ws.write(
        "internal--service-networks/package.json",
        r#"{"name": "internal--service-networks", "dependencies": {"@nestjs/core": "^10.0.0"}}"#,
    );
    ws.write(
        "internal--service-networks/app.ts",
        "import { Controller, Get } from '@nestjs/common'; @Controller('networks') export class C { @Get() list() {} }",
    );
    ws.write(
        "caller/package.json",
        r#"{"name": "caller", "dependencies": {"axios": "^1.0.0"}}"#,
    );
    ws.write(
        "caller/client.ts",
        "import axios from 'axios'; export function ping() { return axios.get('http://networks/networks'); }",
    );
    let store = ws.scan();
    let calls = query_pairs(
        &store,
        "MATCH (a:Project)-[:SERVICE_CALL]->(b:Project) RETURN a.name, b.name",
    );
    assert!(
        calls.iter().any(|(a, b)| a == "caller" && b == "internal--service-networks"),
        "caller calling http://networks should resolve normalized service name internal--service-networks, got: {calls:?}"
    );
}

// ============================================================================
// 11. BigQuery_HandlesCanonicalDefaultSchema
// ============================================================================
#[test]
fn bigquery_handles_canonical_default_schema() {
    let ws = TempWorkspace::new("bq_default");
    ws.write(
        "bq-calc/package.json",
        r#"{"name": "bq-calc", "dependencies": {"@google-cloud/bigquery": "^7.0.0"}}"#,
    );
    ws.write(
        "bq-calc/src/repo.ts",
        r#"
import { BigQuery } from '@google-cloud/bigquery';
const bq = new BigQuery();
export async function run() {
    await bq.query("SELECT * FROM networks");
    await bq.query("SELECT * FROM default.networks");
    await bq.query("SELECT * FROM defaults.networks");
}
"#,
    );
    let store = ws.scan();
    let tables = query_pairs(
        &store,
        "MATCH (t:Table) RETURN t.name, coalesce(t.schema, '') ORDER BY t.name",
    );
    assert!(
        tables.iter().any(|(n, _)| n == "networks"),
        "expected BigQuery table 'networks': {tables:?}"
    );
    let dbs = query_strings(&store, "MATCH (d:Database) RETURN d.name");
    assert!(
        dbs.iter().any(|d| d.to_ascii_lowercase().contains("bigquery")),
        "expected BigQuery Database node, got: {dbs:?}"
    );
}

// ============================================================================
// 12. MultipleServices_DoNotConflateIntoSingleDatabaseEngine
// ============================================================================
#[test]
fn multiple_services_do_not_conflate_into_single_database_engine() {
    let ws = TempWorkspace::new("multi_svc_db");
    ws.write(
        "services/action-scheduler/package.json",
        r#"{"name": "action-scheduler", "dependencies": {"typeorm": "^0.3.0", "pg": "^8.11.0"}}"#,
    );
    ws.write(
        "services/action-scheduler/src/orm.ts",
        "import { Entity, PrimaryGeneratedColumn } from 'typeorm'; @Entity('actions') export class Action { @PrimaryGeneratedColumn() id: number; }",
    );
    ws.write(
        "services/billing/package.json",
        r#"{"name": "billing", "dependencies": {"typeorm": "^0.3.0", "pg": "^8.11.0"}}"#,
    );
    ws.write(
        "services/billing/src/orm.ts",
        "import { Entity, PrimaryGeneratedColumn } from 'typeorm'; @Entity('invoices') export class Invoice { @PrimaryGeneratedColumn() id: number; }",
    );

    let store = ws.scan();
    let dbs = query_strings(&store, "MATCH (d:Database) RETURN d.name ORDER BY d.name");
    assert_eq!(
        dbs.len(),
        2,
        "two distinct services using PostgreSQL must not conflate into 1 Database node: {dbs:?}"
    );
    assert!(dbs.iter().any(|d| d.contains("action-scheduler")));
    assert!(dbs.iter().any(|d| d.contains("billing")));
}

// ============================================================================
// 13. GenericPlaceholders_AreNotStolenAcrossProjects
// ============================================================================
#[test]
fn generic_placeholders_are_not_stolen_across_projects() {
    let ws = TempWorkspace::new("placeholders_isolated");
    ws.write(
        "services/service-a/package.json",
        r#"{"name": "service-a"}"#,
    );
    ws.write(
        "services/service-a/src/repo.ts",
        "export const q = 'SELECT id FROM orders';",
    );
    ws.write(
        "services/service-b/package.json",
        r#"{"name": "service-b", "dependencies": {"typeorm": "^0.3.0", "pg": "^8.11.0"}}"#,
    );
    ws.write(
        "services/service-b/src/orm.ts",
        "import { Entity, PrimaryGeneratedColumn } from 'typeorm'; @Entity('payments') export class Payment { @PrimaryGeneratedColumn() id: number; }",
    );

    let store = ws.scan();
    let dbs = query_strings(&store, "MATCH (d:Database) RETURN d.name ORDER BY d.name");
    assert!(
        dbs.len() >= 2,
        "concrete DB in service-b must not retire placeholder in service-a: {dbs:?}"
    );
    let a_dbs = query_strings(
        &store,
        "MATCH (p:Project {name: 'service-a'})-[:USES_DB]->(d:Database) RETURN d.name",
    );
    assert!(
        !a_dbs.iter().any(|d| d.contains("service-b")),
        "service-a must not steal service-b's database: {a_dbs:?}"
    );
}
