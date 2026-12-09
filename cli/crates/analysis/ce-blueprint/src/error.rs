//! Error types for `ce-blueprint`.

use thiserror::Error;

#[derive(Debug, Error)]
pub enum BlueprintError {
    #[error("storage error: {0}")]
    Storage(#[from] ce_storage::StorageError),

    #[error("gate error: {0}")]
    Gate(#[from] ce_gates::GateError),

    #[error("io error: {0}")]
    Io(#[from] std::io::Error),

    #[error("yaml serialization error: {0}")]
    Yaml(#[from] serde_yaml::Error),

    #[error("json serialization error: {0}")]
    Json(#[from] serde_json::Error),

    #[error("architectural cycle detected across target modules: {0}")]
    ModuleCycle(String),

    #[error("accounting violation: {0}")]
    AccountingViolation(String),

    #[error("work unit not found: {0}")]
    UnitNotFound(String),
}

pub type Result<T> = std::result::Result<T, BlueprintError>;
