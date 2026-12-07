use std::path::PathBuf;
use thiserror::Error;

/// Errors produced by Semantic Invariant Gate loading, serialization, or execution.
#[derive(Debug, Error)]
pub enum GateError {
    #[error("I/O error at '{path}': {source}")]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },

    #[error("YAML parse error in '{source_name}': {message}")]
    Yaml {
        source_name: String,
        message: String,
    },

    #[error("JSON parse error: {0}")]
    Json(#[from] serde_json::Error),

    #[error("Invalid gate definition: {0}")]
    Validation(String),

    #[error("Query execution failed for gate '{gate_id}': {message}")]
    QueryExecution { gate_id: String, message: String },
}

pub type GateResult<T> = Result<T, GateError>;
