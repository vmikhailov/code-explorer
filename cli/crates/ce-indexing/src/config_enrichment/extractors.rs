use super::*;

pub(super) fn process_kv_entries(
    entries: &[(String, String)],
    rel_path: &str,
    file_id: &str,
    owner: &OwnerIds,
    emitter: &mut ConfigEmitter<'_>,
) {
    let file_hint_engine = infer_file_default_db_engine(entries);

    for (key, value) in entries {
        let val = value.trim();
        if val.is_empty() || is_template_placeholder(val) {
            continue;
        }
        let lower_key = key.to_ascii_lowercase();
        let lower_val = val.to_ascii_lowercase();

        // 1. Connection strings (URI or ADO.NET / JDBC)
        if try_extract_connection_string(
            key,
            &lower_key,
            val,
            &lower_val,
            rel_path,
            file_id,
            owner,
            emitter,
        ) {
            continue;
        }

        // 2. Explicit database / dataset name keys (DB_NAME, POSTGRES_DB, MYSQL_DATABASE, CLICKHOUSE_DB, BQ_DATASET, etc.)
        if try_extract_db_or_dataset_key(
            key,
            &lower_key,
            val,
            file_hint_engine,
            rel_path,
            file_id,
            owner,
            emitter,
        ) {
            continue;
        }

        // 3. Message broker / queue / topic keys (RABBITMQ_*, KAFKA_*, QUEUE_*, TOPIC_*)
        if try_extract_broker_topic_key(key, &lower_key, val, rel_path, file_id, owner, emitter) {
            continue;
        }

        // 4. External service URLs & hostnames (*_URL, *_HOST, *_ENDPOINT, *_API_URL, *_SERVICE_URL, or http(s):// values)
        try_extract_external_service(key, &lower_key, val, &lower_val, rel_path, file_id, owner, emitter);
    }
}

pub(super) fn infer_file_default_db_engine(entries: &[(String, String)]) -> Option<(&'static str, &'static str)> {
    for (k, v) in entries {
        let lk = k.to_ascii_lowercase();
        let lv = v.to_ascii_lowercase();
        if lk.ends_with("db_connection")
            || lk.ends_with("db_driver")
            || lk.ends_with("db_type")
            || lk.ends_with("database_driver")
            || lk.ends_with("image")
        {
            if lv.contains("postgres") || lv.contains("pgsql") || lv.contains("npgsql") {
                return Some(("PostgreSQL", "relational"));
            }
            if lv.contains("mysql") || lv.contains("mariadb") {
                return Some(("MySQL", "relational"));
            }
            if lv.contains("clickhouse") {
                return Some(("ClickHouse", "analytics"));
            }
            if lv.contains("mongo") {
                return Some(("MongoDB", "document"));
            }
            if lv.contains("redis") || lv.contains("valkey") {
                return Some(("Redis", "cache"));
            }
            if lv.contains("mssql") || lv.contains("sqlserver") {
                return Some(("SQL Server", "relational"));
            }
            if lv.contains("sqlite") {
                return Some(("SQLite", "relational"));
            }
        }
        if lk.ends_with("db_port") || lk.ends_with("database_port") {
            match lv.as_str() {
                "5432" => return Some(("PostgreSQL", "relational")),
                "3306" => return Some(("MySQL", "relational")),
                "8123" | "9000" => return Some(("ClickHouse", "analytics")),
                "27017" => return Some(("MongoDB", "document")),
                "6379" => return Some(("Redis", "cache")),
                "1433" => return Some(("SQL Server", "relational")),
                _ => {}
            }
        }
    }
    None
}

#[allow(clippy::too_many_arguments)]
pub(super) fn try_extract_connection_string(
    key: &str,
    lower_key: &str,
    val: &str,
    lower_val: &str,
    rel_path: &str,
    file_id: &str,
    owner: &OwnerIds,
    emitter: &mut ConfigEmitter<'_>,
) -> bool {
    // Reject HTTP(S) / OIDC / OAuth2 URLs from DB classification
    if lower_val.starts_with("http://")
        || lower_val.starts_with("https://")
        || lower_val.contains("/protocol/openid-connect/")
        || lower_val.contains("/oauth2/")
    {
        return false;
    }

    // AMQP / RabbitMQ URI -> Topic
    if lower_val.starts_with("amqp://") || lower_val.starts_with("amqps://") {
        let ch = extract_uri_path_segment(val)
            .filter(|s| is_valid_resource_name(s))
            .or_else(|| {
                let leaf = extract_key_leaf(key);
                if is_valid_resource_name(leaf) && !is_ignored_broker_key(leaf) {
                    Some(leaf)
                } else {
                    None
                }
            })
            .unwrap_or("rabbitmq");
        emitter.emit_topic(
            "rabbitmq",
            ch,
            RelationshipKind::Publishes,
            key,
            rel_path,
            file_id,
            owner,
        );
        return true;
    }

    // Kafka URI
    if lower_val.starts_with("kafka://") {
        if let Some(ch) = extract_uri_path_segment(val).filter(|s| is_valid_resource_name(s)) {
            emitter.emit_topic(
                "kafka",
                ch,
                RelationshipKind::Publishes,
                key,
                rel_path,
                file_id,
                owner,
            );
        }
        return true;
    }

    // Detect DB engine from URI scheme or ADO.NET/JDBC signals
    let detected: Option<(&'static str, &'static str)> =
        if lower_val.starts_with("postgres://")
            || lower_val.starts_with("postgresql://")
            || lower_val.starts_with("jdbc:postgresql://")
            || lower_val.contains("port=5432")
            || lower_val.contains("username=postgres")
            || lower_val.contains("user id=postgres")
            || (has_conn_signal(lower_val)
                && (lower_key.contains("postgres") || lower_key.contains("npgsql")))
        {
            Some(("PostgreSQL", "relational"))
        } else if lower_val.starts_with("mysql://")
            || lower_val.starts_with("mariadb://")
            || lower_val.starts_with("jdbc:mysql://")
            || lower_val.contains("port=3306")
            || (has_conn_signal(lower_val)
                && (lower_key.contains("mysql") || lower_key.contains("mariadb")))
        {
            Some(("MySQL", "relational"))
        } else if lower_val.starts_with("mongodb://")
            || lower_val.starts_with("mongodb+srv://")
            || (has_conn_signal(lower_val) && lower_key.contains("mongo"))
        {
            Some(("MongoDB", "document"))
        } else if lower_val.starts_with("redis://")
            || lower_val.starts_with("rediss://")
            || lower_val.starts_with("valkey://")
            || lower_val.contains(":6379")
            || (has_conn_signal(lower_val)
                && (lower_key.contains("redis") || lower_key.contains("valkey")))
        {
            Some(("Redis", "cache"))
        } else if lower_val.starts_with("clickhouse://")
            || lower_val.starts_with("jdbc:clickhouse://")
            || (has_conn_signal(lower_val) && lower_key.contains("clickhouse"))
        {
            Some(("ClickHouse", "analytics"))
        } else if lower_val.starts_with("snowflake://")
            || lower_val.starts_with("jdbc:snowflake:")
            || lower_val.contains(".snowflakecomputing.com")
        {
            Some(("Snowflake", "analytics"))
        } else if lower_val.starts_with("jdbc:sqlserver://")
            || lower_val.starts_with("mssql://")
            || lower_val.starts_with("sqlserver://")
            || ((lower_val.contains("server=") || lower_val.contains("data source="))
                && (lower_val.contains("initial catalog=") || lower_val.contains("database=")))
        {
            Some(("SQL Server", "relational"))
        } else if lower_val.starts_with("sqlite://")
            || lower_val.starts_with("sqlite3://")
            || (lower_val.contains("data source=")
                && (lower_val.contains(".db") || lower_val.contains(".sqlite")))
        {
            Some(("SQLite", "relational"))
        } else {
            None
        };

    let Some((engine, db_type)) = detected else {
        return false;
    };

    let leaf = extract_key_leaf(key);
    if matches!(
        leaf.to_ascii_lowercase().as_str(),
        "image"
            | "container_name"
            | "dockerfile"
            | "build"
            | "restart"
            | "ports"
            | "expose"
            | "command"
            | "entrypoint"
            | "platform"
    ) {
        return false;
    }
    let catalog = extract_db_catalog(val, engine);
    let db_name = if let Some(cat) = catalog {
        cat
    } else if is_valid_resource_name(leaf)
        && !leaf.eq_ignore_ascii_case(engine)
        && !matches!(
            leaf.to_ascii_lowercase().as_str(),
            "url" | "uri" | "dsn" | "addr" | "address" | "host" | "conn" | "connection" | "redis"
                | "postgres" | "postgresql" | "mysql" | "mongodb" | "mongo" | "clickhouse"
                | "sqlite" | "sqlserver" | "mssql"
        )
    {
        leaf.to_owned()
    } else if engine == "Redis" {
        "cache".to_owned()
    } else {
        // Try second-to-last key segment (e.g. `ORDERS_DATABASE_URL` -> `orders`)
        extract_prefix_domain_from_key(key, engine).unwrap_or_else(|| "default".to_owned())
    };

    emitter.emit_database(engine, db_type, &db_name, key, rel_path, file_id, owner);
    true
}

#[allow(clippy::too_many_arguments)]
pub(super) fn try_extract_db_or_dataset_key(
    key: &str,
    lower_key: &str,
    val: &str,
    file_hint_engine: Option<(&'static str, &'static str)>,
    rel_path: &str,
    file_id: &str,
    owner: &OwnerIds,
    emitter: &mut ConfigEmitter<'_>,
) -> bool {
    let leaf = extract_key_leaf(lower_key);

    // BigQuery / Analytics DataSet keys
    let is_bq_dataset = lower_key == "bq_dataset"
        || lower_key == "bigquery_dataset"
        || lower_key.ends_with("_bq_dataset")
        || lower_key.ends_with("_bigquery_dataset")
        || lower_key.ends_with(":bq_dataset")
        || lower_key.ends_with(":bigquery_dataset")
        || ((lower_key.contains("bq") || lower_key.contains("bigquery"))
            && (lower_key.contains("dataset") || leaf == "dataset"));

    if is_bq_dataset {
        emitter.emit_dataset(val, "bigquery", key, rel_path, file_id, owner);
        return true;
    }

    let is_generic_dataset = lower_key == "dataset"
        || lower_key == "dataset_name"
        || lower_key == "dataset_id"
        || lower_key.ends_with("_dataset")
        || lower_key.ends_with("_dataset_name")
        || lower_key.ends_with("_dataset_id")
        || lower_key.ends_with(":dataset")
        || lower_key.ends_with(":dataset_name");

    if is_generic_dataset {
        emitter.emit_dataset(val, "dataset", key, rel_path, file_id, owner);
        return true;
    }

    // Explicit Database Name keys -> emit both Database + DataSet
    let explicit_engine: Option<(&'static str, &'static str)> =
        if lower_key == "postgres_db"
            || lower_key == "pgdatabase"
            || lower_key == "pg_database"
            || lower_key.ends_with("_postgres_db")
            || (lower_key.contains("postgres")
                && (lower_key.ends_with("_db")
                    || lower_key.ends_with("_database")
                    || lower_key.ends_with("_db_name")))
        {
            Some(("PostgreSQL", "relational"))
        } else if lower_key == "mysql_database"
            || lower_key == "mysql_db"
            || lower_key == "mariadb_database"
            || lower_key.ends_with("_mysql_db")
            || lower_key.ends_with("_mysql_database")
            || ((lower_key.contains("mysql") || lower_key.contains("mariadb"))
                && (lower_key.ends_with("_db")
                    || lower_key.ends_with("_database")
                    || lower_key.ends_with("_db_name")))
        {
            Some(("MySQL", "relational"))
        } else if lower_key == "clickhouse_db"
            || lower_key == "clickhouse_database"
            || lower_key.ends_with("_clickhouse_db")
            || (lower_key.contains("clickhouse")
                && (lower_key.ends_with("_db")
                    || lower_key.ends_with("_database")
                    || lower_key.ends_with("_db_name")))
        {
            Some(("ClickHouse", "analytics"))
        } else if lower_key == "mongo_db"
            || lower_key == "mongodb_db"
            || lower_key == "mongodb_database"
            || lower_key == "mongo_initdb_database"
        {
            Some(("MongoDB", "document"))
        } else if lower_key == "db_name"
            || lower_key == "db_database"
            || lower_key == "database_name"
            || lower_key.ends_with("_db_name")
            || lower_key.ends_with("_database_name")
            || lower_key.ends_with(":db_name")
            || lower_key.ends_with(":database_name")
        {
            Some(file_hint_engine.unwrap_or(("Database", "relational")))
        } else {
            None
        };

    if let Some((engine, db_type)) = explicit_engine
        && !val.contains("://") && is_valid_resource_name(val) {
            emitter.emit_database(engine, db_type, val, key, rel_path, file_id, owner);
            emitter.emit_dataset(val, engine, key, rel_path, file_id, owner);
            return true;
        }

    false
}

pub(super) fn try_extract_broker_topic_key(
    key: &str,
    lower_key: &str,
    val: &str,
    rel_path: &str,
    file_id: &str,
    owner: &OwnerIds,
    emitter: &mut ConfigEmitter<'_>,
) -> bool {
    let leaf = extract_key_leaf(lower_key);
    if is_ignored_broker_key(leaf) {
        return false;
    }

    let is_subscription_key = lower_key.ends_with("_sub")
        || lower_key.ends_with("_sub_name")
        || lower_key.ends_with("_subscription")
        || lower_key.ends_with("_subscription_name")
        || lower_key.ends_with("_consumer")
        || lower_key.ends_with("_consumer_queue")
        || lower_key.contains(":subscription")
        || lower_key.contains(":consumer");

    let is_topic_or_queue_key = lower_key.starts_with("queue_")
        || lower_key.starts_with("topic_")
        || lower_key.ends_with("_queue")
        || lower_key.ends_with("_queue_name")
        || lower_key.ends_with("_queues")
        || lower_key.ends_with("_topic")
        || lower_key.ends_with("_topic_name")
        || lower_key.ends_with("_topics")
        || lower_key.ends_with("_exchange")
        || lower_key.ends_with("_routing_key")
        || lower_key.ends_with("_channel")
        || lower_key.contains(":queue")
        || lower_key.contains(":topic")
        || is_subscription_key;

    if !is_topic_or_queue_key {
        return false;
    }

    let broker = if lower_key.contains("rabbitmq") || lower_key.contains("amqp") {
        "rabbitmq"
    } else if lower_key.contains("kafka") {
        "kafka"
    } else if lower_key.contains("sqs") {
        "sqs"
    } else if lower_key.contains("pubsub") {
        "pubsub"
    } else if lower_key.contains("nats") {
        "nats"
    } else {
        "queue"
    };

    if val.contains("://") {
        return false;
    }

    let rel_kind = if is_subscription_key {
        RelationshipKind::Consumes
    } else {
        RelationshipKind::Publishes
    };

    // Support comma-separated topic lists (e.g. `KAFKA_TOPICS=orders,payments`)
    let mut emitted_any = false;
    for part in val.split(',') {
        let topic = part.trim();
        if is_valid_resource_name(topic) && !is_ignored_broker_key(topic) {
            emitter.emit_topic(
                broker,
                topic,
                rel_kind,
                key,
                rel_path,
                file_id,
                owner,
            );
            emitted_any = true;
        }
    }
    emitted_any
}

#[allow(clippy::too_many_arguments)]
pub(super) fn try_extract_external_service(
    key: &str,
    lower_key: &str,
    val: &str,
    lower_val: &str,
    rel_path: &str,
    file_id: &str,
    owner: &OwnerIds,
    emitter: &mut ConfigEmitter<'_>,
) {
    // 1. Value starts with an HTTP(S)/WS(S)/gRPC URL
    if lower_val.starts_with("http://")
        || lower_val.starts_with("https://")
        || lower_val.starts_with("ws://")
        || lower_val.starts_with("wss://")
        || lower_val.starts_with("grpc://")
    {
        // Skip schema/repo/docs metadata keys
        if lower_key.contains("schema")
            || lower_key.contains("homepage")
            || lower_key.contains("repository")
            || lower_key.contains("docs")
            || lower_key.contains("license")
        {
            return;
        }
        if let Some((scheme, host)) = extract_url_scheme_and_host(val)
            && !is_ignored_host(host) && is_plausible_hostname(host) {
                emitter.emit_external_service(
                    host,
                    Some(val),
                    Some(scheme),
                    key,
                    rel_path,
                    file_id,
                    owner,
                    None,
                );
            }
        return;
    }

    // 2. Explicit service/endpoint/host key patterns with bare hostnames or Kubernetes DNS
    let is_service_key = lower_key.ends_with("_url")
        || lower_key.ends_with("_uri")
        || lower_key.ends_with("_host")
        || lower_key.ends_with("_hostname")
        || lower_key.ends_with("_endpoint")
        || lower_key.ends_with("_api_url")
        || lower_key.ends_with("_service_url")
        || lower_key.ends_with("_base_url")
        || lower_key.ends_with("_addr")
        || lower_key.ends_with("_address")
        || lower_key.ends_with("_domain")
        || lower_key.ends_with("_origin")
        || lower_key.ends_with(":url")
        || lower_key.ends_with(":baseurl")
        || lower_key.ends_with(":base_url")
        || lower_key.ends_with(":endpoint")
        || lower_key.ends_with(":host")
        || lower_key.ends_with(":serviceurl");

    // Do not treat DB_HOST / REDIS_HOST / POSTGRES_HOST / MYSQL_HOST / RABBITMQ_HOST / KAFKA_HOST
    // as HTTP ExternalService unless it is a Kubernetes service DNS name.
    let is_db_or_broker_host_key = (lower_key.contains("db_")
        || lower_key.contains("database_")
        || lower_key.contains("postgres")
        || lower_key.contains("mysql")
        || lower_key.contains("mariadb")
        || lower_key.contains("redis")
        || lower_key.contains("valkey")
        || lower_key.contains("mongo")
        || lower_key.contains("clickhouse")
        || lower_key.contains("rabbitmq")
        || lower_key.contains("kafka"))
        && !lower_val.contains(".svc.cluster.local");

    if is_service_key && !is_db_or_broker_host_key {
        let host = strip_port_and_path(val);
        if !host.is_empty() && !is_ignored_host(host) && is_plausible_hostname(host) {
            emitter.emit_external_service(
                host,
                None,
                None,
                key,
                rel_path,
                file_id,
                owner,
                None,
            );
        }
    } else if lower_val.contains(".svc.cluster.local") {
        let host = strip_port_and_path(val);
        if !host.is_empty() && is_plausible_hostname(host) {
            emitter.emit_external_service(
                host,
                None,
                Some("k8s"),
                key,
                rel_path,
                file_id,
                owner,
                None,
            );
        }
    }
}

// ---------------------------------------------------------------------------
// Parsing & Validation Helpers
// ---------------------------------------------------------------------------

pub(super) fn has_conn_signal(lower_val: &str) -> bool {
    lower_val.contains("://")
        || lower_val.starts_with("jdbc:")
        || lower_val.contains("host=")
        || lower_val.contains("server=")
        || lower_val.contains("data source=")
        || lower_val.contains("database=")
        || lower_val.contains("port=")
        || lower_val.contains(';')
}

pub(super) fn extract_db_catalog(conn_str: &str, engine: &str) -> Option<String> {
    // 1. ADO.NET key=value: Database=... or Initial Catalog=...
    for part in conn_str.split(';') {
        if let Some((k, v)) = part.split_once('=') {
            let kt = k.trim().to_ascii_lowercase();
            if kt == "database" || kt == "initial catalog" {
                let vt = v.trim().trim_matches(['"', '\'']);
                if is_valid_resource_name(vt) {
                    return Some(vt.to_owned());
                }
            }
            if engine.eq_ignore_ascii_case("SQLite")
                && (kt == "data source" || kt == "filename")
            {
                let vt = v.trim().trim_matches(['"', '\'']);
                let stem = Path::new(vt)
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .unwrap_or(vt);
                if is_valid_resource_name(stem) {
                    return Some(stem.to_owned());
                }
            }
        }
    }

    // 2. URI path segment: scheme://host[:port]/dbname[?params]
    if let Some(seg) = extract_uri_path_segment(conn_str)
        && is_valid_resource_name(seg) {
            // For Redis numeric DB index like `/0` or `/1`, skip numeric-only catalog
            if engine.eq_ignore_ascii_case("Redis") && seg.chars().all(|c| c.is_ascii_digit()) {
                return None;
            }
            return Some(seg.to_owned());
        }

    None
}

pub(super) fn extract_uri_path_segment(uri: &str) -> Option<&str> {
    let scheme_pos = uri.find("://")?;
    let after_scheme = &uri[scheme_pos + 3..];
    let slash_pos = after_scheme.find('/')?;
    let after_slash = &after_scheme[slash_pos + 1..];
    let end = after_slash
        .find(['?', '#', ';', ' ', '\t'])
        .unwrap_or(after_slash.len());
    let seg = after_slash[..end].trim().trim_matches('/');
    if seg.is_empty() || seg.contains('/') {
        None
    } else {
        Some(seg)
    }
}

pub(super) fn extract_url_scheme_and_host(url: &str) -> Option<(&str, &str)> {
    let scheme_pos = url.find("://")?;
    let scheme = &url[..scheme_pos];
    let rest = &url[scheme_pos + 3..];
    // Strip userinfo if present (user:pass@host)
    let authority_end = rest.find(['/', '?', '#', ' ', '\t']).unwrap_or(rest.len());
    let authority = &rest[..authority_end];
    let host_port = authority.rsplit('@').next().unwrap_or(authority);
    let host = if host_port.starts_with('[') {
        // IPv6 literal
        return None;
    } else {
        host_port.split(':').next().unwrap_or(host_port)
    };
    let host = host.trim().trim_end_matches('.');
    if host.is_empty() {
        None
    } else {
        Some((scheme, host))
    }
}

pub(super) fn strip_port_and_path(raw: &str) -> &str {
    let s = raw.trim();
    let s = s.rsplit('@').next().unwrap_or(s);
    let no_path = s.split(['/', '?', '#', ' ']).next().unwrap_or(s);
    let no_port = no_path.split(':').next().unwrap_or(no_path);
    no_port.trim().trim_end_matches('.')
}

pub(super) fn is_ignored_host(host: &str) -> bool {
    let lower = host.to_ascii_lowercase();
    if IGNORED_HOSTS.contains(&lower.as_str()) {
        return true;
    }
    if lower.ends_with(".example.com")
        || lower.ends_with(".example.org")
        || lower.ends_with(".example.net")
        || lower.ends_with(".localhost")
    {
        return true;
    }
    // Reject bare IPv4 addresses (e.g. 127.0.0.1, 10.0.0.1, 192.168.1.1)
    if lower.split('.').count() == 4
        && lower.split('.').all(|seg| !seg.is_empty() && seg.chars().all(|c| c.is_ascii_digit()))
    {
        return true;
    }
    false
}

pub(super) fn is_plausible_hostname(host: &str) -> bool {
    if host.len() < 3 || host.len() > 253 {
        return false;
    }
    if is_template_placeholder(host) {
        return false;
    }
    if !host.contains('.') {
        return false;
    }
    let lower = host.to_ascii_lowercase();
    for ext in NON_HOST_EXTENSIONS {
        if lower.ends_with(ext) {
            return false;
        }
    }
    let mut labels = host.split('.');
    let mut count = 0usize;
    let mut last_label = "";
    for label in &mut labels {
        if label.is_empty() || label.len() > 63 {
            return false;
        }
        if label.starts_with('-') || label.ends_with('-') {
            return false;
        }
        if !label
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
        {
            return false;
        }
        last_label = label;
        count += 1;
    }
    if count < 2 {
        return false;
    }
    // TLD must be at least 2 ASCII alphabetic characters (rejects version numbers like `1.2.3`)
    last_label.len() >= 2 && last_label.chars().all(|c| c.is_ascii_alphabetic())
}

pub(super) fn is_template_placeholder(val: &str) -> bool {
    val.contains("{{")
        || val.contains("${")
        || val.starts_with('%')
        || val.starts_with('<')
        || val.starts_with('$')
}

pub(super) fn is_valid_resource_name(name: &str) -> bool {
    if name.is_empty() || name.len() > 128 {
        return false;
    }
    if name.starts_with('-') || name.starts_with('.') {
        return false;
    }
    if is_template_placeholder(name) {
        return false;
    }
    if name.contains('/') || name.contains(':') || name.contains(' ') || name.contains('\t') {
        return false;
    }
    if name.chars().all(|c| c.is_ascii_digit() || c == '.') {
        return false;
    }
    let lower = name.to_ascii_lowercase();
    if matches!(
        lower.as_str(),
        "true" | "false" | "on" | "off" | "yes" | "no" | "enabled" | "disabled" | "none" | "null" | "nil" | "undefined"
    ) {
        return false;
    }
    if GENERIC_RESOURCE_NAMES.contains(&lower.as_str()) {
        return false;
    }
    name.chars().any(|c| c.is_ascii_alphabetic())
}

pub(super) fn is_ignored_broker_key(token: &str) -> bool {
    let lower = token.to_ascii_lowercase();
    IGNORED_BROKER_KEYS.contains(&lower.as_str())
}

pub(super) fn extract_key_leaf(key: &str) -> &str {
    let sep = key.rfind([':', '.', '_']);
    match sep {
        Some(idx) if idx + 1 < key.len() => &key[idx + 1..],
        _ => key,
    }
}

pub(super) fn extract_prefix_domain_from_key(key: &str, engine: &str) -> Option<String> {
    let lower_engine = engine.to_ascii_lowercase();
    for seg in key.split([':', '.', '_']) {
        let ls = seg.to_ascii_lowercase();
        if ls.is_empty()
            || ls == lower_engine
            || matches!(
                ls.as_str(),
                "db" | "database" | "url" | "uri" | "dsn" | "conn" | "connection"
                    | "connectionstring" | "connectionstrings" | "postgres" | "postgresql"
                    | "pg" | "mysql" | "mariadb" | "redis" | "valkey" | "mongo" | "mongodb"
                    | "clickhouse" | "sqlite" | "sqlserver" | "mssql" | "default" | "primary"
                    | "main" | "read" | "write" | "replica"
            )
        {
            continue;
        }
        if is_valid_resource_name(seg) {
            return Some(seg.to_owned());
        }
    }
    None
}

pub(super) fn slugify(s: &str) -> String {
    s.chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() {
                c.to_ascii_lowercase()
            } else {
                '_'
            }
        })
        .collect()
}

