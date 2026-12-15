use std::fmt;
use std::str::FromStr;

use serde::{de, Deserialize, Deserializer, Serialize, Serializer};

use crate::OntologyError;

/// Graph relationship kinds matching `CodeExplorer.Cypher.Common.RelationshipKind` (graph.db v7).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Default)]
#[repr(u8)]
pub enum RelationshipKind {
    #[default]
    Unspecified = 0,
    Calls = 1,
    DependsOn = 2,
    ServiceCall = 3,
    UsesDb = 4,
    Produces = 5,
    Consumes = 6,
    CallsEndpoint = 7,
    Contains = 8,
    Implements = 9,
    WritesTo = 10,
    ReadsFrom = 11,
    Exposes = 12,
    AttributedTo = 13,
    Configures = 14,
    // 15 intentionally unused in C# ontology
    PublishesTo = 16,
    SubscribedBy = 17,
    ImplementedBy = 18,
    ExposedBy = 19,
    HasMember = 20,
    HasMethod = 21,
    HasVariable = 22,
    HasEntrypoint = 23,
    DeclaresType = 24,
    UsesType = 25,
    OfType = 26,
    QueriedBy = 27,
    PersistedIn = 28,
    TransformsTo = 29,
    LocatedIn = 30,
    UsesCloud = 31,
    UsesGit = 32,
    Triggers = 33,
    Tests = 34,
    UsesApi = 35,
    TransitivelyCalls = 36,
    Defines = 37,
    Declares = 38,
    PassesLiteral = 39,
    Instantiates = 40,
    IntegratesWith = 41,
    DeclaredIn = 42,
    QueriesDb = 43,
    SubscribesTo = 44,
    AccessedBy = 45,
    CalledBy = 46,
    PublishedBy = 47,
    BelongsTo = 48,
    Deploys = 49,
    DeployedBy = 50,
    BelongsToDomain = 51,
    ExposesDomain = 52,
    SubdomainOf = 53,
    Handles = 54,
    InheritsFrom = 55,
    PotentialType = 56,
    ExposesEndpoint = 57,
    Inherits = 58,
    AnnotatedWith = 59,
    Uses = 60,
    Publishes = 61,
    Subscribes = 62,
    Library = 63,
    AccessesTable = 64,
    Related = 65,
    HasParameter = 66,
    PassesArgument = 67,
    FlowsTo = 68,
    TargetedBy = 69,
    HostedIn = 70,
    References = 71,
    HandlesQuery = 72,
    HandlesCommand = 73,
    HandlesEvent = 74,
    ReadsCache = 75,
    WritesCache = 76,
    InvalidatesCache = 77,
    Wraps = 78,
    ExecutesInTx = 79,
    GuardedBy = 80,
    EnforcedBy = 81,
    Owns = 82,
    Documents = 83,
    Renders = 84,
    ImplementsContract = 85,
    UsesContract = 86,
    EmitsTelemetry = 87,
}

impl RelationshipKind {
    /// All defined `RelationshipKind` variants (excluding `Unspecified`).
    pub const ALL: &'static [RelationshipKind] = &[
        RelationshipKind::Calls,
        RelationshipKind::DependsOn,
        RelationshipKind::ServiceCall,
        RelationshipKind::UsesDb,
        RelationshipKind::Produces,
        RelationshipKind::Consumes,
        RelationshipKind::CallsEndpoint,
        RelationshipKind::Contains,
        RelationshipKind::Implements,
        RelationshipKind::WritesTo,
        RelationshipKind::ReadsFrom,
        RelationshipKind::Exposes,
        RelationshipKind::AttributedTo,
        RelationshipKind::Configures,
        RelationshipKind::PublishesTo,
        RelationshipKind::SubscribedBy,
        RelationshipKind::ImplementedBy,
        RelationshipKind::ExposedBy,
        RelationshipKind::HasMember,
        RelationshipKind::HasMethod,
        RelationshipKind::HasVariable,
        RelationshipKind::HasEntrypoint,
        RelationshipKind::DeclaresType,
        RelationshipKind::UsesType,
        RelationshipKind::OfType,
        RelationshipKind::QueriedBy,
        RelationshipKind::PersistedIn,
        RelationshipKind::TransformsTo,
        RelationshipKind::LocatedIn,
        RelationshipKind::UsesCloud,
        RelationshipKind::UsesGit,
        RelationshipKind::Triggers,
        RelationshipKind::Tests,
        RelationshipKind::UsesApi,
        RelationshipKind::TransitivelyCalls,
        RelationshipKind::Defines,
        RelationshipKind::Declares,
        RelationshipKind::PassesLiteral,
        RelationshipKind::Instantiates,
        RelationshipKind::IntegratesWith,
        RelationshipKind::DeclaredIn,
        RelationshipKind::QueriesDb,
        RelationshipKind::SubscribesTo,
        RelationshipKind::AccessedBy,
        RelationshipKind::CalledBy,
        RelationshipKind::PublishedBy,
        RelationshipKind::BelongsTo,
        RelationshipKind::Deploys,
        RelationshipKind::DeployedBy,
        RelationshipKind::BelongsToDomain,
        RelationshipKind::ExposesDomain,
        RelationshipKind::SubdomainOf,
        RelationshipKind::Handles,
        RelationshipKind::InheritsFrom,
        RelationshipKind::PotentialType,
        RelationshipKind::ExposesEndpoint,
        RelationshipKind::Inherits,
        RelationshipKind::AnnotatedWith,
        RelationshipKind::Uses,
        RelationshipKind::Publishes,
        RelationshipKind::Subscribes,
        RelationshipKind::Library,
        RelationshipKind::AccessesTable,
        RelationshipKind::Related,
        RelationshipKind::HasParameter,
        RelationshipKind::PassesArgument,
        RelationshipKind::FlowsTo,
        RelationshipKind::TargetedBy,
        RelationshipKind::HostedIn,
        RelationshipKind::References,
        RelationshipKind::HandlesQuery,
        RelationshipKind::HandlesCommand,
        RelationshipKind::HandlesEvent,
        RelationshipKind::ReadsCache,
        RelationshipKind::WritesCache,
        RelationshipKind::InvalidatesCache,
        RelationshipKind::Wraps,
        RelationshipKind::ExecutesInTx,
        RelationshipKind::GuardedBy,
        RelationshipKind::EnforcedBy,
        RelationshipKind::Owns,
        RelationshipKind::Documents,
        RelationshipKind::Renders,
        RelationshipKind::ImplementsContract,
        RelationshipKind::UsesContract,
        RelationshipKind::EmitsTelemetry,
    ];

    /// Integer ID stored in `edges.kind` in `graph.db` v7.
    #[inline]
    pub const fn id(self) -> i32 {
        self as i32
    }

    /// Decodes an integer ID from `edges.kind` into a `RelationshipKind`.
    #[inline]
    pub const fn from_id(id: i32) -> Option<Self> {
        match id {
            0 => Some(Self::Unspecified),
            1 => Some(Self::Calls),
            2 => Some(Self::DependsOn),
            3 => Some(Self::ServiceCall),
            4 => Some(Self::UsesDb),
            5 => Some(Self::Produces),
            6 => Some(Self::Consumes),
            7 => Some(Self::CallsEndpoint),
            8 => Some(Self::Contains),
            9 => Some(Self::Implements),
            10 => Some(Self::WritesTo),
            11 => Some(Self::ReadsFrom),
            12 => Some(Self::Exposes),
            13 => Some(Self::AttributedTo),
            14 => Some(Self::Configures),
            16 => Some(Self::PublishesTo),
            17 => Some(Self::SubscribedBy),
            18 => Some(Self::ImplementedBy),
            19 => Some(Self::ExposedBy),
            20 => Some(Self::HasMember),
            21 => Some(Self::HasMethod),
            22 => Some(Self::HasVariable),
            23 => Some(Self::HasEntrypoint),
            24 => Some(Self::DeclaresType),
            25 => Some(Self::UsesType),
            26 => Some(Self::OfType),
            27 => Some(Self::QueriedBy),
            28 => Some(Self::PersistedIn),
            29 => Some(Self::TransformsTo),
            30 => Some(Self::LocatedIn),
            31 => Some(Self::UsesCloud),
            32 => Some(Self::UsesGit),
            33 => Some(Self::Triggers),
            34 => Some(Self::Tests),
            35 => Some(Self::UsesApi),
            36 => Some(Self::TransitivelyCalls),
            37 => Some(Self::Defines),
            38 => Some(Self::Declares),
            39 => Some(Self::PassesLiteral),
            40 => Some(Self::Instantiates),
            41 => Some(Self::IntegratesWith),
            42 => Some(Self::DeclaredIn),
            43 => Some(Self::QueriesDb),
            44 => Some(Self::SubscribesTo),
            45 => Some(Self::AccessedBy),
            46 => Some(Self::CalledBy),
            47 => Some(Self::PublishedBy),
            48 => Some(Self::BelongsTo),
            49 => Some(Self::Deploys),
            50 => Some(Self::DeployedBy),
            51 => Some(Self::BelongsToDomain),
            52 => Some(Self::ExposesDomain),
            53 => Some(Self::SubdomainOf),
            54 => Some(Self::Handles),
            55 => Some(Self::InheritsFrom),
            56 => Some(Self::PotentialType),
            57 => Some(Self::ExposesEndpoint),
            58 => Some(Self::Inherits),
            59 => Some(Self::AnnotatedWith),
            60 => Some(Self::Uses),
            61 => Some(Self::Publishes),
            62 => Some(Self::Subscribes),
            63 => Some(Self::Library),
            64 => Some(Self::AccessesTable),
            65 => Some(Self::Related),
            66 => Some(Self::HasParameter),
            67 => Some(Self::PassesArgument),
            68 => Some(Self::FlowsTo),
            69 => Some(Self::TargetedBy),
            70 => Some(Self::HostedIn),
            71 => Some(Self::References),
            72 => Some(Self::HandlesQuery),
            73 => Some(Self::HandlesCommand),
            74 => Some(Self::HandlesEvent),
            75 => Some(Self::ReadsCache),
            76 => Some(Self::WritesCache),
            77 => Some(Self::InvalidatesCache),
            78 => Some(Self::Wraps),
            79 => Some(Self::ExecutesInTx),
            80 => Some(Self::GuardedBy),
            81 => Some(Self::EnforcedBy),
            82 => Some(Self::Owns),
            83 => Some(Self::Documents),
            84 => Some(Self::Renders),
            85 => Some(Self::ImplementsContract),
            86 => Some(Self::UsesContract),
            87 => Some(Self::EmitsTelemetry),
            _ => None,
        }
    }

    /// Canonical Cypher relationship type (`UPPER_SNAKE_CASE`) for this `RelationshipKind`.
    #[inline]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Unspecified => "UNSPECIFIED",
            Self::Calls => "CALLS",
            Self::DependsOn => "DEPENDS_ON",
            Self::ServiceCall => "SERVICE_CALL",
            Self::UsesDb => "USES_DB",
            Self::Produces => "PRODUCES",
            Self::Consumes => "CONSUMES",
            Self::CallsEndpoint => "CALLS_ENDPOINT",
            Self::Contains => "CONTAINS",
            Self::Implements => "IMPLEMENTS",
            Self::WritesTo => "WRITES_TO",
            Self::ReadsFrom => "READS_FROM",
            Self::Exposes => "EXPOSES",
            Self::AttributedTo => "ATTRIBUTED_TO",
            Self::Configures => "CONFIGURES",
            Self::PublishesTo => "PUBLISHES_TO",
            Self::SubscribedBy => "SUBSCRIBED_BY",
            Self::ImplementedBy => "IMPLEMENTED_BY",
            Self::ExposedBy => "EXPOSED_BY",
            Self::HasMember => "HAS_MEMBER",
            Self::HasMethod => "HAS_METHOD",
            Self::HasVariable => "HAS_VARIABLE",
            Self::HasEntrypoint => "HAS_ENTRYPOINT",
            Self::DeclaresType => "DECLARES_TYPE",
            Self::UsesType => "USES_TYPE",
            Self::OfType => "OF_TYPE",
            Self::QueriedBy => "QUERIED_BY",
            Self::PersistedIn => "PERSISTED_IN",
            Self::TransformsTo => "TRANSFORMS_TO",
            Self::LocatedIn => "LOCATED_IN",
            Self::UsesCloud => "USES_CLOUD",
            Self::UsesGit => "USES_GIT",
            Self::Triggers => "TRIGGERS",
            Self::Tests => "TESTS",
            Self::UsesApi => "USES_API",
            Self::TransitivelyCalls => "TRANSITIVELY_CALLS",
            Self::Defines => "DEFINES",
            Self::Declares => "DECLARES",
            Self::PassesLiteral => "PASSES_LITERAL",
            Self::Instantiates => "INSTANTIATES",
            Self::IntegratesWith => "INTEGRATES_WITH",
            Self::DeclaredIn => "DECLARED_IN",
            Self::QueriesDb => "QUERIES_DB",
            Self::SubscribesTo => "SUBSCRIBES_TO",
            Self::AccessedBy => "ACCESSED_BY",
            Self::CalledBy => "CALLED_BY",
            Self::PublishedBy => "PUBLISHED_BY",
            Self::BelongsTo => "BELONGS_TO",
            Self::Deploys => "DEPLOYS",
            Self::DeployedBy => "DEPLOYED_BY",
            Self::BelongsToDomain => "BELONGS_TO_DOMAIN",
            Self::ExposesDomain => "EXPOSES_DOMAIN",
            Self::SubdomainOf => "SUBDOMAIN_OF",
            Self::Handles => "HANDLES",
            Self::InheritsFrom => "INHERITS_FROM",
            Self::PotentialType => "POTENTIAL_TYPE",
            Self::ExposesEndpoint => "EXPOSES_ENDPOINT",
            Self::Inherits => "INHERITS",
            Self::AnnotatedWith => "ANNOTATED_WITH",
            Self::Uses => "USES",
            Self::Publishes => "PUBLISHES",
            Self::Subscribes => "SUBSCRIBES",
            Self::Library => "LIBRARY",
            Self::AccessesTable => "ACCESSES_TABLE",
            Self::Related => "RELATED",
            Self::HasParameter => "HAS_PARAMETER",
            Self::PassesArgument => "PASSES_ARGUMENT",
            Self::FlowsTo => "FLOWS_TO",
            Self::TargetedBy => "TARGETED_BY",
            Self::HostedIn => "HOSTED_IN",
            Self::References => "REFERENCES",
            Self::HandlesQuery => "HANDLES_QUERY",
            Self::HandlesCommand => "HANDLES_COMMAND",
            Self::HandlesEvent => "HANDLES_EVENT",
            Self::ReadsCache => "READS_CACHE",
            Self::WritesCache => "WRITES_CACHE",
            Self::InvalidatesCache => "INVALIDATES_CACHE",
            Self::Wraps => "WRAPS",
            Self::ExecutesInTx => "EXECUTES_IN_TX",
            Self::GuardedBy => "GUARDED_BY",
            Self::EnforcedBy => "ENFORCED_BY",
            Self::Owns => "OWNS",
            Self::Documents => "DOCUMENTS",
            Self::Renders => "RENDERS",
            Self::ImplementsContract => "IMPLEMENTS_CONTRACT",
            Self::UsesContract => "USES_CONTRACT",
            Self::EmitsTelemetry => "EMITS_TELEMETRY",
        }
    }

    /// Case-insensitive lookup by `UPPER_SNAKE_CASE`, `PascalCase`, underscore-stripped form,
    /// or C# ontology alias. Zero heap allocations.
    ///
    /// Note: matching `OntologyEnumMaps` in C#, `"INHERITS"` / `"inherits"` resolves to
    /// `RelationshipKind::InheritsFrom` (id 55), while `from_id(58)` decodes to `RelationshipKind::Inherits`.
    #[inline]
    pub fn from_label(raw: &str) -> Option<Self> {
        let trimmed = raw.trim();
        let bytes = trimmed.as_bytes();
        if bytes.is_empty() || bytes.len() > 32 {
            return None;
        }
        // Normalize ASCII lowercase and strip '_' in a single zero-alloc stack pass.
        let mut buf = [0u8; 32];
        let mut len = 0usize;
        for &b in bytes {
            if b != b'_' {
                buf[len] = b.to_ascii_lowercase();
                len += 1;
            }
        }
        match &buf[..len] {
            b"unspecified" => Some(Self::Unspecified),
            b"calls" | b"asynccall" => Some(Self::Calls),
            b"dependson" => Some(Self::DependsOn),
            b"servicecall" | b"callsservice" => Some(Self::ServiceCall),
            b"usesdb" | b"usesdatabase" => Some(Self::UsesDb),
            b"produces" => Some(Self::Produces),
            b"consumes" => Some(Self::Consumes),
            b"callsendpoint" => Some(Self::CallsEndpoint),
            b"contains" => Some(Self::Contains),
            b"implements" => Some(Self::Implements),
            b"writesto" => Some(Self::WritesTo),
            b"readsfrom" => Some(Self::ReadsFrom),
            b"exposes" => Some(Self::Exposes),
            b"attributedto" => Some(Self::AttributedTo),
            b"configures" => Some(Self::Configures),
            b"publishesto" => Some(Self::PublishesTo),
            b"subscribedby" => Some(Self::SubscribedBy),
            b"implementedby" => Some(Self::ImplementedBy),
            b"exposedby" => Some(Self::ExposedBy),
            b"hasmember" | b"hasproperty" | b"hasfield" => Some(Self::HasMember),
            b"hasmethod" => Some(Self::HasMethod),
            b"hasvariable" => Some(Self::HasVariable),
            b"hasentrypoint" => Some(Self::HasEntrypoint),
            b"declarestype" => Some(Self::DeclaresType),
            b"usestype" => Some(Self::UsesType),
            b"oftype" => Some(Self::OfType),
            b"queriedby" => Some(Self::QueriedBy),
            b"persistedin" => Some(Self::PersistedIn),
            b"transformsto" => Some(Self::TransformsTo),
            b"locatedin" => Some(Self::LocatedIn),
            b"usescloud" => Some(Self::UsesCloud),
            b"usesgit" => Some(Self::UsesGit),
            b"triggers" => Some(Self::Triggers),
            b"tests" => Some(Self::Tests),
            b"usesapi" => Some(Self::UsesApi),
            b"transitivelycalls" => Some(Self::TransitivelyCalls),
            b"defines" => Some(Self::Defines),
            b"declares" => Some(Self::Declares),
            b"passesliteral" => Some(Self::PassesLiteral),
            b"instantiates" => Some(Self::Instantiates),
            b"integrateswith" => Some(Self::IntegratesWith),
            b"declaredin" => Some(Self::DeclaredIn),
            b"queriesdb" => Some(Self::QueriesDb),
            b"subscribesto" => Some(Self::SubscribesTo),
            b"accessedby" => Some(Self::AccessedBy),
            b"calledby" => Some(Self::CalledBy),
            b"publishedby" => Some(Self::PublishedBy),
            b"belongsto" => Some(Self::BelongsTo),
            b"deploys" => Some(Self::Deploys),
            b"deployedby" => Some(Self::DeployedBy),
            b"belongstodomain" => Some(Self::BelongsToDomain),
            b"exposesdomain" => Some(Self::ExposesDomain),
            b"subdomainof" => Some(Self::SubdomainOf),
            b"handles" => Some(Self::Handles),
            b"inheritsfrom" | b"extends" | b"inherits" => Some(Self::InheritsFrom),
            b"potentialtype" => Some(Self::PotentialType),
            b"exposesendpoint" => Some(Self::ExposesEndpoint),
            b"annotatedwith" => Some(Self::AnnotatedWith),
            b"uses" => Some(Self::Uses),
            b"publishes" => Some(Self::Publishes),
            b"subscribes" => Some(Self::Subscribes),
            b"library" => Some(Self::Library),
            b"accessestable" => Some(Self::AccessesTable),
            b"related" => Some(Self::Related),
            b"hasparameter" => Some(Self::HasParameter),
            b"passesargument" => Some(Self::PassesArgument),
            b"flowsto" => Some(Self::FlowsTo),
            b"targetedby" => Some(Self::TargetedBy),
            b"hostedin" => Some(Self::HostedIn),
            b"references" => Some(Self::References),
            b"handlesquery" => Some(Self::HandlesQuery),
            b"handlescommand" => Some(Self::HandlesCommand),
            b"handlesevent" => Some(Self::HandlesEvent),
            b"readscache" => Some(Self::ReadsCache),
            b"writescache" => Some(Self::WritesCache),
            b"invalidatescache" => Some(Self::InvalidatesCache),
            b"wraps" => Some(Self::Wraps),
            b"executesintx" => Some(Self::ExecutesInTx),
            b"guardedby" => Some(Self::GuardedBy),
            b"enforcedby" => Some(Self::EnforcedBy),
            b"owns" => Some(Self::Owns),
            b"documents" | b"mentions" => Some(Self::Documents),
            b"renders" => Some(Self::Renders),
            b"implementscontract" => Some(Self::ImplementsContract),
            b"usescontract" => Some(Self::UsesContract),
            b"emitstelemetry" => Some(Self::EmitsTelemetry),
            _ => None,
        }
    }
}

impl fmt::Display for RelationshipKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.label())
    }
}

impl FromStr for RelationshipKind {
    type Err = OntologyError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Self::from_label(s).ok_or_else(|| OntologyError::UnknownRelationshipKind(s.to_owned()))
    }
}

impl TryFrom<i32> for RelationshipKind {
    type Error = OntologyError;

    fn try_from(value: i32) -> Result<Self, Self::Error> {
        Self::from_id(value).ok_or_else(|| OntologyError::UnknownRelationshipKind(value.to_string()))
    }
}

impl From<RelationshipKind> for i32 {
    #[inline]
    fn from(kind: RelationshipKind) -> Self {
        kind.id()
    }
}

impl Serialize for RelationshipKind {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.label())
    }
}

impl<'de> Deserialize<'de> for RelationshipKind {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct RelKindVisitor;

        impl<'de> de::Visitor<'de> for RelKindVisitor {
            type Value = RelationshipKind;

            fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
                formatter.write_str("a RelationshipKind label string or integer ID")
            }

            fn visit_str<E: de::Error>(self, v: &str) -> Result<Self::Value, E> {
                RelationshipKind::from_label(v)
                    .ok_or_else(|| E::custom(format_args!("unknown RelationshipKind: {v}")))
            }

            fn visit_i64<E: de::Error>(self, v: i64) -> Result<Self::Value, E> {
                i32::try_from(v)
                    .ok()
                    .and_then(RelationshipKind::from_id)
                    .ok_or_else(|| E::custom(format_args!("unknown RelationshipKind id: {v}")))
            }

            fn visit_u64<E: de::Error>(self, v: u64) -> Result<Self::Value, E> {
                i32::try_from(v)
                    .ok()
                    .and_then(RelationshipKind::from_id)
                    .ok_or_else(|| E::custom(format_args!("unknown RelationshipKind id: {v}")))
            }
        }

        deserializer.deserialize_any(RelKindVisitor)
    }
}
