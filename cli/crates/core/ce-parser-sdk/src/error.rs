use thiserror::Error;

/// Errors returned by pure UAST file and project parsers.
#[derive(Debug, Error)]
pub enum ParseError {
    #[error("tree-sitter failed for parser '{parser}': {message}")]
    TreeSitter {
        parser: &'static str,
        message: String,
    },

    #[error("unsupported file or manifest: '{0}'")]
    Unsupported(String),

    #[error("invalid source content: {0}")]
    InvalidSource(String),

    #[error("{0}")]
    Other(String),
}

/// Convenience result alias for UAST parser operations.
pub type ParseResult<T> = Result<T, ParseError>;
