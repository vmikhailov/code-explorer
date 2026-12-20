use crate::{
    ArtifactRole, CallLiteralRole, DataSensitivity, EndpointProtocol, FunctionKind, IssueSeverity,
    LiteralKind, MemberKind, NodeKind, OntologyError, ParameterNature, RelationshipKind, ScopeKind,
    TypeKind, Visibility, MODULE_CONCRETE_KINDS, WORKLOAD_CONCRETE_KINDS,
};

/// Role kinds corresponding to project-level nodes (`GraphKindCodec.ProjectRoleKindIdsSql`).
pub const PROJECT_ROLE_KINDS: &[NodeKind] = &[
    NodeKind::Service,
    NodeKind::App,
    NodeKind::Library,
    NodeKind::SharedLibrary,
    NodeKind::Worker,
    NodeKind::CliTool,
    NodeKind::Test,
    NodeKind::TestSuite,
];

/// Role kinds for non-workload module nodes (`GraphKindCodec.ModuleOnlyRoleKindIdsSql`).
pub const MODULE_ONLY_ROLE_KINDS: &[NodeKind] = &[
    NodeKind::Library,
    NodeKind::SharedLibrary,
    NodeKind::Test,
    NodeKind::TestSuite,
];

/// Project and workload kinds (`GraphKindCodec.ProjectAndWorkloadKindsSql`).
pub const PROJECT_AND_WORKLOAD_KINDS: &[NodeKind] = &[
    NodeKind::Project,
    NodeKind::Service,
    NodeKind::App,
    NodeKind::Worker,
    NodeKind::Library,
    NodeKind::CliTool,
];

/// Primary code symbol kinds (`GraphKindCodec.SymbolKindsSql`).
pub const SYMBOL_KINDS: &[NodeKind] = &[NodeKind::Type, NodeKind::Function, NodeKind::Endpoint];

/// External/storage sink kinds (`GraphKindCodec.SinkKindsSql`).
pub const SINK_KINDS: &[NodeKind] = &[
    NodeKind::ExternalService,
    NodeKind::Database,
    NodeKind::Query,
    NodeKind::CloudService,
];

/// Architectural node kinds (`GraphKindCodec.ArchitecturalNodeKindsSql`).
pub const ARCHITECTURAL_NODE_KINDS: &[NodeKind] = &[
    NodeKind::Endpoint,
    NodeKind::Table,
    NodeKind::Topic,
    NodeKind::Type,
];

/// File and symbol kinds (`GraphKindCodec.FileAndSymbolKindsSql`).
pub const FILE_AND_SYMBOL_KINDS: &[NodeKind] = &[
    NodeKind::File,
    NodeKind::Folder,
    NodeKind::Type,
    NodeKind::Function,
    NodeKind::Endpoint,
    NodeKind::EntryPoint,
];

/// Symbol kinds tracked for diff/impact analysis (`GraphKindCodec.ChangedSymbolKindsSql`).
pub const CHANGED_SYMBOL_KINDS: &[NodeKind] =
    &[NodeKind::Function, NodeKind::Type, NodeKind::Member];

/// Database usage relationship kinds (`GraphKindCodec.DatabaseUsageRelsSql`).
pub const DATABASE_USAGE_RELS: &[RelationshipKind] = &[
    RelationshipKind::UsesDb,
    RelationshipKind::ReadsFrom,
    RelationshipKind::WritesTo,
];

/// Encodes a `NodeKind` to its `graph.db` v7 integer ID.
#[inline]
pub const fn encode_node_kind(kind: NodeKind) -> i32 {
    kind.id()
}

/// Encodes a `NodeKind` label string (case-insensitive / alias) to its integer ID.
pub fn encode_node_kind_label(label: &str) -> Result<i32, OntologyError> {
    if label.trim().is_empty() {
        return Ok(NodeKind::Unspecified.id());
    }
    match NodeKind::from_label(label) {
        Some(kind) if kind != NodeKind::Unspecified => Ok(kind.id()),
        _ => Err(OntologyError::UnknownNodeKind(label.to_owned())),
    }
}

/// Decodes a `graph.db` v7 integer node kind ID to its canonical Cypher label.
/// Returns `None` for `0` (`Unspecified`) or unknown IDs.
#[inline]
pub const fn decode_node_kind(id: i32) -> Option<&'static str> {
    if id <= 0 {
        return None;
    }
    match NodeKind::from_id(id) {
        Some(kind) => Some(kind.label()),
        None => None,
    }
}

/// Encodes a `RelationshipKind` to its `graph.db` v7 integer ID.
#[inline]
pub const fn encode_rel_kind(kind: RelationshipKind) -> i32 {
    kind.id()
}

/// Encodes a `RelationshipKind` label string (case-insensitive / alias) to its integer ID.
pub fn encode_rel_kind_label(label: &str) -> Result<i32, OntologyError> {
    if label.trim().is_empty() {
        return Ok(RelationshipKind::Unspecified.id());
    }
    match RelationshipKind::from_label(label) {
        Some(kind) if kind != RelationshipKind::Unspecified => Ok(kind.id()),
        _ => Err(OntologyError::UnknownRelationshipKind(label.to_owned())),
    }
}

/// Decodes a `graph.db` v7 integer relationship kind ID to its canonical Cypher type.
/// Returns `None` for `0` (`Unspecified`) or unknown IDs.
#[inline]
pub const fn decode_rel_kind(id: i32) -> Option<&'static str> {
    if id <= 0 {
        return None;
    }
    match RelationshipKind::from_id(id) {
        Some(kind) => Some(kind.label()),
        None => None,
    }
}

/// Returns `true` if `kind` is an abstract ontology label (`Module` or `Workload`).
#[inline]
pub const fn is_abstract_node_kind(kind: NodeKind) -> bool {
    kind.is_abstract()
}

/// Expands abstract `NodeKind`s (`Workload`, `Module`) to concrete kinds.
#[inline]
pub const fn expand_concrete_node_kinds(kind: NodeKind) -> &'static [NodeKind] {
    match kind {
        NodeKind::Workload => WORKLOAD_CONCRETE_KINDS,
        NodeKind::Module => MODULE_CONCRETE_KINDS,
        _ => kind.expand_concrete(),
    }
}

/// Appends a non-negative `i32` in base 10 directly into `out` without `core::fmt`.
#[inline]
pub(crate) fn push_i32(out: &mut String, mut val: i32) {
    if val == 0 {
        out.push('0');
        return;
    }
    let mut digits = [0u8; 11];
    let mut i = digits.len();
    let neg = val < 0;
    if neg {
        out.push('-');
    }
    while val != 0 {
        i -= 1;
        let rem = (val % 10).unsigned_abs() as u8;
        digits[i] = b'0' + rem;
        val /= 10;
    }
    // SAFETY: `digits[i..]` contains only ASCII '0'..='9'.
    for &b in &digits[i..] {
        out.push(b as char);
    }
}

/// Formats a slice of `NodeKind`s as a comma-separated integer ID list for SQL `IN (...)`.
pub fn node_kinds_in_sql(kinds: &[NodeKind]) -> String {
    if kinds.is_empty() {
        return String::from("0");
    }
    let mut out = String::with_capacity(kinds.len() * 4);
    for (idx, &k) in kinds.iter().enumerate() {
        if idx > 0 {
            out.push_str(", ");
        }
        push_i32(&mut out, k.id());
    }
    out
}

/// Formats a slice of `RelationshipKind`s as a comma-separated integer ID list for SQL `IN (...)`.
pub fn rel_kinds_in_sql(kinds: &[RelationshipKind]) -> String {
    if kinds.is_empty() {
        return String::from("0");
    }
    let mut out = String::with_capacity(kinds.len() * 4);
    for (idx, &k) in kinds.iter().enumerate() {
        if idx > 0 {
            out.push_str(", ");
        }
        push_i32(&mut out, k.id());
    }
    out
}

/// Builds a SQL predicate for a single node label (expanding abstract kinds like `Module` / `Workload`).
///
/// Example: `build_single_label_filter_sql("n.kind", "Function")` -> `"n.kind = 15"`.
/// Example: `build_single_label_filter_sql("n.kind", "Workload")` -> `"n.kind IN (1, 2, 3, 4)"`.
pub fn build_single_label_filter_sql(
    kind_col_sql: &str,
    label: &str,
) -> Result<String, OntologyError> {
    let kind = match NodeKind::from_label(label) {
        Some(k) if k != NodeKind::Unspecified => k,
        _ => return Err(OntologyError::UnknownNodeKind(label.to_owned())),
    };
    Ok(build_kind_predicate_sql(kind_col_sql, kind))
}

/// Builds a SQL predicate for a single known `NodeKind` (expanding abstract kinds).
#[inline]
pub fn build_kind_predicate_sql(kind_col_sql: &str, kind: NodeKind) -> String {
    let expanded = expand_concrete_node_kinds(kind);
    if expanded.len() == 1 {
        let mut out = String::with_capacity(kind_col_sql.len() + 6);
        out.push_str(kind_col_sql);
        out.push_str(" = ");
        push_i32(&mut out, expanded[0].id());
        out
    } else {
        let mut out = String::with_capacity(kind_col_sql.len() + 6 + expanded.len() * 4);
        out.push_str(kind_col_sql);
        out.push_str(" IN (");
        for (idx, &k) in expanded.iter().enumerate() {
            if idx > 0 {
                out.push_str(", ");
            }
            push_i32(&mut out, k.id());
        }
        out.push(')');
        out
    }
}

/// Builds a deduplicated SQL predicate for one or more node labels (expanding abstract kinds).
pub fn build_labels_filter_sql(
    kind_col_sql: &str,
    labels: &[&str],
) -> Result<String, OntologyError> {
    if labels.len() == 1 {
        return build_single_label_filter_sql(kind_col_sql, labels[0]);
    }

    let mut ids: Vec<i32> = Vec::with_capacity(labels.len() * 2);
    for &label in labels {
        let kind = match NodeKind::from_label(label) {
            Some(k) if k != NodeKind::Unspecified => k,
            _ => return Err(OntologyError::UnknownNodeKind(label.to_owned())),
        };
        for &concrete in expand_concrete_node_kinds(kind) {
            let id = concrete.id();
            if !ids.contains(&id) {
                ids.push(id);
            }
        }
    }

    if ids.is_empty() {
        return Ok(String::from("1 = 0"));
    }
    if ids.len() == 1 {
        let mut out = String::with_capacity(kind_col_sql.len() + 6);
        out.push_str(kind_col_sql);
        out.push_str(" = ");
        push_i32(&mut out, ids[0]);
        return Ok(out);
    }

    let mut out = String::with_capacity(kind_col_sql.len() + 6 + ids.len() * 4);
    out.push_str(kind_col_sql);
    out.push_str(" IN (");
    for (idx, &id) in ids.iter().enumerate() {
        if idx > 0 {
            out.push_str(", ");
        }
        push_i32(&mut out, id);
    }
    out.push(')');
    Ok(out)
}

/// Sealed codec trait for closed `#[repr(u8)]` ontology enums persisted as compact integers
/// in `graph.db` v8 JSONB `properties`.
pub trait NumericOntologyEnum: Copy + Sized {
    fn code(self) -> u8;
    fn from_code(code: u8) -> Option<Self>;
    fn parse_label(raw: &str) -> Option<Self>;
}

impl NumericOntologyEnum for CallLiteralRole {
    #[inline]
    fn code(self) -> u8 {
        Self::code(self)
    }
    #[inline]
    fn from_code(code: u8) -> Option<Self> {
        Self::from_code(code)
    }
    #[inline]
    fn parse_label(raw: &str) -> Option<Self> {
        Some(Self::from_label(raw))
    }
}

impl NumericOntologyEnum for ParameterNature {
    #[inline]
    fn code(self) -> u8 {
        Self::code(self)
    }
    #[inline]
    fn from_code(code: u8) -> Option<Self> {
        Self::from_code(code)
    }
    #[inline]
    fn parse_label(raw: &str) -> Option<Self> {
        Self::from_label(raw)
    }
}

impl NumericOntologyEnum for DataSensitivity {
    #[inline]
    fn code(self) -> u8 {
        Self::code(self)
    }
    #[inline]
    fn from_code(code: u8) -> Option<Self> {
        Self::from_code(code)
    }
    #[inline]
    fn parse_label(raw: &str) -> Option<Self> {
        Some(Self::from_label(raw))
    }
}

impl NumericOntologyEnum for Visibility {
    #[inline]
    fn code(self) -> u8 {
        Self::code(self)
    }
    #[inline]
    fn from_code(code: u8) -> Option<Self> {
        Self::from_code(code)
    }
    #[inline]
    fn parse_label(raw: &str) -> Option<Self> {
        Some(Self::from_label(raw))
    }
}

impl NumericOntologyEnum for ArtifactRole {
    #[inline]
    fn code(self) -> u8 {
        Self::code(self)
    }
    #[inline]
    fn from_code(code: u8) -> Option<Self> {
        Self::from_code(code)
    }
    #[inline]
    fn parse_label(raw: &str) -> Option<Self> {
        Some(Self::from_label(raw))
    }
}

impl NumericOntologyEnum for IssueSeverity {
    #[inline]
    fn code(self) -> u8 {
        Self::code(self)
    }
    #[inline]
    fn from_code(code: u8) -> Option<Self> {
        Self::from_code(code)
    }
    #[inline]
    fn parse_label(raw: &str) -> Option<Self> {
        Some(Self::from_label(raw))
    }
}

impl NumericOntologyEnum for TypeKind {
    #[inline]
    fn code(self) -> u8 {
        Self::code(self)
    }
    #[inline]
    fn from_code(code: u8) -> Option<Self> {
        Self::from_code(code)
    }
    #[inline]
    fn parse_label(raw: &str) -> Option<Self> {
        Some(Self::from_label(raw))
    }
}

impl NumericOntologyEnum for FunctionKind {
    #[inline]
    fn code(self) -> u8 {
        Self::code(self)
    }
    #[inline]
    fn from_code(code: u8) -> Option<Self> {
        Self::from_code(code)
    }
    #[inline]
    fn parse_label(raw: &str) -> Option<Self> {
        Some(Self::from_label(raw))
    }
}

impl NumericOntologyEnum for MemberKind {
    #[inline]
    fn code(self) -> u8 {
        Self::code(self)
    }
    #[inline]
    fn from_code(code: u8) -> Option<Self> {
        Self::from_code(code)
    }
    #[inline]
    fn parse_label(raw: &str) -> Option<Self> {
        Some(Self::from_label(raw))
    }
}

impl NumericOntologyEnum for ScopeKind {
    #[inline]
    fn code(self) -> u8 {
        Self::code(self)
    }
    #[inline]
    fn from_code(code: u8) -> Option<Self> {
        Self::from_code(code)
    }
    #[inline]
    fn parse_label(raw: &str) -> Option<Self> {
        Some(Self::from_label(raw))
    }
}

impl NumericOntologyEnum for LiteralKind {
    #[inline]
    fn code(self) -> u8 {
        Self::code(self)
    }
    #[inline]
    fn from_code(code: u8) -> Option<Self> {
        Self::from_code(code)
    }
    #[inline]
    fn parse_label(raw: &str) -> Option<Self> {
        Some(Self::from_label(raw))
    }
}

impl NumericOntologyEnum for EndpointProtocol {
    #[inline]
    fn code(self) -> u8 {
        Self::code(self)
    }
    #[inline]
    fn from_code(code: u8) -> Option<Self> {
        Self::from_code(code)
    }
    #[inline]
    fn parse_label(raw: &str) -> Option<Self> {
        Some(Self::from_label(raw))
    }
}

/// Serde adapter for `graph.db` v8 numeric enum properties: serializes as `u8`,
/// deserializes from either `u8`/`i64` or canonical string labels.
pub(crate) mod v8_enum_serde {
    use std::fmt;
    use std::marker::PhantomData;

    use serde::de::{self, Visitor};
    use serde::{Deserializer, Serializer};

    use super::NumericOntologyEnum;

    pub fn serialize<T: NumericOntologyEnum, S: Serializer>(
        val: &T,
        s: S,
    ) -> Result<S::Ok, S::Error> {
        s.serialize_u8(val.code())
    }

    pub fn deserialize<'de, T: NumericOntologyEnum, D: Deserializer<'de>>(
        d: D,
    ) -> Result<T, D::Error> {
        struct EnumVisitor<T>(PhantomData<T>);

        impl<T: NumericOntologyEnum> Visitor<'_> for EnumVisitor<T> {
            type Value = T;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("an integer enum code or canonical string label")
            }

            fn visit_u64<E: de::Error>(self, v: u64) -> Result<T, E> {
                u8::try_from(v)
                    .ok()
                    .and_then(T::from_code)
                    .ok_or_else(|| E::custom(format!("unknown enum code {v}")))
            }

            fn visit_i64<E: de::Error>(self, v: i64) -> Result<T, E> {
                u8::try_from(v)
                    .ok()
                    .and_then(T::from_code)
                    .ok_or_else(|| E::custom(format!("unknown enum code {v}")))
            }

            fn visit_str<E: de::Error>(self, v: &str) -> Result<T, E> {
                T::parse_label(v).ok_or_else(|| E::custom(format!("unknown enum label '{v}'")))
            }
        }

        d.deserialize_any(EnumVisitor(PhantomData))
    }
}

/// Optional serde adapter for `graph.db` v8 numeric enum properties (`Option<T>`).
pub(crate) mod v8_opt_enum_serde {
    use std::fmt;
    use std::marker::PhantomData;

    use serde::de::{self, Visitor};
    use serde::{Deserializer, Serializer};

    use super::NumericOntologyEnum;

    pub fn serialize<T: NumericOntologyEnum, S: Serializer>(
        val: &Option<T>,
        s: S,
    ) -> Result<S::Ok, S::Error> {
        match val {
            Some(v) => s.serialize_u8(v.code()),
            None => s.serialize_none(),
        }
    }

    pub fn deserialize<'de, T: NumericOntologyEnum, D: Deserializer<'de>>(
        d: D,
    ) -> Result<Option<T>, D::Error> {
        struct OptEnumVisitor<T>(PhantomData<T>);

        impl<'de, T: NumericOntologyEnum> Visitor<'de> for OptEnumVisitor<T> {
            type Value = Option<T>;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("null, an integer enum code, or a canonical string label")
            }

            fn visit_none<E: de::Error>(self) -> Result<Option<T>, E> {
                Ok(None)
            }

            fn visit_unit<E: de::Error>(self) -> Result<Option<T>, E> {
                Ok(None)
            }

            fn visit_some<D: Deserializer<'de>>(self, d: D) -> Result<Option<T>, D::Error> {
                super::v8_enum_serde::deserialize(d).map(Some)
            }

            fn visit_u64<E: de::Error>(self, v: u64) -> Result<Option<T>, E> {
                Ok(u8::try_from(v).ok().and_then(T::from_code))
            }

            fn visit_i64<E: de::Error>(self, v: i64) -> Result<Option<T>, E> {
                Ok(u8::try_from(v).ok().and_then(T::from_code))
            }

            fn visit_str<E: de::Error>(self, v: &str) -> Result<Option<T>, E> {
                Ok(T::parse_label(v))
            }
        }

        d.deserialize_option(OptEnumVisitor(PhantomData))
    }
}

/// Encodes a canonical or case-insensitive ontology enum label into its `graph.db` v8 `u8`
/// discriminant code given the registered enum type name (e.g. `"LiteralRole"`, `"Visibility"`).
pub fn encode_ontology_enum(enum_name: &str, label: &str) -> Option<u8> {
    match enum_name {
        "LiteralRole" | "CallLiteralRole" => {
            <CallLiteralRole as NumericOntologyEnum>::parse_label(label).map(CallLiteralRole::code)
        }
        "ParameterNature" => {
            <ParameterNature as NumericOntologyEnum>::parse_label(label).map(ParameterNature::code)
        }
        "ScopeKind" => <ScopeKind as NumericOntologyEnum>::parse_label(label).map(ScopeKind::code),
        "Visibility" => {
            <Visibility as NumericOntologyEnum>::parse_label(label).map(Visibility::code)
        }
        "TypeKind" => <TypeKind as NumericOntologyEnum>::parse_label(label).map(TypeKind::code),
        "FunctionKind" => {
            <FunctionKind as NumericOntologyEnum>::parse_label(label).map(FunctionKind::code)
        }
        "MemberKind" => {
            <MemberKind as NumericOntologyEnum>::parse_label(label).map(MemberKind::code)
        }
        "LiteralKind" => {
            <LiteralKind as NumericOntologyEnum>::parse_label(label).map(LiteralKind::code)
        }
        "ArtifactRole" => {
            <ArtifactRole as NumericOntologyEnum>::parse_label(label).map(ArtifactRole::code)
        }
        "IssueSeverity" => {
            <IssueSeverity as NumericOntologyEnum>::parse_label(label).map(IssueSeverity::code)
        }
        "DataSensitivity" => {
            <DataSensitivity as NumericOntologyEnum>::parse_label(label).map(DataSensitivity::code)
        }
        "EndpointProtocol" => <EndpointProtocol as NumericOntologyEnum>::parse_label(label)
            .map(EndpointProtocol::code),
        _ => None,
    }
}

/// Decodes a `graph.db` v8 integer enum code back to its canonical string name given the
/// registered enum type name (e.g. `"LiteralRole"`, `"ScopeKind"`, `"Visibility"`).
pub fn decode_ontology_enum(enum_name: &str, code: i64) -> Option<&'static str> {
    let c = u8::try_from(code).ok()?;
    match enum_name {
        "LiteralRole" | "CallLiteralRole" => CallLiteralRole::from_code(c).map(CallLiteralRole::as_str),
        "ParameterNature" => ParameterNature::from_code(c).map(ParameterNature::as_str),
        "ScopeKind" => ScopeKind::from_code(c).map(ScopeKind::as_str),
        "Visibility" => Visibility::from_code(c).map(Visibility::as_str),
        "TypeKind" => TypeKind::from_code(c).map(TypeKind::as_str),
        "FunctionKind" => FunctionKind::from_code(c).map(FunctionKind::as_str),
        "MemberKind" => MemberKind::from_code(c).map(MemberKind::as_str),
        "LiteralKind" => LiteralKind::from_code(c).map(LiteralKind::as_str),
        "ArtifactRole" => ArtifactRole::from_code(c).map(ArtifactRole::as_str),
        "IssueSeverity" => IssueSeverity::from_code(c).map(IssueSeverity::as_str),
        "DataSensitivity" => DataSensitivity::from_code(c).map(DataSensitivity::as_str),
        "EndpointProtocol" => EndpointProtocol::from_code(c).map(EndpointProtocol::as_str),
        _ => None,
    }
}

/// Returns the `(property_name, enum_name)` pairs persisted as numeric codes for a given
/// `NodeKind` integer ID.
pub fn node_kind_enum_props(node_kind_id: i32) -> &'static [(&'static str, &'static str)] {
    match NodeKind::from_id(node_kind_id) {
        Some(NodeKind::File) => &[("artifact_role", "ArtifactRole")],
        Some(NodeKind::ScanIssue) => &[("severity", "IssueSeverity")],
        Some(NodeKind::Type) => &[("kind", "TypeKind"), ("visibility", "Visibility")],
        Some(NodeKind::Function) => &[("kind", "FunctionKind"), ("visibility", "Visibility")],
        Some(NodeKind::Member) => &[("kind", "MemberKind"), ("visibility", "Visibility")],
        Some(NodeKind::Parameter) => &[("nature", "ParameterNature")],
        Some(NodeKind::Scope) => &[("kind", "ScopeKind")],
        Some(NodeKind::CallLiteral) => &[("kind", "LiteralKind"), ("role", "LiteralRole")],
        Some(NodeKind::CallArgument) => &[("nature", "ParameterNature")],
        Some(NodeKind::Endpoint | NodeKind::ExternalService | NodeKind::ContractDeclaration) => {
            &[("protocol", "EndpointProtocol")]
        }
        Some(NodeKind::Table) => &[("sensitivity", "DataSensitivity")],
        _ => &[],
    }
}

/// Returns the `(property_name, enum_name)` pairs persisted as numeric codes for a given
/// `RelationshipKind` integer ID.
pub fn edge_kind_enum_props(edge_kind_id: i32) -> &'static [(&'static str, &'static str)] {
    match RelationshipKind::from_id(edge_kind_id) {
        Some(RelationshipKind::PassesLiteral) => &[("role", "LiteralRole")],
        _ => &[],
    }
}

/// Globally unambiguous `(property_name, enum_name)` pairs stored as numeric `u8` codes in v8.
pub const GLOBAL_ENUM_PROPS: &[(&str, &str)] = &[
    ("nature", "ParameterNature"),
    ("visibility", "Visibility"),
    ("artifact_role", "ArtifactRole"),
    ("severity", "IssueSeverity"),
    ("sensitivity", "DataSensitivity"),
    ("protocol", "EndpointProtocol"),
];

/// Decodes a numeric enum property value given `(node_kind_id, prop_name, code)`.
pub fn decode_node_kind_prop(
    node_kind_id: i32,
    prop_name: &str,
    code: i64,
) -> Option<&'static str> {
    for &(k, enum_name) in node_kind_enum_props(node_kind_id) {
        if k == prop_name {
            return decode_ontology_enum(enum_name, code);
        }
    }
    None
}
