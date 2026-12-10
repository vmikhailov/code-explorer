//! Multi-dialect SQL tokenizer and CTE-aware table/procedure extractor.

pub mod extractor;
pub mod tokenizer;

pub use extractor::{
    SqlDdlRelations, SqlTableOp, classify_sql_query_name, extract_sql_called_procedures,
    extract_sql_ddl_relations, extract_sql_table_ops, extract_sql_table_ops_nested,
    format_sql_query_name, infer_sql_dialect, looks_like_sql,
};
pub use tokenizer::{SqlToken, SqlTokenKind, tokenize_sql};
