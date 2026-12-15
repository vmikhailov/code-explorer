//! Strict 5-layer ontology stratification for `NodeKind` and `RelationshipKind`.
//!
//! Each node kind belongs to a single canonical creator layer (`L1`..`L5`), enabling
//! monotonic pipeline execution without post-hoc layer trimming (`retain_layers_1_to_3`).

use serde::{Deserialize, Serialize};

use crate::{NodeKind, RelationshipKind};

/// Canonical 5-layer graph ontology stratum.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[repr(u8)]
pub enum OntologyLayer {
    /// Physical filesystem topology (`Workspace`, `FilesStructure`, `Folder`, `File`, `GitSettings`, `ScanIssue`).
    L1 = 1,
    /// Project boundaries & package dependencies (`ProjectsStructure`, `Project`, `Package`).
    L2 = 2,
    /// Syntactic AST symbols & metrics (`SyntaxStructure`, `ProjectSyntax`, `Type`, `Function`, `Member`, `Parameter`, `Scope`, `CallArgument`, `CallLiteral`).
    L3 = 3,
    /// Semantic runtime interfaces & resources (`SemanticStructure`, `Endpoint`, `EntryPoint`, `Database`, `Table`, `Query`, `Topic`, `Cache`, `CloudService`, ...).
    L4 = 4,
    /// Cross-project, derived, logical & global late-bound elements (`LogicalStructure`, `Domain`, `BoundedContext`, `DbSchema`, `Transaction`, `Policy`, `Job`, `Message`).
    L5 = 5,
}

impl OntologyLayer {
    /// Converts a CLI `--max-layer` numeric value (`1..=5`, clamped) to [`OntologyLayer`].
    #[inline]
    pub const fn from_u8(raw: u8) -> Self {
        match raw {
            0 | 1 => Self::L1,
            2 => Self::L2,
            3 => Self::L3,
            4 => Self::L4,
            _ => Self::L5,
        }
    }

    #[inline]
    pub const fn as_u8(self) -> u8 {
        self as u8
    }

    /// Canonical YAML grouping key for compact taxonomy output.
    #[inline]
    pub const fn taxonomy_key(self) -> &'static str {
        match self {
            Self::L1 => "L1_physical",
            Self::L2 => "L2_boundaries",
            Self::L3 => "L3_syntactic",
            Self::L4 => "L4_semantic",
            Self::L5 => "L5_logical",
        }
    }
}

impl NodeKind {
    /// Number of dense array slots needed to index any `NodeKind` discriminant (`0..=60`).
    pub const SLOT_COUNT: usize = 61;

    /// Returns the dense array slot index (`self as usize`, always `< Self::SLOT_COUNT`).
    #[inline]
    pub const fn slot_index(self) -> usize {
        self as usize
    }

    /// Returns the canonical creator layer for this `NodeKind`.
    #[inline]
    pub const fn layer(self) -> OntologyLayer {
        match self {
            Self::Unspecified
            | Self::Workspace
            | Self::FilesStructure
            | Self::Folder
            | Self::File
            | Self::GitSettings
            | Self::ScanIssue => OntologyLayer::L1,

            Self::ProjectsStructure
            | Self::Project
            | Self::Package
            | Self::Service
            | Self::App
            | Self::Worker
            | Self::CliTool
            | Self::Library
            | Self::SharedLibrary
            | Self::TestSuite
            | Self::Module
            | Self::Workload => OntologyLayer::L2,

            Self::SyntaxStructure
            | Self::ProjectSyntax
            | Self::Type
            | Self::Function
            | Self::Test
            | Self::Procedure
            | Self::Member
            | Self::Parameter
            | Self::Scope
            | Self::CallArgument
            | Self::CallLiteral => OntologyLayer::L3,

            Self::SemanticStructure
            | Self::ProjectSemantic
            | Self::Endpoint
            | Self::EntryPoint
            | Self::Ingress
            | Self::ExternalService
            | Self::ApiInUse
            | Self::Database
            | Self::Table
            | Self::DataSet
            | Self::Query
            | Self::Topic
            | Self::Cache
            | Self::Cloud
            | Self::CloudService
            | Self::CloudResource
            | Self::Container
            | Self::Pipeline
            | Self::Document
            | Self::Counter
            | Self::ContractDeclaration
            | Self::Telemetry => OntologyLayer::L4,

            Self::LogicalStructure
            | Self::Domain
            | Self::BoundedContext
            | Self::DbSchema
            | Self::Message
            | Self::Transaction
            | Self::Policy
            | Self::Job => OntologyLayer::L5,
        }
    }
}

impl RelationshipKind {
    /// Returns the earliest canonical layer permitted to emit this relationship kind.
    #[inline]
    pub const fn min_layer(self) -> OntologyLayer {
        match self {
            Self::Unspecified | Self::Contains | Self::UsesGit => OntologyLayer::L1,
            Self::DependsOn | Self::Library | Self::LocatedIn => OntologyLayer::L2,
            Self::HasMember
            | Self::HasMethod
            | Self::HasVariable
            | Self::HasParameter
            | Self::DeclaresType
            | Self::Defines
            | Self::Declares
            | Self::DeclaredIn
            | Self::BelongsTo
            | Self::PassesLiteral
            | Self::PassesArgument
            | Self::AnnotatedWith
            | Self::OfType
            | Self::Owns
            | Self::Tests
            | Self::Renders => OntologyLayer::L3,
            Self::Exposes
            | Self::ExposesEndpoint
            | Self::ExposedBy
            | Self::HasEntrypoint
            | Self::Triggers
            | Self::UsesDb
            | Self::QueriesDb
            | Self::QueriedBy
            | Self::ReadsFrom
            | Self::WritesTo
            | Self::AccessesTable
            | Self::AccessedBy
            | Self::PersistedIn
            | Self::Produces
            | Self::Consumes
            | Self::Publishes
            | Self::PublishesTo
            | Self::PublishedBy
            | Self::Subscribes
            | Self::SubscribesTo
            | Self::SubscribedBy
            | Self::UsesCloud
            | Self::UsesApi
            | Self::Configures
            | Self::Deploys
            | Self::DeployedBy
            | Self::Documents
            | Self::EmitsTelemetry => OntologyLayer::L4,
            Self::Calls
            | Self::CalledBy
            | Self::TransitivelyCalls
            | Self::Instantiates
            | Self::UsesType
            | Self::PotentialType
            | Self::Implements
            | Self::ImplementedBy
            | Self::Inherits
            | Self::InheritsFrom
            | Self::Uses
            | Self::References
            | Self::ServiceCall
            | Self::CallsEndpoint
            | Self::IntegratesWith
            | Self::AttributedTo
            | Self::TransformsTo
            | Self::FlowsTo
            | Self::TargetedBy
            | Self::HostedIn
            | Self::Handles
            | Self::HandlesQuery
            | Self::HandlesCommand
            | Self::HandlesEvent
            | Self::ReadsCache
            | Self::WritesCache
            | Self::InvalidatesCache
            | Self::Wraps
            | Self::ExecutesInTx
            | Self::GuardedBy
            | Self::EnforcedBy
            | Self::BelongsToDomain
            | Self::ExposesDomain
            | Self::SubdomainOf
            | Self::Related
            | Self::ImplementsContract
            | Self::UsesContract => OntologyLayer::L5,
        }
    }
}
