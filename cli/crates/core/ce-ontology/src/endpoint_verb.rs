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
        let trimmed = raw.trim();
        if trimmed.eq_ignore_ascii_case("GET") {
            Some(Self::Get)
        } else if trimmed.eq_ignore_ascii_case("POST") {
            Some(Self::Post)
        } else if trimmed.eq_ignore_ascii_case("PUT") {
            Some(Self::Put)
        } else if trimmed.eq_ignore_ascii_case("DELETE") {
            Some(Self::Delete)
        } else if trimmed.eq_ignore_ascii_case("PATCH") {
            Some(Self::Patch)
        } else if trimmed.eq_ignore_ascii_case("HEAD") {
            Some(Self::Head)
        } else if trimmed.eq_ignore_ascii_case("OPTIONS") {
            Some(Self::Options)
        } else if trimmed.eq_ignore_ascii_case("ALL") {
            Some(Self::All)
        } else if trimmed.eq_ignore_ascii_case("ANY") {
            Some(Self::Any)
        } else if trimmed.eq_ignore_ascii_case("RPC") {
            Some(Self::Rpc)
        } else if trimmed.eq_ignore_ascii_case("WS") {
            Some(Self::Ws)
        } else if trimmed.eq_ignore_ascii_case("QUERY") {
            Some(Self::Query)
        } else if trimmed.eq_ignore_ascii_case("MUTATION") {
            Some(Self::Mutation)
        } else if trimmed.eq_ignore_ascii_case("SUBSCRIPTION") {
            Some(Self::Subscription)
        } else if trimmed.eq_ignore_ascii_case("CLI") {
            Some(Self::Cli)
        } else {
            None
        }
    }

    /// Parses a canonical verb token or common protocol/route alias case-insensitively
    /// (`"GRPC"`, `"GRAPHQL"`, `"WEBSOCKET"`, `"REQUEST"`, `"DEL"`, etc.).
    pub fn from_token_or_alias_ci(raw: &str) -> Option<Self> {
        if let Some(v) = Self::from_token_ci(raw) {
            return Some(v);
        }
        let trimmed = raw.trim();
        if trimmed.eq_ignore_ascii_case("DEL") {
            Some(Self::Delete)
        } else if trimmed.eq_ignore_ascii_case("GRPC")
            || trimmed.eq_ignore_ascii_case("DUBBO")
            || trimmed.eq_ignore_ascii_case("TRPC")
        {
            Some(Self::Rpc)
        } else if trimmed.eq_ignore_ascii_case("GRAPHQL") {
            Some(Self::Query)
        } else if trimmed.eq_ignore_ascii_case("WEBSOCKET")
            || trimmed.eq_ignore_ascii_case("WSS")
            || trimmed.eq_ignore_ascii_case("SIGNALR")
        {
            Some(Self::Ws)
        } else if trimmed.eq_ignore_ascii_case("REQUEST")
            || trimmed.eq_ignore_ascii_case("MATCH")
            || trimmed.eq_ignore_ascii_case("ROUTE")
            || trimmed.eq_ignore_ascii_case("MSG")
            || trimmed.eq_ignore_ascii_case("MESSAGE")
        {
            Some(Self::Any)
        } else {
            None
        }
    }

    /// Returns `true` when this verb is one of the 7 standard HTTP request methods
    /// (`GET`, `POST`, `PUT`, `DELETE`, `PATCH`, `HEAD`, `OPTIONS`).
    #[inline]
    pub const fn is_http_verb(self) -> bool {
        matches!(
            self,
            Self::Get
                | Self::Post
                | Self::Put
                | Self::Delete
                | Self::Patch
                | Self::Head
                | Self::Options
        )
    }

    /// Infers an HTTP verb from a client or route-builder method name (e.g. `"GetAsync"`,
    /// `"PostAsJsonAsync"`, `"get_json"`, `"getForObject"`, `"MapGet"`, `"delete"`, `"del"`).
    pub fn from_method_prefix(method_name: &str) -> Option<Self> {
        let trimmed = method_name.trim();
        if trimmed.is_empty() {
            return None;
        }
        if let Some(v) = Self::from_token_ci(trimmed).filter(|v| v.is_http_verb()) {
            return Some(v);
        }
        if trimmed.eq_ignore_ascii_case("del") {
            return Some(Self::Delete);
        }
        let bytes = trimmed.as_bytes();
        if bytes.len() > 3 && bytes[..3].eq_ignore_ascii_case(b"map") {
            let rest = &trimmed[3..];
            let stem = rest.strip_prefix('_').unwrap_or(rest);
            if let Some(v) = Self::from_token_ci(stem).filter(|v| v.is_http_verb()) {
                return Some(v);
            }
        }
        const PREFIXES: &[(&str, EndpointVerb)] = &[
            ("options", EndpointVerb::Options),
            ("delete", EndpointVerb::Delete),
            ("patch", EndpointVerb::Patch),
            ("post", EndpointVerb::Post),
            ("head", EndpointVerb::Head),
            ("get", EndpointVerb::Get),
            ("put", EndpointVerb::Put),
        ];
        for &(prefix, verb) in PREFIXES {
            let plen = prefix.len();
            if bytes.len() > plen && bytes[..plen].eq_ignore_ascii_case(prefix.as_bytes()) {
                let next = bytes[plen];
                if next.is_ascii_uppercase()
                    || next == b'_'
                    || bytes[plen..].eq_ignore_ascii_case(b"async")
                {
                    return Some(verb);
                }
            }
        }
        None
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

#[cfg(test)]
mod tests {
    use super::EndpointVerb;

    #[test]
    fn from_token_ci_covers_all_canonical_verbs() {
        let cases = [
            ("GET", EndpointVerb::Get),
            ("get", EndpointVerb::Get),
            ("POST", EndpointVerb::Post),
            ("PUT", EndpointVerb::Put),
            ("DELETE", EndpointVerb::Delete),
            ("PATCH", EndpointVerb::Patch),
            ("HEAD", EndpointVerb::Head),
            ("OPTIONS", EndpointVerb::Options),
            ("ALL", EndpointVerb::All),
            ("ANY", EndpointVerb::Any),
            ("RPC", EndpointVerb::Rpc),
            ("WS", EndpointVerb::Ws),
            ("QUERY", EndpointVerb::Query),
            ("MUTATION", EndpointVerb::Mutation),
            ("SUBSCRIPTION", EndpointVerb::Subscription),
            ("CLI", EndpointVerb::Cli),
        ];
        for (raw, expected) in cases {
            assert_eq!(EndpointVerb::from_token_ci(raw), Some(expected));
            assert_eq!(
                EndpointVerb::from_token_ci(&format!("  {}  ", raw.to_ascii_lowercase())),
                Some(expected)
            );
        }
        assert_eq!(EndpointVerb::from_token_ci("unknown"), None);
    }

    #[test]
    fn from_method_prefix_infers_http_verbs_cleanly() {
        assert_eq!(EndpointVerb::from_method_prefix("get"), Some(EndpointVerb::Get));
        assert_eq!(EndpointVerb::from_method_prefix("GetAsync"), Some(EndpointVerb::Get));
        assert_eq!(EndpointVerb::from_method_prefix("GetFromJsonAsync"), Some(EndpointVerb::Get));
        assert_eq!(EndpointVerb::from_method_prefix("get_json"), Some(EndpointVerb::Get));
        assert_eq!(EndpointVerb::from_method_prefix("getForObject"), Some(EndpointVerb::Get));
        assert_eq!(EndpointVerb::from_method_prefix("MapGet"), Some(EndpointVerb::Get));
        assert_eq!(EndpointVerb::from_method_prefix("PostAsJsonAsync"), Some(EndpointVerb::Post));
        assert_eq!(EndpointVerb::from_method_prefix("PutAsync"), Some(EndpointVerb::Put));
        assert_eq!(EndpointVerb::from_method_prefix("DeleteFromJsonAsync"), Some(EndpointVerb::Delete));
        assert_eq!(EndpointVerb::from_method_prefix("del"), Some(EndpointVerb::Delete));
        assert_eq!(EndpointVerb::from_method_prefix("PatchAsync"), Some(EndpointVerb::Patch));
        assert_eq!(EndpointVerb::from_method_prefix("HeadAsync"), Some(EndpointVerb::Head));
        assert_eq!(EndpointVerb::from_method_prefix("OptionsAsync"), Some(EndpointVerb::Options));

        assert_eq!(EndpointVerb::from_method_prefix("fetch"), None);
        assert_eq!(EndpointVerb::from_method_prefix("getter"), None);
        assert_eq!(EndpointVerb::from_method_prefix("heading"), None);
        assert_eq!(EndpointVerb::from_method_prefix("patchwork"), None);
        assert_eq!(EndpointVerb::from_method_prefix("queryUsers"), None);
        // Multi-byte UTF-8 characters crossing byte offsets 3..7 must never panic.
        assert_eq!(EndpointVerb::from_method_prefix("a—b"), None);
        assert_eq!(EndpointVerb::from_method_prefix("запрос"), None);
        assert_eq!(EndpointVerb::from_method_prefix("get—data"), None);
    }
}
