use std::fmt;
use std::str::FromStr;

use serde::{de, Deserialize, Deserializer, Serialize, Serializer};

use crate::OntologyError;

/// Concrete and abstract graph node kinds matching `CodeExplorer.Cypher.Common.NodeKind` (graph.db v7).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Default)]
#[repr(u8)]
pub enum NodeKind {
    #[default]
    Unspecified = 0,
    Service = 1,
    App = 2,
    Worker = 3,
    CliTool = 4,
    Library = 5,
    SharedLibrary = 6,
    Database = 7,
    Topic = 8,
    ExternalService = 9,
    Project = 10,
    Endpoint = 11,
    EntryPoint = 12,
    Table = 13,
    Query = 14,
    Function = 15,
    Type = 16,
    Member = 17,
    File = 18,
    Folder = 19,
    Package = 20,
    DataSet = 21,
    CloudService = 22,
    ApiInUse = 23,
    TestSuite = 24,
    Test = 25,
    Procedure = 26,
    Workspace = 27,
    Domain = 28,
    BoundedContext = 29,
    Ingress = 30,
    // 31 intentionally unused in C# ontology
    ScanIssue = 32,
    FilesStructure = 33,
    ProjectsStructure = 34,
    SyntaxStructure = 35,
    ProjectSyntax = 36,
    SemanticStructure = 37,
    ProjectSemantic = 38,
    LogicalStructure = 39,
    CallLiteral = 40,
    Scope = 41,
    Counter = 42,
    GitSettings = 43,
    Parameter = 44,
    CallArgument = 45,
    Cloud = 46,
    DbSchema = 47,
    Module = 48,
    Workload = 49,
    CloudResource = 50,
    Message = 51,
    Cache = 52,
    Transaction = 53,
    Policy = 54,
    Job = 55,
    Document = 56,
    Pipeline = 57,
    Container = 58,
    ContractDeclaration = 59,
    Telemetry = 60,
}

/// Concrete node kinds expanded from abstract `NodeKind::Workload`.
pub const WORKLOAD_CONCRETE_KINDS: &[NodeKind] = &[
    NodeKind::Service,
    NodeKind::App,
    NodeKind::Worker,
    NodeKind::CliTool,
];

/// Concrete node kinds expanded from abstract `NodeKind::Module`.
pub const MODULE_CONCRETE_KINDS: &[NodeKind] = &[
    NodeKind::Service,
    NodeKind::App,
    NodeKind::Worker,
    NodeKind::CliTool,
    NodeKind::Library,
    NodeKind::SharedLibrary,
    NodeKind::TestSuite,
    NodeKind::Test,
];

impl NodeKind {
    /// All defined `NodeKind` variants (excluding `Unspecified`).
    pub const ALL: &'static [NodeKind] = &[
        NodeKind::Service,
        NodeKind::App,
        NodeKind::Worker,
        NodeKind::CliTool,
        NodeKind::Library,
        NodeKind::SharedLibrary,
        NodeKind::Database,
        NodeKind::Topic,
        NodeKind::ExternalService,
        NodeKind::Project,
        NodeKind::Endpoint,
        NodeKind::EntryPoint,
        NodeKind::Table,
        NodeKind::Query,
        NodeKind::Function,
        NodeKind::Type,
        NodeKind::Member,
        NodeKind::File,
        NodeKind::Folder,
        NodeKind::Package,
        NodeKind::DataSet,
        NodeKind::CloudService,
        NodeKind::ApiInUse,
        NodeKind::TestSuite,
        NodeKind::Test,
        NodeKind::Procedure,
        NodeKind::Workspace,
        NodeKind::Domain,
        NodeKind::BoundedContext,
        NodeKind::Ingress,
        NodeKind::ScanIssue,
        NodeKind::FilesStructure,
        NodeKind::ProjectsStructure,
        NodeKind::SyntaxStructure,
        NodeKind::ProjectSyntax,
        NodeKind::SemanticStructure,
        NodeKind::ProjectSemantic,
        NodeKind::LogicalStructure,
        NodeKind::CallLiteral,
        NodeKind::Scope,
        NodeKind::Counter,
        NodeKind::GitSettings,
        NodeKind::Parameter,
        NodeKind::CallArgument,
        NodeKind::Cloud,
        NodeKind::DbSchema,
        NodeKind::Module,
        NodeKind::Workload,
        NodeKind::CloudResource,
        NodeKind::Message,
        NodeKind::Cache,
        NodeKind::Transaction,
        NodeKind::Policy,
        NodeKind::Job,
        NodeKind::Document,
        NodeKind::Pipeline,
        NodeKind::Container,
        NodeKind::ContractDeclaration,
        NodeKind::Telemetry,
    ];

    /// Integer ID stored in `nodes.kind` in `graph.db` v7.
    #[inline]
    pub const fn id(self) -> i32 {
        self as i32
    }

    /// Decodes an integer ID from `nodes.kind` into a `NodeKind`.
    #[inline]
    pub const fn from_id(id: i32) -> Option<Self> {
        match id {
            0 => Some(Self::Unspecified),
            1 => Some(Self::Service),
            2 => Some(Self::App),
            3 => Some(Self::Worker),
            4 => Some(Self::CliTool),
            5 => Some(Self::Library),
            6 => Some(Self::SharedLibrary),
            7 => Some(Self::Database),
            8 => Some(Self::Topic),
            9 => Some(Self::ExternalService),
            10 => Some(Self::Project),
            11 => Some(Self::Endpoint),
            12 => Some(Self::EntryPoint),
            13 => Some(Self::Table),
            14 => Some(Self::Query),
            15 => Some(Self::Function),
            16 => Some(Self::Type),
            17 => Some(Self::Member),
            18 => Some(Self::File),
            19 => Some(Self::Folder),
            20 => Some(Self::Package),
            21 => Some(Self::DataSet),
            22 => Some(Self::CloudService),
            23 => Some(Self::ApiInUse),
            24 => Some(Self::TestSuite),
            25 => Some(Self::Test),
            26 => Some(Self::Procedure),
            27 => Some(Self::Workspace),
            28 => Some(Self::Domain),
            29 => Some(Self::BoundedContext),
            30 => Some(Self::Ingress),
            32 => Some(Self::ScanIssue),
            33 => Some(Self::FilesStructure),
            34 => Some(Self::ProjectsStructure),
            35 => Some(Self::SyntaxStructure),
            36 => Some(Self::ProjectSyntax),
            37 => Some(Self::SemanticStructure),
            38 => Some(Self::ProjectSemantic),
            39 => Some(Self::LogicalStructure),
            40 => Some(Self::CallLiteral),
            41 => Some(Self::Scope),
            42 => Some(Self::Counter),
            43 => Some(Self::GitSettings),
            44 => Some(Self::Parameter),
            45 => Some(Self::CallArgument),
            46 => Some(Self::Cloud),
            47 => Some(Self::DbSchema),
            48 => Some(Self::Module),
            49 => Some(Self::Workload),
            50 => Some(Self::CloudResource),
            51 => Some(Self::Message),
            52 => Some(Self::Cache),
            53 => Some(Self::Transaction),
            54 => Some(Self::Policy),
            55 => Some(Self::Job),
            56 => Some(Self::Document),
            57 => Some(Self::Pipeline),
            58 => Some(Self::Container),
            59 => Some(Self::ContractDeclaration),
            60 => Some(Self::Telemetry),
            _ => None,
        }
    }

    /// Canonical Cypher label for this `NodeKind`.
    #[inline]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Unspecified => "Unspecified",
            Self::Service => "Service",
            Self::App => "App",
            Self::Worker => "Worker",
            Self::CliTool => "CliTool",
            Self::Library => "Library",
            Self::SharedLibrary => "SharedLibrary",
            Self::Database => "Database",
            Self::Topic => "Topic",
            Self::ExternalService => "ExternalService",
            Self::Project => "Project",
            Self::Endpoint => "Endpoint",
            Self::EntryPoint => "EntryPoint",
            Self::Table => "Table",
            Self::Query => "Query",
            Self::Function => "Function",
            Self::Type => "Type",
            Self::Member => "Member",
            Self::File => "File",
            Self::Folder => "Folder",
            Self::Package => "Package",
            Self::DataSet => "DataSet",
            Self::CloudService => "CloudService",
            Self::ApiInUse => "ApiInUse",
            Self::TestSuite => "TestSuite",
            Self::Test => "Test",
            Self::Procedure => "Procedure",
            Self::Workspace => "Workspace",
            Self::Domain => "Domain",
            Self::BoundedContext => "BoundedContext",
            Self::Ingress => "Ingress",
            Self::ScanIssue => "ScanIssue",
            Self::FilesStructure => "FilesStructure",
            Self::ProjectsStructure => "ProjectsStructure",
            Self::SyntaxStructure => "SyntaxStructure",
            Self::ProjectSyntax => "ProjectSyntax",
            Self::SemanticStructure => "SemanticStructure",
            Self::ProjectSemantic => "ProjectSemantic",
            Self::LogicalStructure => "LogicalStructure",
            Self::CallLiteral => "CallLiteral",
            Self::Scope => "Scope",
            Self::Counter => "Counter",
            Self::GitSettings => "GitSettings",
            Self::Parameter => "Parameter",
            Self::CallArgument => "CallArgument",
            Self::Cloud => "Cloud",
            Self::DbSchema => "DbSchema",
            Self::Module => "Module",
            Self::Workload => "Workload",
            Self::CloudResource => "CloudResource",
            Self::Message => "Message",
            Self::Cache => "Cache",
            Self::Transaction => "Transaction",
            Self::Policy => "Policy",
            Self::Job => "Job",
            Self::Document => "Document",
            Self::Pipeline => "Pipeline",
            Self::Container => "Container",
            Self::ContractDeclaration => "ContractDeclaration",
            Self::Telemetry => "Telemetry",
        }
    }

    /// Case-insensitive lookup by canonical label or alias. Zero heap allocations.
    #[inline]
    pub fn from_label(raw: &str) -> Option<Self> {
        let trimmed = raw.trim();
        let bytes = trimmed.as_bytes();
        if bytes.is_empty() || bytes.len() > 32 {
            return None;
        }
        let mut buf = [0u8; 32];
        for (i, &b) in bytes.iter().enumerate() {
            buf[i] = b.to_ascii_lowercase();
        }
        match &buf[..bytes.len()] {
            b"unspecified" => Some(Self::Unspecified),
            b"service" | b"functionapp" | b"function_app" => Some(Self::Service),
            b"app" | b"frontendapp" => Some(Self::App),
            b"worker" | b"databasemigration" | b"database_migration" => Some(Self::Worker),
            b"clitool" | b"cli" => Some(Self::CliTool),
            b"library" => Some(Self::Library),
            b"sharedlibrary" => Some(Self::SharedLibrary),
            b"database" | b"db" => Some(Self::Database),
            b"topic" | b"queue" | b"broker" => Some(Self::Topic),
            b"externalservice" | b"external" => Some(Self::ExternalService),
            b"project" => Some(Self::Project),
            b"endpoint" => Some(Self::Endpoint),
            b"entrypoint" => Some(Self::EntryPoint),
            b"table" => Some(Self::Table),
            b"query" => Some(Self::Query),
            b"function" | b"method" => Some(Self::Function),
            b"type" | b"class" | b"interface" | b"struct" | b"record" | b"enum" => Some(Self::Type),
            b"member" | b"field" | b"property" => Some(Self::Member),
            b"file" => Some(Self::File),
            b"folder" => Some(Self::Folder),
            b"package" => Some(Self::Package),
            b"dataset" => Some(Self::DataSet),
            b"cloudservice" => Some(Self::CloudService),
            b"apiinuse" => Some(Self::ApiInUse),
            b"testsuite" => Some(Self::TestSuite),
            b"test" => Some(Self::Test),
            b"procedure" => Some(Self::Procedure),
            b"workspace" => Some(Self::Workspace),
            b"domain" => Some(Self::Domain),
            b"boundedcontext" | b"context" | b"bounded_context" => Some(Self::BoundedContext),
            b"ingress" => Some(Self::Ingress),
            b"scanissue" | b"scan_issue" | b"parse_issue" | b"parseissue" => Some(Self::ScanIssue),
            b"filesstructure" => Some(Self::FilesStructure),
            b"projectsstructure" => Some(Self::ProjectsStructure),
            b"syntaxstructure" => Some(Self::SyntaxStructure),
            b"projectsyntax" => Some(Self::ProjectSyntax),
            b"semanticstructure" => Some(Self::SemanticStructure),
            b"projectsemantic" => Some(Self::ProjectSemantic),
            b"logicalstructure" => Some(Self::LogicalStructure),
            b"callliteral" => Some(Self::CallLiteral),
            b"scope" | b"catchclause" | b"catch_clause" => Some(Self::Scope),
            b"counter" => Some(Self::Counter),
            b"gitsettings" => Some(Self::GitSettings),
            b"parameter" => Some(Self::Parameter),
            b"callargument" | b"call_argument" => Some(Self::CallArgument),
            b"cloud" => Some(Self::Cloud),
            b"dbschema" | b"db_schema" | b"database_schema" | b"databaseschema" => {
                Some(Self::DbSchema)
            }
            b"module" => Some(Self::Module),
            b"workload" => Some(Self::Workload),
            b"cloudresource" | b"cloud_resource" => Some(Self::CloudResource),
            b"message" | b"cqrs_message" | b"cqrscontract" => Some(Self::Message),
            b"cache" | b"cache_region" => Some(Self::Cache),
            b"transaction" | b"tx" | b"transaction_scope" => Some(Self::Transaction),
            b"policy" | b"guard" | b"auth_policy" => Some(Self::Policy),
            b"job" | b"scheduled_job" | b"cron_job" => Some(Self::Job),
            b"document" | b"doc" | b"doc_section" | b"adr" => Some(Self::Document),
            b"pipeline" | b"ci_pipeline" | b"workflow" => Some(Self::Pipeline),
            b"container" | b"docker_container" | b"docker_stage" => Some(Self::Container),
            b"contractdeclaration" | b"contract_declaration" | b"contract" | b"apicontract" | b"api_contract" => {
                Some(Self::ContractDeclaration)
            }
            b"telemetry" | b"observability" | b"span" | b"telemetry_span" => Some(Self::Telemetry),
            _ => None,
        }
    }

    /// Returns `true` if this kind is an abstract ontology label (`Module` or `Workload`).
    #[inline]
    pub const fn is_abstract(self) -> bool {
        matches!(self, Self::Module | Self::Workload)
    }

    /// Expands an abstract `NodeKind` (`Module`, `Workload`) into its concrete kinds,
    /// or returns a 1-element slice for concrete kinds.
    #[inline]
    pub const fn expand_concrete(self) -> &'static [NodeKind] {
        match self {
            Self::Workload => WORKLOAD_CONCRETE_KINDS,
            Self::Module => MODULE_CONCRETE_KINDS,
            Self::Unspecified => &[Self::Unspecified],
            Self::Service => &[Self::Service],
            Self::App => &[Self::App],
            Self::Worker => &[Self::Worker],
            Self::CliTool => &[Self::CliTool],
            Self::Library => &[Self::Library],
            Self::SharedLibrary => &[Self::SharedLibrary],
            Self::Database => &[Self::Database],
            Self::Topic => &[Self::Topic],
            Self::ExternalService => &[Self::ExternalService],
            Self::Project => &[Self::Project],
            Self::Endpoint => &[Self::Endpoint],
            Self::EntryPoint => &[Self::EntryPoint],
            Self::Table => &[Self::Table],
            Self::Query => &[Self::Query],
            Self::Function => &[Self::Function],
            Self::Type => &[Self::Type],
            Self::Member => &[Self::Member],
            Self::File => &[Self::File],
            Self::Folder => &[Self::Folder],
            Self::Package => &[Self::Package],
            Self::DataSet => &[Self::DataSet],
            Self::CloudService => &[Self::CloudService],
            Self::ApiInUse => &[Self::ApiInUse],
            Self::TestSuite => &[Self::TestSuite],
            Self::Test => &[Self::Test],
            Self::Procedure => &[Self::Procedure],
            Self::Workspace => &[Self::Workspace],
            Self::Domain => &[Self::Domain],
            Self::BoundedContext => &[Self::BoundedContext],
            Self::Ingress => &[Self::Ingress],
            Self::ScanIssue => &[Self::ScanIssue],
            Self::FilesStructure => &[Self::FilesStructure],
            Self::ProjectsStructure => &[Self::ProjectsStructure],
            Self::SyntaxStructure => &[Self::SyntaxStructure],
            Self::ProjectSyntax => &[Self::ProjectSyntax],
            Self::SemanticStructure => &[Self::SemanticStructure],
            Self::ProjectSemantic => &[Self::ProjectSemantic],
            Self::LogicalStructure => &[Self::LogicalStructure],
            Self::CallLiteral => &[Self::CallLiteral],
            Self::Scope => &[Self::Scope],
            Self::Counter => &[Self::Counter],
            Self::GitSettings => &[Self::GitSettings],
            Self::Parameter => &[Self::Parameter],
            Self::CallArgument => &[Self::CallArgument],
            Self::Cloud => &[Self::Cloud],
            Self::DbSchema => &[Self::DbSchema],
            Self::CloudResource => &[Self::CloudResource],
            Self::Message => &[Self::Message],
            Self::Cache => &[Self::Cache],
            Self::Transaction => &[Self::Transaction],
            Self::Policy => &[Self::Policy],
            Self::Job => &[Self::Job],
            Self::Document => &[Self::Document],
            Self::Pipeline => &[Self::Pipeline],
            Self::Container => &[Self::Container],
            Self::ContractDeclaration => &[Self::ContractDeclaration],
            Self::Telemetry => &[Self::Telemetry],
        }
    }

    /// Returns `true` for internal structural/container node kinds hidden from compact taxonomy output.
    #[inline]
    pub const fn is_system_node(self) -> bool {
        matches!(
            self,
            Self::Unspecified
                | Self::FilesStructure
                | Self::ProjectsStructure
                | Self::SyntaxStructure
                | Self::ProjectSyntax
                | Self::SemanticStructure
                | Self::ProjectSemantic
                | Self::LogicalStructure
                | Self::Counter
                | Self::ApiInUse
                | Self::CloudService
        )
    }
}

impl fmt::Display for NodeKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.label())
    }
}

impl FromStr for NodeKind {
    type Err = OntologyError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Self::from_label(s).ok_or_else(|| OntologyError::UnknownNodeKind(s.to_owned()))
    }
}

impl TryFrom<i32> for NodeKind {
    type Error = OntologyError;

    fn try_from(value: i32) -> Result<Self, Self::Error> {
        Self::from_id(value).ok_or_else(|| OntologyError::UnknownNodeKind(value.to_string()))
    }
}

impl From<NodeKind> for i32 {
    #[inline]
    fn from(kind: NodeKind) -> Self {
        kind.id()
    }
}

impl Serialize for NodeKind {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.label())
    }
}

impl<'de> Deserialize<'de> for NodeKind {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct NodeKindVisitor;

        impl<'de> de::Visitor<'de> for NodeKindVisitor {
            type Value = NodeKind;

            fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
                formatter.write_str("a NodeKind label string or integer ID")
            }

            fn visit_str<E: de::Error>(self, v: &str) -> Result<Self::Value, E> {
                NodeKind::from_label(v)
                    .ok_or_else(|| E::custom(format_args!("unknown NodeKind: {v}")))
            }

            fn visit_i64<E: de::Error>(self, v: i64) -> Result<Self::Value, E> {
                i32::try_from(v)
                    .ok()
                    .and_then(NodeKind::from_id)
                    .ok_or_else(|| E::custom(format_args!("unknown NodeKind id: {v}")))
            }

            fn visit_u64<E: de::Error>(self, v: u64) -> Result<Self::Value, E> {
                i32::try_from(v)
                    .ok()
                    .and_then(NodeKind::from_id)
                    .ok_or_else(|| E::custom(format_args!("unknown NodeKind id: {v}")))
            }
        }

        deserializer.deserialize_any(NodeKindVisitor)
    }
}
