//! Ported from `MultiLanguageHttpResolutionTests.cs` (remaining 12 methods + exact binary concat check).
//!
//! In `ce2`, cross-file route/constant propagation and late-binding (`ExternalService -> Endpoint`)
//! are performed end-to-end by `IndexerV2` (`ConstantsPass` + `LateBindingPass`) without C# reflection
//! or global static mutable registries.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::LazyLock;
use std::sync::atomic::{AtomicU64, Ordering};

use ce_indexing::{IndexOptions, IndexerV2, SemanticsRegistry};
use ce_parser_common::CommonPlatform;
use ce_parser_dotnet::DotnetPlatform;
use ce_parser_go::GoPlatform;
use ce_parser_js::JsPlatform;
use ce_parser_jvm::JvmPlatform;
use ce_parser_python::PythonPlatform;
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
    parsers.register_platform(&DotnetPlatform);
    parsers.register_platform(&JsPlatform);
    parsers.register_platform(&PythonPlatform);
    parsers.register_platform(&GoPlatform);
    parsers.register_platform(&JvmPlatform);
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
            "ce2_t1_http_{tag}_{}_{}",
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

fn query_triples(store: &GraphStore, cypher: &str) -> Vec<(String, String, String)> {
    let empty = BTreeMap::new();
    store
        .execute_cypher(cypher, &empty)
        .unwrap_or_else(|e| panic!("cypher failed: {cypher}: {e}"))
        .rows
        .iter()
        .map(|r| (str_cell(&r[0]), str_cell(&r[1]), str_cell(&r[2])))
        .collect()
}

#[test]
fn python_httpx_binary_concat_resolves_external_service_with_exact_path() {
    let ws = TempWorkspace::new("py_httpx_concat");
    ws.write("requirements.txt", "httpx>=0.27.0\n");
    ws.write(
        "client.py",
        r#"
import httpx

def fetch_items():
    base = "http://catalog-service"
    resp = httpx.get(base + "/api/v1/items")
    return resp.json()
"#,
    );

    let store = ws.scan();
    let svcs = query_pairs(
        &store,
        "MATCH (e:ExternalService) RETURN lower(e.name), coalesce(e.target, '')",
    );
    assert!(
        svcs.iter()
            .any(|(n, t)| n.contains("catalog-service") && t.contains("/api/v1/items")),
        "expected catalog-service with /api/v1/items from binary concat; got {svcs:?}"
    );
}

#[test]
fn python_requests_route_dictionary_resolution_resolves_registered_route() {
    let ws = TempWorkspace::new("py_route_dict");
    ws.write("requirements.txt", "requests>=2.31.0\n");
    ws.write(
        "routes.py",
        r#"GET_ORDER = "http://order-service/api/v1/orders/{orderId}""#,
    );
    ws.write(
        "client.py",
        r#"
import requests
from routes import GET_ORDER

def fetch_order(order_id):
    url = GET_ORDER
    resp = requests.get(url)
    return resp.json()
"#,
    );

    let store = ws.scan();
    let svcs = query_pairs(
        &store,
        "MATCH (e:ExternalService) RETURN lower(e.name), coalesce(e.target, '')",
    );
    assert!(
        svcs.iter()
            .any(|(n, t)| n.contains("order-service") && t.contains("/api/v1/orders")),
        "expected order-service /api/v1/orders from cross-file constant; got {svcs:?}"
    );
}

#[test]
fn go_http_sprintf_and_variable_assignment_resolves_external_service() {
    let ws = TempWorkspace::new("go_sprintf");
    ws.write("go.mod", "module example.com/client\n\ngo 1.22\n");
    ws.write(
        "client.go",
        r#"
package client

import (
    "fmt"
    "net/http"
)

func GetBundle(bundleId string) (*http.Response, error) {
    url := fmt.Sprintf("%s/api/v1/bundles/%s", "http://bundle-service", bundleId)
    return http.Get(url)
}
"#,
    );

    let store = ws.scan();
    let svcs = query_pairs(
        &store,
        "MATCH (e:ExternalService) RETURN lower(e.name), coalesce(e.target, '')",
    );
    assert!(
        svcs.iter()
            .any(|(n, t)| n.contains("bundle-service") && t.contains("/api/v1/bundles")),
        "expected bundle-service /api/v1/bundles from fmt.Sprintf; got {svcs:?}"
    );
}

#[test]
fn csharp_named_http_client_factory_resolves_external_service() {
    let ws = TempWorkspace::new("cs_named_http");
    ws.write(
        "BundleClient.csproj",
        r#"<Project Sdk="Microsoft.NET.Sdk"><PropertyGroup><TargetFramework>net9.0</TargetFramework></PropertyGroup></Project>"#,
    );
    ws.write(
        "BundleClient.cs",
        r#"
using System.Net.Http;
using System.Threading.Tasks;

public class BundleClient
{
    private readonly IHttpClientFactory _factory;
    public BundleClient(IHttpClientFactory factory) => _factory = factory;

    public async Task<string> GetBundleAsync(string id)
    {
        var client = _factory.CreateClient("bundle-service");
        var response = await client.GetAsync($"/api/v1/bundles/{id}");
        return await response.Content.ReadAsStringAsync();
    }
}
"#,
    );

    let store = ws.scan();
    let svcs = query_pairs(
        &store,
        "MATCH (e:ExternalService) RETURN lower(e.name), coalesce(e.target, '')",
    );
    assert!(
        svcs.iter().any(|(n, t)| {
            n.contains("bundle-service")
                && (t.contains("/api/v1/bundles") || n.contains("bundle-service"))
        }),
        "expected bundle-service from IHttpClientFactory.CreateClient; got {svcs:?}"
    );
}

#[test]
fn csharp_http_client_route_dictionary_resolution_resolves_external_service() {
    let ws = TempWorkspace::new("cs_route_dict");
    ws.write(
        "OrderClient.csproj",
        r#"<Project Sdk="Microsoft.NET.Sdk"><PropertyGroup><TargetFramework>net9.0</TargetFramework></PropertyGroup></Project>"#,
    );
    ws.write(
        "Routes.cs",
        r#"
public static class Routes
{
    public const string GetOrdersRoute = "http://order-service/api/v1/orders/{orderId}";
}
"#,
    );
    ws.write(
        "OrderClient.cs",
        r#"
using System.Net.Http;
using System.Threading.Tasks;

public class OrderClient
{
    public async Task FetchOrders(HttpClient client)
    {
        await client.GetAsync(Routes.GetOrdersRoute);
    }
}
"#,
    );

    let store = ws.scan();
    let svcs = query_pairs(
        &store,
        "MATCH (e:ExternalService) RETURN lower(e.name), coalesce(e.target, '')",
    );
    assert!(
        svcs.iter()
            .any(|(n, t)| n.contains("order-service") && t.contains("/api/v1/orders")),
        "expected order-service /api/v1/orders from cross-file constant; got {svcs:?}"
    );
}

#[test]
fn java_feign_client_interface_without_path_resolves_external_service() {
    let ws = TempWorkspace::new("java_feign_nopath");
    ws.write(
        "pom.xml",
        r#"<project><artifactId>account-service</artifactId><dependencies><dependency><groupId>org.springframework.cloud</groupId><artifactId>spring-cloud-starter-openfeign</artifactId></dependency></dependencies></project>"#,
    );
    ws.write(
        "src/main/java/com/piggymetrics/account/client/AuthServiceClient.java",
        r#"
package com.piggymetrics.account.client;

import com.piggymetrics.account.domain.User;
import org.springframework.cloud.openfeign.FeignClient;
import org.springframework.http.MediaType;
import org.springframework.web.bind.annotation.RequestMapping;
import org.springframework.web.bind.annotation.RequestMethod;

@FeignClient(name = "auth-service")
public interface AuthServiceClient {

    @RequestMapping(method = RequestMethod.POST, value = "/uaa/users", consumes = MediaType.APPLICATION_JSON_UTF8_VALUE)
    void createUser(User user);
}
"#,
    );

    let store = ws.scan();
    let svcs = query_pairs(
        &store,
        "MATCH (e:ExternalService) RETURN lower(e.name), coalesce(e.target, '')",
    );
    assert!(
        svcs.iter().any(|(n, _)| n.contains("auth-service")),
        "expected auth-service from @FeignClient(name = \"auth-service\"); got {svcs:?}"
    );
}

#[test]
fn cross_language_python_client_matches_go_endpoint() {
    let ws = TempWorkspace::new("xlang_py_go");
    ws.write("py-client/requirements.txt", "requests>=2.31.0\n");
    ws.write(
        "py-client/client.py",
        r#"
import requests

BASE_URL = "http://bundle-service"

def get_bundle(bundle_id):
    url = f"{BASE_URL}/api/v1/bundles/{bundle_id}"
    return requests.get(url)
"#,
    );

    ws.write("go-bundle/go.mod", "module example.com/bundle\n\ngo 1.22\n");
    ws.write(
        "go-bundle/server.go",
        r#"
package main
import "github.com/gin-gonic/gin"

func main() {
    r := gin.Default()
    r.GET("/api/v1/bundles/:id", func(c *gin.Context) {})
}
"#,
    );

    let store = ws.scan();
    let calls = query_pairs(
        &store,
        "MATCH (fn:Function)-[:CALLS_ENDPOINT]->(ep:Endpoint) RETURN fn.name, ep.route",
    );
    assert!(
        calls.iter().any(|(f, r)| f == "get_bundle" && r.contains("/api/v1/bundles")),
        "Python client get_bundle must late-bind CALLS_ENDPOINT to Go /api/v1/bundles/:id; got {calls:?}"
    );
}

#[test]
fn cross_language_java_rest_template_matches_csharp_endpoint() {
    let ws = TempWorkspace::new("xlang_java_cs");
    ws.write(
        "java-client/pom.xml",
        r#"<project><artifactId>java-client</artifactId><dependencies><dependency><groupId>org.springframework.boot</groupId><artifactId>spring-boot-starter-web</artifactId></dependency></dependencies></project>"#,
    );
    ws.write(
        "java-client/src/main/java/com/example/OrderClient.java",
        r#"
package com.example;
import org.springframework.web.client.RestTemplate;

public class OrderClient {
    private RestTemplate restTemplate;

    public String getOrder(String id) {
        String url = "http://order-service/api/v1/orders/" + id;
        return restTemplate.getForObject(url, String.class);
    }
}
"#,
    );

    ws.write(
        "cs-order/Orders.csproj",
        r#"<Project Sdk="Microsoft.NET.Sdk.Web"><PropertyGroup><TargetFramework>net9.0</TargetFramework></PropertyGroup></Project>"#,
    );
    ws.write(
        "cs-order/OrdersController.cs",
        r#"
using Microsoft.AspNetCore.Mvc;

[ApiController]
[Route("api/v1/orders")]
public class OrdersController : ControllerBase
{
    [HttpGet("{orderId}")]
    public string GetOrder(string orderId) => orderId;
}
"#,
    );

    let store = ws.scan();
    let calls = query_pairs(
        &store,
        "MATCH (fn:Function)-[:CALLS_ENDPOINT]->(ep:Endpoint) RETURN fn.name, ep.route",
    );
    assert!(
        calls.iter().any(|(f, r)| f == "getOrder" && r.contains("/api/v1/orders")),
        "Java RestTemplate getOrder must late-bind CALLS_ENDPOINT to C# endpoint; got {calls:?}"
    );
}

#[test]
fn cross_language_go_client_matches_typescript_endpoint() {
    let ws = TempWorkspace::new("xlang_go_ts");
    ws.write("go-client/go.mod", "module example.com/client\n\ngo 1.22\n");
    ws.write(
        "go-client/client.go",
        r#"
package client
import (
    "context"
    "net/http"
)

func FetchUsers(ctx context.Context) (*http.Response, error) {
    req, err := http.NewRequestWithContext(ctx, "GET", "http://user-service/api/v1/users", nil)
    if err != nil { return nil, err }
    return (&http.Client{}).Do(req)
}
"#,
    );

    ws.write(
        "ts-user/package.json",
        r#"{"name": "ts-user", "dependencies": {"@nestjs/core": "10.0.0", "@nestjs/common": "10.0.0"}}"#,
    );
    ws.write(
        "ts-user/user.controller.ts",
        r#"
import { Controller, Get } from '@nestjs/common';

@Controller('api/v1/users')
export class UserController {
    @Get()
    listUsers() { return []; }
}
"#,
    );

    let store = ws.scan();
    let calls = query_pairs(
        &store,
        "MATCH (fn:Function)-[:CALLS_ENDPOINT]->(ep:Endpoint) RETURN fn.name, ep.route",
    );
    assert!(
        calls.iter().any(|(f, r)| f == "FetchUsers" && r.contains("/api/v1/users")),
        "Go client FetchUsers must late-bind CALLS_ENDPOINT to TypeScript endpoint; got {calls:?}"
    );
}

#[test]
fn cross_language_angular_http_client_matches_dotnet_endpoint() {
    let ws = TempWorkspace::new("xlang_ng_dotnet");
    ws.write(
        "admin-ui/package.json",
        r#"{"name": "admin-ui", "dependencies": {"@angular/core": "18.0.0", "@angular/common": "18.0.0"}}"#,
    );
    ws.write(
        "admin-ui/src/environments/environment.ts",
        r#"
export const environment = {
    games: 'http://localhost:8060/api/v1/games',
    players: 'http://localhost:8050/api/v1/profiles'
};
"#,
    );
    ws.write(
        "admin-ui/src/app/urlConstructor.ts",
        r#"
import { environment as env } from '../environments/environment';
export const getGamesListUrl = () => env.games;
"#,
    );
    ws.write(
        "admin-ui/src/app/games.component.ts",
        r#"
import { Component } from '@angular/core';
import { HttpClient } from '@angular/common/http';
import { getGamesListUrl } from './urlConstructor';

@Component({ selector: 'app-games', template: '' })
export class GamesComponent {
    constructor(private httpClient: HttpClient) {}
    getGames() {
        this.httpClient.get<any>(getGamesListUrl()).subscribe();
    }
}
"#,
    );

    ws.write(
        "tournament-api/Tournament.csproj",
        r#"<Project Sdk="Microsoft.NET.Sdk.Web"><PropertyGroup><TargetFramework>net9.0</TargetFramework></PropertyGroup></Project>"#,
    );
    ws.write(
        "tournament-api/GamesController.cs",
        r#"
using Microsoft.AspNetCore.Mvc;

[ApiController]
[Route("api/v1/games")]
public class GamesController : ControllerBase
{
    [HttpGet]
    public string[] GetGames() => new string[0];
}
"#,
    );

    let store = ws.scan();
    let calls = query_pairs(
        &store,
        "MATCH (fn:Function)-[:CALLS_ENDPOINT]->(ep:Endpoint) RETURN fn.name, ep.route",
    );
    assert!(
        calls.iter().any(|(f, r)| f == "getGames" && r.contains("/api/v1/games")),
        "Angular HttpClient getGames must late-bind CALLS_ENDPOINT to .NET /api/v1/games; got {calls:?}"
    );
}

#[test]
fn cross_language_esports_admin_matches_dotnet_microservices() {
    let ws = TempWorkspace::new("xlang_esports");
    ws.write(
        "esports-admin/package.json",
        r#"{"name": "esports-admin", "dependencies": {"@angular/core": "18.0.0", "@angular/common": "18.0.0"}}"#,
    );
    ws.write(
        "esports-admin/src/environments/environment.prod.ts",
        r#"
const apiRoot = 'https://api.HOSTNAME/api/v1';
const identityRoot = 'https://api.HOSTNAME/identity';

export const environment = {
  production: true,
  players: apiRoot + '/profiles',
  games: apiRoot + '/games',
  users: identityRoot + '/api/v1/users',
  identity: identityRoot
};
"#,
    );
    ws.write(
        "esports-admin/src/app/urlConstructor.ts",
        r#"
import { environment as env } from '../environments/environment.prod';
export const getGamesListUrl = () => env.games;
export const getPlayerUrl = () => env.players;
export const getUsersFromIdentityUrl = () => env.users;
"#,
    );
    ws.write(
        "esports-admin/src/app/accounts.component.ts",
        r#"
import { Component } from '@angular/core';
import { HttpClient } from '@angular/common/http';
import { getUsersFromIdentityUrl } from './urlConstructor';
@Component({ selector: 'app-accounts', template: '' })
export class AccountsComponent {
    constructor(protected httpClient: HttpClient) {}
    getUsers() {
        this.httpClient.get<any>(getUsersFromIdentityUrl()).subscribe();
    }
}
"#,
    );
    ws.write(
        "esports-admin/src/app/players.component.ts",
        r#"
import { Component } from '@angular/core';
import { HttpClient } from '@angular/common/http';
import { getPlayerUrl } from './urlConstructor';
@Component({ selector: 'app-players', template: '' })
export class PlayersComponent {
    constructor(protected httpClient: HttpClient) {}
    addPlayer() {
        this.httpClient.post<any>(getPlayerUrl(), {}).subscribe();
    }
}
"#,
    );
    ws.write(
        "esports-admin/src/app/games.component.ts",
        r#"
import { Component } from '@angular/core';
import { HttpClient } from '@angular/common/http';
import { getGamesListUrl } from './urlConstructor';
@Component({ selector: 'app-games', template: '' })
export class GamesComponent {
    constructor(private httpClient: HttpClient) {}
    async getGames(): Promise<any> {
        return await this.httpClient.get<any>(getGamesListUrl());
    }
}
"#,
    );

    ws.write(
        "Esports.Identity/Esports.Identity.csproj",
        r#"<Project Sdk="Microsoft.NET.Sdk.Web"><PropertyGroup><TargetFramework>net9.0</TargetFramework></PropertyGroup></Project>"#,
    );
    ws.write(
        "Esports.Identity/UsersController.cs",
        r#"
using Microsoft.AspNetCore.Mvc;
[ApiController]
[Route("api/v1/Users")]
public class UsersController : ControllerBase
{
    [HttpGet("GetUser")]
    public string GetUser() => "";
}
"#,
    );

    ws.write(
        "Esports.Player/Esports.Player.csproj",
        r#"<Project Sdk="Microsoft.NET.Sdk.Web"><PropertyGroup><TargetFramework>net9.0</TargetFramework></PropertyGroup></Project>"#,
    );
    ws.write(
        "Esports.Player/ProfilesController.cs",
        r#"
using Microsoft.AspNetCore.Mvc;
[ApiController]
[Route("api/v1/Profiles")]
public class ProfilesController : ControllerBase
{
    [HttpPost("CreateProfile")]
    public string CreateProfile() => "";
}
"#,
    );

    ws.write(
        "Esports.Tournament/Esports.Tournament.csproj",
        r#"<Project Sdk="Microsoft.NET.Sdk.Web"><PropertyGroup><TargetFramework>net9.0</TargetFramework></PropertyGroup></Project>"#,
    );
    ws.write(
        "Esports.Tournament/GamesController.cs",
        r#"
using Microsoft.AspNetCore.Mvc;
[ApiController]
[Route("api/v1/Games")]
public class GamesController : ControllerBase
{
    [HttpGet("GetGames")]
    public string GetGames() => "";
}
"#,
    );

    let store = ws.scan();
    let calls = query_pairs(
        &store,
        "MATCH (fn:Function)-[:CALLS_ENDPOINT]->(ep:Endpoint) RETURN fn.name, ep.route",
    );
    assert!(
        calls.iter().any(|(f, r)| f == "getUsers" && r.to_ascii_lowercase().contains("users")),
        "AccountsComponent.getUsers must match Identity UsersController; got {calls:?}"
    );
    assert!(
        calls.iter().any(|(f, r)| f == "addPlayer" && r.to_ascii_lowercase().contains("profiles")),
        "PlayersComponent.addPlayer must match Player ProfilesController; got {calls:?}"
    );
    assert!(
        calls.iter().any(|(f, r)| f == "getGames" && r.to_ascii_lowercase().contains("games")),
        "GamesComponent.getGames must match Tournament GamesController; got {calls:?}"
    );
}

#[test]
fn test_internal_service_with_custom_tld_and_nestjs_versioning() {
    let ws = TempWorkspace::new("custom_tld_nestjs");
    ws.write(
        "services/rule-configurator/package.json",
        r#"{"name": "rule-configurator", "dependencies": {"@nestjs/core": "10.0.0", "@nestjs/common": "10.0.0"}}"#,
    );
    ws.write(
        "services/rule-configurator/src/main.ts",
        r#"
import { NestFactory } from '@nestjs/core';
async function bootstrap() {
    const app = await NestFactory.create({});
    app.setGlobalPrefix('api');
    await app.listen(3000);
}
bootstrap();
"#,
    );
    ws.write(
        "services/rule-configurator/src/traffic-routing-rules.controller.ts",
        r#"
import { Controller, Post } from '@nestjs/common';

@Controller('v1/kv')
export class TrafficRoutingRulesController {
    @Post('form-full-rule')
    formFullRule() { return {}; }
}
"#,
    );

    ws.write(
        "services/caller/package.json",
        r#"{"name": "caller-svc", "dependencies": {"axios": "1.6.0"}}"#,
    );
    ws.write(
        "services/caller/src/caller.ts",
        r#"
import axios from 'axios';
export async function callRuleConfig() {
    return axios.post('https://rule-configurator.at-systems.biz/api/v1/kv/form-full-rule', {});
}
"#,
    );

    let store = ws.scan();
    let calls = query_triples(
        &store,
        "MATCH (fn:Function)-[:CALLS_ENDPOINT]->(ep:Endpoint) RETURN fn.name, ep.route, coalesce(ep.http_method, '')",
    );
    assert!(
        calls
            .iter()
            .any(|(f, r, _)| f == "callRuleConfig" && r.contains("form-full-rule")),
        "caller calling /api/v1/kv/form-full-rule on rule-configurator.at-systems.biz must match NestJS /v1/kv/form-full-rule with global prefix /api; got {calls:?}"
    );
}

#[test]
fn test_unknown_service_root_path_does_not_match_foreign_project() {
    let ws = TempWorkspace::new("unknown_root_nomatch");
    ws.write(
        "action-scheduler/package.json",
        r#"{"name": "action-scheduler", "dependencies": {"axios": "1.6.0"}}"#,
    );
    ws.write(
        "action-scheduler/src/task-executor.service.ts",
        r#"
import axios from 'axios';
export async function dispatchTask(targetUrl: string) {
    return axios.get(targetUrl);
}
"#,
    );

    ws.write(
        "analytics/package.json",
        r#"{"name": "analytics", "dependencies": {"express": "4.18.0"}}"#,
    );
    ws.write(
        "analytics/index.ts",
        r#"
import express from 'express';
const app = express();
app.get('/', (req, res) => res.send('ok'));
"#,
    );

    let store = ws.scan();
    let calls = query_pairs(
        &store,
        "MATCH (fn:Function)-[:CALLS_ENDPOINT]->(ep:Endpoint) RETURN fn.name, ep.route",
    );
    assert!(
        !calls.iter().any(|(f, _)| f == "dispatchTask"),
        "unresolved / unknown-service root call must NOT match foreign project root '/' endpoint; got {calls:?}"
    );
    let proj_deps = query_pairs(
        &store,
        "MATCH (p1:Project)-[:DEPENDS_ON]->(p2:Project) RETURN p1.name, p2.name",
    );
    assert!(
        !proj_deps
            .iter()
            .any(|(a, b)| a == "action-scheduler" && b == "analytics"),
        "action-scheduler must NOT cross-link to analytics; got {proj_deps:?}"
    );
}

#[test]
fn test_helper_object_param_url_resolves_concrete_host() {
    let ws = TempWorkspace::new("helper_obj_url");
    ws.write(
        "app/package.json",
        r#"{"name": "app", "dependencies": {"axios": "1.6.0"}}"#,
    );
    ws.write(
        "app/src/config-variables.ts",
        r#"
export class ConfigVariables {
  APP_REGISTRY_CDN_URL: string = 'https://cdn.acme-svc.io';
}
"#,
    );
    ws.write(
        "app/src/build-cdn-url.util.ts",
        r#"
export const buildRegistryCdnUrl = (params: {
  cdnBaseUrl: string;
  packageName: string;
  version: string;
  filePath: string;
}): string => {
  return `${params.cdnBaseUrl}/${params.packageName}@${params.version}/${params.filePath}`;
};
"#,
    );
    ws.write(
        "app/src/marketplace.service.ts",
        r#"
import axios from 'axios';
import { buildRegistryCdnUrl } from './build-cdn-url.util';

export class MarketplaceService {
  constructor(private readonly twentyConfigService: any) {}

  async fetchManifestFromRegistryCdn(packageName: string, version: string) {
    const cdnBaseUrl = this.twentyConfigService.get('APP_REGISTRY_CDN_URL');
    const url = buildRegistryCdnUrl({
      cdnBaseUrl,
      packageName,
      version,
      filePath: 'manifest.json',
    });
    const { data } = await axios.get(url, { timeout: 5000 });
    return data;
  }
}
"#,
    );

    let store = ws.scan();
    let calls = query_pairs(
        &store,
        "MATCH (fn:Function)-[:SERVICE_CALL]->(es:ExternalService) RETURN fn.name, es.name",
    );
    assert!(
        calls
            .iter()
            .any(|(f, h)| f == "fetchManifestFromRegistryCdn" && h == "cdn.acme-svc.io"),
        "expected fetchManifestFromRegistryCdn -> cdn.acme-svc.io via buildRegistryCdnUrl; got {calls:?}"
    );
}
