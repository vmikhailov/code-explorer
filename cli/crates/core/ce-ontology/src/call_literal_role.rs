//! Typed semantic role classification for `CallLiteral` nodes.

use serde::{Deserialize, Serialize};

/// Semantic role of a literal argument passed to a function or method call.
///
/// Discriminants are append-only (`graph.db` v8 integer codes).
#[repr(u8)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum CallLiteralRole {
    Logging = 0,
    Assertion = 1,
    Exception = 2,
    Config = 3,
    Routing = 4,
    QueryBuilder = 5,
    Formatting = 6,
    Reflection = 7,
    Numeric = 8,
    Business = 9,
    ParamBinding = 10,
    FormAccess = 11,
    Storage = 12,
    WebAPI = 13,
    TestIdentifier = 14,
    State = 15,
}

impl CallLiteralRole {
    /// Returns the stable `graph.db` v8 `u8` discriminant code.
    #[inline]
    pub const fn code(self) -> u8 {
        self as u8
    }

    /// Decodes a `graph.db` v8 `u8` discriminant code.
    #[inline]
    pub const fn from_code(code: u8) -> Option<Self> {
        match code {
            0 => Some(Self::Logging),
            1 => Some(Self::Assertion),
            2 => Some(Self::Exception),
            3 => Some(Self::Config),
            4 => Some(Self::Routing),
            5 => Some(Self::QueryBuilder),
            6 => Some(Self::Formatting),
            7 => Some(Self::Reflection),
            8 => Some(Self::Numeric),
            9 => Some(Self::Business),
            10 => Some(Self::ParamBinding),
            11 => Some(Self::FormAccess),
            12 => Some(Self::Storage),
            13 => Some(Self::WebAPI),
            14 => Some(Self::TestIdentifier),
            15 => Some(Self::State),
            _ => None,
        }
    }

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
