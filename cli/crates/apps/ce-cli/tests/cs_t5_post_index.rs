//! Tier-5 post-index derived edges (`TRANSITIVELY_CALLS`, `ATTRIBUTED_TO`, `external_apis`)
//! and late-binding / endpoint-scoring engine tests ported from:
//! - `PostIndexAnalyzerTests.cs` (8)
//! - `EndpointScoringEngineTests.cs` (8)

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::LazyLock;
use std::time::Instant;

use ce_analysis::AnalysisService;
use ce_indexing::graph::WorkGraph;
use ce_indexing::graph::scratch::AnalysisScratch;
use ce_indexing::passes::derived_edges::DerivedEdgesPass;
use ce_indexing::passes::late_binding::LateBindingPass;
use ce_indexing::passes::{GraphPass, PassContext};
use ce_indexing::{IndexOptions, IndexerV2, SemanticsRegistry};
use ce_ontology::{
    DatabaseProps, EdgeData, EndpointProps, EndpointProtocol, EndpointVerb, ExternalServiceProps,
    FunctionProps, GraphNode, NodeData, NodeKind, ProjectProps, QueryProps, RelationshipKind,
    TargetRefKind,
};
use ce_parser_common::CommonPlatform;
use ce_parser_dotnet::DotnetPlatform;
use ce_parser_js::JsPlatform;
use ce_parser_sdk::ParserRegistry;
use ce_storage::GraphStore;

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
            "ce2_t5_post_{tag}_{}_{}",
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

fn str_cell(val: &serde_json::Value) -> String {
    match val {
        serde_json::Value::String(s) => s.clone(),
        serde_json::Value::Null => String::new(),
        other => other.to_string(),
    }
}

fn query_pairs(store: &GraphStore, cypher: &str) -> Vec<(String, String)> {
    let empty = BTreeMap::new();
    store
        .execute_cypher(cypher, &empty)
        .unwrap_or_else(|e| panic!("cypher failed: {cypher}: {e}"))
        .rows
        .iter()
        .map(|r| (str_cell(&r[0]), str_cell(&r[1])))
        .collect()
}

fn all_alive_edges(g: &WorkGraph) -> Vec<(String, String, RelationshipKind)> {
    let mut out = Vec::new();
    for n in g.alive_nodes() {
        for e in g.out_edges(n) {
            if e.alive {
                out.push((g.node(e.from).id.clone(), g.node(e.to).id.clone(), e.kind));
            }
        }
    }
    out
}

fn run_derived_edges(graph: &mut WorkGraph) {
    let mut scratch = AnalysisScratch::default();
    let opts = IndexOptions::new(".", "test.db");
    let mut ctx = PassContext {
        graph,
        scratch: &mut scratch,
        parsers: &ENV.parsers,
        semantics: &ENV.semantics,
        options: &opts,
    };
    DerivedEdgesPass.run(&mut ctx);
}

fn run_late_binding(graph: &mut WorkGraph) {
    let mut scratch = AnalysisScratch::default();
    let opts = IndexOptions::new(".", "test.db");
    let mut ctx = PassContext {
        graph,
        scratch: &mut scratch,
        parsers: &ENV.parsers,
        semantics: &ENV.semantics,
        options: &opts,
    };
    LateBindingPass.run(&mut ctx);
}

fn seed_post_index_graph() -> WorkGraph {
    let mut g = WorkGraph::new();
    let (proj, _) = g.add_node_or_get(GraphNode::new(
        "1:project:main",
        "MainProject",
        NodeData::Project(ProjectProps::default()),
    ));
    let (ep, _) = g.add_node_or_get(GraphNode::new(
        "1:ep:create_order",
        "POST:/orders",
        NodeData::Endpoint(EndpointProps {
            protocol: EndpointProtocol::Rest,
            http_method: EndpointVerb::Post,
            route: "/orders".to_owned(),
            framework: None,
            project_name: Some("MainProject".to_owned()),
            is_spec_contract: false,
            line: 10,
            ..Default::default()
        }),
    ));
    let (fn_ctrl, _) = g.add_node_or_get(GraphNode::new(
        "1:fn:order_controller",
        "CreateOrder",
        NodeData::Function(FunctionProps::default()),
    ));
    let (fn_svc, _) = g.add_node_or_get(GraphNode::new(
        "1:fn:order_service",
        "ProcessOrder",
        NodeData::Function(FunctionProps::default()),
    ));
    let (fn_repo, _) = g.add_node_or_get(GraphNode::new(
        "1:fn:repo",
        "SaveOrder",
        NodeData::Function(FunctionProps::default()),
    ));
    let (sink_stripe, _) = g.add_node_or_get(GraphNode::new(
        "1:sink:stripe",
        "api.stripe.com",
        NodeData::ExternalService(ExternalServiceProps {
            target: "https://api.stripe.com/v1/charges".to_owned(),
            service_name: Some("api.stripe.com".to_owned()),
            ..Default::default()
        }),
    ));
    let (sink_pg, _) = g.add_node_or_get(GraphNode::new(
        "1:sink:postgres",
        "orders_db",
        NodeData::Database(DatabaseProps::default()),
    ));
    let (sink_qry, _) = g.add_node_or_get(GraphNode::new(
        "1:sink:select_query",
        "SELECT * FROM orders",
        NodeData::Query(QueryProps {
            operation: "SELECT".to_owned(),
            sql_hash: "h1".to_owned(),
            raw_sql_preview: Some("SELECT * FROM orders".to_owned()),
            line: 25,
        }),
    ));

    g.set_owner(ep, None, Some(proj), 0);
    g.set_owner(fn_ctrl, None, Some(proj), 0);
    g.set_owner(fn_svc, None, Some(proj), 0);
    g.set_owner(fn_repo, None, Some(proj), 0);

    g.add_edge(proj, ep, RelationshipKind::Contains, EdgeData::None);
    g.add_edge(ep, fn_ctrl, RelationshipKind::ExposedBy, EdgeData::None);
    g.add_edge(fn_ctrl, fn_svc, RelationshipKind::Calls, EdgeData::None);
    g.add_edge(fn_svc, sink_stripe, RelationshipKind::UsesApi, EdgeData::None);
    g.add_edge(fn_svc, fn_repo, RelationshipKind::Calls, EdgeData::None);
    g.add_edge(fn_repo, sink_pg, RelationshipKind::UsesDb, EdgeData::None);
    g.add_edge(fn_repo, sink_qry, RelationshipKind::QueriesDb, EdgeData::None);
    // Self-loop cycle
    g.add_edge(fn_svc, fn_svc, RelationshipKind::Calls, EdgeData::None);

    g
}

// ============================================================================
// PostIndexAnalyzerTests (1..8)
// ============================================================================

#[test]
fn post_index_analyzer_computes_transitively_calls_and_attributed_to_correctly() {
    let mut g = seed_post_index_graph();
    run_derived_edges(&mut g);

    let edges = all_alive_edges(&g);
    let tc_edges: Vec<(String, String)> = edges
        .iter()
        .filter(|(_, _, k)| *k == RelationshipKind::TransitivelyCalls)
        .map(|(f, t, _)| (f.clone(), t.clone()))
        .collect();
    assert_eq!(
        tc_edges.len(),
        8,
        "expected 8 TRANSITIVELY_CALLS edges across 3 sinks and 3 callers, got: {tc_edges:?}"
    );
    assert!(tc_edges.contains(&("1:sink:stripe".to_owned(), "1:fn:order_controller".to_owned())));
    assert!(tc_edges.contains(&("1:sink:postgres".to_owned(), "1:fn:order_controller".to_owned())));
    assert!(tc_edges.contains(&("1:sink:select_query".to_owned(), "1:fn:order_controller".to_owned())));
    assert!(tc_edges.contains(&("1:sink:stripe".to_owned(), "1:fn:order_service".to_owned())));
    assert!(tc_edges.contains(&("1:sink:postgres".to_owned(), "1:fn:order_service".to_owned())));
    assert!(tc_edges.contains(&("1:sink:select_query".to_owned(), "1:fn:order_service".to_owned())));
    assert!(tc_edges.contains(&("1:sink:postgres".to_owned(), "1:fn:repo".to_owned())));
    assert!(tc_edges.contains(&("1:sink:select_query".to_owned(), "1:fn:repo".to_owned())));

    let attr_edges: Vec<(String, String)> = edges
        .iter()
        .filter(|(_, _, k)| *k == RelationshipKind::AttributedTo)
        .map(|(f, t, _)| (f.clone(), t.clone()))
        .collect();
    assert_eq!(attr_edges.len(), 3, "expected 3 ATTRIBUTED_TO edges, got: {attr_edges:?}");
    assert!(attr_edges.contains(&("1:ep:create_order".to_owned(), "1:sink:stripe".to_owned())));
    assert!(attr_edges.contains(&("1:ep:create_order".to_owned(), "1:sink:postgres".to_owned())));
    assert!(attr_edges.contains(&("1:ep:create_order".to_owned(), "1:sink:select_query".to_owned())));

    // Idempotency: running a second time must not duplicate edges
    run_derived_edges(&mut g);
    let edges2 = all_alive_edges(&g);
    let tc_after = edges2
        .iter()
        .filter(|(_, _, k)| *k == RelationshipKind::TransitivelyCalls)
        .count();
    let attr_after = edges2
        .iter()
        .filter(|(_, _, k)| *k == RelationshipKind::AttributedTo)
        .count();
    assert_eq!(tc_after, 8);
    assert_eq!(attr_after, 3);
}

#[test]
fn benchmark_derived_edges_on_synthetic_workspace_completes_under_5s() {
    let ws = TempWorkspace::new("bench_derived");
    ws.write("package.json", r#"{"name": "bench-app", "dependencies": {"@nestjs/core": "^10.0.0", "axios": "^1.0.0"}}"#);
    ws.write(
        "src/app.ts",
        r#"
import { Controller, Get } from '@nestjs/common';
import axios from 'axios';
@Controller('orders')
export class OrdersController {
    @Get() async list() { return this.fetch(); }
    async fetch() { return axios.get('https://api.stripe.com/v1/charges'); }
}
"#,
    );
    let t0 = Instant::now();
    let store = ws.scan();
    let elapsed = t0.elapsed();
    assert!(
        elapsed.as_millis() < 5000,
        "scan + post-index derived edges took {}ms",
        elapsed.as_millis()
    );
    let tc = query_pairs(
        &store,
        "MATCH (s)-[:TRANSITIVELY_CALLS]->(f:Function) RETURN s.name, f.name",
    );
    assert!(!tc.is_empty(), "expected TRANSITIVELY_CALLS edges in DB");
}

#[test]
fn benchmark_architecture_map_on_temp_db() {
    let ws = TempWorkspace::new("bench_arch_map");
    ws.write("package.json", r#"{"name": "arch-app", "dependencies": {"@nestjs/core": "^10.0.0"}}"#);
    ws.write(
        "src/app.ts",
        "import { Controller, Get } from '@nestjs/common'; @Controller('ping') export class Ping { @Get() ok() { return 'ok'; } }",
    );
    let store = ws.scan();
    let t0 = Instant::now();
    let map = AnalysisService::new(&store)
        .architecture_map(None)
        .expect("architecture_map");
    assert!(t0.elapsed().as_millis() < 5000);
    assert!(!map.projects.is_empty());
}

#[test]
fn post_index_analyzer_analyze_pure_in_memory_computes_expected_graph() {
    let mut g = seed_post_index_graph();
    run_derived_edges(&mut g);

    let edges = all_alive_edges(&g);
    let tc_count = edges
        .iter()
        .filter(|(_, _, k)| *k == RelationshipKind::TransitivelyCalls)
        .count();
    let attr_count = edges
        .iter()
        .filter(|(_, _, k)| *k == RelationshipKind::AttributedTo)
        .count();
    assert_eq!(tc_count, 8);
    assert_eq!(attr_count, 3);
}

#[test]
fn deduplicate_project_nodes_removes_duplicates_when_canonical_exists() {
    let ws = TempWorkspace::new("dedup_proj_canon");
    ws.write(
        "src/app/App.csproj",
        r#"<Project Sdk="Microsoft.NET.Sdk"><PropertyGroup><TargetFramework>net8.0</TargetFramework></PropertyGroup></Project>"#,
    );
    ws.write("src/app/Program.cs", "class Program { static void Main() {} }");
    let store = ws.scan();
    let rows = store
        .execute_cypher("MATCH (p:Project) RETURN p.id", &BTreeMap::new())
        .expect("cypher")
        .rows;
    assert_eq!(rows.len(), 1, "must emit exactly 1 canonical Project node, got: {rows:?}");
}

#[test]
fn deduplicate_project_nodes_retains_single_project_when_no_duplicate() {
    let ws = TempWorkspace::new("dedup_proj_single");
    ws.write(
        "src/legacy/Legacy.csproj",
        r#"<Project Sdk="Microsoft.NET.Sdk"><PropertyGroup><TargetFramework>net8.0</TargetFramework></PropertyGroup></Project>"#,
    );
    ws.write("src/legacy/Legacy.cs", "public class Legacy {}");
    let store = ws.scan();
    let rows = store
        .execute_cypher("MATCH (p:Project) RETURN p.name", &BTreeMap::new())
        .expect("cypher")
        .rows;
    assert_eq!(rows.len(), 1);
    assert_eq!(str_cell(&rows[0][0]), "Legacy");
}

#[test]
fn deduplicate_project_nodes_in_memory_merges_and_tombstones_duplicate() {
    let mut g = WorkGraph::new();
    let (canon, _) = g.add_node_or_get(GraphNode::new(
        "proj:csharp:src/api:Api",
        "Api",
        NodeData::Project(ProjectProps::default()),
    ));
    let (dup, _) = g.add_node_or_get(GraphNode::new(
        "ws:project:api:",
        "Api",
        NodeData::Project(ProjectProps::default()),
    ));
    assert!(g.merge_and_tombstone(dup, canon));
    assert_eq!(g.collect_kind(NodeKind::Project).len(), 1);
    assert!(g.is_alive(canon));
    assert!(!g.is_alive(dup));
}

#[test]
fn layer5_pipeline_persists_nodes_and_calls_cleanly_without_scratch_leak() {
    let ws = TempWorkspace::new("l5_persist_clean");
    ws.write("package.json", r#"{"name": "evict-app"}"#);
    ws.write(
        "src/service.ts",
        r#"
export class OrderService {
    private readonly prefix = "ORD";
    public processOrder(id: string): string {
        return this.formatId(id);
    }
    private formatId(id: string): string {
        return this.prefix + id;
    }
}
"#,
    );
    let store = ws.scan();

    let types = query_pairs(&store, "MATCH (t:Type) RETURN t.name, ''");
    assert!(types.iter().any(|(n, _)| n == "OrderService"));
    let fns = query_pairs(&store, "MATCH (f:Function) RETURN f.name, ''");
    assert!(fns.iter().any(|(n, _)| n == "processOrder"));
    assert!(fns.iter().any(|(n, _)| n == "formatId"));
    let members = query_pairs(&store, "MATCH (m:Member) RETURN m.name, ''");
    assert!(members.iter().any(|(n, _)| n == "prefix"));
    let calls = query_pairs(
        &store,
        "MATCH (a:Function {name: 'processOrder'})-[:CALLS]->(b:Function {name: 'formatId'}) RETURN a.name, b.name",
    );
    assert_eq!(calls.len(), 1);
}

// ============================================================================
// EndpointScoringEngineTests (9..16)
// ============================================================================

#[test]
fn score_project_match_exact_and_normalized_matches_resolve_service_call() {
    let ws = TempWorkspace::new("ep_score_norm");
    ws.write(
        "src/services/traffic-types/package.json",
        r#"{"name": "internal-service-traffic-types", "dependencies": {"@nestjs/core": "^10.0.0"}}"#,
    );
    ws.write(
        "src/services/traffic-types/app.ts",
        "import { Controller, Get } from '@nestjs/common'; @Controller('api/v1/types') export class T { @Get() list() {} }",
    );
    ws.write(
        "src/services/postback-partner/package.json",
        r#"{"name": "integration-service-postback-partner", "dependencies": {"@nestjs/core": "^10.0.0"}}"#,
    );
    ws.write(
        "src/services/postback-partner/app.ts",
        "import { Controller, Post } from '@nestjs/common'; @Controller('postback') export class P { @Post() send() {} }",
    );
    ws.write(
        "src/services/rule-configurator/package.json",
        r#"{"name": "internal-service-rule-configurator", "dependencies": {"@nestjs/core": "^10.0.0"}}"#,
    );
    ws.write(
        "src/services/rule-configurator/app.ts",
        "import { Controller, Get } from '@nestjs/common'; @Controller('rules') export class R { @Get() list() {} }",
    );
    ws.write(
        "src/services/caller/package.json",
        r#"{"name": "caller", "dependencies": {"axios": "^1.0.0"}}"#,
    );
    ws.write(
        "src/services/caller/client.ts",
        r#"
import axios from 'axios';
export async function callAll() {
    await axios.get('http://traffictypes/api/v1/types');
    await axios.post('http://postbackpartner/postback');
    await axios.get('http://rule-configurator.at-systems.biz/rules');
}
"#,
    );
    let store = ws.scan();
    let svc_calls = query_pairs(
        &store,
        "MATCH (a:Project {name: 'caller'})-[:SERVICE_CALL]->(b:Project) RETURN a.name, b.name",
    );
    assert!(
        svc_calls.iter().any(|(_, b)| b == "internal-service-traffic-types"),
        "expected traffictypes -> internal-service-traffic-types, got: {svc_calls:?}"
    );
    assert!(
        svc_calls.iter().any(|(_, b)| b == "integration-service-postback-partner"),
        "expected postbackpartner -> integration-service-postback-partner, got: {svc_calls:?}"
    );
    assert!(
        svc_calls.iter().any(|(_, b)| b == "internal-service-rule-configurator"),
        "expected rule-configurator.at-systems.biz -> internal-service-rule-configurator, got: {svc_calls:?}"
    );
}

#[test]
fn score_project_match_external_public_tld_rejected_as_internal() {
    let ws = TempWorkspace::new("ep_score_ext_tld");
    ws.write(
        "src/services/traffic-types/package.json",
        r#"{"name": "internal-service-traffic-types", "dependencies": {"axios": "^1.0.0"}}"#,
    );
    ws.write(
        "src/services/traffic-types/client.ts",
        r#"
import axios from 'axios';
export async function callExternal() {
    await axios.post('https://api.stripe.com/v1/charges');
    await axios.post('https://api.telegram.org/bot123/sendMessage');
}
"#,
    );
    let store = ws.scan();
    let exts = query_pairs(
        &store,
        "MATCH (e:ExternalService) RETURN e.name, e.target ORDER BY e.name",
    );
    assert!(exts.iter().any(|(n, _)| n == "api.stripe.com"));
    assert!(exts.iter().any(|(n, _)| n == "api.telegram.org"));
    let self_calls = query_pairs(
        &store,
        "MATCH (a:Project)-[:SERVICE_CALL]->(b:Project) RETURN a.name, b.name",
    );
    assert!(self_calls.is_empty(), "public external TLDs must never bind to internal projects");
}

#[test]
fn score_endpoint_match_route_template_and_method_enforces_verb() {
    let mut g = WorkGraph::new();
    let (ep_get, _) = g.add_node_or_get(GraphNode::new(
        "ep:p1:GET:/api/v1/traffic-types/:id",
        "GET:/api/v1/traffic-types/:id",
        NodeData::Endpoint(EndpointProps {
            protocol: EndpointProtocol::Rest,
            http_method: EndpointVerb::Get,
            route: "/api/v1/traffic-types/:id".to_owned(),
            framework: None,
            project_name: Some("p1".to_owned()),
            is_spec_contract: false,
            line: 10,
            ..Default::default()
        }),
    ));
    let (ext_get, _) = g.add_node_or_get(GraphNode::new(
        "ext:p2:get@5",
        "api.internal",
        NodeData::ExternalService(ExternalServiceProps {
            target: "http://api.internal/api/v1/traffic-types/123".to_owned(),
            http_method: Some(EndpointVerb::Get),
            target_kind: TargetRefKind::Concrete,
            ..Default::default()
        }),
    ));
    let (ext_post, _) = g.add_node_or_get(GraphNode::new(
        "ext:p2:post@6",
        "api.internal",
        NodeData::ExternalService(ExternalServiceProps {
            target: "http://api.internal/api/v1/traffic-types/123".to_owned(),
            http_method: Some(EndpointVerb::Post),
            target_kind: TargetRefKind::Concrete,
            ..Default::default()
        }),
    ));

    run_late_binding(&mut g);

    let bound: Vec<(NodeKind, String)> = g
        .in_edges(ep_get)
        .filter(|e| e.alive && e.kind == RelationshipKind::CallsEndpoint)
        .map(|e| (g.node(e.from).kind(), g.node(e.from).id.clone()))
        .collect();
    assert!(bound.iter().any(|(_, id)| id == "ext:p2:get@5"), "GET call must bind to GET endpoint");
    assert!(
        !bound.iter().any(|(_, id)| id == "ext:p2:post@6"),
        "POST call must NOT bind to GET endpoint: {bound:?}"
    );
    let _ = (ext_get, ext_post);
}

#[test]
fn score_project_match_short_tokens_and_generic_placeholders_rejected() {
    let ws = TempWorkspace::new("ep_score_short");
    ws.write(
        "src/services/action-scheduler/package.json",
        r#"{"name": "internal-service-action-scheduler"}"#,
    );
    ws.write("src/services/action-scheduler/index.ts", "export const ok = 1;");
    ws.write(
        "src/services/caller/package.json",
        r#"{"name": "caller", "dependencies": {"axios": "^1.0.0"}}"#,
    );
    ws.write(
        "src/services/caller/client.ts",
        r#"
import axios from 'axios';
export async function call() {
    await axios.post('http://rtb/');
    await axios.get('*');
    await axios.get('unknown-service');
}
"#,
    );
    let store = ws.scan();
    let proj_calls = query_pairs(
        &store,
        "MATCH (a:Project)-[:SERVICE_CALL]->(b:Project) RETURN a.name, b.name",
    );
    assert!(
        proj_calls.is_empty(),
        "short token 'rtb' and placeholders must not match internal projects: {proj_calls:?}"
    );
}

#[test]
fn score_project_match_workers_dev_subdomain_does_not_match_unrelated_workers() {
    let ws = TempWorkspace::new("ep_score_workers_dev");
    ws.write(
        "src/services/cf-worker/package.json",
        r#"{"name": "atscfworkers"}"#,
    );
    ws.write("src/services/cf-worker/index.ts", "export const a = 1;");
    ws.write(
        "src/services/adhub-cf-worker/wrangler.toml",
        "name = \"adhub-cf-worker\"\nmain = \"index.ts\"\n",
    );
    ws.write(
        "src/services/adhub-cf-worker/index.ts",
        "export default { fetch() { return new Response('ok'); } };",
    );
    ws.write(
        "src/services/caller/package.json",
        r#"{"name": "caller", "dependencies": {"axios": "^1.0.0"}}"#,
    );
    ws.write(
        "src/services/caller/call.ts",
        "import axios from 'axios'; export function go() { return axios.post('https://adhub-cf-worker.mikhailov-v-atsystems.workers.dev/endpoint'); }",
    );
    let store = ws.scan();
    let calls = query_pairs(
        &store,
        "MATCH (a:Project {name: 'caller'})-[:SERVICE_CALL]->(b:Project) RETURN a.name, b.name",
    );
    assert!(
        calls.iter().any(|(_, b)| b == "adhub-cf-worker"),
        "workers.dev subdomain must match adhub-cf-worker: {calls:?}"
    );
    assert!(
        !calls.iter().any(|(_, b)| b == "atscfworkers"),
        "must not match unrelated atscfworkers: {calls:?}"
    );
}

#[test]
fn match_call_relative_path_matching_internal_endpoint_binds_to_owning_project() {
    let ws = TempWorkspace::new("ep_score_rel_path");
    ws.write(
        "backend/package.json",
        r#"{"name": "hearai", "dependencies": {"@nestjs/core": "^10.0.0"}}"#,
    );
    ws.write(
        "backend/supervisor.controller.ts",
        r#"
import { Controller, Post, Get } from '@nestjs/common';
@Controller('supervisor')
export class SupervisorController {
    @Post('onboarding') onboard() {}
    @Get('children') children() {}
}
"#,
    );
    ws.write(
        "frontend/package.json",
        r#"{"name": "hearai-web", "dependencies": {"axios": "^1.0.0"}}"#,
    );
    ws.write(
        "frontend/api.ts",
        r#"
import axios from 'axios';
export function onboard(data: any) {
    return axios.post('/supervisor/onboarding', data);
}
"#,
    );
    let store = ws.scan();
    let ep_calls = query_pairs(
        &store,
        "MATCH (f:Function {name: 'onboard'})-[:CALLS_ENDPOINT]->(ep:Endpoint) RETURN f.name, ep.route",
    );
    assert!(
        ep_calls.iter().any(|(_, r)| r == "/supervisor/onboarding"),
        "relative path '/supervisor/onboarding' must bind to internal endpoint: {ep_calls:?}"
    );
    let exts = query_pairs(
        &store,
        "MATCH (e:ExternalService) WHERE e.target CONTAINS '/supervisor/onboarding' RETURN e.id, e.target",
    );
    assert!(
        exts.is_empty(),
        "relative internal path must be pruned from ExternalService: {exts:?}"
    );
}

#[test]
fn is_relative_or_internal_path_validates_paths_correctly() {
    let mut g = WorkGraph::new();
    let (fn_caller, _) = g.add_node_or_get(GraphNode::new(
        "fn:ws:call",
        "call",
        NodeData::Function(FunctionProps::default()),
    ));
    let (ep, _) = g.add_node_or_get(GraphNode::new(
        "ep:ws:POST:/supervisor/onboarding",
        "POST:/supervisor/onboarding",
        NodeData::Endpoint(EndpointProps {
            protocol: EndpointProtocol::Rest,
            http_method: EndpointVerb::Post,
            route: "/supervisor/onboarding".to_owned(),
            framework: None,
            project_name: Some("ws".to_owned()),
            is_spec_contract: false,
            line: 5,
            ..Default::default()
        }),
    ));
    let (rel_ext, _) = g.add_node_or_get(GraphNode::new(
        "ext:ws:rel@1",
        "/supervisor/onboarding",
        NodeData::ExternalService(ExternalServiceProps {
            target: "/supervisor/onboarding".to_owned(),
            http_method: Some(EndpointVerb::Post),
            target_kind: TargetRefKind::RelativeRoute,
            ..Default::default()
        }),
    ));
    let (pub_ext, _) = g.add_node_or_get(GraphNode::new(
        "ext:ws:pub@2",
        "https://api.telegram.org",
        NodeData::ExternalService(ExternalServiceProps {
            target: "https://api.telegram.org".to_owned(),
            http_method: Some(EndpointVerb::Post),
            target_kind: TargetRefKind::Concrete,
            ..Default::default()
        }),
    ));
    g.add_edge(fn_caller, rel_ext, RelationshipKind::ServiceCall, EdgeData::None);
    g.add_edge(fn_caller, pub_ext, RelationshipKind::ServiceCall, EdgeData::None);
    run_late_binding(&mut g);
    assert!(!g.is_alive(rel_ext), "relative route must be pruned after binding");
    assert!(g.is_alive(pub_ext), "absolute external URL must remain alive");
    assert!(
        g.in_edges(ep)
            .any(|e| e.alive && e.from == fn_caller && e.kind == RelationshipKind::CallsEndpoint)
    );
}

#[test]
fn is_internal_endpoint_match_detects_templated_endpoint() {
    let mut g = WorkGraph::new();
    let (fn_caller, _) = g.add_node_or_get(GraphNode::new(
        "fn:ws:call_flags",
        "callFlags",
        NodeData::Function(FunctionProps::default()),
    ));
    let (ep, _) = g.add_node_or_get(GraphNode::new(
        "ep:ws:POST:/flags/{flag_id}/resolve",
        "POST:/flags/{flag_id}/resolve",
        NodeData::Endpoint(EndpointProps {
            protocol: EndpointProtocol::Rest,
            http_method: EndpointVerb::Post,
            route: "/flags/{flag_id}/resolve".to_owned(),
            framework: None,
            project_name: Some("ws".to_owned()),
            is_spec_contract: false,
            line: 5,
            ..Default::default()
        }),
    ));
    let (ext, _) = g.add_node_or_get(GraphNode::new(
        "ext:ws:flags@1",
        "/flags/42/resolve",
        NodeData::ExternalService(ExternalServiceProps {
            target: "/flags/42/resolve".to_owned(),
            http_method: Some(EndpointVerb::Post),
            target_kind: TargetRefKind::RelativeRoute,
            ..Default::default()
        }),
    ));
    g.add_edge(fn_caller, ext, RelationshipKind::ServiceCall, EdgeData::None);
    run_late_binding(&mut g);
    assert!(
        g.in_edges(ep)
            .any(|e| e.alive && e.from == fn_caller && e.kind == RelationshipKind::CallsEndpoint),
        "/flags/42/resolve must match templated /flags/{{flag_id}}/resolve"
    );
}
