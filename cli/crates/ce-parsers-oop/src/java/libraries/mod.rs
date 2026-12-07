
//! Declarative library, framework & cloud SDK semantic extensions for Java (`.java`).
//!
//! Ports all Java library parsers from `CodeExplorer.Parsers.Java/Libraries/` into a single
//! `LazyLock`-cached [`ExtensionRegistry`] covering:
//! - **Web / RPC / Clients**: Spring MVC/WebFlux, Spring Cloud Gateway, Micronaut, Quarkus/JAX-RS,
//!   Dropwizard/Jersey, Helidon, Vert.x, Javalin, Armeria, SparkJava, Netty, gRPC, Apache Dubbo,
//!   SOAP/JAX-WS, OpenFeign, Retrofit, Spring `RestTemplate`, Spring `WebClient`, OkHttp,
//!   Apache HttpClient, Java `HttpClient`, Spring GraphQL, Netflix DGS / GraphQL-Java, GWT, Seam
//! - **ORM / DB / Cache / Search / Analytics**: JPA/Hibernate, Spring Data JPA/JDBC/R2DBC/Mongo/Redis,
//!   Quarkus Panache, MyBatis / MyBatis-Plus, QueryDSL / Ebean, jOOQ, JDBI3, JDBC (`PreparedStatement`
//!   / `JdbcTemplate`), MongoDB Java Driver, Jedis / Lettuce / Redisson / Caffeine,
//!   Elasticsearch / OpenSearch, Cassandra, Neo4j, ClickHouse, BigQuery, Flyway / Liquibase
//! - **Messaging / Workflows / Cloud / Infra / Testing**: Spring Kafka / Kafka Clients,
//!   Spring AMQP / RabbitMQ, JMS / ActiveMQ / Artemis / IBM MQ / Solace, Apache Pulsar,
//!   RocketMQ / NATS, SmallRye Reactive Messaging, Spring Events / Integration, Axon,
//!   Akka / Pekko, Apache Camel, Quartz / JobRunr / Spring Batch, Temporal, Camunda / Zeebe / Flowable,
//!   AWS SDK v2, GCP Java SDK, Azure SDK, Resilience4j, Micrometer / OpenTelemetry,
//!   LangChain4j / Spring AI, Spring Security / Shiro / Casbin, JUnit / TestNG / Mockito

mod catalog_1;
mod catalog_2;
mod catalog_3;
mod structural;

use std::sync::LazyLock;

use ce_parsers_shared::{
    DataStoreRule, DeclarativeExtension, ExtensionRegistry, HttpRouteRule, MessagingRule,
    OutboundHttpRule, SqlSinkRule,
};

static JAVA_EXTENSION_REGISTRY: LazyLock<ExtensionRegistry> =
    LazyLock::new(build_java_extensions);

/// Returns the lazily initialized, O(1)-indexed Java semantic extension registry.
#[inline]
pub fn java_extension_registry() -> &'static ExtensionRegistry {
    &JAVA_EXTENSION_REGISTRY
}

fn build_java_extensions() -> ExtensionRegistry {
    let mut specs = Vec::new();
    specs.extend(catalog_1::specs());
    specs.extend(catalog_2::specs());
    specs.extend(catalog_3::specs());
    specs.extend(structural::specs());
    ExtensionRegistry::new(specs)
}
