//! Typed error definitions for `ce-indexer-v2`.

use std::path::PathBuf;

use thiserror::Error;

/// Errors returned by [`crate::IndexerV2`].
#[derive(Debug, Error)]
pub enum IndexError {
    #[error("workspace root does not exist or is not a directory: {0}")]
    InvalidWorkspaceRoot(PathBuf),

    #[error("I/O error while reading {path}: {source}")]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },

    #[error("storage error: {0}")]
    Storage(#[from] ce_storage::StorageError),

    #[error("serialization error: {0}")]
    Serialization(#[from] serde_json::Error),
}

pub type IndexResult<T> = Result<T, IndexError>;
