use thiserror::Error;

/// Errors returned by language parsers and the parser registry.
#[derive(Debug, Error)]
pub enum ParseError {
    #[error("tree-sitter failed for language '{language}': {message}")]
    TreeSitter {
        language: &'static str,
        message: String,
    },

    #[error("unsupported file extension: '{0}'")]
    UnsupportedExtension(String),

    #[error("I/O error while reading source: {0}")]
    Io(#[from] std::io::Error),

    #[error("invalid source content: {0}")]
    InvalidSource(String),

    #[error("{0}")]
    Other(String),
}

/// Convenience result alias for parser operations.
pub type ParseResult<T> = Result<T, ParseError>;
