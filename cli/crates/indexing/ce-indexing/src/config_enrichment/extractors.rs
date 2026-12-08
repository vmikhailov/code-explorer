use super::*;

pub(super) fn process_kv_entries(
    entries: &[(String, String)],
    rel_path: &str,
    file_id: &str,
    owner: &OwnerIds,
    emitter: &mut ConfigEmitter<'_>,
) {
    for (key, value) in entries {
        let val = value.trim();
        if val.is_empty() || is_template_placeholder(val) {
            continue;
        }
        let lower_key = key.to_ascii_lowercase();
        let lower_val = val.to_ascii_lowercase();

        // 1. DatabaseConfigurationDescriptor: connection strings only (URI or ADO.NET / JDBC)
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

        // 2. MessageBrokerConfigurationDescriptor: rabbitmq / amqp / kafka entries only
        if try_extract_broker_topic_key(key, &lower_key, val, &lower_val, rel_path, file_id, owner, emitter) {
            continue;
        }

        // 3. ConfigurationIndex.InspectAndRegisterUrl: http(s):// and lb:// URLs
        try_extract_external_service(key, &lower_key, val, &lower_val, rel_path, file_id, owner, emitter);
    }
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

    // Gate matching DatabaseConfigurationDescriptor.cs:25-51
    let is_conn_string_key = lower_key.starts_with("connectionstrings:")
        || lower_key == "connectionstring"
        || lower_key.ends_with(":connectionstring")
        || lower_key.contains("database_url")
        || lower_key.contains("db_connection")
        || lower_key.contains("connection_string")
        || lower_key.contains("valkey_addr")
        || lower_key.contains("redis_addr");
    let is_db_val = lower_val.starts_with("postgres://")
        || lower_val.starts_with("postgresql://")
        || lower_val.starts_with("jdbc:postgresql://")
        || lower_val.starts_with("mongodb://")
        || lower_val.starts_with("mongodb+srv://")
        || lower_val.starts_with("redis://")
        || lower_val.starts_with("rediss://")
        || lower_val.starts_with("valkey://")
        || lower_val.starts_with("jdbc:sqlserver://")
        || lower_val.starts_with("jdbc:mysql://")
        || lower_val.starts_with("mysql://")
        || (lower_val.contains("data source=") && lower_val.contains(".db"))
        || ((lower_val.contains("host=")
            || lower_val.contains("server=")
            || lower_val.contains("data source="))
            && (lower_val.contains("database=") || lower_val.contains("initial catalog=")));
    if !is_conn_string_key && !is_db_val {
        return false;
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
    let is_fallback_schema = catalog.is_none();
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
        if let Some(ref pname) = owner.project_name
            && !pname.trim().is_empty()
        {
            pname.trim().to_owned()
        } else {
            "cache".to_owned()
        }
    } else if let Some(ref pname) = owner.project_name
        && !owner.is_lib_or_test
        && !pname.trim().is_empty()
    {
        pname.trim().to_owned()
    } else {
        return true;
    };

    emitter.emit_database(
        engine,
        db_type,
        &db_name,
        is_fallback_schema,
        key,
        rel_path,
        file_id,
        owner,
    );
    true
}

#[allow(clippy::too_many_arguments)]
pub(super) fn try_extract_broker_topic_key(
    key: &str,
    lower_key: &str,
    val: &str,
    lower_val: &str,
    rel_path: &str,
    file_id: &str,
    owner: &OwnerIds,
    emitter: &mut ConfigEmitter<'_>,
) -> bool {
    // Mirrors MessageBrokerConfigurationDescriptor.cs:30-56
    let leaf = extract_key_leaf(key);
    if is_ignored_broker_key(leaf) {
        return false;
    }

    let broker = if lower_key.contains("rabbitmq")
        || lower_val.starts_with("amqp://")
        || lower_val.starts_with("amqps://")
    {
        "rabbitmq"
    } else if lower_key.contains("kafka") {
        "kafka"
    } else {
        return false;
    };

    let ch = extract_uri_path_segment(val)
        .filter(|s| is_valid_resource_name(s))
        .or_else(|| {
            if lower_val.starts_with("amqp://")
                || lower_val.starts_with("amqps://")
                || lower_val.starts_with("kafka://")
            {
                (is_valid_resource_name(leaf) && !is_ignored_broker_key(leaf)).then_some(leaf)
            } else if !val.contains("://") && is_valid_resource_name(val) {
                Some(val)
            } else {
                None
            }
        });

    if let Some(topic) = ch
        && !is_ignored_broker_key(topic)
        && !topic.eq_ignore_ascii_case("default")
    {
        emitter.emit_topic(
            broker,
            topic,
            RelationshipKind::Publishes,
            key,
            rel_path,
            file_id,
            owner,
        );
        return true;
    }
    false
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
    // Mirrors ConfigurationIndex.InspectAndRegisterUrl (lines 447-522): http://, https://, lb:// only
    if !(lower_val.starts_with("http://")
        || lower_val.starts_with("https://")
        || lower_val.starts_with("lb://"))
    {
        return;
    }

    if lower_key.contains("schema")
        || lower_key.contains("homepage")
        || lower_key.contains("repository")
        || lower_key.contains("docs")
        || lower_key.contains("license")
        || lower_key.contains("queue_url")
        || lower_key.ends_with(":queueurl")
        || lower_key.ends_with(".queueurl")
        || lower_key == "scope"
        || lower_key == "scopes"
        || lower_key.ends_with(":scope")
        || lower_key.ends_with(".scope")
        || lower_key.ends_with(":scopes")
        || lower_key.ends_with(".scopes")
    {
        return;
    }

    if let Some((scheme, host)) = extract_url_scheme_and_host(val)
        && !host.to_ascii_lowercase().starts_with("sqs.")
        && !is_ignored_host(host)
        && is_plausible_hostname(host)
    {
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

