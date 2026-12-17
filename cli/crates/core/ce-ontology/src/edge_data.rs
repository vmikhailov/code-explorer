//! Strongly-typed edge property payloads (`EdgeData`) eliminating ad-hoc JSON maps on edges.

use serde::{Deserialize, Serialize, Serializer};

use crate::{CallLiteralRole, RelationshipKind};

/// Default cap on `evidence_ids` stored on a single rolled-up Layer 5 edge.
pub const DEFAULT_EVIDENCE_CAP: usize = 200;

/// Canonical vocabulary for creation-time evidence provenance kinds (matching C# v1
/// `OntologyConstants.EvidenceKinds` plus Rust v2 Layer 4 constructs).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EvidenceKind {
    Endpoint,
    Entrypoint,
    HttpCall,
    GrpcCall,
    WcfCall,
    Publish,
    Subscribe,
    Query,
    Procedure,
    Orm,
    Table,
    Config,
    Migration,
    Cache,
    Transaction,
    Job,
    Policy,
    LibraryCall,
    TestCall,
    TypeReference,
}

impl EvidenceKind {
    #[inline]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Endpoint => "endpoint",
            Self::Entrypoint => "entrypoint",
            Self::HttpCall => "http_call",
            Self::GrpcCall => "grpc_call",
            Self::WcfCall => "wcf_call",
            Self::Publish => "publish",
            Self::Subscribe => "subscribe",
            Self::Query => "query",
            Self::Procedure => "procedure",
            Self::Orm => "orm",
            Self::Table => "table",
            Self::Config => "config",
            Self::Migration => "migration",
            Self::Cache => "cache",
            Self::Transaction => "transaction",
            Self::Job => "job",
            Self::Policy => "policy",
            Self::LibraryCall => "library_call",
            Self::TestCall => "test_call",
            Self::TypeReference => "type_reference",
        }
    }
}

impl std::str::FromStr for EvidenceKind {
    type Err = ();

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim().to_ascii_lowercase().as_str() {
            "endpoint" => Ok(Self::Endpoint),
            "entrypoint" => Ok(Self::Entrypoint),
            "http_call" => Ok(Self::HttpCall),
            "grpc_call" => Ok(Self::GrpcCall),
            "wcf_call" => Ok(Self::WcfCall),
            "publish" => Ok(Self::Publish),
            "subscribe" => Ok(Self::Subscribe),
            "query" => Ok(Self::Query),
            "procedure" => Ok(Self::Procedure),
            "orm" => Ok(Self::Orm),
            "table" => Ok(Self::Table),
            "config" => Ok(Self::Config),
            "migration" => Ok(Self::Migration),
            "cache" => Ok(Self::Cache),
            "transaction" => Ok(Self::Transaction),
            "job" => Ok(Self::Job),
            "policy" => Ok(Self::Policy),
            "library_call" => Ok(Self::LibraryCall),
            "test_call" => Ok(Self::TestCall),
            "type_reference" => Ok(Self::TypeReference),
            _ => Err(()),
        }
    }
}

/// Creation-time provenance recorded on Layer 4 symbol-level semantic edges.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SymbolEvidenceProps {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file_path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub line: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub line_end: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub operation: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub evidence_kind: Option<EvidenceKind>,
}

impl SymbolEvidenceProps {
    #[inline]
    pub fn new(kind: EvidenceKind) -> Self {
        Self {
            evidence_kind: Some(kind),
            ..Self::default()
        }
    }

    #[inline]
    pub fn with_file(mut self, file_path: impl Into<String>) -> Self {
        let p = file_path.into();
        if !p.is_empty() {
            self.file_path = Some(p);
        }
        self
    }

    #[inline]
    pub fn with_line(mut self, line: u32) -> Self {
        if line > 0 {
            self.line = Some(line);
        }
        self
    }

    #[inline]
    pub fn with_line_end(mut self, line_end: u32) -> Self {
        if line_end > 0 {
            self.line_end = Some(line_end);
        }
        self
    }

    #[inline]
    pub fn with_operation(mut self, operation: impl Into<String>) -> Self {
        let op = operation.into();
        if !op.is_empty() {
            self.operation = Some(op);
        }
        self
    }

    #[inline]
    pub fn is_empty(&self) -> bool {
        self.file_path.is_none()
            && self.line.is_none()
            && self.line_end.is_none()
            && self.operation.is_none()
            && self.evidence_kind.is_none()
    }
}

/// Aggregated provenance recorded on Layer 5 rolled-up edges (architecture & `Type -> Table`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RolledUpEvidenceProps {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub evidence_ids: Vec<String>,
    #[serde(default, skip_serializing_if = "is_zero_u32")]
    pub evidence_count: u32,
    #[serde(default, skip_serializing_if = "is_false")]
    pub evidence_truncated: bool,
}

impl RolledUpEvidenceProps {
    #[inline]
    pub fn is_empty(&self) -> bool {
        self.evidence_ids.is_empty() && self.evidence_count == 0
    }

    /// Formats a canonical symbol-level edge identity (`from_id|KIND|to_id`).
    #[inline]
    pub fn format_edge_identity(from_id: &str, kind: RelationshipKind, to_id: &str) -> String {
        format!("{from_id}|{}|{to_id}", kind.label())
    }

    /// Parses a canonical symbol-level edge identity (`from_id|KIND|to_id`).
    pub fn parse_edge_identity(identity: &str) -> Option<(&str, RelationshipKind, &str)> {
        let first = identity.find('|')?;
        if first == 0 {
            return None;
        }
        let rest = &identity[first + 1..];
        let rel_sep = rest.find('|')?;
        if rel_sep == 0 || rel_sep + 1 >= rest.len() {
            return None;
        }
        let from_id = &identity[..first];
        let kind_str = &rest[..rel_sep];
        let to_id = &rest[rel_sep + 1..];
        let kind = RelationshipKind::from_label(kind_str)?;
        Some((from_id, kind, to_id))
    }

    /// Records a single contributing edge identity, deduplicating and enforcing `cap`.
    pub fn record(&mut self, identity: String, cap: usize) {
        if identity.is_empty() {
            return;
        }
        if self.evidence_ids.iter().any(|existing| existing == &identity) {
            return;
        }
        let next_total = self
            .evidence_count
            .max(self.evidence_ids.len() as u32)
            .saturating_add(1);
        if self.evidence_ids.len() < cap {
            self.evidence_ids.push(identity);
        }
        self.evidence_count = next_total;
        if (next_total as usize) > cap {
            self.evidence_truncated = true;
        }
    }

    /// Merges another [`RolledUpEvidenceProps`] into `self`, deduplicating and enforcing `cap`.
    pub fn merge_from(&mut self, other: &Self, cap: usize) {
        if other.is_empty() {
            return;
        }
        let mut added_unique = 0u32;
        for id in &other.evidence_ids {
            if self.evidence_ids.iter().any(|existing| existing == id) {
                continue;
            }
            if self.evidence_ids.len() < cap {
                self.evidence_ids.push(id.clone());
            }
            added_unique = added_unique.saturating_add(1);
        }
        let other_beyond_listed = other
            .evidence_count
            .saturating_sub(other.evidence_ids.len() as u32);
        let base_total = self.evidence_count.max(self.evidence_ids.len() as u32);
        let new_total = base_total
            .saturating_add(added_unique)
            .saturating_add(other_beyond_listed);
        self.evidence_count = new_total;
        if other.evidence_truncated || (new_total as usize) > cap {
            self.evidence_truncated = true;
        }
    }
}

/// Compact typed payload attached to a graph edge.
///
/// Most structural edges carry [`EdgeData::None`] (persisted as SQL `NULL` in `edges.properties`
/// with zero heap allocation).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub enum EdgeData {
    #[default]
    None,
    Call(CallEdgeProps),
    Dependency(DependencyEdgeProps),
    LiteralArg(LiteralArgEdgeProps),
    DataAccess(DataAccessEdgeProps),
    Confidence(ConfidenceEdgeProps),
    ServiceCall(ServiceCallEdgeProps),
    UsesDb(UsesDbEdgeProps),
    Semantic(SymbolEvidenceProps),
    RolledUp(RolledUpEvidenceProps),
}

impl EdgeData {
    #[inline]
    pub const fn is_none(&self) -> bool {
        matches!(self, Self::None)
    }

    /// Returns a view that serializes the inner struct fields as a flat JSON object (`{ ... }`),
    /// matching SQLite `edges.properties` JSONB storage without an outer enum wrapper tag.
    #[inline]
    pub const fn as_flat_properties(&self) -> FlatEdgeProperties<'_> {
        FlatEdgeProperties(self)
    }

    /// Returns any [`RolledUpEvidenceProps`] attached to this edge payload.
    pub fn rolled_up(&self) -> Option<&RolledUpEvidenceProps> {
        match self {
            Self::RolledUp(r) => Some(r),
            Self::ServiceCall(p) if !p.rolled_up.is_empty() => Some(&p.rolled_up),
            Self::UsesDb(p) if !p.rolled_up.is_empty() => Some(&p.rolled_up),
            Self::DataAccess(p) if !p.rolled_up.is_empty() => Some(&p.rolled_up),
            Self::Dependency(p) if !p.rolled_up.is_empty() => Some(&p.rolled_up),
            _ => None,
        }
    }

    /// Records a contributing edge identity into this edge's rolled-up provenance.
    /// Converts `EdgeData::None` into `EdgeData::RolledUp` automatically.
    pub fn record_rolled_up_identity(&mut self, identity: String, cap: usize) {
        match self {
            Self::None => {
                let mut r = RolledUpEvidenceProps::default();
                r.record(identity, cap);
                *self = Self::RolledUp(r);
            }
            Self::RolledUp(r) => r.record(identity, cap),
            Self::ServiceCall(p) => p.rolled_up.record(identity, cap),
            Self::UsesDb(p) => p.rolled_up.record(identity, cap),
            Self::DataAccess(p) => p.rolled_up.record(identity, cap),
            Self::Dependency(p) => p.rolled_up.record(identity, cap),
            _ => {}
        }
    }

    /// Merges rolled-up provenance from `other` into this edge's payload.
    pub fn merge_rolled_up_from(&mut self, other: &RolledUpEvidenceProps, cap: usize) {
        if other.is_empty() {
            return;
        }
        match self {
            Self::None => {
                let mut r = RolledUpEvidenceProps::default();
                r.merge_from(other, cap);
                *self = Self::RolledUp(r);
            }
            Self::RolledUp(r) => r.merge_from(other, cap),
            Self::ServiceCall(p) => p.rolled_up.merge_from(other, cap),
            Self::UsesDb(p) => p.rolled_up.merge_from(other, cap),
            Self::DataAccess(p) => p.rolled_up.merge_from(other, cap),
            Self::Dependency(p) => p.rolled_up.merge_from(other, cap),
            _ => {}
        }
    }
}

/// Flat serde serializer wrapper for [`EdgeData`].
pub struct FlatEdgeProperties<'a>(&'a EdgeData);

impl Serialize for FlatEdgeProperties<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match self.0 {
            EdgeData::None => EmptyProps {}.serialize(serializer),
            EdgeData::Call(p) => p.serialize(serializer),
            EdgeData::Dependency(p) => p.serialize(serializer),
            EdgeData::LiteralArg(p) => p.serialize(serializer),
            EdgeData::DataAccess(p) => p.serialize(serializer),
            EdgeData::Confidence(p) => p.serialize(serializer),
            EdgeData::ServiceCall(p) => p.serialize(serializer),
            EdgeData::UsesDb(p) => p.serialize(serializer),
            EdgeData::Semantic(p) => p.serialize(serializer),
            EdgeData::RolledUp(p) => p.serialize(serializer),
        }
    }
}

#[derive(Serialize)]
struct EmptyProps {}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CallEdgeProps {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub line: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub col: Option<u32>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub is_dynamic: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub in_loop: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub is_conditional: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub in_try: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub in_catch: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub in_lock: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub is_awaited: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub is_parallel: bool,
    #[serde(default, skip_serializing_if = "is_zero_u16")]
    pub loop_depth: u16,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub arg_flow: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ServiceCallEdgeProps {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub http_method: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file_path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub line: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub line_end: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub evidence_kind: Option<EvidenceKind>,
    #[serde(default, flatten)]
    pub rolled_up: RolledUpEvidenceProps,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct UsesDbEdgeProps {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub via: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider: Option<String>,
    #[serde(default, flatten)]
    pub rolled_up: RolledUpEvidenceProps,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DependencyEdgeProps {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub scope: Option<String>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub is_workspace_inherited: bool,
    #[serde(default, flatten)]
    pub rolled_up: RolledUpEvidenceProps,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LiteralArgEdgeProps {
    pub arg_index: u16,
    #[serde(with = "crate::codec::v8_enum_serde")]
    pub role: CallLiteralRole,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DataAccessEdgeProps {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file_path: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub operation: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub line: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub line_end: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub evidence_kind: Option<EvidenceKind>,
    #[serde(default, flatten)]
    pub rolled_up: RolledUpEvidenceProps,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ConfidenceEdgeProps {
    pub score: f32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub origin: Option<String>,
}

#[inline]
const fn is_false(b: &bool) -> bool {
    !*b
}

#[inline]
const fn is_zero_u16(n: &u16) -> bool {
    *n == 0
}

#[inline]
const fn is_zero_u32(n: &u32) -> bool {
    *n == 0
}
