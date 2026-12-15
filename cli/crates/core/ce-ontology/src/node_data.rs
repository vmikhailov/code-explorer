//! Strongly-typed, uniform canonical graph node payloads (`NodeData`) for `ce-indexing`.
//!
//! Replaces stringly-typed `Vec<(String, serde_json::Value)>` bags and eliminates post-hoc
//! schema scrubbing (`finalize_persisted_node_schema`). Every property name is canonical
//! across all languages with zero `ce1` quirks or language-specific exceptions.

use serde::{Deserialize, Serialize, Serializer};

use crate::{
    BrokerKind, CacheEngineKind, CallLiteralRole, CqrsMessageRole, DataSensitivity,
    DatabaseCategoryKind, DatabaseEngineKind, EndpointVerb, NodeKind, OntologyLayer,
    ParameterNature, ProjectLayer,
};

/// Canonical node record used across `FileSnapshot`, `WorkGraph`, and persistence.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GraphNode {
    /// Deterministic canonical string ID persisted in `nodes.id`.
    pub id: String,
    /// Display name persisted in `nodes.name`.
    pub name: String,
    /// Workspace-relative path (files, folders, projects, symbols).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    /// Declaring source file path (Layer 3/4 symbols).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file_path: Option<String>,
    /// Strongly-typed per-kind node properties.
    pub data: NodeData,
}

impl GraphNode {
    #[inline]
    pub fn new(id: impl Into<String>, name: impl Into<String>, data: NodeData) -> Self {
        Self {
            id: id.into(),
            name: name.into(),
            path: None,
            file_path: None,
            data,
        }
    }

    #[inline]
    pub fn with_path(mut self, path: impl Into<String>) -> Self {
        self.path = Some(path.into());
        self
    }

    #[inline]
    pub fn with_file_path(mut self, file_path: impl Into<String>) -> Self {
        self.file_path = Some(file_path.into());
        self
    }

    #[inline]
    pub const fn kind(&self) -> NodeKind {
        self.data.kind()
    }

    #[inline]
    pub const fn layer(&self) -> OntologyLayer {
        self.data.kind().layer()
    }
}

/// Canonical visibility level across languages.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Visibility {
    Public,
    Internal,
    Protected,
    Private,
    #[default]
    Unknown,
}

impl Visibility {
    #[inline]
    pub const fn is_unknown(&self) -> bool {
        matches!(self, Self::Unknown)
    }

    #[inline]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Public => "public",
            Self::Internal => "internal",
            Self::Protected => "protected",
            Self::Private => "private",
            Self::Unknown => "unknown",
        }
    }
}

/// High-level physical file classification (`File.artifact_role`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ArtifactRole {
    #[default]
    Source,
    Test,
    Manifest,
    Config,
    Infra,
    Contract,
    Documentation,
    Asset,
}

/// Diagnostic severity for `ScanIssue` nodes.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum IssueSeverity {
    #[default]
    Warning,
    Error,
    Info,
}

/// Canonical `Type` declaration kind (`Type.kind`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TypeKind {
    #[default]
    Class,
    Interface,
    Struct,
    Record,
    Enum,
    Trait,
    Union,
    TypeAlias,
    Module,
    Component,
    View,
    Delegate,
    Annotation,
    Other,
}

/// Canonical `Function` declaration kind (`Function.kind`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FunctionKind {
    #[default]
    Function,
    Method,
    Constructor,
    Destructor,
    PropertyAccessor,
    Operator,
    LocalFunction,
    Lambda,
    ModuleInit,
    Macro,
    Procedure,
}

/// Canonical `Member` declaration kind (`Member.kind`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MemberKind {
    #[default]
    Field,
    Property,
    Event,
    Constant,
    EnumMember,
    Variable,
    Indexer,
}

/// Canonical `Scope` kind (`Scope.kind`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ScopeKind {
    #[default]
    Block,
    Loop,
    Conditional,
    Switch,
    Try,
    Catch,
    Finally,
    Lambda,
    Using,
    Lock,
    Unsafe,
}

/// Canonical `CallLiteral` kind (`CallLiteral.kind`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LiteralKind {
    #[default]
    String,
    Number,
    Boolean,
    Null,
    Char,
    Regex,
    Interpolated,
}

/// Canonical `Endpoint` transport protocol (`Endpoint.protocol`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum EndpointProtocol {
    #[default]
    #[serde(rename = "REST", alias = "rest", alias = "Rest")]
    Rest,
    #[serde(rename = "GRPC", alias = "gRPC", alias = "grpc")]
    Grpc,
    #[serde(rename = "GRAPHQL", alias = "GraphQL", alias = "graphql")]
    GraphQl,
    #[serde(
        rename = "WEBSOCKET",
        alias = "WS",
        alias = "ws",
        alias = "websocket",
        alias = "wss",
        alias = "WSS",
        alias = "SignalR",
        alias = "signalr"
    )]
    WebSocket,
    #[serde(rename = "RPC", alias = "rpc")]
    Rpc,
    #[serde(rename = "DUBBO", alias = "dubbo", alias = "Dubbo")]
    Dubbo,
    #[serde(rename = "TRI", alias = "tri", alias = "Tri", alias = "triple")]
    Tri,
    #[serde(
        rename = "DEEPLINK",
        alias = "DeepLink",
        alias = "deeplink",
        alias = "deep_link"
    )]
    DeepLink,
    #[serde(rename = "MESSAGE", alias = "MSG", alias = "message", alias = "msg")]
    Message,
    #[serde(rename = "CLI", alias = "cli")]
    Cli,
}

impl EndpointProtocol {
    #[inline]
    pub const fn is_rest(self) -> bool {
        matches!(self, Self::Rest)
    }

    #[inline]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Rest => "REST",
            Self::Grpc => "GRPC",
            Self::GraphQl => "GRAPHQL",
            Self::WebSocket => "WEBSOCKET",
            Self::Rpc => "RPC",
            Self::Dubbo => "DUBBO",
            Self::Tri => "TRI",
            Self::DeepLink => "DEEPLINK",
            Self::Message => "MESSAGE",
            Self::Cli => "CLI",
        }
    }

    pub fn from_label(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "grpc" => Self::Grpc,
            "graphql" => Self::GraphQl,
            "ws" | "wss" | "websocket" | "signalr" => Self::WebSocket,
            "rpc" => Self::Rpc,
            "dubbo" => Self::Dubbo,
            "tri" | "triple" => Self::Tri,
            "deeplink" | "deep_link" => Self::DeepLink,
            "message" | "msg" => Self::Message,
            "cli" => Self::Cli,
            _ => Self::Rest,
        }
    }
}

/// Discriminated union of strongly-typed properties for every concrete `NodeKind`.
///
/// `NodeKind` is derived directly via [`NodeData::kind`] so the kind tag and payload
/// can never diverge.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum NodeData {
    // --- Layer 1: Physical Topology ---
    Workspace(WorkspaceProps),
    FilesStructure,
    ProjectsStructure,
    SyntaxStructure,
    SemanticStructure,
    LogicalStructure,
    Folder(FolderProps),
    File(FileProps),
    GitSettings(GitSettingsProps),
    ScanIssue(ScanIssueProps),

    // --- Layer 2: Project Boundaries ---
    Project(ProjectProps),
    /// Concrete workload/module role node (`Service`, `App`, `Worker`, `CliTool`, `Library`, `SharedLibrary`, `TestSuite`, `Module`, `Workload`).
    ProjectRole {
        role_kind: NodeKind,
        props: ProjectProps,
    },
    Package(PackageProps),

    // --- Layer 3: Syntactic AST ---
    ProjectSyntax(ProjectSyntaxProps),
    Type(TypeProps),
    Function(FunctionProps),
    Test(FunctionProps),
    Procedure(FunctionProps),
    Member(MemberProps),
    Parameter(ParameterProps),
    Scope(ScopeProps),
    CallLiteral(CallLiteralProps),
    CallArgument(CallArgumentProps),

    // --- Layer 4: Semantic Runtime ---
    ProjectSemantic(ProjectSyntaxProps),
    Endpoint(EndpointProps),
    EntryPoint(EntryPointProps),
    Ingress(EndpointProps),
    ExternalService(ExternalServiceProps),
    ApiInUse(ExternalServiceProps),
    Database(DatabaseProps),
    Table(TableProps),
    DataSet(TableProps),
    Query(QueryProps),
    Topic(TopicProps),
    Cloud(CloudProps),
    CloudService(CloudProps),
    CloudResource(CloudProps),
    Container(ContainerProps),
    Pipeline(PipelineProps),
    Document(DocumentProps),
    Counter(CounterProps),
    ContractDeclaration(ContractDeclarationProps),
    Telemetry(TelemetryProps),

    // --- Layer 5: Global / Logical / Operational ---
    DbSchema(DbSchemaProps),
    Message(MessageProps),
    Cache(CacheProps),
    Transaction(TransactionProps),
    Policy(PolicyProps),
    Job(JobProps),
    Domain(DomainProps),
    BoundedContext(DomainProps),
}

impl NodeData {
    /// Returns the exact [`NodeKind`] corresponding to this typed payload.
    #[inline]
    pub const fn kind(&self) -> NodeKind {
        match self {
            Self::Workspace(_) => NodeKind::Workspace,
            Self::FilesStructure => NodeKind::FilesStructure,
            Self::ProjectsStructure => NodeKind::ProjectsStructure,
            Self::SyntaxStructure => NodeKind::SyntaxStructure,
            Self::SemanticStructure => NodeKind::SemanticStructure,
            Self::LogicalStructure => NodeKind::LogicalStructure,
            Self::Folder(_) => NodeKind::Folder,
            Self::File(_) => NodeKind::File,
            Self::GitSettings(_) => NodeKind::GitSettings,
            Self::ScanIssue(_) => NodeKind::ScanIssue,
            Self::Project(_) => NodeKind::Project,
            Self::ProjectRole { role_kind, .. } => *role_kind,
            Self::Package(_) => NodeKind::Package,
            Self::ProjectSyntax(_) => NodeKind::ProjectSyntax,
            Self::ProjectSemantic(_) => NodeKind::ProjectSemantic,
            Self::Type(_) => NodeKind::Type,
            Self::Function(_) => NodeKind::Function,
            Self::Test(_) => NodeKind::Test,
            Self::Procedure(_) => NodeKind::Procedure,
            Self::Member(_) => NodeKind::Member,
            Self::Parameter(_) => NodeKind::Parameter,
            Self::Scope(_) => NodeKind::Scope,
            Self::CallLiteral(_) => NodeKind::CallLiteral,
            Self::CallArgument(_) => NodeKind::CallArgument,
            Self::Endpoint(_) => NodeKind::Endpoint,
            Self::EntryPoint(_) => NodeKind::EntryPoint,
            Self::Ingress(_) => NodeKind::Ingress,
            Self::ExternalService(_) => NodeKind::ExternalService,
            Self::ApiInUse(_) => NodeKind::ApiInUse,
            Self::Database(_) => NodeKind::Database,
            Self::Table(_) => NodeKind::Table,
            Self::DataSet(_) => NodeKind::DataSet,
            Self::Query(_) => NodeKind::Query,
            Self::Topic(_) => NodeKind::Topic,
            Self::Cloud(_) => NodeKind::Cloud,
            Self::CloudService(_) => NodeKind::CloudService,
            Self::CloudResource(_) => NodeKind::CloudResource,
            Self::Container(_) => NodeKind::Container,
            Self::Pipeline(_) => NodeKind::Pipeline,
            Self::Document(_) => NodeKind::Document,
            Self::Counter(_) => NodeKind::Counter,
            Self::ContractDeclaration(_) => NodeKind::ContractDeclaration,
            Self::Telemetry(_) => NodeKind::Telemetry,
            Self::DbSchema(_) => NodeKind::DbSchema,
            Self::Message(_) => NodeKind::Message,
            Self::Cache(_) => NodeKind::Cache,
            Self::Transaction(_) => NodeKind::Transaction,
            Self::Policy(_) => NodeKind::Policy,
            Self::Job(_) => NodeKind::Job,
            Self::Domain(_) => NodeKind::Domain,
            Self::BoundedContext(_) => NodeKind::BoundedContext,
        }
    }

    /// Returns a serde view serializing the inner struct as a flat JSON object (`{ ... }`)
    /// suitable for SQLite `nodes.properties` JSONB storage.
    #[inline]
    pub const fn as_flat_properties(&self) -> FlatNodeProperties<'_> {
        FlatNodeProperties(self)
    }
}

/// Flat serde serializer wrapper emitting `{ field: value, ... }` without an enum tag.
pub struct FlatNodeProperties<'a>(&'a NodeData);

impl Serialize for FlatNodeProperties<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match self.0 {
            NodeData::Workspace(p) => p.serialize(serializer),
            NodeData::FilesStructure
            | NodeData::ProjectsStructure
            | NodeData::SyntaxStructure
            | NodeData::SemanticStructure
            | NodeData::LogicalStructure => EmptyObject {}.serialize(serializer),
            NodeData::Folder(p) => p.serialize(serializer),
            NodeData::File(p) => p.serialize(serializer),
            NodeData::GitSettings(p) => p.serialize(serializer),
            NodeData::ScanIssue(p) => p.serialize(serializer),
            NodeData::Project(p) | NodeData::ProjectRole { props: p, .. } => {
                p.serialize(serializer)
            }
            NodeData::Package(p) => p.serialize(serializer),
            NodeData::ProjectSyntax(p) | NodeData::ProjectSemantic(p) => p.serialize(serializer),
            NodeData::Type(p) => p.serialize(serializer),
            NodeData::Function(p) | NodeData::Test(p) | NodeData::Procedure(p) => {
                p.serialize(serializer)
            }
            NodeData::Member(p) => p.serialize(serializer),
            NodeData::Parameter(p) => p.serialize(serializer),
            NodeData::Scope(p) => p.serialize(serializer),
            NodeData::CallLiteral(p) => p.serialize(serializer),
            NodeData::CallArgument(p) => p.serialize(serializer),
            NodeData::Endpoint(p) | NodeData::Ingress(p) => p.serialize(serializer),
            NodeData::EntryPoint(p) => p.serialize(serializer),
            NodeData::ExternalService(p) | NodeData::ApiInUse(p) => p.serialize(serializer),
            NodeData::Database(p) => p.serialize(serializer),
            NodeData::Table(p) | NodeData::DataSet(p) => p.serialize(serializer),
            NodeData::Query(p) => p.serialize(serializer),
            NodeData::Topic(p) => p.serialize(serializer),
            NodeData::Cloud(p) | NodeData::CloudService(p) | NodeData::CloudResource(p) => {
                p.serialize(serializer)
            }
            NodeData::Container(p) => p.serialize(serializer),
            NodeData::Pipeline(p) => p.serialize(serializer),
            NodeData::Document(p) => p.serialize(serializer),
            NodeData::Counter(p) => p.serialize(serializer),
            NodeData::ContractDeclaration(p) => p.serialize(serializer),
            NodeData::Telemetry(p) => p.serialize(serializer),
            NodeData::DbSchema(p) => p.serialize(serializer),
            NodeData::Message(p) => p.serialize(serializer),
            NodeData::Cache(p) => p.serialize(serializer),
            NodeData::Transaction(p) => p.serialize(serializer),
            NodeData::Policy(p) => p.serialize(serializer),
            NodeData::Job(p) => p.serialize(serializer),
            NodeData::Domain(p) | NodeData::BoundedContext(p) => p.serialize(serializer),
        }
    }
}

#[derive(Serialize)]
struct EmptyObject {}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct WorkspaceProps {
    pub root_path: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repository_url: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct FolderProps {
    pub depth: u16,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct FileProps {
    pub full_path: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub language: Option<String>,
    pub artifact_role: ArtifactRole,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub extension: Option<String>,
    pub size_bytes: u64,
    pub loc: u32,
    #[serde(default, skip_serializing_if = "is_false")]
    pub is_test: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub is_generated: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub namespace: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub directive: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct GitSettingsProps {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub remote_url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub commit_sha: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ScanIssueProps {
    pub severity: IssueSeverity,
    pub code: String,
    pub message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub line: Option<u32>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ProjectProps {
    pub ecosystem: String,
    pub project_type: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub language: Option<String>,
    pub role: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub manifest_path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub package_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub package_version: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target_framework: Option<String>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub is_test: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub is_aggregator: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub layer: Option<ProjectLayer>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub primary_role: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub secondary_roles: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub all_roles: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub architectural_subsystem: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct PackageProps {
    pub ecosystem: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scope: Option<String>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub is_workspace_inherited: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ProjectSyntaxProps {
    pub project_name: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct TypeProps {
    pub kind: TypeKind,
    pub symbol: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub language: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub namespace: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_name: Option<String>,
    #[serde(default, skip_serializing_if = "Visibility::is_unknown")]
    pub visibility: Visibility,
    #[serde(default, skip_serializing_if = "is_false")]
    pub is_exported: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub is_abstract: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub is_static: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub is_partial: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub is_sealed: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub is_test: bool,
    pub start_line: u32,
    pub end_line: u32,
    pub start_col: u32,
    pub end_col: u32,
    pub loc: u32,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub attributes: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub implements: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FunctionProps {
    pub kind: FunctionKind,
    pub symbol: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub language: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub namespace: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_name: Option<String>,
    #[serde(default, skip_serializing_if = "Visibility::is_unknown")]
    pub visibility: Visibility,
    #[serde(default, skip_serializing_if = "is_false")]
    pub is_exported: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub is_async: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub is_static: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub is_unsafe: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub is_abstract: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub is_module_init: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub is_test: bool,
    pub start_line: u32,
    pub end_line: u32,
    pub start_col: u32,
    pub end_col: u32,
    pub loc: u32,
    pub parameter_count: u16,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub return_type: Option<String>,
    pub cyclomatic_complexity: u16,
    pub cognitive_complexity: u16,
    pub caller_loop_depth: u16,
    pub effective_loop_depth: u16,
    #[serde(default, skip_serializing_if = "is_false")]
    pub has_empty_catch: bool,
    #[serde(default, skip_serializing_if = "is_zero_u16")]
    pub magic_number_count: u16,
    #[serde(default, skip_serializing_if = "is_zero_u16")]
    pub string_match_arms: u16,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub attributes: Vec<String>,
    #[serde(default, skip_serializing_if = "is_zero_u16")]
    pub max_loop_depth: u16,
    #[serde(default, skip_serializing_if = "is_zero_u16")]
    pub loop_await_count: u16,
    #[serde(default, skip_serializing_if = "is_zero_u16")]
    pub max_nesting_depth: u16,
    #[serde(default, skip_serializing_if = "is_zero_u16")]
    pub transitive_loop_depth: u16,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub test_framework: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sub_kind: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub df_summary: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub df_return: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub df_writes: Option<String>,
    #[serde(default, skip_serializing_if = "is_zero_u16")]
    pub loop_linear_scan_count: u16,
    #[serde(default, skip_serializing_if = "is_false")]
    pub has_unpartitioned_loop: bool,
}

impl Default for FunctionProps {
    fn default() -> Self {
        Self {
            kind: FunctionKind::Function,
            symbol: String::new(),
            language: None,
            namespace: None,
            project_name: None,
            visibility: Visibility::Unknown,
            is_exported: false,
            is_async: false,
            is_static: false,
            is_unsafe: false,
            is_abstract: false,
            is_module_init: false,
            is_test: false,
            start_line: 1,
            end_line: 1,
            start_col: 1,
            end_col: 1,
            loc: 1,
            parameter_count: 0,
            return_type: None,
            cyclomatic_complexity: 1,
            cognitive_complexity: 0,
            caller_loop_depth: 0,
            effective_loop_depth: 0,
            has_empty_catch: false,
            magic_number_count: 0,
            string_match_arms: 0,
            attributes: Vec::new(),
            max_loop_depth: 0,
            loop_await_count: 0,
            max_nesting_depth: 0,
            transitive_loop_depth: 0,
            test_framework: None,
            sub_kind: None,
            df_summary: None,
            df_return: None,
            df_writes: None,
            loop_linear_scan_count: 0,
            has_unpartitioned_loop: false,
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct MemberProps {
    pub kind: MemberKind,
    pub symbol: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub language: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_name: Option<String>,
    #[serde(default, skip_serializing_if = "Visibility::is_unknown")]
    pub visibility: Visibility,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub data_type: Option<String>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub is_static: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub is_constant: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub is_readonly: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub is_test: bool,
    pub start_line: u32,
    pub end_line: u32,
    pub loc: u32,
    #[serde(default, skip_serializing_if = "is_zero_u16")]
    pub string_literal_count: u16,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub initializer_preview: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub attributes: Vec<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ParameterProps {
    pub position: u16,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub data_type: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub passing_mode: Option<String>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub has_default: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub nature: Option<ParameterNature>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub attributes: Vec<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ScopeProps {
    pub kind: ScopeKind,
    pub depth: u16,
    pub start_line: u32,
    pub end_line: u32,
    pub loc: u32,
    #[serde(default, skip_serializing_if = "is_false")]
    pub is_empty: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub has_comment: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub has_linear_scan: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub statement_count: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub loop_depth: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub await_count: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target_type: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exception_type: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CallLiteralProps {
    pub kind: LiteralKind,
    #[serde(with = "role_serde")]
    pub role: CallLiteralRole,
    pub value: String,
    pub line: u32,
    pub col: u32,
    pub arg_index: u16,
    #[serde(default, skip_serializing_if = "is_false")]
    pub is_test: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub is_decorator: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub callee: Option<String>,
}

impl Default for CallLiteralProps {
    fn default() -> Self {
        Self {
            kind: LiteralKind::String,
            role: CallLiteralRole::Business,
            value: String::new(),
            line: 1,
            col: 1,
            arg_index: 0,
            is_test: false,
            is_decorator: false,
            callee: None,
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct CallArgumentProps {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    pub position: u16,
    pub expression: String,
    pub line: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub callee: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub nature: Option<ParameterNature>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value_kind: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provenance: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub origin_symbol: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub property_key: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expression_role: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resolved_value: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EndpointProps {
    pub protocol: EndpointProtocol,
    #[serde(with = "verb_serde")]
    pub http_method: EndpointVerb,
    pub route: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub framework: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_name: Option<String>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub is_spec_contract: bool,
    pub line: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub request_type: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub response_type: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub operation_type: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status_code: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub summary: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub required_roles: Option<String>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub is_anonymous: bool,
}

impl Default for EndpointProps {
    fn default() -> Self {
        Self {
            protocol: EndpointProtocol::Rest,
            http_method: EndpointVerb::Get,
            route: "/".to_owned(),
            framework: None,
            project_name: None,
            is_spec_contract: false,
            line: 1,
            request_type: None,
            response_type: None,
            operation_type: None,
            status_code: None,
            summary: None,
            required_roles: None,
            is_anonymous: false,
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct EntryPointProps {
    pub kind: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_name: Option<String>,
    pub line: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub android_component: Option<String>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub is_launcher: bool,
}

/// Resolution state of a semantic target reference (`ExternalService.target`, `Topic.channel`).
///
/// Replaces stringly-typed sentinel prefixes (`http-route:`, `http-symbol:`, `topic-symbol:`)
/// with an explicit typed enum so Layer 5 passes (`ConstantsPass`, `LateBindingPass`) dispatch
/// strictly by variant rather than string-prefix heuristics.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TargetRefKind {
    /// Already concrete host/URI/channel literal (never constant-folded as a symbol).
    #[default]
    Concrete,
    /// Relative internal route path (e.g. `/api/v1/users`) awaiting Stage 5.5 endpoint late-binding.
    RelativeRoute,
    /// Unresolved symbolic identifier or member expression (e.g. `hubUrl`, `EVENT_KV_V2_TOPIC`)
    /// awaiting Stage 5.2 constant/config folding.
    SymbolExpr,
    /// Template/concatenation expression (e.g. `${BILLING_HOST}/invoices`, `BASE + "/v1"`)
    /// awaiting Stage 5.2 folding.
    TemplateExpr,
}

impl TargetRefKind {
    #[inline]
    pub const fn is_concrete(&self) -> bool {
        matches!(self, Self::Concrete)
    }

    #[inline]
    pub const fn as_str(&self) -> &'static str {
        match self {
            Self::Concrete => "concrete",
            Self::RelativeRoute => "relative_route",
            Self::SymbolExpr => "symbol_expr",
            Self::TemplateExpr => "template_expr",
        }
    }

    pub fn from_label(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "concrete" => Some(Self::Concrete),
            "relative_route" => Some(Self::RelativeRoute),
            "symbol_expr" => Some(Self::SymbolExpr),
            "template_expr" => Some(Self::TemplateExpr),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ExternalServiceProps {
    pub protocol: EndpointProtocol,
    #[serde(default, with = "opt_verb_serde", skip_serializing_if = "Option::is_none")]
    pub http_method: Option<EndpointVerb>,
    pub target: String,
    #[serde(default, skip_serializing_if = "TargetRefKind::is_concrete")]
    pub target_kind: TargetRefKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub service_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_name: Option<String>,
    pub line: u32,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct DatabaseProps {
    #[serde(default, with = "opt_db_engine_serde", skip_serializing_if = "Option::is_none")]
    pub engine: Option<DatabaseEngineKind>,
    #[serde(default, with = "opt_db_cat_serde", skip_serializing_if = "Option::is_none")]
    pub category: Option<DatabaseCategoryKind>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub connection_name: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct DbSchemaProps {
    pub schema_name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub database_name: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TableProps {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub schema: Option<String>,
    #[serde(default, with = "sensitivity_serde", skip_serializing_if = "is_unspecified_sensitivity")]
    pub sensitivity: DataSensitivity,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub database_name: Option<String>,
}

impl Default for TableProps {
    fn default() -> Self {
        Self {
            schema: None,
            sensitivity: DataSensitivity::Unspecified,
            database_name: None,
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct QueryProps {
    pub operation: String,
    pub sql_hash: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub raw_sql_preview: Option<String>,
    pub line: u32,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct TopicProps {
    #[serde(default, deserialize_with = "opt_broker_serde::deserialize")]
    pub broker: Option<BrokerKind>,
    #[serde(default)]
    pub channel: Option<String>,
    #[serde(default)]
    pub target_kind: TargetRefKind,
}

impl Serialize for TopicProps {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeMap;

        let mut map = serializer.serialize_map(None)?;
        if let Some(broker) = self.broker {
            map.serialize_entry("broker", broker.as_str())?;
            map.serialize_entry("broker_type", broker.broker_type_str())?;
        }
        if let Some(ref channel) = self.channel {
            map.serialize_entry("channel", channel)?;
        }
        if !TargetRefKind::is_concrete(&self.target_kind) {
            map.serialize_entry("target_kind", &self.target_kind)?;
        }
        map.end()
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct MessageProps {
    #[serde(default, with = "opt_cqrs_serde", skip_serializing_if = "Option::is_none")]
    pub role: Option<CqrsMessageRole>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub type_name: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct CacheProps {
    #[serde(default, with = "opt_cache_engine_serde", skip_serializing_if = "Option::is_none")]
    pub engine: Option<CacheEngineKind>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key_pattern: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct TransactionProps {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scope: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub isolation: Option<String>,
    pub line: u32,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct PolicyProps {
    pub kind: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expression: Option<String>,
}

/// Declarative API/RPC/schema contract operation declared in `.proto`, OpenAPI, GraphQL, or Avro files.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ContractDeclarationProps {
    pub protocol: EndpointProtocol,
    #[serde(with = "verb_serde")]
    pub http_method: EndpointVerb,
    pub route: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub spec_format: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub operation_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub service_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub request_type: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub response_type: Option<String>,
    pub line: u32,
}

impl Default for ContractDeclarationProps {
    fn default() -> Self {
        Self {
            protocol: EndpointProtocol::Rest,
            http_method: EndpointVerb::Get,
            route: "/".to_owned(),
            spec_format: None,
            operation_id: None,
            service_name: None,
            project_name: None,
            request_type: None,
            response_type: None,
            line: 1,
        }
    }
}

/// In-process telemetry/observability signal (OpenTelemetry span, metric, or trace activity).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct TelemetryProps {
    pub kind: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub framework: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub operation: Option<String>,
    pub line: u32,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct JobProps {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub schedule: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub framework: Option<String>,
    pub line: u32,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct CloudProps {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resource_type: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub binding: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub start_line: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub end_line: Option<u32>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ContainerProps {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_image: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stage: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct PipelineProps {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub trigger: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct DocumentProps {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub format: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct CounterProps {
    pub value: u64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct DomainProps {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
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
const fn is_unspecified_sensitivity(s: &DataSensitivity) -> bool {
    matches!(s, DataSensitivity::Unspecified)
}

mod verb_serde {
    use serde::{Deserialize, Deserializer, Serializer};

    use crate::EndpointVerb;

    pub fn serialize<S: Serializer>(val: &EndpointVerb, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(val.as_str())
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<EndpointVerb, D::Error> {
        let raw = String::deserialize(d)?;
        Ok(EndpointVerb::from_token_ci(&raw).unwrap_or(EndpointVerb::Get))
    }
}

mod opt_verb_serde {
    use serde::{Deserialize, Deserializer, Serializer};

    use crate::EndpointVerb;

    pub fn serialize<S: Serializer>(val: &Option<EndpointVerb>, s: S) -> Result<S::Ok, S::Error> {
        match val {
            Some(v) => s.serialize_str(v.as_str()),
            None => s.serialize_none(),
        }
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Option<EndpointVerb>, D::Error> {
        let opt = Option::<String>::deserialize(d)?;
        Ok(opt.and_then(|raw| EndpointVerb::from_token_ci(&raw)))
    }
}

mod role_serde {
    use serde::{Deserialize, Deserializer, Serializer};

    use crate::CallLiteralRole;

    pub fn serialize<S: Serializer>(val: &CallLiteralRole, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(val.as_str())
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<CallLiteralRole, D::Error> {
        let raw = String::deserialize(d)?;
        Ok(CallLiteralRole::from_label(&raw))
    }
}

mod sensitivity_serde {
    use serde::{Deserialize, Deserializer, Serializer};

    use crate::DataSensitivity;

    pub fn serialize<S: Serializer>(val: &DataSensitivity, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(val.as_str())
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<DataSensitivity, D::Error> {
        let raw = String::deserialize(d)?;
        Ok(DataSensitivity::from_label(&raw))
    }
}

mod opt_db_engine_serde {
    use serde::{Deserialize, Deserializer, Serializer};

    use crate::DatabaseEngineKind;

    pub fn serialize<S: Serializer>(
        val: &Option<DatabaseEngineKind>,
        s: S,
    ) -> Result<S::Ok, S::Error> {
        match val {
            Some(v) => s.serialize_str(v.as_str()),
            None => s.serialize_none(),
        }
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(
        d: D,
    ) -> Result<Option<DatabaseEngineKind>, D::Error> {
        let opt = Option::<String>::deserialize(d)?;
        Ok(opt.and_then(|raw| DatabaseEngineKind::from_label(&raw)))
    }
}

mod opt_db_cat_serde {
    use serde::{Deserialize, Deserializer, Serializer};

    use crate::DatabaseCategoryKind;

    pub fn serialize<S: Serializer>(
        val: &Option<DatabaseCategoryKind>,
        s: S,
    ) -> Result<S::Ok, S::Error> {
        match val {
            Some(v) => s.serialize_str(v.as_str()),
            None => s.serialize_none(),
        }
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(
        d: D,
    ) -> Result<Option<DatabaseCategoryKind>, D::Error> {
        let opt = Option::<String>::deserialize(d)?;
        Ok(opt.and_then(|raw| DatabaseCategoryKind::from_label(&raw)))
    }
}

mod opt_broker_serde {
    use serde::{Deserialize, Deserializer};

    use crate::BrokerKind;

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Option<BrokerKind>, D::Error> {
        let opt = Option::<String>::deserialize(d)?;
        Ok(opt.and_then(|raw| BrokerKind::from_label(&raw)))
    }
}

mod opt_cache_engine_serde {
    use serde::{Deserialize, Deserializer, Serializer};

    use crate::CacheEngineKind;

    pub fn serialize<S: Serializer>(
        val: &Option<CacheEngineKind>,
        s: S,
    ) -> Result<S::Ok, S::Error> {
        match val {
            Some(v) => s.serialize_str(v.as_str()),
            None => s.serialize_none(),
        }
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(
        d: D,
    ) -> Result<Option<CacheEngineKind>, D::Error> {
        let opt = Option::<String>::deserialize(d)?;
        Ok(opt.and_then(|raw| CacheEngineKind::from_label(&raw)))
    }
}

mod opt_cqrs_serde {
    use serde::{Deserialize, Deserializer, Serializer};

    use crate::CqrsMessageRole;

    pub fn serialize<S: Serializer>(
        val: &Option<CqrsMessageRole>,
        s: S,
    ) -> Result<S::Ok, S::Error> {
        match val {
            Some(v) => s.serialize_str(v.as_str()),
            None => s.serialize_none(),
        }
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(
        d: D,
    ) -> Result<Option<CqrsMessageRole>, D::Error> {
        let opt = Option::<String>::deserialize(d)?;
        Ok(opt.and_then(|raw| CqrsMessageRole::from_label(&raw)))
    }
}
