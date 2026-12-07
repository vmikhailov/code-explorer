//! Pure ontology domain enums for `Cache` engines/operations and CQRS `Message` roles.

use crate::RelationshipKind;

/// Canonical `Cache` backing engine classification.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CacheEngineKind {
    Redis,
    Hybrid,
    Distributed,
    Memcached,
    Memory,
    HttpOutput,
}

impl CacheEngineKind {
    #[inline]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Redis => "redis",
            Self::Hybrid => "hybrid",
            Self::Distributed => "distributed",
            Self::Memcached => "memcached",
            Self::Memory => "memory",
            Self::HttpOutput => "http-output",
        }
    }

    #[inline]
    pub const fn default_framework(self) -> &'static str {
        match self {
            Self::Redis => "redis",
            Self::Hybrid => "hybrid-cache",
            Self::Distributed => "distributed-cache",
            Self::Memcached => "memcached",
            Self::Memory => "memory-cache",
            Self::HttpOutput => "http-output-cache",
        }
    }

    pub fn from_label(raw: &str) -> Option<Self> {
        let lower = raw.trim().to_ascii_lowercase();
        match lower.as_str() {
            "redis" => Some(Self::Redis),
            "hybrid" | "hybrid-cache" => Some(Self::Hybrid),
            "distributed" | "distributed-cache" => Some(Self::Distributed),
            "memcached" => Some(Self::Memcached),
            "memory" | "memory-cache" => Some(Self::Memory),
            "http-output" | "http-output-cache" => Some(Self::HttpOutput),
            _ => None,
        }
    }
}

/// Cache operation polarity emitted as `ReadsCache`, `WritesCache`, or `InvalidatesCache`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CacheOperationKind {
    ReadOnly,
    ReadThrough,
    Write,
    Invalidate,
}

impl CacheOperationKind {
    #[inline]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::ReadOnly => "read",
            Self::ReadThrough => "read_through",
            Self::Write => "write",
            Self::Invalidate => "invalidate",
        }
    }
}

/// Canonical CQRS `Message` operation role (`Query`, `Command`, `Event`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CqrsMessageRole {
    Query,
    Command,
    Event,
}

impl CqrsMessageRole {
    #[inline]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Query => "query",
            Self::Command => "command",
            Self::Event => "event",
        }
    }

    #[inline]
    pub const fn handles_rel(self) -> RelationshipKind {
        match self {
            Self::Query => RelationshipKind::HandlesQuery,
            Self::Command => RelationshipKind::HandlesCommand,
            Self::Event => RelationshipKind::HandlesEvent,
        }
    }

    pub fn from_label(raw: &str) -> Option<Self> {
        let lower = raw.trim().to_ascii_lowercase();
        match lower.as_str() {
            "query" => Some(Self::Query),
            "command" => Some(Self::Command),
            "event" | "notification" => Some(Self::Event),
            _ => None,
        }
    }
}
