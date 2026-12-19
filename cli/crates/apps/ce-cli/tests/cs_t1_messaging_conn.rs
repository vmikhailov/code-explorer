//! Port of `MessagingConnectionsTests.cs` (remaining 11 behavioral tests;
//! `AtsPubSubSampleProject` is already covered in `sample_projects_groundtruth.rs`).

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::LazyLock;
use std::sync::atomic::{AtomicU64, Ordering};

use ce_http_server::topology::build_base_architecture_topology;
use ce_indexing::{IndexOptions, IndexerV2, OwnershipIndex, ResolvedProject, SemanticsRegistry};
use ce_ontology::{NodeKind, RelationshipKind};
use ce_parser_common::CommonPlatform;
use ce_parser_dotnet::DotnetPlatform;
use ce_parser_go::GoPlatform;
use ce_parser_infra::InfraPlatform;
use ce_parser_js::JsPlatform;
use ce_parser_sdk::{ParserId, ParserRegistry};
use ce_storage::GraphStore;

struct SharedEnv {
    parsers: ParserRegistry,
    semantics: SemanticsRegistry,
}

static ENV: LazyLock<SharedEnv> = LazyLock::new(|| {
    let mut parsers = ParserRegistry::new();
    parsers.register_platform(&CommonPlatform);
    parsers.register_platform(&InfraPlatform);
    parsers.register_platform(&DotnetPlatform);
    parsers.register_platform(&JsPlatform);
    parsers.register_platform(&GoPlatform);
    let semantics = SemanticsRegistry::with_all_platforms();
    SharedEnv { parsers, semantics }
});

static NEXT_ID: AtomicU64 = AtomicU64::new(1);

struct TempWorkspace {
    root: PathBuf,
    db: PathBuf,
}

impl TempWorkspace {
    fn new(tag: &str) -> Self {
        let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
        let base = std::env::temp_dir().join(format!(
            "ce2_t1_msgconn_{tag}_{}_{}",
            std::process::id(),
            id
        ));
        std::fs::create_dir_all(&base).expect("create temp ws");
        let db = base.join(".ce_test_graph.db");
        Self { root: base, db }
    }

    fn write(&self, rel: &str, content: &str) {
        let full = self.root.join(rel);
        if let Some(parent) = full.parent() {
            std::fs::create_dir_all(parent).expect("create parent dirs");
        }
        std::fs::write(full, content).expect("write fixture file");
    }

    fn scan(&self) -> GraphStore {
        let env = &*ENV;
        let mut opts = IndexOptions::new(&self.root, &self.db);
        opts.clear = true;
        IndexerV2::new(&env.parsers, &env.semantics)
            .scan(&opts)
            .unwrap_or_else(|e| panic!("scan failed for {}: {e}", self.root.display()));
        GraphStore::open_read_only(&self.db).expect("open db")
    }
}

impl Drop for TempWorkspace {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

fn make_resolved_project(id: &str, name: &str, rel_dir: &str) -> ResolvedProject {
    ResolvedProject {
        id: id.to_owned(),
        name: name.to_owned(),
        rel_dir: rel_dir.to_owned(),
        manifest_path: if rel_dir.is_empty() {
            "App.csproj".to_owned()
        } else {
            format!("{rel_dir}/App.csproj")
        },
        ecosystem: "dotnet".to_owned(),
        project_type: "csharp".to_owned(),
        role: NodeKind::Service,
        is_test: false,
        is_aggregator: false,
        parser_id: ParserId("dotnet.csproj"),
        package_name: None,
        package_version: None,
        target_framework: None,
        packages: Vec::new(),
        produced_packages: Vec::new(),
        graph_node: None,
        syntax_node: None,
        semantic_node: None,
    }
}

#[test]
fn test_find_owning_project_with_arbitrary_workspace_prefix() {
    let idx = OwnershipIndex::build(vec![
        make_resolved_project("custom_ws:project:services/order:", "OrderService", "services/order"),
        make_resolved_project("custom_ws:project:services/billing:", "BillingService", "services/billing"),
    ]);

    let (_, order_owner) = idx
        .owner_of("services/order/Controllers/OrderController.cs")
        .expect("OrderController should belong to OrderService");
    assert_eq!(order_owner.name, "OrderService");

    let (_, billing_owner) = idx
        .owner_of("services/billing/Consumers/PaymentConsumer.cs")
        .expect("PaymentConsumer should belong to BillingService");
    assert_eq!(billing_owner.name, "BillingService");
}

#[test]
fn test_find_owning_project_root_project_fallback() {
    let idx = OwnershipIndex::build(vec![make_resolved_project(
        "ws1:project:root:",
        "RootApp",
        "",
    )]);

    let (_, owner) = idx
        .owner_of("src/Handlers/EventHandler.cs")
        .expect("src/Handlers/EventHandler.cs should fall back to root project");
    assert_eq!(owner.name, "RootApp");
}

#[test]
fn test_find_owning_project_does_not_falsely_match_foreign_files_when_single_project_passed() {
    let idx = OwnershipIndex::build(vec![make_resolved_project(
        "ws:project:adhub/adhub-cf-worker:",
        "adhub-cf-worker",
        "adhub/adhub-cf-worker",
    )]);

    let owner = idx.owner_of("cpm-streaming-aggregator/internal/repository/clickhouse_analytics.go");
    assert!(
        owner.is_none(),
        "Foreign files outside project directory must not match just because single project exists, got: {owner:?}"
    );
}

#[test]
fn test_find_owning_project_does_not_match_package_nodes_even_with_root_project() {
    let ws = TempWorkspace::new("pkg_no_owner");
    let store = GraphStore::open(&ws.db).expect("open writable store");
    let proj_k = NodeKind::Project.id();
    let pkg_k = NodeKind::Package.id();
    let dep_k = RelationshipKind::DependsOn.id();
    store
        .seed_test_sql(&format!(
            "INSERT INTO nodes (nid, id, kind, name, path, file_path, properties) VALUES
              (1, 'ws:project:root:', {proj_k}, 'RootApp', '', '', jsonb('{{\"role\":\"App\",\"is_library\":\"false\"}}')),
              (2, 'ws:pkg:gradle:com.android.tools:desugar_jdk_libs', {pkg_k}, 'desugar_jdk_libs', '', '', jsonb('{{\"ecosystem\":\"gradle\"}}'));
             INSERT INTO edges (from_id, to_id, kind, properties) VALUES
              (1, 2, {dep_k}, jsonb('{{}}'));"
        ))
        .expect("seed pkg test");

    let graph = build_base_architecture_topology(&store, &ws.root, true, true, false)
        .expect("build_base_architecture_topology");
    let pkg_node = graph
        .nodes
        .iter()
        .find(|n| n.id == "ws:pkg:gradle:com.android.tools:desugar_jdk_libs")
        .expect("Package node must remain a Package, not absorbed into RootApp");
    assert_eq!(pkg_node.kind, "Package");
    assert!(
        graph
            .edges
            .iter()
            .any(|e| e.source == "ws:project:root:" && e.target == pkg_node.id && e.category == "library"),
        "Package edge must remain a library dependency, not self-owned"
    );
}

#[test]
fn test_find_owning_project_does_not_match_external_services_even_with_root_project() {
    let ws = TempWorkspace::new("ext_no_owner");
    let store = GraphStore::open(&ws.db).expect("open writable store");
    let proj_k = NodeKind::Project.id();
    let ext_k = NodeKind::ExternalService.id();
    let svc_call_k = RelationshipKind::ServiceCall.id();
    store
        .seed_test_sql(&format!(
            "INSERT INTO nodes (nid, id, kind, name, path, file_path, properties) VALUES
              (1, 'ws:project:root:', {proj_k}, 'RootApp', '', '', jsonb('{{\"role\":\"App\",\"is_library\":\"false\"}}')),
              (2, 'ws:externalservice:http:api.stripe.com', {ext_k}, 'api.stripe.com', '', '', jsonb('{{\"protocol\":\"http\"}}'));
             INSERT INTO edges (from_id, to_id, kind, properties) VALUES
              (1, 2, {svc_call_k}, jsonb('{{}}'));"
        ))
        .expect("seed ext service");

    let graph = build_base_architecture_topology(&store, &ws.root, true, true, false)
        .expect("build_base_architecture_topology");
    let ext_node = graph
        .nodes
        .iter()
        .find(|n| n.name == "api.stripe.com")
        .expect("ExternalService api.stripe.com must remain separate from RootApp");
    assert_eq!(ext_node.kind, "ExternalService");
    assert_ne!(ext_node.id, "ws:project:root:");
}

#[test]
fn test_find_matching_service_project_rejects_app_and_api_keywords() {
    let ws = TempWorkspace::new("reject_app_api");
    ws.write("flutter/android/app/build.gradle", "plugins { id 'com.android.application' }\n");
    ws.write("backend/package.json", r#"{"name": "Backend"}"#);
    ws.write(
        "backend/client.ts",
        r#"
import axios from 'axios';
export async function ping() {
    await axios.get('http://app/health');
    await axios.get('http://api/status');
}
"#,
    );
    let store = ws.scan();

    let empty = BTreeMap::new();
    let ext_names: Vec<String> = store
        .execute_cypher("MATCH (e:ExternalService) RETURN e.name", &empty)
        .expect("query ExternalService")
        .rows
        .iter()
        .map(|r| match &r[0] {
            serde_json::Value::String(s) => s.clone(),
            other => other.to_string(),
        })
        .collect();
    assert!(
        !ext_names.iter().any(|n| n.eq_ignore_ascii_case("app")),
        "Garbage keyword 'app' must be rejected as ExternalService, got: {ext_names:?}"
    );
    let proj_deps = store
        .execute_cypher(
            "MATCH (p1:Project)-[:DEPENDS_ON|SERVICE_CALL]->(p2:Project) RETURN p1.name, p2.name",
            &empty,
        )
        .expect("query project deps")
        .rows
        .len();
    assert_eq!(
        proj_deps, 0,
        "Keyword 'app'/'api' external calls must never link Backend to HearAI/app project"
    );
}

#[test]
fn test_normalize_edges_preserves_incoming_and_outgoing_messaging() {
    let ws = TempWorkspace::new("norm_msg_edges");
    let store = GraphStore::open(&ws.db).expect("open writable store");
    let proj_k = NodeKind::Project.id();
    let topic_k = NodeKind::Topic.id();
    let trig_k = RelationshipKind::Triggers.id();
    let pub_k = RelationshipKind::PublishesTo.id();
    store
        .seed_test_sql(&format!(
            "INSERT INTO nodes (nid, id, kind, name, path, file_path, properties) VALUES
              (1, 'ws:project:svc:', {proj_k}, 'OrderService', 'services/order', 'services/order', jsonb('{{\"role\":\"Service\",\"is_library\":\"false\"}}')),
              (2, 'ws:topic:in', {topic_k}, 'orders.in', '', '', jsonb('{{\"broker_type\":\"kafka\"}}')),
              (3, 'ws:topic:out', {topic_k}, 'orders.out', '', '', jsonb('{{\"broker_type\":\"kafka\"}}'));
             INSERT INTO edges (from_id, to_id, kind, properties) VALUES
              (2, 1, {trig_k}, jsonb('{{}}')),
              (1, 3, {pub_k}, jsonb('{{}}'));"
        ))
        .expect("seed msg edges");

    let graph = build_base_architecture_topology(&store, &ws.root, true, true, false)
        .expect("build_base_architecture_topology");

    let in_edge = graph
        .edges
        .iter()
        .find(|e| e.source == "ws:topic:in" && e.target == "ws:project:svc:")
        .expect("incoming Topic -> Project edge");
    assert_eq!(in_edge.category, "messaging");
    assert_eq!(in_edge.kind, "SUBSCRIBED_BY");
    assert_eq!(
        in_edge.props.get("dependency_type").map(String::as_str),
        Some("messaging")
    );

    let out_edge = graph
        .edges
        .iter()
        .find(|e| e.source == "ws:project:svc:" && e.target == "ws:topic:out")
        .expect("outgoing Project -> Topic edge");
    assert_eq!(out_edge.category, "messaging");
    assert_eq!(out_edge.kind, "PUBLISHES_TO");
    assert_eq!(
        out_edge.props.get("dependency_type").map(String::as_str),
        Some("messaging")
    );
}

#[test]
fn test_normalize_edges_package_dependency_always_classified_as_library() {
    let ws = TempWorkspace::new("norm_pkg_lib");
    let store = GraphStore::open(&ws.db).expect("open writable store");
    let proj_k = NodeKind::Project.id();
    let pkg_k = NodeKind::Package.id();
    let dep_k = RelationshipKind::DependsOn.id();
    store
        .seed_test_sql(&format!(
            "INSERT INTO nodes (nid, id, kind, name, path, file_path, properties) VALUES
              (1, 'ws:p:app', {proj_k}, 'App', 'app', 'app', jsonb('{{\"role\":\"Service\",\"is_library\":\"false\"}}')),
              (2, 'ws:pkg:1', {pkg_k}, 'pkg1', '', '', jsonb('{{}}')),
              (3, 'ws:pkg:2', {pkg_k}, 'pkg2', '', '', jsonb('{{}}')),
              (4, 'ws:p:lib', {proj_k}, 'SharedLib', 'lib', 'lib', jsonb('{{\"role\":\"Library\",\"is_library\":\"true\"}}')),
              (5, 'ws:p:pkgproj', {proj_k}, 'PkgProj', 'pkgproj', 'pkgproj', jsonb('{{\"role\":\"Service\",\"is_library\":\"false\"}}'));
             INSERT INTO edges (from_id, to_id, kind, properties) VALUES
              (1, 2, {dep_k}, jsonb('{{}}')),
              (1, 3, {dep_k}, jsonb('{{\"dependency_type\":\"service_call\"}}')),
              (1, 4, {dep_k}, jsonb('{{}}')),
              (1, 5, {dep_k}, jsonb('{{\"dependency_type\":\"package\"}}'));"
        ))
        .expect("seed pkg/lib edges");

    let graph = build_base_architecture_topology(&store, &ws.root, true, true, false)
        .expect("build_base_architecture_topology");

    for target in ["ws:pkg:1", "ws:pkg:2", "ws:p:lib", "ws:p:pkgproj"] {
        let e = graph
            .edges
            .iter()
            .find(|e| e.source == "ws:p:app" && e.target == target)
            .unwrap_or_else(|| panic!("missing edge to {target}"));
        assert_eq!(e.category, "library", "target {target} must be library category");
        assert_eq!(
            e.props.get("dependency_type").map(String::as_str),
            Some("library"),
            "target {target} dependency_type must be library"
        );
        // C# `MessagingConnectionsTests.cs` (`Test_NormalizeEdges_PackageDependency_AlwaysClassifiedAsLibrary`)
        // tested the private `PostIndexAnalyzer.NormalizeEdgeCategory` helper directly (`"DEPENDS_ON"`),
        // whereas `build_base_architecture_topology` (matching C# `ArchitectureViewEngine.Subgraphs.cs:207`)
        // maps all `category == "library"` edges to `kind == "LIBRARY"` (see also `cs_t1_cross_project_pkg.rs`).
        assert_eq!(e.kind, "LIBRARY", "target {target} kind must be LIBRARY in topology graph");
    }
}

#[test]
fn test_normalize_edges_unidentified_dependency_fallback_does_not_masquerade_as_service_call() {
    let ws = TempWorkspace::new("norm_unidentified");
    let store = GraphStore::open(&ws.db).expect("open writable store");
    let proj_k = NodeKind::Project.id();
    let dep_k = RelationshipKind::DependsOn.id();
    store
        .seed_test_sql(&format!(
            "INSERT INTO nodes (nid, id, kind, name, path, file_path, properties) VALUES
              (1, 'ws:p:a', {proj_k}, 'SvcA', 'a', 'a', jsonb('{{\"role\":\"Service\",\"is_library\":\"false\"}}')),
              (2, 'ws:p:b', {proj_k}, 'SvcB', 'b', 'b', jsonb('{{\"role\":\"Service\",\"is_library\":\"false\"}}'));
             INSERT INTO edges (from_id, to_id, kind, properties) VALUES
              (1, 2, {dep_k}, jsonb('{{}}'));"
        ))
        .expect("seed unidentified dep");

    let graph = build_base_architecture_topology(&store, &ws.root, true, true, false)
        .expect("build_base_architecture_topology");

    let edge = graph
        .edges
        .iter()
        .find(|e| e.source == "ws:p:a" && e.target == "ws:p:b")
        .expect("SvcA -> SvcB edge");
    assert_eq!(edge.category, "unidentified_dependency");
    assert_eq!(
        edge.props.get("dependency_type").map(String::as_str),
        Some("unidentified_dependency")
    );
    assert_eq!(edge.kind, "DEPENDS_ON");
}

#[test]
fn test_lift_transitive_semantic_relations_inbound_and_outbound_messaging_through_library() {
    let ws = TempWorkspace::new("lift_msg_lib");
    let store = GraphStore::open(&ws.db).expect("open writable store");
    let proj_k = NodeKind::Project.id();
    let topic_k = NodeKind::Topic.id();
    let dep_k = RelationshipKind::DependsOn.id();
    let sub_k = RelationshipKind::SubscribesTo.id();
    let pub_k = RelationshipKind::PublishesTo.id();
    store
        .seed_test_sql(&format!(
            "INSERT INTO nodes (nid, id, kind, name, path, file_path, properties) VALUES
              (1, 'service1', {proj_k}, 'OrderService', 'services/order', 'services/order', jsonb('{{\"role\":\"Service\",\"is_library\":\"false\"}}')),
              (2, 'lib1', {proj_k}, 'OrderCommonLib', 'libs/order-common', 'libs/order-common', jsonb('{{\"role\":\"SharedLibrary\",\"is_library\":\"true\"}}')),
              (3, 'inTopic', {topic_k}, 'inTopic', '', '', jsonb('{{\"broker_type\":\"kafka\"}}')),
              (4, 'outTopic', {topic_k}, 'outTopic', '', '', jsonb('{{\"broker_type\":\"kafka\"}}'));
             INSERT INTO edges (from_id, to_id, kind, properties) VALUES
              (1, 2, {dep_k}, jsonb('{{}}')),
              (3, 2, {sub_k}, jsonb('{{}}')),
              (2, 4, {pub_k}, jsonb('{{}}'));"
        ))
        .expect("seed lift msg");

    let graph = build_base_architecture_topology(&store, &ws.root, true, true, false)
        .expect("build_base_architecture_topology");

    let lifted_in = graph
        .edges
        .iter()
        .find(|e| e.source == "service1" && e.target == "inTopic" && e.kind == "SUBSCRIBES_TO")
        .expect("inbound message lifted to service as SUBSCRIBES_TO");
    assert_eq!(
        lifted_in.props.get("semantic_lifted").map(String::as_str),
        Some("true")
    );

    let lifted_out = graph
        .edges
        .iter()
        .find(|e| e.source == "service1" && e.target == "outTopic" && e.kind == "PUBLISHES_TO")
        .expect("outbound message lifted to service as PUBLISHES_TO");
    assert_eq!(
        lifted_out.props.get("semantic_lifted").map(String::as_str),
        Some("true")
    );
}

#[test]
fn test_materialize_direct_project_relationships_published_by_and_subscribed_by() {
    let ws = TempWorkspace::new("materialize_pub_sub");
    ws.write(
        "services/publisher/package.json",
        r#"{"name": "PublisherService", "dependencies": {"@google-cloud/pubsub": "^4.0.0"}}"#,
    );
    ws.write(
        "services/publisher/app.ts",
        r#"
import { PubSub } from '@google-cloud/pubsub';
const ps = new PubSub();
export async function send() {
    await ps.topic('event-bus-topic').publishMessage({ json: {} });
    ps.subscription('event-journal-topic').on('message', () => {});
}
"#,
    );
    let store = ws.scan();
    let graph = build_base_architecture_topology(&store, &ws.root, true, true, false)
        .expect("build_base_architecture_topology");

    let pub_edge = graph.edges.iter().find(|e| {
        e.kind == "PUBLISHES_TO"
            && e.target.contains("event-bus-topic")
    });
    assert!(
        pub_edge.is_some(),
        "Expected project-level PUBLISHES_TO edge to event-bus-topic, got edges: {:?}",
        graph.edges
    );

    let sub_edge = graph.edges.iter().find(|e| {
        (e.kind == "SUBSCRIBES_TO" || e.kind == "SUBSCRIBED_BY")
            && (e.target.contains("event-journal-topic") || e.source.contains("event-journal-topic"))
    });
    assert!(
        sub_edge.is_some(),
        "Expected project-level SUBSCRIBES_TO/SUBSCRIBED_BY edge for event-journal-topic, got edges: {:?}",
        graph.edges
    );

    assert!(
        !graph.edges.iter().any(|e| e.kind == "TRIGGERS"),
        "Duplicate TRIGGERS edge must not be materialized on macro level, got: {:?}",
        graph.edges
    );
}
