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

fn extract_appsettings_json_uast(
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
        if let NodePayload::KeyValueExpression {
            key,
            value: Some(val_id),
        } = &node.payload
        {
            let k = arena.slice_trimmed(*key, source);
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
                            && let NodePayload::LiteralExpression { value: lit, .. } =
                                &val_n.payload
                        {
                            let conn_name = arena.slice_trimmed(*conn_k, source);
                            let conn_str = arena.slice_trimmed(*lit, source);
                            emit_connection_string_db(conn_name, conn_str, file_path, file_id, pf);
                        }
                    }
                }
                return false;
            }
            if let Some(val_n) = arena.get(*val_id)
                && let NodePayload::LiteralExpression { value: lit, .. } = &val_n.payload
            {
                let v = arena.slice_trimmed(*lit, source).trim_matches('"');
                if let Some(uri) = crate::uri::parse_uri(v)
                    && uri.is_remote_rpc_endpoint()
                {
                    let (line_no, _) = node.span.start_pos_1based();
                    let svc = match uri.port {
                        Some(p) => format!("{}:{p}", uri.host),
                        None => uri.host.to_owned(),
                    };
                    crate::emit_external_service_call(pf, file_path, file_id, &svc, "HTTP", v, line_no);
                }
            }
        }
        true
    });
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

fn emit_connection_string_db(
    conn_name: &str,
    conn_str: &str,
    file_path: &str,
    file_id: &str,
    pf: &mut ParsedFile,
) {
    let low = conn_str.to_ascii_lowercase();
    let engine = if low.contains("postgres") || low.contains("port=5432") || low.contains("host=") {
        "postgresql"
    } else if low.contains("mongodb") {
        "mongodb"
    } else if low.contains("redis") || low.contains(":6379") {
        "redis"
    } else if low.contains("mysql") || low.contains("port=3306") {
        "mysql"
    } else if low.contains("sqlite") || low.ends_with(".db") {
        "sqlite"
    } else {
        "sqlserver"
    };
    let db_id = ids::database_id(engine, conn_name);
    pf.add_node(
        ExtractedNode::new(&db_id, NodeKind::Database, conn_name)
            .with_path(file_path)
            .with_file_path(file_path)
            .with_prop("engine", engine)
            .with_prop("connection_name", conn_name),
    );
    pf.add_edge(ExtractedEdge::new(
        file_id,
        &db_id,
        RelationshipKind::UsesDb,
    ));
}
