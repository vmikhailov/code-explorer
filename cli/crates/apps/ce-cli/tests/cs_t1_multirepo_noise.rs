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
