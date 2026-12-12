//! Port of `LateBindingFixTests.cs` (17 behavioral tests).
//!
//! Tests late-binding route matching, wildcard/unknown-service rejection,
//! ambiguous candidate filtering, domain/project matching, third-party domain
//! isolation, trailing suffix matching, and route dictionary resolution.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::LazyLock;
use std::sync::atomic::{AtomicU64, Ordering};

use ce_indexing::{IndexOptions, IndexerV2, SemanticsRegistry};
use ce_parser_common::CommonPlatform;
use ce_parser_dotnet::DotnetPlatform;
use ce_parser_go::GoPlatform;
use ce_parser_infra::InfraPlatform;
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
            "ce2_t1_lb_{tag}_{}_{}",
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

fn str_cell(val: &serde_json::Value) -> String {
    match val {
        serde_json::Value::String(s) => s.clone(),
        serde_json::Value::Null => String::new(),
        other => other.to_string(),
    }
}

fn calls_endpoint_pairs(store: &GraphStore) -> Vec<(String, String)> {
    let empty = BTreeMap::new();
    store
        .execute_cypher(
            "MATCH (s)-[:CALLS_ENDPOINT]->(ep:Endpoint) RETURN s.name AS src, ep.route AS route",
            &empty,
        )
        .expect("cypher CALLS_ENDPOINT")
        .rows
        .iter()
        .map(|r| (str_cell(&r[0]), str_cell(&r[1])))
        .collect()
}

fn calls_endpoint_with_projects(store: &GraphStore) -> Vec<(String, String, String)> {
    let empty = BTreeMap::new();
    store
        .execute_cypher(
            "MATCH (s)-[:CALLS_ENDPOINT]->(ep:Endpoint)<-[:EXPOSES]-(p) \
             RETURN s.name AS src, ep.route AS route, p.name AS proj",
            &empty,
        )
        .expect("cypher CALLS_ENDPOINT with project")
        .rows
        .iter()
        .map(|r| (str_cell(&r[0]), str_cell(&r[1]), str_cell(&r[2])))
        .collect()
}

#[test]
fn match_paths_wildcard_against_param_does_not_match() {
    let ws = TempWorkspace::new("wildcard_param");
    ws.write("server/package.json", r#"{"name": "source-service"}"#);
    ws.write(
        "server/source.controller.ts",
        r#"
import { Controller, Put, Get } from '@nestjs/common';
@Controller()
export class SourceController {
    @Put(':source_id')
    updateSource() {}
    @Get('logs')
    getLogs() {}
}
"#,
    );
    ws.write("client/package.json", r#"{"name": "client-app"}"#);
    ws.write(
        "client/caller.ts",
        r#"
import axios from 'axios';
export async function run(seg: string) {
    await axios.put(`http://source-service/${seg}`);
    await axios.get('http://source-service/*');
    await axios.put('http://source-service/anything');
}
"#,
    );
    let store = ws.scan();
    let pairs = calls_endpoint_pairs(&store);
    assert!(
        pairs.is_empty(),
        "wildcard '*' and arbitrary single-segment 'anything' must not match ':source_id' or '/logs', got: {pairs:?}"
    );
}

#[test]
fn match_paths_concrete_matching_segments_matches() {
    let ws = TempWorkspace::new("concrete_segments");
    ws.write("users/package.json", r#"{"name": "users-service"}"#);
    ws.write(
        "users/users.controller.ts",
        r#"
import { Controller, Get } from '@nestjs/common';
@Controller('api')
export class UsersController {
    @Get('users/:id')
    getUser() {}
    @Get('orders/:id')
    getOrder() {}
}
"#,
    );
    ws.write("client/package.json", r#"{"name": "web-client"}"#);
    ws.write(
        "client/api.ts",
        r#"
import axios from 'axios';
export async function fetchUser() {
    return axios.get('http://users-service/api/users/123');
}
"#,
    );
    let store = ws.scan();
    let pairs = calls_endpoint_pairs(&store);
    assert!(
        pairs.iter().any(|(_, r)| r.contains("/api/users/:id")),
        "concrete /api/users/123 should match /api/users/:id, got: {pairs:?}"
    );
    assert!(
        !pairs.iter().any(|(_, r)| r.contains("/api/orders/:id")),
        "/api/users/123 must not match /api/orders/:id, got: {pairs:?}"
    );
}

#[test]
fn is_match_wildcard_or_garbage_external_service_does_not_match_parameterized_route() {
    let ws = TempWorkspace::new("garbage_ext");
    ws.write("server/package.json", r#"{"name": "source-service"}"#);
    ws.write(
        "server/source.controller.ts",
        r#"
import { Controller, Put } from '@nestjs/common';
@Controller()
export class SourceController {
    @Put(':source_id')
    updateSource() {}
}
"#,
    );
    ws.write("client/package.json", r#"{"name": "client-app"}"#);
    ws.write(
        "client/caller.ts",
        r#"
import axios from 'axios';
export async function callRoot() {
    return axios.put('http://*/');
}
"#,
    );
    let store = ws.scan();
    let pairs = calls_endpoint_pairs(&store);
    assert!(
        pairs.is_empty(),
        "wildcard external service '*' must not bind to PUT /:source_id, got: {pairs:?}"
    );
}

#[test]
fn is_match_unknown_service_does_not_match_random_endpoints() {
    let ws = TempWorkspace::new("unknown_svc_root");
    ws.write("server/package.json", r#"{"name": "ping-service"}"#);
    ws.write(
        "server/ping.controller.ts",
        r#"
import { Controller, Get } from '@nestjs/common';
@Controller()
export class PingController {
    @Get('ping')
    ping() { return 'pong'; }
}
"#,
    );
    ws.write("client/package.json", r#"{"name": "client-app"}"#);
    ws.write(
        "client/caller.ts",
        r#"
import axios from 'axios';
export async function callUnknown() {
    return axios.get('http://unknown-service/');
}
"#,
    );
    let store = ws.scan();
    let pairs = calls_endpoint_pairs(&store);
    assert!(
        pairs.is_empty(),
        "unknown-service with root '/' must not match GET /ping, got: {pairs:?}"
    );
}

#[test]
fn filter_ambiguous_candidates_unknown_service_with_shared_route_across_projects_clears_candidates() {
    let ws = TempWorkspace::new("ambiguous_shared_ping");
    ws.write("service-a/package.json", r#"{"name": "service-a"}"#);
    ws.write(
        "service-a/a.controller.ts",
        r#"
import { Controller, Get } from '@nestjs/common';
@Controller()
export class AController {
    @Get('ping')
    pingA() { return 'a'; }
}
"#,
    );
    ws.write("service-b/package.json", r#"{"name": "service-b"}"#);
    ws.write(
        "service-b/b.controller.ts",
        r#"
import { Controller, Get } from '@nestjs/common';
@Controller()
export class BController {
    @Get('ping')
    pingB() { return 'b'; }
}
"#,
    );
    ws.write("client/package.json", r#"{"name": "client-app"}"#);
    ws.write(
        "client/caller.ts",
        r#"
import axios from 'axios';
export async function healthCheck(baseUrl: string) {
    return axios.get(`${baseUrl}/ping`);
}
"#,
    );
    let store = ws.scan();
    let pairs = calls_endpoint_with_projects(&store);
    assert!(
        pairs.is_empty(),
        "ambiguous /ping route across multiple projects with unknown service must clear candidates, got: {pairs:?}"
    );
}

#[test]
fn filter_ambiguous_candidates_known_service_with_shared_route_retains_candidate() {
    let ws = TempWorkspace::new("known_shared_ping");
    ws.write("bundle-service/package.json", r#"{"name": "bundle-service"}"#);
    ws.write(
        "bundle-service/bundle.controller.ts",
        r#"
import { Controller, Get } from '@nestjs/common';
@Controller()
export class BundleController {
    @Get('ping')
    pingBundle() { return 'ok'; }
}
"#,
    );
    ws.write("other-service/package.json", r#"{"name": "other-service"}"#);
    ws.write(
        "other-service/other.controller.ts",
        r#"
import { Controller, Get } from '@nestjs/common';
@Controller()
export class OtherController {
    @Get('ping')
    pingOther() { return 'ok'; }
}
"#,
    );
    ws.write("client/package.json", r#"{"name": "client-app"}"#);
    ws.write(
        "client/caller.ts",
        r#"
import axios from 'axios';
export async function checkBundle() {
    return axios.get('http://bundle-service/ping');
}
"#,
    );
    let store = ws.scan();
    let pairs = calls_endpoint_with_projects(&store);
    assert!(
        pairs
            .iter()
            .any(|(_, r, p)| r == "/ping" && p == "bundle-service"),
        "known bundle-service /ping must retain bundle-service candidate, got: {pairs:?}"
    );
    assert!(
        !pairs.iter().any(|(_, _, p)| p == "other-service"),
        "known bundle-service /ping must not bind to other-service, got: {pairs:?}"
    );
}

#[test]
fn filter_ambiguous_candidates_unknown_service_with_unique_route_retains_candidate() {
    let ws = TempWorkspace::new("unknown_unique_route");
    ws.write("orders-service/package.json", r#"{"name": "orders-service"}"#);
    ws.write(
        "orders-service/orders.controller.ts",
        r#"
import { Controller, Get } from '@nestjs/common';
@Controller('api/v1/orders')
export class OrdersController {
    @Get('unique-report')
    uniqueReport() { return []; }
}
"#,
    );
    ws.write("client/package.json", r#"{"name": "client-app"}"#);
    ws.write(
        "client/caller.ts",
        r#"
import axios from 'axios';
export async function fetchUniqueReport() {
    return axios.get('http://unknown-service/api/v1/orders/unique-report');
}
"#,
    );
    let store = ws.scan();
    let pairs = calls_endpoint_with_projects(&store);
    assert!(
        pairs
            .iter()
            .any(|(_, r, p)| r == "/api/v1/orders/unique-report" && p == "orders-service"),
        "unknown service with a unique route must retain the single matching endpoint, got: {pairs:?}"
    );
}

#[test]
fn is_match_known_service_with_ping_path_matches_only_matching_project() {
    let ws = TempWorkspace::new("known_ping_project");
    ws.write("src/services/other/package.json", r#"{"name": "other-service"}"#);
    ws.write(
        "src/services/other/ping.controller.ts",
        r#"
import { Controller, Get } from '@nestjs/common';
@Controller()
export class OtherPingController {
    @Get('ping')
    ping() { return 'other'; }
}
"#,
    );
    ws.write("src/services/bundle/package.json", r#"{"name": "bundle-service"}"#);
    ws.write(
        "src/services/bundle/ping.controller.ts",
        r#"
import { Controller, Get } from '@nestjs/common';
@Controller()
export class BundlePingController {
    @Get('ping')
    ping() { return 'bundle'; }
}
"#,
    );
    ws.write("src/client/package.json", r#"{"name": "client-app"}"#);
    ws.write(
        "src/client/caller.ts",
        r#"
import axios from 'axios';
export async function pingBundle() {
    return axios.get('http://bundle-service/ping');
}
"#,
    );
    let store = ws.scan();
    let pairs = calls_endpoint_with_projects(&store);
    assert!(
        pairs
            .iter()
            .any(|(_, r, p)| r == "/ping" && p == "bundle-service"),
        "known bundle-service /ping should match bundle-service, got: {pairs:?}"
    );
    assert!(
        !pairs.iter().any(|(_, _, p)| p == "other-service"),
        "known bundle-service /ping must NOT match other-service, got: {pairs:?}"
    );
}

#[test]
fn is_match_valid_service_call_matches_endpoint() {
    let ws = TempWorkspace::new("valid_svc_call");
    ws.write("orders-service/package.json", r#"{"name": "orders-service"}"#);
    ws.write(
        "orders-service/orders.controller.ts",
        r#"
import { Controller, Post } from '@nestjs/common';
@Controller('orders')
export class OrdersController {
    @Post('charge')
    charge() {}
}
"#,
    );
    ws.write("client/package.json", r#"{"name": "checkout-app"}"#);
    ws.write(
        "client/checkout.ts",
        r#"
import axios from 'axios';
export async function chargeOrder() {
    return axios.post('http://orders-service/api/orders/charge', {});
}
"#,
    );
    let store = ws.scan();
    let pairs = calls_endpoint_pairs(&store);
    assert!(
        pairs.iter().any(|(_, r)| r.contains("orders/charge")),
        "valid service call /api/orders/charge should match endpoint orders/charge, got: {pairs:?}"
    );
}

#[test]
fn match_paths_trailing_suffix_with_parameter_variance_matches() {
    let ws = TempWorkspace::new("trailing_suffix_param");
    ws.write("bundles/package.json", r#"{"name": "bundles"}"#);
    ws.write(
        "bundles/bundles.route.ts",
        r#"
import { Controller, Get } from '@nestjs/common';
@Controller()
export class BundlesController {
    @Get(':bundle_id/single-stages')
    getSingleStages() {}
    @Get('timetables/negative-profit-history')
    getHistory() {}
}
"#,
    );
    ws.write("client/package.json", r#"{"name": "client-app"}"#);
    ws.write(
        "client/client.ts",
        r#"
import axios from 'axios';
export async function fetchAll(bundleId: string) {
    await axios.get(`http://bundles/api/bundles/${bundleId}/single-stages`);
    await axios.get('http://bundles/api/v1/timetables/negative-profit-history');
}
"#,
    );
    let store = ws.scan();
    let pairs = calls_endpoint_pairs(&store);
    assert!(
        pairs
            .iter()
            .any(|(_, r)| r == "/:bundle_id/single-stages"),
        "/api/bundles/:bundleId/single-stages should match /:bundle_id/single-stages, got: {pairs:?}"
    );
    assert!(
        pairs
            .iter()
            .any(|(_, r)| r == "/timetables/negative-profit-history"),
        "/api/v1/timetables/negative-profit-history should match /timetables/negative-profit-history, got: {pairs:?}"
    );
}

#[test]
fn is_match_trailing_suffix_with_parameter_variance_matches() {
    let ws = TempWorkspace::new("is_match_trailing_suffix");
    ws.write("bundles/package.json", r#"{"name": "bundles"}"#);
    ws.write(
        "bundles/routes/bundles.route.ts",
        r#"
import { Controller, Get } from '@nestjs/common';
@Controller()
export class BundlesRouteController {
    @Get(':bundle_id/single-stages')
    getSingleStages() {}
}
"#,
    );
    ws.write("fe/package.json", r#"{"name": "fe"}"#);
    ws.write(
        "fe/service.ts",
        r#"
import axios from 'axios';
export async function loadStages(bundleId: string) {
    return axios.get(`http://bundles/api/bundles/${bundleId}/single-stages`);
}
"#,
    );
    let store = ws.scan();
    let pairs = calls_endpoint_pairs(&store);
    assert!(
        pairs
            .iter()
            .any(|(_, r)| r == "/:bundle_id/single-stages"),
        "bundles call /api/bundles/:bundleId/single-stages should match /:bundle_id/single-stages, got: {pairs:?}"
    );
}

#[test]
fn route_dictionary_registry_scans_and_resolves_service_and_path() {
    let ws = TempWorkspace::new("route_dict_registry");
    ws.write("bundles/package.json", r#"{"name": "bundles"}"#);
    ws.write(
        "bundles/bundles.controller.ts",
        r#"
import { Controller, Get } from '@nestjs/common';
@Controller('api/bundles')
export class BundlesController {
    @Get(':bundleId/single-stages')
    singleStages() {}
}
"#,
    );
    ws.write("domain-v2/package.json", r#"{"name": "domain-v2"}"#);
    ws.write(
        "domain-v2/domains.controller.ts",
        r#"
import { Controller, Post } from '@nestjs/common';
@Controller('api/v1/domains')
export class DomainsController {
    @Post('buy-domain')
    buyDomain() {}
}
"#,
    );
    ws.write("fe/package.json", r#"{"name": "fe"}"#);
    ws.write(
        "fe/routes.ts",
        r#"
export const API_ROUTES = {
  BUNDLES: [
    { route: 'SINGLE_STAGE', path: '/api/bundles/:bundleId/single-stages' },
    { route: 'DETAILS', path: '/api/bundles/:bundleId/details' }
  ],
  DOMAINS_V2: [
    { route: 'BUY_DOMAIN', path: '/api/v1/domains/buy-domain' }
  ]
} as const;

export const SERVICE_DOMAINS = {
  BUNDLES: 'bundles',
  DOMAINS_V2: 'domain-v2'
};
"#,
    );
    ws.write(
        "fe/client.ts",
        r#"
import { Injectable } from '@angular/core';
import { HttpClient } from '@angular/common/http';

@Injectable()
export class ApiService {
    constructor(private http: HttpClient) {}

    loadStage(id: string) {
        return this.http.get('SINGLE_STAGE', { params: { bundleId: id } });
    }

    buyDomain() {
        return this.http.post('BUY_DOMAIN', {});
    }
}
"#,
    );
    let store = ws.scan();
    let pairs = calls_endpoint_with_projects(&store);
    assert!(
        pairs
            .iter()
            .any(|(_, r, p)| r == "/api/bundles/:bundleId/single-stages" && p == "bundles"),
        "RouteDictionaryRegistry should resolve SINGLE_STAGE -> bundles /api/bundles/:bundleId/single-stages, got: {pairs:?}"
    );
    assert!(
        pairs
            .iter()
            .any(|(_, r, p)| r == "/api/v1/domains/buy-domain" && p == "domain-v2"),
        "RouteDictionaryRegistry should resolve BUY_DOMAIN -> domain-v2 /api/v1/domains/buy-domain, got: {pairs:?}"
    );
}

#[test]
fn is_match_with_target_project_rejects_mismatched_domain() {
    let ws = TempWorkspace::new("reject_mismatched_domain");
    ws.write("cpm-streaming-aggregator/go.mod", "module cpm-streaming-aggregator\n\ngo 1.22\n");
    ws.write(
        "cpm-streaming-aggregator/internal/api/api.go",
        r#"
package api
import "net/http"
func Register() {
    http.HandleFunc("/api/v1/bundles", nil)
}
"#,
    );
    ws.write("bff/go.mod", "module internal-service-bff\n\ngo 1.22\n");
    ws.write(
        "bff/api.go",
        r#"
package main
import "net/http"
func Register() {
    http.HandleFunc("/api/v1/bundles", nil)
}
"#,
    );
    ws.write("fe/package.json", r#"{"name": "fe"}"#);
    ws.write(
        "fe/client.ts",
        r#"
import axios from 'axios';
export async function getBundles() {
    return axios.get('http://environment.bff/bundles');
}
"#,
    );
    let store = ws.scan();
    let pairs = calls_endpoint_with_projects(&store);
    assert!(
        !pairs
            .iter()
            .any(|(_, _, p)| p == "cpm-streaming-aggregator"),
        "environment.bff call must NOT match cpm-streaming-aggregator, got: {pairs:?}"
    );
    assert!(
        pairs
            .iter()
            .any(|(_, r, p)| r == "/api/v1/bundles" && p.contains("bff")),
        "environment.bff call should match bff project, got: {pairs:?}"
    );
}

#[test]
fn is_match_third_party_domain_never_matches_internal_project() {
    let ws = TempWorkspace::new("third_party_domain");
    ws.write("cf-gateway/package.json", r#"{"name": "internal-service-cf-gateway"}"#);
    ws.write(
        "cf-gateway/src/modules/namespaces/namespaces.controller.ts",
        r#"
import { Controller, Get } from '@nestjs/common';
@Controller()
export class NamespacesController {
    @Get('namespaces')
    listNamespaces() { return []; }
}
"#,
    );
    ws.write("worker/package.json", r#"{"name": "kv-worker"}"#);
    ws.write(
        "worker/sync.ts",
        r#"
import axios from 'axios';
export async function listKv(accountId: string) {
    return axios.get(`https://api.cloudflare.com/client/v4/accounts/${accountId}/storage/kv/namespaces`);
}
"#,
    );
    let store = ws.scan();
    let pairs = calls_endpoint_with_projects(&store);
    assert!(
        !pairs
            .iter()
            .any(|(_, _, p)| p.contains("cf-gateway")),
        "third-party api.cloudflare.com call must NEVER match internal cf-gateway /namespaces, got: {pairs:?}"
    );
}

#[test]
fn match_paths_arbitrary_path_subresource_does_not_match() {
    let ws = TempWorkspace::new("arbitrary_subresource");
    ws.write("server/package.json", r#"{"name": "skins-service"}"#);
    ws.write(
        "server/skins.controller.ts",
        r#"
import { Controller, Post, Get } from '@nestjs/common';
@Controller()
export class SkinsController {
    @Post('lander-skins/add')
    addSkin() {}
    @Post(':bundle_ids/pause')
    pauseBundle() {}
    @Get('safebrowsing/status')
    safeStatus() {}
}
"#,
    );
    ws.write("client/package.json", r#"{"name": "client-app"}"#);
    ws.write(
        "client/caller.ts",
        r#"
import axios from 'axios';
export async function run() {
    await axios.post('http://other-svc/add', {});
    await axios.post('http://other-svc/pause', {});
    await axios.get('http://other-svc/status');
}
"#,
    );
    let store = ws.scan();
    let pairs = calls_endpoint_pairs(&store);
    assert!(
        pairs.is_empty(),
        "single-segment /add, /pause, /status must NOT match /lander-skins/add, /:bundle_ids/pause, /safebrowsing/status, got: {pairs:?}"
    );
}

#[test]
fn is_match_generic_api_prefix_endpoint_never_matches_subresource() {
    let ws = TempWorkspace::new("generic_api_prefix");
    ws.write("helper-nest/package.json", r#"{"name": "helper-nest"}"#);
    ws.write(
        "helper-nest/src/main.ts",
        r#"
import { Controller, Get } from '@nestjs/common';
@Controller('api/v1')
export class RootController {
    @Get()
    root() {}
}
"#,
    );
    ws.write("client/package.json", r#"{"name": "client-app"}"#);
    ws.write(
        "client/caller.ts",
        r#"
import axios from 'axios';
export async function loadScenario(id: string) {
    return axios.get(`http://localhost:3000/api/v1/config/scenarios/${id}`);
}
"#,
    );
    let store = ws.scan();
    let pairs = calls_endpoint_pairs(&store);
    assert!(
        !pairs.iter().any(|(_, r)| r == "/api/v1"),
        "generic /api/v1 prefix endpoint must never match /api/v1/config/scenarios/*, got: {pairs:?}"
    );
}

#[test]
fn is_match_api_prefix_endpoint_does_not_match_different_route() {
    let ws = TempWorkspace::new("api_prefix_different");
    ws.write("user-service/package.json", r#"{"name": "user-service"}"#);
    ws.write(
        "user-service/src/main.ts",
        r#"
import { Controller, Get } from '@nestjs/common';
@Controller('api')
export class ApiController {
    @Get()
    root() {}
}
"#,
    );
    ws.write("client/package.json", r#"{"name": "client-app"}"#);
    ws.write(
        "client/caller.ts",
        r#"
import axios from 'axios';
export async function listUsers() {
    return axios.get('http://user-service/api/v1/users');
}
"#,
    );
    let store = ws.scan();
    let pairs = calls_endpoint_pairs(&store);
    assert!(
        !pairs.iter().any(|(_, r)| r == "/api"),
        "prefix endpoint /api must not match /api/v1/users, got: {pairs:?}"
    );
}
