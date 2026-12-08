use thiserror::Error;

/// Storage errors for `ce-storage`.
#[derive(Debug, Error)]
pub enum StorageError {
    #[error("SQLite error: {0}")]
    Sqlite(#[from] rusqlite::Error),

    #[error("Cypher compilation error: {0}")]
    Cypher(#[from] cypher_sql::CypherError),

    #[error("JSON error: {0}")]
    Json(#[from] serde_json::Error),

    #[error("database schema version is outdated (v{found} < v{expected}); run 'ce scan' to rebuild")]
    OutdatedSchema { found: i32, expected: i32 },

    #[error("read-only violation: {0}")]
    ReadOnlyViolation(String),

    #[error("invalid query: {0}")]
    InvalidQuery(String),

    #[error("internal connection lock poisoned")]
    LockPoisoned,
}

/// Convenience result alias for `ce-storage`.
pub type Result<T> = std::result::Result<T, StorageError>;
