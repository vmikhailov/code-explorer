//! Typed endpoint protocol / HTTP verb vocabulary (`EndpointVerb`).

use serde::{Deserialize, Serialize};

/// Canonical HTTP/RPC/GraphQL/WebSocket verb prefix on code-extracted `Endpoint` nodes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum EndpointVerb {
    Get,
    Post,
    Put,
    Delete,
    Patch,
    Head,
    Options,
    All,
    Any,
    Rpc,
    Ws,
    Query,
    Mutation,
    Subscription,
    Cli,
}

impl EndpointVerb {
    /// Parses a verb token case-insensitively (`"GET"`, `"post"`, `"RPC"`, etc.).
    pub fn from_token_ci(raw: &str) -> Option<Self> {
        if raw.eq_ignore_ascii_case("GET") {
            Some(Self::Get)
        } else if raw.eq_ignore_ascii_case("POST") {
            Some(Self::Post)
        } else if raw.eq_ignore_ascii_case("PUT") {
            Some(Self::Put)
        } else if raw.eq_ignore_ascii_case("DELETE") {
            Some(Self::Delete)
        } else if raw.eq_ignore_ascii_case("PATCH") {
            Some(Self::Patch)
        } else if raw.eq_ignore_ascii_case("HEAD") {
            Some(Self::Head)
        } else if raw.eq_ignore_ascii_case("OPTIONS") {
            Some(Self::Options)
        } else if raw.eq_ignore_ascii_case("ALL") {
            Some(Self::All)
        } else if raw.eq_ignore_ascii_case("ANY") {
            Some(Self::Any)
        } else if raw.eq_ignore_ascii_case("RPC") {
            Some(Self::Rpc)
        } else if raw.eq_ignore_ascii_case("WS") {
            Some(Self::Ws)
        } else if raw.eq_ignore_ascii_case("QUERY") {
            Some(Self::Query)
        } else if raw.eq_ignore_ascii_case("MUTATION") {
            Some(Self::Mutation)
        } else if raw.eq_ignore_ascii_case("SUBSCRIPTION") {
            Some(Self::Subscription)
        } else if raw.eq_ignore_ascii_case("CLI") {
            Some(Self::Cli)
        } else {
            None
        }
    }

    #[inline]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Get => "GET",
            Self::Post => "POST",
            Self::Put => "PUT",
            Self::Delete => "DELETE",
            Self::Patch => "PATCH",
            Self::Head => "HEAD",
            Self::Options => "OPTIONS",
            Self::All => "ALL",
            Self::Any => "ANY",
            Self::Rpc => "RPC",
            Self::Ws => "WS",
            Self::Query => "QUERY",
            Self::Mutation => "MUTATION",
            Self::Subscription => "SUBSCRIPTION",
            Self::Cli => "CLI",
        }
    }
}
