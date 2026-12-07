//! Typed semantic role classification for `CallLiteral` nodes.

use serde::{Deserialize, Serialize};

/// Semantic role of a literal argument passed to a function or method call.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum CallLiteralRole {
    Logging,
    Assertion,
    Exception,
    Config,
    Routing,
    QueryBuilder,
    Formatting,
    Reflection,
    Numeric,
    Business,
}

impl CallLiteralRole {
    /// Returns the canonical PascalCase string persisted in `graph.db` (`role` property).
    #[inline]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Logging => "Logging",
            Self::Assertion => "Assertion",
            Self::Exception => "Exception",
            Self::Config => "Config",
            Self::Routing => "Routing",
            Self::QueryBuilder => "QueryBuilder",
            Self::Formatting => "Formatting",
            Self::Reflection => "Reflection",
            Self::Numeric => "Numeric",
            Self::Business => "Business",
        }
    }
}
