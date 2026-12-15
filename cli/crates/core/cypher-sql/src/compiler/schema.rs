use std::borrow::Cow;
use std::collections::BTreeMap;
use std::fmt;
use std::sync::Arc;

use super::dialect::{clickhouse_dialect, postgres_dialect, sqlite_dialect, Dialect};

/// Default safeguard cap on variable-length path expansion.
pub const DEFAULT_MAX_PATH_TRAVERSALS: i64 = 50_000;

/// Optional hook to override SQL predicates for node labels.
pub type LabelResolver = Arc<dyn Fn(&str, &str) -> Option<String> + Send + Sync>;

/// Optional hook to override SQL predicates for relationship type filters (`[:CALLS]` / `[:A|B]`).
pub type RelTypeResolver = Arc<dyn Fn(&str, &[&str]) -> Option<String> + Send + Sync>;

/// Optional hook to compile `labels(n)` given `(kind_col_sql, props_col_sql)`.
pub type LabelsExprResolver = Arc<dyn Fn(&str, &str) -> String + Send + Sync>;

/// Optional hook to override SQL expressions for node properties given `(table_alias, prop_name)`.
pub type NodePropResolver = Arc<dyn Fn(&str, &str) -> Option<String> + Send + Sync>;

/// Physical table and column mappings for Cypher-to-SQL compilation.
#[derive(Clone)]
pub struct SchemaConfig {
    pub dialect: Arc<dyn Dialect>,
    pub nodes_table: Cow<'static, str>,
    pub edges_table: Cow<'static, str>,
    pub node_id_col: Cow<'static, str>,
    pub node_external_id_col: Option<Cow<'static, str>>,
    pub node_kind_col: Cow<'static, str>,
    pub node_kind_decode_fn: Option<Cow<'static, str>>,
    pub node_props_col: Cow<'static, str>,
    pub edge_from_col: Cow<'static, str>,
    pub edge_to_col: Cow<'static, str>,
    pub edge_kind_col: Cow<'static, str>,
    pub edge_kind_decode_fn: Option<Cow<'static, str>>,
    pub edge_props_col: Cow<'static, str>,
    pub node_promoted_props: BTreeMap<String, String>,
    pub edge_promoted_props: BTreeMap<String, String>,
    pub label_resolver: Option<LabelResolver>,
    pub rel_type_resolver: Option<RelTypeResolver>,
    pub labels_expr_resolver: Option<LabelsExprResolver>,
    pub node_prop_resolver: Option<NodePropResolver>,
    pub max_path_traversals: i64,
    /// When true, allows variable-length traversals without a property anchor (still bounded by `max_path_traversals`).
    pub allow_unanchored_varlen: bool,
}

impl fmt::Debug for SchemaConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SchemaConfig")
            .field("dialect", &self.dialect.name())
            .field("nodes_table", &self.nodes_table)
            .field("edges_table", &self.edges_table)
            .field("max_path_traversals", &self.max_path_traversals)
            .finish()
    }
}

impl Default for SchemaConfig {
    fn default() -> Self {
        default_schema_config()
    }
}

pub fn default_schema_config() -> SchemaConfig {
    SchemaConfig {
        dialect: sqlite_dialect(),
        nodes_table: Cow::Borrowed("nodes"),
        edges_table: Cow::Borrowed("edges"),
        node_id_col: Cow::Borrowed("id"),
        node_external_id_col: None,
        node_kind_col: Cow::Borrowed("kind"),
        node_kind_decode_fn: None,
        node_props_col: Cow::Borrowed("properties"),
        edge_from_col: Cow::Borrowed("from_id"),
        edge_to_col: Cow::Borrowed("to_id"),
        edge_kind_col: Cow::Borrowed("kind"),
        edge_kind_decode_fn: None,
        edge_props_col: Cow::Borrowed("properties"),
        node_promoted_props: BTreeMap::new(),
        edge_promoted_props: BTreeMap::new(),
        label_resolver: None,
        rel_type_resolver: None,
        labels_expr_resolver: None,
        node_prop_resolver: None,
        max_path_traversals: DEFAULT_MAX_PATH_TRAVERSALS,
        allow_unanchored_varlen: false,
    }
}

pub fn clickhouse_schema_config() -> SchemaConfig {
    let mut cfg = default_schema_config();
    cfg.dialect = clickhouse_dialect();
    cfg
}

pub fn postgres_schema_config() -> SchemaConfig {
    let mut cfg = default_schema_config();
    cfg.dialect = postgres_dialect();
    cfg
}
