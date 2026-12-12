//! Tier-2 polyglot parser validation tests ported from `ParserValidationTests.cs` (29 tests).

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::LazyLock;

use ce_indexing::{IndexOptions, IndexerV2, SemanticsRegistry};
use ce_ontology::{NodeKind, RelationshipKind};
use ce_parser_common::CommonPlatform;
use ce_parser_dotnet::DotnetPlatform;
use ce_parser_dotnet::projects::csproj::CsprojParser;
use ce_parser_go::GoPlatform;
use ce_parser_infra::InfraPlatform;
use ce_parser_js::JsPlatform;
use ce_parser_python::PythonPlatform;
use ce_parser_sdk::{ParseContext as SdkParseContext, ParserRegistry, ProjectParser};
use ce_semantics::dotnet::DotnetSemantics;
use ce_semantics::go::GoSemantics;
use ce_semantics::infra::InfraSemantics;
use ce_semantics::js::JsSemantics;
use ce_semantics::python::PythonSemantics;
use ce_semantics::sql::{
    extract_sql_ddl_relations, extract_sql_table_ops, extract_sql_table_ops_nested,
    infer_sql_dialect,
};
use ce_semantics::{
    SemanticContext, SemanticFileContext, SemanticsRegistry as CeSemanticsRegistry,
    parse_file_via_uast,
};
use ce_storage::GraphStore;
use ce_uast::NodePayload;

struct SharedEnv {
    parsers: ParserRegistry,
    semantics: SemanticsRegistry,
    ce_sem: CeSemanticsRegistry,
}

static ENV: LazyLock<SharedEnv> = LazyLock::new(|| {
    let mut parsers = ParserRegistry::new();
    parsers.register_platform(&CommonPlatform);
    parsers.register_platform(&InfraPlatform);
    parsers.register_platform(&DotnetPlatform);
    parsers.register_platform(&JsPlatform);
    parsers.register_platform(&PythonPlatform);
    parsers.register_platform(&GoPlatform);
    let semantics = SemanticsRegistry::with_all_platforms();
    let mut ce_sem = CeSemanticsRegistry::new();
    ce_sem.register_platform(&InfraSemantics);
    ce_sem.register_platform(&DotnetSemantics);
    ce_sem.register_platform(&JsSemantics);
    ce_sem.register_platform(&PythonSemantics);
    ce_sem.register_platform(&GoSemantics);
    SharedEnv {
        parsers,
        semantics,
        ce_sem,
    }
});

struct TempWorkspace {
    root: PathBuf,
    db: PathBuf,
}

impl TempWorkspace {
    fn new(tag: &str) -> Self {
        let base = std::env::temp_dir().join(format!(
            "ce2_cs_t2_pv_{tag}_{}_{}",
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

fn parse_via_uast(rel_path: &str, code: &str) -> ce_semantics::ParsedFile {
    let env = &*ENV;
    let parser = env
        .parsers
        .get_for_path(rel_path)
        .unwrap_or_else(|| panic!("no parser for {rel_path}"));
    let ctx = SdkParseContext::new(rel_path, code).with_registry(&env.parsers);
    let sem_ctx = SemanticFileContext::new(rel_path, code);
    let sem = env.ce_sem.get_or_default(parser.id());
    parse_file_via_uast(parser.as_ref(), sem.as_ref(), &ctx, &sem_ctx).expect("parse via uast")
}

#[test]
fn test_typescript_parser_with_examples() {
    let cron_ts = r#"import path from 'path';
import BQ from '../bq.driver';
import { createSqlFileLabels, readBigQuerySqlFile } from '../bq.utility';
import { DAILY_CRON_RUN_HOUR_UTC } from '../constants';
import { getDelayUntilNextUtcHour } from '../helpers';
import Logger from '../logger';

class BundleInvalidsCleanupCron {
  private readonly tag = 'BundleInvalidsCleanupCron';
  start(): void {
    const scheduleNextRun = () => {
      const delay = getDelayUntilNextUtcHour(DAILY_CRON_RUN_HOUR_UTC);
      new Logger({ delay }).setTag(this.tag).log();
    };
    scheduleNextRun();
  }
}
export const bundleInvalidsCleanupCron = new BundleInvalidsCleanupCron();
"#;
    let calibrate_ts = r#"import { BIDDING_TYPES } from '../constants';
export class CalibrateMinRoiService {
  private dayNumsThursday: number[];
  constructor() {
    this.dayNumsThursday = [3, 4];
  }
  async calibrateMinRoiQuery(): Promise<void> {
    const x = BIDDING_TYPES;
  }
}
"#;
    let config_ts = r#"export interface IConfigService {
  getString(name: string): string;
  getNumber(name: string): number;
  getBoolean(name: string): boolean;
  getDate(name: string): Date;
}
"#;
    for (name, src) in [
        ("cron.service.ts", cron_ts),
        ("calibrate-min-roi.service.ts", calibrate_ts),
        ("config.models.ts", config_ts),
    ] {
        let parsed = parse_via_uast(name, src);
        assert!(
            !parsed.nodes.is_empty(),
            "expected extracted nodes for {name}"
        );
    }
}

#[test]
fn test_typescript_parser_embedded_sql() {
    let code = r#"async function clearDataAllLeads(bundle_ids: string) {
    const query = `DELETE FROM tracking.data_all_leads WHERE bundle_id in (${bundle_ids})`;
    await BQ.executeQuery(query);
}
"#;
    let parsed = parse_via_uast("embedded_sql.ts", code);
    let q = parsed
        .nodes
        .iter()
        .find(|n| n.kind == NodeKind::Query)
        .expect("Query node");
    assert_eq!(q.name, "DELETE Query");
    assert!(
        parsed
            .nodes
            .iter()
            .any(|n| n.kind == NodeKind::Table && n.name == "data_all_leads"),
        "expected Table data_all_leads, got {:?}",
        parsed.nodes
    );
}

#[test]
fn test_csharp_parser_embedded_sql() {
    let code = r#"class Test {
    void Clean() {
        string query = "SELECT id, name FROM users WHERE active = 1";
    }
}
"#;
    let parsed = parse_via_uast("embedded_sql.cs", code);
    let q = parsed
        .nodes
        .iter()
        .find(|n| n.kind == NodeKind::Query)
        .expect("Query node");
    assert_eq!(q.name, "SELECT Query");
    assert!(
        parsed
            .nodes
            .iter()
            .any(|n| n.kind == NodeKind::Table && n.name == "users"),
        "expected Table users, got {:?}",
        parsed.nodes
    );
}

#[test]
fn test_python_parser_embedded_sql() {
    let code = r#"def clean_db():
    query = 'INSERT INTO logs (message, created_at) VALUES ("test", 123)'
"#;
    let parsed = parse_via_uast("embedded_sql.py", code);
    let q = parsed
        .nodes
        .iter()
        .find(|n| n.kind == NodeKind::Query)
        .expect("Query node");
    assert_eq!(q.name, "INSERT Query");
    assert!(
        parsed
            .nodes
            .iter()
            .any(|n| n.kind == NodeKind::Table && n.name == "logs"),
        "expected Table logs, got {:?}",
        parsed.nodes
    );
}

#[test]
fn test_go_parser_embedded_sql() {
    let code = r#"package main
func clean() {
    query := `UPDATE transactions SET status = 'failed' WHERE id = 1`
}
"#;
    let parsed = parse_via_uast("embedded_sql.go", code);
    let q = parsed
        .nodes
        .iter()
        .find(|n| n.kind == NodeKind::Query)
        .expect("Query node");
    assert_eq!(q.name, "UPDATE Query");
    assert!(
        parsed
            .nodes
            .iter()
            .any(|n| n.kind == NodeKind::Table && n.name == "transactions"),
        "expected Table transactions, got {:?}",
        parsed.nodes
    );
}

#[test]
fn test_nested_sql_parser_clean_query_text_nested_quotes() {
    let ops = extract_sql_table_ops("SELECT * FROM my_table");
    assert_eq!(ops.len(), 1);
    assert_eq!(ops[0].table_name, "my_table");
}

#[test]
fn test_nested_sql_parser_clean_sql_identifier_unbalanced_brackets() {
    for sql in [
        "SELECT * FROM [calculation_history]",
        "SELECT * FROM `calculation_history`",
        "SELECT * FROM \"calculation_history\"",
    ] {
        let ops = extract_sql_table_ops(sql);
        assert!(
            ops.iter().any(|o| o.table_name == "calculation_history"),
            "expected calculation_history for `{sql}`, got {ops:?}"
        );
    }
}

#[test]
fn test_nested_sql_parser_bigquery_wildcard_query() {
    let raw_sql =
        "SELECT DISTINCT _TABLE_SUFFIX AS suffix FROM `calculation_history.expect_site_cpm_*`";
    assert_eq!(infer_sql_dialect(raw_sql), Some("BigQuery"));
    let ops = extract_sql_table_ops_nested(raw_sql);
    assert!(
        ops.iter()
            .any(|o| o.schema.as_deref() == Some("calculation_history")
                && o.table_name == "expect_site_cpm_*"),
        "got {ops:?}"
    );
}

#[test]
fn test_nested_sql_parser_dynamic_table_template_literals_normalized_to_wildcard_family() {
    let raw_sql = "SELECT * FROM `tracker.data_tracker_${tableSuffix}` JOIN `analytics.impressions_tb_{shard}` ON id = ref_id";
    let ops = extract_sql_table_ops_nested(raw_sql);
    let names: Vec<&str> = ops.iter().map(|o| o.table_name.as_str()).collect();
    assert!(
        !names
            .iter()
            .any(|t| t.contains("tableSuffix") || t.contains("shard")),
        "Dynamic template variable names must not become phantom tables: {ops:?}"
    );
}

#[test]
fn test_sql_parser_create_table_if_not_exists_and_templated_identifiers() {
    let sql = r#"BEGIN
    DROP TABLE IF EXISTS ${tracker.main_query_result};

    CREATE TABLE IF NOT EXISTS ${tracker.main_query_result}(
        id INT
    );

    CREATE TABLE IF NOT EXISTS {DB_NAME}.bundle_placements (
        timestamp DateTime
    );

    CREATE TABLE IF NOT EXISTS {{BIG_QUERY_DATASET}}.clicktype_rates_history (
        tb_id INT64
    );

    CREATE TABLE IF NOT EXIST legacy_table (
        col1 STRING
    );
END
"#;
    let ops = extract_sql_table_ops(sql);
    let names: Vec<&str> = ops.iter().map(|o| o.table_name.as_str()).collect();
    for kw in ["IF", "NOT", "EXISTS", "EXIST"] {
        assert!(
            !names.iter().any(|n| n.eq_ignore_ascii_case(kw)),
            "keyword `{kw}` leaked: {ops:?}"
        );
    }
    for expected in [
        "main_query_result",
        "bundle_placements",
        "clicktype_rates_history",
        "legacy_table",
    ] {
        assert!(
            names.contains(&expected),
            "missing `{expected}` in {ops:?}"
        );
    }
}

#[test]
fn test_nested_sql_parser_external_query_and_table_functions() {
    let raw_sql = r#"SELECT * FROM networks.cost_loss_all_sources
WHERE source_id IN (
  SELECT * FROM EXTERNAL_QUERY("eu.system-db",
    "SELECT source_id FROM defaults.sources WHERE network_name = 'foo'")
)
"#;
    let ops = extract_sql_table_ops_nested(raw_sql);
    let names: Vec<&str> = ops.iter().map(|o| o.table_name.as_str()).collect();
    assert!(!names.iter().any(|n| n.eq_ignore_ascii_case("EXTERNAL_QUERY")));
    assert!(names.contains(&"cost_loss_all_sources"), "got {ops:?}");
    assert!(names.contains(&"sources"), "got {ops:?}");
}

#[test]
fn test_typescript_parser_embedded_sql_complex_template() {
    let code = r#"async function getStages(tableName: string, bundle_id: number, site_id: string) {
    const query = `
        SELECT *
        FROM \`${tableName}\`
        WHERE bundle_id = ${bundle_id} AND site_id = '${site_id}'
        ORDER BY stage DESC
    `;
    await BQ.executeQuery(query);
}
"#;
    let parsed = parse_via_uast("complex_template.ts", code);
    let tables: Vec<_> = parsed
        .nodes
        .iter()
        .filter(|n| n.kind == NodeKind::Table)
        .collect();
    assert!(
        !tables.iter().any(|t| t.name == "tableName"),
        "template variable tableName must not become Table: {tables:?}"
    );
}

#[test]
fn test_csharp_parser_api_ingress_egress() {
    let code = r#"using System.Net.Http;
using Microsoft.AspNetCore.Mvc;

[ApiController]
[Route("api/[controller]")]
public class OrdersController : ControllerBase
{
    [HttpPost("charge")]
    public async Task<IActionResult> ChargeOrder()
    {
        var client = new HttpClient();
        await client.PostAsync("http://api.stripe.com/v1/charges", null);
        return Ok();
    }
}
"#;
    let parsed = parse_via_uast("api_ingress_egress.cs", code);
    assert!(parsed.nodes.iter().any(|n| {
        n.kind == NodeKind::Endpoint
            && n.prop("http_method").and_then(|v| v.as_str()) == Some("POST")
            && n.prop("route")
                .and_then(|v| v.as_str())
                .is_some_and(|r| r.contains("charge"))
    }));
    assert!(parsed.nodes.iter().any(|n| {
        n.kind == NodeKind::ExternalService && n.name == "api.stripe.com"
    }));
}

#[test]
fn test_typescript_parser_api_ingress_egress() {
    let code = r#"import { Controller, Post, Get } from '@nestjs/common';
import axios from 'axios';

@Controller('orders')
export class OrdersController {
    @Post('charge')
    async chargeOrder() {
        await axios.post('http://api.stripe.com/v1/charges', {});
    }

    @SubscribeMessage('ping')
    onPing() {
        return 'pong';
    }
}
"#;
    let parsed = parse_via_uast("api_ingress_egress.ts", code);
    assert!(parsed.nodes.iter().any(|n| {
        n.kind == NodeKind::Endpoint
            && n.prop("http_method").and_then(|v| v.as_str()) == Some("POST")
            && n.prop("route")
                .and_then(|v| v.as_str())
                .is_some_and(|r| r.contains("charge"))
    }));
    assert!(parsed.nodes.iter().any(|n| {
        n.kind == NodeKind::Endpoint
            && n.prop("protocol")
                .and_then(|v| v.as_str())
                .is_some_and(|p| p.eq_ignore_ascii_case("WS"))
    }));
    assert!(parsed.nodes.iter().any(|n| {
        n.kind == NodeKind::ExternalService && n.name == "api.stripe.com"
    }));
}

#[test]
fn test_semantic_analysis_and_ontology_enrichment() {
    let ws = TempWorkspace::new("sem_enrich");
    ws.write(
        "ProjectA/ProjectA.csproj",
        r#"<Project Sdk="Microsoft.NET.Sdk">
  <ItemGroup>
    <PackageReference Include="Dapper" Version="1.0.0" />
    <PackageReference Include="Stripe.net" Version="1.0.0" />
    <PackageReference Include="Microsoft.AspNetCore.App" Version="1.0.0" />
  </ItemGroup>
</Project>
"#,
    );
    ws.write(
        "ProjectA/Repository.cs",
        r#"using System;
using Dapper;
using Stripe;

class Repository {
    private const string CONNECTION_STRING_URL = "Server=myServerAddress;Database=myDataBase;User Id=myUsername;Password=myPassword;";
    public static readonly int MAX_RETRIES = 5;
    void RunQuery() {
        var sql = "SELECT * FROM Users";
        int timeoutSeconds = 30;
    }
}
"#,
    );
    ws.write("ProjectB/ProjectB.csproj", r#"<Project Sdk="Microsoft.NET.Sdk"></Project>"#);
    std::fs::create_dir_all(ws.root.join("ProjectA/EmptyFolder")).expect("empty folder");

    let store = ws.scan();
    let folders = query_strings(&store, "MATCH (f:Folder) RETURN f.name");
    assert!(!folders.iter().any(|f| f == "EmptyFolder"));

    let pkgs = query_strings(&store, "MATCH (p:Package) RETURN p.name");
    for expected in ["Dapper", "Stripe.net", "Microsoft.AspNetCore.App", "ProjectA"] {
        assert!(pkgs.iter().any(|p| p == expected), "missing pkg `{expected}`, got {pkgs:?}");
    }

    let uses_db = query_pairs(
        &store,
        "MATCH (src)-[:USES_DB]->(d:Database) RETURN src.name, d.name",
    );
    assert!(!uses_db.is_empty(), "expected USES_DB edge");

    let members = query_strings(&store, "MATCH (m:Member) RETURN m.name");
    assert!(members.iter().any(|m| m == "CONNECTION_STRING_URL"), "{members:?}");
    assert!(members.iter().any(|m| m == "MAX_RETRIES"), "{members:?}");
    assert!(!members.iter().any(|m| m == "timeoutSeconds"), "{members:?}");
}

#[test]
fn test_new_parser_features() {
    let py = parse_via_uast(
        "app.py",
        r#"@app.route('/charge', methods=['POST'])
def process_payment():
    requests.post('https://api.stripe.com/v3/charges')
"#,
    );
    assert!(py.nodes.iter().any(|n| {
        n.kind == NodeKind::Endpoint
            && n.prop("http_method").and_then(|v| v.as_str()) == Some("POST")
            && n.prop("route").and_then(|v| v.as_str()) == Some("/charge")
    }));
    assert!(
        py.nodes
            .iter()
            .any(|n| n.kind == NodeKind::ExternalService && n.name == "api.stripe.com")
    );

    let go = parse_via_uast(
        "main.go",
        r#"package main
import "net/http"
func Register(r *gin.Engine) {
    r.GET("/api/v1/users", GetUsers)
}
"#,
    );
    assert!(go.nodes.iter().any(|n| {
        n.kind == NodeKind::Endpoint
            && n.prop("http_method").and_then(|v| v.as_str()) == Some("GET")
            && n.prop("route").and_then(|v| v.as_str()) == Some("/api/v1/users")
    }));

    let sp_sql = r#"CREATE DATABASE my_db;
CREATE OR REPLACE PROCEDURE `my_schema`.`my_proc`()
BEGIN
    CREATE TABLE IF NOT EXISTS `my_schema`.`my_table` (id INT);
    EXEC `my_schema`.`another_proc`;
END;
"#;
    let ddl = extract_sql_ddl_relations(sp_sql);
    assert!(
        ddl.proc_calls
            .iter()
            .any(|(caller, callee)| caller == "my_proc" && callee == "another_proc"),
        "expected my_proc -> another_proc call, got {:?}",
        ddl.proc_calls
    );
}

#[test]
fn test_semantic_model_db_type_mapping() {
    let ws = TempWorkspace::new("db_mapping");
    ws.write(
        "cs_pg/cs_pg.csproj",
        r#"<Project Sdk="Microsoft.NET.Sdk">
  <ItemGroup>
    <PackageReference Include="Npgsql.EntityFrameworkCore.PostgreSQL" Version="8.0.0" />
  </ItemGroup>
</Project>
"#,
    );
    ws.write(
        "cs_pg/Repo.cs",
        r#"using Microsoft.EntityFrameworkCore;
class MyContext : DbContext {
    protected override void OnModelCreating(ModelBuilder b) => b.HasDefaultSchema("catalog");
}
"#,
    );
    ws.write(
        "ts_mongo/package.json",
        r#"{"name": "ts_mongo", "dependencies": {"mongoose": "^8.0.0"}}"#,
    );
    ws.write(
        "ts_mongo/index.ts",
        "import mongoose from 'mongoose';\nexport const M = mongoose.model('User', new mongoose.Schema({}));\n",
    );
    ws.write("py_redis/requirements.txt", "redis==5.0.0\n");
    ws.write("py_redis/main.py", "import redis\nr = redis.Redis()\nr.set('a', 'b')\n");

    let store = ws.scan();
    let dbs = query_pairs(&store, "MATCH (d:Database) RETURN d.name, d.db_type");
    assert!(
        dbs.iter().any(|(n, _)| n.contains("PostgreSQL")),
        "expected PostgreSQL database, got {dbs:?}"
    );
    assert!(
        dbs.iter().any(|(n, _)| n.eq_ignore_ascii_case("MongoDB")),
        "expected MongoDB database, got {dbs:?}"
    );
    assert!(
        dbs.iter().any(|(n, _)| n.eq_ignore_ascii_case("Redis")),
        "expected Redis database, got {dbs:?}"
    );
}

#[test]
fn test_library_parsers_csharp_and_ts() {
    let cs = parse_via_uast(
        "Service.cs",
        r#"using Dapper;
using Flurl.Http;

public class Service
{
    public void RunDapper(System.Data.IDbConnection conn)
    {
        conn.Query("SELECT name FROM users WHERE id = @id");
    }

    public async System.Threading.Tasks.Task RunFlurl()
    {
        await "http://api.github.com/v3".AppendPathSegment("users").GetJsonAsync();
    }
}
"#,
    );
    assert!(
        cs.nodes
            .iter()
            .any(|n| n.kind == NodeKind::Query && n.name.contains("SELECT")),
        "expected Dapper SELECT query, got {:?}",
        cs.nodes
    );
    assert!(
        cs.nodes
            .iter()
            .any(|n| n.kind == NodeKind::ExternalService && n.name == "api.github.com"),
        "expected Flurl api.github.com, got {:?}",
        cs.nodes
    );

    let ts = parse_via_uast(
        "app.ts",
        r#"import mongoose from 'mongoose';
import redis from 'redis';

const schema = new mongoose.Schema({});
const Product = mongoose.model('Product', schema);

async function testDb(client: any) {
    await Product.find();
    await client.set('foo', 'bar');
}
"#,
    );
    assert!(
        ts.nodes
            .iter()
            .any(|n| n.kind == NodeKind::Table && n.name.eq_ignore_ascii_case("Product"))
            || ts
                .nodes
                .iter()
                .any(|n| n.kind == NodeKind::Query && n.name.contains("Product")),
        "expected Mongoose Product query/table, got {:?}",
        ts.nodes
    );
}

#[test]
fn test_semantic_extension_registry_matching() {
    assert!(SemanticContext::single_import_matches_patterns(
        "@nestjs/common",
        &["@nestjs/*"]
    ));
    assert!(SemanticContext::single_import_matches_patterns(
        "@nestjs/core",
        &["@nestjs/*"]
    ));
    assert!(SemanticContext::single_import_matches_patterns(
        "@nestjs",
        &["@nestjs/*"]
    ));
    assert!(SemanticContext::single_import_matches_patterns(
        "firebase-admin",
        &["firebase-admin"]
    ));
    assert!(SemanticContext::single_import_matches_patterns(
        "System.Data.SqlClient",
        &["System.Data"]
    ));
    assert!(SemanticContext::single_import_matches_patterns(
        "Google.Cloud.Translation",
        &["Google.Cloud."]
    ));
    assert!(!SemanticContext::single_import_matches_patterns(
        "stripe",
        &["@nestjs/*", "firebase*"]
    ));
}

#[test]
fn test_semantic_extension_registry_wildcards_and_relative_imports() {
    let rabbit = &["amqplib", "*rabbit*", "*Rabbit*"];
    let pubsub = &["cloud.google.com/go/pubsub", "*pubsub*", "*pub-sub*"];
    assert!(SemanticContext::single_import_matches_patterns("amqplib", rabbit));
    assert!(SemanticContext::single_import_matches_patterns(
        "cloud.google.com/go/pubsub",
        pubsub
    ));
    assert!(SemanticContext::single_import_matches_patterns(
        "./rabbit/rabbit",
        rabbit
    ));
    assert!(SemanticContext::single_import_matches_patterns(
        "../services/rabbitWorker",
        rabbit
    ));
    assert!(SemanticContext::single_import_matches_patterns(
        "../util/pubsub/GoogleCloudPublisher",
        pubsub
    ));
    assert!(SemanticContext::single_import_matches_patterns(
        "./pub-sub/handler",
        pubsub
    ));
}

#[test]
fn test_cross_service_interaction_detection() {
    let ts_ep = parse_via_uast(
        "OrdersController.ts",
        r#"import { Controller, Get, Post } from '@nestjs/common';
@Controller('orders')
export class OrdersController {
    @Post('charge')
    async chargeOrder() {}
}
"#,
    );
    assert!(ts_ep.nodes.iter().any(|n| {
        n.kind == NodeKind::Endpoint && n.name == "POST:/orders/charge"
    }));

    let cs_ep = parse_via_uast(
        "PaymentsController.cs",
        r#"using Microsoft.AspNetCore.Mvc;
namespace Test;
[Route("api/[controller]")]
public class PaymentsController : ControllerBase {
    [HttpPost("charge-card")]
    public IActionResult Charge() => Ok();
}
"#,
    );
    assert!(cs_ep.nodes.iter().any(|n| {
        n.kind == NodeKind::Endpoint && n.name == "POST:/api/Payments/charge-card"
    }));

    let axios = parse_via_uast(
        "AxiosClient.ts",
        r#"import axios from 'axios';
const apiHost = 'http://payment-service';
async function makeCall() {
    await axios.post(`${apiHost}/api/payments/charge-card`);
}
"#,
    );
    assert!(axios.nodes.iter().any(|n| {
        n.kind == NodeKind::ExternalService && n.name == "payment-service"
    }));

    let pubsub = parse_via_uast(
        "PubsubPublisher.ts",
        r#"import { PubSub } from '@google-cloud/pubsub';
const pubsub = new PubSub();
async function run() {
    await pubsub.topic('negative-profit-topic').publish(Buffer.from('data'));
}
"#,
    );
    assert!(pubsub.unresolved_refs.iter().any(|r| {
        r.kind == RelationshipKind::PublishesTo && r.target_name == "gcp:negative-profit-topic"
    }));

    let rabbit = parse_via_uast(
        "RabbitConsumer.ts",
        r#"import amqp from 'amqplib';
async function run() {
    const conn = await amqp.connect('amqp://localhost');
    const ch = await conn.createChannel();
    await ch.sendToQueue('calc-done-queue', Buffer.from('data'));
}
"#,
    );
    assert!(rabbit.unresolved_refs.iter().any(|r| {
        r.kind == RelationshipKind::PublishesTo && r.target_name == "rabbitmq:calc-done-queue"
    }));

    let socket = parse_via_uast(
        "SocketClient.ts",
        r#"import { io } from 'socket.io-client';
const socket = io('http://localhost:3000');
socket.emit('ping-event', { data: 'hello' });
"#,
    );
    assert!(socket.nodes.iter().any(|n| {
        n.kind == NodeKind::ExternalService && n.name.contains("ping-event")
    }));
}

#[test]
fn test_csharp_parser_class_level_route_and_signalr() {
    let code = r#"using Microsoft.AspNetCore.Mvc;
using Microsoft.AspNetCore.Builder;
using Microsoft.AspNetCore.Routing;

namespace Test;

[Route("[controller]")]
public class HealtCheckController : ControllerBase {
    [HttpGet]
    public IActionResult Index() => Ok();
}

public static class RouteConfig {
    public static void Map(IEndpointRouteBuilder endpoints) {
        endpoints.MapHub<MyHub>("/hub");
    }
}

public class MyHub {}
"#;
    let parsed = parse_via_uast("ControllerTest.cs", code);
    assert!(parsed.nodes.iter().any(|n| {
        n.kind == NodeKind::Endpoint
            && n.prop("http_method").and_then(|v| v.as_str()) == Some("GET")
            && n.prop("route").and_then(|v| v.as_str()) == Some("/HealtCheck")
    }));
    assert!(parsed.nodes.iter().any(|n| {
        (n.kind == NodeKind::Endpoint || n.kind == NodeKind::EntryPoint)
            && n.name.contains("/hub")
            && n.name.contains("MyHub")
    }));
}

#[test]
fn test_csharp_parser_http_client_cancellation_and_uri_resolution() {
    let code = r#"using System;
using System.Net.Http;
using System.Threading;
using System.Threading.Tasks;

namespace Test;

public class MyService {
    private HttpClient _httpClient = new HttpClient();

    public async Task DoWork(CancellationToken cMoveCancellationToken) {
        var dicomClient = new DicomClient();
        await dicomClient.SendAsync(cMoveCancellationToken);

        var uri = new Uri("https://rest.spryngsms.com/v1/messages");
        using var request = new HttpRequestMessage(HttpMethod.Post, uri);
        await _httpClient.SendAsync(request);
    }
}

public class DicomClient {
    public Task SendAsync(CancellationToken token) => Task.CompletedTask;
}
"#;
    let parsed = parse_via_uast("HttpClientTest.cs", code);
    let exts: Vec<_> = parsed
        .nodes
        .iter()
        .filter(|n| n.kind == NodeKind::ExternalService)
        .collect();
    assert!(!exts.iter().any(|e| e.name.contains("cMoveCancellationToken")));
    assert!(!exts.iter().any(|e| e.name == "unknown-service"));
    let spryng = exts
        .iter()
        .find(|e| e.name == "rest.spryngsms.com")
        .expect("Spryng external service");
    assert_eq!(spryng.prop("path").and_then(|v| v.as_str()), Some("/v1/messages"));
}

#[test]
fn test_csharp_parser_http_client_class_field_and_helper_method_resolution() {
    let code = r#"using System;
using System.Net.Http;
using System.Net.Http.Json;
using System.Threading.Tasks;

namespace Test;

public class OrderingService(HttpClient httpClient)
{
    private readonly string remoteServiceBaseUrl = "/api/Orders/";

    public Task<string[]> GetOrders()
    {
        return httpClient.GetFromJsonAsync<string[]>(remoteServiceBaseUrl);
    }

    public Task CreateOrder(object request)
    {
        var requestMessage = new HttpRequestMessage(HttpMethod.Post, remoteServiceBaseUrl);
        return httpClient.SendAsync(requestMessage);
    }
}

public class CatalogService(HttpClient httpClient)
{
    private readonly string remoteServiceBaseUrl = "api/catalog/";

    public async Task<string> GetCatalogItems(int pageIndex, int pageSize)
    {
        var uri = GetAllCatalogItemsUri(remoteServiceBaseUrl, pageIndex, pageSize);
        var result = await httpClient.GetFromJsonAsync<string>($"{uri}&api-version=2.0");
        return result;
    }

    private static string GetAllCatalogItemsUri(string baseUri, int pageIndex, int pageSize)
    {
        return baseUri + "items";
    }
}

public static class StartupExtensions
{
    public static void Configure(dynamic builder)
    {
        builder.Services.AddHttpClient<CatalogService>(o => o.BaseAddress = new("https+http://catalog-api"));
    }
}
"#;
    let parsed = parse_via_uast("OrderingAndCatalogServices.cs", code);
    let exts: Vec<_> = parsed
        .nodes
        .iter()
        .filter(|n| n.kind == NodeKind::ExternalService)
        .collect();
    assert!(
        !exts
            .iter()
            .any(|e| e.name.contains("api-version=") || e.name.starts_with('*')),
        "Wildcard query string artifact leaked: {exts:?}"
    );
    assert!(
        exts.iter().any(|e| e.name == "catalog-api"),
        "expected catalog-api, got {exts:?}"
    );
    assert!(
        exts.iter().any(|e| {
            e.prop("path")
                .and_then(|v| v.as_str())
                .is_some_and(|p| p.contains("Orders"))
        }),
        "expected Orders path, got {exts:?}"
    );
}

#[test]
fn test_csharp_parser_rest_sharp() {
    let code = r#"using System;
using RestSharp;

namespace Test;

public class RestService {
    private RestClient _client = new RestClient("https://api.icometrix.com");

    public void Call() {
        var request = new RestRequest("/authentication-service/api/v1/sessions", Method.Post);
    }
}
"#;
    let parsed = parse_via_uast("RestSharpTest.cs", code);
    let exts: Vec<_> = parsed
        .nodes
        .iter()
        .filter(|n| n.kind == NodeKind::ExternalService)
        .collect();
    assert!(
        exts.iter().any(|e| e.name == "api.icometrix.com"),
        "expected api.icometrix.com, got {exts:?}"
    );
    assert!(
        exts.iter().any(|e| {
            e.name == "authentication-service"
                && e.prop("path").and_then(|v| v.as_str())
                    == Some("/authentication-service/api/v1/sessions")
        }),
        "expected authentication-service, got {exts:?}"
    );
}

#[test]
fn test_go_parser_serve_mux_methods_no_duplicate_verbs() {
    let code = r#"package api

import "net/http"

func handleGetBundles(w http.ResponseWriter, r *http.Request) {}
func handlePostBundle(w http.ResponseWriter, r *http.Request) {}

func registerRoutes() {
    mux := http.NewServeMux()
    mux.HandleFunc("GET /api/v1/bundles", handleGetBundles)
    mux.HandleFunc("POST /api/v1/bundles", handlePostBundle)
    mux.HandleFunc("/api/v1/legacy", handleGetBundles)
}
"#;
    let parsed = parse_via_uast("api.go", code);
    let eps: Vec<_> = parsed
        .nodes
        .iter()
        .filter(|n| n.kind == NodeKind::Endpoint)
        .collect();
    assert_eq!(eps.len(), 3, "got {eps:?}");
    assert!(eps.iter().any(|e| e.name == "GET:/api/v1/bundles"));
    assert!(eps.iter().any(|e| e.name == "POST:/api/v1/bundles"));
    assert!(eps.iter().any(|e| e.name == "GET:/api/v1/legacy"));
}

#[test]
fn test_csharp_parser_refit() {
    let code = r#"using System.Threading.Tasks;
using System.Collections.Generic;
using Refit;

namespace Clients;

public interface IUsersApi
{
    [Get("/api/v1/users")]
    Task<List<string>> GetUsers();

    [Post("/api/v1/profiles")]
    Task CreateProfile([Body] object profile);
}
"#;
    let parsed = parse_via_uast("IUsersApi.cs", code);
    let exts: Vec<_> = parsed
        .nodes
        .iter()
        .filter(|n| n.kind == NodeKind::ExternalService)
        .collect();
    assert_eq!(exts.len(), 2, "got {exts:?}");
    // In `ce2`, declarative Refit `ExternalHttpCall` rules emit `ExternalService` nodes via
    // `ast_common::emit_external_service_call` named `"refit:<route>"` with `scheme = "refit"`
    // and `target = "<route>"` (verified in `dotnet_uast_e2e.rs` and `uri_tests.rs`), rather than
    // `ce1`'s interface-derived `"users"` + `path` property.
    assert!(
        exts.iter().any(|e| {
            e.name == "refit:/api/v1/users"
                && e.prop("scheme").and_then(|v| v.as_str()) == Some("refit")
                && e.prop("target").and_then(|v| v.as_str()) == Some("/api/v1/users")
        }),
        "expected refit:/api/v1/users ExternalService, got {exts:?}"
    );
    assert!(
        exts.iter().any(|e| {
            e.name == "refit:/api/v1/profiles"
                && e.prop("scheme").and_then(|v| v.as_str()) == Some("refit")
                && e.prop("target").and_then(|v| v.as_str()) == Some("/api/v1/profiles")
        }),
        "expected refit:/api/v1/profiles ExternalService, got {exts:?}"
    );
    assert!(
        parsed.edges.iter().any(|e| {
            e.kind == RelationshipKind::ServiceCall
                && e.properties
                    .iter()
                    .find(|(k, _)| k == "http_method")
                    .and_then(|(_, v)| v.as_str())
                    == Some("GET")
                && e.properties
                    .iter()
                    .find(|(k, _)| k == "url")
                    .and_then(|(_, v)| v.as_str())
                    == Some("/api/v1/users")
        }),
        "expected GET ServiceCall edge to /api/v1/users"
    );
    assert!(
        parsed.edges.iter().any(|e| {
            e.kind == RelationshipKind::ServiceCall
                && e.properties
                    .iter()
                    .find(|(k, _)| k == "http_method")
                    .and_then(|(_, v)| v.as_str())
                    == Some("POST")
                && e.properties
                    .iter()
                    .find(|(k, _)| k == "url")
                    .and_then(|(_, v)| v.as_str())
                    == Some("/api/v1/profiles")
        }),
        "expected POST ServiceCall edge to /api/v1/profiles"
    );
}

#[test]
fn csharp_parser_get_produced_package_async_ignores_package_reference_version() {
    let csproj = r#"<Project Sdk="Microsoft.NET.Sdk">
  <PropertyGroup>
    <TargetFramework>net8.0</TargetFramework>
  </PropertyGroup>
  <ItemGroup>
    <PackageReference Include="EntityFramework">
      <Version>6.5.2</Version>
    </PackageReference>
  </ItemGroup>
</Project>"#;
    let parser = CsprojParser;
    let ctx = SdkParseContext::new("MyLib.csproj", csproj);
    let (arena, root) = parser.parse_manifest_to_uast(&ctx).expect("parse csproj");
    let mut pkg_name = String::new();
    let mut props = Vec::new();
    arena.walk_preorder_pruning(root, |id| {
        if let Some(node) = arena.get(id) {
            match &node.payload {
                NodePayload::ProjectDeclaration { package_name, .. } => {
                    pkg_name = arena.slice_trimmed(*package_name, csproj).to_owned();
                }
                NodePayload::BuildProperty { key, value } => {
                    props.push((
                        arena.slice_trimmed(*key, csproj).to_owned(),
                        arena.slice_trimmed(*value, csproj).to_owned(),
                    ));
                }
                _ => {}
            }
        }
        true
    });
    assert_eq!(pkg_name, "MyLib");
    assert!(!props.iter().any(|(k, v)| k == "Version" && v == "6.5.2"));
}

#[test]
fn test_project_parser_role_fallback_behavior() {
    let env = &*ENV;
    assert!(
        env.parsers.all_project_parsers().iter().any(|p| p.id() == CsprojParser.id()),
        "CsprojParser must be registered in ParserRegistry"
    );
}
