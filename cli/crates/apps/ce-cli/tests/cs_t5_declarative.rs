//! Tier-5 declarative call-chain combinators (fluent DB/HTTP/messaging/route groups)
//! and custom YAML detector loading/validation/CLI tests ported from:
//! - `DeclarativeCallChainCombinatorTests.cs` (5)
//! - `DeclarativeYamlDetectorsTests.cs` (2)

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::process::Command;
use std::sync::LazyLock;

use ce_indexing::{IndexOptions, IndexerV2, SemanticsRegistry};
use ce_parser_common::CommonPlatform;
use ce_parser_dotnet::DotnetPlatform;
use ce_parser_go::GoPlatform;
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
    parsers.register_platform(&DotnetPlatform);
    parsers.register_platform(&JsPlatform);
    parsers.register_platform(&GoPlatform);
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
            "ce2_t5_decl_{tag}_{}_{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ));
        std::fs::create_dir_all(&base).expect("create temp ws");
        let ce_dir = base.join(".ce");
        std::fs::create_dir_all(&ce_dir).expect("create .ce dir");
        let db = ce_dir.join("graph.db");
        Self { root: base, db }
    }

    fn write(&self, rel: &str, content: &str) {
        let full = self.root.join(rel);
        if let Some(parent) = full.parent() {
            std::fs::create_dir_all(parent).expect("create parent dirs");
        }
        std::fs::write(full, content).expect("write fixture file");
    }

    fn scan(&self, clear: bool) -> GraphStore {
        let env = &*ENV;
        let mut opts = IndexOptions::new(&self.root, &self.db);
        opts.clear = clear;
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
// DeclarativeCallChainCombinatorTests (1..5)
// ============================================================================

#[test]
fn fluent_data_store_distinguishes_reads_and_writes_across_inline_and_variable_split_chains() {
    let ws = TempWorkspace::new("fluent_db");
    ws.write(
        "package.json",
        r#"{"name": "fluent-repo", "dependencies": {"knex": "^3.0.0", "mongodb": "^6.0.0"}}"#,
    );
    ws.write(
        "order.repo.ts",
        r#"
import knex from 'knex';
import { MongoClient } from 'mongodb';

export class OrderRepository {
    async processOrder(db: any, mongoDb: any, orderId: string) {
        await db.table("orders").where("id", orderId).andWhere("status", "open").timeout(500).update({ status: "paid" });
        const customer = await db.from("customers").where("active", true).orderBy("created_at").select("id", "email");
        const staleQuery = db.table("invoices").where("overdue", true);
        await staleQuery.delete();
        const auditCol = mongoDb.collection("audit_events");
        await auditCol.insertOne({ orderId });
        return customer;
    }
}
"#,
    );

    let store = ws.scan(true);
    let writes = query_strings(&store, "MATCH (:Function {name: 'processOrder'})-[:WRITES_TO]->(t:Table) RETURN t.name");
    let reads = query_strings(&store, "MATCH (:Function {name: 'processOrder'})-[:READS_FROM]->(t:Table) RETURN t.name");
    assert!(writes.iter().any(|t| t == "orders"), "expected WRITES_TO orders: {writes:?}");
    assert!(reads.iter().any(|t| t == "customers"), "expected READS_FROM customers: {reads:?}");
    assert!(writes.iter().any(|t| t == "invoices"), "expected WRITES_TO invoices: {writes:?}");
    assert!(writes.iter().any(|t| t == "audit_events"), "expected WRITES_TO audit_events: {writes:?}");
}

#[test]
fn generic_and_class_literal_targets_extract_entity_names_and_read_write_semantics() {
    let ws = TempWorkspace::new("cs_fluent_orm");
    ws.write(
        "Billing.csproj",
        r#"<Project Sdk="Microsoft.NET.Sdk">
  <PropertyGroup><TargetFramework>net8.0</TargetFramework></PropertyGroup>
  <ItemGroup>
    <PackageReference Include="NHibernate" Version="5.5.0" />
    <PackageReference Include="MassTransit" Version="8.2.0" />
    <PackageReference Include="SqlKata" Version="3.0.0" />
  </ItemGroup>
</Project>"#,
    );
    ws.write(
        "BillingService.cs",
        r#"
using System.Threading.Tasks;
using MassTransit;
using NHibernate;

public class LedgerEntry {}
public class InvoicePaidEvent {}

public class BillingService
{
    public async Task RunAsync(ISession session, dynamic queryFactory, IPublishEndpoint bus, InvoicePaidEvent evt)
    {
        var entries = await session.Query<LedgerEntry>().Where(x => x != null).ToListAsync();
        await queryFactory.Query("shipments").Where("Status", "Cancelled").DeleteAsync();
        await bus.Publish<InvoicePaidEvent>(evt);
    }
}
"#,
    );

    let store = ws.scan(true);
    let reads = query_strings(&store, "MATCH (:Function {name: 'RunAsync'})-[:READS_FROM]->(t:Table) RETURN t.name");
    let writes = query_strings(&store, "MATCH (:Function {name: 'RunAsync'})-[:WRITES_TO]->(t:Table) RETURN t.name");
    let pubs = query_strings(&store, "MATCH (:Function {name: 'RunAsync'})-[:PUBLISHES_TO]->(t:Topic) RETURN t.name");

    assert!(
        reads.iter().any(|t| t.eq_ignore_ascii_case("LedgerEntry")),
        "expected READS_FROM LedgerEntry: {reads:?}"
    );
    assert!(
        writes.iter().any(|t| t.eq_ignore_ascii_case("shipments")),
        "expected WRITES_TO shipments: {writes:?}"
    );
    assert!(
        pubs.iter().any(|t| t.contains("InvoicePaidEvent")),
        "expected PUBLISHES_TO InvoicePaidEvent: {pubs:?}"
    );
}

#[test]
fn route_groups_combines_chained_variable_and_nested_block_prefixes() {
    let ws = TempWorkspace::new("route_groups");
    ws.write("ts-routes/package.json", r#"{"name": "ts-routes", "dependencies": {"hono": "^4.0.0"}}"#);
    ws.write(
        "ts-routes/routes.ts",
        r#"
import { Hono } from 'hono';
function cancelOrder() {}
function purgeUsers() {}
export function registerRoutes() {
    const app = new Hono();
    app.route("/api/v1").route("/orders").post("/cancel", cancelOrder);
    app.group("/api/v2", (r: any) => {
        r.group("/users", (u: any) => {
            u.delete("/purge", purgeUsers);
        });
    });
}
"#,
    );

    ws.write("go-routes/go.mod", "module example.com/goroutes\n\ngo 1.22\nrequire github.com/gin-gonic/gin v1.9.1\n");
    ws.write(
        "go-routes/router.go",
        r#"
package main
import "github.com/gin-gonic/gin"

func chargeHandler(c *gin.Context) {}

func setupRouter(app *gin.Engine) {
    v1 := app.Group("/api/v1")
    billing := v1.Group("/billing")
    billing.POST("/charge", chargeHandler)
}
"#,
    );

    let store = ws.scan(true);
    let eps = query_strings(&store, "MATCH (e:Endpoint) RETURN e.name ORDER BY e.name");
    assert!(
        eps.iter().any(|e| e == "POST:/api/v1/billing/charge"),
        "expected Go Gin multi-hop variable group POST:/api/v1/billing/charge, got: {eps:?}"
    );
    assert!(
        eps.iter().any(|e| e == "POST:/api/v1/orders/cancel"),
        "expected TS chained route group POST:/api/v1/orders/cancel, got: {eps:?}"
    );
    assert!(
        eps.iter().any(|e| e == "DELETE:/api/v2/users/purge"),
        "expected TS nested callback group DELETE:/api/v2/users/purge, got: {eps:?}"
    );
}

#[test]
fn outbound_http_and_messaging_builders_extract_uri_and_topic_across_fluent_steps() {
    let ws = TempWorkspace::new("java_fluent_http_msg");
    ws.write(
        "pom.xml",
        r#"<project><modelVersion>4.0.0</modelVersion><groupId>com.example</groupId><artifactId>pay-gw</artifactId><version>1.0</version>
        <dependencies>
          <dependency><groupId>org.springframework.boot</groupId><artifactId>spring-boot-starter-webflux</artifactId></dependency>
          <dependency><groupId>org.apache.pulsar</groupId><artifactId>pulsar-client</artifactId></dependency>
          <dependency><groupId>software.amazon.awssdk</groupId><artifactId>sns</artifactId></dependency>
        </dependencies></project>"#,
    );
    ws.write(
        "src/main/java/com/example/PaymentGateway.java",
        r#"
package com.example;
import org.springframework.web.reactive.function.client.WebClient;
import org.apache.pulsar.client.api.PulsarClient;
import software.amazon.awssdk.services.sns.SnsClient;

public class PaymentGateway {
    private WebClient webClient;
    private PulsarClient pulsarClient;
    private SnsClient snsClient;

    public void chargeAndNotify(byte[] payload) {
        webClient.post()
            .uri("https://payments.internal/v1/charge")
            .header("X-Api-Key", "secret")
            .retrieve();

        pulsarClient.newMessage()
            .topic("billing.invoice.paid")
            .key("inv-1")
            .value(payload)
            .sendAsync();

        snsClient.publish(
            PublishRequest.builder()
                .topicArn("orders-dispatched")
                .message("ok")
                .build()
        );
    }
}
"#,
    );

    let store = ws.scan(true);
    let exts = query_strings(&store, "MATCH (e:ExternalService) RETURN e.target");
    assert!(
        exts.iter().any(|t| t.contains("payments.internal/v1/charge")),
        "expected WebClient fluent URI payments.internal/v1/charge, got: {exts:?}"
    );

    let topics = query_strings(&store, "MATCH (t:Topic) RETURN t.name");
    assert!(
        topics.iter().any(|t| t.contains("billing.invoice.paid")),
        "expected Pulsar fluent topic billing.invoice.paid, got: {topics:?}"
    );
    assert!(
        topics.iter().any(|t| t.contains("orders-dispatched")),
        "expected SNS builder topic orders-dispatched, got: {topics:?}"
    );
}

#[test]
fn fluent_call_chains_recall_all_10_complex_chains_end_to_end() {
    let ws = TempWorkspace::new("all_10_chains");
    ws.write(
        "package.json",
        r#"{"name": "enterprise-gateway", "dependencies": {"hono": "^4.0.0", "knex": "^3.0.0", "mongodb": "^6.0.0", "axios": "^1.0.0", "pulsar-client": "^1.0.0", "@aws-sdk/client-sns": "^3.0.0"}}"#,
    );
    ws.write(
        "gateway.ts",
        r#"
export class EnterpriseCommerceGateway {
    async registerAndExecute(app: any, db: any, webClient: any, pulsar: any, sns: any, orderId: string) {
        app.group("/api/v1").group("/orders").post("/cancel", () => {});
        const v2 = app.group("/api/v2");
        const billing = v2.group("/billing");
        billing.post("/charge", () => {});
        app.group("/api/v3", (r: any) => {
            r.group("/users", (u: any) => {
                u.delete("/purge", () => {});
            });
        });

        await db.table("orders").where("id", orderId).andWhere("status", "open").timeout(500).update({ status: "paid" });
        const customer = await db.from("customers").where("active", true).orderBy("created_at").select("id", "email");
        const staleInvoices = db.table("invoices").where("overdue", true);
        await staleInvoices.delete();
        const auditCol = db.collection("audit_events");
        await auditCol.insertOne({ orderId });

        await webClient.post().uri("https://fraud.internal/v1/score").header("X-Trace", orderId).retrieve();
        await pulsar.newMessage().topic("commerce.order.paid").key(orderId).value({ orderId }).sendAsync();
        await sns.publish({ TopicArn: "commerce-notifications", Message: "ok" });
        return customer;
    }
}
"#,
    );

    let store = ws.scan(true);
    let eps = query_strings(&store, "MATCH (e:Endpoint) RETURN e.name");
    let writes = query_strings(&store, "MATCH (:Function {name: 'registerAndExecute'})-[:WRITES_TO]->(t:Table) RETURN t.name");
    let reads = query_strings(&store, "MATCH (:Function {name: 'registerAndExecute'})-[:READS_FROM]->(t:Table) RETURN t.name");
    let exts = query_strings(&store, "MATCH (e:ExternalService) RETURN e.target");
    let topics = query_strings(&store, "MATCH (t:Topic) RETURN t.name");

    assert!(eps.iter().any(|e| e == "POST:/api/v1/orders/cancel"), "1: {eps:?}");
    assert!(eps.iter().any(|e| e == "POST:/api/v2/billing/charge"), "2: {eps:?}");
    assert!(eps.iter().any(|e| e == "DELETE:/api/v3/users/purge"), "3: {eps:?}");
    assert!(writes.iter().any(|t| t == "orders"), "4: {writes:?}");
    assert!(reads.iter().any(|t| t == "customers"), "5: {reads:?}");
    assert!(writes.iter().any(|t| t == "invoices"), "6: {writes:?}");
    assert!(writes.iter().any(|t| t == "audit_events"), "7: {writes:?}");
    assert!(exts.iter().any(|t| t.contains("fraud.internal/v1/score")), "8: {exts:?}");
    assert!(topics.iter().any(|t| t.contains("commerce.order.paid")), "9: {topics:?}");
    assert!(topics.iter().any(|t| t.contains("commerce-notifications")), "10: {topics:?}");
}

// ============================================================================
// DeclarativeYamlDetectorsTests (6..7)
// ============================================================================

#[test]
fn custom_yaml_detector_extracts_endpoints_topics_tables_and_isolates_workspaces() {
    let ws_a = TempWorkspace::new("yaml_det_a");
    let ws_b = TempWorkspace::new("yaml_det_b");

    let pom_xml = r#"<project xmlns="http://maven.apache.org/POM/4.0.0">
  <modelVersion>4.0.0</modelVersion>
  <groupId>com.acme</groupId><artifactId>order-service</artifactId><version>1.0.0</version>
  <dependencies>
    <dependency><groupId>com.acme.rpc</groupId><artifactId>acme-rpc-core</artifactId><version>2.0.0</version></dependency>
  </dependencies>
</project>"#;

    let java_src = r#"
package com.acme.app;
import com.acme.rpc.RpcService;
import com.acme.rpc.RpcPost;
import com.acme.rpc.RpcDelete;
import com.acme.rpc.OnAcmeEvent;
import com.acme.rpc.AcmeTable;
import com.acme.rpc.AcmeEventBus;

@AcmeTable(name = "acme_orders")
public class OrderRecord {
    private Long id;
}

@RpcService("/orders")
public class OrderController {
    private AcmeEventBus eventBus;

    @RpcPost("/create")
    public void createOrder() {
        eventBus.emitAcme("order.created");
    }

    @RpcDelete("/remove")
    public void removeOrder() {}

    @OnAcmeEvent("order.cancelled")
    public void onCancelled() {}
}
"#;

    ws_a.write("pom.xml", pom_xml);
    ws_a.write("src/main/java/com/acme/app/OrderController.java", java_src);
    ws_b.write("pom.xml", pom_xml);
    ws_b.write("src/main/java/com/acme/app/OrderController.java", java_src);

    let detector_yaml = r#"
schema_version: 1
id: acme-internal-rpc
name: Acme Internal RPC
languages: [java]
type: framework
library_role: web_service
supported_patterns:
  - "com.acme.rpc*"
  - "*acme-rpc-core*"

annotation_endpoints:
  - annotation_to_http_method:
      RpcPost: POST
    route_prefix_annotation_names: [RpcService]

orm_tables:
  - table_annotation_names: [AcmeTable]

messaging_brokers:
  - protocol: acme-bus
    listener_annotation_names: [OnAcmeEvent]
    publish_method_names: [emitAcme]
    publish_receiver_substrings: [EventBus, eventBus]
"#;
    ws_a.write(".ce/detectors/acme-rpc.yaml", detector_yaml);

    let store_a = ws_a.scan(true);
    let eps1 = query_strings(&store_a, "MATCH (e:Endpoint) RETURN e.name");
    assert!(eps1.iter().any(|e| e == "POST:/orders/create"), "expected POST:/orders/create: {eps1:?}");
    assert!(!eps1.iter().any(|e| e == "DELETE:/orders/remove"), "RpcDelete not yet configured");

    let tables = query_strings(&store_a, "MATCH (t:Table) RETURN t.name");
    assert!(tables.iter().any(|t| t == "acme_orders"), "expected acme_orders Table: {tables:?}");

    let topics = query_strings(&store_a, "MATCH (t:Topic) RETURN t.name");
    assert!(topics.iter().any(|t| t.ends_with("order.created")), "expected order.created Topic: {topics:?}");
    assert!(topics.iter().any(|t| t.ends_with("order.cancelled")), "expected order.cancelled Topic: {topics:?}");
    drop(store_a);

    // Edit detector to add RpcDelete: DELETE and run incremental scan
    ws_a.write(
        ".ce/detectors/acme-rpc.yaml",
        r#"
schema_version: 1
id: acme-internal-rpc
name: Acme Internal RPC
languages: [java]
type: framework
library_role: web_service
supported_patterns:
  - "com.acme.rpc*"
  - "*acme-rpc-core*"

annotation_endpoints:
  - annotation_to_http_method:
      RpcPost: POST
      RpcDelete: DELETE
    route_prefix_annotation_names: [RpcService]
"#,
    );
    let store_a2 = ws_a.scan(false);
    let eps2 = query_strings(&store_a2, "MATCH (e:Endpoint) RETURN e.name");
    assert!(eps2.iter().any(|e| e == "POST:/orders/create"), "eps2: {eps2:?}");
    assert!(eps2.iter().any(|e| e == "DELETE:/orders/remove"), "incremental detector edit should expose DELETE:/orders/remove: {eps2:?}");

    // Workspace B (no custom detectors) -> zero leakage
    let store_b = ws_b.scan(true);
    let eps_b = query_pairs(&store_b, "MATCH (e:Endpoint) RETURN e.id, e.name");
    assert!(eps_b.is_empty(), "Workspace B must have zero endpoints from Workspace A detector: {eps_b:?}");
}

#[test]
fn validation_enforces_ontology_relations_and_cli_commands() {
    let ws = TempWorkspace::new("yaml_det_val");
    ws.write(
        ".ce/detectors/bad.yaml",
        r#"
schema_version: 1
id: dubbo
name: Accidental Shadow
languages: [java]
supported_patterns: ["org.apache.dubbo*"]
annotation_sinks:
  - annotation_names: [CustomAudit]
    target_relation: INVALID_EDGE_NAME
"#,
    );

    let bin = env!("CARGO_BIN_EXE_ce");
    let val_out = Command::new(bin)
        .args(["detector", "validate", "--workspace", &ws.root.to_string_lossy()])
        .output()
        .expect("run ce detector validate");
    assert!(
        !val_out.status.success(),
        "invalid YAML detector must fail validation: stdout={} stderr={}",
        String::from_utf8_lossy(&val_out.stdout),
        String::from_utf8_lossy(&val_out.stderr)
    );

    let schema_out = Command::new(bin)
        .args(["detector", "schema"])
        .output()
        .expect("run ce detector schema");
    assert!(schema_out.status.success());
    let schema_str = String::from_utf8_lossy(&schema_out.stdout);
    assert!(
        schema_str.contains("annotation_endpoints") && schema_str.contains("class_hierarchy_sinks"),
        "detector JSON schema must include annotation_endpoints & class_hierarchy_sinks: {schema_str}"
    );

    ws.write(
        ".ce/detectors/bad.yaml",
        r#"
id: custom-audit
name: Custom Audit
languages: [java]
match_decorators: [CustomAudit]
emit_node_kind: ExternalService
emit_rel_kind: CALLS
"#,
    );
    let list_out = Command::new(bin)
        .args(["detector", "list", "--workspace", &ws.root.to_string_lossy()])
        .output()
        .expect("run ce detector list");
    assert!(list_out.status.success());
    let list_str = String::from_utf8_lossy(&list_out.stdout);
    assert!(list_str.contains("custom-audit"), "detector list should show custom-audit: {list_str}");
}
