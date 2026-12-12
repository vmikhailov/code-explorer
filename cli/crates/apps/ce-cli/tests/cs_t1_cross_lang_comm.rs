//! Port of `CrossLanguageCommunicationDetectionTests.cs` (8 behavioral tests).
//!
//! Tests cross-language HTTP client / ORM / DDL communication extraction across
//! TypeScript, C#, Go, Python, Java, and SQL, plus ArchitectureView categorization
//! and transitive database / service-call lifting.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, LazyLock};

use ce_http_server::routes::ServerContext;
use ce_http_server::topology::{build_base_architecture_topology, build_service_flow_json};
use ce_indexing::{IndexOptions, IndexerV2, SemanticsRegistry};
use ce_ontology::{NodeKind, RelationshipKind};
use ce_parser_common::CommonPlatform;
use ce_parser_dotnet::DotnetPlatform;
use ce_parser_go::GoPlatform;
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
    parsers.register_platform(&GoPlatform);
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
            "ce2_t1_clc_{tag}_{}_{}",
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

#[test]
fn test_typescript_communication_detection_http_and_orm() {
    let ws = TempWorkspace::new("ts_comm");
    ws.write(
        "package.json",
        r#"{"name": "order-svc", "dependencies": {"axios": "^1.6.0", "typeorm": "^0.3.0"}}"#,
    );
    ws.write(
        "userClient.ts",
        r#"
import axios from 'axios';
export async function fetchUser(userId: string) {
    const res = await axios.get(`http://user-service/api/v1/users/${userId}`);
    return res.data;
}
"#,
    );
    ws.write(
        "order.entity.ts",
        r#"
import { Entity, PrimaryGeneratedColumn, Column } from 'typeorm';
@Entity('orders')
export class Order {
    @PrimaryGeneratedColumn()
    id: number;
    @Column()
    status: string;
}
"#,
    );
    let store = ws.scan();

    let ext_names = query_strings(&store, "MATCH (e:ExternalService) RETURN e.name");
    assert!(
        ext_names.iter().any(|n| n.contains("user-service")),
        "TypeScript should detect ExternalService for user-service from axios.get, got: {ext_names:?}"
    );

    let uses_db = query_strings(
        &store,
        "MATCH (p:Project)-[:USES_DB]->(d:Database) RETURN d.name",
    );
    assert!(
        !uses_db.is_empty(),
        "TypeScript TypeORM should produce USES_DB relationship"
    );
}

#[test]
fn test_csharp_communication_detection_http_and_efcore() {
    let ws = TempWorkspace::new("cs_comm");
    ws.write(
        "UserSvc.csproj",
        r#"<Project Sdk="Microsoft.NET.Sdk"><ItemGroup><PackageReference Include="Microsoft.EntityFrameworkCore" Version="8.0.0" /></ItemGroup></Project>"#,
    );
    ws.write(
        "PaymentClient.cs",
        r#"
using System.Net.Http;
using System.Threading.Tasks;

public class PaymentClient
{
    private readonly HttpClient _http;
    public PaymentClient(HttpClient http) => _http = http;

    public async Task PayAsync(string id)
    {
        await _http.PostAsync($"http://payment-service/api/v1/payments/{id}", null);
    }
}
"#,
    );
    ws.write(
        "AppDbContext.cs",
        r#"
using Microsoft.EntityFrameworkCore;

public class AppDbContext : DbContext
{
    public DbSet<User> Users { get; set; }
}
public class User { public int Id { get; set; } }
"#,
    );
    let store = ws.scan();

    let ext_names = query_strings(&store, "MATCH (e:ExternalService) RETURN e.name");
    assert!(
        ext_names.iter().any(|n| n.contains("payment-service")),
        "C# should detect ExternalService for payment-service from HttpClient.PostAsync, got: {ext_names:?}"
    );

    let uses_db = query_strings(
        &store,
        "MATCH (p:Project)-[:USES_DB]->(d:Database) RETURN d.name",
    );
    assert!(
        !uses_db.is_empty(),
        "C# EF Core should produce USES_DB relationship"
    );
}

#[test]
fn test_go_communication_detection_http_and_gorm() {
    let ws = TempWorkspace::new("go_comm");
    ws.write("go.mod", "module profile-client\n\ngo 1.22\n");
    ws.write(
        "profile.go",
        r#"
package main
import "net/http"

func GetProfile(id string) (*http.Response, error) {
    return http.Get("http://profile-service/api/v1/profiles/" + id)
}

func SetupRoutes() {
    http.HandleFunc("/api/v1/orders", nil)
}
"#,
    );
    let store = ws.scan();

    let ext_names = query_strings(&store, "MATCH (e:ExternalService) RETURN e.name");
    assert!(
        ext_names.iter().any(|n| n.contains("profile-service")),
        "Go should detect ExternalService for profile-service from http.Get, got: {ext_names:?}"
    );

    let routes = query_strings(&store, "MATCH (ep:Endpoint) RETURN ep.route");
    assert!(
        routes.iter().any(|r| r.contains("/api/v1/orders")),
        "Go should detect Endpoint for http.HandleFunc, got: {routes:?}"
    );
}

#[test]
fn test_python_communication_detection_http_and_sqlalchemy() {
    let ws = TempWorkspace::new("py_comm");
    ws.write(
        "pyproject.toml",
        "[project]\nname = \"catalog-svc\"\nversion = \"0.1.0\"\n",
    );
    ws.write(
        "inventory.py",
        r#"
import requests

def fetch_inventory(item_id):
    return requests.get(f"http://inventory-service/api/v1/items/{item_id}").json()
"#,
    );
    ws.write(
        "models.py",
        r#"
from sqlalchemy import create_engine, Column, Integer, String
from sqlalchemy.ext.declarative import declarative_base

Base = declarative_base()

class Product(Base):
    __tablename__ = 'products'
    id = Column(Integer, primary_key=True)
    name = Column(String)
"#,
    );
    let store = ws.scan();

    let ext_names = query_strings(&store, "MATCH (e:ExternalService) RETURN e.name");
    assert!(
        ext_names.iter().any(|n| n.contains("inventory-service")),
        "Python should detect ExternalService for inventory-service from requests.get, got: {ext_names:?}"
    );

    let uses_db = query_strings(
        &store,
        "MATCH (p:Project)-[:USES_DB]->(d:Database) RETURN d.name",
    );
    assert!(
        !uses_db.is_empty(),
        "Python SQLAlchemy should produce USES_DB relationship"
    );
}

#[test]
fn test_java_communication_detection_http_and_jpa() {
    let ws = TempWorkspace::new("java_comm");
    ws.write("pom.xml", "<project><artifactId>customer-svc</artifactId></project>");
    ws.write(
        "NotificationClient.java",
        r#"
package com.example.client;
import org.springframework.web.client.RestTemplate;

public class NotificationClient {
    private RestTemplate restTemplate = new RestTemplate();

    public void sendAlert(String alertId) {
        restTemplate.postForObject("http://alert-service/api/v1/alerts/" + alertId, null, String.class);
    }
}
"#,
    );
    ws.write(
        "Customer.java",
        r#"
package com.example.model;
import jakarta.persistence.Entity;
import jakarta.persistence.Id;
import jakarta.persistence.Table;

@Entity
@Table(name = "customers")
public class Customer {
    @Id
    private Long id;
}
"#,
    );
    let store = ws.scan();

    let ext_names = query_strings(&store, "MATCH (e:ExternalService) RETURN e.name");
    assert!(
        ext_names.iter().any(|n| n.contains("alert-service")),
        "Java should detect ExternalService for alert-service from RestTemplate call, got: {ext_names:?}"
    );

    let uses_db = query_strings(
        &store,
        "MATCH (p:Project)-[:USES_DB]->(d:Database) RETURN d.name",
    );
    assert!(
        !uses_db.is_empty(),
        "Java JPA should produce USES_DB relationship"
    );
}

#[test]
fn test_sql_table_declaration_and_resolution() {
    let ws = TempWorkspace::new("sql_comm");
    ws.write(
        "schema.sql",
        r#"
CREATE TABLE dbo.orders (
    order_id INT PRIMARY KEY,
    customer_id INT NOT NULL,
    total DECIMAL(10,2)
);

CREATE PROCEDURE dbo.sp_get_orders
AS
BEGIN
    SELECT order_id, total FROM dbo.orders;
END;
"#,
    );
    let store = ws.scan();

    let tables = query_strings(&store, "MATCH (t:Table) RETURN t.name");
    assert!(
        tables.iter().any(|t| t.contains("orders")),
        "SQL should detect Table from CREATE TABLE, got: {tables:?}"
    );
}

#[test]
fn test_architecture_view_categorizes_all_communication_types_accurately() {
    let ws = TempWorkspace::new("arch_cat");
    let store = GraphStore::open(&ws.db).expect("open writable store");
    let proj_k = NodeKind::Project.id();
    let db_k = NodeKind::Database.id();
    let ext_k = NodeKind::ExternalService.id();
    let dep_k = RelationshipKind::DependsOn.id();
    let uses_db_k = RelationshipKind::UsesDb.id();
    let trig_k = RelationshipKind::Triggers.id();

    store
        .seed_test_sql(&format!(
            "INSERT INTO nodes (nid, id, kind, name, path, file_path, properties) VALUES
              (1, 'proj:gateway', {proj_k}, 'GatewayService', '/src/gateway', '/src/gateway', jsonb('{{\"project_type\":\"typescript\",\"role\":\"Service\",\"is_library\":\"false\"}}')),
              (2, 'proj:auth', {proj_k}, 'AuthService', '/src/auth', '/src/auth', jsonb('{{\"project_type\":\"csharp\",\"role\":\"Service\",\"is_library\":\"false\"}}')),
              (3, 'proj:order', {proj_k}, 'OrderService', '/src/order', '/src/order', jsonb('{{\"project_type\":\"go\",\"role\":\"Service\",\"is_library\":\"false\"}}')),
              (4, 'proj:common_lib', {proj_k}, 'CommonLib', '/src/libs/common', '/src/libs/common', jsonb('{{\"project_type\":\"library\",\"role\":\"Library\",\"is_library\":\"true\"}}')),
              (5, 'proj:gatewaydb:typeorm', {db_k}, 'Database', '', '', jsonb('{{\"db_type\":\"relational\"}}')),
              (6, 'proj:authdb:typeorm', {db_k}, 'Database', '', '', jsonb('{{\"db_type\":\"relational\"}}')),
              (7, 'db:redis_cache', {db_k}, 'Redis', '', '', jsonb('{{\"db_type\":\"keyvalue\"}}')),
              (8, 'svc:kafka', {ext_k}, 'KafkaCluster', '', '', jsonb('{{\"service_type\":\"MessageBroker\"}}'));
             INSERT INTO edges (from_id, to_id, kind, properties) VALUES
              (1, 2, {dep_k}, jsonb('{{\"dependency_type\":\"service_call\"}}')),
              (1, 3, {dep_k}, jsonb('{{\"dependency_type\":\"service_call\"}}')),
              (2, 4, {dep_k}, jsonb('{{\"dependency_type\":\"library\"}}')),
              (1, 5, {uses_db_k}, jsonb('{{}}')),
              (2, 6, {uses_db_k}, jsonb('{{}}')),
              (1, 7, {uses_db_k}, jsonb('{{}}')),
              (3, 8, {trig_k}, jsonb('{{}}'));"
        ))
        .expect("seed arch nodes/edges");

    let graph = build_base_architecture_topology(&store, &ws.root, true, true, false)
        .expect("build_base_architecture_topology");

    let db_nodes: Vec<_> = graph
        .nodes
        .iter()
        .filter(|n| n.name.eq_ignore_ascii_case("Database"))
        .collect();
    assert_eq!(
        db_nodes.len(),
        1,
        "duplicate database nodes MUST be collapsed into 1 canonical node"
    );
    let canonical_db = db_nodes[0];
    assert_eq!(canonical_db.id, "ws:db:relational:database");

    assert!(
        graph.nodes.iter().any(|n| n.id == "db:redis_cache"),
        "standalone Redis database node must be preserved"
    );

    let svc_edge = graph
        .edges
        .iter()
        .find(|e| e.source == "proj:gateway" && e.target == "proj:auth")
        .expect("Gateway -> Auth edge");
    assert_eq!(
        svc_edge.props.get("dependency_type").map(String::as_str),
        Some("service_call")
    );

    let lib_edge = graph
        .edges
        .iter()
        .find(|e| e.source == "proj:auth" && e.target == "proj:common_lib")
        .expect("Auth -> CommonLib edge");
    assert_eq!(
        lib_edge.props.get("dependency_type").map(String::as_str),
        Some("library")
    );

    let gw_db = graph
        .edges
        .iter()
        .find(|e| e.source == "proj:gateway" && e.target == canonical_db.id)
        .expect("Gateway -> canonical Database edge");
    assert_eq!(
        gw_db.props.get("dependency_type").map(String::as_str),
        Some("database")
    );

    let auth_db = graph
        .edges
        .iter()
        .find(|e| e.source == "proj:auth" && e.target == canonical_db.id)
        .expect("Auth -> canonical Database edge");
    assert_eq!(
        auth_db.props.get("dependency_type").map(String::as_str),
        Some("database")
    );

    let msg_edge = graph
        .edges
        .iter()
        .find(|e| e.source == "proj:order" && e.target == "svc:kafka")
        .expect("Order -> Kafka edge");
    assert_eq!(
        msg_edge.props.get("dependency_type").map(String::as_str),
        Some("messaging")
    );
}

#[test]
fn test_semantic_graph_lifting_and_database_resolution() {
    let ws = TempWorkspace::new("sem_lift");
    {
        let store = GraphStore::open(&ws.db).expect("open writable store");
        let proj_k = NodeKind::Project.id();
        let file_k = NodeKind::File.id();
        let db_k = NodeKind::Database.id();
        let dep_k = RelationshipKind::DependsOn.id();
        let uses_db_k = RelationshipKind::UsesDb.id();

        store
            .seed_test_sql(&format!(
                "INSERT INTO nodes (nid, id, kind, name, path, file_path, properties) VALUES
                  (1, 'proj:svc_order', {proj_k}, 'order-service', 'services/order-service', 'services/order-service', jsonb('{{\"project_type\":\"typescript\",\"role\":\"Service\",\"is_library\":\"false\"}}')),
                  (2, 'proj:svc_billing', {proj_k}, 'billing-service', 'services/billing-service', 'services/billing-service', jsonb('{{\"project_type\":\"csharp\",\"role\":\"Service\",\"is_library\":\"false\"}}')),
                  (3, 'proj:lib_data', {proj_k}, 'data-access-lib', 'libs/data-access', 'libs/data-access', jsonb('{{\"project_type\":\"library\",\"role\":\"Library\",\"is_library\":\"true\"}}')),
                  (4, 'proj:lib_billing_client', {proj_k}, 'billing-client', 'libs/billing-client', 'libs/billing-client', jsonb('{{\"project_type\":\"library\",\"role\":\"Library\",\"is_library\":\"true\"}}')),
                  (5, 'workspace:file:services/order-service/src/entities/order.entity.ts', {file_k}, 'order.entity.ts', 'services/order-service/src/entities/order.entity.ts', 'services/order-service/src/entities/order.entity.ts', jsonb('{{}}')),
                  (6, 'db:postgres', {db_k}, 'PostgreSQL', '', '', jsonb('{{\"db_type\":\"relational\"}}')),
                  (7, 'workspace:project:data-access-lib:db:mysql', {db_k}, 'MySQL', '', '', jsonb('{{\"db_type\":\"relational\"}}'));
                 INSERT INTO edges (from_id, to_id, kind, properties) VALUES
                  (5, 6, {uses_db_k}, jsonb('{{}}')),
                  (3, 7, {uses_db_k}, jsonb('{{}}')),
                  (1, 3, {dep_k}, jsonb('{{\"dependency_type\":\"library\"}}')),
                  (1, 4, {dep_k}, jsonb('{{\"dependency_type\":\"library\"}}')),
                  (4, 2, {dep_k}, jsonb('{{\"dependency_type\":\"service_call\"}}'));"
            ))
            .expect("seed semantic lifting graph");
    }

    let store = GraphStore::open_read_only(&ws.db).expect("open read-only store");
    let graph = build_base_architecture_topology(&store, &ws.root, true, true, false)
        .expect("build_base_architecture_topology");

    let order_node = graph
        .nodes
        .iter()
        .find(|n| n.id == "proj:svc_order")
        .expect("order node");
    assert_eq!(order_node.props.get("entity_type").map(String::as_str), Some("service"));
    assert_eq!(order_node.props.get("is_semantic_entity").map(String::as_str), Some("true"));
    assert_eq!(order_node.props.get("is_library").map(String::as_str), Some("false"));

    let data_lib = graph
        .nodes
        .iter()
        .find(|n| n.id == "proj:lib_data")
        .expect("data-access-lib node");
    assert_eq!(data_lib.props.get("entity_type").map(String::as_str), Some("library"));
    assert_eq!(data_lib.props.get("is_semantic_entity").map(String::as_str), Some("false"));
    assert_eq!(data_lib.props.get("is_library").map(String::as_str), Some("true"));

    let pg_node = graph
        .nodes
        .iter()
        .find(|n| n.name.eq_ignore_ascii_case("PostgreSQL"))
        .expect("PostgreSQL node");
    assert_eq!(pg_node.props.get("entity_type").map(String::as_str), Some("database"));
    assert_eq!(pg_node.props.get("is_semantic_entity").map(String::as_str), Some("true"));

    let order_to_pg = graph
        .edges
        .iter()
        .find(|e| e.source == "proj:svc_order" && e.target == pg_node.id && e.kind == "USES_DB")
        .expect("file-level DB usage must resolve to owning order-service");
    assert_eq!(order_to_pg.props.get("is_semantic").map(String::as_str), Some("true"));

    let mysql_node = graph
        .nodes
        .iter()
        .find(|n| n.name.eq_ignore_ascii_case("MySQL"))
        .expect("MySQL node");
    let order_to_mysql = graph
        .edges
        .iter()
        .find(|e| e.source == "proj:svc_order" && e.target == mysql_node.id && e.kind == "USES_DB")
        .expect("transitive DB access via data-access-lib must be lifted to order-service");
    assert_eq!(order_to_mysql.props.get("semantic_lifted").map(String::as_str), Some("true"));
    assert_eq!(order_to_mysql.props.get("via_library").map(String::as_str), Some("data-access-lib"));
    assert_eq!(order_to_mysql.props.get("is_semantic").map(String::as_str), Some("true"));

    let order_to_billing = graph
        .edges
        .iter()
        .find(|e| e.source == "proj:svc_order" && e.target == "proj:svc_billing" && e.kind == "SERVICE_CALL")
        .expect("transitive service call via billing-client must be lifted to order-service -> billing-service");
    assert_eq!(order_to_billing.props.get("semantic_lifted").map(String::as_str), Some("true"));
    assert_eq!(order_to_billing.props.get("via_library").map(String::as_str), Some("billing-client"));
    assert_eq!(order_to_billing.props.get("is_semantic").map(String::as_str), Some("true"));

    let ctx = ServerContext {
        workspace_root: ws.root.clone(),
        db_path: Some(ws.db.clone()),
        version: "test".to_owned(),
        parsers: Arc::new(ParserRegistry::new()),
    };
    let flow = build_service_flow_json(&ctx, Some("proj:svc_order"))
        .expect("build_service_flow_json");
    let flow_nodes = flow["nodes"].as_array().expect("flow nodes");
    assert!(
        flow_nodes.iter().any(|n| n["kind"] == "Database"
            && n["name"].as_str().is_some_and(|s| s.eq_ignore_ascii_case("PostgreSQL"))),
        "ServiceFlow must include resolved PostgreSQL"
    );
    assert!(
        flow_nodes.iter().any(|n| n["kind"] == "Database"
            && n["name"].as_str().is_some_and(|s| s.eq_ignore_ascii_case("MySQL"))),
        "ServiceFlow must include lifted MySQL"
    );
}
