//! Declarative library, framework, and cloud SDK semantic extensions for Rust (`.rs`).

mod catalog_1;
mod catalog_2;
mod structural;

use std::sync::LazyLock;

use ce_ontology::{NodeKind, RelationshipKind};
use serde_json::json;

use crate::{
    CallSite, DataStoreRule, DeclarativeExtension, ExtensionRegistry, ExtractedEdge, ExtractedNode,
    HttpRouteRule, MessagingRule, OutboundHttpRule, ParsedFile, SemanticContext, SqlSinkRule,
    emit_external_service_call, extract_sql_table_ops, ids, looks_like_sql,
};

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

/// Applies Rust-specific semantic patterns that require inspection beyond generic declarative rules.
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
    let has_nats = ctx.matches_any_pattern(&["async-nats*", "async_nats*", "nats*"]);
    let has_tonic = ctx.matches_any_pattern(&["tonic*"]);
    let has_aws =
        ctx.matches_any_pattern(&["aws-sdk-*", "aws_sdk_*", "aws-config*", "aws_config*"]);

    let mut sql_seq: usize = 0;

    for call in calls {
        let method_lower = call.method.to_ascii_lowercase();
        let recv_lower = call.receiver.to_ascii_lowercase();
        let full_lower = call.full_callee.to_ascii_lowercase();

        // 1. SQLx compile-time macros & Pool connectors
        if (full_lower.starts_with("sqlx::query")
            || matches!(
                method_lower.as_str(),
                "query!" | "query_as!" | "query_scalar!"
            )
            || (recv_lower == "sqlx"
                && matches!(method_lower.as_str(), "query" | "query_as" | "query_scalar")))
            && let Some(sql_text) = call
                .args
                .iter()
                .take(3)
                .find_map(|a| a.string_value.as_deref().filter(|s| looks_like_sql(s)))
        {
            sql_seq += 1;
            let q_id = ids::query_id(ctx.file_path, &format!("sqlx_{}_{}", call.line, sql_seq));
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
                pf.add_edge(ExtractedEdge::new(&q_id, &tid, rel));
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

        // 2. rdkafka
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
            && let Some(arg0) = call.args.first()
        {
            let mut found_any = false;
            for topic in extract_all_quoted_strings(arg0.raw) {
                if !topic.is_empty() {
                    emit_topic_edge(pf, &call.enclosing_id, "kafka", topic, false);
                    found_any = true;
                }
            }
            if !found_any
                && let Some(topic) = arg0.string_value.as_deref().filter(|s| !s.is_empty())
            {
                emit_topic_edge(pf, &call.enclosing_id, "kafka", topic, false);
            }
        }

        // 3. Lapin (RabbitMQ)
        if method_lower == "basic_publish"
            && (has_lapin
                || recv_lower.contains("channel")
                || recv_lower.contains("chan")
                || recv_lower.contains("amqp"))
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
            && (has_lapin
                || recv_lower.contains("channel")
                || recv_lower.contains("chan")
                || recv_lower.contains("amqp"))
            && let Some(queue) = call
                .args
                .first()
                .and_then(|a| a.string_value.as_deref())
                .filter(|s| !s.is_empty())
        {
            emit_topic_edge(pf, &call.enclosing_id, "rabbitmq", queue, false);
        }

        // 3b. async-nats (NATS)
        if has_nats
            && (recv_lower.contains("nats")
                || recv_lower.contains("nc")
                || recv_lower.contains("client")
                || recv_lower.contains("jetstream")
                || recv_lower.contains("js"))
        {
            if matches!(
                method_lower.as_str(),
                "publish" | "publish_with_headers" | "request"
            ) && let Some(subject) = call
                .args
                .first()
                .and_then(|a| a.string_value.as_deref())
                .filter(|s| !s.is_empty())
            {
                emit_topic_edge(pf, &call.enclosing_id, "nats", subject, true);
            } else if matches!(method_lower.as_str(), "subscribe" | "queue_subscribe")
                && let Some(subject) = call
                    .args
                    .first()
                    .and_then(|a| a.string_value.as_deref())
                    .filter(|s| !s.is_empty())
            {
                emit_topic_edge(pf, &call.enclosing_id, "nats", subject, false);
            }
        }

        // 4. Tonic gRPC Client::connect
        if method_lower == "connect"
            && (recv_lower.ends_with("client") || (has_tonic && recv_lower.contains("client")))
        {
            let url = call
                .args
                .first()
                .and_then(|a| a.string_value.as_deref())
                .unwrap_or(call.receiver);
            let recv_leaf = call.receiver.rsplit("::").next().unwrap_or(call.receiver).trim();
            let svc_name = if !recv_leaf.is_empty()
                && !matches!(
                    recv_leaf.to_ascii_lowercase().as_str(),
                    "client" | "endpoint" | "channel" | "tonic"
                ) {
                recv_leaf
            } else if url.starts_with("http://") || url.starts_with("https://") {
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
            ) && let Some(n) = pf.nodes.iter_mut().rev().find(|n| n.id == eid)
            {
                n.set_prop("protocol", "gRPC");
            }
        }

        // 5. Reqwest standalone `reqwest::get(url)`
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

        // 6. AWS SDK S3 & DynamoDB fluent setters (SQS/SNS handled with full UAST resolution in hooks.rs)
        if has_aws
            || recv_lower.contains("put_object")
            || recv_lower.contains("get_object")
            || recv_lower.contains("get_item")
            || recv_lower.contains("put_item")
        {
            if method_lower == "bucket"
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

        // 7. Tokio background tasks
        if matches!(
            method_lower.as_str(),
            "spawn" | "spawn_blocking" | "spawn_local"
        ) && (recv_lower == "tokio" || recv_lower == "tokio::task" || recv_lower == "task")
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

pub(super) fn emit_topic_edge(
    pf: &mut ParsedFile,
    enclosing_id: &str,
    broker: &str,
    topic: &str,
    is_publish: bool,
) {
    let tid = ids::topic_id(broker, topic);
    pf.add_node(
        ExtractedNode::new(&tid, NodeKind::Topic, topic).with_prop("broker", json!(broker)),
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

/// Normalizes an AWS SQS queue URL / SNS topic ARN or config expression into a kebab-case
/// resource name, returning an empty string when the expression carries no specific name
/// (e.g. `self`, `queue_url`, `&self.publish.topic_arn`).
pub fn clean_aws_topic_or_queue_name(raw: &str) -> String {
    let mut clean = raw.trim().trim_start_matches(['&', '*']).trim().to_string();
    if clean.is_empty() {
        return String::new();
    }

    let mut is_literal = false;
    if clean.starts_with('"') && clean.ends_with('"') && clean.len() >= 2 {
        clean = clean[1..clean.len() - 1].to_string();
        is_literal = true;
    }

    if let Some(last_slash) = clean.rfind('/')
        && last_slash + 1 < clean.len()
    {
        clean = clean[last_slash + 1..].to_string();
        is_literal = true;
    }

    if clean.to_ascii_lowercase().starts_with("arn:aws:")
        && let Some(last_colon) = clean.rfind(':')
        && last_colon + 1 < clean.len()
    {
        clean = clean[last_colon + 1..].to_string();
        is_literal = true;
    }

    if !is_literal {
        clean = normalize_rust_expr_path(&clean);
        if let Some((_, last_field)) = clean.rsplit_once('.') {
            clean = last_field.to_string();
        }
        for prefix in ["sns_", "sqs_"] {
            if clean.len() > prefix.len()
                && clean
                    .as_bytes()
                    .get(..prefix.len())
                    .is_some_and(|b| b.eq_ignore_ascii_case(prefix.as_bytes()))
            {
                clean = clean[prefix.len()..].to_string();
                break;
            }
        }
    }

    for suffix in ["_url", "_arn", "-url", "-arn"] {
        if clean.len() >= suffix.len()
            && clean
                .as_bytes()
                .get(clean.len() - suffix.len()..)
                .is_some_and(|b| b.eq_ignore_ascii_case(suffix.as_bytes()))
        {
            clean.truncate(clean.len() - suffix.len());
            break;
        }
    }

    let normalized = clean
        .replace('_', "-")
        .to_ascii_lowercase()
        .trim_matches('-')
        .to_string();

    if normalized.is_empty()
        || matches!(
            normalized.as_str(),
            "queue"
                | "topic"
                | "url"
                | "arn"
                | "self"
                | "q"
                | "t"
                | "name"
                | "target"
                | "sqs"
                | "sns"
        )
    {
        return String::new();
    }

    let mut chars = normalized.chars();
    let Some(first) = chars.next() else {
        return String::new();
    };
    if !(first.is_ascii_lowercase() || first.is_ascii_digit()) {
        return String::new();
    }
    if !chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '.' || c == '-') {
        return String::new();
    }

    normalized
}

fn normalize_rust_expr_path(raw: &str) -> String {
    let mut clean = raw.trim().trim_start_matches(['&', '*']).trim();
    if let Some(rest) = clean.strip_prefix("mut ") {
        clean = rest.trim();
    }
    let mut s = clean.to_string();
    for conv in [
        ".clone()",
        ".to_string()",
        ".to_owned()",
        ".as_str()",
        ".as_ref()",
        ".as_deref()",
        ".into()",
        ".unwrap()",
        ".borrow()",
        ".deref()",
    ] {
        s = s.replace(conv, "");
    }
    // Strip empty `()` (with optional inner whitespace)
    let mut out = String::with_capacity(s.len());
    let bytes = s.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'(' {
            let mut j = i + 1;
            while j < bytes.len() && bytes[j].is_ascii_whitespace() {
                j += 1;
            }
            if j < bytes.len() && bytes[j] == b')' {
                i = j + 1;
                continue;
            }
        }
        let Some(ch) = s[i..].chars().next() else {
            break;
        };
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

/// Expands a Rust `use` tree such as `a::b::{c, d::{e, f}}` into flattened `::` paths,
/// stripping aliases (`as Alias`), wildcard `*`, and trailing `::self`.
pub fn expand_use_tree(tree: &str) -> Vec<String> {
    let without_aliases = strip_use_aliases(tree);
    let compact: String = without_aliases
        .chars()
        .filter(|c| !c.is_whitespace())
        .collect();
    let mut results = Vec::new();
    expand_use_recursive(&compact, &[], &mut results);
    results
}

fn strip_use_aliases(tree: &str) -> String {
    let mut out = String::with_capacity(tree.len());
    let bytes = tree.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i].is_ascii_whitespace() {
            let mut j = i;
            while j < bytes.len() && bytes[j].is_ascii_whitespace() {
                j += 1;
            }
            if j + 2 < bytes.len()
                && &bytes[j..j + 2] == b"as"
                && bytes[j + 2].is_ascii_whitespace()
            {
                let mut k = j + 2;
                while k < bytes.len() && bytes[k].is_ascii_whitespace() {
                    k += 1;
                }
                if k < bytes.len() && (bytes[k].is_ascii_alphabetic() || bytes[k] == b'_') {
                    while k < bytes.len()
                        && (bytes[k].is_ascii_alphanumeric() || bytes[k] == b'_')
                    {
                        k += 1;
                    }
                    i = k;
                    continue;
                }
            }
        }
        let Some(ch) = tree[i..].chars().next() else {
            break;
        };
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

fn expand_use_recursive(tree: &str, prefix: &[String], results: &mut Vec<String>) {
    if tree.is_empty() {
        return;
    }
    let Some(brace_idx) = tree.find('{') else {
        let mut segments: Vec<String> = prefix.to_vec();
        for seg in tree.split("::") {
            if !seg.is_empty() && seg != "*" {
                segments.push(seg.to_string());
            }
        }
        if segments.last().is_some_and(|s| s == "self") {
            segments.pop();
        }
        if !segments.is_empty() {
            results.push(segments.join("::"));
        }
        return;
    };

    let head = tree[..brace_idx].trim_end_matches(':');
    let Some(close_idx) = find_matching_brace(tree, brace_idx) else {
        return;
    };
    let mut next_prefix = prefix.to_vec();
    for seg in head.split("::") {
        if !seg.is_empty() {
            next_prefix.push(seg.to_string());
        }
    }
    for part in split_top_level_commas(&tree[brace_idx + 1..close_idx]) {
        expand_use_recursive(part, &next_prefix, results);
    }
}

fn find_matching_brace(text: &str, open_idx: usize) -> Option<usize> {
    let mut depth = 0usize;
    for (offset, ch) in text[open_idx..].char_indices() {
        match ch {
            '{' => depth += 1,
            '}' => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    return Some(open_idx + offset);
                }
            }
            _ => {}
        }
    }
    None
}

fn split_top_level_commas(text: &str) -> Vec<&str> {
    let mut parts = Vec::new();
    let mut depth = 0usize;
    let mut start = 0usize;
    for (idx, ch) in text.char_indices() {
        match ch {
            '{' => depth += 1,
            '}' => depth = depth.saturating_sub(1),
            ',' if depth == 0 => {
                parts.push(&text[start..idx]);
                start = idx + 1;
            }
            _ => {}
        }
    }
    if start < text.len() {
        parts.push(&text[start..]);
    }
    parts
}
