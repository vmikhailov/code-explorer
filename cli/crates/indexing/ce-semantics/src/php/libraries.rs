//! Declarative library and framework extensions for PHP
//! (Laravel, Symfony, WordPress, PDO/mysqli, Guzzle/Http, Predis/PhpRedis).

use std::sync::LazyLock;

use ce_ontology::RelationshipKind;

use crate::{
    BaseTypeRule, BaseTypeTarget, DataStoreRule, DeclarativeExtension, DecoratorAction,
    DecoratorRule, ExtensionRegistry, HttpRouteRule, MessagingRule, OutboundHttpRule, SqlSinkRule,
};

static PHP_EXTENSIONS: LazyLock<ExtensionRegistry> = LazyLock::new(build_php_extensions);

/// Returns the lazily initialized, O(1)-indexed PHP semantic extension registry.
#[inline]
pub fn php_extension_registry() -> &'static ExtensionRegistry {
    &PHP_EXTENSIONS
}

fn build_php_extensions() -> ExtensionRegistry {
    ExtensionRegistry::new(vec![
        // 1. WordPress `$wpdb` Database (runs before generic `$db` adapter so `$wpdb` resolves to
        //    MySQL `wordpress` instead of `laravel-db`; in-process `add_action`/`do_action` hooks
        //    are NOT a distributed message bus).
        DeclarativeExtension {
            id: "wordpress-wpdb",
            name: "WordPress wpdb",
            supported_patterns: &[],
            is_built_in: true,
            data_store_rules: &[DataStoreRule {
                methods: &[
                    "get_results",
                    "get_row",
                    "get_var",
                    "get_col",
                    "query",
                    "insert",
                    "update",
                    "delete",
                    "replace",
                ],
                receiver_hints: &["wpdb"],
                db_engine: "MySQL",
                static_target: Some("wordpress"),
                is_write_methods: &["insert", "update", "delete", "replace"],
                emit_query: true,
                emit_dataset: false,
            }],
            sql_sink_rules: &[SqlSinkRule {
                methods: &["query", "prepare", "get_results", "get_row", "get_var", "get_col"],
                receiver_hints: &["wpdb"],
                db_engine: "MySQL",
                require_sql_text: true,
            }],
            ..DeclarativeExtension::EMPTY
        },
        // 2. Laravel Routing, DB, Queue/Event
        DeclarativeExtension {
            id: "laravel-router",
            name: "Laravel Router",
            supported_patterns: &[
                "illuminate/support/facades/route",
                "illuminate/routing*",
                "laravel/framework*",
            ],
            is_built_in: false,
            http_route_rules: &[HttpRouteRule {
                methods: &["get", "post", "put", "delete", "patch", "options", "any"],
                receiver_hints: &["route", "router"],
                route_arg_index: 0,
            }],
            ..DeclarativeExtension::EMPTY
        },
        DeclarativeExtension {
            id: "laravel-db",
            name: "Laravel / Generic PHP DB Adapter",
            supported_patterns: &[
                "illuminate/support/facades/db",
                "illuminate/database*",
                "laravel/framework*",
            ],
            is_built_in: true,
            data_store_rules: &[DataStoreRule {
                methods: &["table", "select", "insert", "update", "delete", "statement"],
                receiver_hints: &["db"],
                db_engine: "sql",
                static_target: Some("laravel-db"),
                is_write_methods: &["insert", "update", "delete", "statement"],
                emit_query: true,
                emit_dataset: false,
            }],
            sql_sink_rules: &[SqlSinkRule {
                methods: &["select", "insert", "update", "delete", "statement", "raw"],
                receiver_hints: &["db"],
                db_engine: "sql",
                require_sql_text: true,
            }],
            ..DeclarativeExtension::EMPTY
        },
        DeclarativeExtension {
            id: "laravel-queue-event",
            name: "Laravel Queue & Events",
            supported_patterns: &[
                "illuminate/support/facades/queue",
                "illuminate/support/facades/event",
                "illuminate/support/facades/bus",
                "laravel/framework*",
            ],
            is_built_in: false,
            messaging_rules: &[MessagingRule {
                broker: "laravel-queue",
                publish_methods: &["push", "later", "dispatch", "dispatchSync", "broadcast"],
                subscribe_methods: &["listen", "subscribe"],
                receiver_hints: &["queue", "event", "bus"],
                topic_arg_index: 0,
                static_topic: Some("laravel-jobs"),
            }],
            ..DeclarativeExtension::EMPTY
        },
        // 3. PDO & mysqli
        DeclarativeExtension {
            id: "php-pdo-mysqli",
            name: "PDO / mysqli",
            supported_patterns: &["pdo", "mysqli"],
            is_built_in: true,
            sql_sink_rules: &[SqlSinkRule {
                methods: &[
                    "query",
                    "prepare",
                    "exec",
                    "real_query",
                    "mysqli_query",
                    "mysql_query",
                    "executeQuery",
                    "executeStatement",
                ],
                receiver_hints: &[],
                db_engine: "sql",
                require_sql_text: true,
            }],
            ..DeclarativeExtension::EMPTY
        },
        // 4. Guzzle / Laravel Http client
        DeclarativeExtension {
            id: "php-http-client",
            name: "Guzzle / Laravel Http",
            supported_patterns: &["guzzlehttp*", "illuminate/support/facades/http"],
            is_built_in: true,
            outbound_http_rules: &[
                OutboundHttpRule {
                    methods: &["get", "post", "put", "delete", "patch", "head", "send"],
                    receiver_hints: &["http", "guzzle", "client"],
                    url_arg_index: 0,
                    service_label: "http-client",
                },
                OutboundHttpRule {
                    methods: &["request", "requestAsync"],
                    receiver_hints: &["guzzle", "client", "http"],
                    url_arg_index: 1,
                    service_label: "guzzle",
                },
            ],
            ..DeclarativeExtension::EMPTY
        },
        // 5. Predis / PhpRedis
        DeclarativeExtension {
            id: "php-redis",
            name: "Predis / PhpRedis",
            supported_patterns: &["predis*", "redis", "illuminate/support/facades/redis"],
            is_built_in: true,
            data_store_rules: &[DataStoreRule {
                methods: &[
                    "get", "set", "del", "hget", "hset", "lpush", "rpush", "sadd", "expire", "incr",
                    "decr",
                ],
                receiver_hints: &["redis", "predis", "cache"],
                db_engine: "redis",
                static_target: Some("redis"),
                is_write_methods: &[
                    "set", "del", "hset", "lpush", "rpush", "sadd", "expire", "incr", "decr",
                ],
                emit_query: true,
                emit_dataset: false,
            }],
            messaging_rules: &[MessagingRule {
                broker: "redis-pubsub",
                publish_methods: &["publish"],
                subscribe_methods: &["subscribe", "psubscribe"],
                receiver_hints: &["redis", "predis"],
                topic_arg_index: 0,
                static_topic: None,
            }],
            ..DeclarativeExtension::EMPTY
        },
        // 6. Slim Framework Router
        DeclarativeExtension {
            id: "slim-router",
            name: "Slim Framework",
            supported_patterns: &["slim/slim*", "slim\\*"],
            is_built_in: true,
            http_route_rules: &[HttpRouteRule {
                methods: &["get", "post", "put", "delete", "patch", "options", "any", "map"],
                receiver_hints: &["app", "group", "router"],
                route_arg_index: 0,
            }],
            ..DeclarativeExtension::EMPTY
        },
        // 7. Doctrine ORM & DBAL (entities, tables, query builder, DBAL SQL)
        DeclarativeExtension {
            id: "doctrine-orm-dbal",
            name: "Doctrine ORM & DBAL",
            supported_patterns: &["doctrine/orm*", "doctrine/dbal*", "doctrine\\*"],
            is_built_in: true,
            data_store_rules: &[DataStoreRule {
                methods: &[
                    "persist",
                    "flush",
                    "remove",
                    "find",
                    "findBy",
                    "findOneBy",
                    "createQueryBuilder",
                    "executeQuery",
                    "executeStatement",
                    "fetchAllAssociative",
                    "fetchAssociative",
                    "insert",
                    "update",
                    "delete",
                ],
                receiver_hints: &["em", "entitymanager", "conn", "connection", "repo", "repository"],
                db_engine: "doctrine",
                static_target: Some("doctrine-db"),
                is_write_methods: &["persist", "flush", "remove", "executeStatement", "insert", "update", "delete"],
                emit_query: true,
                emit_dataset: false,
            }],
            sql_sink_rules: &[SqlSinkRule {
                methods: &["executeQuery", "executeStatement", "createNativeQuery", "fetchAllAssociative"],
                receiver_hints: &["em", "entitymanager", "conn", "connection"],
                db_engine: "sql",
                require_sql_text: true,
            }],
            base_type_rules: &[BaseTypeRule {
                base_names: &[
                    "Model",
                    "Illuminate\\Database\\Eloquent\\Model",
                    "Authenticatable",
                    "Illuminate\\Foundation\\Auth\\User",
                    "Pivot",
                    "Zend_Db_Table",
                ],
                target: BaseTypeTarget::EntityTable {
                    use_first_generic_arg: false,
                    rel_kind: RelationshipKind::PersistedIn,
                },
                require_import: false,
            }],
            decorator_rules: &[
                DecoratorRule {
                    names: &[
                        "ORM\\Table",
                        "Doctrine\\ORM\\Mapping\\Table",
                        "Table",
                    ],
                    is_type_level: true,
                    action: DecoratorAction::EntityTable {
                        arg_names: &["name", "value"],
                    },
                    require_import: false,
                },
                DecoratorRule {
                    names: &[
                        "ORM\\Entity",
                        "Doctrine\\ORM\\Mapping\\Entity",
                        "Entity",
                    ],
                    is_type_level: true,
                    action: DecoratorAction::EntityTable {
                        arg_names: &["table"],
                    },
                    require_import: false,
                },
            ],
            ..DeclarativeExtension::EMPTY
        },
        // 8. Symfony Routing, HTTP Client & Messenger
        DeclarativeExtension {
            id: "symfony-http-messenger",
            name: "Symfony Routing, HTTP Client & Messenger",
            supported_patterns: &["symfony/http-client*", "symfony/messenger*", "symfony/routing*", "symfony\\component\\messenger*", "symfony\\contracts\\httpclient*"],
            is_built_in: true,
            messaging_rules: &[MessagingRule {
                broker: "symfony-messenger",
                publish_methods: &["dispatch"],
                subscribe_methods: &[],
                receiver_hints: &["bus", "messagebus", "messenger"],
                topic_arg_index: 0,
                static_topic: Some("symfony-messenger"),
            }],
            outbound_http_rules: &[OutboundHttpRule {
                methods: &["request"],
                receiver_hints: &["httpclient", "client"],
                url_arg_index: 1,
                service_label: "symfony-http",
            }],
            decorator_rules: &[
                DecoratorRule {
                    names: &[
                        "Route",
                        "Symfony\\Component\\Routing\\Annotation\\Route",
                        "Symfony\\Component\\Routing\\Attribute\\Route",
                    ],
                    is_type_level: true,
                    action: DecoratorAction::RoutePrefix {
                        strip_type_suffix: "Controller",
                        type_token: "",
                    },
                    require_import: false,
                },
                DecoratorRule {
                    names: &[
                        "Route",
                        "Symfony\\Component\\Routing\\Annotation\\Route",
                        "Symfony\\Component\\Routing\\Attribute\\Route",
                    ],
                    is_type_level: false,
                    action: DecoratorAction::TypedEndpoint {
                        http_method: "ANY",
                        protocol: "REST",
                        framework: "symfony",
                        arg_names: &["path", "value"],
                        join_with_class_prefix: true,
                        fallback_to_target_name: false,
                        leading_slash_for_fallback: false,
                    },
                    require_import: false,
                },
            ],
            ..DeclarativeExtension::EMPTY
        },
        // 9. Google Cloud PHP SDK
        DeclarativeExtension {
            id: "google-cloud-php",
            name: "Google Cloud PHP SDK",
            supported_patterns: &["google/cloud*", "google\\cloud*"],
            is_built_in: false,
            data_store_rules: &[
                DataStoreRule {
                    methods: &["bucket", "object", "upload", "downloadAsString", "downloadToFile", "delete"],
                    receiver_hints: &["storage", "gcs", "bucket", "client"],
                    db_engine: "Gcs",
                    static_target: Some("gcp:storage"),
                    is_write_methods: &["upload", "delete"],
                    emit_query: false,
                    emit_dataset: true,
                },
                DataStoreRule {
                    methods: &["runQuery", "query", "insertRows", "collection", "document", "set", "update", "execute", "insert", "upsert"],
                    receiver_hints: &["bigquery", "bq", "firestore", "spanner", "datastore", "bigtable"],
                    db_engine: "GCP",
                    static_target: Some("gcp:datastore"),
                    is_write_methods: &["insertRows", "set", "update", "insert", "upsert"],
                    emit_query: true,
                    emit_dataset: true,
                },
                DataStoreRule {
                    methods: &["accessSecretVersion", "addSecretVersion", "createSecret"],
                    receiver_hints: &["secret", "secrets", "secretmanager", "client"],
                    db_engine: "GcpSecretManager",
                    static_target: Some("gcp:secret-manager"),
                    is_write_methods: &["addSecretVersion", "createSecret"],
                    emit_query: false,
                    emit_dataset: false,
                },
            ],
            messaging_rules: &[
                MessagingRule {
                    broker: "gcp-pubsub",
                    publish_methods: &["publish", "publishBatch"],
                    subscribe_methods: &["pull", "subscription"],
                    receiver_hints: &["pubsub", "topic", "subscription"],
                    topic_arg_index: 0,
                    static_topic: Some("gcp:pubsub"),
                },
                MessagingRule {
                    broker: "gcp-tasks",
                    publish_methods: &["createTask", "createExecution", "runJob"],
                    subscribe_methods: &[],
                    receiver_hints: &["tasks", "workflows", "scheduler"],
                    topic_arg_index: 0,
                    static_topic: Some("gcp:cloud-tasks"),
                },
            ],
            outbound_http_rules: &[OutboundHttpRule {
                methods: &["encrypt", "decrypt", "asymmetricSign"],
                receiver_hints: &["kms", "keymanagement"],
                url_arg_index: 0,
                service_label: "gcp:kms",
            }],
            ..DeclarativeExtension::EMPTY
        },
        // 10. AWS SDK for PHP
        DeclarativeExtension {
            id: "aws-sdk-php",
            name: "AWS SDK for PHP",
            supported_patterns: &["aws/aws-sdk-php*", "aws\\*"],
            is_built_in: false,
            data_store_rules: &[
                DataStoreRule {
                    methods: &["putObject", "getObject", "deleteObject", "listObjectsV2"],
                    receiver_hints: &["s3", "s3client", "storage", "client"],
                    db_engine: "S3",
                    static_target: Some("aws:s3"),
                    is_write_methods: &["putObject", "deleteObject"],
                    emit_query: false,
                    emit_dataset: true,
                },
                DataStoreRule {
                    methods: &["putItem", "getItem", "updateItem", "deleteItem", "query", "scan"],
                    receiver_hints: &["dynamo", "dynamodb", "client"],
                    db_engine: "DynamoDB",
                    static_target: Some("aws:dynamodb"),
                    is_write_methods: &["putItem", "updateItem", "deleteItem"],
                    emit_query: true,
                    emit_dataset: false,
                },
                DataStoreRule {
                    methods: &["getSecretValue", "putSecretValue", "getParameter", "putParameter"],
                    receiver_hints: &["secrets", "secretsmanager", "ssm", "client"],
                    db_engine: "AwsSecrets",
                    static_target: Some("aws:secrets"),
                    is_write_methods: &["putSecretValue", "putParameter"],
                    emit_query: false,
                    emit_dataset: false,
                },
            ],
            messaging_rules: &[MessagingRule {
                broker: "aws-sqs",
                publish_methods: &["sendMessage", "sendMessageBatch", "publish", "putEvents"],
                subscribe_methods: &["receiveMessage"],
                receiver_hints: &["sqs", "sns", "eventbridge", "client"],
                topic_arg_index: 0,
                static_topic: Some("aws:messaging"),
            }],
            outbound_http_rules: &[
                OutboundHttpRule {
                    methods: &["invoke"],
                    receiver_hints: &["lambda", "client"],
                    url_arg_index: 0,
                    service_label: "aws:lambda",
                },
                OutboundHttpRule {
                    methods: &["encrypt", "decrypt", "invokeModel"],
                    receiver_hints: &["kms", "bedrock"],
                    url_arg_index: 0,
                    service_label: "aws:cloud",
                },
            ],
            ..DeclarativeExtension::EMPTY
        },
        // 11. Microsoft Azure SDK for PHP
        DeclarativeExtension {
            id: "azure-sdk-php",
            name: "Azure SDK for PHP",
            supported_patterns: &["microsoft/azure-storage-*", "microsoftazure\\*"],
            is_built_in: false,
            data_store_rules: &[DataStoreRule {
                methods: &["createBlockBlob", "getBlob", "deleteBlob", "insertEntity", "getEntity", "queryEntities"],
                receiver_hints: &["blob", "table", "storage", "azure", "client"],
                db_engine: "AzureStorage",
                static_target: Some("azure:storage"),
                is_write_methods: &["createBlockBlob", "deleteBlob", "insertEntity"],
                emit_query: false,
                emit_dataset: true,
            }],
            messaging_rules: &[MessagingRule {
                broker: "azure-queue",
                publish_methods: &["createMessage", "sendQueueMessage"],
                subscribe_methods: &["listMessages", "receiveQueueMessage"],
                receiver_hints: &["queue", "servicebus", "azure"],
                topic_arg_index: 0,
                static_topic: Some("azure:queue"),
            }],
            ..DeclarativeExtension::EMPTY
        },
        // 12. PHPUnit & Pest
        DeclarativeExtension {
            id: "php-test",
            name: "PHPUnit & Pest",
            supported_patterns: &["phpunit/phpunit*", "pestphp/pest*"],
            is_built_in: true,
            ..DeclarativeExtension::EMPTY
        },
    ])
}
