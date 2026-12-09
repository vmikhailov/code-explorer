//! JVM configuration semantics (`application*.yml`, `application*.yaml`, `bootstrap*.yml`,
//! `persistence.xml`, `web.xml`) operating purely over YAML/XML [`ce_uast::UastArena`]
//! produced by `ce-parser-common`.

use ce_ontology::{NodeKind, RelationshipKind};
use ce_uast::{NodeId, NodePayload, UastArena};

use crate::{ExtractedEdge, ExtractedNode, ParsedFile, ids};

/// Extracts JVM datasource URLs (`jdbc:*`, `mongodb://*`, `redis://*`) and outbound
/// service endpoints from YAML/XML configuration `UastArena`s.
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

    if (fname.starts_with("application") || fname.starts_with("bootstrap"))
        && (fname.ends_with(".yml") || fname.ends_with(".yaml") || fname.ends_with(".json"))
    {
        extract_spring_yaml_uast(arena, root, source, file_path, &file_id, pf);
    } else if fname == "persistence.xml" || fname == "web.xml" {
        extract_jvm_xml_config_uast(arena, root, source, file_path, &file_id, pf);
    }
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
    if low.starts_with("jdbc:postgresql:") || low.starts_with("r2dbc:postgresql:") {
        Some("postgresql")
    } else if low.starts_with("jdbc:mysql:")
        || low.starts_with("jdbc:mariadb:")
        || low.starts_with("r2dbc:mysql:")
    {
        Some("mysql")
    } else if low.starts_with("jdbc:h2:") {
        Some("h2")
    } else if low.starts_with("jdbc:oracle:") {
        Some("oracle")
    } else if low.starts_with("jdbc:sqlserver:") {
        Some("sqlserver")
    } else if low.starts_with("jdbc:sqlite:") {
        Some("sqlite")
    } else if low.starts_with("mongodb://") || low.starts_with("mongodb+srv://") {
        Some("mongodb")
    } else if low.starts_with("redis://") || low.starts_with("rediss://") {
        Some("redis")
    } else {
        None
    }
}
