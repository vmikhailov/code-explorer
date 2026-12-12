//! Tier-5 configuration mapping (`appsettings.json`, `.env`, `docker-compose.yml`),
//! pluggable Spring/Kafka/Helm configuration parsing, and Git repository discovery tests
//! ported from:
//! - `ConfigurationMappingTests.cs` (3)
//! - `PluggableConfigurationParserTests.cs` (6)
//! - `GitSettingsTests.cs` (3)

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::LazyLock;

use ce_indexing::{IndexOptions, IndexerV2, SemanticsRegistry};
use ce_parser_common::CommonPlatform;
use ce_parser_dotnet::DotnetPlatform;
use ce_parser_infra::InfraPlatform;
use ce_parser_js::JsPlatform;
use ce_parser_jvm::JvmPlatform;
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
            "ce2_t5_cfg_git_{tag}_{}_{}",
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

fn query_rows(store: &GraphStore, cypher: &str) -> Vec<Vec<serde_json::Value>> {
    let empty = BTreeMap::new();
    store
        .execute_cypher(cypher, &empty)
        .unwrap_or_else(|e| panic!("cypher failed: {cypher}: {e}"))
        .rows
}

// ============================================================================
// ConfigurationMappingTests (1..3)
// ============================================================================

#[test]
fn test_appsettings_json_extracts_databases_and_cloud_services() {
    let ws = TempWorkspace::new("appsettings");
    ws.write(
        "Backend/Backend.csproj",
        r#"<Project Sdk="Microsoft.NET.Sdk"><PropertyGroup><TargetFramework>net8.0</TargetFramework></PropertyGroup></Project>"#,
    );
    ws.write(
        "Backend/appsettings.json",
        r#"{
          "ConnectionStrings": {
            "DefaultConnection": "Host=localhost;Port=5432;Database=orders_db;Username=postgres;Password=secret;",
            "Redis": "redis://localhost:6379",
            "RabbitMQ": "amqp://guest:guest@localhost:5672"
          },
          "Stripe": {
            "ApiKey": "sk_test_12345"
          },
          "Auth0": {
            "Domain": "mycompany.auth0.com"
          }
        }"#,
    );

    let store = ws.scan();

    let dbs = query_strings(&store, "MATCH (d:Database) RETURN d.name");
    assert!(
        dbs.iter().any(|d| d.contains("orders_db") || d.contains("DefaultConnection") || d.eq_ignore_ascii_case("PostgreSQL")),
        "Postgres DefaultConnection / orders_db should be extracted: {dbs:?}"
    );
    assert!(
        dbs.iter().any(|d| d.to_ascii_lowercase().contains("redis")),
        "Redis database should be extracted: {dbs:?}"
    );

    let topics = query_strings(&store, "MATCH (t:Topic) RETURN t.name");
    assert!(
        !topics.is_empty(),
        "RabbitMQ topic/broker should be extracted from ConnectionStrings"
    );

    let exts = query_strings(&store, "MATCH (e:ExternalService) RETURN e.name");
    assert!(exts.iter().any(|e| e == "Stripe"), "Stripe ExternalService missing: {exts:?}");
    assert!(exts.iter().any(|e| e == "Auth0"), "Auth0 ExternalService missing: {exts:?}");

    let clouds = query_strings(&store, "MATCH (c:CloudService) RETURN c.name");
    assert!(clouds.iter().any(|c| c == "Stripe"), "Stripe CloudService missing: {clouds:?}");
    assert!(clouds.iter().any(|c| c == "Auth0"), "Auth0 CloudService missing: {clouds:?}");

    let hosted = query_rows(&store, "MATCH (:ExternalService)-[:HOSTED_IN]->(:CloudService) RETURN count(*)");
    assert!(
        hosted[0][0].as_i64().unwrap_or(0) >= 2,
        "HOSTED_IN edges should link Stripe and Auth0 to CloudService"
    );

    let declared = query_rows(
        &store,
        "MATCH ()-[:DECLARED_IN]->(f:File) WHERE toLower(f.name) = 'appsettings.json' RETURN count(*)",
    );
    assert!(
        declared[0][0].as_i64().unwrap_or(0) >= 4,
        "DECLARED_IN edges should link configured services to appsettings.json"
    );
}

#[test]
fn test_docker_compose_does_not_extract_false_infrastructure_services() {
    let ws = TempWorkspace::new("docker_compose");
    ws.write(
        "docker-compose.yml",
        r#"
version: '3.8'
services:
  postgres:
    image: postgres:15-alpine
    environment:
      POSTGRES_DB: main_db
  redis:
    image: redis:7-alpine
  rabbitmq:
    image: rabbitmq:3-management
  kafka:
    image: confluentinc/cp-kafka:7.0.1
"#,
    );

    let store = ws.scan();
    let dbs = query_strings(&store, "MATCH (d:Database) RETURN d.name");
    assert!(
        dbs.is_empty(),
        "docker-compose.yml must not generate false Database nodes: {dbs:?}"
    );
    let topics = query_strings(&store, "MATCH (t:Topic) RETURN t.name");
    assert!(
        topics.is_empty(),
        "docker-compose.yml must not generate false Topic nodes: {topics:?}"
    );
}

#[test]
fn test_dotenv_extracts_services() {
    let ws = TempWorkspace::new("dotenv_services");
    ws.write(
        ".env",
        "DATABASE_URL=postgres://user:password@localhost:5432/my_app_db\nREDIS_URL=redis://localhost:6379\nSTRIPE_SECRET_KEY=sk_live_dummykey\n",
    );

    let store = ws.scan();
    let dbs = query_strings(&store, "MATCH (d:Database) RETURN d.name");
    assert!(
        dbs.iter().any(|d| d.contains("my_app_db") || d.to_ascii_lowercase().contains("postgres")),
        "Postgres DATABASE_URL in .env should be extracted: {dbs:?}"
    );
    assert!(
        dbs.iter().any(|d| d.to_ascii_lowercase().contains("redis")),
        "REDIS_URL in .env should be extracted: {dbs:?}"
    );
    let exts = query_strings(&store, "MATCH (e:ExternalService) RETURN e.name");
    assert!(
        exts.iter().any(|e| e == "Stripe"),
        "Stripe external service from STRIPE_SECRET_KEY in .env should be extracted: {exts:?}"
    );
}

// ============================================================================
// PluggableConfigurationParserTests (4..9)
// ============================================================================

#[test]
fn spring_framework_descriptor_handles_datasource_properties() {
    let ws = TempWorkspace::new("spring_props_db");
    ws.write(
        "services/order-service/pom.xml",
        r#"<project><modelVersion>4.0.0</modelVersion><groupId>com.acme</groupId><artifactId>order-service</artifactId><version>1.0</version></project>"#,
    );
    ws.write(
        "services/order-service/src/main/resources/application.properties",
        "spring.datasource.url=jdbc:postgresql://localhost:5432/orders_db\n",
    );

    let store = ws.scan();
    let dbs = query_strings(&store, "MATCH (d:Database) RETURN d.name");
    assert!(
        dbs.iter().any(|d| d.eq_ignore_ascii_case("orders_db")),
        "spring.datasource.url should extract Database 'orders_db': {dbs:?}"
    );
}

#[test]
fn spring_framework_descriptor_handles_rabbitmq_host() {
    let ws = TempWorkspace::new("spring_rabbit");
    ws.write(
        "services/worker-service/pom.xml",
        r#"<project><modelVersion>4.0.0</modelVersion><groupId>com.acme</groupId><artifactId>worker-service</artifactId><version>1.0</version></project>"#,
    );
    ws.write(
        "services/worker-service/src/main/resources/application.properties",
        "spring.rabbitmq.host=rabbitmq.internal\n",
    );

    let store = ws.scan();
    let topics = query_strings(&store, "MATCH (t:Topic) RETURN t.name");
    let exts = query_strings(&store, "MATCH (e:ExternalService) RETURN e.target");
    assert!(
        !topics.is_empty() || exts.iter().any(|e| e.contains("rabbitmq.internal")),
        "spring.rabbitmq.host must extract messaging broker/topic: topics={topics:?}, exts={exts:?}"
    );
}

#[test]
fn spring_framework_descriptor_handles_yaml_datasource_url() {
    let ws = TempWorkspace::new("spring_yaml_db");
    ws.write(
        "services/inventory/pom.xml",
        r#"<project><modelVersion>4.0.0</modelVersion><groupId>com.acme</groupId><artifactId>inventory</artifactId><version>1.0</version></project>"#,
    );
    ws.write(
        "services/inventory/src/main/resources/application.yml",
        "spring:\n  datasource:\n    url: jdbc:mysql://localhost:3306/inventory_db\n",
    );

    let store = ws.scan();
    let dbs = query_strings(&store, "MATCH (d:Database) RETURN d.name");
    assert!(
        dbs.iter().any(|d| d.eq_ignore_ascii_case("inventory_db")),
        "application.yml datasource url should extract 'inventory_db': {dbs:?}"
    );
}

#[test]
fn message_broker_descriptor_rejects_client_serializers_and_infra_keys() {
    let ws = TempWorkspace::new("kafka_reject_infra");
    ws.write(
        "services/order-service/pom.xml",
        r#"<project><modelVersion>4.0.0</modelVersion><groupId>com.acme</groupId><artifactId>order-service</artifactId><version>1.0</version></project>"#,
    );
    ws.write(
        "services/order-service/src/main/resources/application.yml",
        "spring:\n  kafka:\n    bootstrap-servers: broker:9092\n    producer:\n      key-serializer: org.apache.kafka.common.serialization.LongSerializer\n",
    );

    let store = ws.scan();
    let topics = query_strings(&store, "MATCH (t:Topic) RETURN t.name");
    assert!(
        topics.is_empty(),
        "key-serializer and bootstrap-servers must NOT create Topic nodes: {topics:?}"
    );
}

#[test]
fn message_broker_descriptor_extracts_valid_topic_names() {
    let ws = TempWorkspace::new("kafka_valid_topic");
    ws.write(
        "services/order-service/pom.xml",
        r#"<project><modelVersion>4.0.0</modelVersion><groupId>com.acme</groupId><artifactId>order-service</artifactId><version>1.0</version></project>"#,
    );
    ws.write(
        "services/order-service/src/main/resources/application.yml",
        "spring:\n  kafka:\n    template:\n      default-topic: orders\n",
    );

    let store = ws.scan();
    let topics = query_strings(&store, "MATCH (t:Topic) RETURN t.name");
    assert!(
        topics.iter().any(|t| t == "orders"),
        "spring.kafka.template.default-topic must extract Topic 'orders': {topics:?}"
    );
}

#[test]
fn database_descriptor_ignores_podman_compose_and_helm_template_db_expressions() {
    let ws = TempWorkspace::new("helm_podman_ignore");
    ws.write(
        "packages/twenty-docker/podman/podman-compose.yml",
        "version: '3'\nservices:\n  server:\n    environment:\n      PG_DATABASE_URL: postgresql://twenty:pass@twenty-db:5432/twenty\n",
    );
    ws.write(
        "packages/twenty-docker/helm/twenty/templates/secret-db-url.yaml",
        "stringData:\n  url: '{{ printf \"postgres://%s@%s-db/%s\" .Values.db.internal.database }}'\n",
    );

    let store = ws.scan();
    let dbs = query_strings(&store, "MATCH (d:Database) RETURN d.name");
    assert!(
        dbs.is_empty(),
        "podman-compose and Helm templates must not emit false Database nodes: {dbs:?}"
    );
}

// ============================================================================
// GitSettingsTests (10..12)
// ============================================================================

#[test]
fn test_subdirectory_git_repositories_are_discovered_and_parsed() {
    let ws = TempWorkspace::new("git_subrepos");
    ws.write("Backend/.git/HEAD", "ref: refs/heads/feature/super-api\n");
    ws.write(
        "Backend/.git/config",
        "[remote \"origin\"]\n\turl = https://example.com/backend.git\n",
    );
    ws.write("Client/.git/HEAD", "ref: refs/heads/release/v2\n");
    ws.write(
        "Client/.git/config",
        "[remote \"origin\"]\n\turl = https://example.com/client.git\n",
    );
    ws.write("Backend/app.ts", "export const b = 1;");
    ws.write("Client/app.ts", "export const c = 1;");

    let store = ws.scan();
    let rows = query_rows(
        &store,
        "MATCH (g:GitSettings) RETURN g.path, g.branch, g.remote_url ORDER BY g.path",
    );
    assert!(
        rows.iter().any(|r| {
            str_cell(&r[0]) == "Backend"
                && str_cell(&r[1]) == "feature/super-api"
                && str_cell(&r[2]) == "https://example.com/backend.git"
        }),
        "expected Backend GitSettings, got: {rows:?}"
    );
    assert!(
        rows.iter().any(|r| {
            str_cell(&r[0]) == "Client"
                && str_cell(&r[1]) == "release/v2"
                && str_cell(&r[2]) == "https://example.com/client.git"
        }),
        "expected Client GitSettings, got: {rows:?}"
    );
}

#[test]
fn test_find_git_settings_for_path_resolves_closest_repository() {
    let ws = TempWorkspace::new("git_closest");
    ws.write("Backend/.git/HEAD", "ref: refs/heads/dev\n");
    ws.write(
        "Backend/.git/config",
        "[remote \"origin\"]\n\turl = https://gitlab.com/corp/backend.git\n",
    );
    ws.write("Client/.git/HEAD", "ref: refs/heads/main\n");
    ws.write(
        "Client/.git/config",
        "[remote \"origin\"]\n\turl = https://gitlab.com/corp/client.git\n",
    );
    ws.write(
        "Backend/Services/OrderService/OrderService.csproj",
        r#"<Project Sdk="Microsoft.NET.Sdk"></Project>"#,
    );
    ws.write("Backend/Services/OrderService/Order.cs", "public class Order {}");
    ws.write("Client/src/components/package.json", r#"{"name": "ui-comp"}"#);
    ws.write("Client/src/components/Btn.ts", "export const Btn = 1;");

    let store = ws.scan();
    let rows = query_rows(
        &store,
        "MATCH (p:Project)-[:USES_GIT]->(g:GitSettings) RETURN p.name, g.branch, g.remote_url ORDER BY p.name",
    );
    assert!(
        rows.iter().any(|r| {
            str_cell(&r[0]) == "OrderService"
                && str_cell(&r[1]) == "dev"
                && str_cell(&r[2]) == "https://gitlab.com/corp/backend.git"
        }),
        "OrderService must link to closest Backend GitSettings: {rows:?}"
    );
    assert!(
        rows.iter().any(|r| {
            str_cell(&r[0]) == "ui-comp"
                && str_cell(&r[1]) == "main"
                && str_cell(&r[2]) == "https://gitlab.com/corp/client.git"
        }),
        "ui-comp must link to closest Client GitSettings: {rows:?}"
    );
}

#[test]
fn test_layer1_populates_subrepo_git_settings_and_project_uses_git_edge() {
    let ws = TempWorkspace::new("git_l1_uses_git");
    ws.write("Backend/.git/HEAD", "ref: refs/heads/release/1.0\n");
    ws.write(
        "Backend/.git/config",
        "[remote \"origin\"]\n\turl = https://git.company.com/backend.git\n",
    );
    ws.write(
        "Backend/Services/CoreApi/CoreApi.csproj",
        r#"<Project Sdk="Microsoft.NET.Sdk"></Project>"#,
    );
    ws.write("Backend/Services/CoreApi/Api.cs", "public class Api {}");

    let store = ws.scan();
    let rows = query_rows(
        &store,
        "MATCH (p:Project {name: 'CoreApi'})-[:USES_GIT]->(g:GitSettings) RETURN g.branch, g.remote_url, g.path",
    );
    assert_eq!(rows.len(), 1, "expected 1 USES_GIT edge from CoreApi: {rows:?}");
    assert_eq!(str_cell(&rows[0][0]), "release/1.0");
    assert_eq!(str_cell(&rows[0][1]), "https://git.company.com/backend.git");
    assert_eq!(str_cell(&rows[0][2]), "Backend");
}
