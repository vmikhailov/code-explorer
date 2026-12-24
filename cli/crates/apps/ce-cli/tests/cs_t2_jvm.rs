//! Tier-2 JVM (Java & Kotlin) test suites ported from `code-explorer-cs/cli/tests`:
//! - `JavaEnterpriseCoverageTests.cs` (10 tests)
//! - `KotlinParserTests.cs` (9 tests)

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::LazyLock;
use std::sync::atomic::{AtomicU64, Ordering};

use ce_indexing::{IndexOptions, IndexerV2, SemanticsRegistry};
use ce_parser_common::CommonPlatform;
use ce_parser_dotnet::DotnetPlatform;
use ce_parser_js::JsPlatform;
use ce_parser_jvm::JvmPlatform;
use ce_parser_jvm::files::android::AndroidParser;
use ce_parser_jvm::files::kotlin::KotlinParser;
use ce_parser_sdk::{FileParser, ParseContext, ParserRegistry};
use ce_storage::GraphStore;

static NEXT_ID: AtomicU64 = AtomicU64::new(1);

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
        let seq = NEXT_ID.fetch_add(1, Ordering::Relaxed);
        let base = std::env::temp_dir().join(format!(
            "ce2_t2_jvm_{tag}_{}_{}",
            std::process::id(),
            seq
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

fn query_triples(store: &GraphStore, cypher: &str) -> Vec<(String, String, String)> {
    let empty = BTreeMap::new();
    store
        .execute_cypher(cypher, &empty)
        .unwrap_or_else(|e| panic!("cypher failed: {cypher}: {e}"))
        .rows
        .iter()
        .map(|r| (str_cell(&r[0]), str_cell(&r[1]), str_cell(&r[2])))
        .collect()
}

// ============================================================================
// JavaEnterpriseCoverageTests.cs (10 tests)
// ============================================================================

#[test]
fn spring_data_jpa_repository_maps_entity_table_and_derived_query_lineage() {
    let ws = TempWorkspace::new("jpa_repo");
    ws.write(
        "pom.xml",
        r#"<project xmlns="http://maven.apache.org/POM/4.0.0">
    <groupId>com.enterprise</groupId>
    <artifactId>orders-service</artifactId>
    <version>1.0.0</version>
    <dependencies>
        <dependency>
            <groupId>org.springframework.boot</groupId>
            <artifactId>spring-boot-starter-data-jpa</artifactId>
            <version>3.3.0</version>
        </dependency>
    </dependencies>
</project>"#,
    );
    ws.write(
        "src/main/java/com/enterprise/orders/OrderEntity.java",
        r#"package com.enterprise.orders;

import jakarta.persistence.Entity;
import jakarta.persistence.Table;

@Entity
@Table(name = "orders")
public class OrderEntity {
    private Long id;
    private String status;
}
"#,
    );
    ws.write(
        "src/main/java/com/enterprise/orders/OrderRepository.java",
        r#"package com.enterprise.orders;

import org.springframework.data.jpa.repository.JpaRepository;
import java.util.List;

public interface OrderRepository extends JpaRepository<OrderEntity, Long> {
    List<OrderEntity> findByStatus(String status);
    void deleteByCustomerId(Long customerId);
}
"#,
    );

    let store = ws.scan();
    let persisted = query_pairs(
        &store,
        "MATCH (t:Type)-[:PERSISTED_IN]->(tbl:Table) RETURN t.name, tbl.name",
    );
    assert!(
        persisted.iter().any(|(t, tbl)| t == "OrderEntity" && tbl == "orders"),
        "expected OrderEntity PERSISTED_IN orders, got: {persisted:?}"
    );

    let reads = query_pairs(
        &store,
        "MATCH (fn:Function)-[:READS_FROM]->(tbl:Table {name: 'orders'}) RETURN fn.name, tbl.name",
    );
    assert!(
        reads.iter().any(|(f, _)| f == "findByStatus"),
        "expected findByStatus READS_FROM orders, got: {reads:?}"
    );

    let writes = query_pairs(
        &store,
        "MATCH (fn:Function)-[:WRITES_TO]->(tbl:Table {name: 'orders'}) RETURN fn.name, tbl.name",
    );
    assert!(
        writes.iter().any(|(f, _)| f == "deleteByCustomerId"),
        "expected deleteByCustomerId WRITES_TO orders, got: {writes:?}"
    );
}

#[test]
fn spring_data_mongo_repository_maps_collection_and_derived_method_lineage() {
    let ws = TempWorkspace::new("mongo_repo");
    ws.write(
        "pom.xml",
        r#"<project xmlns="http://maven.apache.org/POM/4.0.0">
    <groupId>com.enterprise</groupId>
    <artifactId>inventory-service</artifactId>
    <version>1.0.0</version>
    <dependencies>
        <dependency>
            <groupId>org.springframework.boot</groupId>
            <artifactId>spring-boot-starter-data-mongodb</artifactId>
            <version>3.3.0</version>
        </dependency>
    </dependencies>
</project>"#,
    );
    ws.write(
        "src/main/java/com/enterprise/inventory/InventoryDoc.java",
        r#"package com.enterprise.inventory;

import org.springframework.data.mongodb.core.mapping.Document;

@Document(collection = "inventory_items")
public class InventoryDoc {
    private String sku;
}
"#,
    );
    ws.write(
        "src/main/java/com/enterprise/inventory/InventoryRepository.java",
        r#"package com.enterprise.inventory;

import org.springframework.data.mongodb.repository.MongoRepository;
import java.util.List;

public interface InventoryRepository extends MongoRepository<InventoryDoc, String> {
    List<InventoryDoc> findBySku(String sku);
    InventoryDoc saveInventory(InventoryDoc doc);
}
"#,
    );

    let store = ws.scan();
    let reads = query_pairs(
        &store,
        "MATCH (fn:Function)-[:READS_FROM]->(tbl:Table {name: 'inventory_items'}) RETURN fn.name, tbl.name",
    );
    assert!(
        reads.iter().any(|(f, _)| f == "findBySku"),
        "expected findBySku READS_FROM inventory_items, got: {reads:?}"
    );

    let writes = query_pairs(
        &store,
        "MATCH (fn:Function)-[:WRITES_TO]->(tbl:Table {name: 'inventory_items'}) RETURN fn.name, tbl.name",
    );
    assert!(
        writes.iter().any(|(f, _)| f == "saveInventory"),
        "expected saveInventory WRITES_TO inventory_items, got: {writes:?}"
    );
}

#[test]
fn spring_jms_listener_and_jms_template_extracts_entry_point_and_pub_sub() {
    let ws = TempWorkspace::new("spring_jms");
    ws.write(
        "pom.xml",
        r#"<project xmlns="http://maven.apache.org/POM/4.0.0">
    <groupId>com.enterprise</groupId>
    <artifactId>jms-service</artifactId>
    <version>1.0.0</version>
</project>"#,
    );
    ws.write(
        "src/main/java/com/enterprise/jms/WarehouseJmsHandler.java",
        r#"package com.enterprise.jms;

import org.springframework.jms.annotation.JmsListener;
import org.springframework.jms.core.JmsTemplate;

public class WarehouseJmsHandler {
    private final JmsTemplate jmsTemplate;

    @JmsListener(destination = "orders.inbound.queue")
    public void onOrderReceived(String payload) {
        jmsTemplate.convertAndSend("orders.outbound.queue", payload);
    }
}
"#,
    );

    let store = ws.scan();
    let entry_points = query_pairs(
        &store,
        "MATCH (ep:EntryPoint) RETURN coalesce(ep.kind, ''), ep.name",
    );
    assert!(
        entry_points
            .iter()
            .any(|(k, n)| k == "message-consumer" && n.contains("orders.inbound.queue")),
        "expected JMS listener message-consumer EntryPoint for orders.inbound.queue, got: {entry_points:?}"
    );
    let endpoints = query_strings(&store, "MATCH (ep:Endpoint) RETURN ep.name");
    assert!(
        endpoints.is_empty(),
        "JMS listener must not emit fake HTTP/MSG Endpoint nodes, got: {endpoints:?}"
    );

    let subs = query_strings(
        &store,
        "MATCH ()-[:SUBSCRIBES_TO]->(t:Topic) RETURN t.name",
    );
    assert!(
        subs.iter().any(|t| t.contains("orders.inbound.queue")),
        "expected SUBSCRIBES_TO Topic orders.inbound.queue, got: {subs:?}"
    );

    let pubs = query_strings(
        &store,
        "MATCH ()-[:PUBLISHES_TO]->(t:Topic) RETURN t.name",
    );
    assert!(
        pubs.iter().any(|t| t.contains("orders.outbound.queue")),
        "expected PUBLISHES_TO Topic orders.outbound.queue, got: {pubs:?}"
    );
}

#[test]
fn soap_jax_ws_and_spring_ws_extracts_endpoints_and_outbound_client() {
    let ws = TempWorkspace::new("soap_ws");
    ws.write(
        "pom.xml",
        r#"<project xmlns="http://maven.apache.org/POM/4.0.0">
    <groupId>com.enterprise</groupId>
    <artifactId>soap-service</artifactId>
    <version>1.0.0</version>
</project>"#,
    );
    ws.write(
        "src/main/java/com/enterprise/soap/ShipmentSoapEndpoint.java",
        r#"package com.enterprise.soap;

import jakarta.jws.WebMethod;
import jakarta.jws.WebService;
import org.springframework.ws.client.core.WebServiceTemplate;
import org.springframework.ws.server.endpoint.annotation.Endpoint;
import org.springframework.ws.server.endpoint.annotation.PayloadRoot;

@Endpoint
@WebService(name = "ShipmentService")
public class ShipmentSoapEndpoint {
    private WebServiceTemplate webServiceTemplate;

    @WebMethod(operationName = "getShipment")
    public String getShipment(String id) {
        return (String) webServiceTemplate.marshalSendAndReceive("http://erp.internal/ws/shipment", id);
    }

    @PayloadRoot(namespace = "http://enterprise.com/ws", localPart = "CreatePlanRequest")
    public void createPlan(Object req) {
    }
}
"#,
    );

    let store = ws.scan();
    let endpoints = query_strings(&store, "MATCH (ep:Endpoint) RETURN ep.name");
    assert!(
        endpoints.iter().any(|n| n.contains("getShipment")),
        "expected getShipment SOAP endpoint, got: {endpoints:?}"
    );
    assert!(
        endpoints.iter().any(|n| n.contains("CreatePlanRequest")),
        "expected CreatePlanRequest SOAP endpoint, got: {endpoints:?}"
    );

    let ext = query_strings(&store, "MATCH (e:ExternalService) RETURN e.name");
    assert!(
        ext.iter().any(|n| n.contains("erp.internal")),
        "expected ExternalService for erp.internal, got: {ext:?}"
    );
}

#[test]
fn spring_runtime_scheduled_async_and_cache_annotations_extracts_entry_points_and_sinks() {
    let ws = TempWorkspace::new("spring_runtime");
    ws.write(
        "pom.xml",
        r#"<project xmlns="http://maven.apache.org/POM/4.0.0">
    <groupId>com.enterprise</groupId>
    <artifactId>jobs-service</artifactId>
    <version>1.0.0</version>
</project>"#,
    );
    ws.write(
        "src/main/java/com/enterprise/jobs/PlannerSyncJob.java",
        r#"package com.enterprise.jobs;

import org.springframework.cache.annotation.CacheEvict;
import org.springframework.cache.annotation.Cacheable;
import org.springframework.scheduling.annotation.Async;
import org.springframework.scheduling.annotation.Scheduled;

public class PlannerSyncJob {
    @Scheduled(cron = "0 */5 * * * *")
    public void reconcilePlans() {
    }

    @Scheduled(fixedRate = 30000)
    public void refreshMetrics() {
    }

    @Async
    @Cacheable("planner-grid")
    public String loadGrid(String id) {
        return id;
    }

    @CacheEvict("planner-grid")
    public void clearGrid() {
    }
}
"#,
    );

    let store = ws.scan();
    let entrypoints = query_strings(&store, "MATCH (ep:EntryPoint) RETURN ep.name");
    assert!(
        entrypoints
            .iter()
            .any(|n| n.contains("reconcilePlans") && n.contains("0 */5 * * * *")),
        "expected scheduled EntryPoint for reconcilePlans with cron, got: {entrypoints:?}"
    );
    assert!(
        entrypoints.iter().any(|n| n.contains("refreshMetrics")),
        "expected scheduled EntryPoint for refreshMetrics, got: {entrypoints:?}"
    );

    let apis = query_strings(&store, "MATCH (a:ApiInUse) RETURN a.name");
    let caches = query_strings(&store, "MATCH (c:Cache) RETURN c.name");
    let dbs = query_strings(&store, "MATCH (d:Database) RETURN d.name");
    let tables = query_strings(&store, "MATCH (t:Table) RETURN t.name");
    assert!(
        !apis.iter().any(|n| n.contains("Async") || n.contains("Cacheable") || n.contains("CacheEvict")),
        "Spring internal @Async/@Cacheable annotations must not emit ApiInUse, apis={apis:?}"
    );
    assert!(
        query_strings(&store, "MATCH (ep:EntryPoint) RETURN ep.name")
            .iter()
            .any(|n| n.contains("loadGrid")),
        "expected @Async EntryPoint marker for loadGrid, entrypoints={entrypoints:?}"
    );
    assert!(
        caches.iter().any(|n| n.contains("planner-grid"))
            || dbs.iter().any(|n| n.contains("planner-grid") || n.contains("cache"))
            || tables.iter().any(|n| n.contains("planner-grid")),
        "expected @Cacheable/@CacheEvict semantic sink, caches={caches:?}, dbs={dbs:?}, tables={tables:?}"
    );
}

#[test]
fn lombok_field_di_and_record_parameters_emit_raw_type_bindings() {
    let ws = TempWorkspace::new("lombok_di");
    ws.write(
        "pom.xml",
        r#"<project xmlns="http://maven.apache.org/POM/4.0.0">
    <groupId>com.enterprise</groupId>
    <artifactId>orders-service</artifactId>
    <version>1.0.0</version>
</project>"#,
    );
    ws.write(
        "src/main/java/com/enterprise/orders/OrderRepository.java",
        r#"package com.enterprise.orders;
public class OrderRepository {
    public void findByStatus(String status) {}
}
"#,
    );
    ws.write(
        "src/main/java/com/enterprise/orders/PaymentClient.java",
        r#"package com.enterprise.orders;
public class PaymentClient {
    public void charge() {}
}
"#,
    );
    ws.write(
        "src/main/java/com/enterprise/orders/PricingEngine.java",
        r#"package com.enterprise.orders;
public class PricingEngine {
    public void calculate() {}
}
"#,
    );
    ws.write(
        "src/main/java/com/enterprise/orders/OrderOrchestrator.java",
        r#"package com.enterprise.orders;

import lombok.RequiredArgsConstructor;
import org.springframework.beans.factory.annotation.Autowired;

@RequiredArgsConstructor
public class OrderOrchestrator {
    private final OrderRepository orderRepository;

    @Autowired
    private PaymentClient paymentClient;

    public void process(PricingEngine pricingEngine) {
        orderRepository.findByStatus("OPEN");
        paymentClient.charge();
        pricingEngine.calculate();
    }
}
"#,
    );

    let store = ws.scan();
    let members = query_pairs(
        &store,
        "MATCH (t:Type {name: 'OrderOrchestrator'})-[:HAS_MEMBER]->(m:Member) RETURN m.name, coalesce(m.data_type, '')",
    );
    assert!(
        members
            .iter()
            .any(|(m, dt)| m == "orderRepository" && dt == "OrderRepository"),
        "expected member orderRepository: OrderRepository, got: {members:?}"
    );
    assert!(
        members
            .iter()
            .any(|(m, dt)| m == "paymentClient" && dt == "PaymentClient"),
        "expected member paymentClient: PaymentClient, got: {members:?}"
    );

    let calls = query_pairs(
        &store,
        "MATCH (caller:Function {name: 'process'})-[:CALLS]->(callee:Function) RETURN callee.name, coalesce(callee.file_path, '')",
    );
    assert!(
        calls.iter().any(|(c, _)| c == "findByStatus"),
        "expected process -> findByStatus via Lombok field DI, got: {calls:?}"
    );
    assert!(
        calls.iter().any(|(c, _)| c == "charge"),
        "expected process -> charge via @Autowired field DI, got: {calls:?}"
    );
    assert!(
        calls.iter().any(|(c, _)| c == "calculate"),
        "expected process -> calculate via parameter type binding, got: {calls:?}"
    );
}

#[test]
fn spring6_http_interfaces_and_webflux_router_functions_extract_endpoints_and_clients() {
    let ws = TempWorkspace::new("spring6_webflux");
    ws.write(
        "pom.xml",
        r#"<project xmlns="http://maven.apache.org/POM/4.0.0">
    <groupId>com.enterprise</groupId>
    <artifactId>webflux-service</artifactId>
    <version>1.0.0</version>
</project>"#,
    );
    ws.write(
        "src/main/java/com/enterprise/web/PlannerRouter.java",
        r#"package com.enterprise.web;

import org.springframework.web.reactive.function.server.RouterFunction;
import org.springframework.web.reactive.function.server.RouterFunctions;
import org.springframework.web.reactive.function.server.ServerResponse;
import org.springframework.web.client.RestClient;

public class PlannerRouter {
    private RestClient restClient;

    public RouterFunction<ServerResponse> routes(PlannerHandler handler) {
        return RouterFunctions.route()
            .GET("/api/plans", handler::list)
            .POST("/api/plans", handler::create)
            .build();
    }

    public String fetchWarehouse() {
        return restClient.get()
            .uri("https://warehouse.internal/v2/stock")
            .retrieve()
            .toEntity(String.class)
            .getBody();
    }
}
"#,
    );

    let store = ws.scan();
    let endpoints = query_pairs(
        &store,
        "MATCH (ep:Endpoint) RETURN coalesce(ep.http_method, ''), coalesce(ep.route, '')",
    );
    assert!(
        endpoints.iter().any(|(m, r)| m == "GET" && r == "/api/plans"),
        "expected GET /api/plans endpoint, got: {endpoints:?}"
    );
    assert!(
        endpoints.iter().any(|(m, r)| m == "POST" && r == "/api/plans"),
        "expected POST /api/plans endpoint, got: {endpoints:?}"
    );

    let ext = query_strings(&store, "MATCH (e:ExternalService) RETURN e.name");
    assert!(
        ext.iter().any(|n| n.contains("warehouse.internal")),
        "expected ExternalService containing warehouse.internal, got: {ext:?}"
    );
}

#[test]
fn maven_parent_properties_and_gradle_version_catalog_resolve_dependencies_accurately() {
    let ws = TempWorkspace::new("maven_gradle_deps");
    // 1. Multi-module Maven with parent POM properties & ${project.groupId}
    ws.write(
        "maven-app/pom.xml",
        r#"<project xmlns="http://maven.apache.org/POM/4.0.0">
    <groupId>com.enterprise</groupId>
    <artifactId>planner-parent</artifactId>
    <version>2.4.0</version>
    <packaging>pom</packaging>
    <properties>
        <spring.boot.version>3.3.1</spring.boot.version>
    </properties>
    <modules>
        <module>planner-service</module>
    </modules>
</project>"#,
    );
    ws.write(
        "maven-app/planner-service/pom.xml",
        r#"<project xmlns="http://maven.apache.org/POM/4.0.0">
    <parent>
        <groupId>com.enterprise</groupId>
        <artifactId>planner-parent</artifactId>
        <version>2.4.0</version>
    </parent>
    <artifactId>planner-service</artifactId>
    <dependencies>
        <dependency>
            <groupId>${project.groupId}</groupId>
            <artifactId>planner-domain</artifactId>
            <version>${project.version}</version>
        </dependency>
        <dependency>
            <groupId>org.springframework.boot</groupId>
            <artifactId>spring-boot-starter-web</artifactId>
            <version>${spring.boot.version}</version>
        </dependency>
    </dependencies>
</project>"#,
    );

    // 2. Multi-module Gradle with nested :services:orders, sibling project(":common"), and libs.versions.toml
    ws.write(
        "gradle-app/settings.gradle.kts",
        r#"rootProject.name = "gradle-app"
include(":common", ":services:orders")
"#,
    );
    ws.write(
        "gradle-app/gradle/libs.versions.toml",
        r#"[versions]
springBoot = "3.3.2"

[libraries]
spring-boot-web = { module = "org.springframework.boot:spring-boot-starter-web", version.ref = "springBoot" }
"#,
    );
    ws.write(
        "gradle-app/common/build.gradle.kts",
        r#"group = "com.enterprise.gradle"
version = "1.0.0"
"#,
    );
    ws.write(
        "gradle-app/services/orders/build.gradle.kts",
        r#"dependencies {
    implementation(project(":common"))
    implementation(libs.spring.boot.web)
}
"#,
    );

    let store = ws.scan();
    let maven_pkgs = query_triples(
        &store,
        "MATCH (p:Project {name: 'planner-service'})-[r:DEPENDS_ON]->(pkg:Package) RETURN pkg.name, coalesce(r.version, ''), coalesce(pkg.version, '')",
    );
    assert!(
        maven_pkgs
            .iter()
            .any(|(n, rv, pv)| n == "com.enterprise:planner-domain" && (rv == "2.4.0" || pv == "2.4.0")),
        "expected Maven planner-service -> com.enterprise:planner-domain@2.4.0, got: {maven_pkgs:?}"
    );
    assert!(
        maven_pkgs
            .iter()
            .any(|(n, rv, pv)| n == "org.springframework.boot:spring-boot-starter-web" && (rv == "3.3.1" || pv == "3.3.1")),
        "expected Maven planner-service -> spring-boot-starter-web@3.3.1, got: {maven_pkgs:?}"
    );

    let gradle_proj_refs = query_pairs(
        &store,
        "MATCH (p:Project {name: 'orders'})-[:DEPENDS_ON]->(dep:Project) RETURN p.name, dep.name",
    );
    assert!(
        gradle_proj_refs.iter().any(|(_, d)| d == "common"),
        "expected Gradle orders -> common Project DEPENDS_ON, got: {gradle_proj_refs:?}"
    );

    let gradle_pkgs = query_triples(
        &store,
        "MATCH (p:Project {name: 'orders'})-[r:DEPENDS_ON]->(pkg:Package) RETURN pkg.name, coalesce(r.version, ''), coalesce(pkg.version, '')",
    );
    assert!(
        gradle_pkgs
            .iter()
            .any(|(n, rv, pv)| n == "org.springframework.boot:spring-boot-starter-web" && (rv == "3.3.2" || pv == "3.3.2")),
        "expected Gradle orders -> spring-boot-starter-web@3.3.2 via libs.versions.toml, got: {gradle_pkgs:?}"
    );
}

#[test]
fn end_to_end_spring_data_jpa_indexes_full_layer1_to_5_table_lineage_in_sqlite() {
    let ws = TempWorkspace::new("e2e_jpa");
    ws.write(
        "pom.xml",
        r#"<project xmlns="http://maven.apache.org/POM/4.0.0">
    <groupId>com.enterprise</groupId>
    <artifactId>orders-service</artifactId>
    <version>1.0.0</version>
    <dependencies>
        <dependency>
            <groupId>org.springframework.boot</groupId>
            <artifactId>spring-boot-starter-data-jpa</artifactId>
            <version>3.3.0</version>
        </dependency>
    </dependencies>
</project>"#,
    );
    ws.write(
        "src/main/java/com/enterprise/orders/OrderEntity.java",
        r#"package com.enterprise.orders;

import jakarta.persistence.Entity;
import jakarta.persistence.Table;

@Entity
@Table(name = "orders")
public class OrderEntity {
    private Long id;
}
"#,
    );
    ws.write(
        "src/main/java/com/enterprise/orders/OrderRepository.java",
        r#"package com.enterprise.orders;

import org.springframework.data.jpa.repository.JpaRepository;
import java.util.List;

public interface OrderRepository extends JpaRepository<OrderEntity, Long> {
    List<OrderEntity> findByStatus(String status);
    void deleteByCustomerId(Long customerId);
}
"#,
    );
    ws.write(
        "src/main/java/com/enterprise/orders/OrderService.java",
        r#"package com.enterprise.orders;

import java.util.List;

public class OrderService {
    private final OrderRepository orderRepository;

    public OrderService(OrderRepository orderRepository) {
        this.orderRepository = orderRepository;
    }

    public List<OrderEntity> loadOpenOrders() {
        return orderRepository.findByStatus("OPEN");
    }

    public void purgeCustomer(Long id) {
        orderRepository.deleteByCustomerId(id);
    }
}
"#,
    );

    let store = ws.scan();
    let read_names = query_strings(
        &store,
        "MATCH (fn:Function)-[:READS_FROM]->(t:Table {name: 'orders'}) RETURN fn.name",
    );
    assert!(
        read_names.iter().any(|n| n == "loadOpenOrders"),
        "expected loadOpenOrders READS_FROM orders, got: {read_names:?}"
    );

    let write_names = query_strings(
        &store,
        "MATCH (fn:Function)-[:WRITES_TO]->(t:Table {name: 'orders'}) RETURN fn.name",
    );
    assert!(
        write_names.iter().any(|n| n == "purgeCustomer"),
        "expected purgeCustomer WRITES_TO orders, got: {write_names:?}"
    );
}

#[test]
fn end_to_end_redis_receiver_scoping_csharp_repo_writes_and_mutable_static_precision() {
    let ws = TempWorkspace::new("redis_cs_static");
    ws.write(
        "ts-service/package.json",
        r#"{
  "name": "ts-service",
  "dependencies": { "redis": "^4.0.0" }
}"#,
    );
    ws.write(
        "ts-service/src/postSlug.ts",
        r#"export interface IPostRepo {
  exists(slug: string): Promise<boolean>;
}
export async function checkSlug(postRepo: IPostRepo, redisClient: any, slug: string) {
  const inRedis = await redisClient.exists(slug);
  if (inRedis) return true;
  return await postRepo.exists(slug);
}
"#,
    );
    ws.write(
        "cs-service/Service.csproj",
        r#"<Project Sdk="Microsoft.NET.Sdk">
  <PropertyGroup><TargetFramework>net10.0</TargetFramework></PropertyGroup>
  <ItemGroup><PackageReference Include="Ardalis.Specification" Version="8.0.0" /></ItemGroup>
</Project>"#,
    );
    ws.write(
        "cs-service/Contributor.cs",
        r#"using System.Collections.Concurrent;

namespace Sample;

public class Contributor { public int Id { get; set; } }
public interface IRepository<T> { Task UpdateAsync(T entity); }

public class GetContributorHandler(IRepository<Contributor> _repository)
{
    private static readonly ConcurrentDictionary<int, int> _fetchCounts = new();
    public static string HandlerName => "GetContributor";

    public async Task Handle(Contributor entity)
    {
        await _repository.UpdateAsync(entity);
    }
}
"#,
    );

    let store = ws.scan();
    let query_names = query_strings(&store, "MATCH (q:Query) RETURN q.name");
    assert!(
        !query_names.iter().any(|n| n.contains("postRepo.exists")),
        "postRepo.exists must NOT produce a Redis Query, got: {query_names:?}"
    );
    assert!(
        query_names.iter().any(|n| n.contains("redisClient.exists") || n.contains("exists")),
        "redisClient.exists must produce a Redis Query, got: {query_names:?}"
    );

    let members = query_triples(
        &store,
        "MATCH (m:Member) WHERE m.name IN ['_fetchCounts', 'HandlerName'] RETURN m.name, coalesce(m.is_static, false), coalesce(m.is_constant, false)",
    );
    let fetch_row = members
        .iter()
        .find(|(n, _, _)| n == "_fetchCounts")
        .unwrap_or_else(|| panic!("missing _fetchCounts member in {members:?}"));
    assert!(
        fetch_row.1 == "1" || fetch_row.1 == "true",
        "_fetchCounts must be static: {fetch_row:?}"
    );
    assert!(
        fetch_row.2 == "0" || fetch_row.2 == "false",
        "_fetchCounts ConcurrentDictionary must NOT be constant: {fetch_row:?}"
    );

    let prop_row = members
        .iter()
        .find(|(n, _, _)| n == "HandlerName")
        .unwrap_or_else(|| panic!("missing HandlerName member in {members:?}"));
    assert!(
        prop_row.1 == "1" || prop_row.1 == "true",
        "HandlerName must be static: {prop_row:?}"
    );
    assert!(
        prop_row.2 == "1" || prop_row.2 == "true",
        "HandlerName get-only string property must be constant: {prop_row:?}"
    );
}

// ============================================================================
// KotlinParserTests.cs (9 tests)
// ============================================================================

const SAMPLE_ANDROID_MANIFEST: &str = r#"<?xml version="1.0" encoding="utf-8"?>
<manifest xmlns:android="http://schemas.android.com/apk/res/android">
    <uses-permission android:name="android.permission.INTERNET"/>
    <uses-permission android:name="android.permission.RECORD_AUDIO"/>
    <uses-permission android:name="android.permission.POST_NOTIFICATIONS"/>

    <application
        android:label="HearAI"
        android:icon="@mipmap/ic_launcher">
        <activity
            android:name=".MainActivity"
            android:exported="true">
            <intent-filter>
                <action android:name="android.intent.action.MAIN"/>
                <category android:name="android.intent.category.LAUNCHER"/>
            </intent-filter>
            <intent-filter>
                <action android:name="android.intent.action.VIEW"/>
                <category android:name="android.intent.category.DEFAULT"/>
                <category android:name="android.intent.category.BROWSABLE"/>
                <data android:scheme="hearai"/>
            </intent-filter>
        </activity>
        <provider
            android:name="androidx.core.content.FileProvider"
            android:authorities="com.zenaptica.hearai.apk_provider"
            android:exported="false">
        </provider>
    </application>
</manifest>
"#;

const SAMPLE_MAIN_ACTIVITY_KT: &str = r#"package com.zenaptica.hearai

import android.content.Intent
import android.os.Bundle
import io.flutter.embedding.android.FlutterActivity
import io.flutter.embedding.engine.FlutterEngine
import io.flutter.plugin.common.MethodChannel

class MainActivity : FlutterActivity() {
    private val installChannel = "hearai/apk_install"
    private val deepLinkChannel = "hearai/deep_link"

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
    }

    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
    }

    fun installApk(path: String) {
    }
}
"#;

#[test]
fn test_android_manifest_parser_extracts_metadata_and_deep_links() {
    let ws = TempWorkspace::new("android_manifest_meta");
    ws.write("app/build.gradle.kts", "plugins { id(\"com.android.application\") }\n");
    ws.write("app/src/main/AndroidManifest.xml", SAMPLE_ANDROID_MANIFEST);

    let store = ws.scan();

    let policies = query_strings(&store, "MATCH (p:Policy) RETURN p.name");
    assert!(policies.iter().any(|p| p == "android.permission.INTERNET"), "policies={policies:?}");
    assert!(policies.iter().any(|p| p == "android.permission.RECORD_AUDIO"), "policies={policies:?}");
    assert!(policies.iter().any(|p| p == "android.permission.POST_NOTIFICATIONS"), "policies={policies:?}");

    let entrypoints = query_triples(
        &store,
        "MATCH (ep:EntryPoint) RETURN ep.name, coalesce(ep.android_component, ''), coalesce(ep.is_launcher, false)",
    );
    // Note: `ce-storage` stores JSONB booleans in SQLite and `json_extract` + `sql_ref_to_json`
    // returns `Value::Number(1)` / `Value::Number(0)`, which `str_cell` formats as `"1"` / `"0"`.
    assert!(
        entrypoints
            .iter()
            .any(|(n, comp, launcher)| n.contains("MainActivity")
                && comp == "activity"
                && (launcher == "1" || launcher == "true")),
        "expected launcher activity MainActivity, got: {entrypoints:?}"
    );
    assert!(
        entrypoints
            .iter()
            .any(|(n, comp, launcher)| n == "androidx.core.content.FileProvider"
                && comp == "provider"
                && (launcher == "0" || launcher == "false")),
        "expected non-launcher FileProvider EntryPoint, got: {entrypoints:?}"
    );

    // Android VIEW intent filters are recorded as EntryPoint (`kind = "deep_link"`),
    // not as HTTP/service Endpoint nodes.
    let endpoints = query_pairs(
        &store,
        "MATCH (ep:Endpoint) RETURN coalesce(ep.protocol, ''), coalesce(ep.route, '')",
    );
    assert!(
        endpoints.is_empty(),
        "Android VIEW intent filters must not emit Endpoint nodes, got: {endpoints:?}"
    );
    assert!(
        entrypoints
            .iter()
            .any(|(n, c, _)| c == "deep_link" && n.starts_with("hearai://")),
        "expected deep_link EntryPoint for hearai, got: {entrypoints:?}"
    );
}

#[test]
fn test_android_manifest_file_parser_produces_semantic_nodes() {
    let parser = AndroidParser;
    assert!(parser.filenames().iter().any(|f| f.eq_ignore_ascii_case("AndroidManifest.xml")));
    assert!(!parser.filenames().iter().any(|f| f.eq_ignore_ascii_case("strings.xml")));

    let (arena, root) = parser
        .parse_to_uast(&ParseContext::new("app/src/main/AndroidManifest.xml", SAMPLE_ANDROID_MANIFEST))
        .expect("parse AndroidManifest.xml");
    assert!(arena.get(root).is_some());

    let ws = TempWorkspace::new("android_manifest_nodes");
    ws.write("app/src/main/AndroidManifest.xml", SAMPLE_ANDROID_MANIFEST);
    let store = ws.scan();

    let entrypoints = query_pairs(
        &store,
        "MATCH (ep:EntryPoint) RETURN ep.name, coalesce(ep.android_component, '')",
    );
    assert!(
        entrypoints.iter().any(|(n, c)| c == "activity" && n.contains("MainActivity")),
        "expected activity MainActivity, got: {entrypoints:?}"
    );
    assert!(
        entrypoints.iter().any(|(n, c)| c == "provider" && n.contains("FileProvider")),
        "expected provider FileProvider, got: {entrypoints:?}"
    );

    let endpoints = query_pairs(
        &store,
        "MATCH (ep:Endpoint) RETURN coalesce(ep.protocol, ''), coalesce(ep.route, '')",
    );
    assert!(
        endpoints.is_empty(),
        "Android VIEW intent filter must not emit Endpoint nodes, got: {endpoints:?}"
    );
    assert!(
        entrypoints
            .iter()
            .any(|(n, c)| c == "deep_link" && n.contains("hearai://")),
        "expected deep_link EntryPoint for hearai, got: {entrypoints:?}"
    );
}

#[test]
fn test_kotlin_file_parser_extracts_classes_methods_and_method_channels() {
    let parser = KotlinParser;
    assert!(parser.extensions().contains(&"kt"));
    assert!(parser.extensions().contains(&"kts"));
    assert!(!parser.extensions().contains(&"java"));

    let ws = TempWorkspace::new("kt_main_activity");
    ws.write("app/build.gradle.kts", "plugins { id(\"com.android.application\") }\n");
    ws.write("app/src/main/kotlin/com/zenaptica/hearai/MainActivity.kt", SAMPLE_MAIN_ACTIVITY_KT);

    let store = ws.scan();
    let types = query_pairs(
        &store,
        "MATCH (t:Type) OPTIONAL MATCH (t)-[:INHERITS_FROM|IMPLEMENTS]->(b) RETURN t.name, coalesce(b.name, t.implements, '')",
    );
    assert!(
        types.iter().any(|(n, ext)| n == "MainActivity" && ext.contains("FlutterActivity")),
        "expected MainActivity extends FlutterActivity, got: {types:?}"
    );

    let fns = query_strings(&store, "MATCH (f:Function) RETURN f.name");
    assert!(fns.contains(&"onCreate".to_string()), "fns={fns:?}");
    assert!(fns.contains(&"onNewIntent".to_string()), "fns={fns:?}");
    assert!(fns.contains(&"installApk".to_string()), "fns={fns:?}");

    let channels = query_strings(&store, "MATCH (ep:EntryPoint) RETURN ep.name");
    assert!(
        channels.iter().any(|c| c.contains("hearai/apk_install")),
        "expected MethodChannel hearai/apk_install EntryPoint, got: {channels:?}"
    );
    assert!(
        channels.iter().any(|c| c.contains("hearai/deep_link")),
        "expected MethodChannel hearai/deep_link EntryPoint, got: {channels:?}"
    );
}

#[test]
fn test_gradle_multi_project_container_deduplication() {
    let ws = TempWorkspace::new("gradle_dedup");
    ws.write(
        "settings.gradle.kts",
        r#"pluginManagement {
    repositories { google(); mavenCentral() }
}
plugins {
    id("com.android.application") version "9.0.1" apply false
    id("org.jetbrains.kotlin.android") version "2.3.20" apply false
}
include(":app")
"#,
    );
    ws.write(
        "build.gradle.kts",
        r#"allprojects {
    repositories { google(); mavenCentral() }
}
subprojects {
    project.evaluationDependsOn(":app")
}
"#,
    );
    ws.write(
        "app/build.gradle.kts",
        r#"plugins {
    id("com.android.application")
    id("dev.flutter.flutter-gradle-plugin")
}
android {
    namespace = "com.zenaptica.hearai"
    defaultConfig {
        applicationId = "com.zenaptica.hearai"
        minSdk = 26
        targetSdk = 35
    }
}
"#,
    );
    ws.write("app/src/main/AndroidManifest.xml", SAMPLE_ANDROID_MANIFEST);

    let store = ws.scan();
    let projects = query_pairs(
        &store,
        "MATCH (p:Project) RETURN p.name, coalesce(p.path, '')",
    );
    assert!(
        projects.iter().any(|(n, p)| n.contains("app") || n.contains("HearAI") || p.ends_with("app")),
        "expected :app subproject Project node, got: {projects:?}"
    );
    assert!(
        !projects.iter().any(|(_, p)| p.is_empty() || p == "."),
        "Root Gradle multi-project container should not be detected as Project node, got: {projects:?}"
    );
}

#[test]
fn test_kotlin_parser_parses_ktor_routing_and_exposed_orm_and_http_client() {
    let ws = TempWorkspace::new("kt_ktor_exposed");
    ws.write(
        "build.gradle.kts",
        r#"dependencies {
    implementation("io.ktor:ktor-server-core:3.0.0")
    implementation("io.ktor:ktor-client-core:3.0.0")
    implementation("org.jetbrains.exposed:exposed-core:0.55.0")
}
"#,
    );
    ws.write(
        "src/main/kotlin/Routes.kt",
        r#"package org.jetbrains.kotlinconf.backend.routes

import io.ktor.server.routing.*
import io.ktor.server.response.*
import io.ktor.http.*

fun Route.votingRoutes() {
    route("vote") {
        get {
            call.respond("ok")
        }
        post {
            call.respond("voted")
        }
        get("all") {
            call.respond("all-votes")
        }
    }
    route("feedback") {
        post {
            call.respond("feedback")
        }
    }
}

fun Application.mainModule() {
    routing {
        get("/healthz") {
            call.respond(HttpStatusCode.OK)
        }
        staticResources("/admin", "admin")
        votingRoutes()
    }
}
"#,
    );
    ws.write(
        "src/main/kotlin/Schema.kt",
        r#"package org.jetbrains.kotlinconf.backend.schema

import org.jetbrains.exposed.v1.core.Table
import org.jetbrains.exposed.v1.core.Column
import org.jetbrains.exposed.v1.jdbc.selectAll
import org.jetbrains.exposed.v1.jdbc.insert
import org.jetbrains.exposed.v1.jdbc.update
import org.jetbrains.exposed.v1.jdbc.deleteWhere
import org.jetbrains.exposed.v1.jdbc.transactions.suspendTransaction

internal object Users : Table("users") {
    val userId: Column<String> = varchar("uuid", 50)
}

internal object Votes : Table() {
    val userId: Column<String> = varchar("uuid", 50)
}

internal class Repository {
    suspend fun getUser(id: String) = suspendTransaction {
        Users.selectAll()
    }

    suspend fun saveUser(id: String) = suspendTransaction {
        Users.insert { it[userId] = id }
    }

    suspend fun removeVote(id: String) = suspendTransaction {
        Votes.deleteWhere { Votes.userId eq id }
    }

    fun runRaw() {
        exec("SELECT COUNT(*) FROM Users")
    }
}
"#,
    );
    ws.write(
        "src/main/kotlin/Client.kt",
        r#"package org.jetbrains.kotlinconf.network

import io.ktor.client.HttpClient
import io.ktor.client.request.get
import io.ktor.client.request.post

class YearlyApi(private val client: HttpClient) {
    suspend fun getConference() {
        client.get { apiUrl("conference") }
    }

    suspend fun submitVote() {
        client.post { apiUrl("vote") }
    }

    suspend fun fetchExternal(url: String) {
        client.get("https://sessionize.com/api/v2/view")
    }
}
"#,
    );

    let store = ws.scan();
    let endpoints = query_pairs(
        &store,
        "MATCH (ep:Endpoint) RETURN coalesce(ep.http_method, ''), coalesce(ep.route, '')",
    );
    assert!(endpoints.iter().any(|(m, r)| m == "GET" && r == "/vote"), "got: {endpoints:?}");
    assert!(endpoints.iter().any(|(m, r)| m == "POST" && r == "/vote"), "got: {endpoints:?}");
    assert!(endpoints.iter().any(|(m, r)| m == "GET" && r == "/vote/all"), "got: {endpoints:?}");
    assert!(endpoints.iter().any(|(m, r)| m == "POST" && r == "/feedback"), "got: {endpoints:?}");
    assert!(endpoints.iter().any(|(m, r)| m == "GET" && r == "/healthz"), "got: {endpoints:?}");
    assert!(endpoints.iter().any(|(m, r)| m == "GET" && r == "/admin"), "got: {endpoints:?}");

    let tables = query_strings(&store, "MATCH (t:Table) RETURN t.name");
    assert!(tables.iter().any(|t| t == "users"), "tables={tables:?}");
    assert!(tables.iter().any(|t| t.eq_ignore_ascii_case("votes")), "tables={tables:?}");

    let queries = query_pairs(
        &store,
        "MATCH (q:Query) RETURN q.name, coalesce(q.operation, '')",
    );
    assert!(
        queries.iter().any(|(n, op)| n.contains("selectAll") || op == "SELECT" || op == "READ"),
        "expected SELECT/READ query for Users.selectAll, got: {queries:?}"
    );
    assert!(
        queries.iter().any(|(n, op)| n.contains("insert") || op == "INSERT" || op == "WRITE"),
        "expected INSERT/WRITE query for Users.insert, got: {queries:?}"
    );
    assert!(
        queries.iter().any(|(n, op)| n.contains("deleteWhere") || op == "DELETE" || op == "WRITE"),
        "expected DELETE/WRITE query for Votes.deleteWhere, got: {queries:?}"
    );
    assert!(
        queries.iter().any(|(n, _)| n.contains("SELECT COUNT") || n.contains("Users")),
        "expected raw SQL query in runRaw, got: {queries:?}"
    );

    let ext = query_strings(&store, "MATCH (e:ExternalService) RETURN e.name");
    assert!(
        ext.iter().any(|n| n.contains("sessionize.com")),
        "expected ExternalService for sessionize.com, got: {ext:?}"
    );
}

#[test]
fn test_kotlin_parser_room_orm_and_retrofit() {
    let ws = TempWorkspace::new("kt_room_retrofit");
    ws.write(
        "build.gradle.kts",
        r#"dependencies {
    implementation("androidx.room:room-runtime:2.6.1")
    implementation("com.squareup.retrofit2:retrofit:2.11.0")
}
"#,
    );
    ws.write(
        "src/main/kotlin/com/example/db/TopicEntity.kt",
        r#"package com.example.db
import androidx.room.Entity
import androidx.room.PrimaryKey

@Entity(tableName = "topics")
data class TopicEntity(
    @PrimaryKey val id: String,
    val name: String
)
"#,
    );
    ws.write(
        "src/main/kotlin/com/example/db/TopicDao.kt",
        r#"package com.example.db
import androidx.room.Dao
import androidx.room.Query
import androidx.room.Insert
import androidx.room.Upsert
import kotlinx.coroutines.flow.Flow

@Dao
interface TopicDao {
    @Query(value = """
        SELECT * FROM topics
        WHERE id = :topicId
    """)
    fun getTopic(topicId: String): Flow<TopicEntity>

    @Query("DELETE FROM topics WHERE id IN (:ids)")
    suspend fun deleteTopics(ids: List<String>)

    @Insert
    suspend fun insertTopics(entities: List<TopicEntity>)

    @Upsert
    suspend fun upsertTopics(entities: List<TopicEntity>)
}
"#,
    );
    ws.write(
        "src/main/kotlin/com/example/db/AppDatabase.kt",
        r#"package com.example.db
import androidx.room.Database
import androidx.room.RoomDatabase

@Database(
    entities = [
        TopicEntity::class
    ],
    version = 1
)
abstract class AppDatabase : RoomDatabase() {
    abstract fun topicDao(): TopicDao
}
"#,
    );
    ws.write(
        "src/main/kotlin/com/example/network/NetworkApi.kt",
        r#"package com.example.network
import retrofit2.http.GET
import retrofit2.http.POST
import retrofit2.http.Query

interface ApiClient {
    @GET(value = "topics")
    suspend fun getTopics(@Query("id") id: String?): List<String>

    @POST("topics/sync")
    suspend fun syncTopics(): Boolean
}
"#,
    );

    let store = ws.scan();
    let tables = query_strings(&store, "MATCH (t:Table) RETURN t.name");
    assert!(tables.iter().any(|t| t == "topics"), "tables={tables:?}");

    let reads = query_strings(
        &store,
        "MATCH (fn:Function)-[:READS_FROM]->(t:Table {name: 'topics'}) RETURN fn.name",
    );
    assert!(
        reads.iter().any(|f| f == "getTopic"),
        "expected getTopic READS_FROM topics, got: {reads:?}"
    );

    let writes = query_strings(
        &store,
        "MATCH (fn:Function)-[:WRITES_TO]->(t:Table {name: 'topics'}) RETURN fn.name",
    );
    assert!(
        writes.iter().any(|f| f == "deleteTopics"),
        "expected deleteTopics WRITES_TO topics, got: {writes:?}"
    );

    let queries = query_strings(&store, "MATCH (q:Query) RETURN q.name");
    assert!(
        queries.len() >= 4,
        "expected >= 4 Query nodes for Room DAO, got: {queries:?}"
    );

    let dbs = query_pairs(
        &store,
        "MATCH (d:Database) RETURN d.name, coalesce(d.engine, '')",
    );
    assert!(
        dbs.iter().any(|(_, e)| e.eq_ignore_ascii_case("SQLite")),
        "expected RoomDatabase -> SQLite Database node, got: {dbs:?}"
    );

    let ext = query_pairs(
        &store,
        "MATCH (e:ExternalService) RETURN e.name, coalesce(e.method, '')",
    );
    assert!(
        ext.iter().any(|(n, _)| n.contains("topics")),
        "expected Retrofit ExternalService calls for topics, got: {ext:?}"
    );
}

#[test]
fn test_kotlin_parser_mybatis_mapper_and_queries() {
    let ws = TempWorkspace::new("kt_mybatis");
    ws.write(
        "pom.xml",
        r#"<project xmlns="http://maven.apache.org/POM/4.0.0">
    <groupId>io.realworld</groupId>
    <artifactId>realworld-mybatis</artifactId>
    <version>1.0.0</version>
</project>"#,
    );
    ws.write(
        "src/main/kotlin/io/realworld/infrastructure/mybatis/UserMapper.kt",
        r#"package io.realworld.infrastructure.mybatis

import org.apache.ibatis.annotations.Mapper
import org.apache.ibatis.annotations.Select
import org.apache.ibatis.annotations.Insert
import org.apache.ibatis.annotations.Update
import org.apache.ibatis.annotations.Delete
import org.apache.ibatis.annotations.SelectProvider
import org.apache.ibatis.annotations.Param

@Mapper
interface UserMapper {
    @Insert("""
        INSERT INTO users (id, email, username, password, bio, image)
        VALUES (#{user.id}, #{user.email}, #{user.username}, #{user.password}, #{user.bio}, #{user.image})
    """)
    fun insert(@Param("user") user: User)

    @Select("SELECT * FROM users WHERE id = #{id}")
    fun findById(@Param("id") id: String): User?

    @Update("UPDATE users SET email = #{user.email}, bio = #{user.bio} WHERE id = #{user.id}")
    fun update(@Param("user") user: User)

    @Delete("DELETE FROM users WHERE id = #{id}")
    fun delete(@Param("id") id: String)

    @SelectProvider(type = UserDynamicSqlProvider::class, method = "findUsers")
    fun findUsersDynamic(@Param("filter") filter: UserFilter): List<User>
}
"#,
    );

    let store = ws.scan();
    let types = query_strings(&store, "MATCH (t:Type) RETURN t.name");
    assert!(types.contains(&"UserMapper".to_string()), "types={types:?}");

    let queries = query_pairs(
        &store,
        "MATCH (q:Query) RETURN q.name, coalesce(q.raw_sql_preview, q.query_text, '')",
    );
    assert!(
        queries.len() >= 4,
        "expected MyBatis query nodes, got: {queries:?}"
    );
    assert!(
        queries.iter().any(|(n, qt)| n.contains("INSERT INTO users") || qt.contains("INSERT INTO users")),
        "expected INSERT INTO users query, got: {queries:?}"
    );
    assert!(
        queries.iter().any(|(n, qt)| n.contains("SELECT * FROM users") || qt.contains("SELECT * FROM users")),
        "expected SELECT * FROM users query, got: {queries:?}"
    );
    assert!(
        queries.iter().any(|(n, qt)| n.contains("UPDATE users SET") || qt.contains("UPDATE users SET")),
        "expected UPDATE users SET query, got: {queries:?}"
    );
    assert!(
        queries.iter().any(|(n, qt)| n.contains("DELETE FROM users") || qt.contains("DELETE FROM users")),
        "expected DELETE FROM users query, got: {queries:?}"
    );

    let reads = query_strings(
        &store,
        "MATCH (fn:Function)-[:READS_FROM]->(t:Table {name: 'users'}) RETURN fn.name",
    );
    assert!(reads.contains(&"findById".to_string()), "reads={reads:?}");

    let writes = query_strings(
        &store,
        "MATCH (fn:Function)-[:WRITES_TO]->(t:Table {name: 'users'}) RETURN fn.name",
    );
    assert!(writes.contains(&"insert".to_string()), "writes={writes:?}");
    assert!(writes.contains(&"update".to_string()), "writes={writes:?}");
    assert!(writes.contains(&"delete".to_string()), "writes={writes:?}");
}

#[test]
fn test_kotlin_parser_spring_web_controllers_and_endpoints() {
    let ws = TempWorkspace::new("kt_springweb");
    ws.write(
        "build.gradle.kts",
        r#"dependencies {
    implementation("org.springframework.boot:spring-boot-starter-web:3.3.0")
}
"#,
    );
    ws.write(
        "src/main/kotlin/io/realworld/web/ArticleController.kt",
        r#"package io.realworld.web

import org.springframework.web.bind.annotation.*
import org.springframework.http.ResponseEntity

@RestController
@RequestMapping("/articles")
class ArticleController(private val articleService: ArticleService) {

    @GetMapping
    fun getArticles(): ResponseEntity<ArticleListResponse> {
        return ResponseEntity.ok(articleService.list())
    }

    @PostMapping
    fun createArticle(@RequestBody request: NewArticleRequest): ResponseEntity<ArticleResponse> {
        return ResponseEntity.ok(articleService.create(request))
    }

    @GetMapping("/{slug}")
    fun getArticle(@PathVariable("slug") slug: String): ArticleResponse {
        return articleService.getBySlug(slug)
    }

    @DeleteMapping("/{slug}")
    fun deleteArticle(@PathVariable slug: String) {
        articleService.delete(slug)
    }
}
"#,
    );

    let store = ws.scan();
    let types = query_strings(&store, "MATCH (t:Type) RETURN t.name");
    assert!(types.contains(&"ArticleController".to_string()), "types={types:?}");

    let endpoints = query_pairs(
        &store,
        "MATCH (ep:Endpoint) RETURN coalesce(ep.http_method, ''), coalesce(ep.route, '')",
    );
    assert_eq!(endpoints.len(), 4, "expected 4 endpoints, got: {endpoints:?}");
    assert!(endpoints.iter().any(|(m, r)| m == "GET" && r == "/articles"), "got: {endpoints:?}");
    assert!(endpoints.iter().any(|(m, r)| m == "POST" && r == "/articles"), "got: {endpoints:?}");
    assert!(endpoints.iter().any(|(m, r)| m == "GET" && r == "/articles/{slug}"), "got: {endpoints:?}");
    assert!(endpoints.iter().any(|(m, r)| m == "DELETE" && r == "/articles/{slug}"), "got: {endpoints:?}");

    let exposed = query_strings(
        &store,
        "MATCH (fn:Function)-[:EXPOSES|HANDLES|TRIGGERS]-(ep:Endpoint) RETURN fn.name",
    );
    assert!(exposed.len() >= 4, "expected 4 handler links, got: {exposed:?}");
}

#[test]
fn test_kotlin_parser_database_detection_h2_and_mysql() {
    let ws = TempWorkspace::new("kt_h2_db");
    ws.write(
        "build.gradle.kts",
        r#"dependencies {
    implementation("org.springframework.boot:spring-boot-starter-jdbc:3.3.0")
}
"#,
    );
    ws.write(
        "src/main/kotlin/io/realworld/config/H2Config.kt",
        r#"package io.realworld.config

import org.springframework.context.annotation.Configuration
import org.springframework.context.annotation.Bean
import javax.sql.DataSource
import org.springframework.jdbc.datasource.DriverManagerDataSource

@Configuration
class DatabaseConfiguration {
    @Bean
    fun dataSource(): DataSource {
        val ds = DriverManagerDataSource()
        ds.setDriverClassName("org.h2.Driver")
        ds.url = "jdbc:h2:mem:realworld;DB_CLOSE_DELAY=-1"
        return ds
    }
}
"#,
    );

    let store = ws.scan();
    let dbs = query_pairs(
        &store,
        "MATCH (d:Database) RETURN d.name, coalesce(d.engine, '')",
    );
    assert!(
        dbs.iter().any(|(n, e)| e.eq_ignore_ascii_case("h2") || n.to_ascii_lowercase().contains("h2")),
        "expected H2 Database node, got: {dbs:?}"
    );

    let uses_db = query_strings(
        &store,
        "MATCH ()-[:USES_DB]->(d:Database) RETURN d.name",
    );
    assert!(!uses_db.is_empty(), "expected USES_DB edge to H2 database");
}
