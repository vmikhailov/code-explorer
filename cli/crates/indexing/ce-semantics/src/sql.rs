//! Multi-dialect SQL tokenizer and CTE-aware table/procedure extractor.

pub mod extractor;
pub mod tokenizer;

pub use extractor::{
    SqlDdlRelations, SqlTableOp, classify_sql_query_name, extract_sql_called_procedures,
    extract_sql_ddl_relations, extract_sql_table_ops, extract_sql_table_ops_nested,
    format_sql_query_name, infer_sql_dialect, is_db_config_noise_suffix,
    is_migration_history_table_name, is_sql_noise_table_name, is_system_catalog_schema,
    is_system_catalog_table_prefix, is_unqualified_catalog_view_name,
    looks_like_sql, starts_with_sql_lead,
};
pub use tokenizer::{SqlToken, SqlTokenKind, tokenize_sql};
