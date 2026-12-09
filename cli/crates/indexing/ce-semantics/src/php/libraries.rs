//! Declarative library and framework extensions for PHP
//! (Laravel, Symfony, WordPress, PDO/mysqli, Guzzle/Http, Predis/PhpRedis).

use std::sync::LazyLock;

use crate::{
    DataStoreRule, DeclarativeExtension, ExtensionRegistry, HttpRouteRule, MessagingRule,
    OutboundHttpRule, SqlSinkRule,
};

static PHP_EXTENSIONS: LazyLock<ExtensionRegistry> = LazyLock::new(build_php_extensions);

/// Returns the lazily initialized, O(1)-indexed PHP semantic extension registry.
#[inline]
pub fn php_extension_registry() -> &'static ExtensionRegistry {
    &PHP_EXTENSIONS
}

fn build_php_extensions() -> ExtensionRegistry {
    ExtensionRegistry::new(vec![
        // 1. Laravel Routing, DB, Queue/Event
        DeclarativeExtension {
            id: "laravel-router",
            name: "Laravel Router",
            supported_patterns: &["illuminate/support/facades/route", "illuminate/routing*"],
            is_built_in: true,
            http_route_rules: &[HttpRouteRule {
                methods: &["get", "post", "put", "delete", "patch", "options", "any"],
                receiver_hints: &["route", "router"],
                route_arg_index: 0,
            }],
            ..DeclarativeExtension::EMPTY
        },
        DeclarativeExtension {
            id: "laravel-db",
            name: "Laravel DB",
            supported_patterns: &["illuminate/support/facades/db", "illuminate/database*"],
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
            ],
            is_built_in: true,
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
        // 2. WordPress Hooks
        DeclarativeExtension {
            id: "wordpress-hooks",
            name: "WordPress Hooks",
            supported_patterns: &[],
            is_built_in: true,
            messaging_rules: &[MessagingRule {
                broker: "wordpress-hooks",
                publish_methods: &["do_action", "apply_filters"],
                subscribe_methods: &["add_action", "add_filter"],
                receiver_hints: &[],
                topic_arg_index: 0,
                static_topic: None,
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
    ])
}
