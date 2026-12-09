//! Typed bridge from `ce-semantics` Layer 4 hooks, config extractors, and declarative
//! `ExtensionRegistry` rules into strongly-typed [`ce_ontology::GraphNode`] / [`ce_ontology::NodeData`]
//! records consumed by `ce-indexer-v2`.
//!
//! Keeps all legacy `ExtractedNode` property-bag decoding and language/framework heuristics
//! inside `ce-semantics` so `ce-indexer-v2` remains 100% strongly typed and language-agnostic.

use ce_ontology::{
    ArtifactRole, BrokerKind, CacheEngineKind, CacheProps, CallEdgeProps, CloudProps, ContainerProps,
    CounterProps, CqrsMessageRole, DataSensitivity, DatabaseCategoryKind, DatabaseEngineKind,
    DatabaseProps, DbSchemaProps, DocumentProps, DomainProps, EdgeData, EndpointProps,
    EndpointProtocol, EndpointVerb, EntryPointProps, ExternalServiceProps, FunctionKind,
    FunctionProps, GraphNode, JobProps, MessageProps, NodeData, NodeKind, ParameterNature,
    PipelineProps, PolicyProps, ProjectProps, QueryProps, RelationshipKind, TableProps, TopicProps,
    TransactionProps,
};
use ce_parser_sdk::ParserId;
use ce_uast::{NodeId, UastArena};

use crate::ir::{ExtractedEdge, ExtractedNode, ParsedFile};
use crate::semantics::{ExtensionRegistry, FileSemantics, SemanticContext};
use crate::{LanguageSemantics, SemanticFileContext, UastExtractOutput};

/// Strongly-typed Layer 4 edge referencing source and target node IDs.
#[derive(Debug, Clone)]
pub struct TypedLayer4Edge {
    pub from_id: String,
    pub to_id: String,
    pub kind: RelationshipKind,
    pub data: EdgeData,
}

/// Strongly-typed cross-file unresolved reference emitted by a Layer 4 hook or config parser.
#[derive(Debug, Clone)]
pub struct TypedUnresolvedRef {
    pub from_id: String,
    pub target_name: String,
    pub receiver: Option<String>,
    pub kind: RelationshipKind,
    pub line: Option<u32>,
}

/// Pure, strongly-typed Layer 4 delta produced by `ce-semantics` hooks, config parsers,
/// or declarative `ExtensionRegistry` rules.
#[derive(Debug, Default)]
pub struct TypedLayer4Delta {
    pub nodes: Vec<GraphNode>,
    pub edges: Vec<TypedLayer4Edge>,
    pub unresolved_refs: Vec<TypedUnresolvedRef>,
}

impl TypedLayer4Delta {
    pub fn extend(&mut self, other: Self) {
        self.nodes.extend(other.nodes);
        self.edges.extend(other.edges);
        self.unresolved_refs.extend(other.unresolved_refs);
    }
}

/// Returns `true` for parser IDs whose UAST hooks directly inspect [`UastArena`]
/// (infra/IaC, markup/UI templates, schema/IDL, config files, and specialized Tier-2 hooks).
pub fn is_live_uast_hook_parser(id: ParserId) -> bool {
    matches!(
        id.as_str(),
        "razor"
            | "xaml"
            | "bicep"
            | "fsharp"
            | "vbnet"
            | "docker"
            | "kubernetes"
            | "terraform"
            | "cloudformation"
            | "ansible"
            | "ci_pipeline"
            | "openapi"
            | "nix"
            | "rego"
            | "starlark"
            | "proto"
            | "graphql"
            | "thrift"
            | "prisma"
            | "shell"
            | "make"
            | "vue"
            | "svelte"
            | "astro"
            | "sfc"
            | "jsp"
            | "android_xml"
            | "groovy"
            | "scala"
            | "clojure"
            | "kotlin"
            | "php"
            | "typescript"
            | "javascript"
            | "python"
            | "csharp"
            | "json"
            | "xml"
            | "yaml"
            | "toml"
    )
}

/// Evaluates declarative `ExtensionRegistry` rules (call rules, decorators, `EntitySetRule`,
/// `BaseTypeRule`, `MethodConventionRule`, `SqlSinkRule`) over pre-extracted [`FileSemantics`]
/// with zero `UastArena` re-walk.
pub fn apply_extension_registry_typed(
    reg: &ExtensionRegistry,
    file_sem: &FileSemantics<'_>,
    ctx: &SemanticContext<'_>,
    language: &str,
) -> TypedLayer4Delta {
    let mut pf = ParsedFile::new(ctx.file_path, language);
    reg.apply(file_sem, ctx, &mut pf);
    convert_parsed_file_delta(pf, 0, 0, 0)
}

/// Runs a language's bounded UAST-only hook (`LanguageSemantics::apply_uast_semantics`)
/// directly over a live [`UastArena`] and returns only the newly added Layer 4+ semantic delta.
pub fn apply_uast_hook_typed<'a>(
    sem: &dyn LanguageSemantics,
    arena: &UastArena,
    root: NodeId,
    ctx: &SemanticFileContext<'a>,
) -> TypedLayer4Delta {
    let lang = sem.parser_id().as_str();
    let is_test = ctx.is_test_project || ctx.is_test_file;
    let mut pf = ParsedFile::new(ctx.file_path, lang);
    pf.add_node(crate::extract_file_node_from_ctx(ctx, lang));
    let mut out = UastExtractOutput {
        parsed: pf,
        imports: Vec::new(),
        semantics: FileSemantics::default(),
        is_test,
        file_namespace: None,
        first_top_level_stmt_line: None,
    };
    let base_nodes = out.parsed.nodes.len();
    let base_edges = out.parsed.edges.len();
    let base_urefs = out.parsed.unresolved_refs.len();
    sem.apply_uast_semantics(arena, root, ctx, &mut out);
    convert_parsed_file_delta(out.parsed, base_nodes, base_edges, base_urefs)
}

/// Runs all UAST-only platform configuration extractors (`.NET` `appsettings*.json`/`web.config`,
/// JS/Cloudflare `wrangler.*`, JVM `application*.yml`/`bootstrap*.yml`/`persistence.xml`/`web.xml`)
/// purely over a config file's [`UastArena`].
pub fn apply_config_uast_typed(
    arena: &UastArena,
    root: NodeId,
    source: &str,
    file_path: &str,
    language: &str,
) -> TypedLayer4Delta {
    let mut pf = ParsedFile::new(file_path, language);
    crate::dotnet::configs::apply_dotnet_config_uast(arena, root, source, file_path, &mut pf);
    crate::js::configs::apply_js_config_uast(arena, root, source, file_path, &mut pf);
    crate::jvm::configs::apply_jvm_config_uast(arena, root, source, file_path, &mut pf);
    crate::infra::infra_hooks::apply_infra_config_uast(arena, root, source, file_path, &mut pf);
    convert_parsed_file_delta(pf, 0, 0, 0)
}

/// Converts newly emitted Layer 4+ nodes, edges, and unresolved refs from a [`ParsedFile`].
pub fn convert_parsed_file_delta(
    pf: ParsedFile,
    base_nodes: usize,
    base_edges: usize,
    base_urefs: usize,
) -> TypedLayer4Delta {
    let mut delta = TypedLayer4Delta::default();
    for node in pf.nodes.into_iter().skip(base_nodes) {
        if let Some(typed) = convert_extracted_node(&node) {
            delta.nodes.push(typed);
        }
    }
    for edge in pf.edges.into_iter().skip(base_edges) {
        delta.edges.push(convert_extracted_edge(edge));
    }
    for uref in pf.unresolved_refs.into_iter().skip(base_urefs) {
        delta.unresolved_refs.push(TypedUnresolvedRef {
            from_id: uref.from_id,
            target_name: uref.target_name,
            receiver: uref.qualifier,
            kind: uref.kind,
            line: uref.line,
        });
    }
    delta
}

/// Converts a Layer 4/5 [`ExtractedNode`] into a strongly-typed [`GraphNode`].
/// Returns `None` for Layer 1–3 structural nodes so Layer 4 hooks never duplicate L1–L3 extraction.
pub fn convert_extracted_node(node: &ExtractedNode) -> Option<GraphNode> {
    let data = match node.kind {
        NodeKind::Endpoint => NodeData::Endpoint(build_endpoint_props(node)),
        NodeKind::Ingress => NodeData::Ingress(build_endpoint_props(node)),
        NodeKind::EntryPoint => NodeData::EntryPoint(EntryPointProps {
            kind: prop_str(node, "entrypoint_kind")
                .or_else(|| prop_str(node, "instruction"))
                .or_else(|| prop_str(node, "kind"))
                .unwrap_or("entrypoint")
                .to_owned(),
            project_name: prop_str(node, "project_name").map(str::to_owned),
            line: prop_u32(node, "start_line")
                .or_else(|| prop_u32(node, "line"))
                .unwrap_or(1),
        }),
        NodeKind::ExternalService => NodeData::ExternalService(build_external_service_props(node)),
        NodeKind::ApiInUse => NodeData::ApiInUse(build_external_service_props(node)),
        NodeKind::Database => NodeData::Database(DatabaseProps {
            engine: prop_str(node, "engine")
                .or_else(|| prop_str(node, "db_engine"))
                .or_else(|| prop_str(node, "provider"))
                .and_then(DatabaseEngineKind::from_label),
            category: prop_str(node, "category").and_then(DatabaseCategoryKind::from_label),
            connection_name: prop_str(node, "connection_name")
                .or_else(|| prop_str(node, "binding"))
                .map(str::to_owned),
        }),
        NodeKind::DbSchema => NodeData::DbSchema(DbSchemaProps {
            schema_name: prop_str(node, "schema_name")
                .unwrap_or(&node.name)
                .to_owned(),
            database_name: prop_str(node, "database_name").map(str::to_owned),
        }),
        NodeKind::Table => NodeData::Table(build_table_props(node)),
        NodeKind::DataSet => NodeData::DataSet(build_table_props(node)),
        NodeKind::Query => NodeData::Query(QueryProps {
            operation: prop_str(node, "operation")
                .unwrap_or("SQL")
                .to_owned(),
            sql_hash: prop_str(node, "sql_hash")
                .or_else(|| prop_str(node, "hash"))
                .unwrap_or(&node.id)
                .to_owned(),
            raw_sql_preview: prop_str(node, "raw_sql_preview")
                .or_else(|| prop_str(node, "query"))
                .or_else(|| prop_str(node, "sql"))
                .map(str::to_owned),
            line: prop_u32(node, "start_line")
                .or_else(|| prop_u32(node, "line"))
                .unwrap_or(1),
        }),
        NodeKind::Topic => NodeData::Topic(TopicProps {
            broker: prop_str(node, "broker")
                .or_else(|| prop_str(node, "provider"))
                .and_then(BrokerKind::from_label),
            channel: prop_str(node, "channel")
                .or_else(|| prop_str(node, "topic"))
                .or_else(|| prop_str(node, "queue"))
                .map(str::to_owned)
                .or_else(|| Some(node.name.clone())),
        }),
        NodeKind::Message => NodeData::Message(MessageProps {
            role: prop_str(node, "role")
                .or_else(|| prop_str(node, "message_role"))
                .and_then(CqrsMessageRole::from_label),
            type_name: prop_str(node, "type_name")
                .map(str::to_owned)
                .or_else(|| Some(node.name.clone())),
        }),
        NodeKind::Cache => NodeData::Cache(CacheProps {
            engine: prop_str(node, "engine")
                .or_else(|| prop_str(node, "cache_engine"))
                .or_else(|| prop_str(node, "provider"))
                .and_then(CacheEngineKind::from_label),
            key_pattern: prop_str(node, "key_pattern")
                .or_else(|| prop_str(node, "binding"))
                .map(str::to_owned),
        }),
        NodeKind::Transaction => NodeData::Transaction(TransactionProps {
            scope: prop_str(node, "scope").map(str::to_owned),
            isolation: prop_str(node, "isolation").map(str::to_owned),
            line: prop_u32(node, "start_line")
                .or_else(|| prop_u32(node, "line"))
                .unwrap_or(1),
        }),
        NodeKind::Policy => NodeData::Policy(PolicyProps {
            kind: prop_str(node, "policy_kind")
                .or_else(|| prop_str(node, "kind"))
                .unwrap_or("policy")
                .to_owned(),
            expression: prop_str(node, "expression")
                .or_else(|| prop_str(node, "roles"))
                .map(str::to_owned),
        }),
        NodeKind::Job => NodeData::Job(JobProps {
            schedule: prop_str(node, "schedule")
                .or_else(|| prop_str(node, "cron"))
                .map(str::to_owned),
            framework: prop_str(node, "framework")
                .or_else(|| prop_str(node, "provider"))
                .map(str::to_owned),
            line: prop_u32(node, "start_line")
                .or_else(|| prop_u32(node, "line"))
                .unwrap_or(1),
        }),
        NodeKind::Cloud => NodeData::Cloud(build_cloud_props(node)),
        NodeKind::CloudService => NodeData::CloudService(build_cloud_props(node)),
        NodeKind::CloudResource => NodeData::CloudResource(build_cloud_props(node)),
        NodeKind::Container => NodeData::Container(ContainerProps {
            base_image: prop_str(node, "base_image")
                .or_else(|| prop_str(node, "image"))
                .map(str::to_owned),
            stage: prop_str(node, "stage")
                .or_else(|| prop_str(node, "resource_type"))
                .map(str::to_owned),
        }),
        NodeKind::Pipeline => NodeData::Pipeline(PipelineProps {
            provider: prop_str(node, "provider")
                .or_else(|| prop_str(node, "platform"))
                .map(str::to_owned),
            trigger: prop_str(node, "trigger")
                .or_else(|| prop_str(node, "triggers"))
                .map(str::to_owned),
        }),
        NodeKind::Document => NodeData::Document(DocumentProps {
            title: prop_str(node, "title")
                .map(str::to_owned)
                .or_else(|| Some(node.name.clone())),
            format: prop_str(node, "format")
                .or_else(|| prop_str(node, "language"))
                .map(str::to_owned),
        }),
        NodeKind::Counter => NodeData::Counter(CounterProps {
            value: prop_u32(node, "value").unwrap_or(0) as u64,
        }),
        NodeKind::Domain => NodeData::Domain(DomainProps {
            description: prop_str(node, "description").map(str::to_owned),
            source: prop_str(node, "source").map(str::to_owned),
        }),
        NodeKind::BoundedContext => NodeData::BoundedContext(DomainProps {
            description: prop_str(node, "description").map(str::to_owned),
            source: prop_str(node, "source").map(str::to_owned),
        }),
        NodeKind::Procedure => {
            let sl = prop_u32(node, "start_line")
                .or_else(|| prop_u32(node, "line"))
                .unwrap_or(1);
            let el = prop_u32(node, "end_line").unwrap_or(sl);
            NodeData::Procedure(FunctionProps {
                kind: FunctionKind::Function,
                symbol: prop_str(node, "symbol")
                    .unwrap_or(&node.name)
                    .to_owned(),
                language: prop_str(node, "language")
                    .map(str::to_owned)
                    .or_else(|| Some("sql".to_owned())),
                start_line: sl,
                end_line: el,
                loc: el.saturating_sub(sl).saturating_add(1),
                ..Default::default()
            })
        }
        NodeKind::Service
        | NodeKind::App
        | NodeKind::Worker
        | NodeKind::CliTool
        | NodeKind::Library
        | NodeKind::SharedLibrary
        | NodeKind::TestSuite
        | NodeKind::Module
        | NodeKind::Workload => NodeData::ProjectRole {
            role_kind: node.kind,
            props: ProjectProps {
                ecosystem: prop_str(node, "ecosystem")
                    .or_else(|| prop_str(node, "language"))
                    .unwrap_or("infra")
                    .to_owned(),
                project_type: prop_str(node, "project_type")
                    .or_else(|| prop_str(node, "resource_type"))
                    .unwrap_or_else(|| node.kind.label())
                    .to_owned(),
                language: prop_str(node, "language").map(str::to_owned),
                role: node.kind.label().to_owned(),
                ..Default::default()
            },
        },
        _ => return None,
    };

    let mut out = GraphNode::new(node.id.clone(), node.name.clone(), data);
    if let Some(ref p) = node.path {
        out = out.with_path(p.clone());
    }
    if let Some(ref fp) = node.file_path {
        out = out.with_file_path(fp.clone());
    }
    Some(out)
}

fn convert_extracted_edge(edge: ExtractedEdge) -> TypedLayer4Edge {
    let line = edge
        .properties
        .iter()
        .find(|(k, _)| k == "line" || k == "start_line")
        .and_then(|(_, v)| v.as_u64())
        .map(|n| n as u32);
    let col = edge
        .properties
        .iter()
        .find(|(k, _)| k == "col" || k == "start_col")
        .and_then(|(_, v)| v.as_u64())
        .map(|n| n as u32);
    let data = if matches!(edge.kind, RelationshipKind::Calls | RelationshipKind::Instantiates)
        && (line.is_some() || col.is_some())
    {
        EdgeData::Call(CallEdgeProps {
            line,
            col,
            is_dynamic: false,
        })
    } else {
        EdgeData::None
    };
    TypedLayer4Edge {
        from_id: edge.from_id,
        to_id: edge.to_id,
        kind: edge.kind,
        data,
    }
}

fn build_endpoint_props(node: &ExtractedNode) -> EndpointProps {
    let verb = prop_str(node, "http_method")
        .or_else(|| prop_str(node, "method"))
        .or_else(|| prop_str(node, "verb"))
        .and_then(EndpointVerb::from_token_ci)
        .unwrap_or(EndpointVerb::Get);
    let protocol = prop_str(node, "protocol")
        .map(EndpointProtocol::from_label)
        .unwrap_or(EndpointProtocol::Rest);
    let route = prop_str(node, "route")
        .or_else(|| prop_str(node, "path"))
        .unwrap_or(&node.name)
        .to_owned();
    EndpointProps {
        protocol,
        http_method: verb,
        route,
        framework: prop_str(node, "framework").map(str::to_owned),
        project_name: prop_str(node, "project_name").map(str::to_owned),
        is_spec_contract: prop_bool(node, "is_spec_contract").unwrap_or(false),
        line: prop_u32(node, "start_line")
            .or_else(|| prop_u32(node, "line"))
            .unwrap_or(1),
    }
}

fn build_external_service_props(node: &ExtractedNode) -> ExternalServiceProps {
    let protocol = prop_str(node, "protocol")
        .map(EndpointProtocol::from_label)
        .unwrap_or(EndpointProtocol::Rest);
    let http_method = prop_str(node, "http_method")
        .or_else(|| prop_str(node, "method"))
        .and_then(EndpointVerb::from_token_ci);
    let target = prop_str(node, "target")
        .or_else(|| prop_str(node, "url"))
        .or_else(|| prop_str(node, "uri"))
        .unwrap_or(&node.name)
        .to_owned();
    ExternalServiceProps {
        protocol,
        http_method,
        target,
        service_name: prop_str(node, "service_name")
            .or_else(|| prop_str(node, "host"))
            .map(str::to_owned),
        project_name: prop_str(node, "project_name").map(str::to_owned),
        line: prop_u32(node, "start_line")
            .or_else(|| prop_u32(node, "line"))
            .unwrap_or(1),
    }
}

fn build_table_props(node: &ExtractedNode) -> TableProps {
    TableProps {
        schema: prop_str(node, "schema")
            .or_else(|| prop_str(node, "schema_name"))
            .map(str::to_owned),
        sensitivity: prop_str(node, "sensitivity")
            .map(DataSensitivity::from_label)
            .unwrap_or(DataSensitivity::Unspecified),
        database_name: prop_str(node, "database_name")
            .or_else(|| prop_str(node, "database"))
            .map(str::to_owned),
    }
}

fn build_cloud_props(node: &ExtractedNode) -> CloudProps {
    CloudProps {
        provider: prop_str(node, "provider")
            .or_else(|| prop_str(node, "cloud_provider"))
            .map(str::to_owned),
        resource_type: prop_str(node, "resource_type")
            .or_else(|| prop_str(node, "service"))
            .or_else(|| prop_str(node, "kind"))
            .map(str::to_owned),
        binding: prop_str(node, "binding")
            .or_else(|| prop_str(node, "arn"))
            .map(str::to_owned),
    }
}

#[inline]
fn prop_str<'a>(node: &'a ExtractedNode, key: &str) -> Option<&'a str> {
    node.prop(key)
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

#[inline]
fn prop_u32(node: &ExtractedNode, key: &str) -> Option<u32> {
    node.prop(key).and_then(|v| v.as_u64()).map(|n| n as u32)
}

#[inline]
fn prop_bool(node: &ExtractedNode, key: &str) -> Option<bool> {
    node.prop(key).and_then(|v| v.as_bool())
}

/// Infers a [`DatabaseEngineKind`] from a lowercase connection string or JDBC URL.
pub fn detect_db_engine_from_conn_str(low_val: &str) -> Option<DatabaseEngineKind> {
    let val = low_val.strip_prefix("jdbc:").unwrap_or(low_val);
    if val.starts_with("postgres://")
        || val.starts_with("postgresql://")
        || val.contains("npgsql")
    {
        Some(DatabaseEngineKind::PostgreSql)
    } else if val.starts_with("mysql://") || val.starts_with("mariadb://") {
        Some(DatabaseEngineKind::MySql)
    } else if val.starts_with("mongodb://") || val.starts_with("mongodb+srv://") {
        Some(DatabaseEngineKind::MongoDb)
    } else if val.starts_with("redis://") || val.starts_with("rediss://") {
        Some(DatabaseEngineKind::Redis)
    } else if val.contains("sqlite") || val.ends_with(".db") {
        Some(DatabaseEngineKind::Sqlite)
    } else if val.starts_with("sqlserver://")
        || val.contains("initial catalog=")
        || val.contains("server=")
    {
        Some(DatabaseEngineKind::SqlServer)
    } else {
        None
    }
}

/// Classifies ORM entity field sensitivity (Secret / PCI / PII) from its member name.
pub fn classify_field_sensitivity(field_name: &str) -> DataSensitivity {
    let low = field_name.to_ascii_lowercase();
    if low.contains("password")
        || low.contains("secret")
        || low.contains("apikey")
        || low.contains("api_key")
        || low.contains("privatekey")
        || low.contains("private_key")
        || low.contains("accesstoken")
        || low.contains("refreshtoken")
    {
        DataSensitivity::Secret
    } else if low.contains("cardnumber")
        || low.contains("card_number")
        || low.contains("creditcard")
        || low == "cvv"
        || low == "cvc"
        || low == "iban"
        || low.contains("bankaccount")
    {
        DataSensitivity::Pci
    } else if low.contains("email")
        || low == "ssn"
        || low.contains("socialsecurity")
        || low.contains("phonenumber")
        || low.contains("phone_number")
        || low.contains("dateofbirth")
        || low.contains("birthdate")
    {
        DataSensitivity::Pii
    } else {
        DataSensitivity::Unspecified
    }
}

/// Classifies a function parameter's semantic nature from its name and optional data type.
pub fn classify_param_nature_generic(
    name: &str,
    data_type: Option<&str>,
) -> Option<ParameterNature> {
    let low = name.to_ascii_lowercase();
    if low.contains("sql") || low == "query" {
        Some(ParameterNature::SqlQuery)
    } else if low.contains("cypher") || low.contains("graphql") {
        Some(ParameterNature::GraphQuery)
    } else if low.contains("url")
        || low.contains("uri")
        || low.contains("route")
        || low.contains("endpoint")
    {
        Some(ParameterNature::UrlOrRoute)
    } else if low.contains("connectionstring") || low.contains("connstr") || low == "dsn" {
        Some(ParameterNature::ConnectionString)
    } else if low.contains("filepath")
        || low.ends_with("path")
        || data_type.is_some_and(|t| t.ends_with("Path"))
    {
        Some(ParameterNature::FilePath)
    } else if low.contains("topic") || low.contains("queue") || low.contains("channel") {
        Some(ParameterNature::TopicOrQueue)
    } else if low.contains("secret")
        || low.contains("token")
        || low.contains("apikey")
        || low.contains("password")
    {
        Some(ParameterNature::SecretOrHeader)
    } else if low.contains("cachekey") {
        Some(ParameterNature::CacheKey)
    } else {
        None
    }
}

/// Evaluates config key-value pairs (JSON/YAML/TOML/properties) into typed Layer 4 nodes.
pub fn classify_config_kv_entry(
    project_key: &str,
    rel_path: &str,
    key: &str,
    value: &str,
    line: u32,
) -> Option<GraphNode> {
    let low_key = key.to_ascii_lowercase();
    let low_val = value.to_ascii_lowercase();
    if low_val.is_empty() {
        return None;
    }
    if low_key.contains("connectionstring")
        || low_key.contains("database_url")
        || low_key.contains("datasource.url")
        || low_key.ends_with(".dsn")
        || low_val.starts_with("jdbc:")
    {
        let engine = detect_db_engine_from_conn_str(&low_val);
        let conn_name = key.rsplit(['.', ':']).next().unwrap_or(key);
        return Some(
            GraphNode::new(
                format!("db:{}", conn_name.to_ascii_lowercase()),
                conn_name,
                NodeData::Database(DatabaseProps {
                    engine,
                    category: None,
                    connection_name: Some(key.to_owned()),
                }),
            )
            .with_file_path(rel_path),
        );
    }
    if low_key.contains("redis.host") || low_key.contains("redis_url") {
        return Some(
            GraphNode::new(
                "cache:redis",
                "redis",
                NodeData::Cache(CacheProps {
                    engine: Some(CacheEngineKind::Redis),
                    key_pattern: None,
                }),
            )
            .with_file_path(rel_path),
        );
    }
    if low_key.contains("kv_namespaces") {
        return Some(
            GraphNode::new(
                format!("cache:{}", value.to_ascii_lowercase()),
                value,
                NodeData::Cache(CacheProps {
                    engine: Some(CacheEngineKind::Distributed),
                    key_pattern: None,
                }),
            )
            .with_file_path(rel_path),
        );
    }
    if low_key.contains("kafka.bootstrap") || low_key.contains("bootstrap-servers") {
        return Some(
            GraphNode::new(
                format!("ext:{project_key}:{value}@{line}"),
                "kafka",
                NodeData::ExternalService(ExternalServiceProps {
                    protocol: EndpointProtocol::Message,
                    http_method: None,
                    target: value.to_owned(),
                    service_name: Some("kafka".to_owned()),
                    project_name: Some(project_key.to_owned()),
                    line,
                }),
            )
            .with_file_path(rel_path),
        );
    }
    None
}

/// Returns `true` when `name` is a domain/user type rather than a built-in language primitive.
pub fn is_non_primitive_type(name: &str) -> bool {
    if name.is_empty() {
        return false;
    }
    !matches!(
        name.to_ascii_lowercase().as_str(),
        "void"
            | "bool"
            | "boolean"
            | "byte"
            | "sbyte"
            | "char"
            | "short"
            | "ushort"
            | "int"
            | "uint"
            | "long"
            | "ulong"
            | "float"
            | "double"
            | "decimal"
            | "string"
            | "str"
            | "object"
            | "any"
            | "unknown"
            | "never"
            | "null"
            | "none"
            | "var"
            | "dynamic"
            | "i8"
            | "i16"
            | "i32"
            | "i64"
            | "i128"
            | "isize"
            | "u8"
            | "u16"
            | "u32"
            | "u64"
            | "u128"
            | "usize"
            | "f32"
            | "f64"
            | "number"
            | "undefined"
            | "self"
    )
}

/// Classifies a discovered file into its canonical [`ArtifactRole`].
pub fn classify_artifact_role(
    rel_path: &str,
    file_name: &str,
    ext: Option<&str>,
    is_manifest: bool,
) -> ArtifactRole {
    if is_manifest {
        return ArtifactRole::Manifest;
    }
    if ce_parser_sdk::is_test_file_path(rel_path) {
        return ArtifactRole::Test;
    }
    let low_name = file_name.to_ascii_lowercase();
    if low_name == "dockerfile"
        || low_name.starts_with("dockerfile.")
        || low_name.starts_with("docker-compose")
        || matches!(ext, Some("tf" | "tfvars" | "hcl" | "bicep" | "nix"))
    {
        return ArtifactRole::Infra;
    }
    if matches!(ext, Some("proto" | "graphql" | "gql" | "thrift" | "prisma")) {
        return ArtifactRole::Contract;
    }
    if matches!(ext, Some("md" | "mdx" | "rst" | "txt" | "adoc")) {
        return ArtifactRole::Documentation;
    }
    if low_name.starts_with(".env")
        || matches!(
            ext,
            Some("json" | "jsonc" | "yaml" | "yml" | "toml" | "ini" | "cfg" | "xml" | "config")
        )
    {
        return ArtifactRole::Config;
    }
    if matches!(
        ext,
        Some(
            "png"
                | "jpg"
                | "jpeg"
                | "gif"
                | "svg"
                | "ico"
                | "woff"
                | "woff2"
                | "ttf"
                | "pdf"
                | "zip"
                | "lock"
        )
    ) {
        return ArtifactRole::Asset;
    }
    ArtifactRole::Source
}

/// Default fallback semantic vocabulary shared across languages without bespoke profile entries.
pub mod default_vocab {
    pub const TEST_ANNOTATIONS: &[&str] =
        &["Test", "Fact", "Theory", "test", "pytest.mark", "TestMethod"];
    pub const TRANSACTION_METHODS: &[&str] = &[
        "BeginTransaction",
        "BeginTransactionAsync",
        "transaction",
        "begin_tx",
    ];
    pub const TRANSACTION_ANNOTATIONS: &[&str] = &["Transactional"];
    pub const CACHE_READ_METHODS: &[&str] =
        &["GetStringAsync", "TryGetValue", "hget", "mget", "cache_get"];
    pub const CACHE_WRITE_METHODS: &[&str] = &["SetStringAsync", "hset", "setex", "cache_set"];
    pub const CACHE_INVALIDATE_METHODS: &[&str] =
        &["RemoveAsync", "evict", "del", "invalidate", "CacheEvict"];
    pub const AUTH_ANNOTATIONS: &[&str] = &[
        "Authorize",
        "AllowAnonymous",
        "PreAuthorize",
        "Secured",
        "RolesAllowed",
        "UseGuards",
    ];
    pub const JOB_ANNOTATIONS: &[&str] = &[
        "Scheduled",
        "Cron",
        "RecurringJob",
        "FunctionName",
        "TimerTrigger",
    ];
    pub const CQRS_PUBLISH_METHODS: &[&str] = &[
        "Publish",
        "PublishAsync",
        "Send",
        "SendAsync",
        "dispatch",
        "emit",
    ];
    pub const CQRS_HANDLER_BASES: &[&str] = &[
        "IRequestHandler",
        "INotificationHandler",
        "IConsumer",
        "CommandHandler",
        "QueryHandler",
        "EventHandler",
    ];
    pub const DB_CONTEXT_BASES: &[&str] = &["DbContext", "IdentityDbContext"];
    pub const ENTITY_SET_WRAPPERS: &[&str] =
        &["DbSet", "Repository", "JpaRepository", "CrudRepository"];
    pub const SQL_SINK_METHODS: &[&str] = &[
        "Query",
        "QueryAsync",
        "Execute",
        "ExecuteAsync",
        "FromSqlRaw",
        "ExecuteSqlRaw",
        "prepare",
        "rawQuery",
    ];
    pub const HTTP_CLIENT_METHODS: &[&str] = &[
        "GetAsync",
        "PostAsync",
        "PutAsync",
        "DeleteAsync",
        "PatchAsync",
        "fetch",
        "axios",
    ];
    pub const ROUTE_MOUNT_METHODS: &[&str] = &["use", "MapGroup", "include_router", "mount", "nest"];
    pub const GLOBAL_PREFIX_METHODS: &[&str] = &["setGlobalPrefix", "UsePathBase"];

    /// Default directory names excluded during workspace discovery.
    pub const DEFAULT_IGNORE_DIRS: &[&str] = &[
        ".git",
        ".vscode",
        ".hg",
        ".svn",
        ".ce",
        ".codeexplorer",
        ".packages",
        ".agents",
        ".gemini",
        ".claude",
        ".cursor",
        ".codex",
        ".worktrees",
        "worktrees",
        "node_modules",
        "target",
        "obj",
        "bin",
        ".venv",
        "venv",
        "__pycache__",
        ".pytest_cache",
        ".mypy_cache",
        ".next",
        ".nuxt",
        "dist",
        "build",
        "out",
        ".gradle",
        ".idea",
        "vendor",
    ];

    /// Predicate-bearing collection scan method names (`SIG-M-R-003`).
    pub const PREDICATE_LINEAR_SCAN_METHODS: &[&str] = &[
        "FirstOrDefault",
        "First",
        "SingleOrDefault",
        "Single",
        "LastOrDefault",
        "Last",
        "Find",
        "FindAll",
        "FindIndex",
        "FindLast",
        "RemoveAll",
        "Where",
        "Any",
        "All",
        "Count",
        "find",
        "findIndex",
        "filter",
        "some",
        "every",
    ];

    /// Collection variable suffixes treated as small bounded sets during loop analysis.
    pub const BOUNDED_SOURCE_SUFFIXES: &[&str] = &[
        "Suffixes",
        "Prefixes",
        "Extensions",
        "Attributes",
        "Tokens",
        "Keywords",
        "Markers",
        "Headers",
        "Chars",
        "Delimiters",
        "Patterns",
    ];

    /// Lookup map suffixes indicating unpartitioned global iteration inside loops.
    pub const UNPARTITIONED_LOOKUP_SUFFIXES: &[&str] = &[
        "Lookup",
        "ById",
        "ByName",
        "ByFile",
        "ByFileName",
        "ByType",
        "ByPath",
        "ByKey",
        "ByProject",
        "ByProjectId",
        "ByCanonical",
        "BySymbol",
        "ByShape",
        "ByScope",
        "Dictionary",
        "Registry",
    ];

    /// Global collection tokens indicating unpartitioned workspace-scale iteration.
    pub const UNPARTITIONED_GLOBAL_TOKENS: &[&str] = &[
        "AllFiles",
        "AllProjects",
        "AllTrees",
        "AllRelationships",
        "AllResources",
        "GlobalReferences",
        "GlobalSymbols",
        "GlobalBindingsLookup",
        "GlobalProjectDependencies",
        "KnownFiles",
        "FileScopedSymbols",
        "OverloadedFileScopedSymbols",
        "ProjectsInDepGraph",
        "WorkspaceFiles",
    ];
}

/// Fills empty loop-classification slices on a language's [`ce_uast::enricher::ScopeAnalysisProfile`]
/// from [`default_vocab`] so `ce-uast` itself stays 100% free of hardcoded language tables.
pub const fn enrich_scope_profile(
    mut profile: ce_uast::enricher::ScopeAnalysisProfile<'static>,
) -> ce_uast::enricher::ScopeAnalysisProfile<'static> {
    if profile.predicate_linear_scan_methods.is_empty() {
        profile.predicate_linear_scan_methods = default_vocab::PREDICATE_LINEAR_SCAN_METHODS;
    }
    if profile.bounded_source_suffixes.is_empty() {
        profile.bounded_source_suffixes = default_vocab::BOUNDED_SOURCE_SUFFIXES;
    }
    if profile.unpartitioned_lookup_suffixes.is_empty() {
        profile.unpartitioned_lookup_suffixes = default_vocab::UNPARTITIONED_LOOKUP_SUFFIXES;
    }
    if profile.unpartitioned_global_tokens.is_empty() {
        profile.unpartitioned_global_tokens = default_vocab::UNPARTITIONED_GLOBAL_TOKENS;
    }
    profile
}
