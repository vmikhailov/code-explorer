#[allow(clippy::module_inception)]
pub mod compiler;
pub mod decomp;
pub mod dialect;
pub mod expr;
pub mod funcs;
pub mod result;
pub mod schema;
pub mod templates;
pub mod validation;
pub mod varlen;

pub use compiler::Compiler;
pub use dialect::{
    clickhouse_dialect, postgres_dialect, sqlite_dialect, ClickHouseDialect, Dialect, KeyValuePair,
    PostgresDialect, SqliteDialect,
};
pub use result::CompiledQuery;
pub use schema::{
    clickhouse_schema_config, default_schema_config, postgres_schema_config, EnumSchema,
    LabelResolver, LabelsExprResolver, NodePropResolver, PropertyDefault, RelTypeResolver,
    SchemaConfig, DEFAULT_MAX_PATH_TRAVERSALS,
};
pub use templates::{ListCompModel, QuantifierModel, SubqueryModel};
pub use validation::{is_safe_identifier, sanitize_sql_literal, validate_identifier};
