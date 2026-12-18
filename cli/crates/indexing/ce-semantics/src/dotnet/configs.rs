//! `.NET` configuration semantics (`appsettings*.json`, `web.config`, `app.config`) operating
//! purely over JSON/XML [`ce_uast::UastArena`] produced by `ce-parser-common`.

use ce_ontology::{NodeKind, RelationshipKind};
use ce_uast::{NodeId, NodePayload, UastArena};

use crate::{ExtractedEdge, ExtractedNode, ParsedFile, ids};

/// Extracts `.NET` connection strings and external service URLs from a JSON (`appsettings*.json`)
/// or XML (`web.config`/`app.config`) `UastArena`.
pub fn apply_dotnet_config_uast(
    arena: &UastArena,
    root: NodeId,
    source: &str,
    file_path: &str,
    pf: &mut ParsedFile,
) {
    let file_id = ids::file_id(file_path);
    let fname = file_path
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or(file_path)
        .to_ascii_lowercase();

    if fname.starts_with("appsettings") && fname.ends_with(".json") {
        extract_appsettings_json_uast(arena, root, source, file_path, &file_id, pf);
    } else if fname == "web.config" || fname == "app.config" {
        extract_web_config_xml_uast(arena, root, source, file_path, &file_id, pf);
    }
}

/// Evaluates `.NET`-style configuration entries (`ConnectionStrings:*`) into a typed `Database` node.
pub fn classify_dotnet_config_kv(
    project_key: &str,
    rel_path: &str,
    key: &str,
    value: &str,
) -> Option<ce_ontology::GraphNode> {
    let low_key = key.to_ascii_lowercase();
    let low_val = value.to_ascii_lowercase();
    if low_val.is_empty()
        || !low_key.contains("connectionstring")
        || !looks_like_connection_string(value)
    {
        return None;
    }
    crate::typed_bridge::build_db_config_node(project_key, rel_path, key, &low_val)
}

fn extract_appsettings_json_uast(
    arena: &UastArena,
    root: NodeId,
    source: &str,
    file_path: &str,
    file_id: &str,
    pf: &mut ParsedFile,
) {
    walk_appsettings_json_uast(arena, root, source, file_path, file_id, None, pf);
}

fn walk_appsettings_json_uast(
    arena: &UastArena,
    node_id: NodeId,
    source: &str,
    file_path: &str,
    file_id: &str,
    section_prefix: Option<&str>,
    pf: &mut ParsedFile,
) {
    let Some(node) = arena.get(node_id) else {
        return;
    };
    if let NodePayload::KeyValueExpression {
        key,
        value: Some(val_id),
    } = &node.payload
    {
        let k = arena.slice_trimmed(*key, source).trim_matches('"');
        if k.eq_ignore_ascii_case("ConnectionStrings") {
            if let Some(obj) = arena.get(*val_id)
                && let NodePayload::CollectionExpression { elements, .. } = &obj.payload
            {
                for &entry_id in arena.children_of(*elements) {
                    if let Some(entry) = arena.get(entry_id)
                        && let NodePayload::KeyValueExpression {
                            key: conn_k,
                            value: Some(conn_v),
                        } = &entry.payload
                        && let Some(val_n) = arena.get(*conn_v)
                        && let NodePayload::LiteralExpression { value: lit, .. } = &val_n.payload
                    {
                        let conn_name = arena.slice_trimmed(*conn_k, source).trim_matches('"');
                        let conn_str = arena.slice_trimmed(*lit, source).trim_matches('"');
                        emit_connection_string_db(conn_name, conn_str, file_path, file_id, pf);
                    }
                }
            }
            return;
        }
        if let Some(obj) = arena.get(*val_id)
            && let NodePayload::CollectionExpression { elements, .. } = &obj.payload
        {
            if let Some(provider) = match_saas_provider_section(k)
                && !arena.children_of(*elements).is_empty()
            {
                emit_saas_config_nodes(provider, file_path, file_id, pf);
            }
            let next_prefix = match section_prefix {
                Some(p) => format!("{p}.{k}"),
                None => k.to_owned(),
            };
            for &child in arena.children_of(*elements) {
                walk_appsettings_json_uast(
                    arena,
                    child,
                    source,
                    file_path,
                    file_id,
                    Some(&next_prefix),
                    pf,
                );
            }
            return;
        }
        if let Some(val_n) = arena.get(*val_id)
            && let NodePayload::LiteralExpression { value: lit, .. } = &val_n.payload
        {
            let v = arena.slice_trimmed(*lit, source).trim_matches('"');
            let full_key = match section_prefix {
                Some(p) => format!("{p}.{k}"),
                None => k.to_owned(),
            };
            if (k.eq_ignore_ascii_case("ConnectionString")
                || k.eq_ignore_ascii_case("Connection")
                || k.to_ascii_lowercase().ends_with("connectionstring"))
                && !v.is_empty()
                && looks_like_connection_string(v)
            {
                emit_connection_string_db(&full_key, v, file_path, file_id, pf);
            } else if let Some(uri) = crate::uri::parse_uri(v)
                && uri.is_remote_rpc_endpoint()
            {
                let (line_no, _) = node.span.start_pos_1based();
                let svc = match uri.port {
                    Some(p) => format!("{}:{p}", uri.host),
                    None => uri.host.to_owned(),
                };
                crate::emit_external_service_call(pf, file_path, file_id, &svc, "HTTP", v, line_no);
            }
            return;
        }
    }
    let mut kids = Vec::new();
    arena.visit_direct_children(node_id, |c| kids.push(c));
    for c in kids {
        walk_appsettings_json_uast(arena, c, source, file_path, file_id, section_prefix, pf);
    }
}

fn extract_web_config_xml_uast(
    arena: &UastArena,
    root: NodeId,
    source: &str,
    file_path: &str,
    file_id: &str,
    pf: &mut ParsedFile,
) {
    arena.walk_preorder_pruning(root, |id| {
        let Some(node) = arena.get(id) else {
            return false;
        };
        if let NodePayload::UiElement {
            tag_name,
            attributes,
            ..
        } = &node.payload
            && arena.slice_trimmed(*tag_name, source).eq_ignore_ascii_case("add")
        {
            let mut name = "";
            let mut conn_str = "";
            let mut value_attr = "";
            for &aid in arena.children_of(*attributes) {
                if let Some(an) = arena.get(aid)
                    && let NodePayload::KeyValueExpression {
                        key,
                        value: Some(vid),
                    } = &an.payload
                    && let Some(vn) = arena.get(*vid)
                {
                    let k = arena.slice_trimmed(*key, source);
                    let v = arena.slice_trimmed(vn.span.slice(), source);
                    if k.eq_ignore_ascii_case("name") {
                        name = v;
                    } else if k.eq_ignore_ascii_case("connectionString") {
                        conn_str = v;
                    } else if k.eq_ignore_ascii_case("value") {
                        value_attr = v;
                    }
                }
            }
            if !name.is_empty() && !conn_str.is_empty() {
                emit_connection_string_db(name, conn_str, file_path, file_id, pf);
            }
            if let Some(uri) = crate::uri::parse_uri(value_attr)
                && uri.is_remote_rpc_endpoint()
            {
                let (line_no, _) = node.span.start_pos_1based();
                let svc = match uri.port {
                    Some(p) => format!("{}:{p}", uri.host),
                    None => uri.host.to_owned(),
                };
                crate::emit_external_service_call(
                    pf, file_path, file_id, &svc, "HTTP", value_attr, line_no,
                );
            }
        }
        true
    });
}

fn looks_like_connection_string(v: &str) -> bool {
    let low = v.to_ascii_lowercase();
    low.contains("database=")
        || low.contains("initial catalog=")
        || low.contains("data source=")
        || low.contains("host=")
        || low.contains("server=")
        || low.starts_with("postgres://")
        || low.starts_with("postgresql://")
        || low.starts_with("mongodb://")
        || low.starts_with("mongodb+srv://")
        || low.starts_with("redis://")
        || low.starts_with("rediss://")
        || low.starts_with("amqp://")
        || low.starts_with("amqps://")
        || low.contains("port=5432")
        || low.contains("port=3306")
        || low.contains(":6379")
}

fn extract_conn_str_kv<'a>(conn_str: &'a str, keys: &[&str]) -> Option<&'a str> {
    for part in conn_str.split(';') {
        let Some((k, v)) = part.split_once('=') else {
            continue;
        };
        let kt = k.trim();
        let vt = v.trim();
        if !vt.is_empty() && keys.iter().any(|cand| kt.eq_ignore_ascii_case(cand)) {
            return Some(vt);
        }
    }
    None
}

fn extract_uri_db_name(conn_str: &str) -> Option<&str> {
    let (_, after_scheme) = conn_str.split_once("://")?;
    let (_, after_slash) = after_scheme.split_once('/')?;
    let db = after_slash.split(['?', '#']).next()?.trim();
    if db.is_empty() { None } else { Some(db) }
}

fn is_generic_conn_key(conn_name: &str) -> bool {
    let leaf = conn_name.rsplit('.').next().unwrap_or(conn_name);
    let low = leaf.to_ascii_lowercase();
    matches!(
        low.as_str(),
        "defaultconnection" | "default" | "connectionstring" | "connection" | "dbconnection"
    ) || low.ends_with("connectionstring")
        || low.ends_with("connection")
}

fn emit_connection_string_db(
    conn_name: &str,
    conn_str: &str,
    file_path: &str,
    file_id: &str,
    pf: &mut ParsedFile,
) {
    let name_low = conn_name.to_ascii_lowercase();
    let low = conn_str.to_ascii_lowercase();

    if name_low.contains("rabbitmq")
        || name_low.contains("eventbus")
        || name_low.contains("servicebus")
        || name_low.contains("notificationhub")
        || name_low.contains("eventhub")
        || low.starts_with("amqp://")
        || low.starts_with("amqps://")
        || low.contains("host=rabbitmq")
        || low.contains("endpoint=sb://")
    {
        let broker = if low.contains("endpoint=sb://")
            || name_low.contains("servicebus")
            || name_low.contains("notificationhub")
            || name_low.contains("eventhub")
        {
            "azure_servicebus"
        } else {
            "rabbitmq"
        };
        let topic_id = ids::topic_id(broker, conn_name);
        pf.add_node(
            ExtractedNode::new(&topic_id, NodeKind::Topic, conn_name)
                .with_path(file_path)
                .with_file_path(file_path)
                .with_prop("broker", broker)
                .with_prop("channel", conn_name)
                .with_prop("target_kind", "broker"),
        );
        pf.add_edge(ExtractedEdge::new(
            file_id,
            &topic_id,
            RelationshipKind::Uses,
        ));
        pf.add_edge(ExtractedEdge::new(
            &topic_id,
            file_id,
            RelationshipKind::DeclaredIn,
        ));
        return;
    }

    if crate::typed_bridge::is_non_database_connection_string(&name_low, &low) {
        return;
    }

    let (engine, category) = if low.contains("postgres")
        || low.contains("npgsql")
        || low.contains("port=5432")
        || low.contains("user id=postgres")
        || low.contains("username=postgres")
        || (low.contains("host=") && !low.contains("mongodb") && !low.contains("mysql"))
    {
        ("PostgreSQL", "relational")
    } else if low.contains("mongodb") {
        ("MongoDB", "document")
    } else if low.contains("redis") || low.contains(":6379") || name_low.contains("redis") {
        ("Redis", "key_value")
    } else if low.contains("mysql") || low.contains("port=3306") {
        ("MySQL", "relational")
    } else if low.contains("sqlite")
        || low.contains("filename=")
        || low.contains(".db")
        || low.contains(":memory:")
    {
        ("SQLite", "relational")
    } else if low.contains("sqlserver")
        || low.contains("mssql")
        || low.contains("server=")
        || low.contains("data source=")
        || low.contains("initial catalog=")
        || low.contains("database=")
        || low.contains("trusted_connection=")
        || low.contains("integrated security=")
        || low.contains("multipleactiveresultsets=")
    {
        ("SqlServer", "relational")
    } else {
        return;
    };

    let extracted_db = extract_conn_str_kv(conn_str, &["Database", "Initial Catalog"])
        .or_else(|| extract_uri_db_name(conn_str))
        .or_else(|| {
            if engine == "SQLite" {
                extract_conn_str_kv(conn_str, &["Data Source", "Filename"])
            } else {
                None
            }
        });

    let resolved_name = if is_generic_conn_key(conn_name) {
        if let Some(db) = extracted_db {
            db.to_owned()
        } else {
            let leaf = conn_name.rsplit('.').next().unwrap_or(conn_name);
            let stripped = leaf
                .strip_suffix("ConnectionString")
                .or_else(|| leaf.strip_suffix("Connection"))
                .unwrap_or(leaf);
            if stripped.is_empty()
                || stripped.eq_ignore_ascii_case("Default")
                || stripped.eq_ignore_ascii_case("ConnectionString")
            {
                engine.to_owned()
            } else {
                stripped.to_owned()
            }
        }
    } else {
        conn_name.to_owned()
    };

    let db_id = ids::database_id(engine, &resolved_name);
    pf.add_node(
        ExtractedNode::new(&db_id, NodeKind::Database, &resolved_name)
            .with_path(file_path)
            .with_file_path(file_path)
            .with_prop("engine", engine)
            .with_prop("category", category)
            .with_prop("connection_name", conn_name),
    );
    pf.add_edge(ExtractedEdge::new(
        file_id,
        &db_id,
        RelationshipKind::UsesDb,
    ));
    pf.add_edge(ExtractedEdge::new(
        &db_id,
        file_id,
        RelationshipKind::DeclaredIn,
    ));
}

fn match_saas_provider_section(key: &str) -> Option<&'static str> {
    match key.to_ascii_lowercase().as_str() {
        "stripe" => Some("Stripe"),
        "auth0" => Some("Auth0"),
        "sendgrid" => Some("SendGrid"),
        "twilio" => Some("Twilio"),
        "okta" => Some("Okta"),
        "datadog" => Some("Datadog"),
        "sentry" => Some("Sentry"),
        "cloudflare" => Some("Cloudflare"),
        _ => None,
    }
}

fn emit_saas_config_nodes(
    provider: &str,
    file_path: &str,
    file_id: &str,
    pf: &mut ParsedFile,
) {
    let low = provider.to_ascii_lowercase();
    let ext_id = ids::external_service_id("config", &low);
    let cloud_id = format!("ws:cloudsvc:{low}");
    pf.add_node(
        ExtractedNode::new(&ext_id, NodeKind::ExternalService, provider)
            .with_path(file_path)
            .with_file_path(file_path)
            .with_prop("service_name", provider)
            .with_prop("provider", provider)
            .with_prop("protocol", "HTTPS"),
    );
    pf.add_node(
        ExtractedNode::new(&cloud_id, NodeKind::CloudService, provider)
            .with_path(file_path)
            .with_file_path(file_path)
            .with_prop("provider", provider)
            .with_prop("service_type", provider),
    );
    pf.add_edge(ExtractedEdge::new(
        &ext_id,
        &cloud_id,
        RelationshipKind::HostedIn,
    ));
    pf.add_edge(ExtractedEdge::new(
        &ext_id,
        file_id,
        RelationshipKind::DeclaredIn,
    ));
    pf.add_edge(ExtractedEdge::new(
        &cloud_id,
        file_id,
        RelationshipKind::DeclaredIn,
    ));
}

#[cfg(test)]
mod tests {
    use super::*;
    use ce_uast::{LiteralSyntaxKind, SourceSlice, TextSpan};

    fn span_for(src: &str, needle: &str) -> TextSpan {
        let Some(s) = src.find(needle) else {
            panic!("needle not found in fixture: {needle}");
        };
        let line = src[..s].bytes().filter(|&b| b == b'\n').count() as u32;
        TextSpan {
            start_byte: s as u32,
            end_byte: (s + needle.len()) as u32,
            start_line: line,
            start_col: 0,
            end_line: line,
            end_col: 0,
        }
    }

    fn kv_lit(arena: &mut UastArena, src: &str, k: &str, v: &str) -> NodeId {
        let ks = span_for(src, k);
        let vs = span_for(src, v);
        let vn = arena.alloc(
            vs,
            NodePayload::LiteralExpression {
                kind: LiteralSyntaxKind::String,
                value: vs.slice(),
            },
        );
        arena.alloc(
            ks,
            NodePayload::KeyValueExpression {
                key: ks.slice(),
                value: Some(vn),
            },
        )
    }

    #[test]
    fn extracts_postgres_options_generic_keys_rabbitmq_and_saas_sections() {
        let src = r#"{
  "ConnectionStrings": {
    "DefaultConnection": "Host=localhost;Port=5432;Database=orders_db;Username=postgres;",
    "OrdersDb": "Host=pg.internal;Database=orders;Username=app",
    "RabbitMQ": "amqp://guest:guest@localhost:5672"
  },
  "PostgresOptions": {
    "ConnectionString": "Server=pg.internal;Port=5432;Database=customers;User Id=postgres;"
  },
  "Stripe": {
    "ApiKey": "sk_test_123"
  }
}"#;
        let mut arena = UastArena::with_capacity(32);
        let e1 = kv_lit(&mut arena, src, "\"DefaultConnection\"", "\"Host=localhost;Port=5432;Database=orders_db;Username=postgres;\"");
        let e1b = kv_lit(&mut arena, src, "\"OrdersDb\"", "\"Host=pg.internal;Database=orders;Username=app\"");
        let e2 = kv_lit(&mut arena, src, "\"RabbitMQ\"", "\"amqp://guest:guest@localhost:5672\"");
        let cs_els = arena.push_children(&[e1, e1b, e2]);
        let cs_obj = arena.alloc(
            TextSpan::EMPTY,
            NodePayload::CollectionExpression {
                kind: ce_uast::CollectionSyntaxKind::Object,
                elements: cs_els,
            },
        );
        let cs_k = span_for(src, "\"ConnectionStrings\"").slice();
        let cs_kv = arena.alloc(
            TextSpan::EMPTY,
            NodePayload::KeyValueExpression {
                key: cs_k,
                value: Some(cs_obj),
            },
        );

        let pg_inner = kv_lit(&mut arena, src, "\"ConnectionString\"", "\"Server=pg.internal;Port=5432;Database=customers;User Id=postgres;\"");
        let pg_els = arena.push_children(&[pg_inner]);
        let pg_obj = arena.alloc(
            TextSpan::EMPTY,
            NodePayload::CollectionExpression {
                kind: ce_uast::CollectionSyntaxKind::Object,
                elements: pg_els,
            },
        );
        let pg_k = span_for(src, "\"PostgresOptions\"").slice();
        let pg_kv = arena.alloc(
            TextSpan::EMPTY,
            NodePayload::KeyValueExpression {
                key: pg_k,
                value: Some(pg_obj),
            },
        );

        let st_inner = kv_lit(&mut arena, src, "\"ApiKey\"", "\"sk_test_123\"");
        let st_els = arena.push_children(&[st_inner]);
        let st_obj = arena.alloc(
            TextSpan::EMPTY,
            NodePayload::CollectionExpression {
                kind: ce_uast::CollectionSyntaxKind::Object,
                elements: st_els,
            },
        );
        let st_k = span_for(src, "\"Stripe\"").slice();
        let st_kv = arena.alloc(
            TextSpan::EMPTY,
            NodePayload::KeyValueExpression {
                key: st_k,
                value: Some(st_obj),
            },
        );

        let root_children = arena.push_children(&[cs_kv, pg_kv, st_kv]);
        let root = arena.alloc(
            TextSpan::EMPTY,
            NodePayload::Document {
                children: root_children,
            },
        );
        let _ = SourceSlice::EMPTY;

        let mut pf = ParsedFile::new("appsettings.json", "json");
        apply_dotnet_config_uast(&arena, root, src, "appsettings.json", &mut pf);

        let dbs: Vec<(&str, Option<&str>)> = pf
            .nodes
            .iter()
            .filter(|n| n.kind == NodeKind::Database)
            .map(|n| (n.name.as_str(), n.prop("engine").and_then(|v| v.as_str())))
            .collect();
        assert!(dbs.contains(&("orders_db", Some("PostgreSQL"))), "dbs={dbs:?}");
        assert!(dbs.contains(&("OrdersDb", Some("PostgreSQL"))), "dbs={dbs:?}");
        assert!(dbs.contains(&("customers", Some("PostgreSQL"))), "dbs={dbs:?}");
        let cust_conn = pf
            .nodes
            .iter()
            .find(|n| n.kind == NodeKind::Database && n.name == "customers")
            .and_then(|n| n.prop("connection_name").and_then(|v| v.as_str()));
        assert_eq!(cust_conn, Some("PostgresOptions.ConnectionString"));
        assert!(!dbs.iter().any(|(n, _)| *n == "DefaultConnection" || *n == "ConnectionString"), "dbs={dbs:?}");

        assert!(
            pf.nodes.iter().any(|n| n.kind == NodeKind::Topic && n.name == "RabbitMQ"),
            "expected RabbitMQ Topic, got {:?}",
            pf.nodes
        );
        assert!(
            pf.nodes.iter().any(|n| n.kind == NodeKind::ExternalService && n.name == "Stripe"),
            "expected Stripe ExternalService"
        );
        assert!(
            pf.nodes.iter().any(|n| n.kind == NodeKind::CloudService && n.name == "Stripe"),
            "expected Stripe CloudService"
        );
    }
}
