//! Embedded read-only OpenCypher to SQL compiler.
//!
//! Transpiles graph pattern matching, path traversals, quantifiers, and aggregations
//! into deterministic SQLite, ClickHouse, and PostgreSQL queries.

pub mod ast;
pub mod compiler;
pub mod error;
pub mod parser;

use std::collections::BTreeMap;

pub use compiler::{
    clickhouse_dialect, clickhouse_schema_config, default_schema_config, is_safe_identifier,
    postgres_dialect, postgres_schema_config, sqlite_dialect, validate_identifier,
    ClickHouseDialect, CompiledQuery, Dialect, EnumSchema, KeyValuePair, LabelResolver,
    LabelsExprResolver, ListCompModel, NodePropResolver, PostgresDialect, PropertyDefault,
    QuantifierModel, RelTypeResolver, SchemaConfig, SqliteDialect, SubqueryModel,
    DEFAULT_MAX_PATH_TRAVERSALS,
};
pub use error::{CypherError, Result};
pub use serde_json::Value;

/// Library version.
pub const VERSION: &str = "1.0.0";

/// Compiles a Cypher query string into SQLite SQL using the default schema.
pub fn compile(cypher: &str) -> Result<CompiledQuery> {
    compile_with_options(cypher, BTreeMap::new(), default_schema_config())
}

/// Compiles a Cypher query string with initial parameters into SQLite SQL.
pub fn compile_with_params(cypher: &str, params: BTreeMap<String, Value>) -> Result<CompiledQuery> {
    compile_with_options(cypher, params, default_schema_config())
}

/// Compiles a Cypher query string using a custom `SchemaConfig`.
pub fn compile_with_schema(cypher: &str, cfg: SchemaConfig) -> Result<CompiledQuery> {
    compile_with_options(cypher, BTreeMap::new(), cfg)
}

/// Compiles a Cypher query string with custom parameters and `SchemaConfig`.
pub fn compile_with_options(
    cypher: &str,
    params: BTreeMap<String, Value>,
    cfg: SchemaConfig,
) -> Result<CompiledQuery> {
    let mut p = parser::Parser::new(cypher);
    let query = p.parse()?;
    let mut c = compiler::Compiler::with_options(&query, params, cfg);
    c.compile()
}
