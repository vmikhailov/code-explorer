//! JVM configuration semantics (`application*.yml`, `application*.yaml`, `bootstrap*.yml`,
//! `persistence.xml`, `web.xml`) operating purely over YAML/XML [`ce_uast::UastArena`]
//! produced by `ce-parser-common`.

use ce_ontology::{NodeKind, RelationshipKind};
use ce_uast::{NodeId, NodePayload, UastArena};

use crate::{ExtractedEdge, ExtractedNode, ParsedFile, UnresolvedRef, ids, normalize_http_route};

/// Extracts JVM datasource URLs (`jdbc:*`, `mongodb://*`, `redis://*`), outbound
/// service endpoints, Liquibase tables/queries, Seam routes/components, Dubbo XML services,
/// GWT descriptors, and MyBatis XML mapper queries/tables from YAML/XML `UastArena`s.
pub fn apply_jvm_config_uast(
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

    if ((fname.starts_with("application") || fname.starts_with("bootstrap"))
        && (fname.ends_with(".yml") || fname.ends_with(".yaml") || fname.ends_with(".json")))
        || fname.ends_with(".properties")
        || fname.ends_with(".ini")
        || fname.ends_with(".cfg")
        || fname.ends_with(".conf")
    {
        extract_spring_yaml_uast(arena, root, source, file_path, &file_id, pf);
        return;
    }

    if !fname.ends_with(".xml") {
        return;
    }

    if fname == "persistence.xml" || fname == "web.xml" {
        extract_jvm_xml_config_uast(arena, root, source, file_path, &file_id, pf);
    }
    if source.contains("<databaseChangeLog") {
        extract_liquibase_xml_uast(arena, root, source, file_path, &file_id, pf);
    }
    if fname == "pages.xml" || source.contains("<pages") {
        extract_seam_pages_xml_uast(arena, root, source, file_path, &file_id, pf);
    }
    if fname == "urlrewrite.xml" || source.contains("<urlrewrite") {
        extract_urlrewrite_xml_uast(arena, root, source, file_path, &file_id, pf);
    }
    if fname == "components.xml" || source.contains("<components") {
        extract_seam_components_xml_uast(arena, root, source, &file_id, pf);
    }
    if source.contains("<dubbo:") || source.contains("dubbo.apache.org") || source.contains("code.alibabatech.com/schema/dubbo") {
        extract_dubbo_xml_uast(arena, root, source, file_path, &file_id, pf);
    }
    if fname.ends_with(".gwt.xml") || fname.ends_with(".ui.xml") {
        extract_gwt_xml_uast(arena, root, source, file_path, &file_id, &fname, pf);
    }
    if source.contains("<mapper") {
        extract_mybatis_mapper_xml_uast(arena, root, source, file_path, &file_id, pf);
    }
}

/// Evaluates JVM/Spring configuration entries (`datasource.url`, `jdbc:*`, `redis.host`,
/// `kafka.bootstrap*`) into typed Layer 4 nodes.
pub fn classify_jvm_config_kv(
    project_key: &str,
    rel_path: &str,
    key: &str,
    value: &str,
    line: u32,
) -> Option<ce_ontology::GraphNode> {
    let low_key = key.to_ascii_lowercase();
    let low_val = value.to_ascii_lowercase();
    if low_val.is_empty() {
        return None;
    }
    if low_key.contains("datasource.url") || low_val.starts_with("jdbc:") {
        return crate::typed_bridge::build_db_config_node(project_key, rel_path, key, &low_val);
    }
    if low_key.contains("redis.host") || low_key.contains("redis_url") {
        return Some(
            ce_ontology::GraphNode::new(
                "cache:redis",
                "redis",
                ce_ontology::NodeData::Cache(ce_ontology::CacheProps {
                    engine: Some(ce_ontology::CacheEngineKind::Redis),
                    key_pattern: None,
                }),
            )
            .with_file_path(rel_path),
        );
    }
    if low_key.contains("kafka.bootstrap") || low_key.contains("bootstrap-servers") {
        return Some(
            ce_ontology::GraphNode::new(
                format!("ext:{project_key}:{value}@{line}"),
                "kafka",
                ce_ontology::NodeData::ExternalService(ce_ontology::ExternalServiceProps {
                    protocol: ce_ontology::EndpointProtocol::Message,
                    http_method: None,
                    target: value.to_owned(),
                    target_kind: ce_ontology::TargetRefKind::Concrete,
                    service_name: Some("kafka".to_owned()),
                    project_name: Some(project_key.to_owned()),
                    line,
                }),
            )
            .with_file_path(rel_path),
        );
    }
    None
}

fn extract_spring_yaml_uast(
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
            && let Some(val_n) = arena.get(*val_id)
            && let NodePayload::LiteralExpression { value: lit, .. } = &val_n.payload
        {
            let k = arena.slice_trimmed(*key, source);
            let v = arena.slice_trimmed(*lit, source).trim_matches(['"', '\'']);
            let (line_no, _) = node.span.start_pos_1based();
            inspect_config_value(k, v, line_no, file_path, file_id, pf);
        }
        true
    });
}

fn extract_jvm_xml_config_uast(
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
            && arena
                .slice_trimmed(*tag_name, source)
                .eq_ignore_ascii_case("property")
        {
            let mut prop_name = "";
            let mut prop_val = "";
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
                        prop_name = v;
                    } else if k.eq_ignore_ascii_case("value") {
                        prop_val = v;
                    }
                }
            }
            if !prop_val.is_empty() {
                let (line_no, _) = node.span.start_pos_1based();
                inspect_config_value(prop_name, prop_val, line_no, file_path, file_id, pf);
            }
        }
        true
    });
}

fn inspect_config_value(
    key: &str,
    val: &str,
    line_no: u32,
    file_path: &str,
    file_id: &str,
    pf: &mut ParsedFile,
) {
    let low = val.to_ascii_lowercase();
    if let Some(engine) = infer_jvm_db_engine(&low) {
        let db_name = if key.is_empty() { engine } else { key };
        let db_id = ids::database_id(engine, db_name);
        pf.add_node(
            ExtractedNode::new(&db_id, NodeKind::Database, db_name)
                .with_path(file_path)
                .with_file_path(file_path)
                .with_prop("engine", engine),
        );
        pf.add_edge(ExtractedEdge::new(file_id, &db_id, RelationshipKind::UsesDb));
        return;
    }

    if let Some(uri) = crate::uri::parse_uri(val)
        && uri.is_remote_rpc_endpoint()
    {
        let svc = match uri.port {
            Some(p) => format!("{}:{p}", uri.host),
            None => uri.host.to_owned(),
        };
        crate::emit_external_service_call(pf, file_path, file_id, &svc, "HTTP", val, line_no);
    }
}

fn infer_jvm_db_engine(low: &str) -> Option<&'static str> {
    if low.starts_with("jdbc:postgresql:")
        || low.starts_with("r2dbc:postgresql:")
        || low.starts_with("postgres://")
        || low.starts_with("postgresql://")
        || low.starts_with("postgresql+")
    {
        Some("postgresql")
    } else if low.starts_with("jdbc:mysql:")
        || low.starts_with("jdbc:mariadb:")
        || low.starts_with("r2dbc:mysql:")
        || low.starts_with("mysql://")
        || low.starts_with("mysql+")
        || low.starts_with("mariadb://")
    {
        Some("mysql")
    } else if low.starts_with("jdbc:h2:") {
        Some("h2")
    } else if low.starts_with("jdbc:oracle:") {
        Some("oracle")
    } else if low.starts_with("jdbc:sqlserver:")
        || low.starts_with("mssql://")
        || low.starts_with("mssql+")
        || low.starts_with("sqlserver://")
    {
        Some("sqlserver")
    } else if low.starts_with("jdbc:sqlite:") || low.starts_with("sqlite://") {
        Some("sqlite")
    } else if low.starts_with("mongodb://") || low.starts_with("mongodb+srv://") {
        Some("mongodb")
    } else if low.starts_with("redis://") || low.starts_with("rediss://") {
        Some("redis")
    } else {
        None
    }
}

fn xml_attr<'a>(arena: &'a UastArena, attributes: ce_uast::NodeRange, src: &'a str, key_name: &str) -> Option<&'a str> {
    for &aid in arena.children_of(attributes) {
        if let Some(an) = arena.get(aid)
            && let NodePayload::KeyValueExpression {
                key,
                value: Some(vid),
            } = &an.payload
            && arena.slice_trimmed(*key, src).eq_ignore_ascii_case(key_name)
            && let Some(vn) = arena.get(*vid)
        {
            let raw = match &vn.payload {
                NodePayload::LiteralExpression { value, .. } => arena.slice_trimmed(*value, src),
                _ => arena.slice_trimmed(vn.span.slice(), src),
            };
            let trimmed = raw.trim().trim_matches(['"', '\'']);
            if !trimmed.is_empty() {
                return Some(trimmed);
            }
        }
    }
    None
}

fn xml_element_inner_text(node_span: ce_uast::TextSpan, tag: &str, src: &str) -> String {
    let start = node_span.start_byte as usize;
    let end = (node_span.end_byte as usize).min(src.len());
    if start < end {
        let open_slice = &src[start..end];
        if open_slice.trim_end().ends_with("/>") {
            return String::new();
        }
    }
    let after_open = if end < src.len() && src.as_bytes()[end] == b'>' {
        &src[end + 1..]
    } else if end <= src.len() {
        &src[end..]
    } else {
        return String::new();
    };
    let close_tag = format!("</{tag}");
    let close_pos = after_open
        .find(&close_tag)
        .or_else(|| {
            let low_after = after_open.to_ascii_lowercase();
            let low_close = close_tag.to_ascii_lowercase();
            low_after.find(&low_close)
        });
    let Some(end_idx) = close_pos else {
        return String::new();
    };
    strip_xml_tags(&after_open[..end_idx])
}

fn xml_element_raw_inner<'a>(node_span: ce_uast::TextSpan, tag: &str, src: &'a str) -> &'a str {
    let end = (node_span.end_byte as usize).min(src.len());
    let after_open = if end < src.len() && src.as_bytes()[end] == b'>' {
        &src[end + 1..]
    } else if end <= src.len() {
        &src[end..]
    } else {
        return "";
    };
    let close_tag = format!("</{tag}");
    let close_pos = after_open.find(&close_tag).or_else(|| {
        after_open
            .to_ascii_lowercase()
            .find(&close_tag.to_ascii_lowercase())
    });
    match close_pos {
        Some(idx) => &after_open[..idx],
        None => "",
    }
}

fn strip_xml_tags(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let bytes = raw.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'<' {
            // Unwrap `<![CDATA[ ... ]]>` keeping its SQL body intact.
            if raw[i..].starts_with("<![CDATA[") {
                let inner_start = i + 9;
                if let Some(rel_end) = raw[inner_start..].find("]]>") {
                    out.push(' ');
                    out.push_str(&raw[inner_start..inner_start + rel_end]);
                    out.push(' ');
                    i = inner_start + rel_end + 3;
                    continue;
                }
            }
            // Strip XML comments `<!-- ... -->`.
            if raw[i..].starts_with("<!--") {
                let inner_start = i + 4;
                if let Some(rel_end) = raw[inner_start..].find("-->") {
                    out.push(' ');
                    i = inner_start + rel_end + 3;
                    continue;
                }
            }
            // Only treat `<` as an XML tag when followed by `/`, `?`, `!`, or tag-start ASCII char;
            // preserve SQL comparison operators like `WHERE a < 10 AND b > 5`.
            let next_byte = bytes.get(i + 1).copied();
            let is_xml_tag = next_byte.is_some_and(|b| {
                b.is_ascii_alphabetic() || matches!(b, b'/' | b'?' | b'!' | b'_')
            });
            if is_xml_tag && let Some(rel_gt) = raw[i + 1..].find('>') {
                out.push(' ');
                i += 1 + rel_gt + 1;
                continue;
            }
        }
        let Some(ch) = raw[i..].chars().next() else {
            break;
        };
        out.push(ch);
        i += ch.len_utf8();
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn emit_config_table_edge(
    pf: &mut ParsedFile,
    file_path: &str,
    from_id: &str,
    table_name: &str,
    is_write: bool,
) {
    let clean = table_name.trim().trim_matches(['"', '\'', '`', '[', ']']);
    if clean.is_empty() {
        return;
    }
    let tbl_id = ids::table_id(clean);
    pf.add_node(
        ExtractedNode::new(&tbl_id, NodeKind::Table, clean)
            .with_path(file_path)
            .with_file_path(file_path),
    );
    let kind = if is_write {
        RelationshipKind::WritesTo
    } else {
        RelationshipKind::ReadsFrom
    };
    pf.add_edge(ExtractedEdge::new(from_id, &tbl_id, kind));
}

fn emit_sql_query_and_tables(
    pf: &mut ParsedFile,
    file_path: &str,
    file_id: &str,
    query_name: &str,
    sql_text: &str,
    line_no: u32,
) -> String {
    let preview: String = sql_text.chars().take(400).collect();
    let q_id = ids::query_id(file_path, query_name);
    pf.add_node(
        ExtractedNode::new(&q_id, NodeKind::Query, query_name)
            .with_path(file_path)
            .with_file_path(file_path)
            .with_line_range(line_no, line_no)
            .with_prop("raw_sql_preview", preview.as_str())
            .with_prop("query_text", preview.as_str()),
    );
    pf.add_edge(ExtractedEdge::new(file_id, &q_id, RelationshipKind::Contains));

    for op in crate::sql::extract_sql_table_ops(sql_text) {
        emit_config_table_edge(pf, file_path, &q_id, &op.table_name, op.is_write);
    }
    q_id
}

fn extract_liquibase_xml_uast(
    arena: &UastArena,
    root: NodeId,
    src: &str,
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
        {
            let tag = arena.slice_trimmed(*tag_name, src);
            let local = tag.rsplit(':').next().unwrap_or(tag);
            let (line_no, _) = node.span.start_pos_1based();
            match local {
                "createTable" | "addColumn" | "dropTable" | "addPrimaryKey" | "createIndex" => {
                    if let Some(tbl) = xml_attr(arena, *attributes, src, "tableName") {
                        emit_config_table_edge(pf, file_path, file_id, tbl, true);
                    }
                }
                "renameTable" => {
                    if let Some(tbl) = xml_attr(arena, *attributes, src, "newTableName") {
                        emit_config_table_edge(pf, file_path, file_id, tbl, true);
                    }
                    if let Some(tbl) = xml_attr(arena, *attributes, src, "oldTableName") {
                        emit_config_table_edge(pf, file_path, file_id, tbl, true);
                    }
                }
                "addForeignKeyConstraint" => {
                    if let Some(tbl) = xml_attr(arena, *attributes, src, "baseTableName") {
                        emit_config_table_edge(pf, file_path, file_id, tbl, true);
                    }
                    if let Some(tbl) = xml_attr(arena, *attributes, src, "referencedTableName") {
                        emit_config_table_edge(pf, file_path, file_id, tbl, false);
                    }
                }
                "sql" => {
                    let sql_text = xml_element_inner_text(node.span, tag, src);
                    if !sql_text.is_empty() {
                        let qname = crate::sql::classify_sql_query_name(&sql_text);
                        emit_sql_query_and_tables(pf, file_path, file_id, qname, &sql_text, line_no);
                    }
                }
                _ => {}
            }
        }
        true
    });
}

fn extract_seam_pages_xml_uast(
    arena: &UastArena,
    root: NodeId,
    src: &str,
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
        {
            let tag = arena.slice_trimmed(*tag_name, src);
            let local = tag.rsplit(':').next().unwrap_or(tag);
            let (line_no, _) = node.span.start_pos_1based();
            if (local == "page" || local == "redirect")
                && let Some(view_id) = xml_attr(arena, *attributes, src, "view-id")
            {
                let route = normalize_http_route("", view_id);
                let ep_id = ids::endpoint_id("seam", "GET", &route);
                pf.add_node(
                    ExtractedNode::new(&ep_id, NodeKind::Endpoint, format!("GET:{route}"))
                        .with_path(file_path)
                        .with_file_path(file_path)
                        .with_language("xml")
                        .with_line_range(line_no, line_no)
                        .with_prop("http_method", "GET")
                        .with_prop("route", route.as_str())
                        .with_prop("framework", "seam"),
                );
                pf.add_edge(ExtractedEdge::new(file_id, &ep_id, RelationshipKind::Exposes));
                if let Some(action) = xml_attr(arena, *attributes, src, "action") {
                    let clean = action
                        .trim_start_matches("#{")
                        .trim_start_matches("${")
                        .trim_end_matches('}');
                    if let Some((bean, meth)) = clean.split_once('.') {
                        let m = meth.split('(').next().unwrap_or(meth).trim();
                        if !m.is_empty() {
                            pf.add_unresolved(
                                UnresolvedRef::new(&ep_id, m, RelationshipKind::Triggers)
                                    .with_qualifier(bean.trim())
                                    .with_line(line_no),
                            );
                        }
                    }
                }
            }
        }
        true
    });
}

fn extract_urlrewrite_xml_uast(
    arena: &UastArena,
    root: NodeId,
    src: &str,
    file_path: &str,
    file_id: &str,
    pf: &mut ParsedFile,
) {
    arena.walk_preorder_pruning(root, |id| {
        let Some(node) = arena.get(id) else {
            return false;
        };
        if let NodePayload::UiElement { tag_name, .. } = &node.payload
            && arena
                .slice_trimmed(*tag_name, src)
                .rsplit(':')
                .next()
                .unwrap_or("")
                .eq_ignore_ascii_case("from")
        {
            let text = xml_element_inner_text(node.span, "from", src);
            let clean = text.trim().trim_start_matches('^').trim_end_matches('$');
            if !clean.is_empty() {
                let (line_no, _) = node.span.start_pos_1based();
                let route = normalize_http_route("", clean);
                let ep_id = ids::endpoint_id("urlrewrite", "GET", &route);
                pf.add_node(
                    ExtractedNode::new(&ep_id, NodeKind::Endpoint, format!("GET:{route}"))
                        .with_path(file_path)
                        .with_file_path(file_path)
                        .with_language("xml")
                        .with_line_range(line_no, line_no)
                        .with_prop("http_method", "GET")
                        .with_prop("route", route.as_str())
                        .with_prop("framework", "urlrewrite"),
                );
                pf.add_edge(ExtractedEdge::new(file_id, &ep_id, RelationshipKind::Exposes));
            }
        }
        true
    });
}

fn extract_seam_components_xml_uast(
    arena: &UastArena,
    root: NodeId,
    src: &str,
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
            && arena
                .slice_trimmed(*tag_name, src)
                .rsplit(':')
                .next()
                .unwrap_or("")
                .eq_ignore_ascii_case("component")
            && let Some(cls) = xml_attr(arena, *attributes, src, "class")
        {
            let (line_no, _) = node.span.start_pos_1based();
            let simple = cls.rsplit('.').next().unwrap_or(cls);
            pf.add_unresolved(
                UnresolvedRef::new(file_id, simple, RelationshipKind::UsesType).with_line(line_no),
            );
        }
        true
    });
}

fn extract_dubbo_xml_uast(
    arena: &UastArena,
    root: NodeId,
    src: &str,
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
        {
            let tag = arena.slice_trimmed(*tag_name, src).to_ascii_lowercase();
            let (line_no, _) = node.span.start_pos_1based();
            if tag == "dubbo:service"
                && let Some(iface) = xml_attr(arena, *attributes, src, "interface")
            {
                let proto = xml_attr(arena, *attributes, src, "protocol").unwrap_or("dubbo");
                let route = format!("/{iface}");
                let ep_id = ids::endpoint_id("dubbo", "RPC", &route);
                pf.add_node(
                    ExtractedNode::new(&ep_id, NodeKind::Endpoint, format!("RPC:{route}"))
                        .with_path(file_path)
                        .with_file_path(file_path)
                        .with_language("xml")
                        .with_line_range(line_no, line_no)
                        .with_prop("http_method", "RPC")
                        .with_prop("route", route.as_str())
                        .with_prop("protocol", proto)
                        .with_prop("framework", "dubbo"),
                );
                pf.add_edge(ExtractedEdge::new(file_id, &ep_id, RelationshipKind::Exposes));
                let simple = iface.rsplit('.').next().unwrap_or(iface);
                pf.add_unresolved(
                    UnresolvedRef::new(&ep_id, simple, RelationshipKind::ImplementedBy)
                        .with_line(line_no),
                );
            } else if tag == "dubbo:reference"
                && let Some(iface) = xml_attr(arena, *attributes, src, "interface")
            {
                let proto = xml_attr(arena, *attributes, src, "protocol").unwrap_or("dubbo");
                let svc_name = iface.rsplit('.').next().unwrap_or(iface);
                let url = format!("{proto}://{iface}");
                crate::emit_external_service_call(
                    pf, file_path, file_id, svc_name, proto, &url, line_no,
                );
            }
        }
        true
    });
}

fn extract_gwt_xml_uast(
    arena: &UastArena,
    root: NodeId,
    src: &str,
    file_path: &str,
    file_id: &str,
    fname: &str,
    pf: &mut ParsedFile,
) {
    if fname.ends_with(".ui.xml") {
        if let Some(stem) = file_path
            .rsplit(['/', '\\'])
            .next()
            .and_then(|f| f.strip_suffix(".ui.xml"))
            && !stem.is_empty()
        {
            pf.add_unresolved(
                UnresolvedRef::new(file_id, stem, RelationshipKind::UsesType).with_line(1),
            );
        }
        return;
    }
    arena.walk_preorder_pruning(root, |id| {
        let Some(node) = arena.get(id) else {
            return false;
        };
        if let NodePayload::UiElement {
            tag_name,
            attributes,
            ..
        } = &node.payload
            && arena
                .slice_trimmed(*tag_name, src)
                .eq_ignore_ascii_case("entry-point")
            && let Some(cls) = xml_attr(arena, *attributes, src, "class")
        {
            let (line_no, _) = node.span.start_pos_1based();
            let simple = cls.rsplit('.').next().unwrap_or(cls);
            pf.add_unresolved(
                UnresolvedRef::new(file_id, simple, RelationshipKind::UsesType).with_line(line_no),
            );
        }
        true
    });
}

fn extract_mybatis_mapper_xml_uast(
    arena: &UastArena,
    root: NodeId,
    src: &str,
    file_path: &str,
    file_id: &str,
    pf: &mut ParsedFile,
) {
    let mut namespace: Option<&str> = None;
    let mut sql_fragments: Vec<(&str, String)> = Vec::new();
    let mut statements: Vec<(&str, &str, u32, String)> = Vec::new();

    arena.walk_preorder_pruning(root, |id| {
        let Some(node) = arena.get(id) else {
            return false;
        };
        if let NodePayload::UiElement {
            tag_name,
            attributes,
            ..
        } = &node.payload
        {
            let tag = arena.slice_trimmed(*tag_name, src);
            let local = tag.rsplit(':').next().unwrap_or(tag).to_ascii_lowercase();
            let (line_no, _) = node.span.start_pos_1based();
            match local.as_str() {
                "mapper" => {
                    namespace = xml_attr(arena, *attributes, src, "namespace");
                }
                "sql" => {
                    if let Some(frag_id) = xml_attr(arena, *attributes, src, "id") {
                        sql_fragments.push((frag_id, xml_element_inner_text(node.span, tag, src)));
                    }
                }
                "select" | "insert" | "update" | "delete" => {
                    if let Some(stmt_id) = xml_attr(arena, *attributes, src, "id") {
                        let raw_inner = xml_element_raw_inner(node.span, tag, src);
                        let mut expanded = raw_inner.to_owned();
                        for (fid, fsql) in &sql_fragments {
                            let pat1 = format!("refid=\"{fid}\"");
                            let pat2 = format!("refid='{fid}'");
                            if expanded.contains(&pat1) || expanded.contains(&pat2) {
                                // Replace <include refid="..."/> tags with fragment body
                                expanded = expand_include_refid(&expanded, fid, fsql);
                            }
                        }
                        let sql_text = strip_xml_tags(&expanded);
                        statements.push((
                            match local.as_str() {
                                "select" => "select",
                                "insert" => "insert",
                                "update" => "update",
                                _ => "delete",
                            },
                            stmt_id,
                            line_no,
                            sql_text,
                        ));
                    }
                }
                _ => {}
            }
        }
        true
    });

    let short_ns = namespace
        .map(|ns| ns.rsplit('.').next().unwrap_or(ns))
        .unwrap_or("");
    for (_stmt_kind, stmt_id, line_no, sql_text) in statements {
        let q_name = if short_ns.is_empty() {
            stmt_id.to_owned()
        } else {
            format!("{short_ns}.{stmt_id}")
        };
        let q_id = emit_sql_query_and_tables(pf, file_path, file_id, &q_name, &sql_text, line_no);
        if !short_ns.is_empty() {
            pf.add_unresolved(
                UnresolvedRef::new(&q_id, stmt_id, RelationshipKind::CalledBy)
                    .with_qualifier(short_ns)
                    .with_line(line_no),
            );
        }
    }
}

fn expand_include_refid(xml: &str, refid: &str, fragment_sql: &str) -> String {
    const MAX_EXPANSIONS: usize = 32;
    const MAX_EXPANDED_LEN: usize = 64 * 1024;
    if refid.is_empty() {
        return xml.to_owned();
    }
    let mut out = xml.to_owned();
    let mut expansions = 0usize;
    for quote in ['"', '\''] {
        let needle = format!("refid={quote}{refid}{quote}");
        // Guard against direct self-referential `<sql id="X"><include refid="X"/></sql>` cycles.
        if fragment_sql.contains(&needle) {
            continue;
        }
        let mut search_from = 0usize;
        while expansions < MAX_EXPANSIONS && out.len() <= MAX_EXPANDED_LEN {
            let Some(rel_pos) = out[search_from..].find(&needle) else {
                break;
            };
            let pos = search_from + rel_pos;
            let Some(start) = out[..pos].rfind('<') else {
                search_from = pos + needle.len();
                continue;
            };
            let tag_head = out[start + 1..pos].trim_start();
            let is_include_tag = tag_head
                .split(|c: char| c.is_ascii_whitespace() || c == '/')
                .next()
                .is_some_and(|t| {
                    let local = t.rsplit(':').next().unwrap_or(t);
                    local.eq_ignore_ascii_case("include")
                });
            let Some(rel_end) = out[pos..].find('>') else {
                break;
            };
            let end = pos + rel_end + 1;
            if !is_include_tag {
                search_from = end;
                continue;
            }
            if out.len().saturating_sub(end - start).saturating_add(fragment_sql.len())
                > MAX_EXPANDED_LEN
            {
                break;
            }
            out.replace_range(start..end, fragment_sql);
            search_from = start + fragment_sql.len();
            expansions += 1;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn expand_include_refid_blocks_cycles_and_preserves_non_include_tags() {
        // Direct self-cycle must terminate without looping or OOM.
        let cyclic = r#"SELECT * FROM orders <include refid="self"/>"#;
        let res = expand_include_refid(cyclic, "self", r#"<include refid="self"/>"#);
        assert_eq!(res, cyclic);

        // Normal expansion replaces `<include refid="cols"/>` only.
        let xml = r#"SELECT <include refid="cols"/> FROM orders WHERE a < 10"#;
        let expanded = expand_include_refid(xml, "cols", "id, total");
        assert_eq!(expanded, "SELECT id, total FROM orders WHERE a < 10");
    }

    #[test]
    fn strip_xml_tags_preserves_sql_comparisons_and_unwraps_cdata() {
        let raw = "SELECT * FROM users WHERE age < 30 AND score > 10 <if test=\"x\">AND active = 1</if> <![CDATA[AND amount < 500]]>";
        let stripped = strip_xml_tags(raw);
        assert!(stripped.contains("age < 30 AND score > 10"), "got: {stripped}");
        assert!(stripped.contains("AND active = 1"), "got: {stripped}");
        assert!(stripped.contains("AND amount < 500"), "got: {stripped}");
        assert!(!stripped.contains("<if"), "got: {stripped}");
    }
}
