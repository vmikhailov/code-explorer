//! Layer 5 `DbSchema` materialization (`PostIndexAnalyzer.Databases.InMemory.Helpers.cs`).

use ce_ontology::{NodeKind, RelationshipKind};
use ce_parsers_shared::{ExtractedEdge, ExtractedNode};
use rustc_hash::FxHashSet;
use serde_json::json;

use super::{normalize_slug, prop};

const DEFAULT_SCHEMA_NAMES: &[&str] = &["public", "dbo", "main", "default"];
const ENGINE_DEFAULT_SCHEMAS: &[(&str, &str)] = &[
    ("postgres", "public"),
    ("pg", "public"),
    ("sqlserver", "dbo"),
    ("mssql", "dbo"),
];

pub(super) fn enrich_db_schemas(
    nodes: &[ExtractedNode],
    existing_ids: &mut FxHashSet<String>,
    new_nodes: &mut Vec<ExtractedNode>,
    new_edges: &mut Vec<ExtractedEdge>,
) {
    let has_explicit_db = nodes.iter().any(|n| n.kind == NodeKind::Database);
    if !has_explicit_db {
        synthesize_implicit_relational_db(nodes, existing_ids, new_nodes, new_edges);
    }

    let synth = new_nodes.to_vec();
    for node in nodes.iter().chain(synth.iter()) {
        if node.kind != NodeKind::Database {
            continue;
        }
        let (engine, raw_schema) = extract_engine_and_schema(node);
        let effective_schema = if raw_schema.is_empty() {
            default_schema_for_engine(engine)
        } else {
            raw_schema
        };
        let is_default = raw_schema.is_empty()
            || DEFAULT_SCHEMA_NAMES
                .iter()
                .any(|d| effective_schema.eq_ignore_ascii_case(d));

        let slug = normalize_slug(effective_schema).replace('-', "_");
        if slug.is_empty() {
            continue;
        }
        let schema_id = format!("{}:schema:{slug}", node.id);
        if existing_ids.insert(schema_id.clone()) {
            new_nodes.push(build_db_schema_node(
                &schema_id,
                effective_schema,
                engine,
                &node.id,
                is_default,
            ));
            new_edges.push(ExtractedEdge::new(
                &node.id,
                &schema_id,
                RelationshipKind::Contains,
            ));
        }
    }
}

const IMPLICIT_DB_ID: &str = "workspace:db:relational:default:public";
const IMPLICIT_DB_NAME: &str = "Relational.public";
const PROP_DB_TYPE: &str = "db_type";
const PROP_ENGINE: &str = "engine";
const PROP_SCHEMA: &str = "schema";
const PROP_SEMANTIC: &str = "is_semantic_entity";
const VAL_RELATIONAL: &str = "relational";
const VAL_REL_ENGINE: &str = "Relational";
const VAL_DEFAULT_SCHEMA: &str = "public";

fn build_implicit_db_node(first_fp: &str) -> ExtractedNode {
    ExtractedNode::new(IMPLICIT_DB_ID, NodeKind::Database, IMPLICIT_DB_NAME)
        .with_file_path(first_fp)
        .with_prop(PROP_DB_TYPE, json!(VAL_RELATIONAL))
        .with_prop(PROP_ENGINE, json!(VAL_REL_ENGINE))
        .with_prop(PROP_SCHEMA, json!(VAL_DEFAULT_SCHEMA))
        .with_prop(PROP_SEMANTIC, json!(true))
}

fn synthesize_implicit_relational_db(
    nodes: &[ExtractedNode],
    existing_ids: &mut FxHashSet<String>,
    new_nodes: &mut Vec<ExtractedNode>,
    new_edges: &mut Vec<ExtractedEdge>,
) {
    let mut sql_files: Vec<&str> = Vec::new();
    for n in nodes {
        if matches!(n.kind, NodeKind::Query | NodeKind::Table)
            && let Some(fp) = n.file_path.as_deref().or(n.path.as_deref())
            && !fp.is_empty()
        {
            sql_files.push(fp);
        }
    }
    let Some(&first_fp) = sql_files.first() else {
        return;
    };
    if existing_ids.insert(IMPLICIT_DB_ID.to_owned()) {
        new_nodes.push(build_implicit_db_node(first_fp));
    }

    let workloads: Vec<(&str, &str)> = nodes
        .iter()
        .filter(|n| {
            matches!(
                n.kind,
                NodeKind::Service
                    | NodeKind::App
                    | NodeKind::Worker
                    | NodeKind::CliTool
                    | NodeKind::Project
            )
        })
        .filter_map(|n| {
            let p = n.path.as_deref().or(n.file_path.as_deref()).unwrap_or("");
            (!p.is_empty()).then_some((n.id.as_str(), p))
        })
        .collect();

    let mut linked = FxHashSet::default();
    for fp in sql_files {
        for &(wid, wpath) in &workloads {
            let matches_root = fp == wpath
                || (fp.starts_with(wpath) && fp.as_bytes().get(wpath.len()) == Some(&b'/'));
            if matches_root && linked.insert(wid) {
                new_edges.push(ExtractedEdge::new(
                    wid,
                    IMPLICIT_DB_ID,
                    RelationshipKind::UsesDb,
                ));
            }
        }
    }
}

fn extract_engine_and_schema(node: &ExtractedNode) -> (&str, &str) {
    let engine = prop(node, "engine")
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
        .or_else(|| node.name.split_once('.').map(|(eng, _)| eng))
        .unwrap_or(node.name.as_str());
    let raw_schema = prop(node, "schema")
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
        .or_else(|| node.name.split_once('.').map(|(_, sch)| sch))
        .unwrap_or("");
    (engine, raw_schema)
}

fn build_db_schema_node(
    schema_id: &str,
    effective_schema: &str,
    engine: &str,
    db_id: &str,
    is_default: bool,
) -> ExtractedNode {
    ExtractedNode::new(schema_id, NodeKind::DbSchema, effective_schema)
        .with_prop("engine", json!(engine))
        .with_prop("database_id", json!(db_id))
        .with_prop("is_default", json!(is_default))
        .with_prop("is_semantic_entity", json!(true))
}

fn default_schema_for_engine(engine: &str) -> &'static str {
    let lower = engine.to_ascii_lowercase();
    for &(marker, schema) in ENGINE_DEFAULT_SCHEMAS {
        if lower.contains(marker) {
            return schema;
        }
    }
    if lower.contains("sqlite") || lower.contains("d1") {
        "main"
    } else {
        "default"
    }
}
