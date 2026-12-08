use thiserror::Error;

/// Errors returned by the `ce-intent` task context and intent analysis engine.
#[derive(Debug, Error)]
pub enum IntentError {
    #[error("storage error: {0}")]
    Storage(#[from] ce_storage::StorageError),

    #[error("invalid task query: {0}")]
    InvalidQuery(String),
}

pub type Result<T> = std::result::Result<T, IntentError>;
