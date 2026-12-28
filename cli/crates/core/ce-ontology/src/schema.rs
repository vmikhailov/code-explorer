use std::borrow::Cow;
use std::collections::BTreeMap;
use std::sync::{Arc, LazyLock};

use cypher_sql::{
    sqlite_dialect, EnumSchema, LabelResolver, LabelsExprResolver, NodePropResolver,
    PropertyDefault, RelTypeResolver, SchemaConfig, DEFAULT_MAX_PATH_TRAVERSALS,
};

use crate::codec::{expand_concrete_node_kinds, push_i32, MODULE_ONLY_ROLE_KINDS};
use crate::node_kind::NodeKindUiMeta;
use crate::{
    ArtifactRole, CallLiteralRole, DataSensitivity, DatabaseCategoryKind, DatabaseEngineKind,
    EndpointProtocol, FunctionKind, IssueSeverity, LiteralKind, MemberKind, NodeKind,
    OntologyLayer, ParameterNature, RelationshipKind, ScopeKind, TypeKind, Visibility,
    WORKLOAD_CONCRETE_KINDS,
};

/// Current SQLite `PRAGMA user_version` for CodeExplorer `graph.db`.
pub const GRAPH_DB_SCHEMA_VERSION: i32 = 9;

static GRAPH_DB_LABEL_RESOLVER: LazyLock<LabelResolver> = LazyLock::new(|| {
    Arc::new(|node_alias: &str, label: &str| {
        let kind = NodeKind::from_label(label)?;
        if kind == NodeKind::Unspecified {
            return None;
        }
        let expanded = expand_concrete_node_kinds(kind);
        if expanded.len() == 1 {
            let mut out = String::with_capacity(node_alias.len() + 11);
            out.push_str(node_alias);
            out.push_str(".kind = ");
            push_i32(&mut out, expanded[0].id());
            Some(out)
        } else {
            let mut out = String::with_capacity(node_alias.len() + 12 + expanded.len() * 4);
            out.push_str(node_alias);
            out.push_str(".kind IN (");
            for (idx, &k) in expanded.iter().enumerate() {
                if idx > 0 {
                    out.push_str(", ");
                }
                push_i32(&mut out, k.id());
            }
            out.push(')');
            Some(out)
        }
    })
});

static GRAPH_DB_REL_TYPE_RESOLVER: LazyLock<RelTypeResolver> = LazyLock::new(|| {
    Arc::new(|rel_alias: &str, rel_types: &[&str]| {
        if rel_types.is_empty() {
            return None;
        }
        if rel_types.len() == 1 {
            let kind = RelationshipKind::from_label(rel_types[0])?;
            if kind == RelationshipKind::Unspecified {
                return None;
            }
            let mut out = String::with_capacity(rel_alias.len() + 11);
            out.push_str(rel_alias);
            out.push_str(".kind = ");
            push_i32(&mut out, kind.id());
            return Some(out);
        }

        let mut ids: Vec<i32> = Vec::with_capacity(rel_types.len());
        for &raw in rel_types {
            let kind = RelationshipKind::from_label(raw)?;
            if kind == RelationshipKind::Unspecified {
                return None;
            }
            let id = kind.id();
            if !ids.contains(&id) {
                ids.push(id);
            }
        }

        if ids.len() == 1 {
            let mut out = String::with_capacity(rel_alias.len() + 11);
            out.push_str(rel_alias);
            out.push_str(".kind = ");
            push_i32(&mut out, ids[0]);
            Some(out)
        } else {
            let mut out = String::with_capacity(rel_alias.len() + 12 + ids.len() * 4);
            out.push_str(rel_alias);
            out.push_str(".kind IN (");
            for (idx, &id) in ids.iter().enumerate() {
                if idx > 0 {
                    out.push_str(", ");
                }
                push_i32(&mut out, id);
            }
            out.push(')');
            Some(out)
        }
    })
});

static GRAPH_DB_LABELS_EXPR_RESOLVER: LazyLock<LabelsExprResolver> = LazyLock::new(|| {
    let mut workload_ids = String::new();
    for (i, k) in WORKLOAD_CONCRETE_KINDS.iter().enumerate() {
        if i > 0 {
            workload_ids.push_str(", ");
        }
        push_i32(&mut workload_ids, k.id());
    }
    let mut module_only_ids = String::new();
    for (i, k) in MODULE_ONLY_ROLE_KINDS.iter().enumerate() {
        if i > 0 {
            module_only_ids.push_str(", ");
        }
        push_i32(&mut module_only_ids, k.id());
    }

    Arc::new(move |kind_sql: &str, _props_sql: &str| {
        format!(
            "CASE \
             WHEN {kind_sql} IN ({workload_ids}) THEN json_array(ce_node_kind({kind_sql}), 'Workload', 'Module') \
             WHEN {kind_sql} IN ({module_only_ids}) THEN json_array(ce_node_kind({kind_sql}), 'Module') \
             ELSE json_array(ce_node_kind({kind_sql})) END"
        )
    })
});

/// Returns the cached `LabelResolver` for `graph.db` v8 (`nodes.kind` integer codec
/// with abstract `Module` / `Workload` expansion).
#[inline]
pub fn graph_db_label_resolver() -> LabelResolver {
    Arc::clone(&GRAPH_DB_LABEL_RESOLVER)
}

/// Returns the cached `RelTypeResolver` for `graph.db` v8 (`edges.kind` integer codec).
#[inline]
pub fn graph_db_rel_type_resolver() -> RelTypeResolver {
    Arc::clone(&GRAPH_DB_REL_TYPE_RESOLVER)
}

/// Returns a SQL expression resolving a node alias's effective `file_path`.
///
/// Falls back to `path` for `File` nodes and to the target `File.path` via `DEFINED_IN`
/// for AST/symbol nodes whose `file_path` column is left `NULL` to avoid duplicating
/// file paths across millions of rows.
pub fn node_file_path_sql(alias: &str) -> String {
    let file_kind = NodeKind::File.id();
    let defined_in_kind = RelationshipKind::DeclaredIn.id();
    format!(
        "COALESCE({alias}.file_path, CASE WHEN {alias}.kind = {file_kind} THEN {alias}.path \
         ELSE (SELECT __fp_f.path FROM edges __fp_e JOIN nodes __fp_f ON __fp_f.nid = __fp_e.to_id \
               WHERE __fp_e.from_id = {alias}.nid AND __fp_e.kind = {defined_in_kind} LIMIT 1) END)"
    )
}

/// Returns a SQL expression resolving a node alias's effective `path`.
///
/// Falls back to the target `File.path` via `DEFINED_IN` for symbol nodes whose
/// redundant `path` column (equal to `file_path`) is omitted on disk.
pub fn node_path_sql(alias: &str) -> String {
    let defined_in_kind = RelationshipKind::DeclaredIn.id();
    format!(
        "COALESCE({alias}.path, \
         (SELECT __fp_f.path FROM edges __fp_e JOIN nodes __fp_f ON __fp_f.nid = __fp_e.to_id \
          WHERE __fp_e.from_id = {alias}.nid AND __fp_e.kind = {defined_in_kind} LIMIT 1))"
    )
}

static GRAPH_DB_NODE_PROP_RESOLVER: LazyLock<NodePropResolver> = LazyLock::new(|| {
    Arc::new(|node_alias: &str, prop_name: &str| match prop_name {
        "file_path" => Some(node_file_path_sql(node_alias)),
        "path" => Some(node_path_sql(node_alias)),
        _ => None,
    })
});

/// Returns the cached `NodePropResolver` for `graph.db` v8 (`file_path` / `path` via `DEFINED_IN`).
#[inline]
pub fn graph_db_node_prop_resolver() -> NodePropResolver {
    Arc::clone(&GRAPH_DB_NODE_PROP_RESOLVER)
}

/// Returns the cached `LabelsExprResolver` for `graph.db` v8 (`labels(n)` hierarchy).
#[inline]
pub fn graph_db_labels_expr_resolver() -> LabelsExprResolver {
    Arc::clone(&GRAPH_DB_LABELS_EXPR_RESOLVER)
}

fn build_enum_schema(
    name: &'static str,
    aliases: &[&'static str],
    entries: &[(&'static str, u8, &'static str, &[&'static str])],
) -> EnumSchema {
    let mut variants = BTreeMap::new();
    let mut string_aliases = BTreeMap::new();
    let mut canonical_names = BTreeMap::new();
    for &(variant, code, canonical, extra) in entries {
        let code_i64 = i64::from(code);
        variants.insert(variant.to_owned(), code_i64);
        canonical_names.entry(code_i64).or_insert_with(|| canonical.to_owned());
        string_aliases.insert(variant.to_ascii_lowercase(), code_i64);
        if !canonical.is_empty() {
            string_aliases.insert(canonical.to_ascii_lowercase(), code_i64);
        }
        for &a in extra {
            variants.entry(a.to_owned()).or_insert(code_i64);
            string_aliases.insert(a.to_ascii_lowercase(), code_i64);
        }
    }
    EnumSchema {
        name: Cow::Borrowed(name),
        aliases: aliases.iter().map(|&a| Cow::Borrowed(a)).collect(),
        variants,
        string_aliases,
        canonical_names,
    }
}

static GRAPH_DB_ENUM_SCHEMAS: LazyLock<Vec<EnumSchema>> = LazyLock::new(|| {
    vec![
        build_enum_schema(
            "LiteralRole",
            &["CallLiteralRole"],
            &[
                ("Logging", CallLiteralRole::Logging.code(), "Logging", &[]),
                ("Assertion", CallLiteralRole::Assertion.code(), "Assertion", &[]),
                ("Exception", CallLiteralRole::Exception.code(), "Exception", &[]),
                ("Config", CallLiteralRole::Config.code(), "Config", &[]),
                ("Routing", CallLiteralRole::Routing.code(), "Routing", &[]),
                ("QueryBuilder", CallLiteralRole::QueryBuilder.code(), "QueryBuilder", &[]),
                ("Formatting", CallLiteralRole::Formatting.code(), "Formatting", &[]),
                ("Reflection", CallLiteralRole::Reflection.code(), "Reflection", &[]),
                ("Numeric", CallLiteralRole::Numeric.code(), "Numeric", &[]),
                ("Business", CallLiteralRole::Business.code(), "Business", &[]),
                ("ParamBinding", CallLiteralRole::ParamBinding.code(), "ParamBinding", &[]),
                ("FormAccess", CallLiteralRole::FormAccess.code(), "FormAccess", &[]),
                ("Storage", CallLiteralRole::Storage.code(), "Storage", &[]),
                ("WebAPI", CallLiteralRole::WebAPI.code(), "WebAPI", &["WebApi"]),
                ("TestIdentifier", CallLiteralRole::TestIdentifier.code(), "TestIdentifier", &[]),
                ("State", CallLiteralRole::State.code(), "State", &[]),
            ],
        ),
        build_enum_schema(
            "ParameterNature",
            &[],
            &[
                ("SqlQuery", ParameterNature::SqlQuery.code(), "SqlQuery", &["sql_query"]),
                ("GraphQuery", ParameterNature::GraphQuery.code(), "GraphQuery", &["graph_query"]),
                ("UrlOrRoute", ParameterNature::UrlOrRoute.code(), "UrlOrRoute", &["url_or_route"]),
                ("ConnectionString", ParameterNature::ConnectionString.code(), "ConnectionString", &["connection_string"]),
                ("FilePath", ParameterNature::FilePath.code(), "FilePath", &["file_path"]),
                ("CommandOrScript", ParameterNature::CommandOrScript.code(), "CommandOrScript", &["command_or_script"]),
                ("TopicOrQueue", ParameterNature::TopicOrQueue.code(), "TopicOrQueue", &["topic_or_queue"]),
                ("SecretOrHeader", ParameterNature::SecretOrHeader.code(), "SecretOrHeader", &["secret_or_header"]),
                ("CacheKey", ParameterNature::CacheKey.code(), "CacheKey", &["cache_key"]),
                ("GenericSink", ParameterNature::GenericSink.code(), "GenericSink", &["generic_sink"]),
            ],
        ),
        build_enum_schema(
            "ScopeKind",
            &[],
            &[
                ("Block", ScopeKind::Block.code(), "block", &[]),
                ("Loop", ScopeKind::Loop.code(), "loop", &[]),
                ("Conditional", ScopeKind::Conditional.code(), "conditional", &["Branch", "If"]),
                ("Switch", ScopeKind::Switch.code(), "switch", &["Match"]),
                ("Try", ScopeKind::Try.code(), "try", &[]),
                ("Catch", ScopeKind::Catch.code(), "catch", &["Except"]),
                ("Finally", ScopeKind::Finally.code(), "finally", &[]),
                ("Lambda", ScopeKind::Lambda.code(), "lambda", &[]),
                ("Using", ScopeKind::Using.code(), "using", &["Resource", "With", "Defer"]),
                ("Lock", ScopeKind::Lock.code(), "lock", &[]),
                ("Unsafe", ScopeKind::Unsafe.code(), "unsafe", &[]),
            ],
        ),
        build_enum_schema(
            "Visibility",
            &[],
            &[
                ("Public", Visibility::Public.code(), "public", &[]),
                ("Internal", Visibility::Internal.code(), "internal", &[]),
                ("Protected", Visibility::Protected.code(), "protected", &[]),
                ("Private", Visibility::Private.code(), "private", &[]),
                ("Unknown", Visibility::Unknown.code(), "unknown", &[]),
            ],
        ),
        build_enum_schema(
            "TypeKind",
            &[],
            &[
                ("Class", TypeKind::Class.code(), "class", &[]),
                ("Interface", TypeKind::Interface.code(), "interface", &[]),
                ("Struct", TypeKind::Struct.code(), "struct", &[]),
                ("Record", TypeKind::Record.code(), "record", &[]),
                ("Enum", TypeKind::Enum.code(), "enum", &[]),
                ("Trait", TypeKind::Trait.code(), "trait", &[]),
                ("Union", TypeKind::Union.code(), "union", &[]),
                ("TypeAlias", TypeKind::TypeAlias.code(), "type_alias", &[]),
                ("Module", TypeKind::Module.code(), "module", &[]),
                ("Component", TypeKind::Component.code(), "component", &[]),
                ("View", TypeKind::View.code(), "view", &[]),
                ("Delegate", TypeKind::Delegate.code(), "delegate", &[]),
                ("Annotation", TypeKind::Annotation.code(), "annotation", &[]),
                ("Other", TypeKind::Other.code(), "other", &[]),
                ("Imported", TypeKind::Imported.code(), "imported", &[]),
            ],
        ),
        build_enum_schema(
            "FunctionKind",
            &[],
            &[
                ("Function", FunctionKind::Function.code(), "function", &[]),
                ("Method", FunctionKind::Method.code(), "method", &[]),
                ("Constructor", FunctionKind::Constructor.code(), "constructor", &[]),
                ("Destructor", FunctionKind::Destructor.code(), "destructor", &[]),
                ("PropertyAccessor", FunctionKind::PropertyAccessor.code(), "property_accessor", &[]),
                ("Operator", FunctionKind::Operator.code(), "operator", &[]),
                ("LocalFunction", FunctionKind::LocalFunction.code(), "local_function", &[]),
                ("Lambda", FunctionKind::Lambda.code(), "lambda", &[]),
                ("ModuleInit", FunctionKind::ModuleInit.code(), "module_init", &[]),
                ("Macro", FunctionKind::Macro.code(), "macro", &[]),
                ("Procedure", FunctionKind::Procedure.code(), "procedure", &[]),
            ],
        ),
        build_enum_schema(
            "MemberKind",
            &[],
            &[
                ("Field", MemberKind::Field.code(), "field", &[]),
                ("Property", MemberKind::Property.code(), "property", &[]),
                ("Event", MemberKind::Event.code(), "event", &[]),
                ("Constant", MemberKind::Constant.code(), "constant", &[]),
                ("EnumMember", MemberKind::EnumMember.code(), "enum_member", &[]),
                ("Variable", MemberKind::Variable.code(), "variable", &[]),
                ("Indexer", MemberKind::Indexer.code(), "indexer", &[]),
            ],
        ),
        build_enum_schema(
            "LiteralKind",
            &[],
            &[
                ("String", LiteralKind::String.code(), "string", &[]),
                ("Number", LiteralKind::Number.code(), "number", &[]),
                ("Boolean", LiteralKind::Boolean.code(), "boolean", &["Bool"]),
                ("Null", LiteralKind::Null.code(), "null", &[]),
                ("Char", LiteralKind::Char.code(), "char", &[]),
                ("Regex", LiteralKind::Regex.code(), "regex", &[]),
                ("Interpolated", LiteralKind::Interpolated.code(), "interpolated", &[]),
            ],
        ),
        build_enum_schema(
            "ArtifactRole",
            &[],
            &[
                ("Source", ArtifactRole::Source.code(), "source", &[]),
                ("Test", ArtifactRole::Test.code(), "test", &[]),
                ("Manifest", ArtifactRole::Manifest.code(), "manifest", &[]),
                ("Config", ArtifactRole::Config.code(), "config", &[]),
                ("Infra", ArtifactRole::Infra.code(), "infra", &[]),
                ("Contract", ArtifactRole::Contract.code(), "contract", &[]),
                ("Documentation", ArtifactRole::Documentation.code(), "documentation", &["Docs"]),
                ("Asset", ArtifactRole::Asset.code(), "asset", &[]),
            ],
        ),
        build_enum_schema(
            "IssueSeverity",
            &[],
            &[
                ("Warning", IssueSeverity::Warning.code(), "warning", &[]),
                ("Error", IssueSeverity::Error.code(), "error", &[]),
                ("Info", IssueSeverity::Info.code(), "info", &[]),
            ],
        ),
        build_enum_schema(
            "DataSensitivity",
            &[],
            &[
                ("Unspecified", DataSensitivity::Unspecified.code(), "", &["None"]),
                ("Pii", DataSensitivity::Pii.code(), "pii", &["PII"]),
                ("Pci", DataSensitivity::Pci.code(), "pci", &["PCI"]),
                ("Secret", DataSensitivity::Secret.code(), "secret", &[]),
            ],
        ),
        build_enum_schema(
            "EndpointProtocol",
            &[],
            &[
                ("Rest", EndpointProtocol::Rest.code(), "REST", &["REST"]),
                ("Grpc", EndpointProtocol::Grpc.code(), "GRPC", &["GRPC", "gRPC"]),
                ("GraphQl", EndpointProtocol::GraphQl.code(), "GRAPHQL", &["GraphQL", "GRAPHQL"]),
                ("WebSocket", EndpointProtocol::WebSocket.code(), "WEBSOCKET", &["WEBSOCKET", "Ws", "WS"]),
                ("Rpc", EndpointProtocol::Rpc.code(), "RPC", &["RPC"]),
                ("Dubbo", EndpointProtocol::Dubbo.code(), "DUBBO", &["DUBBO"]),
                ("Tri", EndpointProtocol::Tri.code(), "TRI", &["TRI"]),
                ("DeepLink", EndpointProtocol::DeepLink.code(), "DEEPLINK", &["DEEPLINK"]),
                ("Message", EndpointProtocol::Message.code(), "MESSAGE", &["MESSAGE", "Msg"]),
                ("Cli", EndpointProtocol::Cli.code(), "CLI", &["CLI"]),
            ],
        ),
    ]
});

static GRAPH_DB_PROPERTY_ENUMS: LazyLock<BTreeMap<(Option<String>, String), String>> =
    LazyLock::new(|| {
        let mut m = BTreeMap::new();
        // Label-scoped `role` / `kind` properties
        m.insert((Some("CallLiteral".into()), "role".into()), "LiteralRole".into());
        m.insert((Some("PASSES_LITERAL".into()), "role".into()), "LiteralRole".into());
        m.insert((Some("Scope".into()), "kind".into()), "ScopeKind".into());
        m.insert((Some("Scope".into()), "scope_kind".into()), "ScopeKind".into());
        m.insert((Some("Type".into()), "kind".into()), "TypeKind".into());
        m.insert((Some("Type".into()), "type_kind".into()), "TypeKind".into());
        m.insert((Some("Function".into()), "kind".into()), "FunctionKind".into());
        m.insert((Some("Member".into()), "kind".into()), "MemberKind".into());
        m.insert((Some("Member".into()), "member_kind".into()), "MemberKind".into());
        m.insert((Some("CallLiteral".into()), "kind".into()), "LiteralKind".into());
        // Globally unambiguous ontology enum properties
        m.insert((None, "nature".into()), "ParameterNature".into());
        m.insert((None, "visibility".into()), "Visibility".into());
        m.insert((None, "artifact_role".into()), "ArtifactRole".into());
        m.insert((None, "severity".into()), "IssueSeverity".into());
        m.insert((None, "sensitivity".into()), "DataSensitivity".into());
        m.insert((None, "protocol".into()), "EndpointProtocol".into());
        m
    });

/// Default scalar values for compactly serialized ontology properties that use
/// `skip_serializing_if = "is_false"` / `is_zero_*` (or omit `0`/`false` on disk).
///
/// Compiled by `cypher-sql` as `CASE WHEN props IS NOT NULL THEN COALESCE(json_extract(...), default) END`
/// so queries can write `NOT t.is_test`, `c.is_empty`, `NOT c.has_comment`, `r.loop_depth > 0`, etc.
/// directly without `coalesce(...)` wrappers while keeping JSONB storage compact and preserving
/// `NULL` on unmatched `OPTIONAL MATCH` rows.
static GRAPH_DB_PROPERTY_DEFAULTS: LazyLock<BTreeMap<(Option<String>, String), PropertyDefault>> =
    LazyLock::new(|| {
        let mut m = BTreeMap::new();
        for prop in [
            // Node boolean flags (skip_serializing_if = "is_false" / custom omit-false)
            "is_test",
            "is_test_project",
            "is_generated",
            "is_aggregator",
            "is_workspace_inherited",
            "is_exported",
            "is_abstract",
            "is_static",
            "is_partial",
            "is_sealed",
            "is_external",
            "is_internal",
            "is_async",
            "is_unsafe",
            "is_module_init",
            "has_empty_catch",
            "has_unpartitioned_loop",
            "is_constant",
            "is_readonly",
            "has_default",
            "is_empty",
            "has_comment",
            "has_linear_scan",
            "is_decorator",
            "is_spec_contract",
            "is_anonymous",
            "is_launcher",
            "is_sub_cluster",
            "is_library",
            // Edge boolean flags
            "evidence_truncated",
            "is_dynamic",
            "in_loop",
            "is_conditional",
            "in_try",
            "in_catch",
            "in_lock",
            "is_awaited",
            "is_parallel",
        ] {
            m.insert((None, prop.into()), PropertyDefault::Bool(false));
        }
        for prop in [
            // Node & edge zero-default numeric counters
            "magic_number_count",
            "string_match_arms",
            "max_loop_depth",
            "loop_await_count",
            "max_nesting_depth",
            "transitive_loop_depth",
            "loop_linear_scan_count",
            "string_literal_count",
            "caller_loop_depth",
            "effective_loop_depth",
            "cyclomatic_complexity",
            "cognitive_complexity",
            "loop_depth",
            "await_count",
            "evidence_count",
        ] {
            m.insert((None, prop.into()), PropertyDefault::Int(0));
        }
        m
    });

/// Returns the `cypher_sql::SchemaConfig` wired to CodeExplorer `graph.db` v8:
///
/// - `nodes(nid INTEGER PRIMARY KEY, id TEXT NOT NULL UNIQUE, kind INTEGER NOT NULL, name TEXT, path TEXT, file_path TEXT, properties JSONB NOT NULL)`
/// - `edges(from_id INTEGER NOT NULL, to_id INTEGER NOT NULL, kind INTEGER NOT NULL, properties JSONB NOT NULL)`
/// - `node_id_col = "nid"` (integer primary key joined by `edges.from_id` / `edges.to_id`)
/// - Promoted node columns: `name`, `path`, `file_path`, `nid`
/// - `label_resolver` translating `NodeKind` labels (including aliases & abstract `Module` / `Workload`) to integer `kind` predicates.
/// - `rel_type_resolver` translating `RelationshipKind` types (including aliases) to integer `kind` predicates.
/// - Numeric enum constants & backwards-compatible string coercion across 12 closed ontology enums (`LiteralRole`, `ParameterNature`, `ScopeKind`, `Visibility`, `TypeKind`, `FunctionKind`, `MemberKind`, `LiteralKind`, `ArtifactRole`, `IssueSeverity`, `DataSensitivity`, `EndpointProtocol`).
pub fn graph_db_schema_config() -> SchemaConfig {
    let mut node_promoted_props = BTreeMap::new();
    node_promoted_props.insert("name".to_owned(), "name".to_owned());
    node_promoted_props.insert("path".to_owned(), "path".to_owned());
    node_promoted_props.insert("file_path".to_owned(), "file_path".to_owned());
    node_promoted_props.insert("nid".to_owned(), "nid".to_owned());

    SchemaConfig {
        dialect: sqlite_dialect(),
        nodes_table: Cow::Borrowed("nodes"),
        edges_table: Cow::Borrowed("edges"),
        node_id_col: Cow::Borrowed("nid"),
        node_external_id_col: Some(Cow::Borrowed("id")),
        node_kind_col: Cow::Borrowed("kind"),
        node_kind_decode_fn: Some(Cow::Borrowed("ce_node_kind")),
        node_props_col: Cow::Borrowed("properties"),
        edge_from_col: Cow::Borrowed("from_id"),
        edge_to_col: Cow::Borrowed("to_id"),
        edge_kind_col: Cow::Borrowed("kind"),
        edge_kind_decode_fn: Some(Cow::Borrowed("ce_rel_kind")),
        edge_props_col: Cow::Borrowed("properties"),
        node_promoted_props,
        edge_promoted_props: BTreeMap::new(),
        label_resolver: Some(graph_db_label_resolver()),
        rel_type_resolver: Some(graph_db_rel_type_resolver()),
        labels_expr_resolver: Some(graph_db_labels_expr_resolver()),
        node_prop_resolver: Some(graph_db_node_prop_resolver()),
        enum_schemas: GRAPH_DB_ENUM_SCHEMAS.clone(),
        property_enums: GRAPH_DB_PROPERTY_ENUMS.clone(),
        property_defaults: GRAPH_DB_PROPERTY_DEFAULTS.clone(),
        enum_decode_fn: Some(Cow::Borrowed("ce_enum_decode")),
        node_prop_decode_fn: Some(Cow::Borrowed("ce_node_prop_decode")),
        node_props_decode_fn: Some(Cow::Borrowed("ce_decode_node_props")),
        edge_props_decode_fn: Some(Cow::Borrowed("ce_decode_edge_props")),
        max_path_traversals: DEFAULT_MAX_PATH_TRAVERSALS,
        allow_unanchored_varlen: true,
    }
}

/// Canonical Ontology Explorer layer UI metadata (`GET /api/ontology/layers`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OntologyLayerUiMeta {
    pub layer: OntologyLayer,
    pub id: i32,
    pub name: &'static str,
    pub title: &'static str,
    pub description: &'static str,
    pub icon: &'static str,
    pub categories: &'static [NodeKind],
}

/// Returns the canonical Explorer UI metadata for `layer`.
#[inline]
pub const fn ontology_layer_ui_meta(layer: OntologyLayer) -> OntologyLayerUiMeta {
    OntologyLayerUiMeta {
        layer,
        id: layer.id(),
        name: layer.name(),
        title: layer.title(),
        description: layer.description(),
        icon: layer.icon(),
        categories: layer.explorer_categories(),
    }
}

/// All 5 ontology layers with their Explorer UI metadata and ordered categories.
pub const ONTOLOGY_LAYERS_UI: &[OntologyLayerUiMeta] = &[
    ontology_layer_ui_meta(OntologyLayer::L1),
    ontology_layer_ui_meta(OntologyLayer::L2),
    ontology_layer_ui_meta(OntologyLayer::L3),
    ontology_layer_ui_meta(OntologyLayer::L4),
    ontology_layer_ui_meta(OntologyLayer::L5),
];

/// Returns the canonical Explorer UI metadata for a `NodeKind`, if exposed as a layer category.
#[inline]
pub const fn explorer_category_meta(kind: NodeKind) -> Option<NodeKindUiMeta> {
    kind.ui_meta()
}

/// Returns the canonical default schema/namespace name for a [`DatabaseEngineKind`].
#[inline]
pub const fn default_schema_for_engine(engine: DatabaseEngineKind) -> &'static str {
    match engine {
        DatabaseEngineKind::SqlServer => "dbo",
        DatabaseEngineKind::Sqlite | DatabaseEngineKind::D1 => "main",
        DatabaseEngineKind::Redis
        | DatabaseEngineKind::Memcached
        | DatabaseEngineKind::Dragonfly
        | DatabaseEngineKind::Valkey
        | DatabaseEngineKind::KeyDb => "cache",
        DatabaseEngineKind::MongoDb
        | DatabaseEngineKind::DynamoDb
        | DatabaseEngineKind::Firestore
        | DatabaseEngineKind::CosmosDb
        | DatabaseEngineKind::CouchDb
        | DatabaseEngineKind::Couchbase
        | DatabaseEngineKind::BigQuery
        | DatabaseEngineKind::Lmdb
        | DatabaseEngineKind::Neo4j
        | DatabaseEngineKind::Cassandra
        | DatabaseEngineKind::MapDb => "default",
        DatabaseEngineKind::PostgreSql
        | DatabaseEngineKind::MySql
        | DatabaseEngineKind::MariaDb
        | DatabaseEngineKind::ClickHouse
        | DatabaseEngineKind::Elasticsearch
        | DatabaseEngineKind::OpenSearch
        | DatabaseEngineKind::Snowflake
        | DatabaseEngineKind::Redshift
        | DatabaseEngineKind::DuckDb
        | DatabaseEngineKind::Athena
        | DatabaseEngineKind::Trino
        | DatabaseEngineKind::Presto
        | DatabaseEngineKind::Meilisearch
        | DatabaseEngineKind::Typesense
        | DatabaseEngineKind::Algolia
        | DatabaseEngineKind::Solr
        | DatabaseEngineKind::H2
        | DatabaseEngineKind::HsqlDb
        | DatabaseEngineKind::Oracle
        | DatabaseEngineKind::Db2
        | DatabaseEngineKind::CockroachDb
        | DatabaseEngineKind::YugabyteDb
        | DatabaseEngineKind::ChromaDb
        | DatabaseEngineKind::Qdrant
        | DatabaseEngineKind::Milvus
        | DatabaseEngineKind::Weaviate
        | DatabaseEngineKind::Pinecone
        | DatabaseEngineKind::Vespa => "public",
    }
}

/// Returns the fallback default schema/namespace name for a [`DatabaseCategoryKind`].
#[inline]
pub const fn default_schema_for_category(category: DatabaseCategoryKind) -> &'static str {
    match category {
        DatabaseCategoryKind::Cache => "cache",
        DatabaseCategoryKind::Document => "default",
        DatabaseCategoryKind::Relational
        | DatabaseCategoryKind::Analytics
        | DatabaseCategoryKind::Search => "public",
    }
}

/// Resolves the default schema/namespace from an optional engine, falling back to category.
#[inline]
pub const fn default_schema_for_engine_or_category(
    engine: Option<DatabaseEngineKind>,
    category: Option<DatabaseCategoryKind>,
) -> &'static str {
    if let Some(eng) = engine {
        default_schema_for_engine(eng)
    } else if let Some(cat) = category {
        default_schema_for_category(cat)
    } else {
        "public"
    }
}

/// Returns `true` when `engine` is a SQL-compatible relational or analytical tabular engine.
#[inline]
pub const fn is_relational_engine(engine: DatabaseEngineKind) -> bool {
    engine.is_sql_compatible()
}

/// Returns `true` when `engine` is strictly in [`DatabaseCategoryKind::Relational`].
#[inline]
pub const fn is_strictly_relational_engine(engine: DatabaseEngineKind) -> bool {
    matches!(engine.category(), DatabaseCategoryKind::Relational)
}

/// Normalizes cross-engine default schema aliases (e.g. `"dbo"` -> `"public"` on PostgreSQL,
/// `"dbo"`/`"default"` -> `"main"` on SQLite/D1).
pub fn normalize_default_schema_alias(schema: &str, engine: DatabaseEngineKind) -> &str {
    match engine {
        DatabaseEngineKind::PostgreSql if schema.eq_ignore_ascii_case("dbo") => "public",
        DatabaseEngineKind::Sqlite | DatabaseEngineKind::D1
            if schema.eq_ignore_ascii_case("dbo") || schema.eq_ignore_ascii_case("default") =>
        {
            "main"
        }
        _ => schema,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ontology_layers_ui_covers_all_layers_and_valid_categories() {
        assert_eq!(ONTOLOGY_LAYERS_UI.len(), OntologyLayer::ALL.len());
        let mut total_cats = 0usize;
        for (idx, layer_meta) in ONTOLOGY_LAYERS_UI.iter().enumerate() {
            assert_eq!(layer_meta.layer, OntologyLayer::ALL[idx]);
            assert_eq!(layer_meta.id, (idx + 1) as i32);
            assert!(!layer_meta.name.is_empty());
            assert!(layer_meta.title.starts_with("Layer "));
            assert!(!layer_meta.description.is_empty());
            assert!(!layer_meta.icon.is_empty());
            assert!(!layer_meta.categories.is_empty());
            for &cat in layer_meta.categories {
                let ui = explorer_category_meta(cat).expect("category must have ui_meta");
                assert_eq!(ui.kind, cat);
                assert_eq!(ui.layer, layer_meta.layer);
                assert!(!ui.label.is_empty());
                assert!(!ui.icon.is_empty());
                total_cats += 1;
            }
        }
        assert_eq!(total_cats, 38);
    }

    #[test]
    fn default_schema_and_relational_engine_helpers_match_canonical_engines() {
        assert_eq!(default_schema_for_engine(DatabaseEngineKind::PostgreSql), "public");
        assert_eq!(default_schema_for_engine(DatabaseEngineKind::SqlServer), "dbo");
        assert_eq!(default_schema_for_engine(DatabaseEngineKind::Sqlite), "main");
        assert_eq!(default_schema_for_engine(DatabaseEngineKind::D1), "main");
        assert_eq!(default_schema_for_engine(DatabaseEngineKind::Redis), "cache");
        assert_eq!(default_schema_for_engine(DatabaseEngineKind::MongoDb), "default");
        assert_eq!(default_schema_for_engine(DatabaseEngineKind::BigQuery), "default");
        assert_eq!(default_schema_for_engine(DatabaseEngineKind::MySql), "public");

        assert_eq!(
            default_schema_for_engine_or_category(None, Some(DatabaseCategoryKind::Cache)),
            "cache"
        );
        assert_eq!(default_schema_for_engine_or_category(None, None), "public");

        assert!(is_relational_engine(DatabaseEngineKind::PostgreSql));
        assert!(is_relational_engine(DatabaseEngineKind::ClickHouse));
        assert!(!is_relational_engine(DatabaseEngineKind::Redis));
        assert!(!is_relational_engine(DatabaseEngineKind::MongoDb));
        assert!(is_strictly_relational_engine(DatabaseEngineKind::PostgreSql));
        assert!(!is_strictly_relational_engine(DatabaseEngineKind::ClickHouse));

        assert_eq!(
            normalize_default_schema_alias("dbo", DatabaseEngineKind::PostgreSql),
            "public"
        );
        assert_eq!(
            normalize_default_schema_alias("default", DatabaseEngineKind::Sqlite),
            "main"
        );
        assert_eq!(
            normalize_default_schema_alias("analytics", DatabaseEngineKind::PostgreSql),
            "analytics"
        );
    }
}
