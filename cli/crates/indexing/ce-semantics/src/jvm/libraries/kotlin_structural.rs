//! Declarative structural rules (annotations & base types) for Kotlin frameworks & libraries.
//!
//! Covers Spring Boot/WebFlux, Micronaut, JAX-RS, Ktor `@Resource`, gRPC-Kotlin,
//! graphql-kotlin / Netflix DGS, Retrofit / Ktorfit, JetBrains Exposed / Ktorm / Komapper,
//! Room / JPA / Hibernate / Realm, Spring Data / Panache, and Kafka / RabbitMQ / JMS / SQS.

use ce_ontology::RelationshipKind;
use crate::{BaseTypeRule, BaseTypeTarget, DeclarativeExtension, DecoratorAction, DecoratorRule};

pub(super) fn specs() -> Vec<DeclarativeExtension> {
    vec![
        DeclarativeExtension {
            id: "kotlin-web-and-rpc-structural",
            name: "Kotlin Web / REST / GraphQL / gRPC Structural Rules",
            supported_patterns: &[],
            is_built_in: true,
            base_type_rules: &[
                BaseTypeRule {
                    base_names: &["CoroutineImplBase"],
                    target: BaseTypeTarget::RpcService {
                        suffix_match: true,
                        strip_suffix: "CoroutineImplBase",
                        verb: "GRPC",
                        framework: "grpc-kotlin",
                        emit_method_endpoints: true,
                    },
                    require_import: false,
                },
                BaseTypeRule {
                    base_names: &["ImplBase"],
                    target: BaseTypeTarget::RpcService {
                        suffix_match: true,
                        strip_suffix: "ImplBase",
                        verb: "GRPC",
                        framework: "grpc-kotlin",
                        emit_method_endpoints: true,
                    },
                    require_import: false,
                },
            ],
            decorator_rules: &[
                // Type-level route prefixes
                DecoratorRule {
                    names: &["RequestMapping", "Path", "RestController", "Controller"],
                    is_type_level: true,
                    action: DecoratorAction::RoutePrefix {
                        strip_type_suffix: "",
                        type_token: "",
                    },
                    require_import: false,
                },
                // Ktor @Resource("/path")
                DecoratorRule {
                    names: &["Resource"],
                    is_type_level: true,
                    action: DecoratorAction::TypedEndpoint {
                        http_method: "GET",
                        protocol: "REST",
                        framework: "ktor-resources",
                        arg_names: &["value"],
                        join_with_class_prefix: false,
                        fallback_to_target_name: false,
                        leading_slash_for_fallback: false,
                    },
                    require_import: false,
                },
                // Method-level REST routes: Spring Boot `*Mapping` annotations are unambiguous,
                // while short Micronaut/JAX-RS verbs (`@Get`, `@Delete`, etc.) require framework
                // imports so Android Room `@Delete` DAO methods are not emitted as REST endpoints.
                DecoratorRule {
                    names: &["GetMapping"],
                    is_type_level: false,
                    action: DecoratorAction::TypedEndpoint {
                        http_method: "GET",
                        protocol: "REST",
                        framework: "spring-boot-kotlin",
                        arg_names: &["value", "path", "uri"],
                        join_with_class_prefix: true,
                        fallback_to_target_name: false,
                        leading_slash_for_fallback: false,
                    },
                    require_import: false,
                },
                DecoratorRule {
                    names: &["Get", "GET"],
                    is_type_level: false,
                    action: DecoratorAction::TypedEndpoint {
                        http_method: "GET",
                        protocol: "REST",
                        framework: "spring-boot-kotlin",
                        arg_names: &["value", "path", "uri"],
                        join_with_class_prefix: true,
                        fallback_to_target_name: false,
                        leading_slash_for_fallback: false,
                    },
                    require_import: true,
                },
                DecoratorRule {
                    names: &["PostMapping"],
                    is_type_level: false,
                    action: DecoratorAction::TypedEndpoint {
                        http_method: "POST",
                        protocol: "REST",
                        framework: "spring-boot-kotlin",
                        arg_names: &["value", "path", "uri"],
                        join_with_class_prefix: true,
                        fallback_to_target_name: false,
                        leading_slash_for_fallback: false,
                    },
                    require_import: false,
                },
                DecoratorRule {
                    names: &["Post", "POST"],
                    is_type_level: false,
                    action: DecoratorAction::TypedEndpoint {
                        http_method: "POST",
                        protocol: "REST",
                        framework: "spring-boot-kotlin",
                        arg_names: &["value", "path", "uri"],
                        join_with_class_prefix: true,
                        fallback_to_target_name: false,
                        leading_slash_for_fallback: false,
                    },
                    require_import: true,
                },
                DecoratorRule {
                    names: &["PutMapping"],
                    is_type_level: false,
                    action: DecoratorAction::TypedEndpoint {
                        http_method: "PUT",
                        protocol: "REST",
                        framework: "spring-boot-kotlin",
                        arg_names: &["value", "path", "uri"],
                        join_with_class_prefix: true,
                        fallback_to_target_name: false,
                        leading_slash_for_fallback: false,
                    },
                    require_import: false,
                },
                DecoratorRule {
                    names: &["Put", "PUT"],
                    is_type_level: false,
                    action: DecoratorAction::TypedEndpoint {
                        http_method: "PUT",
                        protocol: "REST",
                        framework: "spring-boot-kotlin",
                        arg_names: &["value", "path", "uri"],
                        join_with_class_prefix: true,
                        fallback_to_target_name: false,
                        leading_slash_for_fallback: false,
                    },
                    require_import: true,
                },
                DecoratorRule {
                    names: &["DeleteMapping"],
                    is_type_level: false,
                    action: DecoratorAction::TypedEndpoint {
                        http_method: "DELETE",
                        protocol: "REST",
                        framework: "spring-boot-kotlin",
                        arg_names: &["value", "path", "uri"],
                        join_with_class_prefix: true,
                        fallback_to_target_name: false,
                        leading_slash_for_fallback: false,
                    },
                    require_import: false,
                },
                DecoratorRule {
                    names: &["Delete", "DELETE"],
                    is_type_level: false,
                    action: DecoratorAction::TypedEndpoint {
                        http_method: "DELETE",
                        protocol: "REST",
                        framework: "spring-boot-kotlin",
                        arg_names: &["value", "path", "uri"],
                        join_with_class_prefix: true,
                        fallback_to_target_name: false,
                        leading_slash_for_fallback: false,
                    },
                    require_import: true,
                },
                DecoratorRule {
                    names: &["PatchMapping"],
                    is_type_level: false,
                    action: DecoratorAction::TypedEndpoint {
                        http_method: "PATCH",
                        protocol: "REST",
                        framework: "spring-boot-kotlin",
                        arg_names: &["value", "path", "uri"],
                        join_with_class_prefix: true,
                        fallback_to_target_name: false,
                        leading_slash_for_fallback: false,
                    },
                    require_import: false,
                },
                DecoratorRule {
                    names: &["Patch", "PATCH"],
                    is_type_level: false,
                    action: DecoratorAction::TypedEndpoint {
                        http_method: "PATCH",
                        protocol: "REST",
                        framework: "spring-boot-kotlin",
                        arg_names: &["value", "path", "uri"],
                        join_with_class_prefix: true,
                        fallback_to_target_name: false,
                        leading_slash_for_fallback: false,
                    },
                    require_import: true,
                },
                DecoratorRule {
                    names: &["HEAD", "Head"],
                    is_type_level: false,
                    action: DecoratorAction::TypedEndpoint {
                        http_method: "HEAD",
                        protocol: "REST",
                        framework: "spring-boot-kotlin",
                        arg_names: &["value", "path", "uri"],
                        join_with_class_prefix: true,
                        fallback_to_target_name: false,
                        leading_slash_for_fallback: false,
                    },
                    require_import: true,
                },
                DecoratorRule {
                    names: &["OPTIONS", "Options"],
                    is_type_level: false,
                    action: DecoratorAction::TypedEndpoint {
                        http_method: "OPTIONS",
                        protocol: "REST",
                        framework: "spring-boot-kotlin",
                        arg_names: &["value", "path", "uri"],
                        join_with_class_prefix: true,
                        fallback_to_target_name: false,
                        leading_slash_for_fallback: false,
                    },
                    require_import: true,
                },
                DecoratorRule {
                    names: &["ServerWebSocket"],
                    is_type_level: false,
                    action: DecoratorAction::TypedEndpoint {
                        http_method: "WS",
                        protocol: "WS",
                        framework: "micronaut-kotlin",
                        arg_names: &["value", "uri"],
                        join_with_class_prefix: true,
                        fallback_to_target_name: false,
                        leading_slash_for_fallback: false,
                    },
                    require_import: false,
                },
                // GraphQL (Netflix DGS / Spring GraphQL)
                DecoratorRule {
                    names: &[
                        "DgsQuery",
                        "DgsMutation",
                        "DgsSubscription",
                        "DgsData",
                        "QueryMapping",
                        "MutationMapping",
                        "SubscriptionMapping",
                    ],
                    is_type_level: false,
                    action: DecoratorAction::TypedEndpoint {
                        http_method: "GRAPHQL",
                        protocol: "GraphQL",
                        framework: "graphql-kotlin",
                        arg_names: &["field", "name", "value"],
                        join_with_class_prefix: false,
                        fallback_to_target_name: true,
                        leading_slash_for_fallback: true,
                    },
                    require_import: false,
                },
                // Declarative HTTP client class annotations
                DecoratorRule {
                    names: &["Client", "FeignClient", "HttpExchange", "RegisterRestClient"],
                    is_type_level: true,
                    action: DecoratorAction::NamedExternalClient {
                        http_method: "HTTP",
                        service_arg_names: &["name", "id", "configKey", "value"],
                        url_arg_names: &["url", "baseUri", "value"],
                    },
                    require_import: false,
                },
            ],
            ..DeclarativeExtension::EMPTY
        },
        DeclarativeExtension {
            id: "kotlin-graphql-expedia-structural",
            name: "graphql-kotlin Expedia Base Types",
            supported_patterns: &["com.expediagroup.graphql*", "com.netflix.graphql.dgs*"],
            is_built_in: false,
            base_type_rules: &[BaseTypeRule {
                base_names: &["Query", "Mutation", "Subscription"],
                target: BaseTypeTarget::RpcService {
                    suffix_match: false,
                    strip_suffix: "",
                    verb: "GRAPHQL",
                    framework: "graphql-kotlin",
                    emit_method_endpoints: false,
                },
                require_import: true,
            }],
            ..DeclarativeExtension::EMPTY
        },
        DeclarativeExtension {
            id: "kotlin-retrofit-ktorfit-structural",
            name: "Retrofit & Ktorfit HTTP Client Annotations",
            supported_patterns: &["retrofit2*", "*retrofit*", "*ktorfit*"],
            is_built_in: false,
            decorator_rules: &[
                DecoratorRule {
                    names: &["GET"],
                    is_type_level: false,
                    action: DecoratorAction::ExternalHttpCall {
                        http_method: "GET",
                        service_prefix: "retrofit",
                    },
                    require_import: true,
                },
                DecoratorRule {
                    names: &["POST"],
                    is_type_level: false,
                    action: DecoratorAction::ExternalHttpCall {
                        http_method: "POST",
                        service_prefix: "retrofit",
                    },
                    require_import: true,
                },
                DecoratorRule {
                    names: &["PUT"],
                    is_type_level: false,
                    action: DecoratorAction::ExternalHttpCall {
                        http_method: "PUT",
                        service_prefix: "retrofit",
                    },
                    require_import: true,
                },
                DecoratorRule {
                    names: &["DELETE"],
                    is_type_level: false,
                    action: DecoratorAction::ExternalHttpCall {
                        http_method: "DELETE",
                        service_prefix: "retrofit",
                    },
                    require_import: true,
                },
                DecoratorRule {
                    names: &["PATCH"],
                    is_type_level: false,
                    action: DecoratorAction::ExternalHttpCall {
                        http_method: "PATCH",
                        service_prefix: "retrofit",
                    },
                    require_import: true,
                },
                DecoratorRule {
                    names: &["HEAD"],
                    is_type_level: false,
                    action: DecoratorAction::ExternalHttpCall {
                        http_method: "HEAD",
                        service_prefix: "retrofit",
                    },
                    require_import: true,
                },
                DecoratorRule {
                    names: &["OPTIONS"],
                    is_type_level: false,
                    action: DecoratorAction::ExternalHttpCall {
                        http_method: "OPTIONS",
                        service_prefix: "retrofit",
                    },
                    require_import: true,
                },
            ],
            ..DeclarativeExtension::EMPTY
        },
        DeclarativeExtension {
            id: "kotlin-persistence-structural",
            name: "Kotlin Exposed / Ktorm / Room / JPA / Realm / Spring Data Structural Rules",
            supported_patterns: &[],
            is_built_in: true,
            base_type_rules: &[
                BaseTypeRule {
                    base_names: &[
                        "RealmObject",
                        "EmbeddedRealmObject",
                    ],
                    target: BaseTypeTarget::EntityTable {
                        use_first_generic_arg: false,
                        rel_kind: RelationshipKind::PersistedIn,
                    },
                    require_import: false,
                },
                BaseTypeRule {
                    base_names: &[
                        "JpaRepository",
                        "CrudRepository",
                        "PagingAndSortingRepository",
                        "CoroutineCrudRepository",
                        "ReactiveCrudRepository",
                        "R2dbcRepository",
                        "MongoRepository",
                        "PanacheRepository",
                        "PanacheRepositoryBase",
                    ],
                    target: BaseTypeTarget::EntityTable {
                        use_first_generic_arg: true,
                        rel_kind: RelationshipKind::ReadsFrom,
                    },
                    require_import: false,
                },
            ],
            decorator_rules: &[
                DecoratorRule {
                    names: &[
                        "Table",
                        "Document",
                        "MappedEntity",
                        "NodeEntity",
                        "KomapperTable",
                    ],
                    is_type_level: true,
                    action: DecoratorAction::EntityTable {
                        arg_names: &["tableName", "name", "value", "collection"],
                    },
                    require_import: false,
                },
                DecoratorRule {
                    names: &["Entity"],
                    is_type_level: true,
                    action: DecoratorAction::EntityTable {
                        arg_names: &["tableName", "name"],
                    },
                    require_import: false,
                },
            ],
            ..DeclarativeExtension::EMPTY
        },
        DeclarativeExtension {
            id: "kotlin-messaging-structural",
            name: "Kotlin Kafka / RabbitMQ / JMS / SQS Listener Annotations",
            supported_patterns: &[],
            is_built_in: true,
            decorator_rules: &[
                DecoratorRule {
                    names: &["KafkaListener"],
                    is_type_level: false,
                    action: DecoratorAction::MessagingTopic {
                        broker: "kafka",
                        arg_names: &["topics", "topicPattern", "value"],
                        default_topic: "kafka-topic",
                        is_publish: false,
                        emit_entrypoint: false,
                    },
                    require_import: false,
                },
                DecoratorRule {
                    names: &["KafkaListener"],
                    is_type_level: true,
                    action: DecoratorAction::MessagingTopic {
                        broker: "kafka",
                        arg_names: &["topics", "topicPattern", "value"],
                        default_topic: "kafka-topic",
                        is_publish: false,
                        emit_entrypoint: false,
                    },
                    require_import: false,
                },
                DecoratorRule {
                    names: &["RabbitListener"],
                    is_type_level: false,
                    action: DecoratorAction::MessagingTopic {
                        broker: "rabbitmq",
                        arg_names: &["queues", "queuesToDeclare", "value"],
                        default_topic: "rabbitmq-queue",
                        is_publish: false,
                        emit_entrypoint: false,
                    },
                    require_import: false,
                },
                DecoratorRule {
                    names: &["JmsListener"],
                    is_type_level: false,
                    action: DecoratorAction::MessagingTopic {
                        broker: "jms",
                        arg_names: &["destination", "value", "queue", "topic"],
                        default_topic: "jms-destination",
                        is_publish: false,
                        emit_entrypoint: false,
                    },
                    require_import: false,
                },
                DecoratorRule {
                    names: &["SqsListener"],
                    is_type_level: false,
                    action: DecoratorAction::MessagingTopic {
                        broker: "sqs",
                        arg_names: &["value", "queueNames"],
                        default_topic: "sqs-queue",
                        is_publish: false,
                        emit_entrypoint: false,
                    },
                    require_import: false,
                },
            ],
            ..DeclarativeExtension::EMPTY
        },
    ]
}
