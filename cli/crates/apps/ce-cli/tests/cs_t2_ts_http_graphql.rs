//! Ported from:
//! - `TypeScriptHttpClientTests.cs` (6)
//! - `PothosAndApolloGraphQLTests.cs` (4)
//! Total: 10 behavioral tests.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::LazyLock;
use std::sync::atomic::{AtomicU64, Ordering};

use ce_analysis::AnalysisService;
use ce_indexing::{IndexOptions, IndexerV2, SemanticsRegistry};
use ce_parser_common::CommonPlatform;
use ce_parser_js::JsPlatform;
use ce_parser_sdk::ParserRegistry;
use ce_storage::GraphStore;

static NEXT_ID: AtomicU64 = AtomicU64::new(1);

struct SharedEnv {
    parsers: ParserRegistry,
    semantics: SemanticsRegistry,
}

static ENV: LazyLock<SharedEnv> = LazyLock::new(|| {
    let mut parsers = ParserRegistry::new();
    parsers.register_platform(&CommonPlatform);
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
        let seq = NEXT_ID.fetch_add(1, Ordering::Relaxed);
        let base = std::env::temp_dir().join(format!(
            "ce2_t2_ts_http_gql_{tag}_{}_{}",
            std::process::id(),
            seq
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

fn query_rows(store: &GraphStore, cypher: &str) -> Vec<Vec<serde_json::Value>> {
    let empty = BTreeMap::new();
    store
        .execute_cypher(cypher, &empty)
        .unwrap_or_else(|e| panic!("cypher failed: {cypher}: {e}"))
        .rows
}

fn query_strings(store: &GraphStore, cypher: &str) -> Vec<String> {
    query_rows(store, cypher)
        .iter()
        .map(|r| str_cell(&r[0]))
        .collect()
}

fn query_pairs(store: &GraphStore, cypher: &str) -> Vec<(String, String)> {
    query_rows(store, cypher)
        .iter()
        .map(|r| (str_cell(&r[0]), str_cell(&r[1])))
        .collect()
}

// ============================================================================
// 1-6: TypeScriptHttpClientTests (6)
// ============================================================================

#[test]
fn test_request_direct_and_method_calls() {
    let ws = TempWorkspace::new("request_http");
    ws.write(
        "package.json",
        r#"{"name": "req-client", "dependencies": {"request": "^2.88.2"}}"#,
    );
    ws.write(
        "client.ts",
        r#"
import request from 'request';

export function callGithubUsers() {
    request('https://api.github.com/users', (err, res, body) => {
        console.log(body);
    });
}

export function createRepo() {
    request.post('https://api.github.com/repos', { json: true }, (err, res, body) => {
        console.log(body);
    });
}

export function requestWithOptions() {
    request({ url: 'https://api.payments.com/v1/charge', method: 'POST' });
}
"#,
    );

    let store = ws.scan();
    let calls = query_pairs(
        &store,
        "MATCH (fn:Function)-[r:SERVICE_CALL|CALLS_ENDPOINT]->(es:ExternalService) RETURN lower(es.name), coalesce(r.url, coalesce(es.target, ''))",
    );
    assert!(
        calls
            .iter()
            .any(|(h, u)| h == "api.github.com" && u.contains("/users")),
        "expected api.github.com /users; got {calls:?}"
    );
    assert!(
        calls
            .iter()
            .any(|(h, u)| h == "api.github.com" && u.contains("/repos")),
        "expected api.github.com /repos; got {calls:?}"
    );
    assert!(
        calls
            .iter()
            .any(|(h, u)| h == "api.payments.com" && u.contains("/v1/charge")),
        "expected api.payments.com /v1/charge; got {calls:?}"
    );
}

#[test]
fn test_undici_direct_and_client_calls() {
    let ws = TempWorkspace::new("undici_http");
    ws.write(
        "package.json",
        r#"{"name": "undici-client", "dependencies": {"undici": "^6.0.0"}}"#,
    );
    ws.write(
        "client.ts",
        r#"
import undici from 'undici';
import { Client, Pool } from 'undici';

export async function fetchUndiciOrders() {
    const res = await undici.request('https://api.undici.com/v1/orders', { method: 'GET' });
    return res;
}

export async function clientRequest() {
    const client = new Client('https://api.undici-client.com');
    const res = await client.request({ path: '/v1/users', method: 'GET' });
    return res;
}

export async function poolRequest() {
    const pool = new Pool('https://api.undici-pool.com');
    const res = await pool.request({ path: '/v1/status', method: 'GET' });
    return res;
}
"#,
    );

    let store = ws.scan();
    let calls = query_pairs(
        &store,
        "MATCH (fn:Function)-[r:SERVICE_CALL|CALLS_ENDPOINT]->(es:ExternalService) RETURN lower(es.name), coalesce(r.url, coalesce(es.target, ''))",
    );
    assert!(
        calls.iter().any(|(h, _)| h == "api.undici.com"),
        "expected api.undici.com; got {calls:?}"
    );
    assert!(
        calls.iter().any(|(h, _)| h == "api.undici-client.com"),
        "expected api.undici-client.com; got {calls:?}"
    );
    assert!(
        calls.iter().any(|(h, _)| h == "api.undici-pool.com"),
        "expected api.undici-pool.com; got {calls:?}"
    );
}

#[test]
fn test_urllib_direct_and_curl_calls() {
    let ws = TempWorkspace::new("urllib_http");
    ws.write(
        "package.json",
        r#"{"name": "urllib-client", "dependencies": {"urllib": "^3.0.0"}}"#,
    );
    ws.write(
        "client.ts",
        r#"
import urllib from 'urllib';

export async function fetchUrllibItems() {
    const res = await urllib.request('https://api.urllib.com/v1/items', { method: 'GET' });
    return res;
}

export async function curlUrllibProducts() {
    const res = await urllib.curl('https://api.urllib.com/v1/products', { method: 'POST' });
    return res;
}
"#,
    );

    let store = ws.scan();
    let calls = query_pairs(
        &store,
        "MATCH (fn:Function)-[r:SERVICE_CALL|CALLS_ENDPOINT]->(es:ExternalService) RETURN lower(es.name), coalesce(r.url, coalesce(es.target, ''))",
    );
    assert!(
        calls
            .iter()
            .any(|(h, u)| h == "api.urllib.com" && u.contains("/v1/items")),
        "expected api.urllib.com /v1/items; got {calls:?}"
    );
    assert!(
        calls
            .iter()
            .any(|(h, u)| h == "api.urllib.com" && u.contains("/v1/products")),
        "expected api.urllib.com /v1/products; got {calls:?}"
    );
}

#[test]
fn test_angular_http_client_service_health_guard_interpolated_url_creates_unknown_service_with_ping() {
    let ws = TempWorkspace::new("ng_health_guard");
    ws.write(
        "package.json",
        r#"{"name": "ng-guard", "dependencies": {"@angular/core": "^18.0.0", "@angular/common": "^18.0.0"}}"#,
    );
    ws.write(
        "client.ts",
        r#"
import { HttpClient } from '@angular/common/http';
import { inject } from '@angular/core';

export function serviceHealthGuard(requiredServices: string[]) {
    const http = inject(HttpClient);
    return requiredServices.map(serviceUrl => http.head(`${serviceUrl}/ping`));
}
"#,
    );

    let store = ws.scan();
    let calls = query_pairs(
        &store,
        "MATCH (fn:Function)-[r:SERVICE_CALL|CALLS_ENDPOINT]->(es:ExternalService) RETURN lower(es.name), coalesce(r.url, coalesce(es.target, ''))",
    );
    assert_eq!(
        calls.len(),
        1,
        "expected 1 ExternalService for health guard; got {calls:?}"
    );
    assert!(
        calls[0].1.contains("/ping"),
        "expected /ping path; got {calls:?}"
    );
}

#[test]
fn test_cyclic_and_suffix_class_fields_do_not_stack_overflow() {
    let ws = TempWorkspace::new("cyclic_fields");
    ws.write(
        "package.json",
        r#"{"name": "cyclic-client", "dependencies": {"axios": "^1.6.0"}}"#,
    );
    ws.write(
        "client.ts",
        r#"
import axios from 'axios';

export class CyclicApiClient {
    private url: string;
    private baseUrl: string;
    private apiUrl: string;

    constructor(options: any) {
        const baseUrl = this.url || options.baseUrl;
        this.url = options.url || this.baseUrl || `${this.apiUrl}/v1`;
        this.baseUrl = this.url || this.apiUrl;
        this.apiUrl = `${this.baseUrl}/service` || this.url;
    }

    public async fetchItems() {
        const requestUrl = `${this.url}/items`;
        return await axios.get(requestUrl);
    }
}
"#,
    );

    let store = ws.scan();
    let files = query_strings(&store, "MATCH (f:File) RETURN f.path");
    assert!(
        files.iter().any(|f| f.ends_with("client.ts")),
        "expected client.ts to finish indexing without stack overflow; got {files:?}"
    );
}

#[test]
fn test_hey_api_open_api_ts_client_call() {
    let ws = TempWorkspace::new("heyapi_client");
    ws.write("package.json", r#"{"name": "heyapi-web"}"#);
    ws.write("client.gen.ts", "export const client = { post: (_opts: any) => Promise.resolve({}) };\n");
    ws.write(
        "client.ts",
        r#"
import { client } from './client.gen';

export class LoginService {
    public static loginAccessToken(options: any) {
        return (options.client ?? client).post<any, any, true>({
            responseType: 'json',
            url: '/api/v1/login/access-token',
            ...options
        });
    }
}
"#,
    );

    let store = ws.scan();
    let calls = query_pairs(
        &store,
        "MATCH (fn:Function)-[r:SERVICE_CALL|CALLS_ENDPOINT]->(es:ExternalService) RETURN lower(es.name), coalesce(r.url, coalesce(es.target, ''))",
    );
    assert!(
        calls
            .iter()
            .any(|(n, u)| n.contains("/api/v1/login/access-token") || u.contains("/api/v1/login/access-token")),
        "expected HeyAPI ExternalService /api/v1/login/access-token; got {calls:?}"
    );
}

// ============================================================================
// 7-10: PothosAndApolloGraphQLTests (4)
// ============================================================================

fn create_pothos_apollo_workspace(tag: &str) -> TempWorkspace {
    let ws = TempWorkspace::new(tag);
    ws.write(
        "api/package.json",
        r#"{
  "name": "backend-api",
  "dependencies": {
    "@pothos/core": "^3.0.0"
  }
}"#,
    );
    ws.write(
        "api/repos.ts",
        r#"
export class PublishedItemRepo {
  async findPublished(limit: number) {
    return [{ id: '1', title: 'Hello' }];
  }
}

export class AuditLogRepo {
  async list(filter: string) {
    return [{ id: 'a1', action: filter }];
  }
}

export class HealthService {
  checkStatus() {
    return 'OK';
  }
}
"#,
    );
    ws.write(
        "api/schema.ts",
        r#"
import SchemaBuilder from '@pothos/core';
import { PublishedItemRepo, AuditLogRepo, HealthService } from './repos';

export const clientBuilder = new SchemaBuilder<{ Context: any }>({});
export const adminBuilder = new SchemaBuilder<{ Context: any }>({});
export const monitoringBuilder = new SchemaBuilder<{ Context: any }>({});

// Single root query on clientBuilder + variable assignment from generic DI resolve
clientBuilder.queryField('publishedItems', (t) =>
  t.field({
    type: [PublishedItemRef],
    resolve: async (_root, args, ctx) => {
      const repo = ctx.container.resolve<PublishedItemRepo>('publishedItemRepo');
      return await repo.findPublished(args.limit);
    },
  })
);

// Single root query on adminBuilder + direct chained call on generic DI resolve
adminBuilder.queryField('auditLogs', (t) =>
  t.field({
    type: AuditLogConnection,
    resolve: async (_root, args, ctx) => {
      return ctx.container.resolve<AuditLogRepo>('auditLogRepo').list(args.filter);
    },
  })
);

// Batch root fields on monitoringBuilder
monitoringBuilder.queryFields((t) => ({
  healthCheck: t.field({
    type: 'String',
    resolve: (_root, _args, ctx) => {
      return ctx.container.resolve<HealthService>('healthService').checkStatus();
    },
  }),
}));
"#,
    );

    ws.write(
        "web/package.json",
        r#"{
  "name": "web-client",
  "dependencies": {
    "@apollo/client": "^3.8.0",
    "react": "^18.2.0"
  }
}"#,
    );
    ws.write(
        "web/publishedItems.graphql",
        r#"
query PublishedItems($limit: Int) {
  items: publishedItems(limit: $limit) {
    id
    title
  }
}
"#,
    );
    ws.write(
        "web/PublishedItemsPage.tsx",
        r#"
import { usePublishedItemsQuery } from './generated/graphql';

export function PublishedItemsPage() {
  const { data } = usePublishedItemsQuery({ variables: { limit: 10 } });
  return data;
}
"#,
    );
    ws.write(
        "web/auditLogs.generated.ts",
        r#"
import * as Apollo from '@apollo/client';

export const AuditLogsDocument = {
  kind: 'Document',
  definitions: [
    {
      kind: 'OperationDefinition',
      operation: 'query',
      name: { kind: 'Name', value: 'AuditLogs' },
      selectionSet: {
        kind: 'SelectionSet',
        selections: [
          {
            kind: 'Field',
            name: { kind: 'Name', value: 'auditLogs' },
            selectionSet: {
              kind: 'SelectionSet',
              selections: [
                { kind: 'Field', name: { kind: 'Name', value: 'id' } }
              ]
            }
          }
        ]
      }
    }
  ]
} as unknown as Apollo.DocumentNode;

export function useAuditLogsQuery(baseOptions?: any) {
  return Apollo.useQuery(AuditLogsDocument, baseOptions);
}
"#,
    );
    ws.write(
        "web/AuditLogsTable.tsx",
        r#"
import { useAuditLogsQuery } from './auditLogs.generated';

export function AuditLogsTable() {
  const { data } = useAuditLogsQuery();
  return data;
}
"#,
    );
    ws
}

#[test]
fn pothos_multi_builder_extracts_graphql_endpoints_and_resolvers() {
    let ws = create_pothos_apollo_workspace("pothos_endpoints");
    let store = ws.scan();

    let eps = query_rows(
        &store,
        "MATCH (ep:Endpoint) RETURN ep.name, coalesce(ep.route, ''), coalesce(ep.protocol, ''), coalesce(ep.response_type, ep.handler, '')",
    );
    let ep_blob: String = eps
        .iter()
        .map(|r| format!("{}|{}|{}|{}", str_cell(&r[0]), str_cell(&r[1]), str_cell(&r[2]), str_cell(&r[3])))
        .collect::<Vec<_>>()
        .join("\n");

    let fns = query_strings(&store, "MATCH (f:Function) RETURN f.name");
    let triggered = query_pairs(
        &store,
        "MATCH (ep:Endpoint)-[:TRIGGERS|EXPOSES|RETURNS|USES_TYPE*1..2]->(x) RETURN ep.name, x.name",
    );

    assert!(ep_blob.contains("publishedItems"), "expected publishedItems Endpoint; got {ep_blob}");
    assert!(ep_blob.contains("auditLogs"), "expected auditLogs Endpoint; got {ep_blob}");
    assert!(ep_blob.contains("healthCheck"), "expected healthCheck Endpoint; got {ep_blob}");
    assert!(
        ep_blob.to_ascii_lowercase().contains("graphql"),
        "expected GraphQL protocol; got {ep_blob}"
    );

    assert!(
        fns.iter().any(|f| f.contains("publishedItems.resolve")),
        "expected publishedItems.resolve Function; got {fns:?}"
    );
    assert!(
        fns.iter().any(|f| f.contains("auditLogs.resolve")),
        "expected auditLogs.resolve Function; got {fns:?}"
    );
    assert!(
        fns.iter().any(|f| f.contains("healthCheck.resolve")),
        "expected healthCheck.resolve Function; got {fns:?}"
    );

    let all_targets: Vec<String> = triggered.into_iter().map(|(_, t)| t).collect();
    assert!(
        all_targets.iter().any(|t| t == "PublishedItemRef") || ep_blob.contains("PublishedItemRef"),
        "expected PublishedItemRef reference; got targets={all_targets:?}, eps={ep_blob}"
    );
    assert!(
        all_targets.iter().any(|t| t == "AuditLogConnection") || ep_blob.contains("AuditLogConnection"),
        "expected AuditLogConnection reference; got targets={all_targets:?}, eps={ep_blob}"
    );
}

#[test]
fn pothos_resolver_traces_downstream_through_generic_di_container() {
    let ws = create_pothos_apollo_workspace("pothos_di_trace");
    let store = ws.scan();
    let svc = AnalysisService::new(&store);

    let published_chain = svc
        .call_chain("publishedItems", "findPublished", 4)
        .expect("call_chain publishedItems -> findPublished");
    let pub_names: Vec<&str> = published_chain
        .chains
        .iter()
        .flat_map(|c| c.nodes.iter().map(|n| n.name.as_str()))
        .collect();
    assert!(
        pub_names.iter().any(|n| n.contains("publishedItems.resolve"))
            && pub_names.iter().any(|n| n.contains("findPublished")),
        "expected call chain publishedItems.resolve -> findPublished; got {published_chain:?}"
    );

    let audit_chain = svc
        .call_chain("auditLogs", "list", 4)
        .expect("call_chain auditLogs -> list");
    let audit_names: Vec<&str> = audit_chain
        .chains
        .iter()
        .flat_map(|c| c.nodes.iter().map(|n| n.name.as_str()))
        .collect();
    assert!(
        audit_names.iter().any(|n| n.contains("auditLogs.resolve"))
            && audit_names.iter().any(|n| n.contains("list")),
        "expected call chain auditLogs.resolve -> list; got {audit_chain:?}"
    );
}

#[test]
fn variant_b_graphql_file_bridges_frontend_component_to_backend_pothos_resolver() {
    let ws = create_pothos_apollo_workspace("pothos_variant_b");
    let store = ws.scan();
    let svc = AnalysisService::new(&store);

    let chain = svc
        .call_chain("PublishedItemsPage", "findPublished", 5)
        .expect("call_chain PublishedItemsPage -> findPublished");
    let names: Vec<&str> = chain
        .chains
        .iter()
        .flat_map(|c| c.nodes.iter().map(|n| n.name.as_str()))
        .collect();
    assert!(
        names.iter().any(|n| n.contains("PublishedItemsPage"))
            && names.iter().any(|n| n.contains("usePublishedItemsQuery"))
            && names.iter().any(|n| n.contains("publishedItems.resolve"))
            && names.iter().any(|n| n.contains("findPublished")),
        "expected full Variant B chain PublishedItemsPage -> usePublishedItemsQuery -> publishedItems.resolve -> findPublished; got {chain:?}"
    );

    let impact = svc
        .analyze_code_impact("publishedItems", 4, 50)
        .expect("analyze_code_impact publishedItems");
    let dep_names: Vec<&str> = impact
        .direct_dependents
        .iter()
        .chain(impact.transitive_dependents.iter())
        .map(|d| d.dependent_name.as_str())
        .collect();
    assert!(
        dep_names.iter().any(|n| n.contains("usePublishedItemsQuery"))
            && dep_names.iter().any(|n| n.contains("PublishedItemsPage")),
        "expected impact of publishedItems to include usePublishedItemsQuery and PublishedItemsPage; got {impact:?}"
    );
}

#[test]
fn variant_a_codegen_typed_document_node_bridges_frontend_component_to_backend_pothos_resolver() {
    let ws = create_pothos_apollo_workspace("pothos_variant_a");
    let store = ws.scan();
    let svc = AnalysisService::new(&store);

    let chain = svc
        .call_chain("AuditLogsTable", "list", 5)
        .expect("call_chain AuditLogsTable -> list");
    let names: Vec<&str> = chain
        .chains
        .iter()
        .flat_map(|c| c.nodes.iter().map(|n| n.name.as_str()))
        .collect();
    assert!(
        names.iter().any(|n| n.contains("AuditLogsTable"))
            && names.iter().any(|n| n.contains("useAuditLogsQuery"))
            && names.iter().any(|n| n.contains("AuditLogsDocument"))
            && names.iter().any(|n| n.contains("auditLogs.resolve"))
            && names.iter().any(|n| n.contains("list")),
        "expected full Variant A chain AuditLogsTable -> useAuditLogsQuery -> AuditLogsDocument -> auditLogs.resolve -> list; got {chain:?}"
    );

    let impact = svc
        .analyze_code_impact("auditLogs", 4, 50)
        .expect("analyze_code_impact auditLogs");
    let dep_names: Vec<&str> = impact
        .direct_dependents
        .iter()
        .chain(impact.transitive_dependents.iter())
        .map(|d| d.dependent_name.as_str())
        .collect();
    assert!(
        dep_names.iter().any(|n| n.contains("AuditLogsDocument")),
        "expected impact of auditLogs to include AuditLogsDocument; got {impact:?}"
    );
}
