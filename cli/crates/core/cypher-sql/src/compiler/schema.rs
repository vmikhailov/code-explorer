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

/// Descriptor for a numeric enum type persisted as compact integers in JSON `properties`.
///
/// Enables compile-time typed Cypher constants (e.g. `LiteralRole.Business -> 9`),
/// backwards-compatible string literal coercion (`WHERE lit.role = 'Business'`),
/// and optional SQLite scalar decoding on `RETURN` projections.
#[derive(Debug, Clone)]
pub struct EnumSchema {
    /// Canonical Cypher enum type name (e.g. `"LiteralRole"`, `"ScopeKind"`).
    pub name: Cow<'static, str>,
    /// Additional Cypher enum type name aliases (e.g. `"CallLiteralRole"`).
    pub aliases: Vec<Cow<'static, str>>,
    /// Exact Cypher variant name -> integer code (e.g. `"Business" -> 9`).
    pub variants: BTreeMap<String, i64>,
    /// Lowercase string literal -> integer code (for backwards-compatible string coercion).
    pub string_aliases: BTreeMap<String, i64>,
    /// Integer code -> canonical display string (for dual integer/string predicates).
    pub canonical_names: BTreeMap<i64, String>,
}

impl EnumSchema {
    /// Resolves an exact Cypher enum constant variant name (e.g. `"Business"`).
    #[inline]
    pub fn resolve_variant(&self, variant: &str) -> Option<i64> {
        self.variants.get(variant).copied()
    }

    /// Resolves a string literal case-insensitively (e.g. `"business"` or `"catch"`).
    #[inline]
    pub fn resolve_string_literal(&self, raw: &str) -> Option<i64> {
        self.string_aliases
            .get(&raw.trim().to_ascii_lowercase())
            .copied()
    }

    /// Returns the canonical display string for a numeric code, if registered.
    #[inline]
    pub fn canonical_name(&self, code: i64) -> Option<&str> {
        self.canonical_names.get(&code).map(String::as_str)
    }
}

/// Default scalar value used when an omitted JSON property evaluates to `NULL`
/// on an existing (non-null) node or edge row — e.g. compact `skip_serializing_if`
/// boolean flags (`false`) or zero-default numeric counters (`0`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PropertyDefault {
    Bool(bool),
    Int(i64),
    String(Cow<'static, str>),
}

impl PropertyDefault {
    /// Renders the default value as a SQL literal compatible with JSON-extracted scalars.
    pub fn to_sql_literal(&self) -> String {
        match self {
            Self::Bool(true) => "1".to_owned(),
            Self::Bool(false) => "0".to_owned(),
            Self::Int(n) => n.to_string(),
            Self::String(s) => format!("'{}'", s.replace('\'', "''")),
        }
    }
}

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
    /// Registered numeric enum types for compile-time `Enum.Variant` constants & coercion.
    pub enum_schemas: Vec<EnumSchema>,
    /// Maps `(optional_label, property_name)` -> canonical `EnumSchema.name`.
    pub property_enums: BTreeMap<(Option<String>, String), String>,
    /// Maps `(optional_label_or_rel_type, property_name)` -> default scalar value
    /// substituted via `COALESCE` when the JSON key is omitted on a non-null row.
    pub property_defaults: BTreeMap<(Option<String>, String), PropertyDefault>,
    /// Optional scalar SQL function `fn(enum_name, val)` used to decode enum codes on `RETURN`.
    pub enum_decode_fn: Option<Cow<'static, str>>,
    /// Optional scalar SQL function `fn(node_kind_id, prop_name, val)` for unlabeled node `kind` decode on `RETURN`.
    pub node_prop_decode_fn: Option<Cow<'static, str>>,
    /// Optional scalar SQL function `fn(node_kind_id, json_props)` to decode full node JSON objects on `RETURN n`.
    pub node_props_decode_fn: Option<Cow<'static, str>>,
    /// Optional scalar SQL function `fn(edge_kind_id, json_props)` to decode full edge JSON objects on `RETURN r`.
    pub edge_props_decode_fn: Option<Cow<'static, str>>,
    pub max_path_traversals: i64,
    /// When true, allows variable-length traversals without a property anchor (still bounded by `max_path_traversals`).
    pub allow_unanchored_varlen: bool,
}

impl SchemaConfig {
    /// Finds a registered enum schema by canonical name or alias.
    pub fn find_enum(&self, name: &str) -> Option<&EnumSchema> {
        self.enum_schemas
            .iter()
            .find(|e| e.name.as_ref() == name || e.aliases.iter().any(|a| a.as_ref() == name))
    }

    /// Resolves the registered enum schema for a property on a variable with optional labels.
    ///
    /// Checks label-scoped entries `(Some(label), prop)` first, then falls back to unscoped `(None, prop)`.
    pub fn find_property_enum(&self, labels: &[String], prop: &str) -> Option<&EnumSchema> {
        if self.property_enums.is_empty() {
            return None;
        }
        let prop_key = prop.to_owned();
        for label in labels {
            if let Some(enum_name) = self.property_enums.get(&(Some(label.clone()), prop_key.clone()))
                && let Some(es) = self.find_enum(enum_name)
            {
                return Some(es);
            }
        }
        if let Some(enum_name) = self.property_enums.get(&(None, prop_key)) {
            return self.find_enum(enum_name);
        }
        None
    }

    /// Resolves the registered default scalar value for a property on a variable with optional labels.
    ///
    /// Checks label-scoped entries `(Some(label), prop)` first, then falls back to unscoped `(None, prop)`.
    pub fn find_property_default(&self, labels: &[String], prop: &str) -> Option<&PropertyDefault> {
        if self.property_defaults.is_empty() {
            return None;
        }
        let prop_key = prop.to_owned();
        for label in labels {
            if let Some(def) = self
                .property_defaults
                .get(&(Some(label.clone()), prop_key.clone()))
            {
                return Some(def);
            }
        }
        self.property_defaults.get(&(None, prop_key))
    }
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
        enum_schemas: Vec::new(),
        property_enums: BTreeMap::new(),
        property_defaults: BTreeMap::new(),
        enum_decode_fn: None,
        node_prop_decode_fn: None,
        node_props_decode_fn: None,
        edge_props_decode_fn: None,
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
