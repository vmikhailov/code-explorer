use thiserror::Error;

/// Errors returned during workspace scanning, project discovery, or SQLite bulk writing.
#[derive(Debug, Error)]
pub enum IndexError {
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),

    #[error("storage error: {0}")]
    Storage(#[from] ce_storage::StorageError),

    #[error("invalid workspace path: {0}")]
    InvalidWorkspace(String),

    #[error("{0}")]
    Other(String),
}

/// Convenience result alias for indexing operations.
pub type IndexResult<T> = Result<T, IndexError>;
