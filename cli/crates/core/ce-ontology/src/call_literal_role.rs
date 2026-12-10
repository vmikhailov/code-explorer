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
    ParamBinding,
    FormAccess,
    Storage,
    WebAPI,
    TestIdentifier,
    State,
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
            Self::ParamBinding => "ParamBinding",
            Self::FormAccess => "FormAccess",
            Self::Storage => "Storage",
            Self::WebAPI => "WebAPI",
            Self::TestIdentifier => "TestIdentifier",
            Self::State => "State",
        }
    }

    /// Parses a persisted string back to a [`CallLiteralRole`], defaulting to [`Self::Business`].
    #[inline]
    pub fn from_label(raw: &str) -> Self {
        match raw.trim() {
            "Logging" => Self::Logging,
            "Assertion" => Self::Assertion,
            "Exception" => Self::Exception,
            "Config" => Self::Config,
            "Routing" => Self::Routing,
            "QueryBuilder" => Self::QueryBuilder,
            "Formatting" => Self::Formatting,
            "Reflection" => Self::Reflection,
            "Numeric" => Self::Numeric,
            "ParamBinding" => Self::ParamBinding,
            "FormAccess" => Self::FormAccess,
            "Storage" => Self::Storage,
            "WebAPI" => Self::WebAPI,
            "TestIdentifier" => Self::TestIdentifier,
            "State" => Self::State,
            _ => Self::Business,
        }
    }
}
