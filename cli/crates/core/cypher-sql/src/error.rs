use thiserror::Error;

/// Errors returned by OpenCypher parsing, validation, or SQL compilation.
#[derive(Debug, Error)]
pub enum CypherError {
    #[error("{0}")]
    Parse(String),

    #[error("{0}")]
    Validation(String),

    #[error("{0}")]
    Compile(String),
}

pub type Result<T> = std::result::Result<T, CypherError>;
