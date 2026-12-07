//! Declarative library, framework & cloud SDK semantic extensions for Kotlin (`.kt`, `.kts`).
//!
//! Ports all 22 library parsers from `CodeExplorer.Parsers.Kotlin/Libraries/` plus standard
//! JVM/Kotlin ecosystems into a single `LazyLock`-cached [`ExtensionRegistry`] covering:
//! - **Web / RPC / GraphQL**: Ktor Server, Spring Boot & WebFlux Router DSL, Micronaut Kotlin,
//!   http4k, gRPC-Kotlin, graphql-kotlin / Netflix DGS
//! - **HTTP & GraphQL Clients**: Ktor Client & Ktorfit, Retrofit, OkHttp, Fuel, Apollo Kotlin
//! - **ORM / SQL / NoSQL / Cache**: JetBrains Exposed, Ktorm & Komapper, Android Room,
//!   JPA/Hibernate & Spring Data, jOOQ, JDBC / jasync-sql, SQLDelight, Realm & ObjectBox,
//!   KMongo & MongoDB Kotlin Driver, Redis (Spring Data Redis / Lettuce / Jedis / Redisson),
//!   Supabase-kt & Firebase Kotlin
//! - **Messaging / Reactive / Coroutines**: Spring Cloud Stream / Kafka, RabbitMQ / Spring AMQP,
//!   JMS / SQS, Kotlinx Coroutines Flow & Channels / RxJava
//! - **Cloud / AI / DI / UI / Resilience / Testing**: AWS SDK Kotlin, GCP SDK, OpenAI-Kotlin /
//!   Koog / Xef AI, Koin, Dagger / Hilt / Kodein-DI, Arrow-kt, kotlinx.serialization / Moshi,
//!   Jetpack Compose & Voyager / Decompose Navigation, Kotest / MockK

use std::sync::LazyLock;

use ce_parsers_shared::{
    DataStoreRule, DeclarativeExtension, ExtensionRegistry, HttpRouteRule, MessagingRule,
    OutboundHttpRule, SqlSinkRule,
};

static KOTLIN_EXTENSION_REGISTRY: LazyLock<ExtensionRegistry> =
    LazyLock::new(build_kotlin_extensions);

/// Returns the lazily initialized, O(1)-indexed Kotlin semantic extension registry.
#[inline]
pub fn kotlin_extension_registry() -> &'static ExtensionRegistry {
    &KOTLIN_EXTENSION_REGISTRY
}

fn build_kotlin_extensions() -> ExtensionRegistry {
    let mut specs = vec![
        // =====================================================================
        // 1. Web Frameworks, GraphQL & RPC
        // =====================================================================
        DeclarativeExtension {
            id: "ktor-server",
            name: "Ktor Server",
            supported_patterns: &[
                "io.ktor.server.*",
                "io.ktor:ktor-server*",
                "io.ktor:ktor-serialization*",
                "io.ktor:ktor-bom*",
            ],
            is_built_in: false,
            data_store_rules: &[],
            messaging_rules: &[],
            outbound_http_rules: &[],
            sql_sink_rules: &[],
            // Ktor routing DSL (including nested `route("/prefix") { get/post/webSocket }`)
            // is extracted directly in `kotlin/mod.rs` with full prefix resolution.
            http_route_rules: &[],
            ..DeclarativeExtension::EMPTY
        },
        DeclarativeExtension {
            id: "spring-boot-kotlin",
            name: "Spring Boot, WebFlux Router DSL, Spring Data & Security (Kotlin)",
            supported_patterns: &[
                "org.springframework.boot*",
                "org.springframework.web*",
                "org.springframework.data*",
                "org.springframework.security*",
                "io.projectreactor*",
                "org.flywaydb*",
                "org.liquibase*",
                "com.github.ben-manes.caffeine*",
                "org.testcontainers*",
            ],
            is_built_in: false,
            data_store_rules: &[],
            messaging_rules: &[],
            outbound_http_rules: &[
                OutboundHttpRule {
                    methods: &["uri"],
                    receiver_hints: &["webclient", "restclient", "client", "spec"],
                    url_arg_index: 0,
                    service_label: "spring-webclient",
                },
                OutboundHttpRule {
                    methods: &[
                        "getForObject",
                        "getForEntity",
                        "postForObject",
                        "postForEntity",
                        "put",
                        "delete",
                        "exchange",
                    ],
                    receiver_hints: &["resttemplate", "restclient", "client"],
                    url_arg_index: 0,
                    service_label: "spring-rest-template",
                },
            ],
            sql_sink_rules: &[],
            http_route_rules: &[HttpRouteRule {
                methods: &["GET", "POST", "PUT", "DELETE", "PATCH", "HEAD", "OPTIONS"],
                receiver_hints: &["router", "corouter", "nest"],
                route_arg_index: 0,
            }],
            ..DeclarativeExtension::EMPTY
        },
        DeclarativeExtension {
            id: "micronaut-kotlin",
            name: "Micronaut Kotlin",
            supported_patterns: &[
                "io.micronaut.*",
                "io.micronaut:micronaut*",
                "io.micronaut.http*",
                "io.micronaut.data*",
                "io.micronaut.kafka*",
                "io.micronaut.rabbitmq*",
            ],
            is_built_in: false,
            data_store_rules: &[DataStoreRule {
                methods: &[
                    "find",
                    "findAll",
                    "findById",
                    "save",
                    "saveAll",
                    "update",
                    "delete",
                    "deleteById",
                ],
                receiver_hints: &["repo", "repository"],
                db_engine: "SQL",
                static_target: Some("micronaut-data"),
                is_write_methods: &["save", "saveAll", "update", "delete", "deleteById"],
                emit_query: true,
                emit_dataset: false,
            }],
            messaging_rules: &[],
            outbound_http_rules: &[OutboundHttpRule {
                methods: &["exchange", "retrieve", "jsonStream"],
                receiver_hints: &["client", "httpclient", "http", "blocking"],
                url_arg_index: 0,
                service_label: "micronaut-http-client",
            }],
            sql_sink_rules: &[],
            http_route_rules: &[],
            ..DeclarativeExtension::EMPTY
        },
        DeclarativeExtension {
            id: "http4k",
            name: "http4k",
            supported_patterns: &["org.http4k.*"],
            is_built_in: false,
            data_store_rules: &[],
            messaging_rules: &[],
            outbound_http_rules: &[],
            sql_sink_rules: &[],
            http_route_rules: &[HttpRouteRule {
                methods: &["routes", "bind"],
                receiver_hints: &[],
                route_arg_index: 0,
            }],
            ..DeclarativeExtension::EMPTY
        },
        DeclarativeExtension {
            id: "grpc-kotlin",
            name: "gRPC-Kotlin",
            supported_patterns: &["io.grpc.kotlin*", "io.grpc*"],
            is_built_in: false,
            data_store_rules: &[],
            messaging_rules: &[],
            outbound_http_rules: &[OutboundHttpRule {
                methods: &["forTarget", "forAddress"],
                receiver_hints: &["managedchannelbuilder", "channel", "grpc"],
                url_arg_index: 0,
                service_label: "grpc",
            }],
            sql_sink_rules: &[],
            http_route_rules: &[],
            ..DeclarativeExtension::EMPTY
        },
        DeclarativeExtension {
            id: "graphql-kotlin",
            name: "graphql-kotlin & Netflix DGS",
            supported_patterns: &[
                "com.expediagroup.graphql.*",
                "com.expediagroup:graphql-kotlin*",
                "com.netflix.graphql.dgs.*",
                "com.graphql-java*",
            ],
            is_built_in: false,
            data_store_rules: &[],
            messaging_rules: &[],
            outbound_http_rules: &[],
            sql_sink_rules: &[],
            http_route_rules: &[],
            ..DeclarativeExtension::EMPTY
        },
        // =====================================================================
        // 2. HTTP & GraphQL Clients
        // =====================================================================
        DeclarativeExtension {
            id: "ktor-client",
            name: "Ktor Client & Ktorfit",
            supported_patterns: &[
                "io.ktor.client.*",
                "io.ktor:ktor-client*",
                "de.jensklingenberg.ktorfit*",
                "com.skydoves:sandwich*",
            ],
            is_built_in: false,
            data_store_rules: &[],
            messaging_rules: &[],
            outbound_http_rules: &[OutboundHttpRule {
                methods: &["get", "post", "put", "delete", "patch", "head", "options", "request"],
                receiver_hints: &["client", "httpclient", "http", "ktor"],
                url_arg_index: 0,
                service_label: "ktor-client",
            }],
            sql_sink_rules: &[],
            http_route_rules: &[],
            ..DeclarativeExtension::EMPTY
        },
        DeclarativeExtension {
            id: "retrofit",
            name: "Retrofit",
            supported_patterns: &["retrofit2.*", "com.squareup.retrofit2*"],
            is_built_in: false,
            data_store_rules: &[],
            messaging_rules: &[],
            outbound_http_rules: &[OutboundHttpRule {
                methods: &["baseUrl"],
                receiver_hints: &["retrofit", "builder"],
                url_arg_index: 0,
                service_label: "retrofit",
            }],
            sql_sink_rules: &[],
            http_route_rules: &[],
            ..DeclarativeExtension::EMPTY
        },
        DeclarativeExtension {
            id: "okhttp",
            name: "OkHttp",
            supported_patterns: &["okhttp3.*", "com.squareup.okhttp3*"],
            is_built_in: false,
            data_store_rules: &[],
            messaging_rules: &[],
            outbound_http_rules: &[OutboundHttpRule {
                methods: &["url", "newCall"],
                receiver_hints: &["builder", "request", "client", "okhttp"],
                url_arg_index: 0,
                service_label: "okhttp",
            }],
            sql_sink_rules: &[],
            http_route_rules: &[],
            ..DeclarativeExtension::EMPTY
        },
        DeclarativeExtension {
            id: "fuel",
            name: "Fuel HTTP Client",
            supported_patterns: &["com.github.kittinunf.fuel*"],
            is_built_in: false,
            data_store_rules: &[],
            messaging_rules: &[],
            outbound_http_rules: &[OutboundHttpRule {
                methods: &[
                    "get", "post", "put", "delete", "patch", "head", "httpGet", "httpPost",
                    "httpPut", "httpDelete", "httpPatch",
                ],
                receiver_hints: &["fuel"],
                url_arg_index: 0,
                service_label: "fuel",
            }],
            sql_sink_rules: &[],
            http_route_rules: &[],
            ..DeclarativeExtension::EMPTY
        },
        DeclarativeExtension {
            id: "apollo-kotlin",
            name: "Apollo GraphQL Kotlin",
            supported_patterns: &["com.apollographql.apollo*"],
            is_built_in: false,
            data_store_rules: &[],
            messaging_rules: &[],
            outbound_http_rules: &[OutboundHttpRule {
                methods: &["query", "mutation", "subscription", "serverUrl"],
                receiver_hints: &["apollo", "client", "builder"],
                url_arg_index: 0,
                service_label: "apollo-graphql",
            }],
            sql_sink_rules: &[],
            http_route_rules: &[],
            ..DeclarativeExtension::EMPTY
        },
        // =====================================================================
        // 3. ORM, SQL, NoSQL & Cache
        // =====================================================================
        DeclarativeExtension {
            id: "exposed",
            name: "JetBrains Exposed",
            supported_patterns: &["org.jetbrains.exposed.*", "org.jetbrains.exposed:exposed*"],
            is_built_in: false,
            data_store_rules: &[DataStoreRule {
                methods: &[
                    "selectAll",
                    "select",
                    "selectWhere",
                    "insert",
                    "insertIgnore",
                    "insertAndGetId",
                    "batchInsert",
                    "update",
                    "deleteWhere",
                    "deleteAll",
                    "upsert",
                ],
                receiver_hints: &[],
                db_engine: "SQL",
                static_target: Some("exposed"),
                is_write_methods: &[
                    "insert",
                    "insertIgnore",
                    "insertAndGetId",
                    "batchInsert",
                    "update",
                    "deleteWhere",
                    "deleteAll",
                    "upsert",
                ],
                emit_query: true,
                emit_dataset: false,
            }],
            messaging_rules: &[],
            outbound_http_rules: &[],
            sql_sink_rules: &[SqlSinkRule {
                methods: &["exec", "execAndMap"],
                receiver_hints: &[],
                db_engine: "SQL",
                require_sql_text: true,
            }],
            http_route_rules: &[],
            ..DeclarativeExtension::EMPTY
        },
        DeclarativeExtension {
            id: "ktorm",
            name: "Ktorm & Komapper",
            supported_patterns: &["org.ktorm.*", "org.ktorm:ktorm*", "org.komapper*"],
            is_built_in: false,
            data_store_rules: &[DataStoreRule {
                methods: &[
                    "from",
                    "sequenceOf",
                    "insert",
                    "insertAndGenerateKey",
                    "batchInsert",
                    "update",
                    "delete",
                    "runQuery",
                ],
                receiver_hints: &["database", "db"],
                db_engine: "SQL",
                static_target: Some("ktorm"),
                is_write_methods: &["insert", "insertAndGenerateKey", "batchInsert", "update", "delete"],
                emit_query: true,
                emit_dataset: false,
            }],
            messaging_rules: &[],
            outbound_http_rules: &[],
            sql_sink_rules: &[],
            http_route_rules: &[],
            ..DeclarativeExtension::EMPTY
        },
        DeclarativeExtension {
            id: "room",
            name: "Android Room",
            supported_patterns: &["androidx.room*"],
            is_built_in: false,
            data_store_rules: &[DataStoreRule {
                methods: &["databaseBuilder", "inMemoryDatabaseBuilder"],
                receiver_hints: &["room"],
                db_engine: "SQLite",
                static_target: Some("room"),
                is_write_methods: &[],
                emit_query: false,
                emit_dataset: false,
            }],
            messaging_rules: &[],
            outbound_http_rules: &[],
            sql_sink_rules: &[],
            http_route_rules: &[],
            ..DeclarativeExtension::EMPTY
        },
        DeclarativeExtension {
            id: "jpa-hibernate",
            name: "JPA / Hibernate & Spring Data JPA",
            supported_patterns: &[
                "jakarta.persistence*",
                "javax.persistence*",
                "org.hibernate*",
                "org.springframework.data.jpa*",
            ],
            is_built_in: false,
            data_store_rules: &[DataStoreRule {
                methods: &[
                    "persist",
                    "merge",
                    "remove",
                    "find",
                    "save",
                    "saveAll",
                    "findById",
                    "findAll",
                    "deleteById",
                    "delete",
                ],
                receiver_hints: &["entitymanager", "em", "session", "repo", "repository"],
                db_engine: "SQL",
                static_target: Some("jpa"),
                is_write_methods: &["persist", "merge", "remove", "save", "saveAll", "deleteById", "delete"],
                emit_query: true,
                emit_dataset: false,
            }],
            messaging_rules: &[],
            outbound_http_rules: &[],
            sql_sink_rules: &[SqlSinkRule {
                methods: &["createNativeQuery", "createQuery"],
                receiver_hints: &["entitymanager", "em", "session"],
                db_engine: "SQL",
                require_sql_text: true,
            }],
            http_route_rules: &[],
            ..DeclarativeExtension::EMPTY
        },
        DeclarativeExtension {
            id: "jooq",
            name: "jOOQ",
            supported_patterns: &["org.jooq*"],
            is_built_in: false,
            data_store_rules: &[DataStoreRule {
                methods: &[
                    "select",
                    "selectFrom",
                    "insertInto",
                    "update",
                    "deleteFrom",
                    "fetch",
                    "fetchOne",
                    "execute",
                ],
                receiver_hints: &["dsl", "ctx", "create", "jooq"],
                db_engine: "SQL",
                static_target: Some("jooq"),
                is_write_methods: &["insertInto", "update", "deleteFrom", "execute"],
                emit_query: true,
                emit_dataset: false,
            }],
            messaging_rules: &[],
            outbound_http_rules: &[],
            sql_sink_rules: &[SqlSinkRule {
                methods: &["fetch", "execute", "resultQuery"],
                receiver_hints: &["dsl", "ctx", "create"],
                db_engine: "SQL",
                require_sql_text: true,
            }],
            http_route_rules: &[],
            ..DeclarativeExtension::EMPTY
        },
        DeclarativeExtension {
            id: "jdbc-kotlin",
            name: "JDBC / Spring JdbcTemplate / jasync-sql",
            supported_patterns: &[
                "java.sql*",
                "org.springframework.jdbc*",
                "com.github.jasync-sql*",
                "com.h2database*",
            ],
            is_built_in: false,
            data_store_rules: &[],
            messaging_rules: &[],
            outbound_http_rules: &[],
            sql_sink_rules: &[SqlSinkRule {
                methods: &[
                    "prepareStatement",
                    "executeQuery",
                    "executeUpdate",
                    "execute",
                    "query",
                    "queryForObject",
                    "queryForList",
                    "update",
                    "sendPreparedStatement",
                ],
                receiver_hints: &[
                    "conn",
                    "connection",
                    "stmt",
                    "statement",
                    "jdbc",
                    "jdbctemplate",
                    "pool",
                    "db",
                ],
                db_engine: "SQL",
                require_sql_text: true,
            }],
            http_route_rules: &[],
            ..DeclarativeExtension::EMPTY
        },
        DeclarativeExtension {
            id: "sqldelight",
            name: "SQLDelight",
            supported_patterns: &["app.cash.sqldelight*", "com.squareup.sqldelight*"],
            is_built_in: false,
            data_store_rules: &[DataStoreRule {
                methods: &[
                    "executeAsList",
                    "executeAsOne",
                    "executeAsOneOrNull",
                    "transaction",
                    "execute",
                ],
                receiver_hints: &["queries", "db", "database", "driver"],
                db_engine: "SQLite",
                static_target: Some("sqldelight"),
                is_write_methods: &["transaction", "execute"],
                emit_query: true,
                emit_dataset: false,
            }],
            messaging_rules: &[],
            outbound_http_rules: &[],
            sql_sink_rules: &[],
            http_route_rules: &[],
            ..DeclarativeExtension::EMPTY
        },
        DeclarativeExtension {
            id: "realm-objectbox",
            name: "Realm Kotlin & ObjectBox",
            supported_patterns: &["io.realm.kotlin*", "io.objectbox*"],
            is_built_in: false,
            data_store_rules: &[DataStoreRule {
                methods: &["query", "write", "writeBlocking", "copyToRealm", "delete", "put", "get"],
                receiver_hints: &["realm", "box", "store"],
                db_engine: "Realm",
                static_target: Some("realm"),
                is_write_methods: &["write", "writeBlocking", "copyToRealm", "delete", "put"],
                emit_query: true,
                emit_dataset: false,
            }],
            messaging_rules: &[],
            outbound_http_rules: &[],
            sql_sink_rules: &[],
            http_route_rules: &[],
            ..DeclarativeExtension::EMPTY
        },
        DeclarativeExtension {
            id: "mongodb-kmongo",
            name: "KMongo & MongoDB Kotlin Driver",
            supported_patterns: &[
                "org.litote.kmongo*",
                "com.mongodb.kotlin*",
                "org.mongodb*",
                "org.springframework.data.mongodb*",
            ],
            is_built_in: false,
            data_store_rules: &[DataStoreRule {
                methods: &[
                    "getCollection",
                    "find",
                    "findOne",
                    "insertOne",
                    "insertMany",
                    "updateOne",
                    "updateMany",
                    "deleteOne",
                    "deleteMany",
                    "aggregate",
                ],
                receiver_hints: &["mongo", "db", "database", "col", "collection", "template"],
                db_engine: "MongoDB",
                static_target: Some("mongodb"),
                is_write_methods: &[
                    "insertOne",
                    "insertMany",
                    "updateOne",
                    "updateMany",
                    "deleteOne",
                    "deleteMany",
                ],
                emit_query: true,
                emit_dataset: true,
            }],
            messaging_rules: &[],
            outbound_http_rules: &[],
            sql_sink_rules: &[],
            http_route_rules: &[],
            ..DeclarativeExtension::EMPTY
        },
        DeclarativeExtension {
            id: "redis-kotlin",
            name: "Redis (Spring Data Redis, Lettuce, Jedis & Redisson)",
            supported_patterns: &[
                "org.springframework.data.redis*",
                "io.lettuce*",
                "redis.clients.jedis*",
                "org.redisson*",
            ],
            is_built_in: false,
            data_store_rules: &[DataStoreRule {
                methods: &[
                    "get",
                    "set",
                    "setex",
                    "del",
                    "delete",
                    "hget",
                    "hset",
                    "lpush",
                    "rpush",
                    "opsForValue",
                    "opsForHash",
                    "opsForList",
                    "opsForSet",
                    "getBucket",
                    "getMap",
                ],
                receiver_hints: &["redis", "jedis", "lettuce", "redisson", "cache", "template"],
                db_engine: "Redis",
                static_target: Some("redis"),
                is_write_methods: &["set", "setex", "del", "delete", "hset", "lpush", "rpush"],
                emit_query: false,
                emit_dataset: false,
            }],
            messaging_rules: &[],
            outbound_http_rules: &[],
            sql_sink_rules: &[],
            http_route_rules: &[],
            ..DeclarativeExtension::EMPTY
        },
        DeclarativeExtension {
            id: "supabase-firebase-kotlin",
            name: "Supabase-kt & Firebase Kotlin",
            supported_patterns: &[
                "io.github.jan.supabase*",
                "dev.gitlive.firebase*",
                "com.google.firebase.firestore*",
            ],
            is_built_in: false,
            data_store_rules: &[DataStoreRule {
                methods: &["from", "collection", "document", "select", "insert", "update", "delete", "set"],
                receiver_hints: &["supabase", "postgrest", "firestore", "firebase", "db"],
                db_engine: "Firestore",
                static_target: Some("supabase-firebase"),
                is_write_methods: &["insert", "update", "delete", "set"],
                emit_query: true,
                emit_dataset: true,
            }],
            messaging_rules: &[],
            outbound_http_rules: &[],
            sql_sink_rules: &[],
            http_route_rules: &[],
            ..DeclarativeExtension::EMPTY
        },
        // =====================================================================
        // 4. Messaging, Streaming & Coroutines
        // =====================================================================
        DeclarativeExtension {
            id: "spring-cloud-stream-kotlin",
            name: "Spring Cloud Stream & Kafka (Kotlin)",
            supported_patterns: &[
                "org.springframework.cloud.stream.*",
                "org.springframework.kafka.*",
                "org.apache.kafka.*",
            ],
            is_built_in: false,
            data_store_rules: &[],
            messaging_rules: &[MessagingRule {
                broker: "kafka",
                publish_methods: &["send", "sendDefault"],
                subscribe_methods: &["subscribe", "poll"],
                receiver_hints: &["kafka", "producer", "consumer", "streambridge"],
                topic_arg_index: 0,
                static_topic: None,
            }],
            outbound_http_rules: &[],
            sql_sink_rules: &[],
            http_route_rules: &[],
            ..DeclarativeExtension::EMPTY
        },
        DeclarativeExtension {
            id: "rabbitmq-kotlin",
            name: "RabbitMQ & Spring AMQP (Kotlin)",
            supported_patterns: &["org.springframework.amqp.*", "com.rabbitmq.*"],
            is_built_in: false,
            data_store_rules: &[],
            messaging_rules: &[MessagingRule {
                broker: "rabbitmq",
                publish_methods: &["convertAndSend", "send", "basicPublish"],
                subscribe_methods: &["basicConsume", "receive"],
                receiver_hints: &["rabbit", "amqp", "channel"],
                topic_arg_index: 0,
                static_topic: None,
            }],
            outbound_http_rules: &[],
            sql_sink_rules: &[],
            http_route_rules: &[],
            ..DeclarativeExtension::EMPTY
        },
        DeclarativeExtension {
            id: "jms-sqs-kotlin",
            name: "JMS & Spring SQS (Kotlin)",
            supported_patterns: &[
                "org.springframework.jms.*",
                "jakarta.jms.*",
                "javax.jms.*",
                "io.awspring.cloud.sqs*",
            ],
            is_built_in: false,
            data_store_rules: &[],
            messaging_rules: &[MessagingRule {
                broker: "jms",
                publish_methods: &["convertAndSend", "send"],
                subscribe_methods: &["receive", "receiveAndConvert"],
                receiver_hints: &["jms", "sqs"],
                topic_arg_index: 0,
                static_topic: None,
            }],
            outbound_http_rules: &[],
            sql_sink_rules: &[],
            http_route_rules: &[],
            ..DeclarativeExtension::EMPTY
        },
        DeclarativeExtension {
            id: "coroutines-flow",
            name: "Kotlinx Coroutines Flow & Channels",
            supported_patterns: &[
                "kotlinx.coroutines.flow*",
                "kotlinx.coroutines.channels*",
                "io.reactivex*",
            ],
            is_built_in: false,
            data_store_rules: &[],
            messaging_rules: &[MessagingRule {
                broker: "coroutines",
                publish_methods: &["emit", "tryEmit", "send", "trySend"],
                subscribe_methods: &["collect", "collectLatest", "receive", "consumeEach"],
                receiver_hints: &["flow", "channel", "events", "bus", "stream", "state"],
                topic_arg_index: 0,
                static_topic: Some("coroutines-channel"),
            }],
            outbound_http_rules: &[],
            sql_sink_rules: &[],
            http_route_rules: &[],
            ..DeclarativeExtension::EMPTY
        },
        // =====================================================================
        // 5. Cloud SDKs, AI, DI, Serialization, Resilience, Compose & Testing
        // =====================================================================
        DeclarativeExtension {
            id: "aws-sdk-kotlin",
            name: "AWS SDK for Kotlin",
            supported_patterns: &["aws.sdk.kotlin*", "software.amazon.awssdk*"],
            is_built_in: false,
            data_store_rules: &[DataStoreRule {
                methods: &["putItem", "getItem", "query", "scan", "deleteItem", "updateItem"],
                receiver_hints: &["dynamo", "dynamodb"],
                db_engine: "DynamoDB",
                static_target: Some("dynamodb"),
                is_write_methods: &["putItem", "deleteItem", "updateItem"],
                emit_query: true,
                emit_dataset: false,
            }],
            messaging_rules: &[MessagingRule {
                broker: "sqs",
                publish_methods: &["sendMessage", "publish", "putEvents"],
                subscribe_methods: &["receiveMessage"],
                receiver_hints: &["sqs", "sns", "eventbridge"],
                topic_arg_index: 0,
                static_topic: Some("aws-messaging"),
            }],
            outbound_http_rules: &[OutboundHttpRule {
                methods: &["putObject", "getObject", "invoke", "getSecretValue"],
                receiver_hints: &["s3", "lambda", "secrets", "kms"],
                url_arg_index: 0,
                service_label: "aws",
            }],
            sql_sink_rules: &[],
            http_route_rules: &[],
            ..DeclarativeExtension::EMPTY
        },
        DeclarativeExtension {
            id: "gcp-kotlin",
            name: "Google Cloud SDK (Kotlin)",
            supported_patterns: &["com.google.cloud*"],
            is_built_in: false,
            data_store_rules: &[DataStoreRule {
                methods: &["query", "insertAll", "get", "create"],
                receiver_hints: &["bigquery", "spanner", "storage", "datastore"],
                db_engine: "GCP",
                static_target: Some("gcp"),
                is_write_methods: &["insertAll", "create"],
                emit_query: true,
                emit_dataset: false,
            }],
            messaging_rules: &[MessagingRule {
                broker: "pubsub",
                publish_methods: &["publish"],
                subscribe_methods: &["subscribe", "pull"],
                receiver_hints: &["pubsub", "publisher", "subscriber"],
                topic_arg_index: 0,
                static_topic: Some("gcp-pubsub"),
            }],
            outbound_http_rules: &[],
            sql_sink_rules: &[],
            http_route_rules: &[],
            ..DeclarativeExtension::EMPTY
        },
        DeclarativeExtension {
            id: "ai-sdk-kotlin",
            name: "OpenAI-Kotlin, Koog & Xef AI",
            supported_patterns: &[
                "com.aallam.openai*",
                "ai.koog*",
                "com.xebia.functional.xef*",
            ],
            is_built_in: false,
            data_store_rules: &[],
            messaging_rules: &[],
            outbound_http_rules: &[OutboundHttpRule {
                methods: &["chatCompletion", "chatCompletions", "embeddings", "prompt", "run"],
                receiver_hints: &["openai", "ai", "agent", "llm", "koog", "xef"],
                url_arg_index: 0,
                service_label: "llm:kotlin-ai",
            }],
            sql_sink_rules: &[],
            http_route_rules: &[],
            ..DeclarativeExtension::EMPTY
        },
        DeclarativeExtension {
            id: "koin",
            name: "Koin (Kotlin DI)",
            supported_patterns: &["org.koin.*", "io.insert-koin:koin*"],
            is_built_in: false,
            data_store_rules: &[],
            messaging_rules: &[],
            outbound_http_rules: &[],
            sql_sink_rules: &[],
            http_route_rules: &[],
            ..DeclarativeExtension::EMPTY
        },
        DeclarativeExtension {
            id: "dagger-hilt-kodein",
            name: "Dagger, Hilt & Kodein-DI",
            supported_patterns: &["dagger.*", "me.tatarka.inject*", "org.kodein.di*"],
            is_built_in: false,
            data_store_rules: &[],
            messaging_rules: &[],
            outbound_http_rules: &[],
            sql_sink_rules: &[],
            http_route_rules: &[],
            ..DeclarativeExtension::EMPTY
        },
        DeclarativeExtension {
            id: "arrow-kt",
            name: "Arrow-kt & Arrow Resilience",
            supported_patterns: &[
                "arrow.core.*",
                "arrow.fx.*",
                "arrow.resilience.*",
                "io.arrow-kt:arrow*",
            ],
            is_built_in: false,
            data_store_rules: &[],
            messaging_rules: &[],
            outbound_http_rules: &[],
            sql_sink_rules: &[],
            http_route_rules: &[],
            ..DeclarativeExtension::EMPTY
        },
        DeclarativeExtension {
            id: "kotlinx-serialization",
            name: "kotlinx.serialization & Moshi",
            supported_patterns: &[
                "kotlinx.serialization.*",
                "org.jetbrains.kotlinx:kotlinx-serialization*",
                "com.squareup.moshi*",
            ],
            is_built_in: false,
            data_store_rules: &[],
            messaging_rules: &[],
            outbound_http_rules: &[],
            sql_sink_rules: &[],
            http_route_rules: &[],
            ..DeclarativeExtension::EMPTY
        },
        DeclarativeExtension {
            id: "compose-navigation-kotlin",
            name: "Jetpack Compose, Voyager & Decompose Navigation",
            supported_patterns: &[
                "androidx.compose*",
                "androidx.navigation*",
                "cafe.adriel.voyager*",
                "com.arkivanov.decompose*",
                "com.arkivanov.mvikotlin*",
                "org.orbit-mvi*",
                "com.slack.circuit*",
                "androidx.lifecycle*",
                "androidx.work*",
                "androidx.datastore*",
                "com.russhwolf:multiplatform-settings*",
                "io.coil-kt*",
            ],
            is_built_in: false,
            data_store_rules: &[],
            messaging_rules: &[],
            outbound_http_rules: &[],
            sql_sink_rules: &[],
            http_route_rules: &[],
            ..DeclarativeExtension::EMPTY
        },
        DeclarativeExtension {
            id: "kotest-mockk",
            name: "Kotest & MockK",
            supported_patterns: &["io.kotest*", "io.mockk*"],
            is_built_in: false,
            data_store_rules: &[],
            messaging_rules: &[],
            outbound_http_rules: &[],
            sql_sink_rules: &[],
            http_route_rules: &[],
            ..DeclarativeExtension::EMPTY
        },
    ];
    specs.extend(super::libraries_structural::specs());
    ExtensionRegistry::new(specs)
}
