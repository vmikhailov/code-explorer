//! Exhaustive tests for `typed_bridge.rs`, `ids.rs`, `uri.rs`, `ast_common.rs`,
//! `project_resolver.rs`, and `canonical.rs` edge cases.

use ce_ontology::{
    ArtifactRole, BrokerKind, CacheEngineKind, CallLiteralRole, CqrsMessageRole, DataSensitivity,
    DatabaseCategoryKind, DatabaseEngineKind, EdgeData, EndpointProtocol, EndpointVerb,
    FunctionKind, LiteralKind, MemberKind, NodeData, NodeKind, ParameterNature, RelationshipKind,
    TargetRefKind, TypeKind, Visibility,
};
use ce_parser_sdk::ParserId;
use ce_semantics::canonical::{
    DsnCanonicalParser, DsnDialect, RouteCanonicalParser, RouteDialect, RouteParamType,
    RpcCanonicalParser, RpcDialect, TableCanonicalParser, TableDialect, TopicCanonicalParser,
    TopicDialect, is_unresolved_template_topic,
};
use ce_semantics::typed_bridge::{
    EntryPointRole, classify_artifact_role, classify_config_kv_entry, classify_entrypoint_role,
    classify_field_sensitivity, classify_param_nature_generic, convert_extracted_node,
    convert_parsed_file_delta, default_vocab, detect_db_engine_from_conn_str,
    infer_cloud_provider_for_database, infer_cloud_provider_for_external,
    infer_db_engine_from_package, is_executable_entrypoint_kind, is_frontend_app_package,
    is_generic_orm_database_name, is_infra_service_ecosystem, is_job_annotation, is_job_base_type,
    is_non_primitive_type, is_placeholder_project_name, is_web_service_package, is_worker_package,
    is_worker_project_type, should_index_discovered_file,
};
use ce_semantics::{
    DefaultLanguageSemantics, ExtractedEdge, ExtractedNode, KnownUnparsedExtensions,
    LanguageSemantics, ManifestInput, ParsedFile, emit_external_service_call, find_deepest_owner,
    ids, normalize_http_route, resolve_projects_from_uast,
};
use ce_uast::{
    DependencyScope, NodePayload, NodeRange, ProjectRoleHint, PropertySheetKind, SourceSlice,
    TextSpan, UastArena,
};
use serde_json::json;

// ===========================================================================
// 1. convert_extracted_node: Exhaustive NodeKind Coverage
// ===========================================================================

#[test]
fn convert_extracted_node_handles_every_supported_node_kind() {
    let nodes = vec![
        ExtractedNode::new("ws:ep:api:POST:/orders", NodeKind::Endpoint, "POST /orders")
            .with_prop("http_method", json!("POST"))
            .with_prop("protocol", json!("REST"))
            .with_prop("route", json!("/orders"))
            .with_prop("request_type", json!("CreateOrderDto"))
            .with_prop("response_type", json!("OrderDto"))
            .with_prop("required_roles", json!("admin")),
        ExtractedNode::new("ws:ing:main", NodeKind::Ingress, "GET /public")
            .with_prop("http_method", json!("GET"))
            .with_prop("route", json!("/public")),
        ExtractedNode::new("ws:entry:app:cli:main", NodeKind::EntryPoint, "main")
            .with_prop("entrypoint_kind", json!("main-method"))
            .with_prop("is_launcher", json!(true)),
        ExtractedNode::new("ws:es:https:api.stripe.com", NodeKind::ExternalService, "Stripe")
            .with_prop("protocol", json!("REST"))
            .with_prop("http_method", json!("POST"))
            .with_prop("target", json!("https://api.stripe.com/v1/charges")),
        ExtractedNode::new("ws:api:twilio", NodeKind::ApiInUse, "Twilio")
            .with_prop("target", json!("https://api.twilio.com")),
        ExtractedNode::new("ws:db:relational:postgresql:orders", NodeKind::Database, "orders")
            .with_prop("engine", json!("PostgreSQL"))
            .with_prop("category", json!("relational"))
            .with_prop("connection_name", json!("OrdersDb")),
        ExtractedNode::new("ws:schema:billing", NodeKind::DbSchema, "billing")
            .with_prop("database_name", json!("orders")),
        ExtractedNode::new("ws:tbl:orders", NodeKind::Table, "orders")
            .with_prop("schema", json!("sales"))
            .with_prop("sensitivity", json!("pii")),
        ExtractedNode::new("ws:ds:aws_s3:exports", NodeKind::DataSet, "exports"),
        ExtractedNode::new("ws:q:1", NodeKind::Query, "SELECT Query")
            .with_prop("operation", json!("SELECT"))
            .with_prop("raw_sql_preview", json!("SELECT * FROM orders")),
        ExtractedNode::new("ws:top:kafka:orders.created", NodeKind::Topic, "orders.created")
            .with_prop("broker", json!("kafka"))
            .with_prop("target_kind", json!("concrete")),
        ExtractedNode::new("ws:msg:cmd:PlaceOrder", NodeKind::Message, "PlaceOrder")
            .with_prop("role", json!("command")),
        ExtractedNode::new("ws:cache:redis", NodeKind::Cache, "redis")
            .with_prop("engine", json!("redis"))
            .with_prop("key_pattern", json!("session:*")),
        ExtractedNode::new("ws:tx:1", NodeKind::Transaction, "tx")
            .with_prop("scope", json!("Required"))
            .with_prop("isolation", json!("Serializable")),
        ExtractedNode::new("ws:pol:admin", NodeKind::Policy, "AdminOnly")
            .with_prop("policy_kind", json!("authorization"))
            .with_prop("roles", json!("admin,ops")),
        ExtractedNode::new("ws:job:cleanup", NodeKind::Job, "CleanupJob")
            .with_prop("schedule", json!("0 0 * * *"))
            .with_prop("framework", json!("hangfire")),
        ExtractedNode::new("ws:cloud:aws", NodeKind::Cloud, "AWS")
            .with_prop("provider", json!("aws")),
        ExtractedNode::new("ws:cservice:s3", NodeKind::CloudService, "S3")
            .with_prop("provider", json!("aws")),
        ExtractedNode::new("ws:cr:bucket", NodeKind::CloudResource, "aws_s3_bucket.logs")
            .with_prop("provider", json!("aws"))
            .with_prop("resource_type", json!("aws_s3_bucket")),
        ExtractedNode::new("ws:ctr:api", NodeKind::Container, "api")
            .with_prop("base_image", json!("node:22-alpine")),
        ExtractedNode::new("ws:pipe:ci", NodeKind::Pipeline, "CI")
            .with_prop("provider", json!("github-actions"))
            .with_prop("trigger", json!("push")),
        ExtractedNode::new("ws:doc:readme", NodeKind::Document, "README")
            .with_prop("format", json!("markdown")),
        ExtractedNode::new("ws:cnt:rows", NodeKind::Counter, "rows")
            .with_prop("value", json!(9_000_000_000u64)),
        ExtractedNode::new("ws:dom:billing", NodeKind::Domain, "Billing")
            .with_prop("description", json!("Invoicing domain")),
        ExtractedNode::new("ws:bc:payments", NodeKind::BoundedContext, "Payments"),
        ExtractedNode::new("ws:f:src/app.ts", NodeKind::File, "app.ts")
            .with_path("src/app.ts")
            .with_prop("size_bytes", json!(6_000_000_000u64))
            .with_prop("directive", json!("use client")),
        ExtractedNode::new("ws:sym:a.cs:Type:Order", NodeKind::Type, "Order")
            .with_prop("type_kind", json!("record"))
            .with_prop("visibility", json!("public"))
            .with_prop("attributes", json!(["Table", "Serializable"])),
        ExtractedNode::new("ws:sym:a.cs:Function:Run", NodeKind::Function, "Run")
            .with_prop("member_kind", json!("method"))
            .with_prop("is_async", json!(true)),
        ExtractedNode::new("ws:sym:a.cs:Test:T1", NodeKind::Test, "T1")
            .with_prop("is_test", json!(true))
            .with_prop("test_framework", json!("xunit")),
        ExtractedNode::new("ws:proc:sp_sync", NodeKind::Procedure, "sp_sync"),
        ExtractedNode::new("ws:sym:a.tf:Member:var.env", NodeKind::Member, "var.env")
            .with_prop("member_kind", json!("variable"))
            .with_prop("variable_type", json!("string"))
            .with_prop("default_value", json!("prod")),
        ExtractedNode::new("ws:pkg:terraform:hashicorp/aws", NodeKind::Package, "hashicorp/aws")
            .with_prop("ecosystem", json!("terraform"))
            .with_prop("version", json!("~> 5.0")),
        ExtractedNode::new("ws:lit:1", NodeKind::CallLiteral, "orders")
            .with_prop("literal_kind", json!("string"))
            .with_prop("role", json!("routing")),
        ExtractedNode::new("ws:p:api:", NodeKind::Project, "Api")
            .with_prop("ecosystem", json!("dotnet"))
            .with_prop("role", json!("Service")),
        ExtractedNode::new("ws:s:api", NodeKind::Service, "api"),
    ];

    for node in &nodes {
        let converted = convert_extracted_node(node)
            .unwrap_or_else(|| panic!("expected Some(GraphNode) for {:?}", node.kind));
        assert_eq!(converted.id, node.id);
        match (&node.kind, &converted.data) {
            (NodeKind::Endpoint, NodeData::Endpoint(p)) => {
                assert_eq!(p.http_method, EndpointVerb::Post);
                assert_eq!(p.protocol, EndpointProtocol::Rest);
                assert_eq!(p.request_type.as_deref(), Some("CreateOrderDto"));
                assert_eq!(p.required_roles.as_deref(), Some("admin"));
            }
            (NodeKind::Database, NodeData::Database(p)) => {
                assert_eq!(p.engine, Some(DatabaseEngineKind::PostgreSql));
                assert_eq!(p.category, Some(DatabaseCategoryKind::Relational));
            }
            (NodeKind::Table, NodeData::Table(p)) => {
                assert_eq!(p.schema.as_deref(), Some("sales"));
                assert_eq!(p.sensitivity, DataSensitivity::Pii);
            }
            (NodeKind::Topic, NodeData::Topic(p)) => {
                assert_eq!(p.broker, Some(BrokerKind::Kafka));
                assert_eq!(p.target_kind, TargetRefKind::Concrete);
            }
            (NodeKind::Message, NodeData::Message(p)) => {
                assert_eq!(p.role, Some(CqrsMessageRole::Command));
            }
            (NodeKind::Cache, NodeData::Cache(p)) => {
                assert_eq!(p.engine, Some(CacheEngineKind::Redis));
            }
            (NodeKind::Counter, NodeData::Counter(p)) => {
                assert_eq!(p.value, 9_000_000_000u64);
            }
            (NodeKind::File, NodeData::File(p)) => {
                assert_eq!(p.size_bytes, 6_000_000_000u64);
                assert_eq!(p.directive.as_deref(), Some("use client"));
            }
            (NodeKind::Type, NodeData::Type(p)) => {
                assert_eq!(p.kind, TypeKind::Record);
                assert_eq!(p.visibility, Visibility::Public);
                assert_eq!(p.attributes, vec!["Table", "Serializable"]);
            }
            (NodeKind::Function, NodeData::Function(p)) => {
                assert_eq!(p.kind, FunctionKind::Method);
                assert!(p.is_async);
            }
            (NodeKind::Member, NodeData::Member(p)) => {
                assert_eq!(p.kind, MemberKind::Variable);
                assert_eq!(p.data_type.as_deref(), Some("string"));
                assert_eq!(p.initializer_preview.as_deref(), Some("prod"));
            }
            (NodeKind::Package, NodeData::Package(p)) => {
                assert_eq!(p.ecosystem, "terraform");
                assert_eq!(p.version.as_deref(), Some("~> 5.0"));
            }
            (NodeKind::CallLiteral, NodeData::CallLiteral(p)) => {
                assert_eq!(p.kind, LiteralKind::String);
                assert_eq!(p.role, CallLiteralRole::Routing);
            }
            _ => {}
        }
    }

    // Structural L1/L3 nodes that convert_extracted_node intentionally returns None for:
    assert!(convert_extracted_node(&ExtractedNode::new("ws:dir:src", NodeKind::Folder, "src")).is_none());
    assert!(convert_extracted_node(&ExtractedNode::new("ws:scope:1", NodeKind::Scope, "loop")).is_none());
    assert!(convert_extracted_node(&ExtractedNode::new("ws:param:1", NodeKind::Parameter, "id")).is_none());
}

#[test]
fn convert_parsed_file_delta_drops_edges_targeting_unconverted_nodes_and_preserves_edge_props() {
    let mut pf = ParsedFile::new("src/app.ts", "typescript");
    pf.add_node(ExtractedNode::new("ws:f:src/app.ts", NodeKind::File, "app.ts").with_prop("directive", json!("use server")));
    // Unconverted structural node in delta:
    pf.add_node(ExtractedNode::new("ws:scope:tmp", NodeKind::Scope, "block"));
    // Converted nodes:
    pf.add_node(
        ExtractedNode::new("ws:es:https:api.example.com", NodeKind::ExternalService, "api.example.com")
            .with_prop("target", json!("https://api.example.com/v1")),
    );
    pf.add_edge(ExtractedEdge::new("ws:f:src/app.ts", "ws:scope:tmp", RelationshipKind::Contains));
    pf.add_edge(
        ExtractedEdge::new("ws:f:src/app.ts", "ws:es:https:api.example.com", RelationshipKind::ServiceCall)
            .with_prop("http_method", json!("POST"))
            .with_prop("url", json!("https://api.example.com/v1"))
            .with_prop("line", json!(42)),
    );

    let delta = convert_parsed_file_delta(pf, 1, 0, 0);
    assert_eq!(delta.file_directive.as_deref(), Some("use server"));
    assert!(
        !delta.edges.iter().any(|e| e.to_id == "ws:scope:tmp"),
        "edge to dropped node must be pruned; got {:?}",
        delta.edges
    );
    let svc_edge = delta
        .edges
        .iter()
        .find(|e| e.kind == RelationshipKind::ServiceCall)
        .expect("ServiceCall edge");
    let EdgeData::ServiceCall(sc) = &svc_edge.data else {
        panic!("expected ServiceCall EdgeData");
    };
    assert_eq!(sc.http_method.as_deref(), Some("POST"));
    assert_eq!(sc.url.as_deref(), Some("https://api.example.com/v1"));
    assert_eq!(sc.line, Some(42));
}

#[test]
fn endpoint_protocol_and_verb_inference_covers_all_non_rest_protocols() {
    let cases = [
        ("GRPC", None, EndpointProtocol::Grpc, EndpointVerb::Rpc),
        ("GRAPHQL", None, EndpointProtocol::GraphQl, EndpointVerb::Query),
        ("MUTATION", None, EndpointProtocol::GraphQl, EndpointVerb::Mutation),
        ("SUBSCRIPTION", None, EndpointProtocol::GraphQl, EndpointVerb::Subscription),
        ("WS", None, EndpointProtocol::WebSocket, EndpointVerb::Ws),
        ("WSS", None, EndpointProtocol::WebSocket, EndpointVerb::Ws),
        ("MSG", None, EndpointProtocol::Message, EndpointVerb::Any),
        ("CLI", None, EndpointProtocol::Cli, EndpointVerb::Cli),
        ("REQUEST", None, EndpointProtocol::Rest, EndpointVerb::Any),
        ("", Some("gRPC"), EndpointProtocol::Grpc, EndpointVerb::Rpc),
        ("", Some("GraphQL"), EndpointProtocol::GraphQl, EndpointVerb::Query),
        ("", Some("SignalR"), EndpointProtocol::WebSocket, EndpointVerb::Ws),
    ];
    for (idx, (verb_raw, proto_raw, exp_proto, exp_verb)) in cases.into_iter().enumerate() {
        let mut node = ExtractedNode::new(format!("ws:ep:t:{idx}"), NodeKind::Endpoint, "ep")
            .with_prop("route", json!("/test"));
        if !verb_raw.is_empty() {
            node = node.with_prop("http_method", json!(verb_raw));
        }
        if let Some(p) = proto_raw {
            node = node.with_prop("protocol", json!(p));
        }
        let converted = convert_extracted_node(&node).expect("endpoint converted");
        let NodeData::Endpoint(ep) = converted.data else {
            panic!("expected Endpoint");
        };
        assert_eq!(ep.protocol, exp_proto, "case {idx} ({verb_raw:?}, {proto_raw:?})");
        assert_eq!(ep.http_method, exp_verb, "case {idx} ({verb_raw:?}, {proto_raw:?})");
    }
}

// ===========================================================================
// 2. Typed Bridge Classifiers & Discovery Filters
// ===========================================================================

#[test]
fn config_kv_classifier_covers_databases_redis_kv_kafka_and_stripe_boundaries() {
    let pg = classify_config_kv_entry("svc", "app.yml", "ConnectionStrings:OrdersDb", "postgres://db/orders", 4)
        .expect("pg db");
    assert_eq!(pg.id, "db:ordersdb");
    assert!(matches!(pg.data, NodeData::Database(ref d) if d.engine == Some(DatabaseEngineKind::PostgreSql)));

    let redis = classify_config_kv_entry("svc", "app.yml", "spring.redis.host", "redis.internal", 8)
        .expect("redis");
    assert!(matches!(redis.data, NodeData::Cache(ref c) if c.engine == Some(CacheEngineKind::Redis)));

    let kv = classify_config_kv_entry("edge", "wrangler.toml", "kv_namespaces.0.binding", "SESSIONS", 3)
        .expect("kv");
    assert!(matches!(kv.data, NodeData::Cache(ref c) if c.engine == Some(CacheEngineKind::Distributed)));

    let kafka = classify_config_kv_entry("svc", "app.yml", "spring.kafka.bootstrap-servers", "broker:9092", 12)
        .expect("kafka");
    assert!(matches!(kafka.data, NodeData::ExternalService(ref es) if es.protocol == EndpointProtocol::Message));

    // Secret key prefix detection regardless of key name:
    let stripe_sk = classify_config_kv_entry("svc", ".env", "BILLING_SECRET", "sk_live_abc123", 1)
        .expect("stripe secret");
    assert_eq!(stripe_sk.name, "Stripe");

    // Non-stripe UI config keys with "stripe" substring must NOT trigger Stripe:
    assert!(classify_config_kv_entry("web", "theme.json", "table.stripedRows", "true", 1).is_none());
    assert!(classify_config_kv_entry("web", "theme.json", "zebra_stripes", "#eee", 2).is_none());
}

#[test]
fn discovery_filter_and_artifact_roles_enforce_contracts() {
    assert_eq!(classify_artifact_role("package.json", "package.json", Some("json"), true), ArtifactRole::Manifest);
    assert_eq!(classify_artifact_role("src/foo.test.ts", "foo.test.ts", Some("ts"), false), ArtifactRole::Test);
    assert_eq!(classify_artifact_role("infra/main.tf", "main.tf", Some("tf"), false), ArtifactRole::Infra);
    assert_eq!(classify_artifact_role("Dockerfile.prod", "Dockerfile.prod", None, false), ArtifactRole::Infra);
    assert_eq!(classify_artifact_role("api/orders.proto", "orders.proto", Some("proto"), false), ArtifactRole::Contract);
    assert_eq!(classify_artifact_role("README.md", "README.md", Some("md"), false), ArtifactRole::Documentation);
    assert_eq!(classify_artifact_role(".env.production", ".env.production", None, false), ArtifactRole::Config);
    assert_eq!(classify_artifact_role("assets/logo.png", "logo.png", Some("png"), false), ArtifactRole::Asset);
    assert_eq!(classify_artifact_role("src/main.rs", "main.rs", Some("rs"), false), ArtifactRole::Source);

    // Lockfiles always skipped
    assert!(!should_index_discovered_file("package-lock.json", "package-lock.json", Some("json"), Some("json"), false, true));
    assert!(!should_index_discovered_file("Cargo.lock", "Cargo.lock", Some("lock"), Some("toml"), false, true));
    // .env always kept
    assert!(should_index_discovered_file(".env.local", ".env.local", None, None, false, false));
    // Generic JSON vs OpenAPI/Ocelot JSON
    assert!(!should_index_discovered_file("i18n/en.json", "en.json", Some("json"), Some("json"), false, false));
    assert!(should_index_discovered_file("specs/openapi.json", "openapi.json", Some("json"), Some("json"), false, false));
    assert!(should_index_discovered_file("gateway/ocelot.prod.json", "ocelot.prod.json", Some("json"), Some("json"), false, false));
    // Markdown & MDX: root, README, ADR kept; nested docs/notes/versioned snapshots skipped
    assert!(should_index_discovered_file("README.md", "README.md", Some("md"), Some("markdown"), false, false));
    assert!(should_index_discovered_file("README.mdx", "README.mdx", Some("mdx"), Some("markdown"), false, false));
    assert!(should_index_discovered_file("adr/001-arch.md", "001-arch.md", Some("md"), Some("markdown"), false, false));
    assert!(should_index_discovered_file("adr/002-arch.mdx", "002-arch.mdx", Some("mdx"), Some("markdown"), false, false));
    assert!(!should_index_discovered_file("docs/scratch/notes.md", "notes.md", Some("md"), Some("markdown"), false, false));
    assert!(!should_index_discovered_file("docs/v1.15.44/concepts/agents.mdx", "agents.mdx", Some("mdx"), Some("markdown"), false, false));
    // Binary extensions always rejected defensively
    assert!(!should_index_discovered_file("img/a.png", "a.png", Some("png"), Some("text"), false, false));
}

#[test]
fn typed_bridge_auxiliary_classifiers_cover_sensitivity_packages_and_roles() {
    assert_eq!(detect_db_engine_from_conn_str("jdbc:postgresql://h/db"), Some(DatabaseEngineKind::PostgreSql));
    assert_eq!(detect_db_engine_from_conn_str("mongodb+srv://cluster/db"), Some(DatabaseEngineKind::MongoDb));
    assert_eq!(detect_db_engine_from_conn_str("rediss://cache:6379"), Some(DatabaseEngineKind::Redis));
    assert_eq!(detect_db_engine_from_conn_str("data source=app.db"), Some(DatabaseEngineKind::Sqlite));
    assert_eq!(detect_db_engine_from_conn_str("server=db;initial catalog=orders"), Some(DatabaseEngineKind::SqlServer));

    assert_ne!(classify_field_sensitivity("passwordHash"), DataSensitivity::Unspecified);
    assert_ne!(classify_field_sensitivity("emailAddress"), DataSensitivity::Unspecified);
    assert_eq!(classify_field_sensitivity("itemCount"), DataSensitivity::Unspecified);

    assert_eq!(classify_param_nature_generic("endpointUrl", None), Some(ParameterNature::UrlOrRoute));
    assert_eq!(classify_param_nature_generic("connectionString", None), Some(ParameterNature::ConnectionString));
    assert_eq!(classify_param_nature_generic("outputPath", None), Some(ParameterNature::FilePath));
    assert_eq!(classify_param_nature_generic("topicName", None), Some(ParameterNature::TopicOrQueue));
    assert_eq!(classify_param_nature_generic("apiKey", None), Some(ParameterNature::SecretOrHeader));
    assert_eq!(classify_param_nature_generic("cacheKey", None), Some(ParameterNature::CacheKey));
    assert_eq!(classify_param_nature_generic("count", Some("int")), None);

    assert!(!is_non_primitive_type("string"));
    assert!(!is_non_primitive_type("i64"));
    assert!(is_non_primitive_type("OrderDto"));

    assert!(is_generic_orm_database_name("Prisma"));
    assert!(is_generic_orm_database_name("EntityFramework"));
    assert!(!is_generic_orm_database_name("orders_prod"));

    assert_eq!(infer_db_engine_from_package("Npgsql.EntityFrameworkCore.PostgreSQL"), Some(DatabaseEngineKind::PostgreSql));
    assert_eq!(infer_db_engine_from_package("ioredis"), Some(DatabaseEngineKind::Redis));
    assert_eq!(infer_db_engine_from_package("mongoose"), Some(DatabaseEngineKind::MongoDb));
    assert_eq!(infer_db_engine_from_package("lodash"), None);

    assert!(is_frontend_app_package("react-dom"));
    assert!(is_frontend_app_package("@angular/core"));
    assert!(!is_frontend_app_package("react"));
    assert!(!is_frontend_app_package("express"));

    assert!(is_worker_project_type("WorkerService"));
    assert!(is_worker_project_type("aws-lambda"));
    assert!(!is_worker_project_type("ClassLibrary"));

    assert_eq!(classify_entrypoint_role("http-server"), EntryPointRole::ServiceBootstrap);
    assert_eq!(classify_entrypoint_role("react_root"), EntryPointRole::FrontendApp);
    assert_eq!(classify_entrypoint_role("vue_root"), EntryPointRole::FrontendApp);
    assert_eq!(classify_entrypoint_role("angular_bootstrap"), EntryPointRole::FrontendApp);
    assert_eq!(classify_entrypoint_role("frontend_mount"), EntryPointRole::FrontendApp);
    assert_eq!(classify_entrypoint_role("vite_config"), EntryPointRole::FrontendApp);
    assert_eq!(classify_entrypoint_role("build_config"), EntryPointRole::Other);
    assert_eq!(classify_entrypoint_role("scheduled-job"), EntryPointRole::Worker);
    assert_eq!(classify_entrypoint_role("main-method"), EntryPointRole::Cli);
    assert_eq!(classify_entrypoint_role("library-init"), EntryPointRole::Other);

    assert_eq!(infer_cloud_provider_for_database(Some(DatabaseEngineKind::DynamoDb), ""), Some("AWS"));
    assert_eq!(infer_cloud_provider_for_database(Some(DatabaseEngineKind::BigQuery), ""), Some("GCP"));
    assert_eq!(infer_cloud_provider_for_database(Some(DatabaseEngineKind::CosmosDb), ""), Some("Azure"));
    assert_eq!(infer_cloud_provider_for_external("https://my-bucket.s3.amazonaws.com/x"), Some("AWS"));
    assert_eq!(infer_cloud_provider_for_external("https://storage.googleapis.com/b"), Some("GCP"));
    assert_eq!(infer_cloud_provider_for_external("https://myacct.blob.core.windows.net/c"), Some("Azure"));

    assert!(is_executable_entrypoint_kind("main-method"));
    assert!(is_worker_package("hangfire"));
    assert!(is_worker_package("celery"));
    assert!(is_web_service_package("spring-boot-starter-web"));
    assert!(is_web_service_package("Microsoft.AspNetCore.App"));
    assert!(is_web_service_package("laravel/framework"));
    assert!(!is_web_service_package("serde"));
    assert!(is_placeholder_project_name("python-project"));
    assert!(is_placeholder_project_name("rust-crate"));
    assert!(!is_placeholder_project_name("billing-api"));
    assert!(is_infra_service_ecosystem("terraform"));
    assert!(is_job_annotation("Scheduled"));
    assert!(is_job_base_type("BackgroundService"));
    assert!(ce_semantics::dotnet::CSharpSemantics.requires_live_uast());
    assert!(ce_semantics::python::PythonLanguageSemantics.requires_live_uast());
    assert!(ce_semantics::js::TypeScriptSemantics.requires_live_uast());
    assert!(ce_semantics::rust::RustLangSemantics.requires_live_uast());
    assert!(ce_semantics::go::GoLangSemantics.requires_live_uast());
    assert!(ce_semantics::ruby::RubyLangSemantics.requires_live_uast());
    assert!(ce_semantics::infra::TerraformSemantics.requires_live_uast());
    assert!(!ce_semantics::dotnet::T4Semantics.requires_live_uast());
    assert!(!ce_semantics::infra::GherkinSemantics.requires_live_uast());
    assert!(!ce_semantics::polyglot::FortranLangSemantics.requires_live_uast());
    assert!(!DefaultLanguageSemantics(ParserId("csharp")).requires_live_uast());
}

// ===========================================================================
// 3. Deterministic IDs, HTTP Route Normalization & Canonical Edge Cases
// ===========================================================================

#[test]
fn ids_normalization_truncation_and_utf8_safety() {
    assert_eq!(ids::file_id(r".\src\api\orders.rs"), ids::file_id("src/api/orders.rs"));
    assert_eq!(ids::database_id("PostgreSQL", "PostgreSQL.orders"), ids::database_id("postgresql", "orders"));
    // Multi-byte UTF-8 name shorter/longer than engine must not panic:
    let utf8_db = ids::database_id("pg", "ж.база");
    assert!(utf8_db.starts_with("ws:db:relational:pg:"));

    // Long query IDs (>80 chars) and multiline queries get deterministic SHA-256 suffix:
    let long_sql = "SELECT a, b, c, d, e, f, g, h, i, j, k, l FROM very_long_analytics_events_table WHERE tenant_id = 1";
    let qid1 = ids::query_id("src/repo.rs", long_sql);
    let qid2 = ids::query_id("src/repo.rs", long_sql);
    assert_eq!(qid1, qid2);
    assert!(qid1.len() < long_sql.len() + 30);
    assert!(!ids::query_id("src/repo.rs", "SELECT *\nFROM users").contains('\n'));

    assert_eq!(ids::dataset_id("AWS_S3", "My-Bucket"), "ws:ds:aws_s3:my-bucket");
    assert_eq!(ids::endpoint_id("default", "GET", "/health"), "ws:ep:GET:/health");
    assert_eq!(ids::endpoint_id("api", "GET", "/health"), "ws:ep:api:GET:/health");
    assert_eq!(normalize_http_route("/api/v1/", "/orders/"), "/api/v1/orders");
    assert_eq!(normalize_http_route("", ""), "/");
}

#[test]
fn canonical_parsers_handle_empty_malformed_and_scoring_edge_cases() {
    assert_eq!(RouteCanonicalParser::parse("", RouteDialect::Auto, None).canonical_template, "/");
    assert_eq!(RouteCanonicalParser::parse("   ", RouteDialect::Auto, None).canonical_template, "/");
    assert_eq!(TopicCanonicalParser::parse("", TopicDialect::Auto).canonical_template, "topic:");
    assert_eq!(TableCanonicalParser::parse("", TableDialect::Auto, None).canonical_template, "table:");
    assert_eq!(DsnCanonicalParser::parse("", DsnDialect::Auto, None).canonical_template, "dsn://");
    assert_eq!(RpcCanonicalParser::parse("", RpcDialect::Auto).canonical_template, "rpc:");

    // Method match boosts score over method mismatch
    let match_score = RouteCanonicalParser::score_endpoint_match("/orders/42", Some("GET"), "/orders/{id:int}", Some("GET"));
    let mismatch_score = RouteCanonicalParser::score_endpoint_match("/orders/42", Some("POST"), "/orders/{id:int}", Some("GET"));
    assert!(match_score > mismatch_score, "match={match_score} mismatch={mismatch_score}");
    assert_eq!(RouteCanonicalParser::score_endpoint_match("/orders/42", Some("GET"), "/invoices/{id:int}", Some("GET")), 0.0);
}

// ===========================================================================
// 4. Cross-Manifest Project Resolver & Deepest-Match Ownership
// ===========================================================================

#[test]
fn project_resolver_inherits_nearest_ancestor_property_sheet_and_finds_deepest_owner() {
    let mut src = String::new();
    let mut push = |s: &str| -> SourceSlice {
        let start = src.len();
        src.push_str(s);
        let end = src.len();
        src.push(' ');
        SourceSlice::new(start, end)
    };

    // 1. Root Directory.Packages.props
    let mut props_arena = UastArena::with_capacity(8);
    let eco_dotnet = push("dotnet");
    let pkg_serilog = push("Serilog");
    let ver_serilog = push("4.0.0");
    let prop_tfm_k = push("TargetFramework");
    let prop_tfm_v = push("net9.0");
    let dep_ver_id = props_arena.alloc(
        TextSpan::EMPTY,
        NodePayload::PackageDependency {
            name: pkg_serilog,
            version: ver_serilog,
            scope: DependencyScope::Runtime,
            is_workspace_inherited: false,
        },
    );
    let build_prop_id = props_arena.alloc(
        TextSpan::EMPTY,
        NodePayload::BuildProperty {
            key: prop_tfm_k,
            value: prop_tfm_v,
        },
    );
    let dep_range = props_arena.push_children(&[dep_ver_id]);
    let prop_range = props_arena.push_children(&[build_prop_id]);
    let sheet_id = props_arena.alloc(
        TextSpan::EMPTY,
        NodePayload::PropertySheetDeclaration {
            ecosystem: eco_dotnet,
            kind: PropertySheetKind::PackageVersions,
            extends: SourceSlice::EMPTY,
            dependencies: dep_range,
            properties: prop_range,
        },
    );
    let props_kids = props_arena.push_children(&[sheet_id]);
    let props_root = props_arena.alloc(TextSpan::EMPTY, NodePayload::Document { children: props_kids });

    // 2. Child project `src/Orders/Orders.csproj` referencing Serilog without explicit version
    let mut proj_arena = UastArena::with_capacity(8);
    let proj_name = push("Orders");
    let proj_type = push("csproj");
    let pkg_serilog_ref = push("Serilog");
    let child_dep = proj_arena.alloc(
        TextSpan::EMPTY,
        NodePayload::PackageDependency {
            name: pkg_serilog_ref,
            version: SourceSlice::EMPTY,
            scope: DependencyScope::Runtime,
            is_workspace_inherited: false,
        },
    );
    let child_deps = proj_arena.push_children(&[child_dep]);
    let proj_decl = proj_arena.alloc(
        TextSpan::EMPTY,
        NodePayload::ProjectDeclaration {
            name: proj_name,
            package_name: SourceSlice::EMPTY,
            ecosystem: eco_dotnet,
            project_type: proj_type,
            role_hint: ProjectRoleHint::Service,
            is_test: false,
            dependencies: child_deps,
            project_refs: NodeRange::EMPTY,
            properties: NodeRange::EMPTY,
            entries: NodeRange::EMPTY,
        },
    );
    let proj_kids = proj_arena.push_children(&[proj_decl]);
    let proj_root = proj_arena.alloc(TextSpan::EMPTY, NodePayload::Document { children: proj_kids });

    // 3. Deeper nested test project `src/Orders/Tests/Orders.Tests.csproj`
    let mut test_arena = UastArena::with_capacity(8);
    let test_name = push("Orders.Tests");
    let test_decl = test_arena.alloc(
        TextSpan::EMPTY,
        NodePayload::ProjectDeclaration {
            name: test_name,
            package_name: SourceSlice::EMPTY,
            ecosystem: eco_dotnet,
            project_type: proj_type,
            role_hint: ProjectRoleHint::TestSuite,
            is_test: true,
            dependencies: NodeRange::EMPTY,
            project_refs: NodeRange::EMPTY,
            properties: NodeRange::EMPTY,
            entries: NodeRange::EMPTY,
        },
    );
    let test_kids = test_arena.push_children(&[test_decl]);
    let test_root = test_arena.alloc(TextSpan::EMPTY, NodePayload::Document { children: test_kids });

    let resolved = resolve_projects_from_uast(&[
        ManifestInput {
            rel_path: "Directory.Packages.props",
            source: &src,
            arena: &props_arena,
            root: props_root,
        },
        ManifestInput {
            rel_path: "src/Orders/Orders.csproj",
            source: &src,
            arena: &proj_arena,
            root: proj_root,
        },
        ManifestInput {
            rel_path: "src/Orders/Tests/Orders.Tests.csproj",
            source: &src,
            arena: &test_arena,
            root: test_root,
        },
    ]);

    assert_eq!(resolved.projects.len(), 2);
    let orders = resolved
        .projects
        .iter()
        .find(|p| p.name == "Orders")
        .expect("Orders project");
    let serilog = orders
        .dependencies
        .iter()
        .find(|d| d.name == "Serilog")
        .expect("Serilog dep");
    assert_eq!(serilog.version.as_deref(), Some("4.0.0"));
    assert!(serilog.is_workspace_inherited);
    assert_eq!(
        orders.properties.get("TargetFramework").map(String::as_str),
        Some("net9.0")
    );

    // Deepest-match ownership: file in `src/Orders/Tests/` belongs to `Orders.Tests`, not `Orders`.
    let owner_test_idx = find_deepest_owner(&resolved.projects, "src/Orders/Tests/OrderTests.cs")
        .expect("test owner");
    assert_eq!(resolved.projects[owner_test_idx].name, "Orders.Tests");
    let owner_prod_idx = find_deepest_owner(&resolved.projects, "src/Orders/Services/OrderService.cs")
        .expect("prod owner");
    assert_eq!(resolved.projects[owner_prod_idx].name, "Orders");
}

#[test]
fn m2c_lexicon_known_extensions_cloud_and_structural_validation() {
    for ext in ["tiff", "mov", "avi", "mkv", "flac", "war"] {
        assert!(
            KnownUnparsedExtensions::is_asset(ext),
            "expected .{ext} to be classified as asset"
        );
    }
    for lf in ["package-lock.json", "Cargo.lock", "pnpm-lock.yaml", "uv.lock", "pdm.lock"] {
        assert!(KnownUnparsedExtensions::is_lockfile(lf));
    }

    for ce1_tok in [
        "GlobalBindingsLookup",
        "OverloadedFileScopedSymbols",
        "ProjectsInDepGraph",
        "GlobalProjectDependencies",
        "FileScopedSymbols",
        "KnownFiles",
        "AllRelationships",
        "AllTrees",
    ] {
        assert!(
            !default_vocab::UNPARTITIONED_GLOBAL_TOKENS.contains(&ce1_tok),
            "CE1 token '{ce1_tok}' must be purged from UNPARTITIONED_GLOBAL_TOKENS"
        );
    }
    assert!(default_vocab::UNPARTITIONED_GLOBAL_TOKENS.contains(&"WorkspaceFiles"));

    assert_eq!(infer_cloud_provider_for_external("https://workers.dev/api"), Some("Cloudflare"));
    assert_eq!(infer_cloud_provider_for_external("sk_live_abc123"), Some("Stripe"));
    assert_eq!(infer_cloud_provider_for_external("https://my.supabase.co"), Some("Supabase"));

    assert_eq!(RouteParamType::parse("int64"), RouteParamType::Int);
    assert_eq!(RouteParamType::parse("Guid"), RouteParamType::Uuid);
    assert_eq!(RouteParamType::parse("boolean"), RouteParamType::Bool);
    assert_eq!(RouteParamType::parse("datetime"), RouteParamType::Date);
    assert_eq!(RouteParamType::parse("slug"), RouteParamType::String);
    assert_eq!(RouteParamType::parse("catchall"), RouteParamType::WildcardPath);
    assert_eq!(RouteParamType::parse("unknown_type"), RouteParamType::Any);

    assert!(is_unresolved_template_topic("{topic}"));
    assert!(is_unresolved_template_topic("orders.${env}"));
    assert!(is_unresolved_template_topic("<topic>"));
    assert!(is_unresolved_template_topic("events.%s"));
    assert!(is_unresolved_template_topic("this.topicName"));
    assert!(!is_unresolved_template_topic("orders.created"));

    let mut pf = ParsedFile::default();
    assert!(emit_external_service_call(&mut pf, "a.ts", "fn:1", "Content-Type", "GET", "", 1).is_none());
    assert!(emit_external_service_call(&mut pf, "a.ts", "fn:1", "string", "GET", "", 1).is_none());
    assert!(emit_external_service_call(&mut pf, "a.ts", "fn:1", "", "GET", "http://0.0.0.0:8080/x", 1).is_none());
    assert!(emit_external_service_call(&mut pf, "a.ts", "fn:1", "localhost:*", "GET", "", 1).is_none());
    assert!(emit_external_service_call(&mut pf, "a.ts", "fn:1", "", "GET", "https://localhost:5001/hub", 1).is_some());
    assert!(emit_external_service_call(&mut pf, "a.ts", "fn:1", "AUTH_SVC", "GET", "cf-binding://AUTH_SVC", 1).is_some());

    assert!(ce_semantics::lexicon::is_bool_or_null_literal_token("NaN"));
    assert!(!ce_semantics::lexicon::is_bool_or_null_literal_token("active"));
    assert!(ce_semantics::typed_bridge::is_anonymous_policy_token("AllowAnonymous"));
    assert!(ce_semantics::typed_bridge::is_type_route_prefix_attr("RoutePrefix"));
    assert!(ce_semantics::typed_bridge::is_probe_endpoint_path("/healthz"));
    assert!(ce_semantics::typed_bridge::is_container_or_support_top_dir("Crates"));
    assert!(ce_semantics::typed_bridge::is_rust_stdlib_crate_root("proc_macro"));
    assert!(!ce_semantics::typed_bridge::is_rust_stdlib_crate_root("crate"));
    assert!(ce_semantics::typed_bridge::is_rust_intra_crate_root("crate"));
    assert!(ce_semantics::typed_bridge::is_self_or_base_receiver("@this"));
    assert!(ce_semantics::typed_bridge::is_self_or_base_receiver("Self"));

    // Dispatch vs dispatch case sensitivity + declarative Refit SDK + external noise + SQL/Domain Shard 2 helpers
    assert_eq!(
        ce_semantics::ast_common::classify_call_literal_role_full("Dispatch", "order-sync", false, false),
        "Business"
    );
    assert_eq!(
        ce_semantics::ast_common::classify_call_literal_role_full("dispatch", "order-sync", false, false),
        "Event"
    );
    assert!(
        emit_external_service_call(
            &mut pf,
            "GatewayClient.cs",
            "fn:1",
            "refit:/v1/payments/{id}",
            "GET",
            "/v1/payments/{id}",
            10,
        )
        .is_some()
    );
    assert!(ce_semantics::ast_common::is_valid_external_service_host("/bff_service"));
    assert!(!ce_semantics::ast_common::is_valid_external_service_host("metadataUrl"));
    assert!(!ce_semantics::ast_common::is_valid_external_service_host("your-org.jfrog.io"));
    assert!(ce_semantics::lexicon::is_external_service_noise("gravitee-apim-public-base-url"));
    assert!(ce_semantics::lexicon::is_external_service_noise("tokenIssuerPrefix"));
    assert!(ce_semantics::lexicon::is_external_service_noise("self._mcp_url"));
    assert!(ce_semantics::lexicon::is_external_service_noise("0.0.1"));
    assert!(ce_semantics::lexicon::is_external_service_noise("v1.2.3"));
    assert!(!ce_semantics::lexicon::is_external_service_noise("127.0.0.1"));
    assert!(!ce_semantics::lexicon::is_external_service_noise("api.stripe.com"));

    assert_eq!(ce_semantics::ir::parse_parameter_nature("SqlQuery"), Some(ParameterNature::SqlQuery));
    assert_eq!(ce_semantics::ir::parse_parameter_nature("TopicOrQueue"), Some(ParameterNature::TopicOrQueue));
    assert_eq!(ce_semantics::ir::parse_parameter_nature("Unknown"), None);

    assert!(ce_semantics::sql::is_system_catalog_schema("pg_catalog"));
    assert!(ce_semantics::sql::is_migration_history_table_name("DATABASECHANGELOG_LOCK"));
    assert!(ce_semantics::sql::is_unqualified_catalog_view_name("key_column_usage"));
    assert!(ce_semantics::sql::is_db_config_noise_suffix("PostgreSQL.driver-class-name"));
    assert!(ce_semantics::sql::is_db_config_noise_suffix("templateconnectionurl"));

    assert!(ce_semantics::lexicon::is_orm_write_verb("upsertAsync"));
    assert!(ce_semantics::lexicon::is_orm_read_verb("findByEmail"));
    assert!(ce_semantics::lexicon::is_trivial_numeric_literal("-1"));
    assert!(ce_semantics::lexicon::is_parallel_batch_call("Task", "WhenAll"));
    assert!(ce_semantics::lexicon::is_parallel_batch_callee("asyncio.gather"));
    assert!(ce_semantics::lexicon::is_loopback_host("127.0.0.1"));
    assert!(ce_semantics::lexicon::is_disallowed_loopback_host("[::1]"));
    assert!(ce_semantics::lexicon::is_generic_host_token("unknown-service"));
    assert!(ce_semantics::lexicon::is_common_tld_or_env("environment"));
    assert!(ce_semantics::lexicon::is_config_host_prefix("config"));
    assert!(ce_semantics::lexicon::is_internal_host_suffix("internal"));
    assert!(ce_semantics::lexicon::is_file_log_sink_call("WriteTo", "File"));
    assert!(ce_semantics::lexicon::is_cqrs_role_token("notification"));
    assert_eq!(
        ce_semantics::lexicon::classify_cqrs_role_tokens(["get", "orders", "query"]),
        Some(CqrsMessageRole::Query)
    );
    assert!(ce_semantics::lexicon::is_podman_compose_manifest("deploy/podman-compose.yml"));
    assert_eq!(
        ce_semantics::lexicon::classify_broker_config_kv("spring.kafka.default-topic"),
        Some(ce_semantics::lexicon::BrokerConfigKvKind::DefaultTopic {
            broker: Some(BrokerKind::Kafka)
        })
    );
    assert!(ce_semantics::lexicon::is_build_tool_script("src/gulpfile.js"));

    // Non-database connection strings (Azure Storage / Azurite, AMQP/EventBus, Service Bus)
    // must not be misclassified as SQL Server / Database nodes.
    assert!(
        classify_config_kv_entry(
            "EventsProcessor",
            "src/EventsProcessor/appsettings.Development.json",
            "azureStorageConnectionString",
            "UseDevelopmentStorage=true",
            2,
        )
        .is_none()
    );
    assert!(
        classify_config_kv_entry(
            "Api",
            "src/Api/appsettings.Development.json",
            "globalSettings.attachment.connectionString",
            "DefaultEndpointsProtocol=https;AccountName=acct;AccountKey=secret",
            10,
        )
        .is_none()
    );
    assert!(
        classify_config_kv_entry(
            "Basket.API",
            "src/Basket.API/appsettings.json",
            "ConnectionStrings.EventBus",
            "amqp://localhost",
            15,
        )
        .is_none()
    );
    assert!(
        classify_config_kv_entry(
            "Api",
            "src/Api/appsettings.json",
            "globalSettings.notificationHub.connectionString",
            "Endpoint=sb://demo.servicebus.windows.net/;SharedAccessKeyName=Root",
            20,
        )
        .is_none()
    );
    assert!(
        classify_config_kv_entry(
            "Api",
            "src/Api/appsettings.json",
            "globalSettings.storage.connectionString",
            "SECRET",
            10,
        )
        .is_none()
    );
}

#[test]
fn in_process_messaging_brokers_never_declare_static_topics_and_emit_messages_only() {
    use ce_ontology::BrokerKind;

    // 1. Invariant across major language platforms' declarative catalogs:
    //    no in-process broker (MediatR, NestJS CQRS, EventEmitter, Socket.IO) may declare
    //    a synthetic `static_topic` fallback (such as `mediatr-request`).
    let mut reg = ce_semantics::SemanticsRegistry::new();
    reg.register_platform(&ce_semantics::dotnet::DotnetSemantics)
        .register_platform(&ce_semantics::js::JsSemantics)
        .register_platform(&ce_semantics::jvm::JvmSemantics)
        .register_platform(&ce_semantics::go::GoSemantics)
        .register_platform(&ce_semantics::python::PythonSemantics)
        .register_platform(&ce_semantics::rust::RustSemantics)
        .register_platform(&ce_semantics::php::PhpSemantics);
    for (parser_id, sem) in reg.entries() {
        if let Some(ext_reg) = sem.extension_registry() {
            for ext in ext_reg.extensions() {
                for rule in ext.messaging_rules {
                    assert!(
                        !(BrokerKind::is_in_process_label(rule.broker)
                            && rule.static_topic.is_some()),
                        "In-process broker `{}` in `{}` ({}) must never define static_topic `{:?}`",
                        rule.broker,
                        ext.id,
                        parser_id.as_str(),
                        rule.static_topic
                    );
                }
            }
        }
    }

    // 2. Verify canonical BrokerKind in-process classification covers all local CQRS/event buses.
    for label in ["mediatr", "cqrs-bus", "eventemitter", "socketio", "in-memory"] {
        assert!(
            BrokerKind::is_in_process_label(label),
            "expected `{label}` to be classified as in-process"
        );
    }
    for label in ["kafka", "rabbitmq", "nats", "sqs", "sns", "gcp-pubsub", "eventbus"] {
        assert!(
            !BrokerKind::is_in_process_label(label),
            "expected `{label}` to be classified as out-of-process broker"
        );
    }
}
