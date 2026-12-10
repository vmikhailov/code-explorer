//! Zero-copy RFC 3986 URI parser and external-service target normalization.
//!
//! Handles standard URIs (`https://api.example.com:8443/v1/users?active=1#top`),
//! non-HTTP schemes (`grpc://`, `ws://`, `wss://`, `amqp://`, `cf-binding://`),
//! IPv6 literals (`http://[::1]:8080/health`), userinfo (`https://user@host/path`),
//! and templated paths (`https://api.example.com/users/{id}`), while rejecting
//! malformed URL fragments (`http:/foo`, relative paths, string concatenation).

/// Parsed components of an RFC 3986 URI with an authority (`scheme://authority...`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ParsedUri<'a> {
    /// Scheme component as written (e.g. `"https"`, `"grpc"`, `"cf-binding"`).
    pub scheme: &'a str,
    /// Host component without userinfo or port (e.g. `"api.example.com"`, `"[::1]"`).
    pub host: &'a str,
    /// Optional TCP/UDP port parsed from `:port`.
    pub port: Option<u16>,
    /// Path component (starts with `'/'` or is empty `""`).
    pub path: &'a str,
    /// Optional query string without leading `'?'`.
    pub query: Option<&'a str>,
    /// Optional fragment without leading `'#'`.
    pub fragment: Option<&'a str>,
}

impl ParsedUri<'_> {
    /// Returns `true` when the URI targets a non-loopback HTTP, WebSocket, or gRPC service endpoint.
    pub fn is_remote_rpc_endpoint(&self) -> bool {
        let is_rpc = self.scheme.eq_ignore_ascii_case("http")
            || self.scheme.eq_ignore_ascii_case("https")
            || self.scheme.eq_ignore_ascii_case("ws")
            || self.scheme.eq_ignore_ascii_case("wss")
            || self.scheme.eq_ignore_ascii_case("grpc");
        let low = self.host.to_ascii_lowercase();
        let is_local_or_queue = low == "localhost"
            || low.ends_with(".localhost")
            || low.ends_with(".localhost.localstack.cloud")
            || low.starts_with("127.")
            || low.starts_with("0.0.0.0")
            || low == "[::1]"
            || low.starts_with("sqs.");
        is_rpc && !is_local_or_queue
    }
}

/// Normalized target for an `ExternalService` node.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ServiceTarget<'a> {
    /// Protocol scheme (e.g. `"https"`, `"http"`, `"grpc"`, `"cf-binding"`).
    pub scheme: &'a str,
    /// Validated host or logical service identifier (e.g. `"api.stripe.com"`, `"AUTH_SVC"`).
    pub host: &'a str,
    /// Optional port when explicitly present in the URI.
    pub port: Option<u16>,
    /// Human-readable display name for the `ExternalService` node.
    pub display_name: &'a str,
}

/// Parses an RFC 3986 URI that contains an explicit `scheme://authority`.
///
/// Returns `None` for relative paths (`/v1/users`), malformed slashes (`http:/foo`),
/// missing/invalid schemes, invalid hosts, or non-numeric ports.
pub fn parse_uri(input: &str) -> Option<ParsedUri<'_>> {
    let trimmed = input.trim();
    let sep_idx = trimmed.find("://")?;
    let scheme = &trimmed[..sep_idx];
    if !is_valid_scheme(scheme) {
        return None;
    }

    let after_scheme = &trimmed[sep_idx + 3..];
    if after_scheme.is_empty() {
        return None;
    }

    // Split off `#fragment`, then `?query`, then `/path` to isolate authority.
    let (before_fragment, fragment) = match after_scheme.find('#') {
        Some(idx) => (&after_scheme[..idx], Some(&after_scheme[idx + 1..])),
        None => (after_scheme, None),
    };
    let (before_query, query) = match before_fragment.find('?') {
        Some(idx) => (&before_fragment[..idx], Some(&before_fragment[idx + 1..])),
        None => (before_fragment, None),
    };
    let (authority, path) = match before_query.find('/') {
        Some(idx) => (&before_query[..idx], &before_query[idx..]),
        None => (before_query, ""),
    };

    if authority.is_empty() {
        return None;
    }

    // Strip optional `userinfo@` prefix.
    let host_port = match authority.rfind('@') {
        Some(idx) => &authority[idx + 1..],
        None => authority,
    };

    let (host, port) = split_host_and_port(host_port)?;
    if !is_valid_host(host) {
        return None;
    }

    Some(ParsedUri {
        scheme,
        host,
        port,
        path,
        query,
        fragment,
    })
}

/// Resolves an `ExternalService` target from a caller-provided `(service_name, url)` pair.
///
/// Prefers structured URI components from `url` (or `service_name` when it is itself a URI),
/// and falls back to logical service identifiers (e.g. `OrdersClient`, `AUTH_SVC`) when
/// `url` is a relative path or empty.
pub fn parse_service_target<'a>(
    service_name: &'a str,
    url: &'a str,
) -> Option<ServiceTarget<'a>> {
    let clean_name = service_name.trim();
    let url_uri = parse_uri(url);
    let name_uri = parse_uri(clean_name);

    if let Some(u) = url_uri {
        if let Some(nu) = name_uri {
            return Some(ServiceTarget {
                scheme: nu.scheme,
                host: nu.host,
                port: nu.port.or(u.port),
                display_name: nu.host,
            });
        }
        if let Some((host, port)) = parse_service_host_port(clean_name) {
            return Some(ServiceTarget {
                scheme: u.scheme,
                host,
                port: port.or(u.port),
                display_name: clean_name,
            });
        }
        return Some(ServiceTarget {
            scheme: u.scheme,
            host: u.host,
            port: u.port,
            display_name: u.host,
        });
    }

    if let Some(nu) = name_uri {
        return Some(ServiceTarget {
            scheme: nu.scheme,
            host: nu.host,
            port: nu.port,
            display_name: nu.host,
        });
    }

    if let Some((scheme, opaque)) = parse_opaque_uri(clean_name) {
        return Some(ServiceTarget {
            scheme,
            host: opaque,
            port: None,
            display_name: clean_name,
        });
    }

    if let Some((host, port)) = parse_service_host_port(clean_name) {
        return Some(ServiceTarget {
            scheme: "http",
            host,
            port,
            display_name: clean_name,
        });
    }

    None
}

/// Parses an RFC 3986 non-authority (opaque/URN) URI such as `refit:/v1/payments/{id}` or `aws:s3`.
///
/// Rejects schemes that require an `//authority` (`http`, `https`, `ws`, `wss`, `grpc`, `ftp`),
/// so malformed URLs like `http:/foo` are still rejected.
pub fn parse_opaque_uri(input: &str) -> Option<(&str, &str)> {
    let s = input.trim();
    if s.contains("://") {
        return None;
    }
    let colon = s.find(':')?;
    let scheme = &s[..colon];
    let rest = &s[colon + 1..];
    if !is_valid_scheme(scheme) || requires_authority(scheme) || rest.is_empty() {
        return None;
    }
    let allow_plus = scheme.eq_ignore_ascii_case("http-symbol");
    let has_alnum = rest.bytes().any(|b| b.is_ascii_alphanumeric());
    let has_forbidden = rest.bytes().any(|b| {
        matches!(b, b'"' | b'\'' | b'`' | b' ' | b'\t' | b'\r' | b'\n')
            || (!allow_plus && b == b'+')
    });
    if !has_alnum || has_forbidden {
        return None;
    }
    Some((scheme, rest))
}

/// Validates a logical service name or bare `host[:port]` (no scheme, no path, no quotes/operators).
pub fn is_valid_service_host(candidate: &str) -> bool {
    parse_service_host_port(candidate).is_some()
}

fn parse_service_host_port(candidate: &str) -> Option<(&str, Option<u16>)> {
    let s = candidate.trim();
    if s.is_empty() || requires_authority(s) {
        return None;
    }
    let (host, port) = split_host_and_port(s)?;
    if !is_valid_host(host) || requires_authority(host) {
        return None;
    }
    Some((host, port))
}

/// RFC 3986 §3.1: `scheme = ALPHA *( ALPHA / DIGIT / "+" / "-" / "." )`.
fn is_valid_scheme(s: &str) -> bool {
    let mut bytes = s.bytes();
    let Some(first) = bytes.next() else {
        return false;
    };
    if !first.is_ascii_alphabetic() {
        return false;
    }
    bytes.all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'-' | b'.'))
}

fn split_host_and_port(host_port: &str) -> Option<(&str, Option<u16>)> {
    if host_port.is_empty() {
        return None;
    }
    if host_port.starts_with('[') {
        let close = host_port.find(']')?;
        let host = &host_port[..=close];
        let rest = &host_port[close + 1..];
        if rest.is_empty() {
            return Some((host, None));
        }
        let port_str = rest.strip_prefix(':')?;
        let port = parse_optional_port(port_str)?;
        return Some((host, port));
    }

    match host_port.rfind(':') {
        Some(idx) => {
            let host = &host_port[..idx];
            let port_str = &host_port[idx + 1..];
            let port = parse_optional_port(port_str)?;
            Some((host, port))
        }
        None => Some((host_port, None)),
    }
}

fn parse_optional_port(port_str: &str) -> Option<Option<u16>> {
    if port_str.is_empty() {
        return Some(None);
    }
    if !port_str.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    port_str.parse::<u16>().ok().map(Some)
}

fn is_valid_host(host: &str) -> bool {
    if host.is_empty() {
        return false;
    }
    if host.starts_with('[') && host.ends_with(']') {
        let inner = &host[1..host.len() - 1];
        return !inner.is_empty()
            && inner
                .bytes()
                .all(|b| b.is_ascii_hexdigit() || matches!(b, b':' | b'.'));
    }
    if host.starts_with('.') || host.ends_with('.') || host.contains("..") {
        return false;
    }
    let has_alnum = host.bytes().any(|b| b.is_ascii_alphanumeric());
    has_alnum
        && host
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_'))
}

fn requires_authority(s: &str) -> bool {
    s.eq_ignore_ascii_case("http")
        || s.eq_ignore_ascii_case("https")
        || s.eq_ignore_ascii_case("ws")
        || s.eq_ignore_ascii_case("wss")
        || s.eq_ignore_ascii_case("grpc")
        || s.eq_ignore_ascii_case("ftp")
}
