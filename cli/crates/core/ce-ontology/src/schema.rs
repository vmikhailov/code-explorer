use std::borrow::Cow;
use std::collections::BTreeMap;
use std::sync::{Arc, LazyLock};

use cypher_sql::{
    sqlite_dialect, LabelResolver, LabelsExprResolver, NodePropResolver, RelTypeResolver,
    SchemaConfig, DEFAULT_MAX_PATH_TRAVERSALS,
};

use crate::codec::{expand_concrete_node_kinds, push_i32, MODULE_ONLY_ROLE_KINDS};
use crate::{NodeKind, RelationshipKind, WORKLOAD_CONCRETE_KINDS};

/// Current SQLite `PRAGMA user_version` for CodeExplorer `graph.db`.
pub const GRAPH_DB_SCHEMA_VERSION: i32 = 7;

static GRAPH_DB_LABEL_RESOLVER: LazyLock<LabelResolver> = LazyLock::new(|| {
    Arc::new(|node_alias: &str, label: &str| {
        let kind = NodeKind::from_label(label)?;
        if kind == NodeKind::Unspecified {
            return None;
        }
        let expanded = expand_concrete_node_kinds(kind);
        if expanded.len() == 1 {
            let mut out = String::with_capacity(node_alias.len() + 11);
            out.push_str(node_alias);
            out.push_str(".kind = ");
            push_i32(&mut out, expanded[0].id());
            Some(out)
        } else {
            let mut out = String::with_capacity(node_alias.len() + 12 + expanded.len() * 4);
            out.push_str(node_alias);
            out.push_str(".kind IN (");
            for (idx, &k) in expanded.iter().enumerate() {
                if idx > 0 {
                    out.push_str(", ");
                }
                push_i32(&mut out, k.id());
            }
            out.push(')');
            Some(out)
        }
    })
});

static GRAPH_DB_REL_TYPE_RESOLVER: LazyLock<RelTypeResolver> = LazyLock::new(|| {
    Arc::new(|rel_alias: &str, rel_types: &[&str]| {
        if rel_types.is_empty() {
            return None;
        }
        if rel_types.len() == 1 {
            let kind = RelationshipKind::from_label(rel_types[0])?;
            if kind == RelationshipKind::Unspecified {
                return None;
            }
            let mut out = String::with_capacity(rel_alias.len() + 11);
            out.push_str(rel_alias);
            out.push_str(".kind = ");
            push_i32(&mut out, kind.id());
            return Some(out);
        }

        let mut ids: Vec<i32> = Vec::with_capacity(rel_types.len());
        for &raw in rel_types {
            let kind = RelationshipKind::from_label(raw)?;
            if kind == RelationshipKind::Unspecified {
                return None;
            }
            let id = kind.id();
            if !ids.contains(&id) {
                ids.push(id);
            }
        }

        if ids.len() == 1 {
            let mut out = String::with_capacity(rel_alias.len() + 11);
            out.push_str(rel_alias);
            out.push_str(".kind = ");
            push_i32(&mut out, ids[0]);
            Some(out)
        } else {
            let mut out = String::with_capacity(rel_alias.len() + 12 + ids.len() * 4);
            out.push_str(rel_alias);
            out.push_str(".kind IN (");
            for (idx, &id) in ids.iter().enumerate() {
                if idx > 0 {
                    out.push_str(", ");
                }
                push_i32(&mut out, id);
            }
            out.push(')');
            Some(out)
        }
    })
});

static GRAPH_DB_LABELS_EXPR_RESOLVER: LazyLock<LabelsExprResolver> = LazyLock::new(|| {
    let mut workload_ids = String::new();
    for (i, k) in WORKLOAD_CONCRETE_KINDS.iter().enumerate() {
        if i > 0 {
            workload_ids.push_str(", ");
        }
        push_i32(&mut workload_ids, k.id());
    }
    let mut module_only_ids = String::new();
    for (i, k) in MODULE_ONLY_ROLE_KINDS.iter().enumerate() {
        if i > 0 {
            module_only_ids.push_str(", ");
        }
        push_i32(&mut module_only_ids, k.id());
    }
    let project_id = NodeKind::Project.id();

    Arc::new(move |kind_sql: &str, props_sql: &str| {
        format!(
            "CASE \
             WHEN {kind_sql} IN ({workload_ids}) THEN json_array(ce_node_kind({kind_sql}), 'Workload', 'Module', 'Project') \
             WHEN {kind_sql} IN ({module_only_ids}) THEN json_array(ce_node_kind({kind_sql}), 'Module', 'Project') \
             WHEN {kind_sql} = {project_id} AND json_extract({props_sql}, '$.kind') IS NOT NULL THEN json_array('Project', json_extract({props_sql}, '$.kind')) \
             WHEN {kind_sql} = {project_id} AND json_extract({props_sql}, '$.role') IS NOT NULL THEN json_array('Project', json_extract({props_sql}, '$.role')) \
             ELSE json_array(ce_node_kind({kind_sql})) END"
        )
    })
});

/// Returns the cached `LabelResolver` for `graph.db` v7 (`nodes.kind` integer codec
/// with abstract `Module` / `Workload` expansion).
#[inline]
pub fn graph_db_label_resolver() -> LabelResolver {
    Arc::clone(&GRAPH_DB_LABEL_RESOLVER)
}

/// Returns the cached `RelTypeResolver` for `graph.db` v7 (`edges.kind` integer codec).
#[inline]
pub fn graph_db_rel_type_resolver() -> RelTypeResolver {
    Arc::clone(&GRAPH_DB_REL_TYPE_RESOLVER)
}

/// Returns a SQL expression resolving a node alias's effective `file_path`.
///
/// Falls back to `path` for `File` nodes and to the target `File.path` via `DEFINED_IN`
/// for AST/symbol nodes whose `file_path` column is left `NULL` to avoid duplicating
/// file paths across millions of rows.
pub fn node_file_path_sql(alias: &str) -> String {
    let file_kind = NodeKind::File.id();
    let defined_in_kind = RelationshipKind::DeclaredIn.id();
    format!(
        "COALESCE({alias}.file_path, CASE WHEN {alias}.kind = {file_kind} THEN {alias}.path \
         ELSE (SELECT __fp_f.path FROM edges __fp_e JOIN nodes __fp_f ON __fp_f.nid = __fp_e.to_id \
               WHERE __fp_e.from_id = {alias}.nid AND __fp_e.kind = {defined_in_kind} LIMIT 1) END)"
    )
}

/// Returns a SQL expression resolving a node alias's effective `path`.
///
/// Falls back to the target `File.path` via `DEFINED_IN` for symbol nodes whose
/// redundant `path` column (equal to `file_path`) is omitted on disk.
pub fn node_path_sql(alias: &str) -> String {
    let defined_in_kind = RelationshipKind::DeclaredIn.id();
    format!(
        "COALESCE({alias}.path, \
         (SELECT __fp_f.path FROM edges __fp_e JOIN nodes __fp_f ON __fp_f.nid = __fp_e.to_id \
          WHERE __fp_e.from_id = {alias}.nid AND __fp_e.kind = {defined_in_kind} LIMIT 1))"
    )
}

static GRAPH_DB_NODE_PROP_RESOLVER: LazyLock<NodePropResolver> = LazyLock::new(|| {
    Arc::new(|node_alias: &str, prop_name: &str| match prop_name {
        "file_path" => Some(node_file_path_sql(node_alias)),
        "path" => Some(node_path_sql(node_alias)),
        _ => None,
    })
});

/// Returns the cached `NodePropResolver` for `graph.db` v7 (`file_path` / `path` via `DEFINED_IN`).
#[inline]
pub fn graph_db_node_prop_resolver() -> NodePropResolver {
    Arc::clone(&GRAPH_DB_NODE_PROP_RESOLVER)
}

/// Returns the cached `LabelsExprResolver` for `graph.db` v7 (`labels(n)` hierarchy).
#[inline]
pub fn graph_db_labels_expr_resolver() -> LabelsExprResolver {
    Arc::clone(&GRAPH_DB_LABELS_EXPR_RESOLVER)
}

/// Returns the `cypher_sql::SchemaConfig` wired to CodeExplorer `graph.db` v7:
///
/// - `nodes(nid INTEGER PRIMARY KEY, id TEXT NOT NULL UNIQUE, kind INTEGER NOT NULL, name TEXT, path TEXT, file_path TEXT, properties JSONB NOT NULL)`
/// - `edges(from_id INTEGER NOT NULL, to_id INTEGER NOT NULL, kind INTEGER NOT NULL, properties JSONB NOT NULL)`
/// - `node_id_col = "nid"` (integer primary key joined by `edges.from_id` / `edges.to_id`)
/// - Promoted node columns: `name`, `path`, `file_path`, `nid`
/// - `label_resolver` translating `NodeKind` labels (including aliases & abstract `Module` / `Workload`) to integer `kind` predicates.
/// - `rel_type_resolver` translating `RelationshipKind` types (including aliases) to integer `kind` predicates.
pub fn graph_db_schema_config() -> SchemaConfig {
    let mut node_promoted_props = BTreeMap::new();
    node_promoted_props.insert("name".to_owned(), "name".to_owned());
    node_promoted_props.insert("path".to_owned(), "path".to_owned());
    node_promoted_props.insert("file_path".to_owned(), "file_path".to_owned());
    node_promoted_props.insert("nid".to_owned(), "nid".to_owned());

    SchemaConfig {
        dialect: sqlite_dialect(),
        nodes_table: Cow::Borrowed("nodes"),
        edges_table: Cow::Borrowed("edges"),
        node_id_col: Cow::Borrowed("nid"),
        node_external_id_col: Some(Cow::Borrowed("id")),
        node_kind_col: Cow::Borrowed("kind"),
        node_kind_decode_fn: Some(Cow::Borrowed("ce_node_kind")),
        node_props_col: Cow::Borrowed("properties"),
        edge_from_col: Cow::Borrowed("from_id"),
        edge_to_col: Cow::Borrowed("to_id"),
        edge_kind_col: Cow::Borrowed("kind"),
        edge_kind_decode_fn: Some(Cow::Borrowed("ce_rel_kind")),
        edge_props_col: Cow::Borrowed("properties"),
        node_promoted_props,
        edge_promoted_props: BTreeMap::new(),
        label_resolver: Some(graph_db_label_resolver()),
        rel_type_resolver: Some(graph_db_rel_type_resolver()),
        labels_expr_resolver: Some(graph_db_labels_expr_resolver()),
        node_prop_resolver: Some(graph_db_node_prop_resolver()),
        max_path_traversals: DEFAULT_MAX_PATH_TRAVERSALS,
        allow_unanchored_varlen: true,
    }
}
