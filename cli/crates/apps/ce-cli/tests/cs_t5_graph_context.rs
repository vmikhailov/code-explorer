//! Tier-5 GraphStore Cypher/schema integration tests and IndexerV2 integration tests
//! ported from:
//! - `GraphContextIntegrationTests.cs` (7)
//! - `IndexerIntegrationTests.cs` (6)

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use ce_indexing::{IndexOptions, IndexerV2, SemanticsRegistry};
use ce_ontology::{NodeKind, RelationshipKind, encode_node_kind, encode_rel_kind};
use ce_parser_common::CommonPlatform;
use ce_parser_dotnet::DotnetPlatform;
use ce_parser_js::JsPlatform;
use ce_parser_sdk::ParserRegistry;
use ce_storage::{CURRENT_SCHEMA_VERSION, GraphStore, StorageError};

struct SharedEnv {
    parsers: ParserRegistry,
    semantics: SemanticsRegistry,
}

static ENV: LazyLock<SharedEnv> = LazyLock::new(|| {
    let mut parsers = ParserRegistry::new();
    parsers.register_platform(&CommonPlatform);
    parsers.register_platform(&DotnetPlatform);
    parsers.register_platform(&JsPlatform);
    let semantics = SemanticsRegistry::with_all_platforms();
    SharedEnv { parsers, semantics }
});

struct TempWorkspace {
    root: PathBuf,
    db: PathBuf,
}

impl TempWorkspace {
    fn new(tag: &str) -> Self {
        let base = std::env::temp_dir().join(format!(
            "ce2_t5_gctx_{tag}_{}_{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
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

    fn scan_target(&self, target: &Path, clear: bool) -> GraphStore {
        let env = &*ENV;
        let mut opts = IndexOptions::new(target, &self.db);
        opts.clear = clear;
        IndexerV2::new(&env.parsers, &env.semantics)
            .scan(&opts)
            .unwrap_or_else(|e| panic!("scan failed for {}: {e}", target.display()));
        GraphStore::open_read_only(&self.db).expect("open db")
    }

    fn scan(&self) -> GraphStore {
        self.scan_target(&self.root, true)
    }
}

impl Drop for TempWorkspace {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

fn str_cell(val: &serde_json::Value) -> String {
    match val {
        serde_json::Value::String(s) => s.clone(),
        serde_json::Value::Null => String::new(),
        other => other.to_string(),
    }
}

fn query_rows(store: &GraphStore, cypher: &str) -> Vec<Vec<serde_json::Value>> {
    let empty = BTreeMap::new();
    store
        .execute_cypher(cypher, &empty)
        .unwrap_or_else(|e| panic!("cypher failed: {cypher}: {e}"))
        .rows
}

fn query_strings(store: &GraphStore, cypher: &str) -> Vec<String> {
    query_rows(store, cypher)
        .into_iter()
        .map(|r| str_cell(&r[0]))
        .collect()
}

fn query_count(store: &GraphStore, cypher: &str) -> i64 {
    query_rows(store, cypher)
        .first()
        .and_then(|r| r.first())
        .and_then(|v| v.as_i64())
        .unwrap_or(0)
}

fn seed_graph_context_store() -> GraphStore {
    let store = GraphStore::open_in_memory().expect("open in memory");
    let svc_k = encode_node_kind(NodeKind::Service);
    let app_k = encode_node_kind(NodeKind::App);
    let wrk_k = encode_node_kind(NodeKind::Worker);
    let cli_k = encode_node_kind(NodeKind::CliTool);
    let db_k = encode_node_kind(NodeKind::Database);
    let top_k = encode_node_kind(NodeKind::Topic);
    let ext_k = encode_node_kind(NodeKind::ExternalService);
    let lib_k = encode_node_kind(NodeKind::Library);
    let ep_k = encode_node_kind(NodeKind::Endpoint);

    let sql = format!(
        r#"
        INSERT INTO nodes (id, kind, name, path, properties) VALUES
          ('ws:s:bff', {svc_k}, 'bff', 'services/bff', jsonb('{{"language":"typescript","framework":"nestjs","role":"Service","is_library":false}}')),
          ('ws:s:billing', {svc_k}, 'billing', 'services/billing', jsonb('{{"language":"csharp","framework":"aspnetcore","role":"Service","is_library":false}}')),
          ('ws:s:inventory', {svc_k}, 'inventory', 'services/inventory', jsonb('{{"language":"csharp","framework":"aspnetcore","role":"Service","is_library":false}}')),
          ('ws:app:portal', {app_k}, 'web-portal', 'apps/portal', jsonb('{{"language":"react","app_type":"spa"}}')),
          ('ws:w:jobs', {wrk_k}, 'job-runner', 'workers/jobs', jsonb('{{"language":"dotnet","queue_type":"rabbitmq"}}')),
          ('ws:cli:ce', {cli_k}, 'ce', 'src/cli', jsonb('{{"language":"csharp","command_name":"ce"}}')),
          ('ws:db:main', {db_k}, 'main_postgres', 'databases/main', jsonb('{{"engine":"postgresql"}}')),
          ('ws:top:events', {top_k}, 'events-topic', 'kafka/events', jsonb('{{}}')),
          ('ws:ext:stripe', {ext_k}, 'stripe', 'https', jsonb('{{"category":"Payment","target":"https://stripe.com"}}')),
          ('ws:lib:ui', {lib_k}, 'ui-kit', 'libs/ui-kit', jsonb('{{"language":"typescript","is_library":true}}')),
          ('ws:ep:orders', {ep_k}, 'CreateOrder', 'controllers/Orders.cs', jsonb('{{"http_method":"POST","route":"/orders"}}'));
        "#
    );
    store.seed_test_sql(&sql).expect("seed nodes");
    store
}

// ============================================================================
// GraphContextIntegrationTests (1..7)
// ============================================================================

#[test]
fn graph_context_services_filter_and_count() {
    let store = seed_graph_context_store();
    let all = query_strings(&store, "MATCH (s:Service) RETURN s.name ORDER BY s.name");
    assert_eq!(all, vec!["bff", "billing", "inventory"]);

    let cs = query_strings(
        &store,
        "MATCH (s:Service) WHERE s.language = 'csharp' RETURN s.name ORDER BY s.name",
    );
    assert_eq!(cs, vec!["billing", "inventory"]);

    let cnt = query_count(
        &store,
        "MATCH (s:Service) WHERE s.framework = 'aspnetcore' RETURN count(s)",
    );
    assert_eq!(cnt, 2);
}

#[test]
fn graph_context_services_any_async() {
    let store = seed_graph_context_store();
    assert_eq!(
        query_count(&store, "MATCH (s:Service {name: 'bff'}) RETURN count(s)"),
        1
    );
    assert_eq!(
        query_count(
            &store,
            "MATCH (s:Service {name: 'ghost-service'}) RETURN count(s)"
        ),
        0
    );
}

#[test]
fn graph_context_query_all_entity_types() {
    let store = seed_graph_context_store();
    assert_eq!(query_strings(&store, "MATCH (n:App) RETURN n.name"), vec!["web-portal"]);
    assert_eq!(query_strings(&store, "MATCH (n:Worker) RETURN n.name"), vec!["job-runner"]);
    assert_eq!(query_strings(&store, "MATCH (n:CliTool) RETURN n.name"), vec!["ce"]);
    assert_eq!(query_strings(&store, "MATCH (n:Database) RETURN n.name"), vec!["main_postgres"]);
    assert_eq!(query_strings(&store, "MATCH (n:Topic) RETURN n.name"), vec!["events-topic"]);
    assert_eq!(query_strings(&store, "MATCH (n:ExternalService) RETURN n.name"), vec!["stripe"]);
    assert_eq!(query_strings(&store, "MATCH (n:Library) RETURN n.name"), vec!["ui-kit"]);
    assert_eq!(query_strings(&store, "MATCH (n:Endpoint) RETURN n.name"), vec!["CreateOrder"]);
}

#[test]
fn graph_context_paging_and_sorting() {
    let store = seed_graph_context_store();
    let paged = query_strings(
        &store,
        "MATCH (s:Service) RETURN s.name ORDER BY s.name SKIP 1 LIMIT 1",
    );
    assert_eq!(paged, vec!["billing"]);
}

#[test]
fn graph_context_exclude_libraries() {
    let store = seed_graph_context_store();
    let non_libs = query_strings(
        &store,
        "MATCH (s:Service) WHERE NOT coalesce(s.is_library, false) RETURN s.name",
    );
    assert_eq!(non_libs.len(), 3);
}

#[test]
fn schema_version_tracks_current_version_and_rejects_outdated() {
    let ws = TempWorkspace::new("schema_ver");
    {
        let store = GraphStore::open(&ws.db).expect("create v7 db");
        assert_eq!(store.schema_version(), CURRENT_SCHEMA_VERSION);
        store
            .seed_test_sql("PRAGMA user_version = 6;")
            .expect("downgrade user_version for test");
    }
    let err = match GraphStore::open_read_only(&ws.db) {
        Ok(_) => panic!("opening v6 DB must return OutdatedSchema error"),
        Err(e) => e,
    };
    assert!(
        matches!(
            err,
            StorageError::OutdatedSchema {
                found: 6,
                expected: CURRENT_SCHEMA_VERSION
            }
        ),
        "expected OutdatedSchema(6, 7), got: {err:?}"
    );
}

#[test]
fn schema_v7_preserves_explicit_nids_and_edges() {
    let store = GraphStore::open_in_memory().expect("open in memory");
    let svc_k = encode_node_kind(NodeKind::Service);
    let dep_k = encode_rel_kind(RelationshipKind::DependsOn);
    let sql = format!(
        "INSERT INTO nodes (nid, id, kind, name, path, properties) VALUES \
           (10, 'ws:s:alpha', {svc_k}, 'alpha', 'a', jsonb('{{}}')), \
           (50, 'ws:s:beta', {svc_k}, 'beta', 'b', jsonb('{{}}')); \
         INSERT INTO edges (from_id, to_id, kind, properties) VALUES (10, 50, {dep_k}, NULL);"
    );
    store.seed_test_sql(&sql).expect("seed explicit nids");
    let rows = query_rows(
        &store,
        "MATCH (a:Service)-[:DEPENDS_ON]->(b:Service) RETURN a.id, b.id",
    );
    assert_eq!(rows.len(), 1);
    assert_eq!(str_cell(&rows[0][0]), "ws:s:alpha");
    assert_eq!(str_cell(&rows[0][1]), "ws:s:beta");
}

// ============================================================================
// IndexerIntegrationTests (8..13)
// ============================================================================

#[test]
fn test_workspace_level_parser_dynamic_detection_and_late_binding() {
    let ws = TempWorkspace::new("idx_late_bind");
    ws.write(
        "ProjectA/ProjectA.csproj",
        r#"<Project Sdk="Microsoft.NET.Sdk"></Project>"#,
    );
    ws.write(
        "ProjectA/Client.cs",
        r#"
using System.Net.Http;
class Client {
    void Call() {
        var client = new HttpClient();
        client.GetAsync("http://localhost:8085/api/orders/charge");
    }
}
"#,
    );
    ws.write(
        "ProjectB/package.json",
        r#"{"name": "ProjectB", "dependencies": {"@nestjs/common": "^10.0.0"}}"#,
    );
    ws.write(
        "ProjectB/server.ts",
        r#"
import { Controller, Post } from '@nestjs/common';
@Controller('orders')
export class OrdersController {
    @Post('charge')
    async charge() {}
}
"#,
    );

    let store = ws.scan();
    assert_eq!(query_count(&store, "MATCH (ep:Endpoint) RETURN count(ep)"), 1);

    let exposed = query_strings(
        &store,
        "MATCH (ep:Endpoint)-[:EXPOSED_BY]->(f:Function {name: 'charge'}) RETURN ep.route",
    );
    assert!(
        exposed.iter().any(|r| r == "/orders/charge"),
        "expected /orders/charge EXPOSED_BY charge: {exposed:?}"
    );

    let late = query_strings(
        &store,
        "MATCH (src)-[:CALLS_ENDPOINT]->(ep:Endpoint) RETURN ep.route",
    );
    assert!(
        late.iter().any(|r| r == "/orders/charge"),
        "expected CALLS_ENDPOINT to /orders/charge: {late:?}"
    );
}

#[test]
fn test_type_bindings_and_calls_resolution() {
    let ws = TempWorkspace::new("idx_type_bind");
    ws.write("ProjectA/package.json", "{}");
    ws.write(
        "ProjectA/OrderService.ts",
        r#"
export class PaymentService {
    async charge() {}
}

export class OrderService {
    constructor(private paymentService: PaymentService) {}
    async process() {
        await this.paymentService.charge();
    }
}
"#,
    );

    let store = ws.scan();
    let rows = query_rows(
        &store,
        "MATCH (c:Type {name: 'PaymentService'})-[:HAS_METHOD]->(f2:Function {name: 'charge'})<-[:CALLS]-(f1:Function {name: 'process'}) RETURN f1.name, f2.name",
    );
    assert_eq!(rows.len(), 1, "expected process -> charge CALLS edge: {rows:?}");
}

#[test]
fn test_nested_projects_resolution() {
    let ws = TempWorkspace::new("idx_nested_proj");
    ws.write("ProjectA/package.json", r#"{"name": "ProjectA"}"#);
    ws.write("ProjectA/serviceA.ts", "export class ServiceA {}");
    ws.write("ProjectA/ProjectB/package.json", r#"{"name": "ProjectB"}"#);
    ws.write("ProjectA/ProjectB/serviceB.ts", "export class ServiceB {}");

    let store = ws.scan();
    let rows = query_rows(
        &store,
        "MATCH (p1:Project {name: 'ProjectA'})-[:LOCATED_IN]->(f1:Folder)-[:CONTAINS]->(f2:Folder)<-[:LOCATED_IN]-(p2:Project {name: 'ProjectB'}) RETURN p1.name, p2.name",
    );
    assert_eq!(rows.len(), 1, "expected nested folder hierarchy ProjectA -> ProjectB: {rows:?}");
}

#[test]
fn test_subtree_scan_only_scans_target_folder_and_preserves_workspace_relative_paths() {
    let ws = TempWorkspace::new("idx_subscan");
    ws.write("SubA/SubA.csproj", r#"<Project Sdk="Microsoft.NET.Sdk"></Project>"#);
    ws.write("SubA/A.cs", "public class ServiceA { public void Run() {} }");
    ws.write("SubB/SubB.csproj", r#"<Project Sdk="Microsoft.NET.Sdk"></Project>"#);
    ws.write("SubB/B.cs", "public class ServiceB { public void Execute() {} }");

    let sub_a = ws.root.join("SubA");
    let store = ws.scan_target(&sub_a, false);

    let files_a = query_strings(&store, "MATCH (f:File {name: 'A.cs'}) RETURN f.name");
    assert_eq!(files_a, vec!["A.cs"]);
    assert_eq!(
        query_count(&store, "MATCH (f:File {name: 'B.cs'}) RETURN count(f)"),
        0,
        "B.cs outside subtree target must not be scanned"
    );
}

#[test]
fn test_subtree_scan_inside_project_associates_files_with_enclosing_project() {
    let ws = TempWorkspace::new("idx_subscan_inner");
    ws.write("src/MyService/MyService.csproj", r#"<Project Sdk="Microsoft.NET.Sdk"></Project>"#);
    ws.write("src/MyService/Handlers/OrderHandler.cs", "public class OrderHandler { public void Handle() {} }");
    ws.write("src/MyService/Models/OrderModel.cs", "public class OrderModel { public string Id { get; set; } }");

    let handlers = ws.root.join("src").join("MyService").join("Handlers");
    let store = ws.scan_target(&handlers, false);

    let handlers_found = query_strings(&store, "MATCH (f:File {name: 'OrderHandler.cs'}) RETURN f.name");
    assert_eq!(handlers_found, vec!["OrderHandler.cs"]);
    assert_eq!(
        query_count(&store, "MATCH (f:File {name: 'OrderModel.cs'}) RETURN count(f)"),
        0,
        "OrderModel.cs outside Handlers subtree must not be parsed"
    );
    let projs = query_strings(&store, "MATCH (p:Project {name: 'MyService'}) RETURN p.name");
    assert_eq!(projs, vec!["MyService"], "enclosing MyService project must be discovered");
}

#[test]
fn test_subtree_clear_clears_only_specified_subfolder() {
    let ws = TempWorkspace::new("idx_subclear");
    ws.write("SubA/SubA.csproj", r#"<Project Sdk="Microsoft.NET.Sdk"></Project>"#);
    ws.write("SubA/A.cs", "public class ServiceA { public void Run() {} }");
    ws.write("SubB/SubB.csproj", r#"<Project Sdk="Microsoft.NET.Sdk"></Project>"#);
    ws.write("SubB/B.cs", "public class ServiceB { public void Execute() {} }");

    let store = ws.scan();
    assert_eq!(query_count(&store, "MATCH (f:File) WHERE f.name IN ['A.cs', 'B.cs'] RETURN count(f)"), 2);
    drop(store);

    // Remove SubA on disk and incremental rescan -> A.cs cleared, B.cs preserved
    std::fs::remove_dir_all(ws.root.join("SubA")).expect("remove SubA");
    let store2 = ws.scan_target(&ws.root, false);
    assert_eq!(query_count(&store2, "MATCH (f:File {name: 'A.cs'}) RETURN count(f)"), 0);
    assert_eq!(query_count(&store2, "MATCH (f:File {name: 'B.cs'}) RETURN count(f)"), 1);
}
