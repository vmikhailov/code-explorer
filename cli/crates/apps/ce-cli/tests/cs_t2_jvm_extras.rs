//! Tier-2 JVM Extras test suites ported from `code-explorer-cs/cli/tests`:
//! - `JavaParserTests.cs` (5 tests)
//! - `JavaMessagingTests.cs` (3 tests)
//! - `JavaLegacyEeParsersTests.cs` (1 test)
//! - `DubboParserTests.cs` (5 tests)
//! - `QuarkusParserTests.cs` (3 tests)
//! - `MyBatisXmlMapperParserTests.cs` (2 tests)

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::LazyLock;
use std::sync::atomic::{AtomicU64, Ordering};

use ce_indexing::{IndexOptions, IndexerV2, SemanticsRegistry};
use ce_parser_common::CommonPlatform;
use ce_parser_infra::InfraPlatform;
use ce_parser_infra::openapi::OpenApiParser;
use ce_parser_jvm::JvmPlatform;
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
    parsers.register_platform(&InfraPlatform);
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
            "ce2_t2_jvmx_{tag}_{}_{}",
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
// JavaParserTests.cs (5 tests)
// ============================================================================

#[test]
fn test_java_parser_project_detection_maven() {
    let ws = TempWorkspace::new("java_maven_proj");
    ws.write(
        "pom.xml",
        r#"<?xml version="1.0" encoding="UTF-8"?>
<project xmlns="http://maven.apache.org/POM/4.0.0">
    <modelVersion>4.0.0</modelVersion>
    <parent>
        <groupId>org.springframework.boot</groupId>
        <artifactId>spring-boot-starter-parent</artifactId>
        <version>3.2.0</version>
        <relativePath/>
    </parent>
    <groupId>com.example</groupId>
    <artifactId>demo-service</artifactId>
    <version>1.0.0-SNAPSHOT</version>
    <name>demo-service</name>
    <dependencies>
        <dependency>
            <groupId>org.springframework.boot</groupId>
            <artifactId>spring-boot-starter-web</artifactId>
        </dependency>
        <dependency>
            <groupId>org.springframework.boot</groupId>
            <artifactId>spring-boot-starter-data-jpa</artifactId>
        </dependency>
        <dependency>
            <groupId>org.postgresql</groupId>
            <artifactId>postgresql</artifactId>
            <scope>runtime</scope>
        </dependency>
        <dependency>
            <groupId>org.springframework.kafka</groupId>
            <artifactId>spring-kafka</artifactId>
        </dependency>
    </dependencies>
</project>"#,
    );

    let store = ws.scan();
    let projects = query_pairs(
        &store,
        "MATCH (p:Project) RETURN p.name, coalesce(p.project_type, '')",
    );
    assert!(
        projects.iter().any(|(n, pt)| n == "demo-service" && pt == "maven"),
        "expected maven project demo-service, got: {projects:?}"
    );

    let pkgs = query_strings(
        &store,
        "MATCH (p:Project {name: 'demo-service'})-[:DEPENDS_ON]->(pkg:Package) RETURN pkg.name",
    );
    assert!(pkgs.contains(&"org.springframework.boot:spring-boot-starter-web".to_string()), "pkgs={pkgs:?}");
    assert!(pkgs.contains(&"org.postgresql:postgresql".to_string()), "pkgs={pkgs:?}");
    assert!(pkgs.contains(&"org.springframework.kafka:spring-kafka".to_string()), "pkgs={pkgs:?}");
}

#[test]
fn test_java_parser_project_detection_gradle() {
    let ws = TempWorkspace::new("java_gradle_proj");
    ws.write("settings.gradle", "rootProject.name = 'gradle-demo-service'\n");
    ws.write(
        "build.gradle",
        r#"plugins {
    id 'java'
    id 'org.springframework.boot' version '3.2.0'
}

group = 'com.example.gradle'
version = '2.1.0'

repositories {
    mavenCentral()
}

dependencies {
    implementation 'org.springframework.boot:spring-boot-starter-web:3.2.0'
    implementation 'org.postgresql:postgresql:42.6.0'
    implementation 'redis.clients:jedis:5.1.0'
    testImplementation 'org.springframework.boot:spring-boot-starter-test'
}
"#,
    );

    let store = ws.scan();
    let projects = query_pairs(
        &store,
        "MATCH (p:Project) RETURN p.name, coalesce(p.project_type, '')",
    );
    assert!(
        projects.iter().any(|(_, pt)| pt.starts_with("gradle")),
        "expected gradle project, got: {projects:?}"
    );

    let pkgs = query_strings(
        &store,
        "MATCH (p:Project)-[:DEPENDS_ON]->(pkg:Package) RETURN pkg.name",
    );
    assert!(pkgs.contains(&"org.springframework.boot:spring-boot-starter-web".to_string()), "pkgs={pkgs:?}");
    assert!(pkgs.contains(&"org.postgresql:postgresql".to_string()), "pkgs={pkgs:?}");
    assert!(pkgs.contains(&"redis.clients:jedis".to_string()), "pkgs={pkgs:?}");
}

#[test]
fn test_java_parser_user_controller_syntactic_and_semantic() {
    let ws = TempWorkspace::new("java_user_ctrl");
    ws.write(
        "pom.xml",
        r#"<project xmlns="http://maven.apache.org/POM/4.0.0">
    <groupId>com.example</groupId>
    <artifactId>demo</artifactId>
    <version>1.0.0</version>
</project>"#,
    );
    ws.write(
        "src/main/java/com/example/demo/controller/UserController.java",
        r#"package com.example.demo.controller;

import org.springframework.web.bind.annotation.*;
import org.springframework.http.ResponseEntity;
import java.util.List;

@RestController
@RequestMapping("/api/v1/users")
public class UserController {

    private final UserService userService;

    public UserController(UserService userService) {
        this.userService = userService;
    }

    @GetMapping
    public List<User> getAllUsers() {
        return userService.findAll();
    }

    @GetMapping("/{id}")
    public ResponseEntity<User> getUserById(@PathVariable("id") Long id) {
        return ResponseEntity.ok(userService.findById(id));
    }

    @PostMapping
    public ResponseEntity<User> createUser(@RequestBody User user) {
        User created = userService.save(user);
        return ResponseEntity.ok(created);
    }

    @DeleteMapping("/{id}")
    public ResponseEntity<Void> deleteUser(@PathVariable("id") Long id) {
        userService.deleteById(id);
        return ResponseEntity.noContent().build();
    }
}
"#,
    );

    let store = ws.scan();
    let types = query_strings(&store, "MATCH (t:Type) RETURN t.name");
    assert!(types.contains(&"UserController".to_string()), "types={types:?}");

    let fns = query_strings(&store, "MATCH (f:Function) RETURN f.name");
    assert!(fns.contains(&"getAllUsers".to_string()), "fns={fns:?}");
    assert!(fns.contains(&"getUserById".to_string()), "fns={fns:?}");
    assert!(fns.contains(&"createUser".to_string()), "fns={fns:?}");
    assert!(fns.contains(&"deleteUser".to_string()), "fns={fns:?}");

    let eps = query_pairs(
        &store,
        "MATCH (ep:Endpoint) RETURN coalesce(ep.http_method, ''), coalesce(ep.route, '')",
    );
    assert!(
        eps.iter().any(|(m, r)| m == "GET" && (r == "/api/v1/users" || r == "/")),
        "expected GET /api/v1/users endpoint, got: {eps:?}"
    );
    assert!(
        eps.iter().any(|(m, r)| m == "GET" && r.contains("{id}")),
        "expected GET /api/v1/users/{{id}} endpoint, got: {eps:?}"
    );
}

#[test]
fn test_java_parser_user_repository_embedded_sql() {
    let ws = TempWorkspace::new("java_user_repo_sql");
    ws.write(
        "pom.xml",
        r#"<project xmlns="http://maven.apache.org/POM/4.0.0">
    <groupId>com.example</groupId>
    <artifactId>demo</artifactId>
    <version>1.0.0</version>
</project>"#,
    );
    ws.write(
        "src/main/java/com/example/demo/repository/UserRepository.java",
        r#"package com.example.demo.repository;

import org.springframework.data.jpa.repository.JpaRepository;
import org.springframework.data.jpa.repository.Query;
import org.springframework.data.repository.query.Param;
import org.springframework.stereotype.Repository;
import java.util.List;
import java.util.Optional;

@Repository
public interface UserRepository extends JpaRepository<User, Long> {

    Optional<User> findByEmail(String email);

    @Query("SELECT u FROM users u WHERE u.status = :status AND u.active = true")
    List<User> findActiveUsersByStatus(@Param("status") String status);

    @Query(value = "SELECT * FROM users WHERE deleted_at IS NULL ORDER BY created_at DESC LIMIT 10", nativeQuery = true)
    List<User> findTop10RecentUsers();
}
"#,
    );

    let store = ws.scan();
    let types = query_strings(&store, "MATCH (t:Type) RETURN t.name");
    assert!(types.contains(&"UserRepository".to_string()), "types={types:?}");

    let queries = query_pairs(
        &store,
        "MATCH (q:Query) RETURN q.name, coalesce(q.raw_sql_preview, q.query_text, '')",
    );
    assert!(
        queries
            .iter()
            .any(|(n, qt)| n.to_ascii_lowercase().contains("users") || qt.to_ascii_lowercase().contains("users")),
        "expected @Query embedded SQL referencing users, got: {queries:?}"
    );

    let tables = query_strings(&store, "MATCH (t:Table) RETURN t.name");
    assert!(
        tables.iter().any(|t| t.eq_ignore_ascii_case("users")),
        "expected Table 'users' from @Query SQL, got: {tables:?}"
    );
}

#[test]
fn test_java_parser_order_service_kafka_and_http() {
    let ws = TempWorkspace::new("java_order_svc");
    ws.write(
        "pom.xml",
        r#"<project xmlns="http://maven.apache.org/POM/4.0.0">
    <groupId>com.example</groupId>
    <artifactId>demo</artifactId>
    <version>1.0.0</version>
</project>"#,
    );
    ws.write(
        "src/main/java/com/example/demo/service/OrderService.java",
        r#"package com.example.demo.service;

import org.springframework.stereotype.Service;
import org.springframework.transaction.annotation.Transactional;
import org.springframework.kafka.core.KafkaTemplate;
import java.net.http.HttpClient;
import java.net.http.HttpRequest;
import java.net.http.HttpResponse;
import java.net.URI;

@Service
public class OrderService {

    private final OrderRepository orderRepository;
    private final KafkaTemplate<String, String> kafkaTemplate;
    private final HttpClient httpClient;

    public OrderService(OrderRepository orderRepository, KafkaTemplate<String, String> kafkaTemplate) {
        this.orderRepository = orderRepository;
        this.kafkaTemplate = kafkaTemplate;
        this.httpClient = HttpClient.newHttpClient();
    }

    @Transactional
    public Order placeOrder(Order order) {
        Order saved = orderRepository.save(order);
        kafkaTemplate.send("orders.created", String.valueOf(saved.getId()));
        return saved;
    }

    public void verifyPayment(String orderId) throws Exception {
        HttpRequest request = HttpRequest.newBuilder()
                .uri(URI.create("https://api.payment-gateway.com/v1/verify/" + orderId))
                .GET()
                .build();
        httpClient.send(request, HttpResponse.BodyHandlers.ofString());
    }
}
"#,
    );

    let store = ws.scan();
    let types = query_strings(&store, "MATCH (t:Type) RETURN t.name");
    assert!(types.contains(&"OrderService".to_string()), "types={types:?}");

    let fns = query_strings(&store, "MATCH (f:Function) RETURN f.name");
    assert!(fns.contains(&"placeOrder".to_string()), "fns={fns:?}");
    assert!(fns.contains(&"verifyPayment".to_string()), "fns={fns:?}");

    let topics = query_strings(&store, "MATCH (t:Topic) RETURN t.name");
    assert!(
        topics.iter().any(|t| t.contains("orders.created")),
        "expected orders.created Topic, got: {topics:?}"
    );

    let ext = query_strings(&store, "MATCH (e:ExternalService) RETURN e.name");
    assert!(
        ext.iter().any(|e| e.contains("api.payment-gateway.com")),
        "expected api.payment-gateway.com ExternalService, got: {ext:?}"
    );
}

// ============================================================================
// JavaMessagingTests.cs (3 tests)
// ============================================================================

#[test]
fn spring_kafka_listener_and_template_extracts_entry_point_and_references() {
    let ws = TempWorkspace::new("java_kafka");
    ws.write(
        "pom.xml",
        r#"<project xmlns="http://maven.apache.org/POM/4.0.0">
    <groupId>com.example</groupId>
    <artifactId>kafka-app</artifactId>
    <version>1.0.0</version>
</project>"#,
    );
    ws.write(
        "src/main/java/com/example/OrderConsumer.java",
        r#"package com.example;

import org.springframework.kafka.annotation.KafkaListener;
import org.springframework.kafka.core.KafkaTemplate;

public class OrderConsumer {
    private KafkaTemplate<String, String> template;

    @KafkaListener(topics = "orders-topic")
    public void handleOrder(String message) {
        template.send("order-confirmations", message);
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
            .any(|(k, n)| k == "message-consumer" && n.contains("orders-topic")),
        "expected Kafka message-consumer EntryPoint for orders-topic, got: {entry_points:?}"
    );

    let subs = query_strings(
        &store,
        "MATCH ()-[:SUBSCRIBES_TO]->(t:Topic) RETURN t.name",
    );
    assert!(
        subs.iter().any(|t| t.contains("orders-topic")),
        "expected SUBSCRIBES_TO orders-topic, got: {subs:?}"
    );

    let pubs = query_strings(
        &store,
        "MATCH ()-[:PUBLISHES_TO]->(t:Topic) RETURN t.name",
    );
    assert!(
        pubs.iter().any(|t| t.contains("order-confirmations")),
        "expected PUBLISHES_TO order-confirmations, got: {pubs:?}"
    );

    let triggers = query_pairs(
        &store,
        "MATCH (ep:EntryPoint)-[:TRIGGERS]->(fn:Function) RETURN ep.name, fn.name",
    );
    assert!(
        triggers.iter().any(|(_, f)| f == "handleOrder"),
        "expected EntryPoint -[:TRIGGERS]-> handleOrder, got: {triggers:?}"
    );
}

#[test]
fn spring_rabbitmq_listener_and_template_extracts_entry_point_and_references() {
    let ws = TempWorkspace::new("java_rabbitmq");
    ws.write(
        "pom.xml",
        r#"<project xmlns="http://maven.apache.org/POM/4.0.0">
    <groupId>com.example</groupId>
    <artifactId>rabbit-app</artifactId>
    <version>1.0.0</version>
</project>"#,
    );
    ws.write(
        "src/main/java/com/example/OrderRabbitConsumer.java",
        r#"package com.example;

import org.springframework.amqp.rabbit.annotation.RabbitListener;
import org.springframework.amqp.rabbit.core.RabbitTemplate;

public class OrderRabbitConsumer {
    private RabbitTemplate rabbitTemplate;

    @RabbitListener(queues = "incoming-orders-queue")
    public void onOrder(String data) {
        rabbitTemplate.convertAndSend("orders-exchange", "order-shipped", data);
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
            .any(|(k, n)| k == "message-consumer" && n.contains("incoming-orders-queue")),
        "expected RabbitMQ message-consumer EntryPoint for incoming-orders-queue, got: {entry_points:?}"
    );

    let subs = query_strings(
        &store,
        "MATCH ()-[:SUBSCRIBES_TO]->(t:Topic) RETURN t.name",
    );
    assert!(
        subs.iter().any(|t| t.contains("incoming-orders-queue")),
        "expected SUBSCRIBES_TO incoming-orders-queue, got: {subs:?}"
    );

    let pubs = query_strings(
        &store,
        "MATCH ()-[:PUBLISHES_TO]->(t:Topic) RETURN t.name",
    );
    assert!(
        pubs.iter().any(|t| t.contains("order-shipped") || t.contains("orders-exchange")),
        "expected PUBLISHES_TO order-shipped, got: {pubs:?}"
    );

    let triggers = query_pairs(
        &store,
        "MATCH (ep:EntryPoint)-[:TRIGGERS]->(fn:Function) RETURN ep.name, fn.name",
    );
    assert!(
        triggers.iter().any(|(_, f)| f == "onOrder"),
        "expected EntryPoint -[:TRIGGERS]-> onOrder, got: {triggers:?}"
    );
}

#[test]
fn spring_kafka_streams_extracts_publish_and_subscribe_references() {
    let ws = TempWorkspace::new("java_kafka_streams");
    ws.write(
        "pom.xml",
        r#"<project xmlns="http://maven.apache.org/POM/4.0.0">
    <groupId>com.example</groupId>
    <artifactId>streams-app</artifactId>
    <version>1.0.0</version>
</project>"#,
    );
    ws.write(
        "src/main/java/com/example/OrderStreamProcessor.java",
        r#"package com.example;

import org.apache.kafka.streams.StreamsBuilder;
import org.apache.kafka.streams.kstream.KStream;

public class OrderStreamProcessor {
    public KStream<String, String> process(StreamsBuilder builder) {
        KStream<String, String> stream = builder.stream("payment-orders");
        stream.to("orders");
        return stream;
    }
}
"#,
    );

    let store = ws.scan();
    let subs = query_strings(
        &store,
        "MATCH ()-[:SUBSCRIBES_TO]->(t:Topic) RETURN t.name",
    );
    assert!(
        subs.iter().any(|t| t.contains("payment-orders")),
        "expected SUBSCRIBES_TO payment-orders, got: {subs:?}"
    );

    let pubs = query_strings(
        &store,
        "MATCH ()-[:PUBLISHES_TO]->(t:Topic) RETURN t.name",
    );
    assert!(
        pubs.iter().any(|t| t.contains("orders")),
        "expected PUBLISHES_TO orders, got: {pubs:?}"
    );
}

// ============================================================================
// JavaLegacyEeParsersTests.cs (1 test)
// ============================================================================

#[test]
fn legacy_java_ee_stack_extracts_liquibase_tables_seam_endpoints_and_facelets_el_bindings() {
    let ws = TempWorkspace::new("legacy_ee");
    ws.write(
        "pom.xml",
        r#"<project xmlns="http://maven.apache.org/POM/4.0.0">
  <modelVersion>4.0.0</modelVersion>
  <groupId>com.legacy</groupId>
  <artifactId>legacy-ee-app</artifactId>
  <version>1.0.0</version>
  <dependencies>
    <dependency>
      <groupId>org.jboss.seam</groupId>
      <artifactId>jboss-seam</artifactId>
      <version>2.3.1.Final</version>
    </dependency>
    <dependency>
      <groupId>org.liquibase</groupId>
      <artifactId>liquibase-core</artifactId>
      <version>4.25.0</version>
    </dependency>
    <dependency>
      <groupId>org.hibernate</groupId>
      <artifactId>hibernate-core</artifactId>
      <version>4.2.0.Final</version>
    </dependency>
    <dependency>
      <groupId>com.google.gwt</groupId>
      <artifactId>gwt-user</artifactId>
      <version>2.8.2</version>
    </dependency>
  </dependencies>
</project>"#,
    );
    ws.write(
        "src/main/java/com/legacy/HDocument.java",
        r#"package com.legacy;
import javax.persistence.Entity;

@Entity
public class HDocument {
    private Long id;
}
"#,
    );
    ws.write(
        "src/main/java/com/legacy/DocumentDAO.java",
        r#"package com.legacy;

public class DocumentDAO extends AbstractDAOImpl<HDocument, Long> {
}
"#,
    );
    ws.write(
        "src/main/java/com/legacy/DocumentServiceImpl.java",
        r#"package com.legacy;
import org.jboss.seam.annotations.In;
import org.jboss.seam.annotations.Name;

@Name("documentService")
public class DocumentServiceImpl {
    @In
    private DocumentDAO documentDAO;

    public HDocument saveDocument(HDocument document) {
        return documentDAO.makePersistent(document);
    }
}
"#,
    );
    ws.write(
        "src/main/java/com/legacy/HomePageAction.java",
        r#"package com.legacy;
import org.jboss.seam.annotations.In;
import org.jboss.seam.annotations.Name;
import org.jboss.seam.annotations.Observer;
import org.jboss.seam.annotations.RaiseEvent;
import org.jboss.seam.core.Events;

@Name("homePage")
public class HomePageAction {
    @In
    private UserSession userSession;

    @Observer("user.loggedIn")
    public void onLogin() {
        Events.instance().raiseEvent("home.refreshed");
    }

    @RaiseEvent("home.updated")
    public String getHtml() {
        return "<p>Hello</p>";
    }

    public int getTotalDocuments() {
        return 42;
    }
}
"#,
    );
    ws.write(
        "src/main/resources/db/changelogs/db.changelog-1.0.xml",
        r#"<?xml version="1.0" encoding="UTF-8"?>
<databaseChangeLog xmlns="http://www.liquibase.org/xml/ns/dbchangelog">
  <changeSet id="1" author="dev">
    <createTable tableName="HAccount">
      <column name="id" type="bigint" />
    </createTable>
    <addColumn tableName="HProjectIteration">
      <column name="requireReview" type="boolean" />
    </addColumn>
    <addForeignKeyConstraint baseTableName="HProjectIteration" referencedTableName="HAccount" />
    <sql>UPDATE HTextFlowTarget SET translated_by_id = 1;</sql>
  </changeSet>
</databaseChangeLog>"#,
    );
    ws.write(
        "src/main/webapp/WEB-INF/pages.xml",
        r##"<pages xmlns="http://jboss.org/schema/seam/pages">
  <page view-id="/home.xhtml" action="#{homePage.getHtml}">
    <navigation>
      <redirect view-id="/dashboard.xhtml" />
    </navigation>
  </page>
</pages>"##,
    );
    ws.write(
        "src/main/webapp/WEB-INF/urlrewrite.xml",
        r#"<urlrewrite>
  <rule>
    <from>^/project/view/([^/]+)$</from>
    <to>/project/project.seam?slug=$1</to>
  </rule>
</urlrewrite>"#,
    );
    ws.write(
        "src/main/webapp/WEB-INF/components.xml",
        r#"<components xmlns="http://jboss.org/schema/seam/components">
  <component name="homePage" class="com.legacy.HomePageAction" />
</components>"#,
    );
    ws.write(
        "src/main/webapp/home.xhtml",
        r##"<ui:composition xmlns="http://www.w3.org/1999/xhtml"
  xmlns:ui="http://java.sun.com/jsf/facelets"
  xmlns:h="http://java.sun.com/jsf/html"
  template="/WEB-INF/template/layout.xhtml">
  <h:outputText value="#{homePage.getHtml}" />
  <span class="badge">#{homePage.totalDocuments}</span>
  <h:link value="#{msgs['jsf.Edit']}" outcome="/edit_home.xhtml" />
</ui:composition>"##,
    );
    ws.write(
        "src/main/java/com/legacy/App.gwt.xml",
        r#"<module rename-to="legacy">
  <inherits name="com.google.gwt.user.User" />
  <entry-point class="com.legacy.HomePageAction" />
</module>"#,
    );
    ws.write(
        "src/main/java/com/legacy/HomePageAction.ui.xml",
        r#"<ui:UiBinder xmlns:ui="urn:ui:com.google.gwt.uibinder"
  xmlns:g="urn:import:com.google.gwt.user.client.ui">
  <g:HTMLPanel />
</ui:UiBinder>"#,
    );
    ws.write(
        "src/main/java/com/legacy/SetupScript.groovy",
        r#"import com.legacy.HomePageAction

class SetupHelper {
    def runSetup() {
        println("ok")
    }
}
"#,
    );

    let store = ws.scan();

    // 1. Liquibase tables & queries extracted
    let tables = query_strings(&store, "MATCH (t:Table) RETURN t.name");
    assert!(tables.iter().any(|t| t == "HAccount"), "tables={tables:?}");
    assert!(tables.iter().any(|t| t == "HProjectIteration"), "tables={tables:?}");
    assert!(tables.iter().any(|t| t == "HTextFlowTarget"), "tables={tables:?}");

    // 2. Seam pages.xml + urlrewrite.xml endpoints extracted
    let endpoints = query_strings(&store, "MATCH (e:Endpoint) RETURN e.name");
    assert!(endpoints.iter().any(|e| e.contains("/home.xhtml")), "endpoints={endpoints:?}");
    assert!(endpoints.iter().any(|e| e.contains("/project/view/")), "endpoints={endpoints:?}");

    // 3. Seam events (Topic) extracted from @Observer / @RaiseEvent / Events.raiseEvent
    let topics = query_strings(&store, "MATCH (t:Topic) RETURN t.name");
    assert!(topics.iter().any(|t| t.ends_with("user.loggedIn")), "topics={topics:?}");
    assert!(topics.iter().any(|t| t.ends_with("home.updated")), "topics={topics:?}");
    assert!(topics.iter().any(|t| t.ends_with("home.refreshed")), "topics={topics:?}");

    // 4. Facelets .xhtml links to Seam @Name bean and resolves JavaBean property
    let xhtml_calls = query_strings(
        &store,
        "MATCH (v)-[:DECLARED_IN]->(f:File {name: 'home.xhtml'}), (v)-[:CALLS]->(fn:Function) RETURN fn.name",
    );
    assert!(
        xhtml_calls.iter().any(|n| n.ends_with("getTotalDocuments")),
        "expected home.xhtml -> getTotalDocuments, got: {xhtml_calls:?}"
    );

    let xhtml_uses = query_strings(
        &store,
        "MATCH (v)-[:DECLARED_IN]->(f:File {name: 'home.xhtml'}), (v)-[:USES_TYPE|DEPENDS_ON]->(t:Type) RETURN t.name",
    );
    assert!(
        xhtml_uses.iter().any(|n| n == "HomePageAction"),
        "expected home.xhtml -> HomePageAction, got: {xhtml_uses:?}"
    );

    // 5. components.xml links to component class
    let comp_uses = query_strings(
        &store,
        "MATCH (f:File)-[:USES_TYPE|DEPENDS_ON]->(t:Type) WHERE f.name = 'components.xml' RETURN t.name",
    );
    assert!(
        comp_uses.iter().any(|n| n == "HomePageAction"),
        "expected components.xml -> HomePageAction, got: {comp_uses:?}"
    );

    // 6. Hibernate GenericDAO write lineage (documentDAO.makePersistent -> WRITES_TO HDocument)
    let doc_writers = query_strings(
        &store,
        "MATCH (w)-[:WRITES_TO]->(t:Table) WHERE t.name = 'HDocument' OR t.name = 'hdocument' RETURN w.name",
    );
    assert!(
        doc_writers
            .iter()
            .any(|n| n.contains("saveDocument") || n.contains("DocumentDAO")),
        "expected WRITES_TO HDocument from saveDocument/DocumentDAO, got: {doc_writers:?}"
    );

    // 7. GWT (.ui.xml) and Groovy (.groovy) parsed and linked
    let uibinder_links = query_strings(
        &store,
        "MATCH (f:File)-[:USES_TYPE|DEPENDS_ON]->(t:Type) WHERE f.name = 'HomePageAction.ui.xml' RETURN t.name",
    );
    assert!(
        uibinder_links.iter().any(|n| n == "HomePageAction"),
        "expected HomePageAction.ui.xml -> HomePageAction, got: {uibinder_links:?}"
    );

    let groovy_types = query_strings(
        &store,
        "MATCH (t:Type) WHERE t.name = 'SetupHelper' RETURN t.name",
    );
    assert!(!groovy_types.is_empty(), "expected Groovy Type SetupHelper");
}

// ============================================================================
// DubboParserTests.cs (5 tests)
// ============================================================================

#[test]
fn test_dubbo_provider_generates_rpc_endpoints() {
    let ws = TempWorkspace::new("dubbo_provider");
    ws.write(
        "pom.xml",
        r#"<project xmlns="http://maven.apache.org/POM/4.0.0">
    <groupId>com.example</groupId>
    <artifactId>provider</artifactId>
    <version>1.0.0</version>
</project>"#,
    );
    ws.write(
        "src/main/java/com/example/dubbo/DemoServiceImpl.java",
        r#"package com.example.dubbo;

import org.apache.dubbo.config.annotation.DubboService;

@DubboService
public class DemoServiceImpl implements DemoService {
    @Override
    public String sayHello(String name) {
        return "Hello " + name;
    }

    @Override
    public String sayGoodbye(String name) {
        return "Bye " + name;
    }
}
"#,
    );

    let store = ws.scan();
    let eps = query_triples(
        &store,
        "MATCH (e:Endpoint) RETURN e.name, coalesce(e.route, ''), coalesce(e.protocol, '')",
    );
    assert_eq!(eps.len(), 2, "expected 2 Dubbo RPC endpoints, got: {eps:?}");
    assert!(
        eps.iter().any(|(_, r, p)| r == "/DemoService/sayHello" && p.eq_ignore_ascii_case("dubbo")),
        "expected /DemoService/sayHello dubbo endpoint, got: {eps:?}"
    );
    assert!(
        eps.iter().any(|(_, r, p)| r == "/DemoService/sayGoodbye" && p.eq_ignore_ascii_case("dubbo")),
        "expected /DemoService/sayGoodbye dubbo endpoint, got: {eps:?}"
    );
}

#[test]
fn test_dubbo_consumer_generates_external_service_and_calls() {
    let ws = TempWorkspace::new("dubbo_consumer");
    ws.write(
        "pom.xml",
        r#"<project xmlns="http://maven.apache.org/POM/4.0.0">
    <groupId>com.example</groupId>
    <artifactId>consumer</artifactId>
    <version>1.0.0</version>
</project>"#,
    );
    ws.write(
        "src/main/java/com/example/dubbo/Task.java",
        r#"package com.example.dubbo;

import org.apache.dubbo.config.annotation.DubboReference;
import org.springframework.stereotype.Component;

@Component
public class Task {
    @DubboReference
    private DemoService demoService;

    public void run() {
        var res = demoService.sayHello("world");
    }
}
"#,
    );

    let store = ws.scan();
    let exts = query_triples(
        &store,
        "MATCH (e:ExternalService) RETURN e.name, coalesce(e.protocol, ''), coalesce(e.target, '')",
    );
    assert!(
        exts.iter()
            .any(|(n, p, t)| p.eq_ignore_ascii_case("dubbo")
                && (n.to_ascii_lowercase().contains("demoservice") || t.to_ascii_lowercase().contains("demoservice"))),
        "expected Dubbo ExternalService for DemoService, got: {exts:?}"
    );
}

#[test]
fn test_dubbo_triple_protocol_detection() {
    let ws = TempWorkspace::new("dubbo_triple");
    ws.write(
        "pom.xml",
        r#"<project xmlns="http://maven.apache.org/POM/4.0.0">
    <groupId>com.example</groupId>
    <artifactId>provider</artifactId>
    <version>1.0.0</version>
</project>"#,
    );
    ws.write(
        "src/main/java/com/example/dubbo/GreeterImpl.java",
        r#"package com.example.dubbo;

import org.apache.dubbo.config.annotation.DubboService;

@DubboService(protocol = "tri")
public class GreeterImpl extends GreeterImplBase {
    public GreeterReply greet(GreeterRequest request) {
        return null;
    }
}
"#,
    );

    let store = ws.scan();
    let eps = query_triples(
        &store,
        "MATCH (e:Endpoint) RETURN e.name, coalesce(e.route, ''), coalesce(e.protocol, '')",
    );
    assert_eq!(eps.len(), 1, "expected 1 Triple endpoint, got: {eps:?}");
    assert_eq!(eps[0].1, "/Greeter/greet");
    assert_eq!(eps[0].2, "TRI");
}

#[test]
fn test_dubbo_late_binding_matches_consumer_to_provider() {
    let ws = TempWorkspace::new("dubbo_late_binding");
    ws.write(
        "dubbo-provider/pom.xml",
        r#"<project xmlns="http://maven.apache.org/POM/4.0.0">
    <groupId>com.example</groupId>
    <artifactId>dubbo-provider</artifactId>
    <version>1.0.0</version>
</project>"#,
    );
    ws.write(
        "dubbo-provider/src/main/java/com/example/dubbo/DemoServiceImpl.java",
        r#"package com.example.dubbo;

import org.apache.dubbo.config.annotation.DubboService;

@DubboService
public class DemoServiceImpl implements DemoService {
    public String sayHello(String name) { return "Hello"; }
}
"#,
    );
    ws.write(
        "dubbo-consumer/pom.xml",
        r#"<project xmlns="http://maven.apache.org/POM/4.0.0">
    <groupId>com.example</groupId>
    <artifactId>dubbo-consumer</artifactId>
    <version>1.0.0</version>
</project>"#,
    );
    ws.write(
        "dubbo-consumer/src/main/java/com/example/dubbo/Task.java",
        r#"package com.example.dubbo;

import org.apache.dubbo.config.annotation.DubboReference;

public class Task {
    @DubboReference
    private DemoService demoService;

    public void run() {
        demoService.sayHello("world");
    }
}
"#,
    );

    let store = ws.scan();
    let links = query_pairs(
        &store,
        "MATCH (caller)-[:CALLS_ENDPOINT]->(ep:Endpoint) RETURN caller.name, coalesce(ep.route, ep.name)",
    );
    assert!(
        links.iter().any(|(_, r)| r.contains("/DemoService/sayHello")),
        "expected Dubbo consumer -> /DemoService/sayHello CALLS_ENDPOINT, got: {links:?}"
    );
}

#[test]
fn test_dubbo_xml_config_parser() {
    let ws = TempWorkspace::new("dubbo_xml");
    ws.write(
        "pom.xml",
        r#"<project xmlns="http://maven.apache.org/POM/4.0.0">
    <groupId>com.example</groupId>
    <artifactId>dubbo-xml</artifactId>
    <version>1.0.0</version>
</project>"#,
    );
    ws.write(
        "src/main/resources/dubbo-config.xml",
        r#"<?xml version="1.0" encoding="UTF-8"?>
<beans xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance"
       xmlns:dubbo="http://dubbo.apache.org/schema/dubbo"
       xmlns="http://www.springframework.org/schema/beans">
    <dubbo:service interface="org.apache.dubbo.samples.GreetingService" ref="greetingService"/>
    <dubbo:reference id="greetingService" interface="org.apache.dubbo.samples.GreetingService"/>
</beans>"#,
    );

    let store = ws.scan();
    let eps = query_pairs(
        &store,
        "MATCH (e:Endpoint) RETURN e.name, coalesce(e.route, '')",
    );
    assert!(
        eps.iter().any(|(n, r)| n.contains("GreetingService") || r == "/GreetingService"),
        "expected Dubbo XML service Endpoint for GreetingService, got: {eps:?}"
    );

    let exts = query_pairs(
        &store,
        "MATCH (e:ExternalService) RETURN e.name, coalesce(e.protocol, '')",
    );
    assert!(
        exts.iter().any(|(n, p)| n.contains("GreetingService") && p.eq_ignore_ascii_case("dubbo")),
        "expected Dubbo XML reference ExternalService for GreetingService, got: {exts:?}"
    );
}

// ============================================================================
// QuarkusParserTests.cs (3 tests)
// ============================================================================

#[test]
fn test_quarkus_jaxrs_and_websocket_endpoints() {
    let ws = TempWorkspace::new("quarkus_jaxrs");
    ws.write(
        "pom.xml",
        r#"<project xmlns="http://maven.apache.org/POM/4.0.0">
    <groupId>io.quarkus</groupId>
    <artifactId>heroes-api</artifactId>
    <version>1.0.0</version>
</project>"#,
    );
    ws.write(
        "src/main/java/io/quarkus/sample/HeroesResource.java",
        r#"package io.quarkus.sample;

import jakarta.ws.rs.GET;
import jakarta.ws.rs.POST;
import jakarta.ws.rs.Path;
import io.quarkus.websockets.next.WebSocket;

@Path("/api/heroes")
public class HeroesResource {
    @GET
    @Path("/random")
    public String getRandomHero() {
        return "Superman";
    }

    @GET
    public String getAllHeroes() {
        return "All";
    }

    @POST
    @Path("/create")
    public void createHero(String hero) {
    }
}

@WebSocket(path = "/stats/team")
public class TeamStatsWebSocket {
}
"#,
    );

    let store = ws.scan();
    let eps = query_pairs(
        &store,
        "MATCH (e:Endpoint) RETURN coalesce(e.http_method, ''), coalesce(e.route, '')",
    );
    assert_eq!(eps.len(), 4, "expected 4 Quarkus endpoints, got: {eps:?}");
    assert!(eps.iter().any(|(m, r)| m == "GET" && r == "/api/heroes/random"), "eps={eps:?}");
    assert!(eps.iter().any(|(m, r)| m == "GET" && r == "/api/heroes"), "eps={eps:?}");
    assert!(eps.iter().any(|(m, r)| m == "POST" && r == "/api/heroes/create"), "eps={eps:?}");
    assert!(eps.iter().any(|(m, r)| m == "WS" && r == "/stats/team"), "eps={eps:?}");
}

#[test]
fn test_quarkus_panache_and_messaging() {
    let ws = TempWorkspace::new("quarkus_panache");
    ws.write(
        "pom.xml",
        r#"<project xmlns="http://maven.apache.org/POM/4.0.0">
    <groupId>io.quarkus</groupId>
    <artifactId>fights-api</artifactId>
    <version>1.0.0</version>
</project>"#,
    );
    ws.write(
        "src/main/java/io/quarkus/sample/Hero.java",
        r#"package io.quarkus.sample;
public class Hero { public Long id; }
"#,
    );
    ws.write(
        "src/main/java/io/quarkus/sample/Services.java",
        r#"package io.quarkus.sample;

import io.quarkus.mongodb.panache.common.MongoEntity;
import io.quarkus.mongodb.panache.reactive.ReactivePanacheMongoEntity;
import io.quarkus.hibernate.orm.panache.PanacheRepository;
import io.smallrye.reactive.messaging.MutinyEmitter;
import org.eclipse.microprofile.reactive.messaging.Channel;
import org.eclipse.microprofile.reactive.messaging.Incoming;
import org.eclipse.microprofile.reactive.messaging.Outgoing;

@MongoEntity(collection = "Fights")
public class Fight extends ReactivePanacheMongoEntity {
    public String winner;
}

public class HeroRepository implements PanacheRepository<Hero> {
}

public class StatsService {
    static final String FIGHTS_CHANNEL = "fights";

    private final MutinyEmitter<String> emitter;

    public StatsService(@Channel(FIGHTS_CHANNEL) MutinyEmitter<String> emitter) {
        this.emitter = emitter;
    }

    @Incoming(FIGHTS_CHANNEL)
    @Outgoing("winner-stats")
    public String processFight(String fight) {
        return fight;
    }
}
"#,
    );

    let store = ws.scan();
    let types = query_strings(&store, "MATCH (t:Type) RETURN t.name");
    assert!(types.contains(&"Fight".to_string()), "types={types:?}");
    assert!(types.contains(&"HeroRepository".to_string()), "types={types:?}");
    assert!(types.contains(&"StatsService".to_string()), "types={types:?}");

    let persisted = query_pairs(
        &store,
        "MATCH (t:Type)-[:PERSISTED_IN]->(tbl:Table) RETURN t.name, tbl.name",
    );
    assert!(
        persisted.iter().any(|(t, tbl)| t == "Fight" && tbl == "Fights"),
        "expected Fight PERSISTED_IN Fights, got: {persisted:?}"
    );

    let subs = query_strings(&store, "MATCH ()-[:SUBSCRIBES_TO]->(t:Topic) RETURN t.name");
    assert!(
        subs.iter().any(|t| t.contains("fights")),
        "expected SUBSCRIBES_TO fights topic, got: {subs:?}"
    );

    let pubs = query_strings(&store, "MATCH ()-[:PUBLISHES_TO]->(t:Topic) RETURN t.name");
    assert!(
        pubs.iter().any(|t| t.contains("winner-stats")),
        "expected PUBLISHES_TO winner-stats topic, got: {pubs:?}"
    );
    assert!(
        pubs.iter().any(|t| t.contains("fights")),
        "expected PUBLISHES_TO fights topic via @Channel, got: {pubs:?}"
    );
}

#[test]
fn test_quarkus_open_api_parser() {
    let sample_openapi = r#"openapi: 3.1.0
info:
  title: Super Heroes API
  version: 1.0.0
paths:
  /api/fights:
    get:
      summary: Get all fights
      operationId: getAllFights
    post:
      summary: Perform a fight
      operationId: performFight
  /api/fights/random:
    get:
      summary: Get random fighters
      operationId: getRandomFighters
"#;

    let parser = OpenApiParser;
    assert!(parser.matches_path("openapi.yml"));
    assert!(
        parser
            .parse_to_uast(&ParseContext::new("openapi.yml", sample_openapi))
            .is_ok()
    );

    let ws = TempWorkspace::new("quarkus_openapi");
    ws.write("openapi.yml", sample_openapi);
    let store = ws.scan();

    let contracts = query_pairs(
        &store,
        "MATCH (c:ContractDeclaration) RETURN coalesce(c.http_method, ''), coalesce(c.route, '')",
    );
    assert_eq!(contracts.len(), 3, "expected 3 OpenAPI ContractDeclarations, got: {contracts:?}");
    assert!(contracts.iter().any(|(m, r)| m == "GET" && r == "/api/fights"), "contracts={contracts:?}");
    assert!(contracts.iter().any(|(m, r)| m == "POST" && r == "/api/fights"), "contracts={contracts:?}");
    assert!(contracts.iter().any(|(m, r)| m == "GET" && r == "/api/fights/random"), "contracts={contracts:?}");

    let fns = query_strings(&store, "MATCH (f:Function) RETURN f.name");
    assert!(fns.contains(&"getAllFights".to_string()), "fns={fns:?}");
    assert!(fns.contains(&"performFight".to_string()), "fns={fns:?}");
    assert!(fns.contains(&"getRandomFighters".to_string()), "fns={fns:?}");
}

// ============================================================================
// MyBatisXmlMapperParserTests.cs (2 tests)
// ============================================================================

#[test]
fn test_can_parse_file_identifies_mybatis_mapper_files() {
    let ws = TempWorkspace::new("mybatis_detect");
    ws.write(
        "pom.xml",
        r#"<project xmlns="http://maven.apache.org/POM/4.0.0">
    <groupId>com.macro.mall</groupId>
    <artifactId>mall-portal</artifactId>
    <version>1.0.0</version>
</project>"#,
    );
    ws.write(
        "src/main/resources/dao/PortalOrderDao.xml",
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE mapper PUBLIC "-//mybatis.org//DTD Mapper 3.0//EN" "http://mybatis.org/dtd/mybatis-3-mapper.dtd">
<mapper namespace="com.macro.mall.portal.dao.PortalOrderDao">
    <select id="getOrder">SELECT * FROM oms_order</select>
</mapper>"#,
    );
    ws.write(
        "src/main/resources/logback-spring.xml",
        r#"<configuration><appender name="STDOUT"/></configuration>"#,
    );

    let store = ws.scan();
    let tables = query_strings(&store, "MATCH (t:Table) RETURN t.name");
    assert!(
        tables.iter().any(|t| t.eq_ignore_ascii_case("oms_order")),
        "expected MyBatis mapper XML to extract oms_order Table, got: {tables:?}"
    );
}

#[test]
fn test_parse_async_extracts_queries_tables_and_mapper_references() {
    let ws = TempWorkspace::new("mybatis_queries");
    ws.write(
        "pom.xml",
        r#"<project xmlns="http://maven.apache.org/POM/4.0.0">
    <groupId>com.macro.mall</groupId>
    <artifactId>mall-portal</artifactId>
    <version>1.0.0</version>
</project>"#,
    );
    ws.write(
        "src/main/java/com/macro/mall/portal/dao/PortalOrderDao.java",
        r#"package com.macro.mall.portal.dao;
public interface PortalOrderDao {
    Object getDetail(Long orderId);
    int updateOrderStatus(Long orderId, int status);
    int deleteOrder(Long orderId);
}
"#,
    );
    ws.write(
        "src/main/resources/dao/PortalOrderDao.xml",
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE mapper PUBLIC "-//mybatis.org//DTD Mapper 3.0//EN" "http://mybatis.org/dtd/mybatis-3-mapper.dtd">
<mapper namespace="com.macro.mall.portal.dao.PortalOrderDao">
    <sql id="orderColumns">
        o.id, o.order_sn, o.member_id
    </sql>
    <select id="getDetail" resultType="com.macro.mall.portal.domain.OmsOrderDetail">
        SELECT
            <include refid="orderColumns" />,
            ot.product_name
        FROM
            oms_order o
            LEFT JOIN oms_order_item ot ON o.id = ot.order_id
        WHERE
            o.id = #{orderId}
    </select>
    <update id="updateOrderStatus">
        UPDATE oms_order
        SET status = #{status}
        WHERE id = #{orderId}
    </update>
    <delete id="deleteOrder">
        DELETE FROM oms_order
        WHERE id = #{orderId}
    </delete>
</mapper>"#,
    );

    let store = ws.scan();
    let queries = query_pairs(
        &store,
        "MATCH (q:Query) RETURN q.name, coalesce(q.raw_sql_preview, q.query_text, '')",
    );
    assert!(
        queries.len() >= 3,
        "expected 3 MyBatis XML queries (getDetail, updateOrderStatus, deleteOrder), got: {queries:?}"
    );
    assert!(
        queries
            .iter()
            .any(|(n, qt)| n.contains("getDetail") && qt.contains("oms_order")),
        "expected getDetail SELECT query, got: {queries:?}"
    );

    let tables = query_strings(&store, "MATCH (t:Table) RETURN lower(t.name)");
    assert!(tables.contains(&"oms_order".to_string()), "tables={tables:?}");

    let reads = query_strings(
        &store,
        "MATCH (fn:Function)-[:READS_FROM]->(t:Table) WHERE lower(t.name) = 'oms_order' RETURN fn.name",
    );
    assert!(
        reads.contains(&"getDetail".to_string()),
        "expected PortalOrderDao.getDetail READS_FROM oms_order, got: {reads:?}"
    );

    let writes = query_strings(
        &store,
        "MATCH (fn:Function)-[:WRITES_TO]->(t:Table) WHERE lower(t.name) = 'oms_order' RETURN fn.name",
    );
    assert!(
        writes.contains(&"updateOrderStatus".to_string()) && writes.contains(&"deleteOrder".to_string()),
        "expected updateOrderStatus and deleteOrder WRITES_TO oms_order, got: {writes:?}"
    );
}
