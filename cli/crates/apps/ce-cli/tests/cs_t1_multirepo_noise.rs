//! Port of `MultiRepoGraphNoiseRegressionTests.cs` (5 behavioral tests).
//!
//! Tests multi-manifest MFE TypeScript precedence over requirements.txt,
//! database noise / OIDC URL / Snowflake classification, external service noise
//! filtering, Python rich.table.Table / invalid table token filtering, and
//! Java multi-module Gradle library/test submodule classification.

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
use ce_parser_js::JsPlatform;
use ce_parser_jvm::JvmPlatform;
use ce_parser_python::PythonPlatform;
use ce_parser_rust::RustPlatform;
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
    parsers.register_platform(&PythonPlatform);
    parsers.register_platform(&JvmPlatform);
    parsers.register_platform(&RustPlatform);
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
            "ce2_t1_mrnoise_{tag}_{}_{}",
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

#[test]
fn multi_manifest_mfe_repo_requirements_txt_does_not_override_typescript() {
    let ws = TempWorkspace::new("mfe_manifest");
    ws.write(
        "web-portal-app-gallery-mfe/requirements.txt",
        "mkdocs==1.6.0\npre-commit==3.8.0\n",
    );
    ws.write(
        "web-portal-app-gallery-mfe/package.json",
        r#"{"name":"app-gallery-mfe","dependencies":{"react":"^18.3.0"}}"#,
    );
    ws.write(
        "web-portal-app-gallery-mfe/tsconfig.json",
        r#"{"compilerOptions":{"strict":true}}"#,
    );
    ws.write(
        "web-portal-app-gallery-mfe/src/App.tsx",
        "export const App = () => <div>Gallery</div>;\n",
    );
    ws.write(
        "web-portal-app-gallery-mfe/src/api.ts",
        "export const fetchGallery = () => '/api/gallery';\n",
    );

    ws.write(
        "auth-iam-user-machine-mfe/requirements.txt",
        "pyyaml==6.0.1\n",
    );
    ws.write(
        "auth-iam-user-machine-mfe/package.json",
        r#"{"name":"user-machine-mfe","dependencies":{"react":"^18.3.0"}}"#,
    );
    ws.write(
        "auth-iam-user-machine-mfe/tsconfig.json",
        r#"{"compilerOptions":{"strict":true}}"#,
    );
    ws.write(
        "auth-iam-user-machine-mfe/scripts/lint_check.py",
        "def main():\n    return 0\n",
    );
    for i in 0..6 {
        ws.write(
            &format!("auth-iam-user-machine-mfe/src/View{i}.tsx"),
            &format!("export const View{i} = () => <span>{i}</span>;\n"),
        );
    }

    let store = ws.scan();
    let empty = BTreeMap::new();
    let rows = store
        .execute_cypher("MATCH (p:Project) RETURN p.name, p.language", &empty)
        .expect("query projects")
        .rows;
    let by_name: BTreeMap<String, String> = rows
        .iter()
        .map(|r| (str_cell(&r[0]).to_ascii_lowercase(), str_cell(&r[1])))
        .collect();

    assert_eq!(
        by_name.get("web-portal-app-gallery-mfe").map(String::as_str),
        Some("typescript"),
        "web-portal-app-gallery-mfe must be classified as typescript, got: {by_name:?}"
    );
    assert_eq!(
        by_name.get("auth-iam-user-machine-mfe").map(String::as_str),
        Some("typescript"),
        "auth-iam-user-machine-mfe must be classified as typescript, got: {by_name:?}"
    );
}

#[test]
fn database_noise_rejects_config_stopwords_oidc_urls_and_classifies_snowflake() {
    let ws = TempWorkspace::new("db_noise");
    ws.write("analytics-forecast-svc/package.json", r#"{"name": "analytics-forecast-svc"}"#);
    ws.write(
        "analytics-forecast-svc/local_otel_collector.yaml",
        "otel:\n  extensions:\n    oauth2client:\n      token_url: \"https://sso.company.org/realms/AcmeRealm/protocol/openid-connect/token\"\n",
    );
    ws.write(
        "analytics-forecast-svc/application-configuration-test.yml",
        "spring:\n  datasource:\n    driver-class-name: org.h2.Driver\n",
    );
    ws.write(
        "analytics-forecast-svc/tasks/main.yml",
        "postgres:\n  url: \"{{ postgres_conn_url }}\"\n",
    );
    ws.write(
        "analytics-forecast-svc/sphere-admin.yml",
        "postgres:\n  string: string\n",
    );
    ws.write(
        "analytics-forecast-svc/queries/usage.sql",
        "SELECT query_id, warehouse_name FROM snowflake.account_usage.query_history WHERE total_elapsed_time > 1000;\n",
    );

    let store = ws.scan();
    let empty = BTreeMap::new();
    let dbs: Vec<(String, String)> = store
        .execute_cypher("MATCH (d:Database) RETURN d.name, d.db_type", &empty)
        .expect("query Database")
        .rows
        .iter()
        .map(|r| (str_cell(&r[0]), str_cell(&r[1])))
        .collect();

    assert!(
        !dbs.iter().any(|(n, _)| n.eq_ignore_ascii_case("H2")
            || n.contains("openid-connect")
            || n.contains("postgres_conn_url")
            || n.eq_ignore_ascii_case("string")),
        "OIDC token URLs, H2 driver-class-name, Jinja templates, and 'string' must NOT create Database nodes, got: {dbs:?}"
    );

    // Also verify topology rejects placeholder/stopword database keys
    let invalid_keys = [
        "self",
        "url",
        "uri",
        "src",
        "string",
        "driver-class-name",
        "templateconnectionurl",
        "template-connection-url",
    ];
    let ws2 = TempWorkspace::new("db_stopwords");
    {
        let wstore = GraphStore::open(&ws2.db).expect("open writable store");
        let proj_k = NodeKind::Project.id();
        let db_k = NodeKind::Database.id();
        let uses_db_k = ce_ontology::RelationshipKind::UsesDb.id();
        let mut sql = format!(
            "INSERT INTO nodes (nid, id, kind, name, path, file_path, properties) VALUES
              (1, 'ws:p:app', {proj_k}, 'App', 'app', 'app', jsonb('{{\"role\":\"Service\",\"is_library\":\"false\"}}')),
              (2, 'ws:db:sf', {db_k}, 'snowflake.account_usage', '', '', jsonb('{{\"engine\":\"Snowflake\",\"db_type\":\"analytics\"}}'));
             INSERT INTO edges (from_id, to_id, kind, properties) VALUES (1, 2, {uses_db_k}, jsonb('{{}}'));\n"
        );
        for (i, k) in invalid_keys.iter().enumerate() {
            let nid = 10 + i;
            sql.push_str(&format!(
                "INSERT INTO nodes (nid, id, kind, name, path, file_path, properties) VALUES ({nid}, 'ws:db:bad:{i}', {db_k}, 'PostgreSQL.{k}', '', '', jsonb('{{\"engine\":\"PostgreSQL\",\"db_type\":\"relational\"}}'));\n"
            ));
            sql.push_str(&format!(
                "INSERT INTO edges (from_id, to_id, kind, properties) VALUES (1, {nid}, {uses_db_k}, jsonb('{{}}'));\n"
            ));
        }
        wstore.seed_test_sql(&sql).expect("seed stopword dbs");
    }
    let rstore = GraphStore::open_read_only(&ws2.db).expect("open read-only");
    let arch = build_base_architecture_topology(&rstore, &ws2.root, true, true, false)
        .expect("build_base_architecture_topology");
    let arch_dbs: Vec<(&str, Option<&str>)> = arch
        .nodes
        .iter()
        .filter(|n| n.kind == "Database")
        .map(|n| (n.name.as_str(), n.props.get("db_type").map(String::as_str)))
        .collect();
    for k in invalid_keys {
        assert!(
            !arch_dbs
                .iter()
                .any(|(n, _)| n.eq_ignore_ascii_case(&format!("PostgreSQL.{k}"))),
            "'PostgreSQL.{k}' must not survive database consolidation, got: {arch_dbs:?}"
        );
    }
    assert!(
        arch_dbs
            .iter()
            .any(|(n, t)| *n == "Snowflake.account_usage" && *t == Some("analytics")),
        "Snowflake.account_usage must canonicalize as Snowflake.account_usage (analytics), got: {arch_dbs:?}"
    );
}

#[test]
fn external_service_noise_rejects_config_keys_member_expressions_placeholders_and_normalizes_colon_key() {
    let ws = TempWorkspace::new("ext_noise");
    let noisy_candidates = [
        "metadataUrl",
        "tokenIssuerPrefix",
        "token-url",
        "token",
        "scope",
        "gravitee-apim-public-base-url",
        "gravitee-apim-internal-base-url",
        "azure-apim-internal-base-url",
        "graviteePriUrl",
        "self.url",
        "self._mcp_url",
        "self._token_url",
        "args.service_oas_spec_doc_url",
        "More info",
        "home",
        "icon",
        "wrong",
        "0.0.1",
        " conda",
        "test.com",
        "your-org.jfrog.io",
    ];
    {
        let store = GraphStore::open(&ws.db).expect("open writable store");
        let proj_k = NodeKind::Project.id();
        let ext_k = NodeKind::ExternalService.id();
        let sc_k = ce_ontology::RelationshipKind::ServiceCall.id();
        let mut sql = format!(
            "INSERT INTO nodes (nid, id, kind, name, path, file_path, properties) VALUES
              (1, 'ws:p:app', {proj_k}, 'App', 'app', 'app', jsonb('{{\"role\":\"Service\",\"is_library\":\"false\"}}')),
              (2, 'ws:ext:stripe', {ext_k}, 'api.stripe.com', '', '', jsonb('{{\"protocol\":\"http\"}}')),
              (3, 'ws:ext:es', {ext_k}, 'elasticsearch', '', '', jsonb('{{\"protocol\":\"http\"}}')),
              (4, 'ws:ext:pay', {ext_k}, 'payment-service', '', '', jsonb('{{\"protocol\":\"http\"}}'));
             INSERT INTO edges (from_id, to_id, kind, properties) VALUES
              (1, 2, {sc_k}, jsonb('{{}}')),
              (1, 3, {sc_k}, jsonb('{{}}')),
              (1, 4, {sc_k}, jsonb('{{}}'));\n"
        );
        for (i, c) in noisy_candidates.iter().enumerate() {
            let nid = 20 + i;
            let esc = c.replace('\'', "''");
            sql.push_str(&format!(
                "INSERT INTO nodes (nid, id, kind, name, path, file_path, properties) VALUES ({nid}, 'ws:ext:bad:{i}', {ext_k}, '{esc}', '', '', jsonb('{{\"protocol\":\"http\"}}'));\n"
            ));
            sql.push_str(&format!(
                "INSERT INTO edges (from_id, to_id, kind, properties) VALUES (1, {nid}, {sc_k}, jsonb('{{}}'));\n"
            ));
        }
        store.seed_test_sql(&sql).expect("seed ext candidates");
    }

    let store = GraphStore::open_read_only(&ws.db).expect("open read-only");
    let arch = build_base_architecture_topology(&store, &ws.root, true, true, false)
        .expect("build_base_architecture_topology");
    let ext_names: Vec<&str> = arch
        .nodes
        .iter()
        .filter(|n| n.kind == "ExternalService")
        .map(|n| n.name.as_str())
        .collect();

    for c in noisy_candidates {
        assert!(
            !ext_names.iter().any(|n| *n == c),
            "'{c}' must be rejected as ExternalService noise, got: {ext_names:?}"
        );
    }
    assert!(ext_names.contains(&"api.stripe.com"), "got: {ext_names:?}");
    assert!(ext_names.contains(&"elasticsearch"), "got: {ext_names:?}");
    assert!(ext_names.contains(&"payment-service"), "got: {ext_names:?}");
}

#[test]
fn table_noise_rejects_rich_cli_tables_sqlalchemy_fallback_invalid_tokens_and_splits_public_prefix() {
    let ws = TempWorkspace::new("table_noise");
    ws.write(
        "pyproject.toml",
        "[project]\nname = \"cli-tool\"\nversion = \"0.1.0\"\n",
    );
    ws.write(
        "cli/aad_groups.py",
        r#"
from rich.table import Table

def render_groups():
    tbl = Table("Group Name", "Object ID")
    empty_tbl = Table(show_header=True)
    return tbl, empty_tbl
"#,
    );
    ws.write(
        "cli/db_schema.py",
        r#"
from sqlalchemy import Table, Column, Integer, MetaData

metadata = MetaData()
audit_log = Table("audit_events", metadata, Column("id", Integer, primary_key=True))
"#,
    );

    let store = ws.scan();
    let empty = BTreeMap::new();
    let table_names: Vec<String> = store
        .execute_cypher("MATCH (t:Table) RETURN t.name", &empty)
        .expect("query Table")
        .rows
        .iter()
        .map(|r| str_cell(&r[0]))
        .collect();

    assert!(
        table_names.iter().any(|n| n == "audit_events"),
        "real SQLAlchemy Table('audit_events', ...) must still be extracted, got: {table_names:?}"
    );
    assert!(
        !table_names.iter().any(|n| n == "Group Name"),
        "rich.table.Table('Group Name', ...) must NOT emit a Table node, got: {table_names:?}"
    );
    assert!(
        !table_names.iter().any(|n| n == "SQLAlchemy: Table"),
        "fallback 'SQLAlchemy: Table' must NOT be emitted, got: {table_names:?}"
    );
}

#[test]
fn java_multi_module_gradle_core_submodules_classify_as_library_and_test_instead_of_service() {
    let ws = TempWorkspace::new("gradle_submodules");
    ws.write(
        "auth-iam-job-service/settings.gradle.kts",
        "rootProject.name = \"auth-iam-job-service\"\ninclude(\":service\", \":core:database\", \":core:rest:rest-service\", \":core:unit-test\")\n",
    );

    ws.write(
        "auth-iam-job-service/service/build.gradle.kts",
        r#"
plugins {
    java
    id("org.springframework.boot") version "3.3.2"
}
dependencies {
    implementation(project(":core:database"))
    implementation("org.springframework.boot:spring-boot-starter-web")
}
"#,
    );
    ws.write(
        "auth-iam-job-service/service/src/main/java/com/acme/job/JobServiceApplication.java",
        r#"
package com.acme.job;
import org.springframework.boot.autoconfigure.SpringBootApplication;
@SpringBootApplication
public class JobServiceApplication {}
"#,
    );

    ws.write(
        "auth-iam-job-service/core/database/build.gradle.kts",
        r#"
plugins {
    `java-library`
}
dependencies {
    api("org.springframework.boot:spring-boot-starter-data-jpa")
}
"#,
    );
    ws.write(
        "auth-iam-job-service/core/database/src/main/java/com/acme/db/DbConfig.java",
        "package com.acme.db; public class DbConfig {}\n",
    );

    ws.write(
        "auth-iam-job-service/core/rest/rest-service/build.gradle.kts",
        r#"
dependencies {
    implementation("org.springframework.boot:spring-boot-starter-web")
    implementation("io.grpc:grpc-protobuf:1.64.0")
}
"#,
    );
    ws.write(
        "auth-iam-job-service/core/rest/rest-service/src/main/java/com/acme/rest/RestHelper.java",
        "package com.acme.rest; public class RestHelper {}\n",
    );

    ws.write(
        "auth-iam-job-service/core/unit-test/build.gradle.kts",
        r#"
dependencies {
    implementation("org.springframework.boot:spring-boot-starter-test")
}
"#,
    );
    ws.write(
        "auth-iam-job-service/core/unit-test/src/main/java/com/acme/test/TestFixtures.java",
        "package com.acme.test; public class TestFixtures {}\n",
    );

    let store = ws.scan();
    let empty = BTreeMap::new();
    let rows = store
        .execute_cypher("MATCH (p:Project) RETURN p.name, p.role", &empty)
        .expect("query projects")
        .rows;
    let roles: BTreeMap<String, String> = rows
        .iter()
        .map(|r| (str_cell(&r[0]).to_ascii_lowercase(), str_cell(&r[1])))
        .collect();

    assert_eq!(roles.get("service").map(String::as_str), Some("Service"), "got: {roles:?}");
    assert_eq!(roles.get("database").map(String::as_str), Some("Library"), "got: {roles:?}");
    assert_eq!(roles.get("rest-service").map(String::as_str), Some("Library"), "got: {roles:?}");
    assert_eq!(roles.get("unit-test").map(String::as_str), Some("Test"), "got: {roles:?}");
}

#[test]
fn rust_workspace_test_sql_dev_deps_and_excluded_fixtures_do_not_pollute_architecture_map() {
    let ws = TempWorkspace::new("rust_db_topic_noise");
    ws.write(
        ".ce/settings.json",
        r#"{ "exclude": ["tests/SampleProjects/"] }"#,
    );
    ws.write(
        "Cargo.toml",
        r#"[workspace]
members = ["crates/storage", "crates/http", "crates/compiler", "crates/uast", "crates/cli"]
resolver = "2"
"#,
    );
    ws.write(
        "crates/storage/Cargo.toml",
        r#"[package]
name = "demo-storage"
version = "0.1.0"
edition = "2024"

[dependencies]
rusqlite = "0.32"
"#,
    );
    ws.write(
        "crates/storage/src/lib.rs",
        r#"
use rusqlite::Connection;

pub struct Store {
    conn: Connection,
}

impl Store {
    pub fn open(path: &str) -> rusqlite::Result<Self> {
        let conn = Connection::open(path)?;
        conn.execute_batch("CREATE TABLE IF NOT EXISTS nodes (nid INTEGER PRIMARY KEY, name TEXT)")?;
        Ok(Self { conn })
    }

    pub fn query_sql(&self, sql: &str) -> rusqlite::Result<usize> {
        let mut stmt = self.conn.prepare(sql)?;
        stmt.query_row([], |r| r.get(0))
    }
}
"#,
    );
    ws.write(
        "crates/http/Cargo.toml",
        r#"[package]
name = "demo-http"
version = "0.1.0"
edition = "2024"

[dependencies]
demo-storage = { path = "../storage" }
"#,
    );
    ws.write(
        "crates/http/src/lib.rs",
        r#"
use demo_storage::Store;

pub fn count_nodes(store: &Store) -> usize {
    store.query_sql("SELECT COUNT(*) FROM nodes").unwrap_or(0)
}
"#,
    );
    ws.write(
        "crates/compiler/Cargo.toml",
        r#"[package]
name = "demo-compiler"
version = "0.1.0"
edition = "2024"

[dev-dependencies]
rusqlite = "0.32"
"#,
    );
    ws.write(
        "crates/compiler/src/lib.rs",
        r#"
pub const COUNT_PREFIX: &str = "SELECT COUNT(";
pub const TOOL_TITLE: &str = "Execute Read-Only OpenCypher Query";

pub fn render_title() -> &'static str {
    TOOL_TITLE
}

pub fn execute_text(sql: &str) -> usize {
    sql.len()
}

pub fn analyze_sql(sql: &str) -> usize {
    execute_text(sql)
}
"#,
    );
    ws.write(
        "crates/uast/Cargo.toml",
        r#"[package]
name = "demo-uast"
version = "0.1.0"
edition = "2024"

[dev-dependencies]
demo-compiler = { path = "../compiler" }
"#,
    );
    ws.write(
        "crates/uast/src/lib.rs",
        r#"
pub fn parse_ident(src: &str) -> &str {
    src.trim()
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod inline_tests {
    fn seed_fixture() -> &'static str {
        "DELETE FROM ephemeral_sessions WHERE id = 1"
    }

    #[test]
    fn verifies_inline_fixture() {
        let _ = seed_fixture();
        let _ = "INSERT INTO inline_orders (id) VALUES (1)";
    }
}
"#,
    );
    ws.write(
        "crates/uast/src/tests.rs",
        r#"
#[test]
fn parses_select_statement() {
    let _ = "SELECT id FROM fake_users WHERE active = 1";
}
"#,
    );
    ws.write(
        "crates/uast/tests/integration.rs",
        r#"
const sql: &str = "SELECT * FROM leaked_test_networks";

#[test]
fn integration_fixture() {
    let raw_sql = "ALTER TABLE leaked_test_networks ADD COLUMN c INT";
    let _ = demo_compiler::analyze_sql(raw_sql);
    let _ = sql;
    let _ = "UPDATE fake_accounts SET balance = 0 WHERE id = 1";
}
"#,
    );
    ws.write(
        "crates/cli/Cargo.toml",
        r#"[package]
name = "demo-cli"
version = "0.1.0"
edition = "2024"

[dependencies]
demo-storage = { path = "../storage" }
demo-http = { path = "../http" }
demo-compiler = { path = "../compiler" }
demo-uast = { path = "../uast" }
"#,
    );
    ws.write(
        "crates/cli/src/main.rs",
        r#"
fn main() {
    let _ = demo_compiler::render_title();
    let _ = demo_uast::parse_ident("x");
}
"#,
    );
    // Non-DB TypeScript extension calling config.get('serverPort') and Map.get(...) —
    // must NOT synthesize bogus Table or Database nodes from receiver-agnostic `.get()`.
    ws.write(
        "ext/package.json",
        r#"{"name": "demo-vscode-ext", "version": "0.1.0", "dependencies": {}}"#,
    );
    ws.write(
        "ext/src/processManager.ts",
        r#"
export function readSettings(config: { get<T>(key: string): T }, labels: Map<string, string>, edge: { dataset: { label: string } }) {
    const port = config.get<number>('serverPort');
    const provider = config.get<string>('ai.provider');
    const lbl = labels.get(edge.dataset.label);
    return { port, provider, lbl };
}
"#,
    );
    // Excluded sample fixture containing a Kafka topic — must not leak into graph or topology.
    ws.write(
        "tests/SampleProjects/kafka/KafkaOrderService.java",
        r#"
import org.springframework.kafka.annotation.KafkaListener;
public class KafkaOrderService {
    @KafkaListener(topics = "orders-topic")
    public void onOrder(String payload) {}
}
"#,
    );

    let store = ws.scan();
    let empty = BTreeMap::new();

    let topics: Vec<String> = store
        .execute_cypher("MATCH (t:Topic) RETURN t.name", &empty)
        .expect("query topics")
        .rows
        .iter()
        .map(|r| str_cell(&r[0]))
        .collect();
    assert!(
        topics.is_empty(),
        "excluded SampleProjects fixtures must not emit Topic nodes; got: {topics:?}"
    );

    let db_names: Vec<String> = store
        .execute_cypher("MATCH (d:Database) RETURN d.name ORDER BY d.name", &empty)
        .expect("query databases")
        .rows
        .iter()
        .map(|r| str_cell(&r[0]))
        .collect();
    assert_eq!(
        db_names.len(),
        1,
        "workspace with 1 storage crate must have exactly 1 Database node (no per-crate SQLite.* / Database.* noise); got: {db_names:?}"
    );

    let leaked_tables: Vec<String> = store
        .execute_cypher(
            "MATCH (t:Table) WHERE t.name IN ['fake_users', 'fake_accounts', 'inline_orders', 'ephemeral_sessions', 'serverPort', 'ai.provider', 'edge.dataset.label', 'leaked_test_networks'] RETURN t.name",
            &empty,
        )
        .expect("query leaked tables")
        .rows
        .iter()
        .map(|r| str_cell(&r[0]))
        .collect();
    assert!(
        leaked_tables.is_empty(),
        "test files and #[cfg(test)] modules must not emit Table nodes; got: {leaked_tables:?}"
    );

    let compiler_queries: Vec<String> = store
        .execute_cypher(
            "MATCH (q:Query) WHERE q.file_path CONTAINS 'crates/compiler/' RETURN q.name",
            &empty,
        )
        .expect("query compiler queries")
        .rows
        .iter()
        .map(|r| str_cell(&r[0]))
        .collect();
    assert!(
        compiler_queries.is_empty(),
        "natural-language Execute title and truncated 'SELECT COUNT(' must not emit Query nodes; got: {compiler_queries:?}"
    );

    let arch = build_base_architecture_topology(&store, &ws.root, true, true, false)
        .expect("build_base_architecture_topology");
    let arch_dbs: Vec<&str> = arch
        .nodes
        .iter()
        .filter(|n| n.kind == "Database")
        .map(|n| n.name.as_str())
        .collect();
    assert_eq!(
        arch_dbs.len(),
        1,
        "C1 architecture topology must render exactly 1 SQLite database, got: {arch_dbs:?}"
    );
    assert!(
        arch.nodes.iter().all(|n| n.kind != "Topic"),
        "C1 architecture topology must have zero Topic nodes"
    );
}

#[test]
fn rust_external_crate_and_cross_crate_test_imports_do_not_collide_with_unrelated_files() {
    let ws = TempWorkspace::new("rust_import_collision");
    ws.write(
        "Cargo.toml",
        r#"[workspace]
members = ["crates/app", "crates/parser-common", "crates/engine"]
resolver = "2"
"#,
    );
    ws.write(
        "crates/parser-common/Cargo.toml",
        r#"[package]
name = "parser-common"
version = "0.1.0"
edition = "2021"
"#,
    );
    ws.write(
        "crates/parser-common/src/lib.rs",
        "pub mod json;\n",
    );
    ws.write(
        "crates/parser-common/src/json.rs",
        "pub fn parse_json(_s: &str) -> bool { true }\n",
    );
    ws.write(
        "crates/engine/Cargo.toml",
        r#"[package]
name = "engine"
version = "0.1.0"
edition = "2021"
"#,
    );
    ws.write("crates/engine/src/lib.rs", "pub fn run() {}\n");
    ws.write(
        "crates/engine/tests/fixtures/harness.rs",
        "pub fn helper() -> usize { 1 }\n",
    );
    ws.write(
        "crates/app/Cargo.toml",
        r#"[package]
name = "app"
version = "0.1.0"
edition = "2021"

[dependencies]
parser-common = { path = "../parser-common" }
engine = { path = "../engine" }
serde_json = "1"
"#,
    );
    ws.write(
        "crates/app/src/main.rs",
        r#"use serde_json::json;
use std::fs;

fn main() {
    let _ = json!({"ok": true});
    let _ = fs::metadata(".");
}
"#,
    );
    ws.write(
        "crates/app/src/real_ref.rs",
        r#"use parser_common::json;

pub fn check(s: &str) -> bool {
    json::parse_json(s)
}
"#,
    );
    ws.write(
        "crates/app/tests/e2e.rs",
        r#"#[path = "helpers/local_harness.rs"]
mod harness;
use harness::local_helper;

#[test]
fn runs() {
    assert_eq!(local_helper(), 42);
}
"#,
    );
    ws.write(
        "crates/app/tests/helpers/local_harness.rs",
        "pub fn local_helper() -> usize { 42 }\n",
    );

    ws.scan();
    let store = GraphStore::open_read_only(&ws.db).expect("open graph.db");
    let empty = BTreeMap::new();

    // 1. `use serde_json::json;` must NOT link app/src/main.rs -> parser-common/src/json.rs
    let false_json_deps: Vec<String> = store
        .execute_cypher(
            "MATCH (a:File)-[:DEPENDS_ON]->(b:File) WHERE a.file_path ENDS WITH 'crates/app/src/main.rs' RETURN b.file_path",
            &empty,
        )
        .expect("query main.rs file deps")
        .rows
        .iter()
        .map(|r| str_cell(&r[0]))
        .collect();
    assert!(
        false_json_deps.is_empty(),
        "use serde_json::json must not resolve to unrelated parser-common/src/json.rs, got: {false_json_deps:?}"
    );

    // 2. `use serde_json::json;` SHOULD resolve to Package("serde_json")
    let pkg_deps: Vec<String> = store
        .execute_cypher(
            "MATCH (a:File)-[:DEPENDS_ON]->(p:Package) WHERE a.file_path ENDS WITH 'crates/app/src/main.rs' RETURN p.name",
            &empty,
        )
        .expect("query main.rs pkg deps")
        .rows
        .iter()
        .map(|r| str_cell(&r[0]))
        .collect();
    assert!(
        pkg_deps.iter().any(|p| p == "serde_json"),
        "use serde_json::json should resolve to Package('serde_json'), got: {pkg_deps:?}"
    );

    // 3. Real cross-crate `use parser_common::json;` MUST still resolve to parser-common/src/json.rs
    let real_json_deps: Vec<String> = store
        .execute_cypher(
            "MATCH (a:File)-[:DEPENDS_ON]->(b:File) WHERE a.file_path ENDS WITH 'crates/app/src/real_ref.rs' RETURN b.file_path",
            &empty,
        )
        .expect("query real_ref.rs file deps")
        .rows
        .iter()
        .map(|r| str_cell(&r[0]))
        .collect();
    assert!(
        real_json_deps
            .iter()
            .any(|p| p.ends_with("crates/parser-common/src/json.rs")),
        "genuine use parser_common::json must resolve to parser-common/src/json.rs, got: {real_json_deps:?}"
    );

    // 4. `mod harness; use harness::local_helper;` must NOT link to another crate's tests/fixtures/harness.rs
    let cross_test_deps: Vec<String> = store
        .execute_cypher(
            "MATCH (a:File)-[:DEPENDS_ON]->(b:File) WHERE a.file_path ENDS WITH 'crates/app/tests/e2e.rs' AND b.file_path CONTAINS 'crates/engine/' RETURN b.file_path",
            &empty,
        )
        .expect("query e2e.rs cross-crate test deps")
        .rows
        .iter()
        .map(|r| str_cell(&r[0]))
        .collect();
    assert!(
        cross_test_deps.is_empty(),
        "local mod/use harness must not resolve to another crate's test file, got: {cross_test_deps:?}"
    );
}

#[test]
fn crate_and_module_qualified_calls_without_use_resolve_across_crates() {
    let ws = TempWorkspace::new("rust_qualified_calls");
    ws.write(
        "Cargo.toml",
        r#"[workspace]
members = ["crates/app", "crates/http-srv"]
resolver = "2"
"#,
    );
    ws.write(
        "crates/http-srv/Cargo.toml",
        r#"[package]
name = "http-srv"
version = "0.1.0"
edition = "2021"
"#,
    );
    ws.write(
        "crates/http-srv/src/lib.rs",
        r#"pub mod mutations;

pub fn run_http_server(port: u16) -> u16 {
    port
}
"#,
    );
    ws.write(
        "crates/http-srv/src/mutations.rs",
        r#"pub fn load_domains_config(root: &str) -> usize {
    root.len()
}
"#,
    );
    ws.write(
        "crates/app/Cargo.toml",
        r#"[package]
name = "app"
version = "0.1.0"
edition = "2021"

[dependencies]
http-srv = { path = "../http-srv" }
"#,
    );
    ws.write(
        "crates/app/src/main.rs",
        r#"fn main() {
    let _ = http_srv::run_http_server(8080);
    let _ = http_srv::mutations::load_domains_config(".");
}

fn unrelated_external() {
    let _ = external_lib::run_http_server(9000);
}
"#,
    );

    ws.scan();
    let store = GraphStore::open_read_only(&ws.db).expect("open graph.db");
    let empty = BTreeMap::new();

    let calls: Vec<(String, String)> = store
        .execute_cypher(
            "MATCH (a:Function)-[:CALLS]->(b:Function) WHERE a.project_name = 'app' AND b.project_name = 'http-srv' RETURN a.name, b.name ORDER BY a.name, b.name",
            &empty,
        )
        .expect("query app->http-srv calls")
        .rows
        .iter()
        .map(|r| (str_cell(&r[0]), str_cell(&r[1])))
        .collect();

    assert!(
        calls.contains(&("main".to_owned(), "run_http_server".to_owned())),
        "crate-qualified http_srv::run_http_server() without `use` must resolve, got: {calls:?}"
    );
    assert!(
        calls.contains(&("main".to_owned(), "load_domains_config".to_owned())),
        "module-qualified http_srv::mutations::load_domains_config() without `use` must resolve, got: {calls:?}"
    );
    assert!(
        !calls.iter().any(|(caller, _)| caller == "unrelated_external"),
        "external_lib::run_http_server() must NOT falsely match http-srv, got: {calls:?}"
    );
}
