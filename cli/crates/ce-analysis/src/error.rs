//! Error types for `ce-analysis`.

use thiserror::Error;

/// Errors produced by graph intelligence analysis operations.
#[derive(Debug, Error)]
pub enum AnalysisError {
    /// Underlying graph storage or Cypher execution error.
    #[error("storage error: {0}")]
    Storage(#[from] ce_storage::StorageError),

    /// Invalid input parameter supplied by caller.
    #[error("invalid argument: {0}")]
    InvalidArgument(String),

    /// Serialization failure when formatting YAML output.
    #[error("yaml serialization error: {0}")]
    Yaml(#[from] serde_yaml::Error),

    /// Serialization failure when formatting JSON output.
    #[error("json serialization error: {0}")]
    Json(#[from] serde_json::Error),
}

pub type Result<T> = std::result::Result<T, AnalysisError>;
