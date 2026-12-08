//! Canonical `ParameterNature` ontology enum classifying semantic sink roles of
//! `Parameter` and `CallArgument` nodes in `graph.db`.

use serde::{Deserialize, Serialize};

/// Semantic sink role of a function parameter or call argument.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ParameterNature {
    SqlQuery,
    GraphQuery,
    UrlOrRoute,
    ConnectionString,
    FilePath,
    CommandOrScript,
    TopicOrQueue,
    SecretOrHeader,
    CacheKey,
    GenericSink,
}

impl ParameterNature {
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
}
