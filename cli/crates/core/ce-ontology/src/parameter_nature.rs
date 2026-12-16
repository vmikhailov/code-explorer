//! Canonical `ParameterNature` ontology enum classifying semantic sink roles of
//! `Parameter` and `CallArgument` nodes in `graph.db`.

use serde::{Deserialize, Serialize};

/// Semantic sink role of a function parameter or call argument.
///
/// Discriminants are append-only (`graph.db` v8 integer codes).
#[repr(u8)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ParameterNature {
    SqlQuery = 0,
    GraphQuery = 1,
    UrlOrRoute = 2,
    ConnectionString = 3,
    FilePath = 4,
    CommandOrScript = 5,
    TopicOrQueue = 6,
    SecretOrHeader = 7,
    CacheKey = 8,
    GenericSink = 9,
}

impl ParameterNature {
    /// Returns the stable `graph.db` v8 `u8` discriminant code.
    #[inline]
    pub const fn code(self) -> u8 {
        self as u8
    }

    /// Decodes a `graph.db` v8 `u8` discriminant code.
    #[inline]
    pub const fn from_code(code: u8) -> Option<Self> {
        match code {
            0 => Some(Self::SqlQuery),
            1 => Some(Self::GraphQuery),
            2 => Some(Self::UrlOrRoute),
            3 => Some(Self::ConnectionString),
            4 => Some(Self::FilePath),
            5 => Some(Self::CommandOrScript),
            6 => Some(Self::TopicOrQueue),
            7 => Some(Self::SecretOrHeader),
            8 => Some(Self::CacheKey),
            9 => Some(Self::GenericSink),
            _ => None,
        }
    }

    #[inline]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::SqlQuery => "SqlQuery",
            Self::GraphQuery => "GraphQuery",
            Self::UrlOrRoute => "UrlOrRoute",
            Self::ConnectionString => "ConnectionString",
            Self::FilePath => "FilePath",
            Self::CommandOrScript => "CommandOrScript",
            Self::TopicOrQueue => "TopicOrQueue",
            Self::SecretOrHeader => "SecretOrHeader",
            Self::CacheKey => "CacheKey",
            Self::GenericSink => "GenericSink",
        }
    }

    /// Parses a string label (case-insensitive) into a [`ParameterNature`].
    #[inline]
    pub fn from_label(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "sqlquery" | "sql_query" => Some(Self::SqlQuery),
            "graphquery" | "graph_query" => Some(Self::GraphQuery),
            "urlorroute" | "url_or_route" => Some(Self::UrlOrRoute),
            "connectionstring" | "connection_string" => Some(Self::ConnectionString),
            "filepath" | "file_path" => Some(Self::FilePath),
            "commandorscript" | "command_or_script" => Some(Self::CommandOrScript),
            "topicorqueue" | "topic_or_queue" => Some(Self::TopicOrQueue),
            "secretorheader" | "secret_or_header" => Some(Self::SecretOrHeader),
            "cachekey" | "cache_key" => Some(Self::CacheKey),
            "genericsink" | "generic_sink" => Some(Self::GenericSink),
            _ => None,
        }
    }
}
