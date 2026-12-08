
//! Declarative library, framework, and cloud SDK semantic extensions for Rust (`.rs`).
//!
//! Ports all Rust library parsers from `CodeExplorer.Parsers.Rust/Libraries/` into a single
//! `LazyLock`-cached [`ExtensionRegistry`] plus [`apply_rust_special_semantics`] for
//! Rust-specific idioms (rdkafka `FutureRecord::to` & slice `subscribe(&[...])`,
//! lapin `basic_publish` routing key extraction, sqlx `PgPool`/`MySqlPool`/`SqlitePool` &
//! `query!` macros, Tonic `Client::connect` gRPC calls, Hyper `Request::builder().uri(...)`,
//! AWS SDK fluent builder chains, and `tokio::spawn` background tasks).

mod catalog_1;
mod catalog_2;
mod structural;

use std::sync::LazyLock;

use ce_parsers_shared::{
    CallSite, DataStoreRule, DeclarativeExtension, ExtensionRegistry, ExtractedEdge, ExtractedNode,
    HttpRouteRule, MessagingRule, NodeKind, OutboundHttpRule, ParsedFile, RelationshipKind,
    SemanticContext, SqlSinkRule, emit_external_service_call, extract_sql_table_ops, ids,
    looks_like_sql,
};
use serde_json::json;

static RUST_EXTENSION_REGISTRY: LazyLock<ExtensionRegistry> =
    LazyLock::new(build_rust_extensions);

/// Returns the lazily initialized, O(1)-indexed Rust semantic extension registry.
#[inline]
pub fn rust_extension_registry() -> &'static ExtensionRegistry {
    &RUST_EXTENSION_REGISTRY
}

fn build_rust_extensions() -> ExtensionRegistry {
    let mut specs = Vec::new();
    specs.extend(catalog_1::specs());
    specs.extend(catalog_2::specs());
    specs.extend(structural::specs());
    ExtensionRegistry::new(specs)
}

/// Applies Rust-specific semantic patterns that require inspection beyond generic declarative rules:
/// - `rdkafka`: `FutureRecord::to("topic")`, `BaseRecord::to("topic")`, `consumer.subscribe(&["t1", "t2"])`
/// - `lapin`: `basic_publish(exchange, routing_key, ...)` (arg 1 fallback arg 0) and `basic_consume(queue, ...)`
/// - `sqlx`: `sqlx::query!`/`query_as!`/`query_scalar!` macros even without explicit `use sqlx;`, plus
///   `PgPool`/`MySqlPool`/`SqlitePool` connection calls
/// - `tonic`: `*Client::connect("http://...")` gRPC external service calls
/// - `reqwest`: `reqwest::get("https://...")` standalone calls
/// - `hyper`: `Request::builder().uri("https://...")`
/// - `aws-sdk-*`: SQS `queue_url(...)`, SNS `topic_arn(...)`, S3 `bucket(...)`, DynamoDB `table_name(...)`
/// - `tokio::spawn` / `tokio::task::spawn` / `tokio::spawn_blocking` background tasks
pub fn apply_rust_special_semantics(
    calls: &[CallSite<'_>],
    ctx: &SemanticContext<'_>,
    pf: &mut ParsedFile,
) {
    if ctx.is_test || calls.is_empty() {
        return;
    }

    let has_rdkafka = ctx.matches_any_pattern(&["rdkafka*"]);
    let has_lapin = ctx.matches_any_pattern(&["lapin*"]);
    let has_tonic = ctx.matches_any_pattern(&["tonic*"]);
    let has_aws = ctx.matches_any_pattern(&["aws-sdk-*", "aws_sdk_*", "aws-config*", "aws_config*"]);

    let mut sql_seq: usize = 0;

    for call in calls {
        let method_lower = call.method.to_ascii_lowercase();
        let recv_lower = call.receiver.to_ascii_lowercase();
        let full_lower = call.full_callee.to_ascii_lowercase();

        // -----------------------------------------------------------------
        // 1. SQLx compile-time macros & Pool connectors (works even without `use sqlx;`)
        // -----------------------------------------------------------------
        if (full_lower.starts_with("sqlx::query")
            || matches!(
                method_lower.as_str(),
                "query!" | "query_as!" | "query_scalar!"
            ))
            && let Some(sql_text) = call
                .args
                .iter()
                .take(3)
                .find_map(|a| a.string_value.as_deref().filter(|s| looks_like_sql(s)))
            {
                sql_seq += 1;
                let q_id = ids::query_id(
                    ctx.file_path,
                    &format!("sqlx_{}_{}", call.line, sql_seq),
                );
                pf.add_node(
                    ExtractedNode::new(&q_id, NodeKind::Query, call.full_callee)
                        .with_path(ctx.file_path)
                        .with_file_path(ctx.file_path)
                        .with_prop("engine", json!("SQL"))
                        .with_prop("raw_sql", json!(sql_text))
                        .with_prop("line", json!(call.line))
                        .with_prop("start_line", json!(call.line)),
                );
                pf.add_edge(ExtractedEdge::new(
                    &call.enclosing_id,
                    &q_id,
                    RelationshipKind::QueriesDb,
                ));
                for op in extract_sql_table_ops(sql_text) {
                    let tid = ids::table_id(&op.table_name);
                    pf.add_node(
                        ExtractedNode::new(&tid, NodeKind::Table, &op.table_name)
                            .with_path(ctx.file_path)
                            .with_file_path(ctx.file_path),
                    );
                    let rel = if op.is_write {
                        RelationshipKind::WritesTo
                    } else {
                        RelationshipKind::ReadsFrom
                    };
                    pf.add_edge(ExtractedEdge::new(&call.enclosing_id, &tid, rel));
                }
            }

        if matches!(
            method_lower.as_str(),
            "connect" | "connect_lazy" | "connect_with" | "new"
        ) {
            let db_engine = if full_lower.contains("pgpool") {
                Some(("PostgreSQL", "postgres"))
            } else if full_lower.contains("mysqlpool") {
                Some(("MySQL", "mysql"))
            } else if full_lower.contains("sqlitepool") {
                Some(("SQLite", "sqlite"))
            } else {
                None
            };
            if let Some((engine, name)) = db_engine {
                let db_id = ids::database_id(engine, name);
                pf.add_node(
                    ExtractedNode::new(&db_id, NodeKind::Database, name)
                        .with_prop("engine", json!(engine))
                        .with_prop("extension", json!("sqlx")),
                );
                pf.add_edge(ExtractedEdge::new(
                    &call.enclosing_id,
                    &db_id,
                    RelationshipKind::UsesDb,
                ));
            }
        }

        // -----------------------------------------------------------------
        // 2. rdkafka: FutureRecord::to("topic") & consumer.subscribe(&["t1", "t2"])
        // -----------------------------------------------------------------
        if method_lower == "to"
            && (recv_lower.contains("futurerecord") || recv_lower.contains("baserecord"))
        {
            if let Some(topic) = call
                .args
                .first()
                .and_then(|a| a.string_value.as_deref())
                .filter(|s| !s.is_empty())
            {
                emit_topic_edge(pf, &call.enclosing_id, "kafka", topic, true);
            }
        } else if method_lower == "subscribe"
            && (has_rdkafka || recv_lower.contains("consumer") || recv_lower.contains("kafka"))
            && let Some(arg0) = call.args.first() {
                // Rust rdkafka passes `&["topic-a", "topic-b"]` as a slice literal.
                let mut found_any = false;
                for topic in extract_all_quoted_strings(arg0.raw) {
                    if !topic.is_empty() {
                        emit_topic_edge(pf, &call.enclosing_id, "kafka", topic, false);
                        found_any = true;
                    }
                }
                if !found_any
                    && let Some(topic) = arg0.string_value.as_deref().filter(|s| !s.is_empty()) {
                        emit_topic_edge(pf, &call.enclosing_id, "kafka", topic, false);
                    }
            }

        // -----------------------------------------------------------------
        // 3. Lapin (RabbitMQ): basic_publish(exchange, routing_key, ...) & basic_consume(queue, ...)
        // -----------------------------------------------------------------
        if method_lower == "basic_publish"
            && (has_lapin || recv_lower.contains("channel") || recv_lower.contains("chan") || recv_lower.contains("amqp"))
        {
            let routing_key = call
                .args
                .get(1)
                .and_then(|a| a.string_value.as_deref())
                .filter(|s| !s.is_empty())
                .or_else(|| {
                    call.args
                        .first()
                        .and_then(|a| a.string_value.as_deref())
                        .filter(|s| !s.is_empty())
                });
            if let Some(topic) = routing_key {
                emit_topic_edge(pf, &call.enclosing_id, "rabbitmq", topic, true);
            }
        } else if method_lower == "basic_consume"
            && (has_lapin || recv_lower.contains("channel") || recv_lower.contains("chan") || recv_lower.contains("amqp"))
            && let Some(queue) = call
                .args
                .first()
                .and_then(|a| a.string_value.as_deref())
                .filter(|s| !s.is_empty())
            {
                emit_topic_edge(pf, &call.enclosing_id, "rabbitmq", queue, false);
            }

        // -----------------------------------------------------------------
        // 4. Tonic gRPC Client::connect("http://[::1]:50051")
        // -----------------------------------------------------------------
        if method_lower == "connect"
            && (recv_lower.ends_with("client") || (has_tonic && recv_lower.contains("client")))
        {
            let url = call
                .args
                .first()
                .and_then(|a| a.string_value.as_deref())
                .unwrap_or(call.receiver);
            let svc_name = if url.starts_with("http://") || url.starts_with("https://") {
                extract_host_from_url(url).unwrap_or(call.receiver)
            } else {
                call.receiver
            };
            if let Some(eid) = emit_external_service_call(
                pf,
                ctx.file_path,
                &call.enclosing_id,
                svc_name,
                "RPC",
                url,
                call.line,
            ) {
                // Enrich node with gRPC protocol if newly added
                if let Some(n) = pf.nodes.iter_mut().rev().find(|n| n.id == eid) {
                    n.set_prop("protocol", "gRPC");
                }
            }
        }

        // -----------------------------------------------------------------
        // 5. Reqwest standalone `reqwest::get(url)` / `reqwest::post(url)`
        // -----------------------------------------------------------------
        if recv_lower == "reqwest"
            && matches!(
                method_lower.as_str(),
                "get" | "post" | "put" | "delete" | "patch" | "head"
            )
            && let Some(url) = call
                .args
                .first()
                .and_then(|a| a.string_value.as_deref())
                .filter(|s| !s.is_empty())
            {
                let host = extract_host_from_url(url).unwrap_or("reqwest");
                emit_external_service_call(
                    pf,
                    ctx.file_path,
                    &call.enclosing_id,
                    host,
                    &method_lower.to_ascii_uppercase(),
                    url,
                    call.line,
                );
            }

        // -----------------------------------------------------------------
        // 6. AWS SDK fluent setters: queue_url / topic_arn / target_arn / bucket / table_name
        // -----------------------------------------------------------------
        if has_aws
            || recv_lower.contains("send_message")
            || recv_lower.contains("receive_message")
            || recv_lower.contains("publish")
            || recv_lower.contains("put_object")
            || recv_lower.contains("get_object")
            || recv_lower.contains("get_item")
            || recv_lower.contains("put_item")
        {
            if method_lower == "queue_url" {
                if let Some(raw_q) = call
                    .args
                    .first()
                    .and_then(|a| a.string_value.as_deref())
                    .filter(|s| !s.is_empty())
                {
                    let queue_name = raw_q.rsplit('/').next().unwrap_or(raw_q);
                    let is_pub = !recv_lower.contains("receive_message");
                    emit_topic_edge(pf, &call.enclosing_id, "sqs", queue_name, is_pub);
                }
            } else if method_lower == "topic_arn" || method_lower == "target_arn" {
                if let Some(raw_arn) = call
                    .args
                    .first()
                    .and_then(|a| a.string_value.as_deref())
                    .filter(|s| !s.is_empty())
                {
                    let topic_name = raw_arn.rsplit(':').next().unwrap_or(raw_arn);
                    emit_topic_edge(pf, &call.enclosing_id, "sns", topic_name, true);
                }
            } else if method_lower == "bucket"
                && (recv_lower.contains("object") || recv_lower.contains("s3"))
            {
                if let Some(bucket) = call
                    .args
                    .first()
                    .and_then(|a| a.string_value.as_deref())
                    .filter(|s| !s.is_empty())
                {
                    let db_id = ids::database_id("S3", "aws-s3");
                    let ds_id = format!("ws:ds:s3:{}", bucket.to_ascii_lowercase());
                    pf.add_node(
                        ExtractedNode::new(&db_id, NodeKind::Database, "aws-s3")
                            .with_prop("engine", json!("S3"))
                            .with_prop("extension", json!("aws-sdk-s3")),
                    );
                    pf.add_node(
                        ExtractedNode::new(&ds_id, NodeKind::DataSet, bucket)
                            .with_prop("engine", json!("S3")),
                    );
                    pf.add_edge(ExtractedEdge::new(
                        &call.enclosing_id,
                        &db_id,
                        RelationshipKind::UsesDb,
                    ));
                    pf.add_edge(ExtractedEdge::new(
                        &db_id,
                        &ds_id,
                        RelationshipKind::Contains,
                    ));
                }
            } else if method_lower == "table_name"
                && (recv_lower.contains("_item")
                    || recv_lower.contains("query")
                    || recv_lower.contains("scan")
                    || recv_lower.contains("dynamo")
                    || recv_lower.contains("ddb"))
                && let Some(tname) = call
                    .args
                    .first()
                    .and_then(|a| a.string_value.as_deref())
                    .filter(|s| !s.is_empty())
                {
                    let tid = ids::table_id(tname);
                    pf.add_node(
                        ExtractedNode::new(&tid, NodeKind::Table, tname)
                            .with_path(ctx.file_path)
                            .with_file_path(ctx.file_path)
                            .with_prop("engine", json!("DynamoDB")),
                    );
                    let is_write = recv_lower.contains("put_item")
                        || recv_lower.contains("update_item")
                        || recv_lower.contains("delete_item");
                    let rel = if is_write {
                        RelationshipKind::WritesTo
                    } else {
                        RelationshipKind::ReadsFrom
                    };
                    pf.add_edge(ExtractedEdge::new(&call.enclosing_id, &tid, rel));
                }
        }

        // -----------------------------------------------------------------
        // 7. Tokio background task spawning: tokio::spawn / tokio::task::spawn / spawn_blocking
        // -----------------------------------------------------------------
        if matches!(method_lower.as_str(), "spawn" | "spawn_blocking" | "spawn_local")
            && (recv_lower == "tokio" || recv_lower == "tokio::task" || recv_lower == "task")
        {
            let ep_id = ids::entrypoint_id(
                ctx.project_name,
                "tokio-task",
                &format!("{}:{}", ctx.file_path, call.line),
            );
            pf.add_node(
                ExtractedNode::new(&ep_id, NodeKind::EntryPoint, format!("tokio::{}", call.method))
                    .with_path(ctx.file_path)
                    .with_file_path(ctx.file_path)
                    .with_language("rust")
                    .with_prop("kind", json!("background_task"))
                    .with_prop("framework", json!("tokio"))
                    .with_prop("line", json!(call.line)),
            );
            pf.add_edge(ExtractedEdge::new(
                &call.enclosing_id,
                &ep_id,
                RelationshipKind::Triggers,
            ));
        }
    }
}

fn emit_topic_edge(
    pf: &mut ParsedFile,
    enclosing_id: &str,
    broker: &str,
    topic: &str,
    is_publish: bool,
) {
    let tid = ids::topic_id(broker, topic);
    pf.add_node(
        ExtractedNode::new(&tid, NodeKind::Topic, topic)
            .with_prop("broker", json!(broker)),
    );
    let rel = if is_publish {
        RelationshipKind::Publishes
    } else {
        RelationshipKind::Consumes
    };
    pf.add_edge(ExtractedEdge::new(enclosing_id, &tid, rel));
}

fn extract_all_quoted_strings(raw: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let bytes = raw.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'"' {
            let start = i + 1;
            i += 1;
            while i < bytes.len() && bytes[i] != b'"' {
                if bytes[i] == b'\\' && i + 1 < bytes.len() {
                    i += 2;
                } else {
                    i += 1;
                }
            }
            if i < bytes.len() && i > start {
                out.push(&raw[start..i]);
            }
        }
        i += 1;
    }
    out
}

fn extract_host_from_url(url: &str) -> Option<&str> {
    let after_scheme = url
        .strip_prefix("https://")
        .or_else(|| url.strip_prefix("http://"))?;
    let host = after_scheme.split('/').next().unwrap_or(after_scheme);
    if !host.is_empty() && host.len() <= 80 {
        Some(host)
    } else {
        None
    }
}
